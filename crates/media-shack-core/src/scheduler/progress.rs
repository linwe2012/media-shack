use super::Scheduler;
use crate::models::*;
use crate::platform::disk_space_for_path;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

impl Scheduler {
    pub fn active_progress_snapshot(&self) -> (Option<JobProgressEvent>, Vec<JobProgressEvent>) {
        let mut all: Vec<JobProgressEvent> = self
            .active_progresses
            .lock()
            .map(|m| m.values().cloned().collect())
            .unwrap_or_default();
        all.sort_by(|a, b| a.job_id.cmp(&b.job_id));
        let primary = self
            .active_progress
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .or_else(|| all.first().cloned());
        (primary, all)
    }


    pub fn build_morning_summary(&self, queue_id: &str) -> Result<MorningSummary, String> {
        let jobs = self.db.list_jobs_for_queue(queue_id)?;
        Ok(self.build_morning_summary_from_jobs(queue_id, &jobs))
    }

    pub fn build_morning_summary_from_jobs(
        &self,
        queue_id: &str,
        jobs: &[JobRecord],
    ) -> MorningSummary {
        let mut s = MorningSummary {
            queue_id: queue_id.to_string(),
            completed_count: 0,
            failed_count: 0,
            needs_attention_count: 0,
            below_savings_count: 0,
            canceled_count: 0,
            interrupted_count: 0,
            total_input_bytes: 0,
            total_output_bytes: 0,
            trashed_count: 0,
            kept_count: 0,
            cleanup_failed_count: 0,
            cleanup_uncertain_count: 0,
            recoverable_bytes_by_volume: HashMap::new(),
        };

        for j in jobs {
            if j.queue_id != queue_id {
                continue;
            }
            match j.status {
                JobStatus::Completed => {
                    s.completed_count += 1;
                    s.total_input_bytes += j.input_bytes;
                    s.total_output_bytes += j.output_bytes.unwrap_or(0);
                    match j.cleanup_outcome {
                        CleanupOutcome::Trashed => s.trashed_count += 1,
                        CleanupOutcome::Failed => s.cleanup_failed_count += 1,
                        CleanupOutcome::Uncertain => s.cleanup_uncertain_count += 1,
                        _ => {
                            s.kept_count += 1;
                            if let Some(ref fp) = j.source_fingerprint {
                                *s.recoverable_bytes_by_volume
                                    .entry(fp.volume_id.clone())
                                    .or_insert(0) += j.input_bytes;
                            }
                        }
                    }
                }
                JobStatus::Failed => s.failed_count += 1,
                JobStatus::NeedsAttention => s.needs_attention_count += 1,
                JobStatus::BelowSavingsTarget => s.below_savings_count += 1,
                JobStatus::Canceled => s.canceled_count += 1,
                JobStatus::Interrupted => s.interrupted_count += 1,
                _ => {}
            }
        }
        s
    }

