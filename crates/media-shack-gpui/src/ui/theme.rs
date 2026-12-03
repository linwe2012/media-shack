use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;
use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};

const MODE_DARK: u8 = 0;
const MODE_LIGHT: u8 = 1;
const MODE_HIGH_CONTRAST: u8 = 2;

const MAT_OPAQUE: u8 = 0;
const MAT_BLUR: u8 = 1;
const MAT_LIQUID_GLASS: u8 = 2;
const MAT_MICA: u8 = 3;

const GLASS_REGULAR: u8 = 0;
const GLASS_CLEAR: u8 = 1;

static THEME_MODE: AtomicU8 = AtomicU8::new(MODE_DARK);
static ACCENT_RGB: AtomicU32 = AtomicU32::new(0x5FA78E);
static WINDOW_MATERIAL: AtomicU8 = AtomicU8::new(MAT_OPAQUE);
static GLASS_STYLE: AtomicU8 = AtomicU8::new(GLASS_REGULAR);
static TITLEBAR_TRANSPARENCY: AtomicU8 = AtomicU8::new(65);
static BG_TRANSPARENCY: AtomicU8 = AtomicU8::new(25);

fn with_alpha(rgb24: u32, opacity: f32) -> Rgba {
    let a = (opacity.clamp(0.0, 1.0) * 255.0).round() as u32;
    rgba(((rgb24 & 0x00FF_FFFF) << 8) | (a & 0xFF))
}

/// Live-switchable Media Shack palette (zero restart required).
/// Supports Dark / Light / High Contrast, custom accents, and macOS Classic Blur / Liquid Glass translucency.
pub struct Palette;

impl Palette {
    pub fn sync_gpui_theme(cx: &mut App) {
        let accent: Hsla = Self::accent().into();
        let thumb: Hsla = rgb(0xFFFFFF).into();
        let root_bg: Hsla = if Self::is_translucent() {
            rgba(0x00000000).into()
        } else {
            Self::canvas().into()
        };
        let theme = cx.global_mut::<Theme>();
        theme.colors.background = root_bg;
        theme.colors.slider_bar = accent;
        theme.colors.slider_thumb = thumb;
        theme.colors.primary = accent;
        theme.colors.accent = accent;
    }

    pub fn set_theme_mode(mode: &str, cx: Option<&mut App>) {
        let code = match mode {
            "light" => MODE_LIGHT,
            "high-contrast" => MODE_HIGH_CONTRAST,
            _ => MODE_DARK,
        };
        THEME_MODE.store(code, Ordering::Relaxed);
        if let Some(cx) = cx {
            let kit_mode = if code == MODE_LIGHT {
                ThemeMode::Light
            } else {
                ThemeMode::Dark
            };
            Theme::change(kit_mode, None, cx);
            Self::sync_gpui_theme(cx);
        }
    }

    pub fn set_accent_key(key: &str, cx: Option<&mut App>) {
        let hex = match key {
            "neutral" => 0x71717A,
            "amber" => 0xF59E0B,
            "sage" => 0x5FA78E,
            "#3B82F6" => 0x3B82F6,
            "#8B5CF6" => 0x8B5CF6,
            "#EC4899" => 0xEC4899,
            "#14B8A6" => 0x14B8A6,
            other => u32::from_str_radix(other.trim_start_matches('#'), 16).unwrap_or(0x5FA78E),
        };
        ACCENT_RGB.store(hex & 0x00FF_FFFF, Ordering::Relaxed);
        if let Some(cx) = cx {
            Self::sync_gpui_theme(cx);
        }
    }

    pub fn set_window_material(material: &str, titlebar_transparency: u8, bg_transparency: u8) {
        let code = match material {
            "blur" => MAT_BLUR,
            "mica" => MAT_MICA,
            "liquid_glass" => MAT_LIQUID_GLASS,
            _ => MAT_OPAQUE,
        };
        WINDOW_MATERIAL.store(code, Ordering::Relaxed);
        TITLEBAR_TRANSPARENCY.store(titlebar_transparency.min(100), Ordering::Relaxed);
        BG_TRANSPARENCY.store(bg_transparency.min(100), Ordering::Relaxed);
    }

