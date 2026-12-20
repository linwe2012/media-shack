use super::app_shell::{format_bytes_pub, format_duration_pub, MediaShackApp};
use crate::backend_ext::DecodedComparisonFrames;
use crate::db::JobRowSummary;
use crate::models::{JobRecord, JobStatus, SamplePreviewState};
use crate::mpv_player::{composite_wipe_bgra, DeltaVizMode};
use crate::ui::components::{
    lucide_icon, metric_pill, modal_backdrop, modal_btn, seg_option, sidebar_seg_pair,
    toolbar_seg_group,
};
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const WIPE_MIN_RATIO: f64 = 0.02;
const WIPE_MAX_RATIO: f64 = 0.98;

/// Returns `(offset_x, rendered_w)` in local stage coordinates for an image
/// rendered either at 1:1 (`zoom_100 = true`) or `ObjectFit::Contain` inside `(stage_w, stage_h)`.
pub(crate) fn contained_image_x_span(
    stage_w: f32,
    stage_h: f32,
    img_w: f32,
    img_h: f32,
    zoom_100: bool,
) -> (f32, f32) {
    if zoom_100 {
        let w = if img_w > 0.0 { img_w } else { stage_w.max(1.0) };
        return (0.0, w.max(1.0));
    }
    let sw = stage_w.max(1.0);
    let sh = stage_h.max(1.0);
    if img_w <= 0.0 || img_h <= 0.0 {
        return (0.0, sw);
    }
    let scale = (sw / img_w).min(sh / img_h);
    let rendered_w = (img_w * scale).min(sw).max(1.0);
    let offset_x = ((sw - rendered_w) * 0.5).max(0.0);
    (offset_x, rendered_w)
}

