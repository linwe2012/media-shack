use super::helpers::*;
use super::MediaShackApp;
use crate::models::{
    ContainerFormat, DenoiseFilter, EncodeRecipe, NamedPreset, TabType, VideoCodec,
};
use crate::mpv_player::{
    composite_wipe_bgra, compute_frame_delta_bgra, render_image_from_bgra, DeltaVizMode,
};
use crate::ui::components::*;
use crate::ui::slider::MediaSlider;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::{ScrollableElement, Scrollbar, ScrollbarAxis};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use media_shack_core::mpv_decoder::MpvFrameDecoder;
use media_shack_core::playground::{
    compute_frame_cache_budget_bytes, normalize_recipe_for_codec, system_memory_info,
    validate_playground_size, PlaygroundAxis, PlaygroundAxisKind, PlaygroundCodecMatrix,
    PlaygroundFixedSetting, PlaygroundMemoryInfo, PlaygroundPresetItem, PlaygroundRunMode,
    PlaygroundRunRequest, PlaygroundSavedConfig, PlaygroundSavedSettingDraft, PlaygroundSession,
    PlaygroundSourceInfo, PlaygroundVariant, PlaygroundVariantStatus,
    DEFAULT_FRAME_CACHE_RAM_PCT, MAX_FRAME_CACHE_RAM_PCT, RECENT_PLAYGROUND_SESSIONS,
};
use rayon::prelude::*;
use std::cell::Cell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const ORIGINAL_KEY: &str = "__original__";
const PLAYGROUND_FRAME_FPS: f64 = 8.0;
const PLAYGROUND_FRAME_STEP_SECS: f64 = 1.0 / PLAYGROUND_FRAME_FPS;
const PLAYGROUND_DECODE_WORKERS: usize = 6;
const PLAYGROUND_TILE_MAX_WIDTH: u32 = 480;
const FRAME_CACHE_RAM_PRESETS: &[(u8, &str)] = &[
    (0, "Off"),
    (25, "25%"),
    (50, "50%"),
    (75, "75%"),
];

fn playground_time_slot(secs: f64) -> usize {
    (secs.max(0.0) * PLAYGROUND_FRAME_FPS).round() as usize
}

fn playground_slot_secs(slot: usize, duration: f64) -> f64 {
    let max_t = (duration - 0.02).max(0.0);
    (slot as f64 * PLAYGROUND_FRAME_STEP_SECS).min(max_t)
}

fn playground_slot_count(duration: f64) -> usize {
    ((duration.max(0.1) * PLAYGROUND_FRAME_FPS).ceil() as usize).max(1)
}

#[derive(Clone)]
struct CachedFrame {
    bgra: Arc<image::RgbaImage>,
    render: Arc<RenderImage>,
    bytes: u64,
}

#[derive(Clone, Copy, Debug, Default)]
struct FrameCacheSnapshot {
    used_bytes: u64,
    budget_bytes: u64,
    frame_count: usize,
    tile_count: usize,
    total_slots_per_tile: usize,
    budget_capped: bool,
}

pub(in crate::ui) struct PlaygroundFrameCache {
    session_id: String,
    duration_secs: f64,
    budget_bytes: u64,
    used_bytes: u64,
    budget_capped: bool,
    tiles: HashMap<String, HashMap<usize, CachedFrame>>,
    tile_order: Vec<String>,
}

impl PlaygroundFrameCache {
    fn new() -> Self {
        Self {
            session_id: String::new(),
            duration_secs: 0.0,
            budget_bytes: 0,
            used_bytes: 0,
            budget_capped: false,
            tiles: HashMap::new(),
            tile_order: Vec::new(),
        }
    }

    fn clear(&mut self) {
        self.tiles.clear();
        self.tile_order.clear();
        self.used_bytes = 0;
        self.budget_capped = false;
    }

    fn reset_for_session(&mut self, session_id: &str, duration_secs: f64, budget_bytes: u64) {
        if self.session_id != session_id || (self.duration_secs - duration_secs).abs() > 0.05 {
            self.clear();
            self.session_id = session_id.to_string();
            self.duration_secs = duration_secs;
        }
        self.set_budget_and_evict(budget_bytes);
    }

    fn set_budget_and_evict(&mut self, budget_bytes: u64) {
        self.budget_bytes = budget_bytes;
        if budget_bytes == 0 {
            self.clear();
            return;
        }
        self.evict_to_budget();
    }

    fn evict_to_budget(&mut self) {
        while self.used_bytes > self.budget_bytes {
            let evict_idx = self
                .tile_order
                .iter()
                .rposition(|k| k != ORIGINAL_KEY)
                .or_else(|| if self.tile_order.is_empty() { None } else { Some(self.tile_order.len() - 1) });
            let Some(idx) = evict_idx else {
                break;
            };
            let key = self.tile_order.remove(idx);
            if let Some(frames) = self.tiles.remove(&key) {
                let freed: u64 = frames.values().map(|f| f.bytes).sum();
                self.used_bytes = self.used_bytes.saturating_sub(freed);
            }
        }
        if self.used_bytes < self.budget_bytes {
            self.budget_capped = false;
        }
    }

    fn get(&self, tile_key: &str, slot: usize) -> Option<(Arc<image::RgbaImage>, Arc<RenderImage>)> {
        self.tiles
            .get(tile_key)
            .and_then(|slots| slots.get(&slot))
            .map(|f| (f.bgra.clone(), f.render.clone()))
    }

    fn has_slot(&self, tile_key: &str, slot: usize) -> bool {
        self.tiles
            .get(tile_key)
            .is_some_and(|slots| slots.contains_key(&slot))
    }

    fn insert_frame(
        &mut self,
        tile_key: &str,
        slot: usize,
        bgra: Arc<image::RgbaImage>,
        render: Arc<RenderImage>,
    ) -> bool {
        if self.budget_bytes == 0 {
            return false;
        }
        // Each CachedFrame holds both the decoded BGRA buffer and a GPUI RenderImage copy.
        let frame_bytes = (bgra.as_raw().len() as u64).saturating_mul(2);
        let existing_bytes = self
            .tiles
            .get(tile_key)
            .and_then(|m| m.get(&slot))
            .map(|f| f.bytes)
            .unwrap_or(0);
        let projected = self
            .used_bytes
            .saturating_sub(existing_bytes)
            .saturating_add(frame_bytes);
        if projected > self.budget_bytes {
            self.budget_capped = true;
            return false;
        }
        if !self.tiles.contains_key(tile_key) {
            self.tile_order.push(tile_key.to_string());
        }
        self.tiles.entry(tile_key.to_string()).or_default().insert(
            slot,
            CachedFrame {
                bgra,
                render,
                bytes: frame_bytes,
            },
        );
        self.used_bytes = projected;
        true
    }

    fn snapshot(&self) -> FrameCacheSnapshot {
        let frame_count = self.tiles.values().map(|m| m.len()).sum();
        let total_slots_per_tile = if self.duration_secs > 0.0 {
            playground_slot_count(self.duration_secs)
        } else {
            0
        };
        FrameCacheSnapshot {
            used_bytes: self.used_bytes,
            budget_bytes: self.budget_bytes,
            frame_count,
            tile_count: self.tiles.len(),
            total_slots_per_tile,
            budget_capped: self.budget_capped,
        }
    }
}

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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum TradeoffYAxis {
    EncodeTime,
    Psnr,
    Crf,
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

impl BuiltinPgPreset {
    fn recipe(&self) -> EncodeRecipe {
        let mut r = EncodeRecipe::archive_balanced_default();
        r.codec = self.codec;
        r.crf = self.crf;
        r.effort = self.effort.to_owned();
        r.ten_bit = self.ten_bit;
        normalize_recipe_for_codec(&mut r);
        r
    }
}

fn axis_label(kind: PlaygroundAxisKind) -> &'static str {
    kind.display_name()
}

fn axis_choices(
    kind: PlaygroundAxisKind,
    base_codec: VideoCodec,
) -> &'static [(&'static str, &'static str)] {
    match kind {
        PlaygroundAxisKind::Codec => &[("hevc", "HEVC"), ("av1", "AV1")],
        PlaygroundAxisKind::Crf => &[],
        PlaygroundAxisKind::Effort => match base_codec {
            VideoCodec::Hevc => &[
                ("fast", "Fast"),
                ("medium", "Medium"),
                ("slow", "Slow"),
                ("slower", "Slower"),
                ("veryslow", "Very slow"),
            ],
            VideoCodec::Av1 => &[
                ("8", "Fast (8)"),
                ("7", "7"),
                ("6", "Medium (6)"),
                ("5", "Slow (5)"),
                ("4", "Very Slow (4)"),
                ("3", "3"),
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
            ("16", "Grain 16"),
            ("24", "Grain 24"),
        ],
        PlaygroundAxisKind::HevcDenoise => &[
            ("0", "NR 0"),
            ("100", "NR 100"),
            ("250", "NR 250"),
            ("400", "NR 400"),
            ("700", "NR 700"),
        ],
        PlaygroundAxisKind::HevcAq => &[
            ("0", "Off"),
            ("1", "AQ 1"),
            ("2", "AQ 2"),
            ("3", "AQ 3"),
            ("4", "AQ 4"),
        ],
        PlaygroundAxisKind::HevcTune => &[
            ("off", "Off"),
            ("grain", "Grain"),
            ("animation", "Animation"),
            ("psnr", "PSNR"),
            ("ssim", "SSIM"),
            ("fastdecode", "Fast decode"),
            ("zerolatency", "Zero latency"),
        ],
        PlaygroundAxisKind::GrainDenoise => &[("off", "Off"), ("on", "On")],
        PlaygroundAxisKind::Container => &[("mp4", "MP4"), ("mkv", "MKV")],
    }
}

fn axis_default_values(kind: PlaygroundAxisKind, base_codec: VideoCodec) -> Vec<String> {
    match kind {
        PlaygroundAxisKind::Codec => vec!["hevc".into(), "av1".into()],
        PlaygroundAxisKind::Crf => base_codec.playground_quality().1.map(|value| value.to_string()).to_vec(),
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
        PlaygroundAxisKind::HevcAq => vec!["2".into(), "3".into()],
        PlaygroundAxisKind::HevcTune => vec!["off".into(), "grain".into()],
        PlaygroundAxisKind::GrainDenoise => vec!["off".into(), "on".into()],
        PlaygroundAxisKind::Container => vec!["mp4".into(), "mkv".into()],
    }
}

fn axis_supported(kind: PlaygroundAxisKind, codec: VideoCodec, compare_codecs: bool) -> bool {
    use PlaygroundAxisKind::*;
    match kind {
        HevcDenoise | HevcAq | HevcTune => !compare_codecs && codec == VideoCodec::Hevc,
        FilmGrain | GrainDenoise => !compare_codecs && codec == VideoCodec::Av1,
        Effort => !compare_codecs,
        _ => true,
    }
}

const MATRIX_SETTINGS: [PlaygroundAxisKind; 11] = [
    PlaygroundAxisKind::Crf, PlaygroundAxisKind::Effort, PlaygroundAxisKind::TenBit,
    PlaygroundAxisKind::Container, PlaygroundAxisKind::MaxHeight, PlaygroundAxisKind::DenoiseFilter,
    PlaygroundAxisKind::HevcAq, PlaygroundAxisKind::HevcTune, PlaygroundAxisKind::HevcDenoise,
    PlaygroundAxisKind::FilmGrain, PlaygroundAxisKind::GrainDenoise,
];

#[derive(Clone)]
struct MatrixDraft {
    codec: VideoCodec,
    kind: PlaygroundAxisKind,
    parameterized: bool,
    fixed: String,
    values: Vec<String>,
}

fn shared_matrix_setting(kind: PlaygroundAxisKind) -> bool {
    matches!(kind, PlaygroundAxisKind::Container | PlaygroundAxisKind::TenBit)
}

pub(super) fn codec_quality_index(codec: VideoCodec) -> usize {
    usize::from(codec == VideoCodec::Av1)
}

pub(super) fn quality_input_values(raw: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    raw.split([',', ';', '\n']).map(str::trim)
        .filter(|part| !part.is_empty() && seen.insert(*part))
        .map(str::to_owned).collect()
}

fn encoder_recipe(preset: &EncodeRecipe, codec: VideoCodec) -> EncodeRecipe {
    let mut recipe = preset.clone();
    if recipe.codec != codec {
        recipe.codec = codec;
        recipe.crf = codec.playground_quality().0;
        recipe.effort = if codec == VideoCodec::Hevc { "slow" } else { "5" }.into();
        recipe.aq_mode = None;
        recipe.tune = None;
        recipe.hevc_denoise = None;
        recipe.film_grain = None;
        recipe.film_grain_denoise = false;
    }
    recipe
}