    pub fn collect_volume_infos(
        &self,
        queues: &[QueueTab],
        jobs: &[JobRecord],
    ) -> Vec<VolumeSpaceInfo> {
        const VOLUME_INFO_TTL: std::time::Duration = std::time::Duration::from_secs(60);

        let mut candidate_paths: HashSet<PathBuf> = HashSet::new();
        let mut covered_queues: HashSet<&str> = HashSet::new();
        for q in queues {
            if let Some(ref dr) = q.destination_root {
                if !dr.starts_with("mock://") {
                    candidate_paths.insert(PathBuf::from(dr));
                    covered_queues.insert(q.id.as_str());
                }
            }
        }
        // Sample at most one representative destination directory per queue that lacks an explicit destination_root,
        // avoiding hundreds of redundant statfs/stat syscalls across subfolders on the same volume.
        for j in jobs {
            if covered_queues.contains(j.queue_id.as_str()) {
                continue;
            }
            if j.source_path.starts_with("mock://") || j.destination_path.starts_with("mock://") {
                continue;
            }
            if let Some(p) = Path::new(&j.destination_path).parent() {
                if !p.as_os_str().is_empty() {
                    candidate_paths.insert(p.to_path_buf());
                    covered_queues.insert(j.queue_id.as_str());
                }
            }
        }

        let mut cache_key: Vec<String> = candidate_paths
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();
        cache_key.sort();

        let blocked = self
            .blocked_volumes
            .lock()
            .ok()
            .map(|b| b.clone())
            .unwrap_or_default();

        if let Ok(guard) = self.volume_info_cache.lock() {
            if let Some((cached_at, ref key, ref cached_vols)) = *guard {
                if cached_at.elapsed() < VOLUME_INFO_TTL && *key == cache_key {
                    let mut out = cached_vols.clone();
                    for v in &mut out {
                        v.blocked_reason = blocked.get(&v.volume_id).cloned();
                    }
                    return out;
                }
            }
        }

        let mut seen: HashMap<String, VolumeSpaceInfo> = HashMap::new();
        let reserves: HashMap<String, u64> = self
            .db
            .list_volume_reserves()
            .unwrap_or_default()
            .into_iter()
            .map(|(vid, _, rb)| (vid, rb))
            .collect();

        for p in candidate_paths {
            if let Ok(vs) = disk_space_for_path(&p) {
                let res = reserves.get(&vs.volume_id).copied().unwrap_or(0);
                let blk = blocked.get(&vs.volume_id).cloned();
                seen.entry(vs.volume_id.clone()).or_insert(VolumeSpaceInfo {
                    volume_id: vs.volume_id,
                    mount_point: vs.mount_point,
                    free_bytes: vs.free_bytes,
                    total_bytes: vs.total_bytes,
                    reserve_bytes: res,
                    blocked_reason: blk,
                });
            }
        }

        let result: Vec<VolumeSpaceInfo> = seen.into_values().collect();
        if let Ok(mut guard) = self.volume_info_cache.lock() {
            *guard = Some((std::time::Instant::now(), cache_key, result.clone()));
        }
        result
    }