/// Converts a window-space pointer X coordinate into a clamped wipe ratio in `[0.02, 0.98]`.
pub(crate) fn wipe_ratio_from_pointer_x(
    mouse_x: f32,
    stage_origin_x: f32,
    stage_w: f32,
    stage_h: f32,
    img_w: f32,
    img_h: f32,
    zoom_100: bool,
) -> f64 {
    let (offset_x, rendered_w) = contained_image_x_span(stage_w, stage_h, img_w, img_h, zoom_100);
    let local_x = mouse_x - stage_origin_x - offset_x;
    (f64::from(local_x) / f64::from(rendered_w)).clamp(WIPE_MIN_RATIO, WIPE_MAX_RATIO)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CompareExpandedPane {
    #[default]
    Split,
    SideBySide,
    Wipe,
    Original,
    Encoded,
    Delta,
}

// One decoder request can be in flight per comparison surface. Keep only
// the latest intent; read its current paths, zoom and gain at dispatch time.
#[derive(Debug, Clone, Copy, PartialEq)]
enum FrameRead {
    Still,
    Live(Option<f64>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ReadResult {
    Discard,
    Display,
    Dispatch(FrameRead),
}

#[derive(Debug, Clone, Copy, Default)]
struct FrameReads {
    running: Option<u64>,
    queued: Option<FrameRead>,
}

impl FrameReads {
    fn start(&mut self, ticket: u64, read: FrameRead) -> bool {
        if self.running.is_some() {
            self.queued = Some(read);
            return false;
        }
        self.running = Some(ticket);
        true
    }

    fn finish(&mut self, ticket: u64) -> ReadResult {
        if self.running != Some(ticket) {
            return ReadResult::Discard;
        }
        self.running = None;
        match self.queued.take() {
            Some(read) => ReadResult::Dispatch(read),
            None => ReadResult::Display,
        }
    }
}

#[derive(Debug)]
pub struct PreviewCompareState {
    pub job_id: Option<String>,
    pub source_path: Option<String>,
    pub encoded_path: Option<String>,
    pub staged_path: Option<String>,
    pub job_status: Option<JobStatus>,
    pub original_available: bool,
    pub live_mode: bool,
    pub live_paused_for_seek: bool,
    pub playing: bool,
    pub loop_playback: bool,
    pub play_gen: u64,
    pub expanded_pane: CompareExpandedPane,
    pub wipe_ratio: f64,
    pub wipe_dragging: Rc<Cell<bool>>,
    pub wipe_stage_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub show_delta: bool,
    pub viz_mode: DeltaVizMode,
    pub full_res: bool,
    pub zoom_100: bool,
    pub delta_gain: f64,
    pub timestamp_secs: f64,
    pub max_duration_secs: f64,
    pub sample_state: Option<SamplePreviewState>,
    pub frames: Option<DecodedComparisonFrames>,
    reads: FrameReads,
    pub loading: bool,
    pub error: Option<String>,
    pub poll_gen: u64,
    pub live_session_id: u64,
    pub seek_gen: u64,
    sample_poll_task: Option<Task<()>>,
    live_seek_task: Option<Task<()>>,
    sample_fetch_task: Option<Task<()>>,
    play_loop_task: Option<Task<()>>,
    live_loop_task: Option<Task<()>>,
}

impl Default for PreviewCompareState {
    fn default() -> Self {
        Self {
            job_id: None,
            source_path: None,
            encoded_path: None,
            staged_path: None,
            job_status: None,
            original_available: false,
            live_mode: false,
            live_paused_for_seek: false,
            playing: false,
            loop_playback: true,
            play_gen: 0,
            expanded_pane: CompareExpandedPane::Split,
            wipe_ratio: 0.5,
            wipe_dragging: Rc::new(Cell::new(false)),
            wipe_stage_bounds: Rc::new(Cell::new(Bounds::default())),
            show_delta: true,
            viz_mode: DeltaVizMode::Rgb,
            full_res: false,
            zoom_100: false,
            delta_gain: 4.0,
            timestamp_secs: 0.0,
            max_duration_secs: 1.0,
            sample_state: None,
            frames: None,
            reads: FrameReads::default(),
            loading: false,
            error: None,
            poll_gen: 0,
            live_session_id: 0,
            seek_gen: 0,
            sample_poll_task: None,
            live_seek_task: None,
            sample_fetch_task: None,
            play_loop_task: None,
            live_loop_task: None,
        }
    }
}

#[derive(Debug)]
pub struct InlinePreviewCompareState {
    pub job_id: Option<String>,
    pub job_status: Option<JobStatus>,
    pub source_path: Option<String>,
    pub encoded_path: Option<String>,
    pub is_encoding: bool,
    pub original_available: bool,
    pub can_compare: bool,
    pub reason: Option<String>,
    pub show_video_player: bool,
    pub delta_gain: f64,
    pub viz_mode: DeltaVizMode,
    pub timestamp_secs: f64,
    pub max_duration_secs: f64,
    pub frames: Option<DecodedComparisonFrames>,
    reads: FrameReads,
    pub loading: bool,
    pub error: Option<String>,
    pub gen: u64,
    pub live_session_id: u64,
    fetch_task: Option<Task<()>>,
    live_loop_task: Option<Task<()>>,
}

impl Default for InlinePreviewCompareState {
    fn default() -> Self {
        Self {
            job_id: None,
            job_status: None,
            source_path: None,
            encoded_path: None,
            is_encoding: false,
            original_available: false,
            can_compare: false,
            reason: None,
            show_video_player: true,
            delta_gain: 4.0,
            viz_mode: DeltaVizMode::Rgb,
            timestamp_secs: 0.0,
            max_duration_secs: 1.0,
            frames: None,
            reads: FrameReads::default(),
            loading: false,
            error: None,
            gen: 0,
            live_session_id: 0,
            fetch_task: None,
            live_loop_task: None,
        }
    }
}

impl MediaShackApp {
    pub(super) fn sync_compare_sliders(&self, cx: &mut Context<Self>) {
        let max_d = self.preview.compare_state.max_duration_secs.max(1.0) as f32;
        let pos = self
            .preview
            .compare_state
            .timestamp_secs
            .clamp(0.0, max_d as f64) as f32;
        self.preview.compare_seek_slider.update(cx, |s, cx| {
            s.sync_range_and_value(0.0, max_d, pos, cx);
        });
    }

    fn update_compare_wipe_from_x(&mut self, mouse_x: Pixels, cx: &mut Context<Self>) {
        let bounds = self.preview.compare_state.wipe_stage_bounds.get();
        let stage_w: f32 = bounds.size.width.into();
        let stage_h: f32 = bounds.size.height.into();
        if stage_w <= 0.0 {
            return;
        }
        let (img_w, img_h) = self
            .preview
            .compare_state
            .frames
            .as_ref()
            .and_then(|f| f.orig_bgra.as_ref().or(f.enc_bgra.as_ref()))
            .map(|img| (img.width() as f32, img.height() as f32))
            .unwrap_or((stage_w, stage_h));
        let origin_x: f32 = bounds.origin.x.into();
        let ratio = wipe_ratio_from_pointer_x(
            mouse_x.into(),
            origin_x,
            stage_w,
            stage_h,
            img_w,
            img_h,
            self.preview.compare_state.zoom_100,
        );
        if (self.preview.compare_state.wipe_ratio - ratio).abs() > 1e-4 {
            self.preview.compare_state.wipe_ratio = ratio;
            cx.notify();
        }
    }

    pub(super) fn sync_inline_compare_slider(&self, cx: &mut Context<Self>) {
        let max_d = self.preview.inline_compare.max_duration_secs.max(1.0) as f32;
        let pos = self
            .preview
            .inline_compare
            .timestamp_secs
            .clamp(0.0, max_d as f64) as f32;
        self.preview.inline_compare_seek_slider.update(cx, |s, cx| {
            s.sync_range_and_value(0.0, max_d, pos, cx);
        });
    }

    pub(super) fn sync_inline_delta_for_selected(&mut self, cx: &mut Context<Self>) {
        let selected = self.selected_job_summary().cloned();
        let Some(job) = selected else {
            let sid = self.preview.inline_compare.live_session_id;
            if sid != 0 {
                self.backend.stop_live_preview_if_session(sid);
            }
            if !self.preview.preview_compare_open {
                self.backend.release_compare_decoders();
            }
            self.preview.inline_compare.gen = self.preview.inline_compare.gen.wrapping_add(1);
            self.preview.inline_compare.reads = FrameReads::default();
            self.preview.inline_compare.loading = false;
            self.preview.inline_compare.job_id = None;
            self.preview.inline_compare.job_status = None;
            self.preview.inline_compare.can_compare = false;
            self.preview.inline_compare.frames = None;
            self.preview.inline_compare.live_session_id = 0;
            return;
        };

        if self.preview.inline_compare.job_id.as_deref() == Some(job.id.as_str())
            && self.preview.inline_compare.job_status == Some(job.status)
        {
            return;
        }

        let prev_sid = self.preview.inline_compare.live_session_id;
        if prev_sid != 0 {
            self.backend.stop_live_preview_if_session(prev_sid);
        }
        if !self.preview.preview_compare_open {
            self.backend.release_compare_decoders();
        }

        let next_gen = self.preview.inline_compare.gen.wrapping_add(1);
        let avail = self.backend.get_job_comparison_availability(&job.id).ok();
        let (is_encoding, original_available, can_compare, encoded_path, dur_secs, reason) =
            if let Some(a) = avail {
                (
                    a.is_encoding,
                    a.original_available,
                    a.can_compare,
                    a.encoded_path,
                    if a.duration_secs > 0.0 {
                        a.duration_secs
                    } else {
                        job.duration_secs.unwrap_or(30.0)
                    },
                    a.reason,
                )
            } else {
                (
                    job.status == JobStatus::Encoding,
                    false,
                    false,
                    None,
                    job.duration_secs.unwrap_or(30.0),
                    Some("Comparison unavailable.".to_string()),
                )
            };

        let init_ts = if dur_secs > 4.0 {
            (dur_secs * 0.25).min(2.0)
        } else {
            0.0
        };
        let keep_gain = self.preview.inline_compare.delta_gain.clamp(4.0, 32.0);
        let keep_viz = self.preview.inline_compare.viz_mode;
        // Never auto-open libmpv comparison instances or extract frames just by selecting a row;
        // wait until the user explicitly opens "Compare" or "Live Delta Window".
        let default_video_player = true;

        self.preview.inline_compare = InlinePreviewCompareState {
            job_id: Some(job.id.clone()),
            job_status: Some(job.status),
            source_path: Some(job.source_path.clone()),
            encoded_path,
            is_encoding,
            original_available,
            can_compare,
            reason,
            show_video_player: default_video_player,
            delta_gain: keep_gain,
            viz_mode: keep_viz,
            timestamp_secs: init_ts,
            max_duration_secs: dur_secs.max(1.0),
            frames: None,
            reads: FrameReads::default(),
            loading: false,
            error: None,
            gen: next_gen,
            live_session_id: 0,
            fetch_task: None,
            live_loop_task: None,
        };
        self.sync_inline_compare_slider(cx);
    }

    pub(super) fn fetch_inline_delta_frames(&mut self, cx: &mut Context<Self>) {
        let Some(src) = self.preview.inline_compare.source_path.clone() else {
            return;
        };
        let Some(enc) = self.preview.inline_compare.encoded_path.clone() else {
            return;
        };
        if !self.preview.inline_compare.original_available {
            return;
        }
        let ts = self.preview.inline_compare.timestamp_secs;
        let gain = self.preview.inline_compare.delta_gain;
        let viz_mode = self.preview.inline_compare.viz_mode;
        let gen = self.preview.inline_compare.gen.wrapping_add(1);
        self.preview.inline_compare.gen = gen;
        self.preview.inline_compare.loading = true;
        self.preview.inline_compare.error = None;
        if !self.preview.inline_compare.reads.start(gen, FrameRead::Still) {
            return;
        }
        let backend = self.backend.clone();
        self.preview.inline_compare.fetch_task = Some(cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    backend.get_sample_comparison_pair(
                        &src, &enc, ts, ts, false, true, gain, viz_mode,
                    )
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                match app.preview.inline_compare.reads.finish(gen) {
                    ReadResult::Dispatch(_) => {
                        app.fetch_inline_delta_frames(cx);
                        return;
                    }
                    ReadResult::Display if app.preview.inline_compare.gen == gen => {}
                    _ => return,
                }
                app.preview.inline_compare.loading = false;
                match res {
                    Ok(frames) => {
                        app.preview.inline_compare.frames = Some(frames);
                        app.preview.inline_compare.error = None;
                    }
                    Err(e) => {
                        app.preview.inline_compare.error = Some(e);
                    }
                }
                cx.notify();
            });
        }));
    }

    fn start_inline_live_delta_loop(&mut self, job_id: &str, cx: &mut Context<Self>) {
        if self.preview.preview_compare_open {
            return;
        }
        if let Err(err) = self.backend.start_live_preview(job_id) {
            self.preview.inline_compare.error = Some(err);
            return;
        }
        let session_id = self.backend.current_live_session_id();
        self.preview.inline_compare.live_session_id = session_id;
        let gen = self.preview.inline_compare.gen.wrapping_add(1);
        self.preview.inline_compare.gen = gen;
        let jid_owned = job_id.to_string();
        let backend = self.backend.clone();
        self.preview.inline_compare.live_loop_task = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(750))
                .await;
            let (should_stop, modal_open, delta_gain, viz_mode) = this
                .update(cx, |app, _| {
                    (
                        !app.preview.inline_compare.is_encoding
                            || app.preview.inline_compare.show_video_player
                            || !app.sidebar_open
                            || !app.settings.ui_settings.show_inline_preview
                            || app.sidebar_tab != super::app_shell::SidebarTab::JobDetails
                            || app.preview.inline_compare.gen != gen
                            || app.preview.inline_compare.live_session_id != session_id,
                        app.preview.preview_compare_open,
                        app.preview.inline_compare.delta_gain,
                        app.preview.inline_compare.viz_mode,
                    )
                })
                .unwrap_or((true, false, 4.0, DeltaVizMode::Rgb));
            if should_stop {
                backend.stop_live_preview_if_session(session_id);
                break;
            }
            if modal_open {
                continue;
            }
            let backend_bg = backend.clone();
            let bundle = cx
                .background_executor()
                .spawn(async move {
                    backend_bg.get_live_comparison_bundle(true, delta_gain, viz_mode)
                })
                .await;
            let keep = this
                .update(cx, |app, cx| {
                    if !app.preview.inline_compare.is_encoding
                        || app.preview.inline_compare.show_video_player
                        || !app.sidebar_open
                        || !app.settings.ui_settings.show_inline_preview
                        || app.sidebar_tab != super::app_shell::SidebarTab::JobDetails
                        || app.preview.inline_compare.gen != gen
                        || app.preview.inline_compare.live_session_id != session_id
                    {
                        return false;
                    }
                    if app.preview.preview_compare_open {
                        return true;
                    }
                    let inactive = bundle.info.as_ref().map(|i| !i.active).unwrap_or(false);
                    if inactive {
                        if let Ok(avail) = app.backend.get_job_comparison_availability(&jid_owned) {
                            if !avail.is_encoding && avail.can_compare {
                                app.preview.inline_compare.is_encoding = false;
                                app.preview.inline_compare.encoded_path = avail.encoded_path;
                                app.preview.inline_compare.original_available = avail.original_available;
                                app.preview.inline_compare.can_compare = avail.can_compare;
                                app.fetch_inline_delta_frames(cx);
                                cx.notify();
                                return false;
                            }
                        }
                    }
                    if let Some(ts) = bundle.matched_ts_secs {
                        app.preview.inline_compare.timestamp_secs = ts;
                        app.sync_inline_compare_slider(cx);
                    }
                    app.preview.inline_compare.frames = Some(bundle);
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if !keep {
                backend.stop_live_preview_if_session(session_id);
                break;
            }
        }));
    }

    pub(super) fn render_inline_delta_mode_bar(
        &self,
        job_id: String,
        can_open_window: bool,
        show_video: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .p(px(10.0))
            .rounded(px(10.0))
            .bg(Palette::surface())
            .border_1()
            .border_color(Palette::border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Palette::muted())
                            .child("PREVIEW"),
                    )
                    .when(can_open_window, |d| {
                        let jid = job_id.clone();
                        d.child(
                            div()
                                .id("inline-delta-open-win-top")
                                .px(px(7.0))
                                .py(px(2.0))
                                .rounded(px(5.0))
                                .cursor_pointer()
                                .bg(Palette::accent_soft())
                                .border_1()
                                .border_color(Palette::accent_border())
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(Palette::accent_text())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_preview_compare_for_job(&jid, cx);
                                }))
                                .child("Live Delta Window ↗"),
                        )
                    }),
            )
            .child(sidebar_seg_pair(
                "inline-preview-mode-delta",
                "Compare",
                "inline-preview-mode-video",
                "Video",
                !show_video,
                cx.listener(|this, _, _, cx| {
                    this.preview.inline_compare.show_video_player = false;
                    if this.preview.inline_compare.can_compare
                        && this.preview.inline_compare.frames.is_none()
                    {
                        if this.preview.inline_compare.is_encoding {
                            if let Some(jid) = this.preview.inline_compare.job_id.clone() {
                                this.start_inline_live_delta_loop(&jid, cx);
                            }
                        } else {
                            this.fetch_inline_delta_frames(cx);
                        }
                    }
                    cx.notify();
                }),
                cx.listener(|this, _, _, cx| {
                    this.preview.inline_compare.show_video_player = true;
                    if this.preview.inline_compare.loading {
                        this.preview.inline_compare.frames = None;
                        this.preview.inline_compare.loading = false;
                        this.preview.inline_compare.reads = FrameReads::default();
                    }
                    let sid = this.preview.inline_compare.live_session_id;
                    if sid != 0 {
                        this.preview.inline_compare.live_session_id = 0;
                        this.backend.stop_live_preview_if_session(sid);
                    }
                    if !this.preview.preview_compare_open {
                        this.backend.release_compare_decoders();
                    }
                    cx.notify();
                }),
            ))
            .into_any_element()
    }

    pub(super) fn render_inline_delta_preview_card(
        &self,
        job: &JobRowSummary,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ic = &self.preview.inline_compare;
        let frames = ic.frames.as_ref();
        let jid = job.id.clone();

        let mut card = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(10.0))
            .rounded(px(10.0))
            .bg(Palette::surface())
            .border_1()
            .border_color(Palette::border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Palette::muted())
                            .child("PREVIEW"),
                    )
                    .when(ic.can_compare, |d| {
                        let jid_btn = jid.clone();
                        d.child(
                            div()
                                .id("inline-delta-open-win-hdr")
                                .px(px(7.0))
                                .py(px(2.0))
                                .rounded(px(5.0))
                                .cursor_pointer()
                                .bg(Palette::accent_soft())
                                .border_1()
                                .border_color(Palette::accent_border())
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(Palette::accent_text())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_preview_compare_for_job(&jid_btn, cx);
                                }))
                                .child("Live Delta Window ↗"),
                        )
                    }),
            )
            .child(sidebar_seg_pair(
                "inline-delta-tab-cmp",
                "Compare",
                "inline-delta-tab-vid",
                "Video",
                true,
                cx.listener(|_this, _, _, _cx| {}),
                cx.listener(|this, _, _, cx| {
                    this.preview.inline_compare.show_video_player = true;
                    if this.preview.inline_compare.loading {
                        this.preview.inline_compare.frames = None;
                        this.preview.inline_compare.loading = false;
                        this.preview.inline_compare.reads = FrameReads::default();
                    }
                    let sid = this.preview.inline_compare.live_session_id;
                    if sid != 0 {
                        this.preview.inline_compare.live_session_id = 0;
                        this.backend.stop_live_preview_if_session(sid);
                    }
                    if !this.preview.preview_compare_open {
                        this.backend.release_compare_decoders();
                    }
                    cx.notify();
                }),
            ));

        if ic.can_compare {
            let jid_orig = jid.clone();
            let jid_enc = jid.clone();
            let jid_delta = jid.clone();
            let jid_open = jid.clone();
            let stats_line = match (
                frames.and_then(|f| f.mae_pct),
                frames.and_then(|f| f.psnr_db),
            ) {
                (Some(mae), Some(psnr)) => format!(
                    "{}{} · MAE {:.2}% · PSNR {:.1} dB",
                    if ic.is_encoding { "Live " } else { "" },
                    format_duration_pub(Some(ic.timestamp_secs)),
                    mae,
                    psnr
                ),
                _ => format!(
                    "{}{} / {}",
                    if ic.is_encoding { "Live " } else { "" },
                    format_duration_pub(Some(ic.timestamp_secs)),
                    format_duration_pub(Some(ic.max_duration_secs))
                ),
            };
            let is_heatmap = ic.viz_mode == DeltaVizMode::Heatmap;

            card = card
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(Palette::muted())
                                .truncate()
                                .child(stats_line),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .id("inline-delta-viz-toggle")
                                        .px(px(5.0))
                                        .py(px(1.5))
                                        .rounded(px(4.0))
                                        .cursor_pointer()
                                        .text_size(px(10.0))
                                        .bg(if is_heatmap {
                                            Palette::accent_soft()
                                        } else {
                                            Palette::surface_elevated()
                                        })
                                        .border_1()
                                        .border_color(if is_heatmap {
                                            Palette::accent_border()
                                        } else {
                                            Palette::border()
                                        })
                                        .text_color(if is_heatmap {
                                            Palette::accent_text()
                                        } else {
                                            Palette::muted()
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let next = match this.preview.inline_compare.viz_mode {
                                                DeltaVizMode::Rgb => DeltaVizMode::Heatmap,
                                                DeltaVizMode::Heatmap => DeltaVizMode::Rgb,
                                            };
                                            this.preview.inline_compare.viz_mode = next;
                                            let gain = this.preview.inline_compare.delta_gain;
                                            if let Some(ref mut f) = this.preview.inline_compare.frames {
                                                f.recompute_delta(gain, next);
                                            }
                                            cx.notify();
                                        }))
                                        .child(if is_heatmap { "Heat" } else { "RGB" }),
                                )
                                .children(
                                    [(4.0_f64, "4×"), (8.0, "8×"), (16.0, "16×"), (32.0, "32×")]
                                        .into_iter()
                                        .map(|(g, lbl)| {
                                            let active = (ic.delta_gain - g).abs() < 0.1;
                                            div()
                                                .id(SharedString::from(format!(
                                                    "inline-delta-gain-{}",
                                                    g as u32
                                                )))
                                                .px(px(4.5))
                                                .py(px(1.5))
                                                .rounded(px(4.0))
                                                .cursor_pointer()
                                                .text_size(px(10.0))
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
                                                    this.preview.inline_compare.delta_gain = g;
                                                    let viz = this.preview.inline_compare.viz_mode;
                                                    if let Some(ref mut f) =
                                                        this.preview.inline_compare.frames
                                                    {
                                                        f.recompute_delta(g, viz);
                                                    } else if !this.preview.inline_compare.is_encoding {
                                                        this.fetch_inline_delta_frames(cx);
                                                    }
                                                    cx.notify();
                                                }))
                                                .child(lbl)
                                        }),
                                ),
                        ),
                )
                .when(!ic.is_encoding, |d| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .id("inline-delta-prev")
                                    .px(px(5.0))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .cursor_pointer()
                                    .bg(Palette::surface_elevated())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .text_size(px(10.0))
                                    .text_color(Palette::text())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.preview.inline_compare.timestamp_secs =
                                            (this.preview.inline_compare.timestamp_secs - 2.0).max(0.0);
                                        this.sync_inline_compare_slider(cx);
                                        this.fetch_inline_delta_frames(cx);
                                        cx.notify();
                                    }))
                                    .child("−2s"),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(self.preview.inline_compare_seek_slider.clone()),
                            )
                            .child(
                                div()
                                    .id("inline-delta-next")
                                    .px(px(5.0))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .cursor_pointer()
                                    .bg(Palette::surface_elevated())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .text_size(px(10.0))
                                    .text_color(Palette::text())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.preview.inline_compare.timestamp_secs =
                                            (this.preview.inline_compare.timestamp_secs + 2.0)
                                                .min(this.preview.inline_compare.max_duration_secs);
                                        this.sync_inline_compare_slider(cx);
                                        this.fetch_inline_delta_frames(cx);
                                        cx.notify();
                                    }))
                                    .child("+2s"),
                            ),
                    )
                })
                .when_some(ic.error.as_ref(), |d, err| {
                    let jid_retry = ic.job_id.clone();
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .bg(Palette::danger_soft())
                            .text_xs()
                            .text_color(Palette::danger())
                            .child(div().flex_1().min_w_0().child(err.clone()))
                            .when_some(jid_retry, |row, jid_retry| {
                                row.child(modal_btn(
                                    "inline-cmp-retry-err",
                                    "Retry",
                                    false,
                                    cx.listener(move |this, _, _, cx| {
                                        this.preview.inline_compare.show_video_player = false;
                                        if this.preview.inline_compare.is_encoding {
                                            this.preview.inline_compare.error = None;
                                            this.start_inline_live_delta_loop(&jid_retry, cx);
                                        } else {
                                            this.fetch_inline_delta_frames(cx);
                                        }
                                        cx.notify();
                                    }),
                                ))
                            }),
                    )
                })
                .child(inline_delta_pane(
                    "inline-pane-orig",
                    "Original",
                    frames.and_then(|f| f.orig_image.clone()),
                    ic.loading,
                    cx.listener(move |this, _, _, cx| {
                        this.open_preview_compare_for_job(&jid_orig, cx);
                    }),
                ))
                .child(inline_delta_pane(
                    "inline-pane-enc",
                    if ic.is_encoding {
                        "Encoded (Live)"
                    } else {
                        "Encoded"
                    },
                    frames.and_then(|f| f.enc_image.clone()),
                    ic.loading,
                    cx.listener(move |this, _, _, cx| {
                        this.open_preview_compare_for_job(&jid_enc, cx);
                    }),
                ))
                .child(inline_delta_pane(
                    "inline-pane-delta",
                    &format!(
                        "Delta ({}× {})",
                        ic.delta_gain as u32,
                        if is_heatmap { "Heatmap" } else { "RGB" }
                    ),
                    frames.and_then(|f| f.delta_image.clone()),
                    ic.loading,
                    cx.listener(move |this, _, _, cx| {
                        this.open_preview_compare_for_job(&jid_delta, cx);
                    }),
                ))
                .child(
                    div()
                        .id("inline-delta-open-win-foot")
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(5.0))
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
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_preview_compare_for_job(&jid_open, cx);
                        }))
                        .child(lucide_icon(
                            IconName::Columns2,
                            12.0,
                            Palette::accent_text(),
                        ))
                        .child("Open Live Delta Window ↗"),
                );
        } else {
            card = card
                .child(self.render_inline_video_player_card(job, cx))
                .child(
                    div()
                        .px(px(8.0))
                        .py(px(6.0))
                        .rounded(px(7.0))
                        .bg(Palette::surface_elevated())
                        .border_1()
                        .border_color(Palette::border())
                        .text_xs()
                        .text_color(Palette::muted())
                        .child(
                            ic.reason.clone().unwrap_or_else(|| {
                                "Encoded & Delta comparison will appear once encoding starts or finishes (if the original video is available)."
                                    .to_string()
                            }),
                        ),
                );
        }

        card.into_any_element()
    }

    pub(super) fn open_preview_compare_for_job(&mut self, job_id: &str, cx: &mut Context<Self>) {
        let Some(job) = self.backend.get_job(job_id).ok().flatten() else {
            self.set_error("Unable to load job details for comparison.");
            cx.notify();
            return;
        };
        self.stop_compare_playback();
        let avail = self.backend.get_job_comparison_availability(job_id).ok();
        let (is_encoding, original_available, encoded_path, dur_secs, avail_reason) =
            if let Some(a) = avail {
                (
                    a.is_encoding,
                    a.original_available,
                    a.encoded_path,
                    if a.duration_secs > 0.0 {
                        a.duration_secs
                    } else {
                        job.probe
                            .as_ref()
                            .and_then(|p| p.format.duration_secs)
                            .unwrap_or(30.0)
                    },
                    a.reason,
                )
            } else {
                let enc = job.staged_path.clone().or_else(|| {
                    if job.status == JobStatus::Completed
                        && std::path::Path::new(&job.destination_path).is_file()
                    {
                        Some(job.destination_path.clone())
                    } else {
                        None
                    }
                });
                let orig_ok = !job.source_path.starts_with("mock://")
                    && std::path::Path::new(&job.source_path).is_file()
                    && (job.status == JobStatus::Encoding
                        || enc.as_deref() != Some(job.source_path.as_str()));
                (
                    job.status == JobStatus::Encoding,
                    orig_ok,
                    enc,
                    job.probe
                        .as_ref()
                        .and_then(|p| p.format.duration_secs)
                        .unwrap_or(30.0),
                    None,
                )
            };

        let init_ts = if dur_secs > 4.0 {
            (dur_secs * 0.25).min(2.0)
        } else {
            0.0
        };
        let keep_viz = self.preview.compare_state.viz_mode;
        let keep_gain = self.preview.compare_state.delta_gain.clamp(4.0, 32.0);
        let keep_loop = self.preview.compare_state.loop_playback;
        let mut cs = PreviewCompareState {
            job_id: Some(job.id.clone()),
            source_path: Some(job.source_path.clone()),
            encoded_path,
            staged_path: job.staged_path.clone(),
            job_status: Some(job.status),
            original_available,
            live_mode: is_encoding,
            live_paused_for_seek: false,
            playing: false,
            loop_playback: keep_loop,
            play_gen: self.preview.compare_state.play_gen.wrapping_add(1),
            expanded_pane: CompareExpandedPane::Split,
            wipe_ratio: 0.5,
            wipe_dragging: Rc::new(Cell::new(false)),
            wipe_stage_bounds: Rc::new(Cell::new(Bounds::default())),
            show_delta: true,
            viz_mode: keep_viz,
            full_res: false,
            zoom_100: false,
            delta_gain: keep_gain,
            timestamp_secs: init_ts,
            max_duration_secs: dur_secs.max(1.0),
            sample_state: self.backend.get_sample_preview_state(),
            frames: None,
            reads: FrameReads::default(),
            loading: false,
            error: None,
            poll_gen: self.preview.compare_state.poll_gen.wrapping_add(1),
            live_session_id: 0,
            seek_gen: 0,
            sample_poll_task: None,
            live_seek_task: None,
            sample_fetch_task: None,
            play_loop_task: None,
            live_loop_task: None,
        };
        if cs.encoded_path.is_none() && !cs.live_mode {
            if let Some(ref s) = cs.sample_state {
                if s.job_id == job.id && s.status == "ready" {
                    cs.encoded_path = s.encoded_sample_path.clone();
                }
            }
        }
        self.preview.compare_state = cs;
        self.sync_compare_sliders(cx);
        self.preview.preview_compare_open = true;

        if self.preview.compare_state.live_mode {
            self.start_live_compare_loop(&job.id, cx);
        } else if self.preview.compare_state.encoded_path.is_some() {
            if self.preview.compare_state.original_available {
                self.fetch_sample_comparison_frames(cx);
            } else {
                self.preview.compare_state.error = avail_reason.or_else(|| {
                    Some(
                        "Original video is no longer available on disk (it may have been moved to Trash or replaced)."
                            .to_string(),
                    )
                });
            }
        } else {
            self.request_or_refresh_sample(&job, cx);
        }
        cx.notify();
    }

    fn stop_compare_playback(&mut self) {
        self.preview.compare_state.play_loop_task = None;
        if self.preview.compare_state.playing {
            self.preview.compare_state.playing = false;
            self.preview.compare_state.play_gen = self.preview.compare_state.play_gen.wrapping_add(1);
            self.backend.set_compare_pair_playing(false);
        }
    }

    fn start_compare_playback(&mut self, cx: &mut Context<Self>) {
        if self.preview.compare_state.live_mode
            || self.preview.compare_state.encoded_path.is_none()
            || !self.preview.compare_state.original_available
        {
            return;
        }
        let play_gen = self.preview.compare_state.play_gen.wrapping_add(1);
        self.preview.compare_state.play_gen = play_gen;
        self.preview.compare_state.playing = true;
        self.preview.compare_state.reads = FrameReads::default();
        self.preview.compare_state.loading = false;
        self.preview.compare_state.error = None;
        self.backend.set_compare_pair_playing(true);

        let backend = self.backend.clone();
        self.preview.compare_state.play_loop_task = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(33))
                .await;
            let (keep_going, full_res, show_delta, delta_gain, viz_mode, src_opt, enc_opt) = this
                .update(cx, |app, _| {
                    (
                        app.preview.preview_compare_open
                            && app.preview.compare_state.playing
                            && !app.preview.compare_state.live_mode
                            && app.preview.compare_state.play_gen == play_gen,
                        app.preview.compare_state.full_res,
                        app.preview.compare_state.show_delta,
                        app.preview.compare_state.delta_gain,
                        app.preview.compare_state.viz_mode,
                        app.preview.compare_state.source_path.clone(),
                        app.preview.compare_state.encoded_path.clone(),
                    )
                })
                .unwrap_or((false, false, true, 4.0, DeltaVizMode::Rgb, None, None));
            if !keep_going {
                backend.set_compare_pair_playing(false);
                break;
            }
            let backend_bg = backend.clone();
            let poll_res = cx
                .background_executor()
                .spawn(async move {
                    backend_bg.poll_compare_pair_playback(
                        full_res, show_delta, delta_gain, viz_mode, false,
                    )
                })
                .await;
            let mut loop_reset = false;
            let continue_loop = this
                .update(cx, |app, cx| {
                    if !app.preview.preview_compare_open
                        || !app.preview.compare_state.playing
                        || app.preview.compare_state.play_gen != play_gen
                    {
                        return false;
                    }
                    match poll_res {
                        Ok(Some((frames, ts, dur, eof))) => {
                            app.preview.compare_state.frames = Some(frames);
                            app.preview.compare_state.timestamp_secs = ts;
                            if dur > 0.0 {
                                app.preview.compare_state.max_duration_secs = dur;
                            }
                            if eof {
                                if app.preview.compare_state.loop_playback {
                                    loop_reset = true;
                                    app.preview.compare_state.timestamp_secs = 0.0;
                                    app.sync_compare_sliders(cx);
                                    cx.notify();
                                    return true;
                                }
                                app.preview.compare_state.playing = false;
                                app.backend.set_compare_pair_playing(false);
                                app.sync_compare_sliders(cx);
                                cx.notify();
                                return false;
                            }
                            app.sync_compare_sliders(cx);
                            cx.notify();
                            true
                        }
                        Ok(None) => true,
                        Err(e) => {
                            app.preview.compare_state.playing = false;
                            app.preview.compare_state.error = Some(e);
                            app.backend.set_compare_pair_playing(false);
                            cx.notify();
                            false
                        }
                    }
                })
                .unwrap_or(false);
            if !continue_loop {
                break;
            }
            if loop_reset {
                if let (Some(src), Some(enc)) = (src_opt, enc_opt) {
                    let backend_bg = backend.clone();
                    let seek_res = cx
                        .background_executor()
                        .spawn(async move {
                            let r = backend_bg.get_sample_comparison_pair(
                                &src, &enc, 0.0, 0.0, full_res, show_delta, delta_gain, viz_mode,
                            );
                            backend_bg.set_compare_pair_playing(true);
                            r
                        })
                        .await;
                    let _ = this.update(cx, |app, cx| {
                        if app.preview.preview_compare_open
                            && app.preview.compare_state.playing
                            && app.preview.compare_state.play_gen == play_gen
                        {
                            if let Ok(frames) = seek_res {
                                app.preview.compare_state.frames = Some(frames);
                                app.preview.compare_state.timestamp_secs = 0.0;
                                app.sync_compare_sliders(cx);
                                cx.notify();
                            }
                        }
                    });
                }
            }
        }));
    }

    fn request_or_refresh_sample(&mut self, job: &JobRecord, cx: &mut Context<Self>) {
        match self
            .backend
            .request_sample_preview(&job.id, Some(self.preview.compare_state.timestamp_secs))
        {
            Ok(st) => {
                self.preview.compare_state.sample_state = Some(st);
                self.start_sample_poll_timer(&job.id, cx);
            }
            Err(err) => {
                self.preview.compare_state.error = Some(err);
            }
        }
    }

    pub(super) fn start_sample_poll_timer(&mut self, job_id: &str, cx: &mut Context<Self>) {
        let jid = job_id.to_string();
        let gen = self.preview.compare_state.poll_gen.wrapping_add(1);
        self.preview.compare_state.poll_gen = gen;
        self.preview.compare_state.reads = FrameReads::default();
        self.preview.compare_state.loading = false;
        let backend = self.backend.clone();
        self.preview.compare_state.sample_poll_task = Some(cx.spawn(async move |this, cx| {
            for _ in 0..240 {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let st_opt = backend.get_sample_preview_state();
                let mut done = false;
                let res = this.update(cx, |app, cx| {
                    if !app.preview.preview_compare_open || app.preview.compare_state.poll_gen != gen {
                        done = true;
                        return;
                    }
                    if let Some(st) = st_opt {
                        if st.job_id == jid {
                            app.preview.compare_state.sample_state = Some(st.clone());
                            if st.status == "ready" {
                                if let Some(enc_p) = st.encoded_sample_path.clone() {
                                    app.preview.compare_state.encoded_path = Some(enc_p);
                                    app.preview.compare_state.source_path = st
                                        .original_sample_path
                                        .clone()
                                        .or(app.preview.compare_state.source_path.clone());
                                    app.preview.compare_state.original_available = true;
                                    app.preview.compare_state.timestamp_secs = 0.0;
                                    app.preview.compare_state.max_duration_secs = st.duration_secs.max(1.0);
                                    app.sync_compare_sliders(cx);
                                    app.fetch_sample_comparison_frames(cx);
                                }
                                done = true;
                            } else if st.status == "failed" {
                                app.preview.compare_state.error = st.error.clone();
                                done = true;
                            }
                            cx.notify();
                        }
                    }
                });
                if res.is_err() || done {
                    break;
                }
            }
        }));
    }

    pub(super) fn close_preview_compare_modal(&mut self, cx: &mut Context<Self>) {
        self.stop_compare_playback();
        self.preview.preview_compare_open = false;
        self.preview.compare_state.sample_poll_task = None;
        self.preview.compare_state.live_seek_task = None;
        self.preview.compare_state.sample_fetch_task = None;
        self.preview.compare_state.play_loop_task = None;
        self.preview.compare_state.live_loop_task = None;
        self.preview.compare_state.reads = FrameReads::default();
        self.preview.compare_state.loading = false;
        self.preview.compare_state.poll_gen = self.preview.compare_state.poll_gen.wrapping_add(1);
        self.preview.compare_state.seek_gen = self.preview.compare_state.seek_gen.wrapping_add(1);
        let sid = self.preview.compare_state.live_session_id;
        self.preview.compare_state.live_session_id = 0;
        if sid != 0 {
            self.backend.stop_live_preview_if_session(sid);
        } else {
            self.backend.stop_live_preview();
        }
        // Immediately destroy dual libmpv instances when the modal closes so
        // no libmpv decoders stay open in the background.
        self.backend.release_compare_decoders();
        cx.notify();
    }

    fn start_live_compare_loop(&mut self, job_id: &str, cx: &mut Context<Self>) {
        if let Err(err) = self.backend.start_live_preview(job_id) {
            self.preview.compare_state.error = Some(err);
            return;
        }
        let session_id = self.backend.current_live_session_id();
        self.preview.compare_state.live_session_id = session_id;
        let gen = self.preview.compare_state.poll_gen.wrapping_add(1);
        self.preview.compare_state.poll_gen = gen;
        self.preview.compare_state.reads = FrameReads::default();
        self.preview.compare_state.loading = false;
        let jid_owned = job_id.to_string();
        let backend = self.backend.clone();
        self.preview.compare_state.live_loop_task = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(350))
                .await;
            let (should_stop, paused_seek, include_delta, delta_gain, viz_mode, read_gen) = this
                .update(cx, |app, _| {
                    (
                        !app.preview.preview_compare_open
                            || !app.preview.compare_state.live_mode
                            || app.preview.compare_state.poll_gen != gen
                            || app.preview.compare_state.live_session_id != session_id,
                        app.preview.compare_state.live_paused_for_seek
                            || app.preview.compare_state.loading,
                        app.preview.compare_state.show_delta,
                        app.preview.compare_state.delta_gain,
                        app.preview.compare_state.viz_mode,
                        app.preview.compare_state.seek_gen,
                    )
                })
                .unwrap_or((true, false, false, 4.0, DeltaVizMode::Rgb, 0));
            if should_stop {
                backend.stop_live_preview_if_session(session_id);
                break;
            }
            if paused_seek {
                continue;
            }
            let backend_bg = backend.clone();
            let bundle = cx
                .background_executor()
                .spawn(async move {
                    backend_bg.get_live_comparison_bundle(include_delta, delta_gain, viz_mode)
                })
                .await;
            let keep = this
                .update(cx, |app, cx| {
                    if !app.preview.preview_compare_open
                        || !app.preview.compare_state.live_mode
                        || app.preview.compare_state.poll_gen != gen
                        || app.preview.compare_state.live_session_id != session_id
                    {
                        return false;
                    }
                    // A seek started while this live poll was decoding.
                    if read_gen != app.preview.compare_state.seek_gen {
                        return true;
                    }
                    let inactive = bundle.info.as_ref().map(|i| !i.active).unwrap_or(false);
                    if inactive {
                        if let Ok(avail) = app.backend.get_job_comparison_availability(&jid_owned) {
                            if !avail.is_encoding && avail.can_compare {
                                app.preview.compare_state.live_mode = false;
                                app.preview.compare_state.live_paused_for_seek = false;
                                app.preview.compare_state.encoded_path = avail.encoded_path;
                                app.preview.compare_state.original_available = avail.original_available;
                                app.fetch_sample_comparison_frames(cx);
                                cx.notify();
                                return false;
                            }
                        }
                    }
                    if !app.preview.compare_state.live_paused_for_seek {
                        if let Some(ts) = bundle.matched_ts_secs {
                            app.preview.compare_state.timestamp_secs = ts;
                            app.sync_compare_sliders(cx);
                        }
                        app.preview.compare_state.frames = Some(bundle);
                        cx.notify();
                    }
                    true
                })
                .unwrap_or(false);
            if !keep {
                backend.stop_live_preview_if_session(session_id);
                break;
            }
        }));
    }

    fn finish_compare_read(&mut self, owner: u64, ticket: u64, cx: &mut Context<Self>) -> bool {
        if !self.preview.preview_compare_open || self.preview.compare_state.poll_gen != owner {
            return false;
        }
        match self.preview.compare_state.reads.finish(ticket) {
            ReadResult::Discard => false,
            ReadResult::Display => self.preview.compare_state.seek_gen == ticket,
            ReadResult::Dispatch(FrameRead::Still) => {
                self.fetch_sample_comparison_frames(cx);
                false
            }
            ReadResult::Dispatch(FrameRead::Live(ts)) => {
                if self.preview.compare_state.live_mode {
                    if let Some(jid) = self.preview.compare_state.job_id.clone() {
                        self.request_live_seek_async(jid, ts, cx);
                    }
                }
                false
            }
        }
    }

    /// Run manual live-preview scrubbing or Resume Live (target_ts = None) off the UI thread.
    /// Discards stale async responses if a newer seek or session superseded this request.
    pub(super) fn request_live_seek_async(
        &mut self,
        job_id: String,
        target_ts: Option<f64>,
        cx: &mut Context<Self>,
    ) {
        self.preview.compare_state.live_paused_for_seek = target_ts.is_some();
        self.preview.compare_state.loading = true;
        self.preview.compare_state.error = None;
        let poll_gen = self.preview.compare_state.poll_gen;
        let session_id = self.preview.compare_state.live_session_id;
        let seek_gen = self.preview.compare_state.seek_gen.wrapping_add(1);
        self.preview.compare_state.seek_gen = seek_gen;
        if !self
            .preview
            .compare_state
            .reads
            .start(seek_gen, FrameRead::Live(target_ts))
        {
            return;
        }
        let include_delta = self.preview.compare_state.show_delta;
        let delta_gain = self.preview.compare_state.delta_gain;
        let viz_mode = self.preview.compare_state.viz_mode;
        let backend = self.backend.clone();
        self.preview.compare_state.live_seek_task = Some(cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    backend.seek_live_preview_for_session(
                        &job_id,
                        session_id,
                        seek_gen,
                        target_ts,
                        include_delta,
                        delta_gain,
                        viz_mode,
                    )
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if !app.finish_compare_read(poll_gen, seek_gen, cx)
                    || !app.preview.compare_state.live_mode
                    || app.preview.compare_state.live_session_id != session_id
                {
                    return;
                }
                app.preview.compare_state.loading = false;
                match res {
                    Ok(bundle) => {
                        app.preview.compare_state.frames = Some(bundle);
                        app.preview.compare_state.error = None;
                    }
                    Err(e) => {
                        app.preview.compare_state.error = Some(e);
                    }
                }
                cx.notify();
            });
        }));
    }

    pub(super) fn fetch_sample_comparison_frames(&mut self, cx: &mut Context<Self>) {
        self.stop_compare_playback();
        let Some(src) = self.preview.compare_state.source_path.clone() else {
            return;
        };
        let Some(enc) = self.preview.compare_state.encoded_path.clone() else {
            return;
        };
        let ts = self.preview.compare_state.timestamp_secs;
        let full_res = self.preview.compare_state.full_res;
        let delta = self.preview.compare_state.show_delta;
        let gain = self.preview.compare_state.delta_gain;
        let viz_mode = self.preview.compare_state.viz_mode;
        let poll_gen = self.preview.compare_state.poll_gen;
        let seek_gen = self.preview.compare_state.seek_gen.wrapping_add(1);
        self.preview.compare_state.seek_gen = seek_gen;
        if !self.preview.compare_state.reads.start(seek_gen, FrameRead::Still) {
            return;
        }
        self.preview.compare_state.loading = true;
        self.preview.compare_state.error = None;
        let backend = self.backend.clone();
        self.preview.compare_state.sample_fetch_task = Some(cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    backend.get_sample_comparison_pair(
                        &src, &enc, ts, ts, full_res, delta, gain, viz_mode,
                    )
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if !app.finish_compare_read(poll_gen, seek_gen, cx) {
                    return;
                }
                app.preview.compare_state.loading = false;
                match res {
                    Ok(frames) => app.preview.compare_state.frames = Some(frames),
                    Err(e) => app.preview.compare_state.error = Some(e),
                }
                cx.notify();
            });
        }));
    }

    pub(super) fn render_preview_compare_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let cs = &self.preview.compare_state;
        let sample_opt = cs
            .sample_state
            .as_ref()
            .filter(|st| cs.job_id.as_deref() == Some(st.job_id.as_str()));
        let frames = cs.frames.as_ref();
        let is_heatmap = cs.viz_mode == DeltaVizMode::Heatmap;
        let is_staged =
            cs.staged_path.is_some() && cs.job_status != Some(JobStatus::Completed);
        let can_play_pair =
            !cs.live_mode && cs.encoded_path.is_some() && cs.original_available;
        let wipe_image = if cs.expanded_pane == CompareExpandedPane::Wipe {
            frames.and_then(|f| match (f.orig_bgra.as_ref(), f.enc_bgra.as_ref()) {
                (Some(orig), Some(enc)) => Some(composite_wipe_bgra(orig, enc, cs.wipe_ratio)),
                _ => None,
            })
        } else {
            None
        };

        modal_backdrop(
            "preview-cmp-backdrop",
            cx.listener(|this, _, _, cx| {
                this.close_preview_compare_modal(cx);
            }),
            div()
                .w(px(1040.0))
                .max_w(relative(0.94))
                .h(px(720.0))
                .max_h(relative(0.90))
                .overflow_hidden()
                .p(px(16.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .rounded(px(12.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::border_strong())
                .shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                // Row 1: Title, metrics, and pinned Close button (never wraps or overflows)
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .min_w_0()
                                .flex_1()
                                .child(lucide_icon(
                                    IconName::Columns2,
                                    16.0,
                                    Palette::accent_text(),
                                ))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::text())
                                        .truncate()
                                        .child(if cs.live_mode {
                                            "Live Delta Window"
                                        } else if is_staged {
                                            "Live Delta Window (Staged Output)"
                                        } else {
                                            "Live Delta Window (Finished Output)"
                                        }),
                                )
                                .when(is_staged, |d| {
                                    d.child(metric_pill("Staged Output (Awaiting Publish)".to_string()))
                                })
                                .when_some(frames.and_then(|f| f.psnr_db), |d, psnr| {
                                    d.child(metric_pill(format!("PSNR {psnr:.1} dB")))
                                })
                                .when_some(frames.and_then(|f| f.mae_pct), |d, mae| {
                                    d.child(metric_pill(format!("Delta MAE {mae:.2}%")))
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .when(is_staged, |d| {
                                    if let Some(jid) = cs.job_id.clone() {
                                        d.child(modal_btn(
                                            "cmp-reveal-staged",
                                            "Reveal Staged",
                                            false,
                                            cx.listener(move |this, _, _, cx| {
                                                if let Err(err) = this.backend.reveal_staged_file(&jid) {
                                                    this.preview.compare_state.error = Some(err);
                                                    cx.notify();
                                                }
                                            }),
                                        ))
                                    } else {
                                        d
                                    }
                                })
                                .child(modal_btn(
                                    "cmp-close",
                                    "Close",
                                    false,
                                    cx.listener(|this, _, _, cx| {
                                        this.close_preview_compare_modal(cx);
                                    }),
                                )),
                        ),
                )
                // Row 2: Delta visualization, gain, layout, zoom, and resolution controls
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(6.0))
                                .child(modal_btn(
                                    "cmp-toggle-delta",
                                    if cs.show_delta {
                                        "Hide Delta"
                                    } else {
                                        "Show Delta"
                                    },
                                    cs.show_delta,
                                    cx.listener(|this, _, _, cx| {
                                        this.preview.compare_state.show_delta =
                                            !this.preview.compare_state.show_delta;
                                        if !this.preview.compare_state.show_delta
                                            && this.preview.compare_state.expanded_pane
                                                == CompareExpandedPane::Delta
                                        {
                                            this.preview.compare_state.expanded_pane =
                                                CompareExpandedPane::Split;
                                        }
                                        if this.preview.compare_state.show_delta {
                                            let gain = this.preview.compare_state.delta_gain;
                                            let viz = this.preview.compare_state.viz_mode;
                                            if let Some(ref mut f) = this.preview.compare_state.frames {
                                                f.recompute_delta(gain, viz);
                                            } else if !this.preview.compare_state.live_mode {
                                                this.fetch_sample_comparison_frames(cx);
                                            }
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .when(cs.show_delta, |d| {
                                    d.child(modal_btn(
                                        "cmp-toggle-viz",
                                        if is_heatmap { "Heatmap" } else { "RGB Diff" },
                                        is_heatmap,
                                        cx.listener(|this, _, _, cx| {
                                            let next = match this.preview.compare_state.viz_mode {
                                                DeltaVizMode::Rgb => DeltaVizMode::Heatmap,
                                                DeltaVizMode::Heatmap => DeltaVizMode::Rgb,
                                            };
                                            this.preview.compare_state.viz_mode = next;
                                            let gain = this.preview.compare_state.delta_gain;
                                            if let Some(ref mut f) = this.preview.compare_state.frames {
                                                f.recompute_delta(gain, next);
                                            }
                                            cx.notify();
                                        }),
                                    ))
                                    .children(
                                        [
                                            (4.0_f64, "4×"),
                                            (8.0, "8×"),
                                            (16.0, "16×"),
                                            (32.0, "32×"),
                                        ]
                                        .into_iter()
                                        .map(|(g, lbl)| {
                                            let active = (cs.delta_gain - g).abs() < 0.1;
                                            modal_btn(
                                                SharedString::from(format!(
                                                    "cmp-gain-{}",
                                                    g as u32
                                                )),
                                                lbl,
                                                active,
                                                cx.listener(move |this, _, _, cx| {
                                                    this.preview.compare_state.delta_gain = g;
                                                    let viz = this.preview.compare_state.viz_mode;
                                                    if let Some(ref mut f) =
                                                        this.preview.compare_state.frames
                                                    {
                                                        f.recompute_delta(g, viz);
                                                    } else if !this.preview.compare_state.live_mode {
                                                        this.fetch_sample_comparison_frames(cx);
                                                    }
                                                    cx.notify();
                                                }),
                                            )
                                        }),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    toolbar_seg_group()
                                        .child(seg_option(
                                            "cmp-layout-split",
                                            "Split",
                                            cs.expanded_pane == CompareExpandedPane::Split,
                                            false,
                                            cx.listener(|this, _, _, cx| {
                                                this.preview.compare_state.expanded_pane =
                                                    CompareExpandedPane::Split;
                                                cx.notify();
                                            }),
                                        ))
                                        .child(seg_option(
                                            "cmp-layout-sbs",
                                            "Side-by-Side",
                                            cs.expanded_pane == CompareExpandedPane::SideBySide,
                                            false,
                                            cx.listener(|this, _, _, cx| {
                                                this.preview.compare_state.expanded_pane =
                                                    CompareExpandedPane::SideBySide;
                                                cx.notify();
                                            }),
                                        ))
                                        .child(seg_option(
                                            "cmp-layout-wipe",
                                            "Wipe",
                                            cs.expanded_pane == CompareExpandedPane::Wipe,
                                            false,
                                            cx.listener(|this, _, _, cx| {
                                                this.preview.compare_state.expanded_pane =
                                                    CompareExpandedPane::Wipe;
                                                cx.notify();
                                            }),
                                        ))
                                        .child(seg_option(
                                            "cmp-layout-orig",
                                            "Orig",
                                            cs.expanded_pane == CompareExpandedPane::Original,
                                            false,
                                            cx.listener(|this, _, _, cx| {
                                                this.preview.compare_state.expanded_pane =
                                                    CompareExpandedPane::Original;
                                                cx.notify();
                                            }),
                                        ))
                                        .child(seg_option(
                                            "cmp-layout-enc",
                                            "Enc",
                                            cs.expanded_pane == CompareExpandedPane::Encoded,
                                            false,
                                            cx.listener(|this, _, _, cx| {
                                                this.preview.compare_state.expanded_pane =
                                                    CompareExpandedPane::Encoded;
                                                cx.notify();
                                            }),
                                        ))
                                        .when(cs.show_delta, |g| {
                                            g.child(seg_option(
                                                "cmp-layout-delta",
                                                "Delta",
                                                cs.expanded_pane == CompareExpandedPane::Delta,
                                                false,
                                                cx.listener(|this, _, _, cx| {
                                                    this.preview.compare_state.expanded_pane =
                                                        CompareExpandedPane::Delta;
                                                    cx.notify();
                                                }),
                                            ))
                                        }),
                                )
                                .child(modal_btn(
                                    "cmp-toggle-zoom",
                                    if cs.zoom_100 {
                                        "Zoom: 100%"
                                    } else {
                                        "Zoom: Fit"
                                    },
                                    cs.zoom_100,
                                    cx.listener(|this, _, _, cx| {
                                        let next = !this.preview.compare_state.zoom_100;
                                        this.preview.compare_state.zoom_100 = next;
                                        if next && !this.preview.compare_state.full_res {
                                            this.preview.compare_state.full_res = true;
                                            if !this.preview.compare_state.live_mode {
                                                this.fetch_sample_comparison_frames(cx);
                                            }
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .child(modal_btn(
                                    "cmp-toggle-full",
                                    if cs.full_res {
                                        "Full Res"
                                    } else {
                                        "Fast Scaled"
                                    },
                                    cs.full_res,
                                    cx.listener(|this, _, _, cx| {
                                        this.preview.compare_state.full_res = !this.preview.compare_state.full_res;
                                        if !this.preview.compare_state.live_mode {
                                            this.fetch_sample_comparison_frames(cx);
                                        }
                                        cx.notify();
                                    }),
                                )),
                        ),
                )
                .when_some(sample_opt, |d, st| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px(px(10.0))
                            .py(px(7.0))
                            .rounded(px(8.0))
                            .bg(Palette::surface_elevated())
                            .border_1()
                            .border_color(Palette::border())
                            .text_xs()
                            .child(div().text_color(Palette::text()).child(format!(
                                "15s Sample Preview: {} ({:.0}%)",
                                st.status, st.progress_pct
                            )))
                            .child(div().text_color(Palette::accent_text()).child(
                                match (st.measured_bytes, st.projected_bytes) {
                                    (Some(m), Some(p)) => format!(
                                        "Sample {} · Projected final {}",
                                        format_bytes_pub(m),
                                        format_bytes_pub(p)
                                    ),
                                    _ => st.waiting_reason.clone().unwrap_or_else(|| {
                                        "Ready when sample finishes".to_string()
                                    }),
                                },
                            )),
                    )
                })
                .when_some(cs.error.as_ref(), |d, err| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(7.0))
                            .bg(Palette::danger_soft())
                            .text_xs()
                            .text_color(Palette::danger())
                            .child(div().flex_1().min_w_0().child(err.clone()))
                            .child(modal_btn(
                                "cmp-retry-err",
                                "Retry",
                                false,
                                cx.listener(|this, _, _, cx| {
                                    if let Some(jid) = this.preview.compare_state.job_id.clone() {
                                        if this.preview.compare_state.live_mode {
                                            this.open_preview_compare_for_job(&jid, cx);
                                        } else {
                                            this.fetch_sample_comparison_frames(cx);
                                        }
                                    }
                                    cx.notify();
                                }),
                            )),
                    )
                })
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .overflow_hidden()
                        .gap(px(10.0))
                        .when(cs.expanded_pane == CompareExpandedPane::Wipe, |d| {
                            d.child(self.render_compare_wipe_pane(wipe_image, cs, cx))
                        })
                        .when(
                            matches!(
                                cs.expanded_pane,
                                CompareExpandedPane::Split
                                    | CompareExpandedPane::SideBySide
                                    | CompareExpandedPane::Original
                            ),
                            |d| {
                                d.child(frame_pane(
                                    "cmp-pane-orig",
                                    "Original Source",
                                    frames.and_then(|f| f.orig_image.clone()),
                                    cs.loading,
                                    cs.zoom_100,
                                ))
                            },
                        )
                        .when(
                            matches!(
                                cs.expanded_pane,
                                CompareExpandedPane::Split
                                    | CompareExpandedPane::SideBySide
                                    | CompareExpandedPane::Encoded
                            ),
                            |d| {
                                d.child(frame_pane(
                                    "cmp-pane-enc",
                                    if is_staged {
                                        "Encoded (Staged)"
                                    } else {
                                        "Encoded Output"
                                    },
                                    frames.and_then(|f| f.enc_image.clone()),
                                    cs.loading,
                                    cs.zoom_100,
                                ))
                            },
                        )
                        .when(
                            cs.show_delta
                                && matches!(
                                    cs.expanded_pane,
                                    CompareExpandedPane::Split | CompareExpandedPane::Delta
                                ),
                            |d| {
                                d.child(frame_pane(
                                    "cmp-pane-delta",
                                    if is_heatmap {
                                        "Delta Heatmap"
                                    } else {
                                        "Amplified Visual Delta"
                                    },
                                    frames.and_then(|f| f.delta_image.clone()),
                                    cs.loading,
                                    cs.zoom_100,
                                ))
                            },
                        ),
                )

                // Continuous draggable timeline progress bar
                .child(
                    div()
                        .flex_shrink_0()
                        .w_full()
                        .child(self.preview.compare_seek_slider.clone()),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(div().text_xs().text_color(Palette::muted()).child(format!(
                            "Timestamp: {} / {}{}",
                            format_duration_pub(Some(cs.timestamp_secs)),
                            format_duration_pub(Some(cs.max_duration_secs)),
                            if cs.live_mode && cs.live_paused_for_seek {
                                " · Paused (Manual Seek)"
                            } else if cs.playing {
                                " · Playing (Synced)"
                            } else {
                                ""
                            }
                        )))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .when(can_play_pair, |d| {
                                    d.child(modal_btn(
                                        "cmp-play-pause",
                                        if cs.playing { "Pause" } else { "Play" },
                                        cs.playing,
                                        cx.listener(|this, _, _, cx| {
                                            if this.preview.compare_state.playing {
                                                this.stop_compare_playback();
                                            } else {
                                                this.start_compare_playback(cx);
                                            }
                                            cx.notify();
                                        }),
                                    ))
                                    .child(modal_btn(
                                        "cmp-loop-toggle",
                                        if cs.loop_playback { "Loop: On" } else { "Loop: Off" },
                                        cs.loop_playback,
                                        cx.listener(|this, _, _, cx| {
                                            this.preview.compare_state.loop_playback =
                                                !this.preview.compare_state.loop_playback;
                                            cx.notify();
                                        }),
                                    ))
                                })
                                .when(cs.live_mode && cs.live_paused_for_seek, |d| {
                                    d.child(modal_btn(
                                        "cmp-resume-live",
                                        "Resume Live",
                                        true,
                                        cx.listener(|this, _, _, cx| {
                                            if let Some(jid) = this.preview.compare_state.job_id.clone() {
                                                this.request_live_seek_async(jid, None, cx);
                                            }
                                            cx.notify();
                                        }),
                                    ))
                                })
                                .child(modal_btn(
                                    "cmp-seek-prev",
                                    "−2s",
                                    false,
                                    cx.listener(|this, _, _, cx| {
                                        let next =
                                            (this.preview.compare_state.timestamp_secs - 2.0).max(0.0);
                                        this.preview.compare_state.timestamp_secs = next;
                                        this.sync_compare_sliders(cx);
                                        if this.preview.compare_state.live_mode {
                                            if let Some(jid) = this.preview.compare_state.job_id.clone() {
                                                this.request_live_seek_async(jid, Some(next), cx);
                                            }
                                        } else {
                                            this.fetch_sample_comparison_frames(cx);
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .child(modal_btn(
                                    "cmp-seek-next",
                                    "+2s",
                                    false,
                                    cx.listener(|this, _, _, cx| {
                                        let next = (this.preview.compare_state.timestamp_secs + 2.0)
                                            .min(this.preview.compare_state.max_duration_secs);
                                        this.preview.compare_state.timestamp_secs = next;
                                        this.sync_compare_sliders(cx);
                                        if this.preview.compare_state.live_mode {
                                            if let Some(jid) = this.preview.compare_state.job_id.clone() {
                                                this.request_live_seek_async(jid, Some(next), cx);
                                            }
                                        } else {
                                            this.fetch_sample_comparison_frames(cx);
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .when(!cs.live_mode && cs.encoded_path.is_none(), |d| {
                                    d.child(modal_btn(
                                        "cmp-rerun-sample",
                                        "Generate 15s Sample Here",
                                        true,
                                        cx.listener(|this, _, _, cx| {
                                            if let Some(jid) = this.preview.compare_state.job_id.clone() {
                                                if let Some(job) =
                                                    this.backend.get_job(&jid).ok().flatten()
                                                {
                                                    this.request_or_refresh_sample(&job, cx);
                                                    cx.notify();
                                                }
                                            }
                                        }),
                                    ))
                                }),
                        ),
                ),
        )
    }

    fn render_compare_wipe_pane(
        &self,
        wipe_image: Option<std::sync::Arc<RenderImage>>,
        cs: &PreviewCompareState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let ratio = cs.wipe_ratio.clamp(WIPE_MIN_RATIO, WIPE_MAX_RATIO);
        let bounds_cell = cs.wipe_stage_bounds.clone();
        let dragging_cell = cs.wipe_dragging.clone();
        let entity_handle = cx.entity().clone();
        let (nat_w, nat_h) = wipe_image
            .as_ref()
            .map(|rimg| {
                let sz = rimg.size(0);
                (sz.width.0.max(1) as f32, sz.height.0.max(1) as f32)
            })
            .unwrap_or((0.0, 0.0));
        let stage_bounds = bounds_cell.get();
        let stage_w: f32 = stage_bounds.size.width.into();
        let stage_h: f32 = stage_bounds.size.height.into();
        let divider_left: Option<Pixels> = if cs.zoom_100 && nat_w > 0.0 {
            Some(px((nat_w * ratio as f32 - 1.0).max(0.0)))
        } else if stage_w > 0.0 {
            let (offset_x, rendered_w) =
                contained_image_x_span(stage_w, stage_h, nat_w, nat_h, false);
            Some(px((offset_x + rendered_w * ratio as f32 - 1.0).max(0.0)))
        } else {
            None
        };

        let bounds_for_canvas = bounds_cell.clone();
        let drag_for_canvas = dragging_cell.clone();
        let ent_for_canvas = entity_handle.clone();
        let drag_tracker = canvas(
            move |bounds, _window, _cx| {
                bounds_for_canvas.set(bounds);
            },
            move |_bounds, (), window, _cx| {
                let drag_move = drag_for_canvas.clone();
                let ent_move = ent_for_canvas.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _window, cx| {
                    if phase == DispatchPhase::Bubble && drag_move.get() {
                        if ev.pressed_button == Some(MouseButton::Left) {
                            let mx = ev.position.x;
                            let _ = ent_move.update(cx, |app, cx| {
                                app.update_compare_wipe_from_x(mx, cx);
                            });
                        } else {
                            drag_move.set(false);
                        }
                    }
                });
                let drag_up = drag_for_canvas.clone();
                window.on_mouse_event(move |_ev: &MouseUpEvent, phase, _window, _cx| {
                    if phase == DispatchPhase::Bubble && drag_up.get() {
                        drag_up.set(false);
                    }
                });
            },
        )
        .size_full();

        let divider_overlay = {
            let mut line = div()
                .absolute()
                .top_0()
                .bottom_0()
                .w(px(2.0))
                .bg(rgba(0xFFFFFFEE))
                .shadow_md();
            line = if let Some(lx) = divider_left {
                line.left(lx)
            } else {
                line.left(relative(ratio as f32))
            };
            line.child(
                div()
                    .absolute()
                    .top(relative(0.5))
                    .left(px(-13.0))
                    .mt(px(-14.0))
                    .w(px(28.0))
                    .h(px(28.0))
                    .rounded_full()
                    .bg(rgba(0x0F172AE0))
                    .border_1()
                    .border_color(rgba(0xFFFFFFEE))
                    .shadow_md()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(0xFFFFFF))
                    .child("↔"),
            )
        };

        let drag_down = dragging_cell.clone();
        let loading = cs.loading;

        div()
            .flex()
            .flex_col()
            .flex_1()
            .h_full()
            .min_w_0()
            .min_h_0()
            .rounded(px(9.0))
            .bg(Palette::canvas())
            .border_1()
            .border_color(Palette::border())
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .px(px(10.0))
                    .py(px(6.0))
                    .bg(Palette::surface_elevated())
                    .border_b_1()
                    .border_color(Palette::border())
                    .text_xs()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Palette::text())
                            .child("Split Wipe (Original ◀ | ▶ Encoded)"),
                    )
                    .child(
                        div()
                            .text_color(Palette::muted())
                            .child(format!("{:.0}% · Drag on image to wipe", ratio * 100.0)),
                    ),
            )
            .child(if cs.zoom_100 {
                div()
                    .id("cmp-pane-wipe")
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .p(px(6.0))
                    .when_some(wipe_image, |d, rimg| {
                        d.child(
                            div()
                                .relative()
                                .w(px(nat_w))
                                .h(px(nat_h))
                                .cursor_col_resize()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, ev: &MouseDownEvent, _window, cx| {
                                        drag_down.set(true);
                                        cx.stop_propagation();
                                        this.update_compare_wipe_from_x(ev.position.x, cx);
                                    }),
                                )
                                .child(img(rimg).w(px(nat_w)).h(px(nat_h)))
                                .child(divider_overlay)
                                .child(div().absolute().inset_0().child(drag_tracker)),
                        )
                    })
                    .when(loading, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(8.0))
                                .left(px(8.0))
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded_full()
                                .bg(rgba(0x000000A8))
                                .border_1()
                                .border_color(rgba(0xFFFFFF2E))
                                .text_xs()
                                .text_color(rgb(0xE4E4E7))
                                .child("Decoding frame…"),
                        )
                    })
                    .overflow_scrollbar()
                    .into_any_element()
            } else {
                let has_image = wipe_image.is_some();
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .p(px(6.0))
                    .child(
                        div()
                            .relative()
                            .flex()
                            .size_full()
                            .items_center()
                            .justify_center()
                            .cursor_col_resize()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &MouseDownEvent, _window, cx| {
                                    drag_down.set(true);
                                    cx.stop_propagation();
                                    this.update_compare_wipe_from_x(ev.position.x, cx);
                                }),
                            )
                            .when_some(wipe_image, |d, rimg| {
                                d.child(
                                    img(rimg)
                                        .w_full()
                                        .h_full()
                                        .max_w_full()
                                        .max_h_full()
                                        .object_fit(ObjectFit::Contain),
                                )
                            })
                            .when(has_image, |d| d.child(divider_overlay))
                            .child(div().absolute().inset_0().child(drag_tracker)),
                    )
                    .when(loading, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(8.0))
                                .left(px(8.0))
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded_full()
                                .bg(rgba(0x000000A8))
                                .border_1()
                                .border_color(rgba(0xFFFFFF2E))
                                .text_xs()
                                .text_color(rgb(0xE4E4E7))
                                .child("Decoding frame…"),
                        )
                    })
                    .into_any_element()
            })
    }
}

