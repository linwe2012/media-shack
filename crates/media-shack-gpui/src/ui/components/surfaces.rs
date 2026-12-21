use super::buttons::lucide_icon;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::{Scrollbar, ScrollbarAxis};
use gpui_kit::*;

/// Shared single-layer sidebar card matching Transcode's `Queue Setup` cards (`Palette::surface()`).
pub fn sidebar_card() -> Div {
    div()
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .gap(px(10.0))
        .p(px(12.0))
        .rounded(px(10.0))
        .bg(Palette::surface())
        .border_1()
        .border_color(Palette::border())
}

/// Single scroll owner between fixed dialog chrome. An intrinsically sized flex
/// child can take the full height of the cards and report zero scroll range even
/// when the dialog clips them. The absolute viewport instead follows this slot.
pub fn modal_scroll_region(handle: &ScrollHandle, contents: Stateful<Div>) -> Div {
    div()
        .relative()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_hidden()
        .child(
            contents
                .absolute()
                .inset_0()
                .overflow_y_scroll()
                .track_scroll(handle)
                .pr(px(10.0)),
        )
        .child(Scrollbar::new(handle).axis(ScrollbarAxis::Vertical))
}

/// Shared modal overlay backdrop that centers its child and dismisses on backdrop click.
pub fn modal_backdrop(
    id: &'static str,
    on_dismiss: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    child: impl IntoElement,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Dialog)
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgba(0x00000099))
        .on_click(on_dismiss)
        .child(child)
}

/// Shared full-viewport transparent backdrop for click-outside dismissal of bottom-anchored popovers.
pub fn popover_backdrop(
    id: &'static str,
    on_dismiss: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    child: impl IntoElement,
) -> Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .flex_col()
        .justify_end()
        .on_mouse_down(MouseButton::Left, on_dismiss)
        .child(child)
}

/// Shared circular status indicator dot.
pub fn status_dot(size: f32, color: Rgba) -> Div {
    div()
        .w(px(size))
        .h(px(size))
        .rounded_full()
        .flex_shrink_0()
        .bg(color)
}

/// Shared compact tinted `rounded_full()` pill badge with explicit background and foreground colors.
pub fn pill_badge(label: impl Into<SharedString>, bg: Rgba, fg: Rgba) -> Div {
    div()
        .flex_shrink_0()
        .min_w_0()
        .max_w_full()
        .truncate()
        .px(px(6.0))
        .py(px(1.5))
        .rounded_full()
        .bg(bg)
        .text_size(px(10.5))
        .text_color(fg)
        .child(label.into())
}

/// Shared dismissible `rounded_full()` pill chip with trailing `X` icon.
pub fn dismissible_pill(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    bg: Rgba,
    fg: Rgba,
    on_dismiss: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let label_str: SharedString = label.into();
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(format!("Remove {label_str}"))
        .tab_index(0)
        .flex()
        .items_center()
        .gap(px(5.0))
        .px(px(9.0))
        .py(px(3.0))
        .rounded_full()
        .bg(bg)
        .border_1()
        .border_color(Palette::accent_border())
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .on_click(on_dismiss)
        .child(label_str)
        .child(lucide_icon(IconName::X, 10.5, fg))
}

/// Compact accent pill badge used for metrics (PSNR/SSIM/VMAF, etc.).
pub fn metric_pill(label: impl Into<SharedString>) -> impl IntoElement {
    div()
        .px(px(8.0))
        .py(px(3.0))
        .rounded_full()
        .bg(Palette::accent_soft())
        .border_1()
        .border_color(Palette::accent_border())
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(Palette::accent_text())
        .child(label.into())
}

/// Compact rounded status pill (`ok` = success tint, otherwise neutral bordered pill).
pub fn status_badge(label: impl Into<SharedString>, ok: bool) -> Div {
    div()
        .min_w_0()
        .max_w_full()
        .truncate()
        .px(px(6.0))
        .py(px(1.5))
        .rounded_full()
        .bg(if ok {
            Palette::ok_soft()
        } else {
            Palette::seg_track()
        })
        .border_1()
        .border_color(if ok {
            Palette::ok().opacity(0.35)
        } else {
            Palette::border()
        })
        .text_size(px(10.5))
        .text_color(if ok { Palette::ok() } else { Palette::muted() })
        .child(label.into())
}

/// Unified semantic badge tone across GPUI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadgeTone {
    Neutral,
    Accent,
    Ok,
    Warn,
    Danger,
}

/// Unified badge size scale (`Sm` compact 10.5px / `Md` 11.5px).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadgeSize {
    Sm,
    Md,
}

/// Canonical unified badge/pill primitive (`BadgeTone` × `BadgeSize`).
pub fn ui_badge(label: impl Into<SharedString>, tone: BadgeTone, size: BadgeSize) -> Div {
    let (bg, border, fg) = match tone {
        BadgeTone::Neutral => (Palette::seg_track(), Palette::border(), Palette::muted()),
        BadgeTone::Accent => (Palette::accent_soft(), Palette::accent_border(), Palette::accent_text()),
        BadgeTone::Ok => (Palette::ok_soft(), Palette::ok().opacity(0.35), Palette::ok()),
        BadgeTone::Warn => (Palette::warn_soft(), Palette::warn().opacity(0.35), Palette::warn()),
        BadgeTone::Danger => (Palette::danger_soft(), Palette::danger().opacity(0.35), Palette::danger()),
    };
    let (pad_x, pad_y, font_sz) = match size {
        BadgeSize::Sm => (6.0, 1.5, 10.5),
        BadgeSize::Md => (8.0, 2.5, 11.5),
    };
    div()
        .flex_shrink_0()
        .min_w_0()
        .max_w_full()
        .truncate()
        .px(px(pad_x))
        .py(px(pad_y))
        .rounded_full()
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_size(px(font_sz))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(fg)
        .child(label.into())
}

/// Shared Settings status pill with consistent padding, radius, and semantic tone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsPillTone {
    Ok,
    Accent,
    Warn,
    Neutral,
}

pub fn settings_status_pill(label: impl Into<SharedString>, tone: SettingsPillTone) -> Div {
    let mapped = match tone {
        SettingsPillTone::Ok => BadgeTone::Ok,
        SettingsPillTone::Accent => BadgeTone::Accent,
        SettingsPillTone::Warn => BadgeTone::Warn,
        SettingsPillTone::Neutral => BadgeTone::Neutral,
    };
    ui_badge(label, mapped, BadgeSize::Md)
}

/// Sidebar status row with bold label on the left and a `status_badge` on the right.
pub fn status_row(label: &str, badge: &str, ok: bool) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .w_full()
        .min_w_0()
        .gap(px(6.0))
        .text_xs()
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(Palette::text())
                .child(label.to_string()),
        )
        .child(status_badge(badge.to_string(), ok))
}
