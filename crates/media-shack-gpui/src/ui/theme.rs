mod window_material;
pub(crate) use window_material::WindowMaterials;

use gpui_kit::component::scroll::ScrollbarMode;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};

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
static ACCENT_IS_NEUTRAL: AtomicBool = AtomicBool::new(false);
static WINDOW_MATERIAL: AtomicU8 = AtomicU8::new(MAT_OPAQUE);
static GLASS_STYLE: AtomicU8 = AtomicU8::new(GLASS_REGULAR);
static TITLEBAR_TRANSPARENCY: AtomicU8 = AtomicU8::new(65);
static BG_TRANSPARENCY: AtomicU8 = AtomicU8::new(25);

fn with_alpha(rgb24: u32, opacity: f32) -> Rgba {
    let a = (opacity.clamp(0.0, 1.0) * 255.0).round() as u32;
    rgba(((rgb24 & 0x00FF_FFFF) << 8) | (a & 0xFF))
}

#[cfg(target_os = "macos")]
mod macos_backdrop {
    use super::{GLASS_CLEAR, MAT_LIQUID_GLASS};
    use gpui_kit::Window;
    use objc2::msg_send;
    use objc2::rc::{Allocated, Retained};
    use objc2::runtime::AnyObject;
    use objc2_app_kit::{
        NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
        NSAppearanceNameVibrantDark, NSAppearanceNameVibrantLight, NSAutoresizingMaskOptions,
        NSView, NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState,
        NSVisualEffectView, NSWindowOrderingMode,
    };
    use objc2_foundation::MainThreadMarker;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::cell::RefCell;
    use std::collections::HashMap;

    thread_local! {
        static BACKDROP_VIEWS: RefCell<HashMap<usize, Retained<NSView>>> =
            RefCell::new(HashMap::new());
    }

