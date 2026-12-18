use crate::backend::UiMetaSnapshot;
use crate::models::QueueTab;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
struct PendingTabSave {
    seq: u64,
    tab: QueueTab,
    debounce_until: Option<Instant>,
}

#[derive(Debug)]
pub(in crate::ui) enum TabWriteOutcome {
    Saved(QueueTab),
    SkippedStale,
    Error(String),
}

/// Serializes all Queue Setup mutations (async background saves, debounced slider edits,
/// synchronous pre-enqueue flushes, and synchronous preset/profile applications) so stale
/// background writes can never overwrite newer edits or snap the UI back on 120ms polls.
pub(in crate::ui) struct TabSetupSync {
    next_seq: u64,
    latest_seq_by_queue: Arc<Mutex<HashMap<String, u64>>>,
    write_lock: Arc<Mutex<()>>,
    pending_by_queue: HashMap<String, PendingTabSave>,
    in_flight_by_queue: HashMap<String, (u64, QueueTab)>,
    writer_active: bool,
}

impl Default for TabSetupSync {
    fn default() -> Self {
        Self::new()
    }
}

impl TabSetupSync {
    pub(in crate::ui) fn new() -> Self {
        Self {
            next_seq: 0,
            latest_seq_by_queue: Arc::new(Mutex::new(HashMap::new())),
            write_lock: Arc::new(Mutex::new(())),
            pending_by_queue: HashMap::new(),
            in_flight_by_queue: HashMap::new(),
            writer_active: false,
        }
    }

    pub(in crate::ui) fn write_lock(&self) -> Arc<Mutex<()>> {
        self.write_lock.clone()
    }

    pub(in crate::ui) fn latest_seq_map(&self) -> Arc<Mutex<HashMap<String, u64>>> {
        self.latest_seq_by_queue.clone()
    }

    pub(in crate::ui) fn is_writer_active(&self) -> bool {
        self.writer_active
    }

    pub(in crate::ui) fn set_writer_active(&mut self, active: bool) {
        self.writer_active = active;
    }

    pub(in crate::ui) fn current_seq(&self) -> u64 {
        self.next_seq
    }

    pub(in crate::ui) fn has_pending(&self) -> bool {
        !self.pending_by_queue.is_empty()
    }

    pub(in crate::ui) fn has_unsynced(&self, queue_id: &str) -> bool {
        self.pending_by_queue.contains_key(queue_id)
            || self.in_flight_by_queue.contains_key(queue_id)
    }

    pub(in crate::ui) fn update_tab_type(&mut self, queue_id: &str, mode: crate::models::TabType) {
        if let Some(entry) = self.pending_by_queue.get_mut(queue_id) {
            entry.tab.tab_type = mode;
        }
        if let Some((_, tab)) = self.in_flight_by_queue.get_mut(queue_id) {
            tab.tab_type = mode;
        }
    }

    fn bump_seq(&mut self, queue_id: &str) -> u64 {
        self.next_seq = self.next_seq.wrapping_add(1).max(1);
        let seq = self.next_seq;
        if let Ok(mut map) = self.latest_seq_by_queue.lock() {
            map.insert(queue_id.to_string(), seq);
        }
        seq
    }

    fn latest_seq(&self, queue_id: &str) -> u64 {
        self.latest_seq_by_queue
            .lock()
            .ok()
            .and_then(|map| map.get(queue_id).copied())
            .unwrap_or(0)
    }

    /// Enqueues a QueueTab save for background persistence.
    pub(in crate::ui) fn enqueue(&mut self, tab: QueueTab, debounce_until: Option<Instant>) -> u64 {
        let qid = tab.id.clone();
        let seq = self.bump_seq(&qid);
        self.pending_by_queue.insert(
            qid,
            PendingTabSave {
                seq,
                tab,
                debounce_until,
            },
        );
        seq
    }

    /// Clears debounce deadlines (e.g. when switching tabs so the previous tab persists immediately).
    pub(in crate::ui) fn clear_all_debounces(&mut self) {
        for entry in self.pending_by_queue.values_mut() {
            entry.debounce_until = None;
        }
    }

