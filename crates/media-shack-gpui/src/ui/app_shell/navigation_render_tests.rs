//! Mount the real GPUI application with an isolated database. GPUI records
//! debug selectors only in debug builds with its test-support feature.
use super::{Backend, MediaShackApp, TabType};
use crate::ui::theme::Palette;
use gpui_kit::{component::Root, px, size, AppContext, Modifiers, TestAppContext, TestDispatcher};
use std::sync::Arc;

// GPUI's TestWindow does not implement native moves. Count the handoff after
// real hit-testing and exercise both caption layouts on either CI host.
pub(super) struct TitlebarProbe {
    pub macos: bool,
    pub moves: std::cell::Cell<usize>,
}
impl gpui_kit::Global for TitlebarProbe {}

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
    verify_titlebar(cx, &view, &backend);
    Palette::set_theme_mode("dark", None);
    Palette::set_accent_key("sage", None);
    drop(context);
    std::fs::remove_dir_all(dir).unwrap();
}

fn verify_titlebar(
    cx: &mut gpui_kit::VisualTestContext,
    view: &gpui_kit::Entity<MediaShackApp>,
    backend: &Backend,
) {
    use gpui_kit::{point, MouseButton, VisualTestContext};
    let draw = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    let drag = |cx: &mut VisualTestContext, id| {
        let pos = cx.debug_bounds(id).unwrap().center();
        cx.simulate_mouse_down(pos, MouseButton::Left, Modifiers::default());
        let end = point(pos.x + px(4.), pos.y);
        cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        draw(cx);
    };
    for (macos, width, many, status) in [
        (true, 1320., false, true),
        (true, 820., true, false),
        (false, 820., true, false),
        (false, 1320., true, true),
    ] {
        if many && backend.ui_meta_snapshot().unwrap().queues.len() < 12 {
            for n in 0..16 {
                backend
                    .create_queue_tab(Some(format!("Long queue {n:02}")), Some(TabType::Encode))
                    .unwrap();
            }
        }
        cx.update(|_, cx| {
            cx.set_global(TitlebarProbe {
                macos,
                moves: Default::default(),
            });
        });
        cx.simulate_resize(size(px(width), px(680.)));
        view.update(cx, |app, cx| {
            app.settings.settings_open = false;
            app.settings.ui_settings.show_status_bar = status;
            app.reload_meta_only(cx);
            cx.notify();
        });
        draw(cx);
        // GPUI reports scroll extents after layout.
        draw(cx);
        let strip = cx.debug_bounds("titlebar-tab-strip").unwrap();
        let plus = cx.debug_bounds("btn-new-tab").unwrap();
        let trailing = cx.debug_bounds("titlebar-drag-trailing").unwrap();
        let tabs = cx.debug_bounds("tabs-scroll-strip").unwrap();
        assert_eq!(strip.size, size(px(width), px(40.)));
        assert_eq!(plus.size, size(px(32.), px(32.)));
        assert_eq!(plus.center().y, px(22.));
        assert!(
            tabs.right() <= plus.left() && tabs.size.width >= px(360.),
            "{tabs:?}, {plus:?}"
        );
        assert!(
            plus.right() <= trailing.left() && trailing.size.width >= px(48.),
            "{plus:?}, {trailing:?}"
        );
        assert!(trailing.top() >= px(6.) && trailing.bottom() <= strip.bottom());
        // In GPUI the updater belongs to Settings, never the window chrome.
        // Check both progress and varying label lengths with overflowing tabs.
        if many {
            for (phase, pct) in [
                ("Checking…", None),
                ("Updating…", Some(0_u64)),
                ("Updating…", Some(99)),
                ("Installing…", Some(100)),
                ("Update download failed; click to try again", None),
                ("Up to date", None),
            ] {
                view.update(cx, |app, cx| {
                    app.settings.update_checking = phase == "Checking…";
                    app.settings.update_badge_text = phase.to_string();
                    app.tasks_ui.updating = pct.is_some();
                    app.tasks_ui.update_progress =
                        pct.map(|n| crate::updater::UpdateDownloadProgress {
                            downloaded_bytes: n,
                            total_bytes: Some(100),
                            percent: Some(n as f64),
                            status: if n == 100 {
                                "installing"
                            } else {
                                "downloading"
                            }
                            .into(),
                        });
                    cx.notify();
                });
                draw(cx);
                assert_eq!(cx.debug_bounds("btn-new-tab"), Some(plus), "{phase}");
                assert_eq!(cx.debug_bounds("titlebar-drag-trailing"), Some(trailing));
            }
        }
        let end = if macos {
            let leading = cx.debug_bounds("titlebar-drag-leading").unwrap();
            assert!(
                leading.left() >= px(78.)
                    && leading.size.width >= px(28.)
                    && leading.right() <= tabs.left()
            );
            assert!(cx.debug_bounds("btn-win-close").is_none());
            drag(cx, "titlebar-drag-leading");
            px(width - 12.)
        } else {
            assert!(cx.debug_bounds("titlebar-drag-leading").is_none());
            let min = cx.debug_bounds("btn-win-minimize").unwrap();
            let max = cx.debug_bounds("btn-win-maximize").unwrap();
            let close = cx.debug_bounds("btn-win-close").unwrap();
            assert_eq!(min.size, size(px(46.), px(40.)));
            assert_eq!(min.right(), max.left());
            assert_eq!(max.right(), close.left());
            assert_eq!(close.right(), strip.right());
            min.left()
        };
        if status {
            assert_eq!(trailing.right(), end);
        } else {
            let settings = cx.debug_bounds("btn-open-settings-tab-top").unwrap();
            assert!(trailing.right() <= settings.left() && settings.right() <= end);
        }
        if many {
            let left = cx.debug_bounds("btn-tab-scroll-left").unwrap();
            let right = cx.debug_bounds("btn-tab-scroll-right").unwrap();
            assert!(
                left.right() <= tabs.left()
                    && tabs.right() <= right.left()
                    && right.right() <= plus.left()
            );
            let x = |cx: &mut VisualTestContext| {
                view.update(cx, |app, _| app.tab_strip_scroll_handle.offset().x)
            };
            let before = x(cx);
            let arrow = if before < px(-1.) { left } else { right };
            cx.simulate_click(arrow.center(), Modifiers::default());
            draw(cx);
            assert_ne!(x(cx), before);
        }
        let count = backend.ui_meta_snapshot().unwrap().queues.len();
        drag(cx, "titlebar-drag-trailing");
        assert_eq!(backend.ui_meta_snapshot().unwrap().queues.len(), count);
        // This point is inside the new circle and outside the former 26px hit box.
        cx.simulate_click(
            point(plus.right() - px(1.), plus.center().y),
            Modifiers::default(),
        );
        draw(cx);
        assert_eq!(backend.ui_meta_snapshot().unwrap().queues.len(), count + 1);
        assert_eq!(
            cx.update(|_, cx| cx.global::<TitlebarProbe>().moves.get()),
            if macos { 2 } else { 0 }
        );
        eprintln!(
            "titlebar macos={macos} width={width} tabs={} plus={plus:?} gap={trailing:?}",
            count
        );
    }
}

