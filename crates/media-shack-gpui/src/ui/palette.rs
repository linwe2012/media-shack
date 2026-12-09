use super::app_shell::MediaShackApp;
use crate::models::{ContainerFormat, PresetFamily, TabType, VideoCodec};
use crate::queue_ops::StartQueueResponse;
use crate::ui::components::{lucide_icon, modal_backdrop, modal_btn};
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{Sizable, Size as ComponentSize};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveNameKind {
    Preset,
    Profile,
}

#[derive(Debug, Clone)]
pub struct PendingCleanupConsent {
    pub response: StartQueueResponse,
    /// When `Some(qid)`, single-tab enqueue for `job_ids`; when `None`, `start_all_ready_queues`.
    pub queue_id: Option<String>,
    pub job_ids: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ReplaceLargerModalState {
    pub job_id: String,
    pub src_name: String,
    pub dest_name: String,
    pub input_bytes: u64,
    pub output_bytes: u64,
    pub dont_ask_again: bool,
    /// `false` = this session, `true` = forever (persisted in Settings).
    pub scope_forever: bool,
    pub close_detail_on_confirm: bool,
}

#[derive(Clone)]
pub struct PaletteAction {
    pub id: &'static str,
    pub label: String,
    pub category: &'static str,
    pub shortcut: &'static str,
    pub run: fn(&mut MediaShackApp, &mut Window, &mut Context<MediaShackApp>),
}

impl MediaShackApp {
    pub(super) fn palette_actions(&self) -> Vec<PaletteAction> {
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
                label: if self.transcode.queue_view_active {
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

        let q = self.palette.palette_query.trim().to_ascii_lowercase();
        if !q.is_empty() {
            items.retain(|it| {
                it.label.to_ascii_lowercase().contains(&q)
                    || it.category.to_ascii_lowercase().contains(&q)
            });
        }
        items
    }

    pub(super) fn switch_active_tab_mode(&mut self, mode: TabType, cx: &mut Context<Self>) {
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

    pub(super) fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette.palette_open = true;
        self.palette.palette_query.clear();
        self.palette.palette_selected_idx = 0;
        self.palette.palette_input.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn open_rename_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab().cloned() else {
            return;
        };
        let cur = tab.name.clone();
        self.palette.rename_tab_id = Some(tab.id);
        self.palette.rename_tab_input.update(cx, |s, cx| {
            s.set_value(cur, window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn open_save_name_modal(
        &mut self,
        kind: SaveNameKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.palette.save_name_kind = Some(kind);
        self.palette.save_name_input.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn render_phase1_modals(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut overlays: Vec<AnyElement> = Vec::new();
        if self.palette.palette_open {
            overlays.push(self.render_command_palette_modal(cx).into_any_element());
        }
        if self.palette.rename_tab_id.is_some() {
            overlays.push(self.render_rename_tab_modal(cx).into_any_element());
        }
        if self.palette.save_name_kind.is_some() {
            overlays.push(self.render_save_name_modal(cx).into_any_element());
        }
        if self.transcode.pending_cleanup_consent.is_some() {
            overlays.push(self.render_cleanup_consent_modal(cx).into_any_element());
        }
        if self.transcode.replace_larger_modal.is_some() {
            overlays.push(self.render_replace_larger_modal(cx).into_any_element());
        }
        if self.transcode.job_edit_id.is_some() {
            overlays.push(self.render_job_edit_modal(cx).into_any_element());
        }
        if self.transcode.batch_resolve_open {
            overlays.push(self.render_batch_resolve_modal(cx).into_any_element());
        }
        if self.confirm_quit_open {
            overlays.push(self.render_confirm_quit_modal(cx).into_any_element());
        }
        overlays
    }

    fn render_command_palette_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let actions = self.palette_actions();
        let sel = self
            .palette.palette_selected_idx
            .min(actions.len().saturating_sub(1));

        modal_backdrop(
            "cmd-palette-backdrop",
            cx.listener(|this, _, _, cx| {
                this.palette.palette_open = false;
                cx.notify();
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
                                    Input::new(&self.palette.palette_input)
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
                                    this.palette.palette_open = false;
                                    (run)(this, window, cx);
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

    fn render_rename_tab_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let qid = self.palette.rename_tab_id.clone().unwrap_or_default();
        modal_backdrop(
            "rename-tab-backdrop",
            cx.listener(|this, _, _, cx| {
                this.palette.rename_tab_id = None;
                cx.notify();
            }),
            div()
                .w(px(380.0))
                .p(px(16.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .rounded(px(12.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::border_strong())
                .shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(Palette::text())
                        .child("Rename Tab"),
                )
                .child(Input::new(&self.palette.rename_tab_input).with_size(ComponentSize::Small))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(8.0))
                        .child(modal_btn(
                            "rename-cancel",
                            "Cancel",
                            false,
                            cx.listener(|this, _, _, cx| {
                                this.palette.rename_tab_id = None;
                                cx.notify();
                            }),
                        ))
                        .child(modal_btn(
                            "rename-commit",
                            "Save Name",
                            true,
                            cx.listener(move |this, _, _, cx| {
                                let name = this.palette.rename_tab_input.read(cx).value().to_string();
                                if let Err(err) = this.backend.rename_queue_tab(&qid, &name) {
                                    this.set_error(err);
                                } else {
                                    this.palette.rename_tab_id = None;
                                    this.reload_meta_only(cx);
                                }
                                cx.notify();
                            }),
                        )),
                ),
        )
    }

    fn render_save_name_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let kind = self.palette.save_name_kind.unwrap_or(SaveNameKind::Preset);
        let title = if kind == SaveNameKind::Preset {
            "Save Encoding Preset"
        } else {
            "Save Workflow Profile"
        };
        modal_backdrop(
            "save-name-backdrop",
            cx.listener(|this, _, _, cx| {
                this.palette.save_name_kind = None;
                cx.notify();
            }),
            div()
                .w(px(380.0))
                .p(px(16.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .rounded(px(12.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::border_strong())
                .shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(Palette::text())
                        .child(title),
                )
                .child(Input::new(&self.palette.save_name_input).with_size(ComponentSize::Small))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(8.0))
                        .child(modal_btn(
                            "save-name-cancel",
                            "Cancel",
                            false,
                            cx.listener(|this, _, _, cx| {
                                this.palette.save_name_kind = None;
                                cx.notify();
                            }),
                        ))
                        .child(modal_btn(
                            "save-name-commit",
                            "Save",
                            true,
                            cx.listener(move |this, _, _, cx| {
                                let name = this.palette.save_name_input.read(cx).value().to_string();
                                let Some(tab) = this.active_tab().cloned() else {
                                    return;
                                };
                                let res = if kind == SaveNameKind::Preset {
                                    this.backend
                                        .save_named_preset(&name, &tab.recipe)
                                        .map(|p| format!("Saved preset '{}'.", p.name))
                                } else {
                                    this.backend
                                        .save_profile_from_queue(&tab.id, &name, None)
                                        .map(|p| format!("Saved workflow profile '{}'.", p.name))
                                };
                                match res {
                                    Ok(msg) => {
                                        this.palette.save_name_kind = None;
                                        this.set_status(msg);
                                        this.reload_meta_only(cx);
                                    }
                                    Err(err) => {
                                        this.set_error(err);
                                        cx.notify();
                                    }
                                }
                            }),
                        )),
                ),
        )
    }

    fn render_cleanup_consent_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(pending) = self.transcode.pending_cleanup_consent.clone() else {
            return div().into_any_element();
        };
        let count = pending.response.consent_jobs.len();
        let total = super::app_shell::format_bytes_pub(pending.response.consent_total_bytes);

        modal_backdrop(
            "consent-backdrop",
            cx.listener(|this, _, _, cx| {
                this.transcode.pending_cleanup_consent = None;
                cx.notify();
            }),
            div()
                .w(px(460.0))
                .p(px(18.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .rounded(px(12.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::warn())
                .shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(lucide_icon(IconName::TriangleAlert, 16.0, Palette::warn()))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child("Confirm Automatic Original Trash Policy"),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::muted())
                        .child(format!(
                            "{count} job(s) totaling {total} will automatically move each verified original file to recoverable OS Trash after its encoded output passes verification."
                        )),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(8.0))
                        .child(modal_btn(
                            "consent-cancel",
                            "Cancel",
                            false,
                            cx.listener(|this, _, _, cx| {
                                this.transcode.pending_cleanup_consent = None;
                                cx.notify();
                            }),
                        ))
                        .child(modal_btn(
                            "consent-confirm",
                            "Confirm & Start Encoding",
                            true,
                            cx.listener(move |this, _, _, cx| {
                                let p = pending.clone();
                                this.transcode.pending_cleanup_consent = None;
                                match p.queue_id {
                                    Some(qid) if p.job_ids.is_empty() => {
                                        this.run_start_queue_with_consent(&qid, Some(true), cx)
                                    }
                                    Some(qid) => this.run_enqueue_with_consent(&qid, &p.job_ids, Some(true), cx),
                                    None => this.run_start_all_ready_queues(Some(true), cx),
                                }
                            }),
                        )),
                ),
        )
        .into_any_element()
    }

    pub(super) fn execute_replace_original_for_job(
        &mut self,
        job_id: &str,
        src_name: &str,
        close_detail: bool,
        cx: &mut Context<Self>,
    ) {
        self.release_inline_preview_handles();
        match self.backend.replace_original_with_completed_output(job_id) {
            Ok(_) => {
                if close_detail {
                    self.transcode.detail_job_id = None;
                    self.set_status(format!(
                        "Replaced original \"{src_name}\" with encoded output."
                    ));
                    self.reload_meta_only(cx);
                } else {
                    self.set_status(format!(
                        "Replaced original \"{src_name}\" with encoded output."
                    ));
                    self.reload_active_queue_data(cx);
                }
            }
            Err(e) => self.set_error(e),
        }
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn request_replace_original_for_job(
        &mut self,
        job_id: String,
        src_name: String,
        dest_name: String,
        input_bytes: u64,
        output_bytes: u64,
        close_detail_on_confirm: bool,
        cx: &mut Context<Self>,
    ) {
        let is_larger = output_bytes > 0 && input_bytes > 0 && output_bytes > input_bytes;
        if is_larger
            && self.settings.ui_settings.confirm_replace_larger
            && !self.transcode.skip_confirm_replace_larger_session
        {
            self.transcode.replace_larger_modal = Some(ReplaceLargerModalState {
                job_id,
                src_name,
                dest_name,
                input_bytes,
                output_bytes,
                dont_ask_again: false,
                scope_forever: false,
                close_detail_on_confirm,
            });
            cx.notify();
            return;
        }
        self.execute_replace_original_for_job(&job_id, &src_name, close_detail_on_confirm, cx);
    }

    fn render_replace_larger_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(state) = self.transcode.replace_larger_modal.clone() else {
            return div().into_any_element();
        };
        let inp_str = super::app_shell::format_bytes_pub(state.input_bytes);
        let out_str = super::app_shell::format_bytes_pub(state.output_bytes);
        let diff_bytes = state.output_bytes.saturating_sub(state.input_bytes);
        let diff_str = super::app_shell::format_bytes_pub(diff_bytes);
        let pct_larger = if state.input_bytes > 0 {
            ((diff_bytes as f64 / state.input_bytes as f64) * 100.0).round() as u64
        } else {
            0
        };
        let dont_ask = state.dont_ask_again;
        let scope_forever = state.scope_forever;

        modal_backdrop(
            "replace-larger-backdrop",
            cx.listener(|this, _, _, cx| {
                this.transcode.replace_larger_modal = None;
                cx.notify();
            }),
            div()
                .w(px(470.0))
                .p(px(18.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .rounded(px(12.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::warn())
                .shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(lucide_icon(IconName::TriangleAlert, 16.0, Palette::warn()))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child("Replace with larger output?"),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::text())
                        .child(format!(
                            "The encoded output \"{}\" is larger than the original file \"{}\".",
                            state.dest_name, state.src_name
                        )),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(8.0))
                        .bg(Palette::warn().opacity(0.12))
                        .border_1()
                        .border_color(Palette::warn().opacity(0.45))
                        .child(
                            div()
                                .text_xs()
                                .text_color(Palette::text())
                                .child(format!("{inp_str} -> {out_str}")),
                        )
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::warn())
                                .child(format!("+{pct_larger}% larger (+{diff_str})")),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::muted())
                        .child("If you continue, the original file will be moved to Trash and replaced by this larger output in the original folder."),
                )
                .child(
                    div()
                        .pt(px(8.0))
                        .border_t_1()
                        .border_color(Palette::border())
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id("replace-larger-dont-ask")
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(m) = this.transcode.replace_larger_modal.as_mut() {
                                        m.dont_ask_again = !m.dont_ask_again;
                                    }
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .w(px(15.0))
                                        .h(px(15.0))
                                        .rounded(px(4.0))
                                        .border_1()
                                        .border_color(if dont_ask {
                                            Palette::accent()
                                        } else {
                                            Palette::border()
                                        })
                                        .bg(if dont_ask {
                                            Palette::accent()
                                        } else {
                                            Palette::surface_elevated()
                                        })
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(10.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(Palette::accent_fg())
                                        .child(if dont_ask { "✓" } else { "" }),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(Palette::text())
                                        .child("Don't ask again when replacing with a larger output"),
                                ),
                        )
                        .when(dont_ask, |d| {
                            d.child(
                                div()
                                    .pl(px(23.0))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(3.0))
                                            .p(px(2.0))
                                            .rounded(px(7.0))
                                            .bg(Palette::surface_elevated())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .child(
                                                div()
                                                    .id("replace-larger-scope-session")
                                                    .px(px(8.0))
                                                    .py(px(3.0))
                                                    .rounded(px(5.0))
                                                    .cursor_pointer()
                                                    .text_size(px(11.0))
                                                    .font_weight(if !scope_forever {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::NORMAL
                                                    })
                                                    .bg(if !scope_forever {
                                                        Palette::surface()
                                                    } else {
                                                        Palette::surface_elevated()
                                                    })
                                                    .text_color(if !scope_forever {
                                                        Palette::text()
                                                    } else {
                                                        Palette::muted()
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if let Some(m) = this.transcode.replace_larger_modal.as_mut() {
                                                            m.scope_forever = false;
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child("This session"),
                                            )
                                            .child(
                                                div()
                                                    .id("replace-larger-scope-forever")
                                                    .px(px(8.0))
                                                    .py(px(3.0))
                                                    .rounded(px(5.0))
                                                    .cursor_pointer()
                                                    .text_size(px(11.0))
                                                    .font_weight(if scope_forever {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::NORMAL
                                                    })
                                                    .bg(if scope_forever {
                                                        Palette::surface()
                                                    } else {
                                                        Palette::surface_elevated()
                                                    })
                                                    .text_color(if scope_forever {
                                                        Palette::text()
                                                    } else {
                                                        Palette::muted()
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if let Some(m) = this.transcode.replace_larger_modal.as_mut() {
                                                            m.scope_forever = true;
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child("Forever"),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(Palette::muted())
                                            .child("You can turn this back on in Settings."),
                                    ),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(8.0))
                        .child(modal_btn(
                            "replace-larger-cancel",
                            "Cancel",
                            false,
                            cx.listener(|this, _, _, cx| {
                                this.transcode.replace_larger_modal = None;
                                cx.notify();
                            }),
                        ))
                        .child(
                            div()
                                .id("replace-larger-confirm")
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(7.0))
                                .cursor_pointer()
                                .bg(Palette::warn())
                                .hover(|s| s.opacity(0.9))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(gpui::rgb(0x141414))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let Some(m) = this.transcode.replace_larger_modal.take() else {
                                        return;
                                    };
                                    if m.dont_ask_again {
                                        if m.scope_forever {
                                            this.settings.ui_settings.confirm_replace_larger = false;
                                            this.transcode.skip_confirm_replace_larger_session = false;
                                            this.persist_settings();
                                        } else {
                                            this.transcode.skip_confirm_replace_larger_session = true;
                                        }
                                    }
                                    this.execute_replace_original_for_job(
                                        &m.job_id,
                                        &m.src_name,
                                        m.close_detail_on_confirm,
                                        cx,
                                    );
                                }))
                                .child("Replace Anyway"),
                        ),
                ),
        )
        .into_any_element()
    }

    fn render_confirm_quit_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let suspended_cnt = self.backend.suspended_job_count();
        let (title_text, body_text) = if suspended_cnt > 0 {
            (
                "Suspended Transcoding Tasks",
                format!(
                    "You have {suspended_cnt} suspended transcoding task(s). Closing Media Shack will terminate them and any suspended tasks will have to restart from the beginning."
                ),
            )
        } else {
            (
                "Active Encode in Progress",
                "An encode or queue is currently running. Stop active encodes and quit Media Shack?"
                    .to_string(),
            )
        };
        modal_backdrop(
            "confirm-quit-backdrop",
            cx.listener(|this, _, _, cx| {
                this.confirm_quit_open = false;
                cx.notify();
            }),
            div()
                .w(px(440.0))
                .p(px(18.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .rounded(px(12.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::warn())
                .shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(lucide_icon(IconName::TriangleAlert, 16.0, Palette::warn()))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::text())
                                .child(title_text),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::muted())
                        .child(body_text),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(8.0))
                        .child(modal_btn(
                            "quit-keep-encoding",
                            "Keep Encoding",
                            false,
                            cx.listener(|this, _, _, cx| {
                                this.confirm_quit_open = false;
                                cx.notify();
                            }),
                        ))
                        .child(modal_btn(
                            "quit-stop-and-exit",
                            "Stop & Quit",
                            true,
                            cx.listener(|this, _, _, cx| {
                                let _ = this.backend.stop_for_quit();
                                cx.quit();
                            }),
                        )),
                ),
        )
    }

    fn render_job_edit_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(job_id) = self.transcode.job_edit_id.clone() else {
            return div().into_any_element();
        };
        let r = self.transcode.job_edit_recipe.clone();
        modal_backdrop(
            "job-edit-backdrop",
            cx.listener(|this, _, _, cx| {
                this.transcode.job_edit_id = None;
                cx.notify();
            }),
            div()
                .w(px(460.0))
                .p(px(18.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .rounded(px(12.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::border_strong())
                .shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(Palette::text())
                        .child("Edit Pending Job Recipe & Destination"),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(6.0))
                        .children(
                            [(VideoCodec::Hevc, "HEVC"), (VideoCodec::Av1, "AV1")]
                                .into_iter()
                                .map(|(codec, lbl)| {
                                    let on = r.codec == codec;
                                    div()
                                        .id(SharedString::from(format!("je-codec-{lbl}")))
                                        .px(px(10.0))
                                        .py(px(5.0))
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
                                            Palette::text()
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.transcode.job_edit_recipe.codec = codec;
                                            let (mn, mx) = codec.crf_range();
                                            this.transcode.job_edit_recipe.crf =
                                                this.transcode.job_edit_recipe.crf.clamp(mn, mx);
                                            cx.notify();
                                        }))
                                        .child(lbl)
                                }),
                        )
                        .children(
                            [(ContainerFormat::Mkv, "MKV"), (ContainerFormat::Mp4, "MP4")]
                                .into_iter()
                                .map(|(cont, lbl)| {
                                    let on = r.container == cont;
                                    div()
                                        .id(SharedString::from(format!("je-cont-{lbl}")))
                                        .px(px(10.0))
                                        .py(px(5.0))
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
                                            Palette::text()
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.transcode.job_edit_recipe.container = cont;
                                            cx.notify();
                                        }))
                                        .child(lbl)
                                }),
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
                                .child(format!("Quality CRF: {}", r.crf)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(modal_btn(
                                    "je-crf-dec",
                                    "−",
                                    false,
                                    cx.listener(|this, _, _, cx| {
                                        let (mn, _) = this.transcode.job_edit_recipe.codec.crf_range();
                                        this.transcode.job_edit_recipe.crf =
                                            this.transcode.job_edit_recipe.crf.saturating_sub(1).max(mn);
                                        cx.notify();
                                    }),
                                ))
                                .child(modal_btn(
                                    "je-crf-inc",
                                    "+",
                                    false,
                                    cx.listener(|this, _, _, cx| {
                                        let (_, mx) = this.transcode.job_edit_recipe.codec.crf_range();
                                        this.transcode.job_edit_recipe.crf =
                                            (this.transcode.job_edit_recipe.crf + 1).min(mx);
                                        cx.notify();
                                    }),
                                ))
                                .child(modal_btn(
                                    "je-remux",
                                    if r.family == PresetFamily::Remux {
                                        "Mode: Remux"
                                    } else {
                                        "Mode: Archive"
                                    },
                                    false,
                                    cx.listener(|this, _, _, cx| {
                                        this.transcode.job_edit_recipe.family =
                                            if this.transcode.job_edit_recipe.family == PresetFamily::Remux {
                                                PresetFamily::Archive
                                            } else {
                                                PresetFamily::Remux
                                            };
                                        cx.notify();
                                    }),
                                )),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_xs()
                                .text_color(Palette::muted())
                                .child("Custom Destination Path"),
                        )
                        .child(
                            Input::new(&self.transcode.job_edit_dest_input).with_size(ComponentSize::Small),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(8.0))
                        .child(modal_btn(
                            "je-cancel",
                            "Cancel",
                            false,
                            cx.listener(|this, _, _, cx| {
                                this.transcode.job_edit_id = None;
                                cx.notify();
                            }),
                        ))
                        .child(modal_btn(
                            "je-save",
                            "Apply Job Changes",
                            true,
                            cx.listener(move |this, _, _, cx| {
                                let dest_txt =
                                    this.transcode.job_edit_dest_input.read(cx).value().trim().to_string();
                                let patch = crate::queue_ops::PendingJobPatch {
                                    recipe: Some(this.transcode.job_edit_recipe.clone()),
                                    compat_overrides: None,
                                    destination_path: if dest_txt.is_empty() {
                                        None
                                    } else {
                                        Some(dest_txt)
                                    },
                                };
                                match this.backend.update_pending_job(&job_id, patch) {
                                    Ok(_) => {
                                        this.transcode.job_edit_id = None;
                                        this.transcode.detail_job_id = None;
                                        this.reload_meta_only(cx);
                                        let qid = this.active_queue_id();
                                        this.ensure_tab_rows_loaded(&qid, true, cx);
                                        this.set_status("Updated pending job settings.");
                                    }
                                    Err(err) => this.set_error(err),
                                }
                                cx.notify();
                            }),
                        )),
                ),
        )
        .into_any_element()
    }

