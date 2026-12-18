use super::SettingsView;
use crate::ui::components::toggles::switch_row;
use crate::ui::app_shell::MediaShackApp;
use crate::ui::components::{
    lucide_icon, modal_btn, modal_btn_when, render_toggle_pill, seg_option, seg_track_bar,
    settings_status_pill, SettingsPillTone,
};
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
                            .child(self.cache_encryption_row(app_entity, "privacy", cx))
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
                                switch_row("st-llm-toggle", "Local LLM Assistant", s.llm_enabled, true)
                                    .on_click(self.app_listener_local(cx, |this, _, _, _cx| {
                                        let next = !this.settings.ui_settings.llm_enabled;
                                        if !next {
                                            // Disable the saved configuration, not unsaved editor fields.
                                            let result = this.backend.llm_get_config().and_then(|mut cfg| {
                                                if !cfg.enabled { return Ok(()); }
                                                cfg.enabled = false;
                                                this.backend.llm_save_config(&cfg)
                                            });
                                            if let Err(error) = result {
                                                this.settings.set_error_banner(format!("Could not turn off the assistant: {error}"));
                                                return;
                                            }
                                        }
                                        // Enabling only opens the draft. Explicit Save activates it.
                                        this.settings.ui_settings.llm_enabled = next;
                                        if !next { this.persist_settings(); }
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
                                                        seg_track_bar().children(llm_providers.into_iter().map(|(k, lbl, ep)| {
                                                            let on = s.llm_provider == k;
                                                            seg_option(
                                                                SharedString::from(format!("st-llm-{k}")),
                                                                lbl,
                                                                on,
                                                                false,
                                                                self.app_listener_local(cx, move |this, _, _, _cx| {
                                                                    this.settings.ui_settings.llm_provider = k.to_string();
                                                                    this.settings.ui_settings.llm_endpoint = ep.to_string();
                                                                    this.persist_settings();
                                                                }),
                                                            )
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
                                                    .child("Changes take effect after saving."),
                                            )
                                            .child(modal_btn(
                                                "st-save-llm",
                                                "Save LLM Config",
                                                true,
                                                self.app_listener_local(cx, |this, _, _, cx| {
                                                    if !this.settings.ui_settings.llm_enabled { return; }
                                                    let ep = this.settings.llm_endpoint_input.read(cx).value().trim().to_string();
                                                    let mdl = this.settings.llm_model_input.read(cx).value().trim().to_string();
                                                    let key_raw = this.settings.llm_api_key_input.read(cx).value().trim().to_string();
                                                    let cfg = crate::intelligence::LlmConfig {
                                                        enabled: true,
                                                        provider: this.settings.ui_settings.llm_provider.clone(),
                                                        endpoint_url: ep,
                                                        model_name: mdl,
                                                        api_key: if key_raw.is_empty() { None } else { Some(key_raw) },
                                                    };
                                                    if let Err(error) = this.backend.llm_save_config(&cfg) {
                                                        if let Ok(saved) = this.backend.llm_get_config() {
                                                            this.settings.ui_settings.llm_enabled = saved.enabled;
                                                        }
                                                        this.settings.set_error_banner(format!("Could not save assistant settings: {error}"));
                                                        return;
                                                    }
                                                    this.settings.ui_settings.llm_endpoint = cfg.endpoint_url;
                                                    this.settings.ui_settings.llm_model = cfg.model_name;
                                                    this.persist_settings();
                                                }),
                                            )),
                                    ),
                            ))
    }

    pub(super) fn render_vision_face_card(
        &self,
        app_entity: &Entity<MediaShackApp>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (vision_engine, vision_downloading, vision_error, face_engine, face_downloading, face_error) = {
            let app = app_entity.read(cx);
            (
                app.settings.vision_engine.clone(),
                app.organize_ui.vision_downloading,
                app.organize_ui.vision_download_error.clone(),
                app.settings.face_engine.clone(),
                app.organize_ui.face_downloading,
                app.organize_ui.face_download_error.clone(),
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
                                let v_ok = vision_engine.as_ref().map(|v| v.active_engine == "rust_ai").unwrap_or(false);
                                let v_label = vision_engine
                                    .as_ref()
                                    .map(|v| v.active_engine_label.clone())
                                    .unwrap_or_else(|| "Checking…".to_string());
                                let v_dl = vision_downloading;
                                let vision_modes = [
                                    ("auto", "Auto"),
                                    ("rust_ai", "AI (SigLIP 2)"),
                                    ("fast_rust", "Classical"),
                                ];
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
                                                            .child("Vision Semantic Engine"),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(Palette::muted())
                                                            .child("Native Rust neural embeddings (SigLIP 2) or fast zero-download classical vectors"),
                                                    ),
                                            )
                                            .child(settings_status_pill(
                                                v_label,
                                                if v_ok { SettingsPillTone::Ok } else { SettingsPillTone::Neutral },
                                            )),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(8.0))
                                            .child(
                                                seg_track_bar().children(vision_modes.into_iter().map(|(m, lbl)| {
                                                    let on = v_mode == m;
                                                    seg_option(
                                                        SharedString::from(format!("st-vis-mode-{m}")),
                                                        lbl,
                                                        on,
                                                        false,
                                                        self.app_listener_local(cx, move |this, _, _, _cx| {
                                                            match this.backend.vision_set_engine_mode(m) {
                                                                Ok(st) => {
                                                                    this.settings.vision_engine = Some(st);
                                                                }
                                                                Err(e) => {
                                                                    this.settings.set_error_banner(e);
                                                                }
                                                            }
                                                        }),
                                                    )
                                                })),
                                            )
                                            .when(!v_ready && v_mode != "fast_rust", |row| {
                                                row.child(MediaShackApp::render_model_download_btn(
                                                    "st-vis-dl-models",
                                                    "vision",
                                                    v_dl,
                                                    true,
                                                    "Download Vision Model",
                                                    "Downloading SigLIP 2…",
                                                    self.app_listener_local(cx, |this, _, _, cx| {
                                                        if this.organize_ui.vision_downloading {
                                                            return;
                                                        }
                                                        this.organize_ui.vision_downloading = true;
                                                        this.organize_ui.vision_download_error = None;
                                                        this.start_model_download_poll_timer(cx);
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
                                                                    }
                                                                    Err(e) => {
                                                                        app.organize_ui.vision_download_error = Some(format!("Vision model download failed: {e}"));
                                                                    }
                                                                }
                                                                app.notify_settings_view(cx);
                                                                cx.notify();
                                                            });
                                                        })
                                                        .detach();
                                                    }),
                                                ))
                                            }),
                                    )
                            })
                            .when_some(vision_error, |card, err| {
                                card.child(div().text_xs().text_color(Palette::danger()).child(err))
                            })
                            .child(div().h(px(1.0)).w_full().bg(Palette::border()))
                            .child({
                                let f_mode = face_engine.as_ref().map(|f| f.mode.as_str()).unwrap_or("ai_fast");
                                let f_quality = f_mode == "ai_quality";
                                let f_selected_ready = face_engine.as_ref().map(|f| {
                                    if f_quality { f.quality_models_ready } else { f.fast_models_ready }
                                }).unwrap_or(false);
                                let f_ok = face_engine
                                    .as_ref()
                                    .map(|f| f.active_engine == "ai_fast" || f.active_engine == "ai_quality")
                                    .unwrap_or(false);
                                let f_label = face_engine
                                    .as_ref()
                                    .map(|f| f.active_engine_label.clone())
                                    .unwrap_or_else(|| "Checking…".to_string());
                                let f_dl = face_downloading;
                                let face_modes = [
                                    ("ai_fast", "Fast (YuNet + MobileFaceNet)"),
                                    ("ai_quality", "Best Quality (YuNet + ArcFace)"),
                                    ("classical", "Classical"),
                                ];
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
                                                            .child("Face Recognition Engine"),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(Palette::muted())
                                                            .child("Native Rust neural face networks (YuNet + MobileFaceNet / ArcFace) or classical heuristics"),
                                                    ),
                                            )
                                            .child(settings_status_pill(
                                                f_label,
                                                if f_ok { SettingsPillTone::Ok } else { SettingsPillTone::Neutral },
                                            )),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(8.0))
                                            .child(
                                                seg_track_bar().children(face_modes.into_iter().map(|(m, lbl)| {
                                                    let on = f_mode == m;
                                                    seg_option(
                                                        SharedString::from(format!("st-face-mode-{m}")),
                                                        lbl,
                                                        on,
                                                        false,
                                                        self.app_listener_local(cx, move |this, _, _, _cx| {
                                                            match this.backend.faces_set_engine_mode(m) {
                                                                Ok(st) => {
                                                                    this.settings.face_engine = Some(st);
                                                                }
                                                                Err(e) => {
                                                                    this.settings.set_error_banner(e);
                                                                }
                                                            }
                                                        }),
                                                    )
                                                })),
                                            )
                                            .when(!f_selected_ready && f_mode != "classical", |row| {
                                                let idle_lbl = if f_quality { "Download ArcFace Models" } else { "Download Fast Face Models" };
                                                let busy_lbl = if f_quality { "Downloading ArcFace…" } else { "Downloading MobileFaceNet…" };
                                                row.child(MediaShackApp::render_model_download_btn(
                                                    "st-face-dl-models",
                                                    "face",
                                                    f_dl,
                                                    true,
                                                    idle_lbl,
                                                    busy_lbl,
                                                    self.app_listener_local(cx, |this, _, _, cx| {
                                                        if this.organize_ui.face_downloading {
                                                            return;
                                                        }
                                                        this.organize_ui.face_downloading = true;
                                                        this.organize_ui.face_download_error = None;
                                                        this.start_model_download_poll_timer(cx);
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
                                                                    }
                                                                    Err(e) => {
                                                                        app.organize_ui.face_download_error = Some(format!("Face model download failed: {e}"));
                                                                    }
                                                                }
                                                                app.notify_settings_view(cx);
                                                                cx.notify();
                                                            });
                                                        })
                                                        .detach();
                                                    }),
                                                ))
                                            }),
                                    )
                            })
                            .when_some(face_error, |card, err| {
                                card.child(div().text_xs().text_color(Palette::danger()).child(err))
                            })
    }

    pub(super) fn render_ocr_review_card(
        &self,
        app_entity: &Entity<MediaShackApp>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let app = app_entity.read(cx);
        let aliases = app.settings.ui_settings.ocr_aliases.clone();
        let ocr_alias_from_input = app.settings.ocr_alias_from_input.clone();
        let ocr_alias_to_input = app.settings.ocr_alias_to_input.clone();
        let ocr_pending_count = app.settings.ocr_review.items.len();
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
                                    .child(modal_btn(
                                        "st-save-alias",
                                        "Save Alias",
                                        false,
                                        self.app_listener_local(cx, |this, _, window, cx| {
                                            let from = this.settings.ocr_alias_from_input.read(cx).value().trim().to_string();
                                            let to = this.settings.ocr_alias_to_input.read(cx).value().trim().to_string();
                                            if from.is_empty() || to.is_empty() {
                                                this.settings.set_error_banner("Enter both OCR alias and canonical creator.");
                                                return;
                                            }
                                            match this.backend.ocr_save_creator_alias(&from, &to) {
                                                Ok(_) => {
                                                    this.settings.ui_settings.ocr_aliases.push((from.clone(), to.clone()));
                                                    this.persist_settings();
                                                    this.settings.ocr_alias_from_input.update(cx, |s, cx| s.set_value("", window, cx));
                                                    this.settings.ocr_alias_to_input.update(cx, |s, cx| s.set_value("", window, cx));
                                                }
                                                Err(e) => {
                                                    this.settings.set_error_banner(format!("Failed to save OCR alias: {e}"));
                                                }
                                            }
                                        }),
                                    )),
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
                            .child(self.render_ocr_review_rows(app_entity, cx))
    }

    fn render_ocr_review_rows(
        &self,
        app_entity: &Entity<MediaShackApp>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        const PAGE_SIZE: usize = 50;
        let review = &app_entity.read(cx).settings.ocr_review;
        let pending = review.items.clone();
        let approve_rows = pending.clone();
        let reject_rows = pending.clone();
        let count = pending.len();
        let eligible = review.eligible_count;
        let page = review.page.min(count.saturating_sub(1) / PAGE_SIZE);
        let first = page * PAGE_SIZE;
        let last = (first + PAGE_SIZE).min(count);
        let busy = review.busy.then_some("Updating OCR review…");
        let progress = review.progress.clone();
        let can_stop = review.can_stop;
        let error = review.error.clone();
        let retry = error.is_some();
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(5.0))
                    .child(modal_btn_when(
                        "st-ocr-approve-all",
                        format!("Approve All Creator Tags ({eligible})"),
                        true,
                        busy.or((eligible == 0).then_some("No pending creator suggestions")),
                        self.app_listener_local(cx, move |app, _, _, cx| {
                            let ids = approve_rows
                                .iter()
                                .filter(|d| d.suggested_creator_tag.is_some())
                                .map(|d| d.id.clone())
                                .collect();
                            app.run_ocr_review(ids, true, true, cx);
                        }),
                    ))
                    .child(modal_btn_when(
                        "st-ocr-reject-all",
                        format!("Reject All ({count})"),
                        false,
                        busy.or((count == 0).then_some("No pending detections")),
                        self.app_listener_local(cx, move |app, _, _, cx| {
                            let ids = reject_rows.iter().map(|d| d.id.clone()).collect();
                            app.run_ocr_review(ids, false, false, cx);
                        }),
                    ))
                    .when(can_stop, |row| {
                        row.child(modal_btn(
                            "st-ocr-stop",
                            "Stop",
                            false,
                            self.app_listener_local(cx, |app, _, _, _| {
                                app.settings.ocr_review.stop = true;
                                app.settings.ocr_review.can_stop = false;
                                app.settings.ocr_review.progress = Some("Stopping…".into());
                            }),
                        ))
                    })
                    .when(!can_stop, |row| {
                        row.child(modal_btn_when(
                            "st-ocr-refresh",
                            if retry {
                                "Retry OCR review"
                            } else {
                                "Refresh OCR review"
                            },
                            false,
                            busy,
                            self.app_listener_local(cx, |app, _, _, cx| {
                                app.run_ocr_review(Vec::new(), false, false, cx);
                            }),
                        ))
                    })
                    .when_some(progress, |row, message| {
                        row.child(div().text_xs().text_color(Palette::muted()).child(message))
                    }),
            )
            .when_some(error, |el, err| {
                el.child(div().text_xs().text_color(Palette::danger()).child(err))
            })
            .when(count > PAGE_SIZE, |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(modal_btn_when(
                            "st-ocr-prev",
                            "Prev",
                            false,
                            (first == 0).then_some("First page"),
                            self.app_listener_local(cx, move |app, _, _, _| {
                                app.settings.ocr_review.page = page.saturating_sub(1);
                            }),
                        ))
                        .child(
                            div()
                                .text_xs()
                                .text_color(Palette::muted())
                                .child(format!("{}–{last} / {count}", first + 1)),
                        )
                        .child(modal_btn_when(
                            "st-ocr-next",
                            "Next",
                            false,
                            (last == count).then_some("Last page"),
                            self.app_listener_local(cx, move |app, _, _, _| {
                                app.settings.ocr_review.page = page + 1;
                            }),
                        )),
                )
            })
            .when(count > 0, |el| {
                el.child(
                    div()
                        .id("st-ocr-pending-scroll")
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .max_h(px(250.0))
                        .children(pending[first..last].iter().map(|det| {
                            let approve_id = det.id.clone();
                            let reject_id = det.id.clone();
                            let creator = det.suggested_creator_tag.is_some();
                            let display = det
                                .suggested_creator_tag
                                .as_deref()
                                .unwrap_or(&det.normalized_text);
                            let file = std::path::Path::new(&det.path)
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or(&det.path);
                            div()
                                .id(SharedString::from(format!("st-ocr-det-{}", det.id)))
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
                                        .min_w_0()
                                        .flex_1()
                                        .overflow_hidden()
                                        .child(div().truncate().text_color(Palette::text()).child(
                                            format!("{display} ({:.0}%)", det.confidence * 100.0),
                                        ))
                                        .child(
                                            div()
                                                .truncate()
                                                .text_color(Palette::muted())
                                                .child(format!("{} · {file}", det.classification)),
                                        ),
                                )
                                .child(modal_btn_when(
                                    SharedString::from(format!("st-ocr-app-{}", det.id)),
                                    if creator { "Approve" } else { "Approve Text" },
                                    false,
                                    busy,
                                    self.app_listener_local(cx, move |app, _, _, cx| {
                                        app.run_ocr_review(
                                            vec![approve_id.clone()],
                                            true,
                                            creator,
                                            cx,
                                        );
                                    }),
                                ))
                                .child(modal_btn_when(
                                    SharedString::from(format!("st-ocr-rej-{}", det.id)),
                                    "Reject",
                                    false,
                                    busy,
                                    self.app_listener_local(cx, move |app, _, _, cx| {
                                        app.run_ocr_review(
                                            vec![reject_id.clone()],
                                            false,
                                            false,
                                            cx,
                                        );
                                    }),
                                ))
                        }))
                        .overflow_y_scrollbar(),
                )
            })
    }
}

