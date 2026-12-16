use super::helpers::shell_tooltip;
use super::{MediaShackApp, SidebarTab};
use crate::models::JobStatus;
use crate::ui::components::{dropdown_menu_header, dropdown_menu_surface, lucide_icon};
use crate::ui::queue_view::row_menu::QueueRowMenuEntry;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::{Scrollbar, ScrollbarAxis};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

#[derive(Debug, Clone)]
pub(in crate::ui) enum ContextMenuTarget {
    /// Video row / card in Explore, Transcode (list or gallery), or Organize list.
    TabJob {
        job_id: String,
        job_ix: Option<usize>,
        batch_ids: Vec<String>,
    },
    /// Job row in Queue page (flat table or grouped variant view).
    QueueJob {
        job_id: String,
        batch_ids: Vec<String>,
    },
    /// Asset row in Catalog Library.
    LibraryAsset {
        file_key: String,
        filename: String,
        source_path: String,
        batch_keys: Vec<String>,
    },
}

#[derive(Debug, Clone)]
pub(in crate::ui) struct ContextMenuState {
    pub(in crate::ui) x: f32,
    pub(in crate::ui) y: f32,
    pub(in crate::ui) target: ContextMenuTarget,
    focus: FocusHandle,
    previous_focus: Option<FocusHandle>,
    selected: Option<SharedString>,
    scroll: ScrollHandle,
}

type CtxActionFn = Box<dyn Fn(&mut MediaShackApp, &mut Window, &mut Context<MediaShackApp>) + 'static>;

enum CtxEntry {
    Separator,
    Action {
        id: SharedString,
        label: SharedString,
        danger: bool,
        disabled: bool,
        disabled_reason: Option<SharedString>,
        on_select: CtxActionFn,
    },
}

impl CtxEntry {
    fn action(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        danger: bool,
        on_select: impl Fn(&mut MediaShackApp, &mut Window, &mut Context<MediaShackApp>) + 'static,
    ) -> Self {
        Self::Action {
            id: id.into(),
            label: label.into(),
            danger,
            disabled: false,
            disabled_reason: None,
            on_select: Box::new(on_select),
        }
    }

    fn action_disabled(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        danger: bool,
        disabled: bool,
        disabled_reason: Option<SharedString>,
        on_select: impl Fn(&mut MediaShackApp, &mut Window, &mut Context<MediaShackApp>) + 'static,
    ) -> Self {
        Self::Action {
            id: id.into(),
            label: label.into(),
            danger,
            disabled,
            disabled_reason,
            on_select: Box::new(on_select),
        }
    }
}

fn quick_action_spec(id: &str) -> Option<(IconName, &'static str)> {
    match id {
        "reveal-source" | "lib-reveal" | "qp-reveal-source" => Some((IconName::FolderOpen, "Reveal")),
        "qp-reveal-output" | "qp-reveal-staged" => Some((IconName::FolderOpen, "Show")),
        "copy-filename" | "qp-copy-filename" | "lib-copy-filename" => Some((IconName::Copy, "Name")),
        "copy-path" | "qp-copy-source-path" | "lib-copy-path" => Some((IconName::Link, "Path")),
        _ => None,
    }
}

fn split_quick_actions(entries: Vec<CtxEntry>) -> (Vec<CtxEntry>, Vec<CtxEntry>) {
    // One reveal command at most; keep any other reveal as a fully named row.
    let reveal_id = ["qp-reveal-output", "qp-reveal-staged", "qp-reveal-source", "reveal-source", "lib-reveal"]
        .into_iter()
        .find(|candidate| entries.iter().any(|entry| matches!(
            entry, CtxEntry::Action { id, danger: false, disabled: false, .. } if id.as_ref() == *candidate
        )));
    let mut strip = Vec::new();
    let mut list = Vec::new();
    for entry in entries {
        let quick = match &entry {
            CtxEntry::Action { id, danger: false, disabled: false, .. } => {
                let id: &str = id.as_ref();
                quick_action_spec(id).is_some_and(|(icon, _)| {
                    !matches!(icon, IconName::FolderOpen) || reveal_id == Some(id)
                })
            }
            _ => false,
        };
        if quick {
            strip.push(entry);
        } else if !matches!(entry, CtxEntry::Separator)
            || matches!(list.last(), Some(CtxEntry::Action { .. }))
        {
            list.push(entry);
        }
    }
    if matches!(list.last(), Some(CtxEntry::Separator)) {
        list.pop();
    }
    strip.sort_by_key(|entry| match entry {
        CtxEntry::Action { id, .. } => match quick_action_spec(id.as_ref()) {
            Some((IconName::FolderOpen, _)) => 0,
            Some((IconName::Copy, _)) => 1,
            _ => 2,
        },
        CtxEntry::Separator => 3,
    });
    (strip, list)
}