fn render_fixed_value(recipe: &EncodeRecipe, kind: PlaygroundAxisKind) -> String {
    use PlaygroundAxisKind::*;
    match kind {
        Codec => recipe.codec.short_tag().into(),
        Crf => recipe.crf.to_string(),
        Effort => recipe.effort.clone(),
        TenBit => recipe.ten_bit.to_string(),
        Container => if recipe.container == ContainerFormat::Mkv { "mkv" } else { "mp4" }.into(),
        MaxHeight => recipe.max_height.unwrap_or_default().to_string(),
        DenoiseFilter => {
            let value = serde_json::to_value(&recipe.denoise_filter).unwrap_or_default();
            value.as_str().unwrap_or("off").to_owned()
        }
        HevcAq => recipe.aq_mode.map(|value| value.to_string()).unwrap_or_else(|| "encoder default".into()),
        HevcTune => recipe.tune.clone().unwrap_or_else(|| "off".into()),
        HevcDenoise => recipe.hevc_denoise.unwrap_or_default().to_string(),
        FilmGrain => recipe.film_grain.unwrap_or_default().to_string(),
        GrainDenoise => if recipe.film_grain_denoise { "on" } else { "off" }.into(),
    }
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
    result_page: usize,
    result_retention: usize,
    pub(in crate::ui) sessions_by_source: HashMap<String, PlaygroundSession>,
    pub(in crate::ui) run_all_queue: VecDeque<(String, Arc<PlaygroundRunRequest>)>,
    owner_id: String,
    parked_sources: HashMap<String, (Vec<String>, String)>,
    run_owner: String,
    run_focus: String,
    starting_run: bool,
    stop_requested: bool,
    pub(in crate::ui) latest_session: Option<PlaygroundSession>,
    session_order: Vec<String>,
    probe_gen: u64,
    source_error: Option<String>,
    pub(in crate::ui) picker_open: bool,
    pub(in crate::ui) picker_scroll: UniformListScrollHandle,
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
    pub(in crate::ui) base_recipe: EncodeRecipe,
    base_id: String,
    matrix_drafts: Vec<MatrixDraft>,
    quality_inputs: [[Entity<InputState>; 2]; 2],
    fixed_codec: VideoCodec,
    codec_parameterized: bool,
    sweep_codecs: Vec<VideoCodec>,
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
    pub(in crate::ui) tradeoff_y_axis: TradeoffYAxis,
    pub(in crate::ui) wipe_ratio: f64,
    pub(in crate::ui) wipe_dragging: Rc<Cell<bool>>,
    pub(in crate::ui) wipe_stage_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub(in crate::ui) seek_slider: Entity<MediaSlider>,
    pub(in crate::ui) playback_gen: u64,
    pub(in crate::ui) decode_gen: u64,
    pub(in crate::ui) frame_cache_ram_pct: u8,
    pub(in crate::ui) system_memory: PlaygroundMemoryInfo,
    pub(in crate::ui) frame_cache: Arc<Mutex<PlaygroundFrameCache>>,
    pub(in crate::ui) preload_cancel: Arc<AtomicBool>,
    pub(in crate::ui) preload_gen: u64,
    pub(in crate::ui) preloading: bool,
    pub(in crate::ui) decoders: Arc<Mutex<HashMap<String, Arc<MpvFrameDecoder>>>>,
    pub(in crate::ui) decoded_bgra: HashMap<String, Arc<image::RgbaImage>>,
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
        quality_inputs: [[Entity<InputState>; 2]; 2],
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
            result_page: 0,
            result_retention: RECENT_PLAYGROUND_SESSIONS,
            sessions_by_source: HashMap::new(),
            run_all_queue: VecDeque::new(),
            owner_id: String::new(),
            parked_sources: HashMap::new(),
            run_owner: String::new(),
            run_focus: String::new(),
            starting_run: false,
            stop_requested: false,
            latest_session: None,
            session_order: Vec::new(),
            probe_gen: 0,
            source_error: None,
            picker_open: false,
            picker_scroll: UniformListScrollHandle::new(),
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
            base_recipe: EncodeRecipe::archive_balanced_default(),
            base_id: "default".to_string(),
            matrix_drafts: Vec::new(),
            quality_inputs,
            fixed_codec: base_codec,
            codec_parameterized: false,
            sweep_codecs: vec![VideoCodec::Hevc, VideoCodec::Av1],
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
            tradeoff_y_axis: TradeoffYAxis::EncodeTime,
            wipe_ratio: 0.5,
            wipe_dragging: Rc::new(Cell::new(false)),
            wipe_stage_bounds: Rc::new(Cell::new(Bounds::default())),
            seek_slider,
            playback_gen: 0,
            decode_gen: 0,
            frame_cache_ram_pct: DEFAULT_FRAME_CACHE_RAM_PCT,
            system_memory: system_memory_info(),
            frame_cache: Arc::new(Mutex::new(PlaygroundFrameCache::new())),
            preload_cancel: Arc::new(AtomicBool::new(false)),
            preload_gen: 0,
            preloading: false,
            decoders: Arc::new(Mutex::new(HashMap::new())),
            decoded_bgra: HashMap::new(),
            output_images: HashMap::new(),
            delta_images: HashMap::new(),
            compare_wipe_image: None,
            compare_delta_image: None,
        }
    }

    fn busy(&self) -> bool {
        self.starting_run || self.polling_session
    }

    fn set_base(&mut self, id: String, recipe: EncodeRecipe, window: &mut Window, cx: &mut Context<MediaShackApp>) {
        for codec in [VideoCodec::Hevc, VideoCodec::Av1] {
            let [fixed, sweep] = &self.quality_inputs[codec_quality_index(codec)];
            let initial = encoder_recipe(&recipe, codec).crf.to_string();
            let values = codec.playground_quality().1.map(|value| value.to_string()).join(", ");
            fixed.update(cx, |input, cx| input.set_value(initial, window, cx));
            sweep.update(cx, |input, cx| input.set_value(values, window, cx));
        }
        self.fixed_codec = recipe.codec;
        self.matrix_drafts.clear();
        self.base_id = id;
        self.base_recipe = recipe;
    }

    fn matrix_codecs(&self) -> &[VideoCodec] {
        if self.codec_parameterized { &self.sweep_codecs } else { std::slice::from_ref(&self.fixed_codec) }
    }

    fn draft_for(&self, codec: VideoCodec, kind: PlaygroundAxisKind) -> MatrixDraft {
        let codec = if shared_matrix_setting(kind) { VideoCodec::Hevc } else { codec };
        self.matrix_drafts.iter().find(|draft| draft.codec == codec && draft.kind == kind).cloned()
            .unwrap_or_else(|| MatrixDraft {
                codec, kind, parameterized: false,
                fixed: render_fixed_value(&encoder_recipe(&self.base_recipe, codec), kind),
                values: axis_default_values(kind, codec),
            })
    }

    fn edit_matrix_draft(&mut self, codec: VideoCodec, kind: PlaygroundAxisKind, edit: impl FnOnce(&mut MatrixDraft)) {
        let mut draft = self.draft_for(codec, kind);
        edit(&mut draft);
        if let Some(current) = self.matrix_drafts.iter_mut().find(|entry| entry.codec == draft.codec && entry.kind == kind) {
            *current = draft;
        } else {
            self.matrix_drafts.push(draft);
        }
    }

    pub(super) fn update_quality_draft(&mut self, codec: VideoCodec, sweep: bool, raw: String) {
        self.edit_matrix_draft(codec, PlaygroundAxisKind::Crf, |draft| {
            if sweep { draft.values = quality_input_values(&raw); }
            else { draft.fixed = raw; }
        });
    }

    pub(in crate::ui) fn codec_matrices(&self) -> Vec<PlaygroundCodecMatrix> {
        self.matrix_codecs().iter().map(|&codec| {
            let base_recipe = encoder_recipe(&self.base_recipe, codec);
            let mut fixed = Vec::new();
            let mut axes = Vec::new();
            for setting in self.matrix_drafts.iter().filter(|s| s.codec == codec || shared_matrix_setting(s.kind)) {
                if setting.parameterized {
                    axes.push(PlaygroundAxis { kind: setting.kind, values: setting.values.clone() });
                } else if setting.fixed != render_fixed_value(&base_recipe, setting.kind) {
                    fixed.push(PlaygroundFixedSetting { kind: setting.kind, value: setting.fixed.clone() });
                }
            }
            // Keep emitted axes in the same stable order as the visible controls.
            axes.sort_by_key(|axis| MATRIX_SETTINGS.iter().position(|kind| *kind == axis.kind));
            PlaygroundCodecMatrix { base_recipe, fixed, axes }
        }).collect()
    }

    pub(in crate::ui) fn build_request(
        &self,
        named_presets: &[NamedPreset],
    ) -> PlaygroundRunRequest {
        let mut presets = Vec::new();
        if self.run_mode == PlaygroundRunMode::Presets {
            presets.extend(
                BUILTIN_PRESETS
                    .iter()
                    .filter(|p| self.selected_preset_ids.contains(p.id))
                    .map(|p| PlaygroundPresetItem {
                        id: p.id.into(),
                        label: p.label.into(),
                        recipe: p.recipe(),
                    }),
            );
            for np in named_presets {
                let id = format!("named-{}", np.id);
                if self.selected_preset_ids.contains(&id) {
                    presets.push(PlaygroundPresetItem {
                        id,
                        label: np.name.clone(),
                        recipe: np.recipe.clone(),
                    });
                }
            }
        }
        let matrix = self.run_mode == PlaygroundRunMode::Matrix;
        PlaygroundRunRequest {
            source_path: self.source_path.clone(),
            start_secs: Some(self.start_secs),
            duration_secs: Some(self.clip_secs),
            mode: self.run_mode,
            presets,
            base_recipe: self.base_recipe.clone(),
            codec_matrices: if matrix { self.codec_matrices() } else { Vec::new() },
            batch_source_paths: vec![self.source_path.clone()],
            axis_a: None,
            axis_b: None,
            extra_axes: Vec::new(),
        }
    }

    fn planned_count(&self, named_presets: &[NamedPreset]) -> usize {
        if self.run_mode == PlaygroundRunMode::Presets {
            self.build_request(named_presets).presets.len()
        } else {
            let mut total = 0usize;
            for codec in self.matrix_codecs() {
                let mut count = 1usize;
                for draft in self.matrix_drafts.iter().filter(|d| (d.codec == *codec || shared_matrix_setting(d.kind)) && d.parameterized) {
                    if draft.values.is_empty() { return 0; }
                    count = count.saturating_mul(draft.values.len());
                }
                total = total.saturating_add(count);
            }
            total
        }
    }

    fn validate(&self, named: &[NamedPreset], clips: usize) -> Result<(), String> {
        if let Some(error) = &self.source_error {
            return Err(error.clone());
        }
        let request = self.build_request(named);
        if self.run_mode == PlaygroundRunMode::Presets
            && request.presets.len() != self.selected_preset_ids.len()
        {
            return Err("A preset is no longer available. Select presets again.".into());
        }
        if self.run_mode == PlaygroundRunMode::Matrix {
            for codec in self.matrix_codecs() {
                let draft = self.draft_for(*codec, PlaygroundAxisKind::Crf);
                let values = if draft.parameterized { draft.values } else { vec![draft.fixed] };
                let (min, max) = codec.playground_crf_range();
                if values.is_empty() || values.iter().any(|value| {
                    let value = value.trim();
                    value.is_empty() || !value.bytes().all(|ch| ch.is_ascii_digit())
                        || value.parse::<u32>().map_or(true, |number| number < min || number > max)
                }) {
                    return Err(format!("{} CRF: enter whole numbers from {min} to {max}.", codec.display_name()));
                }
            }
        }
        let count = self.planned_count(named);
        validate_playground_size(count, clips).map(|_| ())
    }

    pub(in crate::ui) fn recompute_derived_images(&mut self) {
        let mode = match self.gallery_mode {
            PlaygroundGalleryMode::DeltaHeatmap => DeltaVizMode::Heatmap,
            _ => DeltaVizMode::Rgb,
        };
        self.delta_images.clear();
        if let Some(orig) = self.decoded_bgra.get(ORIGINAL_KEY) {
            let gain = self.delta_gain;
            let pairs: Vec<(&String, &Arc<image::RgbaImage>)> = self
                .decoded_bgra
                .iter()
                .filter(|(k, _)| k.as_str() != ORIGINAL_KEY)
                .collect();
            let computed: Vec<(String, (Arc<RenderImage>, f64, f64))> = pairs
                .par_iter()
                .map(|(k, frame)| {
                    (
                        (*k).clone(),
                        compute_frame_delta_bgra(orig.as_ref(), frame.as_ref(), gain, mode),
                    )
                })
                .collect();
            self.delta_images.extend(computed);
        }
        self.compare_wipe_image = None;
        self.compare_delta_image = None;
        if let (Some(ref pa), Some(ref pb)) = (self.pin_a.clone(), self.pin_b.clone()) {
            if let (Some(fa), Some(fb)) = (self.decoded_bgra.get(pa), self.decoded_bgra.get(pb)) {
                self.compare_wipe_image =
                    Some(composite_wipe_bgra(fa.as_ref(), fb.as_ref(), self.wipe_ratio));
                self.compare_delta_image = Some(compute_frame_delta_bgra(
                    fa.as_ref(),
                    fb.as_ref(),
                    self.delta_gain,
                    mode,
                ));
            }
        }
    }

    pub(in crate::ui) fn clear_decoded_cache(&mut self) {
        // Output keys (v-0, v-1, …) repeat between clips. Invalidate a
        // previous decode even if the destination clip has no output yet.
        self.decode_gen = self.decode_gen.wrapping_add(1);
        self.preload_cancel.store(true, Ordering::Relaxed);
        self.preload_cancel = Arc::new(AtomicBool::new(false));
        self.preload_gen = self.preload_gen.wrapping_add(1);
        self.preloading = false;
        self.decoded_bgra.clear();
        self.output_images.clear();
        self.delta_images.clear();
        self.compare_wipe_image = None;
        self.compare_delta_image = None;
        if let Ok(mut cache) = self.frame_cache.lock() {
            cache.clear();
        }
        if let Ok(mut map) = self.decoders.lock() {
            for (_, dec) in map.drain() {
                dec.release();
            }
        }
    }
}

const PLAYGROUND_RESULT_PAGE_SIZE: usize = 24;

fn playground_result_page(page: usize, count: usize) -> (usize, usize, usize) {
    let pages = count.div_ceil(PLAYGROUND_RESULT_PAGE_SIZE).max(1);
    let start = page.min(pages - 1) * PLAYGROUND_RESULT_PAGE_SIZE;
    (start, start.saturating_add(PLAYGROUND_RESULT_PAGE_SIZE).min(count), pages)
}

impl MediaShackApp {
    pub(in crate::ui) fn playground_save_config(&self) {
        let pg = &self.playground_ui;
        let mut selected_preset_ids: Vec<String> = pg.selected_preset_ids.iter().cloned().collect();
        selected_preset_ids.sort();
        let mut matrix_drafts: HashMap<String, HashMap<String, PlaygroundSavedSettingDraft>> = HashMap::new();
        for d in &pg.matrix_drafts {
            let codec_key = if shared_matrix_setting(d.kind) {
                "hevc".to_string()
            } else {
                d.codec.short_tag().to_string()
            };
            if let Ok(serde_json::Value::String(kind_key)) = serde_json::to_value(d.kind) {
                matrix_drafts.entry(codec_key).or_default().insert(
                    kind_key,
                    PlaygroundSavedSettingDraft {
                        parameterized: d.parameterized,
                        fixed: d.fixed.clone(),
                        values: d.values.clone(),
                    },
                );
            }
        }
        let cfg = PlaygroundSavedConfig {
            saved: true,
            run_mode: pg.run_mode,
            base_id: Some(pg.base_id.clone()),
            start_secs: Some(pg.start_secs),
            duration_secs: Some(pg.clip_secs),
            selected_preset_ids,
            fixed_codec: Some(pg.fixed_codec),
            codec_parameterized: pg.codec_parameterized,
            sweep_codecs: pg.sweep_codecs.clone(),
            matrix_drafts,
            frame_cache_ram_pct: Some(pg.frame_cache_ram_pct),
        };
        let _ = self.backend.playground_save_config(&cfg);
    }

