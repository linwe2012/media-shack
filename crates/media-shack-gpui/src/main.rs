#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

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

use crate::backend::{resolve_app_data_dir, Backend};
use crate::platform::InstanceLock;
use crate::ui::app_shell::{MediaShackApp, StartupBootBundle};
use crate::ui::theme::{apply_warm_charcoal_theme, Palette};
use gpui_kit::assets::{icon_assets, Assets, IconName};
use gpui_kit::component::label::Label;
use gpui_kit::component::{Icon, Root, Sizable, Size as ComponentSize};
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
        EyeOff,
        Star,
        ShieldCheck,
        Trash,
        Check,
        Film,
        Database,
        Sun,
        ChevronDown,
        ChevronLeft,
        ChevronUp,
        ChevronRight,
        Clock,
        RotateCcw,
        List,
        Copy,
        Link,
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
        FlaskConical,
        Scissors,
        ListTodo,
        Maximize2,
        Pencil,
        RefreshCw,
        Save,
        ShieldAlert,
        Sparkles,
        Tag,
        Terminal,
        TriangleAlert,
        Undo2,
        Users,
        Volume2,
        VolumeX
    ]
);

struct CombinedAssets;

impl AssetSource for CombinedAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == "fonts/inter/LICENSE.txt" {
            return Ok(Some(Cow::Borrowed(crate::ui::typography::LICENSE)));
        }
        if path == "icons/brand-dark.png" {
            return Ok(Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/brand-dark.png"
            ))));
        }
        if path == "icons/brand-light.png" {
            return Ok(Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/brand-light.png"
            ))));
        }
        if path == "icons/film-shelter.png" {
            return Ok(Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/icon.png"
            ))));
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
static APP_ICON_LIGHT_PNG: &[u8] = include_bytes!("../../../src-tauri/icons/icon-light.png");

/// Switches the application Dock / taskbar icon to match the selected theme
/// (`"light"`, `"dark"`, `"high-contrast"`, or `"auto"`), matching Tauri's `set_app_icon_theme`.
pub fn set_app_icon_theme(theme: &str) {
    #[cfg(target_os = "macos")]
    {
        use objc2::runtime::AnyObject;
        use objc2::{class, msg_send};

        let use_light = match theme {
            "light" => true,
            "dark" | "high-contrast" => false,
            _ => Palette::is_light(),
        };
        let bytes = if use_light {
            APP_ICON_LIGHT_PNG
        } else {
            APP_ICON_DARK_PNG
        };

        unsafe {
            let ns_data: *mut AnyObject = msg_send![
                class!(NSData),
                dataWithBytes: bytes.as_ptr() as *const std::ffi::c_void,
                length: bytes.len()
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
    #[cfg(not(target_os = "macos"))]
    {
        let _ = theme;
    }
}

fn startup_log(name: &str) -> std::path::PathBuf {
    media_shack_core::ui_test_window::data_dir()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_else(std::env::temp_dir)
        .join(name)
}

fn crash_log_path() -> std::path::PathBuf {
    startup_log("media-shack-gpui-crash.log")
}

fn install_crash_handlers() {
    static CRASH_DIALOG_SHOWN: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);
    let log_path = crash_log_path();
    platform::install_unhandled_exception_logger(&log_path);

    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        prev_hook(info);
        let thread = std::thread::current();
        let thread_name = thread.name().unwrap_or("<unnamed>");
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "<unknown>".to_string());
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "<non-string panic payload>".to_string()
        };
        let bt = std::backtrace::Backtrace::force_capture();
        let report = format!(
            "Panic on thread '{thread_name}' at {location}: {payload}\n\nBacktrace:\n{bt}\n"
        );
        eprintln!("[media-shack-gpui] {report}");
        let log_path = crash_log_path();
        let _ = std::fs::write(&log_path, &report);
        if !CRASH_DIALOG_SHOWN.swap(true, std::sync::atomic::Ordering::SeqCst) {
            let dialog_msg = format!(
                "Panic on thread '{thread_name}' at {location}:\n{payload}\n\nCrash log written to:\n{}",
                log_path.display()
            );
            platform::show_fatal_error("Media Shack GPUI — Fatal Error", &dialog_msg);
        }
    }));
}