fn file_basename(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn reveal_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "Reveal in Finder"
    } else {
        "Show in Explorer"
    }
}

impl MediaShackApp {
    fn dismiss_other_menus(&mut self) {
        self.queue_ui.open_menu_job_id = None;
        self.queue_ui.priority_menu_open = false;
        self.queue_ui.cols_menu_open = false;
        self.queue_ui.more_menu_open = false;
        self.forward_targets = None;
        self.transcode.enc_actions_menu_open = false;
        self.transcode.metric_bar_menu_open = false;
        self.transcode.tune_menu_open = false;
        self.transcode.aq_menu_open = false;
        self.transcode.custom_flags_menu_open = false;
    }

    pub(in crate::ui) fn open_tab_job_context_menu(
        &mut self,
        pos: Point<Pixels>,
        job_id: String,
        job_ix: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_other_menus();
        let mut batch_ids = Vec::new();
        if self.selected_ids.len() > 1 && self.selected_ids.contains(&job_id) {
            if let Some(rows) = self.active_rows() {
                for &ix in &self.filter.cached_filtered_indices {
                    if let Some(row) = rows.get(ix) {
                        if self.selected_ids.contains(&row.id) {
                            batch_ids.push(row.id.clone());
                        }
                    }
                }
            }
            if batch_ids.len() <= 1 {
                batch_ids = self.selected_ids.iter().cloned().collect();
            }
        } else {
            self.selected_job_id = Some(job_id.clone());
            self.selected_job_index = job_ix.or_else(|| {
                self.active_rows()
                    .and_then(|rows| rows.iter().position(|r| r.id == job_id))
            });
            self.ensure_detail_job_loaded(&job_id, cx);
            self.sync_inline_preview_for_selected(cx);
        }

        self.show_context_menu(pos, ContextMenuTarget::TabJob { job_id, job_ix, batch_ids }, window, cx);
    }

    pub(in crate::ui) fn open_queue_job_context_menu(
        &mut self,
        pos: Point<Pixels>,
        job_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_other_menus();
        let mut batch_ids = Vec::new();
        if self.transcode.queue_checked_ids.len() > 1
            && self.transcode.queue_checked_ids.contains(&job_id)
        {
            let qid = self.active_queue_id();
            if let Some(jobs) = self.queue_ui.queued_jobs_cache.get(&qid) {
                for j in jobs.iter() {
                    if self.transcode.queue_checked_ids.contains(&j.id) {
                        batch_ids.push(j.id.clone());
                    }
                }
            }
            if batch_ids.len() <= 1 {
                batch_ids = self.transcode.queue_checked_ids.iter().cloned().collect();
            }
        } else {
            self.selected_job_id = Some(job_id.clone());
            if let Some(rows) = self.active_rows() {
                self.selected_job_index = rows.iter().position(|r| r.id == job_id);
            }
            self.ensure_detail_job_loaded(&job_id, cx);
            self.sync_inline_preview_for_selected(cx);
        }

        self.show_context_menu(pos, ContextMenuTarget::QueueJob { job_id, batch_ids }, window, cx);
    }

    pub(in crate::ui) fn open_library_context_menu(
        &mut self,
        pos: Point<Pixels>,
        location_id: Option<String>,
        file_key: String,
        filename: String,
        source_path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_other_menus();
        let batch_keys = if self.library_ui.selected_keys.len() > 1
            && location_id.as_ref().is_some_and(|id| self.library_ui.selected_keys.contains(id))
        {
            self.library_ui.selected_file_keys()
        } else {
            self.library_ui.active_location = location_id.clone();
            self.library_ui.active_key = Some(file_key.clone());
            self.library_ui.active_detail = None;
            let backend = self.backend.clone();
            let fk_bg = file_key.clone();
            let fk_check = file_key.clone();
            cx.spawn(async move |this, cx| {
                let res = cx
                    .background_executor()
                    .spawn(async move { backend.catalog_get_asset_detail(&fk_bg) })
                    .await;
                let _ = this.update(cx, |app, cx| {
                    if app.library_ui.active_key.as_deref() == Some(fk_check.as_str())
                        && app.library_ui.active_location == location_id
                    {
                        match res {
                            Ok(detail) => {
                                app.library_ui.active_detail = Some(crate::ui::library_view::LibraryUiState::detail_at_location(
                                    detail, location_id.as_deref(),
                                ));
                            }
                            Err(e) => app.set_error(format!("Failed to load library item details: {e}")),
                        }
                        cx.notify();
                    }
                });
            })
            .detach();
            Vec::new()
        };

        self.show_context_menu(pos, ContextMenuTarget::LibraryAsset {
            file_key, filename, source_path, batch_keys,
        }, window, cx);
    }

