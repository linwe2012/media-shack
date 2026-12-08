use crate::ui::theme::Palette;
use gpui_kit::*;

/// Shared rounded progress track container (for single-fill or multi-segment bars).
pub fn progress_track(height: f32) -> Div {
    div()
        .w_full()
        .h(px(height))
        .rounded_full()
        .bg(Palette::seg_track())
        .overflow_hidden()
        .flex()
        .items_center()
}

/// Shared determinate progress bar (`ratio` clamped to `0.0..=1.0`).
pub fn progress_bar(ratio: f32, height: f32, fill_color: Rgba) -> Div {
    let clamped = ratio.clamp(0.0, 1.0);
    progress_track(height).child(
        div()
            .h_full()
            .w(relative(clamped))
            .rounded_full()
            .bg(fill_color),
    )
}
