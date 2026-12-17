use super::helpers::*;
use super::QueuePageColWidths;
use crate::models::{CleanupOutcome, JobProgressEvent, JobRecord, JobStatus, OutputMode, ProcessPriority};
use crate::ui::app_shell::MediaShackApp;
use crate::ui::components::{dropdown_menu_surface, lucide_icon};
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::{Scrollbar, ScrollbarAxis};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

#[derive(Clone)]
enum VirtualQueueRow {
    Group { group_idx: usize, source_key: String, job_indices: Vec<usize> },
    Job(usize),
}

#[cfg(all(test, feature = "queue-benchmark"))]
mod large_queue_render_benchmark {
    use super::{CleanupOutcome, JobRecord, JobStatus, MediaShackApp};
    use std::collections::HashSet;
    use std::sync::{Arc, Mutex, OnceLock};
    use std::time::Instant;

    pub(super) static RENDERED_QUEUE_IDS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

    pub(super) fn clear_rendered_queue_ids() {
        RENDERED_QUEUE_IDS.get_or_init(Default::default).lock().unwrap().clear();
    }

    pub(super) fn rendered_queue_ids() -> HashSet<String> {
        RENDERED_QUEUE_IDS.get_or_init(Default::default).lock().unwrap().clone()
    }

    fn fixture_job(id: String, queue_id: &str, source: String, dest: String, position: i64) -> JobRecord {
        JobRecord {
            id,
            queue_id: queue_id.to_string(),
            batch_id: "50k-render-fixture".to_string(),
            position,
            source_path: source.clone(),
            source_rel_path: std::path::Path::new(&source).file_name().unwrap().to_string_lossy().to_string(),
            source_root: None,
            source_fingerprint: None,
            destination_path: dest,
            dest_volume_id: None,
            output_mode: crate::models::OutputMode::TemplateFolder,
            replace_behavior: crate::models::ReplaceBehavior::AutoDeleteOriginal,
            staged_path: None,
            staged_bytes: None,
            recipe: crate::models::EncodeRecipe::archive_balanced_default(),
            compat_overrides: crate::models::CompatOverrides::default(),
            status: JobStatus::Queued,
            status_reason: None,
            probe: None,
            original_probe: None,
            original_source_path: None,
            plan: None,
            input_bytes: 1_000_000,
            output_bytes: None,
            output_fingerprint: None,
            error_stage: None,
            error_message: None,
            diagnostics: None,
            cleanup_policy: crate::models::CleanupPolicy::KeepOriginals,
            cleanup_outcome: CleanupOutcome::None,
            cleanup_error: None,
            consent_id: None,
            full_decode_verified: false,
            min_savings_enabled: false,
            min_savings_pct: 10.0,
            min_savings_mb: 0.0,
            tool_versions: None,
            current_attempt_id: None,
            encode_elapsed_secs: None,
            created_at: position,
            updated_at: position,
            completed_at: None,
        }
    }

    /// Exercises the real queue page renderer against the checked-in-style 50k fixture
    /// shape. It only constructs UI records and labels; it never opens/probes media files.
    fn run_queue_page_50k_fixture(cx: &mut gpui_kit::TestAppContext) {
        let fixture = std::env::var_os("MEDIA_SHACK_50K_FIXTURE").map(std::path::PathBuf::from);
        let originals = fixture.as_ref().map(|root| root.join("originals"));
        let copies = fixture.as_ref().map(|root| root.join("copies"));
        let has_fixture = originals.as_ref().is_some_and(|p| p.is_dir())
            && copies.as_ref().is_some_and(|p| p.is_dir());
        let originals = originals.unwrap_or_else(|| std::path::PathBuf::from("/fixture/originals"));
        let copies = copies.unwrap_or_else(|| std::path::PathBuf::from("/fixture/copies"));
        let unique = format!(
            "media-shack-gpui-50k-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        );
        let db_dir = std::env::temp_dir().join(unique);
        let _ = std::fs::remove_dir_all(&db_dir);
        std::fs::create_dir_all(&db_dir).unwrap();
        let backend = Arc::new(crate::backend::Backend::new_for_test(db_dir.clone()).unwrap());
        backend
            .create_queue_tab(Some("50k render fixture".to_string()), Some(crate::models::TabType::Encode))
            .unwrap();

        let (view, cx) = cx.add_window_view(move |window, cx| MediaShackApp::new(backend, window, cx));
        let mut qid_cell = String::new();
        view.update(cx, |app, cx| {
            let qid = app.active_queue_id();
            qid_cell = qid.clone();
            if let Some(meta) = app.meta.as_mut() {
                if let Some(tab) = meta.queues.iter_mut().find(|tab| tab.id == qid) {
                    tab.tab_type = crate::models::TabType::Encode;
                }
            }
            app.library_view_active = false;
            app.settings.settings_open = false;
            app.transcode.stats_view_active = false;
            app.force_queue_render_for_benchmark = true;
            app.loading_tab_id = None;
            let mut jobs = Vec::with_capacity(50_000);
            for n in 0..25_000 {
                let name = originals.join(format!("clip-{n:05}.mp4"));
                let output = copies.join(format!("clip-{n:05}.mp4"));
                let src = name.to_string_lossy().to_string();
                let dest = output.to_string_lossy().to_string();
                jobs.push(fixture_job(format!("fixture-{n:05}-a"), &qid, src.clone(), dest.clone(), (n * 2) as i64));
                jobs.push(fixture_job(format!("fixture-{n:05}-b"), &qid, src, format!("{dest}.variant"), (n * 2 + 1) as i64));
            }
            app.transcode.queue_view_active = true;
            app.queue_ui.filter_by_tab.insert(qid.clone(), "all");
            app.queue_ui.group_by_filename_by_tab.insert(qid.clone(), true);
            app.queue_ui.queued_jobs_cache.insert(qid, Arc::new(jobs));
            cx.notify();
        });
        let started = Instant::now();
        cx.run_until_parked();
        let root_state = view.update(cx, |app, _| (
            app.active_queue_id(),
            app.active_tab().map(|tab| tab.tab_type),
            app.settings.settings_open,
            app.library_view_active,
            app.transcode.queue_view_active,
            app.transcode.stats_view_active,
            app.loading_tab_id.clone(),
            app.filter.cached_active_count,
            app.queue_ui.queued_jobs_cache.get(&qid_cell).map(|jobs| jobs.len()),
        ));
        assert_eq!(root_state.0, qid_cell);
        assert_eq!(root_state.1, Some(crate::models::TabType::Encode));
        assert!(!root_state.2 && !root_state.3 && root_state.4 && !root_state.5);
        assert_eq!(root_state.6, None);
        assert_eq!(root_state.8, Some(50_000));
        cx.update(|window, app| window.draw(app).clear(app));
        let grouped_initial_ms = started.elapsed().as_secs_f64() * 1000.0;
        let grouped_count = view.update(cx, |app, _| app.queue_ui.virtual_list_state.item_count());
        assert_eq!(grouped_count, 25_000);
        let initial_rendered = rendered_queue_ids();
        assert!(!initial_rendered.is_empty(), "GPUI list constructed no visible grouped rows");
        assert!(initial_rendered.len() < 250, "GPUI built too many grouped rows: {}", initial_rendered.len());

        let lookup_started = Instant::now();
        let target_id = view.update(cx, |app, _| {
            app.queue_ui.queued_jobs_cache[&qid_cell]
                .iter()
                .rfind(|job| job.source_rel_path == "clip-24999.mp4")
                .unwrap()
                .id
                .clone()
        });
        assert_eq!(target_id, "fixture-24999-b", "expected final -b variant as target job");
        let fixture_lookup_ms = lookup_started.elapsed().as_secs_f64() * 1000.0;
        let grouped_target_ix = view.update(cx, |app, cx| {
            app.selected_job_id = Some(target_id.clone());
            let target = app.reveal_queue_job(&target_id).expect("target job missing from grouped virtual_list_indices");
            cx.notify();
            target
        });
        clear_rendered_queue_ids();
        let scroll_started = Instant::now();
        cx.run_until_parked();
        cx.update(|window, app| window.draw(app).clear(app));
        let grouped_scroll_ms = scroll_started.elapsed().as_secs_f64() * 1000.0;
        let grouped_rendered = rendered_queue_ids();
        if !grouped_rendered.contains(&target_id) {
            let mut sorted_ids: Vec<String> = grouped_rendered.iter().cloned().collect();
            sorted_ids.sort();
            let tail_start = sorted_ids.len().saturating_sub(6);
            let top = view.update(cx, |app, _| app.queue_ui.virtual_list_state.logical_scroll_top());
            panic!(
                "target job {target_id} was not constructed in visible grouped rows (target_ix={grouped_target_ix}, item_count={grouped_count}, scroll_top={}@{:?}, rendered_count={}, tail_ids={:?})",
                top.item_ix,
                top.offset_in_item,
                grouped_rendered.len(),
                &sorted_ids[tail_start..],
            );
        }
        assert_eq!(view.update(cx, |app, _| app.selected_job_id.clone()), Some(target_id.clone()));

        view.update(cx, |app, cx| {
            app.queue_ui.group_by_filename_by_tab.insert(qid_cell.clone(), false);
            cx.notify();
        });
        let flat_started = Instant::now();
        cx.run_until_parked();
        cx.update(|window, app| window.draw(app).clear(app));
        let flat_render_ms = flat_started.elapsed().as_secs_f64() * 1000.0;
        let flat_count = view.update(cx, |app, _| app.queue_ui.virtual_list_state.item_count());
        assert_eq!(flat_count, 50_000);
        let flat_target_ix = view.update(cx, |app, cx| {
            let target = app.reveal_queue_job(&target_id).expect("target job missing from flat virtual_list_indices");
            cx.notify();
            target
        });
        clear_rendered_queue_ids();
        let flat_scroll_started = Instant::now();
        cx.run_until_parked();
        cx.update(|window, app| window.draw(app).clear(app));
        let flat_scroll_ms = flat_scroll_started.elapsed().as_secs_f64() * 1000.0;
        let flat_rendered = rendered_queue_ids();
        assert_eq!(view.update(cx, |app, _| app.selected_job_id.clone()), Some(target_id.clone()));
        if !flat_rendered.contains(&target_id) {
            let mut sorted_ids: Vec<String> = flat_rendered.iter().cloned().collect();
            sorted_ids.sort();
            let tail_start = sorted_ids.len().saturating_sub(6);
            let top = view.update(cx, |app, _| app.queue_ui.virtual_list_state.logical_scroll_top());
            panic!(
                "selected target {target_id} was not constructed in visible flat rows (target_ix={flat_target_ix}, item_count={flat_count}, scroll_top={}@{:?}, rendered_count={}, tail_ids={:?})",
                top.item_ix,
                top.offset_in_item,
                flat_rendered.len(),
                &sorted_ids[tail_start..],
            );
        }
        eprintln!("GPUI 50k queue fixture: files_present={has_fixture}, target={target_id}, grouped 25k virtual items initial={grouped_initial_ms:.1}ms ({} row IDs constructed), cached filename lookup (not UI search)={fixture_lookup_ms:.2}ms, grouped scroll-to-last-group={grouped_scroll_ms:.1}ms, flat 50k virtual items render={flat_render_ms:.1}ms, flat scroll-to-last-row={flat_scroll_ms:.1}ms; selected target constructed in viewport in grouped+flat", initial_rendered.len());
        let _ = std::fs::remove_dir_all(db_dir);
    }

    #[test]
    fn queue_page_renders_and_scrolls_50k_fixture_without_building_all_rows() {
        let mut cx = gpui_kit::TestAppContext::build(gpui_kit::TestDispatcher::new(0), None);
        cx.update(|app| {
            gpui_kit::init(app);
            crate::ui::theme::apply_warm_charcoal_theme(app);
        });
        run_queue_page_50k_fixture(&mut cx);
    }
}

impl MediaShackApp {
    pub(in crate::ui) fn render_queue_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active_tab = self.active_tab().cloned();
        let qid = active_tab
            .as_ref()
            .map(|t| t.id.clone())
            .unwrap_or_default();
        let group_by_filename = self
            .queue_ui
            .group_by_filename_by_tab
            .get(&qid)
            .copied()
            .unwrap_or(false);
        let tab_is_paused = active_tab.as_ref().map(|t| t.is_paused).unwrap_or(false);
        let tab_priority = active_tab
            .as_ref()
            .map(|t| t.priority)
            .unwrap_or(ProcessPriority::Background);
        let cur_parallel = self
            .meta
            .as_ref()
            .map(|m| m.parallel_encode_limit.clamp(1, 8))
            .unwrap_or(1);

