//! Reusable presentation paging. No operation or selection is sliced here.
use super::modal_btn_when;
use crate::ui::app_shell::{format_thousands, MediaShackApp};
use crate::ui::theme::Palette;
use gpui_kit::*;
use std::ops::Range;

pub(in crate::ui) struct ReviewPage {
    pub rows: Range<usize>,
    pub controls: Option<Div>,
}

fn bounds(total: usize, requested: usize, size: usize) -> (usize, Range<usize>) {
    let size = size.max(1);
    let page = requested.min(total.saturating_sub(1) / size);
    let start = page * size;
    (page, start..total.min(start.saturating_add(size)))
}

pub(in crate::ui) fn review_page(
    id: &'static str,
    total: usize,
    requested: usize,
    size: usize,
    cx: &mut Context<MediaShackApp>,
    change: impl Fn(&mut MediaShackApp, usize) + Clone + 'static,
) -> ReviewPage {
    let (page, rows) = bounds(total, requested, size);
    let previous = change.clone();
    let controls = (total > size.max(1)).then(|| {
        div()
            .flex()
            .items_center()
            .flex_shrink_0()
            .gap(px(8.0))
            .text_xs()
            .text_color(Palette::muted())
            .child(modal_btn_when(
                SharedString::from(format!("{id}-prev")),
                "Prev",
                false,
                (page == 0).then_some("First page"),
                cx.listener(move |app, _, _, cx| {
                    previous(app, page.saturating_sub(1));
                    cx.notify();
                }),
            ))
            .child(format!(
                "{}–{} / {}",
                format_thousands(rows.start + 1),
                format_thousands(rows.end),
                format_thousands(total)
            ))
            .child(modal_btn_when(
                SharedString::from(format!("{id}-next")),
                "Next",
                false,
                (rows.end >= total).then_some("Last page"),
                cx.listener(move |app, _, _, cx| {
                    change(app, page + 1);
                    cx.notify();
                }),
            ))
    });
    ReviewPage { rows, controls }
}

#[cfg(test)]
mod tests {
    use super::bounds;

    #[test]
    fn review_pages_cover_every_item_once_and_clamp_after_removals() {
        for size in [5usize, 20, 40, 60, 80, 100] {
            for n in [0, 1, size - 1, size, size + 1, size * 2, 50_001] {
                let mut next = 0;
                for page in 0..n.div_ceil(size) {
                    let (_, rows) = bounds(n, page, size);
                    assert_eq!(rows.start, next);
                    assert!(rows.len() <= size);
                    next = rows.end;
                }
                assert_eq!(next, n);
                assert_eq!(bounds(n, usize::MAX, size).1.end, n);
            }
        }
    }
}
