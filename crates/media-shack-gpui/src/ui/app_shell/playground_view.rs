use super::helpers::*;
use super::MediaShackApp;
use crate::models::{ContainerFormat, DenoiseFilter, EncodeRecipe, NamedPreset, TabType, VideoCodec};
use crate::mpv_player::{
    composite_wipe_bgra, compute_frame_delta_bgra, render_image_from_bgra, DeltaVizMode,
};
use crate::ui::components::*;
use crate::ui::slider::MediaSlider;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use media_shack_core::mpv_decoder::MpvFrameDecoder;
use media_shack_core::playground::{
    expand_playground_variants, normalize_recipe_for_codec, PlaygroundAxis, PlaygroundAxisKind,
    PlaygroundPresetItem, PlaygroundRunMode, PlaygroundRunRequest, PlaygroundSession,
    PlaygroundSourceInfo, PlaygroundVariant, PlaygroundVariantStatus,
};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const ORIGINAL_KEY: &str = "__original__";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum PlaygroundGalleryMode {
    Outputs,
    DeltaRgb,
    DeltaHeatmap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum PlaygroundCompareMode {
    SideBySide,
    Wipe,
    Delta,
}

pub(in crate::ui) struct BuiltinPgPreset {
    pub id: &'static str,
    pub label: &'static str,
    pub codec: VideoCodec,
    pub crf: u32,
    pub effort: &'static str,
    pub ten_bit: bool,
}

const BUILTIN_PRESETS: [BuiltinPgPreset; 6] = [
    BuiltinPgPreset {
        id: "hevc-hq",
        label: "HEVC High Quality (CRF 18)",
        codec: VideoCodec::Hevc,
        crf: 18,
        effort: "slow",
        ten_bit: true,
    },
    BuiltinPgPreset {
        id: "hevc-balanced",
        label: "HEVC Balanced (CRF 20)",
        codec: VideoCodec::Hevc,
        crf: 20,
        effort: "slow",
        ten_bit: true,
    },
    BuiltinPgPreset {
        id: "hevc-compact",
        label: "HEVC Compact (CRF 24)",
        codec: VideoCodec::Hevc,
        crf: 24,
        effort: "medium",
        ten_bit: true,
    },
    BuiltinPgPreset {
        id: "av1-hq",
        label: "AV1 High Quality (CRF 24)",
        codec: VideoCodec::Av1,
        crf: 24,
        effort: "5",
        ten_bit: true,
    },
    BuiltinPgPreset {
        id: "av1-balanced",
        label: "AV1 Balanced (CRF 27)",
        codec: VideoCodec::Av1,
        crf: 27,
        effort: "5",
        ten_bit: true,
    },
    BuiltinPgPreset {
        id: "av1-compact",
        label: "AV1 Compact (CRF 32)",
        codec: VideoCodec::Av1,
        crf: 32,
        effort: "6",
        ten_bit: true,
    },
];

fn axis_label(kind: PlaygroundAxisKind) -> &'static str {
    kind.display_name()
}

fn axis_choices(
    kind: PlaygroundAxisKind,
    base_codec: VideoCodec,
) -> &'static [(&'static str, &'static str)] {
    match kind {
        PlaygroundAxisKind::Codec => &[("hevc", "HEVC"), ("av1", "AV1")],
        PlaygroundAxisKind::Crf => &[
            ("16", "CRF 16"),
            ("18", "CRF 18"),
            ("20", "CRF 20"),
            ("22", "CRF 22"),
            ("24", "CRF 24"),
            ("26", "CRF 26"),
            ("28", "CRF 28"),
            ("32", "CRF 32"),
            ("36", "CRF 36"),
        ],
        PlaygroundAxisKind::Effort => match base_codec {
            VideoCodec::Hevc => &[("fast", "Fast"), ("medium", "Medium"), ("slow", "Slow")],
            VideoCodec::Av1 => &[
                ("8", "Fast (8)"),
                ("6", "Medium (6)"),
                ("5", "Slow (5)"),
                ("4", "Very Slow (4)"),
            ],
        },
        PlaygroundAxisKind::MaxHeight => &[
            ("0", "Orig Res"),
            ("1080", "1080p"),
            ("720", "720p"),
            ("480", "480p"),
        ],
        PlaygroundAxisKind::DenoiseFilter => &[
            ("off", "Off"),
            ("temporal", "Temporal"),
            ("chroma_speckles", "Chroma"),
            ("general", "General"),
        ],
        PlaygroundAxisKind::TenBit => &[("false", "8-bit"), ("true", "10-bit")],
        PlaygroundAxisKind::FilmGrain => &[
            ("0", "Grain 0"),
            ("4", "Grain 4"),
            ("8", "Grain 8"),
            ("12", "Grain 12"),
        ],
        PlaygroundAxisKind::HevcDenoise => &[
            ("0", "NR 0"),
            ("100", "NR 100"),
            ("250", "NR 250"),
            ("400", "NR 400"),
        ],
        PlaygroundAxisKind::Container => &[("mp4", "MP4"), ("mkv", "MKV")],
    }
}

fn axis_default_values(kind: PlaygroundAxisKind, base_codec: VideoCodec) -> Vec<String> {
    match kind {
        PlaygroundAxisKind::Codec => vec!["hevc".into(), "av1".into()],
        PlaygroundAxisKind::Crf => vec!["18".into(), "22".into(), "26".into(), "30".into()],
        PlaygroundAxisKind::Effort => match base_codec {
            VideoCodec::Hevc => vec!["fast".into(), "medium".into(), "slow".into()],
            VideoCodec::Av1 => vec!["8".into(), "6".into(), "5".into()],
        },
        PlaygroundAxisKind::MaxHeight => vec!["0".into(), "1080".into(), "720".into()],
        PlaygroundAxisKind::DenoiseFilter => {
            vec!["off".into(), "temporal".into(), "general".into()]
        }
        PlaygroundAxisKind::TenBit => vec!["false".into(), "true".into()],
        PlaygroundAxisKind::FilmGrain => vec!["0".into(), "4".into(), "8".into()],
        PlaygroundAxisKind::HevcDenoise => vec!["0".into(), "100".into(), "250".into()],
        PlaygroundAxisKind::Container => vec!["mp4".into(), "mkv".into()],
    }
}

fn all_axis_kinds() -> [PlaygroundAxisKind; 6] {
    [
        PlaygroundAxisKind::Crf,
        PlaygroundAxisKind::Codec,
        PlaygroundAxisKind::Effort,
        PlaygroundAxisKind::MaxHeight,
        PlaygroundAxisKind::DenoiseFilter,
        PlaygroundAxisKind::TenBit,
    ]
}

fn format_time_short(secs: f64) -> String {
    let s = secs.max(0.0);
    let m = (s / 60.0).floor() as u64;
    let rem = s - (m as f64) * 60.0;
    format!("{m}:{rem:04.1}")
}

pub(in crate::ui) struct PlaygroundUiState {
    pub(in crate::ui) source_paths: Vec<String>,
    pub(in crate::ui) source_path: String,
    pub(in crate::ui) sessions_by_source: HashMap<String, PlaygroundSession>,
    pub(in crate::ui) run_all_queue: Vec<String>,
    pub(in crate::ui) picker_open: bool,
    pub(in crate::ui) picker_search_input: Entity<InputState>,
    pub(in crate::ui) picker_selected: HashSet<String>,
    pub(in crate::ui) preset_modal_open: bool,
    pub(in crate::ui) preset_edit_id: Option<String>,
    pub(in crate::ui) preset_name_input: Entity<InputState>,
    pub(in crate::ui) preset_flags_input: Entity<InputState>,
    pub(in crate::ui) preset_codec: VideoCodec,
    pub(in crate::ui) preset_container: ContainerFormat,
    pub(in crate::ui) preset_crf: u32,
    pub(in crate::ui) preset_effort: String,
    pub(in crate::ui) preset_ten_bit: bool,
    pub(in crate::ui) preset_max_height: Option<u32>,
    pub(in crate::ui) preset_denoise_filter: DenoiseFilter,
    pub(in crate::ui) preset_film_grain: u8,
    pub(in crate::ui) preset_hevc_denoise: u16,
    pub(in crate::ui) preset_playground_only: bool,
    pub(in crate::ui) preset_error: Option<String>,
    pub(in crate::ui) source_info: Option<PlaygroundSourceInfo>,
    pub(in crate::ui) start_secs: f64,
    pub(in crate::ui) clip_secs: f64,
    pub(in crate::ui) run_mode: PlaygroundRunMode,
    pub(in crate::ui) selected_preset_ids: HashSet<String>,
    pub(in crate::ui) base_codec: VideoCodec,
    pub(in crate::ui) base_crf: u32,
    pub(in crate::ui) base_effort: String,
    pub(in crate::ui) axis_a_kind: PlaygroundAxisKind,
    pub(in crate::ui) axis_a_values: Vec<String>,
    pub(in crate::ui) axis_b_enabled: bool,
    pub(in crate::ui) axis_b_kind: PlaygroundAxisKind,
    pub(in crate::ui) axis_b_values: Vec<String>,
    pub(in crate::ui) session: Option<PlaygroundSession>,
    pub(in crate::ui) polling_session: bool,
    pub(in crate::ui) playing: bool,
    pub(in crate::ui) loop_enabled: bool,
    pub(in crate::ui) current_time: f64,
    pub(in crate::ui) duration: f64,
    pub(in crate::ui) gallery_mode: PlaygroundGalleryMode,
    pub(in crate::ui) delta_gain: f64,
    pub(in crate::ui) pin_a: Option<String>,
    pub(in crate::ui) pin_b: Option<String>,
    pub(in crate::ui) compare_mode: PlaygroundCompareMode,
    pub(in crate::ui) wipe_ratio: f64,
    pub(in crate::ui) wipe_dragging: Rc<Cell<bool>>,
    pub(in crate::ui) wipe_stage_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub(in crate::ui) seek_slider: Entity<MediaSlider>,
    pub(in crate::ui) playback_gen: u64,
    pub(in crate::ui) decode_gen: u64,
    pub(in crate::ui) decoders: Arc<Mutex<HashMap<String, MpvFrameDecoder>>>,
    pub(in crate::ui) decoded_bgra: HashMap<String, image::RgbaImage>,
    pub(in crate::ui) output_images: HashMap<String, Arc<RenderImage>>,
    pub(in crate::ui) delta_images: HashMap<String, (Arc<RenderImage>, f64, f64)>,
    pub(in crate::ui) compare_wipe_image: Option<Arc<RenderImage>>,
    pub(in crate::ui) compare_delta_image: Option<(Arc<RenderImage>, f64, f64)>,
}

impl PlaygroundUiState {
    pub(in crate::ui) fn new(
        seek_slider: Entity<MediaSlider>,
        picker_search_input: Entity<InputState>,
        preset_name_input: Entity<InputState>,
        preset_flags_input: Entity<InputState>,
    ) -> Self {
        let mut selected_preset_ids = HashSet::new();
        selected_preset_ids.insert("hevc-hq".to_string());
        selected_preset_ids.insert("hevc-balanced".to_string());
        selected_preset_ids.insert("av1-balanced".to_string());
        selected_preset_ids.insert("av1-compact".to_string());

        let base_codec = VideoCodec::Hevc;
        Self {
            source_paths: Vec::new(),
            source_path: String::new(),
            sessions_by_source: HashMap::new(),
            run_all_queue: Vec::new(),
            picker_open: false,
            picker_search_input,
            picker_selected: HashSet::new(),
            preset_modal_open: false,
            preset_edit_id: None,
            preset_name_input,
            preset_flags_input,
            preset_codec: VideoCodec::Hevc,
            preset_container: ContainerFormat::Mp4,
            preset_crf: 20,
            preset_effort: "slow".to_string(),
            preset_ten_bit: true,
            preset_max_height: None,
            preset_denoise_filter: DenoiseFilter::Off,
            preset_film_grain: 0,
            preset_hevc_denoise: 0,
            preset_playground_only: false,
            preset_error: None,
            source_info: None,
            start_secs: 0.0,
            clip_secs: 5.0,
            run_mode: PlaygroundRunMode::Presets,
            selected_preset_ids,
            base_codec,
            base_crf: 20,
            base_effort: "slow".to_string(),
            axis_a_kind: PlaygroundAxisKind::Crf,
            axis_a_values: axis_default_values(PlaygroundAxisKind::Crf, base_codec),
            axis_b_enabled: false,
            axis_b_kind: PlaygroundAxisKind::Effort,
            axis_b_values: axis_default_values(PlaygroundAxisKind::Effort, base_codec),
            session: None,
            polling_session: false,
            playing: false,
            loop_enabled: true,
            current_time: 0.0,
            duration: 5.0,
            gallery_mode: PlaygroundGalleryMode::Outputs,
            delta_gain: 8.0,
            pin_a: None,
            pin_b: None,
            compare_mode: PlaygroundCompareMode::SideBySide,
            wipe_ratio: 0.5,
            wipe_dragging: Rc::new(Cell::new(false)),
            wipe_stage_bounds: Rc::new(Cell::new(Bounds::default())),
            seek_slider,
            playback_gen: 0,
            decode_gen: 0,
            decoders: Arc::new(Mutex::new(HashMap::new())),
            decoded_bgra: HashMap::new(),
            output_images: HashMap::new(),
            delta_images: HashMap::new(),
            compare_wipe_image: None,
            compare_delta_image: None,
        }
    }

