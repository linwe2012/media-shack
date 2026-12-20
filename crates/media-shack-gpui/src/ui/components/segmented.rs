use super::buttons::{CTRL_BAR_HEIGHT, CTRL_BAR_INNER_HEIGHT, CTRL_BAR_INNER_RADIUS, CTRL_BAR_RADIUS};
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

/// Compact single-row segmented track container matching `CTRL_BAR_HEIGHT` (30px).
pub fn seg_track() -> Div {
    div()
        .flex()
        .items_center()
        .min_h(px(CTRL_BAR_HEIGHT))
        .gap(px(2.0))
        .p(px(2.0))
        .rounded(px(CTRL_BAR_RADIUS))
        .bg(Palette::seg_track())
        .border_1()
        .border_color(Palette::border())
}

/// Horizontal Settings-style wrapping segmented track matching `CTRL_BAR_HEIGHT` (30px) when single-row.
pub fn seg_track_bar() -> Div {
    div()
        .flex()
        .items_center()
        .flex_wrap()
        .min_h(px(CTRL_BAR_HEIGHT))
        .gap(px(2.0))
        .p(px(2.0))
        .rounded(px(CTRL_BAR_RADIUS))
        .bg(Palette::seg_track())
        .border_1()
        .border_color(Palette::border())
}

/// Borderless / transparent segmented container (no recessed track background or outer border).
/// Use for lightweight inline switches and pill-chip mode rails.
pub fn seg_bare_bar() -> Div {
    div()
        .flex()
        .items_center()
        .flex_wrap()
        .min_h(px(CTRL_BAR_HEIGHT))
        .gap(px(4.0))
}

/// Unified multi-row segmented grid track matching the Max Resolution selector:
/// ONE outer `seg_track` bordered container holding multiple compact rows.
pub fn seg_track_grid() -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .p(px(2.0))
        .rounded(px(CTRL_BAR_RADIUS))
        .bg(Palette::seg_track())
        .border_1()
        .border_color(Palette::border())
}

/// Row inside [`seg_track_grid`].
pub fn seg_grid_row() -> Div {
    div().flex().gap(px(2.0))
}

/// Canonical segmented option button used inside [`seg_track`], [`seg_track_bar`], and [`seg_track_grid`].
/// `flex_fill = true` stretches options evenly (`flex_1`); `flex_fill = false` sizes each tab to its label.
pub fn seg_option(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    flex_fill: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    seg_option_base(id, active, flex_fill, on_click)
        .aria_label(label.clone())
        .child(label)
}

/// Shared pressed/hover/focus treatment for labeled and icon+label options.
pub fn seg_option_base(
    id: impl Into<ElementId>,
    active: bool,
    flex_fill: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let id = id.into();
    let mut d = div()
        .id(id.clone())
        .debug_selector(|| id.to_string())
        .role(Role::Button)
        .aria_toggled(active.into())
        .h(px(CTRL_BAR_INNER_HEIGHT))
        .rounded(px(CTRL_BAR_INNER_RADIUS))
        .flex()
        .items_center()
        .justify_center()
        .text_xs()
        .font_weight(if active {
            FontWeight::MEDIUM
        } else {
            FontWeight::NORMAL
        })
        .bg(if active {
            Palette::seg_active()
        } else {
            rgba(0x00000000)
        })
        .border_1()
        .border_color(if active {
            Palette::seg_active_border()
        } else {
            rgba(0x00000000)
        })
        .text_color(if active {
            Palette::text()
        } else {
            Palette::muted()
        })
        .when(!active, |el| {
            el.hover(|s| s.bg(Palette::hover_bg()).text_color(Palette::text()))
        })
        .on_click(on_click)
        .tab_index(0)
        .focus_visible(|s| s.shadow(Palette::focus_ring()));
    if flex_fill {
        d = d.flex_1().min_w_0().px(px(6.0));
    } else {
        d = d.px(px(9.0)).whitespace_nowrap();
    }
    d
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
        .child(seg_option(
            left_id,
            left_label.to_string(),
            left_active,
            true,
            on_left,
        ))
        .child(seg_option(
            right_id,
            right_label.to_string(),
            !left_active,
            true,
            on_right,
        ))
}
