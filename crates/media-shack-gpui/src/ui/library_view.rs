use super::app_shell::{format_bytes_pub, MediaShackApp};
use crate::analysis::BlackFrozenReport;
use crate::catalog::{
    AssetDetail, CatalogFilter, CatalogPage, CatalogStats, LibraryRoot, VolumeRecord,
};
use crate::intelligence::{LlmOrganizationProposal, SemanticSearchHit};
use crate::organize::{
    CollectionRecord, FileOpPreviewResult, RenameOptions,
};
use crate::ui::components::{checkbox, lucide_icon, modal_btn, modal_btn_when};
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{Sizable, Size as ComponentSize};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::{HashMap, HashSet};

pub struct LibraryUiState {
    pub roots: Vec<LibraryRoot>,
    pub volumes: Vec<VolumeRecord>,
    pub stats: Option<CatalogStats>,
    pub collections: Vec<CollectionRecord>,
    pub active_collection_id: Option<String>,
    pub page: Option<CatalogPage>,
    pub selected_keys: HashSet<String>,
    pub selected_location_files: HashMap<String, String>,
    pub active_location: Option<String>,
    pub last_checked_anchor: Option<String>,
    pub active_key: Option<String>,
    pub active_detail: Option<AssetDetail>,
    pub semantic_mode: bool,
    pub semantic_hits: Vec<SemanticSearchHit>,
    pub black_frozen: Option<BlackFrozenReport>,
    pub batch_preview: Option<FileOpPreviewResult>,
    pub llm_proposal: Option<LlmOrganizationProposal>,
    pub busy: bool,
    pub page_offset: usize,
    pub root_recursive: bool,
    pub root_follow_symlinks: bool,
    pub root_target_level: i32,
    pub root_exclusions_input: Entity<InputState>,
    pub search_input: Entity<InputState>,
    pub collection_name_input: Entity<InputState>,
    pub rename_tmpl_input: Entity<InputState>,
    pub move_dest_input: Entity<InputState>,
    pub llm_prompt_input: Entity<InputState>,
}

impl LibraryUiState {
    pub fn new(window: &mut Window, cx: &mut Context<MediaShackApp>) -> Self {
        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search catalog text, tags, codec, or visual scene…")
        });
        let collection_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("New Smart Collection name"));
        let rename_tmpl_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("{date}_{codec}_{filename}.{extension}")
                .default_value("{codec}_{filename}.{extension}")
        });
        let move_dest_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Batch Move destination folder"));
        let llm_prompt_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Ask Local LLM to propose tags/organization…")
        });
        let root_exclusions_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Exclusions (comma-sep, e.g. .git, cache)")
        });
        Self {
            roots: Vec::new(),
            volumes: Vec::new(),
            stats: None,
            collections: Vec::new(),
            active_collection_id: None,
            page: None,
            selected_keys: HashSet::new(),
            selected_location_files: HashMap::new(),
            active_location: None,
            last_checked_anchor: None,
            active_key: None,
            active_detail: None,
            semantic_mode: false,
            semantic_hits: Vec::new(),
            black_frozen: None,
            batch_preview: None,
            llm_proposal: None,
            busy: false,
            page_offset: 0,
            root_recursive: true,
            root_follow_symlinks: false,
            root_target_level: 1,
            root_exclusions_input,
            search_input,
            collection_name_input,
            rename_tmpl_input,
            move_dest_input,
            llm_prompt_input,
        }
    }
}

impl LibraryUiState {
    pub(in crate::ui) fn detail_at_location(mut detail: AssetDetail, id: Option<&str>) -> AssetDetail {
        if let Some(location) = detail.locations.iter().find(|loc| id == Some(loc.location_id.as_str())) {
            detail.entry.location_id.clone_from(&location.location_id);
            detail.entry.root_id.clone_from(&location.root_id);
            detail.entry.path.clone_from(&location.path);
            detail.entry.filename.clone_from(&location.filename);
            detail.entry.parent_dir.clone_from(&location.parent_dir);
            detail.entry.extension.clone_from(&location.extension);
            detail.entry.is_online = location.is_online;
        }
        detail
    }

    pub(in crate::ui) fn selected_file_keys(&self) -> Vec<String> {
        self.selected_keys.iter()
            .filter_map(|loc| self.selected_location_files.get(loc).cloned())
            .collect::<HashSet<_>>().into_iter().collect()
    }

    fn remember_checked_locations(&mut self, rows: &[(String, String)]) {
        self.selected_location_files.retain(|loc, _| self.selected_keys.contains(loc));
        for (loc, file) in rows {
            if self.selected_keys.contains(loc) {
                self.selected_location_files.insert(loc.clone(), file.clone());
            }
        }
    }
}

