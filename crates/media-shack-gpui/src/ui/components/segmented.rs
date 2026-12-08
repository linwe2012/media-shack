use super::buttons::{CTRL_BAR_HEIGHT, CTRL_BAR_RADIUS};
use crate::ui::theme::Palette;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// Toolbar-height segmented group track (`CTRL_BAR_HEIGHT = 30px`).
pub fn toolbar_seg_group() -> Div {
    div()
        .flex()
        .items_center()
        .h(px(CTRL_BAR_HEIGHT))
        .gap(px(2.0))
        .p(px(2.0))
        .rounded(px(CTRL_BAR_RADIUS))
        .bg(Palette::seg_track())
        .border_1()
        .border_color(Palette::border())
}

/// Compact segmented track container for inline/sidebar segmented controls.
pub fn seg_track() -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(3.0))
        .p(px(2.0))
        .rounded(px(7.0))
        .bg(Palette::seg_track())
        .border_1()
        .border_color(Palette::border())
}

/// Shared 2-option sidebar segmented control matching Transcode's `Mode` / `Codec` / `Preset Tier` switches.
pub fn sidebar_seg_pair(
    left_id: &'static str,
    left_label: &str,
    right_id: &'static str,
    right_label: &str,
    left_active: bool,
    on_left: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_right: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    seg_track()
        .w_full()
        .child(
            div()
                .id(left_id)
                .flex_1()
                .min_w_0()
                .px(px(6.0))
                .py(px(4.0))
                .rounded(px(5.0))
                .flex()
                .justify_center()
                .cursor_pointer()
                .text_xs()
                .font_weight(if left_active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .truncate()
                .bg(if left_active {
                    Palette::seg_active()
                } else {
                    rgba(0x00000000)
                })
                .text_color(if left_active {
                    Palette::text()
                } else {
                    Palette::muted()
                })
                .when(!left_active, |d| {
                    d.hover(|s| s.bg(Palette::hover_bg()).text_color(Palette::text()))
                })
                .on_click(on_left)
                .child(left_label.to_string()),
        )
        .child(
            div()
                .id(right_id)
                .flex_1()
                .min_w_0()
                .px(px(6.0))
                .py(px(4.0))
                .rounded(px(5.0))
                .flex()
                .justify_center()
                .cursor_pointer()
                .text_xs()
                .font_weight(if !left_active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .truncate()
                .bg(if !left_active {
                    Palette::seg_active()
                } else {
                    rgba(0x00000000)
                })
                .text_color(if !left_active {
                    Palette::text()
                } else {
                    Palette::muted()
                })
                .when(left_active, |d| {
                    d.hover(|s| s.bg(Palette::hover_bg()).text_color(Palette::text()))
                })
                .on_click(on_right)
                .child(right_label.to_string()),
        )
}