    fn render_batch_resolve_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.transcode.batch_resolve_job_ids.len();
        let ids_pub = self.transcode.batch_resolve_job_ids.clone();
        let ids_rep = self.transcode.batch_resolve_job_ids.clone();
        let ids_rev = self.transcode.batch_resolve_job_ids.clone();
        let ids_tr = self.transcode.batch_resolve_job_ids.clone();
        let ids_tr_perm = self.transcode.batch_resolve_job_ids.clone();
        let candidates = &self.transcode.batch_resolve_candidates;
        let eligible_count = candidates.iter().filter(|c| c.eligible).count();
        let reclaim_bytes: u64 = candidates
            .iter()
            .filter(|c| c.eligible)
            .map(|c| c.input_bytes)
            .sum();
        let any_trash_unsupported = candidates.iter().any(|c| c.eligible && !c.trash_supported);

        modal_backdrop(
            "batch-res-backdrop",
            cx.listener(|this, _, _, cx| {
                this.transcode.batch_resolve_open = false;
                this.transcode.batch_resolve_confirm_perm_delete = false;
                this.transcode.batch_resolve_gen = this.transcode.batch_resolve_gen.wrapping_add(1);
                cx.notify();
            }),
            div()
                .w(px(560.0))
                .max_h(px(620.0))
                .p(px(18.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .rounded(px(12.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::border_strong())
                .shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(Palette::text())
                        .child(format!("Review & Resolve Outputs ({count} selected)")),
                )
                .when(self.transcode.batch_resolve_loading, |d| {
                    d.child(
                        div()
                            .p(px(10.0))
                            .rounded(px(8.0))
                            .bg(Palette::surface_elevated())
                            .border_1()
                            .border_color(Palette::border())
                            .text_xs()
                            .text_color(Palette::muted())
                            .child("Loading cleanup eligibility & volume trash support…"),
                    )
                })
                .when_some(self.transcode.batch_resolve_error.as_ref(), |d, err| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .p(px(10.0))
                            .rounded(px(8.0))
                            .bg(Palette::danger_soft())
                            .border_1()
                            .border_color(Palette::danger())
                            .text_xs()
                            .child(
                                div()
                                    .flex_1()
                                    .text_color(Palette::danger())
                                    .child(format!("Failed to load cleanup candidates: {err}")),
                            )
                            .child(modal_btn(
                                "br-retry-cands",
                                "Retry",
                                false,
                                cx.listener(|this, _, _, cx| {
                                    this.refresh_batch_resolve_candidates(cx);
                                    cx.notify();
                                }),
                            )),
                    )
                })
                .when(!self.transcode.batch_resolve_loading && self.transcode.batch_resolve_error.is_none() && !candidates.is_empty(), |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .p(px(10.0))
                            .rounded(px(8.0))
                            .bg(Palette::surface_elevated())
                            .border_1()
                            .border_color(if any_trash_unsupported {
                                Palette::warn()
                            } else {
                                Palette::border()
                            })
                            .text_xs()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(format!(
                                        "Original Cleanup Candidates: {eligible_count} / {} eligible · Reclaim {}",
                                        candidates.len(),
                                        super::app_shell::format_bytes_pub(reclaim_bytes)
                                    )),
                            )
                            .child(
                                div()
                                    .id("br-cleanup-list")
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.0))
                                    .max_h(px(160.0))
                                    .children(candidates.iter().enumerate().map(|(i, c)| {
                                        let saved = c.input_bytes.saturating_sub(c.output_bytes);
                                        div()
                                            .id(SharedString::from(format!("br-cand-{i}")))
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.0))
                                            .px(px(8.0))
                                            .py(px(4.0))
                                            .rounded(px(6.0))
                                            .bg(Palette::canvas())
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(6.0))
                                                    .child(
                                                        div()
                                                            .text_color(Palette::text())
                                                            .truncate()
                                                            .child(c.source_path.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .text_color(if c.eligible {
                                                                if c.trash_supported {
                                                                    Palette::ok()
                                                                } else {
                                                                    Palette::warn()
                                                                }
                                                            } else {
                                                                Palette::muted()
                                                            })
                                                            .child(if !c.eligible {
                                                                "Ineligible".to_string()
                                                            } else if !c.trash_supported {
                                                                format!(
                                                                    "No OS Trash · −{}",
                                                                    super::app_shell::format_bytes_pub(saved)
                                                                )
                                                            } else {
                                                                format!(
                                                                    "Eligible · −{}",
                                                                    super::app_shell::format_bytes_pub(saved)
                                                                )
                                                            }),
                                                    ),
                                            )
                                            .when_some(c.ineligibility_reason.as_ref(), |b, reason| {
                                                b.child(div().text_color(Palette::muted()).child(reason.clone()))
                                            })
                                            .when_some(c.trash_note.as_ref().filter(|_| !c.trash_supported), |b, note| {
                                                b.child(div().text_color(Palette::warn()).child(note.clone()))
                                            })
                                    }))
                                    .overflow_y_scrollbar(),
                            ),
                    )
                })
                .when(self.transcode.batch_resolve_confirm_perm_delete, |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .p(px(10.0))
                            .rounded(px(8.0))
                            .bg(Palette::danger_soft())
                            .border_1()
                            .border_color(Palette::danger())
                            .text_xs()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::danger())
                                    .child("OS Trash Unsupported on One or More Volumes"),
                            )
                            .child(
                                div()
                                    .text_color(Palette::text())
                                    .child("Confirming will permanently delete originals where OS Trash is unavailable. Declining keeps all originals untouched."),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(6.0))
                                    .child(modal_btn(
                                        "br-perm-confirm",
                                        "Permanently Delete Originals",
                                        true,
                                        cx.listener(move |this, _, _, cx| {
                                            this.release_inline_preview_handles();
                                            match this.backend.trash_selected_originals(&ids_tr_perm, true) {
                                                Ok(res) => {
                                                    let ok = res.iter().filter(|(_, r)| r.is_ok()).count();
                                                    this.transcode.batch_resolve_confirm_perm_delete = false;
                                                    this.transcode.batch_resolve_open = false;
                                                    this.set_status(format!(
                                                        "Cleaned {ok} / {} original(s) (permanent delete approved).",
                                                        res.len()
                                                    ));
                                                    this.reload_meta_only(cx);
                                                }
                                                Err(e) => this.set_error(e),
                                            }
                                            cx.notify();
                                        }),
                                    ))
                                    .child(modal_btn(
                                        "br-perm-decline",
                                        "Keep All Originals",
                                        false,
                                        cx.listener(|this, _, _, cx| {
                                            this.transcode.batch_resolve_confirm_perm_delete = false;
                                            this.set_status("Kept all originals untouched.");
                                            cx.notify();
                                        }),
                                    )),
                            ),
                    )
                })
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(div().text_xs().text_color(Palette::muted()).child("Optional Target Folder Override"))
                        .child(Input::new(&self.transcode.batch_resolve_dest_input).with_size(ComponentSize::Small)),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.0))
                        .child(modal_btn(
                            "br-publish",
                            "Publish Staged (No Replace)",
                            true,
                            cx.listener(move |this, _, _, cx| {
                                let dir = this.transcode.batch_resolve_dest_input.read(cx).value().to_string();
                                let dir_opt = if dir.trim().is_empty() { None } else { Some(dir.as_str()) };
                                match this.backend.batch_resolve_staged_publish(
                                    &ids_pub, "publish_no_replace", dir_opt, None, None, None, false,
                                ) {
                                    Ok(res) => {
                                        this.transcode.batch_resolve_open = false;
                                        this.set_status(format!("Published {} / {} job(s).", res.succeeded, res.total));
                                        this.reload_meta_only(cx);
                                    }
                                    Err(e) => this.set_error(e),
                                }
                                cx.notify();
                            }),
                        ))
                        .child(modal_btn(
                            "br-replace",
                            "Fault-Tolerant Replace",
                            false,
                            cx.listener(move |this, _, _, cx| {
                                this.release_inline_preview_handles();
                                match this.backend.batch_resolve_staged_publish(
                                    &ids_rep, "fault_tolerant_replace", None, None, None, None, false,
                                ) {
                                    Ok(res) => {
                                        this.transcode.batch_resolve_open = false;
                                        this.set_status(format!("Replaced {} / {} job(s).", res.succeeded, res.total));
                                        this.reload_meta_only(cx);
                                    }
                                    Err(e) => this.set_error(e),
                                }
                                cx.notify();
                            }),
                        ))
                        .child(modal_btn(
                            "br-trash-orig",
                            "Trash Completed Originals",
                            false,
                            cx.listener(move |this, _, _, cx| {
                                if any_trash_unsupported {
                                    this.transcode.batch_resolve_confirm_perm_delete = true;
                                    cx.notify();
                                    return;
                                }
                                this.release_inline_preview_handles();
                                match this.backend.trash_selected_originals(&ids_tr, false) {
                                    Ok(res) => {
                                        let ok = res.iter().filter(|(_, r)| r.is_ok()).count();
                                        this.transcode.batch_resolve_open = false;
                                        this.set_status(format!("Moved {ok} / {} original(s) to Trash.", res.len()));
                                        this.reload_meta_only(cx);
                                    }
                                    Err(e) => this.set_error(e),
                                }
                                cx.notify();
                            }),
                        ))
                        .child(modal_btn(
                            "br-revert",
                            "Revert to Originals",
                            false,
                            cx.listener(move |this, _, _, cx| {
                                this.release_inline_preview_handles();
                                match this.backend.revert_jobs_to_original(&ids_rev) {
                                    Ok(res) => {
                                        let ok = res.iter().filter(|(_, r)| r.is_ok()).count();
                                        this.transcode.batch_resolve_open = false;
                                        this.set_status(format!("Reverted {ok} / {} item(s) to original.", res.len()));
                                        this.reload_meta_only(cx);
                                    }
                                    Err(e) => this.set_error(e),
                                }
                                cx.notify();
                            }),
                        )),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .child(modal_btn(
                            "br-close",
                            "Close",
                            false,
                            cx.listener(|this, _, _, cx| {
                                this.transcode.batch_resolve_open = false;
                                this.transcode.batch_resolve_confirm_perm_delete = false;
                                cx.notify();
                            }),
                        )),
                ),
        )
        .into_any_element()
    }
}
