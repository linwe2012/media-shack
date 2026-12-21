use super::SettingsView;
use crate::backend::AppUiSettings;
use crate::mpv_player::MpvPlayer;
use crate::ui::app_shell::MediaShackApp;
use crate::ui::components::{
    lucide_icon, modal_btn, render_toggle_pill, seg_option, seg_option_base, seg_track_bar,
    settings_status_pill, slider_with_presets, toggles::switch_row, ui_button, ui_input_box,
    ButtonSize, ButtonVariant, SettingsPillTone, SliderPreset, SliderScale, CTRL_H_MD,
    CTRL_RADIUS_MD, CTRL_RADIUS_SM,
};
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

impl MediaShackApp {
    pub(crate) fn active_theme_name(&self) -> String {
        self.settings.ui_settings.theme.clone()
    }
}

impl SettingsView {
    pub(super) fn render_sandbox_card(
        &self,
        app_entity: &Entity<MediaShackApp>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let sandbox_on = !app_entity.read(cx).settings.ui_settings.allow_external_files;
        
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
                                    switch_row("st-sandbox-mode", "Sandbox Mode", sandbox_on, true)
                                        .on_click(self.app_listener_local(cx, |this, _, _, _cx| {
                                            this.settings.ui_settings.allow_external_files =
                                                !this.settings.ui_settings.allow_external_files;
                                            this.persist_settings();
                                            this.settings.set_banner(if this.settings.ui_settings.allow_external_files {
                                                "Sandbox Mode disabled — use + Files or Folder in any tab to read real local media (isolated dev DB; originals untouched)."
                                            } else {
                                                "Sandbox Mode enabled — restricted to isolated synthetic Mock DB."
                                            });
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
                                )
    }

    pub(super) fn render_appearance_card(
        &self,
        app_entity: &Entity<MediaShackApp>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (
            s,
            titlebar_alpha_slider,
            bg_alpha_slider,
            mpv_status,
            mpv_initializing,
        ) = {
            let app = app_entity.read(cx);
            (
                app.settings.ui_settings.clone(),
                app.settings.titlebar_alpha_slider.clone(),
                app.settings.bg_alpha_slider.clone(),
                app.preview.mpv_status.clone(),
                app.preview.mpv_initializing,
            )
        };
        let themes = [
            ("auto", "Auto"),
            ("dark", "Dark"),
            ("light", "Light"),
            ("high-contrast", "High Contrast"),
        ];
        let accents = [
            ("neutral", "Neutral", rgb(Palette::neutral_rgb())),
            ("amber", "Amber", rgb(0xF59E0B)),
            ("sage", "Sage", rgb(0x5FA78E)),
        ];
        let swatches = [
            ("#3B82F6", rgb(0x3B82F6)),
            ("#8B5CF6", rgb(0x8B5CF6)),
            ("#EC4899", rgb(0xEC4899)),
            ("#14B8A6", rgb(0x14B8A6)),
        ];
        let active_hex = format!("#{:06X}", Palette::accent_rgb());
        let materials = crate::ui::theme::WindowMaterials::current();
        let active_material = materials.effective(&s.window_material);
        let glass_styles = [("regular", "Regular"), ("clear", "Clear")];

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
                                            .text_size(px(crate::ui::typography::BODY))
                                            .line_height(relative(crate::ui::typography::PROSE_LEADING))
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
                                                seg_track_bar().children(themes.into_iter().map(|(key, lbl)| {
                                                    let on = s.theme == key;
                                                    seg_option(
                                                        SharedString::from(format!("st-th-{key}")),
                                                        lbl,
                                                        on,
                                                        false,
                                                        self.app_listener_shell(cx, move |this, _, window, cx| {
                                                            this.settings.ui_settings.theme = key.to_string();
                                                            Palette::set_theme_mode(key, Some(cx));
                                                            Palette::apply_window_appearance(window, cx);
                                                            crate::set_app_icon_theme(key);
                                                            this.persist_settings();
                                                            cx.notify();
                                                        }),
                                                    )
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
                                                        seg_track_bar()
                                                            .children(accents.into_iter().map(|(key, lbl, dot)| {
                                                                let on = s.accent == key;
                                                                seg_option_base(
                                                                    SharedString::from(format!("st-ac-{key}")),
                                                                    on,
                                                                    false,
                                                                    cx.listener(move |this, _, window, cx| {
                                                                        let _ = this.app.update(cx, |app, app_cx| {
                                                                            app.settings.ui_settings.accent = key.to_string();
                                                                            Palette::set_accent_key(key, Some(app_cx));
                                                                            app.persist_settings();
                                                                            app_cx.notify();
                                                                        });
                                                                        this.sync_custom_accent_controls(Palette::accent_rgb(), window, cx);
                                                                        cx.notify();
                                                                    }),
                                                                )
                                                                .debug_selector(|| format!("st-ac-{key}"))
                                                                .role(Role::Button)
                                                                .aria_label(lbl)
                                                                .aria_toggled(on.into())
                                                                .gap(px(5.0))
                                                                .child(div().w(px(8.0)).h(px(8.0)).rounded_full().bg(dot))
                                                                .child(lbl)
                                                            })),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .min_h(px(CTRL_H_MD))
                                                            .gap(px(2.0))
                                                            .p(px(2.0))
                                                            .rounded(px(CTRL_RADIUS_MD))
                                                            .bg(Palette::seg_track())
                                                            .border_1()
                                                            .border_color(Palette::border())
                                                            .children(swatches.into_iter().map(|(hex, col)| {
                                                                let on = s.accent.eq_ignore_ascii_case(hex);
                                                                div()
                                                                    .id(SharedString::from(format!("st-sw-{hex}")))
                                                                    .role(Role::Button)
                                                                    .aria_label(SharedString::from(format!("Use {hex} accent")))
                                                                    .aria_toggled(on.into())
                                                                    .tab_index(0)
                                                                    .focus_visible(|s| s.shadow(Palette::focus_ring()))
                                                                    .cursor_pointer()
                                                                    .when(!on, |el| el.hover(|s| s.bg(Palette::hover_bg())))
                                                                    .w(px(24.0))
                                                                    .h(px(24.0))
                                                                    .border_1()
                                                                    .border_color(if on { Palette::text() } else { rgba(0x00000000) })
                                                                    .rounded(px(CTRL_RADIUS_SM))
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_center()
                                                                    .bg(if on {
                                                                        Palette::seg_active()
                                                                    } else {
                                                                        rgba(0x00000000)
                                                                    })
                                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                                        let _ = this.app.update(cx, |app, app_cx| {
                                                                            app.settings.ui_settings.accent = hex.to_string();
                                                                            Palette::set_accent_key(hex, Some(app_cx));
                                                                            app.persist_settings();
                                                                            app_cx.notify();
                                                                        });
                                                                        this.sync_custom_accent_controls(Palette::accent_rgb(), window, cx);
                                                                        cx.notify();
                                                                    }))
                                                                    .child(div().w(px(12.0)).h(px(12.0)).rounded_full().bg(col))
                                                            }))
                                                            .child({
                                                                let picker_open = self.custom_accent_open;
                                                                let is_custom = !matches!(s.accent.as_str(), "neutral" | "amber" | "sage")
                                                                    && !swatches.iter().any(|(hex, _)| s.accent.eq_ignore_ascii_case(hex));
                                                                let active_swatch = rgb(Palette::accent_rgb());
                                                                div()
                                                                    .id("st-ac-custom-toggle")
                                                                    .role(Role::Button)
                                                                    .aria_label("Customize accent color")
                                                                    .aria_expanded(picker_open)
                                                                    .cursor_pointer()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(5.0))
                                                                    .h(px(24.0))
                                                                    .px(px(7.0))
                                                                    .rounded(px(CTRL_RADIUS_SM))
                                                                    .bg(if picker_open || is_custom {
                                                                        Palette::seg_active()
                                                                    } else {
                                                                        Palette::surface()
                                                                    })
                                                                    .border_1()
                                                                    .border_color(if picker_open || is_custom {
                                                                        Palette::accent_border()
                                                                    } else {
                                                                        rgba(0x00000000)
                                                                    })
                                                                    .hover(|s| s.bg(Palette::hover_bg()))
                                                                    .text_xs()
                                                                    .text_color(if picker_open || is_custom {
                                                                        Palette::text()
                                                                    } else {
                                                                        Palette::muted()
                                                                    })
                                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                                        this.custom_accent_open = !this.custom_accent_open;
                                                                        if this.custom_accent_open {
                                                                            this.sync_custom_accent_controls(Palette::accent_rgb(), window, cx);
                                                                        }
                                                                        cx.notify();
                                                                    }))
                                                                    .child(
                                                                        div()
                                                                            .w(px(10.0))
                                                                            .h(px(10.0))
                                                                            .rounded_full()
                                                                            .bg(active_swatch)
                                                                            .border_1()
                                                                            .border_color(Palette::border_strong()),
                                                                    )
                                                                    .child(active_hex.clone())
                                                                    .child(lucide_icon(
                                                                        if picker_open {
                                                                            IconName::ChevronUp
                                                                        } else {
                                                                            IconName::ChevronDown
                                                                        },
                                                                        11.0,
                                                                        Palette::muted(),
                                                                    ))
                                                            }),
                                                    ),
                                            ),
                                    ),
                            )
                            .when(self.custom_accent_open, |el| {
                                let spectrum_swatches: &[u32] = &[
                                    0xEF4444, 0xF97316, 0xF59E0B, 0xEAB308, 0x84CC16, 0x22C55E,
                                    0x10B981, 0x14B8A6, 0x06B6D4, 0x0EA5E9, 0x3B82F6, 0x6366F1,
                                    0x8B5CF6, 0xA855F7, 0xD946EF, 0xEC4899, 0xF43F5E, 0xFB7185,
                                    0x38BDF8, 0x34D399, 0xA3E635, 0xFBBF24, 0x94A3B8, 0xE2E8F0,
                                ];
                                let preview_col = rgb(Palette::accent_rgb());
                                el.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(10.0))
                                        .p(px(12.0))
                                        .rounded(px(10.0))
                                        .bg(Palette::canvas())
                                        .border_1()
                                        .border_color(Palette::border())
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(10.0))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(8.0))
                                                        .child(
                                                            div()
                                                                .w(px(22.0))
                                                                .h(px(22.0))
                                                                .rounded(px(6.0))
                                                                .bg(preview_col)
                                                                .border_1()
                                                                .border_color(Palette::border_strong()),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(Palette::text())
                                                                .child("Custom Accent Color"),
                                                        )
                                                        .child(
                                                            ui_input_box(
                                                                &self.custom_accent_input,
                                                                ButtonSize::Sm,
                                                                false,
                                                            )
                                                            .w(px(104.0))
                                                            .bg(Palette::surface()),
                                                        ),
                                                )
                                                .child(ui_button(
                                                    "st-ac-custom-done",
                                                    "Done",
                                                    ButtonSize::Sm,
                                                    ButtonVariant::Secondary,
                                                    cx.listener(|this, _, _, cx| {
                                                        this.custom_accent_open = false;
                                                        cx.notify();
                                                    }),
                                                )),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .gap(px(5.0))
                                                .children(spectrum_swatches.iter().copied().map(|hex_val| {
                                                    let is_cur = Palette::accent_rgb() == hex_val;
                                                    div()
                                                        .id(SharedString::from(format!("st-spec-{hex_val:06X}")))
                                                        .role(Role::Button)
                                                        .aria_label(SharedString::from(format!("Pick #{hex_val:06X}")))
                                                        .cursor_pointer()
                                                        .w(px(20.0))
                                                        .h(px(20.0))
                                                        .rounded(px(5.0))
                                                        .bg(rgb(hex_val))
                                                        .border_1()
                                                        .border_color(if is_cur {
                                                            Palette::text()
                                                        } else {
                                                            Palette::border()
                                                        })
                                                        .hover(|s| s.opacity(0.85))
                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                            this.sync_custom_accent_controls(hex_val, window, cx);
                                                            this.apply_custom_accent_rgb(hex_val, cx);
                                                        }))
                                                })),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(12.0))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_col()
                                                        .flex_1()
                                                        .gap(px(3.0))
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .justify_between()
                                                                .text_size(px(10.5))
                                                                .child(div().text_color(Palette::muted()).child("Hue"))
                                                                .child(div().text_color(Palette::text()).child(format!("{}°", self.custom_h.round() as i32))),
                                                        )
                                                        .child(self.custom_hue_slider.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_col()
                                                        .flex_1()
                                                        .gap(px(3.0))
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .justify_between()
                                                                .text_size(px(10.5))
                                                                .child(div().text_color(Palette::muted()).child("Saturation"))
                                                                .child(div().text_color(Palette::text()).child(format!("{}%", self.custom_s.round() as i32))),
                                                        )
                                                        .child(self.custom_sat_slider.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_col()
                                                        .flex_1()
                                                        .gap(px(3.0))
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .justify_between()
                                                                .text_size(px(10.5))
                                                                .child(div().text_color(Palette::muted()).child("Lightness"))
                                                                .child(div().text_color(Palette::text()).child(format!("{}%", self.custom_l.round() as i32))),
                                                        )
                                                        .child(self.custom_lit_slider.clone()),
                                                ),
                                        ),
                                )
                            })
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(5.0))
                                    .child(div().text_xs().text_color(Palette::muted()).child("Interface Font"))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(12.0))
                                            .child(seg_track_bar().children(
                                                crate::ui::typography::choices().iter().copied().map(|(key, label)| {
                                                    seg_option(
                                                        SharedString::from(format!("st-font-{key}")),
                                                        label,
                                                        s.interface_font == key,
                                                        false,
                                                        self.app_listener_shell(cx, move |this, _, _, cx| {
                                                            if this.settings.ui_settings.interface_font == key {
                                                                return;
                                                            }
                                                            this.settings.ui_settings.interface_font =
                                                                crate::ui::typography::select(key, cx).to_string();
                                                            Palette::sync_gpui_theme(cx);
                                                            this.persist_settings();
                                                            cx.refresh_windows();
                                                            cx.notify();
                                                        }),
                                                    ).debug_selector(|| format!("st-font-{key}"))
                                                })
                                            ))
                                            .when(!media_shack_core::ui_test_window::is_active(), |row| {
                                                row.child(div().text_xs().text_color(Palette::muted())
                                                    .child("Missing fonts use Inter."))
                                            }),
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
                                                seg_track_bar().children(materials.options().iter().copied().map(|(key, lbl)| {
                                                    let on = active_material == key;
                                                    seg_option(
                                                        SharedString::from(format!("st-mat-{key}")),
                                                        lbl,
                                                        on,
                                                        false,
                                                        self.app_listener_shell(cx, move |this, _, window, cx| {
                                                            this.settings.ui_settings.window_material = key.to_string();
                                                            Palette::set_window_material(
                                                                &this.settings.ui_settings.window_material,
                                                                this.settings.ui_settings.titlebar_alpha,
                                                                this.settings.ui_settings.bg_alpha,
                                                            );
                                                            Palette::apply_window_appearance(window, cx);
                                                            this.persist_settings();
                                                            cx.notify();
                                                        }),
                                                    )
                                                })),
                                            ),
                                    )
                                    .when(active_material == "liquid_glass", |el| {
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
                                                    seg_track_bar().children(glass_styles.into_iter().map(|(key, lbl)| {
                                                        let on = s.glass_style == key;
                                                        seg_option(
                                                            SharedString::from(format!("st-gl-{key}")),
                                                            lbl,
                                                            on,
                                                            false,
                                                            self.app_listener_shell(cx, move |this, _, window, cx| {
                                                                this.settings.ui_settings.glass_style = key.to_string();
                                                                Palette::set_glass_style(&this.settings.ui_settings.glass_style);
                                                                Palette::apply_window_appearance(window, cx);
                                                                this.persist_settings();
                                                                cx.notify();
                                                            }),
                                                        )
                                                    })),
                                                ),
                                        )
                                    }),
                            )
                            .when(active_material != "opaque", |el| {
                                el.child(
                                    div()
                                        .flex()
                                        .items_end()
                                        .gap(px(14.0))
                                        .child({
                                            const ALPHA_PRESETS: &[SliderPreset] = &[
                                                SliderPreset { label: "40%", value: 40.0 },
                                                SliderPreset { label: "60%", value: 60.0 },
                                                SliderPreset { label: "80%", value: 80.0 },
                                                SliderPreset { label: "100%", value: 100.0 },
                                            ];
                                            let app_weak = self.app.clone();
                                            let view_weak = cx.weak_entity();
                                            slider_with_presets(
                                                "st-tb-alpha",
                                                "Title Bar Transparency",
                                                format!("{}%", s.titlebar_alpha),
                                                SliderScale::Linear,
                                                0.0,
                                                100.0,
                                                s.titlebar_alpha as f32,
                                                titlebar_alpha_slider.clone(),
                                                ALPHA_PRESETS,
                                                None,
                                                move |val, window, cx| {
                                                    let pct = val.round().clamp(0.0, 100.0) as u8;
                                                    let _ = app_weak.update(cx, |this, app_cx| {
                                                        this.settings.ui_settings.titlebar_alpha = pct;
                                                        this.settings.titlebar_alpha_slider.update(app_cx, |st, st_cx| {
                                                            st.set_value(pct as f32, st_cx);
                                                        });
                                                        Palette::set_window_material(
                                                            &this.settings.ui_settings.window_material,
                                                            pct,
                                                            this.settings.ui_settings.bg_alpha,
                                                        );
                                                        Palette::apply_window_appearance(window, app_cx);
                                                        this.persist_settings();
                                                        app_cx.notify();
                                                    });
                                                    let _ = view_weak.update(cx, |_, vcx| vcx.notify());
                                                },
                                            )
                                        })
                                        .child({
                                            const ALPHA_PRESETS: &[SliderPreset] = &[
                                                SliderPreset { label: "40%", value: 40.0 },
                                                SliderPreset { label: "60%", value: 60.0 },
                                                SliderPreset { label: "80%", value: 80.0 },
                                                SliderPreset { label: "100%", value: 100.0 },
                                            ];
                                            let app_weak = self.app.clone();
                                            let view_weak = cx.weak_entity();
                                            slider_with_presets(
                                                "st-bg-alpha",
                                                "Background Transparency",
                                                format!("{}%", s.bg_alpha),
                                                SliderScale::Linear,
                                                0.0,
                                                100.0,
                                                s.bg_alpha as f32,
                                                bg_alpha_slider.clone(),
                                                ALPHA_PRESETS,
                                                None,
                                                move |val, window, cx| {
                                                    let pct = val.round().clamp(0.0, 100.0) as u8;
                                                    let _ = app_weak.update(cx, |this, app_cx| {
                                                        this.settings.ui_settings.bg_alpha = pct;
                                                        this.settings.bg_alpha_slider.update(app_cx, |st, st_cx| {
                                                            st.set_value(pct as f32, st_cx);
                                                        });
                                                        Palette::set_window_material(
                                                            &this.settings.ui_settings.window_material,
                                                            this.settings.ui_settings.titlebar_alpha,
                                                            pct,
                                                        );
                                                        Palette::apply_window_appearance(window, app_cx);
                                                        this.persist_settings();
                                                        app_cx.notify();
                                                    });
                                                    let _ = view_weak.update(cx, |_, vcx| vcx.notify());
                                                },
                                            )
                                        })
                                        .child(modal_btn(
                                            "st-alpha-reset",
                                            "Reset",
                                            false,
                                            self.app_listener_shell(cx, |this, _, window, cx| {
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
                                            }),
                                        )),
                                )
                            })
                            .child(div().h(px(1.0)).w_full().bg(Palette::border()))
                            .child(
                                switch_row("st-show-inline-preview", "Show inline preview", s.show_inline_preview, true)
                                    .on_click(self.app_listener_shell(cx, |this, _, _, cx| {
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
                                switch_row("st-replace-permanent-delete", "Permanently delete original on replace", s.replace_original_permanent_delete, true)
                                    .on_click(self.app_listener_local(cx, |this, _, _, _cx| {
                                        this.settings.ui_settings.replace_original_permanent_delete =
                                            !this.settings.ui_settings.replace_original_permanent_delete;
                                        this.persist_settings();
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
                                                    .child("Permanently delete original on replace"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child("When off, moves the original file to OS Trash on supported volumes. Volumes without Trash always delete permanently."),
                                            ),
                                    )
                                    .child(render_toggle_pill(
                                        s.replace_original_permanent_delete,
                                    )),
                            )
                            .child(
                                switch_row("st-quit-on-close-when-idle", "Exit app when closing window (when idle)", s.quit_on_close_when_idle, true)
                                    .on_click(self.app_listener_local(cx, |this, _, _, _cx| {
                                        this.settings.ui_settings.quit_on_close_when_idle =
                                            !this.settings.ui_settings.quit_on_close_when_idle;
                                        this.persist_settings();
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
                                                    .child("Exit app when closing window (when idle)"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child("Quit Media Shack when clicking the window close button if no job is actively running. When off, closing the window keeps the app in the Dock."),
                                            ),
                                    )
                                    .child(render_toggle_pill(
                                        s.quit_on_close_when_idle,
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.0))
                                    .py(px(2.0))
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
                                                    .min_w_0()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(Palette::text())
                                                            .child("Preview Player (GPUI)"),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(Palette::muted())
                                                            .child(if mpv_status.available {
                                                                format!(
                                                                    "Native GPU playback via libmpv ({}) or launch your OS external player.",
                                                                    mpv_status.library_path.as_deref().unwrap_or("libmpv")
                                                                )
                                                            } else {
                                                                format!(
                                                                    "{} — or switch to External Player.",
                                                                    mpv_status.install_hint
                                                                )
                                                            }),
                                                    ),
                                            )
                                            .child(settings_status_pill(
                                                if mpv_status.available {
                                                    "libmpv ready"
                                                } else if mpv_initializing {
                                                    "Initializing libmpv…"
                                                } else {
                                                    "libmpv not found"
                                                },
                                                if mpv_status.available {
                                                    SettingsPillTone::Ok
                                                } else if mpv_initializing {
                                                    SettingsPillTone::Accent
                                                } else {
                                                    SettingsPillTone::Warn
                                                },
                                            )),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .flex_wrap()
                                            .gap(px(8.0))
                                            .child(
                                                seg_track_bar().children(
                                                    [
                                                        ("internal_mpv", "Internal (MPV)"),
                                                        ("external", "External Player"),
                                                    ]
                                                    .into_iter()
                                                    .map(|(key, lbl)| {
                                                        let on = s.preview_player == key;
                                                        seg_option(
                                                            SharedString::from(format!("st-prev-player-{key}")),
                                                            lbl,
                                                            on,
                                                            false,
                                                            self.app_listener_shell(cx, move |this, _, _, cx| {
                                                                this.settings.ui_settings.preview_player = key.to_string();
                                                                if key == "external" {
                                                                    this.stop_inline_preview();
                                                                }
                                                                this.persist_settings();
                                                                this.sync_inline_preview_for_selected(cx);
                                                                cx.notify();
                                                            }),
                                                        )
                                                    }),
                                                ),
                                            )
                                            .child(modal_btn(
                                                "btn-recheck-libmpv",
                                                "Recheck",
                                                false,
                                                self.app_listener_local(cx, |this, _, _, cx| {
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
                                                            app.notify_settings_view(cx);
                                                            cx.notify();
                                                        });
                                                    })
                                                    .detach();
                                                }),
                                            )),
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
                                        seg_track_bar().children([10u8, 11, 12, 13, 14].into_iter().map(|sz| {
                                            let on = s.table_font_size == sz;
                                            seg_option(
                                                SharedString::from(format!("st-tbl-fs-{sz}")),
                                                format!("{sz}px"),
                                                on,
                                                false,
                                                self.app_listener_shell(cx, move |this, _, _, cx| {
                                                    this.settings.ui_settings.table_font_size = sz;
                                                    this.persist_settings();
                                                    cx.notify();
                                                }),
                                            )
                                        })),
                                    ),
                            )
    }

    pub(super) fn render_status_bar_card(
        &self,
        app_entity: &Entity<MediaShackApp>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let s = app_entity.read(cx).settings.ui_settings.clone();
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
                            .child("Bottom Status Bar"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(Palette::muted())
                            .child("Configure footer visibility and live telemetry readouts."),
                    ),
            )
            .child(
                switch_row("st-show-status-bar", "Show bottom status bar", s.show_status_bar, true)
                    .on_click(self.app_listener_shell(cx, |this, _, _, cx| {
                        this.settings.ui_settings.show_status_bar =
                            !this.settings.ui_settings.show_status_bar;
                        this.persist_settings();
                        this.ensure_cpu_usage_poll_timer(cx);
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
            .child(div().h(px(1.0)).w_full().bg(Palette::border()))
            .child(
                switch_row("st-show-cpu-usage", "Show live CPU usage", s.show_cpu_usage, s.show_status_bar)
                    .when(s.show_status_bar, |d| {
                        d.on_click(self.app_listener_shell(cx, |this, _, _, cx| {
                            this.settings.ui_settings.show_cpu_usage =
                                !this.settings.ui_settings.show_cpu_usage;
                            this.persist_settings();
                            this.ensure_cpu_usage_poll_timer(cx);
                            cx.notify();
                        }))
                    })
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
                                    .child("Show live CPU usage"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child("Display whole-system CPU utilization (%) in the bottom status bar"),
                            ),
                    )
                    .child(render_toggle_pill(s.show_cpu_usage)),
            )
    }
}
