use super::helpers::*;
use super::state::*;
use super::MediaShackApp;
use crate::db::JobRowSummary;
use gpui_kit::*;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

impl MediaShackApp {
    pub(super) fn invalidate_replaced_posters(&mut self, qid: &str, rows: &[JobRowSummary]) {
        let Some(old) = self.tab_rows_cache.get(qid) else { return };
        if self.preview.poster_error_by_source.is_empty() && self.preview.poster_cache_paths.is_empty() {
            return;
        }
        let previous_by_id: std::collections::HashMap<_, _> = old.iter()
            .filter(|row| self.preview.poster_error_by_source.contains_key(&row.source_path)
                || self.preview.poster_cache_paths.contains_key(&row.source_path))
            .map(|row| (row.id.as_str(), row))
            .collect();
        let old_sources: HashSet<&str> = old.iter().map(|r| r.source_path.as_str()).collect();
        let mut saw_new_source = false;
        for row in rows {
            if let Some(prev) = previous_by_id.get(row.id.as_str()) {
                if row.source_path != prev.source_path
                    || row.input_bytes != prev.input_bytes
                    || row.duration_secs != prev.duration_secs
                    || row.is_replaced != prev.is_replaced
                {
                    self.preview.poster_error_by_source.remove(&row.source_path);
                    self.preview.poster_retry_after.remove(&row.source_path);
                    if let Some(old_path) = self.preview.poster_cache_paths.remove(&row.source_path)
                    {
                        self.backend.evict_decoded_poster_path(&old_path);
                    }
                    self.preview.poster_warmed_tabs.remove(qid);
                    if self.preview.preview_job_id.as_deref() == Some(row.id.as_str()) {
                        self.preview.preview_job_id = None;
                    }
                }
            } else if !row.source_path.is_empty()
                && !row.source_path.starts_with("mock://")
                && !old_sources.contains(row.source_path.as_str())
                && !self.preview.poster_cache_paths.contains_key(&row.source_path)
            {
                saw_new_source = true;
            }
        }
        if saw_new_source {
            self.preview.poster_warmed_tabs.remove(qid);
        }
    }

