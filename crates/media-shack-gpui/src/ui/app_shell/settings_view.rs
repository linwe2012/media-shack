use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::Sizable;
use super::helpers::*;
use super::MediaShackApp;
use crate::backend::AppUiSettings;
use crate::mpv_player::MpvPlayer;
use crate::ui::components::*;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::Size as ComponentSize;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

impl MediaShackApp {
    pub(in crate::ui) fn render_settings_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tools_ok = self
            .meta
            .as_ref()
            .map(|s| s.tools.discovered)
            .unwrap_or(false);
        let ffmpeg_ver = self
            .meta
            .as_ref()
            .and_then(|s| {
                s.tools
                    .capabilities
                    .as_ref()
                    .map(|c| c.ffmpeg_version.clone())
            })
            .unwrap_or_else(|| "Not detected".to_string());
        let cached_tabs = self.tab_rows_cache.len();
        let cached_rows: usize = self.tab_rows_cache.values().map(|v| v.len()).sum();
        let est_ram_mb = (cached_rows as f64 * 160.0) / (1024.0 * 1024.0);
        let s = &self.settings.ui_settings;

        let themes = [
            ("auto", "Auto"),
            ("dark", "Dark"),
            ("light", "Light"),
            ("high-contrast", "High Contrast"),
        ];
        let accents = [
            ("neutral", "Neutral", rgb(0x71717A), "#71717A"),
            ("amber", "Amber", rgb(0xF59E0B), "#F59E0B"),
            ("sage", "Sage", rgb(0x5FA78E), "#5FA78E"),
        ];
        let swatches = [
            ("#3B82F6", rgb(0x3B82F6)),
            ("#8B5CF6", rgb(0x8B5CF6)),
            ("#EC4899", rgb(0xEC4899)),
            ("#14B8A6", rgb(0x14B8A6)),
        ];
        let active_hex = accents
            .iter()
            .find(|(k, _, _, _)| *k == s.accent.as_str())
            .map(|(_, _, _, h)| *h)
            .or_else(|| {
                swatches
                    .iter()
                    .find(|(h, _)| *h == s.accent.as_str())
                    .map(|(h, _)| *h)
            })
            .unwrap_or("#5FA78E");
        #[cfg(target_os = "windows")]
        let materials = [("opaque", "Opaque"), ("blur", "Acrylic"), ("mica", "Mica")];
        #[cfg(not(target_os = "windows"))]
        let materials = [
            ("opaque", "Opaque"),
            ("blur", "Classic Blur"),
            ("liquid_glass", "Liquid Glass (26+)"),
        ];
        let glass_styles = [("regular", "Regular"), ("clear", "Clear")];
        let llm_providers = [
            ("ollama", "Ollama", "http://localhost:11434"),
            ("lm_studio", "LM Studio", "http://localhost:1234/v1"),
            (
                "openai_compat",
                "OpenAI-Compat",
                "https://api.openai.com/v1",
            ),
        ];
        let aliases = s.ocr_aliases.clone();
        let alias_count = aliases.len();
        let exiftool_sub = self
            .settings.optional_tools
            .exiftool_path
            .clone()
            .unwrap_or_else(|| "Extended camera EXIF & container metadata inspection".to_string());
        let exiftool_ok = self.settings.optional_tools.exiftool_path.is_some();
        let par2_sub =
            self.settings.optional_tools.par2_path.clone().unwrap_or_else(|| {
                "Parity recovery volumes for archival media integrity".to_string()
            });
        let par2_ok = self.settings.optional_tools.par2_path.is_some();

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
                                    .text_size(px(13.5))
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
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings.settings_open = false;
                                this.settings.settings_tab_mounted = false;
                                cx.notify();
                            }))
                            .child("← Back to Resource Tabs"),
                    ),
            )
            .when_some(self.settings.settings_banner.clone(), |el, msg| {
                let is_err = self.settings.settings_banner_is_error;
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
                                .bg(if is_err { Palette::danger_soft() } else { Palette::accent_soft() })
                                .border_1()
                                .border_color(if is_err { Palette::danger() } else { Palette::accent_border() })
                                .text_xs()
                                .text_color(if is_err { Palette::danger() } else { Palette::accent_text() })
                                .child(msg)
                                .child(
                                    div()
                                        .id("st-dismiss-banner")
                                        .cursor_pointer()
                                        .p(px(2.0))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.settings.settings_banner = None;
                                            this.settings.settings_banner_is_error = false;
                                            cx.notify();
                                        }))
                                        .child(lucide_icon(
                                            IconName::X,
                                            11.5,
                                            if is_err { Palette::danger() } else { Palette::accent_text() },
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
                    // 0. Developer Sandbox Mode Card (Dev builds only — hidden in production)
                    .when(cfg!(debug_assertions), |page| {
                        let sandbox_on = !s.allow_external_files;
                        page.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(8.0))
                                .p(px(16.0))
                                .rounded(px(12.0))
                                .bg(Palette::surface())
                                .border_1()
                                .border_color(if sandbox_on {
                                    Palette::accent_border()
                                } else {
                                    Palette::warn()
                                })
                                .child(
                                    div()
                                        .id("st-sandbox-mode")
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(12.0))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.settings.ui_settings.allow_external_files =
                                                !this.settings.ui_settings.allow_external_files;
                                            this.persist_settings();
                                            this.settings.settings_banner = Some(if this.settings.ui_settings.allow_external_files {
                                                "Sandbox Mode disabled — use + Files or Folder in any tab to read real local media (isolated dev DB; originals untouched)."
                                                    .to_string()
                                            } else {
                                                "Sandbox Mode enabled — restricted to isolated synthetic Mock DB."
                                                    .to_string()
                                            });
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(2.0))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(6.0))
                                                        .child(
                                                            div()
                                                                .text_sm()
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(Palette::text())
                                                                .child("Sandbox Mode"),
                                                        )
                                                        .child(
                                                            div()
                                                                .px(px(6.0))
                                                                .py(px(1.0))
                                                                .rounded_full()
                                                                .bg(if sandbox_on {
                                                                    Palette::accent_soft()
                                                                } else {
                                                                    Palette::warn_soft()
                                                                })
                                                                .text_xs()
                                                                .text_color(if sandbox_on {
                                                                    Palette::accent_text()
                                                                } else {
                                                                    Palette::warn()
                                                                })
                                                                .child("Dev Only"),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(Palette::muted())
                                                        .child("When enabled, restricts this dev build to the isolated mock catalog. Turn off to read external local files & folders into the dev DB."),
                                                ),
                                        )
                                        .child(render_toggle_pill(sandbox_on)),
                                ),
                        )
                    })
                    // 1. Appearance & Theme Card
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(12.0))
                            .p(px(16.0))
                            .rounded(px(12.0))
                            .bg(Palette::surface())
                            .border_1()
                            .border_color(Palette::border())
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::text())
                                            .child("Appearance & Theme"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child("Changes apply immediately and are saved automatically."),
                                    ),
                            )
                            // Theme Mode + Accent Color row
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(16.0))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(5.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child("Theme Mode"),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .gap(px(2.0))
                                                    .p(px(2.0))
                                                    .rounded(px(8.0))
                                                    .bg(Palette::seg_track())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .children(themes.into_iter().map(|(key, lbl)| {
                                                        let on = s.theme == key;
                                                        div()
                                                            .id(SharedString::from(format!("st-th-{key}")))
                                                            .px(px(9.0))
                                                            .py(px(4.0))
                                                            .rounded(px(6.0))
                                                            .cursor_pointer()
                                                            .text_xs()
                                                            .bg(if on {
                                                                Palette::seg_active()
                                                            } else {
                                                                rgba(0x00000000)
                                                            })
                                                            .text_color(if on {
                                                                Palette::text()
                                                            } else {
                                                                Palette::muted()
                                                            })
                                                            .when(!on, |el| {
                                                                el.hover(|s| s.bg(Palette::hover_bg()).text_color(Palette::text()))
                                                            })
                                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                                this.settings.ui_settings.theme = key.to_string();
                                                                Palette::set_theme_mode(key, Some(cx));
                                                                Palette::apply_window_appearance(window, cx);
                                                                this.persist_settings();
                                                                cx.notify();
                                                            }))
                                                            .child(lbl)
                                                    })),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(5.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child("Accent Color"),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .flex_wrap()
                                                    .gap(px(8.0))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .gap(px(2.0))
                                                            .p(px(2.0))
                                                            .rounded(px(8.0))
                                                            .bg(Palette::seg_track())
                                                            .border_1()
                                                            .border_color(Palette::border())
                                                            .children(accents.into_iter().map(|(key, lbl, dot, _)| {
                                                                let on = s.accent == key;
                                                                div()
                                                                    .id(SharedString::from(format!("st-ac-{key}")))
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(5.0))
                                                                    .px(px(9.0))
                                                                    .py(px(4.0))
                                                                    .rounded(px(6.0))
                                                                    .cursor_pointer()
                                                                    .text_xs()
                                                                    .bg(if on {
                                                                        Palette::seg_active()
                                                                    } else {
                                                                        rgba(0x00000000)
                                                                    })
                                                                    .text_color(if on {
                                                                        Palette::text()
                                                                    } else {
                                                                        Palette::muted()
                                                                    })
                                                                    .when(!on, |el| {
                                                                        el.hover(|s| s.bg(Palette::hover_bg()).text_color(Palette::text()))
                                                                    })
                                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                                        this.settings.ui_settings.accent = key.to_string();
                                                                        Palette::set_accent_key(key, Some(cx));
                                                                        this.persist_settings();
                                                                        cx.notify();
                                                                    }))
                                                                    .child(div().w(px(8.0)).h(px(8.0)).rounded_full().bg(dot))
                                                                    .child(lbl)
                                                            })),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(4.0))
                                                            .p(px(3.0))
                                                            .rounded(px(8.0))
                                                            .bg(Palette::seg_track())
                                                            .border_1()
                                                            .border_color(Palette::border())
                                                            .children(swatches.into_iter().map(|(hex, col)| {
                                                                let on = s.accent == hex;
                                                                div()
                                                                    .id(SharedString::from(format!("st-sw-{hex}")))
                                                                    .w(px(20.0))
                                                                    .h(px(20.0))
                                                                    .rounded(px(5.0))
                                                                    .cursor_pointer()
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_center()
                                                                    .bg(if on {
                                                                        Palette::seg_active()
                                                                    } else {
                                                                        rgba(0x00000000)
                                                                    })
                                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                                        this.settings.ui_settings.accent = hex.to_string();
                                                                        Palette::set_accent_key(hex, Some(cx));
                                                                        this.persist_settings();
                                                                        cx.notify();
                                                                    }))
                                                                    .child(div().w(px(12.0)).h(px(12.0)).rounded_full().bg(col))
                                                            }))
                                                            .child(
                                                                div()
                                                                    .px(px(7.0))
                                                                    .py(px(2.0))
                                                                    .rounded(px(5.0))
                                                                    .bg(Palette::surface())
                                                                    .text_xs()
                                                                    .text_color(Palette::muted())
                                                                    .child(active_hex),
                                                            ),
                                                    ),
                                            ),
                                    ),
                            )
                            // Window Material (macOS)
                            .child(div().h(px(1.0)).w_full().bg(Palette::border()))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(16.0))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(5.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child(if cfg!(target_os = "windows") {
                                                        "Window Material (Windows)"
                                                    } else if cfg!(target_os = "macos") {
                                                        "Window Material (macOS)"
                                                    } else {
                                                        "Window Material"
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .gap(px(2.0))
                                                    .p(px(2.0))
                                                    .rounded(px(8.0))
                                                    .bg(Palette::seg_track())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .children(materials.into_iter().map(|(key, lbl)| {
                                                        let on = s.window_material == key;
                                                        div()
                                                            .id(SharedString::from(format!("st-mat-{key}")))
                                                            .px(px(9.0))
                                                            .py(px(4.0))
                                                            .rounded(px(6.0))
                                                            .cursor_pointer()
                                                            .text_xs()
                                                            .bg(if on {
                                                                Palette::seg_active()
                                                            } else {
                                                                rgba(0x00000000)
                                                            })
                                                            .text_color(if on {
                                                                Palette::text()
                                                            } else {
                                                                Palette::muted()
                                                            })
                                                            .when(!on, |el| {
                                                                el.hover(|s| s.bg(Palette::hover_bg()).text_color(Palette::text()))
                                                            })
                                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                                this.settings.ui_settings.window_material = key.to_string();
                                                                Palette::set_window_material(
                                                                    &this.settings.ui_settings.window_material,
                                                                    this.settings.ui_settings.titlebar_alpha,
                                                                    this.settings.ui_settings.bg_alpha,
                                                                );
                                                                Palette::apply_window_appearance(window, cx);
                                                                this.persist_settings();
                                                                cx.notify();
                                                            }))
                                                            .child(lbl)
                                                    })),
                                            ),
                                    )
                                    .when(s.window_material == "liquid_glass", |el| {
                                        el.child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(5.0))
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(Palette::muted())
                                                        .child("Glass Style"),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .gap(px(2.0))
                                                        .p(px(2.0))
                                                        .rounded(px(8.0))
                                                        .bg(Palette::seg_track())
                                                        .border_1()
                                                        .border_color(Palette::border())
                                                        .children(glass_styles.into_iter().map(|(key, lbl)| {
                                                            let on = s.glass_style == key;
                                                            div()
                                                                .id(SharedString::from(format!("st-gl-{key}")))
                                                                .px(px(9.0))
                                                                .py(px(4.0))
                                                                .rounded(px(6.0))
                                                                .cursor_pointer()
                                                                .text_xs()
                                                                .bg(if on {
                                                                    Palette::seg_active()
                                                                } else {
                                                                    rgba(0x00000000)
                                                                })
                                                                .text_color(if on {
                                                                    Palette::text()
                                                                } else {
                                                                    Palette::muted()
                                                                })
                                                                .when(!on, |el| {
                                                                    el.hover(|s| s.bg(Palette::hover_bg()).text_color(Palette::text()))
                                                                })
                                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                                    this.settings.ui_settings.glass_style = key.to_string();
                                                                    Palette::set_glass_style(&this.settings.ui_settings.glass_style);
                                                                    Palette::apply_window_appearance(window, cx);
                                                                    this.persist_settings();
                                                                    cx.notify();
                                                                }))
                                                                .child(lbl)
                                                        })),
                                                ),
                                        )
                                    }),
                            )
                            .when(s.window_material != "opaque", |el| {
                                el.child(
                                    div()
                                        .flex()
                                        .items_end()
                                        .gap(px(14.0))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .flex_1()
                                                .gap(px(5.0))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .text_xs()
                                                        .child(div().text_color(Palette::muted()).child("Title Bar Transparency"))
                                                        .child(div().text_color(Palette::text()).child(format!("{}%", s.titlebar_alpha))),
                                                )
                                                .child(div().w_full().py(px(2.0)).child(self.settings.titlebar_alpha_slider.clone())),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .flex_1()
                                                .gap(px(5.0))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .text_xs()
                                                        .child(div().text_color(Palette::muted()).child("Background Transparency"))
                                                        .child(div().text_color(Palette::text()).child(format!("{}%", s.bg_alpha))),
                                                )
                                                .child(div().w_full().py(px(2.0)).child(self.settings.bg_alpha_slider.clone())),
                                        )
                                        .child(
                                            div()
                                                .id("st-alpha-reset")
                                                .px(px(8.0))
                                                .py(px(4.0))
                                                .rounded(px(6.0))
                                                .cursor_pointer()
                                                .bg(Palette::surface_elevated())
                                                .text_xs()
                                                .text_color(Palette::muted())
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    let defaults = AppUiSettings::default();
                                                    this.settings.ui_settings.titlebar_alpha = defaults.titlebar_alpha;
                                                    this.settings.ui_settings.bg_alpha = defaults.bg_alpha;
                                                    this.settings.titlebar_alpha_slider.update(cx, |st, cx| {
                                                        st.set_value(defaults.titlebar_alpha as f32, cx);
                                                    });
                                                    this.settings.bg_alpha_slider.update(cx, |st, cx| {
                                                        st.set_value(defaults.bg_alpha as f32, cx);
                                                    });
                                                    Palette::set_window_material(
                                                        &this.settings.ui_settings.window_material,
                                                        defaults.titlebar_alpha,
                                                        defaults.bg_alpha,
                                                    );
                                                    Palette::apply_window_appearance(window, cx);
                                                    this.persist_settings();
                                                    cx.notify();
                                                }))
                                                .child("Reset"),
                                        ),
                                )
                            })
                            .child(div().h(px(1.0)).w_full().bg(Palette::border()))
                            .child(
                                div()
                                    .id("st-show-status-bar")
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(12.0))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings.ui_settings.show_status_bar =
                                            !this.settings.ui_settings.show_status_bar;
                                        this.persist_settings();
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(1.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Palette::text())
                                                    .child("Show bottom status bar"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child("Display power status, background progress, FFmpeg status, and Settings icon at the bottom"),
                                            ),
                                    )
                                    .child(render_toggle_pill(s.show_status_bar)),
                            )
                            .child(
                                div()
                                    .id("st-show-inline-preview")
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(12.0))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings.ui_settings.show_inline_preview =
                                            !this.settings.ui_settings.show_inline_preview;
                                        this.persist_settings();
                                        this.sync_inline_preview_for_selected(cx);
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(1.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Palette::text())
                                                    .child("Show inline preview"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child("Display the embedded video preview in the side panel"),
                                            ),
                                    )
                                    .child(render_toggle_pill(s.show_inline_preview)),
                            )
                            .child(
                                div()
                                    .id("st-confirm-replace-larger")
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(12.0))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let currently_on = this.settings.ui_settings.confirm_replace_larger
                                            && !this.transcode.skip_confirm_replace_larger_session;
                                        this.settings.ui_settings.confirm_replace_larger = !currently_on;
                                        this.transcode.skip_confirm_replace_larger_session = false;
                                        this.persist_settings();
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(1.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Palette::text())
                                                    .child("Confirm replace when output is larger"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child(
                                                        if s.confirm_replace_larger
                                                            && self.transcode.skip_confirm_replace_larger_session
                                                        {
                                                            "Muted for this session — toggle on to re-enable immediately"
                                                        } else {
                                                            "Ask before replacing an original video with a larger encoded output"
                                                        },
                                                    ),
                                            ),
                                    )
                                    .child(render_toggle_pill(
                                        s.confirm_replace_larger
                                            && !self.transcode.skip_confirm_replace_larger_session,
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(12.0))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(6.0))
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(Palette::text())
                                                            .child("Preview Player (GPUI)"),
                                                    )
                                                    .child(
                                                        div()
                                                            .px(px(6.0))
                                                            .py(px(1.0))
                                                            .rounded_full()
                                                            .bg(if self.preview.mpv_status.available {
                                                                Palette::ok_soft()
                                                            } else if self.preview.mpv_initializing {
                                                                Palette::accent_soft()
                                                            } else {
                                                                Palette::warn_soft()
                                                            })
                                                            .text_xs()
                                                            .text_color(if self.preview.mpv_status.available {
                                                                Palette::ok()
                                                            } else if self.preview.mpv_initializing {
                                                                Palette::accent_text()
                                                            } else {
                                                                Palette::warn()
                                                            })
                                                            .child(if self.preview.mpv_status.available {
                                                                "libmpv ready"
                                                            } else if self.preview.mpv_initializing {
                                                                "Initializing libmpv…"
                                                            } else {
                                                                "libmpv not found"
                                                            }),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child(if self.preview.mpv_status.available {
                                                        format!(
                                                            "Native GPU playback via libmpv ({}) or launch your OS external player.",
                                                            self.preview.mpv_status.library_path.as_deref().unwrap_or("libmpv")
                                                        )
                                                    } else {
                                                        format!(
                                                            "{} — or switch to External Player.",
                                                            self.preview.mpv_status.install_hint
                                                        )
                                                    }),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .flex()
                                                    .gap(px(2.0))
                                                    .p(px(2.0))
                                                    .rounded(px(8.0))
                                                    .bg(Palette::seg_track())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .children(
                                                        [
                                                            ("internal_mpv", "Internal (MPV)"),
                                                            ("external", "External Player"),
                                                        ]
                                                        .into_iter()
                                                        .map(|(key, lbl)| {
                                                            let on = s.preview_player == key;
                                                            div()
                                                                .id(SharedString::from(format!("st-prev-player-{key}")))
                                                                .px(px(9.0))
                                                                .py(px(4.0))
                                                                .rounded(px(6.0))
                                                                .cursor_pointer()
                                                                .text_xs()
                                                                .bg(if on {
                                                                    Palette::seg_active()
                                                                } else {
                                                                    rgba(0x00000000)
                                                                })
                                                                .text_color(if on {
                                                                    Palette::text()
                                                                } else {
                                                                    Palette::muted()
                                                                })
                                                                .when(!on, |el| {
                                                                    el.hover(|st| {
                                                                        st.bg(Palette::hover_bg())
                                                                            .text_color(Palette::text())
                                                                    })
                                                                })
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    this.settings.ui_settings.preview_player = key.to_string();
                                                                    if key == "external" {
                                                                        this.stop_inline_preview();
                                                                    }
                                                                    this.persist_settings();
                                                                    this.sync_inline_preview_for_selected(cx);
                                                                    cx.notify();
                                                                }))
                                                                .child(lbl)
                                                        }),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .id("btn-recheck-libmpv")
                                                    .px(px(8.0))
                                                    .py(px(4.0))
                                                    .rounded(px(6.0))
                                                    .cursor_pointer()
                                                    .bg(Palette::surface_elevated())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .hover(|st| st.bg(Palette::hover_bg()))
                                                    .text_xs()
                                                    .text_color(Palette::text())
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if this.preview.mpv_player.is_some() || this.preview.mpv_initializing {
                                                            cx.notify();
                                                            return;
                                                        }
                                                        this.preview.mpv_initializing = true;
                                                        cx.notify();
                                                        cx.spawn(async move |this, cx| {
                                                            let (status, player) = cx
                                                                .background_executor()
                                                                .spawn(async move { MpvPlayer::init_with_status() })
                                                                .await;
                                                            let _ = this.update(cx, |app, cx| {
                                                                if app.settings.ui_settings.preview_muted {
                                                                    if let Some(ref mpv) = player {
                                                                        mpv.set_muted(true);
                                                                    }
                                                                }
                                                                app.preview.mpv_initializing = false;
                                                                app.preview.mpv_status = status;
                                                                app.preview.mpv_player = player;
                                                                cx.notify();
                                                            });
                                                        })
                                                        .detach();
                                                    }))
                                                    .child("Recheck"),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(12.0))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(1.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Palette::text())
                                                    .child("Table Font Size"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child("Adjust text size for queue, explore, and organize tables (default 11px)"),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(2.0))
                                            .p(px(2.0))
                                            .rounded(px(8.0))
                                            .bg(Palette::seg_track())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .children([10u8, 11, 12, 13, 14].into_iter().map(|sz| {
                                                let on = s.table_font_size == sz;
                                                div()
                                                    .id(SharedString::from(format!("st-tbl-fs-{sz}")))
                                                    .px(px(8.0))
                                                    .py(px(4.0))
                                                    .rounded(px(6.0))
                                                    .cursor_pointer()
                                                    .text_xs()
                                                    .bg(if on {
                                                        Palette::seg_active()
                                                    } else {
                                                        rgba(0x00000000)
                                                    })
                                                    .text_color(if on {
                                                        Palette::text()
                                                    } else {
                                                        Palette::muted()
                                                    })
                                                    .when(!on, |el| {
                                                        el.hover(|st| {
                                                            st.bg(Palette::hover_bg())
                                                                .text_color(Palette::text())
                                                        })
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.settings.ui_settings.table_font_size = sz;
                                                        this.persist_settings();
                                                        cx.notify();
                                                    }))
                                                    .child(format!("{sz}px"))
                                            })),
                                    ),
                            ),
                    )
                    // 2. Software Updates Card
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(10.0))
                            .p(px(16.0))
                            .rounded(px(12.0))
                            .bg(Palette::surface())
                            .border_1()
                            .border_color(Palette::border())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(12.0))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(3.0))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(8.0))
                                                    .child(
                                                        div()
                                                            .text_sm()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(Palette::text())
                                                            .child("Software Updates"),
                                                    )
                                                    .child(
                                                        div()
                                                            .px(px(7.0))
                                                            .py(px(1.0))
                                                            .rounded_full()
                                                            .bg(Palette::ok_soft())
                                                            .text_xs()
                                                            .text_color(Palette::ok())
                                                            .child(if self.settings.update_checking {
                                                                "Checking…".to_string()
                                                            } else {
                                                                self.settings.update_badge_text.clone()
                                                            }),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child(format!(
                                                        "Installed v{} · {} (GPUI Native)",
                                                        env!("CARGO_PKG_VERSION"),
                                                        crate::updater::current_platform_label()
                                                    )),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("st-check-updates")
                                            .flex()
                                            .items_center()
                                            .gap(px(5.0))
                                            .px(px(10.0))
                                            .py(px(5.0))
                                            .rounded(px(7.0))
                                            .cursor_pointer()
                                            .bg(Palette::surface_elevated())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .text_xs()
                                            .text_color(Palette::text())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if this.settings.update_checking {
                                                    return;
                                                }
                                                this.settings.update_checking = true;
                                                this.settings.settings_banner =
                                                    Some("Checking GitHub releases for updates…".to_string());
                                                cx.notify();
                                                cx.spawn(async move |this, cx| {
                                                    let res = cx
                                                        .background_executor()
                                                        .spawn(async move {
                                                            crate::updater::check_latest_release_for_product(
                                                                env!("CARGO_PKG_VERSION"),
                                                                crate::updater::UpdateTargetProduct::Gpui,
                                                            )
                                                        })
                                                        .await;
                                                    let _ = this.update(cx, |app, cx| {
                                                        app.settings.update_checking = false;
                                                        match res {
                                                            Ok(info) => {
                                                                if info.update_available {
                                                                    app.settings.update_badge_text =
                                                                        format!("{} available", info.tag_name);
                                                                    app.settings.settings_banner = Some(format!(
                                                                        "Update {} is available (installed v{}).",
                                                                        info.tag_name, info.current_version
                                                                    ));
                                                                } else {
                                                                    app.settings.update_badge_text = "Up to date".to_string();
                                                                    app.settings.settings_banner = Some(format!(
                                                                        "You are on the latest release (v{}).",
                                                                        info.current_version
                                                                    ));
                                                                }
                                                                app.tasks_ui.update_result = Some(info);
                                                            }
                                                            Err(err) => {
                                                                app.settings.update_badge_text = "Check failed".to_string();
                                                                app.settings.settings_banner = Some(format!("Update check: {err}"));
                                                            }
                                                        }
                                                        cx.notify();
                                                    });
                                                })
                                                .detach();
                                            }))
                                            .child(lucide_icon(
                                                IconName::RotateCcw,
                                                12.0,
                                                Palette::muted(),
                                            ))
                                            .child(if self.settings.update_checking {
                                                "Checking…"
                                            } else {
                                                "Check Now"
                                            }),
                                    ),
                            )
                            .when_some(
                                self.tasks_ui
                                    .update_result
                                    .as_ref()
                                    .filter(|u| u.update_available)
                                    .cloned(),
                                |d, upd| {
                                    let dl_url = upd.asset_url.clone().unwrap_or(upd.html_url.clone());
                                    let asset_name = upd
                                        .asset_name
                                        .clone()
                                        .unwrap_or_else(|| format!("media-shack-{}.installer", upd.tag_name));
                                    let expected_size = upd.asset_size;
                                    let has_asset = upd.asset_url.is_some();
                                    let prog = self.tasks_ui.update_progress.clone();
                                    let btn_label = if self.tasks_ui.updating {
                                        match prog.as_ref().map(|p| p.status.as_str()) {
                                            Some("installing") => "Restarting…".to_string(),
                                            Some("preparing") => "Preparing…".to_string(),
                                            _ => prog
                                                .as_ref()
                                                .and_then(|p| p.percent)
                                                .map(|pct| format!("Downloading {}%", pct.round() as u32))
                                                .unwrap_or_else(|| "Downloading…".to_string()),
                                        }
                                    } else if has_asset {
                                        "Download & Install".to_string()
                                    } else {
                                        "Open Release".to_string()
                                    };
                                    let dl_url_force = dl_url.clone();
                                    let asset_name_force = asset_name.clone();
                                    let dl_url_btn = dl_url.clone();
                                    let asset_name_btn = asset_name.clone();
                                    d.child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(8.0))
                                                    .p(px(10.0))
                                                    .rounded(px(8.0))
                                                    .bg(Palette::accent_soft())
                                                    .text_xs()
                                                    .child(div().text_color(Palette::accent_text()).child(format!(
                                                        "{} ready ({})",
                                                        upd.release_name, asset_name
                                                    )))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(6.0))
                                                            .when(
                                                                self.tasks_ui.update_confirm_force
                                                                    && has_asset
                                                                    && !self.tasks_ui.updating,
                                                                |row| {
                                                                    let u = dl_url_force.clone();
                                                                    let a = asset_name_force.clone();
                                                                    row.child(modal_btn(
                                                                        "st-force-install-update",
                                                                        "Pause Encodes & Update",
                                                                        false,
                                                                        cx.listener(move |this, _, _, cx| {
                                                                            this.start_app_update_download(
                                                                                u.clone(),
                                                                                a.clone(),
                                                                                expected_size,
                                                                                true,
                                                                                cx,
                                                                            );
                                                                        }),
                                                                    ))
                                                                },
                                                            )
                                                            .child(modal_btn(
                                                                "st-install-update",
                                                                btn_label,
                                                                true,
                                                                cx.listener(move |this, _, _, cx| {
                                                                    if !has_asset {
                                                                        let _ = this.backend.open_external_url(&dl_url_btn);
                                                                        return;
                                                                    }
                                                                    this.start_app_update_download(
                                                                        dl_url_btn.clone(),
                                                                        asset_name_btn.clone(),
                                                                        expected_size,
                                                                        false,
                                                                        cx,
                                                                    );
                                                                }),
                                                            )),
                                                    ),
                                            )
                                            .when_some(
                                                self.tasks_ui
                                                    .update_progress
                                                    .as_ref()
                                                    .filter(|_| self.tasks_ui.updating)
                                                    .cloned(),
                                                |col, p| {
                                                    let status_text = match p.status.as_str() {
                                                        "preparing" => {
                                                            format!("Extracting & preparing {asset_name}…")
                                                        }
                                                        "installing" => {
                                                            "Applying update and restarting Media Shack…"
                                                                .to_string()
                                                        }
                                                        _ => {
                                                            let dl_str = format_bytes(p.downloaded_bytes);
                                                            match (p.total_bytes, p.percent) {
                                                                (Some(tot), Some(pct)) => format!(
                                                                    "Downloading {asset_name}: {dl_str} / {} ({:.0}%)",
                                                                    format_bytes(tot),
                                                                    pct
                                                                ),
                                                                (Some(tot), None) => format!(
                                                                    "Downloading {asset_name}: {dl_str} / {}",
                                                                    format_bytes(tot)
                                                                ),
                                                                _ => format!("Downloading {asset_name}: {dl_str}"),
                                                            }
                                                        }
                                                    };
                                                    let frac = match p.status.as_str() {
                                                        "preparing" | "installing" => 1.0_f32,
                                                        _ => p
                                                            .percent
                                                            .map(|pct| (pct as f32 / 100.0).clamp(0.02, 1.0))
                                                            .unwrap_or(0.35),
                                                    };
                                                    col.child(
                                                        div()
                                                            .flex()
                                                            .flex_col()
                                                            .gap(px(5.0))
                                                            .px(px(2.0))
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .text_color(Palette::muted())
                                                                    .child(status_text),
                                                            )
                                                            .child(
                                                                div()
                                                                    .h(px(6.0))
                                                                    .w_full()
                                                                    .rounded_full()
                                                                    .bg(Palette::canvas())
                                                                    .overflow_hidden()
                                                                    .child(
                                                                        div()
                                                                            .h_full()
                                                                            .w(relative(frac))
                                                                            .rounded_full()
                                                                            .bg(Palette::accent()),
                                                                    ),
                                                            ),
                                                    )
                                                },
                                            )
                                            .when_some(
                                                self.tasks_ui
                                                    .update_error
                                                    .as_ref()
                                                    .filter(|_| !self.tasks_ui.updating)
                                                    .cloned(),
                                                |col, err| {
                                                    col.child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(Palette::danger())
                                                            .child(err),
                                                    )
                                                },
                                            )
                                            .when_some(
                                                self.tasks_ui
                                                    .update_downloaded_path
                                                    .as_ref()
                                                    .filter(|_| !self.tasks_ui.updating)
                                                    .cloned(),
                                                |col, path| {
                                                    col.child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(Palette::muted())
                                                            .child(format!("Saved update package: {path}")),
                                                    )
                                                },
                                            ),
                                    )
                                },
                            )
                            .child(div().h(px(1.0)).w_full().bg(Palette::border()))
                            .child(
                                div()
                                    .id("st-auto-update")
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings.ui_settings.auto_update_check = !this.settings.ui_settings.auto_update_check;
                                        this.persist_settings();
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(1.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Palette::text())
                                                    .child("Check for updates on launch"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child("Automatically check for new releases when Media Shack starts"),
                                            ),
                                    )
                                     .child(render_toggle_pill(s.auto_update_check)),
                            )
                            .child(div().h(px(1.0)).w_full().bg(Palette::border()))
                            .child({
                                let auto_retry = self
                                    .meta
                                    .as_ref()
                                    .map(|m| m.auto_retry_interrupted_jobs)
                                    .unwrap_or(false);
                                let auto_resume = self
                                    .meta
                                    .as_ref()
                                    .map(|m| m.auto_resume_queue_on_launch)
                                    .unwrap_or(false);
                                div()
                                    .id("st-auto-retry-interrupted")
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this
                                            .backend
                                            .set_queue_recovery_settings(!auto_retry, auto_resume)
                                            .is_ok()
                                        {
                                            this.reload_meta_only(cx);
                                        }
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(1.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Palette::text())
                                                    .child("Auto-retry interrupted queue tasks"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child("Move interrupted encoding tasks back to Ready on app restart"),
                                            ),
                                    )
                                    .child(render_toggle_pill(auto_retry))
                            })
                            .child(div().h(px(1.0)).w_full().bg(Palette::border()))
                            .child({
                                let auto_retry = self
                                    .meta
                                    .as_ref()
                                    .map(|m| m.auto_retry_interrupted_jobs)
                                    .unwrap_or(false);
                                let auto_resume = self
                                    .meta
                                    .as_ref()
                                    .map(|m| m.auto_resume_queue_on_launch)
                                    .unwrap_or(false);
                                div()
                                    .id("st-auto-resume-queue")
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this
                                            .backend
                                            .set_queue_recovery_settings(auto_retry, !auto_resume)
                                            .is_ok()
                                        {
                                            this.reload_meta_only(cx);
                                        }
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(1.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Palette::text())
                                                    .child("Auto-resume queue on launch"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child("Continue active or waiting encode queues automatically when Media Shack starts"),
                                            ),
                                    )
                                    .child(render_toggle_pill(auto_resume))
                            }),
                    )
                    // 3. Media Tools & Catalog Database Card
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .overflow_hidden()
                            .gap(px(10.0))
                            .p(px(16.0))
                            .rounded(px(12.0))
                            .bg(Palette::surface())
                            .border_1()
                            .border_color(Palette::border())
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .min_w_0()
                                    .gap(px(10.0))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .flex_1()
                                            .min_w(px(220.0))
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(Palette::text())
                                                    .child("Media Tools & Catalog Database"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child("Configure FFmpeg binaries, back up your SQLite catalog, and inspect optional local tools."),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .flex_shrink_0()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .id("settings-recheck-tools")
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(5.0))
                                                    .px(px(10.0))
                                                    .py(px(5.0))
                                                    .rounded(px(7.0))
                                                    .whitespace_nowrap()
                                                    .cursor_pointer()
                                                    .bg(Palette::surface_elevated())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .text_xs()
                                                    .text_color(Palette::text())
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        let st = this.backend.recheck_tools();
                                                        this.settings.optional_tools = this.backend.detect_optional_tools();
                                                        this.reload_meta_only(cx);
                                                        this.settings.settings_banner = Some(if st.discovered {
                                                            "FFmpeg, FFprobe, ExifTool, and PAR2 rechecked.".to_string()
                                                        } else {
                                                            "FFmpeg not found on PATH.".to_string()
                                                        });
                                                        cx.notify();
                                                    }))
                                                    .child(lucide_icon(
                                                        IconName::Wrench,
                                                        12.0,
                                                        Palette::muted(),
                                                    ))
                                                    .child("Configure FFmpeg…"),
                                            )
                                            .child(
                                                div()
                                                    .id("settings-backup-db")
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(5.0))
                                                    .px(px(10.0))
                                                    .py(px(5.0))
                                                    .rounded(px(7.0))
                                                    .whitespace_nowrap()
                                                    .cursor_pointer()
                                                    .bg(Palette::surface_elevated())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .text_xs()
                                                    .text_color(Palette::text())
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        match this.backend.backup_catalog_snapshot() {
                                                            Ok(path) => {
                                                                this.settings.settings_banner =
                                                                    Some(format!("Catalog backed up via VACUUM INTO → {path}"));
                                                            }
                                                            Err(err) => {
                                                                this.settings.settings_banner = Some(err);
                                                            }
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child(lucide_icon(
                                                        IconName::Database,
                                                        12.0,
                                                        Palette::muted(),
                                                    ))
                                                    .child("Backup Catalog…"),
                                            )
                                            .child(
                                                div()
                                                    .id("settings-clear-cache")
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(5.0))
                                                    .px(px(10.0))
                                                    .py(px(5.0))
                                                    .rounded(px(7.0))
                                                    .whitespace_nowrap()
                                                    .cursor_pointer()
                                                    .bg(Palette::surface_elevated())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .text_xs()
                                                    .text_color(Palette::text())
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        let active_qid = this.active_queue_id();
                                                        this.tab_rows_cache.clear();
                                                        if !active_qid.is_empty() {
                                                            this.ensure_tab_rows_loaded(&active_qid, true, cx);
                                                        }
                                                        this.settings.settings_banner = Some("Flushed inactive tabs from RAM row cache.".to_string());
                                                        cx.notify();
                                                    }))
                                                    .child("Flush Cache"),
                                            ),
                                    ),
                            )
                            .child(div().h(px(1.0)).w_full().bg(Palette::border()))
                            .child(settings_tool_status_row(
                                "FFmpeg / FFprobe",
                                &ffmpeg_ver,
                                if tools_ok { "Available" } else { "Not found" },
                                tools_ok,
                            ))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                     .child(modal_btn(
                                         "st-loc-ffmpeg",
                                         "Locate FFmpeg…",
                                         false,
                                         cx.listener(|_this, _, _, cx| {
                                             let rx = cx.prompt_for_paths(PathPromptOptions {
                                                 files: true,
                                                 directories: false,
                                                 multiple: false,
                                                 prompt: Some("Select ffmpeg Executable".into()),
                                             });
                                             cx.spawn(async move |this, cx| {
                                                 let Ok(Ok(Some(paths))) = rx.await else { return };
                                                 let Some(p) = paths.first() else { return };
                                                 let s = p.to_string_lossy().to_string();
                                                 let _ = this.update(cx, |app, cx| {
                                                     match app.backend.locate_ffmpeg_tools(Some(&s), None, None) {
                                                         Ok(ts) => {
                                                             app.settings.settings_banner = Some(if ts.discovered {
                                                                 format!("Configured FFmpeg: {s}")
                                                             } else {
                                                                 ts.error.unwrap_or_else(|| "FFmpeg check failed".to_string())
                                                             });
                                                             app.reload_meta_only(cx);
                                                         }
                                                         Err(e) => app.settings.settings_banner = Some(e),
                                                     }
                                                     cx.notify();
                                                 });
                                             })
                                             .detach();
                                         }),
                                     ))
                                     .child(modal_btn(
                                         "st-loc-ffprobe",
                                         "Locate ffprobe…",
                                         false,
                                         cx.listener(|_this, _, _, cx| {
                                             let rx = cx.prompt_for_paths(PathPromptOptions {
                                                 files: true,
                                                 directories: false,
                                                 multiple: false,
                                                 prompt: Some("Select ffprobe Executable".into()),
                                             });
                                             cx.spawn(async move |this, cx| {
                                                 let Ok(Ok(Some(paths))) = rx.await else { return };
                                                 let Some(p) = paths.first() else { return };
                                                 let s = p.to_string_lossy().to_string();
                                                 let _ = this.update(cx, |app, cx| {
                                                     match app.backend.locate_ffmpeg_tools(None, Some(&s), None) {
                                                         Ok(ts) => {
                                                             app.settings.settings_banner = Some(if ts.discovered {
                                                                 format!("Configured ffprobe: {s}")
                                                             } else {
                                                                 ts.error.unwrap_or_else(|| "ffprobe check failed".to_string())
                                                             });
                                                             app.reload_meta_only(cx);
                                                         }
                                                         Err(e) => app.settings.settings_banner = Some(e),
                                                     }
                                                     cx.notify();
                                                 });
                                             })
                                             .detach();
                                         }),
                                     ))
                                     .child(modal_btn(
                                         "st-use-sys-ffmpeg",
                                         "Use System / Auto",
                                         false,
                                         cx.listener(|this, _, _, cx| {
                                             match this.backend.reset_ffmpeg_tools_to_auto() {
                                                 Ok(ts) => {
                                                     this.settings.settings_banner = Some(if let Some(c) = ts.capabilities {
                                                         format!("Using auto-discovered FFmpeg: {}", c.ffmpeg_path)
                                                     } else {
                                                         ts.error.unwrap_or_else(|| "FFmpeg not found".to_string())
                                                     });
                                                     this.reload_meta_only(cx);
                                                 }
                                                 Err(e) => this.settings.settings_banner = Some(e),
                                             }
                                             cx.notify();
                                         }),
                                     ))
                                     .child({
                                         let busy = self.settings.resource_downloading.as_deref() == Some("ffmpeg")
                                             || self.settings.resource_downloading.as_deref() == Some("all_missing");
                                         let idle = if tools_ok { "Reinstall FFmpeg" } else { "Download FFmpeg & ffprobe" };
                                         Self::render_model_download_btn(
                                             "st-dl-ffmpeg",
                                             "ffmpeg",
                                             busy,
                                             idle,
                                             "Downloading FFmpeg…",
                                             cx.listener(move |this, _, _, cx| {
                                                 this.start_resource_download("ffmpeg", tools_ok, cx);
                                             }),
                                         )
                                     }),
                             )
                             .child(settings_tool_status_row(
                                 "ExifTool",
                                 &exiftool_sub,
                                 if exiftool_ok { "Available" } else { "Optional · Not installed" },
                                 exiftool_ok,
                             ))
                             .child(
                                 div()
                                     .flex()
                                     .flex_wrap()
                                     .gap(px(6.0))
                                     .child({
                                         let busy = self.settings.resource_downloading.as_deref() == Some("exiftool")
                                             || self.settings.resource_downloading.as_deref() == Some("all_missing");
                                         let idle = if exiftool_ok { "Reinstall ExifTool" } else { "Download ExifTool" };
                                         Self::render_model_download_btn(
                                             "st-dl-exiftool",
                                             "exiftool",
                                             busy,
                                             idle,
                                             "Downloading ExifTool…",
                                             cx.listener(move |this, _, _, cx| {
                                                 this.start_resource_download("exiftool", exiftool_ok, cx);
                                             }),
                                         )
                                     }),
                             )
                             .child(settings_tool_status_row(
                                 "PAR2",
                                 &par2_sub,
                                 if par2_ok { "Available" } else { "Optional · Not installed" },
                                 par2_ok,
                             ))
                             .child(
                                 div()
                                     .flex()
                                     .flex_wrap()
                                     .gap(px(6.0))
                                     .child({
                                         let busy = self.settings.resource_downloading.as_deref() == Some("par2")
                                             || self.settings.resource_downloading.as_deref() == Some("all_missing");
                                         let idle = if par2_ok { "Reinstall PAR2" } else { "Download PAR2" };
                                         Self::render_model_download_btn(
                                             "st-dl-par2",
                                             "par2",
                                             busy,
                                             idle,
                                             "Downloading PAR2…",
                                             cx.listener(move |this, _, _, cx| {
                                                 this.start_resource_download("par2", par2_ok, cx);
                                             }),
                                         )
                                     })
                                     .when(!tools_ok || !exiftool_ok || !par2_ok, |row| {
                                         let busy = self.settings.resource_downloading.as_deref() == Some("all_missing");
                                         row.child(Self::render_model_download_btn(
                                             "st-dl-all-missing",
                                             "all_missing",
                                             busy,
                                             "Download All Missing Resources",
                                             "Downloading Missing Resources…",
                                             cx.listener(|this, _, _, cx| {
                                                 this.start_resource_download("all_missing", false, cx);
                                             }),
                                         ))
                                     }),
                             )
                             .when_some(self.settings.resource_download_error.clone(), |col, err| {
                                 col.child(div().text_xs().text_color(Palette::danger()).child(err))
                             })
                            .child({
                                let ocr_eng = self.settings.ocr_engine.clone();
                                let ocr_mode = ocr_eng.as_ref().map(|e| e.mode.as_str()).unwrap_or("auto");
                                let ocr_label = ocr_eng
                                    .as_ref()
                                    .map(|e| e.active_engine_label.clone())
                                    .unwrap_or_else(|| "Checking…".to_string());
                                let ocr_ok = ocr_eng
                                    .as_ref()
                                    .map(|e| e.active_engine == "rust_ai")
                                    .unwrap_or(false);
                                let models_ready = ocr_eng.as_ref().map(|e| e.rust_models_ready).unwrap_or(false);
                                let models_bytes = ocr_eng.as_ref().map(|e| e.rust_models_bytes).unwrap_or(0);
                                let ocr_modes = [
                                    ("auto", "Auto"),
                                    ("rust_ai", "Rust AI (PP-OCRv6)"),
                                    ("heuristic_only", "Heuristic Only"),
                                ];
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.0))
                                    .py(px(4.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(12.0))
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(1.0))
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(Palette::text())
                                                            .child("AI OCR & Watermark Engine"),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(Palette::muted())
                                                            .child("Cross-platform native Rust AI OCR (PP-OCRv6, 50+ languages, no Python required)"),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .px(px(8.0))
                                                    .py(px(2.0))
                                                    .rounded_full()
                                                    .bg(if ocr_ok {
                                                        Palette::ok_soft()
                                                    } else {
                                                        Palette::surface_elevated()
                                                    })
                                                    .text_xs()
                                                    .text_color(if ocr_ok {
                                                        Palette::ok()
                                                    } else {
                                                        Palette::muted()
                                                    })
                                                    .child(ocr_label),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .flex_wrap()
                                            .gap(px(6.0))
                                            .children(ocr_modes.into_iter().map(|(k, lbl)| {
                                                let on = ocr_mode == k;
                                                div()
                                                    .id(SharedString::from(format!("st-ocr-mode-{k}")))
                                                    .px(px(8.0))
                                                    .py(px(3.0))
                                                    .rounded(px(6.0))
                                                    .cursor_pointer()
                                                    .text_xs()
                                                    .bg(if on {
                                                        Palette::accent_soft()
                                                    } else {
                                                        Palette::surface_elevated()
                                                    })
                                                    .border_1()
                                                    .border_color(if on {
                                                        Palette::accent_border()
                                                    } else {
                                                        Palette::border()
                                                    })
                                                    .text_color(if on {
                                                        Palette::accent_text()
                                                    } else {
                                                        Palette::muted()
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        match this.backend.set_ocr_engine_mode(k) {
                                                            Ok(st) => {
                                                                this.settings.ocr_engine = Some(st);
                                                                this.settings.ocr_download_error = None;
                                                            }
                                                            Err(e) => this.settings.ocr_download_error = Some(e),
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child(lbl)
                                            }))
                                            .when(!models_ready, |row| {
                                                row.child(Self::render_model_download_btn(
                                                    "st-ocr-download",
                                                    "ocr",
                                                    self.settings.ocr_downloading,
                                                    "Download AI OCR Models",
                                                    "Downloading PP-OCRv6…",
                                                    cx.listener(|this, _, _, cx| {
                                                        if this.settings.ocr_downloading {
                                                            return;
                                                        }
                                                        this.settings.ocr_downloading = true;
                                                        this.settings.ocr_download_error = None;
                                                        this.start_model_download_poll_timer(cx);
                                                        cx.notify();
                                                        let backend = this.backend.clone();
                                                        cx.spawn(async move |this, cx| {
                                                            let res = cx
                                                                .background_executor()
                                                                .spawn(async move { backend.download_ppocrv6_models() })
                                                                .await;
                                                            let _ = this.update(cx, |app, cx| {
                                                                app.settings.ocr_downloading = false;
                                                                match res {
                                                                    Ok(st) => app.settings.ocr_engine = Some(st),
                                                                    Err(e) => app.settings.ocr_download_error = Some(e),
                                                                }
                                                                cx.notify();
                                                            });
                                                        })
                                                        .detach();
                                                    }),
                                                ))
                                            })
                                            .when(models_ready, |row| {
                                                row.child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(Palette::ok())
                                                        .child(format!("PP-OCRv6 ready ({})", format_bytes(models_bytes))),
                                                )
                                            }),
                                    )
                                    .when_some(self.settings.ocr_download_error.clone(), |row, err| {
                                        row.child(div().text_xs().text_color(Palette::danger()).child(err))
                                    })
                            })
                            .child(settings_tool_status_row(
                                "Catalog & Scalar RAM Cache",
                                &format!(
                                    "{} · {} rows across {} tab(s) (~{:.1} MB)",
                                    crate::backend::APP_DATA_DIR_NAME,
                                    format_thousands(cached_rows),
                                    cached_tabs,
                                    est_ram_mb
                                ),
                                if cfg!(debug_assertions) {
                                    if s.allow_external_files {
                                        "Dev DB · Real Files"
                                    } else {
                                        "Dev DB · Sandbox"
                                    }
                                } else {
                                    "SQLite Ready"
                                },
                                true,
                            ))

                    )
                    // 3.5. Cache Management Card
                    .child({
                        let total_bytes = self
                            .settings.cache_overview
                            .as_ref()
                            .map(|o| o.total_bytes)
                            .unwrap_or(0);
                        let total_items = self
                            .settings.cache_overview
                            .as_ref()
                            .map(|o| o.total_items)
                            .unwrap_or(0);
                        let categories = self
                            .settings.cache_overview
                            .as_ref()
                            .map(|o| o.categories.clone())
                            .unwrap_or_default();
                        let prefs_snapshot = self
                            .settings.cache_overview
                            .as_ref()
                            .map(|o| o.preferences.clone())
                            .unwrap_or_default();
                        let cache_busy = self.settings.cache_busy;

                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .overflow_hidden()
                            .gap(px(10.0))
                            .p(px(16.0))
                            .rounded(px(12.0))
                            .bg(Palette::surface())
                            .border_1()
                            .border_color(Palette::border())
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .min_w_0()
                                    .gap(px(10.0))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .flex_1()
                                            .min_w(px(220.0))
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(8.0))
                                                    .child(
                                                        div()
                                                            .text_sm()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(Palette::text())
                                                            .child("Cache Management"),
                                                    )
                                                    .child(
                                                        div()
                                                            .px(px(8.0))
                                                            .py(px(2.0))
                                                            .rounded_full()
                                                            .bg(Palette::canvas())
                                                            .font_family(if cfg!(target_os = "macos") { "Menlo" } else { "Consolas" })
                                                            .text_size(px(11.0))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(Palette::text())
                                                            .child(if self.settings.cache_overview.is_none() {
                                                                "Calculating…".to_string()
                                                            } else {
                                                                format_bytes(total_bytes)
                                                            }),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child("Choose which media caches Media Shack keeps on disk and delete cached data at any time."),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .id("st-cache-refresh")
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(5.0))
                                                    .px(px(10.0))
                                                    .py(px(5.0))
                                                    .rounded(px(7.0))
                                                    .cursor_pointer()
                                                    .bg(Palette::surface_elevated())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .text_xs()
                                                    .text_color(Palette::text())
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if this.settings.cache_busy {
                                                            return;
                                                        }
                                                        this.settings.cache_busy = true;
                                                        cx.notify();
                                                        let backend = this.backend.clone();
                                                        cx.spawn(async move |this, cx| {
                                                            let res = cx
                                                                .background_executor()
                                                                .spawn(async move { backend.get_cache_overview() })
                                                                .await;
                                                            let _ = this.update(cx, |app, cx| {
                                                                app.settings.cache_busy = false;
                                                                match res {
                                                                    Ok(ov) => app.settings.cache_overview = Some(ov),
                                                                    Err(e) => app.settings.settings_banner = Some(e),
                                                                }
                                                                cx.notify();
                                                            });
                                                        })
                                                        .detach();
                                                    }))
                                                    .child(lucide_icon(
                                                        IconName::RefreshCw,
                                                        12.0,
                                                        Palette::muted(),
                                                    ))
                                                    .child(if cache_busy { "Refreshing…" } else { "Refresh" }),
                                            )
                                            .child({
                                                let can_clear_all = !cache_busy && (total_bytes > 0 || total_items > 0);
                                                div()
                                                    .id("st-cache-clear-all")
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(5.0))
                                                    .px(px(10.0))
                                                    .py(px(5.0))
                                                    .rounded(px(7.0))
                                                    .bg(Palette::surface_elevated())
                                                    .border_1()
                                                    .border_color(if can_clear_all {
                                                        Palette::danger()
                                                    } else {
                                                        Palette::border()
                                                    })
                                                    .text_xs()
                                                    .text_color(if can_clear_all {
                                                        Palette::danger()
                                                    } else {
                                                        Palette::muted()
                                                    })
                                                    .when(!can_clear_all, |d| d.opacity(0.45))
                                                    .when(can_clear_all, |d| {
                                                        d.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                                                            if this.settings.cache_busy || (total_bytes == 0 && total_items == 0) {
                                                                return;
                                                            }
                                                            this.settings.cache_busy = true;
                                                            cx.notify();
                                                            let backend = this.backend.clone();
                                                            cx.spawn(async move |this, cx| {
                                                                let res = cx
                                                                    .background_executor()
                                                                    .spawn(async move { backend.clear_all_caches() })
                                                                    .await;
                                                                let _ = this.update(cx, |app, cx| {
                                                                    app.settings.cache_busy = false;
                                                                    match res {
                                                                        Ok(cleared) => {
                                                                            app.settings.cache_overview = Some(cleared.overview);
                                                                            app.settings.settings_banner_is_error = false;
                                                                            app.settings.settings_banner = Some(format!(
                                                                                "Cleared all caches: freed {} ({} items).",
                                                                                format_bytes(cleared.freed_bytes),
                                                                                cleared.removed_items
                                                                            ));
                                                                        }
                                                                        Err(e) => {
                                                                            app.settings.settings_banner_is_error = true;
                                                                            app.settings.settings_banner = Some(e);
                                                                        }
                                                                    }
                                                                    cx.notify();
                                                                });
                                                            })
                                                            .detach();
                                                        }))
                                                    })
                                                    .child(lucide_icon(
                                                        IconName::Trash,
                                                        12.0,
                                                        if can_clear_all {
                                                            Palette::danger()
                                                        } else {
                                                            Palette::muted()
                                                        },
                                                    ))
                                                    .child(if cache_busy {
                                                        "Clearing…"
                                                    } else if total_bytes == 0 && total_items == 0 {
                                                        "All Empty"
                                                    } else {
                                                        "Clear All Caches"
                                                    })
                                            }),
                                    ),
                            )
                            .child(div().h(px(1.0)).w_full().bg(Palette::border()))
                            .children(categories.into_iter().map(|cat| {
                                let cat_id_toggle = cat.id.clone();
                                let cat_id_clear = cat.id.clone();
                                let cat_label_clear = cat.label.clone();
                                let prefs_for_toggle = prefs_snapshot.clone();
                                let is_empty = cat.bytes == 0 && cat.item_count == 0;
                                let mono_font = if cfg!(target_os = "macos") { "Menlo" } else { "Consolas" };
                                let (size_str, sep_str, count_str) = if cat.item_unit == "entries" {
                                    (
                                        String::new(),
                                        "",
                                        format!(
                                            "{} {}",
                                            cat.item_count,
                                            if cat.item_count == 1 { "entry" } else { "entries" }
                                        ),
                                    )
                                } else {
                                    (
                                        format_bytes(cat.bytes),
                                        "·",
                                        format!(
                                            "{} {}",
                                            cat.item_count,
                                            if cat.item_count == 1 { "file" } else { "files" }
                                        ),
                                    )
                                };

                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(14.0))
                                    .py(px(7.0))
                                    .border_b_1()
                                    .border_color(Palette::border())
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.0))
                                            .flex_1()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Palette::text())
                                                    .child(cat.label.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child(cat.description.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .flex_shrink_0()
                                            .px(px(9.0))
                                            .py(px(2.5))
                                            .rounded_full()
                                            .bg(Palette::canvas())
                                            .font_family(mono_font)
                                            .text_size(px(10.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::text())
                                            .child(
                                                div()
                                                    .w(px(72.0))
                                                    .flex()
                                                    .justify_end()
                                                    .child(size_str),
                                            )
                                            .child(
                                                div()
                                                    .w(px(14.0))
                                                    .flex()
                                                    .justify_center()
                                                    .text_color(Palette::muted())
                                                    .child(sep_str),
                                            )
                                            .child(
                                                div()
                                                    .w(px(72.0))
                                                    .flex()
                                                    .justify_end()
                                                    .child(count_str),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_end()
                                            .gap(px(10.0))
                                            .w(px(164.0))
                                            .flex_shrink_0()
                                            .when_some(cat.enabled, |row, enabled| {
                                                row.child(
                                                    div()
                                                        .id(SharedString::from(format!("st-cache-tog-{}", cat.id)))
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(6.0))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            if this.settings.cache_busy {
                                                                return;
                                                            }
                                                            let mut next = prefs_for_toggle.clone();
                                                            match cat_id_toggle.as_str() {
                                                                "posters" => next.posters = !enabled,
                                                                "inline_previews" => next.inline_previews = !enabled,
                                                                "storyboards" => next.storyboards = !enabled,
                                                                "analysis_frames" => next.analysis_frames = !enabled,
                                                                "file_hashes" => next.file_hashes = !enabled,
                                                                _ => return,
                                                            }
                                                            match this.backend.save_cache_preferences(&next) {
                                                                Ok(ov) => this.settings.cache_overview = Some(ov),
                                                                Err(e) => this.settings.settings_banner = Some(e),
                                                            }
                                                            cx.notify();
                                                        }))
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .text_color(Palette::muted())
                                                                .child(if enabled { "Cache" } else { "Off" }),
                                                        )
                                                        .child(render_toggle_pill(enabled)),
                                                )
                                            })
                                            .child({
                                                let can_del = !is_empty && !cache_busy;
                                                div()
                                                    .id(SharedString::from(format!("st-cache-del-{}", cat.id)))
                                                    .px(px(8.0))
                                                    .py(px(3.5))
                                                    .rounded(px(6.0))
                                                    .bg(Palette::surface_elevated())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .text_xs()
                                                    .text_color(if can_del {
                                                        Palette::text()
                                                    } else {
                                                        Palette::muted()
                                                    })
                                                    .when(!can_del, |d| d.opacity(0.45))
                                                    .when(can_del, |d| {
                                                        d.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                                                            if this.settings.cache_busy || is_empty {
                                                                return;
                                                            }
                                                            this.settings.cache_busy = true;
                                                            cx.notify();
                                                            let backend = this.backend.clone();
                                                            let cid = cat_id_clear.clone();
                                                            let clabel = cat_label_clear.clone();
                                                            cx.spawn(async move |this, cx| {
                                                                let res = cx
                                                                    .background_executor()
                                                                    .spawn(async move {
                                                                        backend.clear_cache_category(&cid)
                                                                    })
                                                                    .await;
                                                                let _ = this.update(cx, |app, cx| {
                                                                    app.settings.cache_busy = false;
                                                                    match res {
                                                                        Ok(cleared) => {
                                                                            app.settings.cache_overview = Some(cleared.overview);
                                                                            let detail = if cleared.freed_bytes > 0 {
                                                                                format!(
                                                                                    "{} ({} items)",
                                                                                    format_bytes(cleared.freed_bytes),
                                                                                    cleared.removed_items
                                                                                )
                                                                            } else {
                                                                                format!("{} entries", cleared.removed_items)
                                                                            };
                                                                            app.settings.settings_banner_is_error = false;
                                                                            app.settings.settings_banner = Some(format!(
                                                                                "Cleared {clabel}: removed {detail}."
                                                                            ));
                                                                        }
                                                                        Err(e) => {
                                                                            app.settings.settings_banner_is_error = true;
                                                                            app.settings.settings_banner = Some(e);
                                                                        }
                                                                    }
                                                                    cx.notify();
                                                                });
                                                            })
                                                            .detach();
                                                        }))
                                                    })
                                                    .child(if cache_busy {
                                                        "Clearing…"
                                                    } else if is_empty {
                                                        "Empty"
                                                    } else {
                                                        "Delete"
                                                    })
                                            }),
                                    )
                            }))
                            // In-memory GPUI scalar row cache row
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(14.0))
                                    .pt(px(6.0))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.0))
                                            .flex_1()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Palette::text())
                                                    .child("Tab Row RAM Cache"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child(format!(
                                                        "In-memory scalar rows kept for instant tab switching ({cached_tabs} tab(s))."
                                                    )),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .flex_shrink_0()
                                            .px(px(9.0))
                                            .py(px(2.5))
                                            .rounded_full()
                                            .bg(Palette::canvas())
                                            .font_family(if cfg!(target_os = "macos") { "Menlo" } else { "Consolas" })
                                            .text_size(px(10.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::text())
                                            .child(
                                                div()
                                                    .w(px(72.0))
                                                    .flex()
                                                    .justify_end()
                                                    .child(format!("~{est_ram_mb:.1} MB")),
                                            )
                                            .child(
                                                div()
                                                    .w(px(14.0))
                                                    .flex()
                                                    .justify_center()
                                                    .text_color(Palette::muted())
                                                    .child("·"),
                                            )
                                            .child(
                                                div()
                                                    .w(px(72.0))
                                                    .flex()
                                                    .justify_end()
                                                    .child(format!("{} rows", format_thousands(cached_rows))),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_end()
                                            .w(px(164.0))
                                            .flex_shrink_0()
                                            .child(
                                                div()
                                                    .id("st-cache-flush-ram")
                                            .px(px(8.0))
                                            .py(px(3.5))
                                            .rounded(px(6.0))
                                            .cursor_pointer()
                                            .bg(Palette::surface_elevated())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .text_xs()
                                            .text_color(Palette::text())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let active_qid = this.active_queue_id();
                                                this.tab_rows_cache.clear();
                                                if !active_qid.is_empty() {
                                                    this.ensure_tab_rows_loaded(&active_qid, true, cx);
                                                }
                                                this.settings.settings_banner = Some(
                                                    "Flushed inactive tabs from RAM row cache.".to_string(),
                                                );
                                                cx.notify();
                                            }))
                                                    .child("Flush RAM"),
                                            ),
                                    ),
                            )
                    })
                    // 4. Privacy & Optional Intelligence Card
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(10.0))
                            .p(px(16.0))
                            .rounded(px(12.0))
                            .bg(Palette::surface())
                            .border_1()
                            .border_color(Palette::border())
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::text())
                                            .child("Privacy & Optional Intelligence"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child("All processing stays on your device unless you configure a remote API endpoint."),
                                    ),
                            )
                            .child(
                                div()
                                    .id("st-faces-toggle")
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let next = !this.settings.ui_settings.faces_enabled;
                                        this.set_faces_enabled(next, cx);
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(1.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Palette::text())
                                                    .child("Anonymous Face Grouping"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child("Enable opt-in local face clustering in the Organize → People tab"),
                                            ),
                                    )
                                    .child(render_toggle_pill(s.faces_enabled)),
                            )
                            .child(div().h(px(1.0)).w_full().bg(Palette::border()))
                            .child(
                                div()
                                    .id("st-llm-toggle")
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let next = !this.settings.ui_settings.llm_enabled;
                                        this.settings.ui_settings.llm_enabled = next;
                                        this.persist_settings();
                                        if !next {
                                            let key_raw = this.settings.llm_api_key_input.read(cx).value().trim().to_string();
                                            let cfg = crate::intelligence::LlmConfig {
                                                enabled: false,
                                                provider: this.settings.ui_settings.llm_provider.clone(),
                                                endpoint_url: this.settings.ui_settings.llm_endpoint.clone(),
                                                model_name: this.settings.ui_settings.llm_model.clone(),
                                                api_key: if key_raw.is_empty() { None } else { Some(key_raw) },
                                            };
                                            if let Err(e) = this.backend.llm_save_config(&cfg) {
                                                this.settings.settings_banner_is_error = true;
                                                this.settings.settings_banner = Some(format!("Failed to disable Local LLM: {e}"));
                                            } else {
                                                this.settings.settings_banner_is_error = false;
                                                this.settings.settings_banner = Some("Local LLM Assistant disabled (previous settings kept).".to_string());
                                            }
                                        }
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(1.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Palette::text())
                                                    .child("Local LLM Assistant"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child("Connect Ollama, LM Studio, or an OpenAI-compatible server for AI tagging & rename rules"),
                                            ),
                                    )
                                    .child(render_toggle_pill(s.llm_enabled)),
                            )
                            .when(s.llm_enabled, |card| card.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(8.0))
                                    .p(px(10.0))
                                    .rounded(px(8.0))
                                    .bg(Palette::surface_elevated())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(4.0))
                                                    .child(div().text_xs().text_color(Palette::muted()).child("Provider"))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .gap(px(2.0))
                                                            .p(px(2.0))
                                                            .rounded(px(7.0))
                                                            .bg(Palette::seg_track())
                                                            .border_1()
                                                            .border_color(Palette::border())
                                                            .children(llm_providers.into_iter().map(|(k, lbl, ep)| {
                                                                let on = s.llm_provider == k;
                                                                div()
                                                                    .id(SharedString::from(format!("st-llm-{k}")))
                                                                    .px(px(8.0))
                                                                    .py(px(3.0))
                                                                    .rounded(px(5.0))
                                                                    .cursor_pointer()
                                                                    .text_xs()
                                                                    .bg(if on {
                                                                        Palette::seg_active()
                                                                    } else {
                                                                        rgba(0x00000000)
                                                                    })
                                                                    .text_color(if on {
                                                                        Palette::text()
                                                                    } else {
                                                                        Palette::muted()
                                                                    })
                                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                                        this.settings.ui_settings.llm_provider = k.to_string();
                                                                        this.settings.ui_settings.llm_endpoint = ep.to_string();
                                                                        this.persist_settings();
                                                                        cx.notify();
                                                                    }))
                                                                    .child(lbl)
                                                            })),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .flex_1()
                                                    .gap(px(4.0))
                                                    .child(div().text_xs().text_color(Palette::muted()).child("Endpoint URL"))
                                                    .child(Input::new(&self.settings.llm_endpoint_input).with_size(ComponentSize::XSmall)),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .w(px(160.0))
                                                    .gap(px(4.0))
                                                    .child(div().text_xs().text_color(Palette::muted()).child("Model"))
                                                    .child(Input::new(&self.settings.llm_model_input).with_size(ComponentSize::XSmall)),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .w(px(150.0))
                                                    .gap(px(4.0))
                                                    .child(div().text_xs().text_color(Palette::muted()).child("API Key"))
                                                    .child(Input::new(&self.settings.llm_api_key_input).with_size(ComponentSize::XSmall)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .text_xs()
                                            .child(
                                                div()
                                                    .text_color(Palette::muted())
                                                    .child(if s.llm_enabled {
                                                        "Active — persisted to SQLite."
                                                    } else {
                                                        "Enable the toggle above and save to activate."
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .id("st-save-llm")
                                                    .px(px(10.0))
                                                    .py(px(4.0))
                                                    .rounded(px(6.0))
                                                    .cursor_pointer()
                                                    .bg(Palette::accent())
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(Palette::accent_fg())
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        let ep = this.settings.llm_endpoint_input.read(cx).value().trim().to_string();
                                                        let mdl = this.settings.llm_model_input.read(cx).value().trim().to_string();
                                                        let key_raw = this.settings.llm_api_key_input.read(cx).value().trim().to_string();
                                                        this.settings.ui_settings.llm_endpoint = ep;
                                                        this.settings.ui_settings.llm_model = mdl;
                                                        this.persist_settings();
                                                        let cfg = crate::intelligence::LlmConfig {
                                                            enabled: this.settings.ui_settings.llm_enabled,
                                                            provider: this.settings.ui_settings.llm_provider.clone(),
                                                            endpoint_url: this.settings.ui_settings.llm_endpoint.clone(),
                                                            model_name: this.settings.ui_settings.llm_model.clone(),
                                                            api_key: if key_raw.is_empty() { None } else { Some(key_raw) },
                                                        };
                                                        match this.backend.llm_save_config(&cfg) {
                                                            Ok(_) => {
                                                                this.settings.settings_banner_is_error = false;
                                                                this.settings.settings_banner = Some(format!(
                                                                    "Saved Local LLM config ({}).",
                                                                    this.settings.ui_settings.llm_provider
                                                                ));
                                                            }
                                                            Err(e) => {
                                                                this.settings.settings_banner_is_error = true;
                                                                this.settings.settings_banner = Some(format!("Failed to save Local LLM config: {e}"));
                                                            }
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child("Save LLM Config"),
                                            ),
                                    ),
                            )),
                    )
                    // 4b. Vision (SigLIP 2) & Face Recognition Engines Card
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(10.0))
                            .p(px(16.0))
                            .rounded(px(12.0))
                            .bg(Palette::surface())
                            .border_1()
                            .border_color(Palette::border())
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child("Vision (SigLIP 2) & Face Engines"),
                            )
                            .child({
                                let v_mode = self.settings.vision_engine.as_ref().map(|v| v.mode.as_str()).unwrap_or("auto");
                                let v_ready = self.settings.vision_engine.as_ref().map(|v| v.rust_model_ready).unwrap_or(false);
                                let v_dl = self.organize_ui.vision_downloading;
                                let vision_modes = [
                                    ("auto", "Auto"),
                                    ("rust_ai", "AI (SigLIP 2)"),
                                    ("fast_rust", "Classical"),
                                ];
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .text_xs()
                                    .child(
                                        div()
                                            .text_color(Palette::text())
                                            .child(format!("Vision Semantic Engine ({})", if v_ready { "Models Ready" } else { "Not Downloaded" })),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(4.0))
                                            .children(vision_modes.into_iter().map(|(m, lbl)| {
                                                let on = v_mode == m;
                                                div()
                                                    .id(SharedString::from(format!("st-vis-mode-{m}")))
                                                    .px(px(8.0))
                                                    .py(px(3.0))
                                                    .rounded(px(6.0))
                                                    .cursor_pointer()
                                                    .bg(if on { Palette::accent_soft() } else { Palette::surface_elevated() })
                                                    .border_1()
                                                    .border_color(if on { Palette::accent_border() } else { Palette::border() })
                                                    .text_color(if on { Palette::accent_text() } else { Palette::muted() })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        match this.backend.vision_set_engine_mode(m) {
                                                            Ok(st) => {
                                                                this.settings.vision_engine = Some(st);
                                                                this.settings.settings_banner_is_error = false;
                                                                this.settings.settings_banner = Some(format!("Vision engine set to {lbl}."));
                                                            }
                                                            Err(e) => {
                                                                this.settings.settings_banner_is_error = true;
                                                                this.settings.settings_banner = Some(e);
                                                            }
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child(lbl)
                                            }))
                                            .when(!v_ready && v_mode != "fast_rust", |row| {
                                                row.child(Self::render_model_download_btn(
                                                    "st-vis-dl-models",
                                                    "vision",
                                                    v_dl,
                                                    "Download Vision Model",
                                                    "Downloading SigLIP 2…",
                                                    cx.listener(|this, _, _, cx| {
                                                        if this.organize_ui.vision_downloading {
                                                            return;
                                                        }
                                                        this.organize_ui.vision_downloading = true;
                                                        this.settings.settings_banner_is_error = false;
                                                        this.settings.settings_banner = Some("Downloading SigLIP 2 vision model…".to_string());
                                                        cx.notify();
                                                        let backend = this.backend.clone();
                                                        cx.spawn(async move |this, cx| {
                                                            let res = cx
                                                                .background_executor()
                                                                .spawn(async move { backend.vision_download_model() })
                                                                .await;
                                                            let _ = this.update(cx, |app, cx| {
                                                                app.organize_ui.vision_downloading = false;
                                                                match res {
                                                                    Ok(st) => {
                                                                        app.settings.vision_engine = Some(st);
                                                                        app.settings.settings_banner_is_error = false;
                                                                        app.settings.settings_banner = Some("Downloaded SigLIP 2 vision model.".to_string());
                                                                    }
                                                                    Err(e) => {
                                                                        app.settings.settings_banner_is_error = true;
                                                                        app.settings.settings_banner = Some(format!("Vision model download failed: {e}"));
                                                                    }
                                                                }
                                                                cx.notify();
                                                            });
                                                        })
                                                        .detach();
                                                    }),
                                                ))
                                            }),
                                    )
                            })
                            .child({
                                let f_mode = self.settings.face_engine.as_ref().map(|f| f.mode.as_str()).unwrap_or("ai_fast");
                                let f_quality = f_mode == "ai_quality";
                                let f_selected_ready = self.settings.face_engine.as_ref().map(|f| {
                                    if f_quality { f.quality_models_ready } else { f.fast_models_ready }
                                }).unwrap_or(false);
                                let f_dl = self.organize_ui.face_downloading;
                                let face_modes = [
                                    ("ai_fast", "Fast (YuNet + MobileFaceNet)"),
                                    ("ai_quality", "Best Quality (YuNet + ArcFace)"),
                                    ("classical", "Classical"),
                                ];
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .text_xs()
                                    .child(
                                        div()
                                            .text_color(Palette::text())
                                            .child(format!("Face Recognition Engine ({})", if f_selected_ready { "Models Ready" } else { "Not Downloaded" })),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(4.0))
                                            .children(face_modes.into_iter().map(|(m, lbl)| {
                                                let on = f_mode == m;
                                                div()
                                                    .id(SharedString::from(format!("st-face-mode-{m}")))
                                                    .px(px(8.0))
                                                    .py(px(3.0))
                                                    .rounded(px(6.0))
                                                    .cursor_pointer()
                                                    .bg(if on { Palette::accent_soft() } else { Palette::surface_elevated() })
                                                    .border_1()
                                                    .border_color(if on { Palette::accent_border() } else { Palette::border() })
                                                    .text_color(if on { Palette::accent_text() } else { Palette::muted() })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        match this.backend.faces_set_engine_mode(m) {
                                                            Ok(st) => {
                                                                this.settings.face_engine = Some(st);
                                                                this.settings.settings_banner_is_error = false;
                                                                this.settings.settings_banner = Some(format!("Face engine set to {lbl}."));
                                                            }
                                                            Err(e) => {
                                                                this.settings.settings_banner_is_error = true;
                                                                this.settings.settings_banner = Some(e);
                                                            }
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child(lbl)
                                            }))
                                            .when(!f_selected_ready && f_mode != "classical", |row| {
                                                let idle_lbl = if f_quality { "Download ArcFace Models" } else { "Download Fast Face Models" };
                                                let busy_lbl = if f_quality { "Downloading ArcFace…" } else { "Downloading MobileFaceNet…" };
                                                row.child(Self::render_model_download_btn(
                                                    "st-face-dl-models",
                                                    "face",
                                                    f_dl,
                                                    idle_lbl,
                                                    busy_lbl,
                                                    cx.listener(|this, _, _, cx| {
                                                        if this.organize_ui.face_downloading {
                                                            return;
                                                        }
                                                        this.organize_ui.face_downloading = true;
                                                        this.settings.settings_banner_is_error = false;
                                                        this.settings.settings_banner = Some("Downloading face recognition models…".to_string());
                                                        cx.notify();
                                                        let backend = this.backend.clone();
                                                        cx.spawn(async move |this, cx| {
                                                            let res = cx
                                                                .background_executor()
                                                                .spawn(async move { backend.faces_download_models() })
                                                                .await;
                                                            let _ = this.update(cx, |app, cx| {
                                                                app.organize_ui.face_downloading = false;
                                                                match res {
                                                                    Ok(st) => {
                                                                        app.settings.face_engine = Some(st);
                                                                        app.settings.settings_banner_is_error = false;
                                                                        app.settings.settings_banner = Some("Downloaded face recognition models.".to_string());
                                                                    }
                                                                    Err(e) => {
                                                                        app.settings.settings_banner_is_error = true;
                                                                        app.settings.settings_banner = Some(format!("Face model download failed: {e}"));
                                                                    }
                                                                }
                                                                cx.notify();
                                                            });
                                                        })
                                                        .detach();
                                                    }),
                                                ))
                                            }),
                                    )
                            }),
                    )
                    // 5. OCR & Watermark Review Queue Card
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .overflow_hidden()
                            .gap(px(10.0))
                            .p(px(16.0))
                            .rounded(px(12.0))
                            .bg(Palette::surface())
                            .border_1()
                            .border_color(Palette::border())
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .min_w_0()
                                    .gap(px(10.0))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .flex_1()
                                            .min_w(px(220.0))
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(8.0))
                                                    .child(
                                                        div()
                                                            .text_sm()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(Palette::text())
                                                            .child("OCR & Watermark Review Queue"),
                                                    )
                                                    .child(
                                                        div()
                                                            .px(px(7.0))
                                                            .py(px(1.0))
                                                            .rounded_full()
                                                            .bg(Palette::surface_elevated())
                                                            .text_xs()
                                                            .text_color(Palette::muted())
                                                            .child(format!("{} pending", self.settings.ocr_pending_count)),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child("Map watermark aliases to canonical creators and approve detected tags."),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .px(px(8.0))
                                            .py(px(2.0))
                                            .rounded_full()
                                            .bg(Palette::surface_elevated())
                                            .text_xs()
                                            .text_color(Palette::muted())
                                            .child(format!("{alias_count} aliases")),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(div().flex_1().child(Input::new(&self.settings.ocr_alias_from_input).with_size(ComponentSize::XSmall)))
                                    .child(div().text_xs().text_color(Palette::muted()).child("→"))
                                    .child(div().flex_1().child(Input::new(&self.settings.ocr_alias_to_input).with_size(ComponentSize::XSmall)))
                                    .child(
                                        div()
                                            .id("st-save-alias")
                                            .px(px(10.0))
                                            .py(px(5.0))
                                            .rounded(px(6.0))
                                            .cursor_pointer()
                                            .bg(Palette::surface_elevated())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .text_xs()
                                            .text_color(Palette::text())
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                let from = this.settings.ocr_alias_from_input.read(cx).value().trim().to_string();
                                                let to = this.settings.ocr_alias_to_input.read(cx).value().trim().to_string();
                                                if from.is_empty() || to.is_empty() {
                                                    this.settings.settings_banner_is_error = true;
                                                    this.settings.settings_banner = Some("Enter both OCR alias and canonical creator.".to_string());
                                                    cx.notify();
                                                    return;
                                                }
                                                match this.backend.ocr_save_creator_alias(&from, &to) {
                                                    Ok(_) => {
                                                        this.settings.ui_settings.ocr_aliases.push((from.clone(), to.clone()));
                                                        this.persist_settings();
                                                        this.settings.ocr_alias_from_input.update(cx, |s, cx| s.set_value("", window, cx));
                                                        this.settings.ocr_alias_to_input.update(cx, |s, cx| s.set_value("", window, cx));
                                                        this.settings.settings_banner_is_error = false;
                                                        this.settings.settings_banner =
                                                            Some(format!("Saved OCR alias {from} → {to}."));
                                                    }
                                                    Err(e) => {
                                                        this.settings.settings_banner_is_error = true;
                                                        this.settings.settings_banner = Some(format!("Failed to save OCR alias: {e}"));
                                                    }
                                                }
                                                cx.notify();
                                            }))
                                            .child("Save Alias"),
                                    ),
                            )
                            .when(!aliases.is_empty(), |el| {
                                el.child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .children(aliases.into_iter().enumerate().map(|(i, (from, to))| {
                                            div()
                                                .id(SharedString::from(format!("st-al-del-{i}")))
                                                .flex()
                                                .items_center()
                                                .gap(px(5.0))
                                                .px(px(8.0))
                                                .py(px(3.0))
                                                .rounded_full()
                                                .cursor_pointer()
                                                .bg(Palette::accent_soft())
                                                .text_xs()
                                                .text_color(Palette::accent_text())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if i < this.settings.ui_settings.ocr_aliases.len() {
                                                        this.settings.ui_settings.ocr_aliases.remove(i);
                                                        this.persist_settings();
                                                        cx.notify();
                                                    }
                                                }))
                                                .child(format!("{from} → {to}"))
                                                .child(lucide_icon(IconName::X, 10.5, Palette::accent_text()))
                                        })),
                                )
                            })
                            .child({
                                let pending = self
                                    .backend
                                    .ocr_list_detections(Some("pending"))
                                    .unwrap_or_default();
                                let cnt = pending.len();
                                let ids_app: Vec<String> = pending.iter().map(|d| d.id.clone()).collect();
                                let ids_rej = ids_app.clone();
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.0))
                                    .when(cnt == 0, |d| {
                                        d.child(
                                            div()
                                                .py(px(4.0))
                                                .text_xs()
                                                .text_color(Palette::muted())
                                                .child("No pending OCR or watermark detections to review."),
                                        )
                                    })
                                    .when(cnt > 0, |d| {
                                        d.child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .text_xs()
                                                .child(div().text_color(Palette::text()).child(format!("{cnt} pending detection(s)")))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .gap(px(5.0))
                                                        .child(modal_btn(
                                                            "st-ocr-approve-all",
                                                            "Approve All",
                                                            true,
                                                            cx.listener(move |this, _, _, cx| {
                                                                if let Ok(n) = this.backend.ocr_review_batch(&ids_app, true, Some("creator")) {
                                                                    this.settings.settings_banner = Some(format!("Approved {n} OCR detection(s)."));
                                                                }
                                                                cx.notify();
                                                            }),
                                                        ))
                                                        .child(modal_btn(
                                                            "st-ocr-reject-all",
                                                            "Reject All",
                                                            false,
                                                            cx.listener(move |this, _, _, cx| {
                                                                if let Ok(n) = this.backend.ocr_review_batch(&ids_rej, false, None) {
                                                                    this.settings.settings_banner = Some(format!("Rejected {n} OCR detection(s)."));
                                                                }
                                                                cx.notify();
                                                            }),
                                                        )),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id("st-ocr-pending-scroll")
                                                .flex()
                                                .flex_col()
                                                .gap(px(4.0))
                                                .max_h(px(200.0))
                                                .children(pending.into_iter().enumerate().map(|(di, det)| {
                                                    let did_app = det.id.clone();
                                                    let did_rej = det.id.clone();
                                                    div()
                                                        .id(SharedString::from(format!("st-ocr-det-{di}")))
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap(px(6.0))
                                                        .px(px(8.0))
                                                        .py(px(4.0))
                                                        .rounded(px(6.0))
                                                        .bg(Palette::canvas())
                                                        .text_xs()
                                                        .child(
                                                            div()
                                                                .text_color(Palette::text())
                                                                .truncate()
                                                                .child(format!(
                                                                    "{} → {} ({:.0}%)",
                                                                    det.raw_text,
                                                                    det.normalized_text,
                                                                    det.confidence * 100.0
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(4.0))
                                                                .flex_shrink_0()
                                                                .child(modal_btn(
                                                                    SharedString::from(format!("st-ocr-app-{di}")),
                                                                    "Approve",
                                                                    true,
                                                                    cx.listener(move |this, _, _, cx| {
                                                                        if let Ok(n) = this.backend.ocr_review_batch(std::slice::from_ref(&did_app), true, Some("creator")) {
                                                                            this.settings.settings_banner = Some(format!("Approved {n} OCR detection."));
                                                                            this.settings.ocr_pending_count = this.backend.ocr_list_detections(Some("pending")).map(|v| v.len()).unwrap_or(0);
                                                                        }
                                                                        cx.notify();
                                                                    }),
                                                                ))
                                                                .child(modal_btn(
                                                                    SharedString::from(format!("st-ocr-rej-{di}")),
                                                                    "Reject",
                                                                    false,
                                                                    cx.listener(move |this, _, _, cx| {
                                                                        if let Ok(n) = this.backend.ocr_review_batch(std::slice::from_ref(&did_rej), false, None) {
                                                                            this.settings.settings_banner = Some(format!("Rejected {n} OCR detection."));
                                                                            this.settings.ocr_pending_count = this.backend.ocr_list_detections(Some("pending")).map(|v| v.len()).unwrap_or(0);
                                                                        }
                                                                        cx.notify();
                                                                    }),
                                                                )),
                                                        )
                                                }))
                                                .overflow_y_scrollbar(),
                                        )
                                    })
                            }),
                    ),
            )
            .overflow_y_scrollbar(),
            )
    }
}
