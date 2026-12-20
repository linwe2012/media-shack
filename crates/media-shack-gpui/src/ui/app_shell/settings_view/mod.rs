mod appearance;
mod cache;
mod intelligence;
mod updates_tools;

use super::MediaShackApp;
use crate::ui::components::lucide_icon;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::{Scrollbar, ScrollbarAxis};
use gpui_kit::component::{Sizable, Size as ComponentSize};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

#[derive(Clone, Copy)]
struct SettingsSectionDef {
    id: &'static str,
    label: &'static str,
    keywords: &'static str,
    debug_only: bool,
    approx_height: f32,
}

const SECTIONS: &[SettingsSectionDef] = &[
    SettingsSectionDef {
        id: "sandbox",
        label: "Sandbox",
        keywords: "sandbox debug mock dev external files",
        debug_only: true,
        approx_height: 150.0,
    },
    SettingsSectionDef {
        id: "appearance",
        label: "Appearance",
        keywords: "theme dark light contrast accent font typography glass blur mica transparency window material",
        debug_only: false,
        approx_height: 520.0,
    },
    SettingsSectionDef {
        id: "status-bar",
        label: "Status Bar",
        keywords: "status bar footer bottom widgets clock memory cpu",
        debug_only: false,
        approx_height: 220.0,
    },
    SettingsSectionDef {
        id: "updates",
        label: "Updates",
        keywords: "update release version download check github auto",
        debug_only: false,
        approx_height: 240.0,
    },
    SettingsSectionDef {
        id: "tools",
        label: "Tools",
        keywords: "ffmpeg ffprobe binary path hardware encoder tools par2",
        debug_only: false,
        approx_height: 280.0,
    },
    SettingsSectionDef {
        id: "cache",
        label: "Cache",
        keywords: "cache disk previews thumbnails poster clear storage folder migrate",
        debug_only: false,
        approx_height: 280.0,
    },
    SettingsSectionDef {
        id: "privacy",
        label: "Privacy & AI",
        keywords: "privacy llm openai ollama api key vision face recognition local consent",
        debug_only: false,
        approx_height: 520.0,
    },
    SettingsSectionDef {
        id: "ocr",
        label: "OCR Review",
        keywords: "ocr text review alias people pending creator",
        debug_only: false,
        approx_height: 300.0,
    },
];

/// Independent GPUI view entity for the Settings page so localized Settings interactions
/// (cache refresh/clear, update checks, OCR/Vision/Face engine controls, banner dismissal,
/// LLM config edits, alias management) re-render only `SettingsView` without invalidating
/// the entire `MediaShackApp` tree.
pub(in crate::ui) struct SettingsView {
    pub(super) app: WeakEntity<MediaShackApp>,
    search_input: Entity<InputState>,
    search_query: String,
    active_section: &'static str,
    pinned_section: Option<&'static str>,
    scroll_handle: ScrollHandle,
    _search_sub: Subscription,
}

