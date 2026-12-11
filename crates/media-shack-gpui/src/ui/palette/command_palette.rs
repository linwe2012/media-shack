use crate::models::TabType;
use crate::ui::app_shell::MediaShackApp;
use crate::ui::components::{lucide_icon, modal_backdrop};
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{Sizable, Size as ComponentSize};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::sync::Arc;

#[derive(Clone)]
pub struct PaletteAction {
    pub id: &'static str,
    pub label: String,
    pub category: &'static str,
    pub keywords: &'static str,
    pub shortcut: &'static str,
    pub run: fn(&mut MediaShackApp, &mut Window, &mut Context<MediaShackApp>),
}

fn apply_theme_mode(
    mode: &str,
    app: &mut MediaShackApp,
    window: &mut Window,
    cx: &mut Context<MediaShackApp>,
) {
    Palette::set_theme_mode(mode, Some(cx));
    Palette::apply_window_appearance(window, cx);
    app.settings.ui_settings.theme = mode.to_string();
    app.persist_settings();
    app.notify_settings_view(cx);
    cx.notify();
}

pub(super) fn build_palette_actions(query: &str) -> Vec<PaletteAction> {
    let mut items = vec![
        PaletteAction {
            id: "theme-high-contrast",
            label: "Theme: High Contrast".to_string(),
            category: "Appearance",
            keywords: "color scheme accessibility dark black white",
            shortcut: "",
            run: |app, w, cx| apply_theme_mode("high-contrast", app, w, cx),
        },
        PaletteAction {
            id: "theme-dark",
            label: "Theme: Dark".to_string(),
            category: "Appearance",
            keywords: "color scheme night mode",
            shortcut: "",
            run: |app, w, cx| apply_theme_mode("dark", app, w, cx),
        },
        PaletteAction {
            id: "theme-light",
            label: "Theme: Light".to_string(),
            category: "Appearance",
            keywords: "color scheme day mode",
            shortcut: "",
            run: |app, w, cx| apply_theme_mode("light", app, w, cx),
        },
        PaletteAction {
            id: "theme-auto",
            label: "Theme: Auto (System)".to_string(),
            category: "Appearance",
            keywords: "color scheme os default",
            shortcut: "",
            run: |app, w, cx| apply_theme_mode("auto", app, w, cx),
        },
        PaletteAction {
            id: "new-tab",
            label: "New Resource Tab".to_string(),
            category: "Workspace",
            keywords: "queue tab create add",
            shortcut: "",
            run: |app, _w, cx| {
                app.persist_selected_ids();
                app.settings.settings_open = false;
                app.library_view_active = false;
                if let Ok(t) = app.backend.create_queue_tab(None, Some(TabType::Encode)) {
                    app.tab_rows_cache
                        .insert(t.id, std::sync::Arc::new(Vec::new()));
                }
                app.selected_ids.clear();
                app.reload_meta_only(cx);
            },
        },
        PaletteAction {
            id: "open-settings",
            label: "Open Settings".to_string(),
            category: "Workspace",
            keywords: "preferences theme updates ffmpeg privacy",
            shortcut: "",
            run: |app, _w, cx| {
                app.settings.settings_open = true;
                app.library_view_active = false;
                app.notify_settings_view(cx);
                cx.notify();
            },
        },
        PaletteAction {
            id: "mode-explore",
            label: "Switch to Explore Mode".to_string(),
            category: "Workspace",
            keywords: "triage browse inspect videos",
            shortcut: "",
            run: |app, _w, cx| {
                app.settings.settings_open = false;
                app.library_view_active = false;
                app.switch_active_tab_mode(TabType::Explore, cx);
            },
        },
        PaletteAction {
            id: "mode-encode",
            label: "Switch to Transcode Mode".to_string(),
            category: "Workspace",
            keywords: "encode compress ffmpeg queue",
            shortcut: "",
            run: |app, _w, cx| {
                app.settings.settings_open = false;
                app.library_view_active = false;
                app.switch_active_tab_mode(TabType::Encode, cx);
            },
        },
        PaletteAction {
            id: "mode-playground",
            label: "Switch to Transcode Playground".to_string(),
            category: "Workspace",
            keywords: "playground compare presets sweep parameterize delta grid",
            shortcut: "",
            run: |app, _w, cx| {
                app.settings.settings_open = false;
                app.library_view_active = false;
                app.switch_active_tab_mode(TabType::Playground, cx);
                app.playground_ensure_default_source(cx);
            },
        },
        PaletteAction {
            id: "mode-edit",
            label: "Switch to Edit Mode".to_string(),
            category: "Workspace",
            keywords: "merge concat m2ts mts ts rotate flip lossless",
            shortcut: "",
            run: |app, _w, cx| {
                app.settings.settings_open = false;
                app.library_view_active = false;
                app.switch_active_tab_mode(TabType::Edit, cx);
            },
        },
        PaletteAction {
            id: "mode-organize",
            label: "Switch to Organize Mode".to_string(),
            category: "Workspace",
            keywords: "duplicates library tags rename move people",
            shortcut: "",
            run: |app, _w, cx| {
                app.settings.settings_open = false;
                app.library_view_active = false;
                app.switch_active_tab_mode(TabType::Organize, cx);
            },
        },
        PaletteAction {
            id: "mode-repair",
            label: "Switch to Repair Mode".to_string(),
            category: "Workspace",
            keywords: "recover damaged corrupt mp4 fix",
            shortcut: "",
            run: |app, _w, cx| {
                app.settings.settings_open = false;
                app.library_view_active = false;
                app.switch_active_tab_mode(TabType::Repair, cx);
            },
        },
        PaletteAction {
            id: "add-files",
            label: "Add Files…".to_string(),
            category: "Media",
            keywords: "import open videos",
            shortcut: "",
            run: |app, _w, cx| {
                app.settings.settings_open = false;
                app.library_view_active = false;
                app.trigger_add_files(cx);
            },
        },
        PaletteAction {
            id: "add-folder",
            label: "Add Folder…".to_string(),
            category: "Media",
            keywords: "import directory scan",
            shortcut: "",
            run: |app, _w, cx| {
                app.settings.settings_open = false;
                app.library_view_active = false;
                app.trigger_add_folder(cx);
            },
        },
        PaletteAction {
            id: "toggle-filters",
            label: "Toggle Filters & Smart Selection Rules".to_string(),
            category: "View",
            keywords: "filter search include exclude regex codec",
            shortcut: "",
            run: |app, _w, cx| {
                app.settings.settings_open = false;
                app.library_view_active = false;
                app.filter.filters_drawer_open = !app.filter.filters_drawer_open;
                cx.notify();
            },
        },
        PaletteAction {
            id: "toggle-inspector",
            label: "Toggle Side Panel".to_string(),
            category: "View",
            keywords: "sidebar inspector queue setup job details",
            shortcut: "",
            run: |app, _w, cx| {
                app.settings.settings_open = false;
                app.library_view_active = false;
                app.sidebar_open = !app.sidebar_open;
                cx.notify();
            },
        },
        PaletteAction {
            id: "toggle-stats",
            label: "Toggle Stats & Graphs".to_string(),
            category: "View",
            keywords: "charts analytics codecs bitrate",
            shortcut: "",
            run: |app, _w, cx| {
                app.transcode.stats_view_active = !app.transcode.stats_view_active;
                if app.transcode.stats_view_active {
                    app.transcode.queue_view_active = false;
                    app.library_view_active = false;
                    app.settings.settings_open = false;
                }
                cx.notify();
            },
        },
        PaletteAction {
            id: "toggle-queue",
            label: "Toggle Encode Queue View".to_string(),
            category: "View",
            keywords: "running jobs progress",
            shortcut: "",
            run: |app, _w, cx| {
                app.transcode.queue_view_active = !app.transcode.queue_view_active;
                if app.transcode.queue_view_active {
                    app.transcode.stats_view_active = false;
                    app.library_view_active = false;
                    app.settings.settings_open = false;
                }
                cx.notify();
            },
        },
        PaletteAction {
            id: "clear-selection",
            label: "Clear Checked Rows Selection".to_string(),
            category: "View",
            keywords: "deselect clear checked rows selection",
            shortcut: "",
            run: |app, _w, cx| {
                app.selected_ids.clear();
                app.last_checked_anchor = None;
                app.persist_selected_ids();
                app.rebuild_filtered_cache();
                cx.notify();
            },
        },
        PaletteAction {
            id: "configure-ffmpeg",
            label: "Configure FFmpeg & Tools…".to_string(),
            category: "Tools",
            keywords: "ffprobe binaries path",
            shortcut: "",
            run: |app, _w, cx| {
                app.settings.tools_modal_open = true;
                cx.notify();
            },
        },
        PaletteAction {
            id: "reload-ffprobe-tab",
            label: "Reload ffprobe Data (Current Tab)".to_string(),
            category: "Tools",
            keywords: "ffprobe probe reload refresh preflight blocking stats metadata",
            shortcut: "",
            run: |app, _w, cx| {
                if app.reloading_ffprobe_tab {
                    return;
                }
                let qid = app.active_queue_id();
                if qid.is_empty() {
                    return;
                }
                app.reloading_ffprobe_tab = true;
                app.set_status("Reloading ffprobe metadata for tab…");
                cx.notify();
                let backend = app.backend.clone();
                cx.spawn(async move |this, cx| {
                    let qid_bg = qid.clone();
                    let res = cx
                        .background_executor()
                        .spawn(async move {
                            let counts = backend.reload_ffprobe_for_tab(&qid_bg)?;
                            let meta = backend.ui_meta_snapshot()?;
                            let rows = backend.load_tab_rows(&qid_bg)?;
                            Ok::<_, String>((counts, meta, rows))
                        })
                        .await;
                    let _ = this.update(cx, |app, cx| {
                        app.reloading_ffprobe_tab = false;
                        app.record_bg_task_run("probing");
                        match res {
                            Ok(((ok, fail), meta, rows)) => {
                                app.transcode.active_progress = meta.active_progress.clone();
                                app.meta = Some(meta);
                                app.tab_rows_cache.insert(qid.clone(), Arc::new(rows));
                                app.last_from_cache = false;
                                app.rebuild_filtered_cache();
                                app.ensure_posters_warmed_for_active_tab(cx);
                                app.set_status(format!(
                                    "Reloaded ffprobe metadata: {ok} updated{}.",
                                    if fail > 0 {
                                        format!(", {fail} failed")
                                    } else {
                                        String::new()
                                    }
                                ));
                            }
                            Err(err) => app.set_error(err),
                        }
                        cx.notify();
                    });
                })
                .detach();
            },
        },
        PaletteAction {
            id: "backup-catalog",
            label: "Backup SQLite Catalog…".to_string(),
            category: "Tools",
            keywords: "database export save",
            shortcut: "",
            run: |app, _w, cx| {
                match app.backend.backup_catalog_snapshot() {
                    Ok(path) => {
                        app.set_status(format!("Catalog backed up via VACUUM INTO → {path}"));
                    }
                    Err(err) => app.set_error(err),
                }
                cx.notify();
            },
        },
        PaletteAction {
            id: "check-updates",
            label: "Check for Updates".to_string(),
            category: "Tools",
            keywords: "release version github download",
            shortcut: "",
            run: |app, _w, cx| {
                app.settings.settings_open = true;
                app.library_view_active = false;
                if app.settings.update_checking {
                    app.notify_settings_view(cx);
                    cx.notify();
                    return;
                }
                app.settings.update_checking = true;
                app.settings.settings_banner =
                    Some("Checking GitHub releases for updates…".to_string());
                app.settings.settings_banner_is_error = false;
                app.notify_settings_view(cx);
                cx.notify();
                let backend = app.backend.clone();
                cx.spawn(async move |this, cx| {
                    let res = cx
                        .background_executor()
                        .spawn(async move { backend.check_for_updates() })
                        .await;
                    let _ = this.update(cx, |app, cx| {
                        app.settings.update_checking = false;
                        match res {
                            Ok(info) => {
                                app.settings.settings_banner_is_error = false;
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
                                app.settings.settings_banner_is_error = true;
                            }
                        }
                        app.notify_settings_view(cx);
                        cx.notify();
                    });
                })
                .detach();
            },
        },
    ];

    let q = query.trim().to_ascii_lowercase();
    if !q.is_empty() {
        let tokens: Vec<&str> = q.split_whitespace().collect();
        items.retain(|it| {
            let hay = format!(
                "{} {} {}",
                it.label.to_ascii_lowercase(),
                it.category.to_ascii_lowercase(),
                it.keywords
            );
            tokens.iter().all(|t| hay.contains(t))
        });
    }
    items
}

