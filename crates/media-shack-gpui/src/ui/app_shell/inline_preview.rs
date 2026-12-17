use super::helpers::*;
use super::MediaShackApp;
use crate::db::JobRowSummary;
use crate::ui::components::*;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::time::Duration;

impl MediaShackApp {
    pub(in crate::ui) fn stop_inline_preview(&mut self) {
        self.preview.preview_playing = false;
        self.preview.preview_frame_loading = false;
        self.preview.preview_playback_task = None;
        self.preview.preview_seek_task = None;
        self.preview.preview_frame_task = None;
        self.preview.preview_playback_gen = self.preview.preview_playback_gen.wrapping_add(1);
        self.preview.preview_seek_gen = self.preview.preview_seek_gen.wrapping_add(1);
        let sid = self.preview.inline_compare.live_session_id;
        if sid != 0 {
            self.preview.inline_compare.live_session_id = 0;
            self.backend.stop_live_preview_if_session(sid);
        }
        if let Some(ref mpv) = self.preview.mpv_player {
            mpv.set_paused(true);
        }
    }

    pub(in crate::ui) fn close_preview_popup_modal(&mut self, cx: &mut Context<Self>) {
        if !self.preview.preview_popup_open {
            return;
        }
        self.preview.preview_popup_open = false;
        if self.preview.preview_playing {
            self.stop_inline_preview();
        }
        self.sync_preview_seek_slider(cx);
        cx.notify();
    }

    pub(in crate::ui) fn release_inline_preview_handles(&mut self) {
        self.preview.preview_playing = false;
        self.preview.preview_frame_loading = false;
        self.preview.preview_playback_task = None;
        self.preview.preview_seek_task = None;
        self.preview.preview_frame_task = None;
        self.preview.storyboard_task = None;
        self.preview.preview_playback_gen = self.preview.preview_playback_gen.wrapping_add(1);
        self.preview.preview_seek_gen = self.preview.preview_seek_gen.wrapping_add(1);
        self.preview.preview_job_id = None;
        self.preview.preview_render_image = None;
        self.preview.preview_frame_path = None;
        self.preview.preview_frame_error = None;
        if let Some(ref mpv) = self.preview.mpv_player {
            mpv.stop_and_release(std::time::Duration::from_millis(250));
        }
    }

    pub(in crate::ui) fn preview_poll_dimensions(&self) -> (u32, u32) {
        if self.preview.preview_popup_open {
            (1280, 720)
        } else {
            (640, 360)
        }
    }

    pub(in crate::ui) fn step_selected_preview_job(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(rows) = self.active_rows().cloned() else {
            return;
        };
        let len = self.filter.cached_filtered_indices.len();
        if len == 0 {
            return;
        }
        let cur_pos = self.selected_job_id.as_deref().and_then(|sid| {
            self.filter.cached_filtered_indices
                .iter()
                .position(|&ix| rows.get(ix).map(|r| r.id.as_str()) == Some(sid))
        });
        let next_pos = match cur_pos {
            Some(p) => (p as isize + delta).clamp(0, (len - 1) as isize) as usize,
            None if delta >= 0 => 0,
            None => len - 1,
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

    pub(in crate::ui) fn use_internal_mpv_player(&self) -> bool {
        self.settings.ui_settings.preview_player != "external"
    }

    pub(in crate::ui) fn selected_job_summary(&self) -> Option<&JobRowSummary> {
        self.selected_job_index
            .and_then(|ix| self.active_rows()?.get(ix))
            .or_else(|| {
                self.selected_job_id
                    .as_deref()
                    .and_then(|id| self.active_rows()?.iter().find(|r| r.id == id))
            })
    }

    pub(in crate::ui) fn sync_inline_preview_for_selected(&mut self, cx: &mut Context<Self>) {
        if !self.settings.ui_settings.show_inline_preview {
            self.stop_inline_preview();
            return;
        }
        self.sync_inline_delta_for_selected(cx);
        let job = self
            .selected_job_index
            .and_then(|ix| self.active_rows()?.get(ix))
            .or_else(|| {
                if !self.settings.bg_task_policy.previews_enabled || self.settings.bg_task_policy.previews_paused {
                    return None;
                }
                let first_ix = *self.filter.cached_filtered_indices.first()?;
                self.active_rows()?.get(first_ix)
            })
            .cloned();
        let Some(job) = job else {
            self.stop_inline_preview();
            self.preview.preview_job_id = None;
            self.preview.preview_render_image = None;
            self.preview.preview_frame_path = None;
            self.preview.preview_frame_error = None;
            return;
        };
        if self.preview.preview_job_id.as_deref() == Some(job.id.as_str()) {
            return;
        }
        self.stop_inline_preview();
        self.preview.preview_job_id = Some(job.id.clone());
        self.preview.preview_time_secs = 0.0;
        self.preview.preview_duration_secs = job.duration_secs.unwrap_or(0.0);
        self.preview.preview_render_image = None;
        self.preview.preview_frame_path = self.preview.poster_cache_paths.get(&job.source_path).cloned();
        self.preview.preview_frame_error = None;
        let init_dur = self.preview.preview_duration_secs.max(1.0) as f32;
        self.preview.preview_seek_slider.update(cx, |s, cx| {
            s.set_range_and_value(0.0, init_dur, 0.0, cx);
        });

        if job.source_path.starts_with("mock://") {
            return;
        }

        // Unload any previously playing file in libmpv without preloading frame 0 of the new item:
        // keep displaying the cached poster thumbnail until the user explicitly clicks Play or seeks.
        if let Some(mpv) = self.preview.mpv_player.clone() {
            cx.background_executor()
                .spawn(async move {
                    mpv.stop();
                })
                .detach();
        }

        // Always ensure a poster preview image is available immediately (or extracted in background).
        if self.preview.preview_frame_path.is_none() {
            if let Some(error) = self.preview.poster_error_by_source.get(&job.source_path) {
                self.preview.preview_frame_error = Some(error.clone());
                return;
            }
            self.load_inline_poster_preview(
                job.id.clone(),
                job.source_path.clone(),
                job.duration_secs,
                cx,
            );
        }
    }

    pub(in crate::ui) fn load_inline_poster_preview(
        &mut self,
        job_id: String,
        source_path: String,
        duration_secs: Option<f64>,
        cx: &mut Context<Self>,
    ) {
        self.preview.preview_frame_loading = true;
        self.preview.preview_frame_error = None;
        let backend = self.backend.clone();
        self.preview.preview_frame_task = Some(cx.spawn(async move |this, cx| {
            let sp = source_path.clone();
            let res = cx
                .background_executor()
                .spawn(async move {
                    if sp.starts_with("mock://") {
                        return Err(
                            "Synthetic mock video (virtual filesystem — no disk media to play)."
                                .to_string(),
                        );
                    }
                    backend.warm_poster_for_source_result(&sp, duration_secs)
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if let Ok(path) = &res {
                    app.preview.poster_retry_after.remove(&source_path);
                    app.preview.poster_error_by_source.remove(&source_path);
                    app.preview.poster_cache_paths.insert(source_path.clone(), path.clone());
                    cx.notify();
                }
                if app.preview.preview_job_id.as_deref() != Some(job_id.as_str()) {
                    return;
                }
                app.preview.preview_frame_loading = false;
                match res {
                    Ok(path) => {
                        app.preview.preview_frame_path = Some(path);
                        app.preview.preview_frame_error = None;
                    }
                    Err(err) => {
                        app.preview.poster_retry_after.remove(&source_path);
                        app.preview.poster_error_by_source.insert(source_path, err.clone());
                        app.preview.preview_frame_error = Some(err);
                    }
                }
                cx.notify();
            });
        }));
    }

    pub(in crate::ui) fn load_inline_preview_frame(
        &mut self,
        job_id: String,
        source_path: String,
        ts: f64,
        cx: &mut Context<Self>,
    ) {
        self.preview.preview_frame_loading = true;
        self.preview.preview_frame_error = None;
        let backend = self.backend.clone();
        self.preview.preview_frame_task = Some(cx.spawn(async move |this, cx| {
            let sp = source_path.clone();
            let res = cx
                .background_executor()
                .spawn(async move { backend.extract_inline_preview_frame(&sp, ts) })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.preview.preview_job_id.as_deref() != Some(job_id.as_str()) {
                    return;
                }
                app.preview.preview_frame_loading = false;
                match res {
                    Ok(path) => {
                        app.preview.preview_frame_path = Some(path);
                        app.preview.preview_frame_error = None;
                    }
                    Err(err) => {
                        app.preview.preview_frame_error = Some(err);
                    }
                }
                cx.notify();
            });
        }));
    }