    pub(in crate::ui) fn playground_hydrate_from_backend(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Ok(cfg) = self.backend.playground_get_config() {
            if cfg.saved {
                let pg = &mut self.playground_ui;
                pg.run_mode = cfg.run_mode;
                if let Some(start) = cfg.start_secs {
                    pg.start_secs = start.max(0.0);
                }
                if let Some(dur) = cfg.duration_secs {
                    pg.clip_secs = dur.clamp(1.0, 15.0);
                }
                if let Some(ram_pct) = cfg.frame_cache_ram_pct {
                    pg.frame_cache_ram_pct = ram_pct.min(MAX_FRAME_CACHE_RAM_PCT);
                }
                if !cfg.selected_preset_ids.is_empty() {
                    pg.selected_preset_ids = cfg.selected_preset_ids.into_iter().collect();
                }
                if let Some(base_id) = cfg.base_id {
                    let matched = if base_id == "default" {
                        Some(EncodeRecipe::archive_balanced_default())
                    } else if let Some(b) = BUILTIN_PRESETS.iter().find(|p| p.id == base_id) {
                        Some(b.recipe())
                    } else if let Some(meta) = &self.meta {
                        meta.named_presets
                            .iter()
                            .find(|np| format!("named-{}", np.id) == base_id)
                            .map(|np| np.recipe.clone())
                            .or_else(|| {
                                meta.profiles
                                    .iter()
                                    .find(|pr| format!("profile-{}", pr.id) == base_id)
                                    .map(|pr| pr.recipe.clone())
                            })
                    } else {
                        None
                    };
                    if let Some(recipe) = matched {
                        pg.base_id = base_id;
                        pg.base_recipe = recipe;
                    }
                }
                if let Some(fc) = cfg.fixed_codec {
                    pg.fixed_codec = fc;
                }
                pg.codec_parameterized = cfg.codec_parameterized;
                if !cfg.sweep_codecs.is_empty() {
                    pg.sweep_codecs = cfg.sweep_codecs;
                }
                for (codec_key, kind_map) in cfg.matrix_drafts {
                    let codec = match codec_key.as_str() {
                        "hevc" => VideoCodec::Hevc,
                        "av1" => VideoCodec::Av1,
                        _ => continue,
                    };
                    for (kind_key, saved_draft) in kind_map {
                        let Ok(kind) = serde_json::from_value::<PlaygroundAxisKind>(
                            serde_json::Value::String(kind_key),
                        ) else {
                            continue;
                        };
                        pg.edit_matrix_draft(codec, kind, |state| {
                            state.parameterized = saved_draft.parameterized;
                            if !saved_draft.fixed.is_empty() {
                                state.fixed = saved_draft.fixed;
                            }
                            if !saved_draft.values.is_empty() {
                                state.values = saved_draft.values;
                            }
                        });
                    }
                }
                for codec in [VideoCodec::Hevc, VideoCodec::Av1] {
                    let draft = pg.draft_for(codec, PlaygroundAxisKind::Crf);
                    let idx = codec_quality_index(codec);
                    let fixed_val = draft.fixed.clone();
                    let sweep_val = draft.values.join(", ");
                    pg.quality_inputs[idx][0].update(cx, |s, cx| s.set_value(fixed_val, window, cx));
                    pg.quality_inputs[idx][1].update(cx, |s, cx| s.set_value(sweep_val, window, cx));
                }
            }
        }

        let cached = self.backend.playground_list_sessions();
        if !cached.is_empty() {
            let mut first_loaded: Option<PlaygroundSession> = None;
            for sess in cached {
                if first_loaded.is_none() {
                    first_loaded = Some(sess.clone());
                }
                if !self.playground_ui.source_paths.contains(&sess.source_path) {
                    self.playground_ui.source_paths.push(sess.source_path.clone());
                }
                self.playground_ui.session_order.retain(|p| p != &sess.source_path);
                self.playground_ui.session_order.push(sess.source_path.clone());
                self.playground_ui
                    .sessions_by_source
                    .insert(sess.source_path.clone(), sess);
            }
            if self.playground_ui.source_path.is_empty() {
                if let Some(first) = first_loaded {
                    let dur = first.duration_secs.max(1.0);
                    self.playground_ui.source_path = first.source_path.clone();
                    self.playground_ui.session = Some(first);
                    self.playground_ui.duration = dur;
                    self.playground_ui.current_time = 0.0;
                    self.playground_decode_all_at(0.0, cx);
                    self.playground_start_preload(cx);
                }
            }
        }
    }

    pub(in crate::ui) fn playground_bind_queue(&mut self, cx: &mut Context<Self>) {
        let id = self.active_queue_id();
        if id == self.playground_ui.owner_id {
            return;
        }
        let pg = &mut self.playground_ui;
        pg.picker_open = false;
        pg.picker_selected.clear();
        if !pg.owner_id.is_empty() {
            pg.parked_sources.insert(
                pg.owner_id.clone(),
                (std::mem::take(&mut pg.source_paths), pg.source_path.clone()),
            );
        }
        if let Some(meta) = &self.meta {
            pg.parked_sources
                .retain(|qid, _| meta.queues.iter().any(|q| &q.id == qid));
        }
        let (paths, selected) = pg.parked_sources.remove(&id).unwrap_or_default();
        pg.owner_id = id;
        pg.source_paths = paths;
        self.playground_switch_active_source(selected, cx);
    }

