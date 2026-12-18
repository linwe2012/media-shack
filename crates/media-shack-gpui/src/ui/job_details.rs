use super::app_shell::{format_bytes_pub, format_duration_pub, MediaShackApp};
use crate::db::JobRowSummary;
use crate::models::{
    CleanupOutcome, CompatIssue, CompatIssueKind, CompatOverrides, ContainerFormat, EncodeRecipe,
    JobRecord, JobStatus, OutputConfig, PresetFamily, TrackAction,
};
use crate::queue_ops::PendingJobPatch;
use crate::ui::components::{detail_pill_btn, lucide_icon, modal_backdrop, modal_btn, modal_scroll_region};
use crate::ui::palette::PendingCleanupConsent;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::path::PathBuf;
use std::sync::Arc;

use media_shack_core::queue_ops::copy_review::{CopyActionResult, CopyChoice, CopyDisposition, CopyReview};

pub(in crate::ui) struct CopyReviewPanel {
    job_id: String,
    review: Option<CopyReview>,
    choices: std::collections::BTreeMap<String, CopyDisposition>,
    results: Option<Vec<CopyActionResult>>,
    error: Option<String>,
    busy: bool,
    scroll: ScrollHandle,
    _load_task: Option<Task<()>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum CompatQuickFix {
    AllowPixFmtConvert,
    AllowDeinterlace,
    TonemapHdrToSdr,
    AllowHdrEncode,
    SwitchToRemux,
    SwitchToMkv,
    AllowMp4AudioAac,
    AllowMp4SubMovText,
    OmitIncompatibleTracks,
    ForceOverrideGates,
    SelectVideoStream(usize),
}

impl CompatQuickFix {
    pub(in crate::ui) fn id_suffix(self) -> &'static str {
        match self {
            Self::AllowPixFmtConvert => "pix-fmt",
            Self::AllowDeinterlace => "deinterlace",
            Self::TonemapHdrToSdr => "hdr-sdr",
            Self::AllowHdrEncode => "hdr",
            Self::SwitchToRemux => "remux",
            Self::SwitchToMkv => "mkv",
            Self::AllowMp4AudioAac => "aac",
            Self::AllowMp4SubMovText => "movtext",
            Self::OmitIncompatibleTracks => "omit",
            Self::ForceOverrideGates => "force-override",
            Self::SelectVideoStream(_) => "video-stream",
        }
    }

    pub(in crate::ui) fn label(self) -> &'static str {
        match self {
            Self::AllowPixFmtConvert => "Convert to 4:2:0",
            Self::AllowDeinterlace => "Allow Deinterlace",
            Self::TonemapHdrToSdr => "Convert HDR → SDR",
            Self::AllowHdrEncode => "Allow HDR Output",
            Self::SwitchToRemux => "Switch to Remux",
            Self::SwitchToMkv => "Switch to MKV",
            Self::AllowMp4AudioAac => "Convert Audio to AAC",
            Self::AllowMp4SubMovText => "Convert to mov_text",
            Self::OmitIncompatibleTracks => "Omit Incompatible",
            Self::ForceOverrideGates => "Allow fallbacks",
            Self::SelectVideoStream(_) => "Use this video",
        }
    }

    pub(in crate::ui) fn icon(self) -> IconName {
        match self {
            Self::SwitchToRemux | Self::SwitchToMkv => IconName::Settings,
            Self::ForceOverrideGates => IconName::ShieldCheck,
            _ => IconName::Check,
        }
    }

    pub(in crate::ui) fn status_feedback(self) -> &'static str {
        match self {
            Self::AllowPixFmtConvert => "Enabled 4:2:0 pixel-format conversion.",
            Self::AllowDeinterlace => "Enabled deinterlacing (bwdif).",
            Self::TonemapHdrToSdr => "Enabled HDR → SDR (Rec.709) tonemapping.",
            Self::AllowHdrEncode => "Enabled HDR/wide-gamut output.",
            Self::SwitchToRemux => "Switched job to Remux mode.",
            Self::SwitchToMkv => "Switched job container to MKV.",
            Self::AllowMp4AudioAac => "Enabled AAC audio fallback for MP4.",
            Self::AllowMp4SubMovText => "Enabled mov_text subtitle conversion for MP4.",
            Self::OmitIncompatibleTracks => "Enabled omitting incompatible MP4 tracks.",
            Self::ForceOverrideGates => "Compatibility fallbacks applied.",
            Self::SelectVideoStream(_) => "Video stream selected.",
        }
    }

    #[cfg(test)]
    pub(in crate::ui) fn into_patch(self, job: &JobRecord) -> PendingJobPatch {
        self.into_patch_with_recipe(&job.recipe, &job.compat_overrides)
    }

    pub(in crate::ui) fn into_patch_with_recipe(
        self,
        recipe: &EncodeRecipe,
        job_overrides: &CompatOverrides,
    ) -> PendingJobPatch {
        let mut ov = job_overrides.clone();
        let mut recipe_patch = None;
        match self {
            Self::AllowPixFmtConvert => ov.allow_pix_fmt_convert = true,
            Self::AllowDeinterlace => ov.allow_deinterlace = true,
            Self::TonemapHdrToSdr => {
                ov.tonemap_hdr_to_sdr = true;
                ov.allow_hdr_encode = false;
            }
            Self::AllowHdrEncode => {
                ov.allow_hdr_encode = true;
                ov.tonemap_hdr_to_sdr = false;
            }
            Self::AllowMp4AudioAac => ov.allow_mp4_audio_aac_fallback = true,
            Self::AllowMp4SubMovText => ov.allow_mp4_sub_mov_text_fallback = true,
            Self::OmitIncompatibleTracks => ov.omit_incompatible_tracks = true,
            Self::ForceOverrideGates => ov.force_override_gates = true,
            Self::SelectVideoStream(index) => ov.selected_video_stream = Some(index),
            Self::SwitchToRemux => {
                let mut r = recipe.clone();
                r.family = PresetFamily::Remux;
                recipe_patch = Some(r);
            }
            Self::SwitchToMkv => {
                let mut r = recipe.clone();
                r.container = ContainerFormat::Mkv;
                recipe_patch = Some(r);
            }
        }
        PendingJobPatch {
            compat_overrides: if recipe_patch.is_none() {
                Some(ov)
            } else {
                None
            },
            recipe: recipe_patch,
            destination_path: None,
        }
    }
}

pub(in crate::ui) fn compat_quick_fixes_for_issue(
    iss: &CompatIssue,
    job: &JobRecord,
) -> Vec<CompatQuickFix> {
    compat_quick_fixes_for_issue_with_recipe(iss, &job.recipe, &job.compat_overrides)
}

pub(in crate::ui) fn compat_quick_fixes_for_issue_with_recipe(
    iss: &CompatIssue,
    recipe: &EncodeRecipe,
    job_overrides: &CompatOverrides,
) -> Vec<CompatQuickFix> {
    let eff = recipe.compat_overrides.merge_with(job_overrides);
    let mut out = Vec::new();
    match iss.kind {
        // Hard input problems cannot be fixed by enabling lossy fallbacks.
        // Angle selection lives on the actual video rows in the stream plan.
        CompatIssueKind::NoVideoStream
        | CompatIssueKind::UnreadableInput
        | CompatIssueKind::MultipleMovingVideoStreams => return Vec::new(),
        CompatIssueKind::UnsupportedVideoFeature => {
            if !eff.allow_pix_fmt_convert && issue_mentions_pix_fmt(iss) {
                out.push(CompatQuickFix::AllowPixFmtConvert);
            }
            if !eff.allow_deinterlace && iss.details.contains("Interlaced") {
                out.push(CompatQuickFix::AllowDeinterlace);
            }
            if !eff.allow_hdr_encode
                && !eff.tonemap_hdr_to_sdr
                && iss.summary.contains("HDR")
            {
                out.push(CompatQuickFix::TonemapHdrToSdr);
                out.push(CompatQuickFix::AllowHdrEncode);
            }
            if iss.can_remux && recipe.family != PresetFamily::Remux {
                out.push(CompatQuickFix::SwitchToRemux);
            }
        }
        CompatIssueKind::Mp4IncompatibleAudio => {
            if iss.can_use_mkv && recipe.container != ContainerFormat::Mkv {
                out.push(CompatQuickFix::SwitchToMkv);
            }
            if iss.can_opt_in_fallback && !eff.allow_mp4_audio_aac_fallback {
                out.push(CompatQuickFix::AllowMp4AudioAac);
            }
            if !eff.omit_incompatible_tracks {
                out.push(CompatQuickFix::OmitIncompatibleTracks);
            }
        }
        CompatIssueKind::Mp4IncompatibleSubtitle => {
            if iss.can_use_mkv && recipe.container != ContainerFormat::Mkv {
                out.push(CompatQuickFix::SwitchToMkv);
            }
            if iss.can_opt_in_fallback && !eff.allow_mp4_sub_mov_text_fallback {
                out.push(CompatQuickFix::AllowMp4SubMovText);
            }
            if !eff.omit_incompatible_tracks {
                out.push(CompatQuickFix::OmitIncompatibleTracks);
            }
        }
        CompatIssueKind::Mp4IncompatibleAttachment => {
            if iss.can_use_mkv && recipe.container != ContainerFormat::Mkv {
                out.push(CompatQuickFix::SwitchToMkv);
            }
            if !eff.omit_incompatible_tracks {
                out.push(CompatQuickFix::OmitIncompatibleTracks);
            }
        }
    }
    if !eff.force_override_gates {
        out.push(CompatQuickFix::ForceOverrideGates);
    }
    out
}

pub(in crate::ui) fn compat_quick_fixes_for_job(job: &JobRecord) -> Vec<CompatQuickFix> {
    let mut fixes = Vec::new();
    if let Some(ref plan) = job.plan {
        for iss in &plan.issues {
            for fix in compat_quick_fixes_for_issue(iss, job) {
                if !fixes.contains(&fix) {
                    fixes.push(fix);
                }
            }
        }
    }
    fixes
}

pub(in crate::ui) fn issue_mentions_pix_fmt(iss: &CompatIssue) -> bool {
    iss.kind == CompatIssueKind::UnsupportedVideoFeature
        && (iss.details.contains("pixel format") || iss.details.contains("Unknown pixel format"))
}

fn storyboard_revision_key(job: &JobRecord) -> String {
    let replaced = job.cleanup_outcome == CleanupOutcome::Trashed || job.destination_path == job.source_path;
    format!("{}\u{1f}{}\u{1f}{}", job.source_path, job.input_bytes, u8::from(replaced))
}

impl MediaShackApp {
    fn load_copy_review(&mut self, job_id: String, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let task_job_id = job_id.clone();
        let load_task = cx.spawn(async move |app, cx| {
            let request_job = task_job_id.clone();
            let outcome = cx.background_executor().spawn(async move {
                backend.prepare_staged_copy_review(&request_job)
            }).await;
            let _ = app.update(cx, |this, cx| {
                if let Some(panel) = this.transcode.copy_review.as_mut().filter(|p| p.job_id == task_job_id) {
                    panel.busy = false;
                    match outcome {
                        Ok(Some(review)) => panel.review = Some(review),
                        Ok(None) => panel.error = Some("Matching copies are no longer available for review.".into()),
                        Err(err) => panel.error = Some(err),
                    }
                    cx.notify();
                }
            });
        });
        self.transcode.copy_review = Some(CopyReviewPanel {
            job_id, review: None, choices: Default::default(),
            results: None, error: None, busy: true, scroll: ScrollHandle::new(),
            _load_task: Some(load_task),
        });
        cx.notify();
    }

    pub(in crate::ui) fn open_prepared_copy_review(
        &mut self, job_id: String, review: CopyReview, cx: &mut Context<Self>,
    ) {
        self.transcode.copy_review = Some(CopyReviewPanel {
            job_id, review: Some(review), choices: Default::default(), results: None,
            error: None, busy: false, scroll: ScrollHandle::new(),
            _load_task: None,
        });
        cx.notify();
    }

