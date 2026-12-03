use crate::ui::app_shell::lucide_icon;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

pub(super) type SegmentedClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Single option inside a [`SegmentedGroup`] toggle bar.
pub(super) struct SegmentedItem {
    id: SharedString,
    active: bool,
    label: Option<SharedString>,
    icon: Option<IconName>,
    active_icon_color: Option<Rgba>,
    flex_1: bool,
    inactive_weight: FontWeight,
    on_click: Option<SegmentedClickHandler>,
}

impl SegmentedItem {
    pub(super) fn new(id: impl Into<SharedString>, active: bool) -> Self {
        Self {
            id: id.into(),
            active,
            label: None,
            icon: None,
            active_icon_color: None,
            flex_1: false,
            inactive_weight: FontWeight::MEDIUM,
            on_click: None,
        }
    }

    pub(super) fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub(super) fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    pub(super) fn active_icon_color(mut self, color: Rgba) -> Self {
        self.active_icon_color = Some(color);
        self
    }

    pub(super) fn flex_1(mut self) -> Self {
        self.flex_1 = true;
        self
    }

    pub(super) fn inactive_weight(mut self, weight: FontWeight) -> Self {
        self.inactive_weight = weight;
        self
    }

    pub(super) fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

/// Shared segmented toggle-button group used across mode switchers, sidebar tabs,
/// and list/gallery display toggles so icon and active-pill rendering stay identical.
pub(super) struct SegmentedGroup {
    compact: bool,
    track_pad: f32,
    track_gap: f32,
    item_py: f32,
    icon_size: f32,
    items: Vec<SegmentedItem>,
}

impl SegmentedGroup {
    pub(super) fn new() -> Self {
        Self {
            compact: false,
            track_pad: 3.0,
            track_gap: 3.0,
            item_py: 4.0,
            icon_size: 13.0,
            items: Vec::new(),
        }
    }

    pub(super) fn compact(mut self) -> Self {
        self.compact = true;
        self.track_pad = 2.0;
        self.track_gap = 2.0;
        self.item_py = 3.5;
        self
    }

    pub(super) fn sidebar(mut self) -> Self {
        self.track_pad = 3.0;
        self.track_gap = 4.0;
        self.item_py = 5.0;
        self
    }

    pub(super) fn item(mut self, item: SegmentedItem) -> Self {
        self.items.push(item);
        self
    }

    pub(super) fn items(mut self, items: impl IntoIterator<Item = SegmentedItem>) -> Self {
        self.items.extend(items);
        self
    }

    pub(super) fn render(self) -> impl IntoElement {
        let compact = self.compact;
        let item_py = self.item_py;
        let icon_size = self.icon_size;

        div()
            .flex()
            .items_center()
            .gap(px(self.track_gap))
            .p(px(self.track_pad))
            .rounded(px(8.0))
            .bg(Palette::seg_track())
            .border_1()
            .border_color(Palette::border())
            .children(self.items.into_iter().map(move |item| {
                let item_px = if item.label.is_none() {
                    7.0
                } else if compact {
                    8.0
                } else {
                    9.0
                };
                let item_gap = if compact { 4.0 } else { 5.0 };
                let icon_color = if item.active {
                    item.active_icon_color.unwrap_or_else(Palette::text)
                } else {
                    Palette::muted()
                };

                div()
                    .id(item.id)
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(item_gap))
                    .when(item.flex_1, |el| el.flex_1().whitespace_nowrap())
                    .px(px(item_px))
                    .py(px(item_py))
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .text_xs()
                    .font_weight(if item.active {
                        FontWeight::SEMIBOLD
                    } else {
                        item.inactive_weight
                    })
                    .bg(if item.active {
                        Palette::seg_active()
                    } else {
                        rgba(0x00000000)
                    })
                    .text_color(if item.active {
                        Palette::text()
                    } else {
                        Palette::muted()
                    })
                    .when(!item.active, |el| {
                        el.hover(|s| s.bg(Palette::hover_bg()).text_color(Palette::text()))
                    })
                    .when_some(item.on_click, |el, handler| {
                        el.on_click(move |ev, window, cx| handler(ev, window, cx))
                    })
                    .when_some(item.icon, |el, icon| {
                        el.child(lucide_icon(icon, icon_size, icon_color))
                    })
                    .when_some(item.label, |el, label| el.child(label))
            }))
    }
}
