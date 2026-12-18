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
        original_probe: None,
        original_source_path: None,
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
fn dequeue_progress_counts_hash_bytes_and_preserves_review_guards() {
    const MIB: usize = 1024 * 1024;
    let dir = tempfile::tempdir().unwrap();
    let db = Database::in_memory().unwrap();
    let q = seed_queue(&db, dir.path());
    let mut job = seed_job(&db, dir.path(), &q.id, "sample.mp4", JobStatus::Completed);
    let src = Path::new(&job.source_path);
    let dst = Path::new(&job.destination_path);
    let sample = crate::platform::common::SAMPLED_BLAKE3_MAX_FULL_BYTES;
    std::fs::write(src, vec![b'S'; 8 * MIB]).unwrap();
    std::fs::write(dst, vec![b'O'; 7 * MIB]).unwrap();
    assert!(sample < (7 * MIB) as u64);
    let source = crate::platform::capture_file_identity_with_sampled_blake3(src, None, None).unwrap();
    let output = crate::platform::common::capture_paired_file_identity(dst).unwrap();
    job.input_bytes = source.size_bytes;
    job.output_bytes = Some(output.size_bytes);
    job.source_fingerprint = Some(source);
    let mut mismatch = output.clone();
    mismatch.sampled_blake3 = Some("0".repeat(64));
    job.output_fingerprint = Some(mismatch);
    db.upsert_job(&job).unwrap();
    let events = std::sync::Mutex::new(Vec::new());
    let send = |p: &OutputRemovalProgress| events.lock().unwrap().push(p.clone());
    let run = || {
        let tracker = RemovalTracker::new(1, &send);
        dequeue_jobs_with_progress_in_db(
            &db, std::slice::from_ref(&job.id), Some(false), Some(&tracker),
        )
    };
    assert!(run().unwrap_err().starts_with("REPLACE_REVIEW:"));
    assert!(events.lock().unwrap().iter().all(|p| p.status != "Deleting encoded output…"));
    assert!(dst.exists() && src.exists());
    assert_eq!(db.get_job(&job.id).unwrap().unwrap().status, JobStatus::Completed);

    job.output_fingerprint = Some(output);
    db.upsert_job(&job).unwrap();
    events.lock().unwrap().clear();
    assert_eq!(run().unwrap(), 1);
    let events = events.lock().unwrap();
    assert!(events.windows(2).all(|w| w[0].bytes_read <= w[1].bytes_read));
    // Output-only removal uses quick sampled hashing (capped at 6 MiB) instead
    // of hashing the full output or reading the original.
    assert!(events.iter().all(|p| !p.status.contains("original")));
    assert!(events.iter().any(|p| p.status == "Quick-checking encoded output…"
        && p.pass_read == sample && p.pass_total == Some(sample)));
    assert_eq!(events.last().unwrap().bytes_read, sample);
    assert!(events.last().unwrap().pass_total.is_none());
    assert!(!dst.exists());
    assert_eq!(std::fs::read(src).unwrap(), vec![b'S'; 8 * MIB]);
    assert_eq!(db.get_job(&job.id).unwrap().unwrap().status, JobStatus::Listed);
}

fn seed_completed_output(db: &Database, dir: &Path, queue: &QueueTab, name: &str) -> JobRecord {
    let mut job = seed_job(db, dir, &queue.id, name, JobStatus::Completed);
    let src = Path::new(&job.source_path);
    let out = Path::new(&job.destination_path);
    std::fs::write(out, b"Known encoded output").unwrap();
    job.source_fingerprint = Some(capture_file_identity_with_blake3(src).unwrap());
    let output = crate::platform::common::capture_paired_file_identity(out).unwrap();
    job.output_bytes = Some(output.size_bytes);
    job.output_fingerprint = Some(output);
    db.upsert_job(&job).unwrap();
    job
}

#[test]
fn delete_output_and_dequeue_do_not_depend_on_original_availability_or_content() {
    let dir = tempfile::tempdir().unwrap();
    let service = crate::app_service::AppService::new_for_test(dir.path().to_owned()).unwrap();
    let db = &service.scheduler.db;
    let queue = seed_queue(db, dir.path());
    // Use the same service method taken by both desktop dequeue entry points.
    for (name, original) in [("absent.mp4", None), ("changed.mp4", Some(&b"edited original"[..]))] {
        let job = seed_completed_output(db, dir.path(), &queue, name);
        let src = Path::new(&job.source_path);
        let out = Path::new(&job.destination_path);
        match original {
            Some(data) => std::fs::write(src, data).unwrap(),
            None => std::fs::remove_file(src).unwrap(),
        }
        let events = std::sync::Mutex::new(Vec::new());
        assert_eq!(service.dequeue_jobs_with_progress(
            std::slice::from_ref(&job.id), Some(false), |event| events.lock().unwrap().push(event.clone()),
        ).unwrap(), 1);
        assert!(!out.exists());
        assert_eq!(std::fs::read(src).ok().as_deref(), original);
        let events = events.lock().unwrap();
        assert!(events.iter().all(|e| !e.status.contains("original")));
        assert_eq!(events.last().unwrap().bytes_read, job.output_bytes.unwrap());
        assert_eq!(db.get_job(&job.id).unwrap().unwrap().status, JobStatus::Listed);
    }
}

#[cfg(unix)]
#[test]
fn delete_output_needs_only_original_path_identity_not_data_permission() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let db = Database::in_memory().unwrap();
    let queue = seed_queue(&db, dir.path());
    let job = seed_completed_output(&db, dir.path(), &queue, "data-no-read.mp4");
    let src = Path::new(&job.source_path);
    let before = std::fs::read(src).unwrap();
    let perm = std::fs::metadata(src).unwrap().permissions();
    std::fs::set_permissions(src, std::fs::Permissions::from_mode(0o000)).unwrap();
    // Root CI can read regardless of permission bits; this check still
    // requires that a permitted attribute lookup was sufficient.
    let result = super::file_ops::delete_single_job_output_in_db(&db, &job.id, false);
    std::fs::set_permissions(src, perm).unwrap();
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(std::fs::read(src).unwrap(), before);
    assert!(!Path::new(&job.destination_path).exists());
}

#[test]
fn output_deletion_rejects_original_aliases_even_with_no_saved_source_identity() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::in_memory().unwrap();
    let queue = seed_queue(&db, dir.path());
    let mut job = seed_completed_output(&db, dir.path(), &queue, "alias.mp4");
    let src = PathBuf::from(&job.source_path);
    let out = PathBuf::from(&job.destination_path);
    let original = std::fs::read(&src).unwrap();
    std::fs::remove_file(&out).unwrap();
    std::fs::hard_link(&src, &out).unwrap();
    job.source_fingerprint = None;
    // Even a matching saved output fingerprint does not authorize alias deletion.
    let alias = capture_file_identity_with_blake3(&out).unwrap();
    job.output_bytes = Some(alias.size_bytes);
    job.output_fingerprint = Some(alias);
    db.upsert_job(&job).unwrap();
    for trash in [false, true] {
        let events = std::sync::Mutex::new(Vec::new());
        let log = |e: &OutputRemovalProgress| events.lock().unwrap().push(e.clone());
        let tracker = RemovalTracker::new(1, &log);
        let error = super::file_ops::delete_single_job_output_with_progress(
            &db, &job.id, trash, None, Some(&tracker),
        ).unwrap_err();
        assert!(error.contains("same file"), "{error}");
        assert!(events.lock().unwrap().iter().all(|e| e.bytes_read == 0));
        assert_eq!(std::fs::read(&src).unwrap(), original);
        assert_eq!(std::fs::read(&out).unwrap(), original);
    }

    job.destination_path = job.source_path.clone();
    db.upsert_job(&job).unwrap();
    assert!(super::file_ops::delete_single_job_output_in_db(&db, &job.id, false)
        .unwrap_err().contains("matches the original"));
    assert_eq!(std::fs::read(src).unwrap(), original);
}

#[cfg(unix)]
#[test]
fn output_deletion_checks_linked_paths_and_indeterminate_source_metadata() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let dir = tempfile::tempdir().unwrap();
    let db = Database::in_memory().unwrap();
    let queue = seed_queue(&db, dir.path());

    let job = seed_completed_output(&db, dir.path(), &queue, "link-to-output.mp4");
    let src = Path::new(&job.source_path);
    let out = Path::new(&job.destination_path);
    std::fs::remove_file(src).unwrap();
    symlink(out, src).unwrap();
    assert!(super::file_ops::delete_single_job_output_in_db(&db, &job.id, false)
        .unwrap_err().contains("same file"));
    assert!(out.exists());

    let job = seed_completed_output(&db, dir.path(), &queue, "not-a-target-link.mp4");
    let src = Path::new(&job.source_path);
    let out = Path::new(&job.destination_path);
    std::fs::remove_file(out).unwrap();
    symlink(src, out).unwrap();
    assert!(super::file_ops::delete_single_job_output_in_db(&db, &job.id, false)
        .unwrap_err().contains("regular non-symlink file"));
    assert!(src.exists() && out.is_symlink());

    // Unlike a missing original, an unsearchable directory is not proof of
    // a distinct target. Restoring search access allows a safe retry.
    let mut job = seed_completed_output(&db, dir.path(), &queue, "cannot-search.mp4");
    let unavailable = dir.path().join("restricted");
    std::fs::create_dir(&unavailable).unwrap();
    let src = unavailable.join("source.mp4");
    std::fs::rename(&job.source_path, &src).unwrap();
    job.source_path = src.to_string_lossy().into_owned();
    db.upsert_job(&job).unwrap();
    let perm = std::fs::metadata(&unavailable).unwrap().permissions();
    std::fs::set_permissions(&unavailable, std::fs::Permissions::from_mode(0o000)).unwrap();
    let lookup = std::fs::metadata(&src);
    if matches!(lookup, Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied) {
        let error = super::file_ops::delete_single_job_output_in_db(&db, &job.id, false);
        std::fs::set_permissions(&unavailable, perm).unwrap();
        assert!(error.unwrap_err().contains("Cannot tell whether the output points to the original"));
        assert!(Path::new(&job.destination_path).exists());
    } else {
        std::fs::set_permissions(&unavailable, perm).unwrap();
    }
    assert!(super::file_ops::delete_single_job_output_in_db(&db, &job.id, false).is_ok());
    assert!(src.exists());
}

#[test]
fn output_deletion_review_and_final_metadata_bind_to_the_same_target() {
    use super::file_ops::delete_single_job_output_with_progress as delete;
    let dir = tempfile::tempdir().unwrap();
    let db = Database::in_memory().unwrap();
    let queue = seed_queue(&db, dir.path());
    let job = seed_completed_output(&db, dir.path(), &queue, "changes.mp4");
    let out = Path::new(&job.destination_path);
    let src = Path::new(&job.source_path);
    let original = std::fs::read(src).unwrap();
    let substituted = b"changed content that must be reviewed";
    std::fs::write(out, substituted).unwrap();
    let mtime = std::fs::metadata(out).unwrap().modified().unwrap();
    let token = parse_review_token(&delete(&db, &job.id, false, None, None).unwrap_err()).to_owned();
    std::fs::rename(out, dir.path().join("old-output")).unwrap();
    std::fs::write(out, substituted).unwrap();
    std::fs::File::options().write(true).open(out).unwrap().set_modified(mtime).unwrap();
    let retry = delete(&db, &job.id, false, Some(&token), None).unwrap_err();
    let fresh = parse_review_token(&retry);
    assert_ne!(token, fresh, "same length/mtime/content cannot transfer approval to a different file");
    let log = |event: &OutputRemovalProgress| {
        if event.status == "Deleting encoded output…" {
            // Simulate a parallel editor moving the reviewed output away.
            std::fs::rename(out, dir.path().join("reviewed-output")).unwrap();
            std::fs::write(out, b"new file").unwrap();
        }
    };
    let tracker = RemovalTracker::new(1, &log);
    assert!(delete(&db, &job.id, false, Some(fresh), Some(&tracker))
        .unwrap_err().contains("changed before deletion"));
    assert_eq!(std::fs::read(out).unwrap(), b"new file");
    assert_eq!(std::fs::read(src).unwrap(), original);
    assert_eq!(db.get_job(&job.id).unwrap().unwrap().status, JobStatus::Completed);
    let new_error = delete(&db, &job.id, false, None, None).unwrap_err();
    let new_token = parse_review_token(&new_error);
    assert!(delete(&db, &job.id, false, Some(new_token), None).is_ok());
    assert!(!out.exists());
    assert_eq!(std::fs::read(src).unwrap(), original);
}

fn save_staged_fixture(db: &Database, job: &JobRecord, path: &Path) {
    // JobRecord.staged_path is a projection of attempts/intents, not a
    // column written by upsert_job. Exercise the real persistent contract.
    let fp = capture_file_identity(path).unwrap();
    db.save_publish_intent(
        &format!("fixture-intent-{}", job.id), &job.id, "fixture-attempt",
        &path.to_string_lossy(), &fp.volume_id, &fp.file_id, fp.size_bytes, &job.destination_path,
    ).unwrap();
}

#[test]
fn batch_discard_ignores_publish_settings_and_preserves_other_files() {
    use super::file_ops::batch_resolve_staged_publish_in_scheduler;
    let dir = tempfile::tempdir().unwrap();
    let service = crate::app_service::AppService::new_for_test(dir.path().to_owned()).unwrap();
    let db = &service.scheduler.db;
    let queue = seed_queue(db, dir.path());
    let mut job = seed_job(db, dir.path(), &queue.id, "needs-discard.mp4", JobStatus::NeedsAttention);
    let staged_dir = dir.path().join(".ffq-staging-fixture");
    std::fs::create_dir(&staged_dir).unwrap();
    let staged = staged_dir.join("discard-me.ffq-part");
    let neighbor = staged_dir.join("keep-me");
    std::fs::write(&staged, b"temporary encode").unwrap();
    std::fs::write(&neighbor, b"unrelated neighboring bytes").unwrap();
    job.staged_path = Some(staged.to_string_lossy().into_owned());
    job.staged_bytes = Some(16);
    db.upsert_job(&job).unwrap();
    save_staged_fixture(db, &job, &staged);
    std::fs::remove_file(&job.source_path).unwrap();

    let ids = std::slice::from_ref(&job.id);
    let run = |action| batch_resolve_staged_publish_in_scheduler(
        &service.scheduler, ids, action, Some("/"), Some("<ignored>"), Some("("), None, false,
    );
    assert!(run("publish_no_replace").is_err(), "publishing still validates output regex");
    assert!(staged.exists());
    let summary = run("discard_staged").unwrap();
    assert_eq!((summary.succeeded, summary.failed), (1, 0));
    assert!(!staged.exists());
    assert_eq!(std::fs::read(neighbor).unwrap(), b"unrelated neighboring bytes");
    assert_eq!(db.get_job(&job.id).unwrap().unwrap().status, JobStatus::Listed);

    std::fs::write(&staged, b"second staged encode").unwrap();
    db.upsert_job(&job).unwrap();
    save_staged_fixture(db, &job, &staged);
    let mut last = None;
    let summary = service.batch_resolve_staged_publish_with_progress(
        ids, "discard_staged", Some("/"), Some("<ignored>"), Some("("), None, false,
        |event| last = Some(event.done),
    ).unwrap();
    assert_eq!((summary.succeeded, summary.failed, last), (1, 0, Some(1)));
    assert!(!staged.exists());
}