    pub(in crate::ui) fn close_copy_review(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some(panel) = self.transcode.copy_review.as_ref() {
            if !panel.busy || panel.review.is_none() {
                self.transcode.copy_review = None;
                cx.notify();
            }
            return true;
        }
        false
    }

    pub(in crate::ui) fn render_copy_review_modal(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(panel) = self.transcode.copy_review.as_ref() else { return div().into_any_element() };
        modal_backdrop(
            "review-exact-copies-backdrop",
            cx.listener(|this, _, _, cx| { this.close_copy_review(cx); }),
            div()
                .w(px(580.0)).max_w(relative(0.96)).h(px(510.0)).max_h(relative(0.90))
                .p(px(16.0)).flex().flex_col().gap(px(8.0)).rounded(px(10.0))
                .bg(Palette::surface()).border_1().border_color(Palette::border_strong())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(div().font_weight(FontWeight::SEMIBOLD).child("Review Matching Copies"))
                .child(modal_scroll_region(&panel.scroll, div().id("review-exact-copies-scroll")
                    .child(self.render_copy_review(&panel.job_id, cx))))
                .child(div().flex().justify_end().child(modal_btn(
                    "close-exact-copy-review", "Close", false,
                    cx.listener(|this, _, _, cx| { this.close_copy_review(cx); }),
                ))),
        ).into_any_element()
    }

    fn apply_copy_review(&mut self, job_id: String, cx: &mut Context<Self>) {
        let Some(panel) = self.transcode.copy_review.as_mut().filter(|p| p.job_id == job_id && !p.busy) else { return };
        let Some(review) = panel.review.as_ref() else { return };
        let choices: Vec<_> = panel.choices.iter().filter(|(_, disposition)| !matches!(disposition, CopyDisposition::Keep))
            .map(|(path, disposition)| CopyChoice { path: path.clone(), disposition: *disposition }).collect();
        if choices.is_empty() { return; }
        let token = review.token.clone();
        panel.busy = true;
        let backend = self.backend.clone();
        cx.spawn(async move |app, cx| {
            let request_job = job_id.clone();
            let outcome = cx.background_executor().spawn(async move {
                backend.apply_staged_copy_review(&request_job, &token, choices)
            }).await;
            let _ = app.update(cx, |this, cx| {
                if let Some(panel) = this.transcode.copy_review.as_mut().filter(|p| p.job_id == job_id) {
                    panel.busy = false;
                    match outcome {
                        Ok(results) => panel.results = Some(results),
                        Err(err) => panel.error = Some(err),
                    }
                    cx.notify();
                }
            });
        }).detach();
        cx.notify();
    }

    fn render_copy_review(&self, job_id: &str, cx: &mut Context<Self>) -> AnyElement {
        let panel = self.transcode.copy_review.as_ref().filter(|p| p.job_id == job_id);
        let mut section = div().w_full().min_w_0().flex().flex_col().gap(px(5.0))
            .child(div().text_xs().child("Replace keeps a backup. Delete moves the original to Trash."));
        if let Some(panel) = panel {
            if let Some(error) = &panel.error {
                section = section.child(div().text_xs().text_color(Palette::muted()).child(error.clone()));
            } else if let Some(results) = &panel.results {
                for row in results {
                    let result = row.error.clone().unwrap_or_else(|| row.backup_path.as_ref()
                        .map(|path| format!("Replaced; backup: {path}")).unwrap_or_else(|| "Moved to Trash".into()));
                    section = section.child(div().text_xs().child(format!("{}: {result}", row.path)));
                }
                return section.into_any_element();
            } else if let Some(review) = &panel.review {
                for (index, row) in review.rows.iter().enumerate() {
                    let selected = panel.choices.get(&row.path).copied().unwrap_or(CopyDisposition::Keep);
                    let mut buttons = div().flex().flex_wrap().gap(px(4.0));
                    for (label, icon, action, blocked) in [
                        ("Keep", IconName::Layers, CopyDisposition::Keep, None),
                        ("Replace", IconName::ShieldCheck, CopyDisposition::Replace, row.replace_blocked.as_deref()),
                        ("Delete", IconName::Trash, CopyDisposition::Delete, row.delete_blocked.as_deref()),
                    ] {
                        if blocked.is_some() || panel.busy {
                            buttons = buttons.child(div().px(px(8.0)).py(px(4.0)).text_xs().text_color(Palette::muted()).child(label));
                        } else {
                            let path = row.path.clone();
                            let id = job_id.to_owned();
                            buttons = buttons.child(detail_pill_btn(
                                SharedString::from(format!("copy-review-{index}-{label}")),
                                icon, label, std::mem::discriminant(&selected) == std::mem::discriminant(&action),
                                cx.listener(move |this, _, _, cx| {
                                    if let Some(p) = this.transcode.copy_review.as_mut().filter(|p| p.job_id == id && !p.busy) {
                                        p.choices.insert(path.clone(), action);
                                        cx.notify();
                                    }
                                }),
                            ));
                        }
                    }
                    let mut item = div().min_w_0().flex().flex_col().gap(px(2.0))
                        .child(div().text_xs().child(row.path.clone())).child(buttons);
                    if let Some(path) = row.replacement_path.as_ref().filter(|_| row.replace_blocked.is_none()) {
                        item = item.child(div().text_xs().text_color(Palette::muted()).child(format!("New file: {path}")));
                    }
                    if let Some(reason) = &row.replace_blocked {
                        item = item.child(div().text_xs().text_color(Palette::muted()).child(format!("Replace: {reason}")));
                    }
                    if let Some(reason) = &row.delete_blocked {
                        item = item.child(div().text_xs().text_color(Palette::muted()).child(format!("Delete: {reason}")));
                    }
                    section = section.child(item);
                }
                let has_choice = panel.choices.values().any(|d| !matches!(d, CopyDisposition::Keep));
                if has_choice && !panel.busy {
                    let id = job_id.to_owned();
                    section = section.child(detail_pill_btn(
                        "apply-copy-review", IconName::FileCheck, "Apply choices", true,
                        cx.listener(move |this, _, _, cx| this.apply_copy_review(id.clone(), cx)),
                    ));
                } else {
                    section = section.child(div().px(px(8.0)).py(px(4.0)).text_xs().text_color(Palette::muted())
                        .child(if panel.busy { "Applying…" } else { "Apply choices" }));
                }
                return section.into_any_element();
            } else if panel.busy {
                return section.child(div().text_xs().child("Checking matching copies…")).into_any_element();
            }
        }
        let id = job_id.to_owned();
        section.child(detail_pill_btn(
            "open-copy-review", IconName::Layers, "Review Matching Copies", true,
            cx.listener(move |this, _, _, cx| this.load_copy_review(id.clone(), cx)),
        )).into_any_element()
    }

    pub(in crate::ui) fn reload_probe_for_job(
        &mut self,
        job_id: String,
        queue_id: String,
        cx: &mut Context<Self>,
    ) {
        if !self
            .transcode
            .probe_reload_in_flight_job_ids
            .insert(job_id.clone())
        {
            return;
        }
        let generation = {
            let current = self.tab_rows_load_gen.entry(queue_id.clone()).or_default();
            *current = current.wrapping_add(1);
            *current
        };
        cx.notify();
        let backend = self.backend.clone();
        let jid = job_id.clone();
        let qid = queue_id.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    backend.reload_ffprobe_for_job(&jid)?;
                    backend.load_tab_rows(&qid)
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.transcode.probe_reload_in_flight_job_ids.remove(&job_id);
                if app.tab_rows_load_gen.get(&queue_id).copied() != Some(generation) {
                    return;
                }
                match res {
                    Ok(rows) => {
                        app.tab_rows_cache.insert(queue_id.clone(), Arc::new(rows));
                        app.last_from_cache = false;
                        if app.active_queue_id() == queue_id {
                            app.rebuild_filtered_cache();
                        }
                        if app.transcode.detail_job_id.as_deref() == Some(job_id.as_str()) {
                            app.transcode.detail_job_id = None;
                            app.ensure_detail_job_loaded(&job_id, cx);
                        }
                        // A fresh probe may return identical metadata. Its
                        // completion, unlike admission, is not otherwise visible.
                        app.set_status("Reloaded ffprobe metadata.");
                    }
                    Err(err) => app.set_error(err),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::ui) fn apply_compat_quick_fix(
        &mut self,
        job: &JobRecord,
        effective_recipe: &EncodeRecipe,
        fix: CompatQuickFix,
        cx: &mut Context<Self>,
    ) {
        let patch = fix.into_patch_with_recipe(effective_recipe, &job.compat_overrides);
        match self.backend.update_pending_job(&job.id, patch) {
            Ok(updated) => {
                if self.transcode.detail_job_id.as_deref() == Some(updated.id.as_str()) {
                    self.transcode.detail_job_record = Some(updated.clone());
                }
                if updated.plan.as_ref().is_some_and(|p| p.is_ready) {
                    self.set_status(fix.status_feedback());
                } else {
                    let reason = updated.error_message.as_deref()
                        .or_else(|| updated.plan.as_ref()?.issues.first().map(|i| i.summary.as_str()))
                        .unwrap_or("Check the stream plan before encoding.");
                    self.set_status(format!("{} {}", fix.status_feedback(), reason));
                }
                self.reload_meta_only(cx);
                let qid = self.active_queue_id();
                if !qid.is_empty() {
                    self.ensure_tab_rows_loaded(&qid, true, cx);
                    self.ensure_queue_jobs_loaded(&qid, true, cx);
                }
            }
            Err(err) => self.set_error(err),
        }
        cx.notify();
    }

    pub(super) fn ensure_detail_job_loaded(&mut self, job_id: &str, cx: &mut Context<Self>) {
        if self.transcode.detail_job_id.as_deref() == Some(job_id) && self.transcode.detail_job_record.is_some() {
            return;
        }
        self.transcode.detail_job_id = Some(job_id.to_string());
        self.transcode.detail_job_record = self.backend.get_job(job_id).ok().flatten();
        if let Some(ref job) = self.transcode.detail_job_record {
            let sp = job.source_path.clone();
            let key = storyboard_revision_key(job);
            let dur = job
                .probe
                .as_ref()
                .and_then(|p| p.format.duration_secs)
                .unwrap_or(60.0);
            if !sp.starts_with("mock://")
                && self
                    .preview.storyboard_frames
                    .as_ref()
                    .map(|(p, _)| p != &key)
                    .unwrap_or(true)
            {
                self.load_storyboard_for_job(job_id, &sp, &key, dur, cx);
            }
        }
    }

    pub(in crate::ui) fn reload_detail_job(&mut self, job_id: &str, cx: &mut Context<Self>) {
        if self.transcode.detail_job_id.as_deref() != Some(job_id) {
            self.transcode.detail_job_record = None;
            self.ensure_detail_job_loaded(job_id, cx);
            return;
        }
        if let Ok(fresh) = self.backend.get_job(job_id) {
            self.transcode.detail_job_record = fresh;
        }
    }

    pub(in crate::ui) fn open_job_recipe_modal(
        &mut self,
        job_id: &str,
        fallback_job: Option<JobRecord>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let job = self
            .backend
            .get_job(job_id)
            .ok()
            .flatten()
            .or(fallback_job);
        let Some(j) = job else {
            return;
        };
        let is_listed = j.status == JobStatus::Listed;
        let mut recipe = if is_listed {
            self.active_tab()
                .map(|t| t.recipe.clone())
                .unwrap_or_else(|| j.recipe.clone())
        } else {
            j.recipe.clone()
        };
        let eff_ov = recipe.compat_overrides.merge_with(&j.compat_overrides);
        recipe.compat_overrides = eff_ov.clone();
        let custom_flags = recipe.custom_flags.clone().unwrap_or_default();
        let can_apply = j.status.accepts_waiting_settings();
        let is_mock = j.source_path.starts_with("mock://");
        let src_exists = !is_mock && std::path::Path::new(&j.source_path).is_file();
        let output_only = !is_mock
            && !src_exists
            && j.status == JobStatus::Completed
            && !j.destination_path.trim().is_empty()
            && std::path::Path::new(&j.destination_path).is_file();
        let can_requeue = !is_mock && (src_exists || output_only);
        let requeue_block_reason = if is_mock {
            Some("Sample/mock items cannot be re-queued.".to_string())
        } else if !src_exists && !output_only {
            Some("No existing source file or completed output was found on disk.".to_string())
        } else {
            None
        };
        let initial_dest = if is_listed {
            self.active_tab()
                .map(|tab| {
                    let src_path = std::path::Path::new(&j.source_path);
                    let dest_root = tab
                        .destination_root
                        .as_deref()
                        .map(std::path::PathBuf::from)
                        .unwrap_or_else(|| {
                            let derived =
                                media_shack_core::planner::derive_destination_root_from_job(
                                    std::path::Path::new(&j.destination_path),
                                    std::path::Path::new(&j.source_rel_path),
                                );
                            if derived.as_os_str().is_empty() {
                                src_path
                                    .parent()
                                    .unwrap_or_else(|| std::path::Path::new("."))
                                    .to_path_buf()
                            } else {
                                derived
                            }
                        });
                    let mut reserved = std::collections::HashSet::new();
                    media_shack_core::planner::resolve_destination_path_with_config(
                        src_path,
                        std::path::Path::new(&j.source_rel_path),
                        &dest_root,
                        &recipe,
                        &tab.output_config,
                        &mut reserved,
                    )
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|_| j.destination_path.clone())
                })
                .unwrap_or_else(|| j.destination_path.clone())
        } else {
            j.destination_path.clone()
        };
        let file_name = std::path::Path::new(&j.source_path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&j.source_rel_path)
            .to_string();
        let status_label = match j.status {
            JobStatus::Listed => "Ready",
            JobStatus::Ready => "In Queue",
            JobStatus::Queued => "In Queue",
            JobStatus::Probing => "Probing",
            JobStatus::Encoding => "Encoding",
            JobStatus::Verifying => "Verifying",
            JobStatus::Publishing => "Publishing",
            JobStatus::Completed => "Done",
            JobStatus::NeedsAttention => "Needs Review",
            JobStatus::Failed => "Failed",
            JobStatus::Canceled => "Canceled",
            JobStatus::Interrupted => "Interrupted",
            JobStatus::BelowSavingsTarget => "Low Savings",
        }
        .to_string();

        self.transcode.job_edit_scroll_handle = ScrollHandle::new();
        self.transcode.job_edit_collapsed_sections.clear();
        self.transcode.job_edit_help = None;
        self.transcode.modal_scroll_focus_pending = true;
        self.transcode.job_edit_id = Some(j.id.clone());
        self.transcode.job_edit_recipe = recipe;
        self.transcode.job_edit_compat_overrides = eff_ov;
        self.transcode.job_edit_file_name = file_name;
        self.transcode.job_edit_status_label = status_label;
        self.transcode.job_edit_is_listed = is_listed;
        self.transcode.job_edit_source_path = j.source_path.clone();
        self.transcode.job_edit_source_rel_path = j.source_rel_path.clone();
        self.transcode.job_edit_auto_dest = true;
        self.transcode.job_edit_confirm_dup_requeue = false;
        self.transcode.job_edit_preset_editor_open = false;
        self.transcode.job_edit_preset_overwrite_id = None;
        self.transcode.job_edit_confirm_delete_preset_id = None;
        self.transcode.job_edit_custom_flags_menu_open = false;
        self.transcode.job_edit_orig_dest = initial_dest.clone();
        self.transcode.job_edit_can_apply = can_apply;
        self.transcode.job_edit_can_requeue = can_requeue;
        self.transcode.job_edit_requeue_block_reason = requeue_block_reason;
        self.transcode.job_edit_dest_input.update(cx, |s, cx| {
            s.set_value(initial_dest, window, cx);
        });
        self.transcode.job_edit_custom_flags_input.update(cx, |s, cx| {
            s.set_value(custom_flags, window, cx);
        });
        self.transcode.job_edit_preset_name_input.update(cx, |s, cx| {
            s.set_value(String::new(), window, cx);
        });
        cx.notify();
    }