    pub fn build_snapshot(&self) -> Result<AppSnapshot, String> {
        let t_total = std::time::Instant::now();
        const SNAPSHOT_JOB_PAGE_THRESHOLD: usize = 500;
        const SNAPSHOT_JOB_INITIAL_PAGE: usize = 200;
        const SNAPSHOT_DEDUPE_INITIAL_PAGE: usize = 50;

        let queues = self.db.list_queues()?;
        let mut active_queue_id: String =
            self.db.get_setting("active_queue_id")?.unwrap_or_default();
        if !queues.iter().any(|q| q.id == active_queue_id) {
            if let Some(first) = queues.first() {
                active_queue_id = first.id.clone();
                let _ = self.db.set_setting("active_queue_id", &active_queue_id);
            }
        }

        let t_summaries = std::time::Instant::now();
        let tab_job_summaries = self.cached_tab_job_summaries()?;
        let summaries_ms = t_summaries.elapsed().as_secs_f64() * 1000.0;
        let active_total_jobs = tab_job_summaries
            .get(&active_queue_id)
            .map(|s| s.total_count)
            .unwrap_or(0);
        let jobs_paged = active_total_jobs > SNAPSHOT_JOB_PAGE_THRESHOLD;
        let t_jobs = std::time::Instant::now();
        let mut jobs = if jobs_paged {
            let (mut page_items, _, _) = self.db.list_jobs_for_queue_page(
                &active_queue_id,
                "position",
                false,
                None,
                0,
                SNAPSHOT_JOB_INITIAL_PAGE,
            )?;
            let mut seen_ids: std::collections::HashSet<String> =
                page_items.iter().map(|j| j.id.clone()).collect();
            for qj in self
                .db
                .list_queued_jobs_for_queue_bounded(&active_queue_id, SNAPSHOT_JOB_INITIAL_PAGE)?
            {
                if seen_ids.insert(qj.id.clone()) {
                    page_items.push(qj);
                }
            }
            page_items
        } else {
            self.db.list_jobs_for_queue(&active_queue_id)?
        };
        let jobs_ms = t_jobs.elapsed().as_secs_f64() * 1000.0;
        let active_encoding_jobs = self.db.list_active_encoding_jobs().unwrap_or_default();
        for aj in active_encoding_jobs {
            if aj.queue_id != active_queue_id && !jobs.iter().any(|j| j.id == aj.id) {
                jobs.push(aj);
            }
        }
        let profiles = self.db.list_profiles()?;
        let named_presets = self.db.list_named_presets()?;
        let tools = self
            .tool_status
            .lock()
            .map(|t| t.clone())
            .unwrap_or(ToolStatus {
                discovered: false,
                capabilities: None,
                error: None,
                repair_hint: None,
            });
        let t_volumes = std::time::Instant::now();
        let volumes = self.collect_volume_infos(&queues, &jobs);
        let volumes_ms = t_volumes.elapsed().as_secs_f64() * 1000.0;
        let morning_summary = self.build_morning_summary_from_jobs(&active_queue_id, &jobs);
        let (active_progress, active_progresses) = self.active_progress_snapshot();
        let parallel_encode_limit = self.get_parallel_encode_limit();
        let (auto_retry_interrupted_jobs, auto_resume_queue_on_launch) =
            self.get_queue_recovery_settings();
        let active_speed_history = self.active_speed_history_snapshot();
        let sample_preview = self
            .previews
            .sample_state
            .lock()
            .ok()
            .and_then(|g| g.clone());
        let live_preview = self.previews.live_info.lock().ok().and_then(|g| g.clone());
        let power_assertion_active = self
            .power_assertion
            .lock()
            .map(|p| p.is_some())
            .unwrap_or(false);
        let scheduler_busy_reason = self.busy_reason.lock().ok().and_then(|b| b.clone());

        let repair_sessions = self.db.list_repair_sessions()?;
        let tab_meta: HashMap<String, TabWorkspaceMeta> =
            self.db.get_workspace_json("ws_tab_meta")?;
        let job_decisions: HashMap<String, String> =
            self.db.get_workspace_json("ws_job_decisions")?;
        let protected_sources: Vec<String> = self.db.get_workspace_json("ws_protected_sources")?;
        let active_is_organize = queues
            .iter()
            .find(|q| q.id == active_queue_id)
            .map(|q| q.tab_type == TabType::Organize)
            .unwrap_or(false);
        let mut tab_dedupe_groups: HashMap<String, Vec<TabDedupeGroup>> = HashMap::new();
        let mut dedupe_group_count: usize = 0;
        let mut dedupe_recommended_count: usize = 0;
        let mut dedupe_recommended_bytes: u64 = 0;
        let t_dedupe = std::time::Instant::now();
        if active_is_organize {
            let mut all_dedupe: HashMap<String, Vec<TabDedupeGroup>> =
                self.db.get_workspace_json("ws_tab_dedupe_groups")?;
            if let Some(mut active_groups) = all_dedupe.remove(&active_queue_id) {
                dedupe_group_count = active_groups.len();
                for g in &active_groups {
                    if g.match_type.starts_with("Exact") {
                        for it in &g.items {
                            if it.role == "trash" && !it.trashed {
                                dedupe_recommended_count += 1;
                                dedupe_recommended_bytes += it.input_bytes;
                            }
                        }
                    }
                }
                if active_groups.len() > SNAPSHOT_DEDUPE_INITIAL_PAGE {
                    active_groups.truncate(SNAPSHOT_DEDUPE_INITIAL_PAGE);
                }
                tab_dedupe_groups.insert(active_queue_id.clone(), active_groups);
            }
        }
        let dedupe_ms = t_dedupe.elapsed().as_secs_f64() * 1000.0;
        let tab_repair_items: HashMap<String, TabRepairItemState> =
            self.db.get_workspace_json("ws_tab_repair_items")?;
        let hash_cache_stats = self.db.get_hash_cache_stats().unwrap_or_default();
        let ui_filters: serde_json::Value = self.db.get_workspace_json("ws_ui_filters")?;
        #[cfg(debug_assertions)]
        if std::env::var_os("MEDIA_SHACK_PERF_LOG").is_some() {
            let total_ms = t_total.elapsed().as_secs_f64() * 1000.0;
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(std::env::temp_dir().join("media-shack-perf.log"))
            {
                use std::io::Write;
                let _ = writeln!(
                    f,
                    "[perf] build_snapshot active={} total_jobs={} sent_jobs={} paged={} dedupe_groups={} | summaries={:.1}ms jobs={:.1}ms volumes={:.1}ms dedupe={:.1}ms total={:.1}ms",
                    active_queue_id,
                    active_total_jobs,
                    jobs.len(),
                    jobs_paged,
                    dedupe_group_count,
                    summaries_ms,
                    jobs_ms,
                    volumes_ms,
                    dedupe_ms,
                    total_ms
                );
            }
        }
        #[cfg(not(debug_assertions))]
        let _ = (t_total, summaries_ms, jobs_ms, volumes_ms, dedupe_ms);

        Ok(AppSnapshot {
            queues,
            active_queue_id,
            jobs,
            jobs_paged,
            dedupe_group_count,
            dedupe_recommended_count,
            dedupe_recommended_bytes,
            tab_job_summaries,
            repair_sessions,
            tab_meta,
            job_decisions,
            protected_sources,
            tab_dedupe_groups,
            tab_repair_items,
            hash_cache_stats,
            profiles,
            named_presets,
            tools,
            volumes,
            morning_summary,
            active_progress,
            active_progresses,
            suspended_job_ids: self.suspended_job_ids(),
            active_speed_history,
            sample_preview,
            live_preview,
            power_assertion_active,
            scheduler_busy_reason,
            parallel_encode_limit,
            auto_retry_interrupted_jobs,
            auto_resume_queue_on_launch,
            ui_filters,
            jobs_revision: self.snapshot_revision(),
        })
    }