fn frame_pane(
    id: &'static str,
    title: &'static str,
    image_opt: Option<std::sync::Arc<RenderImage>>,
    loading: bool,
    zoom_100: bool,
) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .h_full()
        .min_w_0()
        .min_h_0()
        .rounded(px(9.0))
        .bg(Palette::canvas())
        .border_1()
        .border_color(Palette::border())
        .overflow_hidden()
        .child(
            div()
                .flex_shrink_0()
                .px(px(10.0))
                .py(px(6.0))
                .bg(Palette::surface_elevated())
                .border_b_1()
                .border_color(Palette::border())
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(Palette::text())
                .child(title),
        )
        .child(if zoom_100 {
            div()
                .id(id)
                .relative()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .p(px(6.0))
                .when_some(image_opt, |d, rimg| {
                    let sz = rimg.size(0);
                    let nat_w = sz.width.0.max(1) as f32;
                    let nat_h = sz.height.0.max(1) as f32;
                    d.child(img(rimg).w(px(nat_w)).h(px(nat_h)))
                })
                .when(loading, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(8.0))
                            .left(px(8.0))
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded_full()
                            .bg(rgba(0x000000A8))
                            .border_1()
                            .border_color(rgba(0xFFFFFF2E))
                            .text_xs()
                            .text_color(rgb(0xE4E4E7))
                            .child("Decoding frame…"),
                    )
                })
                .overflow_scrollbar()
                .into_any_element()
        } else {
            div()
                .relative()
                .flex()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .overflow_hidden()
                .items_center()
                .justify_center()
                .p(px(6.0))
                .when_some(image_opt, |d, rimg| {
                    d.child(
                        img(rimg)
                            .w_full()
                            .h_full()
                            .max_w_full()
                            .max_h_full()
                            .object_fit(ObjectFit::Contain),
                    )
                })
                .when(loading, |d| {
                    d.child(
                        div()
                            .absolute()
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded_full()
                            .bg(rgba(0x000000A8))
                            .border_1()
                            .border_color(rgba(0xFFFFFF2E))
                            .text_xs()
                            .text_color(rgb(0xE4E4E7))
                            .child("Decoding frame…"),
                    )
                })
                .into_any_element()
        })
}

