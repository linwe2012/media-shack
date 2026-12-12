use super::enqueue::{
    keep_pending_variants_for_comparison, repair_aliased_template_destinations,
};
use super::*;
use crate::db::Database;
use crate::platform::{capture_file_identity, capture_file_identity_with_blake3};
use chrono::Utc;
use std::collections::HashMap;
use uuid::Uuid;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_test_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("ms_qops_{tag}_{nanos}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn seed_job(db: &Database, dir: &Path, qid: &str, name: &str, status: JobStatus) -> JobRecord {
    let src = dir.join(name);
    std::fs::write(&src, b"dummy video bytes for queue ops test").unwrap();
    let dst = dir.join(format!("{name}.hevc.mkv"));
    let now = Utc::now().timestamp();
    let job = JobRecord {
        id: Uuid::new_v4().to_string(),
        queue_id: qid.to_string(),
        batch_id: Uuid::new_v4().to_string(),
        position: 0,
        source_path: src.to_string_lossy().to_string(),
        source_rel_path: name.to_string(),
        source_root: Some(dir.to_string_lossy().to_string()),
        source_fingerprint: None,
        destination_path: dst.to_string_lossy().to_string(),
        dest_volume_id: None,
        output_mode: OutputMode::TemplateFolder,
        replace_behavior: ReplaceBehavior::AutoDeleteOriginal,
        staged_path: None,
        staged_bytes: None,
        recipe: EncodeRecipe::archive_balanced_default(),
        compat_overrides: CompatOverrides::default(),
        status,
        status_reason: None,
        probe: Some(ProbeResult {
            format: FormatInfo {
                format_name: "mov,mp4,m4a".to_string(),
                format_long_name: None,
                duration_secs: Some(10.0),
                size_bytes: Some(34),
                bit_rate: Some(1_000_000),
                tags: HashMap::new(),
            },
            streams: vec![StreamInfo {
                index: 0,
                codec_type: "video".to_string(),
                codec_name: "h264".to_string(),
                codec_long_name: None,
                profile: None,
                width: Some(1920),
                height: Some(1080),
                sample_aspect_ratio: None,
                display_aspect_ratio: None,
                pix_fmt: Some("yuv420p".to_string()),
                bit_depth: Some(8),
                color_range: None,
                color_space: None,
                color_transfer: None,
                color_primaries: None,
                field_order: None,
                r_frame_rate: Some("30/1".to_string()),
                avg_frame_rate: Some("30/1".to_string()),
                is_vfr: false,
                time_base: None,
                duration_secs: Some(10.0),
                bit_rate: Some(1_000_000),
                channels: None,
                channel_layout: None,
                sample_rate: None,
                nb_frames: None,
                language: None,
                title: None,
                rotation: None,
                side_data_types: Vec::new(),
                disposition: DispositionInfo::default(),
                tags: HashMap::new(),
            }],
            chapters: Vec::new(),
        }),
        plan: None,
        input_bytes: 34,
        output_bytes: None,
        output_fingerprint: None,
        error_stage: None,
        error_message: None,
        diagnostics: None,
        cleanup_policy: CleanupPolicy::KeepOriginals,
        cleanup_outcome: CleanupOutcome::None,
        cleanup_error: None,
        consent_id: None,
        full_decode_verified: false,
        min_savings_enabled: false,
        min_savings_pct: 5.0,
        min_savings_mb: 0.0,
        tool_versions: None,
        current_attempt_id: None,
        encode_elapsed_secs: None,
        created_at: now,
        updated_at: now,
        completed_at: None,
    };
    db.upsert_job(&job).unwrap();
    job
}

fn seed_queue(db: &Database, dir: &Path) -> QueueTab {
    let q = QueueTab {
        id: Uuid::new_v4().to_string(),
        name: "Test".to_string(),
        tab_order: 0,
        tab_type: TabType::Encode,
        profile_id: None,
        profile_name: None,
        recipe: EncodeRecipe::archive_balanced_default(),
        priority: ProcessPriority::Background,
        recursive_import: true,
        destination_root: Some(dir.to_string_lossy().to_string()),
        output_config: OutputConfig::default(),
        keep_awake: true,
        error_policy: ErrorPolicy::Continue,
        min_savings_enabled: false,
        min_savings_pct: 15.0,
        min_savings_mb: 0.0,
        cleanup_policy: CleanupPolicy::KeepOriginals,
        full_decode_verify: false,
        is_running: false,
        is_paused: false,
        pause_after_current: false,
        waiting_reason: None,
    };
    db.upsert_queue(&q).unwrap();
    q
}

