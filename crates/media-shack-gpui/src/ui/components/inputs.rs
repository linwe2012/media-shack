use super::buttons::{lucide_icon, ButtonSize};
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{Sizable, Size as ComponentSize};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// Standard boxed text input wrapper (`Sm` 24px / `Md` 30px / `Lg` 34px) with a
/// clear 1px border separating the field from its surrounding surface.
///
/// Note: Specially designed inline/seamless inputs (such as the video list table
/// filename search and filter page compound bars) intentionally keep their own
/// borderless chrome and should not be replaced with `ui_input_box`.
pub fn ui_input_box(state: &Entity<InputState>, size: ButtonSize, active: bool) -> Div {
    let comp_size = match size {
        ButtonSize::Sm => ComponentSize::XSmall,
        ButtonSize::Md => ComponentSize::XSmall,
        ButtonSize::Lg => ComponentSize::Small,
    };
    div()
        .flex()
        .items_center()
        .h(px(size.height()))
        .px(px(8.0))
        .rounded(px(size.radius()))
        .bg(Palette::canvas())
        .border_1()
        .border_color(if active {
            Palette::accent_border()
        } else {
            Palette::border()
        })
        .child(
            div().flex_1().min_w_0().child(
                Input::new(state)
                    .with_size(comp_size)
                    .appearance(false)
                    .w_full()
                    .py_0()
                    .bg(rgba(0x00000000))
                    .border_0(),
            ),
        )
}

/// Standard boxed search input with leading Search icon, optional shortcut badge
/// or match counter, and a clear (`X`) button when non-empty.
pub fn ui_search_box(
    clear_id: impl Into<ElementId>,
    state: &Entity<InputState>,
    size: ButtonSize,
    has_query: bool,
    shortcut_hint: Option<&'static str>,
    count_label: Option<String>,
    on_clear: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let comp_size = match size {
        ButtonSize::Sm | ButtonSize::Md => ComponentSize::XSmall,
        ButtonSize::Lg => ComponentSize::Small,
    };
    div()
        .flex()
        .items_center()
        .gap(px(5.0))
        .h(px(size.height()))
        .px(px(8.0))
        .rounded(px(size.radius()))
        .bg(Palette::canvas())
        .border_1()
        .border_color(if has_query {
            Palette::accent_border()
        } else {
            Palette::border()
        })
        .child(lucide_icon(IconName::Search, 12.0, Palette::muted()))
        .child(
            div().flex_1().min_w_0().child(
                Input::new(state)
                    .with_size(comp_size)
                    .appearance(false)
                    .w_full()
                    .py_0()
                    .bg(rgba(0x00000000))
                    .border_0(),
            ),
        )
        .when(!has_query, |d| {
            d.when_some(shortcut_hint, |d2, hint| {
                d2.child(
                    div()
                        .px(px(5.0))
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .bg(Palette::surface_elevated())
                        .border_1()
                        .border_color(Palette::border())
                        .text_size(px(10.0))
                        .text_color(Palette::muted())
                        .child(hint),
                )
            })
        })
        .when(has_query, |d| {
            d.when_some(count_label, |d2, count| {
                d2.child(
                    div()
                        .text_size(px(10.0))
                        .text_color(Palette::muted())
                        .child(count),
                )
            })
            .child(
                div()
                    .id(clear_id)
                    .p(px(2.0))
                    .rounded(px(4.0))
                    .hover(|s| s.bg(Palette::hover_bg()))
                    .on_click(on_clear)
                    .child(lucide_icon(IconName::X, 11.0, Palette::muted())),
            )
        })
}