#[test]
fn staged_discard_rejects_live_encodes_and_original_aliases() {
    let dir = tempfile::tempdir().unwrap();
    let service = crate::app_service::AppService::new_for_test(dir.path().to_owned()).unwrap();
    let db = &service.scheduler.db;
    let queue = seed_queue(db, dir.path());
    let mut job = seed_job(db, dir.path(), &queue.id, "dont-discard.mp4", JobStatus::Encoding);
    let stage = dir.path().join("live-stage.ffq-part");
    let original = std::fs::read(&job.source_path).unwrap();
    // A saved staging path can be obsolete. Never remove an original alias.
    std::fs::hard_link(&job.source_path, &stage).unwrap();
    job.staged_path = Some(stage.to_string_lossy().into_owned());
    db.upsert_job(&job).unwrap();
    save_staged_fixture(db, &job, &stage);
    let id = job.id.clone();
    let run = || service.resolve_staged_publish(&id, "discard_staged", None, false);
    assert!(run().unwrap_err().contains("processing"));
    job.status = JobStatus::NeedsAttention;
    db.upsert_job(&job).unwrap();
    assert!(run().unwrap_err().contains("same file"));
    let after = db.get_job(&job.id).unwrap().unwrap();
    assert_eq!(after.status, JobStatus::NeedsAttention);
    assert_eq!(after.staged_path, job.staged_path);
    assert_eq!(std::fs::read(stage).unwrap(), original);
    assert_eq!(std::fs::read(&job.source_path).unwrap(), original);
}

fn staged_attempt_fixture(
    db: &Database,
    dir: &Path,
    queue: &QueueTab,
    name: &str,
) -> (JobRecord, PathBuf, PathBuf) {
    let mut job = seed_job(db, dir, &queue.id, &format!("{name}.mp4"), JobStatus::NeedsAttention);
    job.source_fingerprint = Some(capture_file_identity(Path::new(&job.source_path)).unwrap());
    let attempt = Uuid::new_v4().to_string();
    let folder = dir.join(".ffq-staging").join(&attempt);
    std::fs::create_dir_all(&folder).unwrap();
    let stage = folder.join("output.ffq-part");
    let neighbor = folder.join("unrelated.txt");
    std::fs::write(&stage, b"verified output").unwrap();
    std::fs::write(&neighbor, b"keep me").unwrap();
    let fp = capture_file_identity(&stage).unwrap();
    job.current_attempt_id = Some(attempt.clone());
    job.full_decode_verified = true;
    db.upsert_job(&job).unwrap();
    db.record_attempt_start(&attempt, &job.id, &queue.id, &folder.to_string_lossy(), &stage.to_string_lossy()).unwrap();
    db.record_attempt_finish(&attempt, Some(0), "encoded").unwrap();
    db.save_publish_intent_with_hash(
        &job.id, &job.id, &attempt, &stage.to_string_lossy(), &fp.volume_id, &fp.file_id,
        fp.size_bytes, &job.destination_path, Some(&fp.head_hash),
    ).unwrap();
    db.update_publish_intent_state(&job.id, "needs_attention", None).unwrap();
    (job, stage, neighbor)
}

#[test]
fn launch_never_unlinks_an_unverified_partial_or_its_neighbors() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let service = crate::AppService::new_for_test(dir.to_owned()).unwrap();
    let db = &service.scheduler.db;
    let queue = seed_queue(db, dir);
    for (attempt, folder_name) in [("first", ".ffq-staging"), ("second", ".ffq-staging-personal")] {
        let mut job = seed_job(db, dir, &queue.id, &format!("{attempt}.mp4"), JobStatus::Encoding);
        job.current_attempt_id = Some(attempt.into());
        db.upsert_job(&job).unwrap();
        let folder = dir.join(folder_name).join(attempt);
        std::fs::create_dir_all(&folder).unwrap();
        let stage = folder.join("partial.ffq-part");
        let neighbor = folder.join("other.txt");
        db.record_attempt_start(
            attempt, &job.id, &queue.id, &folder.to_string_lossy(), &stage.to_string_lossy(),
        ).unwrap();
        std::fs::write(&stage, b"not the encoder's file").unwrap();
        std::fs::write(&neighbor, b"unrelated").unwrap();
        service.scheduler.reconcile_on_launch().unwrap();
        let saved = db.get_job(&job.id).unwrap().unwrap();
        assert_eq!(saved.status, JobStatus::Interrupted);
        assert!(saved.diagnostics.unwrap().contains(stage.to_string_lossy().as_ref()));
        assert_eq!(std::fs::read(&stage).unwrap(), b"not the encoder's file");
        assert_eq!(std::fs::read(&neighbor).unwrap(), b"unrelated");
        assert!(db.list_stale_attempts().unwrap().is_empty());
    }
}

#[test]
fn staged_resolution_rejects_a_substitute_wrong_attempt_or_missing_receipt() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let service = crate::AppService::new_for_test(dir.to_owned()).unwrap();
    let db = &service.scheduler.db;
    let queue = seed_queue(db, dir);
    for case in ["new_id", "rewritten", "wrong_attempt", "no_receipt", "missing"] {
        let (mut job, stage, neighbor) = staged_attempt_fixture(db, dir, &queue, case);
        let source = std::fs::read(&job.source_path).unwrap();
        match case {
            "new_id" => {
                // Identical bytes and head, but a different file at the same path.
                std::fs::rename(&stage, stage.with_extension("saved")).unwrap();
                std::fs::write(&stage, b"verified output").unwrap();
            }
            "rewritten" => std::fs::write(&stage, b"changed! output").unwrap(),
            "wrong_attempt" => {
                job.current_attempt_id = Some(Uuid::new_v4().to_string());
                db.upsert_job(&job).unwrap();
            }
            "no_receipt" => {
                db.conn.lock().unwrap().execute(
                    "DELETE FROM publish_intents WHERE job_id = ?1", [&job.id],
                ).unwrap();
            }
            "missing" => {
                std::fs::rename(&stage, stage.with_extension("saved")).unwrap();
                std::fs::write(&job.destination_path, b"not a verified output").unwrap();
            }
            _ => unreachable!(),
        }
        let before = std::fs::read(&stage).ok();
        let destination = std::fs::read(&job.destination_path).ok();
        for action in ["discard_staged", "publish_no_replace", "keep_both", "fault_tolerant_replace"] {
            let result = service.resolve_staged_publish(&job.id, action, None, true);
            assert!(result.is_err(), "{case}: {action} should have refused the request");
            assert_eq!(std::fs::read(&job.source_path).unwrap(), source);
            assert_eq!(std::fs::read(&stage).ok(), before);
            assert_eq!(std::fs::read(&job.destination_path).ok(), destination);
            assert_eq!(std::fs::read(&neighbor).unwrap(), b"keep me");
            assert_eq!(db.get_job(&job.id).unwrap().unwrap().status, JobStatus::NeedsAttention);
        }
        let results = service.delete_job_outputs(std::slice::from_ref(&job.id), false).unwrap();
        assert!(results[0].1.is_err(), "{case}: {results:?}");
        assert_eq!(std::fs::read(&stage).ok(), before);
        if let Some(it) = db.get_latest_publish_intent_for_job(&job.id).unwrap() {
            assert_eq!(it.state, "needs_attention");
        }
    }
}

#[test]
fn staged_restart_and_manual_completion_do_not_bless_a_substitute() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let service = crate::AppService::new_for_test(dir.to_owned()).unwrap();
    let db = &service.scheduler.db;
    let queue = seed_queue(db, dir);
    let (job, stage, neighbor) = staged_attempt_fixture(db, dir, &queue, "restart");
    db.update_publish_intent_state(&job.id, "pending", None).unwrap();
    let saved = stage.with_extension("recorded");
    std::fs::rename(&stage, &saved).unwrap();
    std::fs::write(&stage, b"verified output").unwrap();
    service.scheduler.reconcile_on_launch().unwrap();
    assert!(!Path::new(&job.destination_path).exists());
    assert!(stage.exists() && saved.exists() && neighbor.exists());
    assert_eq!(db.get_job(&job.id).unwrap().unwrap().status, JobStatus::NeedsAttention);
    std::fs::write(&job.destination_path, b"verified output").unwrap();
    assert!(service.resolve_staged_publish(&job.id, "mark_completed_manual", None, true).is_err());
    let restored = service.resolve_staged_publish(
        &job.id, "mark_completed_manual", saved.to_str(), true,
    ).unwrap();
    assert_eq!(restored.status, JobStatus::Completed);
    assert!(stage.exists() && saved.exists() && neighbor.exists());
}

#[test]
fn interrupted_publication_needs_ownership_not_just_size_and_quick_hash() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let service = crate::AppService::new_for_test(dir.to_owned()).unwrap();
    let db = &service.scheduler.db;
    let queue = seed_queue(db, dir);
    for case in ["occupied", "foreign_without_stage", "moved", "changed_stage", "vacant_original", "pending"] {
        let (mut job, stage, neighbor) = staged_attempt_fixture(db, dir, &queue, case);
        job.status = JobStatus::Publishing;
        let source = Path::new(&job.source_path);
        let source_before = std::fs::read(source).unwrap();
        if case == "vacant_original" {
            job.output_mode = OutputMode::ReplaceOriginal;
            job.destination_path = job.source_path.clone();
            std::fs::rename(source, source.with_extension("elsewhere")).unwrap();
        }
        let dest = Path::new(&job.destination_path);
        let bytes = vec![1; 512 * 1024];
        std::fs::write(&stage, &bytes).unwrap();
        let fp = capture_file_identity(&stage).unwrap();
        db.upsert_job(&job).unwrap();
        db.save_publish_intent_with_hash(
            &job.id, &job.id, job.current_attempt_id.as_deref().unwrap(),
            &stage.to_string_lossy(), &fp.volume_id, &fp.file_id, fp.size_bytes,
            &job.destination_path, Some(&fp.head_hash),
        ).unwrap();
        let mut foreign = bytes.clone();
        foreign[220 * 1024] = 2;
        match case {
            "occupied" | "foreign_without_stage" => {
                std::fs::write(dest, &foreign).unwrap();
                let other = capture_file_identity(dest).unwrap();
                assert_eq!(fp.head_hash, other.head_hash);
                assert_ne!(fp.file_id, other.file_id);
                if case == "foreign_without_stage" {
                    std::fs::rename(&stage, stage.with_extension("saved")).unwrap();
                }
            }
            "moved" => std::fs::rename(&stage, dest).unwrap(),
            "changed_stage" => {
                std::fs::write(&stage, vec![3; bytes.len()]).unwrap();
                assert_eq!(fp.file_id, capture_file_identity(&stage).unwrap().file_id);
            }
            _ => {}
        }
        let initial_stage = std::fs::read(&stage).ok();
        let initial_dest = std::fs::read(dest).ok();
        service.scheduler.reconcile_on_launch().unwrap();
        let saved = db.get_job(&job.id).unwrap().unwrap();
        let intent = db.get_latest_publish_intent_for_job(&job.id).unwrap().unwrap();
        if matches!(case, "pending" | "moved") {
            assert_eq!(saved.status, JobStatus::Completed, "{case}");
            assert_eq!(intent.state, "published");
            assert_eq!(std::fs::read(dest).unwrap(), bytes);
            assert!(!stage.exists());
        } else {
            assert_eq!(saved.status, JobStatus::NeedsAttention, "{case}");
            assert_ne!(intent.state, "published");
            assert_eq!(std::fs::read(dest).ok(), initial_dest);
            assert_eq!(std::fs::read(&stage).ok(), initial_stage);
        }
        let kept = if case == "vacant_original" { source.with_extension("elsewhere") } else { source.to_path_buf() };
        assert_eq!(std::fs::read(kept).unwrap(), source_before);
        assert_eq!(std::fs::read(neighbor).unwrap(), b"keep me");
    }
}

#[test]
fn staged_exact_path_review_checks_source_and_stage_and_keeps_the_backup() {
    use crate::queue_ops::copy_review::{CopyChoice, CopyDisposition};
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let service = crate::AppService::new_for_test(dir.to_owned()).unwrap();
    let db = &service.scheduler.db;
    let queue = seed_queue(db, dir);
    let (mut job, stage, neighbor) = staged_attempt_fixture(db, dir, &queue, "review");
    job.destination_path = job.source_path.clone();
    job.output_mode = OutputMode::ReplaceOriginal;
    job.recipe.container = ContainerFormat::Mp4;
    job.error_stage = Some("exact_copy_review".into());
    db.upsert_job(&job).unwrap();
    db.update_publish_intent_state(&job.id, "awaiting_exact_path_review", Some(&job.source_path)).unwrap();
    let source = Path::new(&job.source_path);
    let original = std::fs::read(source).unwrap();
    let staged = std::fs::read(&stage).unwrap();
    let prepare = || service.prepare_staged_copy_review(&job.id).unwrap().unwrap();
    let apply = |token: &str| service.apply_staged_copy_review(
        &job.id, token, vec![CopyChoice {
            path: job.source_path.clone(),
            disposition: CopyDisposition::Replace,
        }],
    );

    // A direct one-click action must never bypass a path-specific review.
    assert!(service.resolve_staged_publish(
        &job.id, "fault_tolerant_replace", None, true,
    ).is_err());
    for path in [source, stage.as_path()] {
        let review = prepare();
        let saved = path.with_extension("saved");
        std::fs::rename(path, &saved).unwrap();
        std::fs::copy(&saved, path).unwrap();
        let result = apply(&review.token);
        if path == source {
            let rows = result.unwrap();
            assert_eq!(rows.len(), 1);
            assert!(rows[0].error.is_some());
        } else {
            assert!(result.is_err());
        }
        assert_eq!(std::fs::read(source).unwrap(), original);
        assert_eq!(std::fs::read(&stage).unwrap(), staged);
        std::fs::remove_file(path).unwrap();
        std::fs::rename(&saved, path).unwrap();
    }
    let review = prepare();
    assert_eq!(review.rows.len(), 1);
    assert_eq!(review.rows[0].path, job.source_path);
    let result = apply(&review.token).unwrap();
    assert_eq!(result.len(), 1);
    assert!(result[0].error.is_none(), "{result:?}");
    assert_eq!(std::fs::read(result[0].backup_path.as_ref().unwrap()).unwrap(), original);
    assert_eq!(std::fs::read(source).unwrap(), staged);
    // Unlike ordinary publication, a reusable stage remains a separate
    // file for additional choices. Never consume or link it to an original.
    assert_eq!(std::fs::read(&stage).unwrap(), staged);
    assert_ne!(capture_file_identity(source).unwrap().file_id, capture_file_identity(&stage).unwrap().file_id);
    assert_eq!(std::fs::read(neighbor).unwrap(), b"keep me");
}