#[test]
fn enqueue_and_dequeue_round_trip() {
    let dir = temp_test_dir("enq");
    let db = Database::open(&dir).unwrap();
    let q = seed_queue(&db, &dir);

    let job = seed_job(&db, &dir, &q.id, "clip.mp4", JobStatus::Listed);
    let (resp, updated) =
        enqueue_jobs_in_db(&db, None, &q.id, std::slice::from_ref(&job.id), None).unwrap();
    assert!(resp.started);
    assert_eq!(updated.len(), 1);
    assert_eq!(
        db.get_job(&job.id).unwrap().unwrap().status,
        JobStatus::Ready
    );

    let removed = dequeue_jobs_in_db(&db, std::slice::from_ref(&job.id)).unwrap();
    assert_eq!(removed, 1);
    assert_eq!(
        db.get_job(&job.id).unwrap().unwrap().status,
        JobStatus::Listed
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn check_preflight_catches_invalid_regex() {
    let dir = temp_test_dir("preflight");
    let db = Database::open(&dir).unwrap();
    let q = seed_queue(&db, &dir);

    let mut cfg = OutputConfig::default();
    cfg.regex_find = Some("([unclosed".to_string());
    let report = check_queue_preflight_in_db(&db, &q.id, Some(cfg), None).unwrap();
    assert!(!report.ok);
    assert!(report.regex_error.is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn enqueue_skips_unprobed_job_without_plan() {
    let dir = temp_test_dir("no_plan");
    let db = Database::open(&dir).unwrap();
    let q = seed_queue(&db, &dir);

    let mut job = seed_job(&db, &dir, &q.id, "unprobed.mp4", JobStatus::Listed);
    job.probe = None;
    job.plan = None;
    db.upsert_job(&job).unwrap();

    let res = enqueue_jobs_in_db(&db, None, &q.id, std::slice::from_ref(&job.id), None);
    assert!(res.is_err());
    assert_eq!(
        db.get_job(&job.id).unwrap().unwrap().status,
        JobStatus::Listed
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn revert_verifies_source_and_output_identities_before_deleting() {
    let dir = temp_test_dir("revert_safety");
    let db = Database::open(&dir).unwrap();
    let q = seed_queue(&db, &dir);

    // 1. Valid revert removes verified output and preserves original
    let mut valid = seed_job(&db, &dir, &q.id, "valid_src.mp4", JobStatus::Completed);
    let dst1 = PathBuf::from(&valid.destination_path);
    std::fs::write(&dst1, b"verified encoded output bytes 1").unwrap();
    valid.source_fingerprint =
        Some(capture_file_identity_with_blake3(Path::new(&valid.source_path)).unwrap());
    valid.output_fingerprint = Some(capture_file_identity_with_blake3(&dst1).unwrap());
    valid.output_bytes = Some(31);
    db.upsert_job(&valid).unwrap();

    assert!(revert_single_job_in_db(&db, &valid.id).is_ok());
    assert!(Path::new(&valid.source_path).is_file());
    assert!(!dst1.exists());
    assert_eq!(
        db.get_job(&valid.id).unwrap().unwrap().status,
        JobStatus::BelowSavingsTarget
    );

    // 2. Same-size unrelated file at output path must NOT be deleted
    let mut swapped_out = seed_job(&db, &dir, &q.id, "swap_out_src.mp4", JobStatus::Completed);
    let dst2 = PathBuf::from(&swapped_out.destination_path);
    std::fs::write(&dst2, b"original encoded bytes 12345678").unwrap();
    swapped_out.source_fingerprint =
        Some(capture_file_identity_with_blake3(Path::new(&swapped_out.source_path)).unwrap());
    swapped_out.output_fingerprint = Some(capture_file_identity_with_blake3(&dst2).unwrap());
    swapped_out.output_bytes = Some(31);
    db.upsert_job(&swapped_out).unwrap();
    std::fs::write(&dst2, b"UNRELATED USER FILE!!! 12345678").unwrap();

    assert!(revert_single_job_in_db(&db, &swapped_out.id).is_err());
    assert_eq!(
        std::fs::read(&dst2).unwrap(),
        b"UNRELATED USER FILE!!! 12345678"
    );

    // 3. Same-size unrelated file at source path must NOT delete genuine output
    let mut swapped_src = seed_job(&db, &dir, &q.id, "swap_src_src.mp4", JobStatus::Completed);
    let dst3 = PathBuf::from(&swapped_src.destination_path);
    std::fs::write(&dst3, b"genuine encoded output bytes 33").unwrap();
    swapped_src.source_fingerprint =
        Some(capture_file_identity_with_blake3(Path::new(&swapped_src.source_path)).unwrap());
    swapped_src.output_fingerprint = Some(capture_file_identity_with_blake3(&dst3).unwrap());
    swapped_src.output_bytes = Some(31);
    db.upsert_job(&swapped_src).unwrap();
    std::fs::write(
        Path::new(&swapped_src.source_path),
        b"REPLACED SOURCE BYTES FOR TEST!!!!",
    )
    .unwrap();

    assert!(revert_single_job_in_db(&db, &swapped_src.id).is_err());
    assert_eq!(
        std::fs::read(&dst3).unwrap(),
        b"genuine encoded output bytes 33"
    );

    // 4. Legacy job missing output_fingerprint must be rejected safely
    let mut legacy = seed_job(&db, &dir, &q.id, "legacy_src.mp4", JobStatus::Completed);
    let dst4 = PathBuf::from(&legacy.destination_path);
    std::fs::write(&dst4, b"legacy output bytes preserved").unwrap();
    legacy.source_fingerprint =
        Some(capture_file_identity(Path::new(&legacy.source_path)).unwrap());
    legacy.output_fingerprint = None;
    db.upsert_job(&legacy).unwrap();

    assert!(revert_single_job_in_db(&db, &legacy.id).is_err());
    assert_eq!(
        std::fs::read(&dst4).unwrap(),
        b"legacy output bytes preserved"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn enqueue_selected_job_not_blocked_by_unselected_aliased_ready_job() {
    let db = Database::in_memory().unwrap();
    let q = db.list_queues().unwrap().remove(0);
    let dir = std::env::temp_dir().join(format!("ms_preflight_sel_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();

    // Both jobs start as Ready with placeholder destination_path == source_path (matching GPUI import)
    let mut unselected = seed_job(&db, &dir, &q.id, "unselected.wmv", JobStatus::Ready);
    unselected.destination_path = unselected.source_path.clone();
    unselected.output_mode = OutputMode::TemplateFolder;
    db.upsert_job(&unselected).unwrap();

    let mut selected = seed_job(&db, &dir, &q.id, "selected.mp4", JobStatus::Ready);
    selected.destination_path = selected.source_path.clone();
    selected.output_mode = OutputMode::TemplateFolder;
    db.upsert_job(&selected).unwrap();

    let (resp, updated_ids) = enqueue_jobs_in_db(
        &db,
        None,
        &q.id,
        std::slice::from_ref(&selected.id),
        Some(true),
    )
    .expect("enqueue of selected job must not be blocked by unselected aliased job");
    assert!(resp.started);
    assert!(updated_ids.contains(&selected.id));

    // Selected job got a real non-aliasing output path
    let sel_after = db.get_job(&selected.id).unwrap().unwrap();
    assert_ne!(sel_after.destination_path, sel_after.source_path);
    assert!(sel_after.destination_path.ends_with(".hevc.mkv"));

    // Unselected Ready job was also healed so scheduler will not trip on it
    let unsel_after = db.get_job(&unselected.id).unwrap().unwrap();
    assert_ne!(unsel_after.destination_path, unsel_after.source_path);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn repair_aliased_destinations_handles_template_and_replace_modes() {
    let db = Database::in_memory().unwrap();
    let mut q = db.list_queues().unwrap().remove(0);
    let dir = std::env::temp_dir().join(format!("ms_preflight_rep_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();

    // 1. TemplateFolder mode repairs placeholder destination_path == source_path
    let mut j1 = seed_job(&db, &dir, &q.id, "clip_a.mp4", JobStatus::Ready);
    j1.destination_path = j1.source_path.clone();
    j1.output_mode = OutputMode::TemplateFolder;
    db.upsert_job(&j1).unwrap();

    let mut jobs = vec![j1.clone()];
    assert!(repair_aliased_template_destinations(&db, &q, &mut jobs).unwrap());
    assert_ne!(jobs[0].destination_path, jobs[0].source_path);
    assert!(validate_preflight_before_run(&q, &[&jobs[0]]).is_ok());

    // 2. ReplaceOriginal mode syncs stale TemplateFolder output_mode instead of failing preflight
    q.output_config.mode = OutputMode::ReplaceOriginal;
    db.upsert_queue(&q).unwrap();
    let mut j2 = seed_job(&db, &dir, &q.id, "clip_b.mp4", JobStatus::Ready);
    j2.destination_path = j2.source_path.clone();
    j2.output_mode = OutputMode::TemplateFolder;
    db.upsert_job(&j2).unwrap();

    let mut jobs2 = vec![j2.clone()];
    assert!(repair_aliased_template_destinations(&db, &q, &mut jobs2).unwrap());
    assert_eq!(jobs2[0].output_mode, OutputMode::ReplaceOriginal);
    assert!(validate_preflight_before_run(&q, &[&jobs2[0]]).is_ok());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn enqueue_clones_running_and_reconfigured_queued_jobs_without_disturbing_originals() {
    let dir = temp_test_dir("requeue_running");
    let db = Database::open(&dir).unwrap();
    let mut q = seed_queue(&db, &dir);

    let running = seed_job(&db, &dir, &q.id, "active.mp4", JobStatus::Encoding);
    let queued = seed_job(&db, &dir, &q.id, "waiting.mp4", JobStatus::Queued);

    // Switch queue setup to AV1 before re-adding the running and queued items.
    q.recipe = EncodeRecipe::default_for(
        PresetFamily::Archive,
        PresetVariant::Balanced,
        VideoCodec::Av1,
        ContainerFormat::Mkv,
    );
    db.upsert_queue(&q).unwrap();

    let (resp, new_ids) = enqueue_jobs_in_db(
        &db,
        None,
        &q.id,
        &[running.id.clone(), queued.id.clone()],
        Some(true),
    )
    .expect("running and reconfigured queued jobs must be clone-enqueued");
    assert!(resp.started);
    assert_eq!(new_ids.len(), 2);
    assert!(!new_ids.contains(&running.id));
    assert!(!new_ids.contains(&queued.id));

    // Originals remain intact with their running/queued states and original HEVC recipe.
    let running_after = db.get_job(&running.id).unwrap().unwrap();
    assert_eq!(running_after.status, JobStatus::Encoding);
    assert_eq!(running_after.recipe.codec, VideoCodec::Hevc);

    let queued_after = db.get_job(&queued.id).unwrap().unwrap();
    assert_eq!(queued_after.status, JobStatus::Queued);
    assert_eq!(queued_after.recipe.codec, VideoCodec::Hevc);

    // Cloned jobs are Ready with the new AV1 recipe and distinct non-colliding destinations.
    for new_id in &new_ids {
        let cloned = db.get_job(new_id).unwrap().unwrap();
        assert_eq!(cloned.status, JobStatus::Ready);
        assert_eq!(cloned.recipe.codec, VideoCodec::Av1);
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn enqueue_allows_readding_interrupted_job_with_stale_artifacts_and_different_recipe() {
    let dir = temp_test_dir("requeue_interrupted");
    let db = Database::open(&dir).unwrap();
    let mut q = seed_queue(&db, &dir);

    let mut interrupted = seed_job(&db, &dir, &q.id, "interrupted.mp4", JobStatus::Interrupted);
    interrupted.status_reason = Some("Interrupted by previous exit".to_string());
    interrupted.error_stage = Some("encoding".to_string());
    interrupted.error_message = Some("Interrupted earlier".to_string());
    interrupted.staged_path = Some("/tmp/stale_part.ffq-part".to_string());
    interrupted.staged_bytes = Some(1234);
    interrupted.current_attempt_id = Some("old-attempt".to_string());
    interrupted.compat_overrides.allow_deinterlace = true;
    db.upsert_job(&interrupted).unwrap();

    q.recipe = EncodeRecipe::default_for(
        PresetFamily::Archive,
        PresetVariant::Balanced,
        VideoCodec::Av1,
        ContainerFormat::Mkv,
    );
    db.upsert_queue(&q).unwrap();

    let (resp, updated_ids) = enqueue_jobs_in_db(
        &db,
        None,
        &q.id,
        std::slice::from_ref(&interrupted.id),
        Some(true),
    )
    .expect("interrupted video must always be re-addable to Queue");
    assert!(resp.started);
    assert_eq!(updated_ids, vec![interrupted.id.clone()]);

    let after = db.get_job(&interrupted.id).unwrap().unwrap();
    assert_eq!(after.status, JobStatus::Ready);
    assert_eq!(after.recipe.codec, VideoCodec::Av1);
    assert!(after.error_message.is_none());
    assert!(after.staged_path.is_none());
    assert!(after.current_attempt_id.is_none());
    // Source-level compatibility approval (deinterlace) must survive re-queuing with a new recipe.
    assert!(after.compat_overrides.allow_deinterlace);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn interlaced_video_stays_ready_on_requeue_and_with_queue_level_allow_deinterlace() {
    let dir = temp_test_dir("interlaced_requeue");
    let db = Database::open(&dir).unwrap();
    let mut q = seed_queue(&db, &dir);

    let mut job = seed_job(&db, &dir, &q.id, "interlaced.ts", JobStatus::Listed);
    job.probe.as_mut().unwrap().streams[0].field_order = Some("tt".to_string());
    job.compat_overrides.allow_deinterlace = true;
    db.upsert_job(&job).unwrap();

    // Re-queue with a different codec: source-level allow_deinterlace must stay intact.
    q.recipe = EncodeRecipe::default_for(
        PresetFamily::Archive,
        PresetVariant::Balanced,
        VideoCodec::Av1,
        ContainerFormat::Mkv,
    );
    db.upsert_queue(&q).unwrap();

    let (resp, ids) =
        enqueue_jobs_in_db(&db, None, &q.id, std::slice::from_ref(&job.id), Some(true))
            .expect("interlaced job with prior allow_deinterlace must enqueue cleanly");
    assert!(resp.started);
    assert_eq!(ids, vec![job.id.clone()]);
    let after = db.get_job(&job.id).unwrap().unwrap();
    assert_eq!(after.status, JobStatus::Ready);
    assert!(after.compat_overrides.allow_deinterlace);

    // A brand-new interlaced job without per-job overrides is also Ready when Queue Setup enables deinterlace.
    q.recipe.compat_overrides.allow_deinterlace = true;
    db.upsert_queue(&q).unwrap();
    let mut job2 = seed_job(&db, &dir, &q.id, "interlaced2.ts", JobStatus::Listed);
    job2.probe.as_mut().unwrap().streams[0].field_order = Some("bb".to_string());
    db.upsert_job(&job2).unwrap();

    let (resp2, ids2) =
        enqueue_jobs_in_db(&db, None, &q.id, std::slice::from_ref(&job2.id), Some(true))
            .expect("interlaced job must enqueue cleanly when Queue Setup allows deinterlace");
    assert!(resp2.started);
    assert_eq!(ids2, vec![job2.id.clone()]);
    let after2 = db.get_job(&job2.id).unwrap().unwrap();
    assert_eq!(after2.status, JobStatus::Ready);
    assert!(after2.recipe.compat_overrides.allow_deinterlace);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn auto_replace_variants_get_distinct_comparison_outputs() {
    let dir = temp_test_dir("auto_replace_variant_outputs");
    let db = Database::open(&dir).unwrap();
    let mut q = seed_queue(&db, &dir);
    q.output_config.mode = OutputMode::ReplaceOriginal;
    q.output_config.replace_behavior = ReplaceBehavior::AutoDeleteOriginal;
    q.destination_root = Some(dir.to_string_lossy().to_string());

    let mut first = seed_job(&db, &dir, &q.id, "sample.mp4", JobStatus::Ready);
    first.output_mode = OutputMode::ReplaceOriginal;
    first.replace_behavior = ReplaceBehavior::AutoDeleteOriginal;
    first.destination_path = first.source_path.clone();
    first.recipe.preset_name = Some("Compact HEVC".to_string());

    let mut second = first.clone();
    second.id = Uuid::new_v4().to_string();
    second.position += 1;
    second.recipe.effort = "slow".to_string();
    second.recipe.preset_name = Some("Archive HEVC".to_string());

    let mut variants = [first, second];
    let mut reserved = HashSet::from([variants[0].source_path.to_ascii_lowercase()]);
    let changed = keep_pending_variants_for_comparison(&q, &mut variants, &mut reserved);
    assert_eq!(changed.len(), 2);
    // Verify the helper generates separate names from each recipe identity.
    assert_ne!(variants[0].destination_path, variants[1].destination_path);
    assert!(variants.iter().all(|job| job.output_mode == OutputMode::TemplateFolder));
    assert!(variants.iter().any(|job| job.destination_path.contains("compact-hevc")));
    assert!(variants.iter().any(|job| job.destination_path.contains("archive-hevc")));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn replace_original_succeeds_with_listed_sibling_and_syncs_it() {
    let dir = temp_test_dir("replace_with_listed_sibling");
    let db = Database::open(&dir).unwrap();
    let q1 = seed_queue(&db, &dir);
    let q2 = seed_queue(&db, &dir);

    let src = dir.join("sample.mp4");
    let out = dir.join("encoded").join("sample.compressed.mkv");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    std::fs::write(&src, b"original-mp4-bytes").unwrap();
    std::fs::write(&out, b"compressed-mkv-bytes-longer").unwrap();
    let src_fp = crate::platform::capture_file_identity(&src).unwrap();
    let out_fp = crate::platform::capture_file_identity_with_blake3(&out).unwrap();

    let mut completed = seed_job(&db, &dir, &q1.id, "sample.mp4", JobStatus::Completed);
    completed.source_fingerprint = Some(src_fp.clone());
    completed.destination_path = out.to_string_lossy().to_string();
    completed.output_bytes = Some(27);
    completed.output_fingerprint = Some(out_fp);
    db.upsert_job(&completed).unwrap();

    let mut listed_sibling = seed_job(&db, &dir, &q2.id, "sample.mp4", JobStatus::Listed);
    listed_sibling.source_rel_path = "sub/sample.mp4".to_string();
    listed_sibling.source_fingerprint = Some(src_fp.clone());
    db.upsert_job(&listed_sibling).unwrap();

    let mut completed_sibling = seed_job(&db, &dir, &q1.id, "sample.mp4", JobStatus::Completed);
    completed_sibling.source_fingerprint = Some(src_fp);
    completed_sibling.destination_path = dir
        .join("encoded/sample.av1.mp4")
        .to_string_lossy()
        .to_string();
    db.upsert_job(&completed_sibling).unwrap();

    // All three rows intentionally point at one source. Restore the fixture after
    // `seed_job` rewrites that path while constructing the sibling rows.
    std::fs::write(&src, b"original-mp4-bytes").unwrap();
    let src_fp = capture_file_identity(&src).unwrap();
    completed.source_fingerprint = Some(src_fp.clone());
    listed_sibling.source_fingerprint = Some(src_fp.clone());
    completed_sibling.source_fingerprint = Some(src_fp);
    db.upsert_job(&completed).unwrap();
    db.upsert_job(&listed_sibling).unwrap();
    db.upsert_job(&completed_sibling).unwrap();

    let updated = replace_original_with_completed_output_in_db(&db, &completed.id)
        .expect("passive and completed sibling variants must not block replace");
    let expected_dest = dir.join("sample.mkv");
    assert_eq!(
        updated.destination_path,
        expected_dest.to_string_lossy().as_ref()
    );
    assert!(
        expected_dest.is_file(),
        "replaced file should exist at sample.mkv"
    );
    assert!(
        !src.exists(),
        "old sample.mp4 source should be removed/trashed"
    );

    let synced = db.get_job(&listed_sibling.id).unwrap().unwrap();
    assert_eq!(synced.source_path, expected_dest.to_string_lossy().as_ref());
    assert_eq!(synced.source_rel_path, "sub/sample.mkv");
    assert_eq!(synced.input_bytes, 27);

    let synced_variant = db.get_job(&completed_sibling.id).unwrap().unwrap();
    assert_eq!(synced_variant.status, JobStatus::Completed);
    assert_eq!(
        synced_variant.source_path,
        expected_dest.to_string_lossy().as_ref()
    );
    assert_eq!(
        synced_variant.input_bytes, 34,
        "historical input size stays tied to this encode"
    );
    let replaced_job = db.get_job(&completed.id).unwrap().unwrap();
    assert_eq!(
        replaced_job.source_path,
        expected_dest.to_string_lossy().as_ref()
    );
    assert_eq!(
        replaced_job.input_bytes, 34,
        "replacement must preserve savings metrics"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn replace_original_rejects_legacy_missing_identity_without_mutating_files() {
    let dir = temp_test_dir("replace_legacy_identity");
    let db = Database::open(&dir).unwrap();
    let queue = seed_queue(&db, &dir);
    let mut job = seed_job(&db, &dir, &queue.id, "legacy.mkv", JobStatus::Completed);
    let source = PathBuf::from(&job.source_path);
    let output = dir.join("legacy_output.mp4");
    std::fs::write(&output, b"verified-looking output").unwrap();
    job.destination_path = output.to_string_lossy().to_string();
    job.output_bytes = Some(std::fs::metadata(&output).unwrap().len());
    db.upsert_job(&job).unwrap();

    let error = replace_original_with_completed_output_in_db(&db, &job.id)
        .expect_err("legacy rows without recorded identities must require re-verification");
    assert!(error.contains("rescan the library"));
    assert_eq!(std::fs::read(source).unwrap(), b"dummy video bytes for queue ops test");
    assert_eq!(std::fs::read(output).unwrap(), b"verified-looking output");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn replace_original_rejects_same_size_output_content_change() {
    let dir = temp_test_dir("replace_output_identity");
    let db = Database::open(&dir).unwrap();
    let queue = seed_queue(&db, &dir);
    let mut job = seed_job(&db, &dir, &queue.id, "changed.mkv", JobStatus::Completed);
    let source = PathBuf::from(&job.source_path);
    let output = dir.join("changed_output.mp4");
    std::fs::write(&output, b"approved output bytes").unwrap();
    job.destination_path = output.to_string_lossy().to_string();
    job.output_bytes = Some(std::fs::metadata(&output).unwrap().len());
    job.source_fingerprint = Some(capture_file_identity(&source).unwrap());
    job.output_fingerprint = Some(capture_file_identity_with_blake3(&output).unwrap());
    db.upsert_job(&job).unwrap();
    std::fs::write(&output, b"modified output bytes").unwrap();

    let error = replace_original_with_completed_output_in_db(&db, &job.id)
        .expect_err("same-size post-verification output changes must be rejected");
    assert!(error.contains("Completed output changed"));
    assert_eq!(std::fs::read(&source).unwrap(), b"dummy video bytes for queue ops test");
    assert_eq!(std::fs::read(&output).unwrap(), b"modified output bytes");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn replace_original_can_keep_original_backup() {
    let dir = temp_test_dir("replace_keep_backup");
    let db = Database::open(&dir).unwrap();
    let queue = seed_queue(&db, &dir);
    let mut job = seed_job(&db, &dir, &queue.id, "kept.mkv", JobStatus::Completed);
    let source = PathBuf::from(&job.source_path);
    let output = dir.join("kept_output.mp4");
    std::fs::write(&output, b"verified replacement bytes").unwrap();
    job.destination_path = output.to_string_lossy().to_string();
    job.output_bytes = Some(std::fs::metadata(&output).unwrap().len());
    job.source_fingerprint = Some(capture_file_identity(&source).unwrap());
    job.output_fingerprint = Some(capture_file_identity_with_blake3(&output).unwrap());
    db.upsert_job(&job).unwrap();

    let updated = replace_original_with_completed_output_in_db_with_backup_options(
        &db,
        &job.id,
        None,
        true,
        true,
    )
    .expect("requested original backup should be retained");
    let backup = dir.join("kept.orig.mkv");
    assert!(backup.is_file());
    assert_eq!(std::fs::read(&backup).unwrap(), b"dummy video bytes for queue ops test");
    assert!(Path::new(&updated.destination_path).is_file());
    assert_eq!(updated.cleanup_outcome, CleanupOutcome::Kept);
    assert!(updated.status_reason.as_deref().unwrap_or_default().contains("original kept"));
    let _ = std::fs::remove_dir_all(&dir);
}

fn staged_delete_confirmation_fixture(tag: &str) -> (std::path::PathBuf, Database, Scheduler, JobRecord) {
    let dir = temp_test_dir(tag);
    let db = Database::open(&dir).unwrap();
    let queue = seed_queue(&db, &dir);
    let mut job = seed_job(&db, &dir, &queue.id, "confirm.mkv", JobStatus::Publishing);
    let output = dir.join("confirm_encoded.mp4");
    std::fs::write(&output, b"published verified output").unwrap();
    job.destination_path = output.to_string_lossy().to_string();
    job.output_bytes = Some(std::fs::metadata(&output).unwrap().len());
    job.source_fingerprint = Some(capture_file_identity_with_blake3(Path::new(&job.source_path)).unwrap());
    job.output_fingerprint = Some(capture_file_identity_with_blake3(&output).unwrap());
    db.upsert_job(&job).unwrap();
    let scheduler = Scheduler::new(db.clone());
    (dir, db, scheduler, job)
}

#[test]
fn confirm_delete_original_fails_closed_on_substituted_source_or_output() {
    for substitute_source in [true, false] {
        let (dir, _db, scheduler, job) = staged_delete_confirmation_fixture(if substitute_source {
            "confirm_changed_source"
        } else {
            "confirm_changed_output"
        });
        let source = PathBuf::from(&job.source_path);
        let output = PathBuf::from(&job.destination_path);
        if substitute_source {
            std::fs::write(&source, b"replacement source bytes same size?").unwrap();
        } else {
            std::fs::write(&output, b"replacement output bytes!!").unwrap();
        }
        let error = execute_single_job_resolution(
            &scheduler,
            &job.id,
            "confirm_delete_original",
            None,
            false,
        )
        .expect_err("a replaced input or output must stop cleanup");
        assert!(error.contains("changed since verification"));
        assert!(source.is_file(), "failed identity check must preserve source");
        assert!(output.is_file(), "failed identity check must preserve published output");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn confirm_delete_original_honors_keep_and_allows_verified_delete() {
    let (dir, _db, scheduler, job) = staged_delete_confirmation_fixture("confirm_keep_source");
    let source = PathBuf::from(&job.source_path);
    let kept = execute_single_job_resolution(
        &scheduler,
        &job.id,
        "confirm_delete_original",
        None,
        true,
    )
    .expect("Keep original should complete without touching it");
    assert!(source.is_file());
    assert_eq!(kept.cleanup_outcome, CleanupOutcome::Kept);
    let _ = std::fs::remove_dir_all(&dir);

    let (dir, _db, scheduler, job) = staged_delete_confirmation_fixture("confirm_valid_delete");
    let source = PathBuf::from(&job.source_path);
    execute_single_job_resolution(
        &scheduler,
        &job.id,
        "confirm_delete_original",
        None,
        false,
    )
    .expect("Verified source should be eligible for explicitly confirmed cleanup");
    assert!(!source.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn retry_job_with_preset_switches_recipe_from_saved_preset_and_profile() {
    let dir = temp_test_dir("retry_with_preset");
    let db = Database::open(&dir).unwrap();
    let sched = Scheduler::new(db.clone());
    let q = seed_queue(&db, &dir);

    let mut alt_recipe = EncodeRecipe::archive_balanced_default();
    alt_recipe.codec = VideoCodec::Hevc;
    alt_recipe.crf = 28;
    alt_recipe.container = ContainerFormat::Mp4;
    let saved_preset = db.save_named_preset("Compact HEVC", &alt_recipe).unwrap();

    let mut alt_profile_recipe = EncodeRecipe::archive_balanced_default();
    alt_profile_recipe.codec = VideoCodec::Av1;
    alt_profile_recipe.crf = 34;
    alt_profile_recipe.container = ContainerFormat::Mkv;
    let saved_profile = Profile {
        id: "prof-compact-av1".to_string(),
        name: "Ultra AV1".to_string(),
        recipe: alt_profile_recipe,
        priority: q.priority,
        recursive_import: true,
        destination_root: q.destination_root.clone(),
        output_config: q.output_config.clone(),
        keep_awake: q.keep_awake,
        error_policy: q.error_policy,
        min_savings_enabled: false,
        min_savings_pct: 10.0,
        min_savings_mb: 0.0,
        cleanup_policy: q.cleanup_policy,
        full_decode_verify: false,
        created_at: 0,
        updated_at: 0,
    };
    db.save_profile(&saved_profile).unwrap();

    // 1) BelowSavingsTarget keeps existing row + inserts a new job directly underneath (position + 1)
    let mut larger_job = seed_job(&db, &dir, &q.id, "clip1.mp4", JobStatus::BelowSavingsTarget);
    larger_job.output_bytes = Some(99_999);
    db.upsert_job(&larger_job).unwrap();
    let mut trailing_job = seed_job(&db, &dir, &q.id, "clip2.mp4", JobStatus::Encoding);
    trailing_job.position = larger_job.position + 1;
    trailing_job.created_at = larger_job.created_at + 1;
    db.upsert_job(&trailing_job).unwrap();
    let orig_pos1 = larger_job.position;

    let retried1 = retry_job_with_preset_in_scheduler(
        &sched,
        &larger_job.id,
        &saved_preset.id,
        Some("preset"),
    )
    .expect("retry below-savings with named preset");
    assert_ne!(retried1.id, larger_job.id);
    assert_eq!(retried1.position, orig_pos1 + 1);
    assert_eq!(retried1.status, JobStatus::Ready);
    assert_eq!(retried1.recipe.codec, VideoCodec::Hevc);
    assert_eq!(retried1.recipe.crf, 28);
    assert_eq!(retried1.recipe.container, ContainerFormat::Mp4);
    assert!(retried1.destination_path.ends_with(".mp4"));
    assert!(retried1.output_bytes.is_none());
    // Original job remains intact, trailing job shifted down by 1
    let orig_after = db.get_job(&larger_job.id).unwrap().unwrap();
    assert_eq!(orig_after.output_bytes, Some(99_999));
    let trailing_after = db.get_job(&trailing_job.id).unwrap().unwrap();
    assert_eq!(trailing_after.position, retried1.position + 1);

    // 2) Active Encoding job cancels safely & inserts a fresh attempt directly underneath
    let retried2 = retry_job_with_preset_in_scheduler(
        &sched,
        &trailing_job.id,
        &saved_profile.id,
        Some("profile"),
    )
    .expect("retry active job with workflow profile");
    assert_ne!(retried2.id, trailing_job.id);
    assert_eq!(retried2.position, trailing_after.position + 1);
    assert_eq!(retried2.status, JobStatus::Ready);
    assert_eq!(retried2.recipe.codec, VideoCodec::Av1);
    assert_eq!(retried2.recipe.crf, 34);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn requeue_job_with_recipe_preserves_completed_job_and_queues_edited_copy() {
    let dir = temp_test_dir("requeue_with_recipe");
    let db = Database::open(&dir).unwrap();
    let sched = Scheduler::new(db.clone());
    let q = seed_queue(&db, &dir);

    let mut completed = seed_job(&db, &dir, &q.id, "done_clip.mp4", JobStatus::Completed);
    completed.output_bytes = Some(12_345);
    completed.recipe.codec = VideoCodec::Hevc;
    completed.recipe.crf = 22;
    db.upsert_job(&completed).unwrap();

    let mut custom_recipe = completed.recipe.clone();
    custom_recipe.codec = VideoCodec::Av1;
    custom_recipe.crf = 32;
    custom_recipe.container = ContainerFormat::Mp4;

    let mut custom_overrides = CompatOverrides::default();
    custom_overrides.allow_deinterlace = true;

    // Passing the original destination_path untouched should auto-resolve a fresh non-colliding path.
    let requeued = requeue_job_with_recipe_in_scheduler(
        &sched,
        &completed.id,
        custom_recipe,
        Some(custom_overrides),
        Some(completed.destination_path.clone()),
    )
    .expect("requeue completed job with edited recipe");

    assert_ne!(requeued.id, completed.id);
    assert_eq!(requeued.position, completed.position + 1);
    assert_eq!(requeued.status, JobStatus::Ready);
    assert_eq!(requeued.recipe.codec, VideoCodec::Av1);
    assert_eq!(requeued.recipe.crf, 32);
    assert_eq!(requeued.recipe.container, ContainerFormat::Mp4);
    assert!(requeued.compat_overrides.allow_deinterlace);
    assert_ne!(requeued.destination_path, completed.destination_path);
    assert!(requeued.destination_path.ends_with(".mp4"));
    assert!(requeued.output_bytes.is_none());

    // Original completed job must remain completely untouched.
    let orig_after = db.get_job(&completed.id).unwrap().unwrap();
    assert_eq!(orig_after.status, JobStatus::Completed);
    assert_eq!(orig_after.recipe.codec, VideoCodec::Hevc);
    assert_eq!(orig_after.recipe.crf, 22);
    assert_eq!(orig_after.output_bytes, Some(12_345));
    assert!(!orig_after.compat_overrides.allow_deinterlace);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rename_job_source_updates_disk_db_siblings_and_guards_collisions() {
    let dir = temp_test_dir("rename_source");
    let db = Database::open(&dir).unwrap();
    let sched = Scheduler::new(db.clone());
    let q1 = seed_queue(&db, &dir);
    let q2 = seed_queue(&db, &dir);

    let mut job = seed_job(&db, &dir, &q1.id, "clip_a.mp4", JobStatus::Listed);
    let src_fp = capture_file_identity(Path::new(&job.source_path)).unwrap();
    job.source_fingerprint = Some(src_fp.clone());
    db.upsert_job(&job).unwrap();

    let mut sibling = seed_job(&db, &dir, &q2.id, "clip_a.mp4", JobStatus::Listed);
    sibling.source_rel_path = "sub/clip_a.mp4".to_string();
    sibling.source_fingerprint = Some(src_fp);
    db.upsert_job(&sibling).unwrap();

    // Renaming without extension preserves `.mp4`
    let renamed = rename_job_source_in_scheduler(&sched, &job.id, "renamed_clip")
        .expect("rename without extension should preserve .mp4");
    let expected_path = dir.join("renamed_clip.mp4");
    assert!(expected_path.is_file());
    assert!(!dir.join("clip_a.mp4").exists());
    assert_eq!(renamed.source_path, expected_path.to_string_lossy().as_ref());
    assert_eq!(renamed.source_rel_path, "renamed_clip.mp4");
    assert!(renamed.destination_path.contains("renamed_clip"));

    // Sibling in another tab synced too
    let sib_after = db.get_job(&sibling.id).unwrap().unwrap();
    assert_eq!(sib_after.source_path, expected_path.to_string_lossy().as_ref());
    assert_eq!(sib_after.source_rel_path, "sub/renamed_clip.mp4");

    // Collision with existing different file is rejected
    let other = dir.join("existing.mp4");
    std::fs::write(&other, b"other video").unwrap();
    let err = rename_job_source_in_scheduler(&sched, &job.id, "existing.mp4").unwrap_err();
    assert!(err.contains("already exists"));
    assert!(expected_path.is_file());

    // Path separators are rejected
    assert!(rename_job_source_in_scheduler(&sched, &job.id, "foo/bar.mp4").is_err());

    // Actively encoding job is blocked
    let mut active = db.get_job(&job.id).unwrap().unwrap();
    active.status = JobStatus::Encoding;
    db.upsert_job(&active).unwrap();
    let err = rename_job_source_in_scheduler(&sched, &job.id, "blocked.mp4").unwrap_err();
    assert!(err.contains("actively processing"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn delete_job_sources_permanent_removes_file_and_rows_and_respects_protection() {
    let dir = temp_test_dir("delete_source");
    let db = Database::open(&dir).unwrap();
    let sched = Scheduler::new(db.clone());
    let q1 = seed_queue(&db, &dir);
    let q2 = seed_queue(&db, &dir);

    // 1. Permanent delete removes file, primary row, and non-completed sibling row
    let mut job = seed_job(&db, &dir, &q1.id, "trash_me.mp4", JobStatus::Listed);
    let src_path = PathBuf::from(&job.source_path);
    let fp = capture_file_identity(&src_path).unwrap();
    job.source_fingerprint = Some(fp.clone());
    db.upsert_job(&job).unwrap();

    let mut sibling = seed_job(&db, &dir, &q2.id, "trash_me.mp4", JobStatus::Listed);
    sibling.source_fingerprint = Some(fp);
    db.upsert_job(&sibling).unwrap();

    let outcomes =
        delete_job_sources_in_scheduler(&sched, std::slice::from_ref(&job.id), false)
            .expect("permanent delete should return outcomes");
    assert_eq!(outcomes.len(), 1);
    assert!(outcomes[0].1.is_ok());
    assert!(!src_path.exists());
    assert!(db.get_job(&job.id).unwrap().is_none());
    assert!(db.get_job(&sibling.id).unwrap().is_none());

    // 2. Actively encoding job is blocked and file remains on disk
    let active = seed_job(&db, &dir, &q1.id, "encoding_now.mp4", JobStatus::Encoding);
    let active_outcomes =
        delete_job_sources_in_scheduler(&sched, std::slice::from_ref(&active.id), false)
            .unwrap();
    assert!(active_outcomes[0].1.is_err());
    assert!(Path::new(&active.source_path).is_file());
    assert!(db.get_job(&active.id).unwrap().is_some());

    // 3. Protected file is blocked and remains on disk
    let mut protected = seed_job(&db, &dir, &q1.id, "locked.mp4", JobStatus::Listed);
    let prot_fp = capture_file_identity(Path::new(&protected.source_path)).unwrap();
    protected.source_fingerprint = Some(prot_fp);
    db.upsert_job(&protected).unwrap();
    crate::cleanup::sync_protection_entry(
        &db,
        Path::new(&protected.source_path),
        true,
        None,
    )
    .unwrap();

    let prot_outcomes =
        delete_job_sources_in_scheduler(&sched, std::slice::from_ref(&protected.id), false)
            .unwrap();
    assert!(prot_outcomes[0].1.is_err());
    assert!(Path::new(&protected.source_path).is_file());
    assert!(db.get_job(&protected.id).unwrap().is_some());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn replace_original_marks_replaced_on_job_and_listed_sibling_rows() {
    let dir = temp_test_dir("replace_state_sync");
    let db = Database::open(&dir).unwrap();
    let q1 = seed_queue(&db, &dir);
    let q2 = seed_queue(&db, &dir);

    let mut completed = seed_job(&db, &dir, &q1.id, "clip.mkv", JobStatus::Completed);
    let out_path = dir.join("clip_encoded.mp4");
    std::fs::write(&out_path, b"new-encoded-bytes-smaller").unwrap();
    let out_bytes = std::fs::metadata(&out_path).unwrap().len();
    completed.destination_path = out_path.to_string_lossy().to_string();
    completed.output_bytes = Some(out_bytes);
    completed.output_fingerprint = Some(capture_file_identity_with_blake3(&out_path).unwrap());
    completed.recipe.container = ContainerFormat::Mp4;
    let src_fp = capture_file_identity(Path::new(&completed.source_path)).unwrap();
    completed.source_fingerprint = Some(src_fp.clone());
    db.upsert_job(&completed).unwrap();

    let mut sibling = seed_job(&db, &dir, &q2.id, "clip.mkv", JobStatus::Listed);
    let src_fp = capture_file_identity(Path::new(&completed.source_path)).unwrap();
    completed.source_fingerprint = Some(src_fp.clone());
    sibling.source_fingerprint = Some(src_fp);
    db.upsert_job(&completed).unwrap();
    db.upsert_job(&sibling).unwrap();

    let updated =
        replace_original_with_completed_output_in_db_with_probe(&db, &completed.id, None)
            .expect("replace should succeed");
    assert_eq!(updated.cleanup_outcome, CleanupOutcome::Trashed);
    assert_eq!(updated.output_bytes, Some(out_bytes));
    assert_eq!(
        updated.probe.as_ref().and_then(|p| p.format.duration_secs),
        Some(10.0),
        "probe duration must be preserved when ffprobe is unavailable so bitrate delta stays visible"
    );

    let rows_q1 = db.list_job_rows_for_queue(&q1.id).unwrap();
    assert_eq!(rows_q1.len(), 1);
    assert!(rows_q1[0].is_replaced);
    assert_eq!(rows_q1[0].effective_bytes(), out_bytes);

    let rows_q2 = db.list_job_rows_for_queue(&q2.id).unwrap();
    assert_eq!(rows_q2.len(), 1);
    assert!(rows_q2[0].is_replaced);
    assert_eq!(rows_q2[0].effective_bytes(), out_bytes);

    let (page_q2, _, _) = db
        .list_job_rows_for_queue_page(&q2.id, "position", false, None, 0, 10)
        .unwrap();
    assert_eq!(page_q2.len(), 1);
    assert_eq!(page_q2[0].cleanup_outcome, CleanupOutcome::Trashed);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn replace_original_allows_existing_verified_output_at_replace_dest_and_protects_unrelated_file() {
    let dir = temp_test_dir("replace_same_dir_ext");
    let db = Database::open(&dir).unwrap();
    let q = seed_queue(&db, &dir);

    // 1. Different-extension verified output already living at src_dir/{stem}.{ext} succeeds
    let mut job = seed_job(&db, &dir, &q.id, "movie.mov", JobStatus::Completed);
    let src = PathBuf::from(&job.source_path);
    let verified_out = dir.join("movie.mp4");
    std::fs::write(&verified_out, b"verified-mp4-output-bytes").unwrap();
    job.destination_path = verified_out.to_string_lossy().to_string();
    job.recipe.container = ContainerFormat::Mp4;
    job.output_bytes = Some(std::fs::metadata(&verified_out).unwrap().len());
    job.source_fingerprint = Some(capture_file_identity(&src).unwrap());
    job.output_fingerprint = Some(capture_file_identity_with_blake3(&verified_out).unwrap());
    db.upsert_job(&job).unwrap();

    let updated = replace_original_with_completed_output_in_db_with_backup_options(
        &db,
        &job.id,
        None,
        true,
        false,
    )
    .expect("verified output already at target replace path should succeed");
    assert_eq!(
        updated.destination_path,
        verified_out.to_string_lossy().as_ref()
    );
    assert!(verified_out.is_file());
    assert_eq!(std::fs::read(&verified_out).unwrap(), b"verified-mp4-output-bytes");
    assert!(!src.exists());

    // 2. Unrelated file at target replace path is preserved and replace is rejected
    let mut blocked = seed_job(&db, &dir, &q.id, "other.mov", JobStatus::Completed);
    let blocked_src = PathBuf::from(&blocked.source_path);
    let other_out = dir.join("encoded").join("other.encoded.mp4");
    std::fs::create_dir_all(other_out.parent().unwrap()).unwrap();
    std::fs::write(&other_out, b"other-encoded-mp4").unwrap();
    let unrelated = dir.join("other.mp4");
    std::fs::write(&unrelated, b"UNRELATED-USER-FILE").unwrap();
    blocked.destination_path = other_out.to_string_lossy().to_string();
    blocked.recipe.container = ContainerFormat::Mp4;
    blocked.output_bytes = Some(std::fs::metadata(&other_out).unwrap().len());
    blocked.source_fingerprint = Some(capture_file_identity(&blocked_src).unwrap());
    blocked.output_fingerprint = Some(capture_file_identity_with_blake3(&other_out).unwrap());
    db.upsert_job(&blocked).unwrap();

    let err = replace_original_with_completed_output_in_db_with_backup_options(
        &db,
        &blocked.id,
        None,
        true,
        false,
    )
    .expect_err("unrelated existing sibling file at replace_dest must block replace");
    assert!(err.contains("already exists"));
    assert!(blocked_src.is_file());
    assert!(other_out.is_file());
    assert_eq!(std::fs::read(&unrelated).unwrap(), b"UNRELATED-USER-FILE");

    // 3. Same extension differing only in ASCII case retains the source filename
    let mut cased = seed_job(&db, &dir, &q.id, "CaseClip.MP4", JobStatus::Completed);
    let cased_src = PathBuf::from(&cased.source_path);
    let cased_out = dir.join("encoded").join("CaseClip.new.mp4");
    std::fs::write(&cased_out, b"new-cased-mp4").unwrap();
    cased.destination_path = cased_out.to_string_lossy().to_string();
    cased.recipe.container = ContainerFormat::Mp4;
    cased.output_bytes = Some(std::fs::metadata(&cased_out).unwrap().len());
    cased.source_fingerprint = Some(capture_file_identity(&cased_src).unwrap());
    cased.output_fingerprint = Some(capture_file_identity_with_blake3(&cased_out).unwrap());
    db.upsert_job(&cased).unwrap();

    let cased_updated = replace_original_with_completed_output_in_db_with_backup_options(
        &db,
        &cased.id,
        None,
        true,
        false,
    )
    .expect("case-only extension difference should replace source path in place");
    assert_eq!(
        cased_updated.destination_path,
        cased_src.to_string_lossy().as_ref()
    );
    assert_eq!(std::fs::read(&cased_src).unwrap(), b"new-cased-mp4");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn replace_original_keep_backup_mirrors_kept_outcome_and_updates_stale_sibling_destination() {
    let dir = temp_test_dir("replace_backup_sibling");
    let db = Database::open(&dir).unwrap();
    let q1 = seed_queue(&db, &dir);
    let q2 = seed_queue(&db, &dir);
    let q3 = seed_queue(&db, &dir);

    let src = dir.join("clip.mkv");
    let out = dir.join("encoded").join("clip.encoded.mp4");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();

    let mut completed = seed_job(&db, &dir, &q1.id, "clip.mkv", JobStatus::Completed);
    std::fs::write(&src, b"orig-mkv-bytes-12345").unwrap();
    std::fs::write(&out, b"new-mp4-bytes").unwrap();
    let src_fp = capture_file_identity(&src).unwrap();
    let out_fp = capture_file_identity_with_blake3(&out).unwrap();
    completed.destination_path = out.to_string_lossy().to_string();
    completed.recipe.container = ContainerFormat::Mp4;
    completed.output_bytes = Some(std::fs::metadata(&out).unwrap().len());
    completed.source_fingerprint = Some(src_fp.clone());
    completed.output_fingerprint = Some(out_fp);
    db.upsert_job(&completed).unwrap();

    // Sibling whose destination_path was stale == old source path
    let mut stale_sib = seed_job(&db, &dir, &q2.id, "clip.mkv", JobStatus::Listed);
    stale_sib.destination_path = src.to_string_lossy().to_string();
    stale_sib.output_mode = OutputMode::ReplaceOriginal;
    stale_sib.source_fingerprint = Some(src_fp.clone());
    db.upsert_job(&stale_sib).unwrap();

    // Sibling with its own distinct destination_path must keep it untouched
    let distinct_dest = dir.join("other_out").join("clip.av1.mkv");
    let mut distinct_sib = seed_job(&db, &dir, &q3.id, "clip.mkv", JobStatus::Listed);
    distinct_sib.destination_path = distinct_dest.to_string_lossy().to_string();
    distinct_sib.source_fingerprint = Some(src_fp.clone());
    db.upsert_job(&distinct_sib).unwrap();

    // Restore fixture source bytes after seed_job rewrote the file
    std::fs::write(&src, b"orig-mkv-bytes-12345").unwrap();
    let final_fp = capture_file_identity(&src).unwrap();
    completed.source_fingerprint = Some(final_fp.clone());
    stale_sib.source_fingerprint = Some(final_fp.clone());
    distinct_sib.source_fingerprint = Some(final_fp);
    db.upsert_job(&completed).unwrap();
    db.upsert_job(&stale_sib).unwrap();
    db.upsert_job(&distinct_sib).unwrap();

    let updated = replace_original_with_completed_output_in_db_with_backup_options(
        &db,
        &completed.id,
        None,
        true,
        true,
    )
    .expect("keep_backup replace should succeed");
    assert_eq!(updated.cleanup_outcome, CleanupOutcome::Kept);
    let expected_dest = dir.join("clip.mp4");
    assert_eq!(
        updated.destination_path,
        expected_dest.to_string_lossy().as_ref()
    );

    let stale_after = db.get_job(&stale_sib.id).unwrap().unwrap();
    assert_eq!(stale_after.cleanup_outcome, CleanupOutcome::Kept);
    assert_eq!(
        stale_after.source_path,
        expected_dest.to_string_lossy().as_ref()
    );
    assert_eq!(
        stale_after.destination_path,
        expected_dest.to_string_lossy().as_ref()
    );

    let distinct_after = db.get_job(&distinct_sib.id).unwrap().unwrap();
    assert_eq!(distinct_after.cleanup_outcome, CleanupOutcome::Kept);
    assert_eq!(
        distinct_after.destination_path,
        distinct_dest.to_string_lossy().as_ref()
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "opt-in fixture test; set MEDIA_SHACK_50K_FIXTURE to run"]
fn batch_50_replacements_from_fixture_keep_backup_and_reject_replay_and_stale_source() {
    let fixture_root = match std::env::var_os("MEDIA_SHACK_50K_FIXTURE") {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => panic!("MEDIA_SHACK_50K_FIXTURE must be set to run this ignored test"),
    };
    let originals_dir = fixture_root.join("originals");
    assert!(
        originals_dir.is_dir(),
        "Fixture originals directory missing: {}",
        originals_dir.display()
    );

    let dir = temp_test_dir("batch_50_fixture_replace");
    let work_dir = dir.join("work");
    let enc_dir = dir.join("encoded");
    std::fs::create_dir_all(&work_dir).unwrap();
    std::fs::create_dir_all(&enc_dir).unwrap();

    let db = Database::open(&dir).unwrap();
    let q1 = seed_queue(&db, &work_dir);
    let q2 = seed_queue(&db, &work_dir);

    let timer = std::time::Instant::now();
    let mut first_replaced_id = String::new();

    for i in 0usize..50 {
        let same_ext = i % 2 == 0;
        let src_name = format!("clip-{i:05}.{}", if same_ext { "mp4" } else { "mov" });
        let src = work_dir.join(&src_name);
        let out = if same_ext {
            enc_dir.join(format!("clip-{i:05}.encoded.mp4"))
        } else {
            work_dir.join(format!("clip-{i:05}.mp4"))
        };

        // Seed rows first so copying real fixture bytes only happens once per item.
        let mut job = seed_job(&db, &work_dir, &q1.id, &src_name, JobStatus::Completed);
        let mut sib = same_ext.then(|| seed_job(&db, &work_dir, &q2.id, &src_name, JobStatus::Listed));

        std::fs::copy(originals_dir.join(format!("clip-{i:05}.mp4")), &src).unwrap();
        std::fs::copy(originals_dir.join(format!("clip-{:05}.mp4", i + 50)), &out).unwrap();
        let orig_bytes = std::fs::read(&src).unwrap();
        let rep_bytes = std::fs::read(&out).unwrap();
        let src_fp = capture_file_identity(&src).unwrap();
        let out_fp = capture_file_identity_with_blake3(&out).unwrap();

        job.source_path = src.to_string_lossy().to_string();
        job.destination_path = out.to_string_lossy().to_string();
        job.recipe.container = ContainerFormat::Mp4;
        job.input_bytes = orig_bytes.len() as u64;
        job.output_bytes = Some(rep_bytes.len() as u64);
        job.source_fingerprint = Some(src_fp.clone());
        job.output_fingerprint = Some(out_fp);
        db.upsert_job(&job).unwrap();

        if let Some(s) = sib.as_mut() {
            s.source_path = job.source_path.clone();
            s.destination_path = job.source_path.clone();
            s.output_mode = OutputMode::ReplaceOriginal;
            s.source_fingerprint = Some(src_fp);
            db.upsert_job(s).unwrap();
        }

        let updated = replace_original_with_completed_output_in_db_with_backup_options(
            &db,
            &job.id,
            None,
            true,
            true,
        )
        .unwrap_or_else(|e| panic!("replace #{i} failed: {e}"));
        if i == 0 {
            first_replaced_id = updated.id.clone();
        }

        let expected_dest = if same_ext { &src } else { &out };
        let expected_dest_str = expected_dest.to_string_lossy();
        assert_eq!(updated.cleanup_outcome, CleanupOutcome::Kept);
        assert_eq!(updated.source_path, expected_dest_str.as_ref());
        assert_eq!(updated.destination_path, expected_dest_str.as_ref());
        assert_eq!(std::fs::read(expected_dest).unwrap(), rep_bytes);

        let stored = db.get_job(&job.id).unwrap().unwrap();
        assert_eq!(stored.cleanup_outcome, CleanupOutcome::Kept);
        assert_eq!(stored.destination_path, expected_dest_str.as_ref());

        if let Some(s) = sib {
            let backup = work_dir.join(format!("clip-{i:05}.orig.mp4"));
            assert!(backup.is_file(), "expected backup at {}", backup.display());
            assert_eq!(std::fs::read(&backup).unwrap(), orig_bytes);
            let sib_after = db.get_job(&s.id).unwrap().unwrap();
            assert_eq!(sib_after.cleanup_outcome, CleanupOutcome::Kept);
            assert_eq!(sib_after.source_path, updated.destination_path);
            assert_eq!(sib_after.destination_path, updated.destination_path);
        } else {
            // `move_source_aside` is false for `!same_path && keep_backup == true`: original stays at `src`.
            assert!(src.is_file(), "cross-ext original should remain kept");
            assert_eq!(std::fs::read(&src).unwrap(), orig_bytes);
        }
    }

    // Replay on an already-replaced job must be rejected safely.
    let replay_err = replace_original_with_completed_output_in_db_with_backup_options(
        &db,
        &first_replaced_id,
        None,
        true,
        true,
    )
    .expect_err("replaying replace on an already-replaced job must fail");
    assert!(replay_err.contains("already replaced"));

    // Stale source after fingerprint capture must be rejected without touching files.
    let stale_src = work_dir.join("clip-00100.mp4");
    let stale_out = enc_dir.join("clip-00100.encoded.mp4");
    let mut stale_job = seed_job(&db, &work_dir, &q1.id, "clip-00100.mp4", JobStatus::Completed);
    std::fs::copy(originals_dir.join("clip-00100.mp4"), &stale_src).unwrap();
    std::fs::copy(originals_dir.join("clip-00101.mp4"), &stale_out).unwrap();
    let stale_out_bytes = std::fs::read(&stale_out).unwrap();
    stale_job.source_path = stale_src.to_string_lossy().to_string();
    stale_job.destination_path = stale_out.to_string_lossy().to_string();
    stale_job.recipe.container = ContainerFormat::Mp4;
    stale_job.output_bytes = Some(stale_out_bytes.len() as u64);
    stale_job.source_fingerprint = Some(capture_file_identity(&stale_src).unwrap());
    stale_job.output_fingerprint = Some(capture_file_identity_with_blake3(&stale_out).unwrap());
    db.upsert_job(&stale_job).unwrap();

    let mut mutated_src = std::fs::read(&stale_src).unwrap();
    mutated_src.extend_from_slice(b"STALE");
    std::fs::write(&stale_src, &mutated_src).unwrap();

    let stale_err = replace_original_with_completed_output_in_db_with_backup_options(
        &db,
        &stale_job.id,
        None,
        true,
        true,
    )
    .expect_err("mutated stale source must fail replace verification");
    assert!(stale_err.contains("changed since this job was verified"));
    assert_eq!(std::fs::read(&stale_src).unwrap(), mutated_src);
    assert_eq!(std::fs::read(&stale_out).unwrap(), stale_out_bytes);

    eprintln!(
        "[batch_50_fixture_replace] 50 replacements + replay + stale-source checks completed in {:.3}s",
        timer.elapsed().as_secs_f64()
    );
    let _ = std::fs::remove_dir_all(&dir);
}