fn inline_delta_pane(
    id: &'static str,
    title: &str,
    image_opt: Option<std::sync::Arc<RenderImage>>,
    loading: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .flex_col()
        .rounded(px(8.0))
        .bg(Palette::canvas())
        .border_1()
        .border_color(Palette::border())
        .hover(|s| s.border_color(Palette::accent_border()))
        .overflow_hidden()
        .cursor_pointer()
        .on_click(on_click)
        .child(
            div()
                .px(px(8.0))
                .py(px(4.0))
                .bg(Palette::surface_elevated())
                .border_b_1()
                .border_color(Palette::border())
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(Palette::text())
                .child(title.to_string()),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .h(px(124.0))
                .bg(rgb(0x0B0C10))
                .when_some(image_opt, |d, rimg| {
                    d.child(img(rimg).w_full().h_full().object_fit(ObjectFit::Contain))
                })
                .when(loading, |d| {
                    d.child(
                        div()
                            .text_size(px(10.5))
                            .text_color(Palette::muted())
                            .child("Decoding…"),
                    )
                }),
        )
}

#[cfg(test)]
mod frame_read_tests {
    use super::{FrameRead, FrameReads, ReadResult};

    #[test]
    fn comparison_frame_reads_bound_bursts_and_replay_only_the_latest_intent() {
        let mut reads = FrameReads::default();
        assert!(reads.start(1, FrameRead::Still));
        for n in 2..=60 {
            assert!(!reads.start(n, FrameRead::Live(Some(n as f64))));
        }
        assert_eq!(
            reads.finish(1),
            ReadResult::Dispatch(FrameRead::Live(Some(60.0)))
        );
        assert!(reads.start(61, FrameRead::Live(Some(60.0))));
        // A duplicate callback cannot steal the current result or queued resume.
        assert!(!reads.start(62, FrameRead::Live(None)));
        assert_eq!(reads.finish(1), ReadResult::Discard);
        assert_eq!(reads.finish(61), ReadResult::Dispatch(FrameRead::Live(None)));
        assert!(reads.start(63, FrameRead::Live(None)));
        assert_eq!(reads.finish(63), ReadResult::Display);
    }