#[test]
fn tall_modal_controls_remain_reachable_when_resized() {
    use crate::models::{CleanupCandidate, CleanupOutcome};
    use crate::ui::palette::{BatchReviewAction, BatchReviewItem, BatchReviewModalState};
    use gpui_kit::{point, ScrollDelta, ScrollEvent, VisualTestContext};
    let _guard = crate::ui::theme::PALETTE_TEST_LOCK.lock().unwrap();
    let dir = std::env::temp_dir().join(format!("media-shack-modals-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let backend = Arc::new(Backend::new_for_test(dir.clone()).unwrap());
    let tab = backend.create_mock_stress_tab(10, true).unwrap();
    backend.select_queue_tab(&tab.id).unwrap();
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
    let draw = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    let wheel = |cx: &mut VisualTestContext, position| {
        cx.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(-5000.))),
            ..Default::default()
        });
        draw(cx);
    };
    draw(cx);
    let id = view.update(cx, |app, _| app.active_rows().unwrap()[0].id.clone());
    cx.update(|window, cx| {
        view.update(cx, |app, cx| {
            app.open_job_recipe_modal(&id, None, window, cx);
            app.transcode.job_edit_can_apply = false;
            app.transcode.job_edit_can_requeue = true;
            app.transcode.job_edit_file_name = "Long video title ".repeat(32);
            app.transcode.job_edit_recipe.container = crate::models::ContainerFormat::Mp4;
        })
    });
    let sizes = [(1320., 900.), (820., 520.), (680., 410.), (520., 360.)];
    let check_bounds = |w,
                        h,
                        panel: gpui_kit::Bounds<gpui_kit::Pixels>,
                        body: gpui_kit::Bounds<gpui_kit::Pixels>,
                        footer: gpui_kit::Bounds<gpui_kit::Pixels>| {
        assert!(panel.left() >= px(0.) && panel.top() >= px(0.));
        assert!(panel.right() <= px(w) && panel.bottom() <= px(h));
        assert!(
            body.size.height > px(74.),
            "no usable scroll region: {body:?}"
        );
        assert!(body.top() > panel.top() && body.bottom() <= footer.top());
        assert!(footer.bottom() <= panel.bottom() && footer.right() <= panel.right());
    };
    for (w, h) in sizes {
        cx.simulate_resize(size(px(w), px(h)));
        draw(cx);
        draw(cx);
        let handle = view.update(cx, |app, _| app.transcode.job_edit_scroll_handle.clone());
        let bounds = handle.bounds();
        check_bounds(
            w,
            h,
            cx.debug_bounds("recipe-panel").unwrap(),
            bounds,
            cx.debug_bounds("recipe-footer").unwrap(),
        );
        cx.simulate_keystrokes("home");
        draw(cx);
        assert_eq!(handle.offset().y, px(0.));
        cx.simulate_keystrokes("pagedown");
        draw(cx);
        assert!(handle.offset().y < px(0.));
        cx.simulate_keystrokes("home");
        draw(cx);
        wheel(cx, bounds.center());
        let end = cx.debug_bounds("recipe-destination").unwrap();
        assert!(handle.max_offset().y > px(0.));
        assert_eq!(handle.offset().y, -handle.max_offset().y);
        assert!(
            end.bottom() <= bounds.bottom() + px(1.) && end.top() >= bounds.top() - px(1.),
            "destination {end:?} is outside {bounds:?}"
        );
        view.update(cx, |app, cx| {
            app.transcode.job_edit_recipe.crf = 22;
            cx.notify();
        });
        draw(cx);
        assert_eq!(
            handle.offset().y,
            -handle.max_offset().y,
            "ordinary redraw reset recipe"
        );
        eprintln!(
            "Recipe {w}x{h}: range={:?}, viewport={:?}, destination={end:?}",
            handle.max_offset().y,
            bounds
        );
    }
    view.update(cx, |app, cx| {
        app.transcode.job_edit_id = None;
        app.transcode.batch_resolve_open = true;
        app.transcode.batch_resolve_confirm_perm_delete = true;
        app.transcode.batch_resolve_candidates = (0..80)
            .map(|i| CleanupCandidate {
                job_id: format!("synthetic-{i}"),
                queue_id: tab.id.clone(),
                source_path: format!("mock://long-{i}.avi"),
                output_path: format!("mock://long-{i}.mkv"),
                input_bytes: 1234,
                output_bytes: 940,
                source_volume_id: "synthetic".into(),
                codec_label: "AV1".into(),
                eligible: true,
                full_decode_verified: true,
                has_approved_conversions: false,
                ineligibility_reason: None,
                cleanup_outcome: CleanupOutcome::Pending,
                trash_supported: false,
                trash_note: Some("Mock volume".into()),
            })
            .collect();
        cx.notify();
    });
    for (w, h) in sizes {
        cx.simulate_resize(size(px(w), px(h)));
        draw(cx);
        draw(cx);
        let panel = cx.debug_bounds("review-panel").unwrap();
        let footer = cx.debug_bounds("review-footer").unwrap();
        let handle = view.update(cx, |app, _| {
            app.transcode.batch_resolve_scroll_handle.clone()
        });
        cx.simulate_keystrokes("home");
        draw(cx);
        cx.simulate_keystrokes("pagedown");
        draw(cx);
        let page = handle.offset();
        wheel(cx, handle.bounds().center());
        wheel(cx, handle.bounds().center());
        let actions = cx.debug_bounds("review-actions").unwrap();
        check_bounds(w, h, panel, handle.bounds(), footer);
        assert!(page.y < px(0.));
        assert!(
            actions.top() >= handle.bounds().top() - px(1.)
                && actions.bottom() <= handle.bounds().bottom() + px(1.)
        );
        assert_eq!(handle.offset().y, -handle.max_offset().y);
        eprintln!("Review {w}x{h}: panel={panel:?}, footer={footer:?}, viewport={:?}, max={:?}, key={page:?}, wheel={:?}, actions={actions:?}",handle.bounds(),handle.max_offset(),handle.offset());
    }
    view.update(cx, |app, cx| {
        app.transcode.batch_resolve_open = false;
        app.transcode.batch_review_modal = Some(BatchReviewModalState {
            action: BatchReviewAction::DeleteOutputs {
                move_to_trash: false,
            },
            prev_ok: 2,
            prev_total: 42,
            other_errors: vec!["A long failure message. ".repeat(24)],
            busy: false,
            items: (0..40)
                .map(|i| BatchReviewItem {
                    job_id: i.to_string(),
                    label: format!("Output {i}"),
                    reason: "Changed since the review.".repeat(4),
                    token: "fixture".into(),
                })
                .collect(),
        });
        cx.notify();
    });
    for (w, h) in sizes {
        cx.simulate_resize(size(px(w), px(h)));
        draw(cx);
        draw(cx);
        let panel = cx.debug_bounds("review-confirm-panel").unwrap();
        let footer = cx.debug_bounds("review-confirm-footer").unwrap();
        let handle = view.update(cx, |app, _| {
            app.transcode.batch_review_scroll_handle.clone()
        });
        cx.simulate_keystrokes("home");
        draw(cx);
        cx.simulate_keystrokes("end");
        draw(cx);
        check_bounds(w, h, panel, handle.bounds(), footer);
        assert!(handle.max_offset().y > px(0.));
        assert_eq!(handle.offset().y, -handle.max_offset().y);
        eprintln!("Confirmation {w}x{h}: panel={panel:?}, footer={footer:?}, viewport={:?}, max={:?}, offset={:?}",handle.bounds(),handle.max_offset(),handle.offset());
    }
    drop(view);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn queue_preset_activation_is_quiet_and_failed_apply_remains_actionable() {
    let _guard = crate::ui::theme::PALETTE_TEST_LOCK.lock().unwrap();
    let dir = std::env::temp_dir().join(format!("media-shack-preset-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let backend = Arc::new(Backend::new_for_test(dir.clone()).unwrap());
    let queue = backend.create_mock_stress_tab(8, false).unwrap();
    backend.select_queue_tab(&queue.id).unwrap();
    let mut recipe = queue.recipe.clone();
    recipe.crf = 27;
    let preset = backend.save_named_preset("Quiet", &recipe).unwrap();
    let stale = backend.save_named_preset("Missing", &recipe).unwrap();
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
    cx.simulate_resize(size(px(1400.), px(1150.)));
    view.update(cx, |app, cx| {
        app.sidebar_open = true;
        app.sidebar_tab = super::SidebarTab::Setup;
        cx.notify();
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let click = |cx: &mut gpui_kit::VisualTestContext, id: &str| {
        let key: &'static str = Box::leak(format!("preset-{id}").into_boxed_str());
        let bounds = cx
            .debug_bounds(key)
            .unwrap_or_else(|| panic!("missing {key}"));
        cx.simulate_click(bounds.center(), Modifiers::default());
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    let before = view.update(cx, |app, _| app.message_history.len());
    click(cx, &preset.id);
    view.update(cx, |app, _| {
        let applied = &app.active_tab().unwrap().recipe;
        assert_eq!(applied.preset_name.as_deref(), Some("Quiet"));
        assert_eq!(applied.crf, 27);
        assert_eq!(app.message_history.len(), before);
        assert!(app.status_message.is_none());
    });
    // Simulate a preset disappearing between drawing the chip and activating it.
    backend.delete_named_preset(&stale.id).unwrap();
    click(cx, &stale.id);
    view.update(cx, |app, _| {
        assert!(app.status_is_error && app.status_message.is_some());
        assert_eq!(app.message_history.len(), before + 1);
        assert!(app.message_history[0].is_error);
        assert_eq!(
            app.active_tab().unwrap().recipe.preset_name.as_deref(),
            Some("Quiet")
        );
    });
    drop(view);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn tab_tables_follow_stable_ids_across_real_navigation_and_reopen() {
    use super::state::{SearchMode, SortBy, ViewDisplayMode};
    let _guard = crate::ui::theme::PALETTE_TEST_LOCK.lock().unwrap();
    let dir = std::env::temp_dir().join(format!("media-shack-tables-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let backend = Arc::new(Backend::new_for_test(dir.clone()).unwrap());
    let a = backend.create_mock_stress_tab(100, true).unwrap();
    let b = backend.create_mock_stress_tab(100, false).unwrap();
    backend.select_queue_tab(&a.id).unwrap();
    // Same label, same clip names, different resource IDs. Migrate legacy
    // preferences to the original active ID, never all of the new tabs.
    backend
        .save_ui_filters("gpui", serde_json::json!({"search_mode":"path"}))
        .unwrap();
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
    let key = |prefix: &str, id: &str| -> &'static str {
        Box::leak(format!("{prefix}-{id}").into_boxed_str())
    };
    let click = |cx: &mut gpui_kit::VisualTestContext, key| {
        let bounds = cx
            .debug_bounds(key)
            .unwrap_or_else(|| panic!("missing {key}"));
        cx.simulate_click(bounds.center(), Modifiers::default());
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    cx.simulate_resize(size(px(1530.), px(920.)));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let first = key("tab", &a.id);
    let second = key("tab", &b.id);
    cx.update(|window, cx| {
        view.update(cx, |app, cx| {
            assert_eq!(app.filter.search_mode, SearchMode::Path);

            app.filter
                .text_rule_input
                .update(cx, |s, cx| s.set_value("not yet submitted", window, cx));
            app.filter.sort_by = SortBy::SizeDesc;
            app.transcode.video_col_widths.codec = 112.;
            app.transcode.show_res_col = false;
            app.queue_ui.visible_cols.recipe = false;
            app.queue_ui.open_log_job_ids.insert("A-only".into());
            app.persist_ui_filters();
        })
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    click(cx, "enc-search-field");
    cx.simulate_input("CLIP_00000");
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert_eq!(view.update(cx, |app, _|app.filter.search_query.clone()), "CLIP_00000");
    click(cx, "enc-view-gallery");
    assert_eq!(
        view.update(cx, |app, _| app.transcode.view_display_mode),
        ViewDisplayMode::Gallery
    );
    click(cx, "btn-strip-queue");
    assert!(view.update(cx, |app, _| app.transcode.queue_view_active));
    let late = backend.ui_meta_snapshot().unwrap();
    let original_a = backend.load_tab_rows(&a.id).unwrap();
    let generation = view.update(cx, |app, _| app.tab_rows_load_gen.get(&a.id).copied());
    click(cx, second);
    view.update(cx, |app, cx| {
        assert_eq!(app.active_queue_id(), b.id);
        assert!(app.filter.search_input.read(cx).value().is_empty());
        assert!(app.filter.text_rule_input.read(cx).value().is_empty());
        assert_eq!(app.filter.search_mode, SearchMode::Name);
        assert_eq!(app.filter.sort_by, SortBy::Order);
        assert!(app.transcode.show_res_col && app.queue_ui.visible_cols.recipe);
        assert!(app.queue_ui.open_log_job_ids.is_empty());
        assert!(!app.transcode.queue_view_active);
        assert_eq!(app.transcode.view_display_mode, ViewDisplayMode::List);
        assert_eq!(app.filter.cached_filtered_indices.len(), 100);
        // Removal in A reads its snapshot first, then completes after B's
        // selection write has already left the navigation queue.
        let selected_b = app.tab_rows_cache[&b.id][0].id.clone();
        app.selected_ids.insert(selected_b.clone());
        assert!(!app.finish_table_write(&a.id, generation, late.clone(), original_a, cx));
        assert_eq!(app.active_queue_id(), b.id);
        assert!(app.selected_ids.contains(&selected_b));
        assert_eq!(app.filter.cached_filtered_indices.len(), 100);
        app.filter.search_mode = SearchMode::Regex;
        app.filter.sort_by = SortBy::NameDesc;
        app.persist_ui_filters();
    });
    click(cx, first);
    view.update(cx, |app, cx| {
        assert_eq!(app.active_queue_id(), a.id);
        assert_eq!(
            app.filter.search_input.read(cx).value().as_ref(),
            "CLIP_00000"
        );
        assert_eq!(
            app.filter.text_rule_input.read(cx).value().as_ref(),
            "not yet submitted"
        );
        assert_eq!(app.filter.search_mode, SearchMode::Path);
        assert_eq!(app.filter.cached_filtered_indices.len(), 10);
        assert_eq!(app.filter.sort_by, SortBy::SizeDesc);
        assert_eq!(app.transcode.video_col_widths.codec, 112.);
        assert!(!app.transcode.show_res_col && !app.queue_ui.visible_cols.recipe);
        assert!(app.transcode.queue_view_active);
        assert_eq!(app.transcode.view_display_mode, ViewDisplayMode::Gallery);
    });
    // Queue transitions without waiting for navigation writes. The latest
    // owner is visible immediately and still owns it after snapshots settle.
    cx.update(|window, cx| {
        view.update(cx, |app, cx| {
            app.select_resource_tab(&b.id, window, cx);
            assert_eq!(app.filter.sort_by, SortBy::NameDesc);
            app.select_resource_tab(&a.id, window, cx);
            assert_eq!(app.filter.sort_by, SortBy::SizeDesc);
        })
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert_eq!(backend.ui_meta_snapshot().unwrap().active_queue_id, a.id);
    let saved = backend.get_ui_filters().unwrap();
    assert_eq!(saved["gpui"]["tabs"][&a.id]["search_mode"], "path");
    assert_eq!(saved["gpui"]["tabs"][&b.id]["search_mode"], "regex");
    view.update(cx, |app, cx| {
        // A→B→A must reject a result from before the latest load even if
        // the underlying queue ID matches again.
        let older = app.tab_rows_load_gen.get(&a.id).copied();
        app.ensure_tab_rows_loaded(&a.id, true, cx);
        assert!(!app.finish_table_write(&a.id, older, late.clone(), Vec::new(), cx));
        assert_eq!(app.filter.cached_filtered_indices.len(), 10);
    });
    cx.run_until_parked();
    click(cx, key("close", &b.id));
    view.update(cx, |app, cx| {
        assert!(!app.finish_table_write(&b.id, None, late, Vec::new(), cx));
        assert!(!app.tab_rows_cache.contains_key(&b.id));
    });
    assert!(backend.get_ui_filters().unwrap()["gpui"]["tabs"]
        .get(&b.id)
        .is_none());
    click(cx, "btn-new-tab");
    view.update(cx, |app, cx| {
        assert_ne!(app.active_queue_id(), a.id);
        assert!(app.filter.search_input.read(cx).value().is_empty());
        assert_eq!(app.filter.search_mode, SearchMode::Name);
        assert!(!app.transcode.queue_view_active);
        assert!(app.filter.cached_filtered_indices.is_empty());
    });
    click(cx, first);
    assert!(view.update(cx, |app, _| app.transcode.queue_view_active));
    drop(context);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn playground_picker_keeps_full_cards_and_selection_for_large_tabs() {
    use gpui_kit::{point, PlatformInput, ScrollDelta, ScrollEvent, ScrollSource, TouchPhase};
    let _guard = crate::ui::theme::PALETTE_TEST_LOCK.lock().unwrap();
    let dir = std::env::temp_dir().join(format!("media-shack-picker-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let backend = Arc::new(Backend::new_for_test(dir.clone()).unwrap());
    let a = backend.create_mock_stress_tab(226, true).unwrap();
    let b = backend.create_mock_stress_tab(100, false).unwrap();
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
    let draw = |cx: &mut gpui_kit::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    let click = |cx: &mut gpui_kit::VisualTestContext, key| {
        let bounds = cx
            .debug_bounds(key)
            .unwrap_or_else(|| panic!("missing {key}"));
        cx.simulate_click(bounds.center(), Modifiers::default());
        draw(cx);
    };
    cx.simulate_resize(size(px(1320.), px(780.)));
    draw(cx);
    click(cx, "mode-Playground");
    // Mock stress rows are excluded by design. Give the renderer synthetic
    // paths only in its in-memory projection, not links to any user media.
    let path = |i: usize| {
        dir.join(format!("Clip-{i:03}.mp4"))
            .to_string_lossy()
            .to_string()
    };
    view.update(cx, |app, cx| {
        let rows = Arc::make_mut(app.tab_rows_cache.get_mut(&a.id).unwrap());
        assert_eq!(rows.len(), 226);
        for (i, row) in rows.iter_mut().enumerate() {
            row.source_path = path(i);
            row.video_codec = if i == 225 { "hevc" } else { "h264" }.into();
        }
        app.playground_ui.source_paths = vec![path(0)];
        app.playground_ui.source_path = path(0);
        cx.notify();
    });
    draw(cx);
    for (width, height) in [(1320., 780.), (820., 520.)] {
        cx.simulate_resize(size(px(width), px(height)));
        draw(cx);
        let t = std::time::Instant::now();
        click(cx, "pg-pick-list-btn");
        let grid = cx.debug_bounds("pg-picker-grid-scroll").unwrap();
        let first = cx.debug_bounds("pg-picker-card-0").unwrap();
        let footer = cx.debug_bounds("pg-picker-confirm").unwrap();
        eprintln!(
            "{width}px: open {:?} grid {grid:?} first {first:?} footer {footer:?} last {:?}",
            t.elapsed(),
            cx.debug_bounds("pg-picker-card-225")
        );
        assert!(first.size.height > px(135.));
        assert!(first.top() >= grid.top() && first.bottom() <= grid.bottom());
        assert!(footer.top() >= grid.bottom() && footer.bottom() < px(height));
        assert!(cx.debug_bounds("pg-picker-card-225").is_none());
        click(cx, "pg-picker-card-1");
        cx.update(|window, cx| {
            window.dispatch_event(
                PlatformInput::Scroll(ScrollEvent {
                    position: grid.center(),
                    delta: ScrollDelta::Pixels(point(px(0.), px(-40000.))),
                    modifiers: Default::default(),
                    touch_phase: TouchPhase::Moved,
                    source: ScrollSource::Pointer,
                }),
                cx,
            );
        });
        draw(cx);
        let last = cx.debug_bounds("pg-picker-card-225").unwrap();
        assert!(last.center().y < grid.bottom() && last.center().y > grid.top());
        click(cx, "pg-picker-card-225");
        cx.simulate_input("hevc");
        draw(cx);
        assert!(cx.debug_bounds("pg-picker-card-0").is_some());
        assert!(cx.debug_bounds("pg-picker-card-1").is_none());
        assert_eq!(
            view.update(cx, |app, _| app.playground_ui.picker_selected.len()),
            2
        );
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(cx.debug_bounds("pg-picker-modal").is_none());
        click(cx, "pg-pick-list-btn");
        assert!(cx.debug_bounds("pg-picker-card-2").is_some());
        assert!(view.update(cx, |app, _| app.playground_ui.picker_selected.is_empty()));
        click(cx, "pg-picker-card-0");
        click(cx, "pg-picker-confirm");
        assert_eq!(
            view.update(cx, |app, _| app.playground_ui.source_paths.clone()),
            vec![path(0)]
        );
    }
    click(cx, "pg-pick-list-btn");
    click(cx, "pg-picker-card-1");
    // A switch arriving while the modal is open must clear the old owner.
    cx.update(|window, cx| {
        view.update(cx, |app, cx| {
            app.select_resource_tab(&b.id, window, cx);
            assert_eq!(app.active_queue_id(), b.id);
            assert!(!app.playground_ui.picker_open);
            assert!(app.playground_ui.picker_selected.is_empty());
            assert!(app.playground_ui.source_paths.is_empty());
        })
    });
    draw(cx);
    assert!(cx.debug_bounds("pg-picker-modal").is_none());
    drop(context);
    drop(backend);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn native_private_ui_launch_shows_only_synthetic_tabs_and_blocks_file_access() {
    // Activation is process-wide by design. Never alter the caller's environment,
    // test other cases with private mode enabled, or consult a real app profile.
    const CHILD: &str = "MS_TEST_PRIVATE_GPUI";
    if std::env::var_os(CHILD).is_none() {
        let temp = std::env::temp_dir().join(format!("ms-decoy-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&temp).unwrap();
        std::fs::write(temp.join("media_shack.db"), b"not an app profile").unwrap();
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "ui::app_shell::navigation_render_tests::native_private_ui_launch_shows_only_synthetic_tabs_and_blocks_file_access", "--nocapture"])
            .env("MEDIA_SHACK_DATA_DIR",&temp)
            .env(CHILD,"1")
            .output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(String::from_utf8_lossy(&result.stderr).contains("PASS: isolated GPUI"));
        assert_eq!(std::fs::read_dir(&temp).unwrap().count(), 1);
        assert_eq!(
            std::fs::read(temp.join("media_shack.db")).unwrap(),
            b"not an app profile"
        );
        std::fs::remove_dir_all(temp).unwrap();
        return;
    }
    use media_shack_core::ui_test_window::{UiTestWindow, TEST_ONLY};
    let guard = UiTestWindow::from_args(
        &["media-shack-gpui".into(), "--ui-test-window".into()],
        "GPUI",
    )
    .unwrap()
    .unwrap();
    assert!(guard.title.starts_with("Media Shack UI Test - GPUI - "));
    let (state, lock) = Backend::acquire_startup_lock().unwrap();
    let root = state.parent().unwrap().to_path_buf();
    let backend = Backend::start_with_lock(state, lock).unwrap();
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
    let draw = |cx: &mut gpui_kit::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    cx.simulate_resize(size(px(1200.), px(760.)));
    draw(cx);
    view.update(cx, |app, cx| {
        assert_eq!(app.active_tab().unwrap().name, "UI Test · 226 clips");
        let rows = app.active_rows().unwrap();
        assert_eq!(rows.len(), 226);
        assert!(rows
            .iter()
            .all(|r| std::path::Path::new(&r.source_path).starts_with(root.join("clips"))));
        app.trigger_add_files(cx);
        assert_eq!(app.status_message.as_deref(), Some(TEST_ONLY));
        assert!(app.import_progress.is_none());
    });
    for key in ["mode-Playground", "pg-pick-list-btn"] {
        let bounds = cx
            .debug_bounds(key)
            .unwrap_or_else(|| panic!("missing {key}"));
        cx.simulate_click(bounds.center(), Modifiers::default());
        draw(cx);
    }
    assert!(cx.debug_bounds("pg-picker-card-0").is_some());
    cx.simulate_input("Synthetic 226");
    draw(cx);
    assert!(cx.debug_bounds("pg-picker-card-0").is_some());
    assert!(cx.debug_bounds("pg-picker-card-1").is_none());
    eprintln!("PASS: isolated GPUI startup, synthetic tab, blocked file prompt and picker");
}

#[test]
fn native_appearance_font_changes_live_survives_restart_and_keeps_table_size() {
    use crate::ui::typography;
    use gpui_kit::component::Theme;
    let _guard = crate::ui::theme::PALETTE_TEST_LOCK.lock().unwrap();
    let dir = std::env::temp_dir().join(format!("ms-font-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    for stage in 0..3 {
        let backend = Arc::new(Backend::new_for_test(dir.clone()).unwrap());
        if stage == 0 {
            backend.create_mock_stress_tab(100, true).unwrap();
            // Simulate an older persisted settings row before the font field existed.
            backend
                .scheduler
                .db
                .set_setting(
                    "ui_settings",
                    &serde_json::json!({
                        "table_font_size": 13, "accent":"neutral", "theme":"dark"
                    }),
                )
                .unwrap();
        } else if stage == 2 {
            let mut damaged = backend.load_ui_settings();
            damaged.interface_font = "url(https://invalid.test/font.woff2)".into();
            backend.save_ui_settings(&damaged).unwrap();
        }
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
        let draw = |cx: &mut gpui_kit::VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
        };
        let family = |cx: &mut gpui_kit::VisualTestContext| {
            cx.update(|_, cx| {
                let face = typography::interface(cx);
                assert!(face.fallbacks.is_some());
                assert_eq!(face.family, Theme::global(cx).font_family);
                face.family.to_string()
            })
        };
        cx.simulate_resize(size(px(860.), px(720.)));
        draw(cx);
        assert_eq!(
            family(cx),
            if stage == 1 { ".SystemUIFont" } else { "Inter" }
        );
        assert_eq!(backend.load_ui_settings().table_font_size, 13);
        if stage != 0 {
            continue;
        }
        view.update(cx, |app, cx| {
            app.settings.settings_tab_mounted = true;
            app.settings.settings_open = true;
            app.notify_settings_view(cx);
            cx.notify();
        });
        draw(cx);
        let before = cx.debug_bounds("btn-new-tab").unwrap();
        for (key, expected) in [
            ("st-font-system", Some(".SystemUIFont")),
            ("st-font-verdana", None),
            ("st-font-arial", None),
            ("st-font-inter", Some("Inter")),
            ("st-font-system", Some(".SystemUIFont")),
        ] {
            let b = cx
                .debug_bounds(key)
                .unwrap_or_else(|| panic!("missing {key}"));
            assert!(
                b.left() >= px(0.) && b.right() <= px(860.) && b.bottom() <= px(720.),
                "{key} offscreen {b:?}"
            );
            cx.simulate_click(b.center(), Modifiers::default());
            draw(cx);
            let selected = backend.load_ui_settings();
            assert_eq!(selected.interface_font, key.trim_start_matches("st-font-"));
            assert_eq!(selected.table_font_size, 13);
            if let Some(expected) = expected {
                assert_eq!(family(cx), expected);
            } else {
                assert!(["Arial", "Verdana", "Inter"].contains(&family(cx).as_str()));
            }
            assert_eq!(cx.debug_bounds("btn-new-tab").unwrap().size, before.size);
        }
        cx.update(|_, cx| Palette::set_theme_mode("high-contrast", Some(cx)));
        draw(cx);
        assert_eq!(family(cx), ".SystemUIFont");
        assert!(view.update(cx, |app, _| app.status_message.is_none()));
    }
    Palette::set_theme_mode("dark", None);
    Palette::set_accent_key("sage", None);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn native_cache_switch_uses_real_worker_and_one_background_snapshot() {
    use media_shack_core::cache_crypto::{cache_writer, read_cache_file_bytes};
    use std::time::{Duration, Instant};
    let _guard = crate::ui::theme::PALETTE_TEST_LOCK.lock().unwrap();
    let dir = std::env::temp_dir().join(format!("media-shack-cache-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut isolated = Backend::new_for_test(dir.clone()).unwrap();
    isolated.connect_test_events();
    let backend = Arc::new(isolated);
    let a = backend.create_mock_stress_tab(12, true).unwrap();
    let b = backend.create_mock_stress_tab(14, false).unwrap();
    backend.select_queue_tab(&a.id).unwrap();
    let db = &backend.scheduler.db;
    let poster = media_shack_core::cache::posters_dir(db).join("sample.jpg");
    let protected = poster.with_extension("msenc");
    let bytes = [0xff, 0xd8, 0xff, 0xdb, 1, 2, 3];
    std::fs::create_dir_all(poster.parent().unwrap()).unwrap();
    std::fs::write(&poster, bytes).unwrap();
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
    let draw = |cx: &mut gpui_kit::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    let click = |cx: &mut gpui_kit::VisualTestContext, key| {
        let area = cx.debug_bounds(key).unwrap_or_else(|| panic!("missing {key}"));
        cx.simulate_click(area.center(), Modifiers::default());
        draw(cx);
    };
    let settings = |cx: &mut gpui_kit::VisualTestContext| {
        view.update(cx, |app, cx| {
            app.settings.settings_tab_mounted = true;
            app.settings.settings_open = true;
            app.settings.ui_settings.show_status_bar = true;
            app.notify_settings_view(cx);
            cx.notify();
        });
        draw(cx);
    };
    let poll = |cx: &mut gpui_kit::VisualTestContext, expected: &str| {
        let begin = Instant::now();
        loop {
            cx.executor().advance_clock(Duration::from_millis(130));
            draw(cx);
            let state = view.update(cx, |app, _| app.tasks_ui.preview_conversion()
                .map(|t| t.state.clone()).unwrap_or_default());
            if state == expected { break; }
            assert!(begin.elapsed() < Duration::from_secs(5), "expected {expected}, last state: {state}, tasks: {:?}", backend.tasks_list());
            std::thread::sleep(Duration::from_millis(15));
        }
    };
    cx.simulate_resize(size(px(1240.), px(5000.)));
    draw(cx);
    settings(cx);
    view.update(cx, |app, cx| {
        assert!(app.tasks_ui.loaded);
        assert!(app.settings.cache_overview.is_some());
        app.settings.resource_downloading = Some("ffmpeg".into());
        app.preview.preview_frame_loading = true;
        app.preview.poster_bg_loading_active = true;
        app.loading_tab_id = Some(a.id.clone());
        assert_eq!(app.background_activity().summary, "1 running");
        app.loading_tab_id = None;
        cx.notify();
    });
    draw(cx);
    let writer = cache_writer(db).unwrap();
    click(cx, "st-privacy-encrypt-images");
    poll(cx, "running");
    assert!(cx.debug_bounds("privacy-conversion-status").is_some());
    assert!(cx.debug_bounds("cache-conversion-status").is_none());
    // Repeated pointer/Space and the second entry point cannot start a second operation.
    click(cx, "st-cache-encrypt-images");
    cx.simulate_keystrokes("space");
    cx.simulate_event(gpui_kit::KeyUpEvent { keystroke: gpui_kit::Keystroke::parse("space").unwrap() });
    draw(cx);
    assert_eq!(backend.tasks_list().unwrap().len(), 1);
    view.update(cx, |app, _| {
        assert!(app.tasks_ui.conversion_busy());
        assert!(app.settings.cache_overview.as_ref().unwrap().preferences.encrypt_image_caches);
        let activity = app.background_activity();
        assert_eq!(activity.summary, "2 running");
        assert_eq!(activity.local, vec![("download-resource".to_owned(), "Downloading FFmpeg".to_owned())]);
        assert_eq!(app.tasks_ui.preview_conversion().unwrap().display_name(), "Encrypting preview cache");
    });
    assert!(poster.is_file() && !protected.exists());
    let keys = [&b, &a].map(|q| -> &'static str { Box::leak(format!("tab-{}", q.id).into_boxed_str()) });
    cx.simulate_resize(size(px(1060.), px(680.)));
    draw(cx);
    for key in keys.into_iter().cycle().take(6) {
        click(cx, key);
        view.update(cx, |app, _| {
            assert_eq!(app.background_activity().summary, "2 running");
            assert!(!app.settings.settings_open);
            assert!(app.status_message.is_none(), "no activity chatter");
        });
    }
    click(cx, "btn-status-bg-tasks");
    assert!(view.update(cx, |app, _| app.settings.bg_tasks_popover_open));
    cx.simulate_keystrokes("escape");
    draw(cx);
    drop(writer);
    poll(cx, "completed");
    assert_eq!(read_cache_file_bytes(&dir, &protected).unwrap(), bytes);
    assert!(!poster.exists());
    assert_eq!(view.update(cx, |app, _| app.background_activity().summary), "1 running");
    cx.simulate_resize(size(px(1240.), px(5000.)));
    settings(cx);
    let key = dir.join(".cache-key");
    let saved = dir.join("saved.key");
    std::fs::rename(&key, &saved).unwrap();
    click(cx, "st-cache-encrypt-images");
    view.update(cx, |app, _| {
        assert!(app.tasks_ui.encryption_error.is_some());
        assert!(app.settings.cache_overview.as_ref().unwrap().preferences.encrypt_image_caches);
    });
    assert!(protected.is_file() && !poster.exists());
    assert!(cx.debug_bounds("privacy-conversion-status").is_none());
    assert!(cx.debug_bounds("cache-conversion-status").is_some());
    std::fs::rename(&saved, &key).unwrap();
    click(cx, "st-cache-encrypt-images");
    poll(cx, "completed");
    assert_eq!(backend.tasks_list().unwrap().len(), 2);
    assert_eq!(std::fs::read(&poster).unwrap(), bytes);
    assert!(!protected.exists());
    view.update(cx, |app, _| {
        assert!(!app.settings.cache_overview.as_ref().unwrap().preferences.encrypt_image_caches);
        app.settings.resource_downloading = None;
        assert_eq!(app.background_activity().summary, "Idle");
    });
    drop(context);
    drop(backend);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn native_catalog_verify_reports_once_where_the_outcome_lives() {
    use std::time::{Duration, Instant};
    let _guard = crate::ui::theme::PALETTE_TEST_LOCK.lock().unwrap();
    let dir = std::env::temp_dir().join(format!("media-shack-notices-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut isolated = Backend::new_for_test(dir.clone()).unwrap();
    isolated.connect_test_events();
    let backend = Arc::new(isolated);
    let queue = backend.create_mock_stress_tab(2, false).unwrap();
    backend.select_queue_tab(&queue.id).unwrap();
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
    let draw = |cx: &mut gpui_kit::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    let click = |cx: &mut gpui_kit::VisualTestContext, key| {
        let area = cx.debug_bounds(key).unwrap_or_else(|| panic!("missing {key}"));
        cx.simulate_click(area.center(), Modifiers::default());
        draw(cx);
    };
    cx.simulate_resize(size(px(2000.), px(1900.)));
    draw(cx);
    let before = view.update(cx, |app, cx| {
        let id = app.active_rows().unwrap()[0].id.clone();
        app.open_dequeue_jobs_modal(vec![id], cx);
        assert!(app.transcode.preparing_removal);
        assert_eq!(app.message_history.len(), 0);
        assert!(app.status_message.is_none());
        app.message_history.len()
    });
    draw(cx);
    view.update(cx, |app, cx| {
        assert!(app.palette.dequeue_jobs_modal.take().is_some());
        assert!(!app.transcode.preparing_removal);
        assert_eq!(app.message_history.len(), before);
        assert!(app.status_message.is_none());
        app.library_view_active = true;
        // Simulate a selection that vanished between drawing and validation.
        app.library_ui.selected_keys.insert("vanished-location".to_owned());
        app.library_ui.selected_location_files.insert(
            "vanished-location".to_owned(), "not-in-this-catalog".to_owned(),
        );
        cx.notify();
    });
    draw(cx);
    assert!(cx.debug_bounds("local-file-check").is_none());
    click(cx, "lib-verify-int");
    let began = Instant::now();
    loop {
        cx.executor().advance_clock(Duration::from_millis(130));
        draw(cx);
        let failed = view.update(cx, |app, _| {
            assert_eq!(app.message_history.len(), before, "no admission or success banner");
            assert!(app.status_message.is_none());
            app.tasks_ui.tasks.iter().any(|row| {
                row.task_type == "verify_integrity_batch" && row.state == "failed"
                    && row.error_message.as_deref().is_some_and(|s| s.contains("1 check failed"))
            })
        });
        if failed { break; }
        assert!(began.elapsed() < Duration::from_secs(5), "missing failure: {:?}", backend.tasks_list());
        std::thread::sleep(Duration::from_millis(15));
    }
    view.update(cx, |app, cx| {
        // A rejected command has no row and needs an actionable error.
        app.verify_catalog_selection(&[], cx);
        assert!(app.status_is_error && app.status_message.as_deref() == Some("Select at least one file to verify."));
        assert_eq!(app.message_history.len(), before + 1);
        assert!(app.message_history[0].is_error);
    });
    assert_eq!(backend.tasks_list().unwrap().len(), 1);
    drop(view);
    drop(context);
    drop(backend);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn native_delete_output_and_remove_uses_real_worker_without_original() {
    use media_shack_core::models::JobStatus;
    use media_shack_core::platform::capture_file_identity_with_blake3;
    use std::time::{Duration, Instant};
    let _guard = crate::ui::theme::PALETTE_TEST_LOCK.lock().unwrap();
    let dir = std::env::temp_dir().join(format!("media-shack-delete-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    let backend = Arc::new(Backend::new_for_test(dir.clone()).unwrap());
    let tab = backend.create_mock_stress_tab(2, false).unwrap();
    backend.select_queue_tab(&tab.id).unwrap();
    let db = &backend.scheduler.db;
    let mut job = db.list_jobs_for_queue(&tab.id).unwrap().remove(0);
    let original = dir.join("original-not-mounted.mp4");
    let output = dir.join("verified-output.mkv");
    let body = b"verified synthetic output";
    std::fs::write(&original, b"fixture original media").unwrap();
    std::fs::write(&output, body).unwrap();
    job.status = JobStatus::Completed;
    job.cleanup_outcome = media_shack_core::models::CleanupOutcome::None;
    job.source_path = original.to_string_lossy().into_owned();
    job.source_rel_path = "original-not-mounted.mp4".into();
    job.destination_path = output.to_string_lossy().into_owned();
    job.source_fingerprint = Some(capture_file_identity_with_blake3(&original).unwrap());
    let fingerprint = capture_file_identity_with_blake3(&output).unwrap();
    job.output_bytes = Some(fingerprint.size_bytes);
    job.output_fingerprint = Some(fingerprint);
    job.staged_path = None;
    db.upsert_job(&job).unwrap();
    std::fs::remove_file(&original).unwrap();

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
    let draw = |cx: &mut gpui_kit::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    let open = |cx: &mut gpui_kit::VisualTestContext| {
        view.update(cx, |app, cx| {
            app.open_delete_output_modal(vec![job.id.clone()],
                "Delete Output Permanently & Remove?".into(), true, cx);
        });
        draw(cx);
    };
    let click = |cx: &mut gpui_kit::VisualTestContext, key| {
        let bounds = cx.debug_bounds(key).unwrap_or_else(|| panic!("missing {key}"));
        cx.simulate_click(bounds.center(), Modifiers::default());
        draw(cx);
    };

    cx.simulate_resize(size(px(1200.), px(760.)));
    draw(cx);
    open(cx);
    click(cx, "delete-output-cancel");
    assert!(output.is_file());
    assert_eq!(db.get_job(&job.id).unwrap().unwrap().status, JobStatus::Completed);
    open(cx);
    click(cx, "delete-output-permanent");
    let began = Instant::now();
    loop {
        cx.executor().advance_clock(Duration::from_millis(80));
        draw(cx);
        if view.update(cx, |app, _| app.palette.delete_output_modal.is_none()) {
            assert!(view.update(cx, |app, _| !app.status_is_error), "delete failed");
            break;
        }
        assert!(began.elapsed() < Duration::from_secs(5), "delete did not finish");
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(!original.exists() && !output.exists());
    assert_eq!(db.get_job(&job.id).unwrap().unwrap().status, JobStatus::Listed);
    drop(view);
    drop(context);
    drop(backend);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn native_queue_context_menu_stays_inside_viewport_and_scrolls_independently() {
    use crate::models::JobStatus;
    use gpui_kit::{point, MouseButton, ScrollDelta, ScrollEvent, VisualTestContext};
    let _guard = crate::ui::theme::PALETTE_TEST_LOCK.lock().unwrap();
    let dir = std::env::temp_dir().join(format!("media-shack-context-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    let backend = Arc::new(Backend::new_for_test(dir.clone()).unwrap());
    let queue = backend.create_mock_stress_tab(2, false).unwrap();
    backend.select_queue_tab(&queue.id).unwrap();
    let mut job = backend.scheduler.db.list_jobs_for_queue(&queue.id).unwrap().remove(0);
    job.status = JobStatus::Completed;
    job.source_rel_path = "source-with-a-long-name-".repeat(6) + ".mp4";
    let source = dir.join(&job.source_rel_path);
    let output = dir.join("candidate.mp4");
    std::fs::write(&source, b"synthetic input").unwrap();
    std::fs::write(&output, b"synthetic output").unwrap();
    job.source_path = source.to_string_lossy().into_owned();
    job.destination_path = output.to_string_lossy().into_owned();
    backend.scheduler.db.upsert_job(&job).unwrap();
    for i in 0..24 {
        let mut recipe = queue.recipe.clone();
        recipe.crf = 33;
        backend.save_named_preset(&format!("Context menu preset {i}"), &recipe).unwrap();
    }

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
    let draw = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    let row_key: &'static str = Box::leak(format!("queue-context-row-{}", job.id).into_boxed_str());
    cx.simulate_resize(size(px(1320.), px(760.)));
    draw(cx);
    let queue_button = cx.debug_bounds("btn-strip-queue").unwrap();
    cx.simulate_click(queue_button.center(), Modifiers::default());
    draw(cx);

    for (w, h) in [(1320., 760.), (820., 430.)] {
        cx.simulate_resize(size(px(w), px(h)));
        draw(cx);
        let row = cx.debug_bounds(row_key).expect("synthetic finished queue row visible");
        let pos = point(row.left() + px(100.), row.top() + px(12.));
        let before = cx.update(|window, app| window.focused(app));
        cx.simulate_mouse_down(pos, MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(pos, MouseButton::Right, Modifiers::default());
        draw(cx);
        let viewport = cx.debug_bounds("row-context-menu-scroll").expect("right click opened menu");
        assert!(viewport.left() >= px(0.) && viewport.right() <= px(w));
        assert!(viewport.top() >= px(0.) && viewport.bottom() <= px(h));
        let strip = cx.debug_bounds("row-context-quick").unwrap();
        assert!(strip.top() >= viewport.top() && strip.bottom() <= viewport.bottom());
        let first = cx.debug_bounds("row-context-action-qp-reveal-output").unwrap();
        let last_before = cx.debug_bounds("row-context-action-qp-remove").unwrap();
        assert!(last_before.bottom() > viewport.bottom(), "test requires more than one menu page");
        cx.simulate_event(ScrollEvent {
            position: viewport.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(-200.))),
            ..Default::default()
        });
        draw(cx);
        assert!(cx.debug_bounds("row-context-action-qp-reveal-output").unwrap().top() < first.top());
        assert_eq!(cx.debug_bounds(row_key).unwrap(), row, "the table must not scroll");
        cx.simulate_keystrokes("end");
        draw(cx);
        let last = cx.debug_bounds("row-context-action-qp-remove").unwrap();
        assert!(last.top() >= viewport.top() && last.bottom() <= viewport.bottom(), "{last:?}, {viewport:?}");
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(cx.debug_bounds("row-context-menu-scroll").is_none());
        if let Some(before) = before {
            assert!(cx.update(|window, _| before.is_focused(window)));
        }
        // Force the same menu model against both remaining edges, then select
        // the existing Copy File Name command using only keys in that menu.
        cx.update(|window, cx| view.update(cx, |app, cx| {
            app.open_queue_job_context_menu(point(px(w - 1.), px(h - 1.)), job.id.clone(), window, cx);
        }));
        draw(cx);
        let edge = cx.debug_bounds("row-context-menu-scroll").unwrap();
        assert!(edge.right() <= px(w) && edge.bottom() <= px(h));
        cx.simulate_keystrokes("home right enter");
        draw(cx);
        assert!(cx.debug_bounds("row-context-menu-scroll").is_none(), "quick action dismissed the menu");
        let copied = cx.update(|_, app| app.read_from_clipboard().and_then(|item| item.text()));
        assert_eq!(copied.as_deref(), Some(job.source_rel_path.as_str()));
        assert_eq!(std::fs::read(&source).unwrap(), b"synthetic input");
        assert_eq!(std::fs::read(&output).unwrap(), b"synthetic output");
        eprintln!("Native {w}x{h}: viewport {viewport:?}, last before {last_before:?}, after End {last:?}");
    }
    drop(view);
    drop(context);
    drop(backend);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn native_queue_recipe_help_wraps_without_changing_the_job_or_hiding_footer() {
    use gpui_kit::{point, ScrollDelta, ScrollEvent, VisualTestContext};
    let _guard = crate::ui::theme::PALETTE_TEST_LOCK.lock().unwrap();
    let dir = std::env::temp_dir().join(format!("media-shack-recipe-help-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    let backend = Arc::new(Backend::new_for_test(dir.clone()).unwrap());
    let tab = backend.create_mock_stress_tab(2, true).unwrap();
    backend.select_queue_tab(&tab.id).unwrap();
    let id = backend.scheduler.db.list_jobs_for_queue(&tab.id).unwrap()
        .into_iter().find(|j| j.status == crate::models::JobStatus::Completed).unwrap().id;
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
    let draw = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    let click = |cx: &mut VisualTestContext, selector| {
        let bounds = cx.debug_bounds(selector).unwrap_or_else(|| panic!("missing {selector}"));
        cx.simulate_click(bounds.center(), Modifiers::default());
        draw(cx);
    };
    let recipe_key: &'static str = Box::leak(format!("recipe-for-{id}").into_boxed_str());
    cx.simulate_resize(size(px(1320.), px(760.)));
    draw(cx);
    click(cx, "btn-strip-queue");

    for (w, h) in [(1320., 760.), (820., 430.), (560., 350.)] {
        // Open through the real row at a clear width, then exercise the short dialog.
        cx.simulate_resize(size(px(1320.), px(760.)));
        draw(cx);
        click(cx, recipe_key);
        cx.simulate_resize(size(px(w), px(h)));
        draw(cx);
        let (scroll, draft) = view.update(cx, |app, _| (
            app.transcode.job_edit_scroll_handle.clone(),
            serde_json::to_value(&app.transcode.job_edit_recipe).unwrap(),
        ));
        let question = cx.debug_bounds("recipe-help-denoise").unwrap();
        let delta = scroll.bounds().center().y - question.center().y;
        cx.simulate_event(ScrollEvent {
            position: scroll.bounds().center(),
            delta: ScrollDelta::Pixels(point(px(0.), delta)),
            ..Default::default()
        });
        draw(cx);
        let question = cx.debug_bounds("recipe-help-denoise").unwrap();
        assert!(question.top() >= scroll.bounds().top() && question.bottom() <= scroll.bounds().bottom(), "{question:?}, {:?}", scroll.bounds());
        click(cx, "recipe-help-denoise");
        let help = cx.debug_bounds("recipe-help-denoise-panel").expect("question toggles the help");
        let panel = cx.debug_bounds("recipe-panel").unwrap();
        let footer = cx.debug_bounds("recipe-footer").unwrap();
        assert!(help.left() >= panel.left() && help.right() <= panel.right());
        assert!(footer.bottom() <= panel.bottom() && footer.top() >= scroll.bounds().bottom());
        assert!(help.size.height > px(100.) && scroll.max_offset().y > px(0.));
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(cx.debug_bounds("recipe-help-denoise-panel").is_none());
        assert!(cx.debug_bounds("recipe-panel").is_some());
        view.update(cx, |app, _| {
            assert_eq!(app.transcode.job_edit_id.as_deref(), Some(id.as_str()));
            assert_eq!(serde_json::to_value(&app.transcode.job_edit_recipe).unwrap(), draft);
        });
        cx.simulate_keystrokes("space");
        cx.simulate_event(gpui_kit::KeyUpEvent { keystroke: gpui_kit::Keystroke::parse("space").unwrap() });
        draw(cx);
        assert!(cx.debug_bounds("recipe-help-denoise-panel").is_some(), "Escape restored keyboard focus to ?");
        assert!(view.update(cx, |app, _| app.transcode.queue_checked_ids.is_empty()), "Space must not check the underlying queue row");
        cx.simulate_keystrokes("escape escape");
        draw(cx);
        assert!(cx.debug_bounds("recipe-panel").is_none());
        eprintln!("Native recipe {w}x{h}: help width {:?}, height {:?}; footer {footer:?}", help.size.width, help.size.height);
    }
    drop(view);
    drop(context);
    drop(backend);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn mounted_queue_to_playground_stays_active_through_a_delayed_scheduler_write() {
    use gpui_kit::VisualTestContext;
    let _guard = crate::ui::theme::PALETTE_TEST_LOCK.lock().unwrap();
    let directory = std::env::temp_dir().join(format!("media-shack-mode-race-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&directory).unwrap();
    let backend = Arc::new(Backend::new_for_test(directory.clone()).unwrap());
    let queue = backend.create_mock_stress_tab(20, true).unwrap();
    backend.select_queue_tab(&queue.id).unwrap();

    let mut context = TestAppContext::build(TestDispatcher::new(0), None);
    context.update(|cx| {
        gpui_kit::init(cx);
        crate::ui::theme::apply_warm_charcoal_theme(cx);
    });
    let mut mounted = None;
    let (_, cx) = context.add_window_view(|window, cx| {
        let app = cx.new(|cx| MediaShackApp::new(backend.clone(), window, cx));
        mounted = Some(app.clone());
        Root::new(app, window, cx)
    });
    let view = mounted.unwrap();
    let draw = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    let click = |cx: &mut VisualTestContext, selector| {
        let area = cx.debug_bounds(selector).unwrap_or_else(|| panic!("missing {selector}"));
        cx.simulate_click(area.center(), Modifiers::default());
        draw(cx);
    };

    cx.simulate_resize(size(px(1320.), px(760.)));
    draw(cx);
    click(cx, "btn-strip-queue");
    assert!(view.update(cx, |app, _| app.transcode.queue_view_active));
    let mut delayed_runtime_queue = backend.scheduler.db.get_queue(&queue.id).unwrap().unwrap();
    assert_eq!(delayed_runtime_queue.tab_type, TabType::Encode);
    click(cx, "mode-Playground");
    assert_eq!(view.update(cx, |app, _| app.active_tab().unwrap().tab_type), TabType::Playground);
    for _ in 0..25 {
        if backend.scheduler.db.get_queue(&queue.id).unwrap().unwrap().tab_type == TabType::Playground {
            break;
        }
        cx.executor().advance_clock(std::time::Duration::from_millis(120));
        draw(cx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(backend.scheduler.db.get_queue(&queue.id).unwrap().unwrap().tab_type, TabType::Playground);
    // Complete an ordinary writer that read before the click, then accept the
    // same metadata reload that normally reacts to the scheduler's change event.
    delayed_runtime_queue.waiting_reason = Some("Delayed scheduler write".into());
    backend.scheduler.db.upsert_queue(&delayed_runtime_queue).unwrap();
    view.update(cx, |app, cx| app.reload_meta_only(cx));
    draw(cx);
    assert_eq!(view.update(cx, |app, _| app.active_tab().unwrap().tab_type), TabType::Playground,
        "a delayed scheduler update navigated us back to Queue");
    assert!(cx.debug_bounds("btn-strip-queue").is_none());
    click(cx, "mode-Transcode");
    assert_eq!(view.update(cx, |app, _| app.active_tab().unwrap().tab_type), TabType::Encode);
    assert!(view.update(cx, |app, _| app.transcode.queue_view_active));
    drop(view);
    drop(context);
    drop(backend);
    let _ = std::fs::remove_dir_all(directory);
}

#[test]
fn mounted_status_results_expire_into_history_without_displacing_workspace() {
    use gpui_kit::VisualTestContext;
    use std::time::Duration;
    let _guard = crate::ui::theme::PALETTE_TEST_LOCK.lock().unwrap();
    let directory = std::env::temp_dir().join(format!("media-shack-notices-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&directory).unwrap();
    let backend = Arc::new(Backend::new_for_test(directory.clone()).unwrap());
    let queue = backend.create_mock_stress_tab(12, true).unwrap();
    backend.select_queue_tab(&queue.id).unwrap();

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
    let draw = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    let tick = |cx: &mut VisualTestContext, milliseconds| {
        cx.executor().advance_clock(Duration::from_millis(milliseconds));
        draw(cx);
    };
    let click = |cx: &mut VisualTestContext, selector| {
        let area = cx.debug_bounds(selector).unwrap_or_else(|| panic!("missing {selector}"));
        cx.simulate_click(area.center(), Modifiers::default());
        draw(cx);
    };

    cx.simulate_resize(size(px(1320.), px(760.)));
    draw(cx);
    let focus = view.update(cx, |app, _| app.filter.filter_focus_handle.clone());
    cx.update(|window, cx| window.focus(&focus, cx));
    let before = cx.debug_bounds("btn-strip-queue").unwrap();
    view.update(cx, |app, cx| {
        app.set_status("Queued 1 video.");
        cx.notify();
    });
    draw(cx);
    assert!(cx.debug_bounds("transient-notice").is_some());
    assert_eq!(cx.debug_bounds("btn-strip-queue").unwrap(), before);
    assert!(cx.update(|window, _| focus.is_focused(window)));
    tick(cx, 3900);
    assert!(cx.debug_bounds("transient-notice").is_some());
    view.update(cx, |app, cx| {
        app.set_error("Synthetic refusal");
        app.report_workspace_refresh_issue("Synthetic database refresh failure".into());
        app.report_workspace_refresh_issue("Synthetic database refresh failure".into());
        cx.notify();
    });
    draw(cx);
    // The previous confirmation's deadline passes while the newer error is visible.
    tick(cx, 1200);
    assert_eq!(view.update(cx, |app, _| app.status_message.clone()).as_deref(), Some("Synthetic refusal"));
    tick(cx, 8000);
    tick(cx, 200);
    assert!(cx.debug_bounds("transient-notice").is_none());
    assert!(cx.debug_bounds("workspace-refresh-notice").is_some());

    click(cx, "retry-workspace-refresh");
    assert!(cx.debug_bounds("workspace-refresh-notice").is_none(), "Retry must accept a fresh snapshot");
    assert_eq!(cx.debug_bounds("btn-strip-queue").unwrap(), before);
    click(cx, "btn-status-messages");
    assert!(cx.debug_bounds("status-message-center-popover").is_some());
    view.update(cx, |app, cx| {
        app.set_status("A result arrived while Message Center was open.");
        cx.notify();
    });
    draw(cx);
    assert!(cx.debug_bounds("transient-notice").is_none());
    view.update(cx, |app, _| {
        for text in ["Queued 1 video.", "Synthetic refusal", "Synthetic database refresh failure", "A result arrived while Message Center was open."] {
            assert_eq!(app.message_history.iter().filter(|entry| entry.message.contains(text)).count(), 1);
        }
    });
    drop(view);
    drop(context);
    drop(backend);
    let _ = std::fs::remove_dir_all(directory);
}

#[test]
fn mounted_organize_size_uses_whole_tab_and_persists_scale() {
    use media_shack_core::app_service::tools_settings::OrganizeSizeScale;
    let _guard = crate::ui::theme::PALETTE_TEST_LOCK.lock().unwrap();
    let dir = std::env::temp_dir().join(format!("media-shack-org-size-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let backend = Arc::new(Backend::new_for_test(dir.clone()).unwrap());
    let a = backend.create_mock_stress_tab(101, false).unwrap();
    let b = backend.create_mock_stress_tab(21, false).unwrap();
    for (queue, sizes) in [(&a, [400, 200, 100]), (&b, [200, 100, 0])] {
        for (index, mut job) in backend.scheduler.db.list_jobs_for_queue(&queue.id).unwrap().into_iter().enumerate() {
            job.input_bytes = sizes[index.min(2)];
            backend.scheduler.db.upsert_job(&job).unwrap();
        }
        backend.set_queue_tab_type(&queue.id, TabType::Organize).unwrap();
    }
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
    cx.simulate_resize(size(px(1100.), px(730.)));
    let draw = |cx: &mut gpui_kit::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    let click = |cx: &mut gpui_kit::VisualTestContext, key| {
        let bounds = cx.debug_bounds(key).unwrap_or_else(|| panic!("missing {key}"));
        cx.simulate_click(bounds.center(), Modifiers::default());
        draw(cx);
    };
    let ratio = |cx: &mut gpui_kit::VisualTestContext, key| {
        let bar = cx.debug_bounds(key).unwrap().size.width;
        let row = cx.debug_bounds("org-lg-row-0").unwrap().size.width;
        f32::from(bar) / f32::from(row)
    };
    draw(cx);
    let initial = ratio(cx, "org-size-bar-0");
    assert!(initial > 0.96, "largest scale: {initial}");
    assert!((ratio(cx, "org-size-bar-1") - 0.5).abs() < 0.03);
    click(cx, "org-size-share");
    let share = ratio(cx, "org-size-bar-0");
    assert!((share - 400.0 / 10500.0).abs() < 0.008, "all 101 rows supply the denominator: {share}");
    assert_eq!(backend.load_ui_settings().organize_size_scale, OrganizeSizeScale::ShareOfTotal);
    let target = Box::leak(format!("tab-{}", b.id).into_boxed_str());
    click(cx, target);
    assert_eq!(view.update(cx, |app, _| app.active_queue_id()), b.id);
    assert!((ratio(cx, "org-size-bar-0") - 200.0 / 300.0).abs() < 0.025);
    click(cx, "org-size-largest");
    assert!(ratio(cx, "org-size-bar-0") > 0.96);
    assert_eq!(backend.load_ui_settings().organize_size_scale, OrganizeSizeScale::RelativeToLargest);
    drop(context);
    drop(backend);
    let _ = std::fs::remove_dir_all(dir);
}