    pub(in crate::ui) fn playground_ensure_default_source(&mut self, cx: &mut Context<Self>) {
        self.playground_bind_queue(cx);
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
            let p = raw;
            if p.trim().is_empty() || p.starts_with("mock://") {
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

    pub(in crate::ui) fn playground_open_job_ids(
        &mut self,
        ids: &[String],
        cx: &mut Context<Self>,
    ) {
        let mut wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let mut by_id = HashMap::new();
        if let Some(rows) = self.active_rows() {
            for row in rows.iter() {
                if wanted.remove(row.id.as_str()) {
                    by_id.insert(&row.id, row.source_path.clone());
                    if wanted.is_empty() {
                        break;
                    }
                }
            }
        }
        if !wanted.is_empty() {
            self.set_error("The selection changed. Choose local videos in this tab.");
            cx.notify();
            return;
        }
        let paths = ids.iter().filter_map(|id| by_id.remove(id)).collect();
        self.playground_add_sources_and_open(paths, cx);
    }

    pub(in crate::ui) fn playground_add_sources_and_open(
        &mut self,
        paths: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty()
            || paths
                .iter()
                .any(|p| p.trim().is_empty() || p.starts_with("mock://"))
        {
            self.set_error("The selection is unavailable. Choose local videos in this tab.");
            cx.notify();
            return;
        }
        self.playground_bind_queue(cx);
        // A single suggestion follows the latest activation. An established
        // multi-clip experiment keeps its working set and cached outputs.
        if self.playground_ui.source_paths.len() < 2 {
            self.playground_ui.source_paths.clear();
        }
        self.playground_ui.picker_open = false;
        self.forward_targets = None;
        self.playground_add_sources(paths, true, cx);
        self.switch_active_tab_mode(TabType::Playground, cx);
        cx.notify();
    }

    pub(in crate::ui) fn playground_remove_source(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.playground_ui.busy() {
            return;
        }
        self.playground_ui.source_paths.retain(|p| p != path);
        self.playground_ui.sessions_by_source.remove(path);
        self.playground_ui.session_order.retain(|key| key != path);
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
        self.playground_ui.result_page = 0;
        self.playground_select_source(path.clone(), cx);
        if let Some(cached) = self.playground_ui.sessions_by_source.get(&path).cloned() {
            self.playground_ui.duration = cached.duration_secs.max(1.0);
            self.playground_ui.seek_slider.update(cx, |s, cx| {
                s.set_range_and_value(0.0, cached.duration_secs.max(1.0) as f32, 0.0, cx);
            });
            self.playground_ui.session = Some(cached);
            self.playground_decode_all_at(0.0, cx);
            self.playground_start_preload(cx);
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

    pub(in crate::ui) fn playground_open_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.playground_ui.picker_scroll = UniformListScrollHandle::new();
        self.playground_ui.picker_search_input.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.focus(window, cx);
        });
        self.playground_ui.picker_selected.clear();
        self.playground_ui.picker_open = true;
        cx.notify();
    }

    pub(in crate::ui) fn playground_select_source(&mut self, path: String, cx: &mut Context<Self>) {
        self.playground_ui.source_path = path.clone();
        self.playground_ui.source_info = None;
        self.playground_ui.source_error = None;
        self.playground_ui.probe_gen = self.playground_ui.probe_gen.wrapping_add(1);
        let generation = self.playground_ui.probe_gen;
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
                if app.playground_ui.probe_gen != generation {
                    return;
                }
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
                } else if let Err(err) = res {
                    app.playground_ui.source_error = Some(err);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::ui) fn playground_browse_source(&mut self, cx: &mut Context<Self>) {
        if self.block_test_file_access(cx) {
            return;
        }
        let owner = self.active_queue_id();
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
                if app.active_queue_id() != owner {
                    return;
                }
                app.playground_add_sources(picked, true, cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::ui) fn playground_start_run(&mut self, cx: &mut Context<Self>) {
        self.playground_begin(vec![self.playground_ui.source_path.clone()], cx);
    }

    pub(in crate::ui) fn playground_start_run_all(&mut self, cx: &mut Context<Self>) {
        self.playground_begin(self.playground_ui.source_paths.clone(), cx);
    }

    fn playground_begin(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        let pg = &self.playground_ui;
        if pg.busy() {
            return;
        }
        if paths.is_empty() || paths.iter().any(|p| p.trim().is_empty()) {
            self.set_error("Choose local video clips first.");
            cx.notify();
            return;
        }
        let named = self
            .meta
            .as_ref()
            .map(|m| m.named_presets.as_slice())
            .unwrap_or(&[]);
        if let Err(err) = pg.validate(named, paths.len()) {
            self.set_error(err);
            cx.notify();
            return;
        }
        // Snapshot the entire experiment once; changing presets, source tabs or
        // parameter values mid-run must never change the remaining requests.
        let mut first = pg.build_request(named);
        first.source_path = paths[0].clone();
        first.batch_source_paths = paths.clone();
        let pg = &mut self.playground_ui;
        pg.result_retention = RECENT_PLAYGROUND_SESSIONS.max(paths.len());
        pg.run_owner = pg.owner_id.clone();
        pg.run_focus = pg.source_path.clone();
        pg.stop_requested = false;
        // Share the frozen matrix instead of cloning it and the whole clip list
        // once per queued clip; only the next IPC/worker request needs a copy.
        let experiment = Arc::new(first.clone());
        pg.run_all_queue = paths
            .into_iter()
            .skip(1)
            .map(|source_path| (source_path, Arc::clone(&experiment)))
            .collect();
        self.playground_launch_clip(first, cx);
    }

    fn playground_launch_clip(&mut self, req: PlaygroundRunRequest, cx: &mut Context<Self>) {
        let pg = &self.playground_ui;
        if pg.run_owner == pg.owner_id
            && pg.source_path == pg.run_focus
            && pg.source_paths.contains(&req.source_path)
        {
            self.playground_ui.run_focus = req.source_path.clone();
            if self.playground_ui.source_path != req.source_path {
                self.playground_select_source(req.source_path.clone(), cx);
            }
            self.playground_stop_playback();
            self.playground_ui.clear_decoded_cache();
            self.playground_ui.session = None;
            self.playground_ui.result_page = 0;
            self.playground_ui.current_time = 0.;
            self.playground_ui.pin_a = None;
            self.playground_ui.pin_b = None;
        }
        self.playground_ui.starting_run = true;
        self.playground_ui.latest_session = None;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.playground_start_run(req, |_| {}) })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.playground_ui.starting_run = false;
                match result {
                    Ok(session) => {
                        if app.playground_ui.stop_requested {
                            app.backend.playground_cancel_run();
                        }
                        let id = session.session_id.clone();
                        app.playground_record_session(session, true, cx);
                        app.playground_start_session_poll(id, cx);
                    }
                    Err(err) => {
                        app.playground_ui.run_all_queue.clear();
                        app.playground_ui.stop_requested = false;
                        app.set_error(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn playground_record_session(
        &mut self,
        session: PlaygroundSession,
        first: bool,
        cx: &mut Context<Self>,
    ) {
        let pg = &mut self.playground_ui;
        if first
            && !pg.sessions_by_source.contains_key(&session.source_path)
            && pg.sessions_by_source.len() >= pg.result_retention
        {
            // Match the bounded per-source result history.
            if let Some(old) = pg.session_order.first().cloned() {
                pg.sessions_by_source.remove(&old);
            }
        }
        if first {
            pg.session_order
                .retain(|k| k != &session.source_path && pg.sessions_by_source.contains_key(k));
            pg.session_order.push(session.source_path.clone());
        }
        pg.sessions_by_source
            .insert(session.source_path.clone(), session.clone());
        if pg.source_path == session.source_path {
            pg.duration = session.duration_secs.max(1.);
            if first {
                pg.seek_slider.update(cx, |s, cx| {
                    s.set_range_and_value(0., session.duration_secs.max(1.) as f32, 0., cx)
                });
            }
            pg.session = Some(session.clone());
        }
        pg.latest_session = Some(session);
    }

    pub(in crate::ui) fn playground_cancel_run(&mut self, cx: &mut Context<Self>) {
        self.playground_ui.run_all_queue.clear();
        self.playground_ui.stop_requested = true;
        if !self.playground_ui.starting_run {
            self.backend.playground_cancel_run();
        }
        cx.notify();
    }

    pub(in crate::ui) fn playground_clear_cache(&mut self, cx: &mut Context<Self>) {
        if self.playground_ui.busy() {
            return;
        }
        self.playground_ui.run_all_queue.clear();
        self.playground_stop_playback();
        self.playground_ui.clear_decoded_cache();
        match self.backend.playground_clear_cache() {
            Ok(bytes) => {
                self.playground_ui.session = None;
                self.playground_ui.latest_session = None;
                self.playground_ui.sessions_by_source.clear();
                self.playground_ui.session_order.clear();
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

    fn playground_start_session_poll(&mut self, id: String, cx: &mut Context<Self>) {
        self.playground_ui.polling_session = true;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let mut prev_ready_count = 0;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(220))
                    .await;
                let snap = backend.playground_get_session();
                let keep_going = this.update(cx, |app, cx| {
                    let Some(sess) = snap.filter(|s| s.session_id == id) else {
                        app.playground_ui.polling_session = false;
                        app.playground_ui.run_all_queue.clear();
                        app.set_error(
                            "Playground session changed. Remaining clips were not started.",
                        );
                        cx.notify();
                        return false;
                    };
                    let ready_count = sess
                        .variants
                        .iter()
                        .filter(|v| v.status == PlaygroundVariantStatus::Ready)
                        .count();
                    let running = sess.running;
                    let failed = sess.error.is_some()
                        || sess
                            .variants
                            .iter()
                            .any(|v| v.status == PlaygroundVariantStatus::Failed);
                    let canceled = sess.canceled || app.playground_ui.stop_requested;
                    let should_decode = app.playground_ui.source_path == sess.source_path
                        && sess.original_sample_path.is_some()
                        && (ready_count != prev_ready_count || !running);
                    let error = sess
                        .error
                        .clone()
                        .or_else(|| sess.variants.iter().find_map(|v| v.error.clone()));
                    app.playground_record_session(sess, false, cx);
                    if should_decode {
                        prev_ready_count = ready_count;
                        app.playground_decode_all_at(app.playground_ui.current_time, cx);
                        app.playground_start_preload(cx);
                    }
                    if !running {
                        app.playground_ui.polling_session = false;
                        app.playground_ui.stop_requested = false;
                        if canceled || failed {
                            let pending = !app.playground_ui.run_all_queue.is_empty();
                            app.playground_ui.run_all_queue.clear();
                            if failed && !canceled {
                                let details =
                                    error.unwrap_or_else(|| "A comparison failed.".into());
                                app.set_error(if pending {
                                    format!("{details} Remaining clips were not started.")
                                } else {
                                    details
                                });
                            }
                        } else if let Some((source_path, experiment)) =
                            app.playground_ui.run_all_queue.pop_front()
                        {
                            app.playground_launch_clip(
                                PlaygroundRunRequest {
                                    source_path,
                                    ..(*experiment).clone()
                                },
                                cx,
                            );
                        }
                    }
                    cx.notify();
                    running
                });
                if !matches!(keep_going, Ok(true)) {
                    break;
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

    fn playground_collect_active_targets(&self) -> Option<(String, f64, Vec<(String, PathBuf)>)> {
        let sess = self.playground_ui.session.as_ref()?;
        let mut targets: Vec<(String, PathBuf)> = Vec::new();
        if let Some(ref orig_p) = sess.original_sample_path {
            targets.push((ORIGINAL_KEY.to_string(), PathBuf::from(orig_p)));
        }
        let (start, end, _) =
            playground_result_page(self.playground_ui.result_page, sess.variants.len());
        let pg = &self.playground_ui;
        let pinned = [&pg.pin_a, &pg.pin_b].into_iter().filter_map(|pin| {
            let id = pin.as_deref()?;
            let index = id.strip_prefix("v-")?.parse::<usize>().ok()?;
            sess.variants
                .get(index)
                .filter(|v| v.id == id && !(start..end).contains(&index))
        });
        for v in sess.variants[start..end].iter().chain(pinned) {
            if v.status == PlaygroundVariantStatus::Ready {
                if let Some(ref out_p) = v.output_path {
                    targets.push((v.id.clone(), PathBuf::from(out_p)));
                }
            }
        }
        if targets.is_empty() {
            return None;
        }
        Some((sess.session_id.clone(), sess.duration_secs.max(1.0), targets))
    }

    pub(in crate::ui) fn playground_set_frame_cache_ram_pct(
        &mut self,
        pct: u8,
        cx: &mut Context<Self>,
    ) {
        let clamped = pct.min(MAX_FRAME_CACHE_RAM_PCT);
        self.playground_ui.frame_cache_ram_pct = clamped;
        self.playground_ui.system_memory = system_memory_info();
        let budget = compute_frame_cache_budget_bytes(clamped, self.playground_ui.system_memory);
        if let Ok(mut cache) = self.playground_ui.frame_cache.lock() {
            cache.set_budget_and_evict(budget);
        }
        self.playground_save_config();
        if clamped == 0 {
            self.playground_ui
                .preload_cancel
                .store(true, Ordering::Relaxed);
            self.playground_ui.preload_cancel = Arc::new(AtomicBool::new(false));
            self.playground_ui.preload_gen = self.playground_ui.preload_gen.wrapping_add(1);
            self.playground_ui.preloading = false;
        } else {
            self.playground_start_preload(cx);
        }
        cx.notify();
    }

    pub(in crate::ui) fn playground_clear_ram_cache(&mut self, cx: &mut Context<Self>) {
        self.playground_ui
            .preload_cancel
            .store(true, Ordering::Relaxed);
        self.playground_ui.preload_cancel = Arc::new(AtomicBool::new(false));
        self.playground_ui.preload_gen = self.playground_ui.preload_gen.wrapping_add(1);
        self.playground_ui.preloading = false;
        if let Ok(mut cache) = self.playground_ui.frame_cache.lock() {
            cache.clear();
        }
        if let Ok(mut map) = self.playground_ui.decoders.lock() {
            for (_, dec) in map.drain() {
                dec.release();
            }
        }
        cx.notify();
    }

    pub(in crate::ui) fn playground_start_preload(&mut self, cx: &mut Context<Self>) {
        self.playground_ui
            .preload_cancel
            .store(true, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        self.playground_ui.preload_cancel = cancel.clone();
        self.playground_ui.preload_gen = self.playground_ui.preload_gen.wrapping_add(1);
        let gen = self.playground_ui.preload_gen;

        let ram_pct = self.playground_ui.frame_cache_ram_pct;
        self.playground_ui.system_memory = system_memory_info();
        let budget_bytes =
            compute_frame_cache_budget_bytes(ram_pct, self.playground_ui.system_memory);
        if ram_pct == 0 || budget_bytes == 0 {
            if let Ok(mut cache) = self.playground_ui.frame_cache.lock() {
                cache.set_budget_and_evict(0);
            }
            self.playground_ui.preloading = false;
            cx.notify();
            return;
        }

        let Some((session_id, duration_secs, targets)) = self.playground_collect_active_targets()
        else {
            self.playground_ui.preloading = false;
            return;
        };

        let frame_cache = self.playground_ui.frame_cache.clone();
        if let Ok(mut cache) = frame_cache.lock() {
            cache.reset_for_session(&session_id, duration_secs, budget_bytes);
        }

        let total_slots = playground_slot_count(duration_secs);
        let cur_slot = playground_time_slot(self.playground_ui.current_time).min(total_slots - 1);
        let mut slots: Vec<usize> = Vec::with_capacity(total_slots);
        for offset in 0..total_slots {
            slots.push((cur_slot + offset) % total_slots);
        }

        self.playground_ui.preloading = true;
        cx.notify();

        let backend = self.backend.clone();
        let worker_count = targets.len().min(PLAYGROUND_DECODE_WORKERS).max(1);

        // Periodic lightweight UI refresh while preloading so the sidebar RAM meter updates live.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let keep_going = this
                    .update(cx, |app, cx| {
                        if app.playground_ui.preload_gen != gen || !app.playground_ui.preloading {
                            return false;
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();

        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .spawn(async move {
                    let queue = Mutex::new(VecDeque::from(targets));
                    let budget_hit = AtomicBool::new(false);
                    std::thread::scope(|scope| {
                        for _ in 0..worker_count {
                            let queue = &queue;
                            let slots = &slots;
                            let cancel = &cancel;
                            let budget_hit = &budget_hit;
                            let frame_cache = &frame_cache;
                            let backend = &backend;
                            scope.spawn(move || loop {
                                if cancel.load(Ordering::Relaxed)
                                    || budget_hit.load(Ordering::Relaxed)
                                {
                                    break;
                                }
                                let item = queue.lock().ok().and_then(|mut q| q.pop_front());
                                let Some((key, path)) = item else {
                                    break;
                                };
                                let resolved = backend
                                    .playground
                                    .resolve_playback_path(&path)
                                    .unwrap_or(path);
                                let dec = MpvFrameDecoder::new_playground_pooled(2);
                                for &slot in slots {
                                    if cancel.load(Ordering::Relaxed)
                                        || budget_hit.load(Ordering::Relaxed)
                                    {
                                        break;
                                    }
                                    let already_cached = frame_cache
                                        .lock()
                                        .ok()
                                        .is_some_and(|c| c.has_slot(&key, slot));
                                    if already_cached {
                                        continue;
                                    }
                                    let ts = playground_slot_secs(slot, duration_secs);
                                    if let Ok((img, _)) = dec.decode_frame_bgra_keep_open(
                                        &resolved,
                                        ts,
                                        PLAYGROUND_TILE_MAX_WIDTH,
                                    ) {
                                        let rimg = render_image_from_bgra(img.clone());
                                        let bgra = Arc::new(img);
                                        let inserted = frame_cache
                                            .lock()
                                            .ok()
                                            .is_some_and(|mut c| {
                                                c.insert_frame(&key, slot, bgra, rimg)
                                            });
                                        if !inserted {
                                            budget_hit.store(true, Ordering::Relaxed);
                                            break;
                                        }
                                    } else {
                                        break;
                                    }
                                }
                                dec.release();
                            });
                        }
                    });
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.playground_ui.preload_gen != gen {
                    return;
                }
                app.playground_ui.preloading = false;
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::ui) fn playground_decode_all_at(&mut self, secs: f64, cx: &mut Context<Self>) {
        let Some((session_id, duration_secs, targets)) = self.playground_collect_active_targets()
        else {
            return;
        };
        self.playground_ui.decode_gen = self.playground_ui.decode_gen.wrapping_add(1);
        let gen = self.playground_ui.decode_gen;

        let slot = playground_time_slot(secs);
        let ram_pct = self.playground_ui.frame_cache_ram_pct;
        let budget_bytes =
            compute_frame_cache_budget_bytes(ram_pct, self.playground_ui.system_memory);
        let frame_cache = self.playground_ui.frame_cache.clone();

        let mut hits: Vec<(String, Arc<image::RgbaImage>, Arc<RenderImage>)> = Vec::new();
        let mut misses: Vec<(String, PathBuf)> = Vec::new();
        if ram_pct > 0 && budget_bytes > 0 {
            if let Ok(mut cache) = frame_cache.lock() {
                cache.reset_for_session(&session_id, duration_secs, budget_bytes);
                for (key, path) in &targets {
                    if let Some((bgra, rimg)) = cache.get(key, slot) {
                        hits.push((key.clone(), bgra, rimg));
                    } else {
                        misses.push((key.clone(), path.clone()));
                    }
                }
            } else {
                misses = targets;
            }
        } else {
            misses = targets;
        }

        if !hits.is_empty() {
            for (key, bgra, rimg) in hits {
                self.playground_ui.output_images.insert(key.clone(), rimg);
                self.playground_ui.decoded_bgra.insert(key, bgra);
            }
            if misses.is_empty() {
                self.playground_ui.recompute_derived_images();
                cx.notify();
                return;
            }
        }

        let decoders = self.playground_ui.decoders.clone();
        let backend = self.backend.clone();
        let cache_on_decode = ram_pct > 0 && budget_bytes > 0;
        let worker_count = misses.len().min(PLAYGROUND_DECODE_WORKERS).max(1);

        cx.spawn(async move |this, cx| {
            let decoded: Vec<(String, Arc<image::RgbaImage>, Arc<RenderImage>)> = cx
                .background_executor()
                .spawn(async move {
                    if let Ok(mut map) = decoders.lock() {
                        map.retain(|key, _| misses.iter().any(|(wanted, _)| wanted == key));
                    }
                    let queue = Mutex::new(VecDeque::from(misses));
                    let results: Mutex<Vec<(String, Arc<image::RgbaImage>, Arc<RenderImage>)>> =
                        Mutex::new(Vec::new());
                    std::thread::scope(|scope| {
                        for _ in 0..worker_count {
                            let queue = &queue;
                            let results = &results;
                            let decoders = &decoders;
                            let backend = &backend;
                            let frame_cache = &frame_cache;
                            scope.spawn(move || loop {
                                let item = queue.lock().ok().and_then(|mut q| q.pop_front());
                                let Some((key, path)) = item else {
                                    break;
                                };
                                let resolved = backend
                                    .playground
                                    .resolve_playback_path(&path)
                                    .unwrap_or(path);
                                let dec = {
                                    let Ok(mut map) = decoders.lock() else {
                                        continue;
                                    };
                                    map.entry(key.clone())
                                        .or_insert_with(|| {
                                            Arc::new(MpvFrameDecoder::new_playground_pooled(2))
                                        })
                                        .clone()
                                };
                                if let Ok((img, _)) = dec.decode_frame_bgra_keep_open(
                                    &resolved,
                                    secs,
                                    PLAYGROUND_TILE_MAX_WIDTH,
                                ) {
                                    let rimg = render_image_from_bgra(img.clone());
                                    let bgra = Arc::new(img);
                                    if cache_on_decode {
                                        if let Ok(mut cache) = frame_cache.lock() {
                                            let _ = cache.insert_frame(
                                                &key,
                                                slot,
                                                bgra.clone(),
                                                rimg.clone(),
                                            );
                                        }
                                    }
                                    if let Ok(mut out) = results.lock() {
                                        out.push((key, bgra, rimg));
                                    }
                                }
                            });
                        }
                    });
                    results.into_inner().unwrap_or_default()
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.playground_ui.decode_gen != gen {
                    return;
                }
                for (key, bgra, rimg) in decoded {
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
        if let Err(err) = self.save_tab_sync_serialized(&tab) {
            self.set_error(err);
        } else {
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
        cx: &mut Context<Self>,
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

        let pg = &self.playground_ui;
        let ram_pct = pg.frame_cache_ram_pct;
        let mem = pg.system_memory;
        let snap = pg
            .frame_cache
            .lock()
            .map(|c| c.snapshot())
            .unwrap_or_default();
        let effective_budget = if snap.budget_bytes > 0 {
            snap.budget_bytes
        } else {
            compute_frame_cache_budget_bytes(ram_pct, mem)
        };
        let fill_ratio = if effective_budget > 0 {
            (snap.used_bytes as f32 / effective_budget as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let (status_label, status_color) = if ram_pct == 0 {
            ("Off", Palette::muted())
        } else if pg.preloading {
            ("Caching…", Palette::accent_text())
        } else if snap.budget_capped {
            ("Budget Cap", Palette::accent_text())
        } else if snap.frame_count > 0 {
            ("Cached", Palette::ok())
        } else {
            ("Idle", Palette::muted())
        };
        let can_clear_ram = snap.used_bytes > 0 || pg.preloading;
        let usage_text = if ram_pct == 0 {
            "Frame cache disabled — frames decode on demand across parallel workers.".to_string()
        } else if effective_budget > 0 {
            format!(
                "{} / {} ({} frames across {} tiles)",
                format_bytes(snap.used_bytes),
                format_bytes(effective_budget),
                snap.frame_count,
                snap.tile_count,
            )
        } else {
            "No available RAM budget detected.".to_string()
        };
        let detail_text = if mem.total_bytes > 0 {
            if snap.total_slots_per_tile > 0 && ram_pct > 0 {
                format!(
                    "System RAM: {} total, {} available · {} slots/clip @ 8 fps",
                    format_bytes(mem.total_bytes),
                    format_bytes(mem.available_bytes),
                    snap.total_slots_per_tile,
                )
            } else {
                format!(
                    "System RAM: {} total, {} available · capped by free RAM",
                    format_bytes(mem.total_bytes),
                    format_bytes(mem.available_bytes),
                )
            }
        } else {
            "Bounded by available system memory.".to_string()
        };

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
                            "Compare presets or parameterize encoder settings on short samples from selected clips ({variant_count} variants per clip)."
                        )),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::muted())
                        .child("Use Play All to step all gallery outputs or live deltas simultaneously, drag the progress bar to scrub every tile together, and Pin A / Pin B for 2-video comparison."),
                ),
        )
        .child(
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
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child(lucide_icon(
                                    IconName::Layers,
                                    13.0,
                                    Palette::accent_text(),
                                ))
                                .child("Frame Cache (RAM)"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(status_color)
                                .child(status_label),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(4.0))
                        .children(FRAME_CACHE_RAM_PRESETS.iter().map(|&(pct, label)| {
                            let active = ram_pct == pct;
                            choice_pill(
                                SharedString::from(format!("pg-ram-pct-{pct}")),
                                label,
                                active,
                                cx.listener(move |app, _, _, cx| {
                                    app.playground_set_frame_cache_ram_pct(pct, cx);
                                }),
                            )
                        })),
                )
                .when(ram_pct > 0, |card| {
                    card.child(
                        div()
                            .w_full()
                            .h(px(5.0))
                            .rounded(px(3.0))
                            .bg(Palette::canvas())
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(fill_ratio))
                                    .bg(Palette::accent()),
                            ),
                    )
                })
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::text())
                        .child(usage_text),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::muted())
                        .child(detail_text),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .child(
                            div()
                                .id("pg-clear-ram-cache")
                                .px(px(8.0))
                                .py(px(4.0))
                                .rounded(px(6.0))
                                .border_1()
                                .border_color(Palette::border())
                                .bg(Palette::surface_elevated())
                                .text_xs()
                                .text_color(if can_clear_ram {
                                    Palette::text()
                                } else {
                                    Palette::muted()
                                })
                                .when(can_clear_ram, |btn| {
                                    btn.cursor_pointer()
                                        .hover(|s| s.bg(Palette::hover_bg()))
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.playground_clear_ram_cache(cx);
                                        }))
                                })
                                .when(!can_clear_ram, |btn| btn.opacity(0.5))
                                .child("Clear RAM"),
                        ),
                ),
        )
    }

    pub(in crate::ui) fn render_playground_workspace(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let pg = &self.playground_ui;
        let sess = pg.session.as_ref();
        let is_running = pg.busy();
        let can_clear_cache = sess.is_some() && !is_running;
        let named_presets: &[NamedPreset] = self
            .meta
            .as_ref()
            .map(|m| m.named_presets.as_slice())
            .unwrap_or(&[]);
        let planned_count = pg.planned_count(named_presets);
        let per_clip_error = pg.validate(named_presets, 1).err();
        let batch_error = validate_playground_size(planned_count, pg.source_paths.len()).err();
        let can_run = !pg.source_path.is_empty() && per_clip_error.is_none() && !is_running;
        let can_run_all = can_run && batch_error.is_none();
        let selection_error = per_clip_error.or(batch_error);
        let output_count = planned_count.saturating_mul(pg.source_paths.len());
        let ready_variants = sess
            .map(|s| {
                let (start, end, _) = playground_result_page(pg.result_page, s.variants.len());
                s.variants[start..end]
                    .iter()
                    .filter(|v| v.status == PlaygroundVariantStatus::Ready)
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
                                                        .debug_selector(|| "pg-pick-list-btn".into())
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
                                                        .on_click(cx.listener(|this, _, window, cx| {
                                                            this.playground_open_picker(window, cx);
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
                                                            this.playground_save_config();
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
                                                            this.playground_save_config();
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
                                                                this.playground_save_config();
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
                                                            .id(SharedString::from(format!("pg-clip-sel-{i}")))
                                                            .debug_selector(|| format!("pg-clip-sel-{i}"))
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
                                                            .when(!is_running, |el| el.cursor_pointer())
                                                            .when(is_running, |el| el.opacity(0.45))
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
                                            .child(seg_option(
                                                "pg-mode-presets",
                                                "Presets Shootout",
                                                pg.run_mode == PlaygroundRunMode::Presets,
                                                false,
                                                cx.listener(|this, _, _, cx| {
                                                    this.playground_ui.run_mode =
                                                        PlaygroundRunMode::Presets;
                                                    this.playground_save_config();
                                                    cx.notify();
                                                }),
                                            ))
                                            .child(seg_option(
                                                "pg-mode-matrix",
                                                "Parameterize",
                                                pg.run_mode == PlaygroundRunMode::Matrix,
                                                false,
                                                cx.listener(|this, _, _, cx| {
                                                    this.playground_ui.run_mode =
                                                        PlaygroundRunMode::Matrix;
                                                    this.playground_save_config();
                                                    cx.notify();
                                                }),
                                            )),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.0))
                                            .flex_wrap()
                                            .child(
                                                    div()
                                                        .id("pg-clear-cache")
                                                        .px(px(9.0))
                                                        .py(px(5.0))
                                                        .rounded(px(7.0))
                                                        .when(sess.is_some() && !is_running, |b| b.cursor_pointer())
                                                        .when(sess.is_none() || is_running, |b| b.opacity(0.45))
                                                        .bg(Palette::surface_elevated())
                                                        .border_1()
                                                        .border_color(Palette::border())
                                                        .when(can_clear_cache, |b| b.hover(|s| s.bg(Palette::hover_bg())))
                                                        .text_xs()
                                                        .text_color(Palette::muted())
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            if can_clear_cache {
                                                                this.playground_clear_cache(cx);
                                                            }
                                                        }))
                                                        .child("Clear Cache"),
                                            )
                                            .child(
                                                    div()
                                                        .id("pg-stop-run")
                                                        .debug_selector(|| "pg-stop-run".into())
                                                        .px(px(12.0))
                                                        .py(px(5.0))
                                                        .rounded(px(7.0))
                                                        .when(is_running && !pg.stop_requested, |b| b.cursor_pointer())
                                                        .when(!is_running || pg.stop_requested, |b| b.opacity(0.45))
                                                        .bg(if is_running && !pg.stop_requested { Palette::danger_soft() } else { Palette::surface_elevated() })
                                                        .border_1()
                                                        .border_color(if is_running && !pg.stop_requested { Palette::danger() } else { Palette::border() })
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(if is_running && !pg.stop_requested { Palette::danger() } else { Palette::muted() })
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            if this.playground_ui.busy() && !this.playground_ui.stop_requested {
                                                                this.playground_cancel_run(cx);
                                                            }
                                                        }))
                                                        .child("Stop Run"),
                                            )
                                            .when(source_clips_count > 1, |d| {
                                                d.child(
                                                    div()
                                                        .id("pg-run-all-clips")
                                                        .debug_selector(|| "pg-run-all-clips".into())
                                                        .px(px(10.0))
                                                        .py(px(5.0))
                                                        .rounded(px(7.0))
                                                        .when(can_run_all, |b| b.cursor_pointer())
                                                        .when(!can_run_all, |b| b.opacity(0.45))
                                                        .bg(Palette::surface_elevated())
                                                        .border_1()
                                                        .border_color(Palette::border_strong())
                                                        .when(can_run_all, |b| b.hover(|s| s.bg(Palette::hover_bg())))
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(Palette::text())
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            if can_run_all {
                                                                this.playground_start_run_all(cx);
                                                            }
                                                        }))
                                                        .child(format!(
                                                            "Run All Clips ({source_clips_count})"
                                                        )),
                                                )
                                            })
                                            .child(
                                                    div()
                                                        .id("pg-start-run")
                                                        .debug_selector(|| "pg-start-run".into())
                                                        .px(px(12.0))
                                                        .py(px(5.0))
                                                        .rounded(px(7.0))
                                                        .when(can_run, |b| b.cursor_pointer())
                                                        .when(!can_run, |b| b.opacity(0.45))
                                                        .bg(if can_run { Palette::accent() } else { Palette::surface_elevated() })
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(if can_run { Palette::accent_fg() } else { Palette::muted() })
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            if can_run {
                                                                this.playground_start_run(cx);
                                                            }
                                                        }))
                                                        .child(format!(
                                                            "Run Playground ({planned_count})"
                                                        )),
                                            ),
                                    ),
                            )
                            .child(div().text_xs().text_color(Palette::muted())
                                .child(format!("{planned_count} variants × {source_clips_count} clips = {output_count} outputs")))
                            .when_some(selection_error, |el, reason| el.child(div().text_xs().text_color(Palette::danger()).child(reason)))
                            // Mode-Specific Controls: Presets or parameter sweep
                            .when(pg.run_mode == PlaygroundRunMode::Presets, |d| {
                                d.child(self.render_playground_presets_panel(named_presets, cx))
                            })
                            .when(pg.run_mode == PlaygroundRunMode::Matrix, |d| {
                                d.child(self.render_playground_sweep_controls(cx))
                            }),
                    )
                    // 1b. Global Active Run Progress Banner
                    .when(is_running || !pg.run_all_queue.is_empty(), |d| {
                        let active_sess = pg.latest_session.as_ref().or(sess);
                        let completed = active_sess.map(|s| s.completed_count).unwrap_or(0);
                        let total = active_sess.map(|s| s.total_count).unwrap_or(0);
                        let remaining = total.saturating_sub(completed);
                        let enc_partial = active_sess
                            .and_then(|s| {
                                s.variants
                                    .iter()
                                    .find(|v| v.status == PlaygroundVariantStatus::Encoding)
                                    .and_then(|v| v.progress_pct)
                            })
                            .unwrap_or(0.0)
                            .clamp(0.0, 100.0)
                            / 100.0;
                        let global_pct = if total > 0 {
                            (((completed as f64 + enc_partial) / total as f64) * 100.0)
                                .clamp(0.0, 100.0)
                        } else {
                            0.0
                        };
                        let src_name = active_sess
                            .map(|s| s.source_name.as_str())
                            .unwrap_or("Playground");
                        let status_msg = active_sess
                            .map(|s| s.status_message.as_str())
                            .unwrap_or("Encoding…");
                        let queued_clips = pg.run_all_queue.len();
                        let clips_suffix = if queued_clips > 0 {
                            format!(
                                " · +{queued_clips} {} queued",
                                if queued_clips == 1 { "clip" } else { "clips" }
                            )
                        } else {
                            String::new()
                        };
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.0))
                                .p(px(10.0))
                                .rounded(px(10.0))
                                .bg(Palette::surface())
                                .border_1()
                                .border_color(Palette::accent_border())
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.0))
                                        .text_xs()
                                        .child(
                                            div()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::text())
                                                .truncate()
                                                .child(format!("{src_name} · {status_msg}")),
                                        )
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .text_color(Palette::muted())
                                                .child(format!(
                                                    "{completed}/{total} done · {remaining} left{clips_suffix} ({global_pct:.0}%)"
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .h(px(6.0))
                                        .rounded_full()
                                        .bg(Palette::canvas())
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .h_full()
                                                .w(relative(
                                                    ((global_pct / 100.0).clamp(0.03, 1.0)) as f32,
                                                ))
                                                .bg(Palette::accent())
                                                .rounded_full(),
                                        ),
                                ),
                        )
                    })
                    // 2. Shared Master Transport Bar (Play All, Step, Drag-to-Seek Progress Bar, Loop, Outputs/Delta)
                    .when(sess.is_some() && ready_variants > 0, |d| {
                        d.child(self.render_playground_transport_bar(cx))
                    })
                    // 3. Two-Video Compare Panel (when Pin A & Pin B are active)
                    .when(pg.pin_a.is_some() && pg.pin_b.is_some(), |d| {
                        d.child(self.render_playground_compare_panel(cx))
                    })
                    // 4. Space Saved & File Size Chart (when >= 1 variant is ready)
                    .when_some(
                        sess.and_then(|s| self.render_playground_savings_chart(s, cx)),
                        |d, chart| d.child(chart),
                    )
                    // 4b. Collapsible Tradeoff Frontier Scatter Plot (when >= 2 variants ready)
                    .when_some(
                        sess.and_then(|s| self.render_playground_tradeoff_chart(s, cx)),
                        |d, chart| d.child(chart),
                    )
                    // 5. Gallery Grid (Original + Encoded Variants)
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
                                        .child("Pick videos, choose presets or parameters, and run this clip or all selected clips."),
                                ),
                        )
                    })
                    .overflow_y_scrollbar(),
            )
    }

    fn render_playground_sweep_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let pg = &self.playground_ui;
        let mut bases = vec![(
            "default".to_owned(),
            "Custom".to_owned(),
            EncodeRecipe::archive_balanced_default(),
        )];
        bases.extend(
            BUILTIN_PRESETS
                .iter()
                .map(|p| (p.id.to_owned(), p.label.to_owned(), p.recipe())),
        );
        if let Some(meta) = &self.meta {
            for np in &meta.named_presets {
                if np.recipe.family != crate::models::PresetFamily::Remux {
                    bases.push((
                        format!("named-{}", np.id),
                        format!("Preset: {}", np.name),
                        np.recipe.clone(),
                    ));
                }
            }
            for profile in &meta.profiles {
                if profile.recipe.family != crate::models::PresetFamily::Remux {
                    bases.push((
                        format!("profile-{}", profile.id),
                        format!("Profile: {}", profile.name),
                        profile.recipe.clone(),
                    ));
                }
            }
        }
        let group = || {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(4.))
                .text_xs()
                .min_w_0()
        };
        let render_setting = |codec: VideoCodec, kind: PlaygroundAxisKind, cx: &mut Context<Self>| {
            let draft = pg.draft_for(codec, kind);
            let mut choices: Vec<_> = axis_choices(kind, codec)
                .iter()
                .map(|&(value, label)| (value.to_owned(), label.to_owned()))
                .collect();
            if !draft.parameterized && !choices.iter().any(|(value, _)| value == &draft.fixed) {
                choices.insert(0, (draft.fixed.clone(), draft.fixed.clone()));
            }
            let is_param = draft.parameterized;
            let value_count = draft.values.len();
            let count_label = || {
                let label = if value_count == 1 { "value" } else { "values" };
                div().text_color(Palette::muted()).child(format!("{value_count} {label}"))
            };
            let mode_group = group().w(px(153.0)).flex_shrink_0().children(
                [(false, "Fixed"), (true, "Parameterized")].into_iter().map(|(mode, label)| {
                    choice_pill(
                        SharedString::from(format!(
                            "pg-setting-{}-{kind:?}-{label}",
                            codec.short_tag()
                        )),
                        label,
                        is_param == mode,
                        cx.listener(move |this, _, _, cx| {
                            this.playground_ui
                                .edit_matrix_draft(codec, kind, |state| state.parameterized = mode);
                            this.playground_save_config();
                            cx.notify();
                        }),
                    )
                }),
            );

            let right_col = if kind == PlaygroundAxisKind::Crf {
                let (min, max) = codec.playground_crf_range();
                let idx = codec_quality_index(codec);
                let input = &pg.quality_inputs[idx][usize::from(is_param)];
                let (strip_start, strip_end, lead_cols, band_spans, trail_cols): (
                    u32,
                    u32,
                    u32,
                    [(u32, u32, u32, u32, &'static str); 3],
                    u32,
                ) = if codec == VideoCodec::Hevc {
                    (
                        14,
                        33,
                        2,
                        [
                            (3, 16, 18, 17, "Archival"),
                            (4, 19, 22, 20, "Normal video"),
                            (6, 23, 28, 24, "Max saving"),
                        ],
                        5,
                    )
                } else {
                    (
                        18,
                        37,
                        2,
                        [
                            (5, 20, 24, 22, "Archival"),
                            (5, 25, 29, 27, "Normal video"),
                            (7, 30, 36, 32, "Max saving"),
                        ],
                        1,
                    )
                };
                let hint = if is_param {
                    format!("{min}–{max} · Comma-separated or click numbers below")
                } else {
                    format!("{min}–{max} · Lower generally means higher quality")
                };
                let input_row = group()
                    .child(div().w(px(if is_param { 150.0 } else { 66.0 })).child(Input::new(input)))
                    .when(is_param, |row| row.child(count_label()))
                    .child(div().text_color(Palette::muted()).child(hint));
                let number_strip = div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .w_full()
                    .children((strip_start..=strip_end).map(|n| {
                        let val = n.to_string();
                        let active = if is_param {
                            draft.values.contains(&val)
                        } else {
                            draft.fixed == val
                        };
                        div()
                            .id(SharedString::from(format!(
                                "pg-crf-num-{}-{n}",
                                codec.short_tag()
                            )))
                            .flex_1()
                            .h(px(22.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.0))
                            .border_1()
                            .border_color(if active {
                                Palette::accent()
                            } else {
                                Palette::border()
                            })
                            .bg(if active {
                                Palette::accent()
                            } else {
                                Palette::surface_elevated()
                            })
                            .text_color(if active {
                                Palette::accent_fg()
                            } else {
                                Palette::text()
                            })
                            .text_xs()
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let sweep = this
                                    .playground_ui
                                    .draft_for(codec, kind)
                                    .parameterized;
                                let raw = if sweep {
                                    let mut values = this
                                        .playground_ui
                                        .draft_for(codec, kind)
                                        .values;
                                    if let Some(pos) =
                                        values.iter().position(|entry| entry == &val)
                                    {
                                        values.remove(pos);
                                    } else {
                                        values.push(val.clone());
                                        values.sort_by_key(|v| {
                                            v.parse::<i32>().unwrap_or(i32::MAX)
                                        });
                                    }
                                    values.join(", ")
                                } else {
                                    val.clone()
                                };
                                let input = &this.playground_ui.quality_inputs
                                    [codec_quality_index(codec)][usize::from(sweep)];
                                input.update(cx, |state, cx| {
                                    state.set_value(raw.clone(), window, cx)
                                });
                                this.playground_ui.update_quality_draft(codec, sweep, raw);
                                this.playground_save_config();
                                cx.notify();
                            }))
                            .child(format!("{n}"))
                    }));
                let mut markers_row = div().flex().items_stretch().w_full().gap(px(2.0));
                if lead_cols > 0 {
                    markers_row = markers_row.child(div().w(relative(lead_cols as f32 / 20.0)));
                }
                markers_row = markers_row.children(band_spans.into_iter().enumerate().map(
                    |(index, (span, low, high, rep, label))| {
                        let value = rep.to_string();
                        let active = if is_param {
                            draft.values.contains(&value)
                        } else {
                            draft.fixed == value
                        };
                        let bar_color = match index {
                            0 => Palette::accent(),
                            1 => Palette::ok(),
                            _ => Palette::warn(),
                        };
                        div()
                            .id(SharedString::from(format!(
                                "pg-crf-band-{}-{index}",
                                codec.short_tag()
                            )))
                            .w(relative(span as f32 / 20.0))
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .px(px(3.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .bg(if active {
                                Palette::accent_soft()
                            } else {
                                rgba(0x00000000)
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let sweep = this
                                    .playground_ui
                                    .draft_for(codec, kind)
                                    .parameterized;
                                let raw = if sweep {
                                    let mut values = this
                                        .playground_ui
                                        .draft_for(codec, kind)
                                        .values;
                                    if let Some(pos) =
                                        values.iter().position(|entry| entry == &value)
                                    {
                                        values.remove(pos);
                                    } else {
                                        values.push(value.clone());
                                        values.sort_by_key(|v| {
                                            v.parse::<i32>().unwrap_or(i32::MAX)
                                        });
                                    }
                                    values.join(", ")
                                } else {
                                    value.clone()
                                };
                                let input = &this.playground_ui.quality_inputs
                                    [codec_quality_index(codec)][usize::from(sweep)];
                                input.update(cx, |state, cx| {
                                    state.set_value(raw.clone(), window, cx)
                                });
                                this.playground_ui.update_quality_draft(codec, sweep, raw);
                                this.playground_save_config();
                                cx.notify();
                            }))
                            .child(div().h(px(3.0)).w_full().rounded(px(2.0)).bg(bar_color))
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if active {
                                        Palette::text()
                                    } else {
                                        Palette::muted()
                                    })
                                    .truncate()
                                    .child(format!("{label} ({low}–{high})")),
                            )
                    },
                ));
                if trail_cols > 0 {
                    markers_row = markers_row.child(div().w(relative(trail_cols as f32 / 20.0)));
                }
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .flex_1()
                    .min_w_0()
                    .child(input_row)
                    .child(number_strip)
                    .child(markers_row)
            } else {
                group()
                    .flex_1()
                    .children(choices.into_iter().map(|(value, label)| {
                        let active = if is_param {
                            draft.values.contains(&value)
                        } else {
                            draft.fixed == value
                        };
                        choice_pill(
                            SharedString::from(format!(
                                "pg-setting-{}-{kind:?}-value-{value}",
                                codec.short_tag()
                            )),
                            label,
                            active,
                            cx.listener(move |this, _, _, cx| {
                                this.playground_ui.edit_matrix_draft(codec, kind, |state| {
                                    if state.parameterized {
                                        if let Some(index) =
                                            state.values.iter().position(|item| item == &value)
                                        {
                                            state.values.remove(index);
                                        } else {
                                            state.values.push(value.clone());
                                        }
                                    } else {
                                        state.fixed = value.clone();
                                    }
                                });
                                this.playground_save_config();
                                cx.notify();
                            }),
                        )
                    }))
                    .when(is_param, |row| row.child(count_label()))
            };

            div()
                .flex()
                .items_start()
                .gap(px(6.0))
                .py(px(3.0))
                .border_b_1()
                .border_color(Palette::border())
                .min_w_0()
                .child(
                    div()
                        .w(px(124.0))
                        .flex_shrink_0()
                        .pt(px(3.0))
                        .text_xs()
                        .text_color(Palette::muted())
                        .child(axis_label(kind)),
                )
                .child(mode_group)
                .child(right_col)
        };
        let codec_is_param = pg.codec_parameterized;
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .min_w_0()
            .child(
                group()
                    .child(div().text_color(Palette::muted()).child("Base preset:"))
                    .children(bases.into_iter().map(|(id, label, recipe)| {
                        choice_pill(
                            SharedString::from(format!("pg-base-{id}")),
                            label,
                            pg.base_id == id,
                            cx.listener(move |this, _, window, cx| {
                                this.playground_ui.set_base(id.clone(), recipe.clone(), window, cx);
                                this.playground_save_config();
                                cx.notify();
                            }),
                        )
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(6.0))
                    .py(px(3.0))
                    .border_b_1()
                    .border_color(Palette::border())
                    .min_w_0()
                    .child(
                        div()
                            .w(px(124.0))
                            .flex_shrink_0()
                            .pt(px(3.0))
                            .text_xs()
                            .text_color(Palette::muted())
                            .child("Codec"),
                    )
                    .child(group().w(px(153.0)).flex_shrink_0().children(
                        [(false, "Fixed"), (true, "Parameterized")].into_iter().map(|(state, name)| {
                            choice_pill(
                                SharedString::from(format!("pg-codec-mode-{name}")),
                                name,
                                codec_is_param == state,
                                cx.listener(move |this, _, _, cx| {
                                    this.playground_ui.codec_parameterized = state;
                                    this.playground_save_config();
                                    cx.notify();
                                }),
                            )
                        }),
                    ))
                    .child(
                        group()
                            .flex_1()
                            .children([VideoCodec::Hevc, VideoCodec::Av1].into_iter().map(|codec| {
                                choice_pill(
                                    SharedString::from(format!("pg-codec-{}", codec.short_tag())),
                                    codec.display_name(),
                                    pg.matrix_codecs().contains(&codec),
                                    cx.listener(move |this, _, _, cx| {
                                        let pg = &mut this.playground_ui;
                                        if pg.codec_parameterized {
                                            if pg.sweep_codecs.contains(&codec) {
                                                pg.sweep_codecs.retain(|item| *item != codec);
                                            } else {
                                                pg.sweep_codecs.push(codec);
                                            }
                                        } else {
                                            pg.fixed_codec = codec;
                                        }
                                        this.playground_save_config();
                                        cx.notify();
                                    }),
                                )
                            }))
                            .when(codec_is_param, |row| {
                                let count = pg.sweep_codecs.len();
                                row.child(div().text_color(Palette::muted()).child(format!(
                                    "{count} {}",
                                    if count == 1 { "encoder" } else { "encoders" }
                                )))
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .min_w_0()
                    .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).child("Shared settings"))
                    .children(
                        [PlaygroundAxisKind::Container, PlaygroundAxisKind::TenBit]
                            .into_iter()
                            .map(|kind| render_setting(VideoCodec::Hevc, kind, cx)),
                    ),
            )
            .children(pg.matrix_codecs().iter().map(|&codec| {
                let codec_name = codec.display_name();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .min_w_0()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("{codec_name} settings")),
                    )
                    .children(
                        MATRIX_SETTINGS
                            .iter()
                            .copied()
                            .filter(move |kind| {
                                !shared_matrix_setting(*kind) && axis_supported(*kind, codec, false)
                            })
                            .map(|kind| render_setting(codec, kind, cx)),
                    )
            }))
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
                            .child(if pg.session.as_ref().is_some_and(|s| s.variants.len() > PLAYGROUND_RESULT_PAGE_SIZE) {
                                if pg.playing { "Pause Visible" } else { "Play Visible" }
                            } else if pg.playing {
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
                        is_delta || (pg.pin_a.is_some() && pg.pin_b.is_some()),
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
                    .and_then(|s| {
                        let index = key.strip_prefix("v-")?.parse::<usize>().ok()?;
                        s.variants.get(index).filter(|v| v.id == key)
                    })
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
                                "Side-by-Side + Delta",
                                pg.compare_mode == PlaygroundCompareMode::SideBySide,
                                cx.listener(|this, _, _, cx| {
                                    this.playground_ui.compare_mode =
                                        PlaygroundCompareMode::SideBySide;
                                    this.playground_ui.recompute_derived_images();
                                    cx.notify();
                                }),
                            ))
                            .child(choice_pill(
                                "pg-cmp-wipe",
                                "Wipe + Delta",
                                pg.compare_mode == PlaygroundCompareMode::Wipe,
                                cx.listener(|this, _, _, cx| {
                                    this.playground_ui.compare_mode = PlaygroundCompareMode::Wipe;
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
                let delta_sbs = delta_img.clone();
                let delta_caption = delta_sbs
                    .as_ref()
                    .map(|(_, mae, psnr)| {
                        format!("Δ {:.0}× · MAE {:.2}% · {:.1} dB", pg.delta_gain, mae, psnr)
                    })
                    .unwrap_or_else(|| format!("Δ Delta ({:.0}×)", pg.delta_gain));
                d.child(
                    div()
                        .flex()
                        .gap(px(8.0))
                        .child(
                            div()
                                .relative()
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
                                })
                                .child(
                                    div()
                                        .absolute()
                                        .top(px(6.0))
                                        .left(px(6.0))
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .rounded(px(4.0))
                                        .bg(Palette::compare_a())
                                        .text_size(px(10.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::compare_a_fg())
                                        .child(format!("A: {label_a}")),
                                ),
                        )
                        .child(
                            div()
                                .relative()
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
                                })
                                .child(
                                    div()
                                        .absolute()
                                        .top(px(6.0))
                                        .left(px(6.0))
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .rounded(px(4.0))
                                        .bg(Palette::compare_b())
                                        .text_size(px(10.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::compare_b_fg())
                                        .child(format!("B: {label_b}")),
                                ),
                        )
                        .child(
                            div()
                                .relative()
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
                                .when_some(delta_sbs, |b, (im, _, _)| {
                                    b.child(
                                        img(ImageSource::Render(im))
                                            .size_full()
                                            .object_fit(ObjectFit::Contain),
                                    )
                                })
                                .child(
                                    div()
                                        .absolute()
                                        .top(px(6.0))
                                        .left(px(6.0))
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .rounded(px(4.0))
                                        .bg(rgba(0x581C87CC))
                                        .text_size(px(10.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(0xFFFFFF))
                                        .child(delta_caption),
                                ),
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
                let delta_wipe = delta_img.clone();
                let delta_caption = delta_wipe
                    .as_ref()
                    .map(|(_, mae, psnr)| {
                        format!("Live Δ ({:.0}×) · MAE {:.2}% · {:.1} dB", pg.delta_gain, mae, psnr)
                    })
                    .unwrap_or_else(|| format!("Live Δ ({:.0}×)", pg.delta_gain));
                d.child(
                    div()
                        .flex()
                        .gap(px(8.0))
                        .child(
                            div()
                                .relative()
                                .flex_1()
                                .h(px(250.0))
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
                                        .bg(Palette::compare_a())
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::compare_a_fg())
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
                                        .bg(Palette::compare_b())
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::compare_b_fg())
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
                        .child(
                            div()
                                .relative()
                                .flex_1()
                                .h(px(250.0))
                                .rounded(px(8.0))
                                .overflow_hidden()
                                .bg(Palette::canvas())
                                .border_1()
                                .border_color(Palette::border())
                                .flex()
                                .items_center()
                                .justify_center()
                                .when_some(delta_wipe, |b, (im, _, _)| {
                                    b.child(
                                        img(ImageSource::Render(im))
                                            .size_full()
                                            .object_fit(ObjectFit::Contain),
                                    )
                                })
                                .child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .bottom_0()
                                        .left(relative(ratio as f32))
                                        .w(px(1.5))
                                        .bg(rgba(0xFFFFFFB8)),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .top(px(8.0))
                                        .left(px(8.0))
                                        .px(px(7.0))
                                        .py(px(2.0))
                                        .rounded(px(4.0))
                                        .bg(rgba(0x581C87CC))
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(0xFFFFFF))
                                        .child(delta_caption),
                                ),
                        ),
                )
            })
    }

    fn render_playground_savings_chart(
        &self,
        sess: &PlaygroundSession,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pg = &self.playground_ui;
        let ready: Vec<&media_shack_core::playground::PlaygroundVariant> = sess
            .variants
            .iter()
            .filter(|v| v.status == PlaygroundVariantStatus::Ready && v.size_ratio_pct.is_some())
            .collect();
        if ready.is_empty() {
            return None;
        }
        let min_v = *ready
            .iter()
            .min_by(|a, b| {
                a.size_ratio_pct
                    .unwrap_or(f64::INFINITY)
                    .total_cmp(&b.size_ratio_pct.unwrap_or(f64::INFINITY))
            })?;
        let cur_v = pg
            .pin_b
            .as_deref()
            .and_then(|id| ready.iter().copied().find(|v| v.id == id))
            .or_else(|| {
                pg.pin_a
                    .as_deref()
                    .and_then(|id| ready.iter().copied().find(|v| v.id == id))
            })
            .unwrap_or(ready[0]);
        let min_ratio = min_v.size_ratio_pct.unwrap_or(100.0).max(0.0);
        let min_bar = (min_ratio / 100.0).clamp(0.02, 1.0) as f32;
        let max_saved = 100.0 - min_ratio;
        let cur_ratio = cur_v.size_ratio_pct.unwrap_or(100.0).max(0.0);
        let cur_bar = (cur_ratio / 100.0).clamp(0.02, 1.0) as f32;
        let cur_saved = 100.0 - cur_ratio;
        let cur_size_str = cur_v
            .measured_bytes
            .map(format_bytes)
            .unwrap_or_else(|| "—".into());
        let min_size_str = min_v
            .measured_bytes
            .map(format_bytes)
            .unwrap_or_else(|| "—".into());
        let max_saved_txt = if max_saved >= 0.0 {
            format!("{:.1}% saved", max_saved)
        } else {
            format!("+{:.1}% larger", max_saved.abs())
        };
        let cur_saved_txt = if cur_saved >= 0.0 {
            format!("{:.1}% space saved vs original", cur_saved)
        } else {
            format!("+{:.1}% larger than original", cur_saved.abs())
        };

        let mut rows: Vec<AnyElement> = Vec::with_capacity(ready.len() + 1);
        rows.push(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .px(px(6.0))
                .py(px(3.0))
                .text_xs()
                .child(
                    div()
                        .w(px(165.0))
                        .text_color(Palette::muted())
                        .child("Original"),
                )
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .h(px(14.0))
                        .rounded(px(4.0))
                        .overflow_hidden()
                        .bg(Palette::border().opacity(0.3))
                        .child(
                            div()
                                .h_full()
                                .w_full()
                                .bg(Palette::muted().opacity(0.28)),
                        )
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left(relative(min_bar))
                                .w(px(2.0))
                                .bg(rgb(0x10B981)),
                        ),
                )
                .child(
                    div()
                        .w(px(155.0))
                        .text_right()
                        .text_color(Palette::muted())
                        .child(format!("100% · {}", format_bytes(sess.source_bytes))),
                )
                .into_any_element(),
        );

        for rv in &ready {
            let ratio = rv.size_ratio_pct.unwrap_or(100.0).max(0.0);
            let bar_w = (ratio / 100.0).clamp(0.02, 1.0) as f32;
            let saved = 100.0 - ratio;
            let is_min = rv.id == min_v.id;
            let is_cur = rv.id == cur_v.id;
            let vid = rv.id.clone();
            let sz = rv.measured_bytes.map(format_bytes).unwrap_or_else(|| "—".into());
            let saved_lbl = if saved >= 0.0 {
                format!("(-{:.0}%)", saved)
            } else {
                format!("(+{:.0}%)", saved.abs())
            };
            let fill_color = if ratio >= 100.0 {
                rgba(0xEF444455)
            } else if is_min {
                rgba(0x10B98170)
            } else if is_cur {
                rgba(0x3B82F666)
            } else {
                rgba(0x10B9814D)
            };
            let lbl_text = if is_min && is_cur {
                format!("{} [Max · Cur]", rv.label)
            } else if is_min {
                format!("{} [Max saving]", rv.label)
            } else if is_cur {
                format!("{} [Current]", rv.label)
            } else {
                rv.label.clone()
            };
            rows.push(
                div()
                    .id(SharedString::from(format!("pg-chart-row-{}", rv.id)))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(6.0))
                    .py(px(3.0))
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .when(is_cur, |r| {
                        r.bg(Palette::accent().opacity(0.10))
                            .border_1()
                            .border_color(Palette::accent().opacity(0.45))
                    })
                    .text_xs()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.playground_ui.pin_b = Some(vid.clone());
                        if this.playground_ui.pin_a.is_none() {
                            this.playground_ui.pin_a = Some(ORIGINAL_KEY.to_owned());
                        }
                        this.playground_ui.recompute_derived_images();
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w(px(165.0))
                            .overflow_hidden()
                            .text_color(if is_cur || is_min {
                                Palette::text()
                            } else {
                                Palette::muted()
                            })
                            .font_weight(if is_cur || is_min {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .child(lbl_text),
                    )
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .h(px(14.0))
                            .rounded(px(4.0))
                            .overflow_hidden()
                            .bg(Palette::border().opacity(0.3))
                            .child(div().h_full().w(relative(bar_w)).bg(fill_color))
                            .child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .bottom_0()
                                    .left(relative(min_bar))
                                    .w(px(2.0))
                                    .bg(rgb(0x10B981)),
                            ),
                    )
                    .child(
                        div()
                            .w(px(155.0))
                            .text_right()
                            .text_color(if saved > 0.0 {
                                rgb(0x10B981)
                            } else {
                                rgb(0xEF4444)
                            })
                            .child(format!("{sz} · {ratio:.0}% {saved_lbl}")),
                    )
                    .into_any_element(),
            );
        }

        Some(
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
                        .gap(px(8.0))
                        .text_xs()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::text())
                                        .child("Space Saved & File Size"),
                                )
                                .child(
                                    div()
                                        .text_color(Palette::muted())
                                        .child(format!(
                                            "Max saving: {max_saved_txt} ({})",
                                            min_v.label
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .text_color(rgb(0x10B981))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(format!(
                                            "● Min file size / Max saving: {min_ratio:.0}% ({min_size_str})"
                                        )),
                                )
                                .child(
                                    div()
                                        .text_color(Palette::accent())
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(format!(
                                            "● Current file size: {cur_ratio:.0}% ({cur_size_str})"
                                        )),
                                ),
                        ),
                )
                // Hero background progress bar with Min File Size / Max Saving & Current markers
                .child(
                    div()
                        .relative()
                        .w_full()
                        .h(px(30.0))
                        .rounded(px(8.0))
                        .overflow_hidden()
                        .bg(Palette::canvas())
                        .border_1()
                        .border_color(Palette::border())
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left_0()
                                .w(relative(cur_bar))
                                .bg(if cur_ratio >= 100.0 {
                                    rgba(0xEF444438)
                                } else {
                                    rgba(0x3B82F638)
                                })
                                .border_r_2()
                                .border_color(if cur_ratio >= 100.0 {
                                    rgb(0xEF4444)
                                } else {
                                    rgb(0x3B82F6)
                                }),
                        )
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left(relative(min_bar))
                                .w(px(2.5))
                                .bg(rgb(0x10B981)),
                        )
                        .child(
                            div()
                                .relative()
                                .w_full()
                                .px(px(10.0))
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_xs()
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::text())
                                        .child(format!(
                                            "Current: {} · {cur_size_str} ({cur_ratio:.0}%)",
                                            cur_v.label
                                        )),
                                )
                                .child(
                                    div()
                                        .text_color(if cur_saved >= 0.0 {
                                            rgb(0x10B981)
                                        } else {
                                            rgb(0xEF4444)
                                        })
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(cur_saved_txt),
                                ),
                        ),
                )
                .child(div().flex().flex_col().gap(px(2.0)).children(rows))
                .into_any_element(),
        )
    }

    fn render_playground_tradeoff_chart(
        &self,
        sess: &PlaygroundSession,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pg = &self.playground_ui;
        let ready: Vec<&media_shack_core::playground::PlaygroundVariant> = sess
            .variants
            .iter()
            .filter(|v| v.status == PlaygroundVariantStatus::Ready && v.size_ratio_pct.is_some())
            .collect();
        if ready.len() < 2 {
            return None;
        }

        let is_open = self.settings.ui_settings.playground_tradeoff_open;
        let y_axis = pg.tradeoff_y_axis;

        struct PlotPoint<'a> {
            v: &'a media_shack_core::playground::PlaygroundVariant,
            x: f64,
            y: f64,
            pareto: bool,
        }

        let mut points: Vec<PlotPoint<'_>> = ready
            .iter()
            .filter_map(|&v| {
                let x = v.size_ratio_pct?;
                let y = match y_axis {
                    TradeoffYAxis::EncodeTime => v.elapsed_secs?,
                    TradeoffYAxis::Psnr => {
                        let (_, _, psnr) = pg.delta_images.get(&v.id)?;
                        if psnr.is_finite() {
                            *psnr
                        } else {
                            return None;
                        }
                    }
                    TradeoffYAxis::Crf => v.recipe.crf as f64,
                };
                Some(PlotPoint {
                    v,
                    x,
                    y,
                    pareto: false,
                })
            })
            .collect();

        // Compute Pareto frontier: minimize X (size_ratio_pct); minimize Y for EncodeTime/Crf, maximize Y for Psnr.
        // For Crf, compute frontier per codec since CRF scales differ across codecs.
        let higher_y_better = y_axis == TradeoffYAxis::Psnr;
        for i in 0..points.len() {
            let mut dominated = false;
            for j in 0..points.len() {
                if i == j {
                    continue;
                }
                if y_axis == TradeoffYAxis::Crf && points[i].v.recipe.codec != points[j].v.recipe.codec
                {
                    continue;
                }
                let x_no_worse = points[j].x <= points[i].x + 1e-6;
                let x_strictly_better = points[j].x < points[i].x - 1e-6;
                let (y_no_worse, y_strictly_better) = if higher_y_better {
                    (
                        points[j].y >= points[i].y - 1e-6,
                        points[j].y > points[i].y + 1e-6,
                    )
                } else {
                    (
                        points[j].y <= points[i].y + 1e-6,
                        points[j].y < points[i].y - 1e-6,
                    )
                };
                if x_no_worse && y_no_worse && (x_strictly_better || y_strictly_better) {
                    dominated = true;
                    break;
                }
            }
            points[i].pareto = !dominated;
        }

        let pareto_count = points.iter().filter(|p| p.pareto).count();

        let (x_min, x_max) = points
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
                (lo.min(p.x), hi.max(p.x))
            });
        let (y_min, y_max) = points
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
                (lo.min(p.y), hi.max(p.y))
            });
        let x_span = (x_max - x_min).max(1.0);
        let y_span = (y_max - y_min).max(0.1);

        let y_label = match y_axis {
            TradeoffYAxis::EncodeTime => "Encode time (s, lower is faster)",
            TradeoffYAxis::Psnr => "Frame PSNR (dB, higher is better)",
            TradeoffYAxis::Crf => "CRF (lower is higher quality)",
        };

        let mut card = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(12.0))
            .rounded(px(10.0))
            .bg(Palette::surface())
            .border_1()
            .border_color(Palette::border())
            .text_xs()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id("pg-tradeoff-toggle")
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings.ui_settings.playground_tradeoff_open =
                                    !this.settings.ui_settings.playground_tradeoff_open;
                                this.persist_settings();
                                cx.notify();
                            }))
                            .child(lucide_icon(
                                if is_open {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronRight
                                },
                                13.0,
                                Palette::muted(),
                            ))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child("Tradeoff Frontier"),
                            )
                            .child(
                                div()
                                    .text_color(Palette::muted())
                                    .child(format!(
                                        "{} variants · {} Pareto-optimal",
                                        points.len(),
                                        pareto_count
                                    )),
                            ),
                    )
                    .when(is_open, |d| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .child(choice_pill(
                                    "pg-tf-axis-time",
                                    "Encode time",
                                    y_axis == TradeoffYAxis::EncodeTime,
                                    cx.listener(|this, _, _, cx| {
                                        this.playground_ui.tradeoff_y_axis =
                                            TradeoffYAxis::EncodeTime;
                                        cx.notify();
                                    }),
                                ))
                                .child(choice_pill(
                                    "pg-tf-axis-psnr",
                                    "Frame PSNR",
                                    y_axis == TradeoffYAxis::Psnr,
                                    cx.listener(|this, _, _, cx| {
                                        this.playground_ui.tradeoff_y_axis = TradeoffYAxis::Psnr;
                                        cx.notify();
                                    }),
                                ))
                                .child(choice_pill(
                                    "pg-tf-axis-crf",
                                    "CRF",
                                    y_axis == TradeoffYAxis::Crf,
                                    cx.listener(|this, _, _, cx| {
                                        this.playground_ui.tradeoff_y_axis = TradeoffYAxis::Crf;
                                        cx.notify();
                                    }),
                                )),
                        )
                    }),
            );

        if is_open {
            if points.is_empty() {
                card = card.child(
                    div()
                        .py(px(14.0))
                        .text_color(Palette::muted())
                        .child("No frame PSNR measurements yet — seek or decode a frame to populate PSNR."),
                );
            } else {
                let plot_area = div()
                    .relative()
                    .w_full()
                    .h(px(180.0))
                    .rounded(px(8.0))
                    .bg(Palette::canvas())
                    .border_1()
                    .border_color(Palette::border())
                    .overflow_hidden()
                    // Subtle horizontal gridlines
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .top(relative(0.25))
                            .h(px(1.0))
                            .bg(Palette::border()),
                    )
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .top(relative(0.5))
                            .h(px(1.0))
                            .bg(Palette::border()),
                    )
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .top(relative(0.75))
                            .h(px(1.0))
                            .bg(Palette::border()),
                    )
                    // Axis range readouts
                    .child(
                        div()
                            .absolute()
                            .top(px(4.0))
                            .left(px(6.0))
                            .text_size(px(10.0))
                            .text_color(Palette::muted())
                            .child(format!("{:.1}", y_max)),
                    )
                    .child(
                        div()
                            .absolute()
                            .bottom(px(4.0))
                            .left(px(6.0))
                            .text_size(px(10.0))
                            .text_color(Palette::muted())
                            .child(format!("{:.1} · X: {:.0}%", y_min, x_min)),
                    )
                    .child(
                        div()
                            .absolute()
                            .bottom(px(4.0))
                            .right(px(6.0))
                            .text_size(px(10.0))
                            .text_color(Palette::muted())
                            .child(format!("{:.0}% of orig", x_max)),
                    )
                    // Scatter points
                    .children(points.iter().enumerate().map(|(pi, pt)| {
                        let norm_x = ((pt.x - x_min) / x_span).clamp(0.0, 1.0);
                        let norm_y = ((pt.y - y_min) / y_span).clamp(0.0, 1.0);
                        let left_frac = (0.06 + norm_x * 0.88) as f32;
                        let top_frac = (0.86 - norm_y * 0.74) as f32;
                        let vid = pt.v.id.clone();
                        let is_a = pg.pin_a.as_deref() == Some(pt.v.id.as_str());
                        let is_b = pg.pin_b.as_deref() == Some(pt.v.id.as_str());
                        let dot_color = if is_a {
                            Palette::compare_a()
                        } else if is_b {
                            Palette::compare_b()
                        } else if pt.pareto {
                            Palette::ok()
                        } else {
                            Palette::accent()
                        };
                        let ring_color = if is_a {
                            Palette::compare_a()
                        } else if is_b {
                            Palette::compare_b()
                        } else if pt.pareto {
                            Palette::ok()
                        } else {
                            Palette::border()
                        };
                        let short_lbl = pt.v.label.clone();

                        div()
                            .id(SharedString::from(format!("pg-tf-pt-{pi}")))
                            .absolute()
                            .left(relative(left_frac))
                            .top(relative(top_frac))
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                                if ev.modifiers().shift {
                                    this.playground_ui.pin_a = Some(vid.clone());
                                } else {
                                    if this.playground_ui.pin_a.is_none() {
                                        this.playground_ui.pin_a = Some(ORIGINAL_KEY.to_string());
                                    }
                                    this.playground_ui.pin_b = Some(vid.clone());
                                }
                                this.playground_ui.recompute_derived_images();
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .w(if is_a || is_b || pt.pareto {
                                        px(12.0)
                                    } else {
                                        px(9.0)
                                    })
                                    .h(if is_a || is_b || pt.pareto {
                                        px(12.0)
                                    } else {
                                        px(9.0)
                                    })
                                    .rounded_full()
                                    .bg(dot_color)
                                    .border_2()
                                    .border_color(ring_color),
                            )
                            .when(is_a || is_b || pt.pareto, |d| {
                                d.child(
                                    div()
                                        .px(px(4.0))
                                        .py(px(1.0))
                                        .rounded(px(3.0))
                                        .bg(Palette::surface())
                                        .border_1()
                                        .border_color(ring_color)
                                        .text_size(px(9.5))
                                        .text_color(Palette::text())
                                        .child(if is_a {
                                            format!("A · {short_lbl}")
                                        } else if is_b {
                                            format!("B · {short_lbl}")
                                        } else {
                                            short_lbl
                                        }),
                                )
                            })
                    }));

                card = card.child(plot_area).child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(8.0))
                        .text_size(px(10.5))
                        .text_color(Palette::muted())
                        .child(format!("X: Output % of original  ·  Y: {y_label}"))
                        .child("Click dot to pin B · Shift+Click to pin A · Green = Pareto frontier"),
                );
            }
        }

        Some(card.into_any_element())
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
        let min_size_info: Option<(&str, f32)> = sess
            .variants
            .iter()
            .filter(|v| v.status == PlaygroundVariantStatus::Ready && v.size_ratio_pct.is_some())
            .min_by(|a, b| {
                a.size_ratio_pct
                    .unwrap_or(f64::INFINITY)
                    .total_cmp(&b.size_ratio_pct.unwrap_or(f64::INFINITY))
            })
            .map(|v| {
                (
                    v.id.as_str(),
                    (v.size_ratio_pct.unwrap_or(100.0).max(0.0) / 100.0).clamp(0.02, 1.0) as f32,
                )
            });

        // Build card list: Original first, then each variant
        let (start, end, pages) = playground_result_page(pg.result_page, sess.variants.len());
        let mut cards: Vec<AnyElement> = Vec::with_capacity(end - start + 1);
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

        for v in &sess.variants[start..end] {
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

            let enc_pct = v.progress_pct.map(|p| p.clamp(0.0, 100.0));
            let status_txt = match v.status {
                PlaygroundVariantStatus::Queued => "Queued".to_string(),
                PlaygroundVariantStatus::Encoding => match enc_pct {
                    Some(p) => format!("Encoding {p:.0}%"),
                    None => "Encoding…".to_string(),
                },
                PlaygroundVariantStatus::Ready => "Ready".to_string(),
                PlaygroundVariantStatus::Failed => "Failed".to_string(),
                PlaygroundVariantStatus::Canceled => "Canceled".to_string(),
            };

            let metrics_line = if v.status == PlaygroundVariantStatus::Ready {
                let sz = v
                    .measured_bytes
                    .map(format_bytes)
                    .unwrap_or_else(|| "—".into());
                let pct = v
                    .size_ratio_pct
                    .map(|p| {
                        let saved = 100.0 - p;
                        if saved >= 0.0 {
                            format!("{p:.0}% · -{saved:.0}% saved")
                        } else {
                            format!("{p:.0}% · +{:.0}%", saved.abs())
                        }
                    })
                    .unwrap_or_else(|| "—".into());
                let br = v
                    .bitrate_kbps
                    .map(|k| format!("{k:.0} kbps"))
                    .unwrap_or_else(|| "—".into());
                let enc = v
                    .elapsed_secs
                    .map(|s| format!("{s:.1}s"))
                    .unwrap_or_else(|| "—".into());
                let max_tag = if min_size_info.map(|(id, _)| id == v.id).unwrap_or(false) {
                    " · Max saving"
                } else {
                    ""
                };
                format!("{sz} ({pct}{max_tag}) · {br} · {enc}")
            } else if let Some(ref err) = v.error {
                err.clone()
            } else {
                status_txt.clone()
            };
            let ready_size_bar: Option<(f32, bool, bool)> = if v.status == PlaygroundVariantStatus::Ready {
                v.size_ratio_pct.map(|ratio| {
                    let r = ratio.max(0.0);
                    let w = (r / 100.0).clamp(0.02, 1.0) as f32;
                    let is_min = min_size_info.map(|(id, _)| id == v.id).unwrap_or(false);
                    (w, r >= 100.0, is_min)
                })
            } else {
                None
            };

            cards.push(
                div()
                    .relative()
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
                    .when(v.status == PlaygroundVariantStatus::Encoding, |card| {
                        let fill_ratio = (enc_pct.unwrap_or(4.0) / 100.0).clamp(0.04, 1.0) as f32;
                        card.child(
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left_0()
                                .w(relative(fill_ratio))
                                .bg(Palette::accent().opacity(0.16))
                                .border_r_2()
                                .border_color(Palette::accent().opacity(0.45)),
                        )
                    })
                    .when_some(ready_size_bar, |card, (w, is_larger, is_min)| {
                        let fill_bg = if is_larger {
                            rgba(0xEF44441C)
                        } else if is_min {
                            rgba(0x10B98128)
                        } else {
                            rgba(0x10B9811B)
                        };
                        let edge_col = if is_larger {
                            rgba(0xEF444475)
                        } else if is_min {
                            rgb(0x059669)
                        } else {
                            rgba(0x10B98170)
                        };
                        card.child(
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left_0()
                                .w(relative(w))
                                .bg(fill_bg)
                                .border_r_2()
                                .border_color(edge_col),
                        )
                        .when_some(min_size_info, |c2, (_, min_bar)| {
                            c2.child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .bottom_0()
                                    .left(relative(min_bar))
                                    .w(px(1.5))
                                    .bg(rgba(0x10B981B0)),
                            )
                        })
                    })
                    .child(
                        div()
                            .w_full()
                            .h(px(158.0))
                            .bg(if v.status == PlaygroundVariantStatus::Encoding {
                                Palette::canvas().opacity(0.65)
                            } else {
                                Palette::canvas()
                            })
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
                                        .text_color(if v.status == PlaygroundVariantStatus::Encoding {
                                            Palette::accent_text()
                                        } else {
                                            Palette::muted()
                                        })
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

        let page = start / PLAYGROUND_RESULT_PAGE_SIZE;
        div().flex().flex_col().gap(px(8.0))
            .when(pages > 1, |el| el.child(div().flex().items_center().gap(px(8.0))
                .child(choice_pill("pg-results-prev", "Previous", false, cx.listener(move |app,_,_,cx| {
                    if page > 0 { app.playground_ui.result_page = page - 1; app.playground_seek_to(app.playground_ui.current_time,cx); app.playground_start_preload(cx); }
                })))
                .child(format!("Results page {} of {pages}",page+1))
                .child(choice_pill("pg-results-next", "Next", false, cx.listener(move |app,_,_,cx| {
                    if page + 1 < pages { app.playground_ui.result_page = page + 1; app.playground_seek_to(app.playground_ui.current_time,cx); app.playground_start_preload(cx); }
                })))))
            .child(div().flex().flex_wrap().gap(px(10.0)).children(cards))
    }

    fn render_picker_card(
        &self,
        idx: usize,
        row: &crate::db::JobRowSummary,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let sp = row.source_path.clone();
        let selected = self.playground_ui.picker_selected.contains(&sp);
        let already_in = self.playground_ui.source_paths.contains(&sp);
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
            .debug_selector(|| format!("pg-picker-card-{idx}"))
            .flex()
            .flex_col()
            .w(px(195.0))
            .flex_shrink_0()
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
        let rows = self.active_rows().cloned().unwrap_or_default();
        let mut unique = HashSet::new();
        let indices: Vec<usize> = rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| {
                let path = row.source_path.as_str();
                if path.trim().is_empty() || path.starts_with("mock://") || !unique.insert(path) {
                    return None;
                }
                (query.is_empty()
                    || row.filename_ref().to_lowercase().contains(&query)
                    || row.video_codec.to_lowercase().contains(&query))
                .then_some(index)
            })
            .collect();
        let visible_count = indices.len();
        let selected_count = pg.picker_selected.len();
        let existing_count = pg.source_paths.len();

        // The dialog fits three 195px cards at both the minimum and maximum
        // supported widths. Only mount visible lines; never probe or generate
        // thumbnails here. Missing poster cache entries keep their film icon.
        const COLS: usize = 3;
        let grid_rows = rows.clone();
        let indices = std::sync::Arc::new(indices);
        let grid_indices = indices.clone();
        let cards = uniform_list(
            "pg-picker-rows",
            visible_count.div_ceil(COLS),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|line| {
                        let mut strip = div().w_full().h(px(172.)).pb(px(10.)).flex().gap(px(10.));
                        for idx in line * COLS..((line + 1) * COLS).min(visible_count) {
                            let row = &grid_rows[grid_indices[idx]];
                            strip = strip.child(this.render_picker_card(idx, row, cx));
                        }
                        strip
                    })
                    .collect()
            }),
        )
        .track_scroll(&pg.picker_scroll)
        .size_full();

        div()
            .id("pg-picker-backdrop")
            .occlude()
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
                    .debug_selector(|| "pg-picker-modal".into())
                    .w(px(840.0))
                    .h(relative(0.84))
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
                                    for &i in indices.iter() {
                                        this.playground_ui.picker_selected.insert(rows[i].source_path.clone());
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
                    // The scroll viewport (not the whole 76-row content)
                    // owns the remaining height; footer actions stay reachable.
                    .child(
                        div()
                            .id("pg-picker-grid-scroll")
                            .debug_selector(|| "pg-picker-grid-scroll".into())
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .overflow_hidden()
                            .when(visible_count != 0, |d| {
                                d.child(cards)
                                    .child(Scrollbar::new(&pg.picker_scroll).axis(ScrollbarAxis::Vertical))
                            })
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
                            }),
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
                                            .debug_selector(|| "pg-picker-cancel".into())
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
                                            .debug_selector(|| "pg-picker-confirm".into())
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
                                                let mut selection = std::mem::take(&mut this.playground_ui.picker_selected);
                                                let chosen = this.active_rows().into_iter()
                                                    .flat_map(|rows| rows.iter())
                                                    .filter(|row| selection.remove(&row.source_path))
                                                    .map(|row| row.source_path.clone()).collect::<Vec<_>>();
                                                if !selection.is_empty() {
                                                    this.set_error("The video list changed. Pick videos again.");
                                                    this.playground_ui.picker_open = false;
                                                    cx.notify();
                                                    return;
                                                }
                                                this.playground_ui.picker_open = false;
                                                this.playground_add_sources(chosen, true, cx);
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
                self.playground_save_config();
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
                self.playground_save_config();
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
                self.playground_save_config();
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
                                                    this.playground_save_config();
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
                                                this.playground_save_config();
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