    /// Returns the shortest remaining debounce delay if no pending entry is ready yet.
    /// If `hold_queue_id` is `Some(qid)` (e.g. while dragging the CRF slider on `qid`),
    /// debounced entries for that queue wait until dragging stops.
    pub(in crate::ui) fn next_wait_duration(
        &self,
        now: Instant,
        hold_queue_id: Option<&str>,
    ) -> Option<Duration> {
        let mut min_wait: Option<Duration> = None;
        for (qid, entry) in &self.pending_by_queue {
            let held = hold_queue_id == Some(qid.as_str()) && entry.debounce_until.is_some();
            if held {
                let d = Duration::from_millis(60);
                min_wait = Some(min_wait.map_or(d, |cur| cur.min(d)));
                continue;
            }
            match entry
                .debounce_until
                .and_then(|u| u.checked_duration_since(now))
                .filter(|d| !d.is_zero())
            {
                None => return None, // At least one entry is ready immediately.
                Some(d) => {
                    min_wait = Some(min_wait.map_or(d, |cur| cur.min(d)));
                }
            }
        }
        min_wait
    }

    /// Pops one ready pending save and marks it as in-flight so 120ms polls keep overlaying it
    /// until the SQLite write completes.
    pub(in crate::ui) fn take_next_ready(
        &mut self,
        now: Instant,
        hold_queue_id: Option<&str>,
    ) -> Option<(String, u64, QueueTab)> {
        let ready_qid = self
            .pending_by_queue
            .iter()
            .filter(|(qid, entry)| {
                let held = hold_queue_id == Some(qid.as_str()) && entry.debounce_until.is_some();
                !held && entry.debounce_until.is_none_or(|u| now >= u)
            })
            .min_by_key(|(_, entry)| entry.seq)
            .map(|(qid, _)| qid.clone())?;
        let entry = self.pending_by_queue.remove(&ready_qid)?;
        self.in_flight_by_queue
            .insert(ready_qid.clone(), (entry.seq, entry.tab.clone()));
        Some((ready_qid, entry.seq, entry.tab))
    }

    /// Executes a background SQLite write while holding `write_lock`, skipping the write
    /// completely if a newer edit or synchronous write has superseded `seq`.
    pub(in crate::ui) fn execute_guarded_bg_write(
        write_lock: &Arc<Mutex<()>>,
        latest_seq_map: &Arc<Mutex<HashMap<String, u64>>>,
        queue_id: &str,
        seq: u64,
        write_fn: impl FnOnce() -> Result<QueueTab, String>,
    ) -> TabWriteOutcome {
        let _guard = write_lock.lock().unwrap_or_else(|e| e.into_inner());
        let is_latest = latest_seq_map
            .lock()
            .ok()
            .and_then(|m| m.get(queue_id).copied())
            .is_some_and(|latest| latest == seq);
        if !is_latest {
            return TabWriteOutcome::SkippedStale;
        }
        match write_fn() {
            Ok(saved) => TabWriteOutcome::Saved(saved),
            Err(err) => TabWriteOutcome::Error(err),
        }
    }

    /// Finishes an in-flight background write on the UI thread.
    /// Returns `Some(saved)` if `saved` is still the authoritative state for `queue_id`.
    pub(in crate::ui) fn finish_in_flight(
        &mut self,
        queue_id: &str,
        seq: u64,
        outcome: TabWriteOutcome,
    ) -> Result<Option<QueueTab>, String> {
        if self
            .in_flight_by_queue
            .get(queue_id)
            .is_some_and(|(in_seq, _)| *in_seq == seq)
        {
            self.in_flight_by_queue.remove(queue_id);
        }
        let is_latest = self.latest_seq(queue_id) == seq;
        match outcome {
            TabWriteOutcome::Saved(saved) => {
                if is_latest {
                    Ok(Some(saved))
                } else {
                    Ok(None)
                }
            }
            TabWriteOutcome::SkippedStale => Ok(None),
            TabWriteOutcome::Error(err) => {
                if is_latest {
                    Err(err)
                } else {
                    Ok(None)
                }
            }
        }
    }

