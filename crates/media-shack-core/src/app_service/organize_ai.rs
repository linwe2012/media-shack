use super::AppService;
use crate::analysis::{detect_black_and_frozen_frames, BlackFrozenReport};
use crate::catalog::{ensure_path_in_catalog, normalize_display_path};
use crate::cleanup::{execute_guarded_trash_plan, preview_guarded_trash};
use crate::duplicates::{
    compute_file_hashes, compute_frame_phash_dhash, get_perceptual_match_threshold,
    set_perceptual_match_threshold,
};
use crate::intelligence::{
    dismiss_tag_suggestion, download_face_models, download_ppocrv6_models, download_vision_model,
    exclude_face_observation, generate_llm_organization_proposal, get_creator_aliases,
    get_face_engine_status, get_llm_config, get_ocr_engine_status, get_vision_engine_status,
    get_visual_tag_custom_vocab, index_semantic_embeddings, is_face_grouping_enabled,
    label_face_group, list_face_groups, list_face_observations, list_ocr_detections,
    merge_face_groups, purge_all_biometric_data, review_ocr_detections_batch,
    run_face_grouping_for_files, run_ocr_and_watermark_analysis, save_creator_alias,
    save_llm_config, semantic_media_search, set_face_engine_mode, set_face_grouping_enabled,
    set_ocr_engine_mode, set_vision_engine_mode, set_visual_tag_custom_vocab,
    split_face_observation, suggest_tags_with_checkpoints, FaceEngineStatus, FaceGroupRecord,
    FaceObservationRecord, LlmConfig, LlmOrganizationProposal, OcrDetectionRecord,
    OcrEngineStatus, SemanticSearchHit, TagSuggestionRecord, VisionEngineStatus,
};
use crate::models::*;
use crate::organize::{
    accept_candidate_tag, assign_tags_bulk, dismiss_candidate_tag, execute_tab_move_by_tag_plan,
    preview_tab_move_by_tag, tab_get_organize_overview_in_db, tab_untag_resource_in_db,
};
use crate::platform::capture_file_identity;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