#[test]
fn reviewed_copies_never_follow_a_new_attempt_or_a_different_output_name() {
    use crate::queue_ops::copy_review::{CopyChoice, CopyDisposition};
    let tmp = tempfile::tempdir().unwrap();
    let service = crate::AppService::new_for_test(tmp.path().to_owned()).unwrap();
    let db = &service.scheduler.db;
    let queue = seed_queue(db, tmp.path());
    let (mut job, stage, _) = staged_attempt_fixture(db, tmp.path(), &queue, "bound");
    job.destination_path = job.source_path.clone();
    job.output_mode = OutputMode::ReplaceOriginal;
    job.recipe.container = ContainerFormat::Mp4;
    job.error_stage = Some("exact_copy_review".into());
    db.upsert_job(&job).unwrap();
    db.update_publish_intent_state(&job.id, "awaiting_exact_path_review", Some(&job.source_path)).unwrap();
    let source = Path::new(&job.source_path);
    let original = std::fs::read(source).unwrap();
    let staged = std::fs::read(&stage).unwrap();
    for case in ["attempt", "destination", "path", "receipt"] {
        let view = service.prepare_staged_copy_review(&job.id).unwrap().unwrap();
        let mut changed = job.clone();
        match case {
            "attempt" => changed.current_attempt_id = Some("new-attempt".into()),
            "destination" => changed.recipe.container = ContainerFormat::Mkv,
            "path" => changed.destination_path.push_str(".changed"),
            "receipt" => {
                db.conn.lock().unwrap().execute(
                    "UPDATE publish_intents SET staged_file_id = 'another' WHERE job_id = ?1", [&job.id],
                ).unwrap();
            }
            _ => unreachable!(),
        }
        db.upsert_job(&changed).unwrap();
        let result = service.apply_staged_copy_review(&job.id, &view.token, vec![CopyChoice {
            path: job.source_path.clone(), disposition: CopyDisposition::Replace,
        }]);
        assert!(result.is_err(), "{case}");
        if matches!(case, "attempt" | "receipt") {
            assert!(service.prepare_staged_copy_review(&job.id).is_err(), "{case}");
        }
        assert_eq!(std::fs::read(source).unwrap(), original);
        assert_eq!(std::fs::read(&stage).unwrap(), staged);
        assert!(!source.with_extension("mkv").exists());
        db.upsert_job(&job).unwrap();
    }
}

#[test]
fn ordinary_staged_replace_checks_both_files_before_consuming_the_stage() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let service = crate::AppService::new_for_test(dir.to_owned()).unwrap();
    let db = &service.scheduler.db;
    let queue = seed_queue(db, dir);
    let (mut job, stage, neighbor) = staged_attempt_fixture(db, dir, &queue, "ordinary");
    job.destination_path = job.source_path.clone();
    job.output_mode = OutputMode::ReplaceOriginal;
    db.upsert_job(&job).unwrap();
    db.update_publish_intent_state(&job.id, "needs_attention", Some(&job.source_path)).unwrap();
    let source = Path::new(&job.source_path);
    let original = std::fs::read(source).unwrap();
    let staged = std::fs::read(&stage).unwrap();
    let replace = || service.resolve_staged_publish(&job.id, "fault_tolerant_replace", None, true);
    for path in [source, stage.as_path()] {
        let saved = path.with_extension("saved");
        std::fs::rename(path, &saved).unwrap();
        std::fs::copy(&saved, path).unwrap();
        assert!(replace().is_err());
        assert_eq!(std::fs::read(source).unwrap(), original);
        assert_eq!(std::fs::read(&stage).unwrap(), staged);
        std::fs::remove_file(path).unwrap();
        std::fs::rename(&saved, path).unwrap();
    }
    let result = replace().unwrap();
    assert_eq!(result.status, JobStatus::Completed);
    assert_eq!(std::fs::read(source).unwrap(), staged);
    assert!(!stage.exists());
    assert_eq!(std::fs::read(neighbor).unwrap(), b"keep me");
    assert!(std::fs::read_dir(dir).unwrap().flatten().any(|entry| {
        entry.file_name().to_string_lossy().contains(".orig")
            && std::fs::read(entry.path()).is_ok_and(|bytes| bytes == original)
    }));
}

#[test]
fn staged_resolution_only_removes_the_verified_attempt_not_its_neighbors() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let service = crate::AppService::new_for_test(dir.to_owned()).unwrap();
    let db = &service.scheduler.db;
    let queue = seed_queue(db, dir);
    for action in ["discard_staged", "publish_no_replace", "keep_both", "delete_output"] {
        let (job, stage, neighbor) = staged_attempt_fixture(db, dir, &queue, action);
        let original = std::fs::read(&job.source_path).unwrap();
        if action == "delete_output" {
            let results = service.delete_job_outputs(std::slice::from_ref(&job.id), false).unwrap();
            assert!(results[0].1.is_ok(), "{results:?}");
        } else {
            let result = service.resolve_staged_publish(&job.id, action, None, true).unwrap();
            if action != "discard_staged" {
                assert_eq!(result.status, JobStatus::Completed);
                assert_eq!(std::fs::read(result.destination_path).unwrap(), b"verified output");
            }
        }
        assert!(!stage.exists());
        assert_eq!(std::fs::read(&neighbor).unwrap(), b"keep me");
        assert_eq!(std::fs::read(&job.source_path).unwrap(), original);
        // A retired receipt is not authority to act on a future occupant.
        std::fs::write(&stage, b"someone else's file").unwrap();
        assert!(service.resolve_staged_publish(&job.id, "discard_staged", None, true).is_err());
        assert_eq!(std::fs::read(&stage).unwrap(), b"someone else's file");
    }
}

#[test]
fn keep_both_never_falls_back_to_an_absent_original_after_name_collisions() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let service = crate::AppService::new_for_test(dir.to_owned()).unwrap();
    let db = &service.scheduler.db;
    let queue = seed_queue(db, dir);
    let (mut job, stage, neighbor) = staged_attempt_fixture(db, dir, &queue, "crowded");
    job.destination_path = job.source_path.clone();
    job.recipe.container = ContainerFormat::Mp4;
    job.output_mode = OutputMode::ReplaceOriginal;
    db.upsert_job(&job).unwrap();
    db.update_publish_intent_state(&job.id, "needs_attention", Some(&job.source_path)).unwrap();
    let source = Path::new(&job.source_path);
    let moved = source.with_extension("moved");
    let source_bytes = std::fs::read(source).unwrap();
    std::fs::rename(source, &moved).unwrap();
    for n in 1..=999 {
        let name = if n == 1 { "crowded.encoded.mp4".into() } else { format!("crowded.encoded ({n}).mp4") };
        std::fs::write(source.with_file_name(name), b"existing").unwrap();
    }
    let result = service.resolve_staged_publish(&job.id, "keep_both", None, true).unwrap();
    assert_eq!(result.status, JobStatus::Completed);
    assert_ne!(result.destination_path, job.source_path);
    assert!(!source.exists());
    assert_eq!(std::fs::read(&moved).unwrap(), source_bytes);
    assert_eq!(std::fs::read(result.destination_path).unwrap(), b"verified output");
    assert_eq!(std::fs::read(source.with_file_name("crowded.encoded.mp4")).unwrap(), b"existing");
    assert_eq!(std::fs::read(source.with_file_name("crowded.encoded (999).mp4")).unwrap(), b"existing");
    assert_eq!(std::fs::read(neighbor).unwrap(), b"keep me");
    assert!(!stage.exists());
}

#[test]
fn save_separately_never_claims_the_original_path_even_when_vacant() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let service = crate::AppService::new_for_test(dir.to_owned()).unwrap();
    let db = &service.scheduler.db;
    let queue = seed_queue(db, dir);
    let (job, stage, _) = staged_attempt_fixture(db, dir, &queue, "separate");
    let source = Path::new(&job.source_path);
    std::fs::rename(source, source.with_extension("moved")).unwrap();
    let alias = source.parent().unwrap().join(".ffq-staging/..").join(source.file_name().unwrap());
    for target in [source, alias.as_path()] {
        let result = service.resolve_staged_publish(
            &job.id, "publish_no_replace", target.to_str(), true,
        );
        assert!(result.is_err());
        assert!(!source.exists());
        assert_eq!(std::fs::read(&stage).unwrap(), b"verified output");
    }
    let separate = dir.join("other.mkv");
    let result = service.resolve_staged_publish(&job.id, "publish_no_replace", separate.to_str(), true).unwrap();
    assert_eq!(result.status, JobStatus::Completed);
    assert_eq!(std::fs::read(separate).unwrap(), b"verified output");
    assert!(!source.exists());
}

#[test]
fn staged_comparison_and_reveal_do_not_need_a_writable_destination() {
    let dir = tempfile::tempdir().unwrap();
    let service = crate::app_service::AppService::new_for_test(dir.path().to_owned()).unwrap();
    let db = &service.scheduler.db;
    let queue = seed_queue(db, dir.path());
    let mut job = seed_job(db, dir.path(), &queue.id, "compare-me.mp4", JobStatus::NeedsAttention);
    let staged = dir.path().join("present.ffq-part");
    std::fs::write(&staged, b"comparison fixture").unwrap();
    job.staged_path = Some(staged.to_string_lossy().into_owned());
    db.upsert_job(&job).unwrap();
    save_staged_fixture(db, &job, &staged);
    let info = service.get_staged_output_comparison_info(&job.id).unwrap();
    assert!(info.source_exists && info.staged_exists);
    assert_eq!(info.staged_path, job.staged_path);
    assert_eq!(info.staged_bytes, 18);
    assert!(info.capabilities.is_none(), "read-only inspection skips capability probe");
    assert!(service.get_staged_output_info(&job.id).unwrap().capabilities.is_some());
    assert_eq!(crate::queue_ops::staged_path_for_reveal(db, &job.id).unwrap(), job.staged_path);
}

#[test]
fn dequeue_checks_only_waiting_jobs_in_running_queue() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::in_memory().unwrap();
    let mut q = seed_queue(&db, dir.path());
    let other = seed_queue(&db, dir.path());
    let ready = seed_job(&db, dir.path(), &q.id, "ready.mp4", JobStatus::Ready);
    let queued = seed_job(&db, dir.path(), &q.id, "queued.mp4", JobStatus::Queued);
    let idle = seed_job(&db, dir.path(), &other.id, "idle.mp4", JobStatus::Queued);
    seed_job(&db, dir.path(), &q.id, "listed.mp4", JobStatus::Listed);
    q.is_running = true;
    q.pause_after_current = true;
    db.upsert_queue(&q).unwrap();
    for id in [&ready.id, &queued.id] {
        assert!(db.queue_has_waiting_jobs(&q.id).unwrap());
        assert!(db.get_queue(&q.id).unwrap().unwrap().is_running);
        assert_eq!(dequeue_jobs_in_db(&db, std::slice::from_ref(id)).unwrap(), 1);
    }
    let stopped = db.get_queue(&q.id).unwrap().unwrap();
    assert!(!stopped.is_running && !stopped.pause_after_current);
    assert!(!db.queue_has_waiting_jobs(&q.id).unwrap());
    assert!(db.queue_has_waiting_jobs(&other.id).unwrap());
    assert_eq!(dequeue_jobs_in_db(&db, &[idle.id]).unwrap(), 1);
    assert!(!db.get_queue(&other.id).unwrap().unwrap().is_running);
}

#[test]
#[ignore = "synthetic release-mode timing; run with --ignored --nocapture"]
fn benchmark_queue_readiness_and_reservation_queries() {
    use std::time::Instant;
    let dir = tempfile::tempdir().unwrap();
    let db = Database::in_memory().unwrap();
    let q = seed_queue(&db, dir.path());
    let mut job = seed_job(&db, dir.path(), &q.id, "synthetic.mp4", JobStatus::Listed);
    job.probe.as_mut().unwrap().format.tags.insert("padding".into(), "x".repeat(8192));
    let root = job.id.clone();
    for i in 0..5_000 {
        job.id = format!("{root}-{i}");
        job.destination_path = format!("Output-{i}.mkv");
        db.upsert_job(&job).unwrap();
    }
    for _ in 0..3 {
        let t = Instant::now();
        let old = db.list_jobs_for_queue(&q.id).unwrap().iter()
            .any(|j| matches!(j.status, JobStatus::Ready | JobStatus::Queued));
        let old_time = t.elapsed();
        let t = Instant::now();
        let new = db.queue_has_waiting_jobs(&q.id).unwrap();
        let new_time = t.elapsed();
        assert_eq!(old, new);
        let t = Instant::now();
        let old: HashSet<_> = db.list_all_jobs().unwrap().into_iter()
            .map(|j| j.destination_path.to_ascii_lowercase()).collect();
        let old_paths = t.elapsed();
        let t = Instant::now();
        let new = db.list_all_destination_paths().unwrap();
        let new_paths = t.elapsed();
        assert_eq!(old, new);
        let t = Instant::now();
        let inputs = db.list_preflight_inputs(&q.id).unwrap();
        for row in &inputs {
            let recipe: EncodeRecipe = serde_json::from_str(&row.recipe_json).unwrap();
            std::hint::black_box(recipe);
        }
        let preflight = t.elapsed();
        assert_eq!(inputs.len(), 5001);
        let t = Instant::now();
        assert!(db.list_enqueue_context(&q.id).unwrap().is_empty());
        let context = t.elapsed();
        eprintln!("5,001 rows: waiting {old_time:?} -> {new_time:?}, paths {old_paths:?} -> {new_paths:?}, preflight inputs {preflight:?}, enqueue context {context:?}");
    }
}