    pub(super) fn load_storyboard_for_job(
        &mut self,
        job_id: &str,
        source_path: &str,
        revision_key: &str,
        duration_secs: f64,
        cx: &mut Context<Self>,
    ) {
        let sp = source_path.to_string();
        let key = revision_key.to_string();
        let jid = job_id.to_string();
        self.preview.storyboard_loading = true;
        self.preview.storyboard_error = None;
        let backend = self.backend.clone();
        self.preview.storyboard_task = Some(cx.spawn(async move |this, cx| {
            let sp_bg = sp.clone();
            let res = cx
                .background_executor()
                .spawn(async move { backend.extract_storyboard_frames(&sp_bg, duration_secs) })
                .await;
            let _ = this.update(cx, |app, cx| {
                let still_current = app.transcode.detail_job_id.as_deref() == Some(jid.as_str())
                    && app.transcode.detail_job_record.as_ref().map(storyboard_revision_key).as_deref() == Some(key.as_str());
                if !still_current { return; }
                app.preview.storyboard_loading = false;
                match res {
                    Ok(frames) => {
                        app.preview.storyboard_frames = Some((key, frames));
                        app.preview.storyboard_error = None;
                    }
                    Err(err) => app.preview.storyboard_error = Some(err),
                }
                cx.notify();
            });
        }));
    }

    pub(super) fn run_enqueue_with_consent(
        &mut self,
        queue_id: &str,
        job_ids: &[String],
        reviewed_batch: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.run_admit_jobs_with_consent(queue_id, job_ids, reviewed_batch, true, cx);
    }

    pub(super) fn run_admit_jobs_with_consent(
        &mut self,
        queue_id: &str,
        job_ids: &[String],
        reviewed_batch: Option<String>,
        start_now: bool,
        cx: &mut Context<Self>,
    ) {
        if !job_ids.is_empty() {
            self.launch_queue(queue_id, job_ids, reviewed_batch, start_now, cx);
        }
    }

    pub(super) fn run_start_queue_with_consent(
        &mut self,
        queue_id: &str,
        reviewed_batch: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.launch_queue(queue_id, &[], reviewed_batch, true, cx);
    }

