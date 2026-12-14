use super::{Backend, MediaShackApp, TabType, UiMetaSnapshot};
use gpui_kit::{Context, Window};
use std::collections::{HashSet, VecDeque};
use std::sync::Arc;

enum NavigationWrite {
    Select {
        id: String,
        outgoing: String,
        checked: HashSet<String>,
    },
    Mode {
        id: String,
        mode: TabType,
    },
}

impl NavigationWrite {
    fn persist(&self, backend: &Backend) -> Result<(), String> {
        match self {
            Self::Select {
                id,
                outgoing,
                checked,
            } => {
                backend.save_checked_jobs(outgoing, checked);
                backend.select_queue_tab(id)
            }
            Self::Mode { id, mode } => backend.set_queue_tab_type(id, *mode).map(|_| ()),
        }
    }
}

/// Keep SQLite writes in click order, but apply the latest visible selection
/// immediately. Metadata refreshes can race any of these writes, including A→B→A.
#[derive(Default)]
pub(super) struct Navigation {
    writes: VecDeque<Arc<NavigationWrite>>,
}

impl Navigation {
    fn selected(&self) -> Option<&str> {
        self.writes.iter().rev().find_map(|w| match w.as_ref() {
            NavigationWrite::Select { id, .. } => Some(id.as_str()),
            _ => None,
        })
    }

    fn checked(&self, tab: &str) -> Option<&HashSet<String>> {
        self.writes.iter().rev().find_map(|w| match w.as_ref() {
            NavigationWrite::Select {
                outgoing, checked, ..
            } if outgoing == tab => Some(checked),
            _ => None,
        })
    }

    pub(super) fn mode(&self, tab: &str) -> Option<TabType> {
        self.writes.iter().rev().find_map(|w| match w.as_ref() {
            NavigationWrite::Mode { id, mode } if id == tab => Some(*mode),
            _ => None,
        })
    }

    pub(super) fn reconcile(&self, meta: &mut UiMetaSnapshot) {
        if self.writes.is_empty() {
            return;
        }
        if let Some(id) = self
            .selected()
            .filter(|id| meta.queues.iter().any(|t| t.id == *id))
        {
            meta.active_queue_id = id.to_owned();
        }
        for tab in &mut meta.queues {
            if let Some(mode) = self.mode(&tab.id) {
                tab.tab_type = mode;
            }
        }
    }
}

impl MediaShackApp {
    fn enqueue_navigation(&mut self, write: NavigationWrite, cx: &mut Context<Self>) {
        let write = Arc::new(write);
        self.navigation.writes.push_back(write.clone());
        if self.navigation.writes.len() > 1 {
            return;
        }
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let mut next = Some(write);
            while let Some(write) = next {
                let backend = backend.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move { write.persist(&backend) })
                    .await;
                next = this
                    .update(cx, |app, cx| {
                        app.navigation.writes.pop_front();
                        if let Err(error) = result {
                            app.set_error(error);
                            let selected = app.active_queue_id();
                            app.reload_meta_only(cx);
                            let canonical = app.active_queue_id();
                            if selected != canonical {
                                app.selected_job_id = None;
                                app.selected_ids = app.backend.load_checked_jobs(&canonical);
                                app.transcode.queue_checked_ids.clear();
                                app.ensure_tab_rows_loaded(&canonical, false, cx);
                                if app.transcode.queue_view_active {
                                    app.ensure_queue_jobs_loaded(&canonical, true, cx);
                                }
                            }
                        }
                        app.navigation.writes.front().cloned()
                    })
                    .ok()
                    .flatten();
            }
        })
        .detach();
    }

    pub(in crate::ui) fn persist_workspace_mode(
        &mut self,
        id: String,
        mode: TabType,
        cx: &mut Context<Self>,
    ) {
        self.enqueue_navigation(NavigationWrite::Mode { id, mode }, cx);
    }

    pub(super) fn select_resource_tab(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let outgoing = self.active_queue_id();
        self.settings.settings_open = false;
        self.library_view_active = false;
        if outgoing != id {
            self.enqueue_navigation(
                NavigationWrite::Select {
                    id: id.to_owned(),
                    outgoing,
                    checked: self.selected_ids.clone(),
                },
                cx,
            );
            if let Some(meta) = self.meta.as_mut() {
                meta.active_queue_id = id.to_owned();
            }
            self.sync_active_tab_ui_state(window, cx);
            self.selected_ids = self
                .navigation
                .checked(id)
                .cloned()
                .unwrap_or_else(|| self.backend.load_checked_jobs(id));
            if self.tab_rows_cache.contains_key(id) {
                self.refresh_tab_drive_status(id, cx);
            }
            if self
                .active_tab()
                .is_some_and(|t| t.tab_type == TabType::Organize)
            {
                self.refresh_organize_overview(id);
            }
        }
        if self.transcode.queue_view_active {
            self.ensure_queue_jobs_loaded(id, true, cx);
        }
        self.ensure_tab_rows_loaded(id, false, cx);
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum RowsPhase {
    Ready,
    Loading,
    Unavailable,
}

// A positive summary count is not a row set. Conversely a loaded, truly
// empty queue must not be held by a read for a different tab.
pub(super) fn rows_phase(has_rows: Option<bool>, loading: Option<&str>, id: &str) -> RowsPhase {
    match has_rows {
        Some(true) => RowsPhase::Ready,
        _ if loading == Some(id) => RowsPhase::Loading,
        Some(false) => RowsPhase::Ready,
        None => RowsPhase::Unavailable,
    }
}

#[cfg(test)]
mod tests {
    use super::{rows_phase, Navigation, NavigationWrite, RowsPhase, TabType};
    use std::sync::Arc;

    #[test]
    fn empty_requires_a_loaded_row_set_for_this_tab() {
        assert_eq!(rows_phase(None, Some("b"), "b"), RowsPhase::Loading);
        assert_eq!(rows_phase(None, Some("a"), "b"), RowsPhase::Unavailable);
        assert_eq!(rows_phase(None, None, "b"), RowsPhase::Unavailable);
        assert_eq!(rows_phase(Some(false), Some("a"), "b"), RowsPhase::Ready);
        assert_eq!(rows_phase(Some(false), Some("b"), "b"), RowsPhase::Loading);
        assert_eq!(rows_phase(Some(true), Some("b"), "b"), RowsPhase::Ready);
    }

    #[test]
    fn keep_latest_tab_mode_and_checked_jobs_across_pending_writes() {
        let mut nav = Navigation::default();
        for (outgoing, id) in [("a", "b"), ("b", "a")] {
            nav.writes.push_back(Arc::new(NavigationWrite::Select {
                id: id.into(),
                outgoing: outgoing.into(),
                checked: [outgoing.into()].into(),
            }));
        }
        for mode in [TabType::Explore, TabType::Edit, TabType::Explore] {
            nav.writes.push_back(Arc::new(NavigationWrite::Mode {
                id: "a".into(),
                mode,
            }));
        }
        assert_eq!(nav.selected(), Some("a"));
        assert!(nav.checked("a").unwrap().contains("a"));
        assert_eq!(nav.mode("b"), None);
        nav.writes.pop_front();
        assert_eq!(nav.selected(), Some("a"));
        nav.writes.pop_front();
        assert_eq!(nav.selected(), None);
        for _ in 0..3 {
            assert_eq!(nav.mode("a"), Some(TabType::Explore));
            nav.writes.pop_front();
        }
        assert_eq!(nav.mode("a"), None);
    }
}
