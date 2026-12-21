use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// Unified control height scale — all interactive controls (buttons, segmented tracks,
/// inline actions, and download triggers) must pick from this scale instead of ad-hoc `py(...)`.
pub const CTRL_H_SM: f32 = 24.0;
pub const CTRL_H_MD: f32 = 30.0;
pub const CTRL_H_LG: f32 = 34.0;
pub const CTRL_RADIUS_SM: f32 = 6.0;
pub const CTRL_RADIUS_MD: f32 = 8.0;

pub const CTRL_BAR_HEIGHT: f32 = CTRL_H_MD;
pub const CTRL_BAR_RADIUS: f32 = CTRL_RADIUS_MD;
pub const CTRL_BAR_INNER_HEIGHT: f32 = 26.0;
pub const CTRL_BAR_INNER_RADIUS: f32 = CTRL_RADIUS_SM;

pub fn lucide_icon(name: IconName, sz: f32, color: Rgba) -> Icon {
    Icon::new(name).with_size(px(sz)).text_color(color)
}

/// Standard toolbar control button matching `CTRL_BAR_HEIGHT` (30px) and `CTRL_BAR_RADIUS` (8px).
pub fn toolbar_control_btn(id: impl Into<ElementId>, active: bool) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_toggled(active.into())
        .flex()
        .items_center()
        .justify_center()
        .h(px(CTRL_BAR_HEIGHT))
        .rounded(px(CTRL_BAR_RADIUS))
        .active(|s| s.opacity(0.90))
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
        .hover(move |s| {
            if active {
                s.bg(Palette::accent().opacity(0.20))
            } else {
                s.bg(Palette::surface_elevated_hover())
                    .border_color(Palette::border_strong())
            }
        })
        .text_xs()
        .text_color(if active {
            Palette::accent_text()
        } else {
            Palette::text()
        })
}

/// Unified button size scale aligned across GPUI and Tauri (`sm` = 24px, `md` = 30px, `lg` = 34px).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonSize {
    Sm,
    Md,
    Lg,
}

impl ButtonSize {
    pub const fn height(self) -> f32 {
        match self {
            Self::Sm => CTRL_H_SM,
            Self::Md => CTRL_H_MD,
            Self::Lg => CTRL_H_LG,
        }
    }

    pub const fn radius(self) -> f32 {
        match self {
            Self::Sm => CTRL_RADIUS_SM,
            Self::Md | Self::Lg => CTRL_RADIUS_MD,
        }
    }

    pub const fn pad_x(self) -> f32 {
        match self {
            Self::Sm => 8.0,
            Self::Md => 12.0,
            Self::Lg => 14.0,
        }
    }

    pub const fn icon_size(self) -> f32 {
        match self {
            Self::Sm => 11.5,
            Self::Md => 13.0,
            Self::Lg => 13.5,
        }
    }
}

/// Unified semantic button variants across the GPUI design system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonVariant {
    Primary,
    Secondary,
    Ghost,
    Danger,
    DangerSoft,
    Warn,
    AccentSoft,
}

fn button_palette(variant: ButtonVariant) -> (Rgba, Rgba, Rgba, Rgba, Rgba) {
    // (bg, border, fg, hover_bg, hover_border)
    match variant {
        ButtonVariant::Primary => (
            Palette::accent(),
            Palette::accent(),
            Palette::accent_fg(),
            Palette::accent_hover(),
            Palette::accent_hover(),
        ),
        ButtonVariant::Secondary => (
            Palette::surface_elevated(),
            Palette::border(),
            Palette::text(),
            Palette::surface_elevated_hover(),
            Palette::border_strong(),
        ),
        ButtonVariant::Ghost => (
            rgba(0x00000000),
            rgba(0x00000000),
            Palette::text(),
            Palette::hover_bg(),
            rgba(0x00000000),
        ),
        ButtonVariant::Danger => (
            Palette::danger(),
            Palette::danger(),
            Palette::danger_fg(),
            Palette::danger(),
            Palette::danger(),
        ),
        ButtonVariant::DangerSoft => (
            Palette::danger_soft(),
            Palette::danger(),
            Palette::danger(),
            Palette::danger().opacity(0.22),
            Palette::danger(),
        ),
        ButtonVariant::Warn => (
            Palette::warn(),
            Palette::warn(),
            Palette::warn_fg(),
            Palette::warn(),
            Palette::warn(),
        ),
        ButtonVariant::AccentSoft => (
            Palette::accent_soft(),
            Palette::accent_border(),
            Palette::accent_text(),
            Palette::accent_soft(),
            Palette::accent(),
        ),
    }
}