        let all_queued: Arc<Vec<JobRecord>> = Arc::new(
            self.queue_ui
                .queued_jobs_cache
                .get(&qid)
                .map(|jobs| {
                    let mut v: Vec<JobRecord> = jobs
                        .iter()
                        .filter(|j| is_queued_job_record(j))
                        .cloned()
                        .collect();
                    sort_queue_for_execution(&mut v);
                    v
                })
                .unwrap_or_default(),
        );

        let mut same_source_counts: HashMap<String, usize> = HashMap::new();
        let mut replaced_by_source: HashMap<String, (String, usize)> = HashMap::new();
        let duplicate_content_counts = compute_duplicate_content_counts(&all_queued);
        for (idx, j) in all_queued.iter().enumerate() {
            let sp = j.source_path.trim();
            if !sp.is_empty() {
                *same_source_counts.entry(sp.to_string()).or_insert(0) += 1;
                if j.status == JobStatus::Completed
                    && (j.cleanup_outcome == CleanupOutcome::Trashed
                        || j.output_mode == crate::models::OutputMode::ReplaceOriginal
                        || j.destination_path == j.source_path)
                {
                    replaced_by_source
                        .entry(sp.to_string())
                        .or_insert_with(|| (j.id.clone(), idx + 1));
                }
            }
        }
        let active_same_video: Option<String> = self
            .queue_ui
            .same_video_filter_by_tab
            .get(&qid)
            .filter(|sp| same_source_counts.contains_key(sp.as_str()))
            .cloned();
        let scoped_queued: Arc<Vec<JobRecord>> = if let Some(ref sp) = active_same_video {
            Arc::new(
                all_queued
                    .iter()
                    .filter(|j| j.source_path.trim() == sp.as_str())
                    .cloned()
                    .collect(),
            )
        } else {
            Arc::clone(&all_queued)
        };
        let same_video_chip: Option<(String, usize)> = active_same_video.as_ref().and_then(|_| {
            scoped_queued
                .first()
                .map(|j| (job_file_name(j).to_string(), scoped_queued.len()))
        });

        let active_list: Vec<&JobRecord> = scoped_queued
            .iter()
            .filter(|j| {
                matches!(
                    j.status,
                    JobStatus::Ready
                        | JobStatus::Queued
                        | JobStatus::Probing
                        | JobStatus::Encoding
                        | JobStatus::Verifying
                        | JobStatus::Publishing
                )
            })
            .collect();
        let completed_list: Vec<&JobRecord> = scoped_queued
            .iter()
            .filter(|j| j.status == JobStatus::Completed)
            .collect();
        let replaced_source_paths: std::collections::HashSet<&str> = all_queued
            .iter()
            .filter(|j| {
                j.status == JobStatus::Completed
                    && (j.cleanup_outcome == CleanupOutcome::Trashed
                        || j.output_mode == crate::models::OutputMode::ReplaceOriginal
                        || j.destination_path == j.source_path)
            })
            .map(|j| j.source_path.trim())
            .filter(|sp| !sp.is_empty())
            .collect();
        let undecided_list: Vec<&JobRecord> = scoped_queued
            .iter()
            .filter(|j| {
                let sp = j.source_path.trim();
                if !sp.is_empty() && replaced_source_paths.contains(sp) {
                    return false;
                }
                (j.status == JobStatus::Completed
                    && j.cleanup_outcome != CleanupOutcome::Trashed
                    && !j.destination_path.is_empty()
                    && j.destination_path != j.source_path)
                    || (j.status == JobStatus::NeedsAttention
                        && j.error_stage.as_deref() == Some("confirm_replace"))
            })
            .collect();
        let failed_list: Vec<&JobRecord> = scoped_queued
            .iter()
            .filter(|j| {
                matches!(
                    j.status,
                    JobStatus::Failed
                        | JobStatus::Interrupted
                        | JobStatus::BelowSavingsTarget
                        | JobStatus::NeedsAttention
                        | JobStatus::Canceled
                )
            })
            .collect();

        let active_filter = self.active_queue_page_filter();
        let actionable_subfilter = self.active_actionable_subfilter();
        let is_actionable_view = active_filter == "actionable";
        let is_multi_codec_view = is_actionable_view && actionable_subfilter == "multi_codec";
        let include_decided = self.queue_ui.multi_codec_include_decided;
        let (all_multi_codec_count, visible_multi_codec_groups) = if is_actionable_view {
            let mut multi_codec_order: Vec<String> = Vec::new();
            let mut multi_codec_map: HashMap<String, Vec<JobRecord>> = HashMap::new();
            for j in scoped_queued.iter() {
                let sp = j.source_path.trim();
                if sp.is_empty() {
                    continue;
                }
                let key = sp.to_string();
                if !multi_codec_map.contains_key(&key) {
                    multi_codec_order.push(key.clone());
                }
                multi_codec_map.entry(key).or_default().push(j.clone());
            }
            let all_multi_codec_groups: Vec<(String, Vec<JobRecord>, bool)> = multi_codec_order
                .into_iter()
                .filter_map(|sp| {
                    let jobs = multi_codec_map.remove(&sp)?;
                    if jobs.len() >= 2 {
                        let decided = replaced_source_paths.contains(sp.as_str());
                        Some((sp, jobs, decided))
                    } else {
                        None
                    }
                })
                .collect();
            let total_mc = all_multi_codec_groups.len();
            let visible_mc: Vec<(String, Vec<JobRecord>, bool)> = if include_decided {
                all_multi_codec_groups
            } else {
                all_multi_codec_groups
                    .into_iter()
                    .filter(|(_, _, decided)| !*decided)
                    .collect()
            };
            (total_mc, visible_mc)
        } else {
            (0, Vec::new())
        };
        let multi_codec_cnt = visible_multi_codec_groups.len();