    pub(in crate::ui) fn ensure_posters_warmed_for_active_tab(&mut self, cx: &mut Context<Self>) {
        if !self.settings.bg_task_policy.previews_enabled || self.settings.bg_task_policy.previews_paused {
            return;
        }
        if !self.transcode.show_preview_col && self.transcode.view_display_mode != ViewDisplayMode::Gallery {
            return;
        }
        let qid = self.active_queue_id();
        let active_rows_arc = self.active_rows().cloned();
        let active_already_warmed = !qid.is_empty() && self.preview.poster_warmed_tabs.contains(&qid);

        let other_tabs: Vec<(String, bool)> = self
            .meta
            .as_ref()
            .map(|m| {
                m.queues
                    .iter()
                    .filter(|t| {
                        t.id != qid
                            && !self.preview.poster_warmed_tabs.contains(&t.id)
                            // Avoid silently loading large unvisited tabs (e.g. 100k stress tabs)
                            // from SQLite into RAM during background poster prewarming.
                            && (self.tab_rows_cache.contains_key(&t.id)
                                || m.tab_job_summaries
                                    .get(&t.id)
                                    .map(|s| s.total_count <= 5_000)
                                    .unwrap_or(true))
                    })
                    .map(|t| (t.id.clone(), self.tab_rows_cache.contains_key(&t.id)))
                    .collect()
            })
            .unwrap_or_default();

        // Collect already-known poster paths on the active tab that are not yet decoded in RAM
        // (e.g. after switching back to a previously disk-warmed tab).
        let active_undecoded_paths: Vec<std::path::PathBuf> = if let Some(ref rows_arc) = active_rows_arc {
            let max_predecode = crate::backend_ext::DECODED_POSTER_CACHE_MAX_ENTRIES;
            let mut paths = Vec::new();
            let mut seen = HashSet::new();
            let ordered_iter: Vec<&JobRowSummary> = if self.filter.cached_filtered_indices.len() <= 5_000
                && !self.filter.cached_filtered_indices.is_empty()
            {
                self.filter
                    .cached_filtered_indices
                    .iter()
                    .filter_map(|&ix| rows_arc.get(ix))
                    .take(max_predecode)
                    .collect()
            } else {
                rows_arc.iter().take(max_predecode).collect()
            };
            for row in ordered_iter {
                if let Some(path) = self.preview.poster_cache_paths.get(&row.source_path) {
                    if !self.backend.is_poster_decoded(path) && seen.insert(path.clone()) {
                        paths.push(path.clone());
                        if paths.len() >= max_predecode {
                            break;
                        }
                    }
                }
            }
            paths
        } else {
            Vec::new()
        };

        if (active_rows_arc.is_none() || active_already_warmed)
            && other_tabs.is_empty()
            && active_undecoded_paths.is_empty()
        {
            return;
        }
        if self.preview.poster_bg_loading_active
            && self.preview.poster_prewarm_active_qid.as_deref() == Some(qid.as_str())
        {
            return;
        }

        let preload_gen = self.preview.poster_tab_preload_gen.wrapping_add(1);
        self.preview.poster_tab_preload_gen = preload_gen;
        self.preview.poster_bg_loading_active = true;
        self.preview.poster_prewarm_active_qid = (!qid.is_empty()).then(|| qid.clone());
        self.preview.poster_warm_total = 0;
        self.preview.poster_warm_done = 0;

        let active_priority_indices: Vec<usize> = if active_rows_arc.is_some()
            && !active_already_warmed
            && self.filter.cached_filtered_indices.len() <= 5_000
        {
            self.filter.cached_filtered_indices.clone()
        } else {
            Vec::new()
        };
        let cached_keys: HashSet<String> = self.preview.poster_cache_paths.keys().cloned().collect();
        let backend = self.backend.clone();

        cx.spawn(async move |this, cx| {
            let max_predecode = crate::backend_ext::DECODED_POSTER_CACHE_MAX_ENTRIES;
            let mut active_predecoded = 0usize;

            // Gently pre-decode any already-cached poster paths for the active tab first so
            // scrolling immediately paints decoded RenderImages without waiting for on-paint decode.
            if !active_undecoded_paths.is_empty() {
                for chunk in active_undecoded_paths.chunks(8) {
                    let still_current = this
                        .update(cx, |app, _| {
                            app.preview.poster_tab_preload_gen == preload_gen
                                && app.settings.bg_task_policy.previews_enabled
                                && !app.settings.bg_task_policy.previews_paused
                        })
                        .unwrap_or(false);
                    if !still_current {
                        return;
                    }
                    let paths_chunk: Vec<std::path::PathBuf> = chunk.to_vec();
                    let b = backend.clone();
                    let decoded_cnt = cx
                        .background_executor()
                        .spawn(async move {
                            let mut n = 0usize;
                            for p in paths_chunk {
                                if b.predecode_poster_path(&p) {
                                    n += 1;
                                }
                            }
                            n
                        })
                        .await;
                    active_predecoded = active_predecoded.saturating_add(decoded_cnt);
                    if active_predecoded >= max_predecode {
                        break;
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(12))
                        .await;
                }
            }

            let mut tab_queue: Vec<(String, Option<Arc<Vec<JobRowSummary>>>)> = Vec::new();
            if !qid.is_empty() && !active_already_warmed {
                if let Some(rows_arc) = active_rows_arc {
                    tab_queue.push((qid.clone(), Some(rows_arc)));
                }
            }
            for (other_qid, _) in other_tabs {
                tab_queue.push((other_qid, None));
            }

            for (tab_id, preloaded_rows) in tab_queue {
                let is_active_tab = tab_id == qid;
                let rows_opt = match preloaded_rows {
                    Some(r) => Some(r),
                    None => {
                        let cached_or_need_load = this
                            .update(cx, |app, _| {
                                if app.preview.poster_tab_preload_gen != preload_gen {
                                    return Err(());
                                }
                                Ok(app.tab_rows_cache.get(&tab_id).cloned())
                            })
                            .unwrap_or(Err(()));
                        let Ok(maybe_r) = cached_or_need_load else {
                            return;
                        };
                        match maybe_r {
                            Some(r) => Some(r),
                            None => {
                                let b = backend.clone();
                                let tid = tab_id.clone();
                                let loaded = cx
                                    .background_executor()
                                    .spawn(async move { b.load_tab_rows(&tid) })
                                    .await;
                                let Ok(rows) = loaded else {
                                    continue;
                                };
                                let stored = this
                                    .update(cx, |app, _| {
                                        if app.preview.poster_tab_preload_gen != preload_gen {
                                            return None;
                                        }
                                        let arc_rows = Arc::new(rows);
                                        Some(
                                            app.tab_rows_cache
                                                .entry(tab_id.clone())
                                                .or_insert_with(|| arc_rows)
                                                .clone(),
                                        )
                                    })
                                    .ok()
                                    .flatten();
                                if stored.is_none() {
                                    return;
                                }
                                stored
                            }
                        }
                    }
                };

                let Some(rows_arc) = rows_opt else {
                    continue;
                };
                let priority_ix = if is_active_tab {
                    active_priority_indices.clone()
                } else {
                    Vec::new()
                };
                let cached_snapshot = cached_keys.clone();
                let candidates = cx
                    .background_executor()
                    .spawn(async move {
                        if priority_ix.is_empty() {
                            collect_uncached_poster_candidates(rows_arc.iter(), &cached_snapshot)
                        } else {
                            collect_uncached_poster_candidates(
                                priority_ix
                                    .iter()
                                    .filter_map(|&ix| rows_arc.get(ix))
                                    .chain(rows_arc.iter()),
                                &cached_snapshot,
                            )
                        }
                    })
                    .await;

                if !candidates.is_empty() {
                    let keep_going = this
                        .update(cx, |app, cx| {
                            if app.preview.poster_tab_preload_gen != preload_gen {
                                return false;
                            }
                            app.preview.poster_warm_total =
                                app.preview.poster_warm_total.saturating_add(candidates.len());
                            cx.notify();
                            true
                        })
                        .unwrap_or(false);
                    if !keep_going {
                        return;
                    }
                }

                if candidates.is_empty() {
                    let _ = this.update(cx, |app, _| {
                        if app.preview.poster_tab_preload_gen == preload_gen {
                            app.preview.poster_warmed_tabs.insert(tab_id.clone());
                        }
                    });
                    continue;
                }

                // Phase 1: Fast disk-cache hydration across the tab in chunks of 128.
                let mut missing: Vec<(String, Option<f64>)> = Vec::new();
                for chunk in candidates.chunks(128) {
                    let batch: Vec<(String, Option<f64>)> = chunk.to_vec();
                    let b = backend.clone();
                    let checked: Vec<(String, Option<f64>, Option<std::path::PathBuf>)> = cx
                        .background_executor()
                        .spawn(async move {
                            batch
                                .into_iter()
                                .map(|(src, dur)| {
                                    let p = b.cached_poster_path(&src);
                                    (src, dur, p)
                                })
                                .collect()
                        })
                        .await;
                    let mut chunk_missing = Vec::new();
                    let mut chunk_hits: Vec<(String, std::path::PathBuf)> = Vec::new();
                    for (src, dur, p) in checked {
                        if let Some(path) = p {
                            chunk_hits.push((src, path));
                        } else {
                            chunk_missing.push((src, dur));
                        }
                    }
                    missing.extend(chunk_missing);
                    let hits_count = chunk_hits.len();
                    let paths_to_predecode: Vec<std::path::PathBuf> = if is_active_tab
                        && active_predecoded < max_predecode
                    {
                        let remaining = max_predecode.saturating_sub(active_predecoded);
                        chunk_hits
                            .iter()
                            .take(remaining)
                            .map(|(_, path)| path.clone())
                            .collect()
                    } else {
                        Vec::new()
                    };
                    let keep_going = this
                        .update(cx, |app, cx| {
                            if app.preview.poster_tab_preload_gen != preload_gen {
                                return false;
                            }
                            for (src, path) in chunk_hits {
                                app.preview.poster_retry_after.remove(&src);
                                app.preview.poster_error_by_source.remove(&src);
                                app.preview.poster_cache_paths.insert(src, path);
                            }
                            app.preview.poster_warm_done = app.preview.poster_warm_done.saturating_add(hits_count);
                            if hits_count > 0 {
                                cx.notify();
                            }
                            true
                        })
                        .unwrap_or(false);
                    if !keep_going {
                        return;
                    }

                    // Pre-decode disk-cache hits for the active tab off the UI thread in small
                    // paced sub-chunks so scrolling renders decoded thumbnails immediately.
                    if !paths_to_predecode.is_empty() {
                        for sub in paths_to_predecode.chunks(8) {
                            let still_current = this
                                .update(cx, |app, _| {
                                    app.preview.poster_tab_preload_gen == preload_gen
                                        && app.settings.bg_task_policy.previews_enabled
                                        && !app.settings.bg_task_policy.previews_paused
                                })
                                .unwrap_or(false);
                            if !still_current {
                                return;
                            }
                            let sub_paths: Vec<std::path::PathBuf> = sub.to_vec();
                            let b = backend.clone();
                            let decoded_cnt = cx
                                .background_executor()
                                .spawn(async move {
                                    let mut n = 0usize;
                                    for p in sub_paths {
                                        if b.predecode_poster_path(&p) {
                                            n += 1;
                                        }
                                    }
                                    n
                                })
                                .await;
                            active_predecoded = active_predecoded.saturating_add(decoded_cnt);
                            cx.background_executor()
                                .timer(Duration::from_millis(12))
                                .await;
                        }
                    }
                }

                // Phase 2: Parallel background FFmpeg extraction for uncached posters in batches of 4.
                for chunk in missing.chunks(4) {
                    let candidates_chunk: Vec<(String, Option<f64>)> = chunk.to_vec();
                    let to_run: Option<Vec<(String, Option<f64>)>> = this
                        .update(cx, |app, _| {
                            if app.preview.poster_tab_preload_gen != preload_gen {
                                return None;
                            }
                            let now = std::time::Instant::now();
                            let mut run_batch = Vec::new();
                            let mut skipped = 0usize;
                            for (src, dur) in candidates_chunk {
                                if app.preview.poster_cache_paths.contains_key(&src)
                                    || app.preview.poster_inflight_keys.contains(&src)
                                {
                                    skipped += 1;
                                    continue;
                                }
                                if !poster_attempt_allowed(&src, &app.preview.poster_error_by_source, &app.preview.poster_retry_after, now) {
                                    skipped += 1;
                                    continue;
                                }
                                app.preview.poster_inflight_keys.insert(src.clone());
                                run_batch.push((src, dur));
                            }
                            if skipped > 0 {
                                app.preview.poster_warm_done = app.preview.poster_warm_done.saturating_add(skipped);
                            }
                            Some(run_batch)
                        })
                        .ok()
                        .flatten();

                    let Some(batch) = to_run else {
                        return;
                    };
                    if batch.is_empty() {
                        continue;
                    }
                    let b = backend.clone();
                    let should_predecode = is_active_tab && active_predecoded < max_predecode;
                    let (results, decoded_cnt): (Vec<(String, Result<std::path::PathBuf, String>)>, usize) = cx
                        .background_executor()
                        .spawn(async move {
                            let res = warm_poster_batch_parallel(&b, batch);
                            let mut decoded = 0usize;
                            if should_predecode {
                                for (_, path_res) in &res {
                                    if let Ok(path) = path_res {
                                        if b.predecode_poster_path(path) {
                                            decoded += 1;
                                        }
                                    }
                                }
                            }
                            (res, decoded)
                        })
                        .await;
                    active_predecoded = active_predecoded.saturating_add(decoded_cnt);
                    let keep_going = this
                        .update(cx, |app, cx| {
                            let retry_until =
                                std::time::Instant::now() + std::time::Duration::from_secs(5);
                            let mut any_failed = false;
                            let count = results.len();
                            for (src, path) in results {
                                app.preview.poster_inflight_keys.remove(&src);
                                match path {
                                    Ok(p) => {
                                        app.preview.poster_retry_after.remove(&src);
                                        app.preview.poster_error_by_source.remove(&src);
                                        app.preview.poster_cache_paths.insert(src, p);
                                    }
                                    Err(err) => {
                                        // One delayed retry. Subsequent attempts require explicit user action.
                                        if app.preview.poster_error_by_source.insert(src.clone(), err).is_none() {
                                            app.preview.poster_retry_after.insert(src, retry_until);
                                        } else {
                                            app.preview.poster_retry_after.remove(&src);
                                        }
                                        any_failed = true;
                                    }
                                }
                            }
                            app.preview.poster_warm_done = app.preview.poster_warm_done.saturating_add(count);
                            app.record_bg_task_run("previews");
                            let policy_active = app.settings.bg_task_policy.previews_enabled
                                && !app.settings.bg_task_policy.previews_paused;
                            let still_current = policy_active
                                && app.preview.poster_tab_preload_gen == preload_gen;
                            if still_current && any_failed && app.active_queue_id() == tab_id {
                                app.schedule_poster_retry_wakeup(cx);
                            }
                            cx.notify();
                            still_current
                        })
                        .unwrap_or(false);
                    if !keep_going {
                        return;
                    }
                }

                {
                    let _ = this.update(cx, |app, _| {
                        if app.preview.poster_tab_preload_gen == preload_gen {
                            app.preview.poster_warmed_tabs.insert(tab_id.clone());
                        }
                    });
                }
            }

            let _ = this.update(cx, |app, cx| {
                if app.preview.poster_tab_preload_gen == preload_gen {
                    app.preview.poster_bg_loading_active = false;
                    app.preview.poster_prewarm_active_qid = None;
                    if app.preview.poster_inflight_keys.is_empty() {
                        app.preview.poster_warm_total = 0;
                        app.preview.poster_warm_done = 0;
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Prioritize visible-range poster warming after a brief 250ms scroll settle
    /// so scrolling stays smooth while jumping ahead of the background full-tab pass.
    pub(in crate::ui) fn schedule_posters_debounced(
        &mut self,
        visible_range: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) {
        if !self.transcode.show_preview_col && self.transcode.view_display_mode != ViewDisplayMode::Gallery {
            return;
        }
        if visible_range == self.preview.poster_last_visible_range {
            return;
        }
        self.preview.poster_last_visible_range = visible_range.clone();
        let gen = self.preview.poster_scroll_debounce_gen.wrapping_add(1);
        self.preview.poster_scroll_debounce_gen = gen;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.preview.poster_scroll_debounce_gen == gen
                {
                    app.schedule_posters_for_filtered_range(visible_range.clone(), cx);
                }
            });
        })
        .detach();
    }

    /// Schedule background poster warming for the visible filtered range plus a bounded look-ahead.
    /// Performs all disk cache checks and FFmpeg extraction off the UI thread, deduplicates
    /// in-flight requests by poster source key, tracks progress for the status bar, and retries
    /// transient failures after a short backoff instead of permanently caching `None`.
    pub(in crate::ui) fn schedule_posters_for_filtered_range(
        &mut self,
        visible_range: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) {
        if !self.transcode.show_preview_col && self.transcode.view_display_mode != ViewDisplayMode::Gallery {
            return;
        }
        let qid = self.active_queue_id();
        let total = self.filter.cached_filtered_indices.len();
        if qid.is_empty() || total == 0 {
            return;
        }
        self.preview.poster_last_visible_range = visible_range.clone();
        let cache_only = !self.settings.bg_task_policy.previews_enabled
            || self.settings.bg_task_policy.previews_paused;
        let start = visible_range.start.saturating_sub(if cache_only { 0 } else { 8 });
        let end = visible_range.end.saturating_add(if cache_only { 0 } else { 24 }).min(total);
        if start >= end {
            return;
        }
        let Some(rows) = self.active_rows().cloned() else {
            return;
        };
        let now = std::time::Instant::now();
        let mut to_warm: Vec<(String, Option<f64>)> = Vec::new();
        let mut to_predecode: Vec<std::path::PathBuf> = Vec::new();
        for &ix in &self.filter.cached_filtered_indices[start..end] {
            let Some(job) = rows.get(ix) else { continue };
            if job.source_path.is_empty() || job.source_path.starts_with("mock://") {
                continue;
            }
            if let Some(cached_path) = self.preview.poster_cache_paths.get(&job.source_path) {
                if !self.backend.is_poster_decoded(cached_path) && to_predecode.len() < 48 {
                    to_predecode.push(cached_path.clone());
                }
                continue;
            }
            if self.preview.poster_inflight_keys.contains(&job.source_path) {
                continue;
            }
            if !cache_only {
                if !poster_attempt_allowed(&job.source_path, &self.preview.poster_error_by_source, &self.preview.poster_retry_after, now) {
                    continue;
                }
                self.preview.poster_inflight_keys.insert(job.source_path.clone());
            }
            to_warm.push((job.source_path.clone(), job.duration_secs));
            if to_warm.len() >= 48 {
                break;
            }
        }
        // Re-populate decoded RenderImages for visible/look-ahead rows that were evicted from
        // the bounded LRU cache on very large tabs.
        if !to_predecode.is_empty() {
            let backend = self.backend.clone();
            let qid_predecode = qid.clone();
            cx.spawn(async move |this, cx| {
                let any_decoded = cx
                    .background_executor()
                    .spawn(async move {
                        let mut decoded = false;
                        for path in to_predecode {
                            if backend.predecode_poster_path(&path) {
                                decoded = true;
                            }
                        }
                        decoded
                    })
                    .await;
                if any_decoded {
                    let _ = this.update(cx, |app, cx| {
                        if app.active_queue_id() == qid_predecode {
                            cx.notify();
                        }
                    });
                }
            })
            .detach();
        }
        if to_warm.is_empty() {
            self.schedule_poster_retry_wakeup(cx);
            return;
        }
        if cache_only {
            // Hydrate just the viewport. A miss is not an error and never starts FFmpeg.
            let backend = self.backend.clone();
            let generation = self.preview.poster_scroll_debounce_gen;
            cx.spawn(async move |this, cx| {
                let hits: Vec<_> = cx.background_executor().spawn(async move {
                    to_warm.into_iter().filter_map(|(src, _)| {
                        backend.cached_poster_path(&src).map(|path| {
                            backend.predecode_poster_path(&path);
                            (src, path)
                        })
                    }).collect()
                }).await;
                let _ = this.update(cx, |app, cx| {
                    if app.active_queue_id() != qid || app.preview.poster_scroll_debounce_gen != generation || hits.is_empty() {
                        return;
                    }
                    for (src, path) in hits {
                        app.preview.poster_retry_after.remove(&src);
                        app.preview.poster_error_by_source.remove(&src);
                        app.preview.poster_cache_paths.insert(src, path);
                    }
                    cx.notify();
                });
            }).detach();
            return;
        }
        self.schedule_poster_retry_wakeup(cx);
        if self.preview.poster_inflight_keys.len() == to_warm.len() {
            self.preview.poster_warm_total = to_warm.len();
            self.preview.poster_warm_done = 0;
        } else {
            self.preview.poster_warm_total = self.preview.poster_warm_total.saturating_add(to_warm.len());
        }
        cx.notify();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            for chunk in to_warm.chunks(4) {
                let batch: Vec<(String, Option<f64>)> = chunk.to_vec();
                let b = backend.clone();
                let results: Vec<(String, Result<std::path::PathBuf, String>)> = cx
                    .background_executor()
                    .spawn(async move {
                        let res = warm_poster_batch_parallel(&b, batch);
                        for (_, path_res) in &res {
                            if let Ok(path) = path_res {
                                b.predecode_poster_path(path);
                            }
                        }
                        res
                    })
                    .await;
                let keep_going = this
                    .update(cx, |app, cx| {
                        let retry_until =
                            std::time::Instant::now() + std::time::Duration::from_secs(5);
                        let mut any_failed = false;
                        let count = results.len();
                        for (src, path) in results {
                            app.preview.poster_inflight_keys.remove(&src);
                            match path {
                                Ok(p) => {
                                    app.preview.poster_retry_after.remove(&src);
                                    app.preview.poster_error_by_source.remove(&src);
                                    app.preview.poster_cache_paths.insert(src, p);
                                }
                                Err(err) => {
                                    // One delayed retry. Subsequent attempts require explicit user action.
                                    if app.preview.poster_error_by_source.insert(src.clone(), err).is_none() {
                                        app.preview.poster_retry_after.insert(src, retry_until);
                                    } else {
                                        app.preview.poster_retry_after.remove(&src);
                                    }
                                    any_failed = true;
                                }
                            }
                        }
                        app.preview.poster_warm_done = app.preview.poster_warm_done.saturating_add(count);
                        app.record_bg_task_run("previews");
                        if app.preview.poster_inflight_keys.is_empty() {
                            app.preview.poster_warm_total = 0;
                            app.preview.poster_warm_done = 0;
                        }
                        let policy_active = app.settings.bg_task_policy.previews_enabled
                            && !app.settings.bg_task_policy.previews_paused;
                        let same_tab = policy_active && app.active_queue_id() == qid;
                        if same_tab && any_failed {
                            app.schedule_poster_retry_wakeup(cx);
                        }
                        cx.notify();
                        same_tab
                    })
                    .unwrap_or(false);
                if !keep_going {
                    let _ = this.update(cx, |app, _| {
                        for (src, _) in &to_warm {
                            app.preview.poster_inflight_keys.remove(src);
                        }
                        if app.preview.poster_inflight_keys.is_empty() {
                            app.preview.poster_warm_total = 0;
                            app.preview.poster_warm_done = 0;
                        }
                        app.preview.poster_retry_wake_at = None;
                        app.preview.poster_retry_wake_gen = app.preview.poster_retry_wake_gen.wrapping_add(1);
                    });
                    break;
                }
            }
        })
        .detach();
    }

    /// Schedules a single deduplicated wake-up timer for the earliest outstanding retry deadline
    /// among currently visible rows so an idle gallery automatically retries after a transient failure.
    pub(in crate::ui) fn schedule_poster_retry_wakeup(&mut self, cx: &mut Context<Self>) {
        if !self.settings.bg_task_policy.previews_enabled
            || self.settings.bg_task_policy.previews_paused
        {
            return;
        }
        if !self.transcode.show_preview_col && self.transcode.view_display_mode != ViewDisplayMode::Gallery {
            return;
        }
        let qid = self.active_queue_id();
        let total = self.filter.cached_filtered_indices.len();
        if qid.is_empty() || total == 0 || self.preview.poster_retry_after.is_empty() {
            return;
        }
        let Some(rows) = self.active_rows() else {
            return;
        };
        let vis_start = self.preview.poster_last_visible_range.start.min(total);
        let vis_end = self.preview.poster_last_visible_range.end.min(total);
        if vis_start >= vis_end {
            return;
        }
        let visible_paths = self.filter.cached_filtered_indices[vis_start..vis_end]
            .iter()
            .filter_map(|&ix| rows.get(ix).map(|j| j.source_path.as_str()));
        let Some(earliest) = earliest_visible_poster_retry_deadline(
            visible_paths,
            &self.preview.poster_cache_paths,
            &self.preview.poster_inflight_keys,
            &self.preview.poster_retry_after,
        ) else {
            return;
        };
        if let Some(scheduled) = self.preview.poster_retry_wake_at {
            if scheduled <= earliest {
                return;
            }
        }
        self.preview.poster_retry_wake_at = Some(earliest);
        let wake_gen = self.preview.poster_retry_wake_gen.wrapping_add(1);
        self.preview.poster_retry_wake_gen = wake_gen;
        let delay = earliest
            .saturating_duration_since(std::time::Instant::now())
            .saturating_add(std::time::Duration::from_millis(25));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |app, cx| {
                if app.preview.poster_retry_wake_gen != wake_gen
                    || app.active_queue_id() != qid
                    || !app.settings.bg_task_policy.previews_enabled
                    || app.settings.bg_task_policy.previews_paused
                {
                    return;
                }
                app.preview.poster_retry_wake_at = None;
                let range = app.preview.poster_last_visible_range.clone();
                app.schedule_posters_for_filtered_range(range, cx);
            });
        })
        .detach();
    }

}
