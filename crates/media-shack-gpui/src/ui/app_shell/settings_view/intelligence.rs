use super::SettingsView;
use crate::ui::app_shell::MediaShackApp;
use crate::ui::components::{lucide_icon, modal_btn, render_toggle_pill};
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{Sizable, Size as ComponentSize};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

impl SettingsView {
    pub(super) fn render_privacy_llm_card(
        &self,
        app_entity: &Entity<MediaShackApp>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (s, llm_endpoint_input, llm_model_input, llm_api_key_input) = {
            let app = app_entity.read(cx);
            (
                app.settings.ui_settings.clone(),
                app.settings.llm_endpoint_input.clone(),
                app.settings.llm_model_input.clone(),
                app.settings.llm_api_key_input.clone(),
            )
        };
        let llm_providers = [
            ("ollama", "Ollama", "http://localhost:11434"),
            ("lm_studio", "LM Studio", "http://localhost:1234/v1"),
            (
                "openai_compat",
                "OpenAI-Compat",
                "https://api.openai.com/v1",
            ),
        ];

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
                                    .on_click(self.app_listener_local(cx, |this, _, _, cx| {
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
                                    .on_click(self.app_listener_local(cx, |this, _, _, cx| {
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
                                                                    .on_click(self.app_listener_local(cx, move |this, _, _, _cx| {
                                                                        this.settings.ui_settings.llm_provider = k.to_string();
                                                                        this.settings.ui_settings.llm_endpoint = ep.to_string();
                                                                        this.persist_settings();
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
                                                    .child(Input::new(&llm_endpoint_input).with_size(ComponentSize::XSmall)),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .w(px(160.0))
                                                    .gap(px(4.0))
                                                    .child(div().text_xs().text_color(Palette::muted()).child("Model"))
                                                    .child(Input::new(&llm_model_input).with_size(ComponentSize::XSmall)),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .w(px(150.0))
                                                    .gap(px(4.0))
                                                    .child(div().text_xs().text_color(Palette::muted()).child("API Key"))
                                                    .child(Input::new(&llm_api_key_input).with_size(ComponentSize::XSmall)),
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
                                                    .on_click(self.app_listener_local(cx, |this, _, _, cx| {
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
                                                                    }))
                                                    .child("Save LLM Config"),
                                            ),
                                    ),
                            ))
    }

    pub(super) fn render_vision_face_card(
        &self,
        app_entity: &Entity<MediaShackApp>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (vision_engine, vision_downloading, face_engine, face_downloading) = {
            let app = app_entity.read(cx);
            (
                app.settings.vision_engine.clone(),
                app.organize_ui.vision_downloading,
                app.settings.face_engine.clone(),
                app.organize_ui.face_downloading,
            )
        };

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
                                let v_mode = vision_engine.as_ref().map(|v| v.mode.as_str()).unwrap_or("auto");
                                let v_ready = vision_engine.as_ref().map(|v| v.rust_model_ready).unwrap_or(false);
                                let v_dl = vision_downloading;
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
                                                    .on_click(self.app_listener_local(cx, move |this, _, _, _cx| {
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
                                                    }))
                                                    .child(lbl)
                                            }))
                                            .when(!v_ready && v_mode != "fast_rust", |row| {
                                                row.child(MediaShackApp::render_model_download_btn(
                                                    "st-vis-dl-models",
                                                    "vision",
                                                    v_dl,
                                                    "Download Vision Model",
                                                    "Downloading SigLIP 2…",
                                                    self.app_listener_local(cx, |this, _, _, cx| {
                                                        if this.organize_ui.vision_downloading {
                                                            return;
                                                        }
                                                        this.organize_ui.vision_downloading = true;
                                                        this.settings.settings_banner_is_error = false;
                                                        this.settings.settings_banner = Some("Downloading SigLIP 2 vision model…".to_string());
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
                                                                app.notify_settings_view(cx);
                                                            });
                                                        })
                                                        .detach();
                                                    }),
                                                ))
                                            }),
                                    )
                            })
                            .child({
                                let f_mode = face_engine.as_ref().map(|f| f.mode.as_str()).unwrap_or("ai_fast");
                                let f_quality = f_mode == "ai_quality";
                                let f_selected_ready = face_engine.as_ref().map(|f| {
                                    if f_quality { f.quality_models_ready } else { f.fast_models_ready }
                                }).unwrap_or(false);
                                let f_dl = face_downloading;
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
                                                    .on_click(self.app_listener_local(cx, move |this, _, _, _cx| {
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
                                                    }))
                                                    .child(lbl)
                                            }))
                                            .when(!f_selected_ready && f_mode != "classical", |row| {
                                                let idle_lbl = if f_quality { "Download ArcFace Models" } else { "Download Fast Face Models" };
                                                let busy_lbl = if f_quality { "Downloading ArcFace…" } else { "Downloading MobileFaceNet…" };
                                                row.child(MediaShackApp::render_model_download_btn(
                                                    "st-face-dl-models",
                                                    "face",
                                                    f_dl,
                                                    idle_lbl,
                                                    busy_lbl,
                                                    self.app_listener_local(cx, |this, _, _, cx| {
                                                        if this.organize_ui.face_downloading {
                                                            return;
                                                        }
                                                        this.organize_ui.face_downloading = true;
                                                        this.settings.settings_banner_is_error = false;
                                                        this.settings.settings_banner = Some("Downloading face recognition models…".to_string());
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
                                                                app.notify_settings_view(cx);
                                                            });
                                                        })
                                                        .detach();
                                                    }),
                                                ))
                                            }),
                                    )
                            })
    }

    pub(super) fn render_ocr_review_card(
        &self,
        app_entity: &Entity<MediaShackApp>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (
            aliases,
            ocr_pending_count,
            ocr_alias_from_input,
            ocr_alias_to_input,
            pending_detections,
        ) = {
            let app = app_entity.read(cx);
            (
                app.settings.ui_settings.ocr_aliases.clone(),
                app.settings.ocr_pending_count,
                app.settings.ocr_alias_from_input.clone(),
                app.settings.ocr_alias_to_input.clone(),
                app.backend
                    .ocr_list_detections(Some("pending"))
                    .unwrap_or_default(),
            )
        };
        let alias_count = aliases.len();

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
                                                            .child(format!("{} pending", ocr_pending_count)),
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
                                    .child(div().flex_1().child(Input::new(&ocr_alias_from_input).with_size(ComponentSize::XSmall)))
                                    .child(div().text_xs().text_color(Palette::muted()).child("→"))
                                    .child(div().flex_1().child(Input::new(&ocr_alias_to_input).with_size(ComponentSize::XSmall)))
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
                                            .on_click(self.app_listener_local(cx, |this, _, window, cx| {
                                                let from = this.settings.ocr_alias_from_input.read(cx).value().trim().to_string();
                                                let to = this.settings.ocr_alias_to_input.read(cx).value().trim().to_string();
                                                if from.is_empty() || to.is_empty() {
                                                    this.settings.settings_banner_is_error = true;
                                                    this.settings.settings_banner = Some("Enter both OCR alias and canonical creator.".to_string());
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
                                                .on_click(self.app_listener_local(cx, move |this, _, _, _cx| {
                                                    if i < this.settings.ui_settings.ocr_aliases.len() {
                                                        this.settings.ui_settings.ocr_aliases.remove(i);
                                                        this.persist_settings();
                                                            }
                                                }))
                                                .child(format!("{from} → {to}"))
                                                .child(lucide_icon(IconName::X, 10.5, Palette::accent_text()))
                                        })),
                                )
                            })
                            .child({
                                let pending = pending_detections;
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
                                                            self.app_listener_local(cx, move |this, _, _, _cx| {
                                                                if let Ok(n) = this.backend.ocr_review_batch(&ids_app, true, Some("creator")) {
                                                                    this.settings.settings_banner = Some(format!("Approved {n} OCR detection(s)."));
                                                                }
                                                                            }),
                                                        ))
                                                        .child(modal_btn(
                                                            "st-ocr-reject-all",
                                                            "Reject All",
                                                            false,
                                                            self.app_listener_local(cx, move |this, _, _, _cx| {
                                                                if let Ok(n) = this.backend.ocr_review_batch(&ids_rej, false, None) {
                                                                    this.settings.settings_banner = Some(format!("Rejected {n} OCR detection(s)."));
                                                                }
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
                                                                    self.app_listener_local(cx, move |this, _, _, _cx| {
                                                                        if let Ok(n) = this.backend.ocr_review_batch(std::slice::from_ref(&did_app), true, Some("creator")) {
                                                                            this.settings.settings_banner = Some(format!("Approved {n} OCR detection."));
                                                                            this.settings.ocr_pending_count = this.backend.ocr_list_detections(Some("pending")).map(|v| v.len()).unwrap_or(0);
                                                                        }
                                                                                            }),
                                                                ))
                                                                .child(modal_btn(
                                                                    SharedString::from(format!("st-ocr-rej-{di}")),
                                                                    "Reject",
                                                                    false,
                                                                    self.app_listener_local(cx, move |this, _, _, _cx| {
                                                                        if let Ok(n) = this.backend.ocr_review_batch(std::slice::from_ref(&did_rej), false, None) {
                                                                            this.settings.settings_banner = Some(format!("Rejected {n} OCR detection."));
                                                                            this.settings.ocr_pending_count = this.backend.ocr_list_detections(Some("pending")).map(|v| v.len()).unwrap_or(0);
                                                                        }
                                                                                            }),
                                                                )),
                                                        )
                                                }))
                                                .overflow_y_scrollbar(),
                                        )
                                    })
                            })
    }
}
