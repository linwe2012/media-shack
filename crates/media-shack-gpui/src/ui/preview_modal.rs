use super::app_shell::{format_bytes_pub, format_duration_pub, lucide_icon, MediaShackApp};
use crate::backend_ext::DecodedComparisonFrames;
use crate::models::{JobRecord, JobStatus, SamplePreviewState};
use crate::ui::palette::{modal_backdrop, modal_btn};
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CompareExpandedPane {
    #[default]
    Split,
    Original,
    Encoded,
    Delta,
}

#[derive(Debug, Clone, Default)]
pub struct PreviewCompareState {
    pub job_id: Option<String>,
    pub source_path: Option<String>,
    pub encoded_path: Option<String>,
    pub live_mode: bool,
    pub live_paused_for_seek: bool,
    pub expanded_pane: CompareExpandedPane,
    pub show_delta: bool,
    pub full_res: bool,
    pub delta_gain: f64,
    pub timestamp_secs: f64,
    pub max_duration_secs: f64,
    pub sample_state: Option<SamplePreviewState>,
    pub frames: Option<DecodedComparisonFrames>,
    pub loading: bool,
    pub error: Option<String>,
    pub poll_gen: u64,
    pub live_session_id: u64,
    pub seek_gen: u64,
}

impl MediaShackApp {
    pub(super) fn open_preview_compare_for_job(&mut self, job_id: &str, cx: &mut Context<Self>) {
        let Some(job) = self.backend.get_job(job_id).ok().flatten() else {
            self.set_error("Unable to load job details for comparison.");
            cx.notify();
            return;
        };
        let mut cs = PreviewCompareState {
            job_id: Some(job.id.clone()),
            source_path: Some(job.source_path.clone()),
            encoded_path: job
                .staged_path
                .clone()
                .or_else(|| {
                    if job.status == JobStatus::Completed && std::path::Path::new(&job.destination_path).is_file() {
                        Some(job.destination_path.clone())
                    } else {
                        None
                    }
                }),
            live_mode: job.status == JobStatus::Encoding,
            live_paused_for_seek: false,
            expanded_pane: CompareExpandedPane::Split,
            show_delta: true,
            full_res: false,
            delta_gain: 4.0,
            timestamp_secs: 2.0,
            max_duration_secs: job
                .probe
                .as_ref()
                .and_then(|p| p.format.duration_secs)
                .unwrap_or(30.0)
                .max(1.0),
            sample_state: self.backend.get_sample_preview_state(),
            frames: None,
            loading: false,
            error: None,
            poll_gen: self.compare_state.poll_gen.wrapping_add(1),
            live_session_id: 0,
            seek_gen: 0,
        };
        if cs.encoded_path.is_none() {
            if let Some(ref s) = cs.sample_state {
                if s.job_id == job.id && s.status == "ready" {
                    cs.encoded_path = s.encoded_sample_path.clone();
                }
            }
        }
        self.compare_state = cs;
        self.preview_compare_open = true;

        if self.compare_state.live_mode {
            self.start_live_compare_loop(&job.id, cx);
        } else if self.compare_state.encoded_path.is_some() {
            self.fetch_sample_comparison_frames(cx);
        } else {
            self.request_or_refresh_sample(&job, cx);
        }
        cx.notify();
    }

    fn request_or_refresh_sample(&mut self, job: &JobRecord, cx: &mut Context<Self>) {
        match self
            .backend
            .request_sample_preview(&job.id, Some(self.compare_state.timestamp_secs))
        {
            Ok(st) => {
                self.compare_state.sample_state = Some(st);
                self.start_sample_poll_timer(&job.id, cx);
            }
            Err(err) => {
                self.compare_state.error = Some(err);
            }
        }
    }