/// Independent GPUI view entity for the Command Palette modal so typing and arrow-key
/// navigation re-render only the palette overlay without invalidating `MediaShackApp`.
pub struct CommandPaletteView {
    app: WeakEntity<MediaShackApp>,
    input: Entity<InputState>,
    query: String,
    selected_idx: usize,
    _input_sub: Subscription,
}

impl CommandPaletteView {
    pub fn new(
        app: WeakEntity<MediaShackApp>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Type a command or action…"));
        let _input_sub = cx.subscribe_in(
            &input,
            window,
            |this, inp, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    this.query = inp.read(cx).value().to_string();
                    this.selected_idx = 0;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    this.execute_selected(window, cx);
                }
                _ => {}
            },
        );
        Self {
            app,
            input,
            query: String::new(),
            selected_idx: 0,
            _input_sub,
        }
    }

    pub fn reset_and_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.query.clear();
        self.selected_idx = 0;
        self.input.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    pub fn move_selection(
        &mut self,
        delta: isize,
        _queue_view_active: bool,
        cx: &mut Context<Self>,
    ) {
        let len = build_palette_actions(&self.query).len();
        if delta > 0 {
            let max_i = len.saturating_sub(1);
            self.selected_idx = (self.selected_idx + delta as usize).min(max_i);
        } else if delta < 0 {
            self.selected_idx = self.selected_idx.saturating_sub((-delta) as usize);
        }
        cx.notify();
    }

    pub fn selected_action(&self, _queue_view_active: bool) -> Option<PaletteAction> {
        let actions = build_palette_actions(&self.query);
        actions
            .get(self.selected_idx)
            .or_else(|| actions.first())
            .cloned()
    }

    fn execute_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(act) = self.selected_action(false) {
            self.execute_action(act.run, window, cx);
        }
    }

    fn execute_action(
        &mut self,
        run: fn(&mut MediaShackApp, &mut Window, &mut Context<MediaShackApp>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = self.app.update(cx, |app, cx| {
            app.palette.palette_open = false;
            (run)(app, window, cx);
        });
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        let _ = self.app.update(cx, |app, cx| {
            app.palette.palette_open = false;
            cx.notify();
        });
    }
}