    pub(in crate::ui) fn build_request(&self, named_presets: &[NamedPreset]) -> PlaygroundRunRequest {
        let mut base_recipe = EncodeRecipe::archive_balanced_default();
        base_recipe.codec = self.base_codec;
        base_recipe.crf = self.base_crf;
        base_recipe.effort = self.base_effort.clone();
        normalize_recipe_for_codec(&mut base_recipe);

        let mut presets: Vec<PlaygroundPresetItem> = BUILTIN_PRESETS
            .iter()
            .filter(|p| self.selected_preset_ids.contains(p.id))
            .map(|p| {
                let mut r = EncodeRecipe::archive_balanced_default();
                r.codec = p.codec;
                r.crf = p.crf;
                r.effort = p.effort.to_string();
                r.ten_bit = p.ten_bit;
                normalize_recipe_for_codec(&mut r);
                PlaygroundPresetItem {
                    id: p.id.to_string(),
                    label: p.label.to_string(),
                    recipe: r,
                }
            })
            .collect();

        for np in named_presets {
            let key = format!("named-{}", np.id);
            if self.selected_preset_ids.contains(&key) {
                presets.push(PlaygroundPresetItem {
                    id: key,
                    label: np.name.clone(),
                    recipe: np.recipe.clone(),
                });
            }
        }

        let axis_a =
            if self.run_mode == PlaygroundRunMode::Matrix && !self.axis_a_values.is_empty() {
                Some(PlaygroundAxis {
                    kind: self.axis_a_kind,
                    values: self.axis_a_values.clone(),
                })
            } else {
                None
            };
        let axis_b = if self.run_mode == PlaygroundRunMode::Matrix
            && self.axis_b_enabled
            && self.axis_b_kind != self.axis_a_kind
            && !self.axis_b_values.is_empty()
        {
            Some(PlaygroundAxis {
                kind: self.axis_b_kind,
                values: self.axis_b_values.clone(),
            })
        } else {
            None
        };

        PlaygroundRunRequest {
            source_path: self.source_path.clone(),
            start_secs: Some(self.start_secs),
            duration_secs: Some(self.clip_secs),
            mode: self.run_mode,
            presets,
            base_recipe,
            axis_a,
            axis_b,
        }
    }

    pub(in crate::ui) fn planned_count(&self, named_presets: &[NamedPreset]) -> usize {
        expand_playground_variants(&self.build_request(named_presets))
            .map(|v| v.len())
            .unwrap_or(0)
    }

    pub(in crate::ui) fn recompute_derived_images(&mut self) {
        let mode = match self.gallery_mode {
            PlaygroundGalleryMode::DeltaHeatmap => DeltaVizMode::Heatmap,
            _ => DeltaVizMode::Rgb,
        };
        self.delta_images.clear();
        if let Some(orig) = self.decoded_bgra.get(ORIGINAL_KEY) {
            for (k, frame) in &self.decoded_bgra {
                if k == ORIGINAL_KEY {
                    continue;
                }
                let delta = compute_frame_delta_bgra(orig, frame, self.delta_gain, mode);
                self.delta_images.insert(k.clone(), delta);
            }
        }
        self.compare_wipe_image = None;
        self.compare_delta_image = None;
        if let (Some(ref pa), Some(ref pb)) = (self.pin_a.clone(), self.pin_b.clone()) {
            if let (Some(fa), Some(fb)) = (self.decoded_bgra.get(pa), self.decoded_bgra.get(pb)) {
                self.compare_wipe_image = Some(composite_wipe_bgra(fa, fb, self.wipe_ratio));
                self.compare_delta_image = Some(compute_frame_delta_bgra(
                    fa,
                    fb,
                    self.delta_gain,
                    mode,
                ));
            }
        }
    }

    pub(in crate::ui) fn clear_decoded_cache(&mut self) {
        self.decoded_bgra.clear();
        self.output_images.clear();
        self.delta_images.clear();
        self.compare_wipe_image = None;
        self.compare_delta_image = None;
        if let Ok(mut map) = self.decoders.lock() {
            for (_, dec) in map.drain() {
                dec.release();
            }
        }
    }
}

impl MediaShackApp {
    pub(in crate::ui) fn playground_ensure_default_source(&mut self, cx: &mut Context<Self>) {
        if !self.playground_ui.source_paths.is_empty() {
            if self.playground_ui.source_path.is_empty() {
                let first = self.playground_ui.source_paths[0].clone();
                self.playground_switch_active_source(first, cx);
            }
            return;
        }
        if let Some(rows) = self.active_rows() {
            if let Some(first) = rows
                .iter()
                .find(|r| !r.source_path.is_empty() && !r.source_path.starts_with("mock://"))
            {
                self.playground_add_sources(vec![first.source_path.clone()], true, cx);
            }
        }
    }

    pub(in crate::ui) fn playground_add_sources(
        &mut self,
        paths: Vec<String>,
        activate_first: bool,
        cx: &mut Context<Self>,
    ) {
        let mut valid = Vec::new();
        for raw in paths {
            let p = raw.trim().to_string();
            if p.is_empty() || p.starts_with("mock://") {
                continue;
            }
            if !valid.contains(&p) {
                valid.push(p);
            }
        }
        if valid.is_empty() {
            return;
        }
        for p in &valid {
            if !self.playground_ui.source_paths.contains(p) {
                self.playground_ui.source_paths.push(p.clone());
            }
        }
        if activate_first || self.playground_ui.source_path.is_empty() {
            let target = valid[0].clone();
            self.playground_switch_active_source(target, cx);
        } else {
            cx.notify();
        }
    }

    pub(in crate::ui) fn playground_add_sources_and_open(
        &mut self,
        paths: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let count = paths
            .iter()
            .filter(|p| !p.trim().is_empty() && !p.starts_with("mock://"))
            .count();
        if count == 0 {
            self.set_error("No local video files found in selection for Playground.");
            cx.notify();
            return;
        }
        self.playground_add_sources(paths, true, cx);
        self.switch_active_tab_mode(TabType::Playground, cx);
        self.set_status(format!(
            "Added {count} video{} to Playground.",
            if count == 1 { "" } else { "s" }
        ));
        cx.notify();
    }

    pub(in crate::ui) fn playground_remove_source(&mut self, path: &str, cx: &mut Context<Self>) {
        self.playground_ui.source_paths.retain(|p| p != path);
        self.playground_ui.sessions_by_source.remove(path);
        self.playground_ui.run_all_queue.retain(|p| p != path);
        if self.playground_ui.source_path == path {
            let fallback = self
                .playground_ui
                .source_paths
                .first()
                .cloned()
                .unwrap_or_default();
            self.playground_switch_active_source(fallback, cx);
        } else {
            cx.notify();
        }
    }

    pub(in crate::ui) fn playground_switch_active_source(
        &mut self,
        path: String,
        cx: &mut Context<Self>,
    ) {
        self.playground_stop_playback();
        self.playground_ui.clear_decoded_cache();
        self.playground_ui.current_time = 0.0;
        self.playground_ui.pin_a = None;
        self.playground_ui.pin_b = None;
        self.playground_select_source(path.clone(), cx);
        if let Some(cached) = self.playground_ui.sessions_by_source.get(&path).cloned() {
            self.playground_ui.duration = cached.duration_secs.max(1.0);
            self.playground_ui.seek_slider.update(cx, |s, cx| {
                s.set_range_and_value(0.0, cached.duration_secs.max(1.0) as f32, 0.0, cx);
            });
            self.playground_ui.session = Some(cached);
            self.playground_decode_all_at(0.0, cx);
        } else if self
            .playground_ui
            .session
            .as_ref()
            .is_some_and(|s| s.source_path != path)
        {
            self.playground_ui.session = None;
        }
        cx.notify();
    }

    pub(in crate::ui) fn playground_open_picker(&mut self, cx: &mut Context<Self>) {
        self.playground_ui.picker_selected.clear();
        self.playground_ui.picker_open = true;
        cx.notify();
    }

    pub(in crate::ui) fn playground_select_source(
        &mut self,
        path: String,
        cx: &mut Context<Self>,
    ) {
        self.playground_ui.source_path = path.clone();
        self.playground_ui.source_info = None;
        if path.is_empty() {
            cx.notify();
            return;
        }
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { backend.playground_probe_source(&path) })
                .await;
            let _ = this.update(cx, |app, cx| {
                if let Ok(info) = res {
                    if let Some(dur) = info.duration_secs {
                        if dur > 0.0 && app.playground_ui.start_secs >= dur {
                            app.playground_ui.start_secs = (dur * 0.2).floor();
                        }
                        if dur > 0.0 && app.playground_ui.clip_secs > dur {
                            app.playground_ui.clip_secs = dur.clamp(1.0, 15.0);
                        }
                    }
                    app.playground_ui.source_info = Some(info);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(in crate::ui) fn playground_browse_source(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Select Video(s) for Transcode Playground".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let picked: Vec<String> = paths
                .into_iter()
                .map(|p| p.to_string_lossy().to_string())
                .collect();
            if picked.is_empty() {
                return;
            }
            let _ = this.update(cx, |app, cx| {
                app.playground_add_sources(picked, true, cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::ui) fn playground_start_run(&mut self, cx: &mut Context<Self>) {
        let target = self.playground_ui.source_path.clone();
        self.playground_start_run_for_path(target, cx);
    }

    pub(in crate::ui) fn playground_start_run_all(&mut self, cx: &mut Context<Self>) {
        if self.playground_ui.source_paths.is_empty() {
            self.set_error("Add at least one video clip first.");
            cx.notify();
            return;
        }
        let first = self.playground_ui.source_paths[0].clone();
        self.playground_ui.run_all_queue = self.playground_ui.source_paths[1..].to_vec();
        self.playground_start_run_for_path(first, cx);
    }

    fn playground_start_run_for_path(&mut self, path: String, cx: &mut Context<Self>) {
        if path.trim().is_empty() {
            self.set_error("Choose a source video first.");
            cx.notify();
            return;
        }
        if !self.playground_ui.source_paths.contains(&path) {
            self.playground_ui.source_paths.push(path.clone());
        }
        self.playground_ui.source_path = path.clone();
        self.playground_stop_playback();
        self.playground_ui.clear_decoded_cache();
        self.playground_ui.current_time = 0.0;
        self.playground_ui.pin_a = None;
        self.playground_ui.pin_b = None;
        let named_presets = self
            .meta
            .as_ref()
            .map(|m| m.named_presets.as_slice())
            .unwrap_or(&[]);
        let req = self.playground_ui.build_request(named_presets);
        let backend = self.backend.clone();
        match backend.playground_start_run(req, |_| {}) {
            Ok(session) => {
                self.playground_ui.duration = session.duration_secs.max(1.0);
                self.playground_ui.seek_slider.update(cx, |s, cx| {
                    s.set_range_and_value(0.0, session.duration_secs.max(1.0) as f32, 0.0, cx);
                });
                self.playground_ui
                    .sessions_by_source
                    .insert(session.source_path.clone(), session.clone());
                self.playground_ui.session = Some(session);
                self.set_status("Transcode Playground started.");
                self.playground_start_session_poll(cx);
            }
            Err(err) => {
                self.playground_ui.run_all_queue.clear();
                self.set_error(err);
            }
        }
        cx.notify();
    }

    pub(in crate::ui) fn playground_cancel_run(&mut self, cx: &mut Context<Self>) {
        self.playground_ui.run_all_queue.clear();
        self.backend.playground_cancel_run();
        self.set_status("Stopping Playground run…");
        cx.notify();
    }

    pub(in crate::ui) fn playground_clear_cache(&mut self, cx: &mut Context<Self>) {
        self.playground_ui.run_all_queue.clear();
        self.playground_stop_playback();
        self.playground_ui.clear_decoded_cache();
        match self.backend.playground_clear_cache() {
            Ok(bytes) => {
                self.playground_ui.session = None;
                self.playground_ui.sessions_by_source.clear();
                self.playground_ui.pin_a = None;
                self.playground_ui.pin_b = None;
                self.set_status(format!(
                    "Cleared Playground cache ({}).",
                    format_bytes(bytes)
                ));
            }
            Err(err) => self.set_error(err),
        }
        cx.notify();
    }

    fn playground_start_session_poll(&mut self, cx: &mut Context<Self>) {
        if self.playground_ui.polling_session {
            return;
        }
        self.playground_ui.polling_session = true;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let mut prev_ready_count = 0usize;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(220))
                    .await;
                let snap = backend.playground_get_session();
                let keep_going = this.update(cx, |app, cx| {
                    let Some(sess) = snap else {
                        app.playground_ui.polling_session = false;
                        return false;
                    };
                    let ready_count = sess
                        .variants
                        .iter()
                        .filter(|v| v.status == PlaygroundVariantStatus::Ready)
                        .count();
                    let still_running = sess.running;
                    let was_canceled = sess.canceled;
                    let orig_ready = sess.original_sample_path.is_some();
                    app.playground_ui.duration = sess.duration_secs.max(1.0);
                    app.playground_ui
                        .sessions_by_source
                        .insert(sess.source_path.clone(), sess.clone());
                    app.playground_ui.session = Some(sess);
                    if orig_ready && (ready_count != prev_ready_count || !still_running) {
                        prev_ready_count = ready_count;
                        app.playground_decode_all_at(app.playground_ui.current_time, cx);
                    }
                    cx.notify();
                    if !still_running {
                        app.playground_ui.polling_session = false;
                        if was_canceled {
                            app.playground_ui.run_all_queue.clear();
                        } else if !app.playground_ui.run_all_queue.is_empty() {
                            let next = app.playground_ui.run_all_queue.remove(0);
                            app.playground_start_run_for_path(next, cx);
                        }
                        return false;
                    }
                    true
                });
                match keep_going {
                    Ok(true) => continue,
                    _ => break,
                }
            }
        })
        .detach();
    }

    pub(in crate::ui) fn playground_stop_playback(&mut self) {
        self.playground_ui.playing = false;
        self.playground_ui.playback_gen = self.playground_ui.playback_gen.wrapping_add(1);
    }

    pub(in crate::ui) fn playground_toggle_play_all(&mut self, cx: &mut Context<Self>) {
        if self.playground_ui.playing {
            self.playground_stop_playback();
            cx.notify();
            return;
        }
        let has_ready = self.playground_ui.session.as_ref().is_some_and(|s| {
            s.original_sample_path.is_some()
                && s.variants
                    .iter()
                    .any(|v| v.status == PlaygroundVariantStatus::Ready)
        });
        if !has_ready {
            return;
        }
        if self.playground_ui.current_time >= self.playground_ui.duration - 0.1 {
            self.playground_ui.current_time = 0.0;
        }
        self.playground_ui.playing = true;
        self.playground_ui.playback_gen = self.playground_ui.playback_gen.wrapping_add(1);
        let gen = self.playground_ui.playback_gen;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let step_secs = 0.125; // ~8 synchronized gallery fps across all outputs + live deltas
            loop {
                let tick_start = std::time::Instant::now();
                let next_t = this.update(cx, |app, cx| {
                    if !app.playground_ui.playing || app.playground_ui.playback_gen != gen {
                        return None;
                    }
                    let dur = app.playground_ui.duration.max(0.5);
                    let mut t = app.playground_ui.current_time + step_secs;
                    if t >= dur {
                        if app.playground_ui.loop_enabled {
                            t = 0.0;
                        } else {
                            app.playground_ui.current_time = dur;
                            app.playground_ui.playing = false;
                            app.playground_ui.seek_slider.update(cx, |s, cx| {
                                s.set_value(dur as f32, cx);
                            });
                            cx.notify();
                            return None;
                        }
                    }
                    app.playground_ui.current_time = t;
                    app.playground_ui.seek_slider.update(cx, |s, cx| {
                        s.set_value(t as f32, cx);
                    });
                    Some(t)
                });
                let Ok(Some(t)) = next_t else {
                    break;
                };
                let _ = this.update(cx, |app, cx| {
                    app.playground_decode_all_at(t, cx);
                });
                let elapsed = tick_start.elapsed();
                let target = Duration::from_millis(125);
                if elapsed < target {
                    cx.background_executor().timer(target - elapsed).await;
                } else {
                    cx.background_executor().timer(Duration::from_millis(16)).await;
                }
            }
        })
        .detach();
    }