        let visible_jobs: Arc<Vec<JobRecord>> = match active_filter {
            "active" => Arc::new(active_list.iter().map(|j| (*j).clone()).collect()),
            "completed" => Arc::new(completed_list.iter().map(|j| (*j).clone()).collect()),
            "actionable" => {
                if is_multi_codec_view {
                    Arc::new(Vec::new())
                } else {
                    Arc::new(undecided_list.iter().map(|j| (*j).clone()).collect())
                }
            }
            "failed" => Arc::new(failed_list.iter().map(|j| (*j).clone()).collect()),
            _ => Arc::clone(&scoped_queued),
        };

        let is_busy_status = |s: JobStatus| {
            matches!(
                s,
                JobStatus::Probing
                    | JobStatus::Encoding
                    | JobStatus::Verifying
                    | JobStatus::Publishing
            )
        };

        let selectable_visible_ids: Vec<String> = visible_jobs
            .iter()
            .filter(|j| !is_busy_status(j.status))
            .map(|j| j.id.clone())
            .collect();
        let checked_removable: Vec<&JobRecord> = visible_jobs
            .iter()
            .filter(|j| !is_busy_status(j.status) && self.transcode.queue_checked_ids.contains(&j.id))
            .collect();
        let checked_retryable_ids: Vec<String> = checked_removable
            .iter()
            .filter(|j| {
                matches!(
                    j.status,
                    JobStatus::Failed
                        | JobStatus::Interrupted
                        | JobStatus::Canceled
                        | JobStatus::NeedsAttention
                ) && !is_publish_recoverable(j)
            })
            .map(|j| j.id.clone())
            .collect();
        let checked_requeueable_ids: Vec<String> = checked_removable
            .iter()
            .filter(|j| {
                matches!(
                    j.status,
                    JobStatus::Completed
                        | JobStatus::BelowSavingsTarget
                        | JobStatus::Failed
                        | JobStatus::Interrupted
                        | JobStatus::Canceled
                        | JobStatus::NeedsAttention
                )
            })
            .map(|j| j.id.clone())
            .collect();
        let checked_recoverable_ids: Vec<String> = checked_removable
            .iter()
            .filter(|j| is_publish_recoverable(j))
            .map(|j| j.id.clone())
            .collect();
        let all_recoverable_ids: Vec<String> = all_queued
            .iter()
            .filter(|j| is_publish_recoverable(j))
            .map(|j| j.id.clone())
            .collect();
        let checked_err_keys: HashSet<String> = checked_removable
            .iter()
            .filter(|j| j.error_message.is_some())
            .map(|j| error_group_key(j))
            .collect();
        let same_issue_expandable_ids: Vec<String> = if checked_err_keys.is_empty() {
            Vec::new()
        } else {
            visible_jobs
                .iter()
                .filter(|j| {
                    j.error_message.is_some()
                        && checked_err_keys.contains(&error_group_key(j))
                        && !self.transcode.queue_checked_ids.contains(&j.id)
                        && !is_busy_status(j.status)
                })
                .map(|j| j.id.clone())
                .collect()
        };

        let retryable_all_ids: Vec<String> = all_queued
            .iter()
            .filter(|j| {
                matches!(
                    j.status,
                    JobStatus::Failed
                        | JobStatus::Interrupted
                        | JobStatus::Canceled
                        | JobStatus::NeedsAttention
                ) && !is_publish_recoverable(j)
            })
            .map(|j| j.id.clone())
            .collect();
        let is_replaced_decided = |j: &JobRecord| -> bool {
            j.status == JobStatus::Completed
                && (j.cleanup_outcome == CleanupOutcome::Trashed
                    || j.output_mode == OutputMode::ReplaceOriginal
                    || j.destination_path == j.source_path)
        };
        let mut queued_by_source: HashMap<&str, Vec<&JobRecord>> = HashMap::new();
        for j in all_queued.iter() {
            let sp = j.source_path.trim();
            if !sp.is_empty() {
                queued_by_source.entry(sp).or_default().push(j);
            }
        }
        let fully_decided_sources: HashSet<&str> = queued_by_source
            .iter()
            .filter(|(_, group)| !group.is_empty() && group.iter().all(|j| is_replaced_decided(j)))
            .map(|(sp, _)| *sp)
            .collect();
        let finished_all_ids: Vec<String> = all_queued
            .iter()
            .filter(|j| {
                let sp = j.source_path.trim();
                if sp.is_empty() {
                    is_replaced_decided(j)
                } else {
                    fully_decided_sources.contains(sp)
                }
            })
            .map(|j| j.id.clone())
            .collect();

        let mut running_now_jobs: Vec<JobRecord> = all_queued
            .iter()
            .filter(|j| {
                matches!(
                    j.status,
                    JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
                )
            })
            .cloned()
            .collect();
        running_now_jobs.sort_by(|a, b| {
            let oa = self
                .transcode.encode_run_order
                .get(&a.id)
                .copied()
                .unwrap_or(u64::MAX);
            let ob = self
                .transcode.encode_run_order
                .get(&b.id)
                .copied()
                .unwrap_or(u64::MAX);
            oa.cmp(&ob)
                .then_with(|| a.position.cmp(&b.position))
                .then_with(|| a.id.cmp(&b.id))
        });

        let active_prog: Option<JobProgressEvent> = self
            .transcode.active_progress
            .as_ref()
            .filter(|p| p.queue_id == qid)
            .cloned();

        let all_vis_checked = !selectable_visible_ids.is_empty()
            && selectable_visible_ids
                .iter()
                .all(|id| self.transcode.queue_checked_ids.contains(id));
        let some_vis_checked = !all_vis_checked
            && selectable_visible_ids
                .iter()
                .any(|id| self.transcode.queue_checked_ids.contains(id));

        let waiting_ids: Vec<String> = all_queued
            .iter()
            .filter(|j| matches!(j.status, JobStatus::Ready | JobStatus::Queued))
            .map(|j| j.id.clone())
            .collect();
        let waiting_pos_map: HashMap<String, (usize, usize)> = waiting_ids
            .iter()
            .enumerate()
            .map(|(i, id)| (id.clone(), (i, waiting_ids.len())))
            .collect();