impl MediaShackApp {
    // The task row and controls acknowledge admission. Only an unsuccessful
    // admission needs a message; there will be no worker in that case.
    pub(in crate::ui) fn verify_catalog_selection(&mut self, keys: &[String], cx: &mut Context<Self>) {
        match self.backend.verify_files_integrity_batch(keys, false) {
            Ok(_) => self.refresh_background_tasks(cx),
            Err(err) => self.set_error(err),
        }
    }

    pub(in crate::ui) fn refresh_operation_history(&mut self, cx: &mut Context<Self>) {
        if self.organize_ui.history_undo_id.is_some() { return; }
        self.organize_ui.history_revision = self.organize_ui.history_revision.wrapping_add(1);
        let revision = self.organize_ui.history_revision;
        self.organize_ui.history_loading = true;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor()
                .spawn(async move { backend.organize_list_history() }).await;
            let _ = this.update(cx, |app, cx| {
                let org = &mut app.organize_ui;
                if org.history_revision != revision { return; }
                org.history_loading = false;
                match result {
                    Ok(items) => {
                        let last = items.len().saturating_sub(1) / super::organize_view::HISTORY_PAGE_SIZE;
                        org.history_page = org.history_page.min(last);
                        org.batch_history = items;
                        org.history_error = None;
                    }
                    Err(e) => org.history_error = Some(format!("Couldn’t refresh history: {e}")),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(in crate::ui) fn undo_operation_from_history(&mut self, op_id: String, cx: &mut Context<Self>) {
        let org = &mut self.organize_ui;
        if org.history_loading || org.history_error.is_some() || org.history_undo_id.is_some()
            || !org.batch_history.iter().any(|h| h.id == op_id && h.pending_count > 0)
        {
            return;
        }
        org.history_undo_id = Some(op_id.clone());
        org.history_result = None;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor()
                .spawn(async move { backend.organize_undo(&op_id) }).await;
            let _ = this.update(cx, |app, cx| {
                app.organize_ui.history_undo_id = None;
                match result {
                    Ok(r) => {
                        let summary = format!("{} undone", r.succeeded);
                        if r.failed == 0 {
                            app.organize_ui.history_result = Some(summary.clone());
                            app.set_status(summary);
                        } else {
                            let summary = format!("{summary} · {} issue(s)", r.failed);
                            app.organize_ui.history_result = Some(format!("{summary}\n{}", r.errors.join("\n")));
                            app.set_error(format!("{summary}: {}", r.errors.first().cloned().unwrap_or_default()));
                        }
                        if r.succeeded > 0 { app.run_library_query(cx); }
                    }
                    Err(e) => {
                        app.organize_ui.history_result = Some(e.clone());
                        app.set_error(e);
                    }
                }
                app.refresh_operation_history(cx);
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn refresh_library_data(&mut self, cx: &mut Context<Self>) {
        if let Ok(roots) = self.backend.catalog_list_roots() {
            self.library_ui.roots = roots;
        }
        if let Ok(vols) = self.backend.catalog_refresh_volumes() {
            self.library_ui.volumes = vols;
        }
        self.library_ui.stats = self.backend.catalog_get_stats().ok();
        if let Ok(cols) = self.backend.collections_list() {
            self.library_ui.collections = cols;
        }
        self.refresh_operation_history(cx);
        self.run_library_query(cx);
    }

    pub(super) fn run_library_query(&mut self, cx: &mut Context<Self>) {
        let q = self
            .library_ui
            .search_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if self.library_ui.semantic_mode && !q.is_empty() {
            match self.backend.semantic_search(&q, 50) {
                Ok(hits) => self.library_ui.semantic_hits = hits,
                Err(e) => self.set_error(e),
            }
            cx.notify();
            return;
        }
        self.library_ui.semantic_hits.clear();
        if let Some(ref cid) = self.library_ui.active_collection_id {
            match self.backend.collections_evaluate(cid) {
                Ok(p) => self.library_ui.page = Some(p),
                Err(e) => self.set_error(e),
            }
        } else {
            let mut filter = CatalogFilter::default();
            if !q.is_empty() {
                filter.search_text = Some(q);
            }
            filter.limit = Some(250);
            filter.offset = Some(self.library_ui.page_offset);
            let result = self.backend.catalog_query(&filter).and_then(|page| {
                if page.items.is_empty() && self.library_ui.page_offset > 0
                    && self.library_ui.page_offset >= page.total_count
                {
                    let offset = (page.total_count.saturating_sub(1) / 250) * 250;
                    filter.offset = Some(offset);
                    let page = self.backend.catalog_query(&filter)?;
                    self.library_ui.page_offset = offset;
                    Ok(page)
                } else {
                    Ok(page)
                }
            });
            match result {
                Ok(p) => self.library_ui.page = Some(p),
                Err(e) => self.set_error(e),
            }
        }
        cx.notify();
    }

    pub(super) fn render_library_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let lib = &self.library_ui;
        let selected_keys: Vec<String> = lib.selected_file_keys();
        let all_visible_keys: Vec<String> = lib
            .page
            .as_ref()
            .map(|p| p.items.iter().map(|i| i.file_key.clone()).collect())
            .unwrap_or_default();
        let target_keys = if selected_keys.is_empty() {
            lib.active_key.clone().into_iter().collect::<Vec<_>>()
        } else {
            selected_keys.clone()
        };

        div()
            .id("catalog-library-view")
            .flex()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            // Left column: Roots, Volumes & Smart Collections
            .child(
                div()
                    .w(px(270.0))
                    .flex_shrink_0()
                    .h_full()
                    .overflow_hidden()
                    .bg(Palette::surface())
                    .border_r_1()
                    .border_color(Palette::border())
                    .child(
                div()
                    .id("lib-left-col")
                    .size_full()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .p(px(12.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(lucide_icon(IconName::Database, 14.0, Palette::accent_text()))
                                    .child("Catalog Library"),
                            )
                            .child(modal_btn(
                                "lib-back-ws",
                                "Back",
                                false,
                                cx.listener(|this, _, _, cx| {
                                    this.library_view_active = false;
                                    cx.notify();
                                }),
                            )),
                    )
                    .when_some(lib.stats.as_ref(), |d, st| {
                        d.child(
                            div()
                                .p(px(9.0))
                                .rounded(px(8.0))
                                .bg(Palette::surface_elevated())
                                .border_1()
                                .border_color(Palette::border())
                                .text_xs()
                                .text_color(Palette::muted())
                                .child(format!(
                                    "{} files ({}) · {} online · {} tags · {} dup edges",
                                    st.total_files,
                                    format_bytes_pub(st.total_bytes),
                                    st.online_files,
                                    st.total_tags,
                                    st.duplicate_edges
                                )),
                        )
                    })
                    // Library Roots
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_xs()
                            .child(div().font_weight(FontWeight::SEMIBOLD).text_color(Palette::text()).child("Library Roots"))
                            .child(modal_btn(
                                "lib-add-root",
                                "+ Folder…",
                                true,
                                cx.listener(|this, _, window, cx| {
                                    if this.block_test_file_access(cx) {
                                        return;
                                    }
                                    let rx = cx.prompt_for_paths(PathPromptOptions {
                                        files: false,
                                        directories: true,
                                        multiple: false,
                                        prompt: Some("Select Library Root Folder".into()),
                                    });
                                    let win_h = window.window_handle();
                                    cx.spawn(async move |this, cx| {
                                        let Ok(Ok(Some(paths))) = rx.await else { return };
                                        let Some(p) = paths.first() else { return };
                                        let path_s = p.to_string_lossy().to_string();
                                        let _ = cx.update_window(win_h, |_, _, cx| {
                                            let _ = this.update(cx, |app, cx| {
                                                let excl_raw = app.library_ui.root_exclusions_input.read(cx).value().to_string();
                                                let exclusions: Vec<String> = excl_raw
                                                    .split(',')
                                                    .map(|s| s.trim().to_string())
                                                    .filter(|s| !s.is_empty())
                                                    .collect();
                                                match app.backend.catalog_add_root_with_options(
                                                    &path_s,
                                                    None,
                                                    app.library_ui.root_recursive,
                                                    exclusions,
                                                    app.library_ui.root_follow_symlinks,
                                                    app.library_ui.root_target_level,
                                                ) {
                                                    Ok(root) => {
                                                        match app.backend.catalog_scan_root(&root.id) {
                                                            Ok(_) => app.refresh_background_tasks(cx),
                                                            Err(e) => app.set_error(format!("Folder added, but the scan could not start: {e}")),
                                                        }
                                                        app.refresh_library_data(cx);
                                                    }
                                                    Err(e) => app.set_error(e),
                                                }
                                                cx.notify();
                                            });
                                        });
                                    })
                                    .detach();
                                }),
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .p(px(7.0))
                            .rounded(px(7.0))
                            .bg(Palette::surface_elevated())
                            .border_1()
                            .border_color(Palette::border())
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(4.0))
                                    .child(modal_btn(
                                        "lib-opt-rec",
                                        if lib.root_recursive { "Recursive: On" } else { "Recursive: Off" },
                                        lib.root_recursive,
                                        cx.listener(|this, _, _, cx| {
                                            this.library_ui.root_recursive = !this.library_ui.root_recursive;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(modal_btn(
                                        "lib-opt-sym",
                                        if lib.root_follow_symlinks { "Symlinks: On" } else { "Symlinks: Off" },
                                        lib.root_follow_symlinks,
                                        cx.listener(|this, _, _, cx| {
                                            this.library_ui.root_follow_symlinks = !this.library_ui.root_follow_symlinks;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(modal_btn(
                                        "lib-opt-lvl",
                                        match lib.root_target_level {
                                            0 => "Level 0 (Fast)",
                                            2 => "Level 2 (Hash)",
                                            _ => "Level 1 (Probe)",
                                        },
                                        false,
                                        cx.listener(|this, _, _, cx| {
                                            this.library_ui.root_target_level = (this.library_ui.root_target_level + 1) % 3;
                                            cx.notify();
                                        }),
                                    )),
                            )
                            .child(Input::new(&lib.root_exclusions_input).with_size(ComponentSize::XSmall)),
                    )
                    .children(lib.roots.iter().enumerate().map(|(i, r)| {
                        let rid_scan = r.id.clone();
                        let rid_rem = r.id.clone();
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .p(px(8.0))
                            .rounded(px(7.0))
                            .bg(Palette::surface_elevated())
                            .border_1()
                            .border_color(Palette::border())
                            .text_xs()
                            .child(div().font_weight(FontWeight::MEDIUM).text_color(Palette::text()).truncate().child(r.path.clone()))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .child(modal_btn(
                                        SharedString::from(format!("lib-rscan-{i}")),
                                        "Scan",
                                        false,
                                        cx.listener(move |this, _, _, cx| {
                                            match this.backend.catalog_scan_root(&rid_scan) {
                                                Ok(_) => this.refresh_background_tasks(cx),
                                                Err(e) => this.set_error(e),
                                            }
                                            cx.notify();
                                        }),
                                    ))
                                    .child(modal_btn(
                                        SharedString::from(format!("lib-rrem-{i}")),
                                        "Remove",
                                        false,
                                        cx.listener(move |this, _, _, cx| {
                                            match this.backend.catalog_remove_root(&rid_rem, false) {
                                                Ok(_) => this.refresh_library_data(cx),
                                                Err(e) => this.set_error(format!("Could not remove folder: {e}")),
                                            }
                                        }),
                                    )),
                            )
                    }))
                    // Smart Collections
                    .child(div().pt(px(6.0)).text_xs().font_weight(FontWeight::SEMIBOLD).text_color(Palette::text()).child("Smart Collections"))
                    .child(
                        div()
                            .id("lib-col-all")
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .text_xs()
                            .bg(if lib.active_collection_id.is_none() { Palette::accent_soft() } else { Palette::surface_elevated() })
                            .text_color(if lib.active_collection_id.is_none() { Palette::accent_text() } else { Palette::text() })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.library_ui.active_collection_id = None;
                                this.run_library_query(cx);
                            }))
                            .child("All Catalog Media"),
                    )
                    .children(lib.collections.iter().enumerate().map(|(i, col)| {
                        let cid = col.id.clone();
                        let on = lib.active_collection_id.as_deref() == Some(col.id.as_str());
                        div()
                            .id(SharedString::from(format!("lib-col-{i}")))
                            .flex()
                            .items_center()
                            .justify_between()
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .text_xs()
                            .bg(if on { Palette::accent_soft() } else { Palette::surface_elevated() })
                            .text_color(if on { Palette::accent_text() } else { Palette::text() })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.library_ui.active_collection_id = Some(cid.clone());
                                this.run_library_query(cx);
                            }))
                            .child(col.name.clone())
                    }))
                    .child(
                        div()
                            .flex()
                            .gap(px(4.0))
                            .child(div().flex_1().child(Input::new(&lib.collection_name_input).with_size(ComponentSize::XSmall)))
                            .child(modal_btn(
                                "lib-col-save",
                                "Save",
                                false,
                                cx.listener(|this, _, window, cx| {
                                    let name = this.library_ui.collection_name_input.read(cx).value().trim().to_string();
                                    let q = this.library_ui.search_input.read(cx).value().trim().to_string();
                                    let mut filter = CatalogFilter::default();
                                    if !q.is_empty() {
                                        filter.search_text = Some(q);
                                    }
                                    match this.backend.collections_save(None, &name, None, &filter) {
                                        Ok(_) => {
                                            this.library_ui.collection_name_input.update(cx, |s, cx| s.set_value("", window, cx));
                                            this.refresh_library_data(cx);
                                        }
                                        Err(e) => this.set_error(e),
                                    }
                                    cx.notify();
                                }),
                            )),
                    )
                    .overflow_y_scrollbar(),
                    ),
            )
            // Center: Search, Results List, Batch Rename / Move, Undo History & LLM Proposal
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .p(px(14.0))
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(div().flex_1().child(Input::new(&lib.search_input).with_size(ComponentSize::Small)))
                            .child(modal_btn(
                                "lib-mode-sem",
                                if lib.semantic_mode { "AI Visual Search" } else { "FTS Metadata" },
                                lib.semantic_mode,
                                cx.listener(|this, _, _, cx| {
                                    this.library_ui.semantic_mode = !this.library_ui.semantic_mode;
                                    this.run_library_query(cx);
                                }),
                            ))
                            .child(modal_btn(
                                "lib-search-go",
                                "Search",
                                true,
                                cx.listener(|this, _, _, cx| {
                                    this.library_ui.page_offset = 0;
                                    this.run_library_query(cx);
                                }),
                            ))
                            .child(modal_btn(
                                "lib-sem-index",
                                "Index AI Embeddings",
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    let keys = if target_keys.is_empty() {
                                        all_visible_keys.clone()
                                    } else {
                                        target_keys.clone()
                                    };
                                    let backend = this.backend.clone();
                                    this.set_status(format!("Indexing semantic visual embeddings for {} file(s)…", keys.len()));
                                    cx.notify();
                                    cx.spawn(async move |this, cx| {
                                        let res = cx
                                            .background_executor()
                                            .spawn(async move { backend.semantic_index_files_with_errors(&keys) })
                                            .await;
                                        let _ = this.update(cx, |app, cx| {
                                            match res {
                                                Ok((n, failed)) if failed.is_empty() => {
                                                    app.set_status(format!("Indexed {n} frame embedding(s)."));
                                                }
                                                Ok((n, failed)) => {
                                                    let first = failed
                                                        .first()
                                                        .map(|(k, e)| format!("{k}: {e}"))
                                                        .unwrap_or_default();
                                                    app.set_error(format!(
                                                        "Indexed {n} frame embedding(s), {} file(s) failed ({first}).",
                                                        failed.len()
                                                    ));
                                                }
                                                Err(e) => app.set_error(e),
                                            }
                                            cx.notify();
                                        });
                                    })
                                    .detach();
                                }),
                            )),
                    )
                    // Batch / Intelligence toolbar
                    .child({
                        let keys_action: Vec<String> = if lib.selected_keys.is_empty() {
                            lib.active_key.clone().into_iter().collect()
                        } else {
                            lib.selected_file_keys()
                        };
                        let k_q = keys_action.clone();
                        let k_sync = keys_action.clone();
                        let k_side = keys_action.clone();
                        let k_ren = keys_action.clone();
                        let k_mv = keys_action.clone();
                        let k_bf = keys_action.first().cloned();
                        let k_int_batch = keys_action.clone();
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(5.0))
                            .child(modal_btn(
                                "lib-send-enc",
                                "Send to Transcode Queue",
                                true,
                                cx.listener(move |this, _, _, cx| {
                                    let qid = this.active_queue_id();
                                    if !this.flush_active_tab_setup_sync(Some(&qid), cx) {
                                        return;
                                    }
                                    match this.backend.transcode_enqueue_from_catalog(&qid, &k_q) {
                                        Ok(n) => {
                                            this.set_status(format!("Added {n} catalog video(s) to current tab."));
                                            this.ensure_tab_rows_loaded(&qid, true, cx);
                                        }
                                        Err(e) => this.set_error(e),
                                    }
                                    cx.notify();
                                }),
                            ))
                            .child(modal_btn(
                                "lib-sync-os",
                                "Sync OS Tags",
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    match this.backend.metadata_sync_os_tags(&k_sync, "push") {
                                        Ok(r) => this.set_status(format!("Synced OS tags for {} file(s).", r.len())),
                                        Err(e) => this.set_error(e),
                                    }
                                    cx.notify();
                                }),
                            ))
                            .child(modal_btn(
                                "lib-sidecars",
                                "Export Sidecars",
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    match this.backend.metadata_export_sidecars(&k_side) {
                                        Ok(n) => this.set_status(format!("Exported JSON/XMP sidecars for {n} file(s).")),
                                        Err(e) => this.set_error(e),
                                    }
                                    cx.notify();
                                }),
                            ))
                            .when_some(k_bf, |d, fk| {
                                d.child(modal_btn(
                                    "lib-black-frozen",
                                    "Inspect Black/Frozen",
                                    false,
                                    cx.listener(move |this, _, _, cx| {
                                        let backend = this.backend.clone();
                                        let k = fk.clone();
                                        this.set_status("Scanning sampled frames for black/frozen video…");
                                        cx.notify();
                                        cx.spawn(async move |this, cx| {
                                            let res = cx
                                                .background_executor()
                                                .spawn(async move { backend.analyze_black_frozen(&k) })
                                                .await;
                                            let _ = this.update(cx, |app, cx| {
                                                match res {
                                                    Ok(rep) => {
                                                        app.set_status(format!(
                                                            "Quality scan: {:.0}% black · {} frozen segment(s).",
                                                            rep.black_ratio * 100.0,
                                                            rep.frozen_intervals.len()
                                                        ));
                                                        app.library_ui.black_frozen = Some(rep);
                                                    }
                                                    Err(e) => app.set_error(e),
                                                }
                                                cx.notify();
                                            });
                                        })
                                        .detach();
                                    }),
                                ))
                            })
                            .when(!k_int_batch.is_empty(), |d| {
                                d.child(modal_btn(
                                    "lib-verify-int",
                                    "Verify Integrity (Tracked)",
                                    false,
                                    cx.listener(move |this, _, _, cx| {
                                        this.verify_catalog_selection(&k_int_batch, cx);
                                        cx.notify();
                                    }),
                                ))
                            })
                            .child(modal_btn(
                                "lib-prev-rename",
                                "Preview Batch Rename",
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    let tmpl = this.library_ui.rename_tmpl_input.read(cx).value().to_string();
                                    let opts = RenameOptions {
                                        template: tmpl,
                                        ..RenameOptions::default()
                                    };
                                    match this.backend.organize_preview_rename(&k_ren, &opts) {
                                        Ok(prev) => {
                                            this.library_ui.batch_preview = Some(prev);
                                        }
                                        Err(e) => this.set_error(e),
                                    }
                                    cx.notify();
                                }),
                            ))
                            .child(modal_btn(
                                "lib-prev-move",
                                "Preview Batch Move",
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    let dest = this.library_ui.move_dest_input.read(cx).value().to_string();
                                    match this.backend.organize_preview_move_copy(&k_mv, &dest, None, false) {
                                        Ok(prev) => {
                                            this.library_ui.batch_preview = Some(prev);
                                        }
                                        Err(e) => this.set_error(e),
                                    }
                                    cx.notify();
                                }),
                            ))
                    })
                    .child(
                        div()
                            .flex()
                            .gap(px(6.0))
                            .child(div().flex_1().child(Input::new(&lib.rename_tmpl_input).with_size(ComponentSize::XSmall)))
                            .child(div().flex_1().child(Input::new(&lib.move_dest_input).with_size(ComponentSize::XSmall))),
                    )
                    .when_some(lib.batch_preview.as_ref(), |d, prev| {
                        let pid_opt = prev.plan_id.clone();
                        let valid_cnt = prev.valid_count;
                        let err_cnt = prev.error_count;
                        let col_cnt = prev.collision_count;
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.0))
                                .p(px(10.0))
                                .rounded(px(8.0))
                                .bg(Palette::surface_elevated())
                                .border_1()
                                .border_color(if col_cnt > 0 || err_cnt > 0 { Palette::warn() } else { Palette::accent_border() })
                                .text_xs()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::text())
                                                .child(format!(
                                                    "Batch Plan Preview · {valid_cnt} valid · {col_cnt} collision(s) · {err_cnt} error(s)"
                                                )),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .gap(px(6.0))
                                                .when(valid_cnt > 0 && pid_opt.is_some(), |d2| {
                                                    let pid = pid_opt.clone().unwrap_or_default();
                                                    d2.child(modal_btn(
                                                        "lib-exec-batch",
                                                        "Execute Plan",
                                                        true,
                                                        cx.listener(move |this, _, _, cx| {
                                                            match this.backend.organize_execute_batch(&pid, "Catalog batch op") {
                                                                Ok(res) => {
                                                                    this.library_ui.batch_preview = None;
                                                                    this.set_status(format!("Executed batch op: {} succeeded, {} failed.", res.succeeded, res.failed));
                                                                    this.refresh_library_data(cx);
                                                                }
                                                                Err(e) => this.set_error(e),
                                                            }
                                                            cx.notify();
                                                        }),
                                                    ))
                                                })
                                                .child(modal_btn(
                                                    "lib-clr-batch",
                                                    "Cancel",
                                                    false,
                                                    cx.listener(|this, _, _, cx| {
                                                        this.library_ui.batch_preview = None;
                                                        cx.notify();
                                                    }),
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("lib-batch-preview-list")
                                        .flex()
                                        .flex_col()
                                        .gap(px(3.0))
                                        .max_h(px(160.0))
                                        .children(prev.items.iter().enumerate().map(|(idx, it)| {
                                            div()
                                                .id(SharedString::from(format!("lib-bp-it-{idx}")))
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
                                                                .child(format!("{} → {}", it.old_path, it.new_path)),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(4.0))
                                                                .flex_shrink_0()
                                                                .when(it.cross_volume, |b| {
                                                                    b.child(
                                                                        div()
                                                                            .px(px(5.0))
                                                                            .py(px(1.0))
                                                                            .rounded(px(4.0))
                                                                            .bg(Palette::warn_soft())
                                                                            .text_color(Palette::warn())
                                                                            .child("Cross-volume"),
                                                                    )
                                                                })
                                                                .when(it.collision, |b| {
                                                                    b.child(
                                                                        div()
                                                                            .px(px(5.0))
                                                                            .py(px(1.0))
                                                                            .rounded(px(4.0))
                                                                            .bg(Palette::danger_soft())
                                                                            .text_color(Palette::danger())
                                                                            .child("Collision"),
                                                                    )
                                                                }),
                                                        ),
                                                )
                                                .when_some(it.validation_error.as_ref(), |b, err| {
                                                    b.child(div().text_color(Palette::danger()).child(err.clone()))
                                                })
                                        }))
                                        .overflow_y_scrollbar(),
                                ),
                        )
                    })
                    // Results List
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .overflow_hidden()
                            .rounded(px(10.0))
                            .bg(Palette::surface())
                            .border_1()
                            .border_color(Palette::border())
                            .child(
                        div()
                            .id("lib-results-scroll")
                            .size_full()
                            .flex()
                            .flex_col()
                            .when(!lib.semantic_hits.is_empty(), |d| {
                                d.children(lib.semantic_hits.iter().enumerate().map(|(i, h)| {
                                    let fk = h.file_key.clone();
                                    let fk_ctx = h.file_key.clone();
                                    let fn_ctx = h.filename.clone();
                                    let path_ctx = h.path.clone();
                                    div()
                                        .id(SharedString::from(format!("lib-hit-{i}")))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .px(px(10.0))
                                        .py(px(7.0))
                                        .border_b_1()
                                        .border_color(Palette::border())
                                        .cursor_pointer()
                                        .on_mouse_down(
                                            MouseButton::Right,
                                            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                                cx.stop_propagation();
                                                this.open_library_context_menu(
                                                    ev.position,
                                                    None,
                                                    fk_ctx.clone(),
                                                    fn_ctx.clone(),
                                                    path_ctx.clone(),
                                                    window,
                                                    cx,
                                                );
                                            }),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.library_ui.active_location = None;
                                            this.library_ui.active_key = Some(fk.clone());
                                            this.library_ui.active_detail = this.backend.catalog_get_asset_detail(&fk).ok();
                                            cx.notify();
                                        }))
                                        .child(div().text_xs().text_color(Palette::text()).child(format!("{} @ {:.1}s", h.filename, h.best_timestamp_secs)))
                                        .child(div().text_xs().text_color(Palette::accent_text()).child(format!("{:.1}%", h.score * 100.0)))
                                }))
                            })
                            .when(lib.semantic_hits.is_empty(), |d| {
                                let entries = lib.page.as_ref().map(|p| p.items.clone()).unwrap_or_default();
                                let ordered_keys: std::sync::Arc<Vec<String>> = std::sync::Arc::new(
                                    entries.iter().map(|e| e.location_id.clone()).collect(),
                                );
                                let location_files: std::sync::Arc<Vec<(String, String)>> = std::sync::Arc::new(
                                    entries.iter().map(|e| (e.location_id.clone(), e.file_key.clone())).collect(),
                                );
                                d.children(entries.into_iter().map(|e| {
                                    let checked = lib.selected_keys.contains(&e.location_id);
                                    let fk_row = e.file_key.clone();
                                    let loc_row = e.location_id.clone();
                                    let loc_chk = e.location_id.clone();
                                    let loc_ctx = e.location_id.clone();
                                    let row_locations = std::sync::Arc::clone(&location_files);
                                    let check_locations = std::sync::Arc::clone(&location_files);
                                    let fk_ctx = e.file_key.clone();
                                    let fn_ctx = e.filename.clone();
                                    let path_ctx = e.path.clone();
                                    let ord_row = std::sync::Arc::clone(&ordered_keys);
                                    let ord_chk = std::sync::Arc::clone(&ordered_keys);
                                    div()
                                        .id(SharedString::from(format!("lib-row-{}", e.location_id)))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .px(px(10.0))
                                        .py(px(6.0))
                                        .border_b_1()
                                        .border_color(Palette::border())
                                        .cursor_pointer()
                                        .bg(if checked { Palette::accent_soft() } else { Palette::surface() })
                                        .on_mouse_down(
                                            MouseButton::Right,
                                            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                                cx.stop_propagation();
                                                this.open_library_context_menu(
                                                    ev.position,
                                                    Some(loc_ctx.clone()),
                                                    fk_ctx.clone(),
                                                    fn_ctx.clone(),
                                                    path_ctx.clone(),
                                                    window,
                                                    cx,
                                                );
                                            }),
                                        )
                                        .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                                            if ev.modifiers().shift {
                                                if this.library_ui.last_checked_anchor.is_none() {
                                                    this.library_ui.last_checked_anchor = this.library_ui.active_location.clone();
                                                }
                                                MediaShackApp::apply_shift_range_selection(
                                                    &mut this.library_ui.selected_keys,
                                                    &mut this.library_ui.last_checked_anchor,
                                                    &loc_row,
                                                    true,
                                                    &ord_row,
                                                );
                                                this.library_ui.remember_checked_locations(&row_locations);
                                            }
                                            this.library_ui.active_location = Some(loc_row.clone());
                                            this.library_ui.active_key = Some(fk_row.clone());
                                            this.library_ui.active_detail = this.backend.catalog_get_asset_detail(&fk_row).ok()
                                                .map(|detail| LibraryUiState::detail_at_location(detail, Some(&loc_row)));
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(8.0))
                                                .min_w_0()
                                                .child(checkbox(
                                                    SharedString::from(format!("lib-chk-{}", e.location_id)),
                                                    checked,
                                                    cx.listener(move |this, ev: &ClickEvent, _, cx| {
                                                        cx.stop_propagation();
                                                        if ev.modifiers().shift && this.library_ui.last_checked_anchor.is_none() {
                                                            this.library_ui.last_checked_anchor = this.library_ui.active_location.clone();
                                                        }
                                                        MediaShackApp::apply_shift_range_selection(
                                                            &mut this.library_ui.selected_keys,
                                                            &mut this.library_ui.last_checked_anchor,
                                                            &loc_chk,
                                                            ev.modifiers().shift,
                                                            &ord_chk,
                                                        );
                                                        this.library_ui.remember_checked_locations(&check_locations);
                                                        cx.notify();
                                                    }),
                                                ))
                                                .child(div().text_xs().text_color(Palette::text()).truncate().child(e.filename))
                                                .child(div().text_xs().text_color(Palette::muted()).child(e.video_codec.unwrap_or(e.media_type))),
                                        )
                                        .child(div().text_xs().text_color(Palette::muted()).child(format_bytes_pub(e.size_bytes)))
                                }).collect::<Vec<_>>())
                            })
                            .overflow_y_scrollbar(),
                            ),
                    )
                    // Pagination footer for Catalog Library
                    .when_some(lib.page.as_ref().filter(|_| lib.semantic_hits.is_empty() && lib.active_collection_id.is_none()), |d, pg| {
                        let total = pg.total_count;
                        let start = if total == 0 { 0 } else { lib.page_offset + 1 };
                        let end = (lib.page_offset + pg.items.len()).min(total);
                        let has_prev = lib.page_offset > 0;
                        let has_next = lib.page_offset + pg.items.len() < total;
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_xs()
                                .text_color(Palette::muted())
                                .child(format!("Showing {start}–{end} of {total} catalog items"))
                                .child(
                                    div()
                                        .flex()
                                        .gap(px(5.0))
                                        .when(has_prev, |b| {
                                            b.child(modal_btn(
                                                "lib-pg-prev",
                                                "← Prev 250",
                                                false,
                                                cx.listener(|this, _, _, cx| {
                                                    this.library_ui.page_offset = this.library_ui.page_offset.saturating_sub(250);
                                                    this.run_library_query(cx);
                                                }),
                                            ))
                                        })
                                        .when(has_next, |b| {
                                            b.child(modal_btn(
                                                "lib-pg-next",
                                                "Next 250 →",
                                                false,
                                                cx.listener(|this, _, _, cx| {
                                                    this.library_ui.page_offset = this.library_ui.page_offset.saturating_add(250);
                                                    this.run_library_query(cx);
                                                }),
                                            ))
                                        }),
                                ),
                        )
                    })
                    // Local LLM Proposal + Operation Undo footer
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(div().flex_1().child(Input::new(&lib.llm_prompt_input).with_size(ComponentSize::XSmall)))
                            .child(modal_btn(
                                "lib-llm-go",
                                "Propose w/ Local LLM",
                                false,
                                cx.listener(|this, _, _, cx| {
                                    let keys: Vec<String> = this.library_ui.selected_file_keys();
                                    let prompt = this.library_ui.llm_prompt_input.read(cx).value().to_string();
                                    let backend = this.backend.clone();
                                    this.set_status("Generating local LLM organization proposal…");
                                    cx.notify();
                                    cx.spawn(async move |this, cx| {
                                        let res = cx
                                            .background_executor()
                                            .spawn(async move { backend.llm_propose_organization(&prompt, &keys) })
                                            .await;
                                        let _ = this.update(cx, |app, cx| {
                                            match res {
                                                Ok(prop) => {
                                                    app.set_status(prop.summary.clone());
                                                    app.library_ui.llm_proposal = Some(prop);
                                                }
                                                Err(e) => app.set_error(e),
                                            }
                                            cx.notify();
                                        });
                                    })
                                    .detach();
                                }),
                            ))
                            .when_some(self.organize_ui.history_error.as_ref(), |d, _| {
                                d.child(modal_btn_when(
                                    "lib-retry-history", "Retry History", false,
                                    self.organize_ui.history_loading.then_some("Refreshing history"),
                                    cx.listener(|this, _, _, cx| this.refresh_operation_history(cx)),
                                ))
                            })
                            .when_some(self.organize_ui.batch_history.iter().find(|h| h.pending_count > 0).map(|h| h.id.clone()), |d, op_id| {
                                let org = &self.organize_ui;
                                d.child(modal_btn_when(
                                    "lib-undo-last", "Undo Latest Pending", false,
                                    if org.history_error.is_some() { Some("Refresh history to continue") }
                                    else if org.history_loading { Some("Refreshing history") }
                                    else { org.history_undo_id.is_some().then_some("Undo in progress") },
                                    cx.listener(move |this, _, _, cx| this.undo_operation_from_history(op_id.clone(), cx)),
                                ))
                            }),
                    ),
            )
    }
}