    pub fn set_glass_style(style: &str) {
        let code = match style {
            "clear" => GLASS_CLEAR,
            _ => GLASS_REGULAR,
        };
        GLASS_STYLE.store(code, Ordering::Relaxed);
    }

    pub fn apply_window_appearance(window: &mut Window, cx: &mut App) {
        // Use GPUI's native WindowBackgroundAppearance::Blurred rather than adding an
        // NSVisualEffectView/NSGlassEffectView subview onto GPUI's contentView (which would
        // composite in front of GPUI's CAMetalLayer and hide the entire UI).
        let appearance = if Self::is_translucent() {
            WindowBackgroundAppearance::Blurred
        } else {
            WindowBackgroundAppearance::Opaque
        };
        window.set_background_appearance(appearance);
        Self::sync_gpui_theme(cx);
    }

    fn mode() -> u8 {
        THEME_MODE.load(Ordering::Relaxed)
    }

    pub fn is_translucent() -> bool {
        WINDOW_MATERIAL.load(Ordering::Relaxed) != MAT_OPAQUE
            && !Self::is_high_contrast()
            && (TITLEBAR_TRANSPARENCY.load(Ordering::Relaxed) > 0
                || BG_TRANSPARENCY.load(Ordering::Relaxed) > 0)
    }

    fn is_body_translucent() -> bool {
        Self::is_translucent() && BG_TRANSPARENCY.load(Ordering::Relaxed) > 0
    }

    fn glass_clear_boost() -> f32 {
        if WINDOW_MATERIAL.load(Ordering::Relaxed) == MAT_LIQUID_GLASS
            && GLASS_STYLE.load(Ordering::Relaxed) == GLASS_CLEAR
        {
            1.15
        } else {
            1.0
        }
    }

    pub fn active_tab_bg() -> Rgba {
        let base = match Self::mode() {
            MODE_LIGHT => 0xFFFFFF,
            MODE_HIGH_CONTRAST => 0x0C0C0E,
            _ => 0x1E1E1E,
        };
        rgb(base)
    }

    pub fn tab_strip() -> Rgba {
        let base = match Self::mode() {
            MODE_LIGHT => 0xE4E2DA,
            MODE_HIGH_CONTRAST => 0x000000,
            _ => 0x101010,
        };
        let tb_pct = TITLEBAR_TRANSPARENCY.load(Ordering::Relaxed);
        if Self::is_translucent() && tb_pct > 0 {
            let t = tb_pct as f32 / 100.0;
            with_alpha(base, (1.0 - t * Self::glass_clear_boost()).clamp(0.0, 1.0))
        } else {
            rgb(base)
        }
    }

    pub fn canvas() -> Rgba {
        let base = match Self::mode() {
            MODE_LIGHT => 0xF4F3EF,
            MODE_HIGH_CONTRAST => 0x000000,
            _ => 0x151515,
        };
        if Self::is_body_translucent() {
            let t = BG_TRANSPARENCY.load(Ordering::Relaxed) as f32 / 100.0;
            with_alpha(base, (1.0 - t * Self::glass_clear_boost()).clamp(0.0, 1.0))
        } else {
            rgb(base)
        }
    }

    pub fn surface() -> Rgba {
        let base = match Self::mode() {
            MODE_LIGHT => 0xFFFFFF,
            MODE_HIGH_CONTRAST => 0x0C0C0E,
            _ => 0x1E1E1E,
        };
        if Self::is_body_translucent() {
            let t = BG_TRANSPARENCY.load(Ordering::Relaxed) as f32 / 100.0;
            with_alpha(base, (1.0 - t * Self::glass_clear_boost()).clamp(0.06, 1.0))
        } else {
            rgb(base)
        }
    }

