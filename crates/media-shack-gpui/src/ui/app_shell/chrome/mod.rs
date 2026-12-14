mod action_bar;
mod lineage;
mod status_bar;
mod tab_bar;

use super::MediaShackApp;
use crate::ui::theme::Palette;
use gpui_kit::*;

impl MediaShackApp {
    pub(in crate::ui) fn scroll_tab_strip(&self, direction: f32, cx: &mut Context<Self>) {
        let max_x = f32::from(self.tab_strip_scroll_handle.max_offset().x).abs();
        if max_x <= 1.0 {
            return;
        }
        let cur = self.tab_strip_scroll_handle.offset();
        let viewport_w = f32::from(self.tab_strip_scroll_handle.bounds().size.width);
        let step = (viewport_w * 0.65).clamp(140.0, 320.0);
        let next_x = (f32::from(cur.x) + direction * step).clamp(-max_x, 0.0);
        self.tab_strip_scroll_handle
            .set_offset(point(px(next_x), cur.y));
        cx.notify();
    }

    pub(in crate::ui) fn render_window_controls(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_maximized = window.is_maximized();
        let icon_color = Palette::text();
        let close_icon_color = if self.win_close_hovered {
            rgb(0xFFFFFF)
        } else {
            icon_color
        };

        div()
            .flex()
            .flex_shrink_0()
            .items_stretch()
            .h(px(40.0))
            .cursor_default()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("btn-win-minimize")
                    .debug_selector(|| "btn-win-minimize".to_owned())
                    .window_control_area(WindowControlArea::Min)
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(46.0))
                    .h(px(40.0))
                    .cursor_default()
                    .hover(|s| s.bg(Palette::hover_bg()))
                    .active(|s| s.bg(Palette::tab_hover()))
                    .on_click(cx.listener(|_this, _, window, _cx| {
                        window.minimize_window();
                    }))
                    .child(div().w(px(10.0)).h(px(1.0)).bg(icon_color)),
            )
            .child(
                div()
                    .id("btn-win-maximize")
                    .debug_selector(|| "btn-win-maximize".to_owned())
                    .window_control_area(WindowControlArea::Max)
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(46.0))
                    .h(px(40.0))
                    .cursor_default()
                    .hover(|s| s.bg(Palette::hover_bg()))
                    .active(|s| s.bg(Palette::tab_hover()))
                    .on_click(cx.listener(|_this, _, window, _cx| {
                        window.zoom_window();
                    }))
                    .child(if is_maximized {
                        div()
                            .relative()
                            .w(px(10.0))
                            .h(px(10.0))
                            .child(
                                // Back L-frame peeking behind the top-right edge so hover/translucent
                                // backgrounds remain transparent inside the front square.
                                canvas(
                                    |_, _, _| {},
                                    move |bounds, _, window, _cx| {
                                        let ox = f32::from(bounds.origin.x);
                                        let oy = f32::from(bounds.origin.y);
                                        let mut pb = PathBuilder::stroke(px(1.0));
                                        pb.move_to(point(px(ox + 2.0), px(oy + 2.0)));
                                        pb.line_to(point(px(ox + 2.0), px(oy + 0.5)));
                                        pb.line_to(point(px(ox + 9.0), px(oy + 0.5)));
                                        pb.line_to(point(px(ox + 9.5), px(oy + 1.0)));
                                        pb.line_to(point(px(ox + 9.5), px(oy + 8.0)));
                                        pb.line_to(point(px(ox + 8.0), px(oy + 8.0)));
                                        if let Ok(path) = pb.build() {
                                            window.paint_path(path, Hsla::from(icon_color));
                                        }
                                    },
                                )
                                .absolute()
                                .inset_0(),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .bottom_0()
                                    .left_0()
                                    .w(px(8.0))
                                    .h(px(8.0))
                                    .border_1()
                                    .border_color(icon_color)
                                    .rounded(px(1.5)),
                            )
                    } else {
                        div()
                            .w(px(10.0))
                            .h(px(10.0))
                            .border_1()
                            .border_color(icon_color)
                            .rounded(px(1.5))
                    }),
            )
            .child(
                div()
                    .id("btn-win-close")
                    .debug_selector(|| "btn-win-close".to_owned())
                    .window_control_area(WindowControlArea::Close)
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(46.0))
                    .h(px(40.0))
                    .cursor_default()
                    .hover(|s| s.bg(rgb(0xC42B1C)))
                    .active(|s| s.bg(rgb(0xB12618)))
                    .on_hover(cx.listener(|this, hovered, _, cx| {
                        if this.win_close_hovered != *hovered {
                            this.win_close_hovered = *hovered;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.handle_window_should_close(cx) {
                            window.remove_window();
                        }
                    }))
                    .child(
                        canvas(
                            |_, _, _| {},
                            move |bounds, _, window, _cx| {
                                let ox = f32::from(bounds.origin.x);
                                let oy = f32::from(bounds.origin.y);
                                let mut pb = PathBuilder::stroke(px(1.05));
                                pb.move_to(point(px(ox + 0.75), px(oy + 0.75)));
                                pb.line_to(point(px(ox + 9.25), px(oy + 9.25)));
                                pb.move_to(point(px(ox + 9.25), px(oy + 0.75)));
                                pb.line_to(point(px(ox + 0.75), px(oy + 9.25)));
                                if let Ok(path) = pb.build() {
                                    window.paint_path(path, Hsla::from(close_icon_color));
                                }
                            },
                        )
                        .w(px(10.0))
                        .h(px(10.0)),
                    ),
            )
    }

}
