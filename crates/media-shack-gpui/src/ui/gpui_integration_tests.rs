use super::components::{checkbox, choice_pill, modal_btn, modal_btn_when, seg_option};
use super::slider::MediaSlider;
use gpui_kit::component::Root;
use gpui_kit::{
    div, px, AppContext, Context, Entity, IntoElement, ParentElement, Render, Styled,
    TestAppContext, Window,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

struct ComponentHarness {
    slider: Entity<MediaSlider>,
    clicks: Arc<AtomicUsize>,
    disabled_clicks: Arc<AtomicUsize>,
    checked: bool,
    active_seg: usize,
}

impl ComponentHarness {
    fn new(cx: &mut Context<Self>) -> Self {
        let slider = cx.new(|_| MediaSlider::new(0.0, 100.0, 5.0, 150.0));
        Self {
            slider,
            clicks: Arc::new(AtomicUsize::new(0)),
            disabled_clicks: Arc::new(AtomicUsize::new(0)),
            checked: false,
            active_seg: 0,
        }
    }
}

impl Render for ComponentHarness {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let clicks = self.clicks.clone();
        let disabled_clicks = self.disabled_clicks.clone();
        div()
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
        harness.read(cx).slider.update(cx, |s, cx| s.set_value(-25.0, cx));
    });
    assert!((vcx.read(|cx| harness.read(cx).slider.read(cx).value()) - 0.0).abs() < 0.01);

    vcx.update(|_window, cx| {
        harness.read(cx).slider.update(cx, |s, cx| s.set_value(42.5, cx));
    });
    assert!((vcx.read(|cx| harness.read(cx).slider.read(cx).value()) - 42.5).abs() < 0.01);

    // Mount inside gpui_kit::component::Root as production main.rs does.
    let _root_win = cx.add_window(|window, cx| {
        let view = cx.new(ComponentHarness::new);
        Root::new(view, window, cx)
    });
    cx.run_until_parked();
}