fn fatal_exit(context: &str, err: &dyn std::fmt::Display) -> ! {
    let msg = format!("{context}: {err}");
    eprintln!("[media-shack-gpui] {msg}");
    let log_path = crash_log_path();
    let _ = std::fs::write(&log_path, format!("{msg}\n"));
    let _ = std::fs::write(
        startup_log("media-shack-gpui-startup.log"),
        format!("{msg}\n"),
    );
    let dialog_msg = format!("{msg}\n\nLog written to:\n{}", log_path.display());
    platform::show_fatal_error("Media Shack GPUI — Startup Failed", &dialog_msg);
    std::process::exit(1);
}

enum BootPhase {
    Loading { stage: &'static str },
    Failed(String),
    Ready(Entity<MediaShackApp>),
}

struct StartupShell {
    phase: BootPhase,
}

impl StartupShell {
    fn new(
        app_data_dir: std::path::PathBuf,
        instance_lock: InstanceLock,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.spawn_in(window, async move |this, cx| {
            let boot_res = cx
                .background_executor()
                .spawn(async move {
                    let backend = Backend::start_with_lock(app_data_dir, instance_lock)?;
                    Ok::<StartupBootBundle, String>(StartupBootBundle::collect(backend))
                })
                .await;

            let _ = this.update_in(cx, |shell, window, cx| {
                match boot_res {
                    Ok(bundle) => {
                        let app = cx.new(|cx| MediaShackApp::from_boot_bundle(bundle, window, cx));
                        let theme = app.read(cx).active_theme_name();
                        set_app_icon_theme(&theme);
                        shell.phase = BootPhase::Ready(app);
                    }
                    Err(err) => {
                        let msg = format!("Failed to initialize Media Shack backend: {err}");
                        eprintln!("[media-shack-gpui] {msg}");
                        let _ = std::fs::write(crash_log_path(), format!("{msg}\n"));
                        shell.phase = BootPhase::Failed(msg);
                    }
                }
                cx.notify();
            });
        })
        .detach();

        Self {
            phase: BootPhase::Loading {
                stage: "Opening database & loading workspace…",
            },
        }
    }