    /// Runs a synchronous SQLite queue-tab write (preset apply, profile apply, or sync flush)
    /// under `write_lock`, bumping the queue's sequence number first so any in-flight or queued
    /// background write for `queue_id` cannot overwrite the synchronous result.
    pub(in crate::ui) fn run_sync_write<T>(
        &mut self,
        queue_id: &str,
        write_fn: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        let write_lock = self.write_lock.clone();
        let _guard = write_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.bump_seq(queue_id);
        self.pending_by_queue.remove(queue_id);
        self.in_flight_by_queue.remove(queue_id);
        write_fn()
    }

    /// Returns all pending (or in-flight) tabs matching `queue_id` (or all if `None`) that
    /// should be synchronously flushed before starting/enqueueing jobs.
    pub(in crate::ui) fn tabs_needing_flush(&self, queue_id: Option<&str>) -> Vec<QueueTab> {
        let mut out: HashMap<String, QueueTab> = HashMap::new();
        for (qid, (_, tab)) in &self.in_flight_by_queue {
            if queue_id.is_none_or(|target| target == qid) {
                out.insert(qid.clone(), tab.clone());
            }
        }
        for (qid, entry) in &self.pending_by_queue {
            if queue_id.is_none_or(|target| target == qid) {
                out.insert(qid.clone(), entry.tab.clone());
            }
        }
        out.into_values().collect()
    }