    pub(super) fn start_sample_poll_timer(&mut self, job_id: &str, cx: &mut Context<Self>) {
        let jid = job_id.to_string();
        let gen = self.compare_state.poll_gen.wrapping_add(1);
        self.compare_state.poll_gen = gen;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            for _ in 0..240 {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let st_opt = backend.get_sample_preview_state();
                let mut done = false;
                let res = this.update(cx, |app, cx| {
                    if !app.preview_compare_open || app.compare_state.poll_gen != gen {
                        done = true;
                        return;
                    }
                    if let Some(st) = st_opt {
                        if st.job_id == jid {
                            app.compare_state.sample_state = Some(st.clone());
                            if st.status == "ready" {
                                if let Some(enc_p) = st.encoded_sample_path.clone() {
                                    app.compare_state.encoded_path = Some(enc_p);
                                    app.compare_state.source_path = st
                                        .original_sample_path
                                        .clone()
                                        .or(app.compare_state.source_path.clone());
                                    app.compare_state.timestamp_secs = 0.0;
                                    app.compare_state.max_duration_secs = st.duration_secs.max(1.0);
                                    app.fetch_sample_comparison_frames(cx);
                                }
                                done = true;
                            } else if st.status == "failed" {
                                app.compare_state.error = st.error.clone();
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
        })
        .detach();
    }

    pub(super) fn close_preview_compare_modal(&mut self, cx: &mut Context<Self>) {
        self.preview_compare_open = false;
        self.compare_state.poll_gen = self.compare_state.poll_gen.wrapping_add(1);
        self.compare_state.seek_gen = self.compare_state.seek_gen.wrapping_add(1);
        let sid = self.compare_state.live_session_id;
        self.compare_state.live_session_id = 0;
        if sid != 0 {
            self.backend.stop_live_preview_if_session(sid);
        } else {
            self.backend.stop_live_preview();
        }
        cx.notify();
    }

    fn start_live_compare_loop(&mut self, job_id: &str, cx: &mut Context<Self>) {
        if let Err(err) = self.backend.start_live_preview(job_id) {
            self.compare_state.error = Some(err);
            return;
        }
        let session_id = self.backend.current_live_session_id();
        self.compare_state.live_session_id = session_id;
        let gen = self.compare_state.poll_gen.wrapping_add(1);
        self.compare_state.poll_gen = gen;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(350))
                .await;
            let (should_stop, paused_seek, include_delta, delta_gain) = this
                .update(cx, |app, _| {
                    (
                        !app.preview_compare_open
                            || !app.compare_state.live_mode
                            || app.compare_state.poll_gen != gen
                            || app.compare_state.live_session_id != session_id,
                        app.compare_state.live_paused_for_seek,
                        app.compare_state.show_delta,
                        app.compare_state.delta_gain,
                    )
                })
                .unwrap_or((true, false, false, 4.0));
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
                .spawn(async move { backend_bg.get_live_comparison_bundle(include_delta, delta_gain) })
                .await;
            let keep = this
                .update(cx, |app, cx| {
                    if !app.preview_compare_open
                        || !app.compare_state.live_mode
                        || app.compare_state.poll_gen != gen
                        || app.compare_state.live_session_id != session_id
                    {
                        return false;
                    }
                    if !app.compare_state.live_paused_for_seek {
                        app.compare_state.frames = Some(bundle);
                        cx.notify();
                    }
                    true
                })
                .unwrap_or(false);
            if !keep {
                backend.stop_live_preview_if_session(session_id);
                break;
            }
        })
        .detach();
    }

    /// Run manual live-preview scrubbing or Resume Live (target_ts = None) off the UI thread.
    /// Discards stale async responses if a newer seek or session superseded this request.
    fn request_live_seek_async(
        &mut self,
        job_id: String,
        target_ts: Option<f64>,
        cx: &mut Context<Self>,
    ) {
        self.compare_state.live_paused_for_seek = target_ts.is_some();
        self.compare_state.loading = true;
        self.compare_state.error = None;
        let poll_gen = self.compare_state.poll_gen;
        let session_id = self.compare_state.live_session_id;
        let seek_gen = self.compare_state.seek_gen.wrapping_add(1);
        self.compare_state.seek_gen = seek_gen;
        let include_delta = self.compare_state.show_delta;
        let delta_gain = self.compare_state.delta_gain;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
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
                    )
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if !app.preview_compare_open
                    || !app.compare_state.live_mode
                    || app.compare_state.poll_gen != poll_gen
                    || app.compare_state.live_session_id != session_id
                    || app.compare_state.seek_gen != seek_gen
                {
                    return;
                }
                app.compare_state.loading = false;
                match res {
                    Ok(bundle) => {
                        app.compare_state.frames = Some(bundle);
                        app.compare_state.error = None;
                    }
                    Err(e) => {
                        app.compare_state.error = Some(e);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn fetch_sample_comparison_frames(&mut self, cx: &mut Context<Self>) {
        let Some(src) = self.compare_state.source_path.clone() else {
            return;
        };
        let Some(enc) = self.compare_state.encoded_path.clone() else {
            return;
        };
        let ts = self.compare_state.timestamp_secs;
        let full_res = self.compare_state.full_res;
        let delta = self.compare_state.show_delta;
        let gain = self.compare_state.delta_gain;
        let poll_gen = self.compare_state.poll_gen;
        let seek_gen = self.compare_state.seek_gen.wrapping_add(1);
        self.compare_state.seek_gen = seek_gen;
        self.compare_state.loading = true;
        self.compare_state.error = None;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    backend.get_sample_comparison_pair(&src, &enc, ts, ts, full_res, delta, gain)
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if !app.preview_compare_open
                    || app.compare_state.poll_gen != poll_gen
                    || app.compare_state.seek_gen != seek_gen
                {
                    return;
                }
                app.compare_state.loading = false;
                match res {
                    Ok(frames) => app.compare_state.frames = Some(frames),
                    Err(e) => app.compare_state.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_preview_compare_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let cs = &self.compare_state;
        let sample_opt = cs.sample_state.as_ref();
        let frames = cs.frames.as_ref();

        modal_backdrop(
            "preview-cmp-backdrop",
            cx.listener(|this, _, _, cx| {
                this.close_preview_compare_modal(cx);
            }),
            div()
                .w(px(960.0))
                .max_w(px(1100.0))
                .max_h(px(720.0))
                .p(px(16.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .rounded(px(12.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::border_strong())
                .shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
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
                                .child(lucide_icon(IconName::Columns2, 16.0, Palette::accent_text()))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::text())
                                        .child(if cs.live_mode {
                                            "Live Mid-Encode Visual Comparison"
                                        } else {
                                            "Original vs Encoded Comparison & Delta"
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .when_some(frames.and_then(|f| f.psnr_db), |d, psnr| {
                                    d.child(metric_pill(format!("PSNR {psnr:.1} dB")))
                                })
                                .when_some(frames.and_then(|f| f.mae_pct), |d, mae| {
                                    d.child(metric_pill(format!("Delta MAE {mae:.2}%")))
                                })
                                .child(modal_btn(
                                    "cmp-toggle-delta",
                                    if cs.show_delta { "Hide Delta" } else { "Show Delta" },
                                    cs.show_delta,
                                    cx.listener(|this, _, _, cx| {
                                        this.compare_state.show_delta = !this.compare_state.show_delta;
                                        if !this.compare_state.live_mode {
                                            this.fetch_sample_comparison_frames(cx);
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .when(cs.show_delta, |d| {
                                    d.children([(4.0_f64, "4×"), (8.0, "8×"), (16.0, "16×")].into_iter().map(|(g, lbl)| {
                                        let active = (cs.delta_gain - g).abs() < 0.1;
                                        modal_btn(
                                            SharedString::from(format!("cmp-gain-{}", g as u32)),
                                            lbl,
                                            active,
                                            cx.listener(move |this, _, _, cx| {
                                                this.compare_state.delta_gain = g;
                                                if !this.compare_state.live_mode {
                                                    this.fetch_sample_comparison_frames(cx);
                                                }
                                                cx.notify();
                                            }),
                                        )
                                    }))
                                })
                                .child(modal_btn(
                                    "cmp-toggle-expand",
                                    match cs.expanded_pane {
                                        CompareExpandedPane::Split => "Layout: Split",
                                        CompareExpandedPane::Original => "Expand: Original",
                                        CompareExpandedPane::Encoded => "Expand: Encoded",
                                        CompareExpandedPane::Delta => "Expand: Delta",
                                    },
                                    cs.expanded_pane != CompareExpandedPane::Split,
                                    cx.listener(|this, _, _, cx| {
                                        this.compare_state.expanded_pane = match this.compare_state.expanded_pane {
                                            CompareExpandedPane::Split => CompareExpandedPane::Original,
                                            CompareExpandedPane::Original => CompareExpandedPane::Encoded,
                                            CompareExpandedPane::Encoded => {
                                                if this.compare_state.show_delta {
                                                    CompareExpandedPane::Delta
                                                } else {
                                                    CompareExpandedPane::Split
                                                }
                                            }
                                            CompareExpandedPane::Delta => CompareExpandedPane::Split,
                                        };
                                        cx.notify();
                                    }),
                                ))
                                .child(modal_btn(
                                    "cmp-toggle-full",
                                    if cs.full_res { "Full Res" } else { "Fast Scaled" },
                                    cs.full_res,
                                    cx.listener(|this, _, _, cx| {
                                        this.compare_state.full_res = !this.compare_state.full_res;
                                        if !this.compare_state.live_mode {
                                            this.fetch_sample_comparison_frames(cx);
                                        }
                                        cx.notify();
                                    }),
                                ))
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
                                    _ => st
                                        .waiting_reason
                                        .clone()
                                        .unwrap_or_else(|| "Ready when sample finishes".to_string()),
                                },
                            )),
                    )
                })
                .when_some(cs.error.as_ref(), |d, err| {
                    d.child(
                        div()
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(7.0))
                            .bg(Palette::danger_soft())
                            .text_xs()
                            .text_color(Palette::danger())
                            .child(err.clone()),
                    )
                })
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_h(px(340.0))
                        .gap(px(10.0))
                        .when(
                            matches!(cs.expanded_pane, CompareExpandedPane::Split | CompareExpandedPane::Original),
                            |d| {
                                d.child(frame_pane(
                                    "Original Source",
                                    frames.and_then(|f| f.orig_image.clone()),
                                    cs.loading,
                                ))
                            },
                        )
                        .when(
                            matches!(cs.expanded_pane, CompareExpandedPane::Split | CompareExpandedPane::Encoded),
                            |d| {
                                d.child(frame_pane(
                                    "Encoded Output",
                                    frames.and_then(|f| f.enc_image.clone()),
                                    cs.loading,
                                ))
                            },
                        )
                        .when(
                            cs.show_delta && matches!(cs.expanded_pane, CompareExpandedPane::Split | CompareExpandedPane::Delta),
                            |d| {
                                d.child(frame_pane(
                                    "Amplified Visual Delta",
                                    frames.and_then(|f| f.delta_image.clone()),
                                    cs.loading,
                                ))
                            },
                        ),
                )
                // Timeline scrubber bar (20 clickable segments)
                .child({
                    let max_d = cs.max_duration_secs.max(1.0);
                    let cur_ratio = (cs.timestamp_secs / max_d).clamp(0.0, 1.0);
                    let active_seg = (cur_ratio * 20.0).floor() as usize;
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.0))
                        .h(px(14.0))
                        .px(px(2.0))
                        .rounded(px(6.0))
                        .bg(Palette::canvas())
                        .border_1()
                        .border_color(Palette::border())
                        .children((0..20usize).map(|seg| {
                            let frac = (seg as f64 + 0.5) / 20.0;
                            let target_ts = (max_d * frac).clamp(0.0, max_d);
                            let filled = seg <= active_seg;
                            div()
                                .id(SharedString::from(format!("cmp-scrub-{seg}")))
                                .flex_1()
                                .h(px(8.0))
                                .rounded(px(2.0))
                                .cursor_pointer()
                                .bg(if filled { Palette::accent() } else { Palette::surface_elevated() })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.compare_state.timestamp_secs = target_ts;
                                    if this.compare_state.live_mode {
                                        if let Some(jid) = this.compare_state.job_id.clone() {
                                            this.request_live_seek_async(jid, Some(target_ts), cx);
                                        }
                                    } else {
                                        this.fetch_sample_comparison_frames(cx);
                                    }
                                    cx.notify();
                                }))
                        }))
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_xs()
                                .text_color(Palette::muted())
                                .child(format!(
                                    "Timestamp: {} / {}{}",
                                    format_duration_pub(Some(cs.timestamp_secs)),
                                    format_duration_pub(Some(cs.max_duration_secs)),
                                    if cs.live_mode && cs.live_paused_for_seek { " · Paused (Manual Seek)" } else { "" }
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .when(cs.live_mode && cs.live_paused_for_seek, |d| {
                                    d.child(modal_btn(
                                        "cmp-resume-live",
                                        "Resume Live",
                                        true,
                                        cx.listener(|this, _, _, cx| {
                                            if let Some(jid) = this.compare_state.job_id.clone() {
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
                                        let next = (this.compare_state.timestamp_secs - 2.0).max(0.0);
                                        this.compare_state.timestamp_secs = next;
                                        if this.compare_state.live_mode {
                                            if let Some(jid) = this.compare_state.job_id.clone() {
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
                                        let next = (this.compare_state.timestamp_secs + 2.0)
                                            .min(this.compare_state.max_duration_secs);
                                        this.compare_state.timestamp_secs = next;
                                        if this.compare_state.live_mode {
                                            if let Some(jid) = this.compare_state.job_id.clone() {
                                                this.request_live_seek_async(jid, Some(next), cx);
                                            }
                                        } else {
                                            this.fetch_sample_comparison_frames(cx);
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .when(!cs.live_mode, |d| {
                                    d.child(modal_btn(
                                        "cmp-rerun-sample",
                                        "Generate 15s Sample Here",
                                        true,
                                        cx.listener(|this, _, _, cx| {
                                            if let Some(jid) = this.compare_state.job_id.clone() {
                                                if let Some(job) = this.backend.get_job(&jid).ok().flatten() {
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
}

fn metric_pill(label: String) -> impl IntoElement {
    div()
        .px(px(8.0))
        .py(px(3.0))
        .rounded_full()
        .bg(Palette::accent_soft())
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(Palette::accent_text())
        .child(label)
}

fn frame_pane(
    title: &'static str,
    image_opt: Option<std::sync::Arc<RenderImage>>,
    loading: bool,
) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .rounded(px(9.0))
        .bg(Palette::canvas())
        .border_1()
        .border_color(Palette::border())
        .overflow_hidden()
        .child(
            div()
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
        .child(
            div()
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .min_h(px(280.0))
                .p(px(6.0))
                .when_some(image_opt, |d, rimg| {
                    d.child(img(rimg).w_full().h_full().object_fit(ObjectFit::Contain))
                })
                .when(loading, |d| {
                    d.child(
                        div()
                            .text_xs()
                            .text_color(Palette::muted())
                            .child("Decoding frame…"),
                    )
                }),
        )
}
