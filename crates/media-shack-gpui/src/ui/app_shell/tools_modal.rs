use gpui_kit::component::scroll::ScrollableElement;
use super::MediaShackApp;
use crate::ui::components::*;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

impl MediaShackApp {
    pub(in crate::ui) fn start_resource_download(
        &mut self,
        resource_id: &'static str,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        if self.settings.resource_downloading.is_some() {
            return;
        }
        self.settings.resource_downloading = Some(resource_id.to_string());
        self.settings.resource_download_error = None;
        self.start_model_download_poll_timer(cx);
        self.notify_settings_view(cx);
        cx.notify();

        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { backend.download_resource(resource_id, force) })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.settings.resource_downloading = None;
                match res {
                    Ok(out) => {
                        app.settings.optional_tools = out.optional_tools;
                        if !out.failed.is_empty() {
                            let errs = out
                                .failed
                                .iter()
                                .map(|f| format!("{}: {}", f.id, f.error))
                                .collect::<Vec<_>>()
                                .join("; ");
                            app.settings.resource_download_error = Some(errs);
                        } else if force && !out.downloaded.is_empty() {
                            app.settings.set_banner(format!(
                                "Downloaded and verified: {}",
                                out.downloaded.join(", ")
                            ));
                        } else if out.downloaded.is_empty() {
                            app.settings
                                .set_banner("Requested resources are already installed.");
                        }
                        if let Ok(st) = app.backend.get_ocr_engine_status() {
                            app.settings.ocr_engine = Some(st);
                        }
                        if let Ok(st) = app.backend.vision_get_engine_status() {
                            app.settings.vision_engine = Some(st);
                        }
                        if let Ok(st) = app.backend.faces_get_engine_status() {
                            app.settings.face_engine = Some(st);
                        }
                        app.reload_meta_only(cx);
                    }
                    Err(e) => {
                        app.settings.resource_download_error = Some(e);
                    }
                }
                app.notify_settings_view(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::ui) fn render_locate_tool_btn(
        id: &'static str,
        label: &'static str,
        is_ffmpeg: bool,
        set_banner: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let prompt_title = if is_ffmpeg {
            "Select ffmpeg Executable"
        } else {
            "Select ffprobe Executable"
        };
        let tool_name = if is_ffmpeg { "FFmpeg" } else { "ffprobe" };
        modal_btn(
            id,
            label,
            false,
            cx.listener(move |this, _, _, cx| {
                if this.block_test_file_access(cx) {
                    return;
                }
                let rx = cx.prompt_for_paths(PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some(prompt_title.into()),
                });
                cx.spawn(async move |this, cx| {
                    let Ok(Ok(Some(paths))) = rx.await else {
                        return;
                    };
                    let Some(p) = paths.first() else {
                        return;
                    };
                    let s = p.to_string_lossy().to_string();
                    let _ = this.update(cx, |app, cx| {
                        let res = if is_ffmpeg {
                            app.backend.locate_ffmpeg_tools(Some(&s), None, None)
                        } else {
                            app.backend.locate_ffmpeg_tools(None, Some(&s), None)
                        };
                        match res {
                            Ok(ts) => {
                                if set_banner {
                                    if ts.discovered {
                                        app.settings
                                            .set_banner(format!("Configured {tool_name}: {s}"));
                                    } else {
                                        app.settings.set_error_banner(
                                            ts.error.unwrap_or_else(|| {
                                                format!("{tool_name} check failed")
                                            }),
                                        );
                                    }
                                }
                                app.reload_meta_only(cx);
                            }
                            Err(err) => {
                                if set_banner {
                                    app.settings.set_error_banner(err);
                                } else {
                                    app.set_error(err);
                                }
                            }
                        }
                        app.notify_settings_view(cx);
                        cx.notify();
                    });
                })
                .detach();
            }),
        )
        .into_any_element()
    }

    pub(in crate::ui) fn render_tools_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tools = self.meta.as_ref().map(|s| s.tools.clone());
        let tools_ok = tools.as_ref().map(|t| t.discovered).unwrap_or(false);
        let caps = tools.as_ref().and_then(|t| t.capabilities.clone());
        let err_msg = tools
            .as_ref()
            .and_then(|t| t.error.clone())
            .unwrap_or_else(|| "Not found".to_string());
        let repair_hint = tools
            .as_ref()
            .and_then(|t| t.repair_hint.clone())
            .unwrap_or_default();

        modal_backdrop(
            "tools-modal-backdrop",
            cx.listener(|this, _, _, cx| {
                this.settings.tools_modal_open = false;
                cx.notify();
            }),
            div()
                .id("tools-modal-dialog")
                .w(px(560.0))
                .max_w(relative(0.92))
                .max_h(px(620.0))
                .flex()
                .flex_col()
                .rounded(px(12.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::border_strong())
                .shadow_2xl()
                .overflow_hidden()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .px(px(16.0))
                        .py(px(12.0))
                        .border_b_1()
                        .border_color(Palette::border())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(div().w(px(8.0)).h(px(8.0)).rounded_full().bg(if tools_ok {
                                    Palette::ok()
                                } else {
                                    Palette::danger()
                                }))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::text())
                                        .child("FFmpeg & ffprobe Tools"),
                                ),
                        )
                        .child(
                            div()
                                .id("btn-tools-modal-close")
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(26.0))
                                .h(px(26.0))
                                .rounded(px(6.0))
                                .cursor_pointer()
                                .hover(|s| s.bg(Palette::hover_bg()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings.tools_modal_open = false;
                                    cx.notify();
                                }))
                                .child(lucide_icon(IconName::X, 14.0, Palette::muted())),
                        ),
                )
                .child(
                    div()
                        .id("tools-modal-body")
                        .flex()
                        .flex_col()
                        .gap(px(12.0))
                        .p(px(16.0))
                        .max_h(px(460.0))
                        .when_some(caps.clone(), |el, c| {
                            let encoders = if c.available_codecs.is_empty() {
                                "None (Remux only)".to_string()
                            } else {
                                c.available_codecs
                                    .iter()
                                    .map(|codec| format!("{codec:?}").to_ascii_uppercase())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            };
                            let cap_flags = [
                                ("libx265", c.has_libx265),
                                ("libsvtav1", c.has_libsvtav1),
                                ("AAC", c.has_aac),
                                ("Matroska", c.has_matroska),
                                ("MP4", c.has_mp4),
                                ("mov_text", c.has_mov_text),
                            ];
                            el.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.0))
                                    .p(px(10.0))
                                    .rounded(px(8.0))
                                    .bg(Palette::surface_elevated())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::text())
                                            .child("ffmpeg"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Palette::text())
                                            .child(c.ffmpeg_path.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(Palette::muted())
                                            .child(c.ffmpeg_version.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.0))
                                    .p(px(10.0))
                                    .rounded(px(8.0))
                                    .bg(Palette::surface_elevated())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::text())
                                            .child("ffprobe"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Palette::text())
                                            .child(c.ffprobe_path.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(Palette::muted())
                                            .child(c.ffprobe_version.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.0))
                                    .p(px(10.0))
                                    .rounded(px(8.0))
                                    .bg(Palette::surface_elevated())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .text_xs()
                                            .child(
                                                div()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(Palette::text())
                                                    .child("Available encoders:"),
                                            )
                                            .child(
                                                div()
                                                    .text_color(Palette::accent_text())
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .child(encoders),
                                            ),
                                    )
                                    .child(div().flex().flex_wrap().gap(px(6.0)).children(
                                        cap_flags.into_iter().map(|(label, ok)| {
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(4.0))
                                                .px(px(7.0))
                                                .py(px(2.0))
                                                .rounded_full()
                                                .border_1()
                                                .border_color(if ok {
                                                    Palette::ok()
                                                } else {
                                                    Palette::border()
                                                })
                                                .bg(Palette::canvas())
                                                .text_size(px(11.0))
                                                .text_color(if ok {
                                                    Palette::text()
                                                } else {
                                                    Palette::muted()
                                                })
                                                .child(
                                                    div().w(px(5.0)).h(px(5.0)).rounded_full().bg(
                                                        if ok {
                                                            Palette::ok()
                                                        } else {
                                                            Palette::muted()
                                                        },
                                                    ),
                                                )
                                                .child(label)
                                        }),
                                    )),
                            )
                            .when(!c.smoke_tests.is_empty(), |el2| {
                                el2.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.0))
                                        .p(px(10.0))
                                        .rounded(px(8.0))
                                        .bg(Palette::surface_elevated())
                                        .border_1()
                                        .border_color(Palette::border())
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::text())
                                                .child("Verification checks"),
                                        )
                                        .children(c.smoke_tests.iter().map(|st| {
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(8.0))
                                                .text_size(px(11.0))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(6.0))
                                                        .text_color(Palette::text())
                                                        .child(
                                                            div()
                                                                .w(px(6.0))
                                                                .h(px(6.0))
                                                                .rounded_full()
                                                                .bg(if st.passed {
                                                                    Palette::ok()
                                                                } else {
                                                                    Palette::danger()
                                                                }),
                                                        )
                                                        .child(st.name.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .text_color(Palette::muted())
                                                        .truncate()
                                                        .child(st.details.clone()),
                                                )
                                        })),
                                )
                            })
                        })
                        .when(caps.is_none(), |el| {
                            el.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.0))
                                    .p(px(12.0))
                                    .rounded(px(8.0))
                                    .bg(Palette::danger_soft())
                                    .border_1()
                                    .border_color(Palette::danger())
                                    .text_xs()
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::danger())
                                            .child(format!("Status: {err_msg}")),
                                    )
                                    .when(!repair_hint.is_empty(), |el2| {
                                        el2.child(
                                            div()
                                                .text_color(Palette::text())
                                                .child(repair_hint.clone()),
                                        )
                                    }),
                            )
                        })
                        .when_some(self.settings.resource_download_error.clone(), |el, err| {
                            el.child(div().text_xs().text_color(Palette::danger()).child(err))
                        })
                        .overflow_y_scrollbar(),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .flex_wrap()
                        .gap(px(8.0))
                        .px(px(16.0))
                        .py(px(12.0))
                        .border_t_1()
                        .border_color(Palette::border())
                        .child({
                            let busy = self.settings.resource_downloading.as_deref() == Some("ffmpeg")
                                || self.settings.resource_downloading.as_deref() == Some("all_missing");
                            let idle = if tools_ok {
                                "Reinstall FFmpeg"
                            } else {
                                "Download FFmpeg & ffprobe"
                            };
                            Self::render_model_download_btn(
                                "btn-tools-download-ffmpeg",
                                "ffmpeg",
                                busy,
                                !tools_ok,
                                idle,
                                "Downloading FFmpeg…",
                                cx.listener(move |this, _, _, cx| {
                                    this.start_resource_download("ffmpeg", tools_ok, cx);
                                }),
                            )
                        })
                        .child(Self::render_locate_tool_btn(
                            "btn-tools-select-ffmpeg",
                            "Select ffmpeg…",
                            true,
                            false,
                            cx,
                        ))
                        .child(Self::render_locate_tool_btn(
                            "btn-tools-select-ffprobe",
                            "Select ffprobe…",
                            false,
                            false,
                            cx,
                        ))
                        .child(modal_btn(
                            "btn-tools-select-dir",
                            "Select tools folder…",
                            false,
                            cx.listener(|this, _, _, cx| {
                                if this.block_test_file_access(cx) {
                                    return;
                                }
                                let rx = cx.prompt_for_paths(PathPromptOptions {
                                    files: false,
                                    directories: true,
                                    multiple: false,
                                    prompt: Some("Select FFmpeg Tools Folder".into()),
                                });
                                cx.spawn(async move |this, cx| {
                                    let Ok(Ok(Some(paths))) = rx.await else {
                                        return;
                                    };
                                    let Some(p) = paths.first() else {
                                        return;
                                    };
                                    let dir = p.to_string_lossy().to_string();
                                    let _ = this.update(cx, |app, cx| {
                                        match app.backend.locate_ffmpeg_tools(
                                            None,
                                            None,
                                            Some(&dir),
                                        ) {
                                            Ok(_) => app.reload_meta_only(cx),
                                            Err(err) => app.set_error(err),
                                        }
                                        cx.notify();
                                    });
                                })
                                .detach();
                            }),
                        ))
                        .child(modal_btn(
                            "btn-tools-use-system",
                            "Use System / Auto",
                            false,
                            cx.listener(|this, _, _, cx| {
                                match this.backend.reset_ffmpeg_tools_to_auto() {
                                    Ok(_) => this.reload_meta_only(cx),
                                    Err(err) => this.set_error(err),
                                }
                                cx.notify();
                            }),
                        ))
                        .child(modal_btn(
                            "btn-tools-recheck",
                            "Recheck",
                            false,
                            cx.listener(|this, _, _, cx| {
                                this.backend.recheck_tools();
                                this.reload_meta_only(cx);
                            }),
                        ))
                        .child(modal_btn(
                            "btn-tools-done",
                            "Done",
                            tools_ok,
                            cx.listener(|this, _, _, cx| {
                                this.settings.tools_modal_open = false;
                                cx.notify();
                            }),
                        )),
                ),
        )
    }
}