fn cleanup_job(db: &Database, dir: &Path, queue: &QueueTab, name: &str, status: JobStatus) -> JobRecord {
    let mut job = seed_job(db, dir, &queue.id, name, status);
    let fp = capture_file_identity(Path::new(&job.source_path)).unwrap();
    job.input_bytes = fp.size_bytes;
    job.source_fingerprint = Some(fp);
    job.cleanup_policy = queue.cleanup_policy;
    db.upsert_job(&job).unwrap();
    job
}

#[test]
fn review_progress_reports_real_bytes_without_weakening_direct_action_guards() {
    let dir = tempfile::tempdir().unwrap();
    let svc = crate::app_service::AppService::new_for_test(dir.path().to_owned()).unwrap();
    let db = &svc.scheduler.db;
    let queue = seed_queue(db, dir.path());
    let mut job = cleanup_job(db, dir.path(), &queue, "clip.mp4", JobStatus::Completed);
    let src = Path::new(&job.source_path);
    let dst = Path::new(&job.destination_path);
    // Exceed the three-window sample so a full read cannot masquerade as a quick check.
    let sample = crate::platform::common::SAMPLED_BLAKE3_MAX_FULL_BYTES;
    let src_bytes = vec![b'S'; 8 * 1024 * 1024];
    let out_bytes = vec![b'O'; 7 * 1024 * 1024];
    assert!(sample < out_bytes.len() as u64);
    std::fs::write(src, &src_bytes).unwrap();
    std::fs::write(dst, &out_bytes).unwrap();
    job.input_bytes = src_bytes.len() as u64;
    job.output_bytes = Some(out_bytes.len() as u64);
    job.source_fingerprint = Some(crate::platform::common::capture_paired_file_identity(src).unwrap());
    let mut stale = crate::platform::common::capture_paired_file_identity(dst).unwrap();
    // Delete and Revert compare saved output evidence. Manual Replace checks the original.
    stale.full_blake3 = Some("0".repeat(64));
    stale.sampled_blake3 = Some("0".repeat(64));
    job.output_fingerprint = Some(stale);
    db.upsert_job(&job).unwrap();
    let ids = std::slice::from_ref(&job.id);
    let events = std::sync::Mutex::new(Vec::new());
    let send = |p: &OutputRemovalProgress| events.lock().unwrap().push(p.clone());
    for action in ["delete", "revert", "replace"] {
        events.lock().unwrap().clear();
        if action == "replace" {
            job.source_fingerprint.as_mut().unwrap().sampled_blake3 = Some("0".repeat(64));
            db.upsert_job(&job).unwrap();
        }
        let err = match action {
            "delete" => svc.delete_job_outputs_with_verification(ids, false, None, |_| {}, send)
                .unwrap().pop().unwrap().1.unwrap_err(),
            "revert" => svc.revert_jobs_to_original_with_verification(ids, None, |_| {}, send)
                .unwrap().pop().unwrap().1.unwrap_err(),
            _ => svc.replace_original_with_verification(&job.id, true, false, None, send).unwrap_err(),
        };
        assert!(err.starts_with("REPLACE_REVIEW:"), "{action}: {err}");
        let log = events.lock().unwrap();
        assert_eq!(log.first().unwrap().status, "Waiting for file cleanup…");
        assert!(log.windows(2).all(|w| w[0].bytes_read <= w[1].bytes_read));
        let (source_label, output_label, source_read, output_read) = if action == "replace" {
            assert!(err.contains("Original source changed (sampled BLAKE3 differs)"), "{err}");
            assert!(!err.contains("Completed output"));
            assert!(!log.iter().any(|p| p.status.starts_with("Staging")));
            ("Quick-checking original…", "Locating encoded output…", sample, 0)
        } else if action == "delete" {
            ("Verifying original…", "Quick-checking encoded output…", 0, sample)
        } else {
            ("Verifying original…", "Verifying encoded output…", src_bytes.len() as u64, out_bytes.len() as u64)
        };
        let completed_pass = |status: &str, bytes: u64| {
            log.iter().any(|p| p.status == status && p.pass_read == bytes && p.pass_total == Some(bytes))
        };
        if action == "delete" {
            assert!(!log.iter().any(|p| p.status.contains("original")),
                "output-only deletion never reads original bytes");
        } else {
            assert!(completed_pass(source_label, source_read), "{action}: original pass");
        }
        if action == "replace" {
            assert!(log.iter().any(|p| p.status == output_label && p.pass_read == 0));
        } else {
            assert!(completed_pass(output_label, output_read), "{action}: output pass");
        }
        assert_eq!(log.last().unwrap().bytes_read, source_read + output_read);
        assert_eq!(std::fs::read(src).unwrap(), src_bytes);
        assert_eq!(std::fs::read(dst).unwrap(), out_bytes);
        assert_eq!(db.get_job(&job.id).unwrap().unwrap().status, JobStatus::Completed);
    }
}

#[test]
fn review_snapshot_flushes_after_last_update_and_early_query_error() {
    let dir = tempfile::tempdir().unwrap();
    let service = crate::app_service::AppService::new_for_test(dir.path().to_owned()).unwrap();
    let db = &service.scheduler.db;
    let queue = seed_queue(db, dir.path());
    let create = |name: &str| cleanup_job(db, dir.path(), &queue, name, JobStatus::Completed);
    // All outputs are absent. Only the synthetic database can be changed.
    let ids: Vec<_> = (0..40).map(|i| create(&format!("clip-{i}.mp4")).id).collect();
    let before = service.scheduler.snapshot_revision();
    let mut done = 0;
    let results = service.delete_job_outputs_review_with_progress(&ids, false, None, |p| {
        done = p.done;
    }).unwrap();
    assert_eq!(done, ids.len());
    assert!(results.iter().all(|(_, result)| result.is_ok()));
    let updates = service.scheduler.snapshot_revision() - before;
    assert!(updates > 0 && updates < ids.len() as u64);
    eprintln!("{} successful rows: {updates} snapshot invalidations", ids.len());
    assert_eq!(db.get_job(ids.last().unwrap()).unwrap().unwrap().status, JobStatus::BelowSavingsTarget);

    let first = create("committed.mp4");
    let bad = create("unreadable.mp4");
    // A non-text SQLite value gives a deterministic read error on the second
    // label query. The first job write must still invalidate the final view.
    db.lock_conn().unwrap().execute("UPDATE jobs SET source_path = X'FF' WHERE id = ?1", [&bad.id]).unwrap();
    let before = service.scheduler.snapshot_revision();
    assert!(service.delete_job_outputs_review_with_progress(
        &[first.id.clone(), bad.id], false, None, |_| {},
    ).is_err());
    assert!(service.scheduler.snapshot_revision() > before);
    assert_eq!(db.get_job(&first.id).unwrap().unwrap().status, JobStatus::BelowSavingsTarget);
    assert!(Path::new(&first.source_path).exists());
}

#[test]
fn queue_review_consent_commit_rolls_back_on_changed_or_vanished_rows() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::in_memory().unwrap();
    let queue = seed_queue(&db, dir.path());
    let first = cleanup_job(&db, dir.path(), &queue, "a.mp4", JobStatus::Ready);
    let other = cleanup_job(&db, dir.path(), &queue, "b.mp4", JobStatus::Ready);
    let approve = || crate::cleanup::record_reviewed_cleanup_consent(
        &db, &queue.id, "only-these", &[&first, &other],
    );
    let mut stale = other.clone();
    stale.source_fingerprint.as_mut().unwrap().file_id.push('x');
    db.upsert_job(&stale).unwrap();
    assert!(approve().is_err());
    assert!(db.get_job(&first.id).unwrap().unwrap().consent_id.is_none());
    db.delete_job(&other.id).unwrap();
    assert!(approve().is_err());
    assert!(db.get_job(&first.id).unwrap().unwrap().consent_id.is_none());
    let count: i64 = db.lock_conn().unwrap().query_row(
        "SELECT COUNT(*) FROM cleanup_consents WHERE batch_id = 'only-these'", [], |r| r.get(0),
    ).unwrap();
    assert_eq!(count, 0);
    db.upsert_job(&other).unwrap();
    let id = approve().unwrap();
    for job in [first, other] {
        let live = db.get_job(&job.id).unwrap().unwrap();
        assert_eq!(live.consent_id.as_deref(), Some(id.as_str()));
        assert_eq!(live.cleanup_policy, CleanupPolicy::TrashAfterEachFile);
        crate::cleanup::verify_batch_consent(&db, &live).unwrap();
    }
}

#[test]
fn queue_review_resume_binds_waiting_set_before_any_repair_or_consent() {
    let dir = tempfile::tempdir().unwrap();
    let service = crate::app_service::AppService::new_for_test(dir.path().to_owned()).unwrap();
    let db = &service.scheduler.db;
    let mut q = seed_queue(db, dir.path());
    q.cleanup_policy = CleanupPolicy::TrashAfterEachFile;
    q.is_paused = true;
    db.upsert_queue(&q).unwrap();
    let mut a = cleanup_job(db, dir.path(), &q, "a.mp4", JobStatus::Ready);
    a.destination_path = a.source_path.clone();
    db.upsert_job(&a).unwrap();
    let preview = service.start_queue(&q.id, None, None).unwrap();
    assert!(preview.requires_cleanup_consent && !preview.started);
    let token = preview.consent_batch_id.as_deref().unwrap();
    let b = cleanup_job(db, dir.path(), &q, "b.mp4", JobStatus::Queued);
    let err = service.start_queue(&q.id, Some(token), None).unwrap_err();
    assert!(err.contains("Review automatic cleanup"));
    let persisted = db.get_job(&a.id).unwrap().unwrap();
    assert_eq!(persisted.destination_path, a.source_path);
    assert!(persisted.consent_id.is_none());
    assert!(db.get_job(&b.id).unwrap().unwrap().consent_id.is_none());
    assert!(!db.get_queue(&q.id).unwrap().unwrap().is_running);

    let other = seed_queue(db, dir.path());
    let unrelated = cleanup_job(db, dir.path(), &other, "other.mp4", JobStatus::Ready);
    let fresh = service.start_queue(&q.id, None, None).unwrap();
    let reviewed = fresh.consent_batch_id.as_deref().unwrap();
    assert_ne!(token, reviewed);
    assert!(service.start_queue(&q.id, Some(reviewed), None).unwrap().started);
    for id in [&a.id, &b.id] {
        assert!(db.get_job(id).unwrap().unwrap().consent_id.is_some());
    }
    assert!(db.get_job(&unrelated.id).unwrap().unwrap().consent_id.is_none());
    assert!(!db.get_queue(&other.id).unwrap().unwrap().is_running);
}

#[test]
fn queue_review_enqueue_matches_logical_clone_but_rejects_source_or_recipe_changes() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::in_memory().unwrap();
    let mut q = seed_queue(&db, dir.path());
    q.cleanup_policy = CleanupPolicy::TrashAfterEachFile;
    db.upsert_queue(&q).unwrap();
    let completed = cleanup_job(&db, dir.path(), &q, "done.mp4", JobStatus::Completed);
    let input = std::slice::from_ref(&completed.id);
    let (preview, ids) = enqueue_jobs_in_db(&db, None, &q.id, input, None).unwrap();
    assert!(preview.requires_cleanup_consent && ids.is_empty());
    let token = preview.consent_batch_id.as_deref().unwrap();
    let mut other_setup = q.clone();
    other_setup.recipe.crf += 1;
    db.upsert_queue(&other_setup).unwrap();
    assert!(enqueue_jobs_in_db(&db, None, &q.id, input, Some(token))
        .unwrap_err().contains("Review automatic cleanup"));
    db.upsert_queue(&q).unwrap();
    let mut changed = completed.clone();
    let different = dir.path().join("different.mp4");
    std::fs::write(&different, b"different input").unwrap();
    changed.source_path = different.to_string_lossy().into_owned();
    changed.source_fingerprint = Some(capture_file_identity(&different).unwrap());
    db.upsert_job(&changed).unwrap();
    assert!(enqueue_jobs_in_db(&db, None, &q.id, input, Some(token))
        .unwrap_err().contains("Review automatic cleanup"));
    assert_eq!(db.list_jobs_for_queue(&q.id).unwrap().len(), 1);
    assert!(!db.get_queue(&q.id).unwrap().unwrap().is_running);
    db.upsert_job(&completed).unwrap();
    let (done, ids) = enqueue_jobs_in_db(&db, None, &q.id, input, Some(token)).unwrap();
    assert!(done.started && !done.requires_cleanup_consent);
    assert_eq!(ids.len(), 1);
    assert_ne!(ids[0], preview.consent_jobs[0].id);
    assert!(db.get_job(&ids[0]).unwrap().unwrap().consent_id.is_some());
    assert!(db.get_job(&completed.id).unwrap().unwrap().consent_id.is_none());
}

#[test]
fn queue_review_token_is_order_independent_and_runtime_write_preserves_newer_setup() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::in_memory().unwrap();
    let old = seed_queue(&db, dir.path());
    let a = cleanup_job(&db, dir.path(), &old, "a.mp4", JobStatus::Ready);
    let b = cleanup_job(&db, dir.path(), &old, "b.mp4", JobStatus::Queued);
    let inputs = [(a.id.as_str(), &a), (b.id.as_str(), &b)];
    let token = cleanup_review_token("resume", &old, inputs.iter().copied(), None).unwrap().unwrap();
    assert!(cleanup_review_token("resume", &old, inputs.iter().rev().copied(), Some(&token)).unwrap().is_none());
    assert!(cleanup_review_token("enqueue", &old, inputs.iter().copied(), Some(&token)).is_err());
    let mut newer = old.clone();
    newer.name = "new tab name".to_string();
    newer.recipe.crf += 2;
    newer.is_paused = true;
    newer.pause_after_current = true;
    newer.waiting_reason = Some("old wait".to_string());
    db.upsert_queue(&newer).unwrap();
    db.mark_queue_started(&old.id).unwrap();
    let live = db.get_queue(&old.id).unwrap().unwrap();
    assert_eq!(live.name, newer.name);
    assert_eq!(live.recipe, newer.recipe);
    assert!(live.is_running && !live.is_paused && !live.pause_after_current);
    assert!(live.waiting_reason.is_none());
    assert!(db.mark_queue_started("not-a-real-queue").is_err());
}