    fn show_context_menu(
        &mut self, pos: Point<Pixels>, target: ContextMenuTarget,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        let previous_focus = self.context_menu.as_ref().and_then(|menu| menu.previous_focus.clone())
            .or_else(|| window.focused(cx));
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.context_menu = Some(ContextMenuState {
            x: f32::from(pos.x), y: f32::from(pos.y), target, focus, previous_focus,
            selected: None, scroll: ScrollHandle::new(),
        });
        cx.notify();
    }

    pub(super) fn dismiss_context_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.context_menu.take() {
            if menu.focus.is_focused(window) {
                let previous = menu.previous_focus.as_ref().unwrap_or(&self.filter.filter_focus_handle);
                window.focus(previous, cx);
            }
            cx.notify();
        }
    }

    fn context_menu_entries(&self, target: &ContextMenuTarget) -> (String, Vec<CtxEntry>, Vec<CtxEntry>) {
        let (header, entries) = match target {
            ContextMenuTarget::TabJob { job_id, job_ix, batch_ids } => {
                self.build_tab_job_menu(job_id, *job_ix, batch_ids)
            }
            ContextMenuTarget::QueueJob { job_id, batch_ids } => {
                self.build_queue_job_menu(job_id, batch_ids)
            }
            ContextMenuTarget::LibraryAsset { file_key, filename, source_path, batch_keys } => {
                self.build_library_asset_menu(file_key, filename, source_path, batch_keys)
            }
        };
        let (strip, list) = split_quick_actions(entries);
        (header, strip, list)
    }

    /// A focusable menu owns keyboard input until dismissed. IDs, not row offsets,
    /// identify commands because a running job may change which actions it allows.
    pub(super) fn handle_context_menu_key(
        &mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        let Some(menu) = self.context_menu.as_ref() else { return false };
        let key = ev.keystroke.key.as_str();
        if key == "escape" || key == "tab" {
            self.dismiss_context_menu(window, cx);
            cx.stop_propagation();
            return true;
        }
        if !matches!(key, "up" | "down" | "left" | "right" | "home" | "end" | "enter" | "space") {
            cx.stop_propagation();
            return true;
        }
        let (_, strip, list) = self.context_menu_entries(&menu.target);
        let strip_len = strip.len();
        let list_start = 1 + usize::from(strip_len > 0);
        let actionable: Vec<_> = strip.into_iter().map(|e| (1, e))
            .chain(list.into_iter().enumerate().map(|(ix, e)| (list_start + ix, e)))
            .filter_map(|(ix, e)| match e {
                CtxEntry::Action { id, disabled: false, on_select, .. } => Some((ix, id, on_select)),
                _ => None,
            }).collect();
        let current = menu.selected.as_ref().and_then(|id| actionable.iter().position(|(_, candidate, _)| candidate == id));
        cx.stop_propagation();
        if actionable.is_empty() { return true; }
        if matches!(key, "enter" | "space") {
            let (_, _, action) = actionable.into_iter().nth(current.unwrap_or(0)).expect("checked selection");
            self.dismiss_context_menu(window, cx);
            action(self, window, cx);
            return true;
        }
        let len = actionable.len();
        let next = match key {
            "home" => 0,
            "end" => len - 1,
            "left" | "right" if strip_len > 0 && current.unwrap_or(0) < strip_len => {
                (current.unwrap_or(0) + if key == "left" { strip_len - 1 } else { 1 }) % strip_len
            }
            "left" | "right" => return true,
            "down" => current.map_or(usize::from(len > 1), |i| (i + 1) % len),
            "up" => current.map_or(len - 1, |i| (i + len - 1) % len),
            _ => 0,
        };
        let (ix, id, _) = &actionable[next];
        menu.scroll.scroll_to_item(*ix);
        if let Some(menu) = self.context_menu.as_mut() { menu.selected = Some(id.clone()); }
        cx.notify();
        true
    }

    pub(in crate::ui) fn render_context_menu(
        &self, window: &Window, cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let state = self.context_menu.as_ref()?;
        let (header, strip, entries) = self.context_menu_entries(&state.target);
        if strip.is_empty() && entries.is_empty() { return None; }

        let vp = window.viewport_size();
        let menu_w = (f32::from(vp.width) - 16.0).clamp(1.0, 256.0);
        let max_h = (vp.height - px(16.0)).max(px(1.0));
        let origin = point(px(state.x.max(8.0)), px(state.y.max(8.0)));
        let mut surface = dropdown_menu_surface(menu_w)
            .id("row-context-menu-scroll")
            .role(Role::Menu)
            .aria_label("Row actions")
            .debug_selector(|| "row-context-menu-scroll".to_owned())
            .max_h(max_h)
            .overflow_y_scroll()
            .track_scroll(&state.scroll)
            .track_focus(&state.focus)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(Palette::border())
                    .pb(px(3.0))
                    .mb(px(2.0))
                    .child(dropdown_menu_header(header.clone()).truncate()),
            );
        let first_enabled = strip.iter().chain(entries.iter()).find_map(|entry| match entry {
            CtxEntry::Action { id, disabled: false, .. } => Some(id.clone()),
            _ => None,
        });
        let selected = state.selected.as_ref().or(first_enabled.as_ref());
        if !strip.is_empty() {
            surface = surface.child(
                div().debug_selector(|| "row-context-quick".to_owned())
                    .flex().flex_shrink_0().items_stretch().gap(px(4.0))
                    .border_b_1().border_color(Palette::border()).pb(px(4.0)).mb(px(2.0))
                    .children(strip.into_iter().enumerate().map(|(ix, entry)| {
                        Self::context_menu_item(entry, ix, true, selected, cx)
                    })),
            );
        }
        for (ix, entry) in entries.into_iter().enumerate() {
            surface = surface.child(Self::context_menu_item(entry, ix, false, selected, cx));
        }
        Some(
            deferred(
                anchored()
                    .attach(Bounds { origin, size: size(px(0.), px(0.)) }, Anchor::BottomRight)
                    .snap_to_window_with_margin(px(8.))
                    .child(div().relative().child(surface).child(
                        Scrollbar::new(&state.scroll).axis(ScrollbarAxis::Vertical),
                    )),
            ).with_priority(5).into_any_element(),
        )
    }

    fn context_menu_item(
        entry: CtxEntry, ix: usize, quick: bool, selected: Option<&SharedString>, cx: &mut Context<Self>,
    ) -> AnyElement {
        let CtxEntry::Action { id, label, danger, disabled, disabled_reason, on_select } = entry else {
            return div().flex_shrink_0().h(px(1.0)).my(px(2.0)).bg(Palette::border()).into_any_element();
        };
        let debug_id = id.clone();
        let active = selected == Some(&id);
        let mut item = div()
            .id(SharedString::from(format!("ctx-{ix}-{id}")))
            .debug_selector(move || format!("row-context-action-{debug_id}"))
            .role(Role::MenuItem)
            .aria_label(label.clone())
            .when(active, |el| el.aria_active_descendant())
            .flex().flex_col().flex_shrink_0()
            .px(px(8.0)).py(px(5.0)).rounded(px(6.0))
            .text_xs()
            .text_color(if disabled { Palette::muted() } else if danger { Palette::danger() } else { Palette::text() });
        if let Some((icon, caption)) = quick.then(|| quick_action_spec(id.as_ref())).flatten() {
            item = item.min_w(px(48.0)).min_h(px(40.0)).items_center().justify_center().gap(px(3.0))
                .child(lucide_icon(icon, 15.0, Palette::text()))
                .child(div().text_size(px(10.5)).child(caption)).tooltip(shell_tooltip(label));
        } else {
            item = item.child(label);
        }
        if let Some(reason) = disabled_reason.filter(|_| disabled) {
            item = item.child(div().text_size(px(10.0)).text_color(Palette::muted()).child(reason));
        }
        if disabled {
            return item.opacity(0.55).cursor_default().into_any_element();
        }
        let background = if danger { Palette::danger_soft() } else { Palette::hover_bg() };
        item.cursor_pointer()
            .bg(if active { background } else { rgba(0x00000000) })
            .hover(move |s| s.bg(background))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.dismiss_context_menu(window, cx);
                on_select(this, window, cx);
            })).into_any_element()
    }

    fn build_tab_job_menu(
        &self,
        job_id: &str,
        job_ix: Option<usize>,
        batch_ids: &[String],
    ) -> (String, Vec<CtxEntry>) {
        if batch_ids.len() > 1 {
            let count = batch_ids.len();
            let header = format!("{count} videos selected");
            let ids_start = batch_ids.to_vec();
            let ids_fwd = batch_ids.to_vec();
            let ids_pg = batch_ids.to_vec();
            let ids_del = batch_ids.to_vec();
            let ids_rem = batch_ids.to_vec();
            let entries = vec![
                CtxEntry::action(
                    "batch-start",
                    format!("Start / Add {count} to Queue"),
                    false,
                    move |this, _, cx| {
                        let qid = this.active_queue_id();
                        if !qid.is_empty() {
                            this.run_enqueue_with_consent(&qid, &ids_start, None, cx);
                        }
                    },
                ),
                CtxEntry::action(
                    "batch-forward",
                    format!("Forward {count} to Tab…"),
                    false,
                    move |this, _, cx| {
                        this.forward_targets = Some(ids_fwd.clone());
                        cx.notify();
                    },
                ),
                CtxEntry::action(
                    "batch-send-playground",
                    format!("Send {count} to Playground"),
                    false,
                    move |this, _, cx| {
                        this.playground_open_job_ids(&ids_pg, cx);
                    },
                ),
                CtxEntry::action("batch-clear", "Clear Selection", false, |this, _, cx| {
                    this.selected_ids.clear();
                    this.last_checked_anchor = None;
                    this.persist_selected_ids();
                    cx.notify();
                }),
                CtxEntry::Separator,
                CtxEntry::action(
                    "batch-delete-src",
                    format!("Delete {count} Source Video(s)…"),
                    true,
                    move |this, _, cx| {
                        this.open_delete_source_modal(ids_del.clone(), cx);
                    },
                ),
                CtxEntry::action(
                    "batch-remove-tab",
                    format!("Remove {count} from Tab"),
                    true,
                    move |this, _, cx| {
                        match this.backend.remove_pending_jobs(&ids_rem) {
                            Ok(n) => {
                                for id in &ids_rem {
                                    this.selected_ids.remove(id);
                                }
                                this.persist_selected_ids();
                                this.set_status(format!("Removed {n} item(s) from tab."));
                                let qid = this.active_queue_id();
                                this.reload_meta_only(cx);
                                this.ensure_tab_rows_loaded(&qid, true, cx);
                            }
                            Err(e) => this.set_error(e),
                        }
                        cx.notify();
                    },
                ),
            ];
            return (header, entries);
        }

        let Some(row) = self
            .active_rows()
            .and_then(|rows| rows.iter().find(|r| r.id == job_id).cloned())
        else {
            return (String::new(), Vec::new());
        };

        let header = row.filename_ref().to_string();
        let is_mock = row.source_path.starts_with("mock://");
        let is_busy = matches!(
            row.status,
            JobStatus::Probing | JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
        );
        let mut entries = Vec::new();

        let id_insp = row.id.clone();
        entries.push(CtxEntry::action(
            "inspect",
            "Inspect Details",
            false,
            move |this, _, cx| {
                this.selected_job_id = Some(id_insp.clone());
                this.selected_job_index = job_ix.or_else(|| {
                    this.active_rows()
                        .and_then(|rows| rows.iter().position(|r| r.id == id_insp))
                });
                this.sidebar_tab = SidebarTab::JobDetails;
                this.sidebar_open = true;
                this.ensure_detail_job_loaded(&id_insp, cx);
                this.sync_inline_preview_for_selected(cx);
                cx.notify();
            },
        ));

        if !is_mock {
            let id_prev = row.id.clone();
            entries.push(CtxEntry::action(
                "preview-popup",
                "Open Video Preview",
                false,
                move |this, _, cx| {
                    this.selected_job_id = Some(id_prev.clone());
                    this.ensure_detail_job_loaded(&id_prev, cx);
                    this.preview.preview_popup_open = true;
                    this.sync_inline_preview_for_selected(cx);
                    cx.notify();
                },
            ));
        }

        if row.status == JobStatus::Completed && !is_mock {
            let id_cmp = row.id.clone();
            entries.push(CtxEntry::action(
                "compare",
                "Delta (Compare Output)",
                false,
                move |this, _, cx| {
                    this.open_preview_compare_for_job(&id_cmp, cx);
                },
            ));
        }

        if matches!(row.status, JobStatus::Listed | JobStatus::Ready) {
            let id_enq = row.id.clone();
            entries.push(CtxEntry::action(
                "enqueue-single",
                "Add to Queue & Start",
                false,
                move |this, _, cx| {
                    let qid = this.active_queue_id();
                    if !qid.is_empty() {
                        this.run_enqueue_with_consent(&qid, std::slice::from_ref(&id_enq), None, cx);
                    }
                },
            ));
        } else if matches!(
            row.status,
            JobStatus::Failed | JobStatus::Interrupted | JobStatus::Canceled | JobStatus::NeedsAttention
        ) {
            let id_ret = row.id.clone();
            entries.push(CtxEntry::action(
                "retry-single",
                "Retry Job",
                false,
                move |this, _, cx| {
                    match this.backend.retry_jobs(std::slice::from_ref(&id_ret)) {
                        Ok(_) => {
                            this.reload_active_queue_data(cx);
                        }
                        Err(e) => this.set_error(e),
                    }
                    cx.notify();
                },
            ));
        }

        if !is_mock {
            let sp_rev = row.source_path.clone();
            entries.push(CtxEntry::action(
                "reveal-source",
                reveal_label(),
                false,
                move |this, _, cx| {
                    if let Err(e) = this.backend.reveal_output(&sp_rev) {
                        this.set_error(e);
                    }
                    cx.notify();
                },
            ));

            let fname_copy = header.clone();
            entries.push(CtxEntry::action(
                "copy-filename",
                "Copy File Name",
                false,
                move |this, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(fname_copy.clone()));
                    this.set_status("Copied file name.");
                    cx.notify();
                },
            ));

            let sp_copy = row.source_path.clone();
            entries.push(CtxEntry::action(
                "copy-path",
                "Copy Source Path",
                false,
                move |this, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(sp_copy.clone()));
                    this.set_status("Copied source path.");
                    cx.notify();
                },
            ));

            let id_probe = row.id.clone();
            let qid_probe = row.queue_id.clone();
            entries.push(CtxEntry::action(
                "reload-probe",
                "Reload ffprobe Metadata",
                false,
                move |this, _, cx| {
                    this.reload_probe_for_job(id_probe.clone(), qid_probe.clone(), cx);
                },
            ));
        }

        let id_fwd = row.id.clone();
        entries.push(CtxEntry::action(
            "forward-single",
            "Forward to Tab…",
            false,
            move |this, _, cx| {
                this.forward_targets = Some(vec![id_fwd.clone()]);
                cx.notify();
            },
        ));

        if !is_mock {
            let id_pg = row.id.clone();
            entries.push(CtxEntry::action(
                "send-playground",
                "Send to Playground",
                false,
                move |this, _, cx| {
                    this.playground_open_job_ids(std::slice::from_ref(&id_pg), cx);
                },
            ));
        }

        if !is_busy {
            entries.push(CtxEntry::Separator);
            if !is_mock {
                let id_ren = row.id.clone();
                entries.push(CtxEntry::action(
                    "rename-source",
                    "Rename Source Video…",
                    false,
                    move |this, window, cx| {
                        this.open_rename_video_modal(id_ren.clone(), window, cx);
                    },
                ));
                let id_del = row.id.clone();
                entries.push(CtxEntry::action(
                    "delete-source",
                    "Delete Source Video…",
                    true,
                    move |this, _, cx| {
                        this.open_delete_source_modal(vec![id_del.clone()], cx);
                    },
                ));
            }
            let id_rem = row.id.clone();
            entries.push(CtxEntry::action(
                "remove-tab",
                "Remove from Tab",
                true,
                move |this, _, cx| {
                    match this
                        .backend
                        .remove_pending_jobs(std::slice::from_ref(&id_rem))
                    {
                        Ok(_) => {
                            this.selected_ids.remove(&id_rem);
                            this.persist_selected_ids();
                            let qid = this.active_queue_id();
                            this.reload_meta_only(cx);
                            this.ensure_tab_rows_loaded(&qid, true, cx);
                        }
                        Err(e) => this.set_error(e),
                    }
                    cx.notify();
                },
            ));
        }

        (header, entries)
    }

    fn build_queue_job_menu(
        &self,
        job_id: &str,
        batch_ids: &[String],
    ) -> (String, Vec<CtxEntry>) {
        if batch_ids.len() > 1 {
            let count = batch_ids.len();
            let header = format!("{count} queued jobs selected");
            let ids_retry = batch_ids.to_vec();
            let ids_stop = batch_ids.to_vec();
            let ids_rem = batch_ids.to_vec();
            let entries = vec![
                CtxEntry::action(
                    "qp-batch-retry",
                    format!("Retry {count} Jobs"),
                    false,
                    move |this, _, cx| {
                        match this.backend.retry_jobs(&ids_retry) {
                            Ok(n) => {
                                this.set_status(format!("Retried {n} job(s)."));
                                this.reload_active_queue_data(cx);
                            }
                            Err(e) => this.set_error(e),
                        }
                        cx.notify();
                    },
                ),
                CtxEntry::action(
                    "qp-batch-stop",
                    format!("Stop {count} Jobs"),
                    false,
                    move |this, _, cx| {
                        let mut stopped = 0usize;
                        let mut last_err = None;
                        for id in &ids_stop {
                            match this.backend.cancel_job_file(id) {
                                Ok(()) => stopped += 1,
                                Err(e) => last_err = Some(e),
                            }
                        }
                        if stopped > 0 {
                            this.set_status(format!("Stopped {stopped} job(s)."));
                            this.reload_active_queue_data(cx);
                        } else if let Some(err) = last_err {
                            this.set_error(err);
                        }
                        cx.notify();
                    },
                ),
                CtxEntry::action("qp-batch-clear", "Clear Selection", false, |this, _, cx| {
                    this.transcode.queue_checked_ids.clear();
                    this.transcode.queue_checked_anchor = None;
                    cx.notify();
                }),
                CtxEntry::Separator,
                CtxEntry::action(
                    "qp-batch-remove",
                    format!("Remove {count} from Queue"),
                    true,
                    move |this, _, cx| {
                        this.open_dequeue_jobs_modal(ids_rem.clone(), cx);
                    },
                ),
            ];
            return (header, entries);
        }

        let qid = self.active_queue_id();
        let Some(job) = self
            .queue_ui
            .queued_jobs_cache
            .get(&qid)
            .and_then(|jobs| jobs.iter().find(|j| j.id == job_id))
            .cloned()
        else {
            return (String::new(), Vec::new());
        };

        let header = file_basename(if job.source_rel_path.is_empty() {
            &job.source_path
        } else {
            &job.source_rel_path
        })
        .to_string();
        let replaced_sibling = self.find_replaced_sibling_for_job(&job);
        let shared_entries = self.build_queue_row_menu_entries(&job, replaced_sibling.as_ref());
        let entries = shared_entries
            .into_iter()
            .map(|entry| match entry {
                QueueRowMenuEntry::Separator => CtxEntry::Separator,
                QueueRowMenuEntry::Action {
                    id,
                    label,
                    danger,
                    disabled,
                    disabled_reason,
                } => {
                    let j_act = job.clone();
                    let act_id = id.clone();
                    CtxEntry::action_disabled(
                        format!("qp-{id}"),
                        label,
                        danger,
                        disabled,
                        disabled_reason.map(SharedString::from),
                        move |this, window, cx| {
                            this.handle_queue_row_overflow_action(&j_act, &act_id, window, cx);
                        },
                    )
                }
            })
            .collect();

        (header, entries)
    }

    fn build_library_asset_menu(
        &self,
        file_key: &str,
        filename: &str,
        source_path: &str,
        batch_keys: &[String],
    ) -> (String, Vec<CtxEntry>) {
        if batch_keys.len() > 1 {
            let count = batch_keys.len();
            let header = format!("{count} catalog items selected");
            let k_send = batch_keys.to_vec();
            let k_tags = batch_keys.to_vec();
            let k_side = batch_keys.to_vec();
            let k_int = batch_keys.to_vec();
            let entries = vec![
                CtxEntry::action(
                    "lib-batch-send",
                    format!("Send {count} to Current Tab"),
                    false,
                    move |this, _, cx| {
                        let qid = this.active_queue_id();
                        if !this.flush_active_tab_setup_sync(Some(&qid), cx) {
                            return;
                        }
                        match this.backend.transcode_enqueue_from_catalog(&qid, &k_send) {
                            Ok(n) => {
                                this.set_status(format!(
                                    "Added {n} catalog video(s) to current tab."
                                ));
                                this.ensure_tab_rows_loaded(&qid, true, cx);
                            }
                            Err(e) => this.set_error(e),
                        }
                        cx.notify();
                    },
                ),
                CtxEntry::action(
                    "lib-batch-verify",
                    format!("Verify Integrity ({count})"),
                    false,
                    move |this, _, cx| {
                        this.verify_catalog_selection(&k_int, cx);
                        cx.notify();
                    },
                ),
                CtxEntry::action("lib-batch-tags", "Sync OS Tags", false, move |this, _, cx| {
                    match this.backend.metadata_sync_os_tags(&k_tags, "push") {
                        Ok(r) => this.set_status(format!("Synced OS tags for {} file(s).", r.len())),
                        Err(e) => this.set_error(e),
                    }
                    cx.notify();
                }),
                CtxEntry::action(
                    "lib-batch-sidecars",
                    "Export JSON/XMP Sidecars",
                    false,
                    move |this, _, cx| {
                        match this.backend.metadata_export_sidecars(&k_side) {
                            Ok(n) => this.set_status(format!("Exported sidecars for {n} file(s).")),
                            Err(e) => this.set_error(e),
                        }
                        cx.notify();
                    },
                ),
                CtxEntry::Separator,
                CtxEntry::action("lib-batch-clear", "Clear Selection", false, |this, _, cx| {
                    this.library_ui.selected_keys.clear();
                    this.library_ui.selected_location_files.clear();
                    this.library_ui.last_checked_anchor = None;
                    cx.notify();
                }),
            ];
            return (header, entries);
        }

        let header = filename.to_string();
        let fk_send = file_key.to_string();
        let fk_int = file_key.to_string();
        let fk_tags = file_key.to_string();
        let fk_side = file_key.to_string();
        let mut entries = vec![CtxEntry::action(
            "lib-send",
            "Send to Current Tab",
            false,
            move |this, _, cx| {
                let qid = this.active_queue_id();
                if !this.flush_active_tab_setup_sync(Some(&qid), cx) {
                    return;
                }
                match this
                    .backend
                    .transcode_enqueue_from_catalog(&qid, std::slice::from_ref(&fk_send))
                {
                    Ok(n) => {
                        this.set_status(format!("Added {n} catalog video(s) to current tab."));
                        this.ensure_tab_rows_loaded(&qid, true, cx);
                    }
                    Err(e) => this.set_error(e),
                }
                cx.notify();
            },
        )];

        if !source_path.is_empty() && !source_path.starts_with("mock://") {
            let sp_rev = source_path.to_string();
            entries.push(CtxEntry::action(
                "lib-reveal",
                reveal_label(),
                false,
                move |this, _, cx| {
                    if let Err(e) = this.backend.reveal_output(&sp_rev) {
                        this.set_error(e);
                    }
                    cx.notify();
                },
            ));
            let fname_copy = filename.to_string();
            entries.push(CtxEntry::action(
                "lib-copy-filename",
                "Copy File Name",
                false,
                move |this, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(fname_copy.clone()));
                    this.set_status("Copied file name.");
                    cx.notify();
                },
            ));
            let sp_copy = source_path.to_string();
            entries.push(CtxEntry::action(
                "lib-copy-path",
                "Copy Source Path",
                false,
                move |this, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(sp_copy.clone()));
                    this.set_status("Copied source path.");
                    cx.notify();
                },
            ));
        }

        entries.push(CtxEntry::action(
            "lib-verify",
            "Verify Integrity (Tracked)",
            false,
            move |this, _, cx| {
                this.verify_catalog_selection(std::slice::from_ref(&fk_int), cx);
                cx.notify();
            },
        ));
        entries.push(CtxEntry::action(
            "lib-tags",
            "Sync OS Tags",
            false,
            move |this, _, cx| {
                match this
                    .backend
                    .metadata_sync_os_tags(std::slice::from_ref(&fk_tags), "push")
                {
                    Ok(r) => this.set_status(format!("Synced OS tags for {} file(s).", r.len())),
                    Err(e) => this.set_error(e),
                }
                cx.notify();
            },
        ));
        entries.push(CtxEntry::action(
            "lib-sidecars",
            "Export JSON/XMP Sidecars",
            false,
            move |this, _, cx| {
                match this
                    .backend
                    .metadata_export_sidecars(std::slice::from_ref(&fk_side))
                {
                    Ok(n) => this.set_status(format!("Exported sidecars for {n} file(s).")),
                    Err(e) => this.set_error(e),
                }
                cx.notify();
            },
        ));

        (header, entries)
    }
}
