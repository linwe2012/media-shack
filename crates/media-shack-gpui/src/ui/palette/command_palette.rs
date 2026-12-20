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

const CATEGORY_ORDER: &[&str] = &[
    "Workspace",
    "View",
    "Media",
    "Tools",
    "Appearance",
    "Developer",
];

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

fn all_palette_actions() -> Vec<PaletteAction> {
    vec![
        PaletteAction {
            id: "new-tab",
            label: "New Resource Tab".to_string(),
            category: "Workspace",
            keywords: "queue tab create add",
            shortcut: "⌘T",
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
            id: "open-message-center",
            label: "Open Message Center".to_string(),
            category: "Workspace",
            keywords: "messages notifications history alerts",
            shortcut: "",
            run: |app, _w, cx| app.open_message_center(cx),
        },
        PaletteAction {
            id: "open-settings",
            label: "Open Settings".to_string(),
            category: "Workspace",
            keywords: "preferences theme updates ffmpeg privacy",
            shortcut: "⌘,",
            run: |app, _w, cx| {
                app.open_settings_and_refresh_review(cx);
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
                app.open_settings_and_refresh_review(cx);
                app.library_view_active = false;
                app.trigger_update_check(cx);
            },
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
            id: "theme-high-contrast",
            label: "Theme: High Contrast".to_string(),
            category: "Appearance",
            keywords: "color scheme accessibility dark black white",
            shortcut: "",
            run: |app, w, cx| apply_theme_mode("high-contrast", app, w, cx),
        },
        PaletteAction {
            id: "theme-auto",
            label: "Theme: Auto (System)".to_string(),
            category: "Appearance",
            keywords: "color scheme os default",
            shortcut: "",
            run: |app, w, cx| apply_theme_mode("auto", app, w, cx),
        },
    ]
}

fn score_action(act: &PaletteAction, tokens: &[&str], recent_rank: Option<usize>) -> Option<i32> {
    let label_lc = act.label.to_ascii_lowercase();
    let cat_lc = act.category.to_ascii_lowercase();
    let kw_lc = act.keywords.to_ascii_lowercase();
    let mut score = 0i32;
    for tok in tokens {
        if let Some(pos) = label_lc.find(tok) {
            if pos == 0 {
                score += 120;
            } else if label_lc[..pos]
                .chars()
                .last()
                .is_some_and(|c| !c.is_alphanumeric())
            {
                score += 90;
            } else {
                score += 65;
            }
        } else if cat_lc.contains(tok) {
            score += 40;
        } else if kw_lc.contains(tok) {
            score += 25;
        } else {
            return None;
        }
    }
    if let Some(r) = recent_rank {
        score += (12 - (r as i32 * 2)).max(0);
    }
    Some(score)
}

#[derive(Clone)]
struct PaletteSection {
    title: &'static str,
    is_recent: bool,
    items: Vec<(usize, PaletteAction)>,
}

