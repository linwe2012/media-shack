mod originals;
mod profiles;
mod recipe;
mod recipe_advanced;
mod storage;
mod system_rules;

pub(in crate::ui) use recipe_advanced::find_matching_preset;

use super::MediaShackApp;
use crate::models::{OutputMode, QueueTab};
use crate::ui::theme::Palette;
use gpui_kit::*;

pub(super) fn setup_help_btn(
    id: &'static str,
    key: &'static str,
    open: bool,
    cx: &mut Context<MediaShackApp>,
) -> Stateful<Div> {
    div()
        .id(id)
        .w(px(15.0))
        .h(px(15.0))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_xs()
        .bg(if open {
            Palette::accent_soft()
        } else {
            Palette::surface()
        })
        .border_1()
        .border_color(if open {
            Palette::accent_border()
        } else {
            Palette::border()
        })
        .text_color(if open {
            Palette::accent_text()
        } else {
            Palette::muted()
        })
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            if !this.transcode.setup_help_open.remove(key) {
                this.transcode.setup_help_open.insert(key);
            }
            cx.notify();
        }))
        .child("?")
}

impl MediaShackApp {
    pub(in crate::ui) fn render_encode_setup_panel(
        &self,
        el: Stateful<Div>,
        active_tab: Option<QueueTab>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(tab) = active_tab else {
            return el.child(
                div()
                    .text_xs()
                    .text_color(Palette::muted())
                    .child("Loading workspace configuration…"),
            );
        };

        let replacing = tab.output_config.mode == OutputMode::ReplaceOriginal;

        el
            .child(self.render_encode_setup_profile_card(&tab, cx))
            .child(self.render_encode_setup_recipe_card(&tab, cx))
            .child(self.render_encode_setup_command_card(&tab, cx))
            .child(self.render_encode_setup_storage_card(&tab, replacing, cx))
            .child(self.render_encode_setup_originals_card(&tab, replacing, cx))
            .child(self.render_encode_setup_system_rules_card(&tab, cx))
    }
}