    pub fn surface_elevated() -> Rgba {
        let base = match Self::mode() {
            MODE_LIGHT => 0xECEAE3,
            MODE_HIGH_CONTRAST => 0x18181B,
            _ => 0x262626,
        };
        if Self::is_body_translucent() {
            let t = BG_TRANSPARENCY.load(Ordering::Relaxed) as f32 / 100.0;
            with_alpha(base, (1.0 - t + 0.12).clamp(0.12, 1.0))
        } else {
            rgb(base)
        }
    }

    pub fn hover_bg() -> Rgba {
        match Self::mode() {
            MODE_LIGHT => rgba(0x0000000D),
            MODE_HIGH_CONTRAST => rgba(0xFFFFFF26),
            _ => rgba(0xFFFFFF12),
        }
    }

    pub fn tab_hover() -> Rgba {
        match Self::mode() {
            MODE_LIGHT => rgba(0x0000000B),
            MODE_HIGH_CONTRAST => rgba(0xFFFFFF20),
            _ => rgba(0xFFFFFF10),
        }
    }

    pub fn seg_track() -> Rgba {
        let base = match Self::mode() {
            MODE_LIGHT => 0xE6E4DD,
            MODE_HIGH_CONTRAST => 0x09090B,
            _ => 0x121213,
        };
        if Self::is_body_translucent() {
            with_alpha(base, 0.55)
        } else {
            rgb(base)
        }
    }

    pub fn seg_active() -> Rgba {
        match Self::mode() {
            MODE_LIGHT => rgb(0xFFFFFF),
            MODE_HIGH_CONTRAST => rgb(0x2E2E36),
            _ => rgb(0x36363A),
        }
    }

    pub fn border() -> Rgba {
        match Self::mode() {
            MODE_LIGHT => rgba(0x00000018),
            MODE_HIGH_CONTRAST => rgba(0xFFFFFF44),
            _ => rgba(0xFFFFFF14),
        }
    }

    pub fn border_strong() -> Rgba {
        match Self::mode() {
            MODE_LIGHT => rgba(0x00000032),
            MODE_HIGH_CONTRAST => rgba(0xFFFFFF80),
            _ => rgba(0xFFFFFF29),
        }
    }

    pub fn text() -> Rgba {
        match Self::mode() {
            MODE_LIGHT => rgb(0x18181B),
            MODE_HIGH_CONTRAST => rgb(0xFFFFFF),
            _ => rgb(0xD4D4D2),
        }
    }

    pub fn is_light() -> bool {
        Self::mode() == MODE_LIGHT
    }

    pub fn is_high_contrast() -> bool {
        Self::mode() == MODE_HIGH_CONTRAST
    }