    #[test]
    fn comparison_frame_reads_reset_drops_stale_work_and_allows_new_session() {
        let mut reads = FrameReads::default();
        assert!(reads.start(1, FrameRead::Still));
        assert!(!reads.start(2, FrameRead::Still));
        reads = FrameReads::default();
        assert_eq!(reads.finish(1), ReadResult::Discard);
        assert!(reads.start(3, FrameRead::Still));
        assert_eq!(reads.finish(1), ReadResult::Discard);
        assert_eq!(reads.finish(3), ReadResult::Display);
    }
}

#[cfg(test)]
mod wipe_geometry_tests {
    use super::{contained_image_x_span, wipe_ratio_from_pointer_x};

    #[test]
    fn contained_image_x_span_handles_landscape_portrait_and_zoom() {
        // 16:9 image inside 800x450 stage fills full width.
        let (ox, rw) = contained_image_x_span(800.0, 450.0, 1920.0, 1080.0, false);
        assert!((ox - 0.0).abs() < 1e-3);
        assert!((rw - 800.0).abs() < 1e-3);

        // Portrait 9:16 image inside 800x400 stage is pillarboxed to width 225 centered at x=287.5.
        let (ox, rw) = contained_image_x_span(800.0, 400.0, 900.0, 1600.0, false);
        assert!((rw - 225.0).abs() < 1e-3);
        assert!((ox - 287.5).abs() < 1e-3);

        // Zoom 100% uses natural image width with zero offset.
        let (ox, rw) = contained_image_x_span(800.0, 400.0, 1920.0, 1080.0, true);
        assert!((ox - 0.0).abs() < 1e-3);
        assert!((rw - 1920.0).abs() < 1e-3);
    }

    #[test]
    fn wipe_ratio_from_pointer_x_maps_pillarboxed_edges_and_clamps() {
        // Stage origin=100, size=800x400, portrait image 900x1600 -> rendered x in [387.5, 612.5].
        let mid = wipe_ratio_from_pointer_x(500.0, 100.0, 800.0, 400.0, 900.0, 1600.0, false);
        assert!((mid - 0.5).abs() < 1e-4);

        let left_clamp = wipe_ratio_from_pointer_x(100.0, 100.0, 800.0, 400.0, 900.0, 1600.0, false);
        assert!((left_clamp - 0.02).abs() < 1e-6);

        let right_clamp = wipe_ratio_from_pointer_x(900.0, 100.0, 800.0, 400.0, 900.0, 1600.0, false);
        assert!((right_clamp - 0.98).abs() < 1e-6);
    }
}