impl Render for CommandPaletteView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let actions = build_palette_actions(&self.query);
        let sel = self.selected_idx.min(actions.len().saturating_sub(1));

        modal_backdrop(
            "cmd-palette-backdrop",
            cx.listener(|this, _, _, cx| {
                this.close(cx);
            }),
            div()
                .w(px(560.0))
                .max_h(px(460.0))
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
                        .gap(px(10.0))
                        .h(px(52.0))
                        .px(px(16.0))
                        .border_b_1()
                        .border_color(Palette::border())
                        .child(lucide_icon(IconName::Command, 15.0, Palette::accent_text()))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .flex()
                                .items_center()
                                .child(
                                    Input::new(&self.input)
                                        .with_size(ComponentSize::Medium)
                                        .appearance(false)
                                        .h_full()
                                        .w_full()
                                        .px_0()
                                        .py_0()
                                        .bg(rgba(0x00000000))
                                        .border_0(),
                                ),
                        )
                        .child(
                            div()
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .bg(Palette::surface_elevated())
                                .text_xs()
                                .text_color(Palette::muted())
                                .child("Esc"),
                        ),
                )
                .child(
                    div()
                        .id("cmd-palette-list")
                        .flex()
                        .flex_col()
                        .max_h(px(360.0))
                        .p(px(6.0))
                        .gap(px(2.0))
                        .when(actions.is_empty(), |d| {
                            d.child(
                                div()
                                    .p(px(18.0))
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child("No matching commands."),
                            )
                        })
                        .children(actions.into_iter().enumerate().map(|(i, act)| {
                            let active = i == sel;
                            let run = act.run;
                            div()
                                .id(SharedString::from(format!("pal-item-{i}")))
                                .flex()
                                .items_center()
                                .justify_between()
                                .px(px(10.0))
                                .py(px(7.0))
                                .rounded(px(7.0))
                                .cursor_pointer()
                                .bg(if active {
                                    Palette::accent_soft()
                                } else {
                                    rgba(0x00000000)
                                })
                                .hover(|s| s.bg(Palette::surface_elevated()))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.execute_action(run, window, cx);
                                }))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(if active {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .text_color(if active {
                                            Palette::accent_text()
                                        } else {
                                            Palette::text()
                                        })
                                        .child(act.label),
                                )
                                .child(
                                    div()
                                        .px(px(6.0))
                                        .py(px(1.0))
                                        .rounded_full()
                                        .bg(Palette::surface_elevated())
                                        .text_xs()
                                        .text_color(Palette::muted())
                                        .child(act.category),
                                )
                        }))
                        .overflow_y_scrollbar(),
                ),
        )
    }
}

