use crate::ui::theme::Palette;
use gpui_kit::*;
use std::cell::Cell;
use std::rc::Rc;

#[derive(Debug, Clone, Copy)]
pub enum MediaSliderEvent {
    Change(f32),
}

/// Custom Media Shack range slider matching the original design:
/// thin rounded pill track filled with the active accent color, and a crisp
/// circular white thumb with a 2px accent-colored border ring.
pub struct MediaSlider {
    min: f32,
    max: f32,
    step: f32,
    value: f32,
    compact: bool,
    dragging: Rc<Cell<bool>>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    focus_handle: Option<FocusHandle>,
}

impl EventEmitter<MediaSliderEvent> for MediaSlider {}

impl MediaSlider {
    pub fn new(min: f32, max: f32, step: f32, value: f32) -> Self {
        Self {
            min,
            max,
            step: step.max(0.0001),
            value: value.clamp(min, max),
            compact: false,
            dragging: Rc::new(Cell::new(false)),
            bounds: Rc::new(Cell::new(Bounds::default())),
            focus_handle: None,
        }
    }

    pub fn new_compact(min: f32, max: f32, step: f32, value: f32) -> Self {
        let mut s = Self::new(min, max, step, value);
        s.compact = true;
        s
    }

    fn thumb_diameter(&self) -> f32 {
        if self.compact {
            11.0
        } else {
            15.0
        }
    }

    fn container_height(&self) -> f32 {
        if self.compact {
            16.0
        } else {
            20.0
        }
    }

    fn nudge(&mut self, delta: f32, cx: &mut Context<Self>) {
        let clamped = (self.value + delta).clamp(self.min, self.max);
        let stepped = ((clamped - self.min) / self.step).round() * self.step + self.min;
        let next = stepped.clamp(self.min, self.max);
        if (self.value - next).abs() > f32::EPSILON {
            self.value = next;
            cx.emit(MediaSliderEvent::Change(next));
            cx.notify();
        }
    }

    pub fn is_dragging(&self) -> bool {
        self.dragging.get()
    }

    #[cfg(test)]
    pub fn value(&self) -> f32 {
        self.value
    }

    pub fn set_value(&mut self, value: f32, cx: &mut Context<Self>) {
        let clamped = value.clamp(self.min, self.max);
        if (self.value - clamped).abs() > f32::EPSILON {
            self.value = clamped;
            cx.notify();
        }
    }

    pub fn set_range_and_value(&mut self, min: f32, max: f32, value: f32, cx: &mut Context<Self>) {
        self.min = min;
        self.max = max.max(min + 1.0);
        self.value = value.clamp(self.min, self.max);
        cx.notify();
    }

    pub fn sync_range_and_value(&mut self, min: f32, max: f32, value: f32, cx: &mut Context<Self>) {
        let next_max = max.max(min + 0.1);
        let range_changed =
            (self.min - min).abs() > f32::EPSILON || (self.max - next_max).abs() > f32::EPSILON;
        self.min = min;
        self.max = next_max;
        if self.dragging.get() {
            if range_changed {
                cx.notify();
            }
            return;
        }
        let clamped = value.clamp(self.min, self.max);
        if range_changed || (self.value - clamped).abs() > 0.02 {
            self.value = clamped;
            cx.notify();
        }
    }

    fn ratio(&self) -> f32 {
        let span = (self.max - self.min).max(f32::EPSILON);
        ((self.value - self.min) / span).clamp(0.0, 1.0)
    }

    fn update_from_x(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let b = self.bounds.get();
        let td = self.thumb_diameter();
        let thumb_d = px(td);
        let usable = b.size.width - thumb_d;
        if usable <= px(1.0) {
            return;
        }
        let raw_ratio = ((x - b.origin.x - px(td * 0.5)) / usable).clamp(0.0, 1.0);
        let raw_val = self.min + raw_ratio * (self.max - self.min);
        let stepped = ((raw_val - self.min) / self.step).round() * self.step + self.min;
        let clamped = stepped.clamp(self.min, self.max);
        if (self.value - clamped).abs() > f32::EPSILON {
            self.value = clamped;
            cx.emit(MediaSliderEvent::Change(clamped));
            cx.notify();
        }
    }
}

