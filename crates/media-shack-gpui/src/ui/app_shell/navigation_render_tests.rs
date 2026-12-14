//! Mount the real GPUI application with an isolated database. GPUI records
//! debug selectors only in debug builds with its test-support feature.
use super::{Backend, MediaShackApp, TabType};
use crate::ui::theme::Palette;
use gpui_kit::{component::Root, px, size, AppContext, Modifiers, TestAppContext, TestDispatcher};
use std::sync::Arc;

#[test]
fn native_workspace_navigation_reaches_both_rails_without_spurious_empty_states() {
    let _guard = crate::ui::theme::PALETTE_TEST_LOCK.lock().unwrap();
    let dir = std::env::temp_dir().join(format!("media-shack-navigation-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let backend = Arc::new(Backend::new_for_test(dir.clone()).unwrap());
    let a = backend.create_mock_stress_tab(100, true).unwrap();
    let b = backend.create_mock_stress_tab(120, false).unwrap();
    let empty = backend
        .create_queue_tab(Some("Empty".into()), Some(TabType::Encode))
        .unwrap();
    backend.select_queue_tab(&a.id).unwrap();

    let mut context = TestAppContext::build(TestDispatcher::new(0), None);
    context.update(|cx| {
        gpui_kit::init(cx);
        crate::ui::theme::apply_warm_charcoal_theme(cx);
    });
    let mut mounted = None;
    let (_, cx) = context.add_window_view(|window, cx| {
        let view = cx.new(|cx| MediaShackApp::new(backend.clone(), window, cx));
        mounted = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = mounted.unwrap();
    // The GPUI test API requires static selectors. Only three small strings
    // are retained for this test process.
    let tab = |id: &str| -> &'static str { Box::leak(format!("tab-{id}").into_boxed_str()) };
    let click = |cx: &mut gpui_kit::VisualTestContext, key| {
        let bounds = cx
            .debug_bounds(key)
            .unwrap_or_else(|| panic!("missing {key}"));
        cx.simulate_click(bounds.center(), Modifiers::default());
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    let first = tab(&a.id);
    let second = tab(&b.id);
    let last = tab(&empty.id);
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert_eq!(view.update(cx, |app, _| app.active_queue_id()), a.id);
    click(cx, second);
    assert_eq!(view.update(cx, |app, _| app.active_queue_id()), b.id);
    assert_eq!(
        view.update(cx, |app, _| app.active_rows().map(|rows| rows.len())),
        Some(120)
    );

    // Observe the frame before the asynchronous load and then a failed read.
    view.update(cx, |app, cx| {
        app.tab_rows_cache.remove(&b.id);
        app.loading_tab_id = Some(b.id.clone());
        app.rebuild_filtered_cache();
        cx.notify();
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("workspace-loading").is_some());
    assert!(cx.debug_bounds("empty-mode-Transcode").is_none());
    view.update(cx, |app, cx| {
        app.loading_tab_id = None;
        cx.notify();
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("workspace-load-error").is_some());
    assert!(cx.debug_bounds("empty-mode-Transcode").is_none());

    click(cx, first);
    click(cx, last);
    for (theme, accent, width) in [
        ("dark", "neutral", 1320.),
        ("dark", "sage", 820.),
        ("light", "sage", 820.),
        ("light", "neutral", 980.),
        ("high-contrast", "sage", 1320.),
        ("high-contrast", "neutral", 980.),
    ] {
        cx.update(|_, cx| {
            Palette::set_theme_mode(theme, Some(cx));
            Palette::set_accent_key(accent, Some(cx));
        });
        cx.simulate_resize(size(px(width), px(850.)));
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        for key in [
            "mode-Explore",
            "mode-Repair",
            "empty-mode-Explore",
            "empty-mode-Repair",
            "btn-toggle-sidebar",
        ] {
            let b = cx
                .debug_bounds(key)
                .unwrap_or_else(|| panic!("missing {key} at {width}"));
            assert!(
                b.origin.x >= px(0.) && b.right() <= px(width),
                "{key} at {width}: {b:?}"
            );
        }
    }
    click(cx, "empty-mode-Explore");
    assert_eq!(
        view.update(cx, |app, _| app.active_tab().unwrap().tab_type),
        TabType::Explore
    );
    click(cx, "mode-Transcode");
    assert_eq!(
        view.update(cx, |app, _| app.active_tab().unwrap().tab_type),
        TabType::Encode
    );
    assert_eq!(
        backend.ui_meta_snapshot().unwrap().active_queue_id,
        empty.id
    );
    assert!(view.update(cx, |app, _| app.status_message.is_none()));
    cx.simulate_resize(size(px(1320.), px(1600.)));
    view.update(cx, |app, cx| {
        app.settings.settings_tab_mounted = true;
        app.settings.settings_open = true;
        app.settings.ui_settings.show_status_bar = false;
        app.notify_settings_view(cx);
        cx.notify();
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    click(cx, "st-ac-neutral");
    assert_eq!(
        view.update(cx, |app, _| app.settings.ui_settings.accent.clone()),
        "neutral"
    );
    assert_eq!(Palette::accent_rgb(), Palette::neutral_rgb());
    let inline = |cx: &mut gpui_kit::VisualTestContext| {
        view.update(cx, |app, _| app.settings.ui_settings.show_inline_preview)
    };
    let before = inline(cx);
    click(cx, "st-show-inline-preview");
    assert_ne!(inline(cx), before);
    cx.simulate_keystrokes("space");
    cx.simulate_event(gpui_kit::KeyUpEvent {
        keystroke: gpui_kit::Keystroke::parse("space").unwrap(),
    });
    cx.run_until_parked();
    assert_eq!(inline(cx), before);
    // CPU usage is unavailable with the bottom status bar hidden. It must
    // not be actionable even when the user targets the apparent thumb.
    let cpu_before = view.update(cx, |app, _| app.settings.ui_settings.show_cpu_usage);
    click(cx, "st-show-cpu-usage");
    assert_eq!(
        view.update(cx, |app, _| app.settings.ui_settings.show_cpu_usage),
        cpu_before
    );
    Palette::set_theme_mode("dark", None);
    Palette::set_accent_key("sage", None);
    drop(context);
    std::fs::remove_dir_all(dir).unwrap();
}