#[test]
fn enqueue_only_preserves_queue_runtime_and_selected_jobs_can_start_later() {
    let dir = tempfile::tempdir().unwrap();
    let service = crate::app_service::AppService::new_for_test(dir.path().to_owned()).unwrap();
    let db = &service.scheduler.db;
    for (state, running, paused, scheduled_pause) in [
        ("stopped", false, false, false),
        ("paused", true, true, false),
        ("running", true, false, false),
        ("pause-after-current", true, false, true),
    ] {
        let mut q = seed_queue(db, dir.path());
        q.is_running = running;
        q.is_paused = paused;
        q.pause_after_current = scheduled_pause;
        q.waiting_reason = Some(state.to_owned());
        q.recipe.crf += 1;
        db.upsert_queue(&q).unwrap();
        let selected = seed_job(db, dir.path(), &q.id, &format!("{state}.mp4"), JobStatus::Listed);
        let unchecked = seed_job(db, dir.path(), &q.id, &format!("{state}-unchecked.mp4"), JobStatus::Listed);

        let before = service.scheduler.snapshot_revision();
        let result = service
            .enqueue_jobs_with_start(&q.id, &[selected.id.clone(), selected.id.clone()], None, false)
            .unwrap();
        assert!(!result.started);
        assert_eq!(result.accepted_input_ids, vec![selected.id.clone()]);
        assert!(service.scheduler.snapshot_revision() > before, "enqueued rows need a visible refresh");
        assert_eq!(db.list_jobs_for_queue(&q.id).unwrap().len(), 2);
        let queued = db.get_job(&selected.id).unwrap().unwrap();
        assert_eq!(queued.status, JobStatus::Ready);
        assert_eq!(queued.recipe.crf, q.recipe.crf);
        assert_eq!(db.get_job(&unchecked.id).unwrap().unwrap().status, JobStatus::Listed);
        let saved = db.get_queue(&q.id).unwrap().unwrap();
        assert_eq!(
            (saved.is_running, saved.is_paused, saved.pause_after_current, saved.waiting_reason),
            (running, paused, scheduled_pause, q.waiting_reason),
            "{state}",
        );

        if state == "stopped" {
            assert!(service.start_queue(&q.id, None, None).unwrap().started);
        } else {
            assert!(service
                .enqueue_jobs(&q.id, std::slice::from_ref(&unchecked.id), None)
                .unwrap().started);
        }
        let started = db.get_queue(&q.id).unwrap().unwrap();
        assert!(started.is_running && !started.is_paused && !started.pause_after_current);
    }
}

#[test]
fn enqueue_only_cleanup_review_does_not_authorize_starting() {
    let dir = tempfile::tempdir().unwrap();
    let service = crate::app_service::AppService::new_for_test(dir.path().to_owned()).unwrap();
    let db = &service.scheduler.db;
    let mut q = seed_queue(db, dir.path());
    q.cleanup_policy = CleanupPolicy::TrashAfterEachFile;
    q.is_paused = true;
    db.upsert_queue(&q).unwrap();
    let clip = cleanup_job(db, dir.path(), &q, "cleanup.mp4", JobStatus::Listed);
    let input = std::slice::from_ref(&clip.id);

    let review = service.enqueue_jobs_with_start(&q.id, input, None, false).unwrap();
    assert!(review.requires_cleanup_consent);
    assert!(review.accepted_input_ids.is_empty());
    let token = review.consent_batch_id.as_deref();
    assert!(service.enqueue_jobs(&q.id, input, token).unwrap_err().contains("Review automatic cleanup"));
    assert_eq!(db.get_job(&clip.id).unwrap().unwrap().status, JobStatus::Listed);
    let queued = service.enqueue_jobs_with_start(&q.id, input, token, false).unwrap();
    assert_eq!(queued.accepted_input_ids, input);
    assert!(!queued.started && !queued.requires_cleanup_consent);
    assert!(db.get_job(&clip.id).unwrap().unwrap().consent_id.is_some());
    let live = db.get_queue(&q.id).unwrap().unwrap();
    assert!(!live.is_running && live.is_paused);
}