    fn relative_luminance(rgb24: u32) -> f32 {
        fn channel(v: u32) -> f32 {
            let s = (v & 0xFF) as f32 / 255.0;
            if s <= 0.03928 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * channel(rgb24 >> 16) + 0.7152 * channel(rgb24 >> 8) + 0.0722 * channel(rgb24)
    }

    /// Picks dark (`#0F1714`) or white (`#FFFFFF`) text with higher WCAG contrast against `bg_rgb`.
    pub fn fg_on_rgb(bg_rgb: u32) -> Rgba {
        let l_bg = Self::relative_luminance(bg_rgb);
        let l_dark = Self::relative_luminance(0x0F1714);
        let l_light = 1.0_f32;
        let c_dark = (l_bg.max(l_dark) + 0.05) / (l_bg.min(l_dark) + 0.05);
        let c_light = (l_light + 0.05) / (l_bg + 0.05);
        if c_dark >= c_light {
            rgb(0x0F1714)
        } else {
            rgb(0xFFFFFF)
        }
    }

    pub fn muted() -> Rgba {
        match Self::mode() {
            MODE_LIGHT => rgb(0x52525B),
            MODE_HIGH_CONTRAST => rgb(0xE4E4E7),
            _ => rgb(0xA1A1AA),
        }
    }

    pub fn accent() -> Rgba {
        rgb(ACCENT_RGB.load(Ordering::Relaxed))
    }

    pub fn accent_soft() -> Rgba {
        let base = ACCENT_RGB.load(Ordering::Relaxed);
        let alpha = if Self::mode() == MODE_LIGHT { 0x22 } else { 0x26 };
        rgba((base << 8) | alpha)
    }

    pub fn accent_border() -> Rgba {
        let base = ACCENT_RGB.load(Ordering::Relaxed);
        rgba((base << 8) | 0x59)
    }

    pub fn accent_text() -> Rgba {
        let base = ACCENT_RGB.load(Ordering::Relaxed);
        let r = ((base >> 16) & 0xFF) as f32;
        let g = ((base >> 8) & 0xFF) as f32;
        let b = (base & 0xFF) as f32;
        if Self::mode() == MODE_LIGHT {
            let dr = (r * 0.58) as u32;
            let dg = (g * 0.58) as u32;
            let db = (b * 0.58) as u32;
            rgb((dr << 16) | (dg << 8) | db)
        } else {
            let lr = (r + (255.0 - r) * 0.06).min(255.0) as u32;
            let lg = (g + (255.0 - g) * 0.06).min(255.0) as u32;
            let lb = (b + (255.0 - b) * 0.06).min(255.0) as u32;
            rgb((lr << 16) | (lg << 8) | lb)
        }
    }

    pub fn accent_fg() -> Rgba {
        Self::fg_on_rgb(ACCENT_RGB.load(Ordering::Relaxed))
    }

    fn ok_rgb() -> u32 {
        match Self::mode() {
            MODE_LIGHT => 0x15803D,
            _ => 0x4ADE80,
        }
    }

    pub fn ok() -> Rgba {
        rgb(Self::ok_rgb())
    }

    pub fn ok_fg() -> Rgba {
        Self::fg_on_rgb(Self::ok_rgb())
    }

    pub fn ok_soft() -> Rgba {
        if Self::is_light() {
            rgba(0x15803D1A)
        } else {
            rgba(0x4ADE8022)
        }
    }

    fn warn_rgb() -> u32 {
        match Self::mode() {
            MODE_LIGHT => 0xB45309,
            MODE_HIGH_CONTRAST => 0xFACC15,
            _ => 0xFBBF24,
        }
    }

    pub fn warn() -> Rgba {
        rgb(Self::warn_rgb())
    }

    pub fn warn_fg() -> Rgba {
        Self::fg_on_rgb(Self::warn_rgb())
    }

    pub fn warn_soft() -> Rgba {
        if Self::is_light() {
            rgba(0xB453091A)
        } else {
            rgba(0xFBBF2422)
        }
    }

    fn danger_rgb() -> u32 {
        match Self::mode() {
            MODE_LIGHT => 0xDC2626,
            MODE_HIGH_CONTRAST => 0xFF6B6B,
            _ => 0xF87171,
        }
    }

    pub fn danger() -> Rgba {
        rgb(Self::danger_rgb())
    }

    pub fn danger_fg() -> Rgba {
        Self::fg_on_rgb(Self::danger_rgb())
    }

    pub fn danger_soft() -> Rgba {
        if Self::is_light() {
            rgba(0xDC26261A)
        } else {
            rgba(0xF8717122)
        }
    }

    pub fn slider_track() -> Rgba {
        match Self::mode() {
            MODE_LIGHT => rgba(0x18181B24),
            MODE_HIGH_CONTRAST => rgba(0xFFFFFF5C),
            _ => rgba(0xFFFFFF29),
        }
    }

    pub fn slider_thumb() -> Rgba {
        match Self::mode() {
            MODE_LIGHT | MODE_HIGH_CONTRAST => rgb(0xFFFFFF),
            _ => rgb(0xDCDCD8),
        }
    }
}

pub fn apply_warm_charcoal_theme(cx: &mut App) {
    Theme::change(ThemeMode::Dark, None, cx);
    Palette::sync_gpui_theme(cx);
}