    /// Overlays all pending and in-flight local QueueTab states onto a fresh `UiMetaSnapshot`
    /// so background 120ms polls never revert optimistic UI edits.
    pub(in crate::ui) fn reconcile_meta(&self, meta: &mut UiMetaSnapshot) {
        for (qid, (_, in_flight_tab)) in &self.in_flight_by_queue {
            if let Some(tab) = meta.queues.iter_mut().find(|q| q.id == *qid) {
                let mode = tab.tab_type;
                *tab = in_flight_tab.clone();
                tab.tab_type = mode;
            }
        }
        for (qid, pending) in &self.pending_by_queue {
            if let Some(tab) = meta.queues.iter_mut().find(|q| q.id == *qid) {
                let mode = tab.tab_type;
                *tab = pending.tab.clone();
                tab.tab_type = mode;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{
        CleanupPolicy, EncodeRecipe, ErrorPolicy, OutputConfig, ProcessPriority, TabType,
        ToolStatus, VideoCodec,
    };

    fn sample_tab(id: &str, crf: u32, codec: VideoCodec) -> QueueTab {
        let mut recipe = EncodeRecipe::archive_balanced_default();
        recipe.crf = crf;
        recipe.codec = codec;
        QueueTab {
            id: id.to_string(),
            name: format!("Queue {id}"),
            tab_order: 0,
            tab_type: TabType::Encode,
            profile_id: None,
            profile_name: None,
            recipe,
            priority: ProcessPriority::default(),
            recursive_import: false,
            destination_root: None,
            output_config: OutputConfig::default(),
            keep_awake: false,
            error_policy: ErrorPolicy::default(),
            min_savings_enabled: false,
            min_savings_pct: 0.0,
            min_savings_mb: 0.0,
            cleanup_policy: CleanupPolicy::default(),
            full_decode_verify: false,
            is_running: false,
            is_paused: false,
            pause_after_current: false,
            waiting_reason: None,
        }
    }

    fn sample_meta(queues: Vec<QueueTab>) -> UiMetaSnapshot {
        UiMetaSnapshot {
            active_queue_id: queues.first().map(|q| q.id.clone()).unwrap_or_default(),
            queues,
            tab_job_summaries: HashMap::new(),
            tab_meta: HashMap::new(),
            job_decisions: HashMap::new(),
            protected_sources: Vec::new(),
            tab_dedupe_groups: HashMap::new(),
            profiles: Vec::new(),
            named_presets: Vec::new(),
            volumes: Vec::new(),
            tools: ToolStatus {
                discovered: false,
                capabilities: None,
                error: None,
                repair_hint: None,
            },
            active_progress: None,
            active_progresses: Vec::new(),
            suspended_job_ids: Vec::new(),
            active_speed_history: Vec::new(),
            power_assertion_active: false,
            parallel_encode_limit: 1,
            auto_retry_interrupted_jobs: false,
            auto_resume_queue_on_launch: false,
            jobs_revision: 0,
        }
    }

    #[test]
    fn stale_bg_write_is_skipped_after_sync_preset_write() {
        let mut sync = TabSetupSync::new();
        let tab_a = sample_tab("q1", 28, VideoCodec::Hevc);
        let seq_a = sync.enqueue(tab_a, None);
        let (qid, popped_seq, popped_tab) = sync.take_next_ready(Instant::now(), None).unwrap();
        assert_eq!(qid, "q1");
        assert_eq!(popped_seq, seq_a);
        assert!(sync.has_unsynced("q1"), "in-flight edit must still count as unsynced");

        // Before the background worker acquires write_lock, user applies a preset synchronously.
        let lock = sync.write_lock();
        let seq_map = sync.latest_seq_map();
        let preset_applied = sync.run_sync_write("q1", || Ok(sample_tab("q1", 22, VideoCodec::Av1)));
        assert_eq!(preset_applied.unwrap().recipe.crf, 22);

        // Now the stale background write runs: it MUST be skipped without touching SQLite.
        let mut sqlite_called = false;
        let outcome = TabSetupSync::execute_guarded_bg_write(&lock, &seq_map, &qid, popped_seq, || {
            sqlite_called = true;
            Ok(popped_tab)
        });
        assert!(!sqlite_called, "stale background write must never execute");
        assert!(matches!(outcome, TabWriteOutcome::SkippedStale));
        assert!(sync.finish_in_flight("q1", popped_seq, outcome).unwrap().is_none());
        assert!(!sync.has_unsynced("q1"));
    }

    #[test]
    fn reconcile_meta_preserves_in_flight_and_multi_tab_edits() {
        let mut sync = TabSetupSync::new();
        let q1_edit = sample_tab("q1", 19, VideoCodec::Av1);
        let q2_edit = sample_tab("q2", 26, VideoCodec::Hevc);
        let seq1 = sync.enqueue(q1_edit.clone(), None);
        let _seq2 = sync.enqueue(q2_edit.clone(), None);

        // Move q1 to in-flight while q2 stays pending.
        let (qid, popped_seq, _) = sync.take_next_ready(Instant::now(), None).unwrap();
        assert_eq!(qid, "q1");
        assert_eq!(popped_seq, seq1);

        let mut meta = sample_meta(vec![
            sample_tab("q1", 24, VideoCodec::Hevc),
            sample_tab("q2", 24, VideoCodec::Hevc),
        ]);
        meta.queues[0].tab_type = TabType::Organize;

        sync.reconcile_meta(&mut meta);
        assert_eq!(meta.queues[0].recipe.crf, 19);
        assert_eq!(meta.queues[0].recipe.codec, VideoCodec::Av1);
        assert_eq!(meta.queues[0].tab_type, TabType::Organize, "tab_type must be preserved");
        assert_eq!(meta.queues[1].recipe.crf, 26);

        // Newer edit on q1 overrides in-flight q1 in reconcile_meta.
        let q1_newer = sample_tab("q1", 17, VideoCodec::Av1);
        sync.enqueue(q1_newer, None);
        sync.reconcile_meta(&mut meta);
        assert_eq!(meta.queues[0].recipe.crf, 17);
    }

    #[test]
    fn debounced_entry_waits_while_slider_held_but_other_tab_runs() {
        let mut sync = TabSetupSync::new();
        let now = Instant::now();
        sync.enqueue(sample_tab("q1", 20, VideoCodec::Hevc), Some(now));
        sync.enqueue(sample_tab("q2", 25, VideoCodec::Av1), None);

        // Holding q1 (slider dragging) still allows q2 to flush immediately.
        assert_eq!(sync.next_wait_duration(now, Some("q1")), None);
        let (qid, _, _) = sync.take_next_ready(now, Some("q1")).unwrap();
        assert_eq!(qid, "q2");

        // Now only q1 remains and it's held.
        assert!(sync.next_wait_duration(now, Some("q1")).is_some());
        assert!(sync.take_next_ready(now, Some("q1")).is_none());

        // Once slider drag ends, q1 is ready immediately.
        assert_eq!(sync.next_wait_duration(now, None), None);
        let (qid, _, _) = sync.take_next_ready(now, None).unwrap();
        assert_eq!(qid, "q1");
    }
}