    pub fn emit_snapshot_changed(&self) {
        self.snapshot_revision
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        self.emit_event("snapshot_changed", serde_json::json!({}));
    }

    /// Emits a lightweight queue metadata update without bumping `snapshot_revision` / `jobs_revision`,
    /// keeping `tab_summaries_cache` warm and avoiding full job-list reloads on Queue Setup or mode edits.
    pub fn emit_queue_meta_changed(&self, queue_id: &str) {
        self.emit_event("queue_meta_changed", serde_json::json!({ "queue_id": queue_id }));
    }
}

pub fn source_fingerprint_matches(prev: &SourceFingerprint, current: &SourceFingerprint) -> bool {
    if prev.size_bytes != current.size_bytes
        || prev.mtime_ns != current.mtime_ns
        || prev.head_hash.is_empty()
        || prev.head_hash != current.head_hash
    {
        return false;
    }
    if let (Some(a), Some(b)) = (
        prev.sampled_blake3.as_deref(),
        current.sampled_blake3.as_deref(),
    ) {
        if a != b {
            return false;
        }
    }
    if prev.full_blake3.is_some() && prev.full_blake3 != current.full_blake3 {
        return false;
    }
    true
}

pub fn format_bytes_short(b: u64) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    if b as f64 >= GIB {
        format!("{:.2} GiB", (b as f64) / GIB)
    } else {
        format!("{:.1} MiB", (b as f64) / MIB)
    }
}

fn format_elapsed_compact(secs: f64) -> String {
    if !secs.is_finite() || secs <= 0.0 {
        return "0.0s".to_string();
    }
    if secs < 60.0 {
        return format!("{secs:.1}s");
    }
    let total = secs.round() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}h {m:02}m {s:02}s")
    } else {
        format!("{m}m {s:02}s")
    }
}

