use crate::ui::theme::Palette;
use gpui_kit::*;
use std::cell::Cell;
use std::rc::Rc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SliderScale {
    /// Standard proportional mapping `(v - min) / (max - min)`.
    #[default]
    Linear,
    /// Piecewise-linear mapping across sorted stops `[min, ...markers, max]`
    /// so uneven marker presets are spaced evenly along the track.
    Piecewise,
}

#[derive(Debug, Clone, Copy)]
pub enum MediaSliderEvent {
    Change(f32),
}

/// Build sorted, deduplicated stops `[min, ...markers, max]` for piecewise mapping.
pub fn slider_stops(min: f32, max: f32, markers: &[f32]) -> Vec<f32> {
    let mut stops = Vec::with_capacity(markers.len() + 2);
    stops.push(min);
    for &m in markers {
        stops.push(m.clamp(min, max));
    }
    stops.push(max);
    stops.sort_by(|a, b| a.total_cmp(b));
    let mut dedup: Vec<f32> = Vec::with_capacity(stops.len());
    for v in stops {
        if dedup.last().is_none_or(|prev| (v - prev).abs() > 1e-4) {
            dedup.push(v);
        }
    }
    dedup
}

/// Map a domain value to a normalized `[0.0, 1.0]` track position.
pub fn map_value_to_ratio(
    scale: SliderScale,
    min: f32,
    max: f32,
    markers: &[f32],
    value: f32,
) -> f32 {
    let clamped = value.clamp(min, max);
    if scale == SliderScale::Piecewise {
        let stops = slider_stops(min, max, markers);
        if stops.len() >= 2 {
            let seg_count = (stops.len() - 1) as f32;
            for i in 0..(stops.len() - 1) {
                let a = stops[i];
                let b = stops[i + 1];
                if clamped <= b || i == stops.len() - 2 {
                    let span = b - a;
                    let t = if span > 1e-6 {
                        ((clamped - a) / span).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    return ((i as f32 + t) / seg_count).clamp(0.0, 1.0);
                }
            }
        }
    }
    let span = (max - min).max(f32::EPSILON);
    ((clamped - min) / span).clamp(0.0, 1.0)
}

/// Map a normalized `[0.0, 1.0]` track position back to a snapped domain value.
pub fn map_ratio_to_value(
    scale: SliderScale,
    min: f32,
    max: f32,
    step: f32,
    markers: &[f32],
    ratio: f32,
) -> f32 {
    let r = ratio.clamp(0.0, 1.0);
    let raw = if scale == SliderScale::Piecewise {
        let stops = slider_stops(min, max, markers);
        if stops.len() >= 2 {
            let seg_count = stops.len() - 1;
            let scaled = r * seg_count as f32;
            let idx = (scaled.floor() as usize).min(seg_count - 1);
            let t = scaled - idx as f32;
            stops[idx] + t * (stops[idx + 1] - stops[idx])
        } else {
            min + r * (max - min)
        }
    } else {
        min + r * (max - min)
    };
    let stepped = ((raw - min) / step).round() * step + min;
    stepped.clamp(min, max)
}

/// Custom Media Shack range slider matching the unified design system:
/// rounded pill track filled with the active accent color, optional stop detent dots
/// (supporting both `Linear` and `Piecewise` scales), and a crisp circular white thumb.
pub struct MediaSlider {
    min: f32,
    max: f32,
    step: f32,
    value: f32,
    scale: SliderScale,
    markers: Vec<f32>,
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
            scale: SliderScale::Linear,
            markers: Vec::new(),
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

    pub fn with_scale(mut self, scale: SliderScale) -> Self {
        self.scale = scale;
        self
    }

    pub fn with_markers(mut self, markers: impl Into<Vec<f32>>) -> Self {
        self.markers = markers.into();
        self
    }

    pub fn set_scale_and_markers(
        &mut self,
        scale: SliderScale,
        markers: impl Into<Vec<f32>>,
        cx: &mut Context<Self>,
    ) {
        let next = markers.into();
        if self.scale != scale || self.markers != next {
            self.scale = scale;
            self.markers = next;
            cx.notify();
        }
    }

    pub fn value_to_ratio(&self, value: f32) -> f32 {
        map_value_to_ratio(self.scale, self.min, self.max, &self.markers, value)
    }

    pub fn ratio_to_value(&self, ratio: f32) -> f32 {
        map_ratio_to_value(
            self.scale,
            self.min,
            self.max,
            self.step,
            &self.markers,
            ratio,
        )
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
        self.value_to_ratio(self.value)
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
        let clamped = self.ratio_to_value(raw_ratio);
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
        let track_h_f = if self.compact {
            4.0
        } else if Palette::is_high_contrast() || !self.markers.is_empty() {
            6.0
        } else {
            5.0
        };
        let track_h = px(track_h_f);
        let thumb_d = self.thumb_diameter();
        let thumb_r = thumb_d * 0.5;
        let container_h = self.container_height();
        let accent = Palette::accent();
        let track_bg = Palette::slider_track();
        let thumb_bg = Palette::slider_thumb();
        let muted = Palette::muted();

        let b = self.bounds.get();
        let has_bounds = b.size.width > px(thumb_d);
        let usable_w = (f32::from(b.size.width) - thumb_d).max(0.0);
        let thumb_left_px = ratio * usable_w;
        let fill_w_px = thumb_r + thumb_left_px;

        let dot_d = if self.compact { 3.5 } else { 5.0 };
        let dot_r = dot_d * 0.5;
        let dot_top = (container_h - dot_d) * 0.5;
        let marker_dots: Vec<(f32, bool)> = self
            .markers
            .iter()
            .map(|&m| (self.value_to_ratio(m), m <= self.value + 1e-4))
            .collect();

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
            // Subtle detent dots centered along the track at each marker stop
            .children(marker_dots.into_iter().map(|(m_ratio, is_filled)| {
                let dot_color: Hsla = if is_filled {
                    gpui::white().opacity(0.72)
                } else {
                    muted.opacity(0.55).into()
                };
                if has_bounds {
                    let dot_left = thumb_r + m_ratio * usable_w - dot_r;
                    div()
                        .absolute()
                        .top(px(dot_top))
                        .left(px(dot_left))
                        .w(px(dot_d))
                        .h(px(dot_d))
                        .rounded_full()
                        .bg(dot_color)
                } else {
                    div()
                        .absolute()
                        .top(px(dot_top))
                        .left(relative(m_ratio))
                        .ml(px(-dot_r))
                        .w(px(dot_d))
                        .h(px(dot_d))
                        .rounded_full()
                        .bg(dot_color)
                }
            }))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn linear_scale_round_trip() {
        let markers = [40.0, 60.0, 80.0, 100.0];
        assert!((map_value_to_ratio(SliderScale::Linear, 0.0, 100.0, &markers, 40.0) - 0.4).abs() < 1e-5);
        assert!((map_ratio_to_value(SliderScale::Linear, 0.0, 100.0, 1.0, &markers, 0.6) - 60.0).abs() < 1e-5);
    }

    #[::core::prelude::v1::test]
    fn piecewise_scale_spaces_fgs_stops_evenly() {
        let markers = [0.0, 4.0, 8.0, 15.0, 25.0, 40.0];
        // Stops are [0, 4, 8, 15, 25, 40, 50] => 6 equal segments
        let expected = [
            (0.0, 0.0 / 6.0),
            (4.0, 1.0 / 6.0),
            (8.0, 2.0 / 6.0),
            (15.0, 3.0 / 6.0),
            (25.0, 4.0 / 6.0),
            (40.0, 5.0 / 6.0),
            (50.0, 6.0 / 6.0),
        ];
        for (val, ratio) in expected {
            let got_ratio = map_value_to_ratio(SliderScale::Piecewise, 0.0, 50.0, &markers, val);
            assert!(
                (got_ratio - ratio).abs() < 1e-4,
                "val {val}: expected ratio {ratio}, got {got_ratio}"
            );
            let got_val = map_ratio_to_value(SliderScale::Piecewise, 0.0, 50.0, 1.0, &markers, ratio);
            assert!(
                (got_val - val).abs() < 1e-4,
                "ratio {ratio}: expected val {val}, got {got_val}"
            );
        }
    }

    #[::core::prelude::v1::test]
    fn piecewise_scale_interpolates_mid_segment() {
        let markers = [0.0, 4.0, 8.0, 15.0, 25.0, 40.0];
        // Halfway between 15 (seg 3) and 25 (seg 4) is 20 => ratio = 3.5 / 6.0
        let r = map_value_to_ratio(SliderScale::Piecewise, 0.0, 50.0, &markers, 20.0);
        assert!((r - 3.5 / 6.0).abs() < 1e-4);
        let v = map_ratio_to_value(SliderScale::Piecewise, 0.0, 50.0, 1.0, &markers, r);
        assert!((v - 20.0).abs() < 1e-4);
    }
}