#[test]
fn dequeue_removes_needs_attention_preflight_and_continues_past_active_jobs() {
    let dir = temp_test_dir("deq_preflight_active");
    let db = Database::open(&dir).unwrap();
    let q = seed_queue(&db, &dir);

    let active = seed_job(&db, &dir, &q.id, "active.mp4", JobStatus::Encoding);
    let mut preflight = seed_job(&db, &dir, &q.id, "needs_preflight.mp4", JobStatus::NeedsAttention);
    preflight.error_stage = Some("preflight".to_string());
    preflight.error_message = Some("Gated video format".to_string());
    db.upsert_job(&preflight).unwrap();
    let ready = seed_job(&db, &dir, &q.id, "ready.mp4", JobStatus::Ready);

    // Mixed batch: active job is skipped honestly while preflight and ready rows are dequeued.
    let removed = dequeue_jobs_in_db(&db, &[active.id.clone(), preflight.id.clone(), ready.id.clone()])
        .expect("healthy and preflight rows must dequeue even when another row is active");
    assert_eq!(removed, 2);
    assert_eq!(db.get_job(&active.id).unwrap().unwrap().status, JobStatus::Encoding);
    let preflight_after = db.get_job(&preflight.id).unwrap().unwrap();
    assert_eq!(preflight_after.status, JobStatus::Listed);
    assert!(preflight_after.error_stage.is_none());
    assert!(preflight_after.error_message.is_none());
    assert_eq!(db.get_job(&ready.id).unwrap().unwrap().status, JobStatus::Listed);

    // All-active batch returns an explicit error instead of reporting silent success.
    let err = dequeue_jobs_in_db(&db, std::slice::from_ref(&active.id))
        .expect_err("all-active dequeue must report error");
    assert!(err.contains("actively processing"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn preflight_checks_conflicts_after_preview_limit_and_preserves_variant_inputs() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::in_memory().unwrap();
    let q = seed_queue(&db, dir.path());
    let mut expected = Vec::new();
    let mut context_ids = HashSet::new();
    let mut conflict = PathBuf::new();
    for i in 0..28 {
        let status = match i {
            0 => JobStatus::BelowSavingsTarget,
            1 => JobStatus::Completed,
            2 => JobStatus::Ready,
            3 => JobStatus::Queued,
            _ => JobStatus::Listed,
        };
        let name = format!("clip-{i}.custom");
        let mut job = seed_job(&db, dir.path(), &q.id, &name, status);
        job.position = i;
        db.upsert_job(&job).unwrap();
        if i >= 2 && i < 27 {
            expected.push(job.id.clone());
        }
        if (1..=3).contains(&i) {
            context_ids.insert(job.id.clone());
        }
        if i == 27 {
            conflict = Path::new(&job.source_path).with_extension(job.recipe.container.ext());
            std::fs::write(&conflict, b"unrelated file").unwrap();
        }
    }
    let context = db.list_enqueue_context(&q.id).unwrap();
    assert_eq!(context.into_iter().map(|job| job.id).collect::<HashSet<_>>(), context_ids);
    let mut cfg = q.output_config.clone();
    cfg.mode = OutputMode::ReplaceOriginal;
    let report = check_queue_preflight_in_db(&db, &q.id, Some(cfg), None).unwrap();
    assert_eq!(report.previews.into_iter().map(|x| x.job_id).collect::<Vec<_>>(), expected);
    assert!(!report.ok);
    assert!(report.blocking_errors.iter().any(|e| e.contains("clip-27.")));
    assert_eq!(std::fs::read(&conflict).unwrap(), b"unrelated file");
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
fn enqueue_mixed_inputs_reports_real_counts_and_preserves_skips() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open(dir.path()).unwrap();
    let q = seed_queue(&db, dir.path());
    let valid = seed_job(&db, dir.path(), &q.id, "ready.mp4", JobStatus::Listed);
    let mut blocked = seed_job(&db, dir.path(), &q.id, "blocked.mp4", JobStatus::Listed);
    blocked.probe = None;
    blocked.plan = None;
    db.upsert_job(&blocked).unwrap();
    let ids = vec![valid.id.clone(), blocked.id.clone(), valid.id.clone()];
    let (resp, updated) = enqueue_jobs_in_db(&db, None, &q.id, &ids, None).unwrap();
    assert!(resp.started);
    assert_eq!(updated, vec![valid.id.clone()]);
    assert_eq!(resp.accepted_input_ids, vec![valid.id]);
    assert_eq!(resp.skipped_input_ids, vec![blocked.id.clone()]);
    assert_eq!(resp.skipped_errors.len(), 1);
    assert_eq!(db.get_job(&blocked.id).unwrap().unwrap().status, JobStatus::Listed);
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
        None,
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
        None,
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
        None,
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
        enqueue_jobs_in_db(&db, None, &q.id, std::slice::from_ref(&job.id), None)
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
        enqueue_jobs_in_db(&db, None, &q.id, std::slice::from_ref(&job2.id), None)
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

    let updated = confirm_fixture_permanent_replace(&db, &completed.id);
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

fn parse_review_token(err: &str) -> &str {
    let rest = err
        .strip_prefix("REPLACE_REVIEW:")
        .expect("expected REPLACE_REVIEW:<token>:<reason>");
    let (token, _reason) = rest
        .split_once(':')
        .expect("expected colon separating token and reason");
    assert_eq!(token.len(), 64, "BLAKE3 hex token should be 64 chars");
    token
}

/// Permanent Replace with bounded hashes intentionally requires separate consent.
fn confirm_fixture_permanent_replace(db: &Database, id: &str) -> JobRecord {
    let before = db.get_job(id).unwrap().unwrap();
    let original = std::fs::read(&before.source_path).unwrap();
    let encoded = std::fs::read(&before.destination_path).unwrap();
    let warning = replace_original_with_completed_output_in_db(db, id)
        .expect_err("sampled identity must not silently authorize permanent deletion");
    assert!(warning.contains("Only samples of the original"), "{warning}");
    assert_eq!(std::fs::read(&before.source_path).unwrap(), original);
    assert_eq!(std::fs::read(&before.destination_path).unwrap(), encoded);
    replace_original_with_completed_output_in_db_with_review(
        db, id, None, true, false, Some(parse_review_token(&warning)),
    ).expect("explicit consent for these file identities should allow permanent Replace")
}

#[test]
fn replace_original_reviews_device_and_file_id_drift_without_strong_hashes() {
    let dir = temp_test_dir("replace_device_drift");
    let db = Database::open(&dir).unwrap();
    let queue = seed_queue(&db, &dir);
    let mut job = seed_job(&db, &dir, &queue.id, "remount.mkv", JobStatus::Completed);
    let source = PathBuf::from(&job.source_path);
    let source_len = std::fs::metadata(&source).unwrap().len();
    let output = dir.join("remount_output.mp4");
    std::fs::write(&output, b"remounted output bytes").unwrap();

    // Capture head_hash-only fingerprints (no full/sampled BLAKE3) and drift only device/file IDs.
    let mut src_fp = capture_file_identity(&source).unwrap();
    let mut out_fp = capture_file_identity(&output).unwrap();
    assert!(src_fp.full_blake3.is_none() && src_fp.sampled_blake3.is_none());
    assert!(out_fp.full_blake3.is_none() && out_fp.sampled_blake3.is_none());
    src_fp.volume_id = "dev:999001".to_string();
    src_fp.file_id = "dev:999001:ino:888001".to_string();
    out_fp.volume_id = "dev:999002".to_string();
    out_fp.file_id = "dev:999002:ino:888002".to_string();

    job.input_bytes = source_len;
    job.probe.as_mut().unwrap().format.size_bytes = Some(source_len);
    job.destination_path = output.to_string_lossy().to_string();
    job.output_bytes = Some(std::fs::metadata(&output).unwrap().len());
    job.source_fingerprint = Some(src_fp);
    job.output_fingerprint = Some(out_fp);
    db.upsert_job(&job).unwrap();

    let warning = replace_original_with_completed_output_in_db(&db, &job.id).unwrap_err();
    assert!(warning.contains("file identity"), "{warning}");
    let updated = confirm_fixture_permanent_replace(&db, &job.id);
    assert_eq!(PathBuf::from(&updated.destination_path), source);
    assert_eq!(std::fs::read(&source).unwrap(), b"remounted output bytes");
    assert!(!output.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn replace_original_missing_identity_with_matching_sizes_requires_review() {
    let dir = temp_test_dir("replace_legacy_identity_one_click");
    let db = Database::open(&dir).unwrap();
    let queue = seed_queue(&db, &dir);
    let mut job = seed_job(&db, &dir, &queue.id, "legacy.mkv", JobStatus::Completed);
    let source = PathBuf::from(&job.source_path);
    let source_len = std::fs::metadata(&source).unwrap().len();
    let output = dir.join("legacy_output.mp4");
    std::fs::write(&output, b"verified-looking output").unwrap();
    job.input_bytes = source_len;
    job.probe.as_mut().unwrap().format.size_bytes = Some(source_len);
    job.destination_path = output.to_string_lossy().to_string();
    job.output_bytes = Some(std::fs::metadata(&output).unwrap().len());
    db.upsert_job(&job).unwrap();

    let warning = replace_original_with_completed_output_in_db(&db, &job.id).unwrap_err();
    assert!(warning.contains("identity is missing"), "{warning}");
    let updated = confirm_fixture_permanent_replace(&db, &job.id);
    assert_eq!(PathBuf::from(&updated.destination_path), source);
    assert_eq!(std::fs::read(&source).unwrap(), b"verified-looking output");
    assert!(!output.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn replace_original_rejects_legacy_missing_identity_when_size_mismatches() {
    let dir = temp_test_dir("replace_legacy_identity_mismatch");
    let db = Database::open(&dir).unwrap();
    let queue = seed_queue(&db, &dir);
    let mut job = seed_job(&db, &dir, &queue.id, "legacy_bad.mkv", JobStatus::Completed);
    let source = PathBuf::from(&job.source_path);
    let output = dir.join("legacy_bad_output.mp4");
    std::fs::write(&output, b"verified-looking output").unwrap();
    // seed_job writes 36 bytes while recording input_bytes = 34.
    job.destination_path = output.to_string_lossy().to_string();
    job.output_bytes = Some(std::fs::metadata(&output).unwrap().len());
    db.upsert_job(&job).unwrap();

    let error = replace_original_with_completed_output_in_db(&db, &job.id)
        .expect_err("legacy rows whose recorded source size mismatches disk must require review");
    assert!(error.starts_with("REPLACE_REVIEW:"));
    assert!(error.contains("changed size since the job was recorded"));
    assert_eq!(std::fs::read(source).unwrap(), b"dummy video bytes for queue ops test");
    assert_eq!(std::fs::read(output).unwrap(), b"verified-looking output");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn manual_replace_selects_current_output_without_hash_gates_and_reviews_mid_action_swaps() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let service = crate::AppService::new_for_test(dir.to_owned()).unwrap();
    let db = &service.scheduler.db;
    let queue = seed_queue(db, dir);
    for case in ["control", "mtime", "swapped", "rewrite", "after_stage", "old_hash", "old_id", "old_size"] {
        let mut job = cleanup_job(db, dir, &queue, &format!("{case}.mkv"), JobStatus::Completed);
        job.recipe.container = ContainerFormat::Mkv;
        job.recipe.tolerant_decode = false;
        let source = Path::new(&job.source_path);
        let output = Path::new(&job.destination_path);
        let original = std::fs::read(source).unwrap();
        let encoded = b"verified encoded video";
        std::fs::write(output, encoded).unwrap();
        job.output_bytes = Some(encoded.len() as u64);
        job.output_fingerprint = Some(crate::platform::common::capture_paired_file_identity(output).unwrap());
        if case == "old_id" {
            std::fs::rename(output, output.with_extension("previous")).unwrap();
            std::fs::write(output, encoded).unwrap();
        } else if case == "old_size" {
            job.output_bytes = Some(3);
        } else if case == "old_hash" {
            job.output_fingerprint.as_mut().unwrap().sampled_blake3 = Some("0".repeat(64));
        }
        db.upsert_job(&job).unwrap();
        let hook = AtomicBool::new(false);
        let result = service.replace_original_with_verification(&job.id, false, true, None, |event| {
            let phase = if case == "after_stage" { "Publishing encoded output…" } else { "Staging encoded output…" };
            if event.status != phase || hook.swap(true, Ordering::SeqCst) { return; }
            let live = if case == "after_stage" {
                std::fs::read_dir(dir).unwrap().flatten().find(|e| e.file_name().to_string_lossy().starts_with(".ffq-new-")).unwrap().path()
            } else { output.to_owned() };
            let time = std::fs::metadata(&live).unwrap().modified().unwrap();
            let updated = match case {
                "mtime" | "after_stage" => time + std::time::Duration::from_secs(30),
                "swapped" => {
                    std::fs::rename(&live, output.with_extension("parked")).unwrap();
                    std::fs::write(&live, encoded).unwrap();
                    time
                }
                "rewrite" => {
                    std::fs::write(&live, vec![0x46; encoded.len()]).unwrap();
                    time
                }
                _ => return,
            };
            std::fs::File::options().write(true).open(&live).unwrap()
                .set_times(std::fs::FileTimes::new().set_modified(updated)).unwrap();
        });
        assert!(hook.load(Ordering::SeqCst), "{case}");
        if case == "swapped" {
            let pending = result.unwrap_err();
            assert!(pending.contains("Use the current output"), "{pending}");
            assert_eq!(std::fs::read(source).unwrap(), original);
            assert_eq!(std::fs::read(output).unwrap(), encoded);
            // The next occupant cannot inherit consent to the reviewed file.
            std::fs::rename(output, output.with_extension("parked-again")).unwrap();
            std::fs::write(output, encoded).unwrap();
            let stale = service.replace_original_with_verification(
                &job.id, false, true, Some(parse_review_token(&pending)), |_| {},
            ).unwrap_err();
            assert_ne!(parse_review_token(&pending), parse_review_token(&stale));
            assert_eq!(std::fs::read(source).unwrap(), original);
            service.replace_original_with_verification(
                &job.id, false, true, Some(parse_review_token(&stale)), |_| {},
            ).unwrap();
        } else {
            result.unwrap_or_else(|e| panic!("{case}: {e}"));
        }
        let expected = if case == "rewrite" { vec![0x46; encoded.len()] } else { encoded.to_vec() };
        assert_eq!(std::fs::read(source).unwrap(), expected);
        assert_eq!(std::fs::read(dir.join(format!("{case}.orig.mkv"))).unwrap(), original);
        assert!(!output.exists());
    }
}

#[test]
fn manual_replace_never_follows_a_missing_empty_or_aliased_output() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let service = crate::AppService::new_for_test(dir.to_owned()).unwrap();
    let db = &service.scheduler.db;
    let queue = seed_queue(db, dir);
    let mut job = cleanup_job(db, dir, &queue, "alias.mkv", JobStatus::Completed);
    job.recipe.tolerant_decode = false;
    db.upsert_job(&job).unwrap();
    let source = Path::new(&job.source_path);
    let output = Path::new(&job.destination_path);
    let original = std::fs::read(source).unwrap();
    let refuse = || {
        let err = service.replace_original_with_verification(
            &job.id, false, true, Some("deadbeef"), |_| {},
        ).unwrap_err();
        assert!(!err.starts_with("REPLACE_REVIEW:"), "{err}");
        assert_eq!(std::fs::read(source).unwrap(), original);
        assert_eq!(db.get_job(&job.id).unwrap().unwrap().destination_path, job.destination_path);
        err
    };
    assert!(refuse().contains("Cannot use output"));
    std::fs::write(output, []).unwrap();
    assert!(refuse().contains("empty"));
    std::fs::remove_file(output).unwrap();
    std::fs::hard_link(source, output).unwrap();
    assert!(refuse().contains("same file"));
    assert_eq!(std::fs::read(output).unwrap(), original);
    #[cfg(unix)]
    {
        std::fs::remove_file(output).unwrap();
        std::os::unix::fs::symlink(source, output).unwrap();
        assert!(refuse().contains("Cannot use output"));
        assert!(output.is_symlink());
    }
}

#[test]
fn replace_rechecks_the_live_target_during_and_after_staging() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let service = crate::AppService::new_for_test(dir.to_owned()).unwrap();
    let db = &service.scheduler.db;
    let queue = seed_queue(db, dir);
    for (case, during_read, swap) in [
        ("vanished", false, false),
        ("swapped", false, true),
        ("vanished_while_reading", true, false),
        ("swapped_while_reading", true, true),
    ] {
        let mut job = cleanup_job(db, dir, &queue, &format!("{case}.mkv"), JobStatus::Completed);
        job.recipe.container = ContainerFormat::Mkv;
        job.recipe.tolerant_decode = false;
        let source = Path::new(&job.source_path);
        let moved = source.with_extension("moved");
        let output = Path::new(&job.destination_path);
        let original = std::fs::read(source).unwrap();
        let encoded = b"verified encoded video";
        std::fs::write(output, encoded).unwrap();
        job.output_bytes = Some(encoded.len() as u64);
        job.output_fingerprint = Some(crate::platform::common::capture_paired_file_identity(output).unwrap());
        db.upsert_job(&job).unwrap();
        let hook = AtomicBool::new(false);
        let result = service.replace_original_with_verification(&job.id, false, true, None, |event| {
            let phase = if during_read { "Publishing encoded output…" } else { "Staging encoded output…" };
            if event.status == phase
                && !hook.swap(true, Ordering::SeqCst)
            {
                let time = std::fs::metadata(source).unwrap().modified().unwrap();
                std::fs::rename(source, &moved).unwrap();
                if swap {
                    std::fs::write(source, &original).unwrap();
                    std::fs::File::options().write(true).open(source).unwrap()
                        .set_times(std::fs::FileTimes::new().set_modified(time)).unwrap();
                }
            }
        });
        assert!(hook.load(Ordering::SeqCst), "{case}: staging not reached");
        assert!(result.is_err(), "{case}: stale target accepted");
        assert_eq!(std::fs::read(&moved).unwrap(), original);
        assert_eq!(std::fs::read(source).ok(), swap.then_some(original));
        assert_eq!(std::fs::read(output).unwrap(), encoded);
        assert_eq!(db.get_job(&job.id).unwrap().unwrap().destination_path, job.destination_path);
    }
}

#[test]
fn replace_original_review_token_rejects_stale_and_authorizes_fresh_bytes() {
    let dir = temp_test_dir("replace_review_stale_token");
    let db = Database::open(&dir).unwrap();
    let queue = seed_queue(&db, &dir);
    let mut job = seed_job(&db, &dir, &queue.id, "review.mkv", JobStatus::Completed);
    let source = PathBuf::from(&job.source_path);
    let output = dir.join("review_output.mp4");
    std::fs::write(&output, b"approved output bytes").unwrap();
    job.destination_path = output.to_string_lossy().to_string();
    job.output_bytes = Some(std::fs::metadata(&output).unwrap().len());
    job.source_fingerprint = Some(capture_file_identity_with_blake3(&source).unwrap());
    job.output_fingerprint = Some(capture_file_identity_with_blake3(&output).unwrap());
    db.upsert_job(&job).unwrap();

    // A legacy original needs review. The token must stay bound to the current output.
    std::fs::write(&output, b"modified output v1").unwrap();
    let err1 = replace_original_with_completed_output_in_db(&db, &job.id)
        .expect_err("legacy original must require review");
    assert!(err1.contains("Original source"));
    assert!(!err1.contains("Completed output"));
    let tok1 = parse_review_token(&err1).to_string();

    // Mutate output again -> token 1 must now be rejected as stale with a new token.
    std::fs::write(&output, b"modified output v2 longer").unwrap();
    let err2 = replace_original_with_completed_output_in_db_with_review(
        &db,
        &job.id,
        None,
        true,
        false,
        Some(&tok1),
    )
    .expect_err("stale review token must not authorize newly changed bytes");
    let tok2 = parse_review_token(&err2).to_string();
    assert_ne!(tok1, tok2);
    assert_eq!(std::fs::read(&source).unwrap(), b"dummy video bytes for queue ops test");

    // Retrying with the exact current token succeeds and records actual output size/fresh hash.
    let updated = replace_original_with_completed_output_in_db_with_review(
        &db,
        &job.id,
        None,
        true,
        false,
        Some(&tok2),
    )
    .expect("exact current review token should authorize replacement");
    assert_eq!(std::fs::read(&source).unwrap(), b"modified output v2 longer");
    assert_eq!(updated.output_bytes, Some(b"modified output v2 longer".len() as u64));
    let expected = crate::platform::capture_file_identity(&source).unwrap();
    assert_eq!(updated.output_fingerprint.as_ref().unwrap(), &expected);
    assert!(updated.output_fingerprint.as_ref().unwrap().full_blake3.is_none(),
        "a quick-checked output must not claim a fresh or carry a stale full hash");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn replace_original_protected_source_requests_review_then_succeeds_with_token() {
    let dir = temp_test_dir("replace_protected_review");
    let db = Database::open(&dir).unwrap();
    let queue = seed_queue(&db, &dir);
    let mut job = seed_job(&db, &dir, &queue.id, "protected.mkv", JobStatus::Completed);
    let source = PathBuf::from(&job.source_path);
    let output = dir.join("protected_output.mp4");
    std::fs::write(&output, b"new replacement bytes").unwrap();
    job.destination_path = output.to_string_lossy().to_string();
    job.output_bytes = Some(std::fs::metadata(&output).unwrap().len());
    job.source_fingerprint = Some(capture_file_identity_with_blake3(&source).unwrap());
    job.output_fingerprint = Some(capture_file_identity_with_blake3(&output).unwrap());
    db.upsert_job(&job).unwrap();

    db.set_workspace_json(
        "ws_protected_sources",
        &vec![source.to_string_lossy().to_string()],
    )
    .unwrap();

    let err = replace_original_with_completed_output_in_db(&db, &job.id)
        .expect_err("protected source must require review before replacing");
    assert!(err.contains("protected"));
    let token = parse_review_token(&err).to_string();
    assert_eq!(std::fs::read(&source).unwrap(), b"dummy video bytes for queue ops test");

    replace_original_with_completed_output_in_db_with_review(
        &db,
        &job.id,
        None,
        true,
        false,
        Some(&token),
    )
    .expect("exact review token should authorize protected manual replace");
    assert_eq!(std::fs::read(&source).unwrap(), b"new replacement bytes");
    assert!(!output.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn replace_original_reviews_retimestamped_and_reinoded_files() {
    let dir = temp_test_dir("replace_retimestamped_hash");
    let db = Database::open(&dir).unwrap();
    let queue = seed_queue(&db, &dir);
    let mut job = seed_job(&db, &dir, &queue.id, "retimed.mkv", JobStatus::Completed);
    let source = PathBuf::from(&job.source_path);
    let source_len = std::fs::metadata(&source).unwrap().len();
    let output = dir.join("retimed_output.mp4");
    std::fs::write(&output, b"verified replacement bytes").unwrap();
    let mut src_fp = capture_file_identity_with_blake3(&source).unwrap();
    let mut out_fp = capture_file_identity_with_blake3(&output).unwrap();
    // Simulate changed timestamp and inode while keeping identical saved content hashes.
    src_fp.mtime_ns += 5_000_000_000;
    src_fp.file_id = "dev:0:ino:999991".to_string();
    out_fp.mtime_ns += 5_000_000_000;
    out_fp.file_id = "dev:0:ino:999992".to_string();
    job.input_bytes = source_len;
    job.probe.as_mut().unwrap().format.size_bytes = Some(source_len);
    job.destination_path = output.to_string_lossy().to_string();
    job.output_bytes = Some(std::fs::metadata(&output).unwrap().len());
    job.source_fingerprint = Some(src_fp);
    job.output_fingerprint = Some(out_fp);
    db.upsert_job(&job).unwrap();

    let warning = replace_original_with_completed_output_in_db(&db, &job.id).unwrap_err();
    assert!(warning.contains("file identity, modification time"), "{warning}");
    let updated = confirm_fixture_permanent_replace(&db, &job.id);
    assert_eq!(PathBuf::from(&updated.destination_path), source);
    assert_eq!(std::fs::read(&source).unwrap(), b"verified replacement bytes");
    assert!(!output.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn replace_original_rejects_same_size_source_content_change_even_with_hash() {
    let dir = temp_test_dir("replace_source_mismatch");
    let db = Database::open(&dir).unwrap();
    let queue = seed_queue(&db, &dir);
    let mut job = seed_job(&db, &dir, &queue.id, "src_changed.mkv", JobStatus::Completed);
    let source = PathBuf::from(&job.source_path);
    let output = dir.join("src_changed_output.mp4");
    std::fs::write(&output, b"approved output bytes").unwrap();
    job.destination_path = output.to_string_lossy().to_string();
    job.output_bytes = Some(std::fs::metadata(&output).unwrap().len());
    job.source_fingerprint = Some(capture_file_identity_with_blake3(&source).unwrap());
    job.output_fingerprint = Some(capture_file_identity_with_blake3(&output).unwrap());
    db.upsert_job(&job).unwrap();
    // Overwrite source with different bytes of the exact same length (36 bytes).
    std::fs::write(&source, b"OTHER video bytes for queue ops test").unwrap();

    let error = replace_original_with_completed_output_in_db(&db, &job.id)
        .expect_err("same-size source content mismatch must be rejected");
    assert!(error.contains("Original source changed"));
    assert_eq!(std::fs::read(&source).unwrap(), b"OTHER video bytes for queue ops test");
    assert_eq!(std::fs::read(&output).unwrap(), b"approved output bytes");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn replace_original_uses_current_same_size_output_content_without_rehashing_it() {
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

    job.input_bytes = std::fs::metadata(&source).unwrap().len();
    db.upsert_job(&job).unwrap();
    let updated = replace_original_with_completed_output_in_db_with_backup_options(
        &db, &job.id, None, false, true,
    ).unwrap();
    assert_eq!(std::fs::read(&source).unwrap(), b"modified output bytes");
    assert_eq!(std::fs::read(dir.join("changed.orig.mkv")).unwrap(), b"dummy video bytes for queue ops test");
    assert!(updated.output_fingerprint.unwrap().full_blake3.is_none());
    assert!(!output.exists());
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
    job.input_bytes = std::fs::metadata(&source).unwrap().len();
    job.output_fingerprint = Some(crate::platform::common::capture_paired_file_identity(&output).unwrap());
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
fn requeue_job_with_recipe_enqueues_listed_job_in_place_without_duplicate() {
    let dir = temp_test_dir("requeue_listed_in_place");
    let db = Database::open(&dir).unwrap();
    let sched = Scheduler::new(db.clone());
    let q = seed_queue(&db, &dir);

    let listed = seed_job(&db, &dir, &q.id, "listed_clip.mp4", JobStatus::Listed);
    let mut preset_recipe = EncodeRecipe::archive_balanced_default();
    preset_recipe.codec = VideoCodec::Av1;
    preset_recipe.crf = 30;
    preset_recipe.preset_name = Some("Compact AV1".to_string());

    let queued = requeue_job_with_recipe_in_scheduler(
        &sched,
        &listed.id,
        preset_recipe,
        None,
        None,
    )
    .expect("enqueue listed job with preset recipe");

    assert_eq!(queued.id, listed.id, "Listed item must transition in place");
    assert_eq!(queued.status, JobStatus::Ready);
    assert_eq!(queued.recipe.codec, VideoCodec::Av1);
    assert_eq!(queued.recipe.crf, 30);
    assert_eq!(queued.status_reason.as_deref(), Some("Queued with preset \"Compact AV1\""));
    let all_jobs = db.list_jobs_for_queue(&q.id).unwrap();
    assert_eq!(all_jobs.len(), 1, "must not leave a duplicate Listed row behind");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn source_changes_never_enroll_a_missing_or_substituted_file() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let service = crate::AppService::new_for_test(dir.to_owned()).unwrap();
    let db = &service.scheduler.db;
    let queue = seed_queue(db, dir);
    let mut ids = Vec::new();
    for case in ["missing", "unrecorded", "same_bytes_new_id", "changed", "changed_in_place"] {
        let mut job = seed_job(db, dir, &queue.id, &format!("{case}.mp4"), JobStatus::Listed);
        let path = Path::new(&job.source_path);
        let saved = std::fs::read(path).unwrap();
        let original = path.with_extension("kept");
        if case != "unrecorded" {
            job.source_fingerprint = Some(capture_file_identity_with_blake3(path).unwrap());
            db.upsert_job(&job).unwrap();
        }
        if case != "changed_in_place" && case != "unrecorded" {
            std::fs::rename(path, &original).unwrap();
        }
        match case {
            "same_bytes_new_id" => std::fs::write(path, &saved).unwrap(),
            "changed" | "changed_in_place" => std::fs::write(path, vec![42; saved.len()]).unwrap(),
            _ => {}
        }
        let before = std::fs::read(path).ok();
        let error = service.rename_job_source(&job.id, "new.mp4").unwrap_err();
        assert!(error.contains("Rescan"), "{case}: {error}");
        assert!(!dir.join("new.mp4").exists());
        for trash in [true, false] {
            let outcome = service.delete_job_sources(std::slice::from_ref(&job.id), trash).unwrap();
            assert!(outcome[0].1.is_err(), "{case}: {outcome:?}");
            assert_eq!(std::fs::read(path).ok(), before);
            assert!(db.get_job(&job.id).unwrap().is_some());
        }
        if original.exists() {
            assert_eq!(std::fs::read(original).unwrap(), saved);
        }
        ids.push(job.id);
    }

    // A failed item doesn't block a later valid item. Siblings in the
    // selection are reported once each, even when removed with the first.
    let second = seed_queue(db, dir);
    for q in [&queue, &second] {
        let mut job = seed_job(db, dir, &q.id, "valid.mp4", JobStatus::Listed);
        job.source_fingerprint = Some(capture_file_identity(Path::new(&job.source_path)).unwrap());
        db.upsert_job(&job).unwrap();
        ids.push(job.id);
    }
    let results = service.delete_job_sources(&ids, false).unwrap();
    assert_eq!(results.len(), ids.len());
    for (i, (id, outcome)) in results.iter().enumerate() {
        assert_eq!(id, &ids[i]);
        assert_eq!(outcome.is_ok(), i >= ids.len() - 2, "{outcome:?}");
        assert_eq!(db.get_job(id).unwrap().is_none(), outcome.is_ok());
    }
    assert!(!dir.join("valid.mp4").exists());
}

#[test]
fn source_rename_never_overwrites_an_alias_or_leaves_partial_database_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let service = crate::AppService::new_for_test(dir.to_owned()).unwrap();
    let db = &service.scheduler.db;
    let q = seed_queue(db, dir);
    let mut job = seed_job(db, dir, &q.id, "source.mp4", JobStatus::Listed);
    let original = Path::new(&job.source_path);
    let alias = dir.join("alias.mp4");
    std::fs::hard_link(original, &alias).unwrap();
    job.source_fingerprint = Some(capture_file_identity_with_blake3(original).unwrap());
    db.upsert_job(&job).unwrap();
    assert!(service.rename_job_source(&job.id, "alias.mp4").is_err());
    assert!(original.is_file() && alias.is_file());

    db.conn.lock().unwrap().execute_batch(
        "CREATE TRIGGER reject_rename BEFORE UPDATE OF source_path ON jobs
         BEGIN SELECT RAISE(ABORT, 'test: database unavailable'); END;",
    ).unwrap();
    let error = service.rename_job_source(&job.id, "next.mp4").unwrap_err();
    assert!(error.contains("restored"), "{error}");
    assert!(original.is_file() && alias.is_file());
    assert!(!dir.join("next.mp4").exists());
    assert_eq!(db.get_job(&job.id).unwrap().unwrap().source_path, job.source_path);
    db.conn.lock().unwrap().execute_batch("DROP TRIGGER reject_rename").unwrap();
    let renamed = service.rename_job_source(&job.id, "next.mp4").unwrap();
    assert!(renamed.source_fingerprint.unwrap().full_blake3.is_some());
    assert!(!original.exists() && dir.join("next.mp4").is_file() && alias.is_file());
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

    let updated = confirm_fixture_permanent_replace(&db, &completed.id);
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

    let updated = confirm_fixture_permanent_replace(&db, &job.id);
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

    let cased_updated = confirm_fixture_permanent_replace(&db, &cased.id);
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
    completed.input_bytes = std::fs::metadata(&src).unwrap().len();
    completed.output_fingerprint = Some(crate::platform::common::capture_paired_file_identity(&out).unwrap());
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
    assert!(stale_err.contains("Original source changed"));
    assert_eq!(std::fs::read(&stale_src).unwrap(), mutated_src);
    assert_eq!(std::fs::read(&stale_out).unwrap(), stale_out_bytes);

    eprintln!(
        "[batch_50_fixture_replace] 50 replacements + replay + stale-source checks completed in {:.3}s",
        timer.elapsed().as_secs_f64()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

mod remount_and_review_tests {
    use super::super::file_ops::{
        delete_single_job_output_in_db_with_review, revert_single_job_in_db_with_review,
    };
    use super::*;
    use crate::scheduler::Scheduler;

    fn drift_device_inode_and_mtime(fp: &mut SourceFingerprint, fake_dev: &str, fake_ino: &str) {
        fp.volume_id = format!("dev:{fake_dev}");
        fp.file_id = format!("dev:{fake_dev}:ino:{fake_ino}");
        fp.mtime_ns = fp.mtime_ns.wrapping_add(123_456_789);
    }

    #[cfg(unix)]
    #[test]
    fn confirm_delete_original_accepts_drifted_device_inode_mtime_and_rejects_mismatch() {
        let dir = temp_test_dir("confirm_del_remount");
        let db = Database::open(&dir).unwrap();
        let sched = Scheduler::new(db.clone());
        let q = seed_queue(&db, &dir);

        // 1. Completely different volume_id, file_id, and mtime with matching content succeeds
        let mut job = seed_job(&db, &dir, &q.id, "remount_orig.mp4", JobStatus::NeedsAttention);
        let src = PathBuf::from(&job.source_path);
        let out = PathBuf::from(&job.destination_path);
        std::fs::write(&out, b"verified output bytes for remount").unwrap();
        let mut src_fp = capture_file_identity(&src).unwrap();
        let mut out_fp = capture_file_identity(&out).unwrap();
        drift_device_inode_and_mtime(&mut src_fp, "991001", "771001");
        drift_device_inode_and_mtime(&mut out_fp, "991002", "771002");
        job.source_fingerprint = Some(src_fp);
        job.output_fingerprint = Some(out_fp);
        job.output_bytes = Some(std::fs::metadata(&out).unwrap().len());
        db.upsert_job(&job).unwrap();

        let res = execute_single_job_resolution(
            &sched,
            &job.id,
            "confirm_delete_original",
            None,
            false,
        );
        assert!(
            res.is_ok(),
            "drifted device/inode/mtime with matching content should be accepted: {res:?}"
        );
        assert!(out.is_file());

        // 2. Keep original backup skips cleanup identity checks even with missing fingerprints
        let mut keep = seed_job(&db, &dir, &q.id, "keep_orig.mp4", JobStatus::NeedsAttention);
        let keep_src = PathBuf::from(&keep.source_path);
        let keep_out = PathBuf::from(&keep.destination_path);
        std::fs::write(&keep_out, b"keep both output bytes").unwrap();
        keep.source_fingerprint = None;
        keep.output_fingerprint = None;
        db.upsert_job(&keep).unwrap();
        let kept_job = execute_single_job_resolution(
            &sched,
            &keep.id,
            "confirm_delete_original",
            None,
            true,
        )
        .expect("keep_original_backup should skip cleanup-only checks");
        assert_eq!(kept_job.cleanup_outcome, CleanupOutcome::Kept);
        assert!(keep_src.is_file());
        assert!(keep_out.is_file());

        // 3. Real content mismatch is rejected with precise reason and preserves source
        let mut bad = seed_job(&db, &dir, &q.id, "mismatch_orig.mp4", JobStatus::NeedsAttention);
        let bad_src = PathBuf::from(&bad.source_path);
        let bad_out = PathBuf::from(&bad.destination_path);
        std::fs::write(&bad_out, b"verified output bytes for bad").unwrap();
        bad.source_fingerprint = Some(capture_file_identity_with_blake3(&bad_src).unwrap());
        bad.output_fingerprint = Some(capture_file_identity_with_blake3(&bad_out).unwrap());
        bad.output_bytes = Some(std::fs::metadata(&bad_out).unwrap().len());
        db.upsert_job(&bad).unwrap();
        std::fs::write(&bad_src, b"MODIFIED SOURCE BYTES AFTER VERIFY").unwrap();

        let err = execute_single_job_resolution(
            &sched,
            &bad.id,
            "confirm_delete_original",
            None,
            false,
        )
        .expect_err("real source mismatch must be rejected");
        assert!(err.contains("changed since verification"));
        assert!(bad_src.is_file());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn revert_accepts_drifted_device_inode_mtime_and_overrides_mismatch_with_exact_token() {
        let dir = temp_test_dir("revert_remount_review");
        let db = Database::open(&dir).unwrap();
        let q = seed_queue(&db, &dir);

        // 1. Completely different volume_id, file_id, and mtime pass silently without review token
        let mut remount = seed_job(&db, &dir, &q.id, "rev_remount.mp4", JobStatus::Completed);
        let dst1 = PathBuf::from(&remount.destination_path);
        std::fs::write(&dst1, b"encoded output remount revert").unwrap();
        let mut src_fp = capture_file_identity(Path::new(&remount.source_path)).unwrap();
        let mut out_fp = capture_file_identity(&dst1).unwrap();
        drift_device_inode_and_mtime(&mut src_fp, "992001", "772001");
        drift_device_inode_and_mtime(&mut out_fp, "992002", "772002");
        remount.source_fingerprint = Some(src_fp);
        remount.output_fingerprint = Some(out_fp);
        remount.output_bytes = Some(std::fs::metadata(&dst1).unwrap().len());
        db.upsert_job(&remount).unwrap();

        revert_single_job_in_db(&db, &remount.id)
            .expect("drifted device/inode/mtime must pass revert without review");
        assert!(Path::new(&remount.source_path).is_file());
        assert!(!dst1.exists());

        // 2. Real mismatch returns REPLACE_REVIEW token; stale token rejected; exact token overrides
        let mut changed = seed_job(&db, &dir, &q.id, "rev_mismatch.mp4", JobStatus::Completed);
        let dst2 = PathBuf::from(&changed.destination_path);
        std::fs::write(&dst2, b"original encoded output v1").unwrap();
        changed.source_fingerprint =
            Some(capture_file_identity_with_blake3(Path::new(&changed.source_path)).unwrap());
        changed.output_fingerprint = Some(capture_file_identity_with_blake3(&dst2).unwrap());
        changed.output_bytes = Some(std::fs::metadata(&dst2).unwrap().len());
        db.upsert_job(&changed).unwrap();

        std::fs::write(&dst2, b"mutated output v1").unwrap();
        let err1 = revert_single_job_in_db(&db, &changed.id)
            .expect_err("mutated output must require review token");
        let tok1 = parse_review_token(&err1).to_string();

        std::fs::write(&dst2, b"mutated output v2 different bytes").unwrap();
        let err2 = revert_single_job_in_db_with_review(&db, &changed.id, Some(&tok1))
            .expect_err("stale token must be rejected after further mutation");
        let tok2 = parse_review_token(&err2).to_string();
        assert_ne!(tok1, tok2);
        assert!(dst2.is_file());

        revert_single_job_in_db_with_review(&db, &changed.id, Some(&tok2))
            .expect("exact matching token should override mismatch and revert");
        assert!(!dst2.exists());
        assert!(Path::new(&changed.source_path).is_file());

        // 3. Missing source reports path-specific IO failure from identity capture
        let mut missing = seed_job(&db, &dir, &q.id, "rev_missing.mp4", JobStatus::Completed);
        let missing_src = PathBuf::from(&missing.source_path);
        let missing_dst = PathBuf::from(&missing.destination_path);
        std::fs::write(&missing_dst, b"output preserved when source missing").unwrap();
        std::fs::remove_file(&missing_src).unwrap();
        missing.source_fingerprint = Some(out_fp_dummy());
        db.upsert_job(&missing).unwrap();
        let err_missing = revert_single_job_in_db(&db, &missing.id)
            .expect_err("missing source must fail with path-specific capture error");
        assert!(err_missing.contains("rev_missing.mp4"));
        assert!(missing_dst.is_file());

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn out_fp_dummy() -> SourceFingerprint {
        SourceFingerprint {
            volume_id: "dev:1".to_string(),
            file_id: "dev:1:ino:1".to_string(),
            size_bytes: 1,
            mtime_ns: 0,
            head_hash: "0000000000000001:0000000000000001".to_string(),
            link_count: 1,
            sampled_blake3: None,
            full_blake3: None,
        }
    }

    #[cfg(unix)]
    #[test]
    fn delete_output_accepts_drifted_device_inode_mtime_and_overrides_mismatch_with_exact_token() {
        let dir = temp_test_dir("del_out_remount_review");
        let db = Database::open(&dir).unwrap();
        let q = seed_queue(&db, &dir);

        // 1. Completely different volume_id, file_id, and mtime pass silently without review token
        let mut remount = seed_job(&db, &dir, &q.id, "del_remount.mp4", JobStatus::Completed);
        let dst1 = PathBuf::from(&remount.destination_path);
        std::fs::write(&dst1, b"encoded output remount delete").unwrap();
        let mut src_fp = capture_file_identity(Path::new(&remount.source_path)).unwrap();
        let mut out_fp = capture_file_identity(&dst1).unwrap();
        drift_device_inode_and_mtime(&mut src_fp, "993001", "773001");
        drift_device_inode_and_mtime(&mut out_fp, "993002", "773002");
        remount.source_fingerprint = Some(src_fp);
        remount.output_fingerprint = Some(out_fp);
        remount.output_bytes = Some(std::fs::metadata(&dst1).unwrap().len());
        db.upsert_job(&remount).unwrap();

        delete_single_job_output_in_db(&db, &remount.id, false)
            .expect("drifted device/inode/mtime must pass delete output without review");
        assert!(Path::new(&remount.source_path).is_file());
        assert!(!dst1.exists());

        // 2. Real mismatch returns REPLACE_REVIEW token; wrong action token rejected; exact token overrides
        let mut changed = seed_job(&db, &dir, &q.id, "del_mismatch.mp4", JobStatus::Completed);
        let dst2 = PathBuf::from(&changed.destination_path);
        std::fs::write(&dst2, b"original encoded output delete").unwrap();
        changed.source_fingerprint =
            Some(capture_file_identity_with_blake3(Path::new(&changed.source_path)).unwrap());
        changed.output_fingerprint = Some(capture_file_identity_with_blake3(&dst2).unwrap());
        changed.output_bytes = Some(std::fs::metadata(&dst2).unwrap().len());
        db.upsert_job(&changed).unwrap();

        std::fs::write(&dst2, b"unrelated replacement file").unwrap();
        let err_trash = delete_single_job_output_in_db(&db, &changed.id, true)
            .expect_err("mutated output must require review token for trash");
        let tok_trash = parse_review_token(&err_trash).to_string();

        let err_perm =
            delete_single_job_output_in_db_with_review(&db, &changed.id, false, Some(&tok_trash))
                .expect_err("trash review token must not authorize permanent delete");
        let tok_perm = parse_review_token(&err_perm).to_string();
        assert_ne!(tok_trash, tok_perm);
        assert!(dst2.is_file());

        delete_single_job_output_in_db_with_review(&db, &changed.id, false, Some(&tok_perm))
            .expect("exact matching token should override mismatch and delete output");
        assert!(!dst2.exists());
        assert!(Path::new(&changed.source_path).is_file());

        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn update_pending_job_reuses_cached_probe_and_preserves_planning_error_stage() {
    let dir = temp_test_dir("cached_probe_planning_fix");
    let db = Database::open(&dir).unwrap();
    let sched = crate::scheduler::Scheduler::new(db.clone());
    // Ensure ffprobe is unavailable so the test proves no disk rescan/ffprobe call occurs.
    if let Ok(mut ts) = sched.tool_status.lock() {
        ts.capabilities = None;
    }
    let q = seed_queue(&db, &dir);

    let mut job = seed_job(&db, &dir, &q.id, "interlaced_422.mpg", JobStatus::NeedsAttention);
    job.recipe.crf = 18;
    job.recipe.effort = "slower".to_string();
    job.error_stage = Some("planning".to_string());
    if let Some(ref mut probe) = job.probe {
        probe.streams[0].field_order = Some("bt".to_string());
        probe.streams[0].pix_fmt = Some("yuv422p".to_string());
        probe.streams[0].bit_depth = Some(8);
    }
    let initial_plan = crate::planner::build_track_plan(
        Path::new(&job.source_path),
        job.probe.as_ref().unwrap(),
        &job.recipe,
        &job.compat_overrides,
    );
    assert!(!initial_plan.is_ready);
    job.error_message = initial_plan.issues.first().map(|i| i.summary.clone());
    job.plan = Some(initial_plan);
    db.upsert_job(&job).unwrap();

    // 1. Apply only deinterlace override: must rebuild plan from cache, keep NeedsAttention + error_stage="planning"
    let after_deint = update_pending_job_in_scheduler(
        &sched,
        &job.id,
        PendingJobPatch {
            compat_overrides: Some(CompatOverrides {
                allow_deinterlace: true,
                ..Default::default()
            }),
            recipe: None,
            destination_path: None,
        },
    )
    .expect("override should succeed using cached probe without ffprobe");
    assert_eq!(after_deint.status, JobStatus::NeedsAttention);
    assert_eq!(after_deint.error_stage.as_deref(), Some("planning"));
    assert!(after_deint
        .error_message
        .as_deref()
        .unwrap_or("")
        .contains("Unsupported pixel format 'yuv422p'"));
    assert_eq!(after_deint.recipe.crf, 18);
    assert_eq!(after_deint.recipe.effort, "slower");

    // 2. Apply both deinterlace and pix_fmt conversion: becomes Listed, clears error_stage & error_message
    let after_both = update_pending_job_in_scheduler(
        &sched,
        &job.id,
        PendingJobPatch {
            compat_overrides: Some(CompatOverrides {
                allow_deinterlace: true,
                allow_pix_fmt_convert: true,
                ..Default::default()
            }),
            recipe: None,
            destination_path: None,
        },
    )
    .expect("second override should succeed using cached probe without ffprobe");
    assert_eq!(after_both.status, JobStatus::Listed);
    assert!(after_both.error_stage.is_none());
    assert!(after_both.error_message.is_none());
    assert!(after_both.plan.as_ref().is_some_and(|p| p.is_ready));
    assert_eq!(after_both.recipe.crf, 18);
    assert_eq!(after_both.recipe.effort, "slower");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn replace_original_matching_local_quick_fingerprints_do_not_add_a_second_prompt() {
    let dir = temp_test_dir("replace_quick_local_ordinary_confirmation");
    let db = Database::open(&dir).unwrap();
    let queue = seed_queue(&db, &dir);
    let mut job = seed_job(&db, &dir, &queue.id, "ordinary.mkv", JobStatus::Completed);
    let source = PathBuf::from(&job.source_path);
    let output = dir.join("ordinary-encoded.mkv");
    let old = vec![41; 8*1024*1024];
    let encoded = vec![57; 8*1024*1024];
    std::fs::write(&source, &old).unwrap();
    std::fs::write(&output, &encoded).unwrap();
    job.destination_path = output.to_string_lossy().into_owned();
    job.input_bytes = old.len() as u64;
    job.output_bytes = Some(encoded.len() as u64);
    for (path, field) in [(&source, &mut job.source_fingerprint), (&output, &mut job.output_fingerprint)] {
        *field = Some(crate::platform::capture_file_identity_with_sampled_blake3(path, None, None).unwrap());
    }
    db.upsert_job(&job).unwrap();
    let local = [&source, &output].into_iter().all(|p|
        crate::platform::destination_capabilities(p).is_ok_and(|caps| caps.is_local));
    let result = replace_original_with_completed_output_in_db(&db, &job.id);
    if local {
        result.expect("the explicit local permanent-disposition request needs no duplicate confirmation");
        assert_eq!(std::fs::read(&source).unwrap(), encoded);
    } else {
        let message = result.expect_err("unknown/remote filesystem must be reviewed");
        assert!(message.contains("Only samples of the original"), "{message}");
        assert_eq!(std::fs::read(&source).unwrap(), old);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn replace_original_bounds_original_read_and_never_rehashes_selected_output() {
    use super::file_ops::replace_original_with_progress;
    use super::removal_progress::{OutputRemovalProgress, RemovalTracker};
    use std::sync::Mutex;
    use std::time::Instant;
    let dir = temp_test_dir("replace_paired_original");
    let db = Database::open(&dir).unwrap();
    let queue = seed_queue(&db, &dir);
    let src_len = 32 * 1024 * 1024;
    let out_len = 32 * 1024 * 1024;
    for paired in [false, true] {
        let suffix = if paired { "quick" } else { "legacy" };
        let mut job = seed_job(&db, &dir, &queue.id, &format!("{suffix}.mkv"), JobStatus::Completed);
        let src = PathBuf::from(&job.source_path);
        let out = dir.join(format!("{suffix}-encoded.mkv"));
        let original = vec![37; src_len];
        let encoded = vec![61; out_len];
        std::fs::write(&src, &original).unwrap();
        std::fs::write(&out, &encoded).unwrap();
        let output = crate::platform::common::capture_paired_file_identity(&out).unwrap();
        let mut saved = crate::platform::common::capture_paired_file_identity(&src).unwrap();
        assert_eq!(saved.full_blake3, capture_file_identity_with_blake3(&src).unwrap().full_blake3);
        assert_eq!(saved.sampled_blake3, crate::platform::capture_file_identity_with_sampled_blake3(&src,None,None).unwrap().sampled_blake3);
        if !paired { saved.sampled_blake3 = None; }
        job.source_fingerprint = Some(saved);
        job.output_fingerprint = Some(output.clone());
        job.output_bytes = Some(out_len as u64);
        job.input_bytes = src_len as u64;
        job.destination_path = out.to_string_lossy().into_owned();
        db.upsert_job(&job).unwrap();
        if paired {
            use std::io::{Seek, SeekFrom, Write};
            let original_mtime = std::fs::metadata(&src).unwrap().modified().unwrap();
            let mut file = std::fs::OpenOptions::new().write(true).open(&src).unwrap();
            file.seek(SeekFrom::Start((src_len / 2) as u64)).unwrap();
            file.write_all(&[38]).unwrap();
            file.set_times(std::fs::FileTimes::new().set_modified(original_mtime)).unwrap();
            let e = replace_original_with_progress(&db,&job.id,None,true,true,None,None,None)
                .expect_err("changed middle sample must require a source review");
            assert!(e.contains("Original source changed"), "{e}");
            assert_eq!(std::fs::read(&out).unwrap(), encoded);
            assert_eq!(std::fs::metadata(&src).unwrap().len(), src_len as u64);
            file.seek(SeekFrom::Start((src_len / 2) as u64)).unwrap();
            file.write_all(&[37]).unwrap();
            file.set_times(std::fs::FileTimes::new().set_modified(original_mtime)).unwrap();
        }
        if paired {
            // After a new occupant replaces the old encode, the user still
            // selects the current output. A stale share choice cannot authorize it.
            let parked = dir.join("temporarily-parked.mkv");
            std::fs::rename(&out, &parked).unwrap();
            std::fs::copy(&parked, &out).unwrap();
            let scope = crate::models::ReplaceBackupRequest {
                key: "synthetic-no-longer-mounted-share".into(),
                larger: false,
                remember: true,
                permanent_confirmation: None,
            };
            let refused = replace_original_with_progress(
                &db, &job.id, None, false, true, None, None, Some(&scope),
            ).expect_err("unverified mount identity must not apply even a backup preference");
            assert!(refused.contains("share, file size, or saved backup choice changed"), "{refused}");
            assert_eq!(std::fs::read(&src).unwrap(), original);
            assert_eq!(std::fs::read(&out).unwrap(), encoded);
        }
        let approval = (!paired).then(|| {
            let pending = replace_original_with_progress(&db, &job.id, None, false, true, None, None, None)
                .expect_err("a legacy full-only original has no usable saved sample");
            assert!(pending.contains("no comparable sample"), "{pending}");
            parse_review_token(&pending).to_owned()
        });
        let events = Mutex::new(Vec::new());
        let send = |p: &OutputRemovalProgress| events.lock().unwrap().push((p.clone(), Instant::now()));
        let tracker = RemovalTracker::new(1,&send);
        tracker.begin_item(1);
        let start=Instant::now();
        let result = replace_original_with_progress(&db,&job.id,None,false,true,approval.as_deref(),Some(&tracker),None).unwrap();
        let elapsed=start.elapsed();
        let events = events.into_inner().unwrap();
        let (_, source_start) = events.iter().find(|(p,_)| p.status == "Quick-checking original…").unwrap();
        let (src_event, output_start) = events.iter().find(|(p,_)| p.status == "Locating encoded output…").unwrap();
        let (out_event, after_hash) = events.iter().find(|(p,_)| p.status == "Checking other jobs and destination…").unwrap();
        let (staged_event, _) = events.iter().find(|(p,_)| p.status == "Refreshing media information…").unwrap();
        assert_eq!(src_event.bytes_read, 6*1024*1024);
        assert_eq!(out_event.bytes_read, src_event.bytes_read);
        assert_eq!(staged_event.bytes_read, out_event.bytes_read);
        assert!(result.source_fingerprint.as_ref().unwrap().full_blake3.is_none());
        assert!(result.source_fingerprint.unwrap().sampled_blake3.is_none());
        assert_eq!(std::fs::read(&src).unwrap(), encoded);
        let replay = replace_original_with_progress(&db, &job.id, None, false, true, None, None, None)
            .expect_err("the same job already replaced the original and must not hash again");
        assert!(replay.contains("already replaced"), "{replay}");
        assert!(std::fs::read_dir(&dir).unwrap().filter_map(Result::ok)
            .any(|entry| entry.file_name().to_string_lossy().contains(".orig")
                && std::fs::read(entry.path()).is_ok_and(|bytes| bytes == original)));
        eprintln!("{suffix}: src {:?}, output {:?}, total {:?}", *output_start-*source_start,*after_hash-*output_start,elapsed);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
