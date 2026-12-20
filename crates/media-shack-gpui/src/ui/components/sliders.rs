use super::buttons::{CTRL_H_SM, CTRL_RADIUS_SM};
use crate::ui::slider::MediaSlider;
use crate::ui::theme::Palette;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// Quick-selection preset chip for [`slider_with_presets`].
#[derive(Clone, Copy, Debug)]
pub struct SliderPreset {
    pub label: &'static str,
    pub value: f32,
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
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(Palette::text())
                        .child(value_display.into()),
                ),
        )
        .child(div().w_full().py(px(2.0)).child(slider))
}

/// Labeled slider field with clickable quick-value preset chips below the track.
pub fn slider_with_presets(
    id_prefix: &'static str,
    label: impl Into<SharedString>,
    value_display: impl Into<SharedString>,
    current_value: f32,
    slider: Entity<MediaSlider>,
    presets: &[SliderPreset],
    on_pick: impl Fn(f32, &mut Window, &mut App) + Clone + 'static,
) -> Div {
    slider_field(label, value_display, slider).when(!presets.is_empty(), |el| {
        el.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(4.0))
                .children(presets.iter().enumerate().map(|(idx, preset)| {
                    let active = (current_value - preset.value).abs() < 0.01;
                    let pick_val = preset.value;
                    let cb = on_pick.clone();
                    div()
                        .id(SharedString::from(format!("{id_prefix}-preset-{idx}")))
                        .role(Role::Button)
                        .aria_toggled(active.into())
                        .flex()
                        .items_center()
                        .justify_center()
                        .h(px(CTRL_H_SM - 2.0))
                        .px(px(7.0))
                        .rounded(px(CTRL_RADIUS_SM))
                        .border_1()
                        .border_color(if active {
                            Palette::accent_border()
                        } else {
                            Palette::border()
                        })
                        .bg(if active {
                            Palette::accent_soft()
                        } else {
                            Palette::surface_elevated()
                        })
                        .text_size(px(11.0))
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if active {
                            Palette::accent_text()
                        } else {
                            Palette::muted()
                        })
                        .when(!active, |d| {
                            d.hover(|s| {
                                s.bg(Palette::surface_elevated_hover())
                                    .border_color(Palette::border_strong())
                                    .text_color(Palette::text())
                            })
                        })
                        .on_click(move |_, window, cx| cb(pick_val, window, cx))
                        .child(preset.label)
                })),
        )
    })
}
