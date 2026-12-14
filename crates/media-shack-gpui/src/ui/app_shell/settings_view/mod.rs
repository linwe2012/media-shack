mod appearance;
mod cache;
mod intelligence;
mod updates_tools;

use crate::ui::components::motion::{Entrance, Motion};
use super::MediaShackApp;
use crate::ui::components::lucide_icon;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// Independent GPUI view entity for the Settings page so localized Settings interactions
/// (cache refresh/clear, update checks, OCR/Vision/Face engine controls, banner dismissal,
/// LLM config edits, alias management) re-render only `SettingsView` without invalidating
/// the entire `MediaShackApp` tree.
pub(in crate::ui) struct SettingsView {
    pub(super) app: WeakEntity<MediaShackApp>,
}

impl SettingsView {
    pub(in crate::ui) fn new(app: WeakEntity<MediaShackApp>) -> Self {
        Self { app }
    }

    /// Creates a click/event listener that mutates `MediaShackApp` and notifies ONLY
    /// `SettingsView`, avoiding a full `MediaShackApp` shell re-render.
    ///
    /// IMPORTANT: `app_weak.update(...)` runs *outside* any `view_weak.update(...)` borrow so
    /// synchronous `MediaShackApp` helpers that call `self.notify_settings_view(cx)` (such as
    /// `start_app_update_download`, `reload_meta_only`, or `set_faces_enabled`) never trigger
    /// a GPUI re-entrant entity-update panic on `SettingsView`.
    pub(super) fn app_listener_local<E: 'static>(
        &self,
        cx: &mut Context<Self>,
        f: impl Fn(&mut MediaShackApp, &E, &mut Window, &mut Context<MediaShackApp>) + 'static,
    ) -> impl Fn(&E, &mut Window, &mut App) + 'static {
        let app_weak = self.app.clone();
        let view_weak = cx.weak_entity();
        move |ev, window, cx| {
            let _ = app_weak.update(cx, |app, app_cx| {
                f(app, ev, window, app_cx);
            });
            let _ = view_weak.update(cx, |_, view_cx| {
                view_cx.notify();
            });
        }
    }

    /// Creates a click/event listener that mutates `MediaShackApp` and notifies both
    /// `MediaShackApp` (for shell-wide visual changes such as theme, accent, window material,
    /// status bar visibility, or closing Settings) and `SettingsView`.
    pub(super) fn app_listener_shell<E: 'static>(
        &self,
        cx: &mut Context<Self>,
        f: impl Fn(&mut MediaShackApp, &E, &mut Window, &mut Context<MediaShackApp>) + 'static,
    ) -> impl Fn(&E, &mut Window, &mut App) + 'static {
        let app_weak = self.app.clone();
        let view_weak = cx.weak_entity();
        move |ev, window, cx| {
            let _ = app_weak.update(cx, |app, app_cx| {
                f(app, ev, window, app_cx);
                app_cx.notify();
            });
            let _ = view_weak.update(cx, |_, view_cx| {
                view_cx.notify();
            });
        }
    }
}

impl Render for SettingsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(app_entity) = self.app.upgrade() else {
            return div().into_any_element();
        };
        let (settings_banner, settings_banner_is_error) = {
            let app = app_entity.read(cx);
            (
                app.settings.settings_banner.clone(),
                app.settings.settings_banner_is_error,
            )
        };

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            // Top Settings Action Bar (matches Tauri UI)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(44.0))
                    .px(px(14.0))
                    .flex_shrink_0()
                    .bg(Palette::surface())
                    .border_b_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .text_size(px(crate::ui::typography::BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child("Settings"),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(Palette::muted())
                                    .child("Appearance, backdrop, updates, local tools, and privacy"),
                            ),
                    )
                    .child(
                        div()
                            .id("btn-settings-back")
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .h(px(30.0))
                            .px(px(10.0))
                            .rounded(px(8.0))
                            .cursor_pointer()
                            .bg(Palette::surface_elevated())
                            .border_1()
                            .border_color(Palette::border())
                            .hover(|s| s.bg(Palette::hover_bg()))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(Palette::text())
                            .on_click(self.app_listener_shell(cx, |this, _, _, _cx| {
                                this.settings.settings_open = false;
                                this.settings.settings_tab_mounted = false;
                            }))
                            .child("← Back to Resource Tabs"),
                    ),
            )
            .when_some(settings_banner, |el, msg| {
                let is_err = settings_banner_is_error;
                el.child(
                    div()
                        .flex()
                        .justify_center()
                        .w_full()
                        .px(px(20.0))
                        .pt(px(8.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .w_full()
                                .max_w(px(900.0))
                                .px(px(12.0))
                                .py(px(7.0))
                                .rounded(px(9.0))
                                .bg(if is_err {
                                    Palette::danger_soft()
                                } else {
                                    Palette::accent_soft()
                                })
                                .border_1()
                                .border_color(if is_err {
                                    Palette::danger()
                                } else {
                                    Palette::accent_border()
                                })
                                .text_xs()
                                .text_color(if is_err {
                                    Palette::danger()
                                } else {
                                    Palette::accent_text()
                                })
                                .child(msg)
                                .child(
                                    div()
                                        .id("st-dismiss-banner")
                                        .cursor_pointer()
                                        .p(px(2.0))
                                        .on_click(self.app_listener_local(cx, |this, _, _, _cx| {
                                            this.settings.settings_banner = None;
                                            this.settings.settings_banner_is_error = false;
                                        }))
                                        .child(lucide_icon(
                                            IconName::X,
                                            11.5,
                                            if is_err {
                                                Palette::danger()
                                            } else {
                                                Palette::accent_text()
                                            },
                                        )),
                                ),
                        ),
                )
            })
            .child(
                div()
                    .id("settings-scroll")
                    .flex()
                    .flex_col()
                    .items_center()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .p(px(20.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .w_full()
                            .max_w(px(900.0))
                            .gap(px(14.0))
                            .pb(px(28.0))
                            .when(cfg!(debug_assertions), |page| {
                                page.child(self.render_sandbox_card(&app_entity, cx))
                            })
                            .child(self.render_appearance_card(&app_entity, cx))
                            .child(self.render_status_bar_card(&app_entity, cx))
                            .child(self.render_updates_card(&app_entity, cx))
                            .child(self.render_tools_card(&app_entity, cx))
                            .child(self.render_cache_card(&app_entity, cx))
                            .child(self.render_privacy_llm_card(&app_entity, cx))
                            .child(self.render_vision_face_card(&app_entity, cx))
                            .child(self.render_ocr_review_card(&app_entity, cx))
                            .enter("ms-settings-cards", Motion::Card),
                    )
                    .overflow_y_scrollbar(),
            )
            .into_any_element()
    }
}
