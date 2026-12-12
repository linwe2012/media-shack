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
use gpui_kit::prelude::FluentBuilder;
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

/// Compact Title → Value/Range → Description card rows for numeric or preset choices.
pub(super) fn render_choice_rows_guide(
    intro: &str,
    rows: &[(&str, &str, &str)],
    footer_note: Option<&str>,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(5.0))
        .p(px(8.0))
        .rounded(px(7.0))
        .bg(Palette::canvas())
        .border_1()
        .border_color(Palette::border())
        .child(
            div()
                .text_xs()
                .text_color(Palette::muted())
                .child(intro.to_string()),
        )
        .children(rows.iter().map(|(title, value, desc)| {
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .px(px(7.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::border())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::accent_text())
                                .child((*title).to_string()),
                        )
                        .when(!value.is_empty(), |row| {
                            row.child(
                                div()
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child((*value).to_string()),
                            )
                        }),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(Palette::muted())
                        .child((*desc).to_string()),
                )
        }))
        .when_some(footer_note, |d, note| {
            d.child(
                div()
                    .pt(px(2.0))
                    .text_size(px(10.5))
                    .text_color(Palette::muted())
                    .child(note.to_string()),
            )
        })
}

/// Visual inspection guide (Title + Value header, Paused / Playing / Best for / Watch for rows)
/// for grain and denoise decisions.
pub(super) fn render_visual_choice_guide(
    intro: &str,
    rows: &[(&str, &str, &str, &str, &str, &str)],
    footer_note: Option<&str>,
) -> Div {
    let field_row = |label: &'static str, value: &str| {
        div()
            .flex()
            .gap(px(4.0))
            .text_size(px(10.5))
            .child(
                div()
                    .w(px(58.0))
                    .flex_shrink_0()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(Palette::text())
                    .child(label),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(Palette::muted())
                    .child(value.to_string()),
            )
    };

    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .p(px(8.0))
        .rounded(px(7.0))
        .bg(Palette::canvas())
        .border_1()
        .border_color(Palette::border())
        .child(
            div()
                .text_xs()
                .text_color(Palette::muted())
                .child(intro.to_string()),
        )
        .children(
            rows.iter()
                .map(|(title, value, paused, playing, best_for, tradeoff)| {
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.5))
                        .p(px(6.0))
                        .rounded(px(6.0))
                        .bg(Palette::surface())
                        .border_1()
                        .border_color(Palette::border())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::accent_text())
                                        .child((*title).to_string()),
                                )
                                .when(!value.is_empty(), |row| {
                                    row.child(
                                        div()
                                            .text_size(px(10.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::text())
                                            .child((*value).to_string()),
                                    )
                                }),
                        )
                        .child(field_row("Paused:", paused))
                        .child(field_row("Playing:", playing))
                        .child(field_row("Best for:", best_for))
                        .child(field_row("Watch for:", tradeoff))
                }),
        )
        .when_some(footer_note, |d, note| {
            d.child(
                div()
                    .pt(px(2.0))
                    .text_size(px(10.5))
                    .text_color(Palette::muted())
                    .child(note.to_string()),
            )
        })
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
