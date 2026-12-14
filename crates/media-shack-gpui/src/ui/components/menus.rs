use crate::ui::theme::Palette;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// Base floating dropdown / popover menu surface to be wrapped in `deferred(...)`.
pub fn dropdown_menu_surface_base() -> Div {
    div()
        .occlude()
        .p(px(4.0))
        .rounded(px(8.0))
        .bg(Palette::surface())
        .border_1()
        .border_color(Palette::border_strong())
        .shadow_md()
        .flex()
        .flex_col()
        .gap(px(2.0))
}

/// Fixed-width floating dropdown / popover menu surface to be wrapped in `deferred(...)`.
pub fn dropdown_menu_surface(width: f32) -> Div {
    dropdown_menu_surface_base().w(px(width))
}

/// Optional uppercase section header inside a `dropdown_menu_surface`.
pub fn dropdown_menu_header(title: impl Into<SharedString>) -> Div {
    div()
        .px(px(8.0))
        .pt(px(3.0))
        .pb(px(3.0))
        .text_size(px(crate::ui::typography::SECTION))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(Palette::muted())
        .child(title.into())
}

/// Interactive row item inside a `dropdown_menu_surface`.
pub fn dropdown_menu_item(id: impl Into<ElementId>, active: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .px(px(8.0))
        .py(px(5.0))
        .rounded(px(6.0))
        .cursor_pointer()
        .text_xs()
        .bg(if active {
            Palette::accent_soft()
        } else {
            rgba(0x00000000)
        })
        .text_color(if active {
            Palette::accent_text()
        } else {
            Palette::text()
        })
        .when(!active, |el| el.hover(|s| s.bg(Palette::hover_bg())))
}