    pub(in crate::ui) fn retry_inline_preview(
        &mut self,
        job_id: String,
        source_path: String,
        duration_secs: f64,
        cx: &mut Context<Self>,
    ) {
        self.preview.preview_frame_error = None;
        self.preview.preview_render_image = None;
        self.preview.preview_frame_path = None;
        self.preview.poster_retry_after.remove(&source_path);
        self.preview.poster_error_by_source.remove(&source_path);
        self.preview.poster_cache_paths.remove(&source_path);
        if self.preview.preview_time_secs > 0.05 {
            self.load_inline_preview_frame(job_id, source_path, self.preview.preview_time_secs, cx);
        } else {
            self.load_inline_poster_preview(job_id, source_path, Some(duration_secs), cx);
        }
        cx.notify();
    }

    pub(in crate::ui) fn retry_poster_for_source(
        &mut self,
        source_path: String,
        duration_secs: Option<f64>,
        cx: &mut Context<Self>,
    ) {
        if source_path.is_empty()
            || source_path.starts_with("mock://")
            || self.preview.poster_inflight_keys.contains(&source_path)
        {
            return;
        }
        self.preview.poster_retry_after.remove(&source_path);
        self.preview.poster_error_by_source.remove(&source_path);
        self.preview.poster_cache_paths.remove(&source_path);
        self.preview.poster_inflight_keys.insert(source_path.clone());
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let sp_bg = source_path.clone();
            let res = cx
                .background_executor()
                .spawn(async move { backend.warm_poster_for_source_result(&sp_bg, duration_secs) })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.preview.poster_inflight_keys.remove(&source_path);
                match res {
                    Ok(p) => {
                        app.preview.poster_retry_after.remove(&source_path);
                        app.preview.poster_error_by_source.remove(&source_path);
                        app.preview.poster_cache_paths
                            .insert(source_path.clone(), p.clone());
                        let matches_selected = app
                            .selected_job_index
                            .and_then(|ix| app.active_rows().and_then(|rows| rows.get(ix)))
                            .is_some_and(|j| j.source_path == source_path);
                        if matches_selected && app.preview.preview_frame_path.is_none() {
                            app.preview.preview_frame_path = Some(p);
                            app.preview.preview_frame_error = None;
                        }
                    }
                    Err(err) => {
                        app.preview.poster_retry_after.remove(&source_path);
                        app.preview.poster_error_by_source.insert(source_path, err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(in crate::ui) fn sync_preview_seek_slider(&self, cx: &mut Context<Self>) {
        let dur = self.preview.preview_duration_secs.max(1.0) as f32;
        let pos = self.preview.preview_time_secs.clamp(0.0, dur as f64) as f32;
        self.preview.preview_seek_slider.update(cx, |s, cx| {
            s.sync_range_and_value(0.0, dur, pos, cx);
        });
    }

    pub(in crate::ui) fn seek_inline_preview(
        &mut self,
        job_id: String,
        source_path: String,
        target_secs: f64,
        duration_secs: f64,
        cx: &mut Context<Self>,
    ) {
        let dur = duration_secs.max(1.0);
        let clamped = target_secs.clamp(0.0, dur);
        let need_load = self.preview.preview_job_id.as_deref() != Some(job_id.as_str());
        if need_load {
            self.preview.preview_job_id = Some(job_id.clone());
            self.preview.preview_duration_secs = dur;
        }
        self.preview.preview_time_secs = clamped;
        self.sync_preview_seek_slider(cx);
        if self.use_internal_mpv_player() {
            if let Some(mpv) = self.preview.mpv_player.clone() {
                let jid = job_id.clone();
                let sp = source_path.clone();
                let is_playing = self.preview.preview_playing;
                let muted = self.preview.preview_muted;
                self.preview.preview_seek_gen = self.preview.preview_seek_gen.wrapping_add(1);
                let seek_gen = self.preview.preview_seek_gen;
                self.preview.preview_seek_task = Some(cx.spawn(async move |this, cx| {
                    let mpv_bg = mpv.clone();
                    let did_load = cx
                        .background_executor()
                        .spawn(async move {
                            let loaded_fresh = need_load || !mpv_bg.is_loaded_path(&sp);
                            if loaded_fresh {
                                mpv_bg.load_file(&sp, false);
                                mpv_bg.set_muted(muted);
                            }
                            mpv_bg.seek_absolute(clamped);
                            loaded_fresh
                        })
                        .await;
                    if is_playing {
                        return;
                    }
                    let attempts = if did_load { 25 } else { 1 };
                    let mut sought_after_ready = !did_load;
                    for _ in 0..attempts {
                        cx.background_executor()
                            .timer(Duration::from_millis(40))
                            .await;
                        let (poll_w, poll_h, still_latest) = this
                            .update(cx, |app, _| {
                                let (w, h) = app.preview_poll_dimensions();
                                (
                                    w,
                                    h,
                                    app.preview.preview_seek_gen == seek_gen
                                        && app.preview.preview_job_id.as_deref() == Some(jid.as_str()),
                                )
                            })
                            .unwrap_or((640, 360, false));
                        if !still_latest {
                            return;
                        }
                        let mpv_poll = mpv.clone();
                        let upd = cx
                            .background_executor()
                            .spawn(async move { mpv_poll.poll_frame(poll_w, poll_h, true) })
                            .await;
                        if let Some(ref u) = upd {
                            if u.path_ready && !sought_after_ready {
                                sought_after_ready = true;
                                let mpv_seek = mpv.clone();
                                cx.background_executor()
                                    .spawn(async move {
                                        mpv_seek.seek_absolute(clamped);
                                    })
                                    .await;
                                continue;
                            }
                        }
                        let mut got_frame = false;
                        let _ = this.update(cx, |app, cx| {
                            if app.preview.preview_seek_gen == seek_gen
                                && app.preview.preview_job_id.as_deref() == Some(jid.as_str())
                            {
                                if let Some(u) = upd {
                                    if u.path_ready {
                                        app.preview.preview_time_secs = u.time_pos;
                                        if u.duration > 0.0 {
                                            app.preview.preview_duration_secs = u.duration;
                                        }
                                        app.sync_preview_seek_slider(cx);
                                        if let Some(img) = u.frame {
                                            app.preview.preview_render_image = Some(img);
                                            got_frame = true;
                                        }
                                    }
                                }
                                cx.notify();
                            }
                        });
                        if got_frame {
                            break;
                        }
                    }
                }));
                cx.notify();
                return;
            }
        }
        self.load_inline_preview_frame(job_id, source_path, clamped, cx);
        cx.notify();
    }

    pub(in crate::ui) fn toggle_inline_preview_play(
        &mut self,
        job_id: String,
        source_path: String,
        duration_secs: f64,
        cx: &mut Context<Self>,
    ) {
        if source_path.starts_with("mock://") {
            self.preview.preview_frame_error = Some(
                "Synthetic mock video (virtual filesystem — no disk media to play).".to_string(),
            );
            cx.notify();
            return;
        }

        // External player mode: launch the OS external player directly
        if !self.use_internal_mpv_player() {
            if let Err(err) = self.backend.open_in_default_player(&source_path) {
                self.set_error(err);
                cx.notify();
            }
            return;
        }

        if self.preview.preview_playing {
            self.stop_inline_preview();
            cx.notify();
            return;
        }

        // Native libmpv internal playback (~30 fps RenderImage + full audio)
        if let Some(mpv) = self.preview.mpv_player.clone() {
            let need_load = self.preview.preview_job_id.as_deref() != Some(job_id.as_str());
            self.preview.preview_job_id = Some(job_id.clone());
            self.preview.preview_playing = true;
            self.preview.preview_frame_error = None;
            self.preview.preview_playback_gen = self.preview.preview_playback_gen.wrapping_add(1);
            let my_gen = self.preview.preview_playback_gen;
            let sp = source_path.clone();
            cx.notify();

            self.preview.preview_playback_task = Some(cx.spawn(async move |this, cx| {
                let mpv_start = mpv.clone();
                let sp_start = sp.clone();
                let muted_start = this.update(cx, |app, _| app.preview.preview_muted).unwrap_or(false);
                cx.background_executor()
                    .spawn(async move {
                        if need_load || !mpv_start.is_loaded_path(&sp_start) {
                            mpv_start.load_file(&sp_start, true);
                        } else {
                            mpv_start.set_paused(false);
                        }
                        mpv_start.set_muted(muted_start);
                    })
                    .await;

                loop {
                    let (poll_w, poll_h, still_playing) = this
                        .update(cx, |app, _| {
                            let (w, h) = app.preview_poll_dimensions();
                            (
                                w,
                                h,
                                app.preview.preview_playing
                                    && app.preview.preview_playback_gen == my_gen
                                    && app.preview.preview_job_id.as_deref() == Some(job_id.as_str()),
                            )
                        })
                        .unwrap_or((640, 360, false));
                    if !still_playing {
                        break;
                    }
                    let mpv_poll = mpv.clone();
                    let upd = cx
                        .background_executor()
                        .spawn(async move { mpv_poll.poll_frame(poll_w, poll_h, false) })
                        .await;
                    let mut keep_going = false;
                    let update_res = this.update(cx, |app, cx| {
                        if !app.preview.preview_playing
                            || app.preview.preview_playback_gen != my_gen
                            || app.preview.preview_job_id.as_deref() != Some(job_id.as_str())
                        {
                            return;
                        }
                        if let Some(u) = upd {
                            if u.path_ready {
                                app.preview.preview_time_secs = u.time_pos;
                                if u.duration > 0.0 {
                                    app.preview.preview_duration_secs = u.duration;
                                }
                                app.sync_preview_seek_slider(cx);
                                if let Some(img) = u.frame {
                                    app.preview.preview_render_image = Some(img);
                                }
                                if u.eof {
                                    app.preview.preview_playing = false;
                                } else {
                                    keep_going = true;
                                }
                            } else {
                                keep_going = true;
                            }
                        } else {
                            keep_going = true;
                        }
                        cx.notify();
                    });
                    if update_res.is_err() || !keep_going {
                        break;
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(33))
                        .await;
                }
            }));
            return;
        }

        // Graceful fallback when libmpv is not installed: ffmpeg frame stepper
        self.preview.preview_job_id = Some(job_id.clone());
        self.preview.preview_playing = true;
        self.preview.preview_playback_gen = self.preview.preview_playback_gen.wrapping_add(1);
        let my_gen = self.preview.preview_playback_gen;
        let dur = duration_secs.max(1.0);
        if self.preview.preview_time_secs >= dur - 0.3 {
            self.preview.preview_time_secs = 0.0;
        }
        let mut cur_t = self.preview.preview_time_secs;
        let backend = self.backend.clone();
        cx.notify();
        self.preview.preview_playback_task = Some(cx.spawn(async move |this, cx| loop {
            let sp = source_path.clone();
            let t_req = cur_t;
            let backend_bg = backend.clone();
            let res = cx
                .background_executor()
                .spawn(async move { backend_bg.extract_inline_preview_frame(&sp, t_req) })
                .await;
            let mut keep_going = false;
            let update_res = this.update(cx, |app, cx| {
                if !app.preview.preview_playing
                    || app.preview.preview_playback_gen != my_gen
                    || app.preview.preview_job_id.as_deref() != Some(job_id.as_str())
                {
                    return;
                }
                app.preview.preview_time_secs = t_req;
                app.sync_preview_seek_slider(cx);
                match res {
                    Ok(path) => {
                        app.preview.preview_frame_path = Some(path);
                        app.preview.preview_frame_error = None;
                        if t_req + 0.35 < dur {
                            cur_t = t_req + 0.35;
                            keep_going = true;
                        } else {
                            app.preview.preview_playing = false;
                        }
                    }
                    Err(err) => {
                        app.preview.preview_frame_error = Some(err);
                        app.preview.preview_playing = false;
                    }
                }
                cx.notify();
            });
            if update_res.is_err() || !keep_going {
                break;
            }
            cx.background_executor()
                .timer(Duration::from_millis(240))
                .await;
        }));
    }

    pub(in crate::ui) fn render_inline_video_player_card(
        &self,
        job: &JobRowSummary,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_same = self.preview.preview_job_id.as_deref() == Some(job.id.as_str());
        let dur = if is_same && self.preview.preview_duration_secs > 0.0 {
            self.preview.preview_duration_secs
        } else {
            job.duration_secs.unwrap_or(60.0).max(1.0)
        };
        let cur_t = if is_same { self.preview.preview_time_secs } else { 0.0 };
        let popup_open = self.preview.preview_popup_open;
        let playing = is_same && self.preview.preview_playing && !popup_open;
        let render_img = if is_same && !popup_open {
            self.preview.preview_render_image.clone()
        } else {
            None
        };
        let frame_path = if is_same {
            self.preview.preview_frame_path
                .clone()
                .or_else(|| self.preview.poster_cache_paths.get(&job.source_path).cloned())
        } else {
            self.preview.poster_cache_paths.get(&job.source_path).cloned()
        };
        let frame_err = if is_same {
            self.preview.preview_frame_error.clone()
        } else {
            None
        };
        let is_mock = job.source_path.starts_with("mock://");
        let use_mpv = self.use_internal_mpv_player();
        let mpv_ready = self.preview.mpv_player.is_some();
        let has_visual = render_img.is_some() || frame_path.is_some();

        let jid_stage = job.id.clone();
        let sp_stage = job.source_path.clone();
        let jid_play = job.id.clone();
        let sp_play = job.source_path.clone();
        let jid_back = job.id.clone();
        let sp_back = job.source_path.clone();
        let jid_fwd = job.id.clone();
        let sp_fwd = job.source_path.clone();
        let sp_ext = job.source_path.clone();

        let jid_retry = job.id.clone();
        let sp_retry = job.source_path.clone();
        let show_preview = self.settings.ui_settings.show_inline_preview;
        if !show_preview {
            return div()
                .flex()
                .items_center()
                .justify_between()
                .min_w_0()
                .px(px(10.0))
                .py(px(7.0))
                .rounded(px(10.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::border())
                .text_xs()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .text_color(Palette::muted())
                        .child(lucide_icon(IconName::Film, 12.5, Palette::muted()))
                        .child("Preview hidden"),
                )
                .child(
                    div()
                        .id("btn-toggle-inline-preview")
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .px(px(7.0))
                        .py(px(3.0))
                        .rounded(px(5.0))
                        .cursor_pointer()
                        .text_color(Palette::accent_text())
                        .hover(|s| s.bg(Palette::hover_bg()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.settings.ui_settings.show_inline_preview = true;
                            this.persist_settings();
                            this.sync_inline_preview_for_selected(cx);
                            cx.notify();
                        }))
                        .child(lucide_icon(IconName::Eye, 12.0, Palette::accent_text()))
                        .child("Show"),
                );
        }

        let muted = self.preview.preview_muted;
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .overflow_hidden()
            .rounded(px(10.0))
            .bg(Palette::surface())
            .border_1()
            .border_color(Palette::border())
            // Edge-to-edge 16:9 video stage (clickable to play/pause)
            .child(
                div()
                    .id("inline-video-stage")
                    .relative()
                    .w_full()
                    .h(px(192.0))
                    .bg(rgb(0x09090B))
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(!is_mock && !popup_open, |el| {
                        el.cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_inline_preview_play(
                                    jid_stage.clone(),
                                    sp_stage.clone(),
                                    dur,
                                    cx,
                                );
                            }))
                    })
                    .when_some(render_img.clone(), |el, rimg| {
                        el.child(img(rimg).w_full().h_full().object_fit(ObjectFit::Contain))
                    })
                    .when(render_img.is_none(), |el| {
                        el.when_some(frame_path.clone(), |el2, p| {
                            el2.child(
                                img(self.backend.image_source_for_path(p))
                                    .w_full()
                                    .h_full()
                                    .object_fit(ObjectFit::Contain)
                                    .when(popup_open, |im| im.opacity(0.35)),
                            )
                        })
                    })
                    .when(popup_open && !is_mock, |el| {
                        el.child(
                            div()
                                .absolute()
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded_full()
                                .bg(rgba(0x000000A8))
                                .border_1()
                                .border_color(rgba(0xFFFFFF2E))
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .text_xs()
                                .text_color(rgb(0xE4E4E7))
                                .child(lucide_icon(IconName::Maximize2, 12.0, rgb(0xFFFFFF)))
                                .child(if is_same && self.preview.preview_playing {
                                    "Playing in popup"
                                } else {
                                    "Open in popup"
                                }),
                        )
                    })
                    .when(has_visual && !playing && !popup_open && !is_mock, |el| {
                        el.child(
                            div()
                                .absolute()
                                .w(px(38.0))
                                .h(px(38.0))
                                .rounded_full()
                                .bg(rgba(0x0000008C))
                                .border_1()
                                .border_color(rgba(0xFFFFFF38))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(lucide_icon(
                                    if use_mpv {
                                        IconName::Play
                                    } else {
                                        IconName::ExternalLink
                                    },
                                    15.0,
                                    rgb(0xFFFFFF),
                                )),
                        )
                    })
                    .when(!is_mock && !popup_open, |el| {
                        el.child(
                            div()
                                .id("btn-inline-expand-popup")
                                .absolute()
                                .top(px(8.0))
                                .right(px(8.0))
                                .w(px(28.0))
                                .h(px(28.0))
                                .rounded_full()
                                .bg(rgba(0x0000008C))
                                .border_1()
                                .border_color(rgba(0xFFFFFF38))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(rgba(0x000000C4)))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.preview.preview_popup_open = true;
                                    cx.notify();
                                }))
                                .child(lucide_icon(IconName::Maximize2, 13.0, rgb(0xFFFFFF))),
                        )
                    })
                    .when(!has_visual && !popup_open, |el| {
                        let has_err = frame_err.is_some();
                        let msg = if is_mock {
                            "Synthetic mock video (no disk media to play).".to_string()
                        } else if let Some(err) = frame_err {
                            err
                        } else if is_same && self.preview.preview_frame_loading {
                            "Loading video frame…".to_string()
                        } else if !use_mpv {
                            "External Player mode — click to open.".to_string()
                        } else {
                            "Click to play".to_string()
                        };
                        el.child(
                            div()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap(px(8.0))
                                .px(px(12.0))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(if has_err && !is_mock {
                                            Palette::danger()
                                        } else {
                                            Palette::muted()
                                        })
                                        .child(msg),
                                )
                                .when(has_err && !is_mock, |box_el| {
                                    let jid_r = jid_retry.clone();
                                    let sp_r = sp_retry.clone();
                                    box_el.child(
                                        div()
                                            .id("btn-inline-preview-retry")
                                            .flex()
                                            .items_center()
                                            .gap(px(5.0))
                                            .px(px(10.0))
                                            .py(px(4.0))
                                            .rounded(px(6.0))
                                            .cursor_pointer()
                                            .bg(Palette::surface())
                                            .border_1()
                                            .border_color(Palette::border_strong())
                                            .hover(|s| s.bg(Palette::hover_bg()))
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(Palette::text())
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.retry_inline_preview(
                                                    jid_r.clone(),
                                                    sp_r.clone(),
                                                    dur,
                                                    cx,
                                                );
                                            }))
                                            .child(lucide_icon(
                                                IconName::RotateCcw,
                                                12.0,
                                                Palette::accent_text(),
                                            ))
                                            .child("Retry"),
                                    )
                                }),
                        )
                    }),
            )
            // Integrated sleek control deck
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .gap(px(5.0))
                    .px(px(10.0))
                    .pt(px(6.0))
                    .pb(px(8.0))
                    .border_t_1()
                    .border_color(Palette::border())
                    .when(use_mpv && !mpv_ready && !is_mock, |box_el| {
                        box_el.child(
                            div()
                                .px(px(8.0))
                                .py(px(4.0))
                                .rounded(px(6.0))
                                .bg(if self.preview.mpv_initializing {
                                    Palette::accent_soft()
                                } else {
                                    Palette::warn_soft()
                                })
                                .text_size(px(11.0))
                                .text_color(if self.preview.mpv_initializing {
                                    Palette::accent_text()
                                } else {
                                    Palette::warn()
                                })
                                .child(if self.preview.mpv_initializing {
                                    "Initializing libmpv preview player…".to_string()
                                } else {
                                    format!(
                                        "libmpv not detected ({}) — using frame fallback.",
                                        self.preview.mpv_status.install_hint
                                    )
                                }),
                        )
                    })
                    // Interactive seekable scrubber bar (hosted in popup when expanded)
                    .when(use_mpv && !is_mock && !self.preview.preview_popup_open, |el| {
                        el.child(self.preview.preview_seek_slider.clone())
                    })
                    // Single-row transport & utility controls
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .min_w_0()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .min_w_0()
                                    .gap(px(3.0))
                                    .child(
                                        div()
                                            .id("btn-inline-play-toggle")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .gap(px(4.0))
                                            .when(use_mpv, |b| b.w(px(26.0)).h(px(26.0)))
                                            .when(!use_mpv, |b| b.h(px(26.0)).px(px(9.0)))
                                            .rounded(px(6.0))
                                            .cursor_pointer()
                                            .bg(Palette::accent())
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::accent_fg())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_inline_preview_play(
                                                    jid_play.clone(),
                                                    sp_play.clone(),
                                                    dur,
                                                    cx,
                                                );
                                            }))
                                            .child(lucide_icon(
                                                if !use_mpv {
                                                    IconName::ExternalLink
                                                } else if playing {
                                                    IconName::Pause
                                                } else {
                                                    IconName::Play
                                                },
                                                12.0,
                                                Palette::accent_fg(),
                                            ))
                                            .when(!use_mpv, |b| b.child("Open in Player")),
                                    )
                                    .when(use_mpv && !is_mock, |el| {
                                        el.child(
                                            div()
                                                .id("btn-inline-seek-back")
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .h(px(24.0))
                                                .px(px(5.0))
                                                .rounded(px(5.0))
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    s.bg(Palette::hover_bg())
                                                        .text_color(Palette::text())
                                                })
                                                .text_size(px(11.0))
                                                .text_color(Palette::muted())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let next =
                                                        (this.preview.preview_time_secs - 5.0).max(0.0);
                                                    this.seek_inline_preview(
                                                        jid_back.clone(),
                                                        sp_back.clone(),
                                                        next,
                                                        dur,
                                                        cx,
                                                    );
                                                }))
                                                .child("-5s"),
                                        )
                                        .child(
                                            div()
                                                .id("btn-inline-seek-fwd")
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .h(px(24.0))
                                                .px(px(5.0))
                                                .rounded(px(5.0))
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    s.bg(Palette::hover_bg())
                                                        .text_color(Palette::text())
                                                })
                                                .text_size(px(11.0))
                                                .text_color(Palette::muted())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let next =
                                                        (this.preview.preview_time_secs + 5.0).min(dur);
                                                    this.seek_inline_preview(
                                                        jid_fwd.clone(),
                                                        sp_fwd.clone(),
                                                        next,
                                                        dur,
                                                        cx,
                                                    );
                                                }))
                                                .child("+5s"),
                                        )
                                    })
                                    .child(
                                        div()
                                            .pl(px(4.0))
                                            .text_size(px(11.0))
                                            .text_color(Palette::muted())
                                            .whitespace_nowrap()
                                            .child(format!(
                                                "{} / {}",
                                                format_duration(Some(cur_t)),
                                                format_duration(Some(dur))
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_shrink_0()
                                    .gap(px(2.0))
                                    .when(use_mpv, |el| {
                                        el.child(
                                            div()
                                                .id("btn-inline-mute")
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .w(px(24.0))
                                                .h(px(24.0))
                                                .rounded(px(5.0))
                                                .cursor_pointer()
                                                .bg(if muted {
                                                    Palette::warn_soft()
                                                } else {
                                                    rgba(0x00000000)
                                                })
                                                .hover(|s| s.bg(Palette::hover_bg()))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.preview.preview_muted = !this.preview.preview_muted;
                                                    this.settings.ui_settings.preview_muted =
                                                        this.preview.preview_muted;
                                                    this.persist_settings();
                                                    if let Some(ref mpv) = this.preview.mpv_player {
                                                        mpv.set_muted(this.preview.preview_muted);
                                                    }
                                                    cx.notify();
                                                }))
                                                .child(lucide_icon(
                                                    if muted {
                                                        IconName::VolumeX
                                                    } else {
                                                        IconName::Volume2
                                                    },
                                                    13.0,
                                                    if muted {
                                                        Palette::warn()
                                                    } else {
                                                        Palette::muted()
                                                    },
                                                )),
                                        )
                                    })
                                    .when(!is_mock, |el| {
                                        el.child(
                                            div()
                                                .id("btn-inline-open-ext")
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .w(px(24.0))
                                                .h(px(24.0))
                                                .rounded(px(5.0))
                                                .cursor_pointer()
                                                .hover(|s| s.bg(Palette::hover_bg()))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if let Err(err) =
                                                        this.backend.open_in_default_player(&sp_ext)
                                                    {
                                                        this.set_error(err);
                                                        cx.notify();
                                                    }
                                                }))
                                                .child(lucide_icon(
                                                    IconName::ExternalLink,
                                                    12.5,
                                                    Palette::muted(),
                                                )),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id("btn-toggle-inline-preview")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .w(px(24.0))
                                            .h(px(24.0))
                                            .rounded(px(5.0))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(Palette::hover_bg()))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.settings.ui_settings.show_inline_preview = false;
                                                this.persist_settings();
                                                this.sync_inline_preview_for_selected(cx);
                                                cx.notify();
                                            }))
                                            .child(lucide_icon(
                                                IconName::EyeOff,
                                                12.5,
                                                Palette::muted(),
                                            )),
                                    ),
                            ),
                    ),
            )
    }

    pub(in crate::ui) fn render_preview_popup_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let job = self
            .selected_job_index
            .and_then(|ix| self.active_rows()?.get(ix))
            .or_else(|| {
                if !self.settings.bg_task_policy.previews_enabled || self.settings.bg_task_policy.previews_paused {
                    return None;
                }
                let first_ix = *self.filter.cached_filtered_indices.first()?;
                self.active_rows()?.get(first_ix)
            })
            .cloned();
        let Some(job) = job else {
            return div().into_any_element();
        };

        let is_same = self.preview.preview_job_id.as_deref() == Some(job.id.as_str());
        let dur = if is_same && self.preview.preview_duration_secs > 0.0 {
            self.preview.preview_duration_secs
        } else {
            job.duration_secs.unwrap_or(60.0).max(1.0)
        };
        let cur_t = if is_same { self.preview.preview_time_secs } else { 0.0 };
        let playing = is_same && self.preview.preview_playing;
        let render_img = if is_same {
            self.preview.preview_render_image.clone()
        } else {
            None
        };
        let frame_path = if is_same {
            self.preview.preview_frame_path
                .clone()
                .or_else(|| self.preview.poster_cache_paths.get(&job.source_path).cloned())
        } else {
            self.preview.poster_cache_paths.get(&job.source_path).cloned()
        };
        let frame_err = if is_same {
            self.preview.preview_frame_error.clone()
        } else {
            None
        };
        let is_mock = job.source_path.starts_with("mock://");
        let use_mpv = self.use_internal_mpv_player();
        let has_visual = render_img.is_some() || frame_path.is_some();
        let muted = self.preview.preview_muted;
        let has_multiple = self.filter.cached_filtered_indices.len() > 1;

        let meta_badge = format!(
            "{} · {} · {}",
            if job.video_codec.is_empty() {
                "—"
            } else {
                job.video_codec.as_str()
            },
            job.resolution_label(),
            format_bytes_pub(job.effective_bytes()),
        );

        let jid_stage = job.id.clone();
        let sp_stage = job.source_path.clone();
        let jid_play = job.id.clone();
        let sp_play = job.source_path.clone();
        let jid_back = job.id.clone();
        let sp_back = job.source_path.clone();
        let jid_fwd = job.id.clone();
        let sp_fwd = job.source_path.clone();
        let sp_ext = job.source_path.clone();

        let jid_retry = job.id.clone();
        let sp_retry = job.source_path.clone();

        modal_backdrop(
            "preview-popup-backdrop",
            cx.listener(|this, _, _, cx| {
                this.close_preview_popup_modal(cx);
            }),
            div()
                .id("preview-popup-dialog")
                .w(px(940.0))
                .max_w(relative(0.92))
                .flex()
                .flex_col()
                .rounded(px(14.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::border_strong())
                .shadow_2xl()
                .overflow_hidden()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                // Header
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .px(px(14.0))
                        .py(px(10.0))
                        .border_b_1()
                        .border_color(Palette::border())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .min_w_0()
                                .flex_1()
                                .child(lucide_icon(IconName::Film, 14.0, Palette::accent_text()))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::text())
                                        .truncate()
                                        .child(job.filename_ref().to_string()),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .px(px(7.0))
                                        .py(px(2.0))
                                        .rounded_full()
                                        .bg(Palette::surface_elevated())
                                        .border_1()
                                        .border_color(Palette::border())
                                        .text_size(px(11.0))
                                        .text_color(Palette::muted())
                                        .child(meta_badge),
                                ),
                        )
                        .child({
                            let can_manage_file = !is_mock
                                && !matches!(
                                    job.status,
                                    crate::models::JobStatus::Probing
                                        | crate::models::JobStatus::Encoding
                                        | crate::models::JobStatus::Verifying
                                        | crate::models::JobStatus::Publishing
                                );
                            let jid_ren = job.id.clone();
                            let jid_del = job.id.clone();
                            div()
                                .flex()
                                .items_center()
                                .flex_shrink_0()
                                .gap(px(4.0))
                                .when(can_manage_file, |el| {
                                    el.child(
                                        div()
                                            .id("btn-popup-rename-video")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .w(px(26.0))
                                            .h(px(26.0))
                                            .rounded(px(6.0))
                                            .border_1()
                                            .border_color(Palette::border())
                                            .bg(Palette::surface_elevated())
                                            .cursor_pointer()
                                            .hover(|s| s.bg(Palette::hover_bg()))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.open_rename_video_modal(
                                                    jid_ren.clone(),
                                                    window,
                                                    cx,
                                                );
                                            }))
                                            .child(lucide_icon(
                                                IconName::Pencil,
                                                12.5,
                                                Palette::text(),
                                            )),
                                    )
                                    .child(
                                        div()
                                            .id("btn-popup-delete-video")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .w(px(26.0))
                                            .h(px(26.0))
                                            .rounded(px(6.0))
                                            .border_1()
                                            .border_color(Palette::danger().opacity(0.4))
                                            .bg(Palette::danger_soft())
                                            .cursor_pointer()
                                            .hover(|s| s.opacity(0.85))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.open_delete_source_modal(
                                                    vec![jid_del.clone()],
                                                    cx,
                                                );
                                            }))
                                            .child(lucide_icon(
                                                IconName::Trash,
                                                12.5,
                                                Palette::danger(),
                                            )),
                                    )
                                })
                                .when(has_multiple, |el| {
                                    el.child(
                                        div()
                                            .id("btn-popup-prev-video")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .w(px(26.0))
                                            .h(px(26.0))
                                            .rounded(px(6.0))
                                            .border_1()
                                            .border_color(Palette::border())
                                            .bg(Palette::surface_elevated())
                                            .cursor_pointer()
                                            .hover(|s| s.bg(Palette::hover_bg()))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.step_selected_preview_job(-1, cx);
                                            }))
                                            .child(lucide_icon(
                                                IconName::ChevronLeft,
                                                14.0,
                                                Palette::text(),
                                            )),
                                    )
                                    .child(
                                        div()
                                            .id("btn-popup-next-video")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .w(px(26.0))
                                            .h(px(26.0))
                                            .rounded(px(6.0))
                                            .border_1()
                                            .border_color(Palette::border())
                                            .bg(Palette::surface_elevated())
                                            .cursor_pointer()
                                            .hover(|s| s.bg(Palette::hover_bg()))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.step_selected_preview_job(1, cx);
                                            }))
                                            .child(lucide_icon(
                                                IconName::ChevronRight,
                                                14.0,
                                                Palette::text(),
                                            )),
                                    )
                                })
                                .child(
                                    div()
                                        .id("btn-popup-close")
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .w(px(26.0))
                                        .h(px(26.0))
                                        .rounded(px(6.0))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(Palette::hover_bg()))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.close_preview_popup_modal(cx);
                                        }))
                                        .child(lucide_icon(IconName::X, 14.0, Palette::muted())),
                                )
                        }),
                )
                // Expanded video stage
                .child(
                    div()
                        .id("popup-video-stage")
                        .relative()
                        .w_full()
                        .h(px(520.0))
                        .bg(rgb(0x09090B))
                        .overflow_hidden()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(!is_mock, |el| {
                            el.cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_inline_preview_play(
                                        jid_stage.clone(),
                                        sp_stage.clone(),
                                        dur,
                                        cx,
                                    );
                                }))
                        })
                        .when_some(render_img.clone(), |el, rimg| {
                            el.child(img(rimg).w_full().h_full().object_fit(ObjectFit::Contain))
                        })
                        .when(render_img.is_none(), |el| {
                            el.when_some(frame_path.clone(), |el2, p| {
                                el2.child(img(self.backend.image_source_for_path(p)).w_full().h_full().object_fit(ObjectFit::Contain))
                            })
                        })
                        .when(has_visual && !playing && !is_mock, |el| {
                            el.child(
                                div()
                                    .absolute()
                                    .w(px(54.0))
                                    .h(px(54.0))
                                    .rounded_full()
                                    .bg(rgba(0x0000008C))
                                    .border_1()
                                    .border_color(rgba(0xFFFFFF38))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(lucide_icon(
                                        if use_mpv {
                                            IconName::Play
                                        } else {
                                            IconName::ExternalLink
                                        },
                                        22.0,
                                        rgb(0xFFFFFF),
                                    )),
                            )
                        })
                        .when(!has_visual, |el| {
                            let has_err = frame_err.is_some();
                            let msg = if is_mock {
                                "Synthetic mock video (no disk media to play).".to_string()
                            } else if let Some(err) = frame_err {
                                err
                            } else if is_same && self.preview.preview_frame_loading {
                                "Loading video frame…".to_string()
                            } else {
                                "Click to play".to_string()
                            };
                            el.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap(px(10.0))
                                    .px(px(16.0))
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(if has_err && !is_mock {
                                                Palette::danger()
                                            } else {
                                                Palette::muted()
                                            })
                                            .child(msg),
                                    )
                                    .when(has_err && !is_mock, |box_el| {
                                        let jid_r = jid_retry.clone();
                                        let sp_r = sp_retry.clone();
                                        box_el.child(
                                            div()
                                                .id("btn-popup-preview-retry")
                                                .flex()
                                                .items_center()
                                                .gap(px(5.0))
                                                .px(px(12.0))
                                                .py(px(5.0))
                                                .rounded(px(7.0))
                                                .cursor_pointer()
                                                .bg(Palette::surface())
                                                .border_1()
                                                .border_color(Palette::border_strong())
                                                .hover(|s| s.bg(Palette::hover_bg()))
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(Palette::text())
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation();
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.retry_inline_preview(
                                                        jid_r.clone(),
                                                        sp_r.clone(),
                                                        dur,
                                                        cx,
                                                    );
                                                }))
                                                .child(lucide_icon(
                                                    IconName::RotateCcw,
                                                    13.0,
                                                    Palette::accent_text(),
                                                ))
                                                .child("Retry"),
                                        )
                                    }),
                            )
                        }),
                )
                // Transport deck
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .px(px(14.0))
                        .py(px(10.0))
                        .border_t_1()
                        .border_color(Palette::border())
                        .when(use_mpv && !is_mock, |el| {
                            el.child(self.preview.preview_seek_slider.clone())
                        })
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
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .id("btn-popup-play-toggle")
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .gap(px(5.0))
                                                .when(use_mpv, |b| b.w(px(30.0)).h(px(30.0)))
                                                .when(!use_mpv, |b| b.h(px(30.0)).px(px(10.0)))
                                                .rounded(px(7.0))
                                                .cursor_pointer()
                                                .bg(Palette::accent())
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::accent_fg())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.toggle_inline_preview_play(
                                                        jid_play.clone(),
                                                        sp_play.clone(),
                                                        dur,
                                                        cx,
                                                    );
                                                }))
                                                .child(lucide_icon(
                                                    if !use_mpv {
                                                        IconName::ExternalLink
                                                    } else if playing {
                                                        IconName::Pause
                                                    } else {
                                                        IconName::Play
                                                    },
                                                    14.0,
                                                    Palette::accent_fg(),
                                                ))
                                                .when(!use_mpv, |b| b.child("Open in Player")),
                                        )
                                        .when(use_mpv && !is_mock, |el| {
                                            el.child(
                                                div()
                                                    .id("btn-popup-seek-back")
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .h(px(28.0))
                                                    .px(px(7.0))
                                                    .rounded(px(6.0))
                                                    .cursor_pointer()
                                                    .hover(|s| {
                                                        s.bg(Palette::hover_bg())
                                                            .text_color(Palette::text())
                                                    })
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let next =
                                                            (this.preview.preview_time_secs - 5.0).max(0.0);
                                                        this.seek_inline_preview(
                                                            jid_back.clone(),
                                                            sp_back.clone(),
                                                            next,
                                                            dur,
                                                            cx,
                                                        );
                                                    }))
                                                    .child("-5s"),
                                            )
                                            .child(
                                                div()
                                                    .id("btn-popup-seek-fwd")
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .h(px(28.0))
                                                    .px(px(7.0))
                                                    .rounded(px(6.0))
                                                    .cursor_pointer()
                                                    .hover(|s| {
                                                        s.bg(Palette::hover_bg())
                                                            .text_color(Palette::text())
                                                    })
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let next =
                                                            (this.preview.preview_time_secs + 5.0).min(dur);
                                                        this.seek_inline_preview(
                                                            jid_fwd.clone(),
                                                            sp_fwd.clone(),
                                                            next,
                                                            dur,
                                                            cx,
                                                        );
                                                    }))
                                                    .child("+5s"),
                                            )
                                        })
                                        .child(
                                            div()
                                                .pl(px(4.0))
                                                .text_xs()
                                                .text_color(Palette::muted())
                                                .whitespace_nowrap()
                                                .child(format!(
                                                    "{} / {}",
                                                    format_duration(Some(cur_t)),
                                                    format_duration(Some(dur))
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .when(use_mpv, |el| {
                                            el.child(
                                                div()
                                                    .id("btn-popup-mute")
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .w(px(28.0))
                                                    .h(px(28.0))
                                                    .rounded(px(6.0))
                                                    .cursor_pointer()
                                                    .bg(if muted {
                                                        Palette::warn_soft()
                                                    } else {
                                                        rgba(0x00000000)
                                                    })
                                                    .hover(|s| s.bg(Palette::hover_bg()))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.preview.preview_muted = !this.preview.preview_muted;
                                                        this.settings.ui_settings.preview_muted =
                                                            this.preview.preview_muted;
                                                        this.persist_settings();
                                                        if let Some(ref mpv) = this.preview.mpv_player {
                                                            mpv.set_muted(this.preview.preview_muted);
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child(lucide_icon(
                                                        if muted {
                                                            IconName::VolumeX
                                                        } else {
                                                            IconName::Volume2
                                                        },
                                                        14.0,
                                                        if muted {
                                                            Palette::warn()
                                                        } else {
                                                            Palette::muted()
                                                        },
                                                    )),
                                            )
                                        })
                                        .when(!is_mock, |el| {
                                            el.child(
                                                div()
                                                    .id("btn-popup-open-ext")
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .w(px(28.0))
                                                    .h(px(28.0))
                                                    .rounded(px(6.0))
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(Palette::hover_bg()))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if let Err(err) = this
                                                            .backend
                                                            .open_in_default_player(&sp_ext)
                                                        {
                                                            this.set_error(err);
                                                            cx.notify();
                                                        }
                                                    }))
                                                    .child(lucide_icon(
                                                        IconName::ExternalLink,
                                                        13.5,
                                                        Palette::muted(),
                                                    )),
                                            )
                                        }),
                                ),
                        ),
                ),
        )
        .into_any_element()
    }
}
