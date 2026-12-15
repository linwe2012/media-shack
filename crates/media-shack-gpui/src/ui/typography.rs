//! Offline UI type. Keep the 16px rem grid (GPUI uses it for geometry as well).
use gpui_kit::{font, App, Font, FontFallbacks, FontFeatures, Global};
use std::{borrow::Cow, sync::LazyLock};

pub const FAMILY: &str = "Inter";
pub const BODY: f32 = 14.;
pub const SIDEBAR: f32 = 13.;
pub const SECTION: f32 = 11.;
pub const PROSE_LEADING: f32 = 1.65;
pub const LICENSE: &[u8] = include_bytes!("../../../../ui/public/fonts/inter/LICENSE.txt");

struct Registered;
impl Global for Registered {}

pub fn install(cx: &mut App) {
    if cx.has_global::<Registered>() {
        return;
    }
    let faces: Vec<Cow<'static, [u8]>> = vec![
        Cow::Borrowed(include_bytes!("../../assets/fonts/Inter-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../../assets/fonts/Inter-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../../assets/fonts/Inter-SemiBold.ttf")),
        Cow::Borrowed(include_bytes!("../../assets/fonts/Inter-Bold.ttf")),
    ];
    match cx.text_system().add_fonts(faces) {
        Ok(()) => cx.set_global(Registered),
        Err(err) => eprintln!("Using the system UI font: {err}"),
    }
}

pub fn available(cx: &App) -> bool {
    cx.has_global::<Registered>()
}

fn features(tabular: bool) -> FontFeatures {
    let mut tags: Vec<_> = ["cv02", "cv03", "cv04", "cv11", "ss01"]
        .into_iter()
        .map(|tag| (tag.to_owned(), 1))
        .collect();
    if tabular {
        tags.push(("tnum".into(), 1));
    }
    FontFeatures(tags.into())
}

pub fn numeric() -> FontFeatures {
    static NUMERIC: LazyLock<FontFeatures> = LazyLock::new(|| features(true));
    NUMERIC.clone()
}

const SYSTEM: &str = ".SystemUIFont";
const FONT_CHOICES: [(&str, &str); 4] = [
    ("inter", FAMILY),
    ("system", "System UI"),
    ("arial", "Arial"),
    ("verdana", "Verdana"),
];

pub fn choices() -> &'static [(&'static str, &'static str)] {
    // No font inventory or optional installed face in a private QA window.
    if media_shack_core::ui_test_window::is_active() {
        &FONT_CHOICES[..2]
    } else {
        &FONT_CHOICES
    }
}

struct InterfaceFont(Font);
impl Global for InterfaceFont {}

/// Only resolve a known local family on selection or startup, never during
/// frame rendering. Names (not paths) stay in this process and are not saved.
pub fn select(key: &str, cx: &mut App) -> &'static str {
    let (key, label) = choices()
        .iter()
        .copied()
        .find(|(candidate, _)| *candidate == key)
        .unwrap_or(FONT_CHOICES[0]);
    let fallback = if available(cx) { FAMILY } else { SYSTEM };
    let name = match key {
        "system" => SYSTEM,
        "inter" => fallback,
        _ if cx
            .text_system()
            .all_font_names()
            .iter()
            .any(|f| f.eq_ignore_ascii_case(label)) =>
        {
            label
        }
        _ => fallback,
    };
    cx.set_global(InterfaceFont(face(name)));
    key
}

fn face(name: &'static str) -> Font {
    let mut face = font(name);
    if name == FAMILY {
        face.features = features(false);
    }
    let cjk = if cfg!(target_os = "macos") {
        ["PingFang SC", "Hiragino Sans", "Apple SD Gothic Neo"]
    } else if cfg!(target_os = "windows") {
        ["Microsoft YaHei UI", "Yu Gothic UI", "Malgun Gothic"]
    } else {
        ["Noto Sans CJK SC", "Noto Sans CJK JP", "Noto Sans CJK KR"]
    };
    face.fallbacks = Some(FontFallbacks::from_fonts(cjk.map(String::from).into()));
    face
}

pub fn interface(cx: &App) -> Font {
    cx.try_global::<InterfaceFont>()
        .map(|selected| selected.0.clone())
        .unwrap_or_else(|| face(if available(cx) { FAMILY } else { SYSTEM }))
}