#[derive(Default, serde::Serialize)]
pub struct TagSuggestionReport {
    pub suggestions: Vec<TagSuggestionRecord>,
    pub job_by_key: HashMap<String, String>,
    pub skipped: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OrganizeOpKind {
    TabDuplicates,
    Watermarks,
    TagSuggestions,
    Faces,
    CatalogDuplicates,
}

#[derive(Debug, Clone)]
pub struct LiveExtractedTag {
    pub name: String,
    pub kind: String,
}

#[derive(Debug, Clone)]
pub struct LiveFeedEntry {
    pub filename: String,
    pub tags: Vec<LiveExtractedTag>,
    pub from_cache: bool,
}

#[derive(Debug, Clone)]
pub struct OrganizeOpProgress {
    pub kind: OrganizeOpKind,
    pub label: String,
    pub phase: String,
    pub done: usize,
    pub total: usize,
    pub pct: Option<f64>,
    pub current_file: String,
    pub paused: bool,
    pub started_at: std::time::Instant,
    pub completed_items: usize,
    pub active_elapsed_secs: f64,
    pub live_feed: Vec<LiveFeedEntry>,
    pub items_completed_rev: u64,
    pub cached_count: usize,
}

impl OrganizeOpProgress {
    pub fn initial(
        kind: OrganizeOpKind,
        label: impl Into<String>,
        phase: impl Into<String>,
    ) -> Self {
        Self {
            kind,
            label: label.into(),
            phase: phase.into(),
            done: 0,
            total: 0,
            pct: Some(2.0),
            current_file: String::new(),
            paused: false,
            started_at: std::time::Instant::now(),
            completed_items: 0,
            active_elapsed_secs: 0.0,
            live_feed: Vec::new(),
            items_completed_rev: 0,
            cached_count: 0,
        }
    }
}

pub(crate) fn update_org_progress(
    prog: &Option<Arc<Mutex<OrganizeOpProgress>>>,
    phase: impl Into<String>,
    done: usize,
    total: usize,
    pct: Option<f64>,
    current_file: impl Into<String>,
) {
    if let Some(p) = prog {
        if let Ok(mut g) = p.lock() {
            g.phase = phase.into();
            g.done = done;
            g.total = total;
            g.pct = pct.map(|v| v.clamp(0.0, 100.0));
            g.current_file = current_file.into();
        }
    }
}

pub fn make_tab_dedupe_item(j: &JobRecord, role: &str) -> TabDedupeItem {
    let vid = j
        .probe
        .as_ref()
        .and_then(|p| p.streams.iter().find(|s| s.codec_type == "video"));
    let res = vid
        .and_then(|v| Some(format!("{}×{}", v.width?, v.height?)))
        .unwrap_or_else(|| "—".to_string());
    let codec = vid
        .map(|v| v.codec_name.to_uppercase())
        .unwrap_or_else(|| "VIDEO".to_string());
    let dur = j
        .probe
        .as_ref()
        .and_then(|p| p.format.duration_secs)
        .unwrap_or(0.0);
    let mbps = j
        .probe
        .as_ref()
        .and_then(|p| p.format.bit_rate)
        .map(|b| b as f64 / 1_000_000.0)
        .unwrap_or_else(|| {
            if dur > 0.0 {
                (j.input_bytes as f64 * 8.0) / (dur * 1_000_000.0)
            } else {
                0.0
            }
        });
    TabDedupeItem {
        job_id: j.id.clone(),
        path: j.source_path.clone(),
        name: Path::new(&j.source_path)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| j.source_rel_path.clone()),
        rel_path: j.source_rel_path.clone(),
        input_bytes: j.input_bytes,
        resolution: res,
        bitrate_mbps: (mbps * 10.0).round() / 10.0,
        codec,
        duration_secs: dur,
        role: role.to_string(),
        trashed: false,
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct TabDedupeProgress {
    pub queue_id: String,
    pub phase: String,
    pub done: usize,
    pub total: usize,
    pub pct: f64,
    pub current_file: String,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct TabTagExtractProgress {
    pub queue_id: String,
    pub done: usize,
    pub completed: usize,
    pub total: usize,
    pub percent: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed_per_sec: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eta_secs: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recent_file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recent_tags: Option<Vec<String>>,
    pub active: bool,
}

impl AppService {
    pub fn run_tab_dedupe_scan(
        &self,
        queue_id: &str,
        also_sha256: bool,
        include_perceptual: bool,
        min_similarity_pct: Option<f64>,
    ) -> Result<Vec<TabDedupeGroup>, String> {
        self.run_tab_dedupe_scan_with_progress(
            queue_id,
            also_sha256,
            include_perceptual,
            min_similarity_pct,
            None,
            None,
            None,
        )
    }

    /// Runs tab deduplication (exact BLAKE3/SHA-256 + optional perceptual video/image/mock matching),
    /// invoking `on_progress` with structured progress updates and persisting groups to SQLite.
    pub fn run_tab_dedupe_scan_with_callback(
        &self,
        queue_id: &str,
        also_sha256: bool,
        include_perceptual: bool,
        min_similarity_pct: Option<f64>,
        on_progress: impl Fn(&TabDedupeProgress) + Send + Sync + 'static,
    ) -> Result<Vec<TabDedupeGroup>, String> {
        let on_progress = Arc::new(on_progress);
        let threshold_pct = match min_similarity_pct {
            Some(pct) => set_perceptual_match_threshold(&self.scheduler.db, pct)?,
            None => get_perceptual_match_threshold(&self.scheduler.db)
                .unwrap_or(crate::duplicates::DEFAULT_PERCEPTUAL_MATCH_PCT),
        };
        let jobs = self.scheduler.db.list_jobs_for_queue(queue_id)?;
        let (ffmpeg_opt, ffprobe_opt) = self.tool_paths();
        let total_jobs = jobs.len();
        let hash_span = if include_perceptual { 55.0 } else { 95.0 };

        on_progress(&TabDedupeProgress {
            queue_id: queue_id.to_string(),
            phase: "Exact hashing".to_string(),
            done: 0,
            total: total_jobs,
            pct: 0.0,
            current_file: String::new(),
        });

        let mut by_hash: HashMap<String, Vec<JobRecord>> = HashMap::new();
        let mut cached_perceptual: HashMap<String, Vec<(u64, u64)>> = HashMap::new();
        let use_hash_cache = crate::cache::get_cache_preferences(&self.scheduler.db).file_hashes;
        let emit_step = (total_jobs / 100).max(1);

        for (idx, j) in jobs.iter().enumerate() {
            let p = Path::new(&j.source_path);
            let fname = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&j.source_rel_path);
            if idx == 0 || idx + 1 == total_jobs || (idx + 1).is_multiple_of(emit_step) {
                let frac = if total_jobs > 0 {
                    (idx + 1) as f64 / total_jobs as f64
                } else {
                    1.0
                };
                on_progress(&TabDedupeProgress {
                    queue_id: queue_id.to_string(),
                    phase: "Exact hashing".to_string(),
                    done: idx + 1,
                    total: total_jobs,
                    pct: frac * hash_span,
                    current_file: fname.to_string(),
                });
            }
            if j.source_path.starts_with("mock://") {
                if let Some(b3) = j
                    .source_fingerprint
                    .as_ref()
                    .and_then(|fp| fp.full_blake3.clone())
                {
                    by_hash.entry(b3).or_default().push(j.clone());
                }
                continue;
            }
            if !p.is_file() {
                continue;
            }
            let fp_opt = capture_file_identity(p).ok();
            let (size_b, mtime_ns) = fp_opt
                .as_ref()
                .map(|f| (f.size_bytes, f.mtime_ns))
                .unwrap_or((j.input_bytes, 0));

            let mut b3_val: Option<String> = None;
            if use_hash_cache {
                if let Ok(Some((b3, sha_opt, perc_opt))) = self
                    .scheduler
                    .db
                    .get_cached_file_hash(&j.source_path, size_b, mtime_ns)
                {
                    if !also_sha256 || sha_opt.is_some() {
                        b3_val = Some(b3);
                    }
                    if let Some(pj) = perc_opt {
                        if let Ok(parsed) = serde_json::from_str::<Vec<(u64, u64)>>(&pj) {
                            if !parsed.is_empty() {
                                cached_perceptual.insert(j.id.clone(), parsed);
                            }
                        }
                    }
                }
            }

            let final_b3 = if let Some(b) = b3_val {
                b
            } else if let Ok((b3, sha_opt)) = compute_file_hashes(p, also_sha256) {
                if use_hash_cache {
                    let _ = self.scheduler.db.upsert_cached_file_hash(
                        &j.source_path,
                        size_b,
                        mtime_ns,
                        &b3,
                        sha_opt.as_deref(),
                        None,
                    );
                }
                b3
            } else {
                continue;
            };
            by_hash.entry(final_b3).or_default().push(j.clone());
        }

        let mut out_groups: Vec<TabDedupeGroup> = Vec::new();
        let mut grouped_ids: HashSet<String> = HashSet::new();

        for (hash, mut members) in by_hash {
            if members.len() < 2 {
                continue;
            }
            members.sort_by_key(|a| a.position);
            let items = members
                .iter()
                .enumerate()
                .map(|(i, j)| {
                    grouped_ids.insert(j.id.clone());
                    make_tab_dedupe_item(j, if i == 0 { "keep" } else { "trash" })
                })
                .collect();
            out_groups.push(TabDedupeGroup {
                id: format!("dg-exact-{}", &hash[..hash.len().min(12)]),
                match_type: if also_sha256 {
                    "Exact Match · BLAKE3 + SHA-256 identical (cached)".to_string()
                } else {
                    "Exact Match · Byte-identical (cached)".to_string()
                },
                similarity: 100.0,
                items,
            });
        }

        if include_perceptual {
            let mut mock_vis_groups: HashMap<String, Vec<JobRecord>> = HashMap::new();
            for j in &jobs {
                if !grouped_ids.contains(&j.id) && j.source_path.starts_with("mock://") {
                    if let Some(hh) = j.source_fingerprint.as_ref().map(|f| f.head_hash.as_str()) {
                        if hh.starts_with("mock-vis-") {
                            mock_vis_groups
                                .entry(hh.to_string())
                                .or_default()
                                .push(j.clone());
                        }
                    }
                }
            }
            for (vis_key, mut cluster) in mock_vis_groups {
                if cluster.len() < 2 {
                    continue;
                }
                cluster.sort_by(|a, b| {
                    let area = |j: &JobRecord| -> u64 {
                        j.probe
                            .as_ref()
                            .and_then(|p| p.streams.iter().find(|s| s.codec_type == "video"))
                            .map(|v| v.width.unwrap_or(0) as u64 * v.height.unwrap_or(0) as u64)
                            .unwrap_or(0)
                    };
                    area(b)
                        .cmp(&area(a))
                        .then_with(|| b.input_bytes.cmp(&a.input_bytes))
                });
                let sim = 91.5
                    + ((vis_key.bytes().fold(0u32, |a, b| a.wrapping_add(b as u32)) % 68) as f64)
                        * 0.1;
                let items = cluster
                    .iter()
                    .map(|j| make_tab_dedupe_item(j, "review"))
                    .collect();
                out_groups.push(TabDedupeGroup {
                    id: format!("dg-vis-{}", &vis_key[9..vis_key.len().min(18)]),
                    match_type: format!("Visual Match · {:.1}% similar", sim),
                    similarity: sim,
                    items,
                });
            }

            let mut video_candidates: Vec<JobRecord> = Vec::new();
            let mut image_candidates: Vec<JobRecord> = Vec::new();
            for j in &jobs {
                if grouped_ids.contains(&j.id)
                    || j.source_path.starts_with("mock://")
                    || !Path::new(&j.source_path).is_file()
                {
                    continue;
                }
                if crate::catalog::classify_media_type(Path::new(&j.source_path)) == "image" {
                    image_candidates.push(j.clone());
                } else {
                    video_candidates.push(j.clone());
                }
            }

            if video_candidates.len() >= 2 {
                if let Some(ref ff) = ffmpeg_opt {
                    let video_paths: Vec<PathBuf> = video_candidates
                        .iter()
                        .map(|j| PathBuf::from(&j.source_path))
                        .collect();
                    let cancel_flag = Arc::new(AtomicBool::new(false));
                    let cb = on_progress.clone();
                    let qid_prog = queue_id.to_string();
                    if let Ok(sim_groups) = crate::duplicates::find_similar_videos_with_similario(
                        &self.scheduler.db,
                        ff,
                        ffprobe_opt.as_deref(),
                        &video_paths,
                        threshold_pct,
                        use_hash_cache,
                        &cancel_flag,
                        move |done, total, fname| {
                            let frac = if total > 0 {
                                done as f64 / total as f64
                            } else {
                                1.0
                            };
                            cb(&TabDedupeProgress {
                                queue_id: qid_prog.clone(),
                                phase: "Perceptual 3D-DCT (similario)".to_string(),
                                done,
                                total,
                                pct: 55.0 + frac * 37.0,
                                current_file: fname.to_string(),
                            });
                        },
                    ) {
                        for grp in sim_groups {
                            let mut cluster: Vec<JobRecord> = grp
                                .indices
                                .into_iter()
                                .filter_map(|idx| video_candidates.get(idx).cloned())
                                .collect();
                            if cluster.len() < 2 {
                                continue;
                            }
                            cluster.sort_by(|a, b| {
                                let area = |j: &JobRecord| -> u64 {
                                    j.probe
                                        .as_ref()
                                        .and_then(|p| {
                                            p.streams.iter().find(|s| s.codec_type == "video")
                                        })
                                        .map(|v| {
                                            v.width.unwrap_or(0) as u64
                                                * v.height.unwrap_or(0) as u64
                                        })
                                        .unwrap_or(0)
                                };
                                area(b)
                                    .cmp(&area(a))
                                    .then_with(|| b.input_bytes.cmp(&a.input_bytes))
                            });
                            let items = cluster
                                .iter()
                                .map(|j| make_tab_dedupe_item(j, "review"))
                                .collect();
                            out_groups.push(TabDedupeGroup {
                                id: format!("dg-vis-{}", Uuid::new_v4().simple()),
                                match_type: grp.kind_label,
                                similarity: grp.similarity_pct,
                                items,
                            });
                        }
                    }
                }
            }

            if image_candidates.len() >= 2 {
                let img_total = image_candidates.len();
                let img_step = (img_total / 100).max(1);
                let mut sigs: Vec<(JobRecord, Vec<(u64, u64)>)> = Vec::new();
                for (ridx, j) in image_candidates.into_iter().enumerate() {
                    let p = Path::new(&j.source_path);
                    let fname = p
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(&j.source_rel_path);
                    if ridx == 0 || ridx + 1 == img_total || (ridx + 1).is_multiple_of(img_step) {
                        let frac = if img_total > 0 {
                            (ridx + 1) as f64 / img_total as f64
                        } else {
                            1.0
                        };
                        on_progress(&TabDedupeProgress {
                            queue_id: queue_id.to_string(),
                            phase: "Perceptual images".to_string(),
                            done: ridx + 1,
                            total: img_total,
                            pct: 92.0 + frac * 5.0,
                            current_file: fname.to_string(),
                        });
                    }
                    if let Some(cached_sig) = cached_perceptual.remove(&j.id) {
                        sigs.push((j, cached_sig));
                        continue;
                    }
                    if let Ok(img) = image::open(p) {
                        let hashes = vec![compute_frame_phash_dhash(&img)];
                        if use_hash_cache {
                            if let Ok(fp) = capture_file_identity(p) {
                                if let Ok(pj) = serde_json::to_string(&hashes) {
                                    let existing_b3 = self
                                        .scheduler
                                        .db
                                        .get_cached_file_hash(
                                            &j.source_path,
                                            fp.size_bytes,
                                            fp.mtime_ns,
                                        )
                                        .ok()
                                        .flatten()
                                        .map(|(b3, _, _)| b3)
                                        .unwrap_or_else(|| fp.head_hash.clone());
                                    let _ = self.scheduler.db.upsert_cached_file_hash(
                                        &j.source_path,
                                        fp.size_bytes,
                                        fp.mtime_ns,
                                        &existing_b3,
                                        None,
                                        Some(&pj),
                                    );
                                }
                            }
                        }
                        sigs.push((j, hashes));
                    }
                }
                let mut used = vec![false; sigs.len()];
                for i in 0..sigs.len() {
                    if used[i] {
                        continue;
                    }
                    let mut cluster = vec![sigs[i].0.clone()];
                    let mut best_sim = 0.0f64;
                    for k in (i + 1)..sigs.len() {
                        if used[k] {
                            continue;
                        }
                        let pairs = sigs[i].1.len().min(sigs[k].1.len());
                        if pairs == 0 {
                            continue;
                        }
                        let mut total_dist = 0u32;
                        for idx in 0..pairs {
                            let d_p = (sigs[i].1[idx].0 ^ sigs[k].1[idx].0).count_ones();
                            let d_d = (sigs[i].1[idx].1 ^ sigs[k].1[idx].1).count_ones();
                            total_dist += d_p.min(d_d);
                        }
                        let avg_dist = total_dist as f64 / pairs as f64;
                        let sim = ((64.0 - avg_dist) / 64.0) * 100.0;
                        if sim >= threshold_pct {
                            used[k] = true;
                            cluster.push(sigs[k].0.clone());
                            best_sim = best_sim.max(sim);
                        }
                    }
                    if cluster.len() >= 2 {
                        used[i] = true;
                        cluster.sort_by_key(|a| std::cmp::Reverse(a.input_bytes));
                        let items = cluster
                            .iter()
                            .map(|j| make_tab_dedupe_item(j, "review"))
                            .collect();
                        out_groups.push(TabDedupeGroup {
                            id: format!("dg-vis-{}", Uuid::new_v4().simple()),
                            match_type: format!("Visual Match · {:.1}% similar", best_sim),
                            similarity: best_sim,
                            items,
                        });
                    }
                }
            }
        }

        on_progress(&TabDedupeProgress {
            queue_id: queue_id.to_string(),
            phase: "Completed".to_string(),
            done: total_jobs,
            total: total_jobs,
            pct: 100.0,
            current_file: String::new(),
        });

        let mut all_map: HashMap<String, Vec<TabDedupeGroup>> = self
            .scheduler
            .db
            .get_workspace_json("ws_tab_dedupe_groups")?;
        all_map.insert(queue_id.to_string(), out_groups.clone());
        self.scheduler
            .db
            .set_workspace_json("ws_tab_dedupe_groups", &all_map)?;
        self.scheduler.emit_snapshot_changed();
        Ok(out_groups)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn run_tab_dedupe_scan_with_progress(
        &self,
        queue_id: &str,
        also_sha256: bool,
        include_perceptual: bool,
        min_similarity_pct: Option<f64>,
        progress: Option<Arc<Mutex<OrganizeOpProgress>>>,
        cancel_flag: Option<Arc<AtomicBool>>,
        pause_flag: Option<Arc<AtomicBool>>,
    ) -> Result<Vec<TabDedupeGroup>, String> {
        let cancel = cancel_flag.unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
        let threshold_pct = match min_similarity_pct {
            Some(pct) => set_perceptual_match_threshold(&self.scheduler.db, pct)?,
            None => get_perceptual_match_threshold(&self.scheduler.db).unwrap_or(88.0),
        };
        let jobs = self.scheduler.db.list_jobs_for_queue(queue_id)?;
        let (ffmpeg_opt, ffprobe_opt) = self.tool_paths();
        let total_jobs = jobs.len();
        let hash_weight = if include_perceptual { 50.0 } else { 96.0 };

        let mut by_hash: HashMap<String, Vec<JobRecord>> = HashMap::new();
        let mut cached_perceptual: HashMap<String, Vec<(u64, u64)>> = HashMap::new();

        update_org_progress(
            &progress,
            "Hashing files",
            0,
            total_jobs,
            Some(2.0),
            String::new(),
        );

        for (idx, j) in jobs.iter().enumerate() {
            if crate::duplicates::wait_while_paused(&cancel, pause_flag.as_deref()) {
                break;
            }
            let fname = Path::new(&j.source_path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&j.source_path)
                .to_string();
            let pct = if total_jobs > 0 {
                ((idx + 1) as f64 / total_jobs as f64) * hash_weight
            } else {
                hash_weight
            };
            update_org_progress(
                &progress,
                "Hashing files",
                idx + 1,
                total_jobs,
                Some(pct),
                fname,
            );
            let p = Path::new(&j.source_path);
            if j.source_path.starts_with("mock://") {
                if let Some(b3) = j
                    .source_fingerprint
                    .as_ref()
                    .and_then(|fp| fp.full_blake3.clone())
                {
                    by_hash.entry(b3).or_default().push(j.clone());
                }
                continue;
            }
            if !p.is_file() {
                continue;
            }
            let fp_opt = capture_file_identity(p).ok();
            let (size_b, mtime_ns) = fp_opt
                .as_ref()
                .map(|f| (f.size_bytes, f.mtime_ns))
                .unwrap_or((j.input_bytes, 0));
            let mut b3_val: Option<String> = None;
            if let Ok(Some((b3, sha_opt, perc_opt))) =
                self.scheduler
                    .db
                    .get_cached_file_hash(&j.source_path, size_b, mtime_ns)
            {
                if !also_sha256 || sha_opt.is_some() {
                    b3_val = Some(b3);
                }
                if let Some(pj) = perc_opt {
                    if let Ok(parsed) = serde_json::from_str::<Vec<(u64, u64)>>(&pj) {
                        if !parsed.is_empty() {
                            cached_perceptual.insert(j.id.clone(), parsed);
                        }
                    }
                }
            }
            let final_b3 = if let Some(b) = b3_val {
                b
            } else if let Ok((b3, sha_opt)) = compute_file_hashes(p, also_sha256) {
                let _ = self.scheduler.db.upsert_cached_file_hash(
                    &j.source_path,
                    size_b,
                    mtime_ns,
                    &b3,
                    sha_opt.as_deref(),
                    None,
                );
                b3
            } else {
                continue;
            };
            by_hash.entry(final_b3).or_default().push(j.clone());
        }

        let mut out_groups: Vec<TabDedupeGroup> = Vec::new();
        let mut grouped_ids: HashSet<String> = HashSet::new();

        for (hash, mut members) in by_hash {
            if members.len() < 2 {
                continue;
            }
            members.sort_by_key(|a| a.position);
            let items = members
                .iter()
                .enumerate()
                .map(|(i, j)| {
                    grouped_ids.insert(j.id.clone());
                    make_tab_dedupe_item(j, if i == 0 { "keep" } else { "trash" })
                })
                .collect();
            out_groups.push(TabDedupeGroup {
                id: format!("dg-exact-{}", &hash[..hash.len().min(12)]),
                match_type: if also_sha256 {
                    "Exact Match · BLAKE3 + SHA-256 identical (cached)".to_string()
                } else {
                    "Exact Match · Byte-identical (cached)".to_string()
                },
                similarity: 100.0,
                items,
            });
        }

        if include_perceptual {
            let mut video_candidates: Vec<JobRecord> = Vec::new();
            let mut image_candidates: Vec<JobRecord> = Vec::new();
            for j in jobs {
                if grouped_ids.contains(&j.id)
                    || j.source_path.starts_with("mock://")
                    || !Path::new(&j.source_path).is_file()
                {
                    continue;
                }
                if crate::catalog::classify_media_type(Path::new(&j.source_path)) == "image" {
                    image_candidates.push(j);
                } else {
                    video_candidates.push(j);
                }
            }

            let use_hash_cache =
                crate::cache::get_cache_preferences(&self.scheduler.db).file_hashes;

            if video_candidates.len() >= 2 {
                if let Some(ref ff) = ffmpeg_opt {
                    let video_paths: Vec<PathBuf> = video_candidates
                        .iter()
                        .map(|j| PathBuf::from(&j.source_path))
                        .collect();
                    let prog_ref = progress.clone();
                    if let Ok(sim_groups) =
                        crate::duplicates::find_similar_videos_with_similario_controlled(
                            &self.scheduler.db,
                            ff,
                            ffprobe_opt.as_deref(),
                            &video_paths,
                            threshold_pct,
                            use_hash_cache,
                            &cancel,
                            pause_flag.as_ref(),
                            move |done, total, fname| {
                                let pct = 50.0
                                    + if total > 0 {
                                        (done as f64 / total as f64) * 42.0
                                    } else {
                                        42.0
                                    };
                                update_org_progress(
                                    &prog_ref,
                                    "Perceptual 3D-DCT (similario)",
                                    done,
                                    total,
                                    Some(pct),
                                    fname.to_string(),
                                );
                            },
                        )
                    {
                        for grp in sim_groups {
                            let mut cluster: Vec<JobRecord> = grp
                                .indices
                                .into_iter()
                                .filter_map(|idx| video_candidates.get(idx).cloned())
                                .collect();
                            if cluster.len() < 2 {
                                continue;
                            }
                            cluster.sort_by(|a, b| {
                                let area = |j: &JobRecord| -> u64 {
                                    j.probe
                                        .as_ref()
                                        .and_then(|p| {
                                            p.streams.iter().find(|s| s.codec_type == "video")
                                        })
                                        .map(|v| {
                                            v.width.unwrap_or(0) as u64
                                                * v.height.unwrap_or(0) as u64
                                        })
                                        .unwrap_or(0)
                                };
                                area(b)
                                    .cmp(&area(a))
                                    .then_with(|| b.input_bytes.cmp(&a.input_bytes))
                            });
                            let items = cluster
                                .iter()
                                .map(|j| make_tab_dedupe_item(j, "review"))
                                .collect();
                            out_groups.push(TabDedupeGroup {
                                id: format!("dg-vis-{}", Uuid::new_v4().simple()),
                                match_type: grp.kind_label,
                                similarity: grp.similarity_pct,
                                items,
                            });
                        }
                    }
                }
            }

            if image_candidates.len() >= 2 {
                let img_total = image_candidates.len();
                let mut sigs: Vec<(JobRecord, Vec<(u64, u64)>)> = Vec::new();
                for (pidx, j) in image_candidates.into_iter().enumerate() {
                    let fname = Path::new(&j.source_path)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(&j.source_path)
                        .to_string();
                    let pct = 92.0
                        + if img_total > 0 {
                            ((pidx + 1) as f64 / img_total as f64) * 5.0
                        } else {
                            5.0
                        };
                    update_org_progress(
                        &progress,
                        "Perceptual images",
                        pidx + 1,
                        img_total,
                        Some(pct),
                        fname,
                    );
                    if let Some(cached_sig) = cached_perceptual.remove(&j.id) {
                        sigs.push((j, cached_sig));
                        continue;
                    }
                    let p = Path::new(&j.source_path);
                    if let Ok(img) = image::open(p) {
                        let hashes = vec![compute_frame_phash_dhash(&img)];
                        if use_hash_cache {
                            if let Ok(fp) = capture_file_identity(p) {
                                if let Ok(pj) = serde_json::to_string(&hashes) {
                                    let existing_b3 = self
                                        .scheduler
                                        .db
                                        .get_cached_file_hash(
                                            &j.source_path,
                                            fp.size_bytes,
                                            fp.mtime_ns,
                                        )
                                        .ok()
                                        .flatten()
                                        .map(|(b3, _, _)| b3)
                                        .unwrap_or_else(|| fp.head_hash.clone());
                                    let _ = self.scheduler.db.upsert_cached_file_hash(
                                        &j.source_path,
                                        fp.size_bytes,
                                        fp.mtime_ns,
                                        &existing_b3,
                                        None,
                                        Some(&pj),
                                    );
                                }
                            }
                        }
                        sigs.push((j, hashes));
                    }
                }
                let mut used = vec![false; sigs.len()];
                for i in 0..sigs.len() {
                    if used[i] {
                        continue;
                    }
                    let mut cluster = vec![sigs[i].0.clone()];
                    let mut best_sim = 0.0f64;
                    for k in (i + 1)..sigs.len() {
                        if used[k] {
                            continue;
                        }
                        let pairs = sigs[i].1.len().min(sigs[k].1.len());
                        if pairs == 0 {
                            continue;
                        }
                        let mut total_dist = 0u32;
                        for idx in 0..pairs {
                            let d_p = (sigs[i].1[idx].0 ^ sigs[k].1[idx].0).count_ones();
                            let d_d = (sigs[i].1[idx].1 ^ sigs[k].1[idx].1).count_ones();
                            total_dist += d_p.min(d_d);
                        }
                        let avg_dist = total_dist as f64 / pairs as f64;
                        let sim = ((64.0 - avg_dist) / 64.0) * 100.0;
                        if sim >= threshold_pct {
                            used[k] = true;
                            cluster.push(sigs[k].0.clone());
                            best_sim = best_sim.max(sim);
                        }
                    }
                    if cluster.len() >= 2 {
                        used[i] = true;
                        cluster.sort_by_key(|a| std::cmp::Reverse(a.input_bytes));
                        let items = cluster
                            .iter()
                            .map(|j| make_tab_dedupe_item(j, "review"))
                            .collect();
                        out_groups.push(TabDedupeGroup {
                            id: format!("dg-vis-{}", Uuid::new_v4().simple()),
                            match_type: format!("Visual Match · {:.1}% similar", best_sim),
                            similarity: best_sim,
                            items,
                        });
                    }
                }
            }
        }

        if cancel.load(Ordering::Relaxed) {
            return Ok(out_groups);
        }

        update_org_progress(
            &progress,
            "Saving results",
            total_jobs,
            total_jobs,
            Some(99.0),
            String::new(),
        );
        let mut all_map: HashMap<String, Vec<TabDedupeGroup>> = self
            .scheduler
            .db
            .get_workspace_json("ws_tab_dedupe_groups")?;
        all_map.insert(queue_id.to_string(), out_groups.clone());
        self.scheduler
            .db
            .set_workspace_json("ws_tab_dedupe_groups", &all_map)?;
        self.scheduler.emit_snapshot_changed();
        Ok(out_groups)
    }

    pub fn preview_tab_trash(
        &self,
        queue_id: Option<&str>,
        item_ids: &[String],
        removal_reason: RemovalReason,
    ) -> Result<TrashPreviewPlan, String> {
        let _guard = self.scheduler.cleanup_lock.lock();
        preview_guarded_trash(&self.scheduler.db, queue_id, item_ids, removal_reason)
    }

    pub fn execute_tab_trash_plan(&self, plan_id: &str) -> Result<TrashBatchResult, String> {
        let _guard = self.scheduler.cleanup_lock.lock();
        let res = execute_guarded_trash_plan(&self.scheduler.db, plan_id)?;
        self.scheduler.emit_snapshot_changed();
        Ok(res)
    }

    pub fn tab_get_organize_overview(&self, queue_id: &str) -> Result<TabOrganizeOverview, String> {
        tab_get_organize_overview_in_db(&self.scheduler.db, queue_id)
    }

    pub fn tab_extract_watermarks(&self, queue_id: &str) -> Result<usize, String> {
        let (ocr_hits, vis_hits) =
            self.tab_extract_watermarks_with_progress(queue_id, None, None, None)?;
        Ok(ocr_hits + vis_hits)
    }

    pub fn tab_extract_watermarks_with_progress(
        &self,
        queue_id: &str,
        progress: Option<Arc<Mutex<OrganizeOpProgress>>>,
        cancel_flag: Option<Arc<AtomicBool>>,
        pause_flag: Option<Arc<AtomicBool>>,
    ) -> Result<(usize, usize), String> {
        let cancel = cancel_flag.unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
        let jobs = self.scheduler.db.list_jobs_for_queue(queue_id)?;
        let (ff_opt, fp_opt) = self.tool_paths();
        let ff = ff_opt.ok_or_else(|| "FFmpeg not configured.".to_string())?;
        let total = jobs.len();
        let mut ocr_hits = 0usize;
        let mut visual_hits = 0usize;
        let mut completed_count = 0usize;
        let mut cached_count = 0usize;
        let mut active_elapsed = 0.0f64;
        for (idx, j) in jobs.into_iter().enumerate() {
            if crate::duplicates::wait_while_paused(&cancel, pause_flag.as_deref()) {
                break;
            }
            let file_t0 = std::time::Instant::now();
            let fname = Path::new(&j.source_path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&j.source_path)
                .to_string();
            let pct = if total > 0 {
                (idx as f64 / total as f64) * 98.0
            } else {
                98.0
            };
            update_org_progress(
                &progress,
                "Running OCR + SigLIP 2 visual tagging",
                idx + 1,
                total,
                Some(pct),
                fname.clone(),
            );
            let mut video_tags: Vec<LiveExtractedTag> = Vec::new();
            let mut seen_lower: HashSet<String> = HashSet::new();
            let mut from_cache = false;
            let p = Path::new(&j.source_path);
            if p.is_file() {
                if let Ok((fk, aid)) =
                    ensure_path_in_catalog(&self.scheduler.db, p, fp_opt.as_deref())
                {
                    from_cache = crate::intelligence::is_file_ai_extraction_cached(
                        &self.scheduler.db,
                        &fk,
                        5,
                    );
                    if from_cache {
                        cached_count += 1;
                    }
                    if let Ok(recs) = run_ocr_and_watermark_analysis(&self.scheduler.db, &ff, &fk) {
                        ocr_hits += recs.len();
                        for r in &recs {
                            let t = if !r.normalized_text.trim().is_empty() {
                                r.normalized_text.trim().to_string()
                            } else {
                                r.raw_text.trim().to_string()
                            };
                            let kind = if r.classification == "watermark" {
                                "ocr_watermark".to_string()
                            } else {
                                "ocr_text".to_string()
                            };
                            if !t.is_empty() && seen_lower.insert(t.to_ascii_lowercase()) {
                                video_tags.push(LiveExtractedTag { name: t, kind });
                            }
                        }
                    }
                    if !cancel.load(Ordering::Relaxed) {
                        if let Ok(vh) = crate::intelligence::extract_visual_tags_for_file(
                            &self.scheduler.db,
                            &ff,
                            &fk,
                            5,
                        ) {
                            visual_hits += vh;
                        }
                        for (t, src) in
                            crate::intelligence::list_extracted_tags_with_sources_for_asset(
                                &self.scheduler.db,
                                &aid,
                                8,
                            )
                        {
                            if seen_lower.insert(t.to_ascii_lowercase()) {
                                video_tags.push(LiveExtractedTag { name: t, kind: src });
                            }
                        }
                    }
                }
            }
            completed_count += 1;
            active_elapsed += file_t0.elapsed().as_secs_f64();
            let done_pct = if total > 0 {
                (completed_count as f64 / total as f64) * 98.0
            } else {
                98.0
            };
            if let Some(ref prog) = progress {
                if let Ok(mut g) = prog.lock() {
                    g.done = completed_count;
                    g.total = total;
                    g.pct = Some(done_pct.clamp(0.0, 100.0));
                    g.completed_items = completed_count;
                    g.active_elapsed_secs = active_elapsed;
                    g.cached_count = cached_count;
                    let has_tags = !video_tags.is_empty();
                    g.live_feed.insert(
                        0,
                        LiveFeedEntry {
                            filename: fname,
                            tags: video_tags,
                            from_cache,
                        },
                    );
                    g.live_feed.truncate(6);
                    if has_tags {
                        g.items_completed_rev = g.items_completed_rev.wrapping_add(1);
                    }
                }
            }
        }
        self.scheduler.emit_snapshot_changed();
        Ok((ocr_hits, visual_hits))
    }

    /// Runs OCR watermark + SigLIP 2 visual tagging for all jobs in `queue_id`, invoking
    /// `on_progress` with speed, ETA, and per-file tag updates.
    pub fn tab_extract_watermarks_with_callback(
        &self,
        queue_id: &str,
        mut on_progress: impl FnMut(&TabTagExtractProgress),
    ) -> Result<usize, String> {
        let jobs = self.scheduler.db.list_jobs_for_queue(queue_id)?;
        let (ff_opt, fp_opt) = self.tool_paths();
        let ff = ff_opt.ok_or_else(|| "FFmpeg not configured.".to_string())?;
        let total = jobs.len();
        let mut hits = 0usize;
        let mut completed = 0usize;
        let started_at = std::time::Instant::now();

        for (idx, j) in jobs.into_iter().enumerate() {
            let fname = Path::new(&j.source_path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&j.source_path)
                .to_string();
            let pct_start = if total > 0 {
                (idx as f64 / total as f64) * 98.0
            } else {
                98.0
            };
            let elapsed_now = started_at.elapsed().as_secs_f64();
            let speed_now = if completed >= 1 && elapsed_now >= 0.25 {
                Some(completed as f64 / elapsed_now)
            } else {
                None
            };
            let eta_now = speed_now.and_then(|r| {
                let rem = total.saturating_sub(completed);
                if rem > 0 && r > 0.0 {
                    Some((rem as f64 / r).round() as u64)
                } else {
                    None
                }
            });
            on_progress(&TabTagExtractProgress {
                queue_id: queue_id.to_string(),
                done: idx + 1,
                completed,
                total,
                percent: pct_start,
                speed_per_sec: speed_now,
                eta_secs: eta_now,
                current_file: Some(fname.clone()),
                recent_file: None,
                recent_tags: None,
                active: true,
            });

            let mut video_tags: Vec<String> = Vec::new();
            let mut seen_lower: HashSet<String> = HashSet::new();
            let p = Path::new(&j.source_path);
            if p.exists() {
                if let Ok((fk, aid)) =
                    ensure_path_in_catalog(&self.scheduler.db, p, fp_opt.as_deref())
                {
                    if let Ok(recs) =
                        run_ocr_and_watermark_analysis(&self.scheduler.db, &ff, &fk)
                    {
                        hits += recs.len();
                        for r in &recs {
                            let t = if !r.normalized_text.trim().is_empty() {
                                r.normalized_text.trim().to_string()
                            } else {
                                r.raw_text.trim().to_string()
                            };
                            if !t.is_empty() && seen_lower.insert(t.to_ascii_lowercase()) {
                                video_tags.push(t);
                            }
                        }
                    }
                    if let Ok(vtags) = crate::intelligence::extract_visual_tags_for_file(
                        &self.scheduler.db,
                        &ff,
                        &fk,
                        5,
                    ) {
                        hits += vtags;
                    }
                    for t in crate::intelligence::list_extracted_tags_for_asset(
                        &self.scheduler.db,
                        &aid,
                        8,
                    ) {
                        if seen_lower.insert(t.to_ascii_lowercase()) {
                            video_tags.push(t);
                        }
                    }
                }
            }
            completed += 1;
            let elapsed = started_at.elapsed().as_secs_f64();
            let speed = if completed >= 1 && elapsed >= 0.25 {
                Some(completed as f64 / elapsed)
            } else {
                None
            };
            let eta = speed.and_then(|r| {
                let rem = total.saturating_sub(completed);
                if rem > 0 && r > 0.0 {
                    Some((rem as f64 / r).round() as u64)
                } else {
                    None
                }
            });
            let pct_done = if total > 0 {
                (completed as f64 / total as f64) * 98.0
            } else {
                98.0
            };
            on_progress(&TabTagExtractProgress {
                queue_id: queue_id.to_string(),
                done: completed,
                completed,
                total,
                percent: pct_done,
                speed_per_sec: speed,
                eta_secs: eta,
                current_file: Some(fname.clone()),
                recent_file: Some(fname),
                recent_tags: Some(video_tags),
                active: true,
            });
        }
        on_progress(&TabTagExtractProgress {
            queue_id: queue_id.to_string(),
            done: total,
            completed: total,
            total,
            percent: 100.0,
            speed_per_sec: None,
            eta_secs: None,
            current_file: None,
            recent_file: None,
            recent_tags: None,
            active: false,
        });
        self.scheduler.emit_snapshot_changed();
        Ok(hits)
    }

    pub fn get_visual_tag_custom_vocab(&self) -> Vec<String> {
        get_visual_tag_custom_vocab(&self.scheduler.db)
    }

    pub fn set_visual_tag_custom_vocab(&self, tags: &[String]) -> Result<Vec<String>, String> {
        set_visual_tag_custom_vocab(&self.scheduler.db, tags)
    }

    pub fn accept_candidate_tag(&self, asset_id: &str, tag_name: &str) -> Result<(), String> {
        accept_candidate_tag(&self.scheduler.db, asset_id, tag_name)?;
        self.scheduler.emit_snapshot_changed();
        Ok(())
    }

    pub fn dismiss_candidate_tag(&self, asset_id: &str, tag_name: &str) -> Result<(), String> {
        dismiss_candidate_tag(&self.scheduler.db, asset_id, tag_name)?;
        self.scheduler.emit_snapshot_changed();
        Ok(())
    }

    pub fn tab_suggest_tags(
        &self,
        queue_id: &str,
        auto_index_visual: bool,
    ) -> Result<Vec<TagSuggestionRecord>, String> {
        self.tab_suggest_tags_with_progress(queue_id, auto_index_visual, None)
    }

    pub fn tab_suggest_tags_with_progress(
        &self,
        queue_id: &str,
        auto_index_visual: bool,
        progress: Option<Arc<Mutex<OrganizeOpProgress>>>,
    ) -> Result<Vec<TagSuggestionRecord>, String> {
        self.tab_suggest_tags_controlled(
            queue_id, auto_index_visual, &AtomicBool::new(false), None,
            |phase, done, total| {
                update_org_progress(&progress, phase, done, total, None, "");
            },
        ).map(|report| report.suggestions)
    }

    /// Admission is by tab, not by a preview limit. Read only bounded row
    /// pages, index serially, and checkpoint before each potentially costly file.
    pub fn tab_suggest_tags_controlled(
        &self,
        queue_id: &str,
        auto_index_visual: bool,
        cancel: &AtomicBool,
        pause: Option<&AtomicBool>,
        mut progress: impl FnMut(&str, usize, usize),
    ) -> Result<TagSuggestionReport, String> {
        let mut checkpoint = |phase: &str, done: usize, total: usize| {
            if crate::duplicates::wait_while_paused(cancel, pause) {
                return Err("Tag suggestions stopped.".to_string());
            }
            progress(phase, done, total);
            Ok(())
        };
        let (ff_opt, fp_opt) = self.tool_paths();
        let mut report = TagSuggestionReport::default();
        let mut keys = Vec::new();
        let mut seen = HashSet::new();
        let mut total = None;
        loop {
            let offset = seen.len();
            let page = self.get_tab_job_rows_page(queue_id, None, false, None, offset, 500)?;
            if page.total_count != *total.get_or_insert(page.total_count)
                || (page.items.is_empty() && offset < page.total_count)
            {
                return Err("The file list changed. Run Suggest Tags again.".into());
            }
            for job in page.items {
                checkpoint("Preparing files", seen.len(), page.total_count)?;
                if job.queue_id != queue_id || !seen.insert(job.id.clone()) {
                    return Err("The file list changed. Run Suggest Tags again.".into());
                }
                let path = Path::new(&job.source_path);
                if !path.is_file() {
                    report.skipped.push(format!("{}: file unavailable", path.display()));
                    continue;
                }
                match ensure_path_in_catalog(&self.scheduler.db, path, fp_opt.as_deref()) {
                    Ok((key, _)) => {
                        if !report.job_by_key.contains_key(&key) {
                            keys.push(key.clone());
                            report.job_by_key.insert(key, job.id);
                        }
                    }
                    Err(error) => report.skipped.push(format!("{}: {error}", path.display())),
                }
            }
            if seen.len() >= page.total_count { break; }
        }
        checkpoint("Reading tag history", 0, keys.len())?;
        report.suggestions = suggest_tags_with_checkpoints(
            &self.scheduler.db, ff_opt.as_deref(), &keys, auto_index_visual, 5, checkpoint,
        )?;
        // Different paths may refer to the same asset; offer each tag once.
        let mut unique = HashSet::new();
        report.suggestions.retain(|s| unique.insert((s.asset_id.clone(), s.tag_name.clone())));
        let targets: HashSet<_> = report.suggestions.iter().map(|s| s.file_key.as_str()).collect();
        report.job_by_key.retain(|key, _| targets.contains(key.as_str()));
        Ok(report)
    }

    pub fn tab_tag_resources(
        &self,
        job_ids: &[String],
        tag_names: &[String],
    ) -> Result<usize, String> {
        self.tab_tag_resources_with_source(job_ids, tag_names, "manual")
    }

    pub fn tab_tag_resources_with_source(
        &self,
        job_ids: &[String],
        tag_names: &[String],
        source: &str,
    ) -> Result<usize, String> {
        let (_, fp_opt) = self.tool_paths();
        let mut asset_ids = Vec::new();
        for jid in job_ids {
            if let Some(job) = self.scheduler.db.get_job(jid)? {
                let p = Path::new(&job.source_path);
                if p.is_file() {
                    if let Ok((_, aid)) =
                        ensure_path_in_catalog(&self.scheduler.db, p, fp_opt.as_deref())
                    {
                        asset_ids.push(aid);
                    }
                }
            }
        }
        let clean_tags: Vec<String> = tag_names
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if asset_ids.is_empty() || clean_tags.is_empty() {
            return Ok(0);
        }
        let n = assign_tags_bulk(&self.scheduler.db, &asset_ids, &clean_tags, source, 1.0)?;
        self.scheduler.emit_snapshot_changed();
        Ok(n)
    }

    pub fn tab_untag_resource(&self, job_id: &str, tag_name: &str) -> Result<(), String> {
        tab_untag_resource_in_db(&self.scheduler.db, job_id, tag_name)?;
        self.scheduler.emit_snapshot_changed();
        Ok(())
    }

    pub fn tab_run_face_grouping(&self, queue_id: &str) -> Result<usize, String> {
        self.tab_run_face_grouping_with_progress(queue_id, None)
    }

    pub fn tab_run_face_grouping_with_progress(
        &self,
        queue_id: &str,
        progress: Option<Arc<Mutex<OrganizeOpProgress>>>,
    ) -> Result<usize, String> {
        self.tab_run_face_grouping_with_control(queue_id, progress, None, None)
    }

    pub fn tab_run_face_grouping_with_control(
        &self,
        queue_id: &str,
        progress: Option<Arc<Mutex<OrganizeOpProgress>>>,
        cancel: Option<Arc<AtomicBool>>,
        pause: Option<Arc<AtomicBool>>,
    ) -> Result<usize, String> {
        if !is_face_grouping_enabled(&self.scheduler.db)? {
            return Err(
                "Anonymous Face Grouping is disabled. Enable opt-in Face Grouping in Settings first."
                    .to_string(),
            );
        }
        let jobs = self.scheduler.db.list_jobs_for_queue(queue_id)?;
        let (ff_opt, fp_opt) = self.tool_paths();
        let ff = ff_opt.ok_or_else(|| "FFmpeg not configured.".to_string())?;
        let total = jobs.len();
        let mut fkeys = Vec::new();
        let mut skipped_missing = 0usize;
        let mut skipped_errors: Vec<String> = Vec::new();
        for (idx, j) in jobs.into_iter().enumerate() {
            while pause
                .as_ref()
                .is_some_and(|p| p.load(Ordering::Relaxed))
                && !cancel
                    .as_ref()
                    .is_some_and(|c| c.load(Ordering::Relaxed))
            {
                std::thread::sleep(std::time::Duration::from_millis(80));
            }
            if cancel
                .as_ref()
                .is_some_and(|c| c.load(Ordering::Relaxed))
            {
                return Err("People detection canceled.".to_string());
            }
            let fname = Path::new(&j.source_path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&j.source_path)
                .to_string();
            let pct = if total > 0 {
                ((idx + 1) as f64 / total as f64) * 45.0
            } else {
                45.0
            };
            update_org_progress(
                &progress,
                "Preparing files",
                idx + 1,
                total,
                Some(pct),
                fname.clone(),
            );
            let p = Path::new(&j.source_path);
            if !p.is_file() {
                skipped_missing += 1;
                continue;
            }
            match ensure_path_in_catalog(&self.scheduler.db, p, fp_opt.as_deref()) {
                Ok((fk, _)) => fkeys.push(fk),
                Err(e) => skipped_errors.push(format!("{fname}: {e}")),
            }
        }
        if cancel
            .as_ref()
            .is_some_and(|c| c.load(Ordering::Relaxed))
        {
            return Err("People detection canceled.".to_string());
        }
        if fkeys.is_empty() {
            if total == 0 {
                return Ok(0);
            }
            let mut reasons = Vec::new();
            if skipped_missing > 0 {
                reasons.push(format!("{skipped_missing} offline/missing"));
            }
            if !skipped_errors.is_empty() {
                reasons.push(format!(
                    "{} failed catalog prep ({})",
                    skipped_errors.len(),
                    skipped_errors[0]
                ));
            }
            return Err(format!(
                "No usable files available for face detection ({}).",
                reasons.join(", ")
            ));
        }
        update_org_progress(
            &progress,
            "Detecting & clustering faces",
            fkeys.len(),
            total,
            Some(65.0),
            format!("{} file(s)", fkeys.len()),
        );
        let mut total_obs = 0usize;
        for (i, fk) in fkeys.iter().enumerate() {
            while pause
                .as_ref()
                .is_some_and(|p| p.load(Ordering::Relaxed))
                && !cancel
                    .as_ref()
                    .is_some_and(|c| c.load(Ordering::Relaxed))
            {
                std::thread::sleep(std::time::Duration::from_millis(80));
            }
            if cancel
                .as_ref()
                .is_some_and(|c| c.load(Ordering::Relaxed))
            {
                self.scheduler.emit_snapshot_changed();
                return Err(format!(
                    "People detection canceled after {i}/{} files ({total_obs} observations saved).",
                    fkeys.len()
                ));
            }
            let pct = 50.0 + ((i + 1) as f64 / fkeys.len().max(1) as f64) * 50.0;
            update_org_progress(
                &progress,
                "Detecting & clustering faces",
                i + 1,
                fkeys.len(),
                Some(pct),
                format!("{} / {} file(s)", i + 1, fkeys.len()),
            );
            total_obs += run_face_grouping_for_files(&self.scheduler.db, &ff, std::slice::from_ref(fk))?;
        }
        self.scheduler.emit_snapshot_changed();
        Ok(total_obs)
    }

    pub fn tab_label_face_and_tag(
        &self,
        queue_id: &str,
        group_id: &str,
        label: &str,
    ) -> Result<usize, String> {
        let clean = label.trim().to_string();
        if clean.is_empty() {
            return Err("Person name cannot be empty.".to_string());
        }
        label_face_group(&self.scheduler.db, group_id, &clean)?;
        let obs = list_face_observations(&self.scheduler.db, group_id)?;
        let obs_paths: HashSet<String> = obs.iter().map(|o| o.path.clone()).collect();
        let jobs = self.scheduler.db.list_jobs_for_queue(queue_id)?;
        let matched_job_ids: Vec<String> = jobs
            .into_iter()
            .filter(|j| {
                obs_paths.contains(&j.source_path)
                    || obs_paths.contains(&normalize_display_path(Path::new(&j.source_path)))
            })
            .map(|j| j.id)
            .collect();
        let tag = if clean.contains(':') {
            clean
        } else {
            format!("person:{clean}")
        };
        self.tab_tag_resources(&matched_job_ids, &[tag])
    }

    #[allow(clippy::too_many_arguments)]
    pub fn tab_move_by_tag(
        &self,
        queue_id: &str,
        tag_name: &str,
        dest_dir: &str,
        copy_only: bool,
        dry_run: bool,
        preserve_subfolders: bool,
        collision_policy: &str,
        plan_id: Option<&str>,
    ) -> Result<MoveByTagResult, String> {
        if dry_run {
            let overview = self.tab_get_organize_overview(queue_id)?;
            return preview_tab_move_by_tag(
                &self.scheduler.db,
                queue_id,
                tag_name,
                dest_dir,
                copy_only,
                preserve_subfolders,
                collision_policy,
                &overview.job_tags,
            );
        }
        let _guard = self.scheduler.cleanup_lock.lock();
        let pid = plan_id
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| "Preview plan required before moving/copying files.".to_string())?;
        let res = execute_tab_move_by_tag_plan(&self.scheduler.db, pid)?;
        if res.moved_count > 0 || res.retained_count > 0 {
            self.scheduler.emit_snapshot_changed();
        }
        Ok(res)
    }

    pub fn get_ocr_engine_status(&self) -> Result<OcrEngineStatus, String> {
        get_ocr_engine_status(&self.scheduler.db)
    }

    pub fn set_ocr_engine_mode(&self, mode: &str) -> Result<OcrEngineStatus, String> {
        set_ocr_engine_mode(&self.scheduler.db, mode)
    }

    pub fn download_ppocrv6_models(&self) -> Result<OcrEngineStatus, String> {
        download_ppocrv6_models(&self.scheduler.db)
    }

    pub fn ocr_list_detections(
        &self,
        review_status: Option<&str>,
    ) -> Result<Vec<OcrDetectionRecord>, String> {
        list_ocr_detections(&self.scheduler.db, review_status)
    }

    pub fn ocr_review_batch(
        &self,
        detection_ids: &[String],
        approve: bool,
        tag_prefix: Option<&str>,
    ) -> Result<usize, String> {
        review_ocr_detections_batch(&self.scheduler.db, detection_ids, approve, tag_prefix)
    }

    pub fn ocr_list_creator_aliases(&self) -> Result<HashMap<String, String>, String> {
        get_creator_aliases(&self.scheduler.db)
    }

    pub fn ocr_save_creator_alias(&self, alias: &str, canonical: &str) -> Result<(), String> {
        save_creator_alias(&self.scheduler.db, alias, canonical)
    }

    pub fn vision_get_engine_status(&self) -> Result<VisionEngineStatus, String> {
        get_vision_engine_status(&self.scheduler.db)
    }

    pub fn vision_set_engine_mode(&self, mode: &str) -> Result<VisionEngineStatus, String> {
        set_vision_engine_mode(&self.scheduler.db, mode)
    }

    pub fn vision_download_model(&self) -> Result<VisionEngineStatus, String> {
        download_vision_model(&self.scheduler.db)
    }

    pub fn semantic_index_files(&self, file_keys: &[String]) -> Result<usize, String> {
        let (total, failed) = self.semantic_index_files_with_errors(file_keys)?;
        if total == 0 && !failed.is_empty() {
            return Err(format!(
                "Semantic indexing failed for all {} file(s): {}",
                failed.len(),
                failed.iter().take(3).map(|(k, e)| format!("{k}: {e}")).collect::<Vec<_>>().join("; ")
            ));
        }
        Ok(total)
    }

    pub fn semantic_index_files_with_errors(
        &self,
        file_keys: &[String],
    ) -> Result<(usize, Vec<(String, String)>), String> {
        let (ff, _) = self.tool_paths();
        let ff = ff.ok_or_else(|| "FFmpeg not configured.".to_string())?;
        let mut total = 0usize;
        let mut failed: Vec<(String, String)> = Vec::new();
        for fk in file_keys {
            match index_semantic_embeddings(&self.scheduler.db, &ff, fk) {
                Ok(n) => total += n,
                Err(e) => failed.push((fk.clone(), e)),
            }
        }
        Ok((total, failed))
    }

    pub fn semantic_search(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<SemanticSearchHit>, String> {
        semantic_media_search(&self.scheduler.db, query, None, limit)
    }

    pub fn dismiss_tag_suggestion(&self, asset_id: &str, tag_name: &str) -> Result<(), String> {
        dismiss_tag_suggestion(&self.scheduler.db, asset_id, tag_name)
    }

    pub fn faces_get_enabled(&self) -> Result<bool, String> {
        is_face_grouping_enabled(&self.scheduler.db)
    }

    pub fn faces_set_enabled(&self, enabled: bool) -> Result<(), String> {
        set_face_grouping_enabled(&self.scheduler.db, enabled)
    }

    pub fn faces_get_engine_status(&self) -> Result<FaceEngineStatus, String> {
        get_face_engine_status(&self.scheduler.db)
    }

    pub fn faces_set_engine_mode(&self, mode: &str) -> Result<FaceEngineStatus, String> {
        set_face_engine_mode(&self.scheduler.db, mode)
    }

    pub fn faces_download_models(&self) -> Result<FaceEngineStatus, String> {
        download_face_models(&self.scheduler.db, None)
    }

    pub fn faces_list_groups(&self) -> Result<Vec<FaceGroupRecord>, String> {
        list_face_groups(&self.scheduler.db)
    }

    pub fn faces_list_observations(
        &self,
        group_id: &str,
    ) -> Result<Vec<FaceObservationRecord>, String> {
        list_face_observations(&self.scheduler.db, group_id)
    }

    pub fn faces_merge_groups(&self, source_id: &str, target_id: &str) -> Result<(), String> {
        merge_face_groups(&self.scheduler.db, source_id, target_id)
    }

    pub fn faces_split_observation(&self, observation_id: &str) -> Result<String, String> {
        split_face_observation(&self.scheduler.db, observation_id)
    }

    pub fn faces_exclude_observation(&self, observation_id: &str) -> Result<(), String> {
        exclude_face_observation(&self.scheduler.db, observation_id)
    }

    pub fn faces_purge_all_biometrics(&self) -> Result<usize, String> {
        purge_all_biometric_data(&self.scheduler.db)
    }

    pub fn analyze_black_frozen(&self, file_key: &str) -> Result<BlackFrozenReport, String> {
        let (ff, _) = self.tool_paths();
        let ff = ff.ok_or_else(|| "FFmpeg not configured.".to_string())?;
        detect_black_and_frozen_frames(&self.scheduler.db, &ff, file_key)
    }

    pub fn llm_get_config(&self) -> Result<LlmConfig, String> {
        get_llm_config(&self.scheduler.db)
    }

    pub fn llm_save_config(&self, cfg: &LlmConfig) -> Result<(), String> {
        save_llm_config(&self.scheduler.db, cfg)
    }

    pub fn llm_propose_organization(
        &self,
        instruction: &str,
        file_keys: &[String],
    ) -> Result<LlmOrganizationProposal, String> {
        generate_llm_organization_proposal(&self.scheduler.db, instruction, file_keys)
    }
}

#[cfg(test)]
mod suggestion_control_tests {
    use super::*;

    #[test]
    fn tag_suggestions_process_the_tail_and_honor_stop_between_files() {
        let root = tempfile::tempdir().unwrap();
        let service = AppService::new_for_test(root.path().join("app")).unwrap();
        let q = crate::app_service::new_default_tab(
            "tags".into(), "Tags".into(), 0, TabType::Organize,
        );
        service.scheduler.db.upsert_queue(&q).unwrap();
        let jobs: Vec<_> = (0..502).map(|i| {
            let name = format!("clip_{i}.mp4");
            let mut job = crate::app_service::build_mock_job(
                &q.id, "fixture", i, &name, "h264", 64, 64, 2.0, 5000, 100,
                JobStatus::Listed, &q.recipe, 0,
            );
            job.source_path = root.path().join(&name).to_string_lossy().into_owned();
            job
        }).collect();
        let reference = root.path().join("tagged_reference.mp4");
        std::fs::write(&reference, b"tagged reference fixture").unwrap();
        let (_, asset) = ensure_path_in_catalog(&service.scheduler.db, &reference, None).unwrap();
        assign_tags_bulk(&service.scheduler.db, &[asset], &["test".into()], "manual", 1.0).unwrap();
        std::fs::write(&jobs[501].source_path, b"last video fixture").unwrap();
        service.scheduler.db.upsert_jobs_batch(&jobs).unwrap();
        let stop = AtomicBool::new(false);
        let mut scored = 0;
        let report = service.tab_suggest_tags_controlled(&q.id, false, &stop, None, |phase, _, total| {
            if phase == "Scoring tags" { scored = total; }
        }).unwrap();
        assert_eq!(report.skipped.len(), 501);
        assert_eq!(scored, 1, "only the file beyond the first database page exists");
        let mut visited = 0;
        let result = service.tab_suggest_tags_controlled(&q.id, false, &stop, None, |_, done, _| {
            visited += 1;
            if done == 121 { stop.store(true, Ordering::Relaxed); }
        });
        assert_eq!(result.err().as_deref(), Some("Tag suggestions stopped."));
        assert_eq!(visited, 122);
    }
}
