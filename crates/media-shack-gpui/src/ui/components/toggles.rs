use super::buttons::{lucide_icon, CTRL_BAR_INNER_RADIUS};
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// Standard 36×20 pill toggle switch.
pub fn render_toggle_pill(on: bool) -> impl IntoElement {
    div()
        .w(px(36.0))
        .h(px(20.0))
        .px(px(1.5))
        .rounded_full()
        .border_1()
        .flex()
        .items_center()
        .flex_shrink_0()
        .when(on, |s| {
            s.justify_end()
                .bg(Palette::switch_track())
                .border_color(if Palette::is_high_contrast() {
                    Palette::text()
                } else {
                    Palette::switch_track()
                })
                .shadow(vec![BoxShadow {
                    color: Palette::accent_soft().into(),
                    offset: point(px(0.0), px(0.0)),
                    blur_radius: px(0.0),
                    spread_radius: px(2.0),
                    inset: false,
                }])
        })
        .when(!on, |s| {
            s.justify_start()
                .bg(Palette::surface_elevated())
                .border_color(Palette::border_strong())
                .hover(|h| h.border_color(Palette::muted()))
        })
        .child(
            div()
                .w(px(15.0))
                .h(px(15.0))
                .rounded_full()
                .bg(if on {
                    Palette::switch_thumb_on()
                } else {
                    rgb(0xFFFFFF)
                }),
        )
}

/// Apply keyboard and accessibility behavior to the row that owns the
/// click. Its decorative thumb is not a second, conflicting click target.
pub fn switch_row(id: &'static str, label: &'static str, on: bool, enabled: bool) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(|| id.to_owned())
        .role(Role::Switch)
        .aria_label(label)
        .aria_toggled(on.into())
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .rounded(px(6.0))
        .when(enabled, |el| {
            el.tab_index(0)
                .hover(|s| s.bg(Palette::hover_bg()))
                .focus_visible(|s| s.shadow(Palette::focus_ring()))
        })
        .when(!enabled, |el| el.opacity(0.5))
}

