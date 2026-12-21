use super::buttons::{CTRL_H_SM, CTRL_RADIUS_SM};
use crate::ui::slider::{map_value_to_ratio, MediaSlider, SliderScale};
use crate::ui::theme::Palette;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// Quick-selection preset stop for [`slider_marker_row`] and [`slider_with_presets`].
#[derive(Clone, Copy, Debug)]
pub struct SliderPreset {
    pub label: &'static str,
    pub value: f32,
}

/// Dark bordered numeric readout pill with optional qualitative tier label
/// (e.g. `Heavy` + `[ 25 ]`), matching the unified marker-slider header.
pub fn slider_value_pill(
    tier: Option<impl Into<SharedString>>,
    value_display: impl Into<SharedString>,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .when_some(tier, |el, tier_label| {
            el.child(
                div()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(Palette::muted())
                    .child(tier_label.into()),
            )
        })
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .min_w(px(38.0))
                .h(px(CTRL_H_SM))
                .px(px(8.0))
                .rounded(px(CTRL_RADIUS_SM))
                .bg(Palette::bg())
                .border_1()
                .border_color(Palette::border())
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(Palette::text())
                .child(value_display.into()),
        )
}

/// Aligned clickable marker tags directly below a [`MediaSlider`] track.
///
/// Each preset is positioned at its exact stop ratio (using either `Linear`
/// or `Piecewise` scale), with the active matched value highlighted in a
/// subtle dark elevated pill and an optional clickable `end_label` at the
/// right edge (e.g. `50` or `63`).
#[allow(clippy::too_many_arguments)]
pub fn slider_marker_row(
    id_prefix: &'static str,
    scale: SliderScale,
    min: f32,
    max: f32,
    current_value: f32,
    presets: &[SliderPreset],
    end_label: Option<&'static str>,
    on_pick: impl Fn(f32, &mut Window, &mut App) + Clone + 'static,
) -> Div {
    let marker_vals: Vec<f32> = presets.iter().map(|p| p.value).collect();
    let max_label_len = presets.iter().map(|p| p.label.len()).max().unwrap_or(2);
    let slot_w = if max_label_len >= 4 { 42.0 } else { 34.0 };
    let show_end =
        end_label.is_some() && !presets.iter().any(|p| (p.value - max).abs() < 0.01);

    div()
        .relative()
        .w_full()
        .h(px(24.0))
        .children(presets.iter().enumerate().map(|(idx, preset)| {
            let ratio = map_value_to_ratio(scale, min, max, &marker_vals, preset.value);
            let active = (current_value - preset.value).abs() < 0.01;
            let pick_val = preset.value;
            let cb = on_pick.clone();
            let is_start = ratio <= 0.01;
            let is_end = ratio >= 0.99;

            let btn = div()
                .id(SharedString::from(format!("{id_prefix}-marker-{idx}")))
                .role(Role::Button)
                .aria_toggled(active.into())
                .flex()
                .items_center()
                .justify_center()
                .h(px(22.0))
                .px(px(6.0))
                .rounded(px(CTRL_RADIUS_SM))
                .border_1()
                .border_color(if active {
                    Palette::border_strong()
                } else {
                    gpui::transparent_black()
                })
                .bg(if active {
                    Palette::surface_elevated()
                } else {
                    gpui::transparent_black()
                })
                .text_size(px(11.0))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if active {
                    Palette::text()
                } else {
                    Palette::muted()
                })
                .when(!active, |d| {
                    d.hover(|s| {
                        s.bg(Palette::surface_elevated_hover())
                            .text_color(Palette::text())
                    })
                })
                .on_click(move |_, window, cx| cb(pick_val, window, cx))
                .child(preset.label);

            if is_start {
                div().absolute().top_0().left_0().child(btn)
            } else if is_end {
                div().absolute().top_0().right_0().child(btn)
            } else {
                div()
                    .absolute()
                    .top_0()
                    .left(relative(ratio))
                    .ml(px(-slot_w * 0.5))
                    .w(px(slot_w))
                    .flex()
                    .justify_center()
                    .child(btn)
            }
        }))
        .when(show_end, |el| {
            let lbl = end_label.unwrap_or("");
            let active = (current_value - max).abs() < 0.01;
            let cb = on_pick.clone();
            el.child(
                div().absolute().top_0().right_0().child(
                    div()
                        .id(SharedString::from(format!("{id_prefix}-marker-end")))
                        .role(Role::Button)
                        .aria_toggled(active.into())
                        .flex()
                        .items_center()
                        .justify_center()
                        .h(px(22.0))
                        .px(px(5.0))
                        .rounded(px(CTRL_RADIUS_SM))
                        .border_1()
                        .border_color(if active {
                            Palette::border_strong()
                        } else {
                            gpui::transparent_black()
                        })
                        .bg(if active {
                            Palette::surface_elevated()
                        } else {
                            gpui::transparent_black()
                        })
                        .text_size(px(10.5))
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if active {
                            Palette::text()
                        } else {
                            Palette::muted().opacity(0.72)
                        })
                        .when(!active, |d| {
                            d.hover(|s| {
                                s.bg(Palette::surface_elevated_hover())
                                    .text_color(Palette::text())
                            })
                        })
                        .on_click(move |_, window, cx| cb(max, window, cx))
                        .child(lbl),
                ),
            )
        })
}

/// Labeled slider field pairing a [`MediaSlider`] with a label and tabular readout.
pub fn slider_field(
    label: impl Into<SharedString>,
    value_display: impl Into<SharedString>,
    slider: Entity<MediaSlider>,
) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(px(4.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .text_xs()
                .child(div().text_color(Palette::muted()).child(label.into()))
                .child(slider_value_pill(None::<&str>, value_display)),
        )
        .child(div().w_full().py(px(2.0)).child(slider))
}

/// Labeled slider field with aligned clickable marker tags directly below the track.
#[allow(clippy::too_many_arguments)]
pub fn slider_with_presets(
    id_prefix: &'static str,
    label: impl Into<SharedString>,
    value_display: impl Into<SharedString>,
    scale: SliderScale,
    min: f32,
    max: f32,
    current_value: f32,
    slider: Entity<MediaSlider>,
    presets: &[SliderPreset],
    end_label: Option<&'static str>,
    on_pick: impl Fn(f32, &mut Window, &mut App) + Clone + 'static,
) -> Div {
    slider_field(label, value_display, slider).when(!presets.is_empty() || end_label.is_some(), |el| {
        el.child(slider_marker_row(
            id_prefix,
            scale,
            min,
            max,
            current_value,
            presets,
            end_label,
            on_pick,
        ))
    })
}