    fn launch_queue(
        &mut self,
        queue_id: &str,
        job_ids: &[String],
        reviewed_batch: Option<String>,
        start_now: bool,
        cx: &mut Context<Self>,
    ) {
        if self.transcode.queue_launch_in_flight || self.transcode.pending_cleanup_consent.is_some() {
            return;
        }
        if !self.flush_active_tab_setup_sync(Some(queue_id), cx) {
            return;
        }
        let queue_id = queue_id.to_owned();
        let job_ids = job_ids.to_vec();
        self.transcode.queue_launch_in_flight = true;
        cx.notify();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let (queue_id, job_ids, result) = cx.background_executor().spawn(async move {
                let result = if job_ids.is_empty() {
                    backend.start_queue(&queue_id, reviewed_batch.as_deref())
                } else {
                    backend.enqueue_jobs(&queue_id, &job_ids, reviewed_batch.as_deref(), start_now)
                };
                (queue_id, job_ids, result)
            }).await;
            let _ = this.update(cx, |app, cx| {
                app.transcode.queue_launch_in_flight = false;
                match result {
                    Ok(resp) if resp.requires_cleanup_consent => {
                        app.transcode.pending_cleanup_consent = Some(PendingCleanupConsent {
                            response: Arc::new(resp),
                            queue_id: Some(queue_id),
                            job_ids,
                            start_now,
                        });
                    }
                    Ok(_) if job_ids.is_empty() => {
                        if app.active_queue_id() != queue_id {
                            app.set_status("Queue started.");
                        }
                        app.reload_meta_only(cx);
                    }
                    Ok(resp) => {
                        if app.active_queue_id() == queue_id {
                            for id in &resp.accepted_input_ids {
                                app.transcode.queue_checked_ids.remove(id);
                                app.selected_ids.remove(id);
                            }
                            app.persist_selected_ids();
                        }
                        let accepted = resp.accepted_input_ids.len();
                        if let Some(reason) = resp.skipped_errors.first() {
                            app.set_error(format!(
                                "Queued {accepted}, skipped {}. {reason}", resp.skipped_input_ids.len()
                            ));
                        } else {
                            app.set_status(format!("Queued {accepted} job(s)."));
                        }
                        app.reload_meta_only(cx);
                        app.ensure_tab_rows_loaded(&queue_id, true, cx);
                    }
                    Err(err) => app.set_error(err),
                }
                cx.notify();
            });
        }).detach();
    }

    pub(super) fn run_start_all_ready_queues(
        &mut self,
        consent_confirmed: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        if !self.flush_active_tab_setup_sync(None, cx) {
            return;
        }
        match self.backend.start_all_ready_queues(consent_confirmed) {
            Ok(resp) => {
                if resp.requires_cleanup_consent {
                    self.transcode.pending_cleanup_consent = Some(PendingCleanupConsent {
                        response: Arc::new(resp),
                        queue_id: None,
                        job_ids: Vec::new(),
                        start_now: true,
                    });
                } else {
                    self.set_status("Started all ready encode queues.");
                    self.reload_meta_only(cx);
                }
            }
            Err(err) => self.set_error(err),
        }
        cx.notify();
    }

    fn current_preflight_inputs(
        &self,
        cx: &Context<Self>,
    ) -> Option<(String, OutputConfig, Option<String>)> {
        let tab = self.active_tab()?;
        let tmpl = self.transcode.output_tmpl_input.read(cx).value().trim().to_string();
        let rx_f = self.transcode.regex_find_input.read(cx).value().trim().to_string();
        let rx_r = self.transcode.regex_replace_input.read(cx).value().to_string();
        let mut cfg = tab.output_config.clone();
        cfg.path_template = if tmpl.is_empty() { None } else { Some(tmpl) };
        cfg.regex_find = if rx_f.is_empty() { None } else { Some(rx_f) };
        cfg.regex_replace = if rx_r.is_empty() { None } else { Some(rx_r) };
        Some((tab.id.clone(), cfg, tab.destination_root.clone()))
    }

    pub(super) fn run_active_preflight_check(&mut self, cx: &mut Context<Self>) {
        if self.transcode.preflight_in_flight {
            return;
        }
        let Some(inputs) = self.current_preflight_inputs(cx) else {
            return;
        };
        self.transcode.preflight_report = None;
        self.transcode.preflight_in_flight = true;
        cx.notify();
        let backend = self.backend.clone();
        let (queue_id, cfg, root) = inputs.clone();
        let sequence = self.transcode.tab_setup_sync.current_seq();
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move {
                backend.check_queue_preflight(&queue_id, Some(cfg), root)
            }).await;
            let _ = this.update(cx, |app, cx| {
                app.transcode.preflight_in_flight = false;
                if app.transcode.tab_setup_sync.current_seq() != sequence
                    || app.current_preflight_inputs(cx).as_ref() != Some(&inputs)
                {
                    cx.notify();
                    return;
                }
                match result {
                    Ok(report) => {
                        // The inline report owns its summary. A hard block
                        // also needs to be findable after a sidebar/tab switch.
                        if !report.ok {
                            app.set_error(report.blocking_errors.first().cloned()
                                .unwrap_or_else(|| "Preflight check failed.".to_string()));
                        }
                        app.transcode.preflight_report = Some(report);
                    }
                    Err(err) => app.set_error(err),
                }
                cx.notify();
            });
        }).detach();
    }

    fn resolve_video_review(&mut self, id: String, action: &'static str, cx: &mut Context<Self>) {
        if !self.transcode.video_reviews_in_flight.insert(id.clone()) {
            return;
        }
        self.release_inline_preview_handles();
        let backend = self.backend.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let job_id = id.clone();
            let result = cx.background_executor().spawn(async move {
                backend.resolve_staged_publish(&job_id, action, None, true)
            }).await;
            let _ = this.update(cx, |app, cx| {
                app.transcode.video_reviews_in_flight.remove(&id);
                match result {
                    Ok(job) => {
                        if app.transcode.detail_job_id.as_ref() == Some(&id) {
                            app.reload_detail_job(&id, cx);
                        }
                        app.set_status(job.status_reason.unwrap_or_else(|| "Original kept.".into()));
                        app.reload_meta_only(cx);
                    }
                    Err(e) => app.set_error(e),
                }
                cx.notify();
            });
        }).detach();
    }

    pub(super) fn render_job_record_detail_sections(
        &self,
        row: &JobRowSummary,
        full_job: Option<&JobRecord>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut cards: Vec<AnyElement> = Vec::new();
        let job_id = row.id.clone();
        let source_path = row.source_path.clone();
        let dur_secs = row.duration_secs.unwrap_or(60.0);

        // 1. Job Actions Card (Edit, Enqueue/Dequeue/Retry, Staged Publish / Replace / Revert, Sample & Compare)
        let effective_status = full_job.map(|j| j.status).unwrap_or(row.status);
        let is_editable = full_job
            .map(|j| j.status.is_pending_editable())
            .unwrap_or(matches!(
                effective_status,
                JobStatus::Listed
                    | JobStatus::Ready
                    | JobStatus::Queued
                    | JobStatus::NeedsAttention
                    | JobStatus::Failed
                    | JobStatus::Canceled
                    | JobStatus::Interrupted
            ));
        let has_staged = full_job.and_then(|j| j.staged_path.as_ref()).is_some();
        // A confirm_replace job has already published its output. The staged path is
        // retained as recovery metadata, so only the two meaningful resolutions are
        // offered here; publish/discard/fault-tolerant actions target a nonexistent stage.
        let staged_confirm_replace =
            full_job.is_some_and(|job| {
                job.error_stage.as_deref() == Some("confirm_replace")
                    && job.staged_path.as_ref().is_none_or(|path| !std::path::Path::new(path).is_file())
                    && std::path::Path::new(&job.destination_path).is_file()
                    && !media_shack_core::platform::paths_refer_to_same_file(
                        std::path::Path::new(&job.source_path),
                        std::path::Path::new(&job.destination_path),
                    )
            });
        let is_completed = effective_status == JobStatus::Completed;
        let can_replace = is_completed
            && full_job
                .map(|j| {
                    j.source_path != j.destination_path
                        && std::path::Path::new(&j.source_path).is_file()
                })
                .unwrap_or(false);
        let can_revert = is_completed
            && full_job
                .map(|j| {
                    j.cleanup_outcome != CleanupOutcome::Trashed
                        && j.source_path != j.destination_path
                        && std::path::Path::new(&j.source_path).is_file()
                })
                .unwrap_or(false);
        let orig_replaced = full_job.is_some_and(|j| {
            j.status == JobStatus::Completed
                && (j.cleanup_outcome == CleanupOutcome::Trashed
                    || j.destination_path == j.source_path)
        }) || row.is_replaced;
        let can_reveal_original =
            !source_path.is_empty() && !source_path.starts_with("mock://") && !orig_replaced;
        let output_reveal_path: Option<String> = full_job.and_then(|j| {
            if j.status == JobStatus::Completed && !j.destination_path.is_empty() {
                Some(j.destination_path.clone())
            } else {
                j.staged_path.clone().filter(|p| !p.is_empty())
            }
        });

        let mut queue_recipe_btns: Vec<AnyElement> = Vec::new();
        if effective_status == JobStatus::Listed {
            let jid = job_id.clone();
            let qid = self.active_queue_id();
            queue_recipe_btns.push(
                detail_pill_btn(
                    "jd-enqueue",
                    IconName::Play,
                    "Enqueue & Start",
                    true,
                    cx.listener(move |this, _, _, cx| {
                        this.run_enqueue_with_consent(&qid, std::slice::from_ref(&jid), None, cx);
                    }),
                )
                .into_any_element(),
            );
        } else {
            let jid = job_id.clone();
            let qid = self.active_queue_id();
            queue_recipe_btns.push(
                detail_pill_btn(
                    "jd-requeue",
                    IconName::Copy,
                    "Re-queue Copy",
                    false,
                    cx.listener(move |this, _, _, cx| {
                        this.run_enqueue_with_consent(&qid, std::slice::from_ref(&jid), None, cx);
                    }),
                )
                .into_any_element(),
            );
        }
        if matches!(effective_status, JobStatus::Ready | JobStatus::Queued) {
            let jid = job_id.clone();
            queue_recipe_btns.push(
                detail_pill_btn(
                    "jd-dequeue",
                    IconName::RotateCcw,
                    "Dequeue",
                    false,
                    cx.listener(move |this, _, _, cx| {
                        this.dequeue_and_keep_files(vec![jid.clone()], cx);
                    }),
                )
                .into_any_element(),
            );
        }
        if matches!(
            effective_status,
            JobStatus::Failed
                | JobStatus::Interrupted
                | JobStatus::Canceled
                | JobStatus::NeedsAttention
        ) {
            let has_plan_issues = full_job
                .and_then(|j| j.plan.as_ref())
                .is_some_and(|p| !p.is_ready);
            let jid = job_id.clone();
            queue_recipe_btns.push(
                detail_pill_btn(
                    "jd-retry",
                    IconName::RefreshCw,
                    "Retry Job",
                    !has_plan_issues,
                    cx.listener(move |this, _, _, cx| {
                        match this.backend.retry_jobs(std::slice::from_ref(&jid)) {
                            Ok(n) => {
                                this.transcode.detail_job_id = None;
                                this.set_status(format!("Retried {n} job(s)."));
                                this.reload_meta_only(cx);
                            }
                            Err(err) => this.set_error(err),
                        }
                        cx.notify();
                    }),
                )
                .into_any_element(),
            );
        }
        if effective_status == JobStatus::Failed
            && !full_job.is_some_and(|j| j.recipe.tolerant_decode)
        {
            let jid = job_id.clone();
            queue_recipe_btns.push(
                detail_pill_btn(
                    "jd-retry-tolerant",
                    IconName::RefreshCw,
                    "Retry Tolerant",
                    false,
                    cx.listener(move |this, _, _, cx| {
                        match this.backend.retry_jobs_tolerant(std::slice::from_ref(&jid)) {
                            Ok(n) => {
                                this.transcode.detail_job_id = None;
                                this.set_status(format!(
                                    "Retrying {n} job(s) with tolerant decode."
                                ));
                                this.reload_meta_only(cx);
                            }
                            Err(err) => this.set_error(err),
                        }
                        cx.notify();
                    }),
                )
                .into_any_element(),
            );
        }
        {
            let full_opt = full_job.cloned();
            let jid = job_id.clone();
            queue_recipe_btns.push(
                detail_pill_btn(
                    "jd-edit-job",
                    IconName::Pencil,
                    if effective_status == JobStatus::Listed {
                        "Enqueue with Recipe"
                    } else if is_editable {
                        "Edit Recipe / Dest"
                    } else {
                        "View / Re-queue Recipe"
                    },
                    false,
                    cx.listener(move |this, _, window, cx| {
                        this.open_job_recipe_modal(&jid, full_opt.clone(), window, cx);
                    }),
                )
                .into_any_element(),
            );
        }
        {
            let jid = job_id.clone();
            queue_recipe_btns.push(
                detail_pill_btn(
                    "jd-forward",
                    IconName::Send,
                    "Forward →",
                    false,
                    cx.listener(move |this, _, _, cx| {
                        this.forward_targets = Some(vec![jid.clone()]);
                        cx.notify();
                    }),
                )
                .into_any_element(),
            );
        }

        let mut inspect_btns: Vec<AnyElement> = Vec::new();
        let mut files_source_btns: Vec<AnyElement> = Vec::new();
        if !source_path.starts_with("mock://") {
            let jid_pr = job_id.clone();
            let qid_pr = row.queue_id.clone();
            if !orig_replaced {
                let jid_s = job_id.clone();
                let jid_c = job_id.clone();
                inspect_btns.push(
                    detail_pill_btn(
                        "jd-sample",
                        IconName::Sparkles,
                        "15s Sample",
                        false,
                        cx.listener(move |this, _, _, cx| {
                            match this.backend.request_sample_preview(&jid_s, Some(0.0)) {
                                Ok(st) => {
                                    this.preview.compare_state.sample_state = Some(st);
                                    this.preview.preview_compare_open = true;
                                    this.start_sample_poll_timer(&jid_s, cx);
                                }
                                Err(err) => this.set_error(err),
                            }
                            cx.notify();
                        }),
                    )
                    .into_any_element(),
                );
                inspect_btns.push(
                    detail_pill_btn(
                        "jd-compare",
                        IconName::Columns2,
                        "Live Delta Window",
                        false,
                        cx.listener(move |this, _, _, cx| {
                            this.open_preview_compare_for_job(&jid_c, cx);
                        }),
                    )
                    .into_any_element(),
                );
            }
            inspect_btns.push(
                detail_pill_btn(
                    "jd-reprobe",
                    IconName::RotateCcw,
                    "Reload Probe",
                    false,
                    cx.listener(move |this, _, _, cx| {
                        this.reload_probe_for_job(jid_pr.clone(), qid_pr.clone(), cx);
                    }),
                )
                .into_any_element(),
            );

            if orig_replaced {
                if let Some(out_path) = output_reveal_path
                    .clone()
                    .or_else(|| (!source_path.is_empty()).then(|| source_path.clone()))
                {
                    let open_path = out_path.clone();
                    files_source_btns.push(
                        detail_pill_btn(
                            "jd-reveal-output",
                            IconName::FolderOpen,
                            "Reveal Video",
                            false,
                            cx.listener(move |this, _, _, cx| {
                                if let Err(err) = this.backend.reveal_output(&out_path) {
                                    this.set_error(err);
                                }
                                cx.notify();
                            }),
                        )
                        .into_any_element(),
                    );
                    files_source_btns.push(
                        detail_pill_btn(
                            "jd-open-default-player",
                            IconName::ExternalLink,
                            "Open in Default Player",
                            false,
                            cx.listener(move |this, _, _, cx| {
                                if let Err(err) = this.backend.open_in_default_player(&open_path) {
                                    this.set_error(err);
                                }
                                cx.notify();
                            }),
                        )
                        .into_any_element(),
                    );
                }
            } else {
                if can_reveal_original {
                    let sp_rev = source_path.clone();
                    files_source_btns.push(
                        detail_pill_btn(
                            "jd-reveal-original",
                            IconName::FolderOpen,
                            "Reveal Original",
                            false,
                            cx.listener(move |this, _, _, cx| {
                                if let Err(err) = this.backend.reveal_output(&sp_rev) {
                                    this.set_error(err);
                                }
                                cx.notify();
                            }),
                        )
                        .into_any_element(),
                    );
                }
                if let Some(out_path) = output_reveal_path.clone() {
                    files_source_btns.push(
                        detail_pill_btn(
                            "jd-reveal-output",
                            IconName::ExternalLink,
                            "Reveal Output",
                            false,
                            cx.listener(move |this, _, _, cx| {
                                if let Err(err) = this.backend.reveal_output(&out_path) {
                                    this.set_error(err);
                                }
                                cx.notify();
                            }),
                        )
                        .into_any_element(),
                    );
                }
            }
            if !orig_replaced
                && !matches!(
                    effective_status,
                    JobStatus::Probing
                        | JobStatus::Encoding
                        | JobStatus::Verifying
                        | JobStatus::Publishing
                )
            {
                let jid_ren = job_id.clone();
                let jid_del = job_id.clone();
                files_source_btns.push(
                    detail_pill_btn(
                        "jd-rename-video",
                        IconName::Pencil,
                        "Rename Video…",
                        false,
                        cx.listener(move |this, _, window, cx| {
                            this.open_rename_video_modal(jid_ren.clone(), window, cx);
                        }),
                    )
                    .into_any_element(),
                );
                files_source_btns.push(
                    detail_pill_btn(
                        "jd-delete-video",
                        IconName::Trash,
                        "Delete Video…",
                        false,
                        cx.listener(move |this, _, _, cx| {
                            this.open_delete_source_modal(vec![jid_del.clone()], cx);
                        }),
                    )
                    .into_any_element(),
                );
            }
        }

        let mut output_staging_btns: Vec<AnyElement> = Vec::new();
        if has_staged {
            if full_job.is_some_and(|job| job.error_stage.as_deref() == Some("exact_copy_review")) {
                let review_job_id = job_id.clone();
                output_staging_btns.push(detail_pill_btn(
                    "open-copy-review", IconName::Layers, "Review Matching Copies", true,
                    cx.listener(move |this, _, _, cx| this.load_copy_review(review_job_id.clone(), cx)),
                ).into_any_element());
                let id = job_id.clone();
                output_staging_btns.push(detail_pill_btn(
                    "copy-review-save-separate", IconName::FileCheck, "Save encoded output separately", false,
                    cx.listener(move |this, _, _, cx| {
                        if this.transcode.copy_review.as_ref().is_some_and(|panel| panel.job_id == id && panel.busy) {
                            return;
                        }
                        let backend = this.backend.clone();
                        let id = id.clone();
                        cx.spawn(async move |app, cx| {
                            let result = cx.background_executor().spawn(async move {
                                backend.resolve_staged_publish(&id, "keep_both", None, true)
                            }).await;
                            let _ = app.update(cx, |app, cx| {
                                match result {
                                    Ok(_) => app.reload_meta_only(cx),
                                    Err(error) => app.set_error(error),
                                }
                                cx.notify();
                            });
                        }).detach();
                    }),
                ).into_any_element());
            } else if let Some(job) = full_job.filter(|j| j.error_stage.as_deref() == Some("video_gap_review")) {
                output_staging_btns.push(
                    div().w_full().text_xs().text_color(Palette::muted())
                        .child(job.error_message.clone().unwrap_or_else(|| "Review recovered video. Original kept.".into()))
                        .into_any_element(),
                );
                if self.transcode.video_reviews_in_flight.contains(&job_id) {
                    output_staging_btns.push(div().text_xs().child("Resolving reviewed output…").into_any_element());
                } else {
                    let keep = job_id.clone();
                    let discard = job_id.clone();
                    output_staging_btns.push(detail_pill_btn(
                        "jd-video-keep", IconName::Layers, "Keep Both", true,
                        cx.listener(move |this, _, _, cx| this.resolve_video_review(keep.clone(), "keep_both", cx)),
                    ).into_any_element());
                    output_staging_btns.push(detail_pill_btn(
                        "jd-video-discard", IconName::Trash, "Discard Staged", false,
                        cx.listener(move |this, _, _, cx| this.resolve_video_review(discard.clone(), "discard_staged", cx)),
                    ).into_any_element());
                }
            } else if staged_confirm_replace {
                let jid_replace = job_id.clone();
                let jid_keep = job_id.clone();
                output_staging_btns.push(
                    div()
                        .w_full()
                        .text_xs()
                        .text_color(Palette::muted())
                        .child("Encoded output is already published at its destination. Remove the original source file, or keep both files." )
                        .into_any_element(),
                );
                output_staging_btns.push(
                    detail_pill_btn(
                        "jd-confirm-replace-original",
                        IconName::Trash,
                        "Remove Original · Keep Encoded Copy",
                        true,
                        cx.listener(move |this, _, _, cx| {
                            match this.backend.resolve_staged_publish(
                                &jid_replace,
                                "confirm_delete_original",
                                None,
                                false,
                            ) {
                                Ok(_) => {
                                    this.set_status("Removed original; encoded copy remains at its destination.");
                                    this.reload_meta_only(cx);
                                }
                                Err(e) => this.set_error(e),
                            }
                            cx.notify();
                        }),
                    )
                    .into_any_element(),
                );
                output_staging_btns.push(
                    detail_pill_btn(
                        "jd-confirm-keep-both",
                        IconName::Layers,
                        "Keep Both",
                        false,
                        cx.listener(move |this, _, _, cx| {
                            match this.backend.resolve_staged_publish(
                                &jid_keep,
                                "keep_both",
                                None,
                                false,
                            ) {
                                Ok(_) => {
                                    this.set_status("Kept original and encoded output.");
                                    this.reload_meta_only(cx);
                                }
                                Err(e) => this.set_error(e),
                            }
                            cx.notify();
                        }),
                    )
                    .into_any_element(),
                );
            } else {
            if let Some(job) = full_job.filter(|j| j.error_stage.as_deref() == Some("verification_override")) {
                output_staging_btns.push(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .p(px(8.0))
                        .rounded(px(6.0))
                        .bg(Palette::warn_soft())
                        .border_1()
                        .border_color(Palette::warn().opacity(0.45))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::warn())
                                .child(lucide_icon(IconName::TriangleAlert, 12.0, Palette::warn()))
                                .child("Problematic Output — Keep Anyway?"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(Palette::text())
                                .child(
                                    job.error_message
                                        .clone()
                                        .unwrap_or_else(|| {
                                            "This output video may be problematic. Do you still want to keep the output video?"
                                                .into()
                                        }),
                                ),
                        )
                        .into_any_element(),
                );
            }
            let jid_pub = job_id.clone();
            let jid_rep = job_id.clone();
            let jid_kb = job_id.clone();
            let jid_ds = job_id.clone();
            output_staging_btns.push(
                detail_pill_btn(
                    "jd-pub",
                    IconName::FileCheck,
                    "Publish Staged",
                    true,
                    cx.listener(move |this, _, _, cx| {
                        match this.backend.resolve_staged_publish(
                            &jid_pub,
                            "publish_no_replace",
                            None,
                            false,
                        ) {
                            Ok(_) => {
                                this.transcode.detail_job_id = None;
                                this.set_status("Published staged output.");
                                this.reload_meta_only(cx);
                            }
                            Err(e) => this.set_error(e),
                        }
                        cx.notify();
                    }),
                )
                .into_any_element(),
            );
            output_staging_btns.push(
                detail_pill_btn(
                    "jd-ft-rep",
                    IconName::ShieldCheck,
                    "Fault-Tolerant Replace",
                    false,
                    cx.listener(move |this, _, _, cx| {
                        this.release_inline_preview_handles();
                        match this.backend.resolve_staged_publish(
                            &jid_rep,
                            "fault_tolerant_replace",
                            None,
                            false,
                        ) {
                            Ok(_) => {
                                this.transcode.detail_job_id = None;
                                this.set_status("Replaced original via fault-tolerant staging.");
                                this.reload_meta_only(cx);
                            }
                            Err(e) => this.set_error(e),
                        }
                        cx.notify();
                    }),
                )
                .into_any_element(),
            );
            output_staging_btns.push(
                detail_pill_btn(
                    "jd-keep-both",
                    IconName::Layers,
                    "Keep Both",
                    false,
                    cx.listener(move |this, _, _, cx| {
                        match this.backend.resolve_staged_publish(
                            &jid_kb,
                            "keep_both",
                            None,
                            false,
                        ) {
                            Ok(_) => {
                                this.transcode.detail_job_id = None;
                                this.set_status("Published encoded copy alongside original.");
                                this.reload_meta_only(cx);
                            }
                            Err(e) => this.set_error(e),
                        }
                        cx.notify();
                    }),
                )
                .into_any_element(),
            );
            output_staging_btns.push(
                detail_pill_btn(
                    "jd-discard-staged",
                    IconName::Trash,
                    "Discard Staged",
                    false,
                    cx.listener(move |this, _, _, cx| {
                        match this.backend.resolve_staged_publish(
                            &jid_ds,
                            "discard_staged",
                            None,
                            false,
                        ) {
                            Ok(_) => {
                                this.transcode.detail_job_id = None;
                                this.set_status("Discarded staged output.");
                                this.reload_meta_only(cx);
                            }
                            Err(e) => this.set_error(e),
                        }
                        cx.notify();
                    }),
                )
                .into_any_element(),
            );
            }
        }
        if is_completed {
            if can_replace {
                let jid = job_id.clone();
                let src_name = full_job
                    .and_then(|j| {
                        std::path::Path::new(&j.source_path)
                            .file_name()
                            .and_then(|s| s.to_str())
                    })
                    .unwrap_or(&row.source_rel_path)
                    .to_string();
                let dest_name = full_job
                    .and_then(|j| {
                        std::path::Path::new(&j.destination_path)
                            .file_name()
                            .and_then(|s| s.to_str())
                    })
                    .unwrap_or("encoded output")
                    .to_string();
                let in_bytes = full_job.map(|j| j.input_bytes).unwrap_or(row.input_bytes);
                let out_bytes = full_job
                    .and_then(|j| j.output_bytes.or(j.staged_bytes))
                    .unwrap_or(0);
                let is_larger = out_bytes > 0 && in_bytes > 0 && out_bytes > in_bytes;
                if is_larger {
                    output_staging_btns.push(
                        div()
                            .id("jd-replace-orig")
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .px(px(9.0))
                            .py(px(4.5))
                            .rounded(px(6.0))
                            .bg(Palette::warn().opacity(0.14))
                            .border_1()
                            .border_color(Palette::warn().opacity(0.50))
                            .hover(|s| s.bg(Palette::warn().opacity(0.24)))
                            .cursor_pointer()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(Palette::warn())
                            .child(lucide_icon(
                                IconName::TriangleAlert,
                                12.0,
                                Palette::warn(),
                            ))
                            .child("Replace Original")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.request_replace_original_for_job(
                                    jid.clone(),
                                    src_name.clone(),
                                    dest_name.clone(),
                                    in_bytes,
                                    out_bytes,
                                    true,
                                    cx,
                                );
                            }))
                            .into_any_element(),
                    );
                } else {
                    output_staging_btns.push(
                        detail_pill_btn(
                            "jd-replace-orig",
                            IconName::ShieldCheck,
                            "Replace Original",
                            false,
                            cx.listener(move |this, _, _, cx| {
                                this.request_replace_original_for_job(
                                    jid.clone(),
                                    src_name.clone(),
                                    dest_name.clone(),
                                    in_bytes,
                                    out_bytes,
                                    true,
                                    cx,
                                );
                            }),
                        )
                        .into_any_element(),
                    );
                }
            } else {
                output_staging_btns.push(
                    div()
                        .id("jd-replace-orig-done")
                        .flex()
                        .items_center()
                        .gap(px(5.0))
                        .px(px(9.0))
                        .py(px(4.5))
                        .rounded(px(6.0))
                        .bg(Palette::surface())
                        .border_1()
                        .border_color(Palette::border())
                        .opacity(0.58)
                        .text_xs()
                        .text_color(Palette::muted())
                        .child(lucide_icon(
                            IconName::ShieldCheck,
                            12.0,
                            Palette::muted(),
                        ))
                        .child("Replaced")
                        .into_any_element(),
                );
            }
        }
        if can_revert {
            let jid = job_id.clone();
            output_staging_btns.push(
                detail_pill_btn(
                    "jd-revert-orig",
                    IconName::Undo2,
                    "Revert to Original",
                    false,
                    cx.listener(move |this, _, _, cx| {
                        this.run_batch_reviewable_op(
                            crate::ui::palette::BatchReviewAction::RevertToOriginal,
                            vec![jid.clone()],
                            false,
                            true,
                            cx,
                        );
                    }),
                )
                .into_any_element(),
            );
        }

        let build_action_group = |label: &'static str, items: Vec<AnyElement>| -> Option<AnyElement> {
            if items.is_empty() {
                return None;
            }
            Some(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(10.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Palette::muted())
                            .child(label),
                    )
                    .child(div().flex().flex_wrap().gap(px(5.0)).children(items))
                    .into_any_element(),
            )
        };

        let action_groups: Vec<AnyElement> = [
            build_action_group("Queue & Recipe", queue_recipe_btns),
            build_action_group("Inspect & Compare", inspect_btns),
            build_action_group("Output & Staging", output_staging_btns),
            build_action_group("Files & Source", files_source_btns),
        ]
        .into_iter()
        .flatten()
        .collect();

        let quick_enqueue_expanded = self.settings.ui_settings.quick_enqueue_expanded;
        let quick_presets: Vec<crate::models::NamedPreset> = self
            .meta
            .as_ref()
            .map(|m| {
                m.named_presets
                    .iter()
                    .filter(|p| !p.playground_only)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let quick_presets_count = quick_presets.len();
        let quick_jid = job_id.clone();
        let quick_qid = row.queue_id.clone();
        let quick_is_listed = effective_status == JobStatus::Listed;
        let show_quick_enqueue = !source_path.starts_with("mock://");

        cards.push(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .p(px(12.0))
                .rounded(px(10.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::border())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_xs()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child("Job Actions & Verification"),
                        )
                        .when_some(full_job.and_then(|j| j.encode_elapsed_secs), |d, secs| {
                            d.child(
                                div()
                                    .text_color(Palette::muted())
                                    .child(format!("Encoded in {secs:.1}s")),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .children(action_groups),
                )
                .when(show_quick_enqueue, |card| {
                    card.child(
                        div()
                            .flex()
                            .flex_col()
                            .rounded(px(8.0))
                            .bg(Palette::canvas())
                            .border_1()
                            .border_color(Palette::border())
                            .overflow_hidden()
                            .child(
                                div()
                                    .id("jd-quick-enqueue-toggle")
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.0))
                                    .px(px(9.0))
                                    .py(px(6.0))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(Palette::hover_bg()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings.ui_settings.quick_enqueue_expanded =
                                            !this.settings.ui_settings.quick_enqueue_expanded;
                                        this.persist_settings();
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(lucide_icon(
                                                if quick_enqueue_expanded {
                                                    IconName::ChevronDown
                                                } else {
                                                    IconName::ChevronRight
                                                },
                                                12.5,
                                                Palette::muted(),
                                            ))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(Palette::text())
                                                    .child("Quick Enqueue with Recipe"),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(Palette::muted())
                                            .child(if quick_presets_count == 0 {
                                                "No presets".to_string()
                                            } else {
                                                format!("{quick_presets_count} preset{}", if quick_presets_count == 1 { "" } else { "s" })
                                            }),
                                    ),
                            )
                            .when(quick_enqueue_expanded, |box_el| {
                                box_el.child(
                                    div()
                                        .px(px(9.0))
                                        .py(px(8.0))
                                        .border_t_1()
                                        .border_color(Palette::border())
                                        .flex()
                                        .flex_wrap()
                                        .gap(px(5.0))
                                        .when(quick_presets.is_empty(), |d| {
                                            d.child(
                                                div()
                                                    .text_size(px(11.0))
                                                    .text_color(Palette::muted())
                                                    .child("No saved presets yet — save presets in Queue Setup."),
                                            )
                                        })
                                        .children(quick_presets.into_iter().map(|pr| {
                                            let jid_p = quick_jid.clone();
                                            let qid_p = quick_qid.clone();
                                            let pname = pr.name.clone();
                                            let mut p_recipe = pr.recipe.clone();
                                            p_recipe.preset_name = Some(pr.name.clone());
                                            let p_ov = p_recipe.compat_overrides.clone();
                                            div()
                                                .id(SharedString::from(format!(
                                                    "jd-quick-preset-{}",
                                                    pr.id
                                                )))
                                                .flex()
                                                .items_center()
                                                .gap(px(4.0))
                                                .px(px(8.0))
                                                .py(px(4.0))
                                                .rounded(px(6.0))
                                                .cursor_pointer()
                                                .bg(Palette::surface())
                                                .border_1()
                                                .border_color(Palette::border())
                                                .hover(|s| {
                                                    s.bg(Palette::accent_soft())
                                                        .border_color(Palette::accent_border())
                                                })
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(Palette::text())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    match this.backend.requeue_job_with_recipe(
                                                        &jid_p,
                                                        p_recipe.clone(),
                                                        Some(p_ov.clone()),
                                                        None,
                                                    ) {
                                                        Ok(updated) => {
                                                            this.reload_meta_only(cx);
                                                            if !qid_p.is_empty() {
                                                                this.ensure_tab_rows_loaded(&qid_p, true, cx);
                                                                this.ensure_queue_jobs_loaded(&qid_p, true, cx);
                                                            }
                                                            if quick_is_listed {
                                                                this.reload_detail_job(&updated.id, cx);
                                                                this.set_status(format!(
                                                                    "Queued with preset \"{pname}\"."
                                                                ));
                                                            } else {
                                                                this.set_status(format!(
                                                                    "Queued another copy with preset \"{pname}\"."
                                                                ));
                                                            }
                                                        }
                                                        Err(err) => this.set_error(err),
                                                    }
                                                    cx.notify();
                                                }))
                                                .child(lucide_icon(
                                                    IconName::Play,
                                                    10.0,
                                                    Palette::accent_text(),
                                                ))
                                                .child(pr.name)
                                        })),
                                )
                            }),
                    )
                })
                .when_some(full_job, |d, j| {
                    let display_dest = if effective_status == JobStatus::Listed {
                        self.active_tab()
                            .map(|tab| {
                                let src_path = std::path::Path::new(&j.source_path);
                                let dest_root = tab
                                    .destination_root
                                    .as_deref()
                                    .map(std::path::PathBuf::from)
                                    .unwrap_or_else(|| {
                                        let derived =
                                            media_shack_core::planner::derive_destination_root_from_job(
                                                std::path::Path::new(&j.destination_path),
                                                std::path::Path::new(&j.source_rel_path),
                                            );
                                        if derived.as_os_str().is_empty() {
                                            src_path
                                                .parent()
                                                .unwrap_or_else(|| std::path::Path::new("."))
                                                .to_path_buf()
                                        } else {
                                            derived
                                        }
                                    });
                                let mut reserved = std::collections::HashSet::new();
                                media_shack_core::planner::resolve_destination_path_with_config(
                                    src_path,
                                    std::path::Path::new(&j.source_rel_path),
                                    &dest_root,
                                    &tab.recipe,
                                    &tab.output_config,
                                    &mut reserved,
                                )
                                .map(|p| p.to_string_lossy().to_string())
                                .unwrap_or_else(|_| j.destination_path.clone())
                            })
                            .unwrap_or_else(|| j.destination_path.clone())
                    } else {
                        j.destination_path.clone()
                    };
                    let dest_copy = display_dest.clone();
                    let has_dest = !display_dest.is_empty();
                    d.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .pt(px(6.0))
                            .border_t_1()
                            .border_color(Palette::border())
                            .text_xs()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .text_color(Palette::muted())
                                            .truncate()
                                            .child(format!("Dest: {display_dest}")),
                                    )
                                    .when(has_dest, |row_el| {
                                        row_el.child(
                                            div()
                                                .id("jd-copy-dest-path")
                                                .flex_shrink_0()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .p(px(4.0))
                                                .rounded(px(5.0))
                                                .cursor_pointer()
                                                .hover(|s| s.bg(Palette::hover_bg()))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                                        dest_copy.clone(),
                                                    ));
                                                    this.set_status(
                                                        "Copied output path to clipboard.",
                                                    );
                                                    cx.notify();
                                                }))
                                                .child(lucide_icon(
                                                    IconName::Copy,
                                                    11.0,
                                                    Palette::muted(),
                                                )),
                                        )
                                    }),
                            )
                            .when_some(j.output_bytes, |d2, ob| {
                                d2.child(div().text_color(Palette::ok()).child(format!(
                                    "Output: {} ({} → {})",
                                    format_bytes_pub(ob),
                                    format_bytes_pub(j.input_bytes),
                                    if j.input_bytes > 0 {
                                        format!(
                                            "{:.1}% saved",
                                            (1.0 - (ob as f64 / j.input_bytes as f64)) * 100.0
                                        )
                                    } else {
                                        "—".to_string()
                                    }
                                )))
                            }),
                    )
                })
                .into_any_element(),
        );

        // 1b. Archived Original Video (Replaced) read-only card
        if orig_replaced {
            if let Some(j) = full_job {
                if j.original_probe.is_some()
                    || j.original_source_path.is_some()
                    || j.input_bytes > 0
                {
                    let mut orig_parts = vec![format_bytes_pub(j.input_bytes)];
                    if let Some(ref p) = j.original_probe {
                        if let Some(vs) = p.streams.iter().find(|s| s.codec_type == "video") {
                            if !vs.codec_name.is_empty() {
                                orig_parts.push(vs.codec_name.to_ascii_uppercase());
                            }
                            if let (Some(w), Some(h)) = (vs.width, vs.height) {
                                orig_parts.push(format!("{w}×{h}"));
                            }
                        }
                        if let Some(dur) = p.format.duration_secs {
                            if dur > 0.0 {
                                orig_parts.push(format_duration_pub(Some(dur)));
                            }
                        }
                        if let Some(br) = p.format.bit_rate {
                            if br > 0 {
                                orig_parts.push(format!("{:.1} Mbps", br as f64 / 1_000_000.0));
                            }
                        }
                    }
                    let orig_meta_line = orig_parts.join(" · ");
                    let orig_path_opt = j.original_source_path.clone();
                    cards.push(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .p(px(12.0))
                            .rounded(px(10.0))
                            .bg(Palette::surface())
                            .border_1()
                            .border_color(Palette::border())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::text())
                                            .child("Original Video (Replaced)"),
                                    )
                                    .child(
                                        div()
                                            .px(px(6.0))
                                            .py(px(1.0))
                                            .rounded_full()
                                            .bg(Palette::border())
                                            .text_size(px(9.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(Palette::muted())
                                            .child("Removed"),
                                    ),
                            )
                            .when_some(orig_path_opt, |d, p| {
                                d.child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(Palette::muted())
                                        .truncate()
                                        .child(p),
                                )
                            })
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(Palette::muted())
                                    .child(orig_meta_line),
                            )
                            .into_any_element(),
                    );
                }
            }
        }

        // 2. Real 6-Frame Storyboard Card
        let story_key = full_job.map(storyboard_revision_key).unwrap_or_else(|| source_path.clone());
        let cached_frames = self
            .preview.storyboard_frames
            .as_ref()
            .filter(|(p, _)| p == &story_key)
            .map(|(_, f)| f.clone());
        cards.push(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .p(px(12.0))
                .rounded(px(10.0))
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
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child(lucide_icon(IconName::Film, 12.5, Palette::accent_text()))
                                .child("6-Frame Storyboard Inspection"),
                        )
                        .when(self.preview.storyboard_loading, |d| {
                            d.child(
                                div()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child("Extracting…"),
                            )
                        })
                        .when_some(self.preview.storyboard_error.clone(), |d, err| {
                            let jid = job_id.clone();
                            let source = source_path.clone();
                            let key = story_key.clone();
                            d.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .text_xs()
                                    .text_color(Palette::danger())
                                    .child(err)
                                    .child(detail_pill_btn(
                                        "jd-storyboard-retry",
                                        IconName::RotateCcw,
                                        "Retry Frames",
                                        false,
                                        cx.listener(move |this, _, _, cx| {
                                            this.load_storyboard_for_job(&jid, &source, &key, dur_secs, cx);
                                        }),
                                    )),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.0))
                        .children((0..6usize).map(|i| {
                            let ts = dur_secs * ((i as f64) + 0.5) / 6.0;
                            let thumb: Option<(f64, PathBuf)> = cached_frames
                                .as_ref()
                                .and_then(|v| v.get(i).filter(|(_, p)| p.is_file()).cloned());
                            let seek_t = thumb.as_ref().map(|(t, _)| *t).unwrap_or(ts);
                            let path_opt = thumb.map(|(_, p)| p);
                            div()
                                .id(SharedString::from(format!("sb-thumb-{i}")))
                                .relative()
                                .w(px(90.0))
                                .h(px(54.0))
                                .rounded(px(6.0))
                                .bg(Palette::tab_strip())
                                .border_1()
                                .border_color(Palette::border())
                                .overflow_hidden()
                                .cursor_pointer()
                                .on_click(cx.listener({
                                    let jid_sb = job_id.clone();
                                    let sp_sb = source_path.clone();
                                    move |this, _, _, cx| {
                                        this.seek_inline_preview(
                                            jid_sb.clone(),
                                            sp_sb.clone(),
                                            seek_t,
                                            dur_secs,
                                            cx,
                                        );
                                    }
                                }))
                                .when_some(path_opt.as_ref(), |d, p| {
                                    d.child(
                                        img(self.backend.image_source_for_path(p.clone()))
                                            .w_full()
                                            .h_full()
                                            .object_fit(ObjectFit::Cover),
                                    )
                                })
                                .child(
                                    div()
                                        .absolute()
                                        .bottom(px(2.0))
                                        .right(px(4.0))
                                        .px(px(4.0))
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .bg(rgba(0x000000AA))
                                        .text_size(px(9.5))
                                        .text_color(rgb(0xF4F4F5))
                                        .child(format_duration_pub(Some(seek_t))),
                                )
                        })),
                )
                .into_any_element(),
        );

        // 3. Stream Track Plan, Issues & Printable FFmpeg Command
        let effective_plan: Option<(std::borrow::Cow<'_, crate::models::TrackPlan>, bool)> =
            if effective_status == JobStatus::Listed {
                if let (Some(tab), Some(j)) = (self.active_tab(), full_job) {
                    if let Some(probe) = j.probe.as_ref() {
                        Some((
                            std::borrow::Cow::Owned(media_shack_core::planner::build_track_plan(
                                std::path::Path::new(&j.source_path),
                                probe,
                                &tab.recipe,
                                &j.compat_overrides,
                            )),
                            true,
                        ))
                    } else {
                        j.plan
                            .as_ref()
                            .map(|p| (std::borrow::Cow::Borrowed(p), false))
                    }
                } else {
                    full_job
                        .and_then(|j| j.plan.as_ref())
                        .map(|p| (std::borrow::Cow::Borrowed(p), false))
                }
            } else {
                full_job
                    .and_then(|j| j.plan.as_ref())
                    .map(|p| (std::borrow::Cow::Borrowed(p), false))
            };

        if let Some((plan, is_live_plan)) = effective_plan {
            let cmd_text = plan.printable_command.clone();
            cards.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .p(px(12.0))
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
                            .text_xs()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(lucide_icon(
                                        IconName::Layers,
                                        12.5,
                                        Palette::accent_text(),
                                    ))
                                    .child(format!("Stream Plan ({})", plan.muxer))
                                    .when(is_live_plan, |d| {
                                        d.child(
                                            div()
                                                .px(px(5.0))
                                                .py(px(1.0))
                                                .rounded_full()
                                                .bg(Palette::accent_soft())
                                                .text_size(px(9.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(Palette::accent_text())
                                                .child("Live"),
                                        )
                                    })
                                    .when(orig_replaced && !is_live_plan, |d| {
                                        d.child(
                                            div()
                                                .px(px(5.0))
                                                .py(px(1.0))
                                                .rounded_full()
                                                .bg(Palette::border())
                                                .text_size(px(9.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(Palette::muted())
                                                .child("Past encode"),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .id("jd-copy-cmd")
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .px(px(7.0))
                                    .py(px(2.0))
                                    .rounded(px(5.0))
                                    .cursor_pointer()
                                    .bg(Palette::surface())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .text_color(Palette::accent_text())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            cmd_text.clone(),
                                        ));
                                        this.set_status("Copied FFmpeg command to clipboard.");
                                        cx.notify();
                                    }))
                                    .child(lucide_icon(
                                        IconName::Copy,
                                        10.5,
                                        Palette::accent_text(),
                                    ))
                                    .child("Copy Command"),
                            ),
                    )
                    .children(plan.tracks.iter().map(|tr| {
                        let (act_lbl, act_bg, act_fg) = match tr.action {
                            TrackAction::EncodeVideo => {
                                ("Encode", Palette::accent_soft(), Palette::accent_text())
                            }
                            TrackAction::Copy => ("Copy", Palette::ok_soft(), Palette::ok()),
                            TrackAction::TranscodeAudioAac => {
                                ("AAC Fallback", Palette::warn_soft(), Palette::warn())
                            }
                            TrackAction::ConvertSubMovText => {
                                ("mov_text", Palette::warn_soft(), Palette::warn())
                            }
                            TrackAction::Omit => {
                                ("Drop", Palette::danger_soft(), Palette::danger())
                            }
                        };
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(6.0))
                            .bg(Palette::canvas())
                            .text_xs()
                            .child(div().text_color(Palette::text()).child(format!(
                                        "#{} {} ({}){}",
                                        tr.stream_index,
                                        tr.codec_type,
                                        tr.codec_name,
                                        tr.language
                                            .as_deref()
                                            .map(|l| format!(" · {l}"))
                                            .unwrap_or_default()
                                    )))
                            .child(
                                div()
                                    .px(px(6.0))
                                    .py(px(1.0))
                                    .rounded_full()
                                    .bg(act_bg)
                                    .text_color(act_fg)
                                    .child(act_lbl),
                            )
                            .when_some(
                                full_job.filter(|_| {
                                    is_editable
                                        && tr.codec_type == "video"
                                        && !tr.is_attached_pic
                                        && tr.action == TrackAction::Omit
                                }),
                                |row, job| {
                                    let job = job.clone();
                                    let fix = CompatQuickFix::SelectVideoStream(tr.stream_index);
                                    row.flex_wrap().gap(px(4.0)).child(detail_pill_btn(
                                        SharedString::from(format!("jd-video-{}", tr.stream_index)),
                                        fix.icon(),
                                        fix.label(),
                                        false,
                                        cx.listener(move |this, _, _, cx| {
                                            this.apply_compat_quick_fix(&job, &job.recipe, fix, cx);
                                        }),
                                    ))
                                },
                            )
                    }))
                    .children(plan.issues.iter().enumerate().map(|(iss_i, iss)| {
                        let effective_recipe = if effective_status == JobStatus::Listed {
                            self.active_tab()
                                .map(|t| t.recipe.clone())
                                .or_else(|| full_job.map(|j| j.recipe.clone()))
                        } else {
                            full_job.map(|j| j.recipe.clone())
                        };
                        let fixes: Vec<CompatQuickFix> = if is_editable {
                            full_job
                                .zip(effective_recipe.as_ref())
                                .map(|(j, r)| {
                                    compat_quick_fixes_for_issue_with_recipe(
                                        iss,
                                        r,
                                        &j.compat_overrides,
                                    )
                                })
                                .unwrap_or_default()
                        } else {
                            Vec::new()
                        };
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .p(px(7.0))
                            .rounded(px(6.0))
                            .bg(Palette::warn_soft())
                            .border_1()
                            .border_color(Palette::warn())
                            .text_xs()
                            .text_color(Palette::warn())
                            .child(format!("{} — {}", iss.summary, iss.details))
                            .when(!fixes.is_empty(), |box_el| {
                                box_el.child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap(px(5.0))
                                        .children(fixes.into_iter().filter_map(|fix| {
                                            let job_snap = full_job.cloned()?;
                                            let eff_r = effective_recipe.clone()?;
                                            let btn_id = format!(
                                                "jd-fix-{iss_i}-{}",
                                                fix.id_suffix()
                                            );
                                            Some(detail_pill_btn(
                                                SharedString::from(btn_id),
                                                fix.icon(),
                                                fix.label(),
                                                false,
                                                cx.listener(move |this, _, _, cx| {
                                                    this.apply_compat_quick_fix(
                                                        &job_snap, &eff_r, fix, cx,
                                                    );
                                                }),
                                            ))
                                        })),
                                )
                            })
                    }))
                    .when_some(
                        full_job.and_then(|j| {
                            let base_ov = if effective_status == JobStatus::Listed {
                                self.active_tab()
                                    .map(|t| &t.recipe.compat_overrides)
                                    .unwrap_or(&j.recipe.compat_overrides)
                            } else {
                                &j.recipe.compat_overrides
                            };
                            let ov = base_ov.merge_with(&j.compat_overrides);
                            let mut labels = Vec::new();
                            if ov.allow_pix_fmt_convert {
                                labels.push("4:2:0 Convert");
                            }
                            if ov.force_override_gates {
                                labels.push("Compatibility fallbacks");
                            }
                            if ov.allow_deinterlace {
                                labels.push("Deinterlace");
                            }
                            if ov.tonemap_hdr_to_sdr {
                                labels.push("HDR → SDR");
                            }
                            if ov.allow_hdr_encode {
                                labels.push("Allow HDR");
                            }
                            if ov.allow_mp4_audio_aac_fallback {
                                labels.push("Audio → AAC");
                            }
                            if ov.allow_mp4_sub_mov_text_fallback {
                                labels.push("Subs → mov_text");
                            }
                            if ov.omit_incompatible_tracks {
                                labels.push("Omit Incompatible");
                            }
                            (!labels.is_empty()).then(|| labels.join(" · "))
                        }),
                        |card, summary| {
                            card.child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(Palette::accent_text())
                                    .child(format!("Approved overrides: {summary}")),
                            )
                        },
                    )
                    .child(
                        div()
                            .p(px(8.0))
                            .rounded(px(6.0))
                            .bg(Palette::canvas())
                            .border_1()
                            .border_color(Palette::border())
                            .text_size(px(10.5))
                            .text_color(Palette::muted())
                            .child(plan.printable_command.clone()),
                    )
                    .into_any_element(),
            );
        } else if effective_status == JobStatus::Listed {
            if let Some(tab) = self.active_tab() {
                let cmd_text = media_shack_core::planner::build_recipe_preview_command(
                    &tab.recipe,
                    Some(std::path::Path::new(&row.source_path)),
                    None,
                    full_job.map(|j| &j.compat_overrides),
                );
                let cmd_copy = cmd_text.clone();
                cards.push(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .p(px(12.0))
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
                                .text_xs()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::text())
                                        .child(lucide_icon(
                                            IconName::Terminal,
                                            12.5,
                                            Palette::accent_text(),
                                        ))
                                        .child("FFmpeg Command")
                                        .child(
                                            div()
                                                .px(px(5.0))
                                                .py(px(1.0))
                                                .rounded_full()
                                                .bg(Palette::accent_soft())
                                                .text_size(px(9.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(Palette::accent_text())
                                                .child("Live"),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("jd-copy-cmd-live")
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .px(px(7.0))
                                        .py(px(2.0))
                                        .rounded(px(5.0))
                                        .cursor_pointer()
                                        .bg(Palette::surface())
                                        .border_1()
                                        .border_color(Palette::border())
                                        .text_color(Palette::accent_text())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                cmd_copy.clone(),
                                            ));
                                            this.set_status("Copied FFmpeg command to clipboard.");
                                            cx.notify();
                                        }))
                                        .child(lucide_icon(
                                            IconName::Copy,
                                            10.5,
                                            Palette::accent_text(),
                                        ))
                                        .child("Copy Command"),
                                ),
                        )
                        .child(
                            div()
                                .p(px(8.0))
                                .rounded(px(6.0))
                                .bg(Palette::canvas())
                                .border_1()
                                .border_color(Palette::border())
                                .text_size(px(10.5))
                                .text_color(Palette::muted())
                                .child(cmd_text),
                        )
                        .into_any_element(),
                );
            }
        }

        // 4. Error, Status Reason & Diagnostics Log Card (when present)
        if let Some(j) = full_job {
            if j.error_message.is_some() || j.status_reason.is_some() || j.diagnostics.is_some() {
                let is_failure = matches!(j.status, JobStatus::Failed | JobStatus::NeedsAttention);
                let accent_col = if is_failure {
                    Palette::danger()
                } else {
                    Palette::warn()
                };
                let log_copy = j
                    .diagnostics
                    .clone()
                    .or_else(|| j.error_message.clone())
                    .or_else(|| j.status_reason.clone())
                    .unwrap_or_default();
                let log_preview: String = log_copy.chars().take(700).collect();
                let reason_text = j.error_message.clone().or_else(|| j.status_reason.clone());
                let tolerant_advice = if j.status == JobStatus::Failed
                    && !j.recipe.tolerant_decode
                    && j.staged_path.as_deref().map(str::trim).unwrap_or_default().is_empty()
                {
                    media_shack_core::analysis::assess_tolerant_decode_from_logs(
                        j.error_message.as_deref(),
                        j.diagnostics.as_deref(),
                        j.plan.as_ref().map(|p| p.printable_command.as_str()),
                        j.probe.as_ref().and_then(|p| p.format.duration_secs),
                    )
                } else {
                    None
                };
                cards.push(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .p(px(12.0))
                        .rounded(px(10.0))
                        .bg(Palette::surface())
                        .border_1()
                        .border_color(accent_col)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_xs()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(accent_col)
                                        .child(lucide_icon(IconName::Terminal, 12.5, accent_col))
                                        .child(format!(
                                            "{}{}",
                                            if is_failure {
                                                "Diagnostics"
                                            } else {
                                                "Status & Diagnostics"
                                            },
                                            j.error_stage
                                                .as_deref()
                                                .map(|s| format!(" ({s})"))
                                                .unwrap_or_default()
                                        )),
                                )
                                .child(
                                    div()
                                        .id("jd-copy-log")
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .px(px(7.0))
                                        .py(px(2.0))
                                        .rounded(px(5.0))
                                        .cursor_pointer()
                                        .bg(Palette::surface())
                                        .border_1()
                                        .border_color(Palette::border())
                                        .text_color(Palette::text())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                log_copy.clone(),
                                            ));
                                            this.set_status(
                                                "Copied job diagnostics log to clipboard.",
                                            );
                                            cx.notify();
                                        }))
                                        .child(lucide_icon(IconName::Copy, 10.5, Palette::muted()))
                                        .child("Copy Log"),
                                ),
                        )
                        .when_some(reason_text, |d, msg| {
                            d.child(div().text_xs().text_color(Palette::text()).child(msg))
                        })
                        .when_some(tolerant_advice, |d, adv| {
                            let (bg_col, border_col, badge_col) = match adv.safety {
                                media_shack_core::analysis::TolerantDecodeSafety::LikelySafe => (
                                    Palette::ok_soft(),
                                    Palette::ok().opacity(0.35),
                                    Palette::ok(),
                                ),
                                media_shack_core::analysis::TolerantDecodeSafety::Caution => (
                                    Palette::warn_soft(),
                                    Palette::warn().opacity(0.35),
                                    Palette::warn(),
                                ),
                                media_shack_core::analysis::TolerantDecodeSafety::UnlikelyToHelp => (
                                    Palette::canvas(),
                                    Palette::border(),
                                    Palette::muted(),
                                ),
                            };
                            d.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .px(px(8.0))
                                    .py(px(6.0))
                                    .rounded(px(6.0))
                                    .bg(bg_col)
                                    .border_1()
                                    .border_color(border_col)
                                    .text_size(px(11.0))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(badge_col)
                                            .child(adv.headline),
                                    )
                                    .child(
                                        div()
                                            .text_color(Palette::muted())
                                            .child(adv.reason),
                                    ),
                            )
                        })
                        .when(!log_preview.is_empty(), |d| {
                            d.child(
                                div()
                                    .p(px(8.0))
                                    .rounded(px(6.0))
                                    .bg(Palette::canvas())
                                    .text_size(px(10.0))
                                    .text_color(Palette::muted())
                                    .child(log_preview),
                            )
                        })
                        .into_any_element(),
                );
            }
        }

        cards
    }
}