impl MediaShackApp {
    pub(in crate::ui) fn switch_active_tab_mode(&mut self, mode: TabType, cx: &mut Context<Self>) {
        let qid = self.active_queue_id();
        if qid.is_empty() {
            return;
        }
        // Optimistically update in-memory tab_type and persist asynchronously off the UI thread.
        self.transcode.pending_tab_type = Some((qid.clone(), mode));
        if let Some((ref p_qid, ref mut p_tab)) = self.transcode.pending_tab_update {
            if p_qid == &qid {
                p_tab.tab_type = mode;
            }
        }
        if let Some(meta) = self.meta.as_mut() {
            if let Some(tab) = meta.queues.iter_mut().find(|q| q.id == qid) {
                tab.tab_type = mode;
            }
        }
        if mode == TabType::Explore && self.filter.sort_by == crate::ui::app_shell::state::SortBy::Order {
            self.filter.sort_by = crate::ui::app_shell::state::SortBy::SizeDesc;
        }
        if mode == TabType::Organize {
            self.refresh_organize_overview(&qid);
        } else if mode == TabType::Playground {
            self.playground_ensure_default_source(cx);
        }
        self.rebuild_filtered_cache();
        cx.notify();

        let backend = self.backend.clone();
        let qid_bg = qid.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { backend.set_queue_tab_type(&qid_bg, mode) })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.transcode.pending_tab_type.as_ref() == Some(&(qid.clone(), mode)) {
                    app.transcode.pending_tab_type = None;
                }
                if let Err(err) = res {
                    app.set_error(err);
                    app.reload_meta_only(cx);
                }
            });
        })
        .detach();
    }

    pub(in crate::ui) fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette.palette_open = true;
        self.palette
            .palette_view
            .update(cx, |v, cx| v.reset_and_focus(window, cx));
        cx.notify();
    }
}
