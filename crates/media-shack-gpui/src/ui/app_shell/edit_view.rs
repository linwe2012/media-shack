use super::helpers::{format_bytes_pub, format_duration_pub};
use super::MediaShackApp;
use crate::models::{ContainerFormat, TabType, VideoTransform};
use crate::ui::components::*;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{Sizable, Size as ComponentSize};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use media_shack_core::app_service::edit_queue::EditQueueStep;
use media_shack_core::video_ops::{
    default_chapters_output_path, default_hls_output_path, default_merge_output_path,
    default_rotate_output_path, format_chapter_list_text, format_timestamp_hms, is_mpeg_ts_path,
    parse_chapter_list_text, parse_timestamp_secs, sort_paths_naturally, ChapterMarker,
    ChaptersRequest, HlsInspection, HlsMergeRequest, MergeMode, MergePreflightReport,
    MergeRequest, RotateMode, RotateRequest, VideoChaptersInspection, VideoOpProgress,
    VideoOpResult,
};
use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::ui) enum EditSubTool {
    #[default]
    Merge,
    Rotate,
    Chapters,
    Hls,
}

#[derive(Clone)]
pub(super) enum WorkspaceDrag {
    Jobs { tab: String, ids: Vec<String> },
    EditClip { tab: String, path: String },
}
pub(super) struct WorkspaceDragPreview(usize);
impl Render for WorkspaceDragPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded(px(6.))
            .px(px(8.))
            .py(px(4.))
            .text_sm()
            .bg(Palette::surface())
            .text_color(Palette::text())
            .child(if self.0 == 1 {
                "Video clip".to_string()
            } else {
                format!("{} clips", self.0)
            })
    }
}
impl WorkspaceDrag {
    pub(super) fn preview(
        drag: &Self,
        _: Point<Pixels>,
        _: &mut Window,
        cx: &mut App,
    ) -> Entity<WorkspaceDragPreview> {
        cx.new(|_| {
            WorkspaceDragPreview(match drag {
                Self::Jobs { ids, .. } => ids.len(),
                _ => 1,
            })
        })
    }
}

pub(in crate::ui) struct EditUiState {
    owner: String,
    generation: u64,
    loaded: bool,
    clips: Vec<String>,
    steps: Vec<EditQueueStep>,
    updating_queue: bool,
    pub sub_tool: EditSubTool,
    pub synced_queue_id: String,
    pub merge_order: Vec<String>,
    pub merge_excluded: HashSet<String>,
    pub merge_mode: MergeMode,
    pub merge_container: ContainerFormat,
    pub merge_add_chapters: bool,
    pub preflight: Option<MergePreflightReport>,
    pub preflight_busy: bool,
    pub rotate_path: Option<String>,
    pub rotate_transform: VideoTransform,
    pub rotate_mode: RotateMode,
    pub rotate_container: ContainerFormat,
    pub chapters_path: Option<String>,
    pub chapters_inspection: Option<VideoChaptersInspection>,
    pub chapters_loading: bool,
    pub chapters_draft: Vec<ChapterMarker>,
    pub chapters_container: ContainerFormat,
    pub chapters_import_open: bool,
    pub chapter_time_input: Entity<InputState>,
    pub chapter_title_input: Entity<InputState>,
    pub chapter_import_input: Entity<InputState>,
    pub hls_input_path: Option<String>,
    pub hls_inspection: Option<HlsInspection>,
    pub hls_loading: bool,
    pub hls_inspect_gen: u64,
    pub hls_container: ContainerFormat,
    pub op_busy: bool,
    pub op_progress: Option<VideoOpProgress>,
    pub op_result: Option<VideoOpResult>,
    pub op_error: Option<String>,
    pub merge_selected_idx: Option<usize>,
    pub chapter_selected_idx: Option<usize>,
    pub chapters_undo: Option<Vec<ChapterMarker>>,
    pub chapters_auto_count: usize,
}

impl EditUiState {
    pub fn new(window: &mut Window, cx: &mut Context<MediaShackApp>) -> Self {
        let chapter_time_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("00:00")
                .default_value("00:00")
        });
        let chapter_title_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Chapter title (e.g. Intro, Scene 2)")
        });
        let chapter_import_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("00:00 Intro | 01:25 Scene 2 (one per line or paste list)")
        });
        Self {
            owner: String::new(),
            generation: 0,
            loaded: false,
            clips: Vec::new(),
            steps: Vec::new(),
            updating_queue: false,
            sub_tool: EditSubTool::Merge,
            synced_queue_id: String::new(),
            merge_order: Vec::new(),
            merge_excluded: HashSet::new(),
            merge_mode: MergeMode::Auto,
            merge_container: ContainerFormat::Mkv,
            merge_add_chapters: true,
            preflight: None,
            preflight_busy: false,
            rotate_path: None,
            rotate_transform: VideoTransform::Rotate90Cw,
            rotate_mode: RotateMode::LosslessMetadata,
            rotate_container: ContainerFormat::Mkv,
            chapters_path: None,
            chapters_inspection: None,
            chapters_loading: false,
            chapters_draft: Vec::new(),
            chapters_container: ContainerFormat::Mkv,
            chapters_import_open: false,
            chapter_time_input,
            chapter_title_input,
            chapter_import_input,
            hls_input_path: None,
            hls_inspection: None,
            hls_loading: false,
            hls_inspect_gen: 0,
            hls_container: ContainerFormat::Mp4,
            op_busy: false,
            op_progress: None,
            op_result: None,
            op_error: None,
            merge_selected_idx: None,
            chapter_selected_idx: None,
            chapters_undo: None,
            chapters_auto_count: 5,
        }
    }
}

fn short_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string())
}

impl MediaShackApp {
    /// Returns the ordered list of real source paths in the active tab, respecting any
    /// user-applied reordering for the current tab.
    pub(in crate::ui) fn effective_edit_merge_paths(&self) -> Vec<String> {
        let qid = self.active_queue_id();
        if self.edit_ui.owner != qid {
            return Vec::new();
        }
        let live_paths = self.edit_ui.clips.clone();
        let live_set: HashSet<_> = live_paths.iter().cloned().collect();
        if self.edit_ui.synced_queue_id != qid || self.edit_ui.merge_order.is_empty() {
            return live_paths;
        }
        let mut ordered = Vec::with_capacity(live_paths.len());
        let mut seen = HashSet::with_capacity(live_paths.len());
        for p in &self.edit_ui.merge_order {
            if live_set.contains(p) && seen.insert(p.clone()) {
                ordered.push(p.clone());
            }
        }
        for p in live_paths {
            if seen.insert(p.clone()) {
                ordered.push(p);
            }
        }
        ordered
    }

    fn effective_included_merge_paths(&self) -> Vec<String> {
        let qid = self.active_queue_id();
        let all = self.effective_edit_merge_paths();
        if self.edit_ui.synced_queue_id != qid {
            return all;
        }
        all.into_iter()
            .filter(|p| !self.edit_ui.merge_excluded.contains(p))
            .collect()
    }

    fn effective_rotate_target(&self) -> Option<String> {
        let all = self.effective_edit_merge_paths();
        if let Some(ref p) = self.edit_ui.rotate_path {
            if all.iter().any(|x| x == p) {
                return Some(p.clone());
            }
        }
        all.into_iter().next()
    }

    fn effective_chapters_target(&self) -> Option<String> {
        let all = self.effective_edit_merge_paths();
        if let Some(ref p) = self.edit_ui.chapters_path {
            if all.iter().any(|x| x == p) {
                return Some(p.clone());
            }
        }
        all.into_iter().next()
    }

    fn ensure_edit_order_synced(&mut self) {
        let qid = self.active_queue_id();
        let ordered = self.effective_edit_merge_paths();
        if self.edit_ui.synced_queue_id != qid {
            self.edit_ui.synced_queue_id = qid;
            self.edit_ui.merge_excluded.clear();
            self.edit_ui.preflight = None;
        }
        self.edit_ui.merge_order = ordered;
    }