#[cfg(test)]
mod tests {
    use super::{compat_quick_fixes_for_issue, issue_mentions_pix_fmt, CompatQuickFix};
    use crate::models::{
        CleanupOutcome, CleanupPolicy, CompatIssue, CompatIssueKind, CompatOverrides, EncodeRecipe,
        JobRecord, JobStatus, OutputMode, ReplaceBehavior,
    };

    fn test_job() -> JobRecord {
        JobRecord {
            id: "j1".to_string(),
            queue_id: "q1".to_string(),
            batch_id: "b1".to_string(),
            position: 0,
            source_path: "/v/old.avi".to_string(),
            source_rel_path: "old.avi".to_string(),
            source_root: None,
            source_fingerprint: None,
            destination_path: "/v/old.mkv".to_string(),
            dest_volume_id: None,
            output_mode: OutputMode::TemplateFolder,
            replace_behavior: ReplaceBehavior::AutoDeleteOriginal,
            staged_path: None,
            staged_bytes: None,
            recipe: EncodeRecipe::archive_balanced_default(),
            compat_overrides: CompatOverrides::default(),
            status: JobStatus::NeedsAttention,
            status_reason: None,
            probe: None,
            original_probe: None,
            original_source_path: None,
            plan: None,
            input_bytes: 1000,
            output_bytes: None,
            output_fingerprint: None,
            error_stage: Some("planning".to_string()),
            error_message: Some(
                "Gated video format: Unsupported pixel format 'yuv410p' (certified: 8/10-bit SDR 4:2:0)"
                    .to_string(),
            ),
            diagnostics: None,
            cleanup_policy: CleanupPolicy::KeepOriginals,
            cleanup_outcome: CleanupOutcome::None,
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
        }
    }