fn build_sections(
    query: &str,
    recent_ids: &[&'static str],
) -> (Vec<PaletteAction>, Vec<PaletteSection>) {
    let all = all_palette_actions();
    let q = query.trim().to_ascii_lowercase();
    if !q.is_empty() {
        let tokens: Vec<&str> = q.split_whitespace().collect();
        let mut scored: Vec<(i32, usize, PaletteAction)> = all
            .into_iter()
            .enumerate()
            .filter_map(|(orig_i, act)| {
                let rec = recent_ids.iter().position(|id| *id == act.id);
                let s = score_action(&act, &tokens, rec)?;
                Some((s, orig_i, act))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        let flat: Vec<PaletteAction> = scored.into_iter().map(|(_, _, a)| a).collect();
        let items: Vec<(usize, PaletteAction)> = flat.iter().cloned().enumerate().collect();
        let sections = if items.is_empty() {
            Vec::new()
        } else {
            vec![PaletteSection {
                title: "Results",
                is_recent: false,
                items,
            }]
        };
        return (flat, sections);
    }

    let mut flat: Vec<PaletteAction> = Vec::new();
    let mut sections: Vec<PaletteSection> = Vec::new();
    let mut recent_items: Vec<(usize, PaletteAction)> = Vec::new();
    for rid in recent_ids.iter().take(4) {
        if let Some(act) = all.iter().find(|a| a.id == *rid) {
            let idx = flat.len();
            flat.push(act.clone());
            recent_items.push((idx, act.clone()));
        }
    }
    if !recent_items.is_empty() {
        sections.push(PaletteSection {
            title: "Recent",
            is_recent: true,
            items: recent_items,
        });
    }

    for &cat in CATEGORY_ORDER {
        let mut cat_items: Vec<(usize, PaletteAction)> = Vec::new();
        for act in all.iter().filter(|a| a.category == cat) {
            let idx = flat.len();
            flat.push(act.clone());
            cat_items.push((idx, act.clone()));
        }
        if !cat_items.is_empty() {
            sections.push(PaletteSection {
                title: cat,
                is_recent: false,
                items: cat_items,
            });
        }
    }

    (flat, sections)
}

fn render_highlighted_label(label: &str, query: &str, active: bool) -> AnyElement {
    let tokens: Vec<String> = query
        .trim()
        .to_ascii_lowercase()
        .split_whitespace()
        .filter(|t| !t.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    if tokens.is_empty() {
        return div()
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
            .child(label.to_string())
            .into_any_element();
    }

    let lc = label.to_ascii_lowercase();
    let mut best_span: Option<(usize, usize)> = None;
    for tok in &tokens {
        if let Some(start) = lc.find(tok.as_str()) {
            let end = start + tok.len();
            if best_span.is_none_or(|(bs, _)| start < bs) {
                best_span = Some((start, end));
            }
        }
    }

    let Some((start, end)) = best_span.filter(|(s, e)| {
        *e <= label.len() && label.is_char_boundary(*s) && label.is_char_boundary(*e)
    }) else {
        return div()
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
            .child(label.to_string())
            .into_any_element();
    };

    let prefix = label[..start].to_string();
    let matched = label[start..end].to_string();
    let suffix = label[end..].to_string();
    let base_color = if active {
        Palette::accent_text()
    } else {
        Palette::text()
    };

    div()
        .flex()
        .items_center()
        .text_xs()
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(base_color)
        .when(!prefix.is_empty(), |d| d.child(prefix))
        .child(
            div()
                .rounded(px(3.0))
                .px(px(1.5))
                .bg(Palette::accent_soft())
                .font_weight(FontWeight::BOLD)
                .text_color(Palette::accent_text())
                .child(matched),
        )
        .when(!suffix.is_empty(), |d| d.child(suffix))
        .into_any_element()
}

/// Independent GPUI view entity for the Command Palette modal so typing and arrow-key
/// navigation re-render only the palette overlay without invalidating `MediaShackApp`.
pub struct CommandPaletteView {
    app: WeakEntity<MediaShackApp>,
    input: Entity<InputState>,
    query: String,
    selected_idx: usize,
    recent_ids: Vec<&'static str>,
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
            recent_ids: Vec::new(),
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
        let len = build_sections(&self.query, &self.recent_ids).0.len();
        if len == 0 {
            self.selected_idx = 0;
            cx.notify();
            return;
        }
        if delta == isize::MIN {
            self.selected_idx = 0;
        } else if delta == isize::MAX {
            self.selected_idx = len - 1;
        } else {
            let next = (self.selected_idx as isize + delta).rem_euclid(len as isize);
            self.selected_idx = next as usize;
        }
        cx.notify();
    }

    pub fn selected_action(&self, _queue_view_active: bool) -> Option<PaletteAction> {
        let (actions, _) = build_sections(&self.query, &self.recent_ids);
        actions
            .get(self.selected_idx)
            .or_else(|| actions.first())
            .cloned()
    }

    fn record_recent(&mut self, id: &'static str) {
        self.recent_ids.retain(|&x| x != id);
        self.recent_ids.insert(0, id);
        self.recent_ids.truncate(6);
    }

    fn execute_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(act) = self.selected_action(false) {
            self.execute_action(act.id, act.run, window, cx);
        }
    }

    fn execute_action(
        &mut self,
        id: &'static str,
        run: fn(&mut MediaShackApp, &mut Window, &mut Context<MediaShackApp>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.record_recent(id);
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
        let (flat, sections) = build_sections(&self.query, &self.recent_ids);
        let total_results = flat.len();
        let has_query = !self.query.trim().is_empty();
        let sel = self.selected_idx.min(total_results.saturating_sub(1));
        let query_snapshot = self.query.clone();

        modal_backdrop(
            "cmd-palette-backdrop",
            cx.listener(|this, _, _, cx| {
                this.close(cx);
            }),
            div()
                .w(px(580.0))
                .max_h(px(500.0))
                .flex()
                .flex_col()
                .rounded(px(12.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::border_strong())
                .shadow_2xl()
                .overflow_hidden()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                // Header search row
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .h(px(50.0))
                        .px(px(14.0))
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
                        .when(has_query, |el| {
                            el.child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(Palette::muted())
                                    .child(format!(
                                        "{total_results} {}",
                                        if total_results == 1 {
                                            "match"
                                        } else {
                                            "matches"
                                        }
                                    )),
                            )
                            .child(
                                div()
                                    .id("cmd-palette-clear-query")
                                    .px(px(7.0))
                                    .py(px(2.5))
                                    .rounded(px(5.0))
                                    .cursor_pointer()
                                    .bg(Palette::surface_elevated())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .hover(|s| {
                                        s.bg(Palette::surface_elevated_hover())
                                            .border_color(Palette::border_strong())
                                    })
                                    .text_size(px(10.5))
                                    .text_color(Palette::text())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.reset_and_focus(window, cx);
                                    }))
                                    .child("Clear"),
                            )
                        })
                        .child(
                            div()
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .bg(Palette::surface_elevated())
                                .border_1()
                                .border_color(Palette::border())
                                .text_size(px(10.5))
                                .text_color(Palette::muted())
                                .child("Esc"),
                        ),
                )
                // Grouped command list
                .child(
                    div()
                        .id("cmd-palette-list")
                        .flex()
                        .flex_col()
                        .max_h(px(390.0))
                        .p(px(8.0))
                        .gap(px(6.0))
                        .when(sections.is_empty(), |d| {
                            d.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(4.0))
                                    .py(px(26.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::text())
                                            .child(format!(
                                                "No commands matching \"{}\"",
                                                query_snapshot.trim()
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(Palette::muted())
                                            .child("Try searching for a workspace mode, theme, or tool."),
                                    ),
                            )
                        })
                        .children(sections.into_iter().map(|sec| {
                            let is_recent = sec.is_recent;
                            let show_cat_pill = has_query || is_recent;
                            let q_for_sec = query_snapshot.clone();
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .when(!has_query, |d| {
                                    d.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .px(px(8.0))
                                            .pt(px(2.0))
                                            .pb(px(2.0))
                                            .child(
                                                div()
                                                    .text_size(px(10.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(Palette::muted())
                                                    .child(sec.title.to_ascii_uppercase()),
                                            )
                                            .when(is_recent, |hdr| {
                                                hdr.child(
                                                    div()
                                                        .id("cmd-palette-clear-recent")
                                                        .px(px(5.0))
                                                        .py(px(1.0))
                                                        .rounded(px(4.0))
                                                        .cursor_pointer()
                                                        .hover(|s| {
                                                            s.bg(Palette::hover_bg())
                                                                .text_color(Palette::text())
                                                        })
                                                        .text_size(px(10.0))
                                                        .text_color(Palette::muted())
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.recent_ids.clear();
                                                            this.selected_idx = 0;
                                                            cx.notify();
                                                        }))
                                                        .child("Clear"),
                                                )
                                            }),
                                    )
                                })
                                .children(sec.items.into_iter().map(|(flat_idx, act)| {
                                    let active = flat_idx == sel;
                                    let run = act.run;
                                    let act_id = act.id;
                                    let has_shortcut = !act.shortcut.is_empty();
                                    div()
                                        .id(SharedString::from(format!("pal-item-{flat_idx}")))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(10.0))
                                        .px(px(10.0))
                                        .py(px(7.0))
                                        .rounded(px(7.0))
                                        .cursor_pointer()
                                        .bg(if active {
                                            Palette::accent_soft()
                                        } else {
                                            rgba(0x00000000)
                                        })
                                        .border_1()
                                        .border_color(if active {
                                            Palette::accent_border()
                                        } else {
                                            rgba(0x00000000)
                                        })
                                        .hover(|s| s.bg(Palette::surface_elevated()))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.execute_action(act_id, run, window, cx);
                                        }))
                                        .child(render_highlighted_label(
                                            &act.label,
                                            &q_for_sec,
                                            active,
                                        ))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.0))
                                                .flex_shrink_0()
                                                .when(show_cat_pill, |r| {
                                                    r.child(
                                                        div()
                                                            .px(px(6.0))
                                                            .py(px(1.5))
                                                            .rounded_full()
                                                            .bg(Palette::surface_elevated())
                                                            .text_size(px(10.0))
                                                            .text_color(Palette::muted())
                                                            .child(act.category),
                                                    )
                                                })
                                                .when(has_shortcut, |r| {
                                                    r.child(
                                                        div()
                                                            .px(px(5.0))
                                                            .py(px(1.5))
                                                            .rounded(px(4.0))
                                                            .bg(Palette::surface_elevated())
                                                            .border_1()
                                                            .border_color(Palette::border())
                                                            .text_size(px(10.0))
                                                            .text_color(Palette::muted())
                                                            .child(act.shortcut),
                                                    )
                                                }),
                                        )
                                }))
                        }))
                        .overflow_y_scrollbar(),
                )
                // Footer hints bar
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .px(px(14.0))
                        .py(px(7.0))
                        .bg(Palette::surface_elevated())
                        .border_t_1()
                        .border_color(Palette::border())
                        .text_size(px(10.5))
                        .text_color(Palette::muted())
                        .child("↑↓ navigate · ↵ run · esc close")
                        .child("⌘P / Ctrl+P toggle palette"),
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
        if self.active_tab().is_some_and(|tab| tab.tab_type == mode) {
            return;
        }
        self.persist_workspace_mode(qid.clone(), mode, cx);
        self.transcode.tab_setup_sync.update_tab_type(&qid, mode);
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
    }

    pub(in crate::ui) fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette.palette_open = true;
        self.palette
            .palette_view
            .update(cx, |v, cx| v.reset_and_focus(window, cx));
        cx.notify();
    }
}
