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

// Let the native text engine handle smoothing, hinting and display scaling.
pub fn interface() -> Font {
    static FACE: LazyLock<Font> = LazyLock::new(|| {
        let mut face = font(FAMILY);
        face.features = features(false);
        let cjk = if cfg!(target_os = "macos") {
            ["PingFang SC", "Hiragino Sans", "Apple SD Gothic Neo"]
        } else if cfg!(target_os = "windows") {
            ["Microsoft YaHei UI", "Yu Gothic UI", "Malgun Gothic"]
        } else {
            ["Noto Sans CJK SC", "Noto Sans CJK JP", "Noto Sans CJK KR"]
        };
        face.fallbacks = Some(FontFallbacks::from_fonts(cjk.map(String::from).into()));
        face
    });
    FACE.clone()
}
