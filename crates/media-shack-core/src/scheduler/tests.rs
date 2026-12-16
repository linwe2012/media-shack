use super::*;
use crate::db::Database;
use crate::platform::{
    capture_file_identity, capture_file_identity_with_blake3, publish_staged_file, PublishOutcome,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_sched_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("ms_sched_{tag}_{nanos}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn source_fingerprint_detects_in_place_same_size_and_middle_edits() {
    let dir = temp_sched_dir("src_fp");
    let p = dir.join("clip.mp4");
    let mut buf = vec![0x41u8; 200 * 1024];
    std::fs::write(&p, &buf).unwrap();

    let prev_sampled = capture_file_identity(&p).unwrap();
    let prev_full = capture_file_identity_with_blake3(&p).unwrap();

    // 1. In-place same-size edit in sampled head region
    buf[16] = 0x5A;
    std::fs::write(&p, &buf).unwrap();
    let cur_head = capture_file_identity(&p).unwrap();
    assert!(!source_fingerprint_matches(&prev_sampled, &cur_head));

    // 2. Restore head and modify only middle region (same size, simulated restored mtime)
    buf[16] = 0x41;
    buf[100 * 1024] = 0x7F;
    std::fs::write(&p, &buf).unwrap();
    let mut cur_mid = capture_file_identity_with_blake3(&p).unwrap();
    cur_mid.mtime_ns = prev_full.mtime_ns;
    assert!(!source_fingerprint_matches(&prev_full, &cur_mid));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn canceled_stats_summary_preserves_progress_ratio_and_written_bytes() {
    let job = JobRecord {
        id: "j-canceled-stats".to_string(),
        queue_id: "q1".to_string(),
        batch_id: "b1".to_string(),
        position: 0,
        source_path: "/tmp/sample.mp4".to_string(),
        source_rel_path: "sample.mp4".to_string(),
        source_root: None,
        source_fingerprint: None,
        destination_path: "/tmp/sample.hevc.mp4".to_string(),
        dest_volume_id: None,
        output_mode: OutputMode::TemplateFolder,
        replace_behavior: ReplaceBehavior::AutoDeleteOriginal,
        staged_path: None,
        staged_bytes: None,
        recipe: EncodeRecipe::archive_balanced_default(),
        compat_overrides: CompatOverrides::default(),
        status: JobStatus::Encoding,
        status_reason: None,
        probe: None,
        original_probe: None,
        original_source_path: None,
        plan: None,
        input_bytes: 100 * 1024 * 1024,
        output_bytes: None,
        output_fingerprint: None,
        error_stage: None,
        error_message: None,
        diagnostics: None,
        cleanup_policy: CleanupPolicy::ReviewAfterCompletion,
        cleanup_outcome: CleanupOutcome::None,
        cleanup_error: None,
        consent_id: None,
        full_decode_verified: false,
        min_savings_enabled: false,
        min_savings_pct: 0.0,
        min_savings_mb: 0.0,
        tool_versions: None,
        current_attempt_id: None,
        encode_elapsed_secs: None,
        created_at: 0,
        updated_at: 0,
        completed_at: None,
    };
    let prog = JobProgressEvent {
        job_id: job.id.clone(),
        queue_id: "q1".to_string(),
        status: JobStatus::Encoding,
        out_time_secs: 26.3,
        duration_secs: Some(100.0),
        speed: Some(1.25),
        fps: Some(30.0),
        bytes_written: 33 * 1024 * 1024,
        eta_secs: Some(59.0),
        est_final_ratio: Some(0.56),
        elapsed_secs: 42.5,
    };
    let (est_bytes, reason) = format_canceled_stats_summary(&job, Some(&prog), 42.5);
    assert!(est_bytes.is_some_and(|b| b > 170 * 1024 * 1024));
    assert!(reason.contains("26.3%"));
    assert!(reason.contains("33.0 MiB written"));
    assert!(reason.contains("0.56:1"));
    assert!(reason.contains("larger"));
    assert!(reason.contains("1.25x"));
    assert!(reason.contains("42.5s"));

    let (no_prog_bytes, no_prog_reason) = format_canceled_stats_summary(&job, None, 0.7);
    assert_eq!(no_prog_bytes, None);
    assert!(no_prog_reason.contains("before first encoded frame"));
}

#[test]
fn ensure_valid_tool_capabilities_refreshes_when_cached_binary_missing() {
    let dir = temp_sched_dir("tool_self_heal");
    let db = Database::open(&dir).unwrap();
    let fake_bin = dir.join("fake_tools");
    std::fs::create_dir_all(&fake_bin).unwrap();
    let ff = fake_bin.join(if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    });
    let fp = fake_bin.join(if cfg!(windows) {
        "ffprobe.exe"
    } else {
        "ffprobe"
    });
    // Note: only verifies missing-path fallback trigger when pointed to nonexistent absolute path
    let sched = Scheduler::new(db);
    if let Ok(mut ts) = sched.tool_status.lock() {
        ts.discovered = true;
        ts.capabilities = Some(ToolCapabilities {
            ffmpeg_path: dir.join("missing/ffmpeg").to_string_lossy().to_string(),
            ffprobe_path: dir.join("missing/ffprobe").to_string_lossy().to_string(),
            ffmpeg_version: "7".to_string(),
            ffprobe_version: "7".to_string(),
            has_libx265: true,
            has_libsvtav1: true,
            has_aac: true,
            has_matroska: true,
            has_mp4: true,
            has_mov_text: true,
            available_codecs: vec![VideoCodec::Hevc, VideoCodec::Av1],
            smoke_tests: Vec::new(),
            checked_at: 0,
            identity_key: "stale".to_string(),
        });
    }
    let refreshed = sched.ensure_valid_tool_capabilities();
    // Must have replaced the stale missing identity_key ("stale") via re-discovery
    if let Some(caps) = refreshed {
        assert_ne!(caps.identity_key, "stale");
        assert!(Path::new(&caps.ffmpeg_path).is_file());
    } else {
        let ts = sched.tool_status.lock().unwrap();
        assert!(!ts.discovered);
    }
    let _ = (ff, fp, std::fs::remove_dir_all(&dir));
}

#[test]
fn publish_intent_write_failure_preserves_stage_and_source_and_allows_retry() {
    let dir = temp_sched_dir("publish_intent_fail");
    let db = Database::open(&dir).unwrap();
    let q = db.list_queues().unwrap().remove(0);

    // Inject a failure into publish_intents inserts (simulating disk/DB write error)
    {
        let conn = db.lock_conn().unwrap();
        conn.execute_batch(
            "CREATE TRIGGER fail_publish_intent BEFORE INSERT ON publish_intents
             BEGIN SELECT RAISE(ABORT, 'injected intent failure'); END;",
        )
        .unwrap();
    }

    // Test both ordinary publication and replacement-in-place
    for (idx, mode) in [OutputMode::TemplateFolder, OutputMode::ReplaceOriginal]
        .iter()
        .enumerate()
    {
        let src = dir.join(format!("orig_{idx}.mp4"));
        let dst = if *mode == OutputMode::ReplaceOriginal {
            src.clone()
        } else {
            dir.join(format!("out_{idx}.mp4"))
        };
        let stage_dir = dir.join(format!(".ffq-staging/att_{idx}"));
        std::fs::create_dir_all(&stage_dir).unwrap();
        let stage = stage_dir.join(format!("part_{idx}.mp4"));
        let orig_bytes = format!("original bytes {idx}").into_bytes();
        let stage_bytes = format!("verified stage bytes {idx}").into_bytes();
        std::fs::write(&src, &orig_bytes).unwrap();
        std::fs::write(&stage, &stage_bytes).unwrap();

        let job_id = format!("job-intent-{idx}");
        let mut job = JobRecord {
            id: job_id.clone(),
            queue_id: q.id.clone(),
            batch_id: "b1".to_string(),
            position: idx as i64,
            source_path: src.to_string_lossy().to_string(),
            source_rel_path: format!("orig_{idx}.mp4"),
            source_root: Some(dir.to_string_lossy().to_string()),
            source_fingerprint: capture_file_identity(&src).ok(),
            destination_path: dst.to_string_lossy().to_string(),
            dest_volume_id: None,
            output_mode: *mode,
            replace_behavior: ReplaceBehavior::AutoDeleteOriginal,
            staged_path: None,
            staged_bytes: None,
            recipe: EncodeRecipe::archive_balanced_default(),
            compat_overrides: CompatOverrides::default(),
            status: JobStatus::Verifying,
            status_reason: None,
            probe: None,
            original_probe: None,
            original_source_path: None,
            plan: None,
            input_bytes: orig_bytes.len() as u64,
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
            min_savings_pct: 0.0,
            min_savings_mb: 0.0,
            tool_versions: None,
            current_attempt_id: None,
            encode_elapsed_secs: None,
            created_at: 0,
            updated_at: 0,
            completed_at: None,
        };
        db.upsert_job(&job).unwrap();

        let staged_fp = capture_file_identity(&stage).unwrap();
        let intent_err = db.save_publish_intent(
            &format!("intent-{idx}"),
            &job.id,
            &format!("att-{idx}"),
            &stage.to_string_lossy(),
            &staged_fp.volume_id,
            &staged_fp.file_id,
            stage_bytes.len() as u64,
            &dst.to_string_lossy(),
        );
        assert!(
            intent_err.is_err(),
            "injected intent insert failure must error"
        );

        // Original and staged bytes must remain completely untouched
        assert_eq!(std::fs::read(&src).unwrap(), orig_bytes);
        assert_eq!(std::fs::read(&stage).unwrap(), stage_bytes);
        if *mode == OutputMode::TemplateFolder {
            assert!(
                !dst.exists(),
                "ordinary final destination must remain untouched"
            );
        }
        job.staged_path = Some(stage.to_string_lossy().to_string());
        job.status = JobStatus::NeedsAttention;
        db.upsert_job(&job).unwrap();
    }

    // Remove injected failure and verify retry saves intent & publishes once cleanly
    {
        let conn = db.lock_conn().unwrap();
        conn.execute_batch("DROP TRIGGER fail_publish_intent;")
            .unwrap();
    }
    let stage0 = dir.join(".ffq-staging/att_0/part_0.mp4");
    let dst0 = dir.join("out_0.mp4");
    let staged_fp0 = capture_file_identity(&stage0).unwrap();
    db.save_publish_intent(
        "intent-retry-0",
        "job-intent-0",
        "att-0",
        &stage0.to_string_lossy(),
        &staged_fp0.volume_id,
        &staged_fp0.file_id,
        staged_fp0.size_bytes,
        &dst0.to_string_lossy(),
    )
    .unwrap();
    assert_eq!(
        publish_staged_file(&stage0, &dst0, true),
        PublishOutcome::Published
    );
    assert_eq!(std::fs::read(&dst0).unwrap(), b"verified stage bytes 0");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn parallel_encode_limit_persists_clamps_and_pick_skips_in_flight_jobs() {
    let dir = temp_sched_dir("parallel_limit");
    let db = Database::open(&dir).unwrap();
    let sched = Scheduler::new(db.clone());
    assert_eq!(sched.get_parallel_encode_limit(), 1);

    // Clamps above MAX_PARALLEL_ENCODE_JOBS and persists across reload
    assert_eq!(
        sched.set_parallel_encode_limit(32).unwrap(),
        MAX_PARALLEL_ENCODE_JOBS
    );
    assert_eq!(sched.set_parallel_encode_limit(3).unwrap(), 3);
    drop(sched);

    let sched2 = Scheduler::new(db);
    assert_eq!(sched2.get_parallel_encode_limit(), 3);

    // Two Ready jobs with distinct destinations can be picked sequentially when job1 is in-flight
    let mut q = sched2.db.list_queues().unwrap().remove(0);
    q.is_running = true;
    q.is_paused = false;
    sched2.db.upsert_queue(&q).unwrap();

    let src = dir.join("clip.mp4");
    std::fs::write(&src, b"dummy").unwrap();
    let probe = ProbeResult {
        format: FormatInfo {
            format_name: "mp4".to_string(),
            format_long_name: None,
            duration_secs: Some(10.0),
            size_bytes: Some(5),
            bit_rate: Some(1000),
            tags: HashMap::new(),
        },
        streams: vec![],
        chapters: vec![],
    };
    let plan = TrackPlan {
        tracks: vec![],
        issues: vec![],
        is_ready: true,
        has_omitted_tracks: false,
        has_approved_conversions: false,
        argv: vec![],
        printable_command: "ffmpeg".to_string(),
        target_pix_fmt: None,
        target_dimensions: None,
        preserve_rotation: true,
        muxer: "matroska".to_string(),
    };
    let make_job = |id: &str, dst_name: &str| JobRecord {
        id: id.to_string(),
        queue_id: q.id.clone(),
        batch_id: "b1".to_string(),
        position: 0,
        source_path: src.to_string_lossy().to_string(),
        source_rel_path: "clip.mp4".to_string(),
        source_root: None,
        source_fingerprint: None,
        destination_path: dir.join(dst_name).to_string_lossy().to_string(),
        dest_volume_id: None,
        output_mode: OutputMode::TemplateFolder,
        replace_behavior: ReplaceBehavior::AutoDeleteOriginal,
        staged_path: None,
        staged_bytes: None,
        recipe: EncodeRecipe::archive_balanced_default(),
        compat_overrides: CompatOverrides::default(),
        status: JobStatus::Ready,
        status_reason: None,
        probe: Some(probe.clone()),
        original_probe: None,
        original_source_path: None,
        plan: Some(plan.clone()),
        input_bytes: 5,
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
        min_savings_pct: 0.0,
        min_savings_mb: 0.0,
        tool_versions: None,
        current_attempt_id: None,
        encode_elapsed_secs: None,
        created_at: 0,
        updated_at: 0,
        completed_at: None,
    };
    let j1 = make_job("job-p1", "out1.mkv");
    let mut j2 = make_job("job-p2", "out2.mkv");
    j2.position = 1;
    sched2.db.upsert_job(&j1).unwrap();
    sched2.db.upsert_job(&j2).unwrap();

    if let Ok(mut caps) = sched2.tool_status.lock() {
        caps.discovered = true;
        caps.capabilities = Some(ToolCapabilities {
            ffmpeg_path: "ffmpeg".to_string(),
            ffprobe_path: "ffprobe".to_string(),
            ffmpeg_version: "7".to_string(),
            ffprobe_version: "7".to_string(),
            has_libx265: true,
            has_libsvtav1: true,
            has_aac: true,
            has_matroska: true,
            has_mp4: true,
            has_mov_text: true,
            available_codecs: vec![VideoCodec::Hevc, VideoCodec::Av1],
            smoke_tests: vec![],
            checked_at: 0,
            identity_key: "test".to_string(),
        });
    }

    let mut rr = 0;
    let (_, picked1) = sched2.pick_next_job(&mut rr).expect("pick 1");
    assert_eq!(picked1.id, "job-p1");
    assert_eq!(picked1.status, JobStatus::Probing);
    sched2
        .in_flight_jobs
        .lock()
        .unwrap()
        .insert(picked1.id.clone());
    sched2
        .in_flight_dests
        .lock()
        .unwrap()
        .insert(picked1.destination_path.to_ascii_lowercase());

    let (_, picked2) = sched2.pick_next_job(&mut rr).expect("pick 2");
    assert_eq!(picked2.id, "job-p2");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reconcile_on_launch_respects_auto_retry_and_auto_resume_settings() {
    let dir = temp_sched_dir("reconcile_auto_recovery");
    let db = Database::open(&dir).unwrap();
    let mut q = db.list_queues().unwrap().remove(0);
    let src = dir.join("clip.mp4");
    std::fs::write(&src, b"dummy").unwrap();
    let probe = ProbeResult {
        format: FormatInfo {
            format_name: "mp4".to_string(),
            format_long_name: None,
            duration_secs: Some(10.0),
            size_bytes: Some(5),
            bit_rate: Some(1000),
            tags: HashMap::new(),
        },
        streams: vec![],
        chapters: vec![],
    };
    let plan = TrackPlan {
        tracks: vec![],
        issues: vec![],
        is_ready: true,
        has_omitted_tracks: false,
        has_approved_conversions: false,
        argv: vec![],
        printable_command: "ffmpeg".to_string(),
        target_pix_fmt: None,
        target_dimensions: None,
        preserve_rotation: true,
        muxer: "matroska".to_string(),
    };
    let make_job = || JobRecord {
        id: "job-int-1".to_string(),
        queue_id: q.id.clone(),
        batch_id: "b1".to_string(),
        position: 0,
        source_path: src.to_string_lossy().to_string(),
        source_rel_path: "clip.mp4".to_string(),
        source_root: None,
        source_fingerprint: None,
        destination_path: dir.join("out.mkv").to_string_lossy().to_string(),
        dest_volume_id: None,
        output_mode: OutputMode::TemplateFolder,
        replace_behavior: ReplaceBehavior::AutoDeleteOriginal,
        staged_path: None,
        staged_bytes: None,
        recipe: EncodeRecipe::archive_balanced_default(),
        compat_overrides: CompatOverrides::default(),
        status: JobStatus::Encoding,
        status_reason: None,
        probe: Some(probe.clone()),
        original_probe: None,
        original_source_path: None,
        plan: Some(plan.clone()),
        input_bytes: 5,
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
        min_savings_pct: 0.0,
        min_savings_mb: 0.0,
        tool_versions: None,
        current_attempt_id: None,
        encode_elapsed_secs: None,
        created_at: 0,
        updated_at: 0,
        completed_at: None,
    };

    // 1. Default (both false): interrupted job stays Interrupted, queue is paused
    q.is_running = true;
    q.is_paused = false;
    db.upsert_queue(&q).unwrap();
    db.upsert_job(&make_job()).unwrap();
    let s1 = Scheduler::new(db.clone());
    assert_eq!(
        db.get_job("job-int-1").unwrap().unwrap().status,
        JobStatus::Interrupted
    );
    let q1 = db.get_queue(&q.id).unwrap().unwrap();
    assert!(!q1.is_running && q1.is_paused);

    // 2. Both enabled: interrupted job auto-retries to Ready and queue auto-resumes
    s1.set_queue_recovery_settings(true, true).unwrap();
    drop(s1);
    q.is_running = true;
    q.is_paused = false;
    db.upsert_queue(&q).unwrap();
    let _s2 = Scheduler::new(db.clone());
    assert_eq!(
        db.get_job("job-int-1").unwrap().unwrap().status,
        JobStatus::Ready
    );
    let q2 = db.get_queue(&q.id).unwrap().unwrap();
    assert!(q2.is_running && !q2.is_paused);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn queue_recovery_pair_is_preserved_when_second_write_fails() {
    let db = Database::in_memory().unwrap();
    let scheduler = Scheduler::new(db.clone());
    assert_eq!(db.read_queue_recovery().unwrap(), (false, false));
    scheduler.set_queue_recovery_settings(true, false).unwrap();
    db.lock_conn()
        .unwrap()
        .execute_batch(
            "CREATE TEMP TRIGGER reject_resume BEFORE INSERT ON app_settings
             WHEN NEW.key = 'auto_resume_queue_on_launch'
             BEGIN SELECT RAISE(ABORT, 'synthetic rejected second switch'); END;",
        )
        .unwrap();
    assert!(scheduler.set_queue_recovery_settings(false, true).is_err());
    assert_eq!(db.read_queue_recovery().unwrap(), (true, false));
    db.lock_conn().unwrap().execute_batch("DROP TRIGGER reject_resume;").unwrap();
    scheduler.set_queue_recovery_settings(true, true).unwrap();
    assert_eq!(db.read_queue_recovery().unwrap(), (true, true));
    db.set_setting("auto_retry_interrupted_jobs", &"bad bool").unwrap();
    assert!(db.read_queue_recovery().is_err());
    assert_eq!(scheduler.get_queue_recovery_settings(), (false, false));
}

#[test]
fn targeted_launch_reconcile_queries_filter_unrelated_jobs() {
    let dir = temp_sched_dir("targeted_launch_reconcile");
    let db = Database::open(&dir).unwrap();
    let q = db.list_queues().unwrap().remove(0);

    let mk = |id: &str, status: JobStatus, reason: Option<&str>, consent_id: Option<&str>| {
        JobRecord {
            id: id.to_string(),
            queue_id: q.id.clone(),
            batch_id: "b1".to_string(),
            position: 0,
            source_path: format!("mock://{id}.mp4"),
            source_rel_path: format!("{id}.mp4"),
            source_root: None,
            source_fingerprint: None,
            destination_path: format!("mock://{id}_out.mkv"),
            dest_volume_id: None,
            output_mode: OutputMode::TemplateFolder,
            replace_behavior: ReplaceBehavior::AutoDeleteOriginal,
            staged_path: None,
            staged_bytes: None,
            recipe: EncodeRecipe::archive_balanced_default(),
            compat_overrides: CompatOverrides::default(),
            status,
            status_reason: reason.map(str::to_string),
            probe: None,
            original_probe: None,
            original_source_path: None,
            plan: None,
            input_bytes: 100,
            output_bytes: None,
            output_fingerprint: None,
            error_stage: None,
            error_message: None,
            diagnostics: None,
            cleanup_policy: CleanupPolicy::KeepOriginals,
            cleanup_outcome: CleanupOutcome::None,
            cleanup_error: None,
            consent_id: consent_id.map(str::to_string),
            full_decode_verified: false,
            min_savings_enabled: false,
            min_savings_pct: 0.0,
            min_savings_mb: 0.0,
            tool_versions: None,
            current_attempt_id: None,
            encode_elapsed_secs: None,
            created_at: 0,
            updated_at: 0,
            completed_at: None,
        }
    };

    db.upsert_job(&mk("j-listed", JobStatus::Listed, None, None))
        .unwrap();
    db.upsert_job(&mk("j-done", JobStatus::Completed, None, None))
        .unwrap();
    db.upsert_job(&mk("j-enc", JobStatus::Encoding, None, None))
        .unwrap();
    db.upsert_job(&mk(
        "j-unsel",
        JobStatus::Canceled,
        Some("Not selected"),
        None,
    ))
    .unwrap();
    db.upsert_job(&mk(
        "j-can",
        JobStatus::Canceled,
        Some("User stopped"),
        None,
    ))
    .unwrap();
    db.upsert_job(&mk("j-int", JobStatus::Interrupted, None, None))
        .unwrap();

    let mut no_int: Vec<String> = db
        .list_jobs_for_launch_reconcile(false)
        .unwrap()
        .into_iter()
        .map(|j| j.id)
        .collect();
    no_int.sort();
    assert_eq!(no_int, vec!["j-enc", "j-unsel"]);

    let mut with_int: Vec<String> = db
        .list_jobs_for_launch_reconcile(true)
        .unwrap()
        .into_iter()
        .map(|j| j.id)
        .collect();
    with_int.sort();
    assert_eq!(with_int, vec!["j-enc", "j-int", "j-unsel"]);

    assert_eq!(
        db.queue_launch_readiness_flags(&q.id).unwrap(),
        (false, false)
    );

    db.upsert_job(&mk(
        "j-ready-consented",
        JobStatus::Ready,
        None,
        Some("c-1"),
    ))
    .unwrap();
    assert_eq!(
        db.queue_launch_readiness_flags(&q.id).unwrap(),
        (true, false)
    );

    db.upsert_job(&mk("j-ready-noconsent", JobStatus::Ready, None, None))
        .unwrap();
    assert_eq!(
        db.queue_launch_readiness_flags(&q.id).unwrap(),
        (true, true)
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn source_fingerprint_matches_tolerates_remounted_st_dev() {
    let original = SourceFingerprint {
        volume_id: "dev:100".to_string(),
        file_id: "dev:100:ino:424242".to_string(),
        size_bytes: 1_048_576,
        mtime_ns: 1_700_000_000_000,
        head_hash: "abc123".to_string(),
        link_count: 1,
        full_blake3: Some("deadbeef".to_string()),
        sampled_blake3: None,
    };
    let remounted = SourceFingerprint {
        volume_id: "dev:205".to_string(),
        file_id: "dev:205:ino:424242".to_string(),
        ..original.clone()
    };
    assert!(
        source_fingerprint_matches(&original, &remounted),
        "remounted volume with same inode, size, mtime, and hashes should match"
    );

    let diff_ids = SourceFingerprint {
        volume_id: "dev:205".to_string(),
        file_id: "dev:205:ino:999999".to_string(),
        ..original.clone()
    };
    assert!(
        source_fingerprint_matches(&original, &diff_ids),
        "arbitrary historical volume/file IDs must not fail when data matches"
    );

    let wrong_size = SourceFingerprint {
        size_bytes: 2_000_000,
        ..remounted
    };
    assert!(
        !source_fingerprint_matches(&original, &wrong_size),
        "different size must not match"
    );
}

#[test]
fn validate_destination_volume_mount_checks_external_mounts() {
    let dir = temp_sched_dir("vol_val");
    let local_dest = dir.join("out.mp4");
    let local_vs = crate::platform::disk_space_for_path(&dir).unwrap();
    assert!(
        crate::platform::validate_destination_volume_mount(&local_dest, &local_vs).is_ok(),
        "local destination should pass mount validation"
    );

    let fake_ext = PathBuf::from("/Volumes/MediaShackNonExistentVolume9999/out.mp4");
    assert!(
        crate::platform::validate_destination_volume_mount(&fake_ext, &local_vs).is_err(),
        "offline /Volumes mount must be rejected"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn recheck_volumes_and_resume_rebinds_remounted_dest_volume_and_clears_stale_error() {
    let dir = temp_sched_dir("recheck_vol");
    let db = Database::open(&dir).unwrap();
    let sched = Scheduler::new(db.clone());
    let q = db.list_queues().unwrap().remove(0);

    let dest_path = dir.join("encoded.mp4");
    let live_vid = crate::platform::disk_space_for_path(&dir)
        .unwrap()
        .volume_id;

    let mut job = JobRecord {
        id: "j-remount".into(),
        queue_id: q.id.clone(),
        batch_id: "b1".into(),
        position: 0,
        source_path: dir.join("orig.mp4").to_string_lossy().to_string(),
        source_rel_path: "orig.mp4".into(),
        source_root: None,
        source_fingerprint: None,
        destination_path: dest_path.to_string_lossy().to_string(),
        dest_volume_id: Some("dev:999999999".to_string()),
        output_mode: OutputMode::TemplateFolder,
        replace_behavior: ReplaceBehavior::AutoDeleteOriginal,
        staged_path: None,
        staged_bytes: None,
        recipe: EncodeRecipe::archive_balanced_default(),
        compat_overrides: CompatOverrides::default(),
        status: JobStatus::Failed,
        status_reason: None,
        probe: None,
        original_probe: None,
        original_source_path: None,
        plan: Some(TrackPlan {
            tracks: vec![],
            issues: vec![],
            is_ready: true,
            has_omitted_tracks: false,
            has_approved_conversions: false,
            argv: vec![],
            printable_command: String::new(),
            target_pix_fmt: None,
            target_dimensions: None,
            preserve_rotation: false,
            muxer: "mp4".into(),
        }),
        input_bytes: 1024,
        output_bytes: None,
        output_fingerprint: None,
        error_stage: Some("preflight".into()),
        error_message: Some(
            "Destination volume is disconnected or remounted (expected dev:999999999, found dev:1). Reconnect drive or choose a new destination."
                .into(),
        ),
        diagnostics: None,
        cleanup_policy: CleanupPolicy::KeepOriginals,
        cleanup_outcome: CleanupOutcome::None,
        cleanup_error: None,
        consent_id: None,
        full_decode_verified: false,
        min_savings_enabled: false,
        min_savings_pct: 0.0,
        min_savings_mb: 0.0,
        tool_versions: None,
        current_attempt_id: None,
        encode_elapsed_secs: None,
        created_at: 1,
        updated_at: 1,
        completed_at: None,
    };
    db.upsert_job(&job).unwrap();

    sched.recheck_volumes_and_resume();

    job = db.get_job("j-remount").unwrap().unwrap();
    assert_eq!(job.dest_volume_id.as_deref(), Some(live_vid.as_str()));
    assert_eq!(job.status, JobStatus::Ready);
    assert!(job.error_message.is_none());
    assert!(job.error_stage.is_none());

    let _ = std::fs::remove_dir_all(&dir);
}