    #[test]
    fn hard_input_gates_offer_no_ineffective_force_or_remux_action() {
        let mut job = test_job();
        job.compat_overrides.allow_deinterlace = true;
        for kind in [
            CompatIssueKind::NoVideoStream,
            CompatIssueKind::UnreadableInput,
            CompatIssueKind::MultipleMovingVideoStreams,
        ] {
            let issue = CompatIssue {
                kind,
                stream_index: None,
                summary: String::new(),
                details: String::new(),
                can_use_mkv: false,
                can_remux: false,
                can_opt_in_fallback: false,
                fallback_description: None,
            };
            assert!(compat_quick_fixes_for_issue(&issue, &job).is_empty());
        }
        let patch = CompatQuickFix::SelectVideoStream(4).into_patch(&job);
        let ov = patch.compat_overrides.unwrap();
        assert_eq!(ov.selected_video_stream, Some(4));
        assert!(ov.allow_deinterlace);
        assert!(!ov.force_override_gates);
        assert!(patch.recipe.is_none());
    }

    #[test]
    fn gated_yuv410p_issue_exposes_pix_fmt_and_remux_fixes() {
        let mut job = test_job();
        job.compat_overrides.allow_hdr_encode = true;
        let iss = CompatIssue {
            kind: CompatIssueKind::UnsupportedVideoFeature,
            stream_index: Some(0),
            summary: "Gated video format: Unsupported pixel format 'yuv410p' (certified: 8/10-bit SDR 4:2:0)".to_string(),
            details: "Unsupported pixel format 'yuv410p' (certified: 8/10-bit SDR 4:2:0). Choose an explicit encode option (deinterlace, 4:2:0 conversion, or 10-bit HDR) or Remux (stream copy).".to_string(),
            can_use_mkv: false,
            can_remux: true,
            can_opt_in_fallback: true,
            fallback_description: None,
        };
        assert!(issue_mentions_pix_fmt(&iss));
        let fixes = compat_quick_fixes_for_issue(&iss, &job);
        assert_eq!(
            fixes,
            vec![
                CompatQuickFix::AllowPixFmtConvert,
                CompatQuickFix::SwitchToRemux,
                CompatQuickFix::ForceOverrideGates,
            ]
        );

        let patch = CompatQuickFix::AllowPixFmtConvert.into_patch(&job);
        assert!(patch.recipe.is_none());
        let ov = patch.compat_overrides.expect("compat_overrides patch");
        assert!(ov.allow_pix_fmt_convert);
        assert!(ov.allow_hdr_encode);
    }