        let tab_is_running = active_tab.as_ref().is_some_and(|t| t.is_running);
        let blocking_encodes = self.cross_tab_blocking_encodes(&qid);
        let waiting_reason = active_tab
            .as_ref()
            .and_then(|t| t.waiting_reason.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let cross_tab_wait_active = running_now_jobs.is_empty()
            && tab_is_running
            && !tab_is_paused
            && !waiting_ids.is_empty()
            && (!blocking_encodes.is_empty() || waiting_reason.is_some());
        let next_up_blocking_tab: Arc<Option<String>> = Arc::new(if cross_tab_wait_active {
            blocking_encodes
                .first()
                .map(|b| b.queue_name.clone())
                .or_else(|| Some("another tab".to_string()))
        } else {
            None
        });
        let active_total_slots = self.ordered_running_encodes().len();

        let mut error_group_counts: HashMap<String, usize> = HashMap::new();
        for j in all_queued.iter() {
            if is_publish_recoverable(j) {
                *error_group_counts.entry(error_group_key(j)).or_insert(0) += 1;
            }
        }

        let active_cnt = active_list.len();
        let completed_cnt = completed_list.len();
        let undecided_cnt = undecided_list.len();
        let failed_cnt = failed_list.len();
        let total_queued = all_queued.len();
        let scoped_total = scoped_queued.len();
        let visible_count = visible_jobs.len();

        let filter_pills: [(&'static str, &'static str, usize, bool); 5] = [
            ("all", "All", scoped_total, false),
            ("active", "Active", active_cnt, false),
            ("completed", "Done", completed_cnt, false),
            ("actionable", "Actionable", undecided_cnt, false),
            ("failed", "Stopped", failed_cnt, failed_cnt > 0),
        ];
        let actionable_sub_pills: [(&'static str, &'static str, usize); 2] = [
            ("undecided", "Undecided", undecided_cnt),
            ("multi_codec", "Multiple Codec", multi_codec_cnt),
        ];

        let qid_restart_sel = qid.clone();

        let checked_removable_ids: Vec<String> =
            checked_removable.iter().map(|j| j.id.clone()).collect();

        let cols = self.queue_ui.col_widths;
        let vis = self.queue_ui.visible_cols;
        let is_resizing = self.queue_ui.resizing_col.is_some();

        div()
            .id("queue-page-root")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(6.0))
            .when(is_resizing, |el| {
                el.on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                    if let Some((col_key, start_x, start_w)) = this.queue_ui.resizing_col {
                        let dx = f32::from(ev.position.x) - start_x;
                        let next = (start_w + dx).round();
                        match col_key {
                            "rank" => this.queue_ui.col_widths.rank = next.clamp(28.0, 100.0),
                            "video" => this.queue_ui.col_widths.video = next.clamp(120.0, 700.0),
                            "recipe" => this.queue_ui.col_widths.recipe = next.clamp(96.0, 420.0),
                            "source" => this.queue_ui.col_widths.source = next.clamp(56.0, 180.0),
                            "compression" => {
                                this.queue_ui.col_widths.compression = next.clamp(112.0, 380.0)
                            }
                            "bitrate" => {
                                this.queue_ui.col_widths.bitrate = next.clamp(104.0, 320.0)
                            }
                            "status" => this.queue_ui.col_widths.status = next.clamp(96.0, 280.0),
                            "actions" => {
                                this.queue_ui.col_widths.actions = next.clamp(150.0, 440.0)
                            }
                            _ => {}
                        }
                        cx.notify();
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        if this.queue_ui.resizing_col.take().is_some() {
                            this.persist_queue_page_prefs();
                            cx.notify();
                        }
                    }),
                )
            })
            // 1. Compact Single-Row Queue Toolbar (Filter Tabs + Parallel/CPU Priority + Resolve/Retry + Menu)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .children(filter_pills.into_iter().map(|(key, lbl, cnt, warn_cnt)| {
                                let on = active_filter == key;
                                div()
                                    .id(SharedString::from(format!("qp-flt-{key}")))
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .h(px(28.0))
                                    .px(px(10.0))
                                    .rounded(px(7.0))
                                    .cursor_pointer()
                                    .text_xs()
                                    .bg(if on {
                                        Palette::surface_elevated()
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .when(!on, |d| d.hover(|s| s.bg(Palette::hover_bg())))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_active_queue_page_filter(key);
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .font_weight(if on {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(if on {
                                                Palette::text()
                                            } else {
                                                Palette::muted()
                                            })
                                            .child(lbl),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(if warn_cnt {
                                                Palette::warn()
                                            } else {
                                                Palette::muted()
                                            })
                                            .child(format!("{cnt}")),
                                    )
                            }))

                            .when_some(same_video_chip, |el, (vid_name, vid_cnt)| {
                                let qid_clear = qid.clone();
                                el.child(
                                    div()
                                        .id("qp-clear-same-video-chip")
                                        .ml(px(4.0))
                                        .flex()
                                        .items_center()
                                        .gap(px(5.0))
                                        .h(px(26.0))
                                        .max_w(px(260.0))
                                        .px(px(8.0))
                                        .rounded(px(7.0))
                                        .cursor_pointer()
                                        .bg(Palette::accent_soft())
                                        .border_1()
                                        .border_color(Palette::accent_border())
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::accent_text())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.queue_ui.same_video_filter_by_tab.remove(&qid_clear);
                                            this.prune_queue_selection_to_visible();
                                            cx.notify();
                                        }))
                                        .child(lucide_icon(
                                            IconName::Layers,
                                            11.0,
                                            Palette::accent_text(),
                                        ))
                                        .child(div().truncate().child(vid_name))
                                        .child(div().flex_shrink_0().child(format!("({vid_cnt})")))
                                        .child(div().flex_shrink_0().opacity(0.8).child("×")),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .when(!is_multi_codec_view, |el| {
                                el.child(
                                    div()
                                        .id("qp-group-by-filename")
                                        .flex()
                                        .items_center()
                                        .gap(px(5.0))
                                        .h(px(30.0))
                                        .px(px(9.0))
                                        .rounded(px(8.0))
                                        .cursor_pointer()
                                        .bg(if group_by_filename {
                                            Palette::accent_soft()
                                        } else {
                                            Palette::surface_elevated()
                                        })
                                        .border_1()
                                        .border_color(if group_by_filename {
                                            Palette::accent_border()
                                        } else {
                                            Palette::border()
                                        })
                                        .hover(|s| s.bg(Palette::hover_bg()))
                                        .text_xs()
                                        .font_weight(if group_by_filename {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .text_color(if group_by_filename {
                                            Palette::accent_text()
                                        } else {
                                            Palette::muted()
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let qid = this.active_queue_id();
                                            let enabled = this
                                                .queue_ui
                                                .group_by_filename_by_tab
                                                .get(&qid)
                                                .copied()
                                                .unwrap_or(false);
                                            this.queue_ui
                                                .group_by_filename_by_tab
                                                .insert(qid, !enabled);
                                            this.persist_queue_page_prefs();
                                            cx.notify();
                                        }))
                                        .child(lucide_icon(
                                            IconName::Layers,
                                            12.5,
                                            if group_by_filename {
                                                Palette::accent_text()
                                            } else {
                                                Palette::muted()
                                            },
                                        ))
                                        .child("Group by filename"),
                                )
                            })
                            .child(self.render_queue_columns_picker(cx))
                            .child(self.render_queue_perf_dropdown(cur_parallel, tab_priority, cx))
                            .when(
                                checked_recoverable_ids.is_empty() && all_recoverable_ids.len() > 1,
                                |el| {
                                    let ids = all_recoverable_ids.clone();
                                    let cnt = ids.len();
                                    el.child(
                                        div()
                                            .id("qp-resolve-all-btn")
                                            .flex()
                                            .items_center()
                                            .h(px(30.0))
                                            .px(px(11.0))
                                            .rounded(px(8.0))
                                            .cursor_pointer()
                                            .bg(Palette::accent())
                                            .border_1()
                                            .border_color(Palette::accent())
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::accent_fg())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.open_batch_resolve_modal(ids.clone(), cx);
                                            }))
                                            .child(format!("Resolve All ({cnt})…")),
                                    )
                                },
                            )
                            .when(!retryable_all_ids.is_empty(), |el| {
                                let ids = retryable_all_ids.clone();
                                let cnt = ids.len();
                                el.child(
                                    div()
                                        .id("qp-retry-all-btn")
                                        .flex()
                                        .items_center()
                                        .gap(px(5.0))
                                        .h(px(30.0))
                                        .px(px(11.0))
                                        .rounded(px(8.0))
                                        .cursor_pointer()
                                        .bg(Palette::accent())
                                        .border_1()
                                        .border_color(Palette::accent())
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::accent_fg())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            match this.backend.retry_jobs(&ids) {
                                                Ok(n) => {
                                                    this.set_status(format!(
                                                        "Retried {n} failed job(s)."
                                                    ));
                                                    this.reload_active_queue_data(cx);
                                                }
                                                Err(e) => this.set_error(e),
                                            }
                                            cx.notify();
                                        }))
                                        .child(lucide_icon(
                                            IconName::RotateCcw,
                                            12.5,
                                            Palette::accent_fg(),
                                        ))
                                        .child(format!("Retry Failed ({cnt})")),
                                )
                            })
                            .child(self.render_queue_more_menu(finished_all_ids, cx)),
                    ),
            )

            // 1b. Actionable Sub-Filter Bar (Undecided vs. Multiple Codec + Include Decided toggle)
            .when(is_actionable_view, |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .px(px(2.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(2.0))
                                .p(px(2.0))
                                .rounded(px(8.0))
                                .bg(Palette::surface())
                                .border_1()
                                .border_color(Palette::border())
                                .children(actionable_sub_pills.into_iter().map(|(sub_key, sub_lbl, sub_cnt)| {
                                    let on = actionable_subfilter == sub_key;
                                    div()
                                        .id(SharedString::from(format!("qp-act-sub-{sub_key}")))
                                        .flex()
                                        .items_center()
                                        .gap(px(5.0))
                                        .h(px(24.0))
                                        .px(px(9.0))
                                        .rounded(px(6.0))
                                        .cursor_pointer()
                                        .text_xs()
                                        .bg(if on {
                                            Palette::accent_soft()
                                        } else {
                                            rgba(0x00000000)
                                        })
                                        .when(!on, |d| d.hover(|s| s.bg(Palette::hover_bg())))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.set_active_actionable_subfilter(sub_key);
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .font_weight(if on {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::MEDIUM
                                                })
                                                .text_color(if on {
                                                    Palette::accent_text()
                                                } else {
                                                    Palette::muted()
                                                })
                                                .child(sub_lbl),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(if on {
                                                    Palette::accent_text()
                                                } else {
                                                    Palette::muted()
                                                })
                                                .child(format!("{sub_cnt}")),
                                        )
                                })),
                        )
                        .when(is_multi_codec_view, |bar| {
                            bar.child(
                                div()
                                    .id("qp-mc-include-decided")
                                    .pl(px(10.0))
                                    .border_l_1()
                                    .border_color(Palette::border())
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.queue_ui.multi_codec_include_decided =
                                            !this.queue_ui.multi_codec_include_decided;
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .w(px(30.0))
                                            .h(px(17.0))
                                            .p(px(2.0))
                                            .rounded(px(999.0))
                                            .bg(if include_decided {
                                                Palette::accent()
                                            } else {
                                                Palette::surface_elevated()
                                            })
                                            .border_1()
                                            .border_color(if include_decided {
                                                Palette::accent()
                                            } else {
                                                Palette::border()
                                            })
                                            .flex()
                                            .items_center()
                                            .when(include_decided, |d| d.justify_end())
                                            .when(!include_decided, |d| d.justify_start())
                                            .child(
                                                div()
                                                    .w(px(11.0))
                                                    .h(px(11.0))
                                                    .rounded(px(999.0))
                                                    .bg(gpui::rgb(0xFFFFFF)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(Palette::muted())
                                            .child("Include decided"),
                                    ),
                            )
                        }),
                )
            })
            // Page Body (Live Telemetry + Selection Bar + Fixed-Header Queue Table)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .gap(px(6.0))
                    .pb(px(6.0))

            // 4. Compact One-Liner Live Telemetry + Expandable Details/Charts
            .when(!running_now_jobs.is_empty(), |el| {
                el.child(self.render_live_telemetry_card(
                    &running_now_jobs,
                    active_prog.as_ref(),
                    &all_queued,
                    cx,
                ))
            })
            .when(cross_tab_wait_active, |el| {
                let primary_blocker = blocking_encodes.first().cloned();
                let extra_blockers = blocking_encodes.len().saturating_sub(1);
                let banner_headline = if let Some(ref blk) = primary_blocker {
                    let pct_suffix = blk
                        .pct
                        .map(|p| format!(" ({p:.0}%)"))
                        .unwrap_or_default();
                    let more_suffix = if extra_blockers > 0 {
                        format!(" (+{extra_blockers} more)")
                    } else {
                        String::new()
                    };
                    format!(
                        "Waiting for {} — {}{}{}",
                        blk.queue_name, blk.file_name, pct_suffix, more_suffix
                    )
                } else if let Some(ref reason) = waiting_reason {
                    reason.clone()
                } else {
                    "Waiting for an encode slot in another tab".to_string()
                };
                let wait_count = waiting_ids.len();
                let slot_summary = format!(
                    "{active_total_slots}/{cur_parallel} parallel slot{} in use · {wait_count} waiting here",
                    if cur_parallel == 1 { "" } else { "s" }
                );
                el.child(
                    div()
                        .id("qp-cross-tab-wait-banner")
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(10.0))
                        .bg(Palette::warn_soft())
                        .border_1()
                        .border_color(Palette::warn().opacity(0.45))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .flex_1()
                                .min_w_0()
                                .child(lucide_icon(IconName::Clock, 14.0, Palette::warn()))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(1.5))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(Palette::text())
                                                .truncate()
                                                .child(banner_headline),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(Palette::muted())
                                                .truncate()
                                                .child(slot_summary),
                                        ),
                                ),
                        )
                        .when_some(primary_blocker, |row, blk| {
                            let target_qid = blk.queue_id.clone();
                            let target_name = blk.queue_name.clone();
                            row.child(
                                div()
                                    .id("qp-jump-blocking-tab")
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .px(px(9.0))
                                    .py(px(4.5))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .flex_shrink_0()
                                    .bg(Palette::surface())
                                    .border_1()
                                    .border_color(Palette::border_strong())
                                    .hover(|s| s.bg(Palette::hover_bg()))
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(Palette::text())
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if target_qid == "__playground__" {
                                            this.transcode.stats_view_active = false;
                                            this.switch_active_tab_mode(
                                                crate::models::TabType::Playground,
                                                cx,
                                            );
                                        } else {
                                            this.select_resource_tab(&target_qid, window, cx);
                                            if !this.transcode.queue_view_active {
                                                this.transcode.queue_view_active = true;
                                                this.ensure_queue_jobs_loaded(&target_qid, true, cx);
                                            }
                                            this.transcode.stats_view_active = false;
                                        }
                                        cx.notify();
                                    }))
                                    .child(format!("Jump to {target_name}"))
                                    .child(lucide_icon(
                                        IconName::ChevronRight,
                                        11.5,
                                        Palette::muted(),
                                    )),
                            )
                        }),
                )
            })
            // 5. Batch Selection Bar
            .when(!checked_removable_ids.is_empty(), |el| {
                let sel_cnt = checked_removable_ids.len();
                let same_err_ids = same_issue_expandable_ids.clone();
                let recov_ids = checked_recoverable_ids.clone();
                let retry_ids = checked_retryable_ids.clone();
                let restart_ids = checked_requeueable_ids.clone();
                let remove_ids = checked_removable_ids.clone();
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(10.0))
                        .px(px(12.0))
                        .py(px(7.0))
                        .rounded(px(10.0))
                        .bg(Palette::accent_soft())
                        .border_1()
                        .border_color(Palette::accent_border())
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::accent_text())
                                .child(format!("{sel_cnt} selected")),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .flex_wrap()
                                .gap(px(6.0))
                                .when(!same_err_ids.is_empty(), |d| {
                                    let cnt = same_err_ids.len();
                                    d.child(
                                        div()
                                            .id("qp-sel-same-err-btn")
                                            .px(px(9.0))
                                            .py(px(4.0))
                                            .rounded(px(6.0))
                                            .cursor_pointer()
                                            .bg(Palette::surface())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .hover(|s| s.bg(Palette::hover_bg()))
                                            .text_xs()
                                            .text_color(Palette::text())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                for id in &same_err_ids {
                                                    this.transcode.queue_checked_ids.insert(id.clone());
                                                }
                                                cx.notify();
                                            }))
                                            .child(format!("Select +{cnt} Same Error")),
                                    )
                                })
                                .when(!recov_ids.is_empty(), |d| {
                                    let cnt = recov_ids.len();
                                    d.child(
                                        div()
                                            .id("qp-batch-resolve-btn")
                                            .px(px(9.0))
                                            .py(px(4.0))
                                            .rounded(px(6.0))
                                            .cursor_pointer()
                                            .bg(Palette::accent())
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::accent_fg())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.open_batch_resolve_modal(
                                                    recov_ids.clone(),
                                                    cx,
                                                );
                                            }))
                                            .child(format!("Batch Resolve ({cnt})…")),
                                    )
                                })
                                .when(!retry_ids.is_empty(), |d| {
                                    let cnt = retry_ids.len();
                                    d.child(
                                        div()
                                            .id("qp-retry-sel-btn")
                                            .px(px(9.0))
                                            .py(px(4.0))
                                            .rounded(px(6.0))
                                            .cursor_pointer()
                                            .bg(Palette::accent())
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Palette::accent_fg())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                match this.backend.retry_jobs(&retry_ids) {
                                                    Ok(n) => {
                                                        for id in &retry_ids {
                                                            this.transcode.queue_checked_ids.remove(id);
                                                        }
                                                        this.set_status(format!(
                                                            "Retried {n} selected job(s)."
                                                        ));
                                                        this.reload_active_queue_data(cx);
                                                    }
                                                    Err(e) => this.set_error(e),
                                                }
                                                cx.notify();
                                            }))
                                            .child(format!("Retry Failed ({cnt})")),
                                    )
                                })
                                .when(!restart_ids.is_empty(), |d| {
                                    let cnt = restart_ids.len();
                                    let qid_r = qid_restart_sel.clone();
                                    d.child(
                                        div()
                                            .id("qp-restart-sel-btn")
                                            .px(px(9.0))
                                            .py(px(4.0))
                                            .rounded(px(6.0))
                                            .cursor_pointer()
                                            .bg(Palette::surface())
                                            .border_1()
                                            .border_color(Palette::border())
                                            .hover(|s| s.bg(Palette::hover_bg()))
                                            .text_xs()
                                            .text_color(Palette::text())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if !qid_r.is_empty() {
                                                    for id in &restart_ids {
                                                        this.transcode.queue_checked_ids.remove(id);
                                                    }
                                                    this.run_enqueue_with_consent(
                                                        &qid_r,
                                                        &restart_ids,
                                                        None,
                                                        cx,
                                                    );
                                                }
                                            }))
                                            .child(format!("Restart ({cnt})")),
                                    )
                                })
                                .child(
                                    div()
                                        .id("qp-remove-sel-btn")
                                        .px(px(9.0))
                                        .py(px(4.0))
                                        .rounded(px(6.0))
                                        .cursor_pointer()
                                        .bg(Palette::danger_soft())
                                        .border_1()
                                        .border_color(Palette::danger())
                                        .text_xs()
                                        .text_color(Palette::danger())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.open_dequeue_jobs_modal(remove_ids.clone(), cx);
                                        }))
                                        .child(format!("Remove {sel_cnt} from Queue…")),
                                )
                                .child(
                                    div()
                                        .id("qp-clear-sel-btn")
                                        .px(px(8.0))
                                        .py(px(4.0))
                                        .rounded(px(6.0))
                                        .cursor_pointer()
                                        .bg(Palette::surface())
                                        .border_1()
                                        .border_color(Palette::border())
                                        .hover(|s| s.bg(Palette::hover_bg()))
                                        .text_xs()
                                        .text_color(Palette::muted())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.transcode.queue_checked_ids.clear();
                                            this.transcode.queue_checked_anchor = None;
                                            cx.notify();
                                        }))
                                        .child("Clear"),
                                ),
                        ),
                )
            })
            // 6. Multiple Codec Grouped View, Empty State, or Queue Table
            .child(if is_multi_codec_view {
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        div()
                            .id("qp-page-vscroll")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.queue_ui.scroll_handle)
                            .pb(px(10.0))
                            .child(self.render_multi_codec_groups(
                                &visible_multi_codec_groups,
                                all_multi_codec_count,
                                include_decided,
                                cx,
                            )),
                    )
                    .child(
                        Scrollbar::new(&self.queue_ui.scroll_handle)
                            .axis(ScrollbarAxis::Vertical),
                    )
                    .into_any_element()
            } else if visible_count == 0 {
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(px(8.0))
                    .p(px(24.0))
                    .rounded(px(12.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Palette::text())
                            .child(if total_queued == 0 {
                                "This tab's Queue is empty"
                            } else {
                                "No queued items match this filter"
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(Palette::muted())
                            .child(if total_queued == 0 {
                                "Select videos in this tab's Video List and click \"Start\" — they enter here and begin processing right away."
                            } else {
                                "Switch filter pills above to inspect other queued items."
                            }),
                    )
                    .when(total_queued == 0, |d| {
                        d.child(
                            div()
                                .id("qp-empty-back-btn")
                                .mt(px(4.0))
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(7.0))
                                .cursor_pointer()
                                .bg(Palette::accent())
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::accent_fg())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.transcode.queue_view_active = false;
                                    cx.notify();
                                }))
                                .child("Browse Videos in This Tab"),
                        )
                    })
                    .into_any_element()
            } else {
                let sel_vis_arc = Arc::new(selectable_visible_ids);
                let all_queued_arc = Arc::clone(&all_queued);
                let waiting_ids_arc = Arc::new(waiting_ids);
                let table_min_w = cols.min_table_width(vis);
                let scheduler_rank_by_id: HashMap<String, usize> = all_queued
                    .iter()
                    .enumerate()
                    .map(|(index, job)| (job.id.clone(), index + 1))
                    .collect();
                let mut virtual_rows = Vec::new();
                if group_by_filename {
                    for (group_idx, (source_key, job_indices)) in
                        group_queue_job_indices_by_source(&visible_jobs)
                            .into_iter()
                            .enumerate()
                    {
                        if job_indices.len() >= 2 {
                            virtual_rows.push(VirtualQueueRow::Group { group_idx, source_key, job_indices });
                        } else if let Some(job_index) = job_indices.first().copied() {
                            virtual_rows.push(VirtualQueueRow::Job(job_index));
                        }
                    }
                } else {
                    virtual_rows.extend((0..visible_jobs.len()).map(VirtualQueueRow::Job));
                }
                let mut virtual_keys = Vec::with_capacity(virtual_rows.len());
                let mut virtual_indices = HashMap::new();
                let mut virtual_row_job_ids = Vec::with_capacity(virtual_rows.len());
                let mut total_est_height = 0.0f32;
                let collapsed_groups = self.queue_ui.collapsed_source_groups_by_tab.get(&qid);
                for (index, item) in virtual_rows.iter().enumerate() {
                    let mut hasher = std::collections::hash_map::DefaultHasher::new();
                    match item {
                        VirtualQueueRow::Group { source_key, job_indices, .. } => {
                            source_key.hash(&mut hasher);
                            if let Some(first_job_ix) = job_indices.first().copied() {
                                virtual_row_job_ids.push(visible_jobs[first_job_ix].id.clone());
                            } else {
                                virtual_row_job_ids.push(String::new());
                            }
                            for job_index in job_indices {
                                let job = &visible_jobs[*job_index];
                                job.id.hash(&mut hasher);
                                virtual_indices.insert(job.id.clone(), index);
                            }
                            let is_collapsed = collapsed_groups
                                .is_some_and(|collapsed| collapsed.contains(source_key));
                            is_collapsed.hash(&mut hasher);
                            total_est_height += if is_collapsed {
                                52.0
                            } else {
                                job_indices.len() as f32 * 54.0 + 1.0
                            };
                        }
                        VirtualQueueRow::Job(job_index) => {
                            let job = &visible_jobs[*job_index];
                            job.id.hash(&mut hasher);
                            virtual_indices.insert(job.id.clone(), index);
                            virtual_row_job_ids.push(job.id.clone());
                            total_est_height += 54.0;
                        }
                    }
                    virtual_keys.push(hasher.finish());
                }
                let list_state = self.queue_ui.virtual_list_state.clone();
                if *self.queue_ui.virtual_list_keys.borrow() != virtual_keys {
                    let prev_top = list_state.logical_scroll_top();
                    let prev_count = self.queue_ui.virtual_list_keys.borrow().len();
                    let anchor_job_id = self
                        .queue_ui
                        .virtual_list_row_job_ids
                        .borrow()
                        .get(prev_top.item_ix)
                        .cloned();
                    let est_row_h = if virtual_rows.is_empty() {
                        54.0
                    } else {
                        (total_est_height / virtual_rows.len() as f32).max(52.0)
                    };
                    let restore_offset = if prev_count > 0
                        && (prev_top.item_ix > 0 || prev_top.offset_in_item > px(0.0))
                    {
                        anchor_job_id
                            .as_deref()
                            .and_then(|id| virtual_indices.get(id).copied())
                            .map(|new_ix| ListOffset {
                                item_ix: new_ix,
                                offset_in_item: if prev_count == virtual_rows.len()
                                    && new_ix == prev_top.item_ix
                                {
                                    prev_top.offset_in_item
                                } else {
                                    px(0.0)
                                },
                            })
                            .or_else(|| {
                                (!virtual_rows.is_empty()).then(|| ListOffset {
                                    item_ix: prev_top.item_ix.min(virtual_rows.len() - 1),
                                    offset_in_item: px(0.0),
                                })
                            })
                    } else {
                        None
                    };
                    let restore_offset = if virtual_rows.is_empty() {
                        None
                    } else {
                        self.queue_ui.pending_tab_scroll.borrow_mut().take()
                            .map(|(mut top, anchor)| {
                                top.item_ix = anchor.as_deref()
                                    .and_then(|id| virtual_indices.get(id).copied())
                                    .unwrap_or_else(|| top.item_ix.min(virtual_rows.len() - 1));
                                top
                            })
                            .or(restore_offset)
                    };
                    list_state.reset_with_uniform_height(virtual_rows.len(), px(est_row_h));
                    if let Some(offset) = restore_offset {
                        list_state.scroll_to(offset);
                    }
                    *self.queue_ui.virtual_list_keys.borrow_mut() = virtual_keys;
                    *self.queue_ui.virtual_list_indices.borrow_mut() = virtual_indices;
                    *self.queue_ui.virtual_list_row_job_ids.borrow_mut() = virtual_row_job_ids;
                }
                let qid_for_rows = qid.clone();
                let ranks = Arc::new(scheduler_rank_by_id);
                let same_counts = Arc::new(same_source_counts.clone());
                let active_source = active_same_video.clone();
                let replaced = Arc::new(replaced_by_source.clone());
                let duplicate_counts = Arc::new(duplicate_content_counts.clone());
                let waiting_positions = Arc::new(waiting_pos_map.clone());
                let error_counts = Arc::new(error_group_counts.clone());
                let next_up_blocker = Arc::clone(&next_up_blocking_tab);
                let rows = Arc::new(virtual_rows);
                let sel_vis_header = Arc::clone(&sel_vis_arc);
                let virtual_rows_list = list(
                    list_state.clone(),
                    cx.processor(move |this, item_ix: usize, _window, cx| {
                        let Some(item) = rows.get(item_ix).cloned() else { return div().into_any_element(); };
                        #[cfg(all(test, feature = "queue-benchmark"))]
                        if let Ok(mut rendered) = large_queue_render_benchmark::RENDERED_QUEUE_IDS
                            .get_or_init(Default::default)
                            .lock()
                        {
                            match &item {
                                VirtualQueueRow::Group { job_indices, .. } => {
                                    rendered.extend(job_indices.iter().filter_map(|index| visible_jobs.get(*index).map(|job| job.id.clone())));
                                }
                                VirtualQueueRow::Job(job_index) => {
                                    if let Some(job) = visible_jobs.get(*job_index) {
                                        rendered.insert(job.id.clone());
                                    }
                                }
                            }
                        }
                        match item {
                            VirtualQueueRow::Group { group_idx, source_key, job_indices } => {
                                let jobs: Vec<JobRecord> = job_indices.iter()
                                    .filter_map(|index| visible_jobs.get(*index).cloned())
                                    .collect();
                                this.render_grouped_source_block(group_idx, &qid_for_rows, source_key, jobs,
                                    tab_is_paused, cols, vis, &ranks, &replaced, &sel_vis_arc,
                                    &waiting_ids_arc, &waiting_positions, next_up_blocker.as_deref(), cx)
                                    .into_any_element()
                            }
                            VirtualQueueRow::Job(job_index) => {
                                let Some(job) = visible_jobs.get(job_index).cloned() else { return div().into_any_element(); };
                                let row_i = ranks.get(&job.id).copied().unwrap_or(1).saturating_sub(1);
                                let src_key = job.source_path.trim();
                                let same_src_cnt = same_counts.get(src_key).copied().unwrap_or(1);
                                let same_src_active = active_source.as_deref().is_some_and(|sp| !src_key.is_empty() && sp == src_key);
                                let replaced_sibling = replaced.get(src_key).filter(|(rid, _)| rid != &job.id).cloned();
                                let dup_cnt = duplicate_counts.get(&job.id).copied().unwrap_or(1);
                                this.render_queue_row(row_i, job, tab_is_paused, cols, vis, same_src_cnt,
                                    same_src_active, dup_cnt, replaced_sibling, &sel_vis_arc, &all_queued_arc,
                                    &waiting_ids_arc, &waiting_positions, &error_counts, next_up_blocker.as_deref(), cx)
                                    .into_any_element()
                            }
                        }
                    }),
                )
                .w_full()
                .flex_1()
                .min_h_0();
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .w_full()
                    .rounded(px(12.0))
                    .bg(Palette::surface())
                    .border_1()
                    .border_color(Palette::border())
                    .overflow_hidden()
                    // Horizontally scrollable wrapper so Fixed Header + Rows stay aligned and Actions is never clipped
                    .child(
                        div()
                            .id("qp-table-hscroll")
                            .flex()
                            .flex_row()
                            .flex_1()
                            .min_h_0()
                            .min_w_0()
                            .w_full()
                            .overflow_x_scroll()
                            .track_scroll(&self.queue_ui.h_scroll_handle)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_shrink_0()
                                    .min_w(px(table_min_w))
                                    .w_full()
                                    .h_full()
                                    .min_h_0()
                                    // Fixed Resizable Table Header
                                    .child(self.render_queue_table_header(
                                        cols,
                                        vis,
                                        sel_vis_header,
                                        all_vis_checked,
                                        some_vis_checked,
                                        cx,
                                    ))
                                    // Vertically Scrollable Rows (header stays fixed above)
                                    .child(virtual_rows_list),
                            ),
                    )
                    .child(
                        Scrollbar::new(&self.queue_ui.h_scroll_handle)
                            .axis(ScrollbarAxis::Horizontal),
                    )
                    .child(
                        Scrollbar::new(&self.queue_ui.virtual_list_state)
                            .axis(ScrollbarAxis::Vertical),
                    )
                    .into_any_element()
            }),
            )
    }

    pub(in crate::ui) fn render_queue_columns_picker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.queue_ui.cols_menu_open;
        let vis = self.queue_ui.visible_cols;
        let col_items: [(&'static str, &'static str, bool); 6] = [
            ("rank", "Row #", vis.rank),
            ("recipe", "Target Recipe", vis.recipe),
            ("source", "Source", vis.source),
            ("compression", "Compression & Output", vis.compression),
            ("bitrate", "Bitrate Δ", vis.bitrate),
            ("status", "Status", vis.status),
        ];
        div()
            .relative()
            .child(
                div()
                    .id("qp-cols-btn")
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .h(px(30.0))
                    .px(px(7.0))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .bg(if open {
                        Palette::accent_soft()
                    } else {
                        Palette::surface_elevated()
                    })
                    .border_1()
                    .border_color(if open {
                        Palette::accent_border()
                    } else {
                        Palette::border()
                    })
                    .hover(|s| s.bg(Palette::hover_bg()))
                    .text_xs()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.queue_ui.cols_menu_open = !this.queue_ui.cols_menu_open;
                        this.queue_ui.priority_menu_open = false;
                        this.queue_ui.more_menu_open = false;
                        this.queue_ui.open_menu_job_id = None;
                        cx.notify();
                    }))
                    .child(lucide_icon(
                        IconName::Columns2,
                        13.0,
                        if open {
                            Palette::accent_text()
                        } else {
                            Palette::text()
                        },
                    ))
                    .child(lucide_icon(
                        if open {
                            IconName::ChevronUp
                        } else {
                            IconName::ChevronDown
                        },
                        10.5,
                        Palette::muted(),
                    )),
            )
            .when(open, |el| {
                el.child(
                    deferred(
                        dropdown_menu_surface(210.0)
                            .absolute()
                            .top(px(34.0))
                            .right_0()
                            .child(
                                div()
                                    .px(px(6.0))
                                    .pt(px(2.0))
                                    .pb(px(3.0))
                                    .text_size(px(10.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::muted())
                                    .child("QUEUE COLUMNS"),
                            )
                            .children(col_items.into_iter().map(|(key, lbl, checked)| {
                                div()
                                    .id(SharedString::from(format!("qp-col-vis-{key}")))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px(px(8.0))
                                    .py(px(5.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(Palette::text())
                                    .hover(|s| s.bg(Palette::hover_bg()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        match key {
                                            "rank" => {
                                                this.queue_ui.visible_cols.rank =
                                                    !this.queue_ui.visible_cols.rank
                                            }
                                            "recipe" => {
                                                this.queue_ui.visible_cols.recipe =
                                                    !this.queue_ui.visible_cols.recipe
                                            }
                                            "source" => {
                                                this.queue_ui.visible_cols.source =
                                                    !this.queue_ui.visible_cols.source
                                            }
                                            "compression" => {
                                                this.queue_ui.visible_cols.compression =
                                                    !this.queue_ui.visible_cols.compression
                                            }
                                            "bitrate" => {
                                                this.queue_ui.visible_cols.bitrate =
                                                    !this.queue_ui.visible_cols.bitrate
                                            }
                                            "status" => {
                                                this.queue_ui.visible_cols.status =
                                                    !this.queue_ui.visible_cols.status
                                            }
                                            _ => {}
                                        }
                                        this.persist_queue_page_prefs();
                                        cx.notify();
                                    }))
                                    .child(lbl)
                                    .child(
                                        div()
                                            .w(px(14.0))
                                            .h(px(14.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .rounded(px(4.0))
                                            .border_1()
                                            .border_color(if checked {
                                                Palette::accent()
                                            } else {
                                                Palette::border_strong()
                                            })
                                            .bg(if checked {
                                                Palette::accent()
                                            } else {
                                                Palette::surface()
                                            })
                                            .when(checked, |d| {
                                                d.child(lucide_icon(
                                                    IconName::Check,
                                                    10.0,
                                                    Palette::accent_fg(),
                                                ))
                                            }),
                                    )
                            }))
                            .child(div().my(px(3.0)).h(px(1.0)).w_full().bg(Palette::border()))
                            .child(
                                div()
                                    .id("qp-reset-col-widths-btn")
                                    .px(px(8.0))
                                    .py(px(5.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(Palette::muted())
                                    .hover(|s| {
                                        s.bg(Palette::hover_bg()).text_color(Palette::text())
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.queue_ui.col_widths = QueuePageColWidths::default();
                                        this.queue_ui.cols_menu_open = false;
                                        this.persist_queue_page_prefs();
                                        cx.notify();
                                    }))
                                    .child("Reset Column Widths"),
                            ),
                    )
                    .with_priority(2),
                )
            })
    }

    pub(in crate::ui) fn render_queue_perf_dropdown(
        &self,
        cur_parallel: usize,
        current: ProcessPriority,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let open = self.queue_ui.priority_menu_open;
        let opts = [
            ProcessPriority::Background,
            ProcessPriority::BelowNormal,
            ProcessPriority::Normal,
        ];
        let mut parallel_opts: Vec<usize> = vec![1, 2, 3, 4, 6, 8];
        if !parallel_opts.contains(&cur_parallel) {
            parallel_opts.push(cur_parallel);
            parallel_opts.sort_unstable();
        }
        let trigger_parallel_label = format!("{cur_parallel} parallel");
        div()
            .relative()
            .child(
                div()
                    .id("qp-perf-btn")
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .h(px(30.0))
                    .px(px(9.0))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .bg(if open {
                        Palette::accent_soft()
                    } else {
                        Palette::surface_elevated()
                    })
                    .border_1()
                    .border_color(if open {
                        Palette::accent_border()
                    } else {
                        Palette::border()
                    })
                    .hover(|s| s.bg(Palette::hover_bg()))
                    .text_xs()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.queue_ui.priority_menu_open = !this.queue_ui.priority_menu_open;
                        this.queue_ui.cols_menu_open = false;
                        this.queue_ui.more_menu_open = false;
                        this.queue_ui.open_menu_job_id = None;
                        cx.notify();
                    }))
                    .child(lucide_icon(
                        IconName::SlidersHorizontal,
                        12.5,
                        if open {
                            Palette::accent_text()
                        } else {
                            Palette::muted()
                        },
                    ))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if open {
                                Palette::accent_text()
                            } else {
                                Palette::text()
                            })
                            .child(trigger_parallel_label),
                    )
                    .child(div().text_color(Palette::muted()).opacity(0.6).child("·"))
                    .child(
                        div()
                            .text_color(if open {
                                Palette::accent_text()
                            } else {
                                Palette::muted()
                            })
                            .child(priority_short_label(current)),
                    )
                    .child(lucide_icon(
                        if open {
                            IconName::ChevronUp
                        } else {
                            IconName::ChevronDown
                        },
                        11.0,
                        Palette::muted(),
                    )),
            )
            .when(open, |el| {
                el.child(
                    deferred(
                        dropdown_menu_surface(236.0)
                            .absolute()
                            .top(px(34.0))
                            .right_0()
                            .child(
                                div()
                                    .px(px(6.0))
                                    .pt(px(2.0))
                                    .text_size(px(10.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::muted())
                                    .child("PARALLEL ENCODES"),
                            )
                            .child(
                                div()
                                    .px(px(6.0))
                                    .pb(px(3.0))
                                    .text_size(px(10.5))
                                    .text_color(Palette::muted())
                                    .opacity(0.85)
                                    .child("Each encode uses multiple CPU cores"),
                            )
                            .children(parallel_opts.into_iter().map(|count| {
                                let active = count == cur_parallel;
                                let lbl = if count == 1 {
                                    "1 parallel (Default)".to_string()
                                } else {
                                    format!("{count} in parallel")
                                };
                                div()
                                    .id(SharedString::from(format!("qp-par-opt-{count}")))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px(px(8.0))
                                    .py(px(5.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .text_xs()
                                    .bg(if active {
                                        Palette::accent_soft()
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .text_color(if active {
                                        Palette::accent_text()
                                    } else {
                                        Palette::text()
                                    })
                                    .when(!active, |b| b.hover(|s| s.bg(Palette::hover_bg())))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.queue_ui.priority_menu_open = false;
                                        if count == cur_parallel {
                                            cx.notify();
                                            return;
                                        }
                                        match this.backend.set_parallel_encode_limit(count) {
                                            Ok(_) => {
                                                this.reload_meta_only(cx);
                                            }
                                            Err(err) => this.set_error(err),
                                        }
                                        cx.notify();
                                    }))
                                    .child(lbl)
                                    .when(active, |b| {
                                        b.child(lucide_icon(
                                            IconName::Check,
                                            11.0,
                                            Palette::accent_text(),
                                        ))
                                    })
                            }))
                            .child(div().my(px(3.0)).h(px(1.0)).w_full().bg(Palette::border()))
                            .child(
                                div()
                                    .px(px(6.0))
                                    .pt(px(2.0))
                                    .pb(px(2.0))
                                    .text_size(px(10.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::muted())
                                    .child("CPU PRIORITY"),
                            )
                            .children(opts.into_iter().map(|prio| {
                                let active = prio == current;
                                let lbl = priority_label(prio);
                                div()
                                    .id(SharedString::from(format!("qp-prio-{lbl}")))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px(px(8.0))
                                    .py(px(5.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .text_xs()
                                    .bg(if active {
                                        Palette::accent_soft()
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .text_color(if active {
                                        Palette::accent_text()
                                    } else {
                                        Palette::text()
                                    })
                                    .when(!active, |b| b.hover(|s| s.bg(Palette::hover_bg())))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.queue_ui.priority_menu_open = false;
                                        if let Some(mut tab) = this.active_tab().cloned() {
                                            tab.priority = prio;
                                            match this.backend.update_queue_tab(&tab) {
                                                Ok(_) => {
                                                    this.invalidate_pending_tab_update(Some(&tab.id));
                                                    this.reload_meta_only(cx);
                                                }
                                                Err(e) => this.set_error(e),
                                            }
                                        }
                                        cx.notify();
                                    }))
                                    .child(lbl)
                                    .when(active, |b| {
                                        b.child(lucide_icon(
                                            IconName::Check,
                                            11.0,
                                            Palette::accent_text(),
                                        ))
                                    })
                            })),
                    )
                    .with_priority(2),
                )
            })
    }

    pub(in crate::ui) fn render_queue_more_menu(
        &self,
        finished_all_ids: Vec<String>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let open = self.queue_ui.more_menu_open;
        let cnt = finished_all_ids.len();
        let bar_color = if open {
            Palette::accent_text()
        } else {
            Palette::text()
        };
        div()
            .relative()
            .child(
                div()
                    .id("qp-more-btn")
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(3.0))
                    .w(px(30.0))
                    .h(px(30.0))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .bg(if open {
                        Palette::accent_soft()
                    } else {
                        Palette::surface_elevated()
                    })
                    .border_1()
                    .border_color(if open {
                        Palette::accent_border()
                    } else {
                        Palette::border()
                    })
                    .hover(|s| s.bg(Palette::hover_bg()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.queue_ui.more_menu_open = !this.queue_ui.more_menu_open;
                        this.queue_ui.cols_menu_open = false;
                        this.queue_ui.priority_menu_open = false;
                        this.queue_ui.open_menu_job_id = None;
                        cx.notify();
                    }))
                    .child(div().w(px(13.0)).h(px(1.5)).rounded_full().bg(bar_color))
                    .child(div().w(px(13.0)).h(px(1.5)).rounded_full().bg(bar_color))
                    .child(div().w(px(13.0)).h(px(1.5)).rounded_full().bg(bar_color)),
            )
            .when(open, |el| {
                el.child(
                    deferred(
                        dropdown_menu_surface(224.0)
                            .absolute()
                            .top(px(34.0))
                            .right_0()
                            .child(
                                div()
                                    .id("qp-clear-finished-btn")
                                    .px(px(8.0))
                                    .py(px(6.0))
                                    .rounded(px(6.0))
                                    .text_xs()
                                    .text_color(if cnt > 0 {
                                        Palette::text()
                                    } else {
                                        Palette::muted()
                                    })
                                    .when(cnt == 0, |d| d.opacity(0.45))
                                    .when(cnt > 0, |d| {
                                        let ids = finished_all_ids.clone();
                                        d.cursor_pointer()
                                            .hover(|s| s.bg(Palette::hover_bg()))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                            this.queue_ui.more_menu_open = false;
                                            this.dequeue_and_keep_files(ids.clone(), cx);
                                            cx.notify();
                                        }))
                                    })
                                    .child(format!("Clear Finished ({cnt})")),
                            )
                            .child(div().my(px(3.0)).h(px(1.0)).w_full().bg(Palette::border()))
                            .child(
                                div()
                                    .px(px(6.0))
                                    .pt(px(2.0))
                                    .pb(px(2.0))
                                    .text_size(px(10.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Palette::muted())
                                    .child("TOOLBOX"),
                            )
                            .child(
                                div()
                                    .id("qp-recover-leaked-outputs-btn")
                                    .px(px(8.0))
                                    .py(px(6.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(Palette::text())
                                    .hover(|s| s.bg(Palette::hover_bg()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.queue_ui.more_menu_open = false;
                                        let qid = this.active_queue_id();
                                        match this.backend.reassociate_orphaned_outputs(&qid) {
                                            Ok(res) => {
                                                if res.recovered_count > 0 {
                                                    let plural = if res.recovered_count == 1 { "" } else { "s" };
                                                    this.set_status(format!(
                                                        "Recovered {} leaked output{} ({}) back into the Queue.",
                                                        res.recovered_count,
                                                        plural,
                                                        crate::ui::app_shell::format_bytes_pub(res.total_bytes),
                                                    ));
                                                    this.reload_active_queue_data(cx);
                                                } else {
                                                    let plural = if res.scanned_count == 1 { "" } else { "s" };
                                                    this.set_status(format!(
                                                        "No leaked encoded outputs found (scanned {} listed item{}).",
                                                        res.scanned_count,
                                                        plural,
                                                    ));
                                                }
                                            }
                                            Err(e) => this.set_error(e),
                                        }
                                        cx.notify();
                                    }))
                                    .child("Recover Leaked Outputs"),
                            )
                            .child(
                                div()
                                    .id("qp-clean-empty-folders-btn")
                                    .px(px(8.0))
                                    .py(px(6.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(Palette::text())
                                    .hover(|s| s.bg(Palette::hover_bg()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.queue_ui.more_menu_open = false;
                                        let qid = this.active_queue_id();
                                        match this.backend.clean_empty_output_folders(&qid) {
                                            Ok(res) => {
                                                if res.removed_count > 0 {
                                                    let plural = if res.removed_count == 1 { "" } else { "s" };
                                                    this.set_status(format!(
                                                        "Removed {} empty output folder{}.",
                                                        res.removed_count,
                                                        plural,
                                                    ));
                                                } else {
                                                    this.set_status("No empty output folders found for this tab.");
                                                }
                                            }
                                            Err(e) => this.set_error(e),
                                        }
                                        cx.notify();
                                    }))
                                    .child("Clean Empty Output Folders"),
                            ),
                    )
                    .with_priority(2),
                )
            })
    }

}