    fn handle_window_should_close(&self, cx: &mut App) -> bool {
        match &self.phase {
            BootPhase::Ready(app) => app.update(cx, |app, cx| app.handle_window_should_close(cx)),
            BootPhase::Loading { .. } | BootPhase::Failed(_) => true,
        }
    }
}

impl Render for StartupShell {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        match &self.phase {
            BootPhase::Ready(app) => div().size_full().child(app.clone()).into_any_element(),
            BootPhase::Loading { stage } => div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .size_full()
                .bg(Palette::canvas())
                .text_color(Palette::text())
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(14.0))
                        .w(px(420.0))
                        .p(px(28.0))
                        .rounded(px(16.0))
                        .bg(Palette::surface())
                        .border_1()
                        .border_color(Palette::border_strong())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(52.0))
                                .h(px(52.0))
                                .rounded(px(14.0))
                                .bg(Palette::accent_soft())
                                .border_1()
                                .border_color(Palette::accent_border())
                                .child(
                                    img("icons/film-shelter.png")
                                        .w(px(34.0))
                                        .h(px(34.0))
                                        .rounded(px(8.0)),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .child(
                                            Label::new("Media Shack")
                                                .text_lg()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::text()),
                                        )
                                        .child(
                                            div()
                                                .px(px(7.0))
                                                .py(px(1.5))
                                                .rounded_full()
                                                .bg(Palette::surface_elevated())
                                                .border_1()
                                                .border_color(Palette::border())
                                                .text_xs()
                                                .text_color(Palette::muted())
                                                .child(format!("v{}", env!("CARGO_PKG_VERSION"))),
                                        ),
                                )
                                .child(Label::new(*stage).text_xs().text_color(Palette::muted())),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(4.0))
                                .rounded_full()
                                .bg(Palette::surface_elevated())
                                .overflow_hidden()
                                .child(
                                    div()
                                        .w(px(160.0))
                                        .h_full()
                                        .rounded_full()
                                        .bg(Palette::accent()),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .text_xs()
                                .text_color(Palette::muted())
                                .child(
                                    Icon::new(IconName::Clock)
                                        .with_size(ComponentSize::XSmall)
                                        .text_color(Palette::accent_text()),
                                )
                                .child("Optional engines & media preview initialize after launch."),
                        ),
                )
                .into_any_element(),
            BootPhase::Failed(err) => div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .size_full()
                .bg(Palette::canvas())
                .text_color(Palette::text())
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(12.0))
                        .w(px(480.0))
                        .p(px(24.0))
                        .rounded(px(14.0))
                        .bg(Palette::surface())
                        .border_1()
                        .border_color(Palette::danger())
                        .child(
                            Label::new("Media Shack — Startup Failed")
                                .text_base()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::danger()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(Palette::text())
                                .child(err.clone()),
                        )
                        .child(
                            div().flex().justify_end().child(
                                div()
                                    .id("btn-startup-quit")
                                    .px(px(14.0))
                                    .py(px(6.0))
                                    .rounded(px(8.0))
                                    .cursor_pointer()
                                    .bg(Palette::danger_soft())
                                    .border_1()
                                    .border_color(Palette::danger())
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::danger())
                                    .on_click(|_, _, cx| cx.quit())
                                    .child("Quit"),
                            ),
                        ),
                )
                .into_any_element(),
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() > 1 && args[1] == "--supervise-ffmpeg" {
        let code = platform::run_supervisor_entrypoint(&args[2..]);
        std::process::exit(code);
    }

    let mut test_window = media_shack_core::ui_test_window::UiTestWindow::from_args(&args, "GPUI")
        .unwrap_or_else(|e| {
            platform::show_fatal_error("Media Shack UI Test", &e);
            std::process::exit(2);
        });
    install_crash_handlers();

    let (app_data_dir, instance_lock) = Backend::acquire_startup_lock()
        .unwrap_or_else(|e| fatal_exit("Failed to initialize Media Shack backend", &e));

    gpui_kit::application()
        .with_assets(CombinedAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            apply_warm_charcoal_theme(cx);
            crate::ui::app_shell::bind_app_keys(cx);

            set_app_icon_theme("auto");

            let title = test_window
                .as_ref()
                .map(|test| test.title.clone())
                .unwrap_or_else(|| "Media Shack".to_string());
            if test_window.is_some() {
                cx.on_window_closed(|cx, _| {
                    if cx.windows().is_empty() {
                        cx.quit();
                    }
                })
                .detach();
                cx.on_app_quit(move |_| {
                    let guard = test_window.take();
                    async move { drop(guard) }
                })
                .detach();
            }
            let initial_bg = Palette::desired_window_background();
            let bounds = Bounds::centered(None, size(px(1200.0), px(760.0)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(860.0), px(580.0))),
                window_background: initial_bg,
                // Only the explicit blank spaces in our custom tab strip drag.
                // Keep native traffic lights, tiling and window movement enabled.
                app_owns_titlebar_drag: cfg!(target_os = "macos"),
                titlebar: Some(TitlebarOptions {
                    title: Some(title.into()),
                    appears_transparent: true,
                    traffic_light_position: if cfg!(target_os = "macos") {
                        Some(point(px(12.0), px(12.0)))
                    } else {
                        None
                    },
                }),
                ..WindowOptions::default()
            };

            let data_dir = if app_data_dir.as_os_str().is_empty() {
                resolve_app_data_dir()
            } else {
                app_data_dir
            };
            let mut lock_opt = Some(instance_lock);
            let open_task = cx.open_window(options, move |window, cx| {
                let lock = lock_opt
                    .take()
                    .expect("startup lock consumed once by primary window");
                let view = cx.new(|cx| StartupShell::new(data_dir, lock, window, cx));
                let view_for_close = view.clone();
                window.on_window_should_close(cx, move |_window, cx| {
                    view_for_close.update(cx, |shell, cx| shell.handle_window_should_close(cx))
                });
                println!("[media-shack-gpui] window ready");
                cx.new(|cx| Root::new(view, window, cx))
            });
            cx.spawn(async move |cx| {
                if let Err(e) = open_task.await {
                    fatal_exit("Failed to open Media Shack GPUI window", &e);
                }
                let _ = cx.update(|cx| cx.activate(true));
            })
            .detach();
        });
}