/// Formats a summary of preserved encoding progress and estimates when a job is canceled.
pub fn format_canceled_stats_summary(
    job: &JobRecord,
    last_prog: Option<&JobProgressEvent>,
    elapsed_secs: f64,
) -> (Option<u64>, String) {
    let effective_elapsed = last_prog
        .map(|p| elapsed_secs.max(p.elapsed_secs))
        .unwrap_or(elapsed_secs);
    let elapsed_str = format_elapsed_compact(effective_elapsed);
    let Some(p) = last_prog else {
        return (
            None,
            format!("Canceled by user before first encoded frame ({elapsed_str})"),
        );
    };
    let dur = p
        .duration_secs
        .or_else(|| job.probe.as_ref().and_then(|pr| pr.format.duration_secs))
        .unwrap_or(0.0);
    let mut parts: Vec<String> = Vec::new();
    if dur > 0.0 && p.out_time_secs >= 0.0 {
        let pct = ((p.out_time_secs / dur) * 100.0).clamp(0.0, 100.0);
        parts.push(format!("Canceled by user at {pct:.1}%"));
    } else {
        parts.push("Canceled by user".to_string());
    }
    if p.bytes_written > 0 {
        parts.push(format!("{} written", format_bytes_short(p.bytes_written)));
    }
    let ratio_opt = p.est_final_ratio.filter(|r| r.is_finite() && *r > 0.0);
    let est_out_opt = ratio_opt.and_then(|r| {
        if job.input_bytes > 0 {
            Some(((job.input_bytes as f64) / r).round() as u64)
        } else {
            None
        }
    });
    if let Some(r) = ratio_opt {
        let saved_pct = ((1.0 - 1.0 / r) * 100.0).round() as i64;
        let delta_str = if saved_pct >= 0 {
            format!("{saved_pct}% smaller")
        } else {
            format!("+{}% larger", -saved_pct)
        };
        if let Some(est_out) = est_out_opt {
            parts.push(format!(
                "est. {r:.2}:1 ({delta_str}, ~{})",
                format_bytes_short(est_out)
            ));
        } else {
            parts.push(format!("est. {r:.2}:1 ({delta_str})"));
        }
    }
    if let Some(sp) = p.speed.filter(|s| s.is_finite() && *s > 0.0) {
        parts.push(format!("{sp:.2}x"));
    }
    parts.push(elapsed_str);
    let preserved_bytes = est_out_opt.or_else(|| (p.bytes_written > 0).then_some(p.bytes_written));
    (preserved_bytes, parts.join(" · "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fp(dev: &str, ino: &str) -> SourceFingerprint {
        SourceFingerprint {
            volume_id: format!("dev:{dev}"),
            file_id: format!("dev:{dev}:ino:{ino}"),
            size_bytes: 2048,
            mtime_ns: 1_700_000_000_000,
            head_hash: "deadbeef".to_string(),
            link_count: 1,
            sampled_blake3: Some("s1".to_string()),
            full_blake3: None,
        }
    }

    #[test]
    fn source_fingerprint_matches_ignores_device_and_file_ids_and_checks_data() {
        let a = fp("11", "777");
        let b = fp("22", "999");
        assert!(source_fingerprint_matches(&a, &b));

        // Arbitrary non-Unix / mismatched volume and file IDs still match when data matches.
        let mut c = b.clone();
        c.volume_id = "vol:ABCDEF01".to_string();
        c.file_id = "vol:ABCDEF01:idx:12345".to_string();
        assert!(source_fingerprint_matches(&a, &c));

        // Empty head_hash is rejected.
        let mut a_empty = a.clone();
        a_empty.head_hash.clear();
        let mut b_empty = b.clone();
        b_empty.head_hash.clear();
        assert!(!source_fingerprint_matches(&a_empty, &b_empty));

        // Mismatched head_hash, size, or mtime is rejected.
        let mut b_bad_head = b.clone();
        b_bad_head.head_hash = "cafebabe".to_string();
        assert!(!source_fingerprint_matches(&a, &b_bad_head));

        let mut b_bad_size = b.clone();
        b_bad_size.size_bytes += 1;
        assert!(!source_fingerprint_matches(&a, &b_bad_size));

        let mut b_bad_mtime = b.clone();
        b_bad_mtime.mtime_ns += 1;
        assert!(!source_fingerprint_matches(&a, &b_bad_mtime));

        // Contradictory sampled_blake3 is rejected.
        let mut b_bad_sample = b.clone();
        b_bad_sample.sampled_blake3 = Some("s2".to_string());
        assert!(!source_fingerprint_matches(&a, &b_bad_sample));

        // Contradictory full_blake3 is rejected when recorded on prev.
        let mut a_full = a.clone();
        a_full.full_blake3 = Some("full-a".to_string());
        let mut b_full = b.clone();
        b_full.full_blake3 = Some("full-b".to_string());
        assert!(!source_fingerprint_matches(&a_full, &b_full));
    }
}

