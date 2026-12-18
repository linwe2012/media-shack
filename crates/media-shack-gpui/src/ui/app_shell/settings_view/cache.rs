use super::SettingsView;
use crate::ui::app_shell::helpers::{format_bytes, format_thousands};
use crate::ui::app_shell::MediaShackApp;
use crate::ui::components::toggles::switch_row;
use crate::ui::components::{
    lucide_icon, modal_btn, render_toggle_pill, CTRL_H_MD, CTRL_H_SM, CTRL_RADIUS_MD,
    CTRL_RADIUS_SM,
};
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

impl MediaShackApp {
    fn change_preview_encryption(&mut self, next: bool, retry: bool, from_privacy: bool, cx: &mut Context<Self>) {
        let Some(overview) = &self.settings.cache_overview else { return; };
        let enabled = overview.preferences.encrypt_image_caches;
        let tasks = &mut self.tasks_ui;
        if self.settings.cache_busy || tasks.conversion_busy() || !tasks.loaded || tasks.refresh_failed
            || (next == enabled) != retry || (retry && !tasks.preview_conversion().is_some_and(|t| {
                matches!(t.state.as_str(), "failed" | "interrupted" | "canceled")
                    && t.preview_direction() == Some(enabled)
            }))
        {
            return;
        }
        tasks.encryption_saving = true;
        tasks.encryption_from_privacy = from_privacy;
        tasks.encryption_error = None;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let (result, reloaded) = cx.background_executor().spawn(async move {
                let result = backend.set_cache_encryption(next);
                // A worker-launch failure can follow a committed preference.
                let reloaded = if result.is_err() { backend.get_cache_overview().ok() } else { None };
                (result, reloaded)
            }).await;
            let _ = this.update(cx, |app, cx| {
                app.tasks_ui.encryption_saving = false;
                app.tasks_ui.checking_conversion = true;
                match result {
                    Ok(prefs) => {
                        if let Some(overview) = app.settings.cache_overview.as_mut() {
                            overview.preferences = prefs;
                        }
                    }
                    Err(err) => {
                        if let Some(overview) = reloaded { app.settings.cache_overview = Some(overview); }
                        app.tasks_ui.encryption_error = Some(err);
                    }
                }
                app.refresh_background_tasks(cx);
                app.notify_settings_view(cx);
                cx.notify();
            });
        }).detach();
    }
}

impl SettingsView {
    pub(super) fn cache_encryption_row(
        &self,
        app_entity: &Entity<MediaShackApp>,
        place: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let app = app_entity.read(cx);
        let tasks = &app.tasks_ui;
        let ready = app.settings.cache_overview.is_some() && tasks.loaded;
        let enabled = app.settings.cache_overview.as_ref()
            .is_some_and(|overview| overview.preferences.encrypt_image_caches);
        let can_change = ready && !app.settings.cache_busy && !tasks.refresh_failed && !tasks.conversion_busy();
        let task = tasks.preview_conversion();
        let retry = task.filter(|t| matches!(t.state.as_str(), "failed" | "interrupted" | "canceled"))
            .filter(|t| t.preview_direction() == Some(enabled));
        let (error, detail) = if let Some(err) = &tasks.encryption_error {
            (true, err.clone())
        } else if tasks.refresh_failed {
            (true, "Could not refresh progress. Retrying…".to_string())
        } else if !ready {
            (false, "Loading preview settings…".to_string())
        } else if tasks.encryption_saving || tasks.checking_conversion {
            (false, "Checking preview cache…".to_string())
        } else if let Some(t) = retry {
            (true, t.error_message.clone().unwrap_or_else(|| "Some existing previews may still use the previous setting.".into()))
        } else if let Some(t) = task.filter(|t| t.is_active()) {
            let stage = match t.state.as_str() {
                "queued" => "Queued", "paused" => "Paused",
                _ => t.throughput_label.as_deref().unwrap_or("Starting…"),
            };
            (false, format!("{} · {stage}", t.display_name()))
        } else {
            (false, String::new())
        };
        let can_retry = retry.is_some() && can_change;
        // The two switches share a setting on one page. Only the originating
        // row should present progress, errors or a recovery action.
        let privacy = place == "privacy";
        let show_detail = !detail.is_empty() && privacy == tasks.encryption_from_privacy;
        let id = if place == "privacy" { "st-privacy-encrypt-images" } else { "st-cache-encrypt-images" };
        div().flex().flex_col().gap(px(4.)).py(px(7.)).child(
            switch_row(id, "Encrypt preview cache", enabled, can_change)
                .when(can_change, |row| row.on_click(self.app_listener_shell(cx, move |app, _, _, cx| {
                    app.change_preview_encryption(!enabled, false, privacy, cx);
                })))
                .child(div().flex().flex_col().flex_1().min_w_0().gap(px(2.)).text_xs()
                    .child("Encrypt preview cache")
                    .when(!privacy, |el| el.child(div().text_color(Palette::muted())
                        .child("Protect saved thumbnails, storyboards, analysis frames and 480p preview clips on this device."))))
                .when(ready, |row| row.child(render_toggle_pill(enabled))),
        ).when(show_detail, |row| row.child(
            div().debug_selector(|| if privacy { "privacy-conversion-status".into() } else { "cache-conversion-status".into() })
                .flex().items_center().gap(px(6.)).text_xs()
                .child(div().flex_1().min_w_0().text_color(if error { Palette::danger() } else { Palette::muted() }).child(detail))
                .when(can_retry, |el| el.child(modal_btn(
                    if place == "privacy" { "privacy-retry-preview-cache" } else { "cache-retry-preview-cache" },
                    "Retry", false,
                    self.app_listener_shell(cx, move |app, _, _, cx| app.change_preview_encryption(enabled, true, privacy, cx)),
                ))),
        ))
    }