/// Canonical unified button primitive supporting `ButtonSize` (`Sm`/`Md`/`Lg`) and
/// `ButtonVariant` (`Primary`/`Secondary`/`Ghost`/`Danger`/`Warn`/`AccentSoft`),
/// optional leading icon, disabled tooltip, cursor pointer, and press feedback.
pub fn ui_button_with_icon(
    id: impl Into<ElementId>,
    icon: Option<IconName>,
    label: impl Into<SharedString>,
    size: ButtonSize,
    variant: ButtonVariant,
    disabled_reason: Option<&'static str>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let id = id.into();
    let label: SharedString = label.into();
    let (bg, border, fg, hover_bg, hover_border) = button_palette(variant);
    let has_border = matches!(
        variant,
        ButtonVariant::Secondary | ButtonVariant::AccentSoft | ButtonVariant::DangerSoft
    ) || (Palette::is_high_contrast() && variant != ButtonVariant::Ghost);
    let weight = match variant {
        ButtonVariant::Primary | ButtonVariant::Danger | ButtonVariant::Warn => {
            FontWeight::SEMIBOLD
        }
        ButtonVariant::Secondary
        | ButtonVariant::Ghost
        | ButtonVariant::AccentSoft
        | ButtonVariant::DangerSoft => {
            if size == ButtonSize::Md {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            }
        }
    };
    let mut button = div()
        .id(id.clone())
        .debug_selector(|| id.to_string())
        .role(Role::Button)
        .aria_label(label.clone())
        .flex()
        .items_center()
        .justify_center()
        .gap(px(if size == ButtonSize::Sm { 4.0 } else { 6.0 }))
        .flex_shrink_0()
        .whitespace_nowrap()
        .h(px(size.height()))
        .px(px(size.pad_x()))
        .rounded(px(size.radius()))
        .text_xs()
        .font_weight(weight)
        .bg(bg)
        .when(has_border, |el| el.border_1().border_color(border))
        .text_color(fg);
    if let Some(icon_name) = icon {
        let icon_color = if variant == ButtonVariant::Secondary && size == ButtonSize::Sm {
            Palette::muted()
        } else {
            fg
        };
        button = button.child(lucide_icon(icon_name, size.icon_size(), icon_color));
    }
    button = button.child(label);
    if let Some(reason) = disabled_reason {
        return button
            .opacity(0.55)
            .tooltip(crate::ui::app_shell::shell_tooltip(reason))
            .into_any_element();
    }
    let interactive = button
        .cursor_pointer()
        .hover(move |s| {
            if has_border {
                s.bg(hover_bg).border_color(hover_border)
            } else {
                s.bg(hover_bg)
            }
        })
        .on_click(on_click);
    super::motion::PressFeedback(id, interactive).into_any_element()
}

/// Canonical unified text button (`ButtonSize` × `ButtonVariant`).
pub fn ui_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    size: ButtonSize,
    variant: ButtonVariant,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    ui_button_with_icon(id, None, label, size, variant, None, on_click)
}

/// Canonical unified square icon-only button (`ButtonSize` × `ButtonVariant`).
pub fn ui_icon_button(
    id: impl Into<ElementId>,
    icon: IconName,
    aria_label: impl Into<SharedString>,
    size: ButtonSize,
    variant: ButtonVariant,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let id = id.into();
    let aria_label: SharedString = aria_label.into();
    let (bg, border, fg, hover_bg, hover_border) = button_palette(variant);
    let has_border = matches!(
        variant,
        ButtonVariant::Secondary | ButtonVariant::AccentSoft | ButtonVariant::DangerSoft
    ) || (Palette::is_high_contrast() && variant != ButtonVariant::Ghost);
    let interactive = div()
        .id(id.clone())
        .debug_selector(|| id.to_string())
        .role(Role::Button)
        .aria_label(aria_label)
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .w(px(size.height()))
        .h(px(size.height()))
        .rounded(px(size.radius()))
        .bg(bg)
        .when(has_border, |el| el.border_1().border_color(border))
        .text_color(fg)
        .cursor_pointer()
        .hover(move |s| {
            if has_border {
                s.bg(hover_bg).border_color(hover_border)
            } else {
                s.bg(hover_bg)
            }
        })
        .on_click(on_click)
        .child(lucide_icon(icon, size.icon_size(), fg));
    super::motion::PressFeedback(id, interactive).into_any_element()
}

/// Standard primary / secondary action button for modals, cards, and panels.
pub fn modal_btn(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    primary: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    modal_btn_when(id, label, primary, None, on_click)
}

/// Keep primary controls in place while temporarily unavailable. A disabled
/// control has a reason, no press animation and no click listener.
pub fn modal_btn_when(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    primary: bool,
    disabled_reason: Option<&'static str>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    ui_button_with_icon(
        id,
        None,
        label,
        ButtonSize::Md,
        if primary {
            ButtonVariant::Primary
        } else {
            ButtonVariant::Secondary
        },
        disabled_reason,
        on_click,
    )
}