impl SettingsView {
    pub(in crate::ui) fn new(
        app: WeakEntity<MediaShackApp>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search settings…"));
        let _search_sub = cx.subscribe(&search_input, |this, inp, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                let next = inp.read(cx).value().to_string();
                if this.search_query != next {
                    this.search_query = next;
                    this.pinned_section = None;
                    cx.notify();
                }
            }
        });
        let initial_section = if cfg!(debug_assertions) {
            "sandbox"
        } else {
            "appearance"
        };
        Self {
            app,
            search_input,
            search_query: String::new(),
            active_section: initial_section,
            pinned_section: None,
            scroll_handle: ScrollHandle::new(),
            _search_sub,
        }
    }

    pub(in crate::ui) fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_input.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    pub(in crate::ui) fn clear_scroll_pin(&mut self) {
        self.pinned_section = None;
    }

    fn visible_sections(&self) -> Vec<SettingsSectionDef> {
        let q = self.search_query.trim().to_ascii_lowercase();
        SECTIONS
            .iter()
            .copied()
            .filter(|s| !s.debug_only || cfg!(debug_assertions))
            .filter(|s| {
                if q.is_empty() {
                    true
                } else {
                    s.label.to_ascii_lowercase().contains(&q)
                        || s.keywords.contains(&q)
                        || q.split_whitespace()
                            .all(|tok| s.label.to_ascii_lowercase().contains(tok) || s.keywords.contains(tok))
                }
            })
            .collect()
    }

    fn all_sections() -> Vec<SettingsSectionDef> {
        SECTIONS
            .iter()
            .copied()
            .filter(|s| !s.debug_only || cfg!(debug_assertions))
            .collect()
    }

    fn jump_to_section(&mut self, id: &'static str, cx: &mut Context<Self>) {
        let visible = self.visible_sections();
        let Some(idx) = visible.iter().position(|sec| sec.id == id) else {
            return;
        };
        self.active_section = id;
        self.pinned_section = Some(id);
        self.scroll_handle.scroll_to_item(idx);
        cx.notify();
    }

    fn sync_active_section_from_scroll(&mut self, visible: &[SettingsSectionDef]) {
        if let Some(pinned) = self.pinned_section {
            if visible.iter().any(|s| s.id == pinned) {
                self.active_section = pinned;
                return;
            }
            self.pinned_section = None;
        }
        if visible.is_empty() {
            return;
        }
        let scroll_y = (-f32::from(self.scroll_handle.offset().y)).max(0.0);
        let mut acc = 0.0f32;
        let mut chosen = visible[0].id;
        for sec in visible {
            if scroll_y + 40.0 >= acc {
                chosen = sec.id;
            }
            acc += sec.approx_height + 14.0;
        }
        self.active_section = chosen;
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
        let (settings_banner, settings_banner_is_error, update_available, pending_ocr_count) = {
            let app = app_entity.read(cx);
            (
                app.settings.settings_banner.clone(),
                app.settings.settings_banner_is_error,
                app.tasks_ui
                    .update_result
                    .as_ref()
                    .is_some_and(|u| u.update_available),
                app.settings.ocr_review.items.len(),
            )
        };

        let all_sections = Self::all_sections();
        let visible_sections = self.visible_sections();
        self.sync_active_section_from_scroll(&visible_sections);
        let query_trimmed = self.search_query.trim().to_string();
        let has_query = !query_trimmed.is_empty();
        let visible_count = visible_sections.len();
        let total_count = all_sections.len();

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            // Merged edge-to-edge sticky top bar: section jump pills (left) + search & Back (right)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .min_h(px(46.0))
                    .px(px(14.0))
                    .py(px(6.0))
                    .flex_shrink_0()
                    .bg(Palette::surface())
                    .border_b_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(4.0))
                            .min_w_0()
                            .children(all_sections.iter().map(|sec| {
                                let sid = sec.id;
                                let is_visible = visible_sections.iter().any(|v| v.id == sid);
                                let is_active = self.active_section == sid && is_visible;
                                let show_update_dot = sid == "updates" && update_available;
                                let show_ocr_badge = sid == "ocr" && pending_ocr_count > 0;
                                div()
                                    .id(SharedString::from(format!("st-jump-{sid}")))
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .h(px(26.0))
                                    .px(px(9.0))
                                    .rounded_full()
                                    .text_size(px(11.5))
                                    .font_weight(if is_active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .bg(if is_active {
                                        Palette::accent_soft()
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .border_1()
                                    .border_color(if is_active {
                                        Palette::accent_border()
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .text_color(if is_active {
                                        Palette::accent_text()
                                    } else {
                                        Palette::muted()
                                    })
                                    .when(!is_visible, |d| d.opacity(0.35))
                                    .when(is_visible, |d| {
                                        d
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(if is_active {
                                                    Palette::accent_soft()
                                                } else {
                                                    Palette::hover_bg()
                                                })
                                                .text_color(if is_active {
                                                    Palette::accent_text()
                                                } else {
                                                    Palette::text()
                                                })
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.jump_to_section(sid, cx);
                                            }))
                                    })
                                    .child(sec.label)
                                    .when(show_update_dot, |d| {
                                        d.child(
                                            div()
                                                .w(px(6.0))
                                                .h(px(6.0))
                                                .rounded_full()
                                                .bg(Palette::ok()),
                                        )
                                    })
                                    .when(show_ocr_badge, |d| {
                                        d.child(
                                            div()
                                                .px(px(5.0))
                                                .py(px(0.5))
                                                .rounded_full()
                                                .bg(Palette::warn_soft())
                                                .text_size(px(10.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::warn())
                                                .child(pending_ocr_count.to_string()),
                                        )
                                    })
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_shrink_0()
                            .gap(px(8.0))
                            // Compact Search settings… input
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .w(px(230.0))
                                    .h(px(30.0))
                                    .px(px(8.0))
                                    .rounded(px(8.0))
                                    .bg(Palette::canvas())
                                    .border_1()
                                    .border_color(if has_query {
                                        Palette::accent_border()
                                    } else {
                                        Palette::border()
                                    })
                                    .child(lucide_icon(IconName::Search, 12.0, Palette::muted()))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(
                                                Input::new(&self.search_input)
                                                    .with_size(ComponentSize::XSmall)
                                                    .appearance(false)
                                                    .w_full()
                                                    .py_0()
                                                    .bg(rgba(0x00000000))
                                                    .border_0(),
                                            ),
                                    )
                                    .when(!has_query, |d| {
                                        d.child(
                                            div()
                                                .px(px(5.0))
                                                .py(px(1.0))
                                                .rounded(px(4.0))
                                                .bg(Palette::surface_elevated())
                                                .border_1()
                                                .border_color(Palette::border())
                                                .text_size(px(10.0))
                                                .text_color(Palette::muted())
                                                .child("/"),
                                        )
                                    })
                                    .when(has_query, |d| {
                                        d.child(
                                            div()
                                                .text_size(px(10.0))
                                                .text_color(Palette::muted())
                                                .child(format!("{visible_count}/{total_count}")),
                                        )
                                        .child(
                                            div()
                                                .id("st-search-clear")
                                                .p(px(2.0))
                                                .rounded(px(4.0))
                                                .hover(|s| s.bg(Palette::hover_bg()))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.search_query.clear();
                                                    this.pinned_section = None;
                                                    this.search_input.update(cx, |s, cx| {
                                                        s.set_value("", window, cx);
                                                    });
                                                    cx.notify();
                                                }))
                                                .child(lucide_icon(
                                                    IconName::X,
                                                    11.0,
                                                    Palette::muted(),
                                                )),
                                        )
                                    }),
                            )
                            // ← Back button
                            .child(
                                div()
                                    .id("btn-settings-back")
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .h(px(30.0))
                                    .px(px(10.0))
                                    .rounded(px(8.0))
                                    .bg(Palette::surface_elevated())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .hover(|s| {
                                        s.bg(Palette::surface_elevated_hover())
                                            .border_color(Palette::border_strong())
                                    })
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(Palette::text())
                                    .on_click(self.app_listener_shell(cx, |this, _, _, _cx| {
                                        this.settings.settings_open = false;
                                        this.settings.settings_tab_mounted = false;
                                    }))
                                    .child("← Back"),
                            ),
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
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .child(
                        div()
                            .id("settings-scroll")
                            .absolute()
                            .inset_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll_handle)
                            .on_scroll(cx.listener(|this, _, _, cx| {
                                this.clear_scroll_pin();
                                cx.notify();
                            }))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, _| {
                                    this.clear_scroll_pin();
                                }),
                            )
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(14.0))
                            .px(px(20.0))
                            .pt(px(20.0))
                            .pb(px(48.0))
                            .when(visible_sections.is_empty(), |page| {
                                page.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .flex_shrink_0()
                                        .w_full()
                                        .max_w(px(900.0))
                                        .gap(px(8.0))
                                        .p(px(28.0))
                                        .rounded(px(12.0))
                                        .bg(Palette::surface_elevated())
                                        .border_1()
                                        .border_color(Palette::border())
                                        .child(lucide_icon(
                                            IconName::Search,
                                            20.0,
                                            Palette::muted(),
                                        ))
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::text())
                                                .child(format!(
                                                    "No settings match “{query_trimmed}”"
                                                )),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(Palette::muted())
                                                .child("Try searching for theme, font, ffmpeg, cache, privacy, or OCR."),
                                        )
                                        .child(
                                            div()
                                                .id("st-clear-no-match")
                                                .mt(px(4.0))
                                                .px(px(12.0))
                                                .py(px(5.0))
                                                .rounded(px(7.0))
                                                .bg(Palette::accent())
                                                .hover(|s| s.bg(Palette::accent_hover()))
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::accent_fg())
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.search_query.clear();
                                                    this.pinned_section = None;
                                                    this.search_input.update(cx, |s, cx| {
                                                        s.set_value("", window, cx);
                                                    });
                                                    cx.notify();
                                                }))
                                                .child("Clear search"),
                                        ),
                                )
                            })
                            .children(visible_sections.iter().map(|sec| {
                                let card = match sec.id {
                                    "sandbox" => {
                                        self.render_sandbox_card(&app_entity, cx).into_any_element()
                                    }
                                    "appearance" => self
                                        .render_appearance_card(&app_entity, cx)
                                        .into_any_element(),
                                    "status-bar" => self
                                        .render_status_bar_card(&app_entity, cx)
                                        .into_any_element(),
                                    "updates" => {
                                        self.render_updates_card(&app_entity, cx).into_any_element()
                                    }
                                    "tools" => {
                                        self.render_tools_card(&app_entity, cx).into_any_element()
                                    }
                                    "cache" => {
                                        self.render_cache_card(&app_entity, cx).into_any_element()
                                    }
                                    "privacy" => div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(14.0))
                                        .child(self.render_privacy_llm_card(&app_entity, cx))
                                        .child(self.render_vision_face_card(&app_entity, cx))
                                        .into_any_element(),
                                    "ocr" => self
                                        .render_ocr_review_card(&app_entity, cx)
                                        .into_any_element(),
                                    _ => div().into_any_element(),
                                };
                                div()
                                    .w_full()
                                    .max_w(px(900.0))
                                    .flex_shrink_0()
                                    .child(card)
                            })),
                    )
                    .child(Scrollbar::new(&self.scroll_handle).axis(ScrollbarAxis::Vertical)),
            )
            .into_any_element()
    }
}