    #[test]
    fn gated_hdr_issue_exposes_sdr_tonemap_and_allow_hdr_exclusively() {
        let job = test_job();
        let iss = CompatIssue {
            kind: CompatIssueKind::UnsupportedVideoFeature,
            stream_index: Some(0),
            summary: "Gated video format: HDR transfer (smpte2084)".to_string(),
            details: "HDR transfer (smpte2084); HDR/wide-gamut primaries (bt2020). Choose an explicit encode option (deinterlace, 4:2:0 conversion, HDR → SDR tonemap, or 10-bit HDR output) or Remux (stream copy).".to_string(),
            can_use_mkv: false,
            can_remux: true,
            can_opt_in_fallback: true,
            fallback_description: None,
        };
        let fixes = compat_quick_fixes_for_issue(&iss, &job);
        assert_eq!(
            fixes,
            vec![
                CompatQuickFix::TonemapHdrToSdr,
                CompatQuickFix::AllowHdrEncode,
                CompatQuickFix::SwitchToRemux,
                CompatQuickFix::ForceOverrideGates,
            ]
        );

        let sdr_patch = CompatQuickFix::TonemapHdrToSdr.into_patch(&job);
        let sdr_ov = sdr_patch.compat_overrides.expect("sdr compat_overrides");
        assert!(sdr_ov.tonemap_hdr_to_sdr);
        assert!(!sdr_ov.allow_hdr_encode);

        let mut job_with_sdr = job.clone();
        job_with_sdr.compat_overrides.tonemap_hdr_to_sdr = true;
        let hdr_patch = CompatQuickFix::AllowHdrEncode.into_patch(&job_with_sdr);
        let hdr_ov = hdr_patch.compat_overrides.expect("hdr compat_overrides");
        assert!(hdr_ov.allow_hdr_encode);
        assert!(!hdr_ov.tonemap_hdr_to_sdr);
    }

