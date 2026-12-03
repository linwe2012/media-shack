pub mod backend;
pub mod backend_ext;
pub mod mpv_player;
pub mod ui;

// Re-export shared core modules at the crate root so backend/ui files keep
// `crate::db`, `crate::models`, `crate::planner`, etc. cleanly.
pub use media_shack_core::{
    analysis, cache, catalog, cleanup, db, duplicates, integrity, intelligence, metadata_interop,
    models, organize, planner, platform, preview, queue_ops, recovery, repair, runner, scanner,
    scheduler, tasks, tools, updater, verify,
};

use crate::backend::Backend;
use crate::ui::app_shell::MediaShackApp;
use crate::ui::theme::apply_warm_charcoal_theme;
use gpui_kit::assets::{icon_assets, Assets};
use gpui_kit::component::Root;
use gpui_kit::*;
use std::borrow::Cow;

icon_assets!(
    AppLucideIcons,
    [
        Search,
        Zap,
        FolderOpen,
        Wrench,
        Plus,
        X,
        Settings,
        Send,
        ChartColumn,
        Play,
        Pause,
        PanelRight,
        SlidersHorizontal,
        Eye,
        Star,
        ShieldCheck,
        Trash,
        Check,
        Film,
        Database,
        Sun,
        ChevronDown,
        ChevronUp,
        ChevronRight,
        Clock,
        RotateCcw,
        List,
        Copy,
        Activity,
        ArrowUp,
        ArrowDown,
        ArrowUpDown,
        Columns2,
        Command,
        Cpu,
        Download,
        ExternalLink,
        FileCheck,
        FileText,
        HardDrive,
        Image,
        Layers,
        LayoutGrid,
        ListTodo,
        Pencil,
        RefreshCw,
        Save,
        ShieldAlert,
        Sparkles,
        Tag,
        Terminal,
        TriangleAlert,
        Undo2,
        Users
    ]
);

struct CombinedAssets;

impl AssetSource for CombinedAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == "icons/brand-dark.png" {
            return Ok(Some(Cow::Borrowed(include_bytes!("../assets/icons/brand-dark.png"))));
        }
        if path == "icons/brand-light.png" {
            return Ok(Some(Cow::Borrowed(include_bytes!("../assets/icons/brand-light.png"))));
        }
        if path == "icons/film-shelter.png" {
            return Ok(Some(Cow::Borrowed(include_bytes!("../assets/icons/icon.png"))));
        }
        if let Some(bytes) = AppLucideIcons.load(path)? {
            return Ok(Some(bytes));
        }
        Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut items = AppLucideIcons.list(path)?;
        items.extend(Assets.list(path)?);
        items.push("icons/brand-dark.png".into());
        items.push("icons/brand-light.png".into());
        items.push("icons/film-shelter.png".into());
        items.sort();
        items.dedup();
        Ok(items)
    }
}

#[cfg(target_os = "macos")]
static APP_ICON_DARK_PNG: &[u8] = include_bytes!("../assets/icons/icon.png");

#[cfg(target_os = "macos")]
fn apply_macos_dock_icon() {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};

    unsafe {
        let ns_data: *mut AnyObject = msg_send![
            class!(NSData),
            dataWithBytes: APP_ICON_DARK_PNG.as_ptr() as *const std::ffi::c_void,
            length: APP_ICON_DARK_PNG.len()
        ];
        if ns_data.is_null() {
            return;
        }
        let alloc_img: *mut AnyObject = msg_send![class!(NSImage), alloc];
        let ns_image: *mut AnyObject = msg_send![alloc_img, initWithData: ns_data];
        if ns_image.is_null() {
            return;
        }
        let ns_app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        if !ns_app.is_null() {
            let _: () = msg_send![ns_app, setApplicationIconImage: ns_image];
        }
        let _: () = msg_send![ns_image, release];
    }
}

fn main() {
    let backend = Backend::start().expect("Failed to initialize Media Shack backend");

    gpui_kit::application()
        .with_assets(CombinedAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            apply_warm_charcoal_theme(cx);

            #[cfg(target_os = "macos")]
            apply_macos_dock_icon();

            let initial_settings = backend.load_ui_settings();
            crate::ui::theme::Palette::set_theme_mode(&initial_settings.theme, Some(cx));
            crate::ui::theme::Palette::set_accent_key(&initial_settings.accent, Some(cx));
            crate::ui::theme::Palette::set_window_material(
                &initial_settings.window_material,
                initial_settings.titlebar_alpha,
                initial_settings.bg_alpha,
            );
            crate::ui::theme::Palette::set_glass_style(&initial_settings.glass_style);
            crate::ui::theme::Palette::sync_gpui_theme(cx);
            let initial_bg = if crate::ui::theme::Palette::is_translucent() {
                WindowBackgroundAppearance::Blurred
            } else {
                WindowBackgroundAppearance::Opaque
            };

            let bounds = Bounds::centered(None, size(px(1200.0), px(760.0)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_background: initial_bg,
                titlebar: Some(TitlebarOptions {
                    title: Some("Media Shack".into()),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(12.0), px(12.0))),
                }),
                ..WindowOptions::default()
            };

            let backend_for_window = backend.clone();
            cx.open_window(options, move |window, cx| {
                let view = cx.new(|cx| MediaShackApp::new(backend_for_window, window, cx));
                let view_for_close = view.clone();
                window.on_window_should_close(cx, move |_window, cx| {
                    view_for_close.update(cx, |app, cx| app.handle_window_should_close(cx))
                });
                println!("[media-shack-gpui] window ready");
                cx.new(|cx| Root::new(view, window, cx))
            })
            .expect("Failed to open Media Shack GPUI window");

            cx.activate(true);
        });
}

#[cfg(test)]
mod tests {
    use super::CombinedAssets;
    use gpui_kit::assets::IconName;
    use gpui_kit::AssetSource;

    #[test]
    fn combined_assets_embeds_display_toggle_icons() {
        let assets = CombinedAssets;
        for icon in [
            IconName::List,
            IconName::LayoutGrid,
            IconName::Image,
            IconName::ChartColumn,
            IconName::Database,
            IconName::Activity,
            IconName::Clock,
            IconName::X,
        ] {
            let path = icon.path();
            let bytes = assets
                .load(path.as_ref())
                .unwrap_or_else(|e| panic!("failed loading {path}: {e}"))
                .unwrap_or_else(|| panic!("missing icon asset {path}"));
            assert!(!bytes.is_empty(), "empty icon asset {path}");
        }
    }
}