    pub(in crate::ui) fn run_edit_merge_preflight(&mut self, cx: &mut Context<Self>) {
        if self.edit_ui.preflight_busy || self.edit_ui.op_busy {
            return;
        }
        let inputs = self.effective_included_merge_paths();
        if inputs.len() < 2 {
            self.edit_ui.op_error =
                Some("Select at least 2 clips to check compatibility.".to_string());
            cx.notify();
            return;
        }
        self.edit_ui.preflight_busy = true;
        self.edit_ui.op_error = None;
        cx.notify();

        let target_qid = self.active_queue_id();
        let expected_inputs = inputs.clone();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { backend.service.edit_analyze_merge(inputs) })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.edit_ui.preflight_busy = false;
                if app.active_queue_id() != target_qid
                    || app.effective_included_merge_paths() != expected_inputs
                {
                    cx.notify();
                    return;
                }
                match res {
                    Ok(report) => {
                        app.edit_ui.merge_container = report.recommended_container;
                        app.edit_ui.preflight = Some(report);
                    }
                    Err(err) => {
                        app.edit_ui.op_error = Some(err.clone());
                        app.set_error(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::ui) fn inspect_edit_chapters(
        &mut self,
        input_path: String,
        cx: &mut Context<Self>,
    ) {
        if self.edit_ui.chapters_loading {
            return;
        }
        self.edit_ui.chapters_path = Some(input_path.clone());
        self.edit_ui.chapters_loading = true;
        self.edit_ui.op_error = None;
        cx.notify();

        let backend = self.backend.clone();
        let target_check = input_path.clone();
        let target_qid = self.active_queue_id();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { backend.service.edit_inspect_chapters(input_path) })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.edit_ui.chapters_loading = false;
                if app.active_queue_id() != target_qid
                    || app.edit_ui.chapters_path.as_deref() != Some(target_check.as_str())
                {
                    cx.notify();
                    return;
                }
                match res {
                    Ok(insp) => {
                        app.edit_ui.chapters_container = insp.recommended_container;
                        app.edit_ui.chapters_draft = insp.chapters.clone();
                        app.edit_ui.chapters_inspection = Some(insp);
                    }
                    Err(err) => {
                        app.edit_ui.op_error = Some(err.clone());
                        app.set_error(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::ui) fn add_edit_chapter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw_time = self.edit_ui.chapter_time_input.read(cx).value().to_string();
        let raw_title = self
            .edit_ui
            .chapter_title_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let start_secs = match parse_timestamp_secs(&raw_time) {
            Ok(s) => s,
            Err(err) => {
                self.edit_ui.op_error = Some(err);
                cx.notify();
                return;
            }
        };
        let title = if raw_title.is_empty() {
            format!("Chapter {}", self.edit_ui.chapters_draft.len() + 1)
        } else {
            raw_title
        };
        self.edit_ui.chapters_draft.push(ChapterMarker {
            start_secs,
            end_secs: None,
            title,
        });
        self.edit_ui.chapters_draft.sort_by(|a, b| {
            a.start_secs
                .partial_cmp(&b.start_secs)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        self.edit_ui.op_error = None;
        let next_ts = format_timestamp_hms(start_secs + 60.0);
        self.edit_ui
            .chapter_time_input
            .update(cx, |s, cx| s.set_value(next_ts, window, cx));
        self.edit_ui
            .chapter_title_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        cx.notify();
    }

    pub(in crate::ui) fn import_edit_chapters_text(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let raw = self
            .edit_ui
            .chapter_import_input
            .read(cx)
            .value()
            .to_string();
        // Support both newline-separated and `|`-separated single-line pastes in GPUI InputState
        let normalized = if raw.contains('\n') {
            raw
        } else {
            raw.replace(" | ", "\n")
        };
        match parse_chapter_list_text(&normalized) {
            Ok(parsed) => {
                let count = parsed.len();
                self.edit_ui.chapters_undo = Some(self.edit_ui.chapters_draft.clone());
                self.edit_ui.chapters_draft = parsed;
                self.edit_ui.chapters_import_open = false;
                self.edit_ui.op_error = None;
                self.edit_ui
                    .chapter_import_input
                    .update(cx, |s, cx| s.set_value("", window, cx));
                self.set_status(format!("Imported {count} chapter marker(s)."));
            }
            Err(err) => {
                self.edit_ui.op_error = Some(err);
            }
        }
        cx.notify();
    }

    pub(in crate::ui) fn run_edit_merge(&mut self, cx: &mut Context<Self>) {
        if self.edit_ui.op_busy {
            return;
        }
        let inputs = self.effective_included_merge_paths();
        if inputs.len() < 2 {
            self.edit_ui.op_error = Some("Select at least 2 clips to merge.".to_string());
            cx.notify();
            return;
        }
        let req = MergeRequest {
            queue_id: self.active_queue_id(),
            input_paths: inputs,
            output_path: None,
            container: self.edit_ui.merge_container,
            mode: self.edit_ui.merge_mode,
            add_chapters: self.edit_ui.merge_add_chapters,
        };
        self.edit_ui.op_busy = true;
        self.edit_ui.op_error = None;
        self.edit_ui.op_result = None;
        self.edit_ui.op_progress = Some(VideoOpProgress {
            op_id: String::new(),
            queue_id: req.queue_id.clone(),
            kind: "merge".to_string(),
            stage: "Preparing merge…".to_string(),
            percent: 0.0,
            out_time_secs: 0.0,
            total_duration_secs: None,
            bytes_written: 0,
        });
        cx.notify();

        let progress_slot: Arc<Mutex<Option<VideoOpProgress>>> = Arc::new(Mutex::new(None));
        let done_flag = Arc::new(AtomicBool::new(false));
        let poll_slot = progress_slot.clone();
        let poll_done = done_flag.clone();
        cx.spawn(async move |this, cx| {
            while !poll_done.load(Ordering::Acquire) {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                let latest = poll_slot.lock().ok().and_then(|g| g.clone());
                if let Some(prog) = latest {
                    if this
                        .update(cx, |app, cx| {
                            if app.edit_ui.op_busy {
                                app.edit_ui.op_progress = Some(prog);
                                cx.notify();
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }
        })
        .detach();

        let backend = self.backend.clone();
        let worker_slot = progress_slot;
        let worker_done = done_flag;
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let out = backend.service.edit_run_merge(req, move |prog| {
                        if let Ok(mut g) = worker_slot.lock() {
                            *g = Some(prog);
                        }
                    });
                    worker_done.store(true, Ordering::Release);
                    out
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.edit_ui.op_busy = false;
                app.edit_ui.op_progress = None;
                match res {
                    Ok(result) => {
                        app.set_status(format!(
                            "Merged output saved to {}",
                            short_name(&result.output_path)
                        ));
                        app.edit_ui.op_result = Some(result);
                    }
                    Err(err) => {
                        app.edit_ui.op_error = Some(err.clone());
                        app.set_error(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn sync_edit_workset(&mut self, cx: &mut Context<Self>) {
        let tab = self
            .active_tab()
            .filter(|q| q.tab_type == TabType::Edit)
            .map(|q| q.id.clone())
            .unwrap_or_default();
        if tab != self.edit_ui.owner {
            self.edit_ui.owner = tab.clone();
            self.edit_ui.clips.clear();
            self.edit_ui.steps.clear();
            self.edit_ui.loaded = false;
            self.edit_ui.rotate_path = None;
            self.edit_ui.chapters_path = None;
            self.edit_ui.op_error = None;
            self.edit_ui.op_result = None;
            self.edit_ui.op_progress = None;
            self.edit_ui.generation = self.edit_ui.generation.wrapping_add(1);
            if !tab.is_empty() {
                self.reload_edit_workset(cx);
            }
        }
    }

    fn reload_edit_workset(&mut self, cx: &mut Context<Self>) {
        let tab = self.edit_ui.owner.clone();
        if tab.is_empty() {
            return;
        }
        self.edit_ui.generation = self.edit_ui.generation.wrapping_add(1);
        let generation = self.edit_ui.generation;
        let service = self.backend.service.clone();
        cx.spawn(async move |this, cx| loop {
            let (svc, id) = (service.clone(), tab.clone());
            let (clips, steps, running) = cx
                .background_executor()
                .spawn(async move {
                    (
                        svc.edit_workspace_clips(&id),
                        svc.edit_queue_steps(&id),
                        svc.edit_queue_running(Some(&id)),
                    )
                })
                .await;
            let current = this
                .update(cx, |app, cx| {
                    if app.edit_ui.owner != tab || app.edit_ui.generation != generation {
                        return false;
                    }
                    match clips {
                        Ok(items) => app.edit_ui.clips = items,
                        Err(e) => app.edit_ui.op_error = Some(e),
                    }
                    match steps {
                        Ok(items) => app.edit_ui.steps = items,
                        Err(e) => app.edit_ui.op_error = Some(e),
                    }
                    app.edit_ui.loaded = true;
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if !current || !running {
                break;
            }
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
        })
        .detach();
    }

    pub(super) fn pick_edit_clips(&mut self, cx: &mut Context<Self>) {
        if self.block_test_file_access(cx) {
            return;
        }
        if cfg!(debug_assertions) && !self.settings.ui_settings.allow_external_files {
            self.edit_ui.op_error = Some("Disable Sandbox Mode to add local videos.".into());
            cx.notify();
            return;
        }
        let tab = self.active_queue_id();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Add Clips to Edit".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picker.await {
                let _ = this.update(cx, |app, cx| {
                    if app.active_queue_id() == tab {
                        app.add_paths_to_edit(tab, paths, cx);
                    }
                });
            }
        })
        .detach();
    }

    pub(super) fn add_paths_to_edit(
        &mut self,
        tab: String,
        paths: Vec<std::path::PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let paths: Vec<_> = paths
            .into_iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        self.edit_action(
            tab,
            move |svc, _id| svc.edit_add_local_clips(&_id, &paths),
            cx,
        );
    }

    fn edit_action(
        &mut self,
        tab: String,
        action: impl FnOnce(Arc<media_shack_core::AppService>, String) -> Result<(), String>
            + Send
            + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.edit_ui.updating_queue {
            return;
        }
        self.edit_ui.updating_queue = true;
        self.edit_ui.op_error = None;
        cx.notify();
        let service = self.backend.service.clone();
        cx.spawn(async move |this, cx| {
            let id = tab.clone();
            let result = cx
                .background_executor()
                .spawn(async move { action(service, id) })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.edit_ui.updating_queue = false;
                if app.edit_ui.owner == tab {
                    if let Err(e) = result {
                        app.edit_ui.op_error = Some(e);
                    }
                    app.reload_edit_workset(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn accept_workspace_drag(
        &mut self,
        drag: &WorkspaceDrag,
        dest: Option<&str>,
        playground: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match drag {
            WorkspaceDrag::Jobs { tab, ids } if self.active_queue_id() == *tab => {
                if playground {
                    self.playground_open_job_ids(ids, cx);
                    return;
                }
                let (service, source, dest, ids) = (
                    self.backend.service.clone(),
                    tab.clone(),
                    dest.map(str::to_owned),
                    ids.clone(),
                );
                cx.spawn_in(window, async move |this, cx| {
                    let expected = source.clone();
                    let result = cx
                        .background_executor()
                        .spawn(async move {
                            service.edit_forward_jobs(&source, dest.as_deref(), None, &ids, false)
                        })
                        .await;
                    let _ = cx.update(|window, cx| {
                        let _ = this.update(cx, |app, cx| {
                            match result {
                                Ok(q) => {
                                    if let Some(meta) = app.meta.as_mut() {
                                        if !meta.queues.iter().any(|x| x.id == q.id) {
                                            meta.queues.push(q.clone());
                                        }
                                    }
                                    if app.active_queue_id() == expected
                                        && app
                                            .active_tab()
                                            .is_some_and(|q| q.tab_type == TabType::Encode)
                                    {
                                        app.select_resource_tab(&q.id, window, cx);
                                    }
                                }
                                Err(e) => app.set_error(e),
                            }
                            cx.notify();
                        });
                    });
                })
                .detach();
            }
            WorkspaceDrag::EditClip { tab, path } if self.active_queue_id() == *tab => {
                if let Some(dest) = dest.filter(|dest| *dest != tab) {
                    let (dest, path) = (dest.to_owned(), path.clone());
                    self.edit_action(
                        tab.clone(),
                        move |svc, source| svc.edit_move_clip(&source, &dest, &path),
                        cx,
                    );
                }
            }
            _ => {}
        }
    }

    pub(in crate::ui) fn run_edit_rotate(&mut self, cx: &mut Context<Self>) {
        if self.edit_ui.op_busy || !self.edit_ui.rotate_transform.is_active() {
            return;
        }
        let Some(input_path) = self.effective_rotate_target() else {
            return;
        };
        let tab = self.active_queue_id();
        let req = RotateRequest {
            queue_id: tab.clone(),
            input_path,
            output_path: None,
            transform: self.edit_ui.rotate_transform,
            mode: self.edit_ui.rotate_mode,
            container: self.edit_ui.rotate_container,
        };
        self.edit_action(
            tab,
            move |svc, _| svc.edit_queue_add(req, Arc::new(|_| {})),
            cx,
        );
    }

    pub(in crate::ui) fn run_edit_write_chapters(&mut self, cx: &mut Context<Self>) {
        if self.edit_ui.op_busy {
            return;
        }
        let Some(input_path) = self.effective_chapters_target() else {
            self.edit_ui.op_error = Some("Select a video clip first.".to_string());
            cx.notify();
            return;
        };
        let clearing = self.edit_ui.chapters_draft.is_empty();
        let req = ChaptersRequest {
            queue_id: self.active_queue_id(),
            input_path,
            output_path: None,
            container: self.edit_ui.chapters_container,
            chapters: self.edit_ui.chapters_draft.clone(),
        };
        self.edit_ui.op_busy = true;
        self.edit_ui.op_error = None;
        self.edit_ui.op_result = None;
        self.edit_ui.op_progress = Some(VideoOpProgress {
            op_id: String::new(),
            queue_id: req.queue_id.clone(),
            kind: "chapters".to_string(),
            stage: if clearing {
                "Clearing chapter markers…".to_string()
            } else {
                "Writing chapter markers…".to_string()
            },
            percent: 0.0,
            out_time_secs: 0.0,
            total_duration_secs: None,
            bytes_written: 0,
        });
        cx.notify();

        let progress_slot: Arc<Mutex<Option<VideoOpProgress>>> = Arc::new(Mutex::new(None));
        let done_flag = Arc::new(AtomicBool::new(false));
        let poll_slot = progress_slot.clone();
        let poll_done = done_flag.clone();
        cx.spawn(async move |this, cx| {
            while !poll_done.load(Ordering::Acquire) {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                let latest = poll_slot.lock().ok().and_then(|g| g.clone());
                if let Some(prog) = latest {
                    if this
                        .update(cx, |app, cx| {
                            if app.edit_ui.op_busy {
                                app.edit_ui.op_progress = Some(prog);
                                cx.notify();
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }
        })
        .detach();

        let backend = self.backend.clone();
        let worker_slot = progress_slot;
        let worker_done = done_flag;
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let out = backend.service.edit_write_chapters(req, move |prog| {
                        if let Ok(mut g) = worker_slot.lock() {
                            *g = Some(prog);
                        }
                    });
                    worker_done.store(true, Ordering::Release);
                    out
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.edit_ui.op_busy = false;
                app.edit_ui.op_progress = None;
                match res {
                    Ok(result) => {
                        app.set_status(format!(
                            "Saved chapters to {}",
                            short_name(&result.output_path)
                        ));
                        app.edit_ui.op_result = Some(result);
                    }
                    Err(err) => {
                        app.edit_ui.op_error = Some(err.clone());
                        app.set_error(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::ui) fn cancel_edit_op(&mut self, cx: &mut Context<Self>) {
        if self.backend.service.edit_cancel_op(None) {
            self.set_status("Canceling active Edit operation…");
            cx.notify();
        }
    }

    pub(super) fn pick_hls_folder(&mut self, cx: &mut Context<Self>) {
        if self.block_test_file_access(cx) {
            return;
        }
        if cfg!(debug_assertions) && !self.settings.ui_settings.allow_external_files {
            self.edit_ui.op_error = Some("Disable Sandbox Mode to pick a local folder.".into());
            cx.notify();
            return;
        }
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Select M3U8 / HLS Folder".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picker.await {
                if let Some(first) = paths.into_iter().next() {
                    let target = first.to_string_lossy().into_owned();
                    let _ = this.update(cx, |app, cx| {
                        app.inspect_edit_hls(target, None, cx);
                    });
                }
            }
        })
        .detach();
    }

    pub(super) fn pick_hls_file(&mut self, cx: &mut Context<Self>) {
        if self.block_test_file_access(cx) {
            return;
        }
        if cfg!(debug_assertions) && !self.settings.ui_settings.allow_external_files {
            self.edit_ui.op_error = Some("Disable Sandbox Mode to pick a local playlist.".into());
            cx.notify();
            return;
        }
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select .m3u8 Playlist".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picker.await {
                if let Some(first) = paths.into_iter().next() {
                    let target = first.to_string_lossy().into_owned();
                    let _ = this.update(cx, |app, cx| {
                        app.inspect_edit_hls(target, None, cx);
                    });
                }
            }
        })
        .detach();
    }

    pub(in crate::ui) fn inspect_edit_hls(
        &mut self,
        input_path: String,
        selected_playlist: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.edit_ui.hls_inspect_gen = self.edit_ui.hls_inspect_gen.wrapping_add(1);
        let gen = self.edit_ui.hls_inspect_gen;
        self.edit_ui.hls_input_path = Some(input_path.clone());
        self.edit_ui.hls_loading = true;
        self.edit_ui.op_error = None;
        cx.notify();

        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    backend
                        .service
                        .edit_inspect_hls(input_path, selected_playlist)
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.edit_ui.hls_inspect_gen != gen {
                    return;
                }
                app.edit_ui.hls_loading = false;
                match res {
                    Ok(insp) => {
                        app.edit_ui.hls_inspection = Some(insp);
                    }
                    Err(err) => {
                        app.edit_ui.hls_inspection = None;
                        app.edit_ui.op_error = Some(err.clone());
                        app.set_error(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::ui) fn run_edit_hls_merge(&mut self, cx: &mut Context<Self>) {
        if self.edit_ui.op_busy || self.edit_ui.hls_loading {
            return;
        }
        let Some(insp) = self.edit_ui.hls_inspection.clone() else {
            self.edit_ui.op_error = Some("Drop or select an M3U8 playlist or folder first.".into());
            cx.notify();
            return;
        };
        if !insp.blocking_errors.is_empty() {
            self.edit_ui.op_error = Some(insp.blocking_errors.join(" "));
            cx.notify();
            return;
        }
        let req = HlsMergeRequest {
            queue_id: self.active_queue_id(),
            input_path: insp.input_path.clone(),
            playlist_path: if insp.selected_playlist.is_empty() {
                None
            } else {
                Some(insp.selected_playlist.clone())
            },
            output_path: None,
            container: self.edit_ui.hls_container,
        };
        self.edit_ui.op_busy = true;
        self.edit_ui.op_error = None;
        self.edit_ui.op_result = None;
        self.edit_ui.op_progress = Some(VideoOpProgress {
            op_id: String::new(),
            queue_id: req.queue_id.clone(),
            kind: "hls".to_string(),
            stage: "Preparing M3U8 merge…".to_string(),
            percent: 0.0,
            out_time_secs: 0.0,
            total_duration_secs: (insp.present_duration_secs > 0.0)
                .then_some(insp.present_duration_secs),
            bytes_written: 0,
        });
        cx.notify();

        let progress_slot: Arc<Mutex<Option<VideoOpProgress>>> = Arc::new(Mutex::new(None));
        let done_flag = Arc::new(AtomicBool::new(false));
        let poll_slot = progress_slot.clone();
        let poll_done = done_flag.clone();
        cx.spawn(async move |this, cx| {
            while !poll_done.load(Ordering::Acquire) {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                let latest = poll_slot.lock().ok().and_then(|g| g.clone());
                if let Some(prog) = latest {
                    if this
                        .update(cx, |app, cx| {
                            if app.edit_ui.op_busy {
                                app.edit_ui.op_progress = Some(prog);
                                cx.notify();
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }
        })
        .detach();

        let backend = self.backend.clone();
        let worker_slot = progress_slot;
        let worker_done = done_flag;
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let out = backend.service.edit_run_hls_merge(req, move |prog| {
                        if let Ok(mut g) = worker_slot.lock() {
                            *g = Some(prog);
                        }
                    });
                    worker_done.store(true, Ordering::Release);
                    out
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.edit_ui.op_busy = false;
                app.edit_ui.op_progress = None;
                match res {
                    Ok(result) => {
                        app.set_status(format!(
                            "Merged HLS stream to {}",
                            short_name(&result.output_path)
                        ));
                        app.edit_ui.op_result = Some(result);
                    }
                    Err(err) => {
                        app.edit_ui.op_error = Some(err.clone());
                        app.set_error(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::ui) fn render_edit_workspace(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sub_tool = self.edit_ui.sub_tool;
        let all_paths = self.effective_edit_merge_paths();
        let included_paths = self.effective_included_merge_paths();
        let ts_count = all_paths
            .iter()
            .filter(|p| is_mpeg_ts_path(Path::new(p)))
            .count();

        let mut scroll_col = div()
            .id("edit-workspace-scroll")
            .flex()
            .flex_col()
            .size_full()
            .gap(px(12.0))
            .pr(px(4.0))
            // Header + sub-tool switcher
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .p(px(14.0))
                    .rounded(px(12.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(lucide_icon(
                                        IconName::Scissors,
                                        15.0,
                                        Palette::accent_text(),
                                    ))
                                    .child("Edit Videos"),
                            )
                            .child(div().text_xs().text_color(Palette::muted()).child(format!(
                                "{} clip(s) loaded{} · Originals are never modified.",
                                all_paths.len(),
                                if ts_count > 0 {
                                    format!(" ({ts_count} MPEG-TS/M2TS)")
                                } else {
                                    String::new()
                                }
                            ))),
                    )
                    .child(
                        seg_track()
                            .child(seg_option(
                                "edit-subtool-merge",
                                "Merge Clips",
                                sub_tool == EditSubTool::Merge,
                                false,
                                cx.listener(|this, _, _, cx| {
                                    this.edit_ui.sub_tool = EditSubTool::Merge;
                                    cx.notify();
                                }),
                            ))
                            .child(seg_option(
                                "edit-subtool-rotate",
                                "Rotate / Flip",
                                sub_tool == EditSubTool::Rotate,
                                false,
                                cx.listener(|this, _, _, cx| {
                                    this.edit_ui.sub_tool = EditSubTool::Rotate;
                                    cx.notify();
                                }),
                            ))
                            .child(seg_option(
                                "edit-subtool-chapters",
                                "Chapters",
                                sub_tool == EditSubTool::Chapters,
                                false,
                                cx.listener(|this, _, _, cx| {
                                    this.edit_ui.sub_tool = EditSubTool::Chapters;
                                    if let Some(target) = this.effective_chapters_target() {
                                        let already_loaded = this
                                            .edit_ui
                                            .chapters_inspection
                                            .as_ref()
                                            .is_some_and(|i| i.path == target);
                                        if !already_loaded && !this.edit_ui.chapters_loading {
                                            this.inspect_edit_chapters(target, cx);
                                        }
                                    }
                                    cx.notify();
                                }),
                            ))
                            .child(seg_option(
                                "edit-subtool-hls",
                                "M3U8 Util",
                                sub_tool == EditSubTool::Hls,
                                false,
                                cx.listener(|this, _, _, cx| {
                                    this.edit_ui.sub_tool = EditSubTool::Hls;
                                    cx.notify();
                                }),
                            )),
                    ),
            );

        // Edit Tab Summary metrics card
        {
            let all_edit_paths = self.effective_edit_merge_paths();
            let inc_edit_paths = self.effective_included_merge_paths();
            let rows_opt = self.active_rows();
            let mut inc_dur = 0.0f64;
            let mut inc_bytes = 0u64;
            if let Some(rows) = rows_opt {
                for p in &inc_edit_paths {
                    if let Some(r) = rows.iter().find(|r| &r.source_path == p) {
                        inc_dur += r.duration_secs.unwrap_or(0.0).max(0.0);
                        inc_bytes = inc_bytes.saturating_add(r.effective_bytes());
                    }
                }
            }
            let compat_label = match &self.edit_ui.preflight {
                Some(pf) if !pf.blocking_errors.is_empty() => ("Blocked", Palette::danger()),
                Some(pf) if pf.all_compatible => ("Stream Copy Ready", Palette::ok()),
                Some(_) => ("Re-encode Needed", Palette::warn()),
                None if self.edit_ui.preflight_busy => ("Checking…", Palette::accent_text()),
                None => ("Not checked", Palette::muted()),
            };
            let tool_name = match sub_tool {
                EditSubTool::Merge => "Merge",
                EditSubTool::Rotate => "Rotate / Flip",
                EditSubTool::Chapters => "Chapters",
                EditSubTool::Hls => "M3U8 Util",
            };
            let steps_total = self.edit_ui.steps.len();
            let steps_running = self
                .edit_ui
                .steps
                .iter()
                .filter(|s| s.status == "running")
                .count();
            let steps_done = self
                .edit_ui
                .steps
                .iter()
                .filter(|s| s.status == "done")
                .count();
            let steps_failed = self
                .edit_ui
                .steps
                .iter()
                .filter(|s| matches!(s.status.as_str(), "failed" | "stopped"))
                .count();

            scroll_col = scroll_col.child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap(px(12.0))
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(10.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .text_xs()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .child(div().text_color(Palette::muted()).child("Clips:"))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(format!("{}", all_edit_paths.len())),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .child(div().text_color(Palette::muted()).child("Merge:"))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(if inc_dur > 0.0 || inc_bytes > 0 {
                                        format!(
                                            "{} clips · {} · {}",
                                            inc_edit_paths.len(),
                                            format_timestamp_hms(inc_dur),
                                            format_bytes_pub(inc_bytes)
                                        )
                                    } else {
                                        format!("{} clips", inc_edit_paths.len())
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .child(div().text_color(Palette::muted()).child("Compat:"))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(compat_label.1)
                                    .child(compat_label.0),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .child(div().text_color(Palette::muted()).child("Tool:"))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::accent_text())
                                    .child(tool_name),
                            ),
                    )
                    .when(steps_total > 0, |d| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .child(div().text_color(Palette::muted()).child("Queue:"))
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if steps_failed > 0 {
                                            Palette::danger()
                                        } else if steps_running > 0 {
                                            Palette::accent_text()
                                        } else {
                                            Palette::ok()
                                        })
                                        .child(format!(
                                            "{steps_done}/{steps_total} done{}",
                                            if steps_running > 0 {
                                                format!(" · {steps_running} running")
                                            } else if steps_failed > 0 {
                                                format!(" · {steps_failed} failed")
                                            } else {
                                                String::new()
                                            }
                                        )),
                                ),
                        )
                    }),
            );
        }

        let queue_id = self.active_queue_id();
        let queue_running = self
            .edit_ui
            .steps
            .iter()
            .any(|step| step.status == "running");
        let retryable = !queue_running
            && !self
                .edit_ui
                .steps
                .iter()
                .any(|step| step.status == "interrupted")
            && self
                .edit_ui
                .steps
                .iter()
                .any(|step| matches!(step.status.as_str(), "failed" | "stopped"));
        if sub_tool != EditSubTool::Hls {
            scroll_col = scroll_col.child(div().flex().items_center().gap(px(8.)).child(
                modal_btn(
                    "edit-add-clips",
                    "Add Clips…",
                    false,
                    cx.listener(|app, _, _, cx| app.pick_edit_clips(cx)),
                ),
            ));
            if !self.edit_ui.loaded {
                scroll_col = scroll_col.child("Loading Edit clips…");
            } else if all_paths.is_empty() {
                scroll_col = scroll_col
                    .child("Add clips here, or drag a video from Transcode onto an Edit tab.");
            }
            if let Some(path) = self.effective_rotate_target() {
                scroll_col = scroll_col.child(
                    div()
                        .id("edit-active-clip-drag")
                        .text_xs()
                        .child(short_name(&path))
                        .on_drag(
                            WorkspaceDrag::EditClip {
                                tab: queue_id.clone(),
                                path: path.clone(),
                            },
                            WorkspaceDrag::preview,
                        ),
                );
                let targets = self
                    .meta
                    .as_ref()
                    .map(|m| m.queues.as_slice())
                    .unwrap_or(&[]);
                scroll_col = scroll_col.child(
                    div().flex().flex_wrap().gap(px(4.)).children(
                        targets
                            .iter()
                            .filter(|q| q.tab_type == TabType::Edit && q.id != queue_id)
                            .map(|q| {
                                let (target, path) = (q.id.clone(), path.clone());
                                modal_btn(
                                    format!("edit-move-{}", q.id),
                                    format!("Move clip to {}", q.name),
                                    false,
                                    cx.listener(move |app, _, _, cx| {
                                        let (target, path) = (target.clone(), path.clone());
                                        app.edit_action(
                                            app.active_queue_id(),
                                            move |svc, src| {
                                                svc.edit_move_clip(&src, &target, &path)
                                            },
                                            cx,
                                        );
                                    }),
                                )
                            }),
                    ),
                );
            }
        }
        if !self.edit_ui.steps.is_empty() {
            scroll_col = scroll_col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .p(px(8.))
                    .child("Edit queue")
                    .child(
                        div()
                            .flex()
                            .gap(px(6.))
                            .when(queue_running, |row| {
                                row.child(modal_btn(
                                    "edit-stop",
                                    "Stop",
                                    false,
                                    cx.listener(|app, _, _, cx| {
                                        app.edit_action(
                                            app.active_queue_id(),
                                            |svc, tab| svc.edit_queue_stop(&tab),
                                            cx,
                                        );
                                    }),
                                ))
                            })
                            .when(retryable, |row| {
                                row.child(modal_btn(
                                    "edit-retry",
                                    "Retry",
                                    false,
                                    cx.listener(|app, _, _, cx| {
                                        app.edit_action(
                                            app.active_queue_id(),
                                            |svc, tab| svc.edit_queue_retry(&tab, Arc::new(|_| {})),
                                            cx,
                                        );
                                    }),
                                ))
                            })
                            .when(!queue_running, |row| {
                                row.child(modal_btn(
                                    "edit-clear",
                                    "Clear queue",
                                    false,
                                    cx.listener(|app, _, _, cx| {
                                        app.edit_action(
                                            app.active_queue_id(),
                                            |svc, tab| svc.edit_queue_clear(&tab),
                                            cx,
                                        );
                                    }),
                                ))
                            }),
                    )
                    .children(self.edit_ui.steps.iter().map(|step| {
                        let text = format!(
                            "{:?} · {} · {}",
                            step.request.transform,
                            short_name(&step.request.input_path),
                            step.status
                        );
                        div()
                            .flex()
                            .flex_col()
                            .text_xs()
                            .child(text)
                            .when_some(step.error.clone(), |el, error| {
                                el.child(div().text_color(Palette::danger()).child(error))
                            })
                            .when_some(
                                step.result.as_ref().map(|r| short_name(&r.output_path)),
                                |el, path| el.child(path),
                            )
                    })),
            );
        }

        // Live progress banner with working Cancel
        if let Some(ref prog) = self.edit_ui.op_progress {
            let pct = prog.percent.clamp(0.0, 100.0);
            scroll_col = scroll_col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .p(px(12.0))
                    .rounded(px(10.0))
                    .bg(Palette::accent_soft())
                    .border_1()
                    .border_color(Palette::accent_border())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::accent_text())
                                    .child(format!(
                                        "{} · {:.0}% · {} written",
                                        prog.stage,
                                        pct,
                                        format_bytes_pub(prog.bytes_written)
                                    )),
                            )
                            .child(modal_btn(
                                "edit-cancel-op",
                                "Cancel",
                                false,
                                cx.listener(|this, _, _, cx| {
                                    this.cancel_edit_op(cx);
                                }),
                            )),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(6.0))
                            .rounded_full()
                            .bg(Palette::canvas())
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .w(relative((pct as f32 / 100.0).clamp(0.02, 1.0)))
                                    .rounded_full()
                                    .bg(Palette::accent()),
                            ),
                    ),
            );
        }

        // Inline error notice
        if let Some(ref err) = self.edit_ui.op_error {
            scroll_col = scroll_col.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .p(px(10.0))
                    .rounded(px(10.0))
                    .bg(Palette::danger_soft())
                    .border_1()
                    .border_color(Palette::danger())
                    .text_xs()
                    .text_color(Palette::danger())
                    .child(div().flex_1().min_w_0().child(err.clone()))
                    .child(
                        div()
                            .id("edit-dismiss-err")
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.edit_ui.op_error = None;
                                cx.notify();
                            }))
                            .child(lucide_icon(IconName::X, 12.0, Palette::danger())),
                    ),
            );
        }

        // Completed result card with Reveal button
        if let Some(ref res) = self.edit_ui.op_result {
            let reveal_path = res.output_path.clone();
            scroll_col = scroll_col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .p(px(12.0))
                    .rounded(px(10.0))
                    .bg(Palette::ok_soft())
                    .border_1()
                    .border_color(Palette::ok())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::ok())
                                            .truncate()
                                            .child(format!(
                                                "Completed in {:.1}s · {}",
                                                res.elapsed_secs,
                                                short_name(&res.output_path)
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Palette::text())
                                            .truncate()
                                            .child(format!(
                                                "{} · {}",
                                                format_bytes_pub(res.output_bytes),
                                                res.output_path
                                            )),
                                    ),
                            )
                            .child(modal_btn(
                                "edit-reveal-output",
                                "Reveal in Folder",
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    if let Err(err) = this.backend.reveal_output(&reveal_path) {
                                        this.set_error(err);
                                        cx.notify();
                                    }
                                }),
                            )),
                    )
                    .children(res.warnings.iter().map(|w| {
                        div()
                            .text_xs()
                            .text_color(Palette::warn())
                            .child(format!("Note: {w}"))
                    })),
            );
        }

        match sub_tool {
            EditSubTool::Merge => {
                scroll_col =
                    scroll_col.child(self.render_edit_merge_panel(&all_paths, &included_paths, cx));
            }
            EditSubTool::Rotate => {
                scroll_col = scroll_col.child(self.render_edit_rotate_panel(&all_paths, cx));
            }
            EditSubTool::Chapters => {
                scroll_col = scroll_col.child(self.render_edit_chapters_panel(&all_paths, cx));
            }
            EditSubTool::Hls => {
                scroll_col = scroll_col.child(self.render_edit_hls_panel(cx));
            }
        }

        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .child(scroll_col.overflow_y_scrollbar())
    }

    fn render_edit_merge_panel(
        &self,
        all_paths: &[String],
        included_paths: &[String],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rows = self.active_rows();
        let suggested_out = default_merge_output_path(included_paths, self.edit_ui.merge_container);
        let can_run = included_paths.len() >= 2 && !self.edit_ui.op_busy;

        // Visual Merge Timeline Bar (when >= 1 clip included)
        let merge_timeline_card = if !included_paths.is_empty() {
            let mut segs: Vec<(String, f64, f64, String, String)> = Vec::with_capacity(included_paths.len());
            let mut cursor = 0.0f64;
            for p in included_paths {
                let row_match = rows.and_then(|rs| rs.iter().find(|r| &r.source_path == p));
                let dur = row_match
                    .and_then(|r| r.duration_secs)
                    .unwrap_or(0.0)
                    .max(0.0);
                let codec = row_match
                    .map(|r| r.video_codec.clone())
                    .unwrap_or_default();
                let res = String::new();
                let start = cursor;
                cursor += dur;
                segs.push((short_name(p), start, dur, codec, res));
            }
            let total_dur = cursor;
            let seg_colors = [
                Palette::accent(),
                Palette::ok(),
                Palette::compare_b(),
                Palette::warn(),
                Palette::compare_a(),
            ];
            let selected_idx = self
                .edit_ui
                .merge_selected_idx
                .filter(|&i| i < segs.len());
            let compat_badge = match &self.edit_ui.preflight {
                Some(pf) if !pf.blocking_errors.is_empty() => ("Incompatible", Palette::danger_soft(), Palette::danger()),
                Some(pf) if pf.all_compatible => ("Lossless Copy Ready", Palette::ok_soft(), Palette::ok()),
                Some(_) => ("Re-encode Recommended", Palette::warn_soft(), Palette::warn()),
                None => ("Run Preflight to verify", Palette::surface_elevated(), Palette::muted()),
            };

            Some(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .p(px(12.0))
                    .rounded(px(12.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .text_xs()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(format!(
                                        "Merge Timeline · {} clips{}",
                                        segs.len(),
                                        if total_dur > 0.0 {
                                            format!(" · {}", format_timestamp_hms(total_dur))
                                        } else {
                                            String::new()
                                        }
                                    )),
                            )
                            .child(
                                div()
                                    .px(px(6.0))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .bg(compat_badge.1)
                                    .text_color(compat_badge.2)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(compat_badge.0),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .w_full()
                            .h(px(18.0))
                            .rounded(px(5.0))
                            .overflow_hidden()
                            .bg(Palette::canvas())
                            .gap(if self.edit_ui.merge_add_chapters { px(2.0) } else { px(1.0) })
                            .children(segs.iter().enumerate().map(|(si, (name, _, dur, _, _))| {
                                let weight = if total_dur > 0.0 && *dur > 0.0 {
                                    (*dur / total_dur) as f32
                                } else {
                                    1.0 / (segs.len().max(1) as f32)
                                };
                                let is_sel = selected_idx == Some(si);
                                let col = seg_colors[si % seg_colors.len()];
                                div()
                                    .id(SharedString::from(format!("edit-merge-tl-seg-{si}")))
                                    .flex_grow(1.0)
                                    .flex_basis(relative(weight.max(0.03)))
                                    .h_full()
                                    .bg(col)
                                    .when(!is_sel && selected_idx.is_some(), |s| s.opacity(0.45))
                                    .when(is_sel, |s| s.border_1().border_color(Palette::text()))
                                    .px(px(4.0))
                                    .flex()
                                    .items_center()
                                    .overflow_hidden()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.edit_ui.merge_selected_idx =
                                            if this.edit_ui.merge_selected_idx == Some(si) {
                                                None
                                            } else {
                                                Some(si)
                                            };
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .text_size(px(10.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::accent_fg())
                                            .truncate()
                                            .child(format!("#{} {name}", si + 1)),
                                    )
                            })),
                    )
                    .when_some(selected_idx.and_then(|i| segs.get(i).map(|s| (i, s))), |d, (i, (name, start, dur, codec, res))| {
                        let mut parts = vec![format!("#{} · {name}", i + 1)];
                        if *dur > 0.0 {
                            parts.push(format!(
                                "{}–{} ({})",
                                format_timestamp_hms(*start),
                                format_timestamp_hms(*start + *dur),
                                format_timestamp_hms(*dur)
                            ));
                        }
                        if !codec.is_empty() {
                            parts.push(codec.clone());
                        }
                        if !res.is_empty() {
                            parts.push(res.clone());
                        }
                        d.child(
                            div()
                                .text_color(Palette::muted())
                                .child(parts.join(" · ")),
                        )
                    }),
            )
        } else {
            None
        };

        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .when_some(merge_timeline_card, |d, card| d.child(card))
            // 1. Ordered Clip Sequence Card
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .p(px(14.0))
                    .rounded(px(12.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(format!(
                                        "Clip Sequence ({} of {} included)",
                                        included_paths.len(),
                                        all_paths.len()
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(modal_btn(
                                        "edit-merge-select-all",
                                        "Select All",
                                        false,
                                        cx.listener(|this, _, _, cx| {
                                            this.ensure_edit_order_synced();
                                            this.edit_ui.merge_excluded.clear();
                                            this.edit_ui.preflight = None;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(modal_btn(
                                        "edit-merge-clear-all",
                                        "Clear",
                                        false,
                                        cx.listener(|this, _, _, cx| {
                                            this.ensure_edit_order_synced();
                                            for p in &this.edit_ui.merge_order {
                                                this.edit_ui.merge_excluded.insert(p.clone());
                                            }
                                            this.edit_ui.preflight = None;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(modal_btn(
                                        "edit-merge-natural-sort",
                                        "Natural Sort (00001→00002)",
                                        false,
                                        cx.listener(|this, _, _, cx| {
                                            this.ensure_edit_order_synced();
                                            this.edit_ui.merge_order =
                                                sort_paths_naturally(&this.edit_ui.merge_order);
                                            this.edit_ui.preflight = None;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(modal_btn(
                                        "edit-merge-check-compat",
                                        if self.edit_ui.preflight_busy {
                                            "Checking…"
                                        } else {
                                            "Check Compatibility"
                                        },
                                        false,
                                        cx.listener(|this, _, _, cx| {
                                            this.run_edit_merge_preflight(cx);
                                        }),
                                    )),
                            ),
                    )
                    .children(all_paths.iter().enumerate().map(|(idx, path)| {
                        let included = !self.edit_ui.merge_excluded.contains(path)
                            || self.edit_ui.synced_queue_id != self.active_queue_id();
                        let row_meta = rows.and_then(|r| r.iter().find(|j| j.source_path == *path));
                        let codec_str = row_meta
                            .map(|r| {
                                if r.video_codec.is_empty() {
                                    "—".to_string()
                                } else {
                                    r.video_codec.clone()
                                }
                            })
                            .unwrap_or_else(|| "—".to_string());
                        let res_str = row_meta
                            .map(|r| r.resolution_label())
                            .unwrap_or_else(|| "—".to_string());
                        let dur_str = row_meta
                            .map(|r| format_duration_pub(r.duration_secs))
                            .unwrap_or_else(|| "—".to_string());
                        let size_str = row_meta
                            .map(|r| format_bytes_pub(r.effective_bytes()))
                            .unwrap_or_else(|| "—".to_string());
                        let is_ts = is_mpeg_ts_path(Path::new(path));
                        let p_toggle = path.clone();
                        let p_up = path.clone();
                        let p_down = path.clone();
                        let can_up = idx > 0;
                        let can_down = idx + 1 < all_paths.len();

                        div()
                            .id(SharedString::from(format!("edit-clip-row-{idx}")))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(8.0))
                            .bg(if included {
                                Palette::canvas()
                            } else {
                                Palette::surface_elevated()
                            })
                            .border_1()
                            .border_color(Palette::border())
                            .when(!included, |d| d.opacity(0.6))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .flex_1()
                                    .min_w_0()
                                    .child(checkbox(
                                        SharedString::from(format!("edit-clip-chk-{idx}")),
                                        included,
                                        cx.listener(move |this, _, _, cx| {
                                            this.ensure_edit_order_synced();
                                            if this.edit_ui.merge_excluded.contains(&p_toggle) {
                                                this.edit_ui.merge_excluded.remove(&p_toggle);
                                            } else {
                                                this.edit_ui
                                                    .merge_excluded
                                                    .insert(p_toggle.clone());
                                            }
                                            this.edit_ui.preflight = None;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(
                                        div()
                                            .w(px(22.0))
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(Palette::muted())
                                            .child(format!("#{}", idx + 1)),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .flex_1()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(6.0))
                                                    .min_w_0()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(Palette::text())
                                                            .truncate()
                                                            .child(short_name(path)),
                                                    )
                                                    .when(is_ts, |d| {
                                                        d.child(
                                                            div()
                                                                .px(px(5.0))
                                                                .py(px(1.0))
                                                                .rounded_full()
                                                                .bg(Palette::accent_soft())
                                                                .text_size(px(10.0))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(Palette::accent_text())
                                                                .child("TS/M2TS"),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Palette::muted())
                                                    .truncate()
                                                    .child(format!(
                                                        "{codec_str} · {res_str} · {dur_str} · {size_str}"
                                                    )),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .flex_shrink_0()
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("edit-up-{idx}")))
                                            .w(px(24.0))
                                            .h(px(24.0))
                                            .rounded(px(5.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .bg(Palette::surface())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .when(can_up, |d| {
                                                d.cursor_pointer()
                                                    .hover(|s| s.bg(Palette::hover_bg()))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.ensure_edit_order_synced();
                                                        if let Some(pos) = this
                                                            .edit_ui
                                                            .merge_order
                                                            .iter()
                                                            .position(|x| x == &p_up)
                                                        {
                                                            if pos > 0 {
                                                                this.edit_ui
                                                                    .merge_order
                                                                    .swap(pos, pos - 1);
                                                                this.edit_ui.preflight = None;
                                                                cx.notify();
                                                            }
                                                        }
                                                    }))
                                            })
                                            .when(!can_up, |d| d.opacity(0.35))
                                            .child(lucide_icon(
                                                IconName::ChevronUp,
                                                12.0,
                                                Palette::text(),
                                            )),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("edit-down-{idx}")))
                                            .w(px(24.0))
                                            .h(px(24.0))
                                            .rounded(px(5.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .bg(Palette::surface())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .when(can_down, |d| {
                                                d.cursor_pointer()
                                                    .hover(|s| s.bg(Palette::hover_bg()))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.ensure_edit_order_synced();
                                                        if let Some(pos) = this
                                                            .edit_ui
                                                            .merge_order
                                                            .iter()
                                                            .position(|x| x == &p_down)
                                                        {
                                                            if pos + 1
                                                                < this.edit_ui.merge_order.len()
                                                            {
                                                                this.edit_ui
                                                                    .merge_order
                                                                    .swap(pos, pos + 1);
                                                                this.edit_ui.preflight = None;
                                                                cx.notify();
                                                            }
                                                        }
                                                    }))
                                            })
                                            .when(!can_down, |d| d.opacity(0.35))
                                            .child(lucide_icon(
                                                IconName::ChevronDown,
                                                12.0,
                                                Palette::text(),
                                            )),
                                    ),
                            )
                    })),
            )
            // 2. Preflight Compatibility Card (if run)
            .when_some(self.edit_ui.preflight.as_ref(), |el, report| {
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .p(px(12.0))
                        .rounded(px(10.0))
                        .bg(if report.all_compatible {
                            Palette::ok_soft()
                        } else {
                            Palette::warn_soft()
                        })
                        .border_1()
                        .border_color(if report.all_compatible {
                            Palette::ok()
                        } else {
                            Palette::warn()
                        })
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if report.all_compatible {
                                    Palette::ok()
                                } else {
                                    Palette::warn()
                                })
                                .child(if report.all_compatible {
                                    format!(
                                        "All {} clips compatible for lossless merge · {} · {}",
                                        report.clips.len(),
                                        format_duration_pub(Some(report.total_duration_secs)),
                                        format_bytes_pub(report.total_bytes)
                                    )
                                } else {
                                    "Stream mismatch detected — review warnings before lossless merge"
                                        .to_string()
                                }),
                        )
                        .children(report.warnings.iter().map(|w| {
                            div()
                                .text_xs()
                                .text_color(Palette::text())
                                .child(format!("• {w}"))
                        }))
                        .children(report.blocking_errors.iter().map(|e| {
                            div()
                                .text_xs()
                                .text_color(Palette::danger())
                                .child(format!("✕ {e}"))
                        })),
                )
            })
            // 3. Merge Settings & Single Primary CTA Card
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .p(px(14.0))
                    .rounded(px(12.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(16.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::muted())
                                            .child("Merge Strategy"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(4.0))
                                            .child(choice_pill(
                                                "edit-mm-auto",
                                                "Auto",
                                                self.edit_ui.merge_mode == MergeMode::Auto,
                                                cx.listener(|this, _, _, cx| {
                                                    this.edit_ui.merge_mode = MergeMode::Auto;
                                                    cx.notify();
                                                }),
                                            ))
                                            .child(choice_pill(
                                                "edit-mm-ts",
                                                "Seamless TS/M2TS",
                                                self.edit_ui.merge_mode == MergeMode::SeamlessTs,
                                                cx.listener(|this, _, _, cx| {
                                                    this.edit_ui.merge_mode =
                                                        MergeMode::SeamlessTs;
                                                    cx.notify();
                                                }),
                                            ))
                                            .child(choice_pill(
                                                "edit-mm-std",
                                                "Standard Concat",
                                                self.edit_ui.merge_mode
                                                    == MergeMode::StandardConcat,
                                                cx.listener(|this, _, _, cx| {
                                                    this.edit_ui.merge_mode =
                                                        MergeMode::StandardConcat;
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
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::muted())
                                            .child("Output Container"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(4.0))
                                            .child(choice_pill(
                                                "edit-mc-mkv",
                                                "MKV (Recommended)",
                                                self.edit_ui.merge_container
                                                    == ContainerFormat::Mkv,
                                                cx.listener(|this, _, _, cx| {
                                                    this.edit_ui.merge_container =
                                                        ContainerFormat::Mkv;
                                                    cx.notify();
                                                }),
                                            ))
                                            .child(choice_pill(
                                                "edit-mc-mp4",
                                                "MP4",
                                                self.edit_ui.merge_container
                                                    == ContainerFormat::Mp4,
                                                cx.listener(|this, _, _, cx| {
                                                    this.edit_ui.merge_container =
                                                        ContainerFormat::Mp4;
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
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::muted())
                                            .child("Chapters"),
                                    )
                                    .child(toggle_chip(
                                        "edit-merge-chapters",
                                        if self.edit_ui.merge_add_chapters {
                                            "✓ Add chapter markers per clip"
                                        } else {
                                            "Add chapter markers per clip"
                                        },
                                        self.edit_ui.merge_add_chapters,
                                        cx.listener(|this, _, _, cx| {
                                            this.edit_ui.merge_add_chapters =
                                                !this.edit_ui.merge_add_chapters;
                                            cx.notify();
                                        }),
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .pt(px(4.0))
                            .border_t_1()
                            .border_color(Palette::border())
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .truncate()
                                    .child(format!("Output: {suggested_out}")),
                            )
                            .child(
                                div()
                                    .when(!can_run, |d| d.opacity(0.5))
                                    .child(modal_btn(
                                        "edit-run-merge-btn",
                                        if self.edit_ui.op_busy {
                                            "Merging…".to_string()
                                        } else {
                                            format!("Merge {} Clips", included_paths.len())
                                        },
                                        true,
                                        cx.listener(move |this, _, _, cx| {
                                            if can_run {
                                                this.run_edit_merge(cx);
                                            }
                                        }),
                                    )),
                            ),
                    ),
            )
    }

    fn render_edit_rotate_panel(
        &self,
        all_paths: &[String],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let target = self.effective_rotate_target();
        let target_is_ts = target
            .as_deref()
            .is_some_and(|p| is_mpeg_ts_path(Path::new(p)));
        let suggested_out = target
            .as_deref()
            .map(|p| {
                default_rotate_output_path(
                    p,
                    self.edit_ui.rotate_transform,
                    self.edit_ui.rotate_container,
                )
            })
            .unwrap_or_else(|| "—".to_string());
        let can_run =
            target.is_some() && self.edit_ui.rotate_transform.is_active() && !self.edit_ui.op_busy;

        let transforms = [
            (VideoTransform::Rotate90Cw, "90° CW"),
            (VideoTransform::Rotate180, "180°"),
            (VideoTransform::Rotate90Ccw, "90° CCW"),
            (VideoTransform::FlipHorizontal, "Flip H"),
            (VideoTransform::FlipVertical, "Flip V"),
        ];

        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            // 1. Target Clip Picker
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .p(px(14.0))
                    .rounded(px(12.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Palette::text())
                            .child("Target Clip"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(6.0))
                            .children(all_paths.iter().enumerate().map(|(i, p)| {
                                let is_sel = target.as_deref() == Some(p.as_str());
                                let p_pick = p.clone();
                                choice_pill(
                                    SharedString::from(format!("edit-rot-clip-{i}")),
                                    short_name(p),
                                    is_sel,
                                    cx.listener(move |this, _, _, cx| {
                                        this.edit_ui.rotate_path = Some(p_pick.clone());
                                        cx.notify();
                                    }),
                                )
                            })),
                    ),
            )
            // 2. Transform Options & Single Primary CTA
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .p(px(14.0))
                    .rounded(px(12.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::muted())
                                    .child("Orientation / Flip"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .children(transforms.into_iter().enumerate().map(
                                        |(i, (tr, lbl))| {
                                            choice_pill(
                                                SharedString::from(format!("edit-rot-tr-{i}")),
                                                lbl,
                                                self.edit_ui.rotate_transform == tr,
                                                cx.listener(move |this, _, _, cx| {
                                                    this.edit_ui.rotate_transform = tr;
                                                    cx.notify();
                                                }),
                                            )
                                        },
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(16.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::muted())
                                            .child("Rotation Method"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(4.0))
                                            .child(choice_pill(
                                                "edit-rm-meta",
                                                "Lossless Metadata (Instant)",
                                                self.edit_ui.rotate_mode
                                                    == RotateMode::LosslessMetadata,
                                                cx.listener(|this, _, _, cx| {
                                                    this.edit_ui.rotate_mode =
                                                        RotateMode::LosslessMetadata;
                                                    cx.notify();
                                                }),
                                            ))
                                            .child(choice_pill(
                                                "edit-rm-bake",
                                                "Bake Pixels (Re-encode HEVC)",
                                                self.edit_ui.rotate_mode == RotateMode::BakePixels,
                                                cx.listener(|this, _, _, cx| {
                                                    this.edit_ui.rotate_mode =
                                                        RotateMode::BakePixels;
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
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::muted())
                                            .child("Output Container"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(4.0))
                                            .child(choice_pill(
                                                "edit-rc-mkv",
                                                "MKV",
                                                self.edit_ui.rotate_container
                                                    == ContainerFormat::Mkv,
                                                cx.listener(|this, _, _, cx| {
                                                    this.edit_ui.rotate_container =
                                                        ContainerFormat::Mkv;
                                                    cx.notify();
                                                }),
                                            ))
                                            .child(choice_pill(
                                                "edit-rc-mp4",
                                                "MP4",
                                                self.edit_ui.rotate_container
                                                    == ContainerFormat::Mp4,
                                                cx.listener(|this, _, _, cx| {
                                                    this.edit_ui.rotate_container =
                                                        ContainerFormat::Mp4;
                                                    cx.notify();
                                                }),
                                            )),
                                    ),
                            ),
                    )
                    .when(
                        target_is_ts && self.edit_ui.rotate_mode == RotateMode::LosslessMetadata,
                        |el| {
                            el.child(
                                div()
                                    .p(px(8.0))
                                    .rounded(px(7.0))
                                    .bg(Palette::warn_soft())
                                    .border_1()
                                    .border_color(Palette::warn())
                                    .text_xs()
                                    .text_color(Palette::warn())
                                    .child(format!(
                                        "MPEG-TS / M2TS containers do not support rotation metadata; this clip will be losslessly remuxed to .{}.",
                                        self.edit_ui.rotate_container.ext()
                                    )),
                            )
                        },
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .pt(px(4.0))
                            .border_t_1()
                            .border_color(Palette::border())
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .truncate()
                                    .child(format!("Output: {suggested_out}")),
                            )
                            .child(
                                div()
                                    .when(!can_run, |d| d.opacity(0.5))
                                    .child(modal_btn(
                                        "edit-run-rotate-btn",
                                        if self.edit_ui.op_busy {
                                            "Adding…".to_string()
                                        } else {
                                            "Add to Edit Queue".to_string()
                                        },
                                        true,
                                        cx.listener(move |this, _, _, cx| {
                                            if can_run {
                                                this.run_edit_rotate(cx);
                                            }
                                        }),
                                    )),
                            ),
                    ),
            )
    }

    fn render_edit_chapters_panel(
        &self,
        all_paths: &[String],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let target = self.effective_chapters_target();
        let target_is_ts = target
            .as_deref()
            .is_some_and(|p| is_mpeg_ts_path(Path::new(p)));
        let suggested_out = target
            .as_deref()
            .map(|p| default_chapters_output_path(p, self.edit_ui.chapters_container))
            .unwrap_or_else(|| "—".to_string());
        let can_run = target.is_some() && !self.edit_ui.op_busy && !self.edit_ui.chapters_loading;
        let existing_count = self
            .edit_ui
            .chapters_inspection
            .as_ref()
            .map(|i| i.chapters.len())
            .unwrap_or(0);
        let reload_target = target.clone();
        let has_preview_time = self.preview.preview_job_id.is_some()
            && self.preview.preview_time_secs.is_finite()
            && self.preview.preview_time_secs >= 0.0;

        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            // 1. Target Video Picker
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .p(px(14.0))
                    .rounded(px(12.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(if self.edit_ui.chapters_loading {
                                        "Target Video · Reading chapters…".to_string()
                                    } else if let Some(ref insp) = self.edit_ui.chapters_inspection
                                    {
                                        format!(
                                            "Target Video · {} embedded chapter(s)",
                                            insp.chapters.len()
                                        )
                                    } else {
                                        "Target Video".to_string()
                                    }),
                            )
                            .when_some(reload_target, |el, p_reload| {
                                el.child(modal_btn(
                                    "edit-chap-reload",
                                    if self.edit_ui.chapters_loading {
                                        "Reading…"
                                    } else {
                                        "Reload Chapters"
                                    },
                                    false,
                                    cx.listener(move |this, _, _, cx| {
                                        this.inspect_edit_chapters(p_reload.clone(), cx);
                                    }),
                                ))
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(6.0))
                            .children(all_paths.iter().enumerate().map(|(i, p)| {
                                let is_sel = target.as_deref() == Some(p.as_str());
                                let p_pick = p.clone();
                                choice_pill(
                                    SharedString::from(format!("edit-chap-clip-{i}")),
                                    short_name(p),
                                    is_sel,
                                    cx.listener(move |this, _, _, cx| {
                                        this.inspect_edit_chapters(p_pick.clone(), cx);
                                    }),
                                )
                            })),
                    ),
            )
            // 2. Chapter Markers Editor Card
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .p(px(14.0))
                    .rounded(px(12.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child(format!(
                                        "Chapter Markers ({})",
                                        self.edit_ui.chapters_draft.len()
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(modal_btn(
                                        "edit-chap-toggle-import",
                                        if self.edit_ui.chapters_import_open {
                                            "Hide Text Import"
                                        } else {
                                            "Import / Export Text"
                                        },
                                        false,
                                        cx.listener(|this, _, window, cx| {
                                            this.edit_ui.chapters_import_open =
                                                !this.edit_ui.chapters_import_open;
                                            if this.edit_ui.chapters_import_open
                                                && !this.edit_ui.chapters_draft.is_empty()
                                            {
                                                let line = format_chapter_list_text(
                                                    &this.edit_ui.chapters_draft,
                                                )
                                                .replace('\n', " | ");
                                                this.edit_ui.chapter_import_input.update(
                                                    cx,
                                                    |s, cx| s.set_value(line, window, cx),
                                                );
                                            }
                                            cx.notify();
                                        }),
                                    ))
                                    .when(self.edit_ui.chapters_undo.is_some(), |el| {
                                        el.child(modal_btn(
                                            "edit-chap-undo",
                                            "Undo",
                                            false,
                                            cx.listener(|this, _, _, cx| {
                                                if let Some(prev) = this.edit_ui.chapters_undo.take()
                                                {
                                                    this.edit_ui.chapters_draft = prev;
                                                    this.edit_ui.chapter_selected_idx = None;
                                                    cx.notify();
                                                }
                                            }),
                                        ))
                                    })
                                    .when(!self.edit_ui.chapters_draft.is_empty(), |el| {
                                        el.child(modal_btn(
                                            "edit-chap-clear-all",
                                            "Clear All",
                                            false,
                                            cx.listener(|this, _, _, cx| {
                                                this.edit_ui.chapters_undo =
                                                    Some(this.edit_ui.chapters_draft.clone());
                                                this.edit_ui.chapters_draft.clear();
                                                this.edit_ui.chapter_selected_idx = None;
                                                cx.notify();
                                            }),
                                        ))
                                    }),
                            ),
                    )
                    // Auto-Split, Chapter Timeline Bar & Live Validation Banner
                    .child({
                        let insp_dur = self
                            .edit_ui
                            .chapters_inspection
                            .as_ref()
                            .and_then(|i| i.duration_secs)
                            .unwrap_or(0.0);
                        let auto_n = self.edit_ui.chapters_auto_count.clamp(2, 20);
                        let has_merge_clips = !self.effective_included_merge_paths().is_empty();
                        let chaps = &self.edit_ui.chapters_draft;
                        let max_chap_t = chaps
                            .iter()
                            .map(|c| c.start_secs)
                            .fold(0.0f64, f64::max);
                        let total_dur = if insp_dur > 0.0 {
                            insp_dur
                        } else if max_chap_t > 0.0 {
                            max_chap_t * 1.15
                        } else {
                            0.0
                        };

                        // Validation checks
                        let mut out_of_order = false;
                        let mut dup_overlap = 0usize;
                        let mut past_end = 0usize;
                        for i in 0..chaps.len() {
                            if insp_dur > 0.0 && chaps[i].start_secs > insp_dur + 0.05 {
                                past_end += 1;
                            }
                            if i > 0 {
                                if chaps[i].start_secs < chaps[i - 1].start_secs - 0.01 {
                                    out_of_order = true;
                                } else if (chaps[i].start_secs - chaps[i - 1].start_secs).abs()
                                    < 0.05
                                {
                                    dup_overlap += 1;
                                }
                            }
                        }
                        let leading_gap = chaps
                            .first()
                            .map(|c| c.start_secs > 0.5)
                            .unwrap_or(false);
                        let has_issues = out_of_order || dup_overlap > 0 || past_end > 0 || leading_gap;

                        let seg_colors = [
                            Palette::accent(),
                            Palette::ok(),
                            Palette::compare_b(),
                            Palette::warn(),
                            Palette::compare_a(),
                        ];
                        let sel_chap = self
                            .edit_ui
                            .chapter_selected_idx
                            .filter(|&i| i < chaps.len());

                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            // Auto-Split row
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .text_xs()
                                    .child(div().text_color(Palette::muted()).child("Auto-Split:"))
                                    .child(modal_btn(
                                        "edit-chap-auto-dec",
                                        "−",
                                        false,
                                        cx.listener(|this, _, _, cx| {
                                            this.edit_ui.chapters_auto_count =
                                                this.edit_ui.chapters_auto_count.saturating_sub(1).max(2);
                                            cx.notify();
                                        }),
                                    ))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::text())
                                            .child(format!("{auto_n}")),
                                    )
                                    .child(modal_btn(
                                        "edit-chap-auto-inc",
                                        "+",
                                        false,
                                        cx.listener(|this, _, _, cx| {
                                            this.edit_ui.chapters_auto_count =
                                                (this.edit_ui.chapters_auto_count + 1).min(20);
                                            cx.notify();
                                        }),
                                    ))
                                    .when(insp_dur > 0.0, |d| {
                                        d.child(modal_btn(
                                            "edit-chap-auto-even",
                                            "Split Evenly",
                                            false,
                                            cx.listener(move |this, _, _, cx| {
                                                let n = this.edit_ui.chapters_auto_count.clamp(2, 20);
                                                let step = insp_dur / (n as f64);
                                                this.edit_ui.chapters_undo =
                                                    Some(this.edit_ui.chapters_draft.clone());
                                                this.edit_ui.chapters_draft = (0..n)
                                                    .map(|i| ChapterMarker {
                                                        start_secs: (i as f64) * step,
                                                        end_secs: None,
                                                        title: format!("Chapter {}", i + 1),
                                                    })
                                                    .collect();
                                                this.edit_ui.chapter_selected_idx = None;
                                                cx.notify();
                                            }),
                                        ))
                                    })
                                    .when(has_merge_clips, |d| {
                                        d.child(modal_btn(
                                            "edit-chap-from-merge",
                                            "From Merge Clips",
                                            false,
                                            cx.listener(|this, _, _, cx| {
                                                let paths = this.effective_included_merge_paths();
                                                let rows = this.active_rows();
                                                let mut cursor = 0.0f64;
                                                let mut next = Vec::with_capacity(paths.len());
                                                for (i, p) in paths.iter().enumerate() {
                                                    let title = Path::new(p)
                                                        .file_stem()
                                                        .map(|s| s.to_string_lossy().to_string())
                                                        .unwrap_or_else(|| format!("Clip {}", i + 1));
                                                    next.push(ChapterMarker {
                                                        start_secs: cursor,
                                                        end_secs: None,
                                                        title,
                                                    });
                                                    let dur = rows
                                                        .and_then(|rs| {
                                                            rs.iter().find(|r| &r.source_path == p)
                                                        })
                                                        .and_then(|r| r.duration_secs)
                                                        .unwrap_or(0.0)
                                                        .max(0.0);
                                                    cursor += dur;
                                                }
                                                if !next.is_empty() {
                                                    this.edit_ui.chapters_undo =
                                                        Some(this.edit_ui.chapters_draft.clone());
                                                    this.edit_ui.chapters_draft = next;
                                                    this.edit_ui.chapter_selected_idx = None;
                                                    cx.notify();
                                                }
                                            }),
                                        ))
                                    }),
                            )
                            // Chapter Timeline Bar
                            .when(!chaps.is_empty() && total_dur > 0.0, |d| {
                                let mut spans: Vec<(Option<usize>, String, f64, f64)> = Vec::new();
                                if let Some(first) = chaps.first() {
                                    if first.start_secs > 0.5 {
                                        spans.push((
                                            None,
                                            "Leading gap".to_string(),
                                            0.0,
                                            first.start_secs.min(total_dur),
                                        ));
                                    }
                                }
                                for i in 0..chaps.len() {
                                    let s = chaps[i].start_secs.clamp(0.0, total_dur);
                                    let e = chaps
                                        .get(i + 1)
                                        .map(|n| n.start_secs.clamp(s, total_dur))
                                        .unwrap_or(total_dur);
                                    spans.push((Some(i), chaps[i].title.clone(), s, e));
                                }
                                d.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.0))
                                        .child(
                                            div()
                                                .flex()
                                                .w_full()
                                                .h(px(16.0))
                                                .rounded(px(4.0))
                                                .overflow_hidden()
                                                .bg(Palette::canvas())
                                                .gap(px(1.0))
                                                .children(spans.iter().enumerate().map(
                                                    |(si, (ci, title, s, e))| {
                                                        let w = (((*e - *s) / total_dur) as f32)
                                                            .max(0.02);
                                                        let is_sel =
                                                            ci.is_some() && sel_chap == *ci;
                                                        let bg = match ci {
                                                            Some(idx) => {
                                                                seg_colors[idx % seg_colors.len()]
                                                            }
                                                            None => Palette::surface_elevated(),
                                                        };
                                                        let ci_copy = *ci;
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "edit-chap-tl-{si}"
                                                            )))
                                                            .flex_grow(1.0)
                                                            .flex_basis(relative(w))
                                                            .h_full()
                                                            .bg(bg)
                                                            .when(
                                                                sel_chap.is_some() && !is_sel,
                                                                |el| el.opacity(0.45),
                                                            )
                                                            .when(is_sel, |el| {
                                                                el.border_1()
                                                                    .border_color(Palette::text())
                                                            })
                                                            .px(px(4.0))
                                                            .flex()
                                                            .items_center()
                                                            .overflow_hidden()
                                                            .when(ci_copy.is_some(), |el| {
                                                                el.cursor_pointer().on_click(
                                                                    cx.listener(
                                                                        move |this, _, _, cx| {
                                                                            this.edit_ui
                                                                                .chapter_selected_idx =
                                                                                if this.edit_ui.chapter_selected_idx
                                                                                    == ci_copy
                                                                                {
                                                                                    None
                                                                                } else {
                                                                                    ci_copy
                                                                                };
                                                                            cx.notify();
                                                                        },
                                                                    ),
                                                                )
                                                            })
                                                            .child(
                                                                div()
                                                                    .text_size(px(9.5))
                                                                    .text_color(if ci.is_some() {
                                                                        Palette::accent_fg()
                                                                    } else {
                                                                        Palette::muted()
                                                                    })
                                                                    .truncate()
                                                                    .child(title.clone()),
                                                            )
                                                    },
                                                )),
                                        )
                                        .when_some(
                                            sel_chap.and_then(|idx| {
                                                let s = chaps[idx].start_secs;
                                                let e = chaps
                                                    .get(idx + 1)
                                                    .map(|n| n.start_secs)
                                                    .unwrap_or(total_dur);
                                                Some((idx, chaps[idx].title.clone(), s, e))
                                            }),
                                            |el, (idx, title, s, e)| {
                                                el.child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(Palette::muted())
                                                        .child(format!(
                                                            "Chapter {} · {title} · {}–{} ({})",
                                                            idx + 1,
                                                            format_timestamp_hms(s),
                                                            format_timestamp_hms(e),
                                                            format_timestamp_hms((e - s).max(0.0))
                                                        )),
                                                )
                                            },
                                        ),
                                )
                            })
                            // Live Validation Banner
                            .when(has_issues, |d| {
                                let mut notes = Vec::new();
                                if out_of_order {
                                    notes.push("Chapters are out of order".to_string());
                                }
                                if dup_overlap > 0 {
                                    notes.push(format!("{dup_overlap} duplicate/overlapping timestamp(s)"));
                                }
                                if past_end > 0 {
                                    notes.push(format!("{past_end} chapter(s) start past video end"));
                                }
                                if leading_gap {
                                    notes.push("First chapter starts after 00:00".to_string());
                                }
                                d.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .px(px(8.0))
                                        .py(px(6.0))
                                        .rounded(px(6.0))
                                        .bg(Palette::warn_soft())
                                        .border_1()
                                        .border_color(Palette::warn())
                                        .text_xs()
                                        .child(
                                            div()
                                                .text_color(Palette::warn())
                                                .child(notes.join(" · ")),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(4.0))
                                                .when(out_of_order, |b| {
                                                    b.child(modal_btn(
                                                        "edit-chap-fix-sort",
                                                        "Sort",
                                                        false,
                                                        cx.listener(|this, _, _, cx| {
                                                            this.edit_ui.chapters_undo = Some(
                                                                this.edit_ui.chapters_draft.clone(),
                                                            );
                                                            this.edit_ui.chapters_draft.sort_by(
                                                                |a, b| {
                                                                    a.start_secs
                                                                        .total_cmp(&b.start_secs)
                                                                },
                                                            );
                                                            cx.notify();
                                                        }),
                                                    ))
                                                })
                                                .when(past_end > 0, |b| {
                                                    b.child(modal_btn(
                                                        "edit-chap-fix-past",
                                                        "Remove past end",
                                                        false,
                                                        cx.listener(move |this, _, _, cx| {
                                                            this.edit_ui.chapters_undo = Some(
                                                                this.edit_ui.chapters_draft.clone(),
                                                            );
                                                            this.edit_ui.chapters_draft.retain(
                                                                |c| c.start_secs <= insp_dur + 0.05,
                                                            );
                                                            this.edit_ui.chapter_selected_idx =
                                                                None;
                                                            cx.notify();
                                                        }),
                                                    ))
                                                })
                                                .when(leading_gap, |b| {
                                                    b.child(modal_btn(
                                                        "edit-chap-fix-zero",
                                                        "+ 00:00",
                                                        false,
                                                        cx.listener(|this, _, _, cx| {
                                                            this.edit_ui.chapters_undo = Some(
                                                                this.edit_ui.chapters_draft.clone(),
                                                            );
                                                            this.edit_ui.chapters_draft.insert(
                                                                0,
                                                                ChapterMarker {
                                                                    start_secs: 0.0,
                                                                    end_secs: None,
                                                                    title: "Intro".to_string(),
                                                                },
                                                            );
                                                            cx.notify();
                                                        }),
                                                    ))
                                                }),
                                        ),
                                )
                            })
                    })
                    // Add chapter input row
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .w(px(96.0))
                                    .flex_shrink_0()
                                    .child(
                                        Input::new(&self.edit_ui.chapter_time_input)
                                            .with_size(ComponentSize::XSmall),
                                    ),
                            )
                            .child(
                                div().flex_1().min_w_0().child(
                                    Input::new(&self.edit_ui.chapter_title_input)
                                        .with_size(ComponentSize::XSmall),
                                ),
                            )
                            .when(has_preview_time, |el| {
                                el.child(modal_btn(
                                    "edit-chap-use-preview-time",
                                    "Use Preview Time",
                                    false,
                                    cx.listener(|this, _, window, cx| {
                                        let ts = format_timestamp_hms(
                                            this.preview.preview_time_secs,
                                        );
                                        this.edit_ui.chapter_time_input.update(cx, |s, cx| {
                                            s.set_value(ts, window, cx);
                                        });
                                        cx.notify();
                                    }),
                                ))
                            })
                            .child(modal_btn(
                                "edit-chap-add-btn",
                                "+ Add",
                                false,
                                cx.listener(|this, _, window, cx| {
                                    this.add_edit_chapter(window, cx);
                                }),
                            )),
                    )
                    // Collapsible YouTube-style bulk text import row
                    .when(self.edit_ui.chapters_import_open, |el| {
                        el.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .p(px(8.0))
                                .rounded(px(8.0))
                                .bg(Palette::canvas())
                                .border_1()
                                .border_color(Palette::border())
                                .child(
                                    div().flex_1().min_w_0().child(
                                        Input::new(&self.edit_ui.chapter_import_input)
                                            .with_size(ComponentSize::XSmall),
                                    ),
                                )
                                .child(modal_btn(
                                    "edit-chap-apply-import",
                                    "Apply Text",
                                    false,
                                    cx.listener(|this, _, window, cx| {
                                        this.import_edit_chapters_text(window, cx);
                                    }),
                                )),
                        )
                    })
                    // Chapter list or clean empty state
                    .when(self.edit_ui.chapters_draft.is_empty(), |el| {
                        el.child(
                            div()
                                .p(px(10.0))
                                .rounded(px(8.0))
                                .bg(Palette::canvas())
                                .border_1()
                                .border_color(Palette::border())
                                .text_xs()
                                .text_color(Palette::muted())
                                .child(if existing_count > 0 {
                                    "All chapters removed from draft. Save to write a clean copy with chapters cleared, or add new markers above."
                                } else {
                                    "No chapter markers yet. Enter a timestamp (MM:SS or HH:MM:SS) and title above, or use Import / Export Text."
                                }),
                        )
                    })
                    .children(self.edit_ui.chapters_draft.iter().enumerate().map(
                        |(idx, ch)| {
                            div()
                                .id(SharedString::from(format!("edit-chap-row-{idx}")))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(8.0))
                                .bg(Palette::canvas())
                                .border_1()
                                .border_color(Palette::border())
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .flex_1()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .w(px(22.0))
                                                .text_xs()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(Palette::muted())
                                                .child(format!("#{}", idx + 1)),
                                        )
                                        .child(
                                            div()
                                                .px(px(6.0))
                                                .py(px(2.0))
                                                .rounded(px(5.0))
                                                .bg(Palette::accent_soft())
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::accent_text())
                                                .child(format_timestamp_hms(ch.start_secs)),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_xs()
                                                .text_color(Palette::text())
                                                .truncate()
                                                .child(ch.title.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("edit-chap-del-{idx}")))
                                        .w(px(22.0))
                                        .h(px(22.0))
                                        .rounded(px(5.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(Palette::hover_bg()))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if idx < this.edit_ui.chapters_draft.len() {
                                                this.edit_ui.chapters_undo =
                                                    Some(this.edit_ui.chapters_draft.clone());
                                                this.edit_ui.chapters_draft.remove(idx);
                                                this.edit_ui.chapter_selected_idx = None;
                                                cx.notify();
                                            }
                                        }))
                                        .child(lucide_icon(IconName::X, 12.0, Palette::muted())),
                                )
                        },
                    )),
            )
            // 3. Output Container & Single Primary CTA Card
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .p(px(14.0))
                    .rounded(px(12.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::muted())
                                    .child("Output Container"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(4.0))
                                    .child(choice_pill(
                                        "edit-cc-mkv",
                                        "MKV (Recommended)",
                                        self.edit_ui.chapters_container == ContainerFormat::Mkv,
                                        cx.listener(|this, _, _, cx| {
                                            this.edit_ui.chapters_container = ContainerFormat::Mkv;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(choice_pill(
                                        "edit-cc-mp4",
                                        "MP4 (+faststart)",
                                        self.edit_ui.chapters_container == ContainerFormat::Mp4,
                                        cx.listener(|this, _, _, cx| {
                                            this.edit_ui.chapters_container = ContainerFormat::Mp4;
                                            cx.notify();
                                        }),
                                    )),
                            ),
                    )
                    .when(target_is_ts, |el| {
                        el.child(
                            div()
                                .p(px(8.0))
                                .rounded(px(7.0))
                                .bg(Palette::warn_soft())
                                .border_1()
                                .border_color(Palette::warn())
                                .text_xs()
                                .text_color(Palette::warn())
                                .child(format!(
                                    "MPEG-TS / M2TS containers do not support embedded chapters; saving will losslessly remux to .{}.",
                                    self.edit_ui.chapters_container.ext()
                                )),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .pt(px(4.0))
                            .border_t_1()
                            .border_color(Palette::border())
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .truncate()
                                    .child(format!("Output: {suggested_out}")),
                            )
                            .child(
                                div()
                                    .when(!can_run, |d| d.opacity(0.5))
                                    .child(modal_btn(
                                        "edit-run-chapters-btn",
                                        if self.edit_ui.op_busy {
                                            "Saving…".to_string()
                                        } else if self.edit_ui.chapters_draft.is_empty()
                                            && existing_count > 0
                                        {
                                            "Clear Chapters (Lossless)".to_string()
                                        } else {
                                            "Save Chapters (Lossless)".to_string()
                                        },
                                        true,
                                        cx.listener(move |this, _, _, cx| {
                                            if can_run {
                                                this.run_edit_write_chapters(cx);
                                            }
                                        }),
                                    )),
                            ),
                    ),
            )
    }

    fn render_edit_hls_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let insp = self.edit_ui.hls_inspection.as_ref();
        let has_input = self.edit_ui.hls_input_path.is_some();
        let suggested_out = insp
            .map(|i| default_hls_output_path(&i.input_path, self.edit_ui.hls_container))
            .unwrap_or_else(|| "Auto-named beside dropped folder or playlist".to_string());
        let can_run = insp.is_some_and(|i| i.blocking_errors.is_empty())
            && !self.edit_ui.op_busy
            && !self.edit_ui.hls_loading;

        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            // 1. Scratch Source Card
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .p(px(14.0))
                    .rounded(px(12.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::text())
                                    .child("M3U8 / HLS Scratch Source"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(modal_btn(
                                        "edit-hls-pick-folder",
                                        "Pick Folder…",
                                        false,
                                        cx.listener(|this, _, _, cx| this.pick_hls_folder(cx)),
                                    ))
                                    .child(modal_btn(
                                        "edit-hls-pick-file",
                                        "Pick .m3u8…",
                                        false,
                                        cx.listener(|this, _, _, cx| this.pick_hls_file(cx)),
                                    ))
                                    .when(has_input, |el| {
                                        el.child(modal_btn(
                                            "edit-hls-clear",
                                            "Clear",
                                            false,
                                            cx.listener(|this, _, _, cx| {
                                                this.edit_ui.hls_inspect_gen =
                                                    this.edit_ui.hls_inspect_gen.wrapping_add(1);
                                                this.edit_ui.hls_input_path = None;
                                                this.edit_ui.hls_inspection = None;
                                                this.edit_ui.hls_loading = false;
                                                this.edit_ui.op_error = None;
                                                cx.notify();
                                            }),
                                        ))
                                    }),
                            ),
                    )
                    .when(!has_input, |el| {
                        el.child(
                            div()
                                .p(px(12.0))
                                .rounded(px(8.0))
                                .bg(Palette::canvas())
                                .border_1()
                                .border_color(Palette::border())
                                .text_xs()
                                .text_color(Palette::muted())
                                .child("Drop a local .m3u8 playlist or segment folder anywhere on this window, or use Pick Folder… / Pick .m3u8… above. Ephemeral scratch state only — nothing is added to your Edit clip list."),
                        )
                    })
                    .when_some(self.edit_ui.hls_input_path.as_ref(), |el, path| {
                        el.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .p(px(8.0))
                                .rounded(px(8.0))
                                .bg(Palette::canvas())
                                .border_1()
                                .border_color(Palette::border())
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::text())
                                        .truncate()
                                        .child(short_name(path)),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(Palette::muted())
                                        .truncate()
                                        .child(path.clone()),
                                ),
                        )
                    })
                    .when(self.edit_ui.hls_loading, |el| {
                        el.child(
                            div()
                                .text_xs()
                                .text_color(Palette::muted())
                                .child("Inspecting offline HLS playlist and segments…"),
                        )
                    })
                    .when_some(insp, |el, report| {
                        let input_for_switch = report.input_path.clone();
                        let mut details = vec![format!(
                            "{}/{} segments present",
                            report.present_segments, report.total_segments
                        )];
                        if report.present_duration_secs > 0.0 {
                            details.push(format_duration_pub(Some(report.present_duration_secs)));
                        }
                        if report.missing_duration_secs > 0.0 {
                            details.push(format!(
                                "{} missing",
                                format_duration_pub(Some(report.missing_duration_secs))
                            ));
                        }
                        if let Some(ref vc) = report.video_codec {
                            details.push(vc.to_uppercase());
                        }
                        if let (Some(w), Some(h)) = (report.width, report.height) {
                            details.push(format!("{w}×{h}"));
                        }
                        if let Some(ref ac) = report.audio_codec {
                            details.push(ac.to_uppercase());
                        }
                        if let Some(ref enc) = report.encryption_method {
                            let key_note = if let Some(ref kp) = report.key_path {
                                format!("{enc} (key: {})", short_name(kp))
                            } else if report.key_resolved {
                                enc.clone()
                            } else if enc != "NONE" {
                                format!("{enc} (key missing)")
                            } else {
                                enc.clone()
                            };
                            details.push(key_note);
                        }

                        el.when(report.playlists.len() > 1, |el| {
                            el.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::muted())
                                            .child(format!(
                                                "Playlists ({})",
                                                report.playlists.len()
                                            )),
                                    )
                                    .child(
                                        div().flex().flex_wrap().gap(px(6.0)).children(
                                            report.playlists.iter().enumerate().map(|(i, c)| {
                                                let is_sel = c.path == report.selected_playlist;
                                                let p_in = input_for_switch.clone();
                                                let p_cand = c.path.clone();
                                                let label = if c.is_master {
                                                    format!("{} (master)", c.file_name)
                                                } else {
                                                    format!("{} ({} seg)", c.file_name, c.segment_count)
                                                };
                                                choice_pill(
                                                    SharedString::from(format!("edit-hls-pl-{i}")),
                                                    label,
                                                    is_sel,
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.inspect_edit_hls(
                                                            p_in.clone(),
                                                            Some(p_cand.clone()),
                                                            cx,
                                                        );
                                                    }),
                                                )
                                            }),
                                        ),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(5.0))
                                .p(px(10.0))
                                .rounded(px(8.0))
                                .bg(if !report.blocking_errors.is_empty() {
                                    Palette::danger_soft()
                                } else if report.missing_segments > 0 {
                                    Palette::warn_soft()
                                } else {
                                    Palette::ok_soft()
                                })
                                .border_1()
                                .border_color(if !report.blocking_errors.is_empty() {
                                    Palette::danger()
                                } else if report.missing_segments > 0 {
                                    Palette::warn()
                                } else {
                                    Palette::ok()
                                })
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if !report.blocking_errors.is_empty() {
                                            Palette::danger()
                                        } else if report.missing_segments > 0 {
                                            Palette::warn()
                                        } else {
                                            Palette::ok()
                                        })
                                        .child(details.join(" · ")),
                                )
                                .children(report.blocking_errors.iter().map(|e| {
                                    div()
                                        .text_xs()
                                        .text_color(Palette::danger())
                                        .child(format!("✕ {e}"))
                                }))
                                .children(report.warnings.iter().map(|w| {
                                    div()
                                        .text_xs()
                                        .text_color(Palette::text())
                                        .child(format!("• {w}"))
                                })),
                        )
                    }),
            )
            // 2. Output Container & Single Primary CTA Card
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .p(px(14.0))
                    .rounded(px(12.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::muted())
                                    .child("Output Container"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(4.0))
                                    .child(choice_pill(
                                        "edit-hls-c-mp4",
                                        "MP4 (+faststart)",
                                        self.edit_ui.hls_container == ContainerFormat::Mp4,
                                        cx.listener(|this, _, _, cx| {
                                            this.edit_ui.hls_container = ContainerFormat::Mp4;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(choice_pill(
                                        "edit-hls-c-mkv",
                                        "MKV",
                                        self.edit_ui.hls_container == ContainerFormat::Mkv,
                                        cx.listener(|this, _, _, cx| {
                                            this.edit_ui.hls_container = ContainerFormat::Mkv;
                                            cx.notify();
                                        }),
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .child("Lossless stream copy (-c copy) strictly offline. Missing segments are omitted with discontinuity markers."),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .pt(px(4.0))
                            .border_t_1()
                            .border_color(Palette::border())
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .truncate()
                                    .child(format!("Output: {suggested_out}")),
                            )
                            .child(
                                div()
                                    .when(!can_run, |d| d.opacity(0.5))
                                    .child(modal_btn(
                                        "edit-run-hls-btn",
                                        if self.edit_ui.op_busy {
                                            "Merging M3U8…".to_string()
                                        } else {
                                            format!(
                                                "Merge to {}",
                                                self.edit_ui.hls_container.ext().to_uppercase()
                                            )
                                        },
                                        true,
                                        cx.listener(move |this, _, _, cx| {
                                            if can_run {
                                                this.run_edit_hls_merge(cx);
                                            }
                                        }),
                                    )),
                            ),
                    ),
            )
    }

    pub(in crate::ui) fn render_edit_setup_panel(
        &self,
        el: Stateful<Div>,
        _cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        el.child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .p(px(12.0))
                .rounded(px(10.0))
                .bg(Palette::surface())
                .border_1()
                .border_color(Palette::border())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(Palette::text())
                        .child(lucide_icon(
                            IconName::Scissors,
                            12.5,
                            Palette::accent_text(),
                        ))
                        .child("Edit Mode Guide"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::muted())
                        .child("• Merge Clips: Joins .m2ts, .mts, .ts, .mp4, and .mkv clips losslessly (-c copy). Use Seamless TS/M2TS for FAT32 camcorder splits, or Standard Concat for chapter markers."),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::muted())
                        .child("• Rotate / Flip: Lossless Metadata updates the display matrix instantaneously without re-encoding. .m2ts/.ts files auto-remux into .mkv or .mp4. Bake Pixels transposes pixels with HEVC for universal compatibility."),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::muted())
                        .child("• Chapters: Inspect, add, or import YouTube-style timestamp lists (00:00 Intro) and save chapter markers losslessly into MKV or MP4."),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::muted())
                        .child("• M3U8 Util: Drop a local .m3u8 playlist or segment folder to inspect offline segments, tolerate missing parts with warnings, and remux losslessly to MP4 or MKV."),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(Palette::muted())
                        .child("• Non-destructive: Outputs are written atomically beside the input clip so originals stay untouched."),
                ),
        )
    }
}