    #[test]
    fn gated_interlaced_bt_and_pix_fmt_issue_exposes_each_override_without_changing_recipe() {
        let mut job = test_job();
        job.recipe.crf = 18;
        job.recipe.effort = "slower".to_string();
        let iss = CompatIssue {
            kind: CompatIssueKind::UnsupportedVideoFeature,
            stream_index: Some(0),
            summary: "Gated video format: Interlaced video (field_order=bt); Unsupported pixel format 'yuv422p' (certified: 8/10-bit SDR 4:2:0)".to_string(),
            details: "Interlaced video (field_order=bt); Unsupported pixel format 'yuv422p' (certified: 8/10-bit SDR 4:2:0). Choose an explicit encode option (deinterlace, 4:2:0 conversion, HDR → SDR tonemap, or 10-bit HDR output) or Remux (stream copy).".to_string(),
            can_use_mkv: false,
            can_remux: true,
            can_opt_in_fallback: true,
            fallback_description: None,
        };
        let fixes = compat_quick_fixes_for_issue(&iss, &job);
        assert_eq!(
            fixes,
            vec![
                CompatQuickFix::AllowPixFmtConvert,
                CompatQuickFix::AllowDeinterlace,
                CompatQuickFix::SwitchToRemux,
                CompatQuickFix::ForceOverrideGates,
            ]
        );

        let deint_patch = CompatQuickFix::AllowDeinterlace.into_patch(&job);
        assert!(deint_patch.recipe.is_none());
        let deint_ov = deint_patch.compat_overrides.expect("deinterlace override");
        assert!(deint_ov.allow_deinterlace);
        assert!(!deint_ov.allow_pix_fmt_convert);

        let pix_patch = CompatQuickFix::AllowPixFmtConvert.into_patch(&job);
        assert!(pix_patch.recipe.is_none());
        let pix_ov = pix_patch.compat_overrides.expect("pix_fmt override");
        assert!(pix_ov.allow_pix_fmt_convert);
        assert!(!pix_ov.allow_deinterlace);

        // Using effective recipe allows SwitchToRemux when job.recipe was stale Remux.
        let mut stale_remux_job = test_job();
        stale_remux_job.recipe.family = crate::models::PresetFamily::Remux;
        let active_archive_recipe = EncodeRecipe::archive_balanced_default();
        let eff_fixes = super::compat_quick_fixes_for_issue_with_recipe(
            &iss,
            &active_archive_recipe,
            &stale_remux_job.compat_overrides,
        );
        assert!(eff_fixes.contains(&CompatQuickFix::SwitchToRemux));
        let remux_patch = CompatQuickFix::SwitchToRemux
            .into_patch_with_recipe(&active_archive_recipe, &stale_remux_job.compat_overrides);
        let patched_recipe = remux_patch.recipe.expect("remux recipe patch");
        assert_eq!(patched_recipe.family, crate::models::PresetFamily::Remux);
        assert_eq!(patched_recipe.crf, active_archive_recipe.crf);
        assert_eq!(patched_recipe.effort, active_archive_recipe.effort);
    }
}