#[cfg(test)]
mod icon_asset_tests {
    use super::CombinedAssets;
    use gpui_kit::assets::IconName;
    use gpui_kit::AssetSource;
    use std::collections::BTreeSet;
    use std::path::Path;

    fn collect_rs_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_rs_files(&path, out);
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                out.push(path);
            }
        }
    }

    #[::core::prelude::v1::test]
    fn toolbar_view_and_preview_icons_load_from_combined_assets() {
        let required = [
            IconName::List,
            IconName::LayoutGrid,
            IconName::Image,
            IconName::Link,
            IconName::Database,
            IconName::Activity,
            IconName::Clock,
            IconName::X,
            IconName::ChevronDown,
            IconName::Eye,
            IconName::EyeOff,
            IconName::Volume2,
            IconName::VolumeX,
        ];
        for icon in required {
            let path = icon.path();
            let loaded = CombinedAssets
                .load(path.as_ref())
                .expect("asset load should not error");
            assert!(
                loaded.as_ref().is_some_and(|b| !b.is_empty()),
                "Missing bundled SVG icon asset for {icon:?} ({path})"
            );
        }
    }

    #[::core::prelude::v1::test]
    fn every_used_icon_name_is_bundled_in_app_lucide_icons() {
        let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let main_rs =
            std::fs::read_to_string(src_dir.join("main.rs")).expect("failed to read src/main.rs");
        let start = main_rs
            .find("icon_assets!(")
            .expect("icon_assets! macro not found in main.rs");
        let open_bracket = main_rs[start..]
            .find('[')
            .map(|i| start + i + 1)
            .expect("opening '[' not found in icon_assets!");
        let close_bracket = main_rs[open_bracket..]
            .find(']')
            .map(|i| open_bracket + i)
            .expect("closing ']' not found in icon_assets!");
        let bundled: BTreeSet<String> = main_rs[open_bracket..close_bracket]
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .filter(|tok| {
                !tok.is_empty() && tok.chars().next().is_some_and(|c| c.is_ascii_uppercase())
            })
            .map(str::to_string)
            .collect();

        let mut rs_files = Vec::new();
        collect_rs_files(&src_dir, &mut rs_files);
        let mut missing = BTreeSet::new();
        for file in rs_files {
            let content = std::fs::read_to_string(&file).expect("failed to read source file");
            let mut rest = content.as_str();
            while let Some(idx) = rest.find("IconName::") {
                rest = &rest[idx + "IconName::".len()..];
                let end = rest
                    .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .unwrap_or(rest.len());
                let variant = &rest[..end];
                if !variant.is_empty()
                    && variant
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_uppercase())
                    && !bundled.contains(variant)
                {
                    missing.insert(variant.to_string());
                }
            }
        }
        assert!(
            missing.is_empty(),
            "IconName variants used in GPUI src/ but missing from icon_assets!(AppLucideIcons, [...]) in main.rs: {:?}",
            missing
        );
    }
}
