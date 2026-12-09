use super::SaveNameKind;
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

#[derive(Clone)]
pub struct PaletteAction {
    pub id: &'static str,
    pub label: String,
    pub category: &'static str,
    pub shortcut: &'static str,
    pub run: fn(&mut MediaShackApp, &mut Window, &mut Context<MediaShackApp>),
}

pub(super) fn build_palette_actions(queue_view_active: bool, query: &str) -> Vec<PaletteAction> {
    let mut items = vec![
        PaletteAction {
            id: "cmd-new-tab",
            label: "New Queue Tab".to_string(),
            category: "Tabs",
            shortcut: "",
            run: |app, _w, cx| {
                app.persist_selected_ids();
                app.settings.settings_open = false;
                if let Ok(t) = app.backend.create_queue_tab(None, Some(TabType::Encode)) {
                    app.tab_rows_cache
                        .insert(t.id, std::sync::Arc::new(Vec::new()));
                }
                app.selected_ids.clear();
                app.reload_meta_only(cx);
            },
        },
        PaletteAction {
            id: "cmd-rename-tab",
            label: "Rename Active Tab".to_string(),
            category: "Tabs",
            shortcut: "",
            run: |app, w, cx| app.open_rename_active_tab(w, cx),
        },
        PaletteAction {
            id: "cmd-mode-explore",
            label: "Switch Active Tab to Explore".to_string(),
            category: "Mode",
            shortcut: "",
            run: |app, _w, cx| app.switch_active_tab_mode(TabType::Explore, cx),
        },
        PaletteAction {
            id: "cmd-mode-encode",
            label: "Switch Active Tab to Transcode".to_string(),
            category: "Mode",
            shortcut: "",
            run: |app, _w, cx| app.switch_active_tab_mode(TabType::Encode, cx),
        },
        PaletteAction {
            id: "cmd-mode-organize",
            label: "Switch Active Tab to Organize & Deduplicate".to_string(),
            category: "Mode",
            shortcut: "",
            run: |app, _w, cx| app.switch_active_tab_mode(TabType::Organize, cx),
        },
        PaletteAction {
            id: "cmd-mode-repair",
            label: "Switch Active Tab to Video Repair".to_string(),
            category: "Mode",
            shortcut: "",
            run: |app, _w, cx| app.switch_active_tab_mode(TabType::Repair, cx),
        },
        PaletteAction {
            id: "cmd-queue-view",
            label: if queue_view_active {
                "Back to Video List".to_string()
            } else {
                "Open Active Tab Encode Queue".to_string()
            },
            category: "View",
            shortcut: "",
            run: |app, _w, cx| {
                app.transcode.queue_view_active = !app.transcode.queue_view_active;
                if app.transcode.queue_view_active {
                    app.transcode.stats_view_active = false;
                    app.library_view_active = false;
                }
                cx.notify();
            },
        },
        PaletteAction {
            id: "cmd-stats-view",
            label: "Toggle Encode Savings Statistics".to_string(),
            category: "View",
            shortcut: "",
            run: |app, _w, cx| {
                app.transcode.stats_view_active = !app.transcode.stats_view_active;
                if app.transcode.stats_view_active {
                    app.transcode.queue_view_active = false;
                    app.library_view_active = false;
                }
                cx.notify();
            },
        },
        PaletteAction {
            id: "cmd-library-view",
            label: "Open Catalog Library & Collections".to_string(),
            category: "View",
            shortcut: "",
            run: |app, _w, cx| {
                app.library_view_active = !app.library_view_active;
                if app.library_view_active {
                    app.settings.settings_open = false;
                    app.transcode.stats_view_active = false;
                    app.transcode.queue_view_active = false;
                    app.refresh_library_data(cx);
                }
                cx.notify();
            },
        },
        PaletteAction {
            id: "cmd-tasks-modal",
            label: "Open Task Manager & Visual Cache Budgets".to_string(),
            category: "System",
            shortcut: "",
            run: |app, _w, cx| {
                app.tasks_modal_open = !app.tasks_modal_open;
                if app.tasks_modal_open {
                    app.refresh_tasks_and_cache(cx);
                }
                cx.notify();
            },
        },
        PaletteAction {
            id: "cmd-settings",
            label: "Toggle Application Settings".to_string(),
            category: "System",
            shortcut: "",
            run: |app, _w, cx| {
                app.settings.settings_open = !app.settings.settings_open;
                cx.notify();
            },
        },
        PaletteAction {
            id: "cmd-start-all-ready",
            label: "Start / Resume All Ready Queues".to_string(),
            category: "Queue",
            shortcut: "",
            run: |app, _w, cx| app.run_start_all_ready_queues(None, cx),
        },
        PaletteAction {
            id: "cmd-preflight",
            label: "Run Output Preflight & Capability Check".to_string(),
            category: "Queue",
            shortcut: "",
            run: |app, _w, cx| app.run_active_preflight_check(cx),
        },
        PaletteAction {
            id: "cmd-save-preset",
            label: "Save Current Recipe as Named Preset…".to_string(),
            category: "Presets",
            shortcut: "",
            run: |app, w, cx| app.open_save_name_modal(SaveNameKind::Preset, w, cx),
        },
        PaletteAction {
            id: "cmd-save-profile",
            label: "Save Tab Setup as Workflow Profile…".to_string(),
            category: "Presets",
            shortcut: "",
            run: |app, w, cx| app.open_save_name_modal(SaveNameKind::Profile, w, cx),
        },
        PaletteAction {
            id: "cmd-reset-filters",
            label: "Reset All Search & Column Filters".to_string(),
            category: "Filters",
            shortcut: "",
            run: |app, w, cx| {
                app.reset_all_filters();
                app.filter.search_query.clear();
                app.filter.search_input.update(cx, |s, cx| s.set_value("", w, cx));
                app.rebuild_filtered_cache();
                cx.notify();
            },
        },
        PaletteAction {
            id: "cmd-clear-selection",
            label: "Clear Checked Rows Selection".to_string(),
            category: "Selection",
            shortcut: "",
            run: |app, _w, cx| {
                app.selected_ids.clear();
                app.persist_selected_ids();
                app.rebuild_filtered_cache();
                cx.notify();
            },
        },
    ];

    let q = query.trim().to_ascii_lowercase();
    if !q.is_empty() {
        items.retain(|it| {
            it.label.to_ascii_lowercase().contains(&q)
                || it.category.to_ascii_lowercase().contains(&q)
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
        queue_view_active: bool,
        cx: &mut Context<Self>,
    ) {
        let len = build_palette_actions(queue_view_active, &self.query).len();
        if delta > 0 {
            let max_i = len.saturating_sub(1);
            self.selected_idx = (self.selected_idx + delta as usize).min(max_i);
        } else if delta < 0 {
            self.selected_idx = self.selected_idx.saturating_sub((-delta) as usize);
        }
        cx.notify();
    }

    pub fn selected_action(&self, queue_view_active: bool) -> Option<PaletteAction> {
        let actions = build_palette_actions(queue_view_active, &self.query);
        actions
            .get(self.selected_idx)
            .or_else(|| actions.first())
            .cloned()
    }

    fn execute_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let queue_view_active = self
            .app
            .upgrade()
            .map(|e| e.read(cx).transcode.queue_view_active)
            .unwrap_or(false);
        if let Some(act) = self.selected_action(queue_view_active) {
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
        let queue_view_active = self
            .app
            .upgrade()
            .map(|e| e.read(cx).transcode.queue_view_active)
            .unwrap_or(false);
        let actions = build_palette_actions(queue_view_active, &self.query);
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
        if let Err(err) = self.backend.set_queue_tab_type(&qid, mode) {
            self.set_error(err);
        } else {
            self.reload_meta_only(cx);
        }
    }

    pub(in crate::ui) fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette.palette_open = true;
        self.palette
            .palette_view
            .update(cx, |v, cx| v.reset_and_focus(window, cx));
        cx.notify();
    }
}