    pub(in crate::ui) fn playground_seek_to(&mut self, secs: f64, cx: &mut Context<Self>) {
        let dur = self.playground_ui.duration.max(0.5);
        let clamped = secs.clamp(0.0, dur);
        self.playground_ui.current_time = clamped;
        self.playground_ui.seek_slider.update(cx, |s, cx| {
            s.set_range_and_value(0.0, dur as f32, clamped as f32, cx);
        });
        self.playground_decode_all_at(clamped, cx);
        cx.notify();
    }

    pub(in crate::ui) fn playground_decode_all_at(&mut self, secs: f64, cx: &mut Context<Self>) {
        let Some(sess) = self.playground_ui.session.as_ref() else {
            return;
        };
        let mut targets: Vec<(String, PathBuf)> = Vec::new();
        if let Some(ref orig_p) = sess.original_sample_path {
            targets.push((ORIGINAL_KEY.to_string(), PathBuf::from(orig_p)));
        }
        for v in &sess.variants {
            if v.status == PlaygroundVariantStatus::Ready {
                if let Some(ref out_p) = v.output_path {
                    targets.push((v.id.clone(), PathBuf::from(out_p)));
                }
            }
        }
        if targets.is_empty() {
            return;
        }
        self.playground_ui.decode_gen = self.playground_ui.decode_gen.wrapping_add(1);
        let gen = self.playground_ui.decode_gen;
        let decoders = self.playground_ui.decoders.clone();

        cx.spawn(async move |this, cx| {
            let decoded: Vec<(String, image::RgbaImage)> = cx
                .background_executor()
                .spawn(async move {
                    let mut out = Vec::with_capacity(targets.len());
                    if let Ok(mut map) = decoders.lock() {
                        for (key, path) in targets {
                            let dec = map.entry(key.clone()).or_insert_with(MpvFrameDecoder::new);
                            if let Ok((img, _)) = dec.decode_frame_bgra_keep_open(&path, secs, 480)
                            {
                                out.push((key, img));
                            }
                        }
                    }
                    out
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.playground_ui.decode_gen != gen {
                    return;
                }
                for (key, bgra) in decoded {
                    let rimg = render_image_from_bgra(bgra.clone());
                    app.playground_ui.output_images.insert(key.clone(), rimg);
                    app.playground_ui.decoded_bgra.insert(key, bgra);
                }
                app.playground_ui.recompute_derived_images();
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::ui) fn playground_apply_recipe_to_queue(
        &mut self,
        variant: &PlaygroundVariant,
        cx: &mut Context<Self>,
    ) {
        let Some(meta) = self.meta.as_ref() else {
            return;
        };
        let target = meta
            .queues
            .iter()
            .find(|q| q.tab_type == TabType::Encode)
            .cloned()
            .or_else(|| self.active_tab().cloned());
        let Some(mut tab) = target else {
            return;
        };
        tab.recipe = variant.recipe.clone();
        if let Err(err) = self.backend.update_queue_tab(&tab) {
            self.set_error(err);
        } else {
            self.invalidate_pending_tab_update(Some(&tab.id));
            self.set_status(format!(
                "Applied \"{}\" recipe to \"{}\".",
                variant.label, tab.name
            ));
            self.reload_meta_only(cx);
        }
        cx.notify();
    }

    pub(in crate::ui) fn render_playground_setup_panel(
        &self,
        el: Stateful<Div>,
        _cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let named_presets = self
            .meta
            .as_ref()
            .map(|m| m.named_presets.as_slice())
            .unwrap_or(&[]);
        let variant_count = self
            .playground_ui
            .session
            .as_ref()
            .map(|s| s.variants.len())
            .unwrap_or_else(|| self.playground_ui.planned_count(named_presets));
        el.child(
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
                        .gap(px(6.0))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(Palette::text())
                        .child(lucide_icon(IconName::FlaskConical, 13.0, Palette::accent_text()))
                        .child("Transcode Playground"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::muted())
                        .child(format!(
                            "Compare presets or an A × B parameter sweep on a short sample clip ({variant_count} variants)."
                        )),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::muted())
                        .child("Use Play All to step all gallery outputs or live deltas simultaneously, drag the progress bar to scrub every tile together, and Pin A / Pin B for 2-video comparison."),
                ),
        )
    }

    pub(in crate::ui) fn render_playground_workspace(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let pg = &self.playground_ui;
        let sess = pg.session.as_ref();
        let is_running = sess.is_some_and(|s| s.running);
        let named_presets: &[NamedPreset] = self
            .meta
            .as_ref()
            .map(|m| m.named_presets.as_slice())
            .unwrap_or(&[]);
        let planned_count = pg.planned_count(named_presets);
        let can_run = !pg.source_path.is_empty() && planned_count > 0 && !is_running;
        let ready_variants = sess
            .map(|s| {
                s.variants
                    .iter()
                    .filter(|v| v.status == PlaygroundVariantStatus::Ready)
                    .count()
            })
            .unwrap_or(0);
        let total_variants = sess.map(|s| s.variants.len()).unwrap_or(0);
        let completed_variants = sess
            .map(|s| {
                s.variants
                    .iter()
                    .filter(|v| {
                        matches!(
                            v.status,
                            PlaygroundVariantStatus::Ready
                                | PlaygroundVariantStatus::Failed
                                | PlaygroundVariantStatus::Canceled
                        )
                    })
                    .count()
            })
            .unwrap_or(0);

        let has_tab_clips = self.active_rows().is_some_and(|rows| {
            rows.iter()
                .any(|r| !r.source_path.is_empty() && !r.source_path.starts_with("mock://"))
        });
        let source_clips_count = pg.source_paths.len();

        let source_name = if pg.source_path.is_empty() {
            "No source video selected".to_string()
        } else {
            std::path::Path::new(&pg.source_path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&pg.source_path)
                .to_string()
        };

        let source_meta_str = pg.source_info.as_ref().map(|info| {
            let res = match (info.width, info.height) {
                (Some(w), Some(h)) => format!("{w}×{h}"),
                _ => "—".to_string(),
            };
            format!(
                "{} · {} · {} · {}",
                info.codec.as_deref().unwrap_or("—"),
                res,
                format_duration(info.duration_secs),
                format_bytes(info.size_bytes),
            )
        });

        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .child(
                div()
                    .id("playground-scroll")
                    .flex()
                    .flex_col()
                    .size_full()
                    .gap(px(10.0))
                    .pr(px(4.0))
                    // 1. Setup Card
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(10.0))
                            .p(px(12.0))
                            .rounded(px(12.0))
                            .bg(Palette::surface())
                            .border_1()
                            .border_color(Palette::border())
                            // Source Row
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.0))
                                            .min_w_0()
                                            .child(lucide_icon(
                                                IconName::Film,
                                                15.0,
                                                Palette::accent_text(),
                                            ))
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .min_w_0()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(Palette::text())
                                                            .truncate()
                                                            .child(source_name),
                                                    )
                                                    .when_some(source_meta_str, |d, meta| {
                                                        d.child(
                                                            div()
                                                                .text_size(px(10.5))
                                                                .text_color(Palette::muted())
                                                                .child(meta),
                                                        )
                                                    }),
                                            )
                                            .when(has_tab_clips, |d| {
                                                d.child(
                                                    div()
                                                        .id("pg-pick-list-btn")
                                                        .px(px(9.0))
                                                        .py(px(4.0))
                                                        .rounded(px(7.0))
                                                        .cursor_pointer()
                                                        .bg(Palette::surface_elevated())
                                                        .border_1()
                                                        .border_color(Palette::border_strong())
                                                        .hover(|s| s.bg(Palette::hover_bg()))
                                                        .text_xs()
                                                        .text_color(Palette::text())
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.playground_open_picker(cx);
                                                        }))
                                                        .child("+ Pick from Video List…"),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .id("pg-browse-btn")
                                                    .px(px(9.0))
                                                    .py(px(4.0))
                                                    .rounded(px(7.0))
                                                    .cursor_pointer()
                                                    .bg(Palette::surface_elevated())
                                                    .border_1()
                                                    .border_color(Palette::border_strong())
                                                    .hover(|s| s.bg(Palette::hover_bg()))
                                                    .text_xs()
                                                    .text_color(Palette::text())
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.playground_browse_source(cx);
                                                    }))
                                                    .child("Browse…"),
                                            ),
                                    )
                                    // Start / Clip Duration Steppers
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(10.0))
                                            .text_xs()
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(4.0))
                                                    .child(
                                                        div()
                                                            .text_color(Palette::muted())
                                                            .child("Start:"),
                                                    )
                                                    .child(choice_pill(
                                                        "pg-start-minus",
                                                        "−5s",
                                                        false,
                                                        cx.listener(|this, _, _, cx| {
                                                            this.playground_ui.start_secs =
                                                                (this.playground_ui.start_secs - 5.0).max(0.0);
                                                            cx.notify();
                                                        }),
                                                    ))
                                                    .child(
                                                        div()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(Palette::text())
                                                            .child(format!("{:.0}s", pg.start_secs)),
                                                    )
                                                    .child(choice_pill(
                                                        "pg-start-plus",
                                                        "+5s",
                                                        false,
                                                        cx.listener(|this, _, _, cx| {
                                                            let max_s = this
                                                                .playground_ui
                                                                .source_info
                                                                .as_ref()
                                                                .and_then(|i| i.duration_secs)
                                                                .unwrap_or(3600.0);
                                                            this.playground_ui.start_secs =
                                                                (this.playground_ui.start_secs + 5.0)
                                                                    .min((max_s - 1.0).max(0.0));
                                                            cx.notify();
                                                        }),
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(4.0))
                                                    .child(
                                                        div()
                                                            .text_color(Palette::muted())
                                                            .child("Clip:"),
                                                    )
                                                    .children([3.0f64, 5.0, 8.0, 10.0].into_iter().map(|sec| {
                                                        let on = (pg.clip_secs - sec).abs() < 0.01;
                                                        choice_pill(
                                                            SharedString::from(format!("pg-clip-{sec}")),
                                                            format!("{sec:.0}s"),
                                                            on,
                                                            cx.listener(move |this, _, _, cx| {
                                                                this.playground_ui.clip_secs = sec;
                                                                cx.notify();
                                                            }),
                                                        )
                                                    })),
                                            ),
                                    ),
                            )
                            // Multi-file Source Clips Strip
                            .when(!pg.source_paths.is_empty(), |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(6.0))
                                        .pt(px(2.0))
                                        .border_t_1()
                                        .border_color(Palette::border())
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::muted())
                                                .child(format!("Clips ({source_clips_count}):")),
                                        )
                                        .children(pg.source_paths.iter().enumerate().map(
                                            |(i, path)| {
                                                let active = pg.source_path == *path;
                                                let name = std::path::Path::new(path)
                                                    .file_name()
                                                    .and_then(|n| n.to_str())
                                                    .unwrap_or(path)
                                                    .to_string();
                                                let dot_color = match pg.sessions_by_source.get(path) {
                                                    Some(s) if s.running => Palette::accent(),
                                                    Some(s) if s.error.is_some() => Palette::danger(),
                                                    Some(s)
                                                        if s.variants.iter().any(|v| {
                                                            v.status == PlaygroundVariantStatus::Ready
                                                        }) =>
                                                    {
                                                        Palette::ok()
                                                    }
                                                    _ => Palette::muted(),
                                                };
                                                let path_sel = path.clone();
                                                let path_rem = path.clone();
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .rounded(px(7.0))
                                                    .overflow_hidden()
                                                    .bg(if active {
                                                        Palette::accent_soft()
                                                    } else {
                                                        Palette::canvas()
                                                    })
                                                    .border_1()
                                                    .border_color(if active {
                                                        Palette::accent()
                                                    } else {
                                                        Palette::border()
                                                    })
                                                    .child(
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "pg-clip-sel-{i}"
                                                            )))
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(5.0))
                                                            .px(px(8.0))
                                                            .py(px(3.0))
                                                            .cursor_pointer()
                                                            .text_size(px(11.0))
                                                            .font_weight(if active {
                                                                FontWeight::SEMIBOLD
                                                            } else {
                                                                FontWeight::NORMAL
                                                            })
                                                            .text_color(Palette::text())
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.playground_switch_active_source(
                                                                        path_sel.clone(),
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(
                                                                div()
                                                                    .w(px(6.0))
                                                                    .h(px(6.0))
                                                                    .rounded_full()
                                                                    .bg(dot_color),
                                                            )
                                                            .child(name),
                                                    )
                                                    .child(
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "pg-clip-rem-{i}"
                                                            )))
                                                            .px(px(6.0))
                                                            .py(px(3.0))
                                                            .border_l_1()
                                                            .border_color(Palette::border())
                                                            .cursor_pointer()
                                                            .text_size(px(11.0))
                                                            .text_color(Palette::muted())
                                                            .hover(|s| {
                                                                s.bg(Palette::hover_bg())
                                                                    .text_color(Palette::text())
                                                            })
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.playground_remove_source(
                                                                        &path_rem, cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child("×"),
                                                    )
                                            },
                                        )),
                                )
                            })
                            // Mode Switch + Primary CTA Row
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .child(
                                        toolbar_seg_group()
                                            .child(
                                                div()
                                                    .id("pg-mode-presets")
                                                    .px(px(10.0))
                                                    .py(px(4.0))
                                                    .rounded(px(5.0))
                                                    .cursor_pointer()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .bg(if pg.run_mode == PlaygroundRunMode::Presets {
                                                        Palette::seg_active()
                                                    } else {
                                                        rgba(0x00000000)
                                                    })
                                                    .text_color(if pg.run_mode == PlaygroundRunMode::Presets {
                                                        Palette::text()
                                                    } else {
                                                        Palette::muted()
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.playground_ui.run_mode =
                                                            PlaygroundRunMode::Presets;
                                                        cx.notify();
                                                    }))
                                                    .child("Presets Shootout"),
                                            )
                                            .child(
                                                div()
                                                    .id("pg-mode-matrix")
                                                    .px(px(10.0))
                                                    .py(px(4.0))
                                                    .rounded(px(5.0))
                                                    .cursor_pointer()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .bg(if pg.run_mode == PlaygroundRunMode::Matrix {
                                                        Palette::seg_active()
                                                    } else {
                                                        rgba(0x00000000)
                                                    })
                                                    .text_color(if pg.run_mode == PlaygroundRunMode::Matrix {
                                                        Palette::text()
                                                    } else {
                                                        Palette::muted()
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.playground_ui.run_mode =
                                                            PlaygroundRunMode::Matrix;
                                                        cx.notify();
                                                    }))
                                                    .child("Parameterize (A × B)"),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child(format!(
                                                        "{planned_count} variant{}",
                                                        if planned_count == 1 { "" } else { "s" }
                                                    )),
                                            )
                                            .when(sess.is_some() && !is_running, |d| {
                                                d.child(
                                                    div()
                                                        .id("pg-clear-cache")
                                                        .px(px(9.0))
                                                        .py(px(5.0))
                                                        .rounded(px(7.0))
                                                        .cursor_pointer()
                                                        .bg(Palette::surface_elevated())
                                                        .border_1()
                                                        .border_color(Palette::border())
                                                        .hover(|s| s.bg(Palette::hover_bg()))
                                                        .text_xs()
                                                        .text_color(Palette::muted())
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.playground_clear_cache(cx);
                                                        }))
                                                        .child("Clear Cache"),
                                                )
                                            })
                                            .when(is_running, |d| {
                                                d.child(
                                                    div()
                                                        .id("pg-stop-run")
                                                        .px(px(12.0))
                                                        .py(px(5.0))
                                                        .rounded(px(7.0))
                                                        .cursor_pointer()
                                                        .bg(Palette::danger_soft())
                                                        .border_1()
                                                        .border_color(Palette::danger())
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(Palette::danger())
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.playground_cancel_run(cx);
                                                        }))
                                                        .child(format!(
                                                            "Stop ({completed_variants}/{total_variants})"
                                                        )),
                                                )
                                            })
                                            .when(!is_running && source_clips_count > 1, |d| {
                                                d.child(
                                                    div()
                                                        .id("pg-run-all-clips")
                                                        .px(px(10.0))
                                                        .py(px(5.0))
                                                        .rounded(px(7.0))
                                                        .when(planned_count > 0, |b| b.cursor_pointer())
                                                        .when(planned_count == 0, |b| b.opacity(0.45))
                                                        .bg(Palette::surface_elevated())
                                                        .border_1()
                                                        .border_color(Palette::border_strong())
                                                        .hover(|s| s.bg(Palette::hover_bg()))
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(Palette::text())
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            if planned_count > 0 {
                                                                this.playground_start_run_all(cx);
                                                            }
                                                        }))
                                                        .child(format!(
                                                            "Run All Clips ({source_clips_count})"
                                                        )),
                                                )
                                            })
                                            .when(!is_running, |d| {
                                                d.child(
                                                    div()
                                                        .id("pg-start-run")
                                                        .px(px(12.0))
                                                        .py(px(5.0))
                                                        .rounded(px(7.0))
                                                        .when(can_run, |b| b.cursor_pointer())
                                                        .when(!can_run, |b| b.opacity(0.45))
                                                        .bg(Palette::accent())
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(Palette::accent_fg())
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            if can_run {
                                                                this.playground_start_run(cx);
                                                            }
                                                        }))
                                                        .child(format!(
                                                            "Run Playground ({planned_count})"
                                                        )),
                                                )
                                            }),
                                    ),
                            )
                            // Mode-Specific Controls: Presets OR Parameterize (A x B)
                            .when(pg.run_mode == PlaygroundRunMode::Presets, |d| {
                                d.child(self.render_playground_presets_panel(named_presets, cx))
                            })
                            .when(pg.run_mode == PlaygroundRunMode::Matrix, |d| {
                                d.child(self.render_playground_sweep_controls(cx))
                            }),
                    )
                    // 2. Shared Master Transport Bar (Play All, Step, Drag-to-Seek Progress Bar, Loop, Outputs/Delta)
                    .when(sess.is_some() && ready_variants > 0, |d| {
                        d.child(self.render_playground_transport_bar(cx))
                    })
                    // 3. Two-Video Compare Panel (when Pin A & Pin B are active)
                    .when(pg.pin_a.is_some() && pg.pin_b.is_some(), |d| {
                        d.child(self.render_playground_compare_panel(cx))
                    })
                    // 4. Gallery Grid (Original + Encoded Variants)
                    .when_some(sess, |d, s| {
                        d.child(self.render_playground_gallery_grid(s, cx))
                    })
                    .when(sess.is_none(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .items_center()
                                .justify_center()
                                .gap(px(8.0))
                                .p(px(32.0))
                                .rounded(px(12.0))
                                .bg(Palette::surface())
                                .border_1()
                                .border_color(Palette::border())
                                .child(lucide_icon(IconName::FlaskConical, 24.0, Palette::muted()))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::text())
                                        .child("Ready to run Transcode Playground"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(Palette::muted())
                                        .child("Pick a video, select presets or an A × B parameter sweep, and click Run Playground."),
                                ),
                        )
                    })
                    .overflow_y_scrollbar(),
            )
    }

    fn render_playground_sweep_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let pg = &self.playground_ui;
        let base_codec = pg.base_codec;
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .pt(px(4.0))
            .border_t_1()
            .border_color(Palette::border())
            // Base recipe row
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.0))
                    .text_xs()
                    .child(div().text_color(Palette::muted()).child("Base:"))
                    .children([(VideoCodec::Hevc, "HEVC"), (VideoCodec::Av1, "AV1")].into_iter().map(
                        |(c, lbl)| {
                            choice_pill(
                                SharedString::from(format!("pg-base-codec-{lbl}")),
                                lbl,
                                pg.base_codec == c,
                                cx.listener(move |this, _, _, cx| {
                                    if this.playground_ui.base_codec != c {
                                        this.playground_ui.base_codec = c;
                                        this.playground_ui.base_effort = match c {
                                            VideoCodec::Hevc => "slow".to_string(),
                                            VideoCodec::Av1 => "5".to_string(),
                                        };
                                        if this.playground_ui.axis_a_kind
                                            == PlaygroundAxisKind::Effort
                                        {
                                            this.playground_ui.axis_a_values =
                                                axis_default_values(PlaygroundAxisKind::Effort, c);
                                        }
                                        if this.playground_ui.axis_b_kind
                                            == PlaygroundAxisKind::Effort
                                        {
                                            this.playground_ui.axis_b_values =
                                                axis_default_values(PlaygroundAxisKind::Effort, c);
                                        }
                                        cx.notify();
                                    }
                                }),
                            )
                        },
                    ))
                    .child(div().text_color(Palette::muted()).child("· CRF:"))
                    .children([18u32, 22, 26, 30].into_iter().map(|crf| {
                        choice_pill(
                            SharedString::from(format!("pg-base-crf-{crf}")),
                            format!("{crf}"),
                            pg.base_crf == crf,
                            cx.listener(move |this, _, _, cx| {
                                this.playground_ui.base_crf = crf;
                                cx.notify();
                            }),
                        )
                    })),
            )
            // Axis A
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .p(px(8.0))
                    .rounded(px(8.0))
                    .bg(Palette::canvas())
                    .border_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(5.0))
                            .text_xs()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child("Axis A:"),
                            )
                            .children(all_axis_kinds().into_iter().map(|k| {
                                choice_pill(
                                    SharedString::from(format!("pg-ax-a-{k:?}")),
                                    axis_label(k),
                                    pg.axis_a_kind == k,
                                    cx.listener(move |this, _, _, cx| {
                                        if this.playground_ui.axis_a_kind != k {
                                            let c = this.playground_ui.base_codec;
                                            this.playground_ui.axis_a_kind = k;
                                            this.playground_ui.axis_a_values =
                                                axis_default_values(k, c);
                                            if this.playground_ui.axis_b_kind == k {
                                                let alt = all_axis_kinds()
                                                    .into_iter()
                                                    .find(|&o| o != k)
                                                    .unwrap_or(PlaygroundAxisKind::Effort);
                                                this.playground_ui.axis_b_kind = alt;
                                                this.playground_ui.axis_b_values =
                                                    axis_default_values(alt, c);
                                            }
                                            cx.notify();
                                        }
                                    }),
                                )
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(5.0))
                            .children(axis_choices(pg.axis_a_kind, base_codec).iter().map(
                                |&(val, lbl)| {
                                    let on = pg.axis_a_values.iter().any(|v| v == val);
                                    let val_s = val.to_string();
                                    choice_pill(
                                        SharedString::from(format!("pg-ax-a-v-{val}")),
                                        lbl,
                                        on,
                                        cx.listener(move |this, _, _, cx| {
                                            if let Some(pos) = this
                                                .playground_ui
                                                .axis_a_values
                                                .iter()
                                                .position(|v| v == &val_s)
                                            {
                                                this.playground_ui.axis_a_values.remove(pos);
                                            } else {
                                                this.playground_ui.axis_a_values.push(val_s.clone());
                                            }
                                            cx.notify();
                                        }),
                                    )
                                },
                            )),
                    ),
            )
            // Axis B (optional 2D A x B)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .p(px(8.0))
                    .rounded(px(8.0))
                    .bg(Palette::canvas())
                    .border_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(5.0))
                            .text_xs()
                            .child(choice_pill(
                                "pg-ax-b-toggle",
                                if pg.axis_b_enabled {
                                    "✓ Axis B (2D A × B)"
                                } else {
                                    "+ Add Axis B (2D A × B)"
                                },
                                pg.axis_b_enabled,
                                cx.listener(|this, _, _, cx| {
                                    this.playground_ui.axis_b_enabled =
                                        !this.playground_ui.axis_b_enabled;
                                    cx.notify();
                                }),
                            ))
                            .when(pg.axis_b_enabled, |d| {
                                d.children(
                                    all_axis_kinds()
                                        .into_iter()
                                        .filter(|&k| k != pg.axis_a_kind)
                                        .map(|k| {
                                            choice_pill(
                                                SharedString::from(format!("pg-ax-b-{k:?}")),
                                                axis_label(k),
                                                pg.axis_b_kind == k,
                                                cx.listener(move |this, _, _, cx| {
                                                    if this.playground_ui.axis_b_kind != k {
                                                        let c = this.playground_ui.base_codec;
                                                        this.playground_ui.axis_b_kind = k;
                                                        this.playground_ui.axis_b_values =
                                                            axis_default_values(k, c);
                                                        cx.notify();
                                                    }
                                                }),
                                            )
                                        }),
                                )
                            }),
                    )
                    .when(pg.axis_b_enabled, |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(5.0))
                                .children(axis_choices(pg.axis_b_kind, base_codec).iter().map(
                                    |&(val, lbl)| {
                                        let on = pg.axis_b_values.iter().any(|v| v == val);
                                        let val_s = val.to_string();
                                        choice_pill(
                                            SharedString::from(format!("pg-ax-b-v-{val}")),
                                            lbl,
                                            on,
                                            cx.listener(move |this, _, _, cx| {
                                                if let Some(pos) = this
                                                    .playground_ui
                                                    .axis_b_values
                                                    .iter()
                                                    .position(|v| v == &val_s)
                                                {
                                                    this.playground_ui.axis_b_values.remove(pos);
                                                } else {
                                                    this.playground_ui
                                                        .axis_b_values
                                                        .push(val_s.clone());
                                                }
                                                cx.notify();
                                            }),
                                        )
                                    },
                                )),
                        )
                    }),
            )
    }

    fn render_playground_transport_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let pg = &self.playground_ui;
        let is_delta = pg.gallery_mode != PlaygroundGalleryMode::Outputs;
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .p(px(10.0))
            .rounded(px(10.0))
            .bg(Palette::surface())
            .border_1()
            .border_color(Palette::accent_border())
            // Row 1: Play All / Step / Drag-to-Seek Slider / Timestamp / Loop
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id("pg-play-all")
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(7.0))
                            .cursor_pointer()
                            .bg(Palette::accent())
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Palette::accent_fg())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.playground_toggle_play_all(cx);
                            }))
                            .child(lucide_icon(
                                if pg.playing {
                                    IconName::Pause
                                } else {
                                    IconName::Play
                                },
                                12.0,
                                Palette::accent_fg(),
                            ))
                            .child(if pg.playing {
                                if is_delta {
                                    "Pause All Deltas"
                                } else {
                                    "Pause All"
                                }
                            } else if is_delta {
                                "Play All Deltas"
                            } else {
                                "Play All"
                            }),
                    )
                    .child(choice_pill(
                        "pg-step-back",
                        "−0.5s",
                        false,
                        cx.listener(|this, _, _, cx| {
                            let t = this.playground_ui.current_time - 0.5;
                            this.playground_seek_to(t, cx);
                        }),
                    ))
                    .child(choice_pill(
                        "pg-step-fwd",
                        "+0.5s",
                        false,
                        cx.listener(|this, _, _, cx| {
                            let t = this.playground_ui.current_time + 0.5;
                            this.playground_seek_to(t, cx);
                        }),
                    ))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(Palette::text())
                            .child(format_time_short(pg.current_time)),
                    )
                    .child(div().flex_1().min_w(px(120.0)).child(pg.seek_slider.clone()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(Palette::muted())
                            .child(format_time_short(pg.duration)),
                    )
                    .child(choice_pill(
                        "pg-loop",
                        if pg.loop_enabled { "Loop: On" } else { "Loop: Off" },
                        pg.loop_enabled,
                        cx.listener(|this, _, _, cx| {
                            this.playground_ui.loop_enabled = !this.playground_ui.loop_enabled;
                            cx.notify();
                        }),
                    )),
            )
            // Row 2: Outputs | Delta RGB | Delta Heatmap + Gain
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .child(choice_pill(
                                "pg-gal-outputs",
                                "Outputs",
                                pg.gallery_mode == PlaygroundGalleryMode::Outputs,
                                cx.listener(|this, _, _, cx| {
                                    this.playground_ui.gallery_mode =
                                        PlaygroundGalleryMode::Outputs;
                                    cx.notify();
                                }),
                            ))
                            .child(choice_pill(
                                "pg-gal-delta-rgb",
                                "Delta RGB",
                                pg.gallery_mode == PlaygroundGalleryMode::DeltaRgb,
                                cx.listener(|this, _, _, cx| {
                                    this.playground_ui.gallery_mode =
                                        PlaygroundGalleryMode::DeltaRgb;
                                    this.playground_ui.recompute_derived_images();
                                    cx.notify();
                                }),
                            ))
                            .child(choice_pill(
                                "pg-gal-delta-heat",
                                "Delta Heatmap",
                                pg.gallery_mode == PlaygroundGalleryMode::DeltaHeatmap,
                                cx.listener(|this, _, _, cx| {
                                    this.playground_ui.gallery_mode =
                                        PlaygroundGalleryMode::DeltaHeatmap;
                                    this.playground_ui.recompute_derived_images();
                                    cx.notify();
                                }),
                            )),
                    )
                    .when(
                        is_delta || pg.compare_mode == PlaygroundCompareMode::Delta,
                        |d| {
                            d.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .text_xs()
                                    .child(div().text_color(Palette::muted()).child("Gain:"))
                                    .children([4.0f64, 8.0, 16.0].into_iter().map(|g| {
                                        choice_pill(
                                            SharedString::from(format!("pg-gain-{g}")),
                                            format!("{g:.0}×"),
                                            (pg.delta_gain - g).abs() < 0.01,
                                            cx.listener(move |this, _, _, cx| {
                                                this.playground_ui.delta_gain = g;
                                                this.playground_ui.recompute_derived_images();
                                                cx.notify();
                                            }),
                                        )
                                    })),
                            )
                        },
                    ),
            )
    }

    fn update_playground_wipe_from_x(&mut self, mouse_x: Pixels, cx: &mut Context<Self>) {
        let bounds = self.playground_ui.wipe_stage_bounds.get();
        let stage_w: f32 = bounds.size.width.into();
        let stage_h: f32 = bounds.size.height.into();
        if stage_w <= 0.0 {
            return;
        }
        let (img_w, img_h) = self
            .playground_ui
            .compare_wipe_image
            .as_ref()
            .map(|rimg| {
                let sz = rimg.size(0);
                (sz.width.0.max(1) as f32, sz.height.0.max(1) as f32)
            })
            .unwrap_or((stage_w, stage_h));
        let origin_x: f32 = bounds.origin.x.into();
        let ratio = crate::ui::preview_modal::wipe_ratio_from_pointer_x(
            mouse_x.into(),
            origin_x,
            stage_w,
            stage_h,
            img_w,
            img_h,
            false,
        );
        if (self.playground_ui.wipe_ratio - ratio).abs() > 1e-4 {
            self.playground_ui.wipe_ratio = ratio;
            self.playground_ui.recompute_derived_images();
            cx.notify();
        }
    }

    fn render_playground_compare_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let pg = &self.playground_ui;
        let pin_a = pg.pin_a.as_deref().unwrap_or(ORIGINAL_KEY);
        let pin_b = pg.pin_b.as_deref().unwrap_or(ORIGINAL_KEY);
        let label_for = |key: &str| -> String {
            if key == ORIGINAL_KEY {
                "Original".to_string()
            } else {
                pg.session
                    .as_ref()
                    .and_then(|s| s.variants.iter().find(|v| v.id == key))
                    .map(|v| v.label.clone())
                    .unwrap_or_else(|| key.to_string())
            }
        };
        let label_a = label_for(pin_a);
        let label_b = label_for(pin_b);
        let img_a = pg.output_images.get(pin_a).cloned();
        let img_b = pg.output_images.get(pin_b).cloned();
        let wipe_img = pg.compare_wipe_image.clone();
        let delta_img = pg.compare_delta_image.clone();

        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(12.0))
            .rounded(px(12.0))
            .bg(Palette::surface())
            .border_1()
            .border_color(Palette::accent())
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Palette::text())
                            .child(format!("Compare A: {label_a}  vs  B: {label_b}")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .child(choice_pill(
                                "pg-cmp-sbs",
                                "Side-by-Side",
                                pg.compare_mode == PlaygroundCompareMode::SideBySide,
                                cx.listener(|this, _, _, cx| {
                                    this.playground_ui.compare_mode =
                                        PlaygroundCompareMode::SideBySide;
                                    cx.notify();
                                }),
                            ))
                            .child(choice_pill(
                                "pg-cmp-wipe",
                                "Wipe",
                                pg.compare_mode == PlaygroundCompareMode::Wipe,
                                cx.listener(|this, _, _, cx| {
                                    this.playground_ui.compare_mode = PlaygroundCompareMode::Wipe;
                                    this.playground_ui.recompute_derived_images();
                                    cx.notify();
                                }),
                            ))
                            .child(choice_pill(
                                "pg-cmp-delta",
                                "A vs B Delta",
                                pg.compare_mode == PlaygroundCompareMode::Delta,
                                cx.listener(|this, _, _, cx| {
                                    this.playground_ui.compare_mode = PlaygroundCompareMode::Delta;
                                    this.playground_ui.recompute_derived_images();
                                    cx.notify();
                                }),
                            ))
                            .child(choice_pill(
                                "pg-cmp-swap",
                                "Swap",
                                false,
                                cx.listener(|this, _, _, cx| {
                                    std::mem::swap(
                                        &mut this.playground_ui.pin_a,
                                        &mut this.playground_ui.pin_b,
                                    );
                                    this.playground_ui.recompute_derived_images();
                                    cx.notify();
                                }),
                            ))
                            .child(choice_pill(
                                "pg-cmp-close",
                                "Close",
                                false,
                                cx.listener(|this, _, _, cx| {
                                    this.playground_ui.pin_a = None;
                                    this.playground_ui.pin_b = None;
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            .when(pg.compare_mode == PlaygroundCompareMode::SideBySide, |d| {
                d.child(
                    div()
                        .flex()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_1()
                                .h(px(220.0))
                                .rounded(px(8.0))
                                .overflow_hidden()
                                .bg(Palette::canvas())
                                .border_1()
                                .border_color(Palette::border())
                                .flex()
                                .items_center()
                                .justify_center()
                                .when_some(img_a, |b, im| {
                                    b.child(
                                        img(ImageSource::Render(im))
                                            .size_full()
                                            .object_fit(ObjectFit::Contain),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .h(px(220.0))
                                .rounded(px(8.0))
                                .overflow_hidden()
                                .bg(Palette::canvas())
                                .border_1()
                                .border_color(Palette::border())
                                .flex()
                                .items_center()
                                .justify_center()
                                .when_some(img_b, |b, im| {
                                    b.child(
                                        img(ImageSource::Render(im))
                                            .size_full()
                                            .object_fit(ObjectFit::Contain),
                                    )
                                }),
                        ),
                )
            })
            .when(pg.compare_mode == PlaygroundCompareMode::Wipe, |d| {
                let ratio = pg.wipe_ratio.clamp(0.02, 0.98);
                let bounds_cell = pg.wipe_stage_bounds.clone();
                let dragging_cell = pg.wipe_dragging.clone();
                let entity_handle = cx.entity().clone();
                let (nat_w, nat_h) = wipe_img
                    .as_ref()
                    .map(|rimg| {
                        let sz = rimg.size(0);
                        (sz.width.0.max(1) as f32, sz.height.0.max(1) as f32)
                    })
                    .unwrap_or((0.0, 0.0));
                let stage_bounds = bounds_cell.get();
                let stage_w: f32 = stage_bounds.size.width.into();
                let stage_h: f32 = stage_bounds.size.height.into();
                let divider_left: Option<Pixels> = if stage_w > 0.0 {
                    let (offset_x, rendered_w) =
                        crate::ui::preview_modal::contained_image_x_span(
                            stage_w, stage_h, nat_w, nat_h, false,
                        );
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
                                        app.update_playground_wipe_from_x(mx, cx);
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
                let drag_down = dragging_cell.clone();
                let has_wipe = wipe_img.is_some();
                let mut divider = div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .w(px(2.0))
                    .bg(rgba(0xFFFFFFEE))
                    .shadow_md();
                divider = if let Some(lx) = divider_left {
                    divider.left(lx)
                } else {
                    divider.left(relative(ratio as f32))
                };
                divider = divider.child(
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
                );
                d.child(
                    div()
                        .relative()
                        .w_full()
                        .h(px(240.0))
                        .rounded(px(8.0))
                        .overflow_hidden()
                        .bg(Palette::canvas())
                        .border_1()
                        .border_color(Palette::border())
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_col_resize()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &MouseDownEvent, _window, cx| {
                                drag_down.set(true);
                                cx.stop_propagation();
                                this.update_playground_wipe_from_x(ev.position.x, cx);
                            }),
                        )
                        .when_some(wipe_img, |b, im| {
                            b.child(
                                img(ImageSource::Render(im))
                                    .size_full()
                                    .object_fit(ObjectFit::Contain),
                            )
                        })
                        .when(has_wipe, |b| b.child(divider))
                        .child(
                            div()
                                .absolute()
                                .top(px(8.0))
                                .left(px(8.0))
                                .px(px(7.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .bg(rgba(0x0F172ACC))
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(0xFFFFFF))
                                .child(format!("A: {label_a} ({:.0}%)", ratio * 100.0)),
                        )
                        .child(
                            div()
                                .absolute()
                                .top(px(8.0))
                                .right(px(8.0))
                                .px(px(7.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .bg(rgba(0x0F172ACC))
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(0xFFFFFF))
                                .child(format!("B: {label_b} ({:.0}%)", (1.0 - ratio) * 100.0)),
                        )
                        .child(
                            div()
                                .absolute()
                                .bottom(px(8.0))
                                .right(px(8.0))
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .bg(rgba(0x0F172AA8))
                                .text_size(px(10.0))
                                .text_color(rgba(0xE2E8F0EE))
                                .child("Drag on image to wipe"),
                        )
                        .child(div().absolute().inset_0().child(drag_tracker)),
                )
            })
            .when(pg.compare_mode == PlaygroundCompareMode::Delta, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(
                            div()
                                .w_full()
                                .h(px(240.0))
                                .rounded(px(8.0))
                                .overflow_hidden()
                                .bg(Palette::canvas())
                                .border_1()
                                .border_color(Palette::border())
                                .flex()
                                .items_center()
                                .justify_center()
                                .when_some(delta_img.clone(), |b, (im, _, _)| {
                                    b.child(
                                        img(ImageSource::Render(im))
                                            .size_full()
                                            .object_fit(ObjectFit::Contain),
                                    )
                                }),
                        )
                        .when_some(delta_img, |b, (_, mae, psnr)| {
                            b.child(
                                div()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child(format!(
                                        "A vs B Delta ({:.0}× gain) · MAE {:.2}% · PSNR {:.1} dB",
                                        pg.delta_gain, mae, psnr
                                    )),
                            )
                        }),
                )
            })
    }

    fn render_playground_gallery_grid(
        &self,
        sess: &PlaygroundSession,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let pg = &self.playground_ui;
        let orig_img = pg.output_images.get(ORIGINAL_KEY).cloned();
        let orig_is_a = pg.pin_a.as_deref() == Some(ORIGINAL_KEY);
        let orig_is_b = pg.pin_b.as_deref() == Some(ORIGINAL_KEY);

        // Build card list: Original first, then each variant
        let mut cards: Vec<AnyElement> = Vec::with_capacity(sess.variants.len() + 1);
        cards.push(
            div()
                .flex()
                .flex_col()
                .w(px(280.0))
                .rounded(px(10.0))
                .overflow_hidden()
                .bg(Palette::surface())
                .border_1()
                .border_color(if orig_is_a || orig_is_b {
                    Palette::accent()
                } else {
                    Palette::border()
                })
                .child(
                    div()
                        .w_full()
                        .h(px(158.0))
                        .bg(Palette::canvas())
                        .flex()
                        .items_center()
                        .justify_center()
                        .when_some(orig_img, |b, im| {
                            b.child(
                                img(ImageSource::Render(im))
                                    .size_full()
                                    .object_fit(ObjectFit::Contain),
                            )
                        })
                        .when(!pg.output_images.contains_key(ORIGINAL_KEY), |b| {
                            b.child(lucide_icon(IconName::Film, 22.0, Palette::muted()))
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(5.0))
                        .p(px(9.0))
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
                                        .child("Original (Reference)"),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(Palette::muted())
                                        .child(
                                            sess.original_sample_bytes
                                                .map(format_bytes)
                                                .unwrap_or_else(|| "—".to_string()),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .child(choice_pill(
                                    "pg-pin-a-orig",
                                    "Pin A",
                                    orig_is_a,
                                    cx.listener(|this, _, _, cx| {
                                        this.playground_ui.pin_a =
                                            Some(ORIGINAL_KEY.to_string());
                                        this.playground_ui.recompute_derived_images();
                                        cx.notify();
                                    }),
                                ))
                                .child(choice_pill(
                                    "pg-pin-b-orig",
                                    "Pin B",
                                    orig_is_b,
                                    cx.listener(|this, _, _, cx| {
                                        this.playground_ui.pin_b =
                                            Some(ORIGINAL_KEY.to_string());
                                        this.playground_ui.recompute_derived_images();
                                        cx.notify();
                                    }),
                                )),
                        ),
                )
                .into_any_element(),
        );

        for v in &sess.variants {
            let vid = v.id.clone();
            let is_a = pg.pin_a.as_deref() == Some(vid.as_str());
            let is_b = pg.pin_b.as_deref() == Some(vid.as_str());
            let show_delta = pg.gallery_mode != PlaygroundGalleryMode::Outputs;
            let frame_img = if show_delta {
                pg.delta_images.get(&vid).map(|(im, _, _)| im.clone())
            } else {
                pg.output_images.get(&vid).cloned()
            };
            let delta_metrics = pg.delta_images.get(&vid).map(|(_, mae, psnr)| (*mae, *psnr));
            let vid_a = vid.clone();
            let vid_b = vid.clone();
            let v_apply = v.clone();

            let status_txt = match v.status {
                PlaygroundVariantStatus::Queued => "Queued",
                PlaygroundVariantStatus::Encoding => "Encoding…",
                PlaygroundVariantStatus::Ready => "Ready",
                PlaygroundVariantStatus::Failed => "Failed",
                PlaygroundVariantStatus::Canceled => "Canceled",
            };

            let metrics_line = if v.status == PlaygroundVariantStatus::Ready {
                let sz = v
                    .measured_bytes
                    .map(format_bytes)
                    .unwrap_or_else(|| "—".into());
                let pct = v
                    .size_ratio_pct
                    .map(|p| format!("{p:.0}%"))
                    .unwrap_or_else(|| "—".into());
                let br = v
                    .bitrate_kbps
                    .map(|k| format!("{k:.0} kbps"))
                    .unwrap_or_else(|| "—".into());
                let enc = v
                    .elapsed_secs
                    .map(|s| format!("{s:.1}s"))
                    .unwrap_or_else(|| "—".into());
                format!("{sz} ({pct}) · {br} · {enc}")
            } else if let Some(ref err) = v.error {
                err.clone()
            } else {
                status_txt.to_string()
            };

            cards.push(
                div()
                    .flex()
                    .flex_col()
                    .w(px(280.0))
                    .rounded(px(10.0))
                    .overflow_hidden()
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(if is_a || is_b {
                        Palette::accent()
                    } else {
                        Palette::border()
                    })
                    .child(
                        div()
                            .w_full()
                            .h(px(158.0))
                            .bg(Palette::canvas())
                            .flex()
                            .items_center()
                            .justify_center()
                            .when_some(frame_img.clone(), |b, im| {
                                b.child(
                                    img(ImageSource::Render(im))
                                        .size_full()
                                        .object_fit(ObjectFit::Contain),
                                )
                            })
                            .when(frame_img.is_none(), |b| {
                                b.child(
                                    div()
                                        .text_xs()
                                        .text_color(Palette::muted())
                                        .child(status_txt),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .p(px(9.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .truncate()
                                    .child(v.label.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(Palette::muted())
                                    .truncate()
                                    .child(metrics_line),
                            )
                            .when_some(delta_metrics, |d, (mae, psnr)| {
                                d.child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(Palette::accent_text())
                                        .child(format!("MAE {mae:.2}% · PSNR {psnr:.1} dB")),
                                )
                            })
                            .when(v.status == PlaygroundVariantStatus::Ready, |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(4.0))
                                        .pt(px(2.0))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(4.0))
                                                .child(choice_pill(
                                                    SharedString::from(format!("pg-pina-{vid}")),
                                                    "Pin A",
                                                    is_a,
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.playground_ui.pin_a =
                                                            Some(vid_a.clone());
                                                        this.playground_ui
                                                            .recompute_derived_images();
                                                        cx.notify();
                                                    }),
                                                ))
                                                .child(choice_pill(
                                                    SharedString::from(format!("pg-pinb-{vid}")),
                                                    "Pin B",
                                                    is_b,
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.playground_ui.pin_b =
                                                            Some(vid_b.clone());
                                                        this.playground_ui
                                                            .recompute_derived_images();
                                                        cx.notify();
                                                    }),
                                                )),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(4.0))
                                                .child({
                                                    let v_save_recipe = v_apply.recipe.clone();
                                                    let v_save_label = v_apply.label.clone();
                                                    div()
                                                        .id(SharedString::from(format!("pg-save-pre-{vid}")))
                                                        .px(px(6.0))
                                                        .py(px(2.0))
                                                        .rounded(px(5.0))
                                                        .cursor_pointer()
                                                        .bg(Palette::surface_elevated())
                                                        .border_1()
                                                        .border_color(Palette::border())
                                                        .hover(|s| s.bg(Palette::hover_bg()))
                                                        .text_size(px(10.5))
                                                        .text_color(Palette::text())
                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                            this.playground_open_save_variant_preset(
                                                                &v_save_recipe,
                                                                &v_save_label,
                                                                window,
                                                                cx,
                                                            );
                                                        }))
                                                        .child("Save Preset")
                                                })
                                                .child(
                                                    div()
                                                        .id(SharedString::from(format!("pg-apply-{vid}")))
                                                        .px(px(7.0))
                                                        .py(px(2.0))
                                                        .rounded(px(5.0))
                                                        .cursor_pointer()
                                                        .bg(Palette::accent_soft())
                                                        .border_1()
                                                        .border_color(Palette::accent_border())
                                                        .text_size(px(10.5))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(Palette::accent_text())
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.playground_apply_recipe_to_queue(
                                                                &v_apply, cx,
                                                            );
                                                        }))
                                                        .child("Apply to Queue"),
                                                ),
                                        ),
                                )
                            }),
                    )
                    .into_any_element(),
            );
        }

        div().flex().flex_wrap().gap(px(10.0)).children(cards)
    }

    pub(in crate::ui) fn render_playground_picker_modal(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let pg = &self.playground_ui;
        let query = pg
            .picker_search_input
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        let rows: Vec<_> = self
            .active_rows()
            .map(|list| {
                list.iter()
                    .filter(|r| {
                        if r.source_path.is_empty() || r.source_path.starts_with("mock://") {
                            return false;
                        }
                        if query.is_empty() {
                            return true;
                        }
                        let name = r.filename_ref().to_lowercase();
                        let codec = r.video_codec.to_lowercase();
                        name.contains(&query) || codec.contains(&query)
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();

        let visible_paths: Vec<String> = rows.iter().map(|r| r.source_path.clone()).collect();
        let visible_count = visible_paths.len();
        let selected_count = pg.picker_selected.len();
        let existing_count = pg.source_paths.len();

        let cards: Vec<AnyElement> = rows
            .into_iter()
            .enumerate()
            .map(|(idx, row)| {
                let sp = row.source_path.clone();
                let selected = pg.picker_selected.contains(&sp);
                let already_in = pg.source_paths.contains(&sp);
                let poster = self.preview.poster_cache_paths.get(&sp).cloned();
                let title = row.filename_ref().to_string();
                let mut meta_parts = Vec::new();
                if !row.video_codec.is_empty() {
                    meta_parts.push(row.video_codec.clone());
                }
                if let (Some(w), Some(h)) = (row.video_width, row.video_height) {
                    meta_parts.push(format!("{w}×{h}"));
                }
                if row.duration_secs.is_some() {
                    meta_parts.push(format_duration(row.duration_secs));
                }
                if row.effective_bytes() > 0 {
                    meta_parts.push(format_bytes(row.effective_bytes()));
                }
                let meta_str = meta_parts.join(" · ");
                let sp_click = sp.clone();

                div()
                    .id(SharedString::from(format!("pg-picker-card-{idx}")))
                    .flex()
                    .flex_col()
                    .w(px(195.0))
                    .rounded(px(9.0))
                    .overflow_hidden()
                    .cursor_pointer()
                    .bg(Palette::canvas())
                    .border_1()
                    .border_color(if selected {
                        Palette::accent()
                    } else {
                        Palette::border()
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.playground_ui.picker_selected.contains(&sp_click) {
                            this.playground_ui.picker_selected.remove(&sp_click);
                        } else {
                            this.playground_ui.picker_selected.insert(sp_click.clone());
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .h(px(110.0))
                            .bg(rgb(0x0B0F19))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when_some(poster, |b, p| {
                                b.child(
                                    img(ImageSource::from(p))
                                        .size_full()
                                        .object_fit(ObjectFit::Cover),
                                )
                            })
                            .when(!self.preview.poster_cache_paths.contains_key(&sp), |b| {
                                b.child(lucide_icon(IconName::Film, 20.0, Palette::muted()))
                            })
                            .child(
                                div()
                                    .absolute()
                                    .top(px(6.0))
                                    .left(px(6.0))
                                    .w(px(20.0))
                                    .h(px(20.0))
                                    .rounded(px(5.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(if selected {
                                        Palette::accent()
                                    } else {
                                        rgba(0x0F172AA8)
                                    })
                                    .border_1()
                                    .border_color(if selected {
                                        Palette::accent()
                                    } else {
                                        rgba(0xFFFFFFCC)
                                    })
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(0xFFFFFF))
                                    .child(if selected { "✓" } else { "" }),
                            )
                            .when(already_in, |b| {
                                b.child(
                                    div()
                                        .absolute()
                                        .top(px(6.0))
                                        .right(px(6.0))
                                        .px(px(5.0))
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .bg(Palette::ok())
                                        .text_size(px(9.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(0xFFFFFF))
                                        .child("In Playground"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .p(px(7.0))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .truncate()
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(Palette::muted())
                                    .truncate()
                                    .child(meta_str),
                            ),
                    )
                    .into_any_element()
            })
            .collect();

        div()
            .id("pg-picker-backdrop")
            .absolute()
            .inset_0()
            .bg(rgba(0x00000099))
            .flex()
            .items_center()
            .justify_center()
            .p(px(24.0))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.playground_ui.picker_open = false;
                cx.notify();
            }))
            .child(
                div()
                    .id("pg-picker-modal")
                    .w(px(840.0))
                    .max_w(relative(0.92))
                    .max_h(relative(0.84))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .p(px(16.0))
                    .rounded(px(12.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border_strong())
                    .shadow_lg()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    // Header
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::text())
                                            .child("Pick Videos for Playground"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child("Select one or more clips from the active tab to compare in Playground."),
                                    ),
                            )
                            .child(
                                div()
                                    .id("pg-picker-close")
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .text_sm()
                                    .text_color(Palette::muted())
                                    .hover(|s| s.bg(Palette::hover_bg()).text_color(Palette::text()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.playground_ui.picker_open = false;
                                        cx.notify();
                                    }))
                                    .child("×"),
                            ),
                    )
                    // Search & select controls
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(div().flex_1().child(Input::new(&pg.picker_search_input)))
                            .child(choice_pill(
                                "pg-picker-sel-all",
                                format!("Select All ({visible_count})"),
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    for p in &visible_paths {
                                        this.playground_ui.picker_selected.insert(p.clone());
                                    }
                                    cx.notify();
                                }),
                            ))
                            .child(choice_pill(
                                "pg-picker-clear",
                                "Clear",
                                false,
                                cx.listener(|this, _, _, cx| {
                                    this.playground_ui.picker_selected.clear();
                                    cx.notify();
                                }),
                            )),
                    )
                    // Scrollable grid
                    .child(
                        div()
                            .flex_1()
                            .min_h(px(180.0))
                            .overflow_hidden()
                            .child(
                                div()
                                    .id("pg-picker-grid-scroll")
                                    .size_full()
                                    .flex()
                                    .flex_wrap()
                                    .content_start()
                                    .gap(px(10.0))
                                    .children(cards)
                                    .when(visible_count == 0, |d| {
                                        d.child(
                                            div()
                                                .w_full()
                                                .py(px(28.0))
                                                .text_center()
                                                .text_xs()
                                                .text_color(Palette::muted())
                                                .child("No matching videos in the active tab."),
                                        )
                                    })
                                    .overflow_y_scrollbar(),
                            ),
                    )
                    // Footer
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .pt(px(8.0))
                            .border_t_1()
                            .border_color(Palette::border())
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child(format!(
                                        "{selected_count} selected · {existing_count} already in Playground"
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .id("pg-picker-cancel")
                                            .px(px(10.0))
                                            .py(px(5.0))
                                            .rounded(px(7.0))
                                            .cursor_pointer()
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .hover(|s| s.bg(Palette::hover_bg()))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.playground_ui.picker_open = false;
                                                cx.notify();
                                            }))
                                            .child("Cancel"),
                                    )
                                    .child(
                                        div()
                                            .id("pg-picker-confirm")
                                            .px(px(12.0))
                                            .py(px(5.0))
                                            .rounded(px(7.0))
                                            .when(selected_count > 0, |b| b.cursor_pointer())
                                            .when(selected_count == 0, |b| b.opacity(0.45))
                                            .bg(Palette::accent())
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::accent_fg())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if this.playground_ui.picker_selected.is_empty() {
                                                    return;
                                                }
                                                let chosen: Vec<String> = this
                                                    .playground_ui
                                                    .picker_selected
                                                    .drain()
                                                    .collect();
                                                let n = chosen.len();
                                                this.playground_ui.picker_open = false;
                                                this.playground_add_sources(chosen, true, cx);
                                                this.set_status(format!(
                                                    "Added {n} video{} to Playground.",
                                                    if n == 1 { "" } else { "s" }
                                                ));
                                                cx.notify();
                                            }))
                                            .child(format!("Add to Playground ({selected_count})")),
                                    ),
                            ),
                    ),
            )
    }

    fn playground_recipe_brief(r: &EncodeRecipe) -> String {
        let codec = match r.codec {
            VideoCodec::Hevc => "HEVC",
            VideoCodec::Av1 => "AV1",
        };
        let bits = if r.ten_bit { "10b" } else { "8b" };
        let mut parts = vec![
            codec.to_string(),
            format!("CRF {}", r.crf),
            r.effort.clone(),
            bits.to_string(),
        ];
        if let Some(h) = r.max_height {
            if h > 0 {
                parts.push(format!("{h}p"));
            }
        }
        match r.denoise_filter {
            DenoiseFilter::Off => {}
            DenoiseFilter::Temporal => parts.push("dn:temporal".to_string()),
            DenoiseFilter::ChromaSpeckles => parts.push("dn:chroma".to_string()),
            DenoiseFilter::General => parts.push("dn:general".to_string()),
        }
        parts.join(" · ")
    }

    fn playground_populate_designer(
        &mut self,
        name: String,
        recipe: &EncodeRecipe,
        playground_only: bool,
        edit_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.playground_ui.preset_edit_id = edit_id;
        self.playground_ui.preset_codec = recipe.codec;
        self.playground_ui.preset_container = recipe.container;
        self.playground_ui.preset_crf = recipe.crf;
        self.playground_ui.preset_effort = recipe.effort.clone();
        self.playground_ui.preset_ten_bit = recipe.ten_bit;
        self.playground_ui.preset_max_height = recipe.max_height;
        self.playground_ui.preset_denoise_filter = recipe.denoise_filter;
        self.playground_ui.preset_film_grain = recipe.film_grain.unwrap_or(0);
        self.playground_ui.preset_hevc_denoise = recipe.hevc_denoise.unwrap_or(0);
        self.playground_ui.preset_playground_only = playground_only;
        self.playground_ui.preset_error = None;
        let flags = recipe.custom_flags.clone().unwrap_or_default();
        self.playground_ui
            .preset_name_input
            .update(cx, |s, cx| s.set_value(name, window, cx));
        self.playground_ui
            .preset_flags_input
            .update(cx, |s, cx| s.set_value(flags, window, cx));
        self.playground_ui.preset_modal_open = true;
        cx.notify();
    }

    pub(in crate::ui) fn playground_open_new_preset(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let recipe = EncodeRecipe::archive_balanced_default();
        self.playground_populate_designer(String::new(), &recipe, false, None, window, cx);
    }

    pub(in crate::ui) fn playground_open_edit_preset(
        &mut self,
        preset: &NamedPreset,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.playground_populate_designer(
            preset.name.clone(),
            &preset.recipe,
            preset.playground_only,
            Some(preset.id.clone()),
            window,
            cx,
        );
    }

    pub(in crate::ui) fn playground_open_save_variant_preset(
        &mut self,
        recipe: &EncodeRecipe,
        suggested_name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = self.playground_unique_preset_name(suggested_name, false);
        self.playground_populate_designer(name, recipe, false, None, window, cx);
    }

    fn playground_unique_preset_name(&self, base: &str, append_copy: bool) -> String {
        let clean = base.trim();
        let clean = if clean.is_empty() { "Preset" } else { clean };
        let existing: HashSet<String> = self
            .meta
            .as_ref()
            .map(|m| m.named_presets.iter().map(|p| p.name.to_lowercase()).collect())
            .unwrap_or_default();
        let first = if append_copy {
            format!("{clean} Copy")
        } else {
            clean.to_string()
        };
        if !existing.contains(&first.to_lowercase()) {
            return first;
        }
        for i in 2..100 {
            let cand = if append_copy {
                format!("{clean} Copy {i}")
            } else {
                format!("{clean} ({i})")
            };
            if !existing.contains(&cand.to_lowercase()) {
                return cand;
            }
        }
        format!("{clean} Copy")
    }

    pub(in crate::ui) fn playground_save_preset_modal(&mut self, cx: &mut Context<Self>) {
        let name = self
            .playground_ui
            .preset_name_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if name.is_empty() {
            self.playground_ui.preset_error = Some("Preset name cannot be empty.".to_string());
            cx.notify();
            return;
        }
        let flags_raw = self
            .playground_ui
            .preset_flags_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let mut recipe = EncodeRecipe::archive_balanced_default();
        recipe.codec = self.playground_ui.preset_codec;
        recipe.container = self.playground_ui.preset_container;
        recipe.crf = self.playground_ui.preset_crf.min(63);
        recipe.effort = self.playground_ui.preset_effort.clone();
        recipe.ten_bit = self.playground_ui.preset_ten_bit;
        recipe.max_height = self.playground_ui.preset_max_height;
        recipe.denoise_filter = self.playground_ui.preset_denoise_filter;
        recipe.film_grain = if recipe.codec == VideoCodec::Av1 && self.playground_ui.preset_film_grain > 0 {
            Some(self.playground_ui.preset_film_grain)
        } else {
            None
        };
        recipe.hevc_denoise = if recipe.codec == VideoCodec::Hevc && self.playground_ui.preset_hevc_denoise > 0 {
            Some(self.playground_ui.preset_hevc_denoise)
        } else {
            None
        };
        recipe.custom_flags = if flags_raw.is_empty() { None } else { Some(flags_raw) };
        recipe.is_custom = true;
        recipe.preset_name = Some(name.clone());
        normalize_recipe_for_codec(&mut recipe);

        let edit_id = self.playground_ui.preset_edit_id.clone();
        let pg_only = self.playground_ui.preset_playground_only;
        match self.backend.save_named_preset_with_options(
            edit_id.as_deref(),
            &name,
            &recipe,
            pg_only,
        ) {
            Ok(saved) => {
                self.playground_ui.preset_modal_open = false;
                self.playground_ui.preset_error = None;
                self.playground_ui
                    .selected_preset_ids
                    .insert(format!("named-{}", saved.id));
                self.set_status(if edit_id.is_some() {
                    format!("Updated preset \"{}\".", saved.name)
                } else {
                    format!("Created preset \"{}\".", saved.name)
                });
                self.reload_meta_only(cx);
            }
            Err(err) => {
                self.playground_ui.preset_error = Some(err);
            }
        }
        cx.notify();
    }

    pub(in crate::ui) fn playground_duplicate_preset(
        &mut self,
        base_name: &str,
        recipe: &EncodeRecipe,
        playground_only: bool,
        cx: &mut Context<Self>,
    ) {
        let copy_name = self.playground_unique_preset_name(base_name, true);
        let mut r = recipe.clone();
        r.is_custom = true;
        r.preset_name = Some(copy_name.clone());
        match self
            .backend
            .save_named_preset_with_options(None, &copy_name, &r, playground_only)
        {
            Ok(saved) => {
                self.playground_ui
                    .selected_preset_ids
                    .insert(format!("named-{}", saved.id));
                self.set_status(format!("Duplicated preset as \"{}\".", saved.name));
                self.reload_meta_only(cx);
            }
            Err(err) => self.set_error(err),
        }
        cx.notify();
    }

    pub(in crate::ui) fn playground_toggle_preset_playground_only(
        &mut self,
        preset: &NamedPreset,
        cx: &mut Context<Self>,
    ) {
        let next = !preset.playground_only;
        match self
            .backend
            .set_named_preset_playground_only(&preset.id, next)
        {
            Ok(_) => {
                self.set_status(if next {
                    format!("\"{}\" is now Playground-only (hidden from Transcode).", preset.name)
                } else {
                    format!("\"{}\" is now visible in Transcode and Playground.", preset.name)
                });
                self.reload_meta_only(cx);
            }
            Err(err) => self.set_error(err),
        }
        cx.notify();
    }

    pub(in crate::ui) fn playground_delete_preset(
        &mut self,
        preset: &NamedPreset,
        cx: &mut Context<Self>,
    ) {
        match self.backend.delete_named_preset(&preset.id) {
            Ok(()) => {
                self.playground_ui
                    .selected_preset_ids
                    .remove(&format!("named-{}", preset.id));
                self.set_status(format!("Deleted preset \"{}\".", preset.name));
                self.reload_meta_only(cx);
            }
            Err(err) => self.set_error(err),
        }
        cx.notify();
    }

    fn render_playground_presets_panel(
        &self,
        named_presets: &[NamedPreset],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let pg = &self.playground_ui;
        let sel_count = pg.selected_preset_ids.len();
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .pt(px(6.0))
            .border_t_1()
            .border_color(Palette::border())
            // Header with + New Preset CTA
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Palette::muted())
                            .child(format!("Presets to Compare ({sel_count} selected)")),
                    )
                    .child(
                        div()
                            .id("pg-new-preset-btn")
                            .px(px(9.0))
                            .py(px(3.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .bg(Palette::surface_elevated())
                            .border_1()
                            .border_color(Palette::border_strong())
                            .hover(|s| s.bg(Palette::hover_bg()))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(Palette::text())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.playground_open_new_preset(window, cx);
                            }))
                            .child("+ New Preset"),
                    ),
            )
            // Saved Presets (editable, duplicatable, hideable, deletable)
            .when(!named_presets.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_size(px(10.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::muted())
                                .child("SAVED PRESETS"),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(6.0))
                                .children(named_presets.iter().enumerate().map(|(i, np)| {
                                    let key = format!("named-{}", np.id);
                                    let active = pg.selected_preset_ids.contains(&key);
                                    let spec = Self::playground_recipe_brief(&np.recipe);
                                    let key_toggle = key.clone();
                                    let np_edit = np.clone();
                                    let np_dup = np.clone();
                                    let np_vis = np.clone();
                                    let np_del = np.clone();
                                    div()
                                        .flex()
                                        .items_center()
                                        .rounded(px(7.0))
                                        .overflow_hidden()
                                        .bg(if active {
                                            Palette::accent_soft()
                                        } else {
                                            Palette::canvas()
                                        })
                                        .border_1()
                                        .border_color(if active {
                                            Palette::accent()
                                        } else {
                                            Palette::border()
                                        })
                                        .child(
                                            div()
                                                .id(SharedString::from(format!("pg-np-sel-{i}")))
                                                .flex()
                                                .items_center()
                                                .gap(px(5.0))
                                                .px(px(8.0))
                                                .py(px(3.0))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if this
                                                        .playground_ui
                                                        .selected_preset_ids
                                                        .contains(&key_toggle)
                                                    {
                                                        this.playground_ui
                                                            .selected_preset_ids
                                                            .remove(&key_toggle);
                                                    } else {
                                                        this.playground_ui
                                                            .selected_preset_ids
                                                            .insert(key_toggle.clone());
                                                    }
                                                    cx.notify();
                                                }))
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(if active {
                                                            FontWeight::SEMIBOLD
                                                        } else {
                                                            FontWeight::NORMAL
                                                        })
                                                        .text_color(Palette::text())
                                                        .child(np.name.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(10.0))
                                                        .text_color(Palette::muted())
                                                        .child(spec),
                                                )
                                                .when(np.playground_only, |b| {
                                                    b.child(
                                                        div()
                                                            .px(px(4.0))
                                                            .py(px(1.0))
                                                            .rounded(px(4.0))
                                                            .bg(Palette::warn_soft())
                                                            .text_size(px(9.5))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(Palette::warn())
                                                            .child("PG Only"),
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .id(SharedString::from(format!("pg-np-edit-{i}")))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .w(px(24.0))
                                                .py(px(4.0))
                                                .border_l_1()
                                                .border_color(Palette::border())
                                                .cursor_pointer()
                                                .hover(|s| s.bg(Palette::hover_bg()))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.playground_open_edit_preset(&np_edit, window, cx);
                                                }))
                                                .child(lucide_icon(IconName::Pencil, 11.5, Palette::muted())),
                                        )
                                        .child(
                                            div()
                                                .id(SharedString::from(format!("pg-np-dup-{i}")))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .w(px(24.0))
                                                .py(px(4.0))
                                                .border_l_1()
                                                .border_color(Palette::border())
                                                .cursor_pointer()
                                                .hover(|s| s.bg(Palette::hover_bg()))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.playground_duplicate_preset(
                                                        &np_dup.name,
                                                        &np_dup.recipe,
                                                        np_dup.playground_only,
                                                        cx,
                                                    );
                                                }))
                                                .child(lucide_icon(IconName::Copy, 11.5, Palette::muted())),
                                        )
                                        .child(
                                            div()
                                                .id(SharedString::from(format!("pg-np-vis-{i}")))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .w(px(24.0))
                                                .py(px(4.0))
                                                .border_l_1()
                                                .border_color(Palette::border())
                                                .cursor_pointer()
                                                .hover(|s| s.bg(Palette::hover_bg()))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.playground_toggle_preset_playground_only(
                                                        &np_vis, cx,
                                                    );
                                                }))
                                                .child(lucide_icon(
                                                    if np.playground_only {
                                                        IconName::EyeOff
                                                    } else {
                                                        IconName::Eye
                                                    },
                                                    11.5,
                                                    if np.playground_only {
                                                        Palette::warn()
                                                    } else {
                                                        Palette::muted()
                                                    },
                                                )),
                                        )
                                        .child(
                                            div()
                                                .id(SharedString::from(format!("pg-np-del-{i}")))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .w(px(24.0))
                                                .py(px(4.0))
                                                .border_l_1()
                                                .border_color(Palette::border())
                                                .cursor_pointer()
                                                .hover(|s| s.bg(Palette::hover_bg()))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.playground_delete_preset(&np_del, cx);
                                                }))
                                                .child(lucide_icon(IconName::X, 11.5, Palette::muted())),
                                        )
                                })),)
                )
            })
            // Built-in Presets (selectable + 1-click Duplicate)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(10.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Palette::muted())
                            .child("BUILT-IN PRESETS"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(6.0))
                            .children(BUILTIN_PRESETS.iter().map(|p| {
                                let on = pg.selected_preset_ids.contains(p.id);
                                let pid = p.id.to_string();
                                let label = p.label.to_string();
                                let mut r = EncodeRecipe::archive_balanced_default();
                                r.codec = p.codec;
                                r.crf = p.crf;
                                r.effort = p.effort.to_string();
                                r.ten_bit = p.ten_bit;
                                normalize_recipe_for_codec(&mut r);
                                div()
                                    .flex()
                                    .items_center()
                                    .rounded(px(7.0))
                                    .overflow_hidden()
                                    .bg(if on { Palette::accent_soft() } else { Palette::canvas() })
                                    .border_1()
                                    .border_color(if on { Palette::accent() } else { Palette::border() })
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("pg-pre-{}", p.id)))
                                            .px(px(8.0))
                                            .py(px(3.0))
                                            .cursor_pointer()
                                            .text_xs()
                                            .font_weight(if on {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .text_color(Palette::text())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if this.playground_ui.selected_preset_ids.contains(&pid) {
                                                    this.playground_ui.selected_preset_ids.remove(&pid);
                                                } else {
                                                    this.playground_ui.selected_preset_ids.insert(pid.clone());
                                                }
                                                cx.notify();
                                            }))
                                            .child(p.label),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("pg-pre-dup-{}", p.id)))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .w(px(24.0))
                                            .py(px(4.0))
                                            .border_l_1()
                                            .border_color(Palette::border())
                                            .cursor_pointer()
                                            .hover(|s| s.bg(Palette::hover_bg()))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.playground_duplicate_preset(&label, &r, false, cx);
                                            }))
                                            .child(lucide_icon(IconName::Copy, 11.5, Palette::muted())),
                                    )
                            })),
                    ),
            )
    }

    pub(in crate::ui) fn render_playground_preset_modal(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let pg = &self.playground_ui;
        let is_edit = pg.preset_edit_id.is_some();
        let name_nonempty = !pg.preset_name_input.read(cx).value().trim().is_empty();
        let effort_choices: &[&str] = match pg.preset_codec {
            VideoCodec::Hevc => &["fast", "medium", "slow", "slower"],
            VideoCodec::Av1 => &["8", "6", "5", "4"],
        };

        div()
            .id("pg-preset-backdrop")
            .absolute()
            .inset_0()
            .bg(rgba(0x00000099))
            .flex()
            .items_center()
            .justify_center()
            .p(px(24.0))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.playground_ui.preset_modal_open = false;
                cx.notify();
            }))
            .child(
                div()
                    .id("pg-preset-modal")
                    .w(px(580.0))
                    .max_w(relative(0.92))
                    .max_h(relative(0.88))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .p(px(16.0))
                    .rounded(px(12.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border_strong())
                    .shadow_lg()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    // Header
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::text())
                                            .child(if is_edit { "Edit Preset" } else { "New Preset" }),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child("Design a preset directly in Playground, or mark it Playground-only to hide from Transcode."),
                                    ),
                            )
                            .child(
                                div()
                                    .id("pg-preset-close")
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .text_sm()
                                    .text_color(Palette::muted())
                                    .hover(|s| s.bg(Palette::hover_bg()).text_color(Palette::text()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.playground_ui.preset_modal_open = false;
                                        cx.notify();
                                    }))
                                    .child("×"),
                            ),
                    )
                    .when_some(pg.preset_error.clone(), |d, err| {
                        d.child(
                            div()
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(7.0))
                                .bg(Palette::danger_soft())
                                .border_1()
                                .border_color(Palette::danger())
                                .text_xs()
                                .text_color(Palette::danger())
                                .child(err),
                        )
                    })
                    // Scrollable Designer Body
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(10.0))
                            // Name
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::muted())
                                            .child("Preset Name"),
                                    )
                                    .child(Input::new(&pg.preset_name_input)),
                            )
                            // Codec + Container + Bit Depth
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(12.0))
                                    .text_xs()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.0))
                                            .child(div().text_color(Palette::muted()).child("Codec:"))
                                            .children([(VideoCodec::Hevc, "HEVC"), (VideoCodec::Av1, "AV1")].into_iter().map(|(c, lbl)| {
                                                choice_pill(
                                                    SharedString::from(format!("pg-des-codec-{lbl}")),
                                                    lbl,
                                                    pg.preset_codec == c,
                                                    cx.listener(move |this, _, _, cx| {
                                                        if this.playground_ui.preset_codec != c {
                                                            this.playground_ui.preset_codec = c;
                                                            match c {
                                                                VideoCodec::Hevc => {
                                                                    this.playground_ui.preset_effort = "slow".to_string();
                                                                    if this.playground_ui.preset_crf >= 25 {
                                                                        this.playground_ui.preset_crf = 20;
                                                                    }
                                                                }
                                                                VideoCodec::Av1 => {
                                                                    this.playground_ui.preset_effort = "5".to_string();
                                                                    if this.playground_ui.preset_crf <= 22 {
                                                                        this.playground_ui.preset_crf = 27;
                                                                    }
                                                                }
                                                            }
                                                            cx.notify();
                                                        }
                                                    }),
                                                )
                                            })),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.0))
                                            .child(div().text_color(Palette::muted()).child("Container:"))
                                            .children([(ContainerFormat::Mp4, "MP4"), (ContainerFormat::Mkv, "MKV")].into_iter().map(|(cf, lbl)| {
                                                choice_pill(
                                                    SharedString::from(format!("pg-des-cont-{lbl}")),
                                                    lbl,
                                                    pg.preset_container == cf,
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.playground_ui.preset_container = cf;
                                                        cx.notify();
                                                    }),
                                                )
                                            })),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.0))
                                            .child(div().text_color(Palette::muted()).child("Bits:"))
                                            .children([(true, "10-bit"), (false, "8-bit")].into_iter().map(|(tb, lbl)| {
                                                choice_pill(
                                                    SharedString::from(format!("pg-des-bits-{lbl}")),
                                                    lbl,
                                                    pg.preset_ten_bit == tb,
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.playground_ui.preset_ten_bit = tb;
                                                        cx.notify();
                                                    }),
                                                )
                                            })),
                                    ),
                            )
                            // CRF
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(5.0))
                                    .text_xs()
                                    .child(div().text_color(Palette::muted()).child("CRF:"))
                                    .child(choice_pill(
                                        "pg-des-crf-minus",
                                        "−",
                                        false,
                                        cx.listener(|this, _, _, cx| {
                                            this.playground_ui.preset_crf =
                                                this.playground_ui.preset_crf.saturating_sub(1);
                                            cx.notify();
                                        }),
                                    ))
                                    .child(
                                        div()
                                            .px(px(4.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::text())
                                            .child(format!("{}", pg.preset_crf)),
                                    )
                                    .child(choice_pill(
                                        "pg-des-crf-plus",
                                        "+",
                                        false,
                                        cx.listener(|this, _, _, cx| {
                                            this.playground_ui.preset_crf =
                                                (this.playground_ui.preset_crf + 1).min(63);
                                            cx.notify();
                                        }),
                                    ))
                                    .children([18u32, 20, 22, 24, 27, 30, 33].into_iter().map(|c| {
                                        choice_pill(
                                            SharedString::from(format!("pg-des-crf-{c}")),
                                            format!("{c}"),
                                            pg.preset_crf == c,
                                            cx.listener(move |this, _, _, cx| {
                                                this.playground_ui.preset_crf = c;
                                                cx.notify();
                                            }),
                                        )
                                    })),
                            )
                            // Effort
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(5.0))
                                    .text_xs()
                                    .child(div().text_color(Palette::muted()).child("Effort:"))
                                    .children(effort_choices.iter().map(|&ef| {
                                        let ef_s = ef.to_string();
                                        choice_pill(
                                            SharedString::from(format!("pg-des-ef-{ef}")),
                                            ef,
                                            pg.preset_effort.eq_ignore_ascii_case(ef),
                                            cx.listener(move |this, _, _, cx| {
                                                this.playground_ui.preset_effort = ef_s.clone();
                                                cx.notify();
                                            }),
                                        )
                                    })),
                            )
                            // Max Height
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(5.0))
                                    .text_xs()
                                    .child(div().text_color(Palette::muted()).child("Max Height:"))
                                    .children([
                                        (None, "Orig"),
                                        (Some(2160), "2160p"),
                                        (Some(1440), "1440p"),
                                        (Some(1080), "1080p"),
                                        (Some(720), "720p"),
                                        (Some(480), "480p"),
                                    ].into_iter().map(|(mh, lbl)| {
                                        choice_pill(
                                            SharedString::from(format!("pg-des-mh-{lbl}")),
                                            lbl,
                                            pg.preset_max_height == mh,
                                            cx.listener(move |this, _, _, cx| {
                                                this.playground_ui.preset_max_height = mh;
                                                cx.notify();
                                            }),
                                        )
                                    })),
                            )
                            // Pre-Encode Denoise Filter
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(5.0))
                                    .text_xs()
                                    .child(div().text_color(Palette::muted()).child("Denoise:"))
                                    .children([
                                        (DenoiseFilter::Off, "Off"),
                                        (DenoiseFilter::Temporal, "Temporal"),
                                        (DenoiseFilter::ChromaSpeckles, "Chroma"),
                                        (DenoiseFilter::General, "General"),
                                    ].into_iter().map(|(df, lbl)| {
                                        choice_pill(
                                            SharedString::from(format!("pg-des-df-{lbl}")),
                                            lbl,
                                            pg.preset_denoise_filter == df,
                                            cx.listener(move |this, _, _, cx| {
                                                this.playground_ui.preset_denoise_filter = df;
                                                cx.notify();
                                            }),
                                        )
                                    })),
                            )
                            // Codec-specific Film Grain / HEVC Denoise
                            .when(pg.preset_codec == VideoCodec::Av1, |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(5.0))
                                        .text_xs()
                                        .child(div().text_color(Palette::muted()).child("AV1 Film Grain:"))
                                        .children([0u8, 4, 8, 12, 16, 24].into_iter().map(|g| {
                                            choice_pill(
                                                SharedString::from(format!("pg-des-fg-{g}")),
                                                if g == 0 { "Off".to_string() } else { format!("{g}") },
                                                pg.preset_film_grain == g,
                                                cx.listener(move |this, _, _, cx| {
                                                    this.playground_ui.preset_film_grain = g;
                                                    cx.notify();
                                                }),
                                            )
                                        })),
                                )
                            })
                            .when(pg.preset_codec == VideoCodec::Hevc, |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(5.0))
                                        .text_xs()
                                        .child(div().text_color(Palette::muted()).child("HEVC NR:"))
                                        .children([0u16, 100, 150, 250, 400, 700].into_iter().map(|nr| {
                                            choice_pill(
                                                SharedString::from(format!("pg-des-nr-{nr}")),
                                                if nr == 0 { "Off".to_string() } else { format!("{nr}") },
                                                pg.preset_hevc_denoise == nr,
                                                cx.listener(move |this, _, _, cx| {
                                                    this.playground_ui.preset_hevc_denoise = nr;
                                                    cx.notify();
                                                }),
                                            )
                                        })),
                                )
                            })
                            // Custom Flags
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::muted())
                                            .child("Custom FFmpeg / Encoder Flags (Optional)"),
                                    )
                                    .child(Input::new(&pg.preset_flags_input)),
                            )
                            // Playground-only visibility toggle
                            .child(
                                div()
                                    .id("pg-des-pgonly-toggle")
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .p(px(9.0))
                                    .rounded(px(8.0))
                                    .cursor_pointer()
                                    .bg(Palette::canvas())
                                    .border_1()
                                    .border_color(if pg.preset_playground_only {
                                        Palette::warn()
                                    } else {
                                        Palette::border()
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.playground_ui.preset_playground_only =
                                            !this.playground_ui.preset_playground_only;
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .w(px(16.0))
                                            .h(px(16.0))
                                            .rounded(px(4.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .bg(if pg.preset_playground_only {
                                                Palette::warn()
                                            } else {
                                                Palette::surface()
                                            })
                                            .border_1()
                                            .border_color(if pg.preset_playground_only {
                                                Palette::warn()
                                            } else {
                                                Palette::border_strong()
                                            })
                                            .text_size(px(10.5))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(0xFFFFFF))
                                            .child(if pg.preset_playground_only { "✓" } else { "" }),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(Palette::text())
                                                    .child("Playground-only (hide from Transcode & Queue)"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(10.5))
                                                    .text_color(Palette::muted())
                                                    .child("Keeps this preset visible in Playground without cluttering your Transcode preset list."),
                                            ),
                                    ),
                            ),
                    )
                    // Footer
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .pt(px(8.0))
                            .border_t_1()
                            .border_color(Palette::border())
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(Palette::muted())
                                    .child(if is_edit {
                                        "Edits update this saved preset in place."
                                    } else {
                                        "New presets are auto-selected for comparison."
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .id("pg-preset-cancel")
                                            .px(px(10.0))
                                            .py(px(5.0))
                                            .rounded(px(7.0))
                                            .cursor_pointer()
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .hover(|s| s.bg(Palette::hover_bg()))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.playground_ui.preset_modal_open = false;
                                                cx.notify();
                                            }))
                                            .child("Cancel"),
                                    )
                                    .child(
                                        div()
                                            .id("pg-preset-save")
                                            .px(px(12.0))
                                            .py(px(5.0))
                                            .rounded(px(7.0))
                                            .when(name_nonempty, |b| b.cursor_pointer())
                                            .when(!name_nonempty, |b| b.opacity(0.45))
                                            .bg(Palette::accent())
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::accent_fg())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if name_nonempty {
                                                    this.playground_save_preset_modal(cx);
                                                }
                                            }))
                                            .child(if is_edit { "Save Changes" } else { "Create Preset" }),
                                    ),
                            ),
                    ),
            )
    }
}