/// Compact icon + label pill action button used in inspector / detail headers.
pub fn detail_pill_btn(
    id: impl Into<ElementId>,
    icon: IconName,
    label: impl Into<SharedString>,
    primary: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    ui_button_with_icon(
        id,
        Some(icon),
        label,
        ButtonSize::Sm,
        if primary {
            ButtonVariant::AccentSoft
        } else {
            ButtonVariant::Secondary
        },
        None,
        on_click,
    )
}

/// Unified segmented `Files | Folder` add-media control shared by the Action Bar
/// and the Status Bar Lineage Popover so both render with identical structure,
/// icons, borders, and hover feedback.
/// Shared bottom status bar interactive item: full bar height, flush against
/// neighboring `status_bar_sep()` dividers, with unified hover and active fills.
pub fn status_bar_btn(id: impl Into<ElementId>, active: bool) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_toggled(active.into())
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(6.0))
        .h_full()
        .px(px(10.0))
        .text_size(px(11.5))
        .text_color(Palette::text())
        .bg(if active {
            Palette::text().opacity(0.11)
        } else {
            rgba(0x00000000)
        })
        .hover(move |s| {
            s.bg(if active {
                Palette::text().opacity(0.16)
            } else {
                Palette::text().opacity(0.08)
            })
        })
}

/// Shared 1px × 12px vertical separator for the bottom status bar.
pub fn status_bar_sep() -> Div {
    div()
        .w(px(1.0))
        .h(px(12.0))
        .flex_shrink_0()
        .bg(Palette::border())
}

pub fn add_media_segmented_group(
    files_id: impl Into<ElementId>,
    folder_id: impl Into<ElementId>,
    compact: bool,
    on_add_files: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_add_folder: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let height = if compact { 26.0 } else { CTRL_BAR_HEIGHT };
    let radius = if compact { 7.0 } else { CTRL_BAR_RADIUS };
    let pad_x = if compact { 8.0 } else { 9.0 };
    let icon_sz = 13.0;

    div()
        .flex()
        .items_center()
        .h(px(height))
        .rounded(px(radius))
        .border_1()
        .border_color(Palette::border())
        .bg(Palette::surface_elevated())
        .overflow_hidden()
        .child(
            div()
                .id(files_id)
                .role(Role::Button)
                .aria_label("Add Files")
                .flex()
                .items_center()
                .gap(px(5.0))
                .h_full()
                .px(px(pad_x))
                .border_r_1()
                .border_color(Palette::border())
                .text_xs()
                .text_color(Palette::text())
                .cursor_pointer()
                .hover(|s| s.bg(Palette::surface_elevated_hover()))
                .on_click(on_add_files)
                .child(lucide_icon(IconName::Plus, icon_sz, Palette::text()))
                .child("Files"),
        )
        .child(
            div()
                .id(folder_id)
                .role(Role::Button)
                .aria_label("Add Folder")
                .flex()
                .items_center()
                .gap(px(5.0))
                .h_full()
                .px(px(pad_x))
                .text_xs()
                .text_color(Palette::text())
                .cursor_pointer()
                .hover(|s| s.bg(Palette::surface_elevated_hover()))
                .on_click(on_add_folder)
                .child(lucide_icon(IconName::FolderOpen, icon_sz, Palette::text()))
                .child("Folder"),
        )
}

/// Unified empty-state `Browse Folder…` (primary) + `Add Files…` (secondary) action pair
/// shared across the main workspace empty state and Organize empty state.
pub fn empty_media_actions(
    folder_id: impl Into<ElementId>,
    files_id: impl Into<ElementId>,
    on_add_folder: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_add_files: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .pt(px(4.0))
        .child(ui_button_with_icon(
            folder_id,
            Some(IconName::FolderOpen),
            "Browse Folder…",
            ButtonSize::Lg,
            ButtonVariant::Primary,
            None,
            on_add_folder,
        ))
        .child(ui_button_with_icon(
            files_id,
            Some(IconName::Plus),
            "Add Files…",
            ButtonSize::Lg,
            ButtonVariant::Secondary,
            None,
            on_add_files,
        ))
}

/// Inline contextual help; the question mark is not part of the setting's hit target.
pub fn question_button(
    id: &'static str,
    label: &'static str,
    expanded: bool,
    focus: &FocusHandle,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(|| id.to_owned())
        .role(Role::Button)
        .aria_label(label)
        .aria_expanded(expanded)
        .track_focus(focus)
        .tab_index(0)
        .focus_visible(|s| s.shadow(Palette::focus_ring()))
        .size(px(15.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .border_1()
        .border_color(if expanded {
            Palette::accent_border()
        } else {
            Palette::border()
        })
        .bg(if expanded {
            Palette::accent_soft()
        } else {
            rgba(0x00000000)
        })
        .text_color(if expanded {
            Palette::accent_text()
        } else {
            Palette::muted()
        })
        .hover(|s| s.bg(Palette::hover_bg()))
        .child("?")
        .on_click(on_click)
}