impl Render for MediaSlider {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus_handle = self
            .focus_handle
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let ratio = self.ratio();
        let track_h = if self.compact {
            px(4.0)
        } else if Palette::is_high_contrast() {
            px(6.0)
        } else {
            px(5.0)
        };
        let thumb_d = self.thumb_diameter();
        let thumb_r = thumb_d * 0.5;
        let container_h = self.container_height();
        let accent = Palette::accent();
        let track_bg = Palette::slider_track();
        let thumb_bg = Palette::slider_thumb();

        let b = self.bounds.get();
        let has_bounds = b.size.width > px(thumb_d);
        let usable_w = (f32::from(b.size.width) - thumb_d).max(0.0);
        let thumb_left_px = ratio * usable_w;
        let fill_w_px = thumb_r + thumb_left_px;

        let bounds_cell = self.bounds.clone();
        let dragging_cell = self.dragging.clone();
        let entity = cx.entity().clone();
        let focus_for_click = focus_handle.clone();

        div()
            .relative()
            .w_full()
            .h(px(container_h))
            .flex()
            .items_center()
            .cursor_pointer()
            .track_focus(&focus_handle)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    window.focus(&focus_for_click, cx);
                    this.dragging.set(true);
                    this.update_from_x(ev.position.x, cx);
                }),
            )
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _window, cx| {
                let mult = if ev.keystroke.modifiers.shift {
                    5.0
                } else {
                    1.0
                };
                match ev.keystroke.key.as_str() {
                    "left" | "down" => this.nudge(-this.step * mult, cx),
                    "right" | "up" => this.nudge(this.step * mult, cx),
                    _ => {}
                }
            }))
            // Capture exact bounds & listen for global mouse move/up while dragging
            .child(
                canvas(
                    move |bounds, _window, _cx| {
                        bounds_cell.set(bounds);
                    },
                    move |_bounds, _, window, _cx| {
                        let drag_move = dragging_cell.clone();
                        let ent_move = entity.clone();
                        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _window, cx| {
                            if phase == DispatchPhase::Bubble && drag_move.get() {
                                if ev.pressed_button == Some(MouseButton::Left) {
                                    ent_move.update(cx, |slider, cx| {
                                        slider.update_from_x(ev.position.x, cx);
                                    });
                                } else {
                                    drag_move.set(false);
                                }
                            }
                        });

                        let drag_up = dragging_cell.clone();
                        window.on_mouse_event(move |_ev: &MouseUpEvent, phase, _window, _cx| {
                            if phase == DispatchPhase::Bubble && drag_up.get() {
                                drag_up.set(false);
                            }
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
            // Full background track
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(track_h)
                    .rounded_full()
                    .bg(track_bg)
                    .overflow_hidden()
                    .child(if has_bounds {
                        div().h_full().w(px(fill_w_px)).rounded_full().bg(accent)
                    } else {
                        div().h_full().w(relative(ratio)).rounded_full().bg(accent)
                    }),
            )
            // Circular white thumb with 2px accent ring
            .child(if has_bounds {
                div()
                    .absolute()
                    .top(px((container_h - thumb_d) * 0.5))
                    .left(px(thumb_left_px))
                    .w(px(thumb_d))
                    .h(px(thumb_d))
                    .rounded_full()
                    .bg(thumb_bg)
                    .border_2()
                    .border_color(accent)
                    .shadow_sm()
            } else {
                div()
                    .absolute()
                    .top(px((container_h - thumb_d) * 0.5))
                    .left(relative(ratio))
                    .ml(px(-thumb_r))
                    .w(px(thumb_d))
                    .h(px(thumb_d))
                    .rounded_full()
                    .bg(thumb_bg)
                    .border_2()
                    .border_color(accent)
                    .shadow_sm()
            })
    }
}
