use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable};
use gpui_kit::*;

pub const CTRL_BAR_HEIGHT: f32 = 30.0;
pub const CTRL_BAR_RADIUS: f32 = 8.0;
pub const CTRL_BAR_INNER_HEIGHT: f32 = 24.0;
pub const CTRL_BAR_INNER_RADIUS: f32 = 6.0;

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
        .cursor_pointer()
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
        .text_xs()
        .text_color(if active {
            Palette::accent_text()
        } else {
            Palette::text()
        })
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
    let id = id.into();
    let label: SharedString = label.into();
    let button = div()
        .id(id.clone())
        .debug_selector(|| id.to_string())
        .role(Role::Button)
        .aria_label(label.clone())
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(12.0))
        .py(px(6.0))
        .rounded(px(7.0))
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .bg(if primary {
            Palette::accent()
        } else {
            Palette::surface_elevated()
        })
        .border_1()
        .border_color(if primary {
            Palette::accent()
        } else {
            Palette::border()
        })
        .text_color(if primary {
            Palette::accent_fg()
        } else {
            Palette::text()
        })
        .child(label);
    if let Some(reason) = disabled_reason {
        return button
            .opacity(0.55)
            .tooltip(crate::ui::app_shell::shell_tooltip(reason))
            .into_any_element();
    }
    super::motion::PressFeedback(id, button.cursor_pointer().on_click(on_click)).into_any_element()
}

/// Compact icon + label pill action button used in inspector / detail headers.
pub fn detail_pill_btn(
    id: impl Into<ElementId>,
    icon: IconName,
    label: impl Into<SharedString>,
    primary: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let id = id.into();
    let label: SharedString = label.into();
    let button = div()
        .id(id.clone())
        .role(Role::Button)
        .aria_label(label.clone())
        .flex()
        .items_center()
        .gap(px(4.0))
        .px(px(8.0))
        .py(px(4.0))
        .rounded(px(6.0))
        .cursor_pointer()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .bg(if primary {
            Palette::accent_soft()
        } else {
            Palette::surface()
        })
        .border_1()
        .border_color(if primary {
            Palette::accent_border()
        } else {
            Palette::border()
        })
        .text_color(if primary {
            Palette::accent_text()
        } else {
            Palette::text()
        })
        .hover(|s| s.bg(Palette::hover_bg()))
        .on_click(on_click)
        .child(lucide_icon(
            icon,
            11.0,
            if primary {
                Palette::accent_text()
            } else {
                Palette::muted()
            },
        ))
        .child(label);
    super::motion::PressFeedback(id, button)
}

/// Unified segmented `Files | Folder` add-media control shared by the Action Bar
/// and the Status Bar Lineage Popover so both render with identical structure,
/// icons, borders, and hover feedback.
pub fn add_media_segmented_group(
    files_id: impl Into<ElementId>,
    folder_id: impl Into<ElementId>,
    compact: bool,
    on_add_files: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_add_folder: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let height = if compact { 26.0 } else { 28.0 };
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
                .cursor_pointer()
                .border_r_1()
                .border_color(Palette::border())
                .text_xs()
                .text_color(Palette::text())
                .hover(|s| s.bg(Palette::seg_active()))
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
                .cursor_pointer()
                .text_xs()
                .text_color(Palette::text())
                .hover(|s| s.bg(Palette::seg_active()))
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
        .child(
            div()
                .id(folder_id)
                .flex()
                .items_center()
                .gap(px(6.0))
                .px(px(14.0))
                .py(px(7.0))
                .rounded(px(8.0))
                .cursor_pointer()
                .bg(Palette::accent())
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(Palette::accent_fg())
                .on_click(on_add_folder)
                .child(lucide_icon(
                    IconName::FolderOpen,
                    13.5,
                    Palette::accent_fg(),
                ))
                .child("Browse Folder…"),
        )
        .child(
            div()
                .id(files_id)
                .flex()
                .items_center()
                .gap(px(6.0))
                .px(px(14.0))
                .py(px(7.0))
                .rounded(px(8.0))
                .cursor_pointer()
                .bg(Palette::surface_elevated())
                .border_1()
                .border_color(Palette::border_strong())
                .hover(|s| s.bg(Palette::seg_active()))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(Palette::text())
                .on_click(on_add_files)
                .child(lucide_icon(IconName::Plus, 13.5, Palette::text()))
                .child("Add Files…"),
        )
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
        .cursor_pointer()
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