/// Standard 15×15 selection checkbox used across table rows, gallery cards,
/// library lists, and organize panes.
pub fn checkbox(
    id: impl Into<ElementId>,
    checked: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::CheckBox)
        .aria_toggled(checked.into())
        .w(px(15.0))
        .h(px(15.0))
        .rounded(px(4.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .border_1()
        .border_color(if checked {
            Palette::accent()
        } else {
            Palette::border_strong()
        })
        .bg(if checked {
            Palette::accent()
        } else {
            Palette::surface_elevated()
        })
        .on_click(on_click)
        .when(checked, |c| {
            c.child(lucide_icon(IconName::Check, 10.5, Palette::accent_fg()))
        })
}

/// Minimal pill choice / toggle button: borderless muted text when inactive,
/// soft elevated rounded pill with crisp text when active.
pub fn choice_pill(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let id = id.into();
    let label: SharedString = label.into();
    div()
        .id(id.clone())
        .debug_selector(|| id.to_string())
        .role(Role::Button)
        .aria_label(label.clone())
        .aria_toggled(active.into())
        .px(px(10.0))
        .py(px(4.0))
        .rounded(px(CTRL_BAR_INNER_RADIUS))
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
        .text_color(if active {
            Palette::text()
        } else {
            Palette::muted()
        })
        .when(!active, |el| {
            el.hover(|s| s.bg(Palette::hover_bg()).text_color(Palette::text()))
        })
        .on_click(on_click)
        .child(label)
}

/// Bordered toggle chip used for boolean option toggles (e.g. Repair options).
pub fn toggle_chip(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    filter_chip(id, label, on, false, on_click)
}

/// Unified multi-select filter / toggle chip (`CTRL_H_SM` = 24px).
/// Set `pill = true` for rounded-full filter tabs, or `false` for `6px` chips.
pub fn filter_chip(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    pill: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    let mut d = div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .aria_toggled(active.into())
        .flex()
        .items_center()
        .justify_center()
        .gap(px(5.0))
        .h(px(super::buttons::CTRL_H_SM))
        .px(px(8.0))
        .border_1()
        .border_color(if active {
            Palette::accent_border()
        } else {
            Palette::border()
        })
        .bg(if active {
            Palette::accent_soft()
        } else {
            Palette::surface()
        })
        .text_xs()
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
        .when(!active, |el| {
            el.hover(|s| {
                s.bg(Palette::hover_bg())
                    .border_color(Palette::border_strong())
                    .text_color(Palette::text())
            })
        })
        .on_click(on_click)
        .child(label);
    d = if pill {
        d.rounded_full()
    } else {
        d.rounded(px(CTRL_BAR_INNER_RADIUS))
    };
    d
}

/// Shared outer track for stacked multi-select rows inside a sidebar card.
pub fn sidebar_multi_select_stack() -> Div {
    div()
        .flex()
        .flex_col()
        .w_full()
        .gap(px(4.0))
        .p(px(4.0))
        .rounded(px(9.0))
        .bg(Palette::seg_track())
        .border_1()
        .border_color(Palette::border())
}

/// Shared multi-select row inside `sidebar_multi_select_stack()` with left check/plus icon and right tag.
pub fn sidebar_multi_select_row(
    id: &'static str,
    label: &str,
    tag: &str,
    active: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_between()
        .w_full()
        .min_w_0()
        .gap(px(8.0))
        .px(px(10.0))
        .py(px(7.0))
        .rounded(px(7.0))
        .border_1()
        .bg(if active {
            Palette::accent_soft()
        } else {
            rgba(0x00000000)
        })
        .border_color(if active {
            Palette::accent_border()
        } else {
            rgba(0x00000000)
        })
        .when(!active, |d| d.hover(|s| s.bg(Palette::hover_bg())))
        .on_click(on_click)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(7.0))
                .flex_1()
                .min_w_0()
                .child(lucide_icon(
                    if active {
                        IconName::Check
                    } else {
                        IconName::Plus
                    },
                    12.0,
                    if active {
                        Palette::accent_text()
                    } else {
                        Palette::muted()
                    },
                ))
                .child(
                    div()
                        .text_xs()
                        .font_weight(if active {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if active {
                            Palette::text()
                        } else {
                            Palette::muted()
                        })
                        .truncate()
                        .child(label.to_string()),
                ),
        )
        .when(!tag.is_empty(), |d| {
            d.child(
                div()
                    .flex_shrink_0()
                    .text_size(px(10.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if active {
                        Palette::accent_text()
                    } else {
                        Palette::muted()
                    })
                    .child(tag.to_string()),
            )
        })
}

/// Shared outer track for side-by-side multi-select chips inside a sidebar card.
pub fn sidebar_multi_select_row_group() -> Div {
    div()
        .flex()
        .w_full()
        .gap(px(4.0))
        .p(px(3.0))
        .rounded(px(8.0))
        .bg(Palette::seg_track())
        .border_1()
        .border_color(Palette::border())
}

/// Shared multi-select chip inside `sidebar_multi_select_row_group()`.
pub fn sidebar_multi_select_chip(
    id: &'static str,
    label: &str,
    active: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(5.0))
        .px(px(8.0))
        .py(px(5.0))
        .rounded(px(6.0))
        .border_1()
        .bg(if active {
            Palette::accent_soft()
        } else {
            rgba(0x00000000)
        })
        .border_color(if active {
            Palette::accent_border()
        } else {
            rgba(0x00000000)
        })
        .when(!active, |d| d.hover(|s| s.bg(Palette::hover_bg())))
        .on_click(on_click)
        .child(lucide_icon(
            if active {
                IconName::Check
            } else {
                IconName::Plus
            },
            11.0,
            if active {
                Palette::accent_text()
            } else {
                Palette::muted()
            },
        ))
        .child(
            div()
                .text_xs()
                .font_weight(if active {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if active {
                    Palette::text()
                } else {
                    Palette::muted()
                })
                .truncate()
                .child(label.to_string()),
        )
}