    pub fn apply(
        window: &Window,
        translucent: bool,
        material: u8,
        glass_style: u8,
        is_light: bool,
    ) -> bool {
        let Some(mtm) = MainThreadMarker::new() else {
            return false;
        };
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return false;
        };
        let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
            return false;
        };

        // SAFETY: `appkit.ns_view` comes from GPUI's live `MacWindow` on the main thread.
        let native_view: &NSView = unsafe { appkit.ns_view.cast::<NSView>().as_ref() };

        if let Some(ns_window) = native_view.window() {
            let appearance_name = unsafe {
                match (translucent, is_light) {
                    (true, true) => NSAppearanceNameVibrantLight,
                    (true, false) => NSAppearanceNameVibrantDark,
                    (false, true) => NSAppearanceNameAqua,
                    (false, false) => NSAppearanceNameDarkAqua,
                }
            };
            if let Some(appearance) = NSAppearance::appearanceNamed(appearance_name) {
                ns_window.setAppearance(Some(&appearance));
            }
        }

        // `HasWindowHandle` on GPUI returns `GPUIView` (whose backing layer is `CAMetalLayer`).
        // The backdrop MUST be added as a sibling on `contentView` (`native_view.superview`)
        // positioned `Below` `native_view`, never as a subview of `GPUIView`.
        let Some(content_view) = (unsafe { native_view.superview() }) else {
            return false;
        };
        let content_key = Retained::as_ptr(&content_view) as usize;

        BACKDROP_VIEWS.with(|cell| {
            let mut map = cell.borrow_mut();
            if let Some(old) = map.remove(&content_key) {
                old.removeFromSuperview();
            }
            map.retain(|_, v| v.window().is_some());
        });

        if !translucent {
            return true;
        }

        let bounds = content_view.bounds();
        let mask = NSAutoresizingMaskOptions::ViewWidthSizable
            | NSAutoresizingMaskOptions::ViewHeightSizable;

        let backdrop_view: Retained<NSView> = if material == MAT_LIQUID_GLASS {
            if let Some(glass_cls) = super::window_material::liquid_glass_class() {
                unsafe {
                    let allocated: Allocated<AnyObject> = msg_send![glass_cls, alloc];
                    let glass_opt: Option<Retained<AnyObject>> =
                        msg_send![allocated, initWithFrame: bounds];
                    if let Some(glass_obj) = glass_opt {
                        let style: isize = if glass_style == GLASS_CLEAR { 1 } else { 0 };
                        let _: () = msg_send![&*glass_obj, setStyle: style];
                        let view: Retained<NSView> = Retained::cast_unchecked(glass_obj);
                        view.setAutoresizingMask(mask);
                        view
                    } else {
                        create_visual_effect_view(mtm, bounds, mask)
                    }
                }
            } else {
                create_visual_effect_view(mtm, bounds, mask)
            }
        } else {
            create_visual_effect_view(mtm, bounds, mask)
        };

        content_view.addSubview_positioned_relativeTo(
            &backdrop_view,
            NSWindowOrderingMode::Below,
            Some(native_view),
        );

        BACKDROP_VIEWS.with(|cell| {
            cell.borrow_mut().insert(content_key, backdrop_view);
        });

        true
    }

    fn create_visual_effect_view(
        mtm: MainThreadMarker,
        bounds: objc2_foundation::NSRect,
        mask: NSAutoresizingMaskOptions,
    ) -> Retained<NSView> {
        // Keep `CAChameleonLayer` and default vibrancy saturation intact (unlike GPUI's
        // `BlurredView`) so behind-window wallpaper/window light shines cleanly through glass UI.
        let effect = NSVisualEffectView::initWithFrame(mtm.alloc::<NSVisualEffectView>(), bounds);
        effect.setMaterial(NSVisualEffectMaterial::UnderWindowBackground);
        effect.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
        effect.setState(NSVisualEffectState::Active);
        effect.setAutoresizingMask(mask);
        Retained::into_super(effect)
    }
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
        let sb_track: Hsla = rgba(0x00000000).into();
        let sb_thumb: Hsla = Self::border_strong().into();
        let sb_thumb_hover: Hsla = Self::muted().into();
        // Must update BOTH `colors.background` and `tokens.background` via `Theme::update`,
        // because `gpui_component::Root` paints `#root` using `cx.theme().tokens.background`
        // (defaulting to opaque `#0a0a0a`), not `cx.theme().colors.background`.
        let family = crate::ui::typography::interface(cx).family;
        Theme::update(cx, |theme| {
            theme.font_family = family;
            theme.colors.background = root_bg;
            theme.tokens.background = root_bg.into();
            theme.colors.slider_bar = accent;
            theme.colors.slider_thumb = thumb;
            theme.colors.primary = accent;
            theme.colors.primary_foreground = Self::accent_fg().into();
            theme.colors.accent = accent;
            theme.colors.accent_foreground = Self::accent_fg().into();
            theme.colors.scrollbar = sb_track;
            theme.colors.scrollbar_thumb = sb_thumb;
            theme.colors.scrollbar_thumb_hover = sb_thumb_hover;
        });
        Theme::set_scrollbar_mode(ScrollbarMode::Always, cx);
    }

    pub fn desired_window_background() -> WindowBackgroundAppearance {
        if !Self::is_translucent() {
            return WindowBackgroundAppearance::Opaque;
        }
        #[cfg(target_os = "macos")]
        {
            WindowBackgroundAppearance::Transparent
        }
        #[cfg(not(target_os = "macos"))]
        {
            WindowBackgroundAppearance::Blurred
        }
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
        ACCENT_IS_NEUTRAL.store(key == "neutral", Ordering::Relaxed);
        let hex = match key {
            "neutral" => Self::neutral_rgb(),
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
        let code = match WindowMaterials::current().effective(material) {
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
        let translucent = Self::is_translucent();
        #[cfg(target_os = "macos")]
        {
            window.set_background_appearance(Self::desired_window_background());
            let ok = macos_backdrop::apply(
                window,
                translucent,
                WINDOW_MATERIAL.load(Ordering::Relaxed),
                GLASS_STYLE.load(Ordering::Relaxed),
                Self::is_light(),
            );
            if translucent && !ok {
                window.set_background_appearance(WindowBackgroundAppearance::Blurred);
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = translucent;
            window.set_background_appearance(Self::desired_window_background());
        }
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
        Self::surface()
    }

    pub fn tab_strip() -> Rgba {
        let tb_pct = TITLEBAR_TRANSPARENCY.load(Ordering::Relaxed);
        if Self::is_translucent() && tb_pct > 0 {
            let base = match Self::mode() {
                MODE_LIGHT => 0xF5F5F7,
                MODE_HIGH_CONTRAST => 0x000000,
                _ => 0x000000,
            };
            let t = tb_pct as f32 / 100.0;
            with_alpha(base, (1.0 - t * Self::glass_clear_boost()).clamp(0.0, 1.0))
        } else {
            let base = match Self::mode() {
                MODE_LIGHT => 0xE4E2DA,
                MODE_HIGH_CONTRAST => 0x000000,
                _ => 0x000000,
            };
            rgb(base)
        }
    }

    pub fn canvas() -> Rgba {
        let base = match Self::mode() {
            MODE_LIGHT => 0xF4F3EF,
            MODE_HIGH_CONTRAST => 0x000000,
            _ => 0x000000,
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
            _ => 0x18181A,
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
            _ => 0x232326,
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
            _ => 0x0C0C0E,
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
            _ => rgb(0x232327),
        }
    }

    pub fn seg_active_border() -> Rgba {
        match Self::mode() {
            MODE_LIGHT => rgba(0x00000028),
            MODE_HIGH_CONTRAST => Self::accent(),
            _ => {
                if ACCENT_IS_NEUTRAL.load(Ordering::Relaxed) {
                    rgba(0xF4F4F242)
                } else {
                    rgba(0xFFFFFF2A)
                }
            }
        }
    }

    /// Unified selected pill surface: matches `seg_active` in Neutral mode so
    /// segmented toggles and multi-select preset chips share the exact same highlight.
    pub fn selected_surface() -> Rgba {
        if ACCENT_IS_NEUTRAL.load(Ordering::Relaxed) {
            Self::seg_active()
        } else {
            Self::accent_soft()
        }
    }

    /// Unified selected pill border matching `selected_surface`.
    pub fn selected_border() -> Rgba {
        if ACCENT_IS_NEUTRAL.load(Ordering::Relaxed) {
            Self::seg_active_border()
        } else {
            Self::accent_border()
        }
    }

    pub fn border() -> Rgba {
        match Self::mode() {
            MODE_LIGHT => rgba(0x00000018),
            MODE_HIGH_CONTRAST => rgba(0xFFFFFF44),
            _ => rgba(0xFFFFFF18),
        }
    }

    pub fn border_strong() -> Rgba {
        match Self::mode() {
            MODE_LIGHT => rgba(0x00000032),
            MODE_HIGH_CONTRAST => rgba(0xFFFFFF80),
            _ => rgba(0xFFFFFF32),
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

    // Neutral is a foreground accent, not disabled gray. Resolve it when the
    // theme is read so switching Light/Dark cannot retain the previous fill.
    pub(super) fn neutral_rgb() -> u32 {
        match Self::mode() {
            MODE_LIGHT => 0x27272A,
            MODE_HIGH_CONTRAST => 0xFFFFFF,
            _ => 0xF4F4F2,
        }
    }

    fn neutral_pill_rgb() -> u32 {
        match Self::mode() {
            MODE_LIGHT => 0x27272A,
            MODE_HIGH_CONTRAST => 0xFFFFFF,
            _ => 0xD4D4D2,
        }
    }

    pub fn neutral_pill_bg() -> Rgba {
        rgb(Self::neutral_pill_rgb())
    }

    pub fn neutral_pill_fg() -> Rgba {
        Self::fg_on_rgb(Self::neutral_pill_rgb())
    }

    pub(super) fn accent_rgb() -> u32 {
        if ACCENT_IS_NEUTRAL.load(Ordering::Relaxed) {
            Self::neutral_rgb()
        } else {
            ACCENT_RGB.load(Ordering::Relaxed)
        }
    }

    /// Keep the active switch track true to the accent (only nudging near-black
    /// accents in dark mode or near-white accents in light mode off the surface)
    /// and pair it with a high-contrast black or white thumb. Matched by Tauri.
    fn switch_track_rgb() -> u32 {
        let mut color = Self::accent_rgb();
        let mix = |rgb: u32, target: u32| {
            let channel = |shift: u32| (((rgb >> shift) & 255) * 9 + target + 5) / 10;
            (channel(16) << 16) | (channel(8) << 8) | channel(0)
        };
        for _ in 0..16 {
            let light = Self::relative_luminance(color);
            if light < 0.21 && !Self::is_light() {
                color = mix(color, 255);
            } else if light > 0.78 && Self::is_light() {
                color = mix(color, 0);
            } else if Self::is_light() && light > 0.18 && light < 0.21 {
                color = mix(color, 0);
            } else {
                break;
            }
        }
        color
    }

    fn switch_thumb_on_rgb() -> u32 {
        let track_lum = Self::relative_luminance(Self::switch_track_rgb());
        let dark_lum = Self::relative_luminance(0x141414);
        let contrast_white = 1.05 / (track_lum + 0.05);
        let contrast_dark =
            (track_lum.max(dark_lum) + 0.05) / (track_lum.min(dark_lum) + 0.05);
        if contrast_dark >= contrast_white {
            0x141414
        } else {
            0xFFFFFF
        }
    }

    pub fn focus_ring() -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: Self::text().into(),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(2.0),
            inset: false,
        }]
    }

    pub fn switch_track() -> Rgba {
        rgb(Self::switch_track_rgb())
    }

    pub fn switch_thumb_on() -> Rgba {
        rgb(Self::switch_thumb_on_rgb())
    }

    pub fn accent() -> Rgba {
        rgb(Self::accent_rgb())
    }

    pub fn accent_soft() -> Rgba {
        let base = Self::accent_rgb();
        let alpha = if Self::mode() == MODE_LIGHT {
            0x22
        } else if ACCENT_IS_NEUTRAL.load(Ordering::Relaxed) && !Self::is_high_contrast() {
            0x14
        } else {
            0x26
        };
        rgba((base << 8) | alpha)
    }

    /// Background size-bar fill for Largest Files rows: 75% opacity (middle ground)
    /// when using a colored accent, keeping full `accent_soft` opacity for neutral.
    pub fn accent_bar_fill() -> Rgba {
        let base = Self::accent_rgb();
        let alpha = if Self::mode() == MODE_LIGHT {
            0x22
        } else {
            0x26
        };
        let final_alpha = if ACCENT_IS_NEUTRAL.load(Ordering::Relaxed) {
            alpha
        } else {
            (alpha * 3 + 2) / 4
        };
        rgba((base << 8) | final_alpha)
    }

    pub fn accent_border() -> Rgba {
        let base = Self::accent_rgb();
        let opacity = if Self::is_high_contrast() {
            0xFF
        } else if ACCENT_IS_NEUTRAL.load(Ordering::Relaxed) && Self::mode() == MODE_DARK {
            0x42
        } else {
            0x59
        };
        rgba((base << 8) | opacity)
    }

    pub fn accent_text() -> Rgba {
        if ACCENT_IS_NEUTRAL.load(Ordering::Relaxed) {
            return Self::text();
        }
        let base = Self::accent_rgb();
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
        Self::fg_on_rgb(Self::accent_rgb())
    }

    /// Brightened primary button hover fill matching Tauri `--accent-hover`.
    pub fn accent_hover() -> Rgba {
        let base = Self::accent_rgb();
        let r = ((base >> 16) & 0xFF) as f32;
        let g = ((base >> 8) & 0xFF) as f32;
        let b = (base & 0xFF) as f32;
        let mix = |c: f32, target: f32, ratio: f32| {
            (c + (target - c) * ratio).clamp(0.0, 255.0).round() as u32
        };
        let (target, ratio) = if Self::is_light() {
            (0.0, 0.12)
        } else {
            (255.0, 0.14)
        };
        rgb((mix(r, target, ratio) << 16) | (mix(g, target, ratio) << 8) | mix(b, target, ratio))
    }

    /// Brightened secondary button hover fill matching Tauri `btn-secondary:hover`.
    pub fn surface_elevated_hover() -> Rgba {
        let base = match Self::mode() {
            MODE_LIGHT => 0xE2DFD6,
            MODE_HIGH_CONTRAST => 0x26262C,
            _ => 0x2F2F34,
        };
        if Self::is_body_translucent() {
            let t = BG_TRANSPARENCY.load(Ordering::Relaxed) as f32 / 100.0;
            with_alpha(base, (1.0 - t + 0.22).clamp(0.22, 1.0))
        } else {
            rgb(base)
        }
    }

    pub fn compare_a() -> Rgba {
        match Self::mode() {
            MODE_LIGHT => rgb(0x2563EB),
            _ => rgb(0x60A5FA),
        }
    }

    pub fn compare_a_fg() -> Rgba {
        match Self::mode() {
            MODE_LIGHT => rgb(0xFFFFFF),
            _ => rgb(0x0B1220),
        }
    }

    pub fn compare_b() -> Rgba {
        match Self::mode() {
            MODE_LIGHT => rgb(0xD97706),
            _ => rgb(0xFBBF24),
        }
    }

    pub fn compare_b_fg() -> Rgba {
        match Self::mode() {
            MODE_LIGHT => rgb(0xFFFFFF),
            _ => rgb(0x141414),
        }
    }

    pub fn media_stage() -> Rgba {
        rgb(0x09090B)
    }

    pub fn media_overlay_fg() -> Rgba {
        rgb(0xF4F4F2)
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
    crate::ui::typography::install(cx);
    Theme::change(ThemeMode::Dark, None, cx);
    Palette::sync_gpui_theme(cx);
}

// A mounted test also updates these process-wide theme tokens.
#[cfg(test)]
pub(super) static PALETTE_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    fn reset_palette_defaults() {
        Palette::set_theme_mode("dark", None);
        Palette::set_accent_key("sage", None);
        Palette::set_glass_style("regular");
        Palette::set_window_material("opaque", 65, 25);
    }

    #[::core::prelude::v1::test]
    fn active_neutral_is_foreground_and_switch_thumb_always_has_contrast() {
        let _guard = PALETTE_TEST_LOCK.lock().unwrap();
        reset_palette_defaults();
        for mode in ["dark", "light", "high-contrast"] {
            Palette::set_theme_mode(mode, None);
            Palette::set_accent_key("neutral", None);
            let neutral = Palette::relative_luminance(Palette::accent_rgb());
            assert!(if mode == "light" { neutral < 0.04 } else { neutral > 0.85 });
            assert_ne!(Palette::accent_text(), Palette::muted());
            let neutral_track = Palette::relative_luminance(Palette::switch_track_rgb());
            if mode != "light" {
                assert!(neutral_track > 0.85, "neutral dark switch track should stay bright white");
                assert_eq!(Palette::switch_thumb_on_rgb(), 0x141414);
            }
            for accent in ["neutral", "sage", "amber", "#000000", "#ffffff", "#3B82F6"] {
                Palette::set_accent_key(accent, None);
                let track_lum = Palette::relative_luminance(Palette::switch_track_rgb());
                let thumb_lum = Palette::relative_luminance(Palette::switch_thumb_on_rgb());
                let contrast =
                    (track_lum.max(thumb_lum) + 0.05) / (track_lum.min(thumb_lum) + 0.05);
                assert!(contrast >= 4.5, "{mode}/{accent} contrast={contrast}");
                assert!(mode == "light" || track_lum >= 0.18, "{mode}/{accent}");
                assert!(mode != "light" || track_lum <= 0.78, "{mode}/{accent}");
            }
        }
        reset_palette_defaults();
    }

    #[::core::prelude::v1::test]
    fn titlebar_only_translucency_keeps_body_opaque_and_tab_strip_translucent() {
        let _guard = PALETTE_TEST_LOCK.lock().unwrap();
        reset_palette_defaults();

        assert!(!Palette::is_translucent());
        assert_eq!(
            Palette::desired_window_background(),
            WindowBackgroundAppearance::Opaque
        );
        assert!((Palette::tab_strip().a - 1.0).abs() < 1e-4);

        Palette::set_window_material("blur", 65, 0);
        assert!(Palette::is_translucent());
        assert!((Palette::canvas().a - 1.0).abs() < 1e-4);
        assert!((Palette::active_tab_bg().a - 1.0).abs() < 1e-4);
        assert!(Palette::tab_strip().a < 0.4);
        #[cfg(target_os = "macos")]
        assert_eq!(
            Palette::desired_window_background(),
            WindowBackgroundAppearance::Transparent
        );

        Palette::set_window_material("liquid_glass", 100, 0);
        Palette::set_glass_style("clear");
        assert!((Palette::tab_strip().a - 0.0).abs() < 1e-4);

        Palette::set_window_material("blur", 65, 25);
        assert!(Palette::surface().a < 1.0);
        assert_eq!(Palette::active_tab_bg(), Palette::surface());

        Palette::set_theme_mode("light", None);
        assert!(Palette::is_light());
        assert!(Palette::tab_strip().a < 0.4);

        Palette::set_theme_mode("high-contrast", None);
        assert!(!Palette::is_translucent());
        assert!((Palette::tab_strip().a - 1.0).abs() < 1e-4);
        assert_eq!(
            Palette::desired_window_background(),
            WindowBackgroundAppearance::Opaque
        );

        reset_palette_defaults();
    }
}
