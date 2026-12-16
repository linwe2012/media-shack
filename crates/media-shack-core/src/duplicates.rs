use crate::analysis::{apply_no_window, extract_sampled_frames, SamplingMode};
use crate::catalog::{query_catalog, to_long_fs_path, CatalogEntry, CatalogFilter};
use crate::db::Database;
use crate::organize::assign_tags_bulk;
use crate::platform::{capture_file_identity, capture_file_stat_identity};
use chrono::Utc;
use rayon::prelude::*;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use uuid::Uuid;

pub const PERCEPTUAL_ALGO_VERSION: &str = "phash_dhash_v1";
pub const SIMILARIO_ALGO_VERSION: &str = "similario_3ddct_v1";
pub const STREAM_HASH_ALGO_VERSION: &str = "normalized_stream_md5_v2";

pub type DuplicateProgressCb = Arc<dyn Fn(&str, f64, usize, usize, &str) + Send + Sync>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimedPerceptualHash {
    pub timestamp_secs: f64,
    pub phash: u64,
    pub dhash: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DuplicateScanSummary {
    pub exact_groups_found: usize,
    pub equivalent_pairs_found: usize,
    pub perceptual_pairs_found: usize,
    pub partial_overlaps_found: usize,
    pub bytes_hashed: u64,
    pub elapsed_ms: u128,
    #[serde(default)]
    pub canceled: bool,
    #[serde(default)]
    pub reduced_coverage_buckets: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuplicateMember {
    pub entry: CatalogEntry,
    pub suggested_keep: bool,
    pub keep_reason: String,
    pub relationship_note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuplicateEdgeInfo {
    pub id: String,
    pub file_key_a: String,
    pub file_key_b: String,
    pub match_kind: String, // exact | equivalent_stream | perceptual | partial_overlap
    pub confidence: f64,
    pub overlap_start_a: Option<f64>,
    pub overlap_end_a: Option<f64>,
    pub overlap_start_b: Option<f64>,
    pub overlap_end_b: Option<f64>,
    pub overlap_pct_a: Option<f64>,
    pub overlap_pct_b: Option<f64>,
    pub details_json: Option<String>,
    pub review_status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuplicateGroup {
    pub group_id: String,
    pub match_kind: String,
    pub confidence: f64,
    pub estimated_savings_bytes: u64,
    pub members: Vec<DuplicateMember>,
    pub edges: Vec<DuplicateEdgeInfo>,
}

pub fn compute_file_hashes(
    path: &Path,
    also_sha256: bool,
) -> Result<(String, Option<String>), String> {
    let mut f = File::open(to_long_fs_path(path)).map_err(|e| format!("Open failed: {e}"))?;
    let mut b3 = blake3::Hasher::new();
    let mut s2 = if also_sha256 {
        Some(Sha256::new())
    } else {
        None
    };
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| format!("Read failed: {e}"))?;
        if n == 0 {
            break;
        }
        b3.update(&buf[..n]);
        if let Some(ref mut sh) = s2 {
            sh.update(&buf[..n]);
        }
    }
    let b3_hex = b3.finalize().to_hex().to_string();
    let s2_hex = s2.map(|sh| format!("{:x}", sh.finalize()));
    Ok((b3_hex, s2_hex))
}

/// Pipeline:
/// 1. Group online files by size_bytes
/// 2. Exclude singletons
/// 3. Sub-group by partial head_hash
/// 4. Deduplicate hard-linked files sharing (volume_id, os_file_id)
/// 5. Bounded-parallel BLAKE3 (+ optional SHA-256) hashing with persistent cache
/// 6. Persist verified exact duplicate edges
pub fn detect_exact_duplicates(
    db: &Database,
    also_sha256: bool,
    max_workers: usize,
    cancel_flag: &Arc<AtomicBool>,
) -> Result<(usize, u64), String> {
    detect_exact_duplicates_with_progress(db, also_sha256, max_workers, cancel_flag, None)
}

const DUPLICATE_SCAN_PAGE_SIZE: usize = 50_000;

fn load_all_online_entries_paged(
    db: &Database,
    media_type: Option<&str>,
) -> Result<Vec<CatalogEntry>, String> {
    let mut all = Vec::new();
    let mut offset = 0usize;
    loop {
        let page = query_catalog(
            db,
            &CatalogFilter {
                media_type: media_type.map(str::to_string),
                online_only: Some(true),
                limit: Some(DUPLICATE_SCAN_PAGE_SIZE),
                offset: Some(offset),
                ..Default::default()
            },
        )?;
        let count = page.items.len();
        all.extend(page.items);
        offset += count;
        if count < DUPLICATE_SCAN_PAGE_SIZE || offset >= page.total_count {
            break;
        }
    }
    Ok(all)
}

struct ExactScanEntry {
    file_key: String,
    path: String,
    volume_id: String,
    os_file_id: String,
    size_bytes: u64,
    mtime_ns: i64,
    head_hash: String,
    blake3_hash: Option<String>,
    is_online: bool,
}

/// Use the same current online locations as the catalog, without its counts,
/// presentation fields, or per-row tag queries. Read in one SQLite statement so
/// a concurrent catalog update cannot shift rows between offset-based pages.
fn load_exact_scan_entries(db: &Database, only_hashed: bool) -> Result<Vec<ExactScanEntry>, String> {
    let conn = db.lock_conn()?;
    let predicate = if only_hashed { " AND mf.blake3_hash IS NOT NULL" } else { "" };
    let mut stmt = conn.prepare(&format!(
        "SELECT mf.file_key, fl.path, mf.volume_id, mf.os_file_id,
                mf.size_bytes, mf.mtime_ns, mf.head_hash, mf.blake3_hash
         FROM file_locations fl
         JOIN media_files mf ON mf.file_key = fl.file_key
         JOIN media_assets ma ON ma.asset_id = mf.asset_id
         WHERE fl.is_current = 1 AND fl.is_online = 1 AND mf.is_online = 1{predicate}
         ORDER BY fl.filename ASC"
    )).map_err(|e| e.to_string())?;
    let rows = stmt.query_map([], |r| Ok(ExactScanEntry {
        file_key: r.get(0)?,
        path: r.get(1)?,
        volume_id: r.get(2)?,
        os_file_id: r.get(3)?,
        size_bytes: r.get::<_, i64>(4)?.max(0) as u64,
        mtime_ns: r.get(5)?,
        head_hash: r.get(6)?,
        blake3_hash: r.get(7)?,
        is_online: true,
    })).map_err(|e| e.to_string())?;
    rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
}

pub fn detect_exact_duplicates_with_progress(
    db: &Database,
    also_sha256: bool,
    max_workers: usize,
    cancel_flag: &Arc<AtomicBool>,
    progress_cb: Option<&DuplicateProgressCb>,
) -> Result<(usize, u64), String> {
    detect_exact_duplicates_with_progress_controlled(
        db,
        also_sha256,
        max_workers,
        cancel_flag,
        None,
        progress_cb,
    )
}

pub fn detect_exact_duplicates_with_progress_controlled(
    db: &Database,
    also_sha256: bool,
    max_workers: usize,
    cancel_flag: &Arc<AtomicBool>,
    pause_flag: Option<&Arc<AtomicBool>>,
    progress_cb: Option<&DuplicateProgressCb>,
) -> Result<(usize, u64), String> {
    let mut entries = load_exact_scan_entries(db, false)?;
    refresh_changed_duplicate_signatures(db, &mut entries, cancel_flag)?;
    entries.retain(|entry| entry.is_online);

    // Step 1 & 3: group by (size_bytes, head_hash)
    let mut buckets: HashMap<(u64, String), Vec<ExactScanEntry>> = HashMap::new();
    for e in entries {
        if e.size_bytes == 0 {
            continue;
        }
        buckets
            .entry((e.size_bytes, e.head_hash.clone()))
            .or_default()
            .push(e);
    }

    // Collect candidate files needing full BLAKE3 hash (avoiding redundant reads of hard links)
    let mut to_hash: Vec<(String, String, String, String)> = Vec::new(); // (file_key, path, vol, os_id)
    let mut seen_physical_ids: HashSet<(String, String)> = HashSet::new();

    for (_, grp) in buckets {
        // Two aliases of one physical file do not collide. An unknown
        // physical identity cannot safely be collapsed with another path.
        let unique_physical: HashSet<_> = grp.iter()
            .map(|e| if e.volume_id.is_empty() || e.os_file_id.is_empty() {
                (None, e.path.as_str())
            } else {
                (Some(e.volume_id.as_str()), e.os_file_id.as_str())
            })
            .collect();
        if unique_physical.len() < 2 {
            continue;
        }
        for e in &grp {
            let unique = e.volume_id.is_empty() || e.os_file_id.is_empty()
                || seen_physical_ids.insert((e.volume_id.clone(), e.os_file_id.clone()));
            if e.blake3_hash.is_none() && unique {
                to_hash.push((
                    e.file_key.clone(),
                    e.path.clone(),
                    e.volume_id.clone(),
                    e.os_file_id.clone(),
                ));
            }
        }
    }

    let total_to_hash = to_hash.len();
    if let Some(cb) = progress_cb {
        cb("Exact hashing", 5.0, 0, total_to_hash, "");
    }
    let done_counter = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let bytes_hashed = Arc::new(AtomicU64::new(0));
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(max_workers.clamp(1, 8))
        .build()
        .map_err(|e| e.to_string())?;

    let hashed_results: Vec<(String, String, String, String, Option<String>)> =
        pool.install(|| {
            to_hash
                .par_iter()
                .filter_map(|(fkey, path, vol, oid)| {
                    if wait_while_paused(cancel_flag, pause_flag.map(|p| p.as_ref())) {
                        return None;
                    }
                    let p = Path::new(path);
                    let sz = std::fs::metadata(to_long_fs_path(p))
                        .map(|m| m.len())
                        .unwrap_or(0);
                    let out = if let Ok((b3, s2)) = compute_file_hashes(p, also_sha256) {
                        bytes_hashed.fetch_add(sz, Ordering::Relaxed);
                        Some((fkey.clone(), vol.clone(), oid.clone(), b3, s2))
                    } else {
                        None
                    };
                    let done_now = done_counter.fetch_add(1, Ordering::Relaxed) + 1;
                    if let Some(cb) = progress_cb {
                        let frac = if total_to_hash > 0 {
                            done_now as f64 / total_to_hash as f64
                        } else {
                            1.0
                        };
                        let fname = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                        cb(
                            "Exact hashing",
                            5.0 + frac * 30.0,
                            done_now,
                            total_to_hash,
                            fname,
                        );
                    }
                    out
                })
                .collect()
        });

    // Persist computed hashes across all hard-linked siblings sharing (volume_id, os_file_id)
    let now = Utc::now().timestamp();
    if !hashed_results.is_empty() {
        let mut conn = db.lock_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        {
            let mut update = tx.prepare(
                "UPDATE media_files SET
                    blake3_hash = ?1,
                    sha256_hash = COALESCE(?2, sha256_hash),
                    analysis_level = MAX(analysis_level, 3),
                    updated_at = ?3
                 WHERE volume_id = ?4 AND os_file_id = ?5",
            ).map_err(|e| e.to_string())?;
            for (_fkey, vol, oid, b3, s2) in &hashed_results {
                update.execute(params![b3, s2, now, vol, oid]).map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
    }

    // Re-read after persisting to include cached hashes and hard-link updates.
    let refreshed = load_exact_scan_entries(db, true)?;
    let mut by_b3: HashMap<String, Vec<ExactScanEntry>> = HashMap::new();
    for e in refreshed {
        if let Some(ref b3) = e.blake3_hash {
            by_b3.entry(b3.clone()).or_default().push(e);
        }
    }

    let mut exact_groups = 0usize;
    let mut conn = db.lock_conn()?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    {
        let mut upsert_edge = tx.prepare(
            "INSERT INTO similarity_edges (
                id, file_key_a, file_key_b, match_kind, confidence, details_json, review_status, created_at
             ) VALUES (?1, ?2, ?3, 'exact', 1.0, ?4, 'pending', ?5)
             ON CONFLICT(file_key_a, file_key_b, match_kind) DO UPDATE SET
                confidence = 1.0, details_json = excluded.details_json
             WHERE similarity_edges.confidence IS NOT excluded.confidence
                OR similarity_edges.details_json IS NOT excluded.details_json",
        ).map_err(|e| e.to_string())?;
        for (b3, grp) in by_b3 {
            if grp.len() < 2 {
                continue;
            }
            exact_groups += 1;
            let anchor = &grp[0].file_key;
            for other in &grp[1..] {
                let (a, b) = ordered_pair(anchor, &other.file_key);
                let same_physical =
                    grp[0].volume_id == other.volume_id && grp[0].os_file_id == other.os_file_id;
                let details = serde_json::json!({
                    "blake3": b3,
                    "hard_linked": same_physical
                })
                .to_string();
                upsert_edge.execute(params![Uuid::new_v4().to_string(), a, b, details, now])
                    .map_err(|e| e.to_string())?;
            }
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok((exact_groups, bytes_hashed.load(Ordering::Relaxed)))
}

/// An exact group is stored as a star, not as all pairwise edges. If its
/// pivot disappears, preserve the relation between the known surviving copies.
pub(crate) fn reanchor_retired_exact_members(
    tx: &rusqlite::Transaction<'_>,
    retired: &[String],
    now: i64,
) -> Result<(), String> {
    let err = |e: rusqlite::Error| e.to_string();
    let mut neighbors = tx.prepare(
        "SELECT DISTINCT peer.file_key, peer.blake3_hash, peer.volume_id, peer.os_file_id
         FROM similarity_edges edge
         JOIN media_files lost ON lost.file_key = ?1
         JOIN media_files peer ON peer.file_key =
             CASE WHEN edge.file_key_a = ?1 THEN edge.file_key_b ELSE edge.file_key_a END
         WHERE (edge.file_key_a = ?1 OR edge.file_key_b = ?1)
           AND edge.match_kind = 'exact' AND edge.review_status != 'dismissed'
           AND peer.blake3_hash = lost.blake3_hash AND peer.size_bytes = lost.size_bytes
           AND EXISTS (SELECT 1 FROM file_locations WHERE file_key = peer.file_key AND is_current = 1)
         ORDER BY peer.file_key",
    ).map_err(err)?;
    let mut insert = tx.prepare(
        "INSERT INTO similarity_edges
            (id, file_key_a, file_key_b, match_kind, confidence, details_json, created_at)
         VALUES (?1, ?2, ?3, 'exact', 1.0, ?4, ?5)
         ON CONFLICT(file_key_a, file_key_b, match_kind) DO NOTHING",
    ).map_err(err)?;
    for key in retired {
        let members = neighbors.query_map(params![key], |row| Ok((
            row.get::<_, String>(0)?, row.get::<_, String>(1)?,
            row.get::<_, String>(2)?, row.get::<_, String>(3)?,
        ))).map_err(err)?.collect::<Result<Vec<_>, _>>().map_err(err)?;
        let Some((anchor, hash, volume, file)) = members.first() else { continue };
        for (peer, _, peer_volume, peer_file) in &members[1..] {
            let details = serde_json::json!({
                "blake3": hash,
                "hard_linked": volume == peer_volume && file == peer_file,
            }).to_string();
            insert.execute(params![Uuid::new_v4().to_string(), anchor, peer, details, now]).map_err(err)?;
        }
    }
    Ok(())
}

/// Re-stat online catalog entries before reusing cached exact hashes. If a file's
/// native identity or metadata changed since the last catalog scan, refresh its
/// cheap head/tail signature and invalidate byte-derived duplicate caches/edges.
fn refresh_changed_duplicate_signatures(
    db: &Database,
    entries: &mut [ExactScanEntry],
    cancel_flag: &Arc<AtomicBool>,
) -> Result<(), String> {
    let mut changed = Vec::new();
    let mut missing = Vec::new();
    for entry in entries.iter_mut() {
        if cancel_flag.load(Ordering::Relaxed) {
            return Err("Duplicate scan canceled while refreshing file identities.".into());
        }
        match capture_file_stat_identity(Path::new(&entry.path)) {
            Ok(stat)
                if stat.volume_id == entry.volume_id
                    && stat.file_id == entry.os_file_id
                    && stat.size_bytes == entry.size_bytes
                    && stat.mtime_ns == entry.mtime_ns => {}
            Ok(stat) => {
                let fingerprint = capture_file_identity(Path::new(&entry.path))?;
                let content_changed = entry.size_bytes != stat.size_bytes
                    || entry.mtime_ns != stat.mtime_ns
                    || entry.size_bytes != fingerprint.size_bytes
                    || entry.head_hash != fingerprint.head_hash;
                entry.volume_id = fingerprint.volume_id.clone();
                entry.os_file_id = fingerprint.file_id.clone();
                entry.size_bytes = fingerprint.size_bytes;
                entry.mtime_ns = fingerprint.mtime_ns;
                entry.head_hash = fingerprint.head_hash.clone();
                if content_changed {
                    entry.blake3_hash = None;
                }
                changed.push((entry.file_key.clone(), fingerprint, content_changed));
            }
            Err(_) => {
                entry.is_online = false;
                missing.push((entry.file_key.clone(), entry.path.clone()));
            }
        }
    }
    if cancel_flag.load(Ordering::Relaxed) {
        return Err("Duplicate scan canceled while refreshing file identities.".into());
    }
    if changed.is_empty() && missing.is_empty() {
        return Ok(());
    }

    let now = Utc::now().timestamp();
    let mut conn = db.lock_conn()?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    for (file_key, fp, content_changed) in changed {
        if !content_changed {
            // Identity-only remount change (volume_id/os_file_id shifted while size, mtime,
            // and head_hash match): refresh mount identity without wiping cached hashes/edges.
            tx.execute(
                "UPDATE media_files SET volume_id = ?1, os_file_id = ?2, link_count = ?3,
                    updated_at = ?4
                 WHERE file_key = ?5",
                params![fp.volume_id, fp.file_id, fp.link_count as i64, now, file_key],
            )
            .map_err(|e| e.to_string())?;
            continue;
        }
        tx.execute(
            "UPDATE media_files SET volume_id = ?1, os_file_id = ?2, size_bytes = ?3,
                mtime_ns = ?4, head_hash = ?5, link_count = ?6, blake3_hash = NULL,
                sha256_hash = NULL, analysis_level = 0,
                analysis_unverified = 0,
                integrity_status = 'unverified',
                content_revision = COALESCE(content_revision, 1) + 1,
                updated_at = ?7
             WHERE file_key = ?8",
            params![fp.volume_id, fp.file_id, fp.size_bytes as i64, fp.mtime_ns,
                fp.head_hash, fp.link_count as i64, now, file_key],
        )
        .map_err(|e| e.to_string())?;
        tx.execute(
            "DELETE FROM similarity_edges WHERE file_key_a = ?1 OR file_key_b = ?1",
            params![file_key],
        )
        .map_err(|e| e.to_string())?;
        tx.execute(
            "DELETE FROM fingerprints WHERE file_key = ?1",
            params![file_key],
        )
        .map_err(|e| e.to_string())?;
        tx.execute(
            "INSERT INTO fingerprints (id, file_key, fp_type, algo_version, value_text, created_at)
             VALUES (?1, ?2, 'head_tail', 'fnv64_v1', ?3, ?4)
             ON CONFLICT(file_key, fp_type, algo_version) DO UPDATE SET value_text = excluded.value_text",
            params![Uuid::new_v4().to_string(), file_key, fp.head_hash, now],
        )
        .map_err(|e| e.to_string())?;
        for table in ["analysis_results", "media_embeddings", "ocr_detections", "face_observations"] {
            tx.execute(&format!("DELETE FROM {table} WHERE file_key = ?1"), params![file_key])
                .map_err(|e| e.to_string())?;
        }
    }
    for (file_key, path) in missing {
        tx.execute(
            "UPDATE media_files SET is_online = 0, updated_at = ?1 WHERE file_key = ?2",
            params![now, file_key],
        )
        .map_err(|e| e.to_string())?;
        tx.execute(
            "UPDATE file_locations SET is_online = 0 WHERE file_key = ?1 AND path = ?2",
            params![file_key, path],
        )
        .map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())
}

fn ordered_pair<'a>(x: &'a str, y: &'a str) -> (&'a str, &'a str) {
    if x <= y {
        (x, y)
    } else {
        (y, x)
    }
}

/// Compute normalized encoded-stream hashes using FFmpeg `-f md5 -` with Annex-B normalization
/// for H.264/HEVC so container extradata, timebases, and side-data do not break remux matching.
pub fn compute_encoded_stream_hashes_with_codec(
    ffmpeg_path: &Path,
    path: &Path,
    video_codec: Option<&str>,
) -> Result<(String, Option<String>, Option<String>), String> {
    let src = to_long_fs_path(path);
    let run_map = |map_spec: &str, bsf: Option<&str>| -> Option<String> {
        let mut cmd = Command::new(ffmpeg_path);
        cmd.args([
            "-hide_banner",
            "-v",
            "error",
            "-protocol_whitelist",
            "file,pipe",
            "-i",
        ])
        .arg(&src)
        .args(["-map", map_spec, "-c", "copy"]);
        if let Some(filter) = bsf {
            cmd.args(["-bsf:v", filter]);
        }
        cmd.args(["-f", "md5", "-"]);
        apply_no_window(&mut cmd);
        let out = cmd.output().ok()?;
        if !out.status.success() {
            return None;
        }
        let txt = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if txt.is_empty() {
            None
        } else {
            Some(txt)
        }
    };

    let bsf = video_codec.and_then(|c| {
        let lower = c.to_ascii_lowercase();
        if lower.contains("h264") || lower.contains("avc") {
            Some("h264_mp4toannexb")
        } else if lower.contains("hevc")
            || lower.contains("h265")
            || lower.contains("hev")
            || lower.contains("hvc")
        {
            Some("hevc_mp4toannexb")
        } else {
            None
        }
    });

    let video_hash = run_map("0:v:0", bsf)
        .or_else(|| {
            if bsf.is_some() {
                run_map("0:v:0", None)
            } else {
                None
            }
        })
        .ok_or_else(|| "No moving video stream hash available".to_string())?;
    let audio_hash = run_map("0:a", None);
    let sub_hash = run_map("0:s", None);
    Ok((video_hash, audio_hash, sub_hash))
}

pub fn compute_encoded_stream_hashes(
    ffmpeg_path: &Path,
    path: &Path,
) -> Result<(String, Option<String>, Option<String>), String> {
    compute_encoded_stream_hashes_with_codec(ffmpeg_path, path, None)
}

/// Detect equivalent encoded media (remuxed containers, same video + different audio/subtitles/metadata).
pub fn detect_equivalent_encoded_media(
    db: &Database,
    ffmpeg_path: &Path,
    cancel_flag: &Arc<AtomicBool>,
) -> Result<usize, String> {
    detect_equivalent_encoded_media_with_progress(db, ffmpeg_path, cancel_flag, None)
}

pub fn detect_equivalent_encoded_media_with_progress(
    db: &Database,
    ffmpeg_path: &Path,
    cancel_flag: &Arc<AtomicBool>,
    progress_cb: Option<&DuplicateProgressCb>,
) -> Result<usize, String> {
    detect_equivalent_encoded_media_with_progress_controlled(
        db,
        ffmpeg_path,
        cancel_flag,
        None,
        progress_cb,
    )
}

pub fn detect_equivalent_encoded_media_with_progress_controlled(
    db: &Database,
    ffmpeg_path: &Path,
    cancel_flag: &Arc<AtomicBool>,
    pause_flag: Option<&Arc<AtomicBool>>,
    progress_cb: Option<&DuplicateProgressCb>,
) -> Result<usize, String> {
    let entries = load_all_online_entries_paged(db, Some("video"))?;
    let stream_cache: HashMap<String, String> = {
        let conn = db.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT file_key, value_text FROM fingerprints
                 WHERE fp_type = 'stream_hash' AND algo_version = ?1",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt.query_map(params![STREAM_HASH_ALGO_VERSION], |row| {
            Ok((row.get(0)?, row.get::<_, Option<String>>(1)?.unwrap_or_default()))
        })
        .map_err(|e| e.to_string())?;
        rows.collect::<Result<HashMap<_, _>, _>>()
            .map_err(|e| e.to_string())?
    };

    let mut stream_sigs: Vec<(CatalogEntry, String, Option<String>, Option<String>)> = Vec::new();
    let mut new_stream_cache: Vec<(String, String)> = Vec::new();
    let now = Utc::now().timestamp();
    let total_entries = entries.len();

    for (idx, e) in entries.into_iter().enumerate() {
        if wait_while_paused(cancel_flag, pause_flag.map(|p| p.as_ref())) {
            break;
        }
        if let Some(cb) = progress_cb {
            let frac = if total_entries > 0 {
                (idx + 1) as f64 / total_entries as f64
            } else {
                1.0
            };
            cb(
                "Stream signatures",
                35.0 + frac * 25.0,
                idx + 1,
                total_entries,
                &e.filename,
            );
        }
        let (vh, ah, sh) = if let Some(json) = stream_cache.get(&e.file_key) {
            let v: serde_json::Value = serde_json::from_str(&json).unwrap_or_default();
            (
                v.get("v")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string(),
                v.get("a").and_then(|x| x.as_str()).map(str::to_string),
                v.get("s").and_then(|x| x.as_str()).map(str::to_string),
            )
        } else if let Ok((vh, ah, sh)) = compute_encoded_stream_hashes_with_codec(
            ffmpeg_path,
            Path::new(&e.path),
            e.video_codec.as_deref(),
        ) {
            let payload = serde_json::json!({ "v": vh, "a": ah, "s": sh }).to_string();
            new_stream_cache.push((e.file_key.clone(), payload));
            (vh, ah, sh)
        } else {
            continue;
        };

        if !vh.is_empty() {
            stream_sigs.push((e, vh, ah, sh));
        }
    }

    if !new_stream_cache.is_empty() {
        let mut conn = db.lock_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO fingerprints (id, file_key, fp_type, algo_version, value_text, created_at)
                 VALUES (?1, ?2, 'stream_hash', ?3, ?4, ?5)
                 ON CONFLICT(file_key, fp_type, algo_version) DO UPDATE SET value_text = excluded.value_text",
            ).map_err(|e| e.to_string())?;
            for (file_key, payload) in new_stream_cache {
                stmt.execute(params![Uuid::new_v4().to_string(), file_key, STREAM_HASH_ALGO_VERSION, payload, now])
                    .map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
    }

    type VideoGroupEntries = Vec<(CatalogEntry, Option<String>, Option<String>)>;
    let mut by_video: HashMap<String, VideoGroupEntries> = HashMap::new();
    for (e, vh, ah, sh) in stream_sigs {
        by_video.entry(vh).or_default().push((e, ah, sh));
    }

    let mut pairs = 0usize;
    let mut conn = db.lock_conn()?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    for (_vh, grp) in by_video {
        if grp.len() < 2 {
            continue;
        }
        let hashes: Vec<Option<String>> = grp
            .iter()
            .map(|(entry, _, _)| entry.blake3_hash.clone())
            .collect();
        let comparisons = bounded_equivalent_comparisons(&hashes);
        for (i, j) in comparisons {
                let (ref e1, ref a1, ref s1) = grp[i];
                let (ref e2, ref a2, ref s2) = grp[j];
                // Do not classify byte-identical files as merely equivalent_stream
                if e1.blake3_hash.is_some() && e1.blake3_hash == e2.blake3_hash {
                    continue;
                }
                let subtype = if a1 == a2 && s1 == s2 {
                    "identical_streams_different_container_or_metadata"
                } else if a1 != a2 && s1 == s2 {
                    "identical_video_different_audio"
                } else if a1 == a2 && s1 != s2 {
                    "identical_video_different_subtitles"
                } else {
                    "identical_video_different_audio_and_subtitles"
                };
                let (k1, k2) = ordered_pair(&e1.file_key, &e2.file_key);
                let details = serde_json::json!({ "subtype": subtype }).to_string();
                tx.execute(
                    "INSERT INTO similarity_edges (
                        id, file_key_a, file_key_b, match_kind, confidence, details_json, review_status, created_at
                     ) VALUES (?1, ?2, ?3, 'equivalent_stream', 0.99, ?4, 'pending', ?5)
                     ON CONFLICT(file_key_a, file_key_b, match_kind) DO UPDATE SET
                        details_json = excluded.details_json",
                    params![Uuid::new_v4().to_string(), k1, k2, details, now],
                )
                .map_err(|e| e.to_string())?;
                pairs += 1;
            }
        }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(pairs)
}

/// Build a connected, linear-size comparison set for a large stream-hash group while
/// keeping byte-identical files out of equivalent-stream edges. Duplicate full hashes
/// share a representative, and each duplicate is attached to a different hash class
/// when one exists.
fn bounded_equivalent_comparisons(hashes: &[Option<String>]) -> Vec<(usize, usize)> {
    const MAX_PAIRWISE_GROUP: usize = 128;
    if hashes.len() <= MAX_PAIRWISE_GROUP {
        return (0..hashes.len())
            .flat_map(|i| ((i + 1)..hashes.len()).map(move |j| (i, j)))
            .collect();
    }

    let mut classes: Vec<Vec<usize>> = Vec::new();
    let mut by_hash: HashMap<&str, usize> = HashMap::new();
    for (index, hash) in hashes.iter().enumerate() {
        if let Some(hash) = hash.as_deref() {
            let class_index = *by_hash.entry(hash).or_insert_with(|| {
                classes.push(Vec::new());
                classes.len() - 1
            });
            classes[class_index].push(index);
        } else {
            // Missing full hashes cannot safely be treated as byte-identical.
            classes.push(vec![index]);
        }
    }

    if classes.len() < 2 {
        return Vec::new();
    }
    let mut comparisons = Vec::with_capacity(hashes.len() - 1);
    let anchor = classes[0][0];
    for class in classes.iter().skip(1) {
        comparisons.push((anchor, class[0]));
    }
    for (class_index, class) in classes.iter().enumerate() {
        if class.len() < 2 {
            continue;
        }
        let other_representative = if class_index == 0 {
            classes[1][0]
        } else {
            anchor
        };
        for duplicate in class.iter().skip(1) {
            comparisons.push((other_representative, *duplicate));
        }
    }
    comparisons
}

/// Compute 64-bit 2D-DCT pHash and 64-bit gradient dHash for an image.
pub fn compute_frame_phash_dhash(img: &image::DynamicImage) -> (u64, u64) {
    // dHash: 9x8 grayscale horizontal gradient
    let g_d = img
        .resize_exact(9, 8, image::imageops::FilterType::Triangle)
        .to_luma8();
    let mut dhash = 0u64;
    for y in 0..8 {
        for x in 0..8 {
            let l = g_d.get_pixel(x, y)[0];
            let r = g_d.get_pixel(x + 1, y)[0];
            if l > r {
                dhash |= 1u64 << (y * 8 + x);
            }
        }
    }

    // pHash: 32x32 -> 2D DCT -> top-left 8x8 (excluding DC [0,0]) compared to median
    let g_p = img
        .resize_exact(32, 32, image::imageops::FilterType::Triangle)
        .to_luma8();
    let mut f = [[0.0f64; 32]; 32];
    for (y, row) in f.iter_mut().enumerate() {
        for (x, cell) in row.iter_mut().enumerate() {
            *cell = g_p.get_pixel(x as u32, y as u32)[0] as f64;
        }
    }
    // Separable 1D DCT along rows then columns (only first 8 frequencies needed!)
    let mut row_dct = [[0.0f64; 8]; 32];
    let pi = std::f64::consts::PI;
    for (y, dct_row) in row_dct.iter_mut().enumerate() {
        for (u, dct_cell) in dct_row.iter_mut().enumerate() {
            let mut sum = 0.0;
            for (x, &pixel) in f[y].iter().enumerate() {
                sum += pixel * (((2 * x + 1) as f64 * u as f64 * pi) / 64.0).cos();
            }
            *dct_cell = sum;
        }
    }
    let mut coeffs = [0.0f64; 64];
    for v in 0..8 {
        for u in 0..8 {
            let mut sum = 0.0;
            for (y, dct_row) in row_dct.iter().enumerate() {
                sum += dct_row[u] * (((2 * y + 1) as f64 * v as f64 * pi) / 64.0).cos();
            }
            coeffs[v * 8 + u] = sum;
        }
    }
    let mut ac = coeffs[1..].to_vec();
    ac.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let median = ac[ac.len() / 2];
    let mut phash = 0u64;
    for (idx, &val) in coeffs.iter().enumerate() {
        if idx > 0 && val > median {
            phash |= 1u64 << idx;
        }
    }
    (phash, dhash)
}

pub fn extract_or_load_perceptual_sequence(
    db: &Database,
    ffmpeg_path: &Path,
    file_key: &str,
) -> Result<Vec<TimedPerceptualHash>, String> {
    {
        let conn = db.lock_conn()?;
        let cached: Option<String> = conn
            .query_row(
                "SELECT value_text FROM fingerprints
                 WHERE file_key = ?1 AND fp_type = 'perceptual_seq' AND algo_version = ?2",
                params![file_key, PERCEPTUAL_ALGO_VERSION],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .flatten();
        if let Some(json) = cached {
            if let Ok(seq) = serde_json::from_str::<Vec<TimedPerceptualHash>>(&json) {
                if !seq.is_empty() {
                    return Ok(seq);
                }
            }
        }
    }

    let frames = extract_sampled_frames(
        db,
        ffmpeg_path,
        file_key,
        &SamplingMode::Percentage { count: 12 },
    )?;
    let mut seq = Vec::with_capacity(frames.len());
    for f in frames {
        if let Ok(img) = f.load(db) {
            let (phash, dhash) = compute_frame_phash_dhash(&img);
            seq.push(TimedPerceptualHash {
                timestamp_secs: f.timestamp_secs,
                phash,
                dhash,
            });
        }
    }
    if !seq.is_empty() {
        let json = serde_json::to_string(&seq).map_err(|e| e.to_string())?;
        let conn = db.lock_conn()?;
        conn.execute(
            "INSERT INTO fingerprints (id, file_key, fp_type, algo_version, value_text, created_at)
             VALUES (?1, ?2, 'perceptual_seq', ?3, ?4, ?5)
             ON CONFLICT(file_key, fp_type, algo_version) DO UPDATE SET value_text = excluded.value_text",
            params![
                Uuid::new_v4().to_string(),
                file_key,
                PERCEPTUAL_ALGO_VERSION,
                json,
                Utc::now().timestamp()
            ],
        )
        .map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE media_files SET analysis_level = MAX(analysis_level, 3) WHERE file_key = ?1",
            params![file_key],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(seq)
}

#[derive(Debug, Clone)]
pub struct TemporalAlignment {
    pub confidence: f64,
    pub overlap_start_a: f64,
    pub overlap_end_a: f64,
    pub overlap_start_b: f64,
    pub overlap_end_b: f64,
    pub overlap_pct_a: f64,
    pub overlap_pct_b: f64,
    pub is_partial: bool,
}

/// Temporal alignment using frame Hamming similarity + offset voting + DTW fallback.
pub fn align_perceptual_sequences(
    seq_a: &[TimedPerceptualHash],
    dur_a: f64,
    seq_b: &[TimedPerceptualHash],
    dur_b: f64,
) -> Option<TemporalAlignment> {
    if seq_a.is_empty() || seq_b.is_empty() {
        return None;
    }

    // Collect matching frame pairs and vote on temporal offset bins (1-second resolution)
    let mut offset_bins: HashMap<i64, Vec<(usize, usize, f64)>> = HashMap::new();
    for (i, fa) in seq_a.iter().enumerate() {
        for (j, fb) in seq_b.iter().enumerate() {
            let p_dist = (fa.phash ^ fb.phash).count_ones();
            let d_dist = (fa.dhash ^ fb.dhash).count_ones();
            if p_dist <= 14 || d_dist <= 14 {
                let score = 1.0 - ((p_dist.min(d_dist) as f64) / 32.0);
                let dt_bin = (fb.timestamp_secs - fa.timestamp_secs).round() as i64;
                offset_bins.entry(dt_bin).or_default().push((i, j, score));
                offset_bins
                    .entry(dt_bin + 1)
                    .or_default()
                    .push((i, j, score * 0.9));
                offset_bins
                    .entry(dt_bin - 1)
                    .or_default()
                    .push((i, j, score * 0.9));
            }
        }
    }

    let best_bin = offset_bins
        .into_values()
        .max_by(|a, b| a.len().cmp(&b.len()))
        .unwrap_or_default();

    let min_matches = (seq_a.len().min(seq_b.len()) / 3).max(2);
    if best_bin.len() >= min_matches {
        let mut min_ta = f64::MAX;
        let mut max_ta = 0.0f64;
        let mut min_tb = f64::MAX;
        let mut max_tb = 0.0f64;
        let mut sum_score = 0.0f64;
        let mut uniq_a = HashSet::new();
        let mut uniq_b = HashSet::new();

        for (i, j, s) in &best_bin {
            uniq_a.insert(*i);
            uniq_b.insert(*j);
            min_ta = min_ta.min(seq_a[*i].timestamp_secs);
            max_ta = max_ta.max(seq_a[*i].timestamp_secs);
            min_tb = min_tb.min(seq_b[*j].timestamp_secs);
            max_tb = max_tb.max(seq_b[*j].timestamp_secs);
            sum_score += s;
        }

        let cov_a = (uniq_a.len() as f64 / seq_a.len() as f64).clamp(0.0, 1.0);
        let cov_b = (uniq_b.len() as f64 / seq_b.len() as f64).clamp(0.0, 1.0);
        let max_cov = cov_a.max(cov_b);
        let min_cov = cov_a.min(cov_b);
        let avg_frame_sim = (sum_score / best_bin.len() as f64).clamp(0.0, 1.0);
        let confidence = (0.6 * avg_frame_sim + 0.4 * max_cov).clamp(0.0, 1.0);

        if confidence < 0.62 {
            return None;
        }

        let da = dur_a.max(1.0);
        let db = dur_b.max(1.0);
        let step_a = da / seq_a.len().max(1) as f64;
        let step_b = db / seq_b.len().max(1) as f64;
        let end_a = (max_ta + step_a).min(da);
        let end_b = (max_tb + step_b).min(db);
        let pct_a = ((end_a - min_ta) / da * 100.0).clamp(0.0, 100.0);
        let pct_b = ((end_b - min_tb) / db * 100.0).clamp(0.0, 100.0);
        let is_partial = min_cov < 0.8 || (pct_a - pct_b).abs() > 20.0;

        return Some(TemporalAlignment {
            confidence,
            overlap_start_a: min_ta,
            overlap_end_a: end_a,
            overlap_start_b: min_tb,
            overlap_end_b: end_b,
            overlap_pct_a: pct_a,
            overlap_pct_b: pct_b,
            is_partial,
        });
    }

    // DTW fallback for slightly retimed/speed-adjusted clips
    let n = seq_a.len();
    let m = seq_b.len();
    let mut dp = vec![vec![f64::INFINITY; m + 1]; n + 1];
    dp[0][0] = 0.0;
    for i in 1..=n {
        for j in 1..=m {
            let cost = ((seq_a[i - 1].phash ^ seq_b[j - 1].phash).count_ones() as f64) / 64.0;
            let prev = dp[i - 1][j].min(dp[i][j - 1]).min(dp[i - 1][j - 1]);
            dp[i][j] = cost + prev;
        }
    }
    let avg_dist = dp[n][m] / (n.max(m) as f64);
    let conf = (1.0 - avg_dist * 2.0).clamp(0.0, 1.0);
    if conf >= 0.70 {
        return Some(TemporalAlignment {
            confidence: conf,
            overlap_start_a: 0.0,
            overlap_end_a: dur_a,
            overlap_start_b: 0.0,
            overlap_end_b: dur_b,
            overlap_pct_a: 100.0,
            overlap_pct_b: 100.0,
            is_partial: false,
        });
    }
    None
}

pub const DEFAULT_PERCEPTUAL_MATCH_PCT: f64 = 88.0;

pub fn get_perceptual_match_threshold(db: &Database) -> Result<f64, String> {
    let raw = db
        .get_setting::<f64>("perceptual_match_threshold_pct")?
        .unwrap_or(DEFAULT_PERCEPTUAL_MATCH_PCT);
    Ok(raw.clamp(50.0, 99.0))
}

pub fn set_perceptual_match_threshold(db: &Database, pct: f64) -> Result<f64, String> {
    let clamped = pct.clamp(50.0, 99.0);
    db.set_setting("perceptual_match_threshold_pct", &clamped)?;
    Ok(clamped)
}

/// Scalable perceptual + partial overlap detector using 4-band LSH candidate indexing (avoids O(N^2)).
pub fn detect_perceptual_similarities(
    db: &Database,
    ffmpeg_path: &Path,
    cancel_flag: &Arc<AtomicBool>,
) -> Result<(usize, usize), String> {
    detect_perceptual_similarities_with_progress(db, ffmpeg_path, cancel_flag, None)
}

pub fn detect_perceptual_similarities_with_progress(
    db: &Database,
    ffmpeg_path: &Path,
    cancel_flag: &Arc<AtomicBool>,
    progress_cb: Option<&DuplicateProgressCb>,
) -> Result<(usize, usize), String> {
    let (perc, part, _) =
        detect_perceptual_similarities_detailed(db, ffmpeg_path, cancel_flag, progress_cb)?;
    Ok((perc, part))
}

static SIMILARIO_SHIM_LOCK: Mutex<()> = Mutex::new(());
static SIMILARIO_PATH_INIT: OnceLock<PathBuf> = OnceLock::new();

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SimilarioCacheEnvelope {
    v: String,
    sig: similario_core::VideoSignature,
}

#[derive(Debug, Clone)]
pub struct SimilarioVideoMatchGroup {
    pub indices: Vec<usize>,
    pub kind_label: String,
    pub similarity_pct: f64,
}

fn infer_ffprobe_sibling(ffmpeg_path: &Path) -> Option<PathBuf> {
    let parent = ffmpeg_path.parent()?;
    #[cfg(target_os = "windows")]
    let names = ["ffprobe.exe", "ffprobe"];
    #[cfg(not(target_os = "windows"))]
    let names = ["ffprobe"];
    for name in names {
        let candidate = parent.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn install_tool_shim(shim_path: &Path, target_bin: &Path) -> Result<(), String> {
    if !target_bin.is_file() {
        return Err(format!(
            "Configured binary does not exist: {}",
            target_bin.display()
        ));
    }
    let canon_target =
        std::fs::canonicalize(target_bin).unwrap_or_else(|_| target_bin.to_path_buf());

    #[cfg(unix)]
    {
        if let Ok(existing) = std::fs::read_link(shim_path) {
            if existing == canon_target {
                return Ok(());
            }
        }
        let _ = std::fs::remove_file(shim_path);
        std::os::unix::fs::symlink(&canon_target, shim_path)
            .map_err(|e| format!("Failed creating tool shim {}: {e}", shim_path.display()))?;
    }

    #[cfg(windows)]
    {
        let needs_update = match (
            std::fs::metadata(shim_path),
            std::fs::metadata(&canon_target),
        ) {
            (Ok(sm), Ok(tm)) => sm.len() != tm.len() || sm.modified().ok() != tm.modified().ok(),
            _ => true,
        };
        if needs_update {
            let _ = std::fs::remove_file(shim_path);
            if std::fs::hard_link(&canon_target, shim_path).is_err() {
                std::fs::copy(&canon_target, shim_path).map_err(|e| {
                    format!("Failed creating tool shim {}: {e}", shim_path.display())
                })?;
            }
        }
    }

    Ok(())
}

/// `similario_core` 0.2.1 spawns bare `Command::new("ffmpeg")` and `Command::new("ffprobe")`.
/// To support Media Shack's bundled or user-configured arbitrary binary paths without repeated
/// `PATH` mutations, we maintain a stable shim directory prepended to `PATH` once per process
/// and repoint the `ffmpeg` / `ffprobe` shims inside it whenever configured paths change.
pub fn ensure_similario_tool_shims(
    db: &Database,
    ffmpeg_path: &Path,
    ffprobe_path: Option<&Path>,
) -> Result<PathBuf, String> {
    let _guard = SIMILARIO_SHIM_LOCK.lock().map_err(|e| e.to_string())?;
    let shim_dir = SIMILARIO_PATH_INIT.get().cloned().unwrap_or_else(|| {
        let candidate = db.app_data_dir.join("tool_shims").join("similario");
        if std::fs::create_dir_all(&candidate).is_ok() {
            candidate
        } else {
            let fallback = std::env::temp_dir().join("media-shack-similario-shims");
            let _ = std::fs::create_dir_all(&fallback);
            fallback
        }
    });
    std::fs::create_dir_all(&shim_dir)
        .map_err(|e| format!("Failed creating similario shim dir: {e}"))?;

    #[cfg(target_os = "windows")]
    let (ff_name, fp_name) = ("ffmpeg.exe", "ffprobe.exe");
    #[cfg(not(target_os = "windows"))]
    let (ff_name, fp_name) = ("ffmpeg", "ffprobe");

    install_tool_shim(&shim_dir.join(ff_name), ffmpeg_path)?;

    let resolved_ffprobe = ffprobe_path
        .map(PathBuf::from)
        .or_else(|| infer_ffprobe_sibling(ffmpeg_path));
    if let Some(fp) = resolved_ffprobe {
        if fp.is_file() {
            install_tool_shim(&shim_dir.join(fp_name), &fp)?;
        }
    }

    SIMILARIO_PATH_INIT.get_or_init(|| {
        let mut paths: Vec<PathBuf> = vec![shim_dir.clone()];
        if let Some(existing) = std::env::var_os("PATH") {
            for p in std::env::split_paths(&existing) {
                if p != shim_dir {
                    paths.push(p);
                }
            }
        }
        if let Ok(joined) = std::env::join_paths(&paths) {
            std::env::set_var("PATH", joined);
        }
        shim_dir.clone()
    });

    Ok(shim_dir)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SimilarioSettings {
    /// Automatically detect and strip letterbox black bars before hashing.
    pub cropdetect: bool,
    /// Compute Chromaprint audio fingerprints and match by audio track.
    pub use_audio: bool,
    /// Duration bucketing tolerance (±%). Default: 20%.
    pub duration_tolerance_pct: f64,
    /// Number of evenly spaced temporal windows (3..=10). Default: 5.
    pub window_count: usize,
    /// Seconds to skip at the start (intro/credits, 0..=60s). Default: 15s.
    pub skip_secs: f64,
}

impl Default for SimilarioSettings {
    fn default() -> Self {
        Self {
            cropdetect: true,
            use_audio: false,
            duration_tolerance_pct: 20.0,
            window_count: similario_core::visual::DEFAULT_WINDOW_COUNT,
            skip_secs: similario_core::visual::DEFAULT_SKIP_SECS,
        }
    }
}

impl SimilarioSettings {
    pub fn clamped(self) -> Self {
        Self {
            cropdetect: self.cropdetect,
            use_audio: self.use_audio,
            duration_tolerance_pct: self.duration_tolerance_pct.clamp(5.0, 100.0),
            window_count: self.window_count.clamp(3, 10),
            skip_secs: self.skip_secs.clamp(0.0, 60.0),
        }
    }

    /// Cache version key reflecting signature-affecting parameters so changing settings
    /// automatically invalidates stale cached signatures.
    pub fn cache_algo_version(&self) -> String {
        format!(
            "{}_c{}_a{}_w{}_s{}",
            SIMILARIO_ALGO_VERSION,
            u8::from(self.cropdetect),
            u8::from(self.use_audio),
            self.window_count,
            self.skip_secs.round() as u64,
        )
    }
}

pub fn get_similario_settings(db: &Database) -> SimilarioSettings {
    db.get_setting::<SimilarioSettings>("similario_settings")
        .ok()
        .flatten()
        .unwrap_or_default()
        .clamped()
}

pub fn set_similario_settings(
    db: &Database,
    settings: &SimilarioSettings,
) -> Result<SimilarioSettings, String> {
    let clamped = settings.clone().clamped();
    db.set_setting("similario_settings", &clamped)?;
    Ok(clamped)
}

/// Blocks while `pause_flag` is true (unless `cancel_flag` becomes true).
/// Returns `true` if the operation was canceled.
pub fn wait_while_paused(cancel_flag: &AtomicBool, pause_flag: Option<&AtomicBool>) -> bool {
    if cancel_flag.load(Ordering::Relaxed) {
        return true;
    }
    if let Some(pf) = pause_flag {
        while pf.load(Ordering::Relaxed) {
            if cancel_flag.load(Ordering::Relaxed) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(80));
        }
    }
    cancel_flag.load(Ordering::Relaxed)
}

pub fn default_similario_signature_config() -> similario_core::SignatureConfig {
    similario_signature_config(&SimilarioSettings::default())
}

pub fn similario_signature_config(settings: &SimilarioSettings) -> similario_core::SignatureConfig {
    let s = settings.clone().clamped();
    similario_core::SignatureConfig {
        skip_secs: s.skip_secs,
        window_count: s.window_count,
        cropdetect: s.cropdetect,
        audio_fingerprint: s.use_audio,
        ..similario_core::SignatureConfig::default()
    }
}

pub fn similario_compare_config(threshold_pct: f64) -> similario_core::CompareConfig {
    similario_compare_config_with_settings(threshold_pct, &SimilarioSettings::default())
}

pub fn similario_compare_config_with_settings(
    threshold_pct: f64,
    settings: &SimilarioSettings,
) -> similario_core::CompareConfig {
    let s = settings.clone().clamped();
    let clamped = threshold_pct.clamp(50.0, 99.0);
    // Map Media Shack's 50%..99% perceptual match slider onto similario_core's 3D-DCT Hamming tolerance:
    // 99% -> 0.03 (strict), 88% (default) -> 0.216 (balanced), 70% -> 0.42 (loose cap).
    let tolerance = (((100.0 - clamped) / 100.0) * 1.8).clamp(0.03, 0.42) as f32;
    similario_core::CompareConfig {
        tolerance,
        duration_tolerance_pct: s.duration_tolerance_pct,
        use_audio: s.use_audio,
        ..similario_core::CompareConfig::default()
    }
}

pub fn compute_similario_pair_score(
    a: &similario_core::VideoSignature,
    b: &similario_core::VideoSignature,
    kind: &similario_core::SimilarityKind,
) -> f64 {
    let ha = &a.visual_hashes;
    let hb = &b.visual_hashes;
    if ha.is_empty() || hb.is_empty() {
        return 0.0;
    }

    if let similario_core::SimilarityKind::SubClip { offset_ms, clip_is } = kind {
        let (clip, source) = match clip_is {
            similario_core::compare::WhichFile::A => (ha, hb),
            similario_core::compare::WhichFile::B => (hb, ha),
        };
        if source.len() >= clip.len() {
            let start_idx = source
                .iter()
                .enumerate()
                .min_by_key(|(_, h)| h.start_ms.abs_diff(*offset_ms))
                .map(|(idx, _)| idx.min(source.len() - clip.len()))
                .unwrap_or(0);
            let avg = clip
                .iter()
                .zip(&source[start_idx..start_idx + clip.len()])
                .map(|(x, y)| 1.0 - x.normalized_distance(y) as f64)
                .sum::<f64>()
                / clip.len() as f64;
            return avg.clamp(0.0, 1.0);
        }
    }

    let n = ha.len().min(hb.len());
    let avg = ha
        .iter()
        .zip(hb.iter())
        .take(n)
        .map(|(x, y)| 1.0 - x.normalized_distance(y) as f64)
        .sum::<f64>()
        / n as f64;
    avg.clamp(0.0, 1.0)
}

fn format_offset_mmss(offset_ms: u64) -> String {
    let total_secs = offset_ms / 1000;
    let mins = total_secs / 60;
    let secs = total_secs % 60;
    format!("{mins}:{secs:02}")
}

pub fn extract_or_load_similario_signature(
    db: &Database,
    ffmpeg_path: &Path,
    ffprobe_path: Option<&Path>,
    file_key: &str,
    video_path: &Path,
    cancel_flag: &Arc<AtomicBool>,
) -> Result<similario_core::VideoSignature, String> {
    let settings = get_similario_settings(db);
    extract_or_load_similario_signature_with_settings(
        db,
        ffmpeg_path,
        ffprobe_path,
        file_key,
        video_path,
        &settings,
        cancel_flag,
    )
}

pub fn extract_or_load_similario_signature_with_settings(
    db: &Database,
    ffmpeg_path: &Path,
    ffprobe_path: Option<&Path>,
    file_key: &str,
    video_path: &Path,
    settings: &SimilarioSettings,
    cancel_flag: &Arc<AtomicBool>,
) -> Result<similario_core::VideoSignature, String> {
    let algo_ver = settings.cache_algo_version();
    {
        let conn = db.lock_conn()?;
        let cached: Option<String> = conn
            .query_row(
                "SELECT value_text FROM fingerprints
                 WHERE file_key = ?1 AND fp_type = 'similario_sig' AND algo_version = ?2",
                params![file_key, algo_ver],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .flatten();
        if let Some(json) = cached {
            if let Ok(mut sig) = serde_json::from_str::<similario_core::VideoSignature>(&json) {
                if !sig.visual_hashes.is_empty() {
                    sig.path = video_path.to_path_buf();
                    return Ok(sig);
                }
            }
        }
    }

    ensure_similario_tool_shims(db, ffmpeg_path, ffprobe_path)?;
    let cfg = similario_signature_config(settings);
    let sig = similario_core::VideoSignature::from_path(video_path, &cfg, cancel_flag)
        .map_err(|e| e.to_string())?;

    if !sig.visual_hashes.is_empty() {
        let json = serde_json::to_string(&sig).map_err(|e| e.to_string())?;
        let conn = db.lock_conn()?;
        conn.execute(
            "INSERT INTO fingerprints (id, file_key, fp_type, algo_version, value_text, created_at)
             VALUES (?1, ?2, 'similario_sig', ?3, ?4, ?5)
             ON CONFLICT(file_key, fp_type, algo_version) DO UPDATE SET value_text = excluded.value_text",
            params![
                Uuid::new_v4().to_string(),
                file_key,
                algo_ver,
                json,
                Utc::now().timestamp()
            ],
        )
        .map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE media_files SET analysis_level = MAX(analysis_level, 3) WHERE file_key = ?1",
            params![file_key],
        )
        .map_err(|e| e.to_string())?;
    }

    Ok(sig)
}

/// Shared `similario_core` 3D-DCT video similarity & sub-clip matcher for tab-level dedupe
/// (used by both GPUI and Tauri frontends).
#[allow(clippy::too_many_arguments)]
pub fn find_similar_videos_with_similario<F>(
    db: &Database,
    ffmpeg_path: &Path,
    ffprobe_path: Option<&Path>,
    video_paths: &[PathBuf],
    threshold_pct: f64,
    use_hash_cache: bool,
    cancel_flag: &Arc<AtomicBool>,
    progress_cb: F,
) -> Result<Vec<SimilarioVideoMatchGroup>, String>
where
    F: Fn(usize, usize, &str) + Send + Sync,
{
    find_similar_videos_with_similario_controlled(
        db,
        ffmpeg_path,
        ffprobe_path,
        video_paths,
        threshold_pct,
        use_hash_cache,
        cancel_flag,
        None,
        progress_cb,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn find_similar_videos_with_similario_controlled<F>(
    db: &Database,
    ffmpeg_path: &Path,
    ffprobe_path: Option<&Path>,
    video_paths: &[PathBuf],
    threshold_pct: f64,
    use_hash_cache: bool,
    cancel_flag: &Arc<AtomicBool>,
    pause_flag: Option<&Arc<AtomicBool>>,
    progress_cb: F,
) -> Result<Vec<SimilarioVideoMatchGroup>, String>
where
    F: Fn(usize, usize, &str) + Send + Sync,
{
    if video_paths.len() < 2 {
        return Ok(Vec::new());
    }

    ensure_similario_tool_shims(db, ffmpeg_path, ffprobe_path)?;
    let settings = get_similario_settings(db);
    let cache_ver = settings.cache_algo_version();

    let total = video_paths.len();
    let done = AtomicUsize::new(0);
    let mut cached_sigs: Vec<similario_core::VideoSignature> = Vec::new();
    type FileCacheMeta = (u64, i64, String);
    let mut uncached: Vec<(usize, PathBuf, Option<FileCacheMeta>)> = Vec::new();

    for (idx, path) in video_paths.iter().enumerate() {
        if wait_while_paused(cancel_flag, pause_flag.map(|p| p.as_ref())) {
            break;
        }
        let path_str = path.to_string_lossy().to_string();
        let fp_opt = crate::platform::capture_file_identity(path).ok();
        let mut loaded = None;
        if use_hash_cache {
            if let Some(ref fp) = fp_opt {
                if let Ok(Some((_, _, Some(pj)))) =
                    db.get_cached_file_hash(&path_str, fp.size_bytes, fp.mtime_ns)
                {
                    if let Ok(env) = serde_json::from_str::<SimilarioCacheEnvelope>(&pj) {
                        if env.v == cache_ver && !env.sig.visual_hashes.is_empty() {
                            let mut sig = env.sig;
                            sig.path = path.clone();
                            loaded = Some(sig);
                        }
                    }
                }
            }
        }
        if let Some(sig) = loaded {
            let d = done.fetch_add(1, Ordering::Relaxed) + 1;
            let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            progress_cb(d, total, fname);
            cached_sigs.push(sig);
        } else {
            let meta = fp_opt.map(|fp| (fp.size_bytes, fp.mtime_ns, fp.head_hash));
            uncached.push((idx, path.clone(), meta));
        }
    }

    let sig_cfg = similario_signature_config(&settings);
    let workers = db
        .get_setting::<crate::tasks::ResourceBudgets>("resource_budgets")
        .ok()
        .flatten()
        .map(|b| b.cpu_workers)
        .unwrap_or(4)
        .clamp(1, 6);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(workers)
        .build()
        .map_err(|e| e.to_string())?;

    let computed: Vec<(similario_core::VideoSignature, Option<FileCacheMeta>)> =
        pool.install(|| {
            uncached
                .par_iter()
                .filter_map(|(_, path, meta)| {
                    if wait_while_paused(cancel_flag, pause_flag.map(|p| p.as_ref())) {
                        return None;
                    }
                    let res =
                        similario_core::VideoSignature::from_path(path, &sig_cfg, cancel_flag).ok();
                    let d = done.fetch_add(1, Ordering::Relaxed) + 1;
                    let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    progress_cb(d, total, fname);
                    res.map(|sig| (sig, meta.clone()))
                })
                .collect()
        });

    if use_hash_cache {
        for (sig, meta) in &computed {
            if let Some((size_b, mtime_ns, head_hash)) = meta {
                let path_str = sig.path.to_string_lossy().to_string();
                let env = SimilarioCacheEnvelope {
                    v: cache_ver.clone(),
                    sig: sig.clone(),
                };
                if let Ok(pj) = serde_json::to_string(&env) {
                    let existing_b3 = db
                        .get_cached_file_hash(&path_str, *size_b, *mtime_ns)
                        .ok()
                        .flatten()
                        .map(|(b3, _, _)| b3)
                        .unwrap_or_else(|| head_hash.clone());
                    let _ = db.upsert_cached_file_hash(
                        &path_str,
                        *size_b,
                        *mtime_ns,
                        &existing_b3,
                        None,
                        Some(&pj),
                    );
                }
            }
        }
    }

    let mut all_sigs = cached_sigs;
    all_sigs.extend(computed.into_iter().map(|(s, _)| s));
    if all_sigs.len() < 2 || cancel_flag.load(Ordering::Relaxed) {
        return Ok(Vec::new());
    }

    let mut path_to_indices: HashMap<PathBuf, Vec<usize>> = HashMap::new();
    for (idx, p) in video_paths.iter().enumerate() {
        path_to_indices.entry(p.clone()).or_default().push(idx);
    }
    let sig_by_path: HashMap<PathBuf, &similario_core::VideoSignature> =
        all_sigs.iter().map(|s| (s.path.clone(), s)).collect();

    let cmp_cfg = similario_compare_config_with_settings(threshold_pct, &settings);
    let groups = similario_core::compare::find_similar(&all_sigs, &cmp_cfg);
    let mut results = Vec::new();

    for grp in groups {
        let mut indices: Vec<usize> = Vec::new();
        for p in &grp.files {
            if let Some(idxs) = path_to_indices.get(p) {
                indices.extend(idxs.iter().copied());
            }
        }
        indices.sort_unstable();
        indices.dedup();
        if indices.len() < 2 {
            continue;
        }

        // Compute best similarity score relative to the group's representative
        let mut best_score = 0.0f64;
        if let Some(rep_sig) = grp.files.first().and_then(|p| sig_by_path.get(p)) {
            for other_p in grp.files.iter().skip(1) {
                if let Some(other_sig) = sig_by_path.get(other_p) {
                    best_score =
                        best_score.max(compute_similario_pair_score(rep_sig, other_sig, &grp.kind));
                }
            }
        }
        let sim_pct = (best_score * 100.0).clamp(0.0, 100.0);
        let kind_label = match &grp.kind {
            similario_core::SimilarityKind::Identical => {
                format!("Visual Match · {:.1}% identical (3D-DCT)", sim_pct)
            }
            similario_core::SimilarityKind::SameContent => {
                format!("Visual Match · {:.1}% same content (3D-DCT)", sim_pct)
            }
            similario_core::SimilarityKind::SubClip { offset_ms, .. } => {
                format!(
                    "Sub-clip Match · {:.1}% similar @ {}",
                    sim_pct,
                    format_offset_mmss(*offset_ms)
                )
            }
            similario_core::SimilarityKind::Similar => {
                format!("Visual Match · {:.1}% similar (3D-DCT)", sim_pct)
            }
        };

        results.push(SimilarioVideoMatchGroup {
            indices,
            kind_label,
            similarity_pct: sim_pct,
        });
    }

    Ok(results)
}

pub fn detect_perceptual_similarities_detailed(
    db: &Database,
    ffmpeg_path: &Path,
    cancel_flag: &Arc<AtomicBool>,
    progress_cb: Option<&DuplicateProgressCb>,
) -> Result<(usize, usize, usize), String> {
    detect_perceptual_similarities_detailed_controlled(
        db,
        ffmpeg_path,
        cancel_flag,
        None,
        progress_cb,
    )
}

// Small buckets are exhaustive. In a dense bucket compare nearby signatures
// in each of the eight projections, never a fixed prefix of the catalog. Rank
// the bits outside the matching band first and use the other hash to break ties.
const EXHAUSTIVE_IMAGE_BUCKET: usize = 256;
const IMAGE_NEIGHBOR_RADIUS: usize = 16;
type ImageBand = (u8, u16);
type ImageRank = (u64, u64, usize);

fn image_bands(seq: &[TimedPerceptualHash], index: usize) -> HashMap<ImageBand, ImageRank> {
    let mut ranks = HashMap::new();
    for frame in seq {
        for band in 0..8u8 {
            let (primary, secondary) = if band < 4 {
                (frame.phash, frame.dhash)
            } else {
                (frame.dhash, frame.phash)
            };
            let rotated = primary.rotate_right(u32::from(band % 4) * 16);
            ranks.entry((band, rotated as u16)).or_insert((rotated >> 16, secondary, index));
        }
    }
    ranks
}

fn image_neighbors(bucket: &[ImageRank], rank: ImageRank) -> &[ImageRank] {
    if bucket.len() <= EXHAUSTIVE_IMAGE_BUCKET {
        return bucket;
    }
    let pos = bucket.partition_point(|item| *item < rank);
    let lo = pos.saturating_sub(IMAGE_NEIGHBOR_RADIUS);
    let hi = (pos + IMAGE_NEIGHBOR_RADIUS + 1).min(bucket.len());
    &bucket[lo..hi]
}

pub fn detect_perceptual_similarities_detailed_controlled(
    db: &Database,
    ffmpeg_path: &Path,
    cancel_flag: &Arc<AtomicBool>,
    pause_flag: Option<&Arc<AtomicBool>>,
    progress_cb: Option<&DuplicateProgressCb>,
) -> Result<(usize, usize, usize), String> {
    let threshold_pct = get_perceptual_match_threshold(db).unwrap_or(DEFAULT_PERCEPTUAL_MATCH_PCT);
    let settings = get_similario_settings(db);
    let min_conf = (threshold_pct / 100.0).clamp(0.50, 0.99);
    let entries = load_all_online_entries_paged(db, None)?;

    let mut video_entries: Vec<CatalogEntry> = Vec::new();
    let mut image_entries: Vec<CatalogEntry> = Vec::new();
    for e in entries {
        if e.media_type == "video" {
            video_entries.push(e);
        } else if e.media_type == "image" {
            image_entries.push(e);
        }
    }

    let total_media = video_entries.len() + image_entries.len();
    let mut processed = 0usize;
    let mut perceptual_count = 0usize;
    let mut partial_count = 0usize;
    let mut reduced_coverage_buckets = 0usize;
    let now = Utc::now().timestamp();

    // 1. Videos: powered by similario_core (3D-DCT 1000-bit hashes + cropdetect + sub-clip detection)
    if !video_entries.is_empty() && !cancel_flag.load(Ordering::Relaxed) {
        let mut video_sigs: Vec<(CatalogEntry, similario_core::VideoSignature)> = Vec::new();
        for e in video_entries {
            if wait_while_paused(cancel_flag, pause_flag.map(|p| p.as_ref())) {
                break;
            }
            processed += 1;
            if let Some(cb) = progress_cb {
                let frac = if total_media > 0 {
                    processed as f64 / total_media as f64
                } else {
                    1.0
                };
                cb(
                    "Perceptual 3D-DCT (similario)",
                    60.0 + frac * 30.0,
                    processed,
                    total_media,
                    &e.filename,
                );
            }
            if let Ok(sig) = extract_or_load_similario_signature_with_settings(
                db,
                ffmpeg_path,
                None,
                &e.file_key,
                Path::new(&e.path),
                &settings,
                cancel_flag,
            ) {
                if !sig.visual_hashes.is_empty() {
                    video_sigs.push((e, sig));
                }
            }
        }

        if video_sigs.len() >= 2 && !cancel_flag.load(Ordering::Relaxed) {
            let entry_by_path: HashMap<PathBuf, usize> = video_sigs
                .iter()
                .enumerate()
                .map(|(idx, (_, s))| (s.path.clone(), idx))
                .collect();
            let raw_sigs: Vec<similario_core::VideoSignature> =
                video_sigs.iter().map(|(_, s)| s.clone()).collect();
            let cmp_cfg = similario_compare_config_with_settings(threshold_pct, &settings);
            let sim_groups = similario_core::compare::find_similar(&raw_sigs, &cmp_cfg);

            let mut conn = db.lock_conn()?;
            let tx = conn.transaction().map_err(|e| e.to_string())?;
            for grp in sim_groups {
                if cancel_flag.load(Ordering::Relaxed) {
                    break;
                }
                let member_idxs: Vec<usize> = grp
                    .files
                    .iter()
                    .filter_map(|p| entry_by_path.get(p).copied())
                    .collect();
                if member_idxs.len() < 2 {
                    continue;
                }
                let rep_idx = member_idxs[0];
                for &other_idx in &member_idxs[1..] {
                    let (ref ea, ref sig_a) = video_sigs[rep_idx];
                    let (ref eb, ref sig_b) = video_sigs[other_idx];
                    if ea.file_key == eb.file_key
                        || (ea.blake3_hash.is_some() && ea.blake3_hash == eb.blake3_hash)
                    {
                        continue;
                    }
                    let confidence = compute_similario_pair_score(sig_a, sig_b, &grp.kind);
                    let dur_a = ea
                        .duration_secs
                        .unwrap_or(sig_a.duration_ms as f64 / 1000.0)
                        .max(1.0);
                    let dur_b = eb
                        .duration_secs
                        .unwrap_or(sig_b.duration_ms as f64 / 1000.0)
                        .max(1.0);

                    let (is_partial, sa, ea_t, sb, eb_t, pa, pb, kind_tag) = match &grp.kind {
                        similario_core::SimilarityKind::SubClip { offset_ms, clip_is } => {
                            let off_s = *offset_ms as f64 / 1000.0;
                            match clip_is {
                                similario_core::compare::WhichFile::A => {
                                    let end_b = (off_s + dur_a).min(dur_b);
                                    let pct_b = ((end_b - off_s) / dur_b * 100.0).clamp(0.0, 100.0);
                                    (true, 0.0, dur_a, off_s, end_b, 100.0, pct_b, "subclip")
                                }
                                similario_core::compare::WhichFile::B => {
                                    let end_a = (off_s + dur_b).min(dur_a);
                                    let pct_a = ((end_a - off_s) / dur_a * 100.0).clamp(0.0, 100.0);
                                    (true, off_s, end_a, 0.0, dur_b, pct_a, 100.0, "subclip")
                                }
                            }
                        }
                        similario_core::SimilarityKind::Identical => {
                            (false, 0.0, dur_a, 0.0, dur_b, 100.0, 100.0, "identical")
                        }
                        similario_core::SimilarityKind::SameContent => {
                            (false, 0.0, dur_a, 0.0, dur_b, 100.0, 100.0, "same_content")
                        }
                        similario_core::SimilarityKind::Similar => {
                            (false, 0.0, dur_a, 0.0, dur_b, 100.0, 100.0, "similar")
                        }
                    };

                    let (k1, k2, o_sa, o_ea, o_sb, o_eb, o_pa, o_pb) = if ea.file_key <= eb.file_key
                    {
                        (&ea.file_key, &eb.file_key, sa, ea_t, sb, eb_t, pa, pb)
                    } else {
                        (&eb.file_key, &ea.file_key, sb, eb_t, sa, ea_t, pb, pa)
                    };

                    let match_kind = if is_partial {
                        partial_count += 1;
                        "partial_overlap"
                    } else {
                        perceptual_count += 1;
                        "perceptual"
                    };

                    let details = serde_json::json!({
                        "algo_version": SIMILARIO_ALGO_VERSION,
                        "similario_kind": kind_tag,
                        "overlap_duration_secs": (o_ea - o_sa).max(0.0),
                        "is_partial": is_partial,
                    })
                    .to_string();

                    tx.execute(
                        "INSERT INTO similarity_edges (
                            id, file_key_a, file_key_b, match_kind, confidence,
                            overlap_start_a, overlap_end_a, overlap_start_b, overlap_end_b,
                            overlap_pct_a, overlap_pct_b, details_json, review_status, created_at
                         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 'pending', ?13)
                         ON CONFLICT(file_key_a, file_key_b, match_kind) DO UPDATE SET
                            confidence = excluded.confidence,
                            overlap_start_a = excluded.overlap_start_a,
                            overlap_end_a = excluded.overlap_end_a,
                            overlap_start_b = excluded.overlap_start_b,
                            overlap_end_b = excluded.overlap_end_b,
                            overlap_pct_a = excluded.overlap_pct_a,
                            overlap_pct_b = excluded.overlap_pct_b,
                            details_json = excluded.details_json",
                        params![
                            Uuid::new_v4().to_string(),
                            k1,
                            k2,
                            match_kind,
                            confidence,
                            o_sa,
                            o_ea,
                            o_sb,
                            o_eb,
                            o_pa,
                            o_pb,
                            details,
                            now
                        ],
                    )
                    .map_err(|e| e.to_string())?;
                }
            }
            tx.commit().map_err(|e| e.to_string())?;
        }
    }

    // 2. Images: retain existing 2D-DCT pHash/dHash + 4-band LSH indexing
    if !image_entries.is_empty() && !cancel_flag.load(Ordering::Relaxed) {
        let mut items: Vec<(CatalogEntry, Vec<TimedPerceptualHash>)> = Vec::new();
        for e in image_entries {
            if wait_while_paused(cancel_flag, pause_flag.map(|p| p.as_ref())) {
                break;
            }
            processed += 1;
            if let Some(cb) = progress_cb {
                let frac = if total_media > 0 {
                    processed as f64 / total_media as f64
                } else {
                    1.0
                };
                cb(
                    "Perceptual images",
                    60.0 + frac * 30.0,
                    processed,
                    total_media,
                    &e.filename,
                );
            }
            if let Ok(seq) = extract_or_load_perceptual_sequence(db, ffmpeg_path, &e.file_key) {
                if !seq.is_empty() {
                    items.push((e, seq));
                }
            }
        }

        let stop = || wait_while_paused(cancel_flag, pause_flag.map(|p| p.as_ref()));
        let mut lsh_index: HashMap<ImageBand, Vec<ImageRank>> = HashMap::new();
        for (idx, (_, seq)) in items.iter().enumerate() {
            if stop() {
                return Ok((perceptual_count, partial_count, reduced_coverage_buckets));
            }
            for (band, rank) in image_bands(seq, idx) {
                lsh_index.entry(band).or_default().push(rank);
            }
        }
        for bucket in lsh_index.values_mut() {
            if stop() {
                return Ok((perceptual_count, partial_count, reduced_coverage_buckets));
            }
            if bucket.len() > EXHAUSTIVE_IMAGE_BUCKET {
                reduced_coverage_buckets += 1;
                bucket.sort_unstable();
            }
        }

        // Keep only one image's candidates and a bounded group of writes.
        // Never pause, compare signatures, or report progress with SQLite locked.
        const WRITE_BATCH: usize = 128;
        let mut save = |batch: &mut Vec<(usize, usize, TemporalAlignment)>| -> Result<(), String> {
            if batch.is_empty() {
                return Ok(());
            }
            let mut conn = db.lock_conn()?;
            let tx = conn.transaction().map_err(|e| e.to_string())?;
            for (i, j, align) in batch.drain(..) {
                let ea = &items[i].0;
                let eb = &items[j].0;
                let (k1, k2, sa, ea_t, sb, eb_t, pa, pb) = if ea.file_key <= eb.file_key {
                    (
                        &ea.file_key,
                        &eb.file_key,
                        align.overlap_start_a,
                        align.overlap_end_a,
                        align.overlap_start_b,
                        align.overlap_end_b,
                        align.overlap_pct_a,
                        align.overlap_pct_b,
                    )
                } else {
                    (
                        &eb.file_key,
                        &ea.file_key,
                        align.overlap_start_b,
                        align.overlap_end_b,
                        align.overlap_start_a,
                        align.overlap_end_a,
                        align.overlap_pct_b,
                        align.overlap_pct_a,
                    )
                };
                let kind = if align.is_partial {
                    partial_count += 1;
                    "partial_overlap"
                } else {
                    perceptual_count += 1;
                    "perceptual"
                };
                let details = serde_json::json!({
                    "algo_version": PERCEPTUAL_ALGO_VERSION,
                    "overlap_duration_secs": (ea_t - sa).max(0.0),
                    "is_partial": align.is_partial,
                    "reduced_coverage": reduced_coverage_buckets > 0,
                })
                .to_string();

                tx.execute(
                    "INSERT INTO similarity_edges (
                        id, file_key_a, file_key_b, match_kind, confidence,
                        overlap_start_a, overlap_end_a, overlap_start_b, overlap_end_b,
                        overlap_pct_a, overlap_pct_b, details_json, review_status, created_at
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 'pending', ?13)
                     ON CONFLICT(file_key_a, file_key_b, match_kind) DO UPDATE SET
                        confidence = excluded.confidence,
                        overlap_start_a = excluded.overlap_start_a,
                        overlap_end_a = excluded.overlap_end_a,
                        overlap_start_b = excluded.overlap_start_b,
                        overlap_end_b = excluded.overlap_end_b,
                        overlap_pct_a = excluded.overlap_pct_a,
                        overlap_pct_b = excluded.overlap_pct_b,
                        details_json = excluded.details_json",
                    params![
                        Uuid::new_v4().to_string(),
                        k1,
                        k2,
                        kind,
                        align.confidence,
                        sa,
                        ea_t,
                        sb,
                        eb_t,
                        pa,
                        pb,
                        details,
                        now
                    ],
                )
                .map_err(|e| e.to_string())?;
            }
            tx.commit().map_err(|e| e.to_string())
        };

        let mut batch = Vec::with_capacity(WRITE_BATCH);
        let mut partners = HashSet::new();
        'images: for (i, (ea, seq_a)) in items.iter().enumerate() {
            if stop() {
                break;
            }
            if let Some(cb) = progress_cb {
                cb("Comparing images", 90.0 + 8.0 * i as f64 / items.len() as f64,
                   i, items.len(), &ea.filename);
            }
            partners.clear();
            for (band, rank) in image_bands(seq_a, i) {
                let bucket = &lsh_index[&band];
                for &(_, _, j) in image_neighbors(bucket, rank) {
                    if j > i {
                        partners.insert(j);
                    }
                }
            }
            for &j in &partners {
                if stop() {
                    break 'images;
                }
                let (eb, seq_b) = &items[j];
                if ea.file_key == eb.file_key
                    || (ea.blake3_hash.is_some() && ea.blake3_hash == eb.blake3_hash)
                {
                    continue;
                }
                let Some(align) = align_perceptual_sequences(
                    seq_a, ea.duration_secs.unwrap_or(1.0), seq_b, eb.duration_secs.unwrap_or(1.0),
                ) else {
                    continue;
                };
                if align.confidence >= min_conf {
                    batch.push((i, j, align));
                    if batch.len() == WRITE_BATCH {
                        save(&mut batch)?;
                    }
                }
            }
        }
        save(&mut batch)?;
    }

    Ok((perceptual_count, partial_count, reduced_coverage_buckets))
}

pub fn run_full_duplicate_scan(
    db: &Database,
    ffmpeg_path: Option<&Path>,
    also_sha256: bool,
    include_perceptual: bool,
    cancel_flag: &Arc<AtomicBool>,
) -> Result<DuplicateScanSummary, String> {
    run_full_duplicate_scan_with_progress(
        db,
        ffmpeg_path,
        also_sha256,
        include_perceptual,
        cancel_flag,
        None,
    )
}

pub fn run_full_duplicate_scan_with_progress(
    db: &Database,
    ffmpeg_path: Option<&Path>,
    also_sha256: bool,
    include_perceptual: bool,
    cancel_flag: &Arc<AtomicBool>,
    progress_cb: Option<&DuplicateProgressCb>,
) -> Result<DuplicateScanSummary, String> {
    run_full_duplicate_scan_with_progress_controlled(
        db,
        ffmpeg_path,
        also_sha256,
        include_perceptual,
        cancel_flag,
        None,
        progress_cb,
    )
}

pub fn run_full_duplicate_scan_with_progress_controlled(
    db: &Database,
    ffmpeg_path: Option<&Path>,
    also_sha256: bool,
    include_perceptual: bool,
    cancel_flag: &Arc<AtomicBool>,
    pause_flag: Option<&Arc<AtomicBool>>,
    progress_cb: Option<&DuplicateProgressCb>,
) -> Result<DuplicateScanSummary, String> {
    let started = std::time::Instant::now();
    let workers = db
        .get_setting::<crate::tasks::ResourceBudgets>("resource_budgets")
        .ok()
        .flatten()
        .map(|b| b.cpu_workers)
        .unwrap_or(4);
    let (exact_groups_found, bytes_hashed) = detect_exact_duplicates_with_progress_controlled(
        db,
        also_sha256,
        workers,
        cancel_flag,
        pause_flag,
        progress_cb,
    )?;
    let mut equivalent_pairs_found = 0usize;
    let mut perceptual_pairs_found = 0usize;
    let mut partial_overlaps_found = 0usize;
    let mut reduced_coverage_buckets = 0usize;

    if let Some(ff) = ffmpeg_path {
        if !wait_while_paused(cancel_flag, pause_flag.map(|p| p.as_ref())) {
            equivalent_pairs_found = detect_equivalent_encoded_media_with_progress_controlled(
                db,
                ff,
                cancel_flag,
                pause_flag,
                progress_cb,
            )?;
        }
        if include_perceptual && !wait_while_paused(cancel_flag, pause_flag.map(|p| p.as_ref())) {
            let (perc, part, reduced) = detect_perceptual_similarities_detailed_controlled(
                db,
                ff,
                cancel_flag,
                pause_flag,
                progress_cb,
            )?;
            perceptual_pairs_found = perc;
            partial_overlaps_found = part;
            reduced_coverage_buckets = reduced;
        }
    }
    let canceled = cancel_flag.load(Ordering::Relaxed);
    if !canceled {
        if let Some(cb) = progress_cb {
            cb("Finalizing", 99.0, 1, 1, "");
        }
    }

    Ok(DuplicateScanSummary {
        exact_groups_found,
        equivalent_pairs_found,
        perceptual_pairs_found,
        partial_overlaps_found,
        bytes_hashed,
        elapsed_ms: started.elapsed().as_millis(),
        canceled,
        reduced_coverage_buckets,
    })
}

/// Group similarity edges into connected components with balanced retention recommendations.
pub fn list_duplicate_groups(
    db: &Database,
    match_kind_filter: Option<&str>,
) -> Result<Vec<DuplicateGroup>, String> {
    let edges: Vec<DuplicateEdgeInfo> = {
        let conn = db.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, file_key_a, file_key_b, match_kind, confidence,
                        overlap_start_a, overlap_end_a, overlap_start_b, overlap_end_b,
                        overlap_pct_a, overlap_pct_b, details_json, review_status
                 FROM similarity_edges
                 WHERE review_status != 'dismissed'
                 ORDER BY confidence DESC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(DuplicateEdgeInfo {
                    id: r.get(0)?,
                    file_key_a: r.get(1)?,
                    file_key_b: r.get(2)?,
                    match_kind: r.get(3)?,
                    confidence: r.get(4)?,
                    overlap_start_a: r.get(5)?,
                    overlap_end_a: r.get(6)?,
                    overlap_start_b: r.get(7)?,
                    overlap_end_b: r.get(8)?,
                    overlap_pct_a: r.get(9)?,
                    overlap_pct_b: r.get(10)?,
                    details_json: r.get(11)?,
                    review_status: r.get(12)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?
    };

    let filtered_edges: Vec<DuplicateEdgeInfo> = edges
        .into_iter()
        .filter(|e| {
            match_kind_filter
                .map(|f| f == "all" || e.match_kind == f)
                .unwrap_or(true)
        })
        .collect();
    if filtered_edges.is_empty() {
        return Ok(Vec::new());
    }

    let mut involved_keys: HashSet<String> = HashSet::new();
    for e in &filtered_edges {
        involved_keys.insert(e.file_key_a.clone());
        involved_keys.insert(e.file_key_b.clone());
    }
    let key_vec: Vec<String> = involved_keys.into_iter().collect();
    let entries = crate::catalog::load_entries_by_file_keys(db, &key_vec)?;
    let entry_map: HashMap<String, CatalogEntry> = entries
        .into_iter()
        .map(|e| (e.file_key.clone(), e))
        .collect();

    // An old match must not join otherwise unrelated live components through
    // a file that no longer has a current location. Keep the saved edge itself.
    let filtered_edges: Vec<_> = filtered_edges
        .into_iter()
        .filter(|edge| entry_map.contains_key(&edge.file_key_a) && entry_map.contains_key(&edge.file_key_b))
        .collect();

    // Load relationship links so derived/transcoded files are surfaced explicitly
    let rel_notes: HashMap<String, String> = {
        let conn = db.lock_conn()?;
        let mut stmt = conn
            .prepare("SELECT target_file_key, relationship_type FROM media_relationships WHERE target_file_key IS NOT NULL")
            .map_err(|e| e.to_string())?;
        let mut map = HashMap::new();
        for row in stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| e.to_string())?
            .flatten()
        {
            map.insert(row.0, row.1);
        }
        map
    };

    let build_group = |mut comp_entries: Vec<CatalogEntry>,
                       mut comp_edges: Vec<DuplicateEdgeInfo>|
     -> Option<DuplicateGroup> {
        if comp_entries.len() < 2 || comp_edges.is_empty() {
            return None;
        }
        // Balanced retention suggestion:
        // Prefer verified integrity + online + longest duration + non-derivative original + richer tag count,
        // without blindly assuming largest/HEVC/newest is always better.
        comp_entries.sort_by(|a, b| {
            let score = |e: &CatalogEntry| -> i64 {
                let mut s = 0i64;
                if e.is_online {
                    s += 1000;
                }
                if e.integrity_status == "valid" {
                    s += 500;
                }
                if e.integrity_status == "corrupted" {
                    s -= 1000;
                }
                if !rel_notes.contains_key(&e.file_key) {
                    s += 200;
                }
                s += (e.duration_secs.unwrap_or(0.0) * 10.0) as i64;
                s += (e.tags.len() as i64) * 20;
                s
            };
            score(b).cmp(&score(a)).then_with(|| a.file_key.cmp(&b.file_key))
        });

        // A remux can connect two otherwise byte-identical copies. Never allow
        // arbitrary HashSet traversal to arm Trash for the remux as an exact copy.
        comp_edges.sort_unstable_by(|a, b| a.id.cmp(&b.id));
        let group_kind = if comp_edges.iter().any(|edge| edge.match_kind == "equivalent_stream") {
            "equivalent_stream".to_string()
        } else {
            comp_edges[0].match_kind.clone()
        };
        let is_exact_like = matches!(group_kind.as_str(), "exact" | "equivalent_stream");
        let keep_key = comp_entries[0].file_key.clone();
        let total_size: u64 = comp_entries.iter().map(|e| e.size_bytes).sum();
        let keep_size = comp_entries[0].size_bytes;
        let savings = if is_exact_like {
            total_size.saturating_sub(keep_size)
        } else {
            0
        };
        let avg_conf =
            comp_edges.iter().map(|e| e.confidence).sum::<f64>() / comp_edges.len() as f64;

        let members = comp_entries
            .into_iter()
            .map(|e| {
                // Perceptual & partial matches always require manual review (no auto-trash recommendation)
                let is_keep = is_exact_like && e.file_key == keep_key;
                let rel = rel_notes.get(&e.file_key).cloned();
                let reason = if is_keep {
                    if rel.is_none() {
                        "Suggested keep (verified/primary copy with longest duration & tags)"
                            .to_string()
                    } else {
                        "Suggested keep (highest completeness/integrity score)".to_string()
                    }
                } else if let Some(ref r) = rel {
                    format!("Derived copy ({r}) — review before cleanup")
                } else if group_kind == "exact" {
                    "Byte-identical duplicate — review before cleanup".to_string()
                } else {
                    "Similar/near-duplicate — manual side-by-side review required".to_string()
                };
                DuplicateMember {
                    entry: e,
                    suggested_keep: is_keep,
                    keep_reason: reason,
                    relationship_note: rel,
                }
            })
            .collect();

        Some(DuplicateGroup {
            group_id: format!("dup-{}", comp_edges[0].id),
            match_kind: group_kind,
            confidence: avg_conf,
            estimated_savings_bytes: savings,
            members,
            edges: comp_edges,
        })
    };

    let mut groups = Vec::new();

    // 1. Exact & equivalent_stream edges are transitive equivalences -> group by connected components
    let mut transitive_adj: HashMap<String, Vec<usize>> = HashMap::new();
    let mut pairwise_edge_idxs: Vec<usize> = Vec::new();
    for (idx, e) in filtered_edges.iter().enumerate() {
        if matches!(e.match_kind.as_str(), "exact" | "equivalent_stream") {
            transitive_adj
                .entry(e.file_key_a.clone())
                .or_default()
                .push(idx);
            transitive_adj
                .entry(e.file_key_b.clone())
                .or_default()
                .push(idx);
        } else {
            pairwise_edge_idxs.push(idx);
        }
    }

    let mut visited_keys: HashSet<String> = HashSet::new();
    let all_keys: Vec<String> = transitive_adj.keys().cloned().collect();
    for start in all_keys {
        if visited_keys.contains(&start) {
            continue;
        }
        let mut stack = vec![start.clone()];
        let mut comp_keys = Vec::new();
        let mut comp_edge_idxs = HashSet::new();
        while let Some(cur) = stack.pop() {
            if !visited_keys.insert(cur.clone()) {
                continue;
            }
            comp_keys.push(cur.clone());
            if let Some(eidxs) = transitive_adj.get(&cur) {
                for &ei in eidxs {
                    comp_edge_idxs.insert(ei);
                    let e = &filtered_edges[ei];
                    if !visited_keys.contains(&e.file_key_a) {
                        stack.push(e.file_key_a.clone());
                    }
                    if !visited_keys.contains(&e.file_key_b) {
                        stack.push(e.file_key_b.clone());
                    }
                }
            }
        }
        let comp_entries: Vec<CatalogEntry> = comp_keys
            .iter()
            .filter_map(|k| entry_map.get(k).cloned())
            .collect();
        let comp_edges: Vec<DuplicateEdgeInfo> = comp_edge_idxs
            .into_iter()
            .map(|i| filtered_edges[i].clone())
            .collect();
        if let Some(g) = build_group(comp_entries, comp_edges) {
            groups.push(g);
        }
    }

    // 2. Perceptual & partial_overlap edges stay strictly pairwise (A~B and B~C must NOT imply A~C)
    for idx in pairwise_edge_idxs {
        let edge = filtered_edges[idx].clone();
        if let (Some(ea), Some(eb)) = (
            entry_map.get(&edge.file_key_a),
            entry_map.get(&edge.file_key_b),
        ) {
            if let Some(g) = build_group(vec![ea.clone(), eb.clone()], vec![edge]) {
                groups.push(g);
            }
        }
    }

    groups.sort_by(|a, b| b.estimated_savings_bytes.cmp(&a.estimated_savings_bytes)
        .then_with(|| a.group_id.cmp(&b.group_id)));
    Ok(groups)
}

pub fn dismiss_similarity_edge(db: &Database, edge_id: &str) -> Result<(), String> {
    let conn = db.lock_conn()?;
    conn.execute(
        "UPDATE similarity_edges SET review_status = 'dismissed' WHERE id = ?1",
        params![edge_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Merge compatible active tags from redundant copies into the retained asset.
pub fn merge_tags_from_copies(
    db: &Database,
    from_asset_ids: &[String],
    into_asset_id: &str,
) -> Result<usize, String> {
    let mut tag_names: Vec<String> = Vec::new();
    {
        let conn = db.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT DISTINCT t.name FROM media_tags mt
                 JOIN tags t ON t.id = mt.tag_id
                 WHERE mt.asset_id = ?1 AND mt.status = 'active'",
            )
            .map_err(|e| e.to_string())?;
        for aid in from_asset_ids {
            if aid == into_asset_id {
                continue;
            }
            for name in stmt
                .query_map(params![aid], |r| r.get::<_, String>(0))
                .map_err(|e| e.to_string())?
                .flatten()
            {
                if !tag_names.contains(&name) {
                    tag_names.push(name);
                }
            }
        }
    }
    assign_tags_bulk(db, &[into_asset_id.to_string()], &tag_names, "manual", 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_hashing_reads_only_distinct_files_that_collide_in_quick_index() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(dir.path()).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let bytes = vec![0x41; 1024 * 1024];
        let first = dir.path().join("first.mp4");
        std::fs::write(&first, &bytes).unwrap();
        let identity = |p: &Path| crate::platform::capture_file_identity(p).unwrap();
        crate::catalog::ensure_path_in_catalog(&db, &first, None).unwrap();
        assert_eq!(detect_exact_duplicates(&db, false, 2, &cancel).unwrap(), (0, 0));
        let alias = dir.path().join("alias.mp4");
        if std::fs::hard_link(&first, &alias).is_ok() {
            // An independent index avoids conflating reporting known hard
            // links with comparing two different physical candidates below.
            let index = tempfile::tempdir().unwrap();
            let links_db = Database::open(index.path()).unwrap();
            crate::catalog::ensure_path_in_catalog(&links_db, &first, None).unwrap();
            crate::catalog::ensure_path_in_catalog(&links_db, &alias, None).unwrap();
            assert_eq!(detect_exact_duplicates(&links_db, false, 2, &cancel).unwrap(), (0, 0));
        }
        let second = dir.path().join("different-middle.mp4");
        let mut alternative = bytes.clone();
        alternative[bytes.len()/3] ^= 1;
        std::fs::write(&second, &alternative).unwrap();
        assert_eq!(identity(&first).head_hash, identity(&second).head_hash);
        crate::catalog::ensure_path_in_catalog(&db, &second, None).unwrap();
        assert_eq!(detect_exact_duplicates(&db, false, 2, &cancel).unwrap(), (0, 2 * bytes.len() as u64));
        assert_eq!(detect_exact_duplicates(&db, false, 2, &cancel).unwrap(), (0, 0));
        let same = dir.path().join("identical-copy.mp4");
        std::fs::write(&same, bytes).unwrap();
        crate::catalog::ensure_path_in_catalog(&db, &same, None).unwrap();
        assert_eq!(detect_exact_duplicates(&db, false, 2, &cancel).unwrap(), (1, 1024*1024));
    }

    #[test]
    fn repeat_exact_scan_reuses_hashes_and_does_not_rewrite_reviewed_edges() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(dir.path()).unwrap();
        for filename in ["b.mp4", "a.mp4"] {
            let path = dir.path().join(filename);
            std::fs::write(&path, vec![0x41; 8192]).unwrap();
            crate::catalog::ensure_path_in_catalog(&db, &path, None).unwrap();
        }
        let cancel = Arc::new(AtomicBool::new(false));
        assert_eq!(detect_exact_duplicates(&db, false, 2, &cancel).unwrap(), (1, 16_384));
        db.lock_conn().unwrap().execute(
            "UPDATE similarity_edges SET review_status = 'dismissed' WHERE match_kind = 'exact'", [],
        ).unwrap();
        let snapshot = || {
            let conn = db.lock_conn().unwrap();
            let (id, status): (String, String) = conn.query_row(
                "SELECT id, review_status FROM similarity_edges WHERE match_kind = 'exact'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            ).unwrap();
            let changes: i64 = conn.query_row("SELECT total_changes()", [], |r| r.get(0)).unwrap();
            (id, status, changes)
        };
        let before = snapshot();
        assert_eq!(before.1, "dismissed");
        assert_eq!(detect_exact_duplicates(&db, false, 2, &cancel).unwrap(), (1, 0));
        assert_eq!(snapshot(), before, "an unchanged scan must preserve review state and avoid writes");
    }

    #[test]
    #[ignore = "manual synthetic catalog benchmark"]
    fn benchmark_exact_scan_projection() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(dir.path()).unwrap();
        let media = dir.path().join("media");
        std::fs::create_dir(&media).unwrap();
        for i in 0..5_000u32 {
            std::fs::write(media.join(format!("clip-{i:04}.mp4")), (i / 2).to_le_bytes()).unwrap();
        }
        let root = crate::catalog::add_library_root(&db, &media, None, true, vec![], false, 0).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let report = crate::catalog::scan_library_root(&db, &root.id, None, Some(0), &cancel, None).unwrap();
        assert_eq!(report.discovered_files, 5_000);
        assert_eq!(detect_exact_duplicates(&db, false, 4, &cancel).unwrap().0, 2_500);
        let mut display_times = Vec::new();
        let mut projection_times = Vec::new();
        for _ in 0..7 {
            let start = std::time::Instant::now();
            let display = load_all_online_entries_paged(&db, None).unwrap();
            display_times.push(start.elapsed());
            let start = std::time::Instant::now();
            let projection = load_exact_scan_entries(&db, true).unwrap();
            projection_times.push(start.elapsed());
            assert_eq!(projection.len(), 5_000);
            assert!(display.iter().zip(&projection).all(|(before, after)| {
                before.file_key == after.file_key && before.blake3_hash == after.blake3_hash
            }));
        }
        display_times.sort_unstable();
        projection_times.sort_unstable();
        eprintln!("5000 catalog rows, median: full display query {:.3} ms, exact scan projection {:.3} ms",
            display_times[3].as_secs_f64() * 1000.0,
            projection_times[3].as_secs_f64() * 1000.0);
    }

    #[test]
    fn duplicate_review_never_labels_a_mixed_stream_component_byte_identical() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(dir.path()).unwrap();
        let mut keys = Vec::new();
        for (name, bytes) in [("a.mp4", "same"), ("b.mp4", "same"), ("c.mkv", "remux")] {
            let p = dir.path().join(name);
            std::fs::write(&p, bytes).unwrap();
            keys.push(crate::catalog::ensure_path_in_catalog(&db, &p, None).unwrap().0);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        assert_eq!(detect_exact_duplicates(&db, false, 2, &cancel).unwrap().0, 1);
        let (a, b) = ordered_pair(&keys[1], &keys[2]);
        db.lock_conn().unwrap().execute(
            "INSERT INTO similarity_edges
             (id, file_key_a, file_key_b, match_kind, confidence, review_status, created_at)
             VALUES ('remux', ?1, ?2, 'equivalent_stream', 0.99, 'pending', 1)",
            params![a, b],
        ).unwrap();

        let ids = (0..20).map(|_| {
            let groups = list_duplicate_groups(&db, None).unwrap();
            assert_eq!(groups.len(), 1);
            let group = &groups[0];
            assert_eq!(group.members.len(), 3);
            assert_eq!(group.match_kind, "equivalent_stream", "mixed copies need manual review");
            (group.group_id.clone(), group.members[0].entry.file_key.clone())
        }).collect::<HashSet<_>>();
        assert_eq!(ids.len(), 1, "unchanged reads must not silently change group or keeper");
        let exact = list_duplicate_groups(&db, Some("exact")).unwrap();
        assert_eq!(exact[0].match_kind, "exact");
        assert_eq!(exact[0].members.len(), 2);
        assert!(exact[0].members.iter().all(|m| m.entry.file_key != keys[2]));
    }

    #[test]
    fn duplicate_review_stopped_before_start_is_not_a_failure_and_can_restart() {
        let dir = tempfile::tempdir().unwrap();
        let svc = crate::app_service::AppService::new_for_test(dir.path().to_owned()).unwrap();
        let stopped = svc.duplicates_run_scan_with_progress(
            false, false, None, Some(Arc::new(AtomicBool::new(true))), None,
        ).unwrap();
        assert!(stopped.canceled);
        assert_eq!(svc.task_manager.active_permit_count("cpu"), 0);
        assert!(!svc.duplicates_run_scan(false, false).unwrap().canceled);
        let states = svc.task_manager.list_tasks().unwrap().into_iter()
            .filter(|t| t.task_type == "duplicate_scan").map(|t| t.state).collect::<HashSet<_>>();
        assert_eq!(states, HashSet::from(["canceled".to_string(), "completed".to_string()]));
    }

    #[test]
    fn duplicate_review_image_neighborhoods_are_bounded_and_symmetric() {
        let hashes = vec![TimedPerceptualHash { timestamp_secs: 0.0, phash: 1, dhash: 2 }; 3];
        assert_eq!(image_bands(&hashes, 0).len(), 8, "identical frames do not inflate buckets");
        let mut bucket: Vec<_> = (0..4096).map(|i| ((4095 - i) as u64, 0, i)).collect();
        bucket.sort_unstable();
        assert_eq!(image_neighbors(&bucket[..256], bucket[42]).len(), 256);
        for &rank in &bucket {
            let partners = image_neighbors(&bucket, rank);
            assert!(partners.len() > 1 && partners.len() <= 2 * IMAGE_NEIGHBOR_RADIUS + 1);
            for &other in partners {
                assert!(image_neighbors(&bucket, other).contains(&rank));
            }
        }
    }

    #[test]
    fn duplicate_review_dense_images_cover_the_tail_and_stop_before_more_comparisons() {
        // Supply cached one-frame sequences to the real catalog scan. All eight
        // bands are dense; no other band can accidentally rescue the last files.
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(dir.path()).unwrap();
        let hash = serde_json::to_string(&vec![TimedPerceptualHash {
            timestamp_secs: 0.0,
            phash: 0xa54b,
            dhash: 0x531d,
        }]).unwrap();
        const COUNT: usize = 265;
        for i in 0..COUNT {
            let p = dir.path().join(format!("frame-{i:04}.png"));
            std::fs::write(&p, i.to_le_bytes()).unwrap();
            let (key, _) = crate::catalog::ensure_path_in_catalog(&db, &p, None).unwrap();
            db.lock_conn().unwrap().execute(
                "INSERT INTO fingerprints (id, file_key, fp_type, algo_version, value_text, created_at)
                 VALUES (?1, ?2, 'perceptual_seq', ?3, ?4, 1)",
                params![Uuid::new_v4().to_string(), key, PERCEPTUAL_ALGO_VERSION, hash],
            ).unwrap();
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let scan = |cb: Option<&DuplicateProgressCb>| {
            detect_perceptual_similarities_detailed_controlled(
                &db, Path::new("not-used-with-cached-images"), &cancel, None, cb,
            ).unwrap()
        };
        let (pairs, partial, dense) = scan(None);
        assert_eq!(dense, 8);
        assert_eq!(partial, 0);
        let members: usize = db.lock_conn().unwrap().query_row(
            "SELECT COUNT(*) FROM (
                SELECT file_key_a FROM similarity_edges UNION SELECT file_key_b FROM similarity_edges
             )",
            [], |r| r.get(0),
        ).unwrap();
        assert_eq!(members, COUNT, "no image may be silently excluded by catalog order");
        assert!(pairs < COUNT * 64, "identical signatures must not fan out quadratically");

        let stop = cancel.clone();
        let cb: DuplicateProgressCb = Arc::new(move |phase, _, _, _, _| {
            if phase == "Comparing images" {
                stop.store(true, Ordering::Relaxed);
            }
        });
        assert_eq!(scan(Some(&cb)).0, 0);
        assert!(cancel.load(Ordering::Relaxed));
    }

    #[test]
    fn perceptual_similarity_chain_stays_pairwise_not_transitive() {
        let dir = std::env::temp_dir().join(format!("ms_dup_pairwise_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir).unwrap();
        let media_dir = dir.join("media");
        std::fs::create_dir_all(&media_dir).unwrap();

        let mut keys = Vec::new();
        for (idx, name) in ["a.mp4", "b.mp4", "c.mp4"].iter().enumerate() {
            let p = media_dir.join(name);
            std::fs::write(&p, vec![(idx as u8) + 1; 2048]).unwrap();
            let (fk, _) = crate::catalog::ensure_path_in_catalog(&db, &p, None).unwrap();
            keys.push(fk);
        }

        // Seed A ~ B and B ~ C perceptual similarity edges
        let now = Utc::now().timestamp();
        {
            let conn = db.lock_conn().unwrap();
            for (x, y) in [(&keys[0], &keys[1]), (&keys[1], &keys[2])] {
                let (k1, k2) = ordered_pair(x, y);
                conn.execute(
                    "INSERT INTO similarity_edges (id, file_key_a, file_key_b, match_kind, confidence, details_json, review_status, created_at)
                     VALUES (?1, ?2, ?3, 'perceptual', 0.92, '{\"algo_version\":\"phash_dhash_v1\"}', 'pending', ?4)",
                    params![Uuid::new_v4().to_string(), k1, k2, now],
                )
                .unwrap();
            }
        }

        let groups = list_duplicate_groups(&db, Some("perceptual")).unwrap();
        assert_eq!(
            groups.len(),
            2,
            "A~B and B~C must remain 2 separate pairwise groups, not 1 transitive cluster"
        );
        for g in &groups {
            assert_eq!(g.members.len(), 2);
            assert!(
                g.members.iter().all(|m| !m.suggested_keep),
                "perceptual pairs must require manual review"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn large_equivalent_group_keeps_members_connected_without_exact_hash_edges() {
        let mut hashes = vec![Some("same-bytes".to_string()); 127];
        hashes.push(Some("variant-b".to_string()));
        hashes.push(Some("variant-c".to_string()));
        let pairs = bounded_equivalent_comparisons(&hashes);
        assert_eq!(pairs.len(), hashes.len() - 1);

        let mut reached = HashSet::from([pairs[0].0]);
        loop {
            let before = reached.len();
            for (a, b) in &pairs {
                if reached.contains(a) {
                    reached.insert(*b);
                }
                if reached.contains(b) {
                    reached.insert(*a);
                }
            }
            if reached.len() == before {
                break;
            }
        }
        assert_eq!(reached.len(), hashes.len(), "every member must connect to the representative graph");
        assert!(pairs.iter().all(|(a, b)| hashes[*a].is_none() || hashes[*a] != hashes[*b]));
        assert!(bounded_equivalent_comparisons(&vec![Some("one-hash".to_string()); 200]).is_empty());
    }

    #[test]
    fn wait_while_paused_blocks_until_resumed_or_canceled() {
        let cancel = Arc::new(AtomicBool::new(false));
        let pause = Arc::new(AtomicBool::new(true));

        let c1 = cancel.clone();
        let p1 = pause.clone();
        let resumed = std::thread::spawn(move || wait_while_paused(&c1, Some(&p1)));
        std::thread::sleep(std::time::Duration::from_millis(40));
        assert!(!resumed.is_finished(), "must remain paused while pause_flag is true");
        pause.store(false, Ordering::Relaxed);
        assert!(!resumed.join().unwrap(), "resumed call must not report canceled");

        pause.store(true, Ordering::Relaxed);
        let c2 = cancel.clone();
        let p2 = pause.clone();
        let canceled = std::thread::spawn(move || wait_while_paused(&c2, Some(&p2)));
        std::thread::sleep(std::time::Duration::from_millis(40));
        cancel.store(true, Ordering::Relaxed);
        assert!(canceled.join().unwrap(), "cancel while paused must unblock and return true");
    }

    #[test]
    fn metadata_change_invalidates_duplicate_and_visual_caches() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(dir.path()).unwrap();
        let path = dir.path().join("visual-cache.mp4");
        std::fs::write(&path, vec![0x41u8; 4096]).unwrap();
        let (file_key, _) = crate::catalog::ensure_path_in_catalog(&db, &path, None).unwrap();
        let mut entries = load_exact_scan_entries(&db, false).unwrap();
        assert_eq!(entries.len(), 1);

        {
            let conn = db.lock_conn().unwrap();
            for fp_type in ["stream_hash", "similario_sig", "perceptual_hash"] {
                conn.execute(
                    "INSERT INTO fingerprints (id, file_key, fp_type, algo_version, value_text, created_at) VALUES (?1, ?2, ?3, 'test', 'cached', 1)",
                    params![Uuid::new_v4().to_string(), file_key, fp_type],
                ).unwrap();
            }
            conn.execute(
                "INSERT INTO analysis_results (id, file_key, analysis_type, algo_version, result_json, created_at) VALUES (?1, ?2, 'visual', 'test', '{}', 1)",
                params![Uuid::new_v4().to_string(), file_key],
            ).unwrap();
            conn.execute(
                "INSERT INTO media_embeddings (id, file_key, model_version, dimensions, vector_blob, created_at) VALUES (?1, ?2, 'test', 1, X'00', 1)",
                params![Uuid::new_v4().to_string(), file_key],
            ).unwrap();
            conn.execute(
                "INSERT INTO similarity_edges (id, file_key_a, file_key_b, match_kind, confidence, review_status, created_at) VALUES (?1, ?2, ?2, 'equivalent_stream', 0.99, 'pending', 1)",
                params![Uuid::new_v4().to_string(), file_key],
            ).unwrap();
        }

        let touched = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::File::open(&path).unwrap().set_times(std::fs::FileTimes::new().set_modified(touched)).unwrap();
        refresh_changed_duplicate_signatures(&db, &mut entries, &Arc::new(AtomicBool::new(false))).unwrap();
        let conn = db.lock_conn().unwrap();
        let stale_fingerprints: i64 = conn.query_row(
            "SELECT COUNT(*) FROM fingerprints WHERE file_key = ?1 AND fp_type != 'head_tail'",
            params![file_key], |row| row.get(0),
        ).unwrap();
        assert_eq!(stale_fingerprints, 0, "visual/stream fingerprints must be invalidated");
        for table in ["analysis_results", "media_embeddings"] {
            let count: i64 = conn.query_row(&format!("SELECT COUNT(*) FROM {table} WHERE file_key = ?1"), params![file_key], |row| row.get(0)).unwrap();
            assert_eq!(count, 0, "stale {table} rows must be invalidated after metadata changes");
        }
        let edges: i64 = conn.query_row(
            "SELECT COUNT(*) FROM similarity_edges WHERE file_key_a = ?1 OR file_key_b = ?1",
            params![file_key], |row| row.get(0),
        ).unwrap();
        assert_eq!(edges, 0, "stale similarity edges must be invalidated after metadata changes");
    }

    #[test]
    fn similario_compare_config_maps_threshold_monotonically() {
        let strict = similario_compare_config(99.0);
        let default_cfg = similario_compare_config(DEFAULT_PERCEPTUAL_MATCH_PCT);
        let loose = similario_compare_config(70.0);
        assert!(strict.tolerance < default_cfg.tolerance);
        assert!(default_cfg.tolerance < loose.tolerance);
        assert!(strict.tolerance >= 0.03);
        assert!(loose.tolerance <= 0.42);
    }

    #[test]
    fn similario_tool_shims_support_arbitrary_binary_paths() {
        let dir = std::env::temp_dir().join(format!("ms_sim_shims_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir).unwrap();

        let custom_dir = dir.join("custom_tools");
        std::fs::create_dir_all(&custom_dir).unwrap();
        let custom_ff = custom_dir.join("my-custom-ffmpeg-9.1");
        let custom_fp = custom_dir.join("my-custom-ffprobe-9.1");
        std::fs::write(&custom_ff, b"#!/bin/sh\nexit 0\n").unwrap();
        std::fs::write(&custom_fp, b"#!/bin/sh\nexit 0\n").unwrap();

        let shim_dir = ensure_similario_tool_shims(&db, &custom_ff, Some(&custom_fp))
            .expect("create tool shims");
        #[cfg(target_os = "windows")]
        let (ff_name, fp_name) = ("ffmpeg.exe", "ffprobe.exe");
        #[cfg(not(target_os = "windows"))]
        let (ff_name, fp_name) = ("ffmpeg", "ffprobe");

        assert!(shim_dir.join(ff_name).exists(), "ffmpeg shim must exist");
        assert!(shim_dir.join(fp_name).exists(), "ffprobe shim must exist");
        let path_env = std::env::var_os("PATH").unwrap_or_default();
        assert!(
            std::env::split_paths(&path_env).any(|p| p == shim_dir),
            "shim dir must be prepended to PATH"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn similario_pair_score_identifies_identical_and_different_hashes() {
        use similario_core::visual::{HashBits, TemporalHash, VideoSignature, HASH_BITS};

        let make_hash = |ones: bool| {
            let mut bits = HashBits::ZERO;
            if ones {
                for i in 0..HASH_BITS {
                    bits.set(i, true);
                }
            }
            TemporalHash {
                start_ms: 0,
                end_ms: 6000,
                bits,
            }
        };
        let sig_a = VideoSignature {
            path: PathBuf::from("/a.mp4"),
            duration_ms: 60_000,
            aspect_ratio: 16.0 / 9.0,
            visual_hashes: vec![make_hash(false); 5],
            audio_fingerprint: None,
            metadata: None,
        };
        let sig_same = VideoSignature {
            path: PathBuf::from("/b.mp4"),
            duration_ms: 60_000,
            aspect_ratio: 16.0 / 9.0,
            visual_hashes: vec![make_hash(false); 5],
            audio_fingerprint: None,
            metadata: None,
        };
        let sig_inv = VideoSignature {
            path: PathBuf::from("/c.mp4"),
            duration_ms: 60_000,
            aspect_ratio: 16.0 / 9.0,
            visual_hashes: vec![make_hash(true); 5],
            audio_fingerprint: None,
            metadata: None,
        };

        let score_same = compute_similario_pair_score(
            &sig_a,
            &sig_same,
            &similario_core::SimilarityKind::Identical,
        );
        let score_diff = compute_similario_pair_score(
            &sig_a,
            &sig_inv,
            &similario_core::SimilarityKind::Similar,
        );
        assert!((score_same - 1.0).abs() < 1e-6);
        assert!(score_diff < 0.01);
    }

    #[test]
    #[ignore = "opt-in real ffmpeg/ffprobe smoke test; set MEDIA_SHACK_PROBE_FIXTURE, MEDIA_SHACK_FFMPEG, MEDIA_SHACK_FFPROBE"]
    fn real_probe_and_perceptual_smoke() {
        let env_path = |key: &str| -> PathBuf {
            match std::env::var_os(key) {
                Some(v) if !v.is_empty() => PathBuf::from(v),
                _ => panic!("{key} must be set to run real_probe_and_perceptual_smoke"),
            }
        };
        let fixture_dir = env_path("MEDIA_SHACK_PROBE_FIXTURE");
        let ffmpeg = env_path("MEDIA_SHACK_FFMPEG");
        let ffprobe = env_path("MEDIA_SHACK_FFPROBE");
        assert!(
            fixture_dir.is_dir(),
            "Fixture dir missing: {}",
            fixture_dir.display()
        );
        assert!(ffmpeg.is_file(), "ffmpeg missing: {}", ffmpeg.display());
        assert!(ffprobe.is_file(), "ffprobe missing: {}", ffprobe.display());

        // Temporary DB lives outside the read-only fixture directory.
        let db_dir = tempfile::tempdir().unwrap();
        let db = Database::open(db_dir.path()).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));

        let root = crate::catalog::add_library_root(
            &db,
            &fixture_dir,
            Some("probe-smoke"),
            true,
            Vec::new(),
            false,
            1,
        )
        .expect("register fixture library root");

        let probe_started = std::time::Instant::now();
        let _scan_report = crate::catalog::scan_library_root(
            &db,
            &root.id,
            Some(&ffprobe),
            Some(1),
            &cancel,
            None,
        )
        .expect("scan_library_root with ffprobe");
        let probe_ms = probe_started.elapsed().as_millis();

        let catalog_page = query_catalog(
            &db,
            &CatalogFilter {
                media_type: Some("video".to_string()),
                online_only: Some(true),
                limit: Some(100),
                ..Default::default()
            },
        )
        .expect("query catalog videos");
        assert_eq!(catalog_page.items.len(), 12, "expected 12 probed video clips");
        for e in &catalog_page.items {
            assert_eq!(
                e.video_codec.as_deref(),
                Some("h264"),
                "expected h264 codec for {}",
                e.filename
            );
            assert!(
                e.duration_secs.is_some_and(|d| d > 0.0),
                "expected positive duration for {}",
                e.filename
            );
            assert_eq!(e.width, Some(320), "expected width 320 for {}", e.filename);
            assert_eq!(e.height, Some(180), "expected height 180 for {}", e.filename);
        }

        let cold = run_full_duplicate_scan(&db, Some(&ffmpeg), false, true, &cancel)
            .expect("cold full duplicate scan");
        assert!(!cold.canceled, "cold scan must not be canceled");
        assert_eq!(cold.exact_groups_found, 2, "expected 2 exact duplicate groups");

        let exact_groups = list_duplicate_groups(&db, Some("exact")).unwrap();
        assert_eq!(exact_groups.len(), 2);
        for g in &exact_groups {
            assert_eq!(
                g.members.iter().filter(|m| m.suggested_keep).count(),
                1,
                "each exact group must suggest exactly one keeper"
            );
        }

        let perceptual_groups = list_duplicate_groups(&db, Some("perceptual")).unwrap();
        for g in &perceptual_groups {
            assert!(
                g.members.iter().all(|m| !m.suggested_keep),
                "perceptual groups must require manual review"
            );
        }

        let sig_jsons: Vec<String> = {
            let conn = db.lock_conn().unwrap();
            let mut stmt = conn
                .prepare("SELECT value_text FROM fingerprints WHERE fp_type = 'similario_sig'")
                .unwrap();
            stmt.query_map([], |r| r.get::<_, String>(0))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
        };
        assert_eq!(
            sig_jsons.len(),
            12,
            "expected 12 cached similario_sig perceptual signatures"
        );
        for json in &sig_jsons {
            let sig: similario_core::VideoSignature =
                serde_json::from_str(json).expect("valid similario_core::VideoSignature JSON");
            assert!(
                !sig.visual_hashes.is_empty(),
                "perceptual signature must contain nonzero visual hashes"
            );
        }

        let warm = run_full_duplicate_scan(&db, Some(&ffmpeg), false, true, &cancel)
            .expect("warm full duplicate scan");
        assert!(!warm.canceled, "warm scan must not be canceled");
        assert_eq!(warm.exact_groups_found, 2);

        eprintln!(
            "[real_probe_and_perceptual_smoke] probe={}ms cold={}ms (exact={}, equiv={}, perc={}, partial={}, bytes={}) warm={}ms (exact={}, equiv={}, perc={}, partial={}, bytes={}) sigs={}",
            probe_ms,
            cold.elapsed_ms,
            cold.exact_groups_found,
            cold.equivalent_pairs_found,
            cold.perceptual_pairs_found,
            cold.partial_overlaps_found,
            cold.bytes_hashed,
            warm.elapsed_ms,
            warm.exact_groups_found,
            warm.equivalent_pairs_found,
            warm.perceptual_pairs_found,
            warm.partial_overlaps_found,
            warm.bytes_hashed,
            sig_jsons.len()
        );
    }
}
