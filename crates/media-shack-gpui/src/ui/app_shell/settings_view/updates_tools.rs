use super::SettingsView;
use crate::ui::app_shell::helpers::{format_bytes, format_thousands, settings_tool_status_row};
use crate::ui::app_shell::MediaShackApp;
use crate::ui::components::{lucide_icon, modal_btn, render_toggle_pill, seg_option, seg_track_bar};
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UpdateBadgeTone {
    Checking,
    Error,
    Available,
    UpToDate,
}

fn classify_update_badge_tone(checking: bool, badge_text: &str) -> UpdateBadgeTone {
    if checking {
        return UpdateBadgeTone::Checking;
    }
    let lower = badge_text.trim().to_ascii_lowercase();
    if lower.contains("fail") || lower.contains("error") {
        UpdateBadgeTone::Error
    } else if lower.contains("available") {
        UpdateBadgeTone::Available
    } else {
        UpdateBadgeTone::UpToDate
    }
}

impl SettingsView {
    pub(super) fn render_updates_card(
        &self,
        app_entity: &Entity<MediaShackApp>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (
            s,
            update_checking,
            update_badge_text,
            update_result,
            updating,
            update_progress,
            update_confirm_force,
            update_error,
            update_downloaded_path,
            auto_retry_interrupted,
            auto_resume_queue,
        ) = {
            let app = app_entity.read(cx);
            (
                app.settings.ui_settings.clone(),
                app.settings.update_checking,
                app.settings.update_badge_text.clone(),
                app.tasks_ui.update_result.clone(),
                app.tasks_ui.updating,
                app.tasks_ui.update_progress.clone(),
                app.tasks_ui.update_confirm_force,
                app.tasks_ui.update_error.clone(),
                app.tasks_ui.update_downloaded_path.clone(),
                app.meta
                    .as_ref()
                    .map(|m| m.auto_retry_interrupted_jobs)
                    .unwrap_or(false),
                app.meta
                    .as_ref()
                    .map(|m| m.auto_resume_queue_on_launch)
                    .unwrap_or(false),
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
                                                    .child({
                                                        let (badge_bg, badge_fg) = match classify_update_badge_tone(
                                                            update_checking,
                                                            &update_badge_text,
                                                        ) {
                                                            UpdateBadgeTone::Checking => (
                                                                Palette::surface_elevated(),
                                                                Palette::muted(),
                                                            ),
                                                            UpdateBadgeTone::Error => (
                                                                Palette::danger_soft(),
                                                                Palette::danger(),
                                                            ),
                                                            UpdateBadgeTone::Available => (
                                                                Palette::accent_soft(),
                                                                Palette::accent_text(),
                                                            ),
                                                            UpdateBadgeTone::UpToDate => (
                                                                Palette::ok_soft(),
                                                                Palette::ok(),
                                                            ),
                                                        };
                                                        div()
                                                            .px(px(7.0))
                                                            .py(px(1.0))
                                                            .rounded_full()
                                                            .bg(badge_bg)
                                                            .text_xs()
                                                            .text_color(badge_fg)
                                                            .child(if update_checking {
                                                                "Checking…".to_string()
                                                            } else {
                                                                update_badge_text.clone()
                                                            })
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .child(format!(
                                                        "Installed v{} · {} (GPUI Native)",
                                                        env!("CARGO_PKG_VERSION"),
                                                        crate::updater::current_platform_label_for_product(
                                                            crate::updater::UpdateTargetProduct::Gpui,
                                                        )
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
                                            .on_click(self.app_listener_local(cx, |this, _, _, cx| {
                                                this.trigger_update_check(cx);
                                            }))
                                            .child(lucide_icon(
                                                IconName::RotateCcw,
                                                12.0,
                                                Palette::muted(),
                                            ))
                                            .child(if update_checking {
                                                "Checking…"
                                            } else {
                                                "Check Now"
                                            }),
                                    ),
                            )
                            .when_some(
                                update_result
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
                                    let prog = update_progress.clone();
                                    let btn_label = if updating {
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
                                                                update_confirm_force
                                                                    && has_asset
                                                                    && !updating,
                                                                |row| {
                                                                    let u = dl_url_force.clone();
                                                                    let a = asset_name_force.clone();
                                                                    row.child(modal_btn(
                                                                        "st-force-install-update",
                                                                        "Pause Encodes & Update",
                                                                        false,
                                                                        self.app_listener_local(cx, move |this, _, _, cx| {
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
                                                                self.app_listener_local(cx, move |this, _, _, cx| {
                                                                    if !has_asset {
                                                                        if let Err(err) = this.backend.open_external_url(&dl_url_btn) {
                                                                            this.set_error(err);
                                                                            cx.notify();
                                                                        }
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
                                                update_progress
                                                    .as_ref()
                                                    .filter(|_| updating)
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
                                                update_error
                                                    .as_ref()
                                                    .filter(|_| !updating)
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
                                                update_downloaded_path
                                                    .as_ref()
                                                    .filter(|_| !updating)
                                                    .cloned(),
                                                |col, path| {
                                                    col.child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(Palette::muted())
                                                            .child(format!("Saved update package: {path}")),
                                                    )
                                                },
                                            )
                                            .when(
                                                !upd.update_notes.is_empty()
                                                    || !upd.release_notes.trim().is_empty(),
                                                |col| {
                                                    let notes: Vec<String> =
                                                        if !upd.update_notes.is_empty() {
                                                            upd.update_notes.clone()
                                                        } else {
                                                            media_shack_core::updater::extract_update_notes_without_downloads(
                                                                &upd.release_notes,
                                                            )
                                                        };
                                                    col.when(!notes.is_empty(), |col| {
                                                        col.child(
                                                            div()
                                                                .id("st-update-notes")
                                                                .flex()
                                                                .flex_col()
                                                                .gap(px(5.0))
                                                                .p(px(10.0))
                                                                .rounded(px(8.0))
                                                                .bg(Palette::canvas())
                                                                .border_1()
                                                                .border_color(Palette::border())
                                                                .max_h(px(200.0))
                                                                .overflow_y_scroll()
                                                                .child(
                                                                    div()
                                                                        .text_xs()
                                                                        .font_weight(FontWeight::SEMIBOLD)
                                                                        .text_color(Palette::muted())
                                                                        .child("WHAT'S CHANGED"),
                                                                )
                                                                .children(notes.into_iter().map(|line| {
                                                                    div()
                                                                        .flex()
                                                                        .items_start()
                                                                        .gap(px(6.0))
                                                                        .text_xs()
                                                                        .child(
                                                                            div()
                                                                                .text_color(Palette::accent_text())
                                                                                .child("•"),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .flex_1()
                                                                                .min_w_0()
                                                                                .text_color(Palette::text())
                                                                                .child(line),
                                                                        )
                                                                })),
                                                        )
                                                    })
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
                                    .on_click(self.app_listener_local(cx, |this, _, _, _cx| {
                                        this.settings.ui_settings.auto_update_check = !this.settings.ui_settings.auto_update_check;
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
                                let auto_retry = auto_retry_interrupted;
                                let auto_resume = auto_resume_queue;
                                div()
                                    .id("st-auto-retry-interrupted")
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .cursor_pointer()
                                    .on_click(self.app_listener_local(cx, move |this, _, _, cx| {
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
                                let auto_retry = auto_retry_interrupted;
                                let auto_resume = auto_resume_queue;
                                div()
                                    .id("st-auto-resume-queue")
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .cursor_pointer()
                                    .on_click(self.app_listener_local(cx, move |this, _, _, cx| {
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
                            })
    }

    pub(super) fn render_tools_card(
        &self,
        app_entity: &Entity<MediaShackApp>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (
            s,
            tools_ok,
            ffmpeg_ver,
            cached_tabs,
            cached_rows,
            est_ram_mb,
            exiftool_sub,
            exiftool_ok,
            par2_sub,
            par2_ok,
            tools_advanced_open,
            ffmpeg_source_mode,
            resource_downloading,
            resource_download_error,
            ocr_engine,
            ocr_downloading,
            ocr_download_error,
        ) = {
            let app = app_entity.read(cx);
            let tools_ok = app.meta.as_ref().map(|m| m.tools.discovered).unwrap_or(false);
            let ffmpeg_source_mode = app.backend.ffmpeg_source_mode();
            let ffmpeg_ver = app
                .meta
                .as_ref()
                .and_then(|m| m.tools.capabilities.as_ref().map(|c| c.ffmpeg_version.clone()))
                .unwrap_or_else(|| "Not detected".to_string());
            let cached_tabs = app.tab_rows_cache.len();
            let cached_rows: usize = app.tab_rows_cache.values().map(|v| v.len()).sum();
            let est_ram_mb = (cached_rows as f64 * 160.0) / (1024.0 * 1024.0);
            let exiftool_sub = app
                .settings
                .optional_tools
                .exiftool_path
                .clone()
                .unwrap_or_else(|| "Extended camera EXIF & container metadata inspection".to_string());
            let exiftool_ok = app.settings.optional_tools.exiftool_path.is_some();
            let par2_sub = app
                .settings
                .optional_tools
                .par2_path
                .clone()
                .unwrap_or_else(|| "Parity recovery volumes for archival media integrity".to_string());
            let par2_ok = app.settings.optional_tools.par2_path.is_some();
            (
                app.settings.ui_settings.clone(),
                tools_ok,
                ffmpeg_ver,
                cached_tabs,
                cached_rows,
                est_ram_mb,
                exiftool_sub,
                exiftool_ok,
                par2_sub,
                par2_ok,
                app.settings.tools_advanced_open,
                ffmpeg_source_mode,
                app.settings.resource_downloading.clone(),
                app.settings.resource_download_error.clone(),
                app.settings.ocr_engine.clone(),
                app.settings.ocr_downloading,
                app.settings.ocr_download_error.clone(),
            )
        };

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
                                                    .on_click(self.app_listener_shell(cx, |this, _, _, cx| {
                                                        let st = this.backend.recheck_tools();
                                                        this.settings.optional_tools = this.backend.detect_optional_tools();
                                                        this.reload_meta_only(cx);
                                                        if st.discovered {
                                                            this.settings.set_banner(
                                                                "FFmpeg, FFprobe, ExifTool, and PAR2 rechecked.",
                                                            );
                                                        } else {
                                                            this.settings.set_error_banner(
                                                                "FFmpeg not found on PATH.",
                                                            );
                                                        }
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
                                                    .on_click(self.app_listener_local(cx, |this, _, _, _cx| {
                                                        match this.backend.backup_catalog_snapshot() {
                                                            Ok(path) => {
                                                                this.settings.set_banner(format!(
                                                                    "Catalog backed up via VACUUM INTO → {path}"
                                                                ));
                                                            }
                                                            Err(err) => {
                                                                this.settings.set_error_banner(err);
                                                            }
                                                        }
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
                                                    .on_click(self.app_listener_shell(cx, |this, _, _, cx| {
                                                        let active_qid = this.active_queue_id();
                                                        this.tab_rows_cache.clear();
                                                        if !active_qid.is_empty() {
                                                            this.ensure_tab_rows_loaded(&active_qid, true, cx);
                                                        }
                                                        this.settings.set_banner("Flushed inactive tabs from RAM row cache.");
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
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .child(
                                        seg_track_bar().children(
                                            [
                                                ("auto", "System / Auto"),
                                                ("managed", "App-Managed"),
                                                ("custom", "Custom Path"),
                                            ]
                                            .into_iter()
                                            .map(|(mode_key, mode_lbl)| {
                                                let on = ffmpeg_source_mode == mode_key;
                                                seg_option(
                                                    SharedString::from(format!("st-ff-src-{mode_key}")),
                                                    mode_lbl,
                                                    on,
                                                    false,
                                                    self.app_listener_shell(cx, move |this, _, _, cx| {
                                                        match mode_key {
                                                            "auto" => {
                                                                match this.backend.reset_ffmpeg_tools_to_auto() {
                                                                    Ok(ts) => {
                                                                        if let Some(c) = ts.capabilities {
                                                                            this.settings.set_banner(format!("Using System / Auto FFmpeg: {}", c.ffmpeg_path));
                                                                        } else {
                                                                            this.settings.set_error_banner(ts.error.unwrap_or_else(|| "FFmpeg not found on System / Auto.".to_string()));
                                                                        }
                                                                        this.reload_meta_only(cx);
                                                                    }
                                                                    Err(e) => this.settings.set_error_banner(e),
                                                                }
                                                            }
                                                            "managed" => {
                                                                match this.backend.use_managed_ffmpeg_tools() {
                                                                    Ok(ts) if ts.discovered => {
                                                                        if let Some(c) = ts.capabilities {
                                                                            this.settings.set_banner(format!("Using App-Managed FFmpeg: {}", c.ffmpeg_path));
                                                                        }
                                                                        this.reload_meta_only(cx);
                                                                    }
                                                                    Ok(_) | Err(_) => {
                                                                        this.start_resource_download("ffmpeg", false, cx);
                                                                    }
                                                                }
                                                            }
                                                            _ => {
                                                                this.settings.tools_advanced_open = true;
                                                            }
                                                        }
                                                        cx.notify();
                                                    }),
                                                )
                                            }),
                                        ),
                                    )
                                    .when(!tools_ok || resource_downloading.as_deref() == Some("ffmpeg"), |row| {
                                        let busy = resource_downloading.as_deref() == Some("ffmpeg")
                                            || resource_downloading.as_deref() == Some("all_missing");
                                        row.child(MediaShackApp::render_model_download_btn(
                                            "st-dl-ffmpeg",
                                            "ffmpeg",
                                            busy,
                                            true,
                                            "Download FFmpeg & ffprobe",
                                            "Downloading FFmpeg…",
                                            self.app_listener_local(cx, move |this, _, _, cx| {
                                                this.start_resource_download("ffmpeg", false, cx);
                                            }),
                                        ))
                                    }),
                            )
                            .child(
                                div()
                                    .id("st-tools-advanced-toggle")
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px(px(10.0))
                                    .py(px(7.0))
                                    .rounded(px(8.0))
                                    .cursor_pointer()
                                    .bg(Palette::surface_elevated())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .hover(|s| s.bg(Palette::hover_bg()))
                                    .on_click(self.app_listener_local(cx, |this, _, _, _cx| {
                                        this.settings.tools_advanced_open =
                                            !this.settings.tools_advanced_open;
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.0))
                                            .text_xs()
                                            .child(
                                                div()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(Palette::text())
                                                    .child("Advanced Tools, Reinstall & Custom Paths"),
                                            )
                                            .child(
                                                div()
                                                    .text_color(Palette::muted())
                                                    .child(format!(
                                                        "ExifTool: {} · PAR2: {}",
                                                        if exiftool_ok { "Ready" } else { "Optional" },
                                                        if par2_ok { "Ready" } else { "Optional" },
                                                    )),
                                            ),
                                    )
                                    .child(lucide_icon(
                                        if tools_advanced_open {
                                            IconName::ChevronUp
                                        } else {
                                            IconName::ChevronDown
                                        },
                                        13.0,
                                        Palette::muted(),
                                    )),
                            )
                            .when(tools_advanced_open, |panel| {
                                panel.child(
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
                                                .flex_wrap()
                                                .gap(px(6.0))
                                                .child(modal_btn(
                                                    "st-loc-ffmpeg",
                                                    "Locate FFmpeg…",
                                                    false,
                                                    self.app_listener_shell(cx, |this, _, _, cx| {
                                                        if this.block_test_file_access(cx) {
                                                            return;
                                                        }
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
                                                                        if ts.discovered {
                                                                            app.settings.set_banner(format!("Configured FFmpeg: {s}"));
                                                                        } else {
                                                                            app.settings.set_error_banner(
                                                                                ts.error.unwrap_or_else(|| "FFmpeg check failed".to_string()),
                                                                            );
                                                                        }
                                                                        app.reload_meta_only(cx);
                                                                    }
                                                                    Err(e) => app.settings.set_error_banner(e),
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
                                                    self.app_listener_shell(cx, |this, _, _, cx| {
                                                        if this.block_test_file_access(cx) {
                                                            return;
                                                        }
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
                                                                        if ts.discovered {
                                                                            app.settings.set_banner(format!("Configured ffprobe: {s}"));
                                                                        } else {
                                                                            app.settings.set_error_banner(
                                                                                ts.error.unwrap_or_else(|| "ffprobe check failed".to_string()),
                                                                            );
                                                                        }
                                                                        app.reload_meta_only(cx);
                                                                    }
                                                                    Err(e) => app.settings.set_error_banner(e),
                                                                }
                                                                cx.notify();
                                                            });
                                                        })
                                                        .detach();
                                                    }),
                                                ))
                                                .when(tools_ok, |row| {
                                                    let busy = resource_downloading.as_deref() == Some("ffmpeg");
                                                    row.child(MediaShackApp::render_model_download_btn(
                                                        "st-reinstall-ffmpeg",
                                                        "ffmpeg",
                                                        busy,
                                                        false,
                                                        "Reinstall FFmpeg",
                                                        "Reinstalling FFmpeg…",
                                                        self.app_listener_local(cx, |this, _, _, cx| {
                                                            this.start_resource_download("ffmpeg", true, cx);
                                                        }),
                                                    ))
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
                                                    let busy = resource_downloading.as_deref() == Some("exiftool")
                                                        || resource_downloading.as_deref() == Some("all_missing");
                                                    let idle = if exiftool_ok { "Reinstall ExifTool" } else { "Download ExifTool" };
                                                    MediaShackApp::render_model_download_btn(
                                                        "st-dl-exiftool",
                                                        "exiftool",
                                                        busy,
                                                        false,
                                                        idle,
                                                        "Downloading ExifTool…",
                                                        self.app_listener_local(cx, move |this, _, _, cx| {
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
                                                    let busy = resource_downloading.as_deref() == Some("par2")
                                                        || resource_downloading.as_deref() == Some("all_missing");
                                                    let idle = if par2_ok { "Reinstall PAR2" } else { "Download PAR2" };
                                                    MediaShackApp::render_model_download_btn(
                                                        "st-dl-par2",
                                                        "par2",
                                                        busy,
                                                        false,
                                                        idle,
                                                        "Downloading PAR2…",
                                                        self.app_listener_local(cx, move |this, _, _, cx| {
                                                            this.start_resource_download("par2", par2_ok, cx);
                                                        }),
                                                    )
                                                })
                                                .when(!tools_ok || !exiftool_ok || !par2_ok, |row| {
                                                    let busy = resource_downloading.as_deref() == Some("all_missing");
                                                    row.child(MediaShackApp::render_model_download_btn(
                                                        "st-dl-all-missing",
                                                        "all_missing",
                                                        busy,
                                                        !tools_ok,
                                                        "Download All Missing Resources",
                                                        "Downloading Missing Resources…",
                                                        self.app_listener_local(cx, |this, _, _, cx| {
                                                            this.start_resource_download("all_missing", false, cx);
                                                        }),
                                                    ))
                                                }),
                                        ),
                                )
                            })
                            .when_some(resource_download_error.clone(), |col, err| {
                                col.child(div().text_xs().text_color(Palette::danger()).child(err))
                            })
                            .child({
                                let ocr_eng = ocr_engine.clone();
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
                                            .gap(px(8.0))
                                            .child(
                                                seg_track_bar().children(ocr_modes.into_iter().map(|(k, lbl)| {
                                                    let on = ocr_mode == k;
                                                    seg_option(
                                                        SharedString::from(format!("st-ocr-mode-{k}")),
                                                        lbl,
                                                        on,
                                                        false,
                                                        self.app_listener_local(cx, move |this, _, _, _cx| {
                                                            match this.backend.set_ocr_engine_mode(k) {
                                                                Ok(st) => {
                                                                    this.settings.ocr_engine = Some(st);
                                                                    this.settings.ocr_download_error = None;
                                                                }
                                                                Err(e) => this.settings.ocr_download_error = Some(e),
                                                            }
                                                        }),
                                                    )
                                                })),
                                            )
                                            .when(!models_ready && ocr_mode != "heuristic_only", |row| {
                                                row.child(MediaShackApp::render_model_download_btn(
                                                    "st-ocr-download",
                                                    "ocr",
                                                    ocr_downloading,
                                                    true,
                                                    "Download AI OCR Models",
                                                    "Downloading PP-OCRv6…",
                                                    self.app_listener_local(cx, |this, _, _, cx| {
                                                        if this.settings.ocr_downloading {
                                                            return;
                                                        }
                                                        this.settings.ocr_downloading = true;
                                                        this.settings.ocr_download_error = None;
                                                        this.start_model_download_poll_timer(cx);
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
                                                                app.notify_settings_view(cx);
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
                                    .when_some(ocr_download_error.clone(), |row, err| {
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


    }
}

#[cfg(test)]
mod tests {
    use super::{classify_update_badge_tone, UpdateBadgeTone};

    #[test]
    fn update_badge_tone_classifies_error_checking_available_and_ok() {
        assert_eq!(
            classify_update_badge_tone(true, "Up to date"),
            UpdateBadgeTone::Checking
        );
        assert_eq!(
            classify_update_badge_tone(true, "Check failed"),
            UpdateBadgeTone::Checking
        );
        assert_eq!(
            classify_update_badge_tone(false, "Check failed"),
            UpdateBadgeTone::Error
        );
        assert_eq!(
            classify_update_badge_tone(false, "v0.4.57 available"),
            UpdateBadgeTone::Available
        );
        assert_eq!(
            classify_update_badge_tone(false, "Update 0.4.57 available"),
            UpdateBadgeTone::Available
        );
        assert_eq!(
            classify_update_badge_tone(false, "Up to date"),
            UpdateBadgeTone::UpToDate
        );
    }
}
