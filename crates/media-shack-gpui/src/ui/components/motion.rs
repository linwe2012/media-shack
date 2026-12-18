//! Paint-only feedback: final sizes, hitboxes and focus order from frame zero.
//! gpui_kit::init follows the system preference; GPUI's one-shot animations
//! finish immediately, without requesting frames, when App::reduce_motion is set.
use gpui_kit::assets::IconName;
use gpui_kit::base::animation::cubic_bezier;
use gpui_kit::{
    div, px, Animation, AnimationElement, AnimationExt, App, Div, ElementId, InteractiveElement,
    IntoElement, MouseButton, ParentElement, RenderOnce, Rgba, SharedString, Stateful, Styled,
    Window,
};
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
pub enum Motion {
    Menu = 110,
    Press = 150,
    Notice = 180,
    Sidebar = 240,
    Card = 340,
}

fn ease(progress: f32) -> f32 {
    cubic_bezier(0.22, 1.0, 0.36, 1.0)(progress)
}

impl Motion {
    fn duration(self) -> Duration {
        Duration::from_millis(self as u64)
    }
}

pub trait Entrance: Styled + IntoElement + Sized + 'static {
    fn enter(self, key: &'static str, motion: Motion) -> AnimationElement<Self> {
        let from = match motion {
            Motion::Menu => 0.80,
            Motion::Notice => 0.78,
            Motion::Sidebar => 0.76,
            Motion::Card => 0.88,
            Motion::Press => 0.90,
        };
        self.with_animation(
            key,
            Animation::new(motion.duration()).with_easing(ease),
            move |view, progress| view.opacity(from + (1.0 - from) * progress),
        )
    }
}
impl<T: Styled + IntoElement + 'static> Entrance for T {}

// Render the existing button itself, not a new wrapper or focus target. Only
// the pressed control gets a clock; idle buttons never schedule redraws.
#[derive(IntoElement)]
pub struct PressFeedback(pub ElementId, pub Stateful<Div>);

impl RenderOnce for PressFeedback {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if cx.reduce_motion() {
            return self.1;
        }
        let start = window.with_global_id(self.0, |id, window| {
            window.with_element_state(id, |old: Option<Rc<Cell<Option<Instant>>>>, _| {
                let time = old.unwrap_or_default();
                (time.clone(), time)
            })
        });
        let mut button = self.1;
        if let Some(pressed) = start.get() {
            let elapsed = cx
                .background_executor()
                .now()
                .saturating_duration_since(pressed);
            let duration = Motion::Press.duration();
            if elapsed < duration {
                let t = elapsed.as_secs_f32() / duration.as_secs_f32();
                button = button.opacity(0.90 + 0.10 * ease(t));
                window.request_animation_frame();
            } else {
                start.set(None);
            }
        }
        button.on_mouse_down(MouseButton::Left, move |_, window, cx| {
            start.set(Some(cx.background_executor().now()));
            window.refresh();
        })
    }
}

/// Animated Pause/Play icon swap using paint-only fade so hitboxes stay fixed
/// and `App::reduce_motion()` completes immediately without extra frames.
pub fn play_pause_icon(
    id: impl Into<ElementId>,
    show_play: bool,
    size: f32,
    color: Rgba,
) -> impl IntoElement {
    let base_id = id.into();
    let anim_id = SharedString::from(format!("{base_id}-{}", if show_play { "play" } else { "pause" }));
    div()
        .w(px(size))
        .h(px(size))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(super::buttons::lucide_icon(
            if show_play {
                IconName::Play
            } else {
                IconName::Pause
            },
            size,
            color,
        ))
        .with_animation(
            anim_id,
            Animation::new(Motion::Notice.duration()).with_easing(ease),
            move |el, progress| el.opacity(0.25 + 0.75 * progress),
        )
}

#[cfg(test)]
mod tests {
    #[test]
    fn motion_curves_match_web_and_end_at_rest() {
        use super::Motion;
        let css = include_str!("../../../../../ui/src/styles/motion.css");
        for (name, kind) in [
            ("menu", Motion::Menu),
            ("press", Motion::Press),
            ("notice", Motion::Notice),
            ("sidebar", Motion::Sidebar),
            ("card", Motion::Card),
        ] {
            assert!(css.contains(&format!(
                "--motion-{name}: {}ms",
                kind.duration().as_millis()
            )));
        }
        assert!(css.contains("cubic-bezier(0.22, 1, 0.36, 1)"));
        assert_eq!(super::ease(0.0), 0.0);
        assert!(super::ease(0.5) > 0.9);
        assert_eq!(super::ease(1.0), 1.0);
    }
}
