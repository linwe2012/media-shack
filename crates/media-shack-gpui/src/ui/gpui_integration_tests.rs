use super::app_shell::{bind_app_keys, OpenSettings, ToggleCommandPalette, ToggleSidebar};
use super::components::{
    checkbox, choice_pill, dismissible_pill, modal_backdrop, modal_btn, modal_btn_when, seg_option,
};
use super::slider::MediaSlider;
use gpui_kit::component::Root;
use gpui_kit::{
    div, px, rgba, AppContext, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, ParentElement, Render, Styled, TestAppContext, Window,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

struct ComponentHarness {
    slider: Entity<MediaSlider>,
    clicks: Arc<AtomicUsize>,
    disabled_clicks: Arc<AtomicUsize>,
    dismiss_clicks: Arc<AtomicUsize>,
    checked: bool,
    active_seg: usize,
    modal_open: bool,
}

impl ComponentHarness {
    fn new(cx: &mut Context<Self>) -> Self {
        let slider = cx.new(|_| MediaSlider::new(0.0, 100.0, 5.0, 150.0));
        Self {
            slider,
            clicks: Arc::new(AtomicUsize::new(0)),
            disabled_clicks: Arc::new(AtomicUsize::new(0)),
            dismiss_clicks: Arc::new(AtomicUsize::new(0)),
            checked: false,
            active_seg: 0,
            modal_open: true,
        }
    }
}

impl Render for ComponentHarness {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let clicks = self.clicks.clone();
        let disabled_clicks = self.disabled_clicks.clone();
        let dismiss_clicks = self.dismiss_clicks.clone();
        let mut root = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(12.0))
            .child(self.slider.clone())
            .child(modal_btn("harness-save", "Save", true, move |_, _, _| {
                clicks.fetch_add(1, Ordering::SeqCst);
            }))
            .child(modal_btn_when(
                "harness-disabled",
                "Disabled",
                false,
                Some("Temporarily unavailable"),
                move |_, _, _| {
                    disabled_clicks.fetch_add(1, Ordering::SeqCst);
                },
            ))
            .child(checkbox(
                "harness-check",
                self.checked,
                cx.listener(|this, _, _, cx| {
                    this.checked = !this.checked;
                    cx.notify();
                }),
            ))
            .child(choice_pill(
                "harness-pill",
                "Auto",
                self.active_seg == 0,
                cx.listener(|this, _, _, cx| {
                    this.active_seg = 0;
                    cx.notify();
                }),
            ))
            .child(seg_option(
                "harness-seg-1",
                "Manual",
                self.active_seg == 1,
                false,
                cx.listener(|this, _, _, cx| {
                    this.active_seg = 1;
                    cx.notify();
                }),
            ))
            .child(dismissible_pill(
                "harness-dismiss-pill",
                "Filter: H264",
                rgba(0x333333FF),
                rgba(0xFFFFFFFF),
                move |_, _, _| {
                    dismiss_clicks.fetch_add(1, Ordering::SeqCst);
                },
            ));

        if self.modal_open {
            root = root.child(modal_backdrop(
                "harness-backdrop",
                cx.listener(|this, _, _, cx| {
                    this.modal_open = false;
                    cx.notify();
                }),
                div().child("Dialog body"),
            ));
        }

        root
    }
}

struct ActionHarness {
    focus_handle: FocusHandle,
    palette_toggles: usize,
    settings_opens: usize,
    sidebar_toggles: usize,
}

impl ActionHarness {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            palette_toggles: 0,
            settings_opens: 0,
            sidebar_toggles: 0,
        }
    }
}

impl Focusable for ActionHarness {
    fn focus_handle(&self, _cx: &gpui_kit::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for ActionHarness {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("action-harness-root")
            .track_focus(&self.focus_handle)
            .key_context("MediaShack")
            .on_action(cx.listener(|this, _: &ToggleCommandPalette, _, cx| {
                this.palette_toggles += 1;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| {
                this.settings_opens += 1;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.sidebar_toggles += 1;
                cx.notify();
            }))
            .child("Action Harness")
    }
}

#[gpui_kit::test]
fn headless_root_and_shared_components_render_cleanly(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (harness, vcx) = cx.add_window_view(|_window, cx| ComponentHarness::new(cx));
    vcx.run_until_parked();

    // Verify slider clamped out-of-range initial value (150.0 -> 100.0).
    let slider_val = vcx.read(|cx| harness.read(cx).slider.read(cx).value());
    assert!((slider_val - 100.0).abs() < 0.01);

    // Verify programmatic set_value clamps below minimum and within range.
    vcx.update(|_window, cx| {
        let slider = harness.read(cx).slider.clone();
        slider.update(cx, |s, cx| s.set_value(-25.0, cx));
    });
    assert!((vcx.read(|cx| harness.read(cx).slider.read(cx).value()) - 0.0).abs() < 0.01);

    vcx.update(|_window, cx| {
        let slider = harness.read(cx).slider.clone();
        slider.update(cx, |s, cx| s.set_value(42.5, cx));
    });
    assert!((vcx.read(|cx| harness.read(cx).slider.read(cx).value()) - 42.5).abs() < 0.01);

    // Mount inside gpui_kit::component::Root as production main.rs does.
    let _root_win = cx.add_window(|window, cx| {
        let view = cx.new(ComponentHarness::new);
        Root::new(view, window, cx)
    });
    cx.run_until_parked();
}

#[gpui_kit::test]
fn app_actions_and_keybindings_dispatch_in_media_shack_context(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    cx.update(bind_app_keys);
    let (harness, vcx) = cx.add_window_view(|_window, cx| ActionHarness::new(cx));
    vcx.update(|window, cx| {
        let focus = harness.read(cx).focus_handle.clone();
        window.focus(&focus, cx);
    });
    vcx.run_until_parked();

    vcx.dispatch_action(ToggleCommandPalette);
    vcx.dispatch_action(OpenSettings);
    vcx.dispatch_action(ToggleSidebar);
    vcx.run_until_parked();

    let counts = vcx.read(|cx| {
        let h = harness.read(cx);
        (h.palette_toggles, h.settings_opens, h.sidebar_toggles)
    });
    assert_eq!(counts, (1, 1, 1));
}