impl MediaShackApp {
    pub(in crate::ui) fn open_settings_and_refresh_review(&mut self, cx: &mut Context<Self>) {
        self.settings.settings_open = true;
        if !media_shack_core::ui_test_window::is_active() {
            self.run_ocr_review(Vec::new(), false, false, cx);
        }
    }

    fn run_ocr_review(
        &mut self,
        ids: Vec<String>,
        approve: bool,
        creator: bool,
        cx: &mut Context<Self>,
    ) {
        const BATCH: usize = 100;
        let review = &mut self.settings.ocr_review;
        if review.busy {
            return;
        }
        let total = ids.len();
        review.busy = true;
        review.can_stop = total > BATCH;
        review.stop = false;
        review.progress = (total != 0).then(|| format!("0 / {total}"));
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let mut saved = 0;
            let mut failure = None;
            let mut stopped = false;
            let mut committed = std::collections::HashSet::new();
            for (index, batch) in ids.chunks(BATCH).enumerate() {
                let go = this.update(cx, |app, cx| {
                    let review = &mut app.settings.ocr_review;
                    review.can_stop = !review.stop && (index + 1) * BATCH < total;
                    let go = !review.stop;
                    app.notify_settings_view(cx);
                    go
                });
                match go {
                    Err(_) => return,
                    Ok(false) => {
                        stopped = true;
                        break;
                    }
                    Ok(true) => {}
                }
                let worker = backend.clone();
                let slice = batch.to_vec();
                let receipt = cx
                    .background_executor()
                    .spawn(async move {
                        worker.ocr_review_batch(&slice, approve, creator.then_some("creator"))
                    })
                    .await;
                match receipt {
                    Ok(count) => {
                        saved += count;
                        if count == batch.len() {
                            committed.extend(batch.iter().cloned());
                        }
                    }
                    Err(e) => {
                        failure = Some(e);
                        break;
                    }
                }
                if this
                    .update(cx, |app, cx| {
                        let review = &mut app.settings.ocr_review;
                        if !review.stop {
                            review.progress = Some(format!("{saved} / {total}"));
                        }
                        app.notify_settings_view(cx);
                    })
                    .is_err()
                {
                    return;
                }
            }
            let rows = cx
                .background_executor()
                .spawn(async move { backend.ocr_list_detections(Some("pending")) })
                .await;
            let _ = this.update(cx, |app, cx| {
                let review = &mut app.settings.ocr_review;
                review.progress = None;
                review.can_stop = false;
                review.busy = false;
                match rows {
                    Ok(items) => {
                        review.items = std::sync::Arc::new(items);
                        review.error = None;
                    }
                    Err(err) => {
                        // Keep ambiguous receipts visible until refresh is successful.
                        std::sync::Arc::make_mut(&mut review.items)
                            .retain(|d| !committed.contains(&d.id));
                        review.error = Some(format!("Could not refresh OCR review: {err}"));
                    }
                }
                review.eligible_count = review
                    .items
                    .iter()
                    .filter(|d| d.suggested_creator_tag.is_some())
                    .count();
                if total > 0 {
                    let verb = if approve { "Approved" } else { "Rejected" };
                    let outcome = format!("{verb} {saved} of {total} OCR detections.");
                    if let Some(err) = failure {
                        app.settings.set_error_banner(format!("{outcome} {err}"));
                    } else if stopped {
                        app.settings.set_banner(format!("Stopped. {outcome}"));
                    } else if saved != total {
                        app.settings
                            .set_error_banner(format!("{outcome} Review the remaining items."));
                    } else if total > 1 || review.error.is_some() {
                        app.settings.set_banner(outcome);
                    }
                }
                app.notify_settings_view(cx);
            });
        })
        .detach();
    }
}