    pub(super) fn render_cache_card(
        &self,
        app_entity: &Entity<MediaShackApp>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let conversion_busy = app_entity.read(cx).tasks_ui.conversion_busy();
        let (cache_overview, cache_busy, cached_tabs, cached_rows, est_ram_mb) = {
            let app = app_entity.read(cx);
            let cached_tabs = app.tab_rows_cache.len();
            let cached_rows: usize = app.tab_rows_cache.values().map(|v| v.len()).sum();
            let est_ram_mb = (cached_rows as f64 * 160.0) / (1024.0 * 1024.0);
            (
                app.settings.cache_overview.clone(),
                app.settings.cache_busy,
                cached_tabs,
                cached_rows,
                est_ram_mb,
            )
        };
                                let total_bytes = cache_overview
                            .as_ref()
                            .map(|o| o.total_bytes)
                            .unwrap_or(0);
                        let total_items = cache_overview
                            .as_ref()
                            .map(|o| o.total_items)
                            .unwrap_or(0);
                        let categories = cache_overview
                            .as_ref()
                            .map(|o| o.categories.clone())
                            .unwrap_or_default();
                        let prefs_snapshot = cache_overview
                            .as_ref()
                            .map(|o| o.preferences.clone())
                            .unwrap_or_default();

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
                                                            .child(if cache_overview.is_none() {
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
                                                    .h(px(CTRL_H_MD))
                                                    .px(px(10.0))
                                                    .rounded(px(CTRL_RADIUS_MD))
                                                    .cursor_pointer()
                                                    .bg(Palette::surface_elevated())
                                                    .border_1()
                                                    .border_color(Palette::border())
                                                    .text_xs()
                                                    .text_color(Palette::text())
                                                    .on_click(self.app_listener_local(cx, |this, _, _, cx| {
                                                        if this.settings.cache_busy || this.tasks_ui.conversion_busy() {
                                                            return;
                                                        }
                                                        this.settings.cache_busy = true;
                                                        let backend = this.backend.clone();
                                                        cx.spawn(async move |this, cx| {
                                                            let res = cx
                                                                .background_executor()
                                                                .spawn(async move { backend.get_cache_overview() })
                                                                .await;
                                                            let _ = this.update(cx, |app, cx| {
                                                                app.settings.cache_busy = false;
                                                                match res {
                                                                    Ok(ov) => { app.settings.cache_overview = Some(ov); app.tasks_ui.encryption_error = None; },
                                                                    Err(e) => app.settings.set_error_banner(e),
                                                                }
                                                                app.notify_settings_view(cx);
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
                                                let can_clear_all = !cache_busy && !conversion_busy && (total_bytes > 0 || total_items > 0);
                                                div()
                                                    .id("st-cache-clear-all")
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(5.0))
                                                    .h(px(CTRL_H_MD))
                                                    .px(px(10.0))
                                                    .rounded(px(CTRL_RADIUS_MD))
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
                                                        d.cursor_pointer().on_click(self.app_listener_local(cx, move |this, _, _, cx| {
                                                            if this.settings.cache_busy || this.tasks_ui.conversion_busy() || (total_bytes == 0 && total_items == 0) {
                                                                return;
                                                            }
                                                            this.settings.cache_busy = true;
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
                                                                            app.settings.set_banner(format!(
                                                                                "Cleared all caches: freed {} ({} items).",
                                                                                format_bytes(cleared.freed_bytes),
                                                                                cleared.removed_items
                                                                            ));
                                                                        }
                                                                        Err(e) => {
                                                                            app.settings.set_error_banner(e);
                                                                        }
                                                                    }
                                                                    app.notify_settings_view(cx);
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
                                                        .on_click(self.app_listener_local(cx, move |this, _, _, _cx| {
                                                            if this.settings.cache_busy || this.tasks_ui.conversion_busy() {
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
                                                                Err(e) => this.settings.set_error_banner(e),
                                                            }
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
                                                let can_del = !is_empty && !cache_busy && !conversion_busy;
                                                div()
                                                    .id(SharedString::from(format!("st-cache-del-{}", cat.id)))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .h(px(CTRL_H_SM))
                                                    .px(px(8.0))
                                                    .rounded(px(CTRL_RADIUS_SM))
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
                                                        d.cursor_pointer().on_click(self.app_listener_local(cx, move |this, _, _, cx| {
                                                            if this.settings.cache_busy || this.tasks_ui.conversion_busy() || is_empty {
                                                                return;
                                                            }
                                                            this.settings.cache_busy = true;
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
                                                                            app.settings.set_banner(format!(
                                                                                "Cleared {clabel}: removed {detail}."
                                                                            ));
                                                                        }
                                                                        Err(e) => {
                                                                            app.settings.set_error_banner(e);
                                                                        }
                                                                    }
                                                                    app.notify_settings_view(cx);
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
                            .child(self.cache_encryption_row(app_entity, "cache", cx))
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
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .h(px(CTRL_H_SM))
                                                    .px(px(8.0))
                                                    .rounded(px(CTRL_RADIUS_SM))
                                            .cursor_pointer()
                                            .bg(Palette::surface_elevated())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .text_xs()
                                            .text_color(Palette::text())
                                            .on_click(self.app_listener_shell(cx, |this, _, _, cx| {
                                                let active_qid = this.active_queue_id();
                                                this.tab_rows_cache.clear();
                                                if !active_qid.is_empty() {
                                                    this.ensure_tab_rows_loaded(&active_qid, true, cx);
                                                }
                                                this.settings.set_banner(
                                                    "Flushed inactive tabs from RAM row cache.",
                                                );
                                                cx.notify();
                                            }))
                                                    .child("Flush RAM"),
                                            ),
                                    ),
                            )

    }
}
