//! The release test job installs FFmpeg and ffprobe. Use a genuine encode,
//! not a seeded Completed row, for this critical file-replacement workflow.
use crate::models::{CleanupPolicy, EncodeRecipe, JobStatus, OutputMode};
use crate::planner::probe_file;
use crate::verify::run_full_decode_check;
use crate::AppService;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[test]
fn real_encode_and_manual_replace_survive_timestamp_drift_after_move() {
    run_workflow(true, None);
}

#[test]
fn real_encode_and_manual_replace_without_intervention() {
    run_workflow(false, None);
    // Also exercise a genuine cross-volume transfer when the caller provides
    // another writable scratch filesystem. Only write to our own new directory.
    if let Some(parent) = std::env::var_os("MEDIA_SHACK_TEST_SECOND_VOLUME") {
        let second = tempfile::tempdir_in(parent).unwrap();
        run_workflow(false, Some(second.path()));
    }
}

fn run_workflow(shift_clock: bool, second: Option<&Path>) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let service = AppService::new_for_test(root.join("data")).unwrap();
    let db = &service.scheduler.db;
    let (ffmpeg, ffprobe) = crate::tools::find_tool_pair(None, None, None)
        .expect("This workflow needs FFmpeg and ffprobe on PATH");
    let source = root.join("Test clip.mkv");
    let backup = root.join("Test clip.orig.mkv");
    let fixture = std::process::Command::new(&ffmpeg)
        .args([
            "-v",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=160x120:rate=12:duration=2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=2",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
        ])
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        fixture.status.success(),
        "{}",
        String::from_utf8_lossy(&fixture.stderr)
    );
    let original = fs::read(&source).unwrap();

    db.set_setting("ffmpeg_path", &ffmpeg.to_string_lossy())
        .unwrap();
    db.set_setting("ffprobe_path", &ffprobe.to_string_lossy())
        .unwrap();
    service.scheduler.refresh_tools(true);
    let mut queue = db.list_queues().unwrap().remove(0);
    queue.recipe = EncodeRecipe::archive_balanced_default();
    queue.recipe.ten_bit = false;
    queue.recipe.effort = "medium".into();
    queue.keep_awake = false;
    queue.min_savings_enabled = false;
    queue.full_decode_verify = true;
    queue.cleanup_policy = CleanupPolicy::KeepOriginals;
    queue.output_config.mode = OutputMode::TemplateFolder;
    queue.output_config.early_abort_enabled = false;
    queue.destination_root = Some(
        second
            .unwrap_or(&root)
            .join("encoded")
            .to_string_lossy()
            .into_owned(),
    );
    db.upsert_queue(&queue).unwrap();
    let added = service
        .import_real_paths_to_tab(&queue.id, std::slice::from_ref(&source))
        .unwrap();
    assert_eq!((added.added, added.probed), (1, 1));
    let listed = db.list_jobs_for_queue(&queue.id).unwrap().remove(0);
    let accepted = service
        .enqueue_jobs(&queue.id, std::slice::from_ref(&listed.id), None)
        .unwrap();
    assert!(
        accepted.started,
        "queue rejected clip: {:?}",
        accepted.skipped_errors
    );

    // Dispatch one real job synchronously so no background thread outlives the fixture.
    let (active, queued) = service
        .scheduler
        .pick_next_job(&mut 0)
        .expect("queued encode");
    let id = queued.id.clone();
    service.scheduler.execute_job(active, queued);
    let completed = db.get_job(&id).unwrap().unwrap();
    assert_eq!(
        completed.status,
        JobStatus::Completed,
        "{:?} {:?}",
        completed.status_reason,
        completed.error_message
    );
    assert!(completed.full_decode_verified);
    let output = Path::new(&completed.destination_path);
    let encoded = fs::read(output).unwrap();
    assert_ne!(encoded, original);
    assert_eq!(fs::read(&source).unwrap(), original);

    // Observe the NEW on-disk path, not a status label, so a simulated or
    // skipped move cannot pass. Change the clock and nothing in the video.
    let touched = AtomicBool::new(false);
    let before_source = crate::platform::capture_file_stat_identity(&source).unwrap();
    let before_output = crate::platform::capture_file_stat_identity(output).unwrap();
    assert_eq!(
        before_source.volume_id != before_output.volume_id,
        second.is_some()
    );
    let result = if !shift_clock {
        service.replace_original_with_completed_output_review(&id, false, true, None)
    } else {
        service.replace_original_with_verification(&id, false, true, None, |_| {
            if output.exists() || touched.load(Ordering::SeqCst) {
                return;
            }
            let Some(private) = fs::read_dir(&root)
                .unwrap()
                .flatten()
                .find(|e| e.file_name().to_string_lossy().starts_with(".ffq-new-"))
            else {
                return;
            };
            assert_eq!(fs::read(private.path()).unwrap(), encoded);
            let file = fs::File::options()
                .write(true)
                .open(private.path())
                .unwrap();
            let prior = file.metadata().unwrap().modified().unwrap();
            file.set_times(fs::FileTimes::new().set_modified(prior + Duration::from_secs(30)))
                .unwrap();
            assert_ne!(prior, file.metadata().unwrap().modified().unwrap());
            assert_eq!(fs::read(private.path()).unwrap(), encoded);
            touched.store(true, Ordering::SeqCst);
        })
    };
    assert_eq!(
        touched.load(Ordering::SeqCst),
        shift_clock,
        "unexpected staging intervention: {:?}",
        result.as_ref().err()
    );
    let replaced = result.expect("manual Replace should publish the selected output");
    assert_eq!(Path::new(&replaced.destination_path), source);
    assert_eq!(fs::read(&source).unwrap(), encoded);
    assert_eq!(fs::read(&backup).unwrap(), original);
    assert!(!output.exists());
    assert!(db.list_pending_publish_intents().unwrap().is_empty());
    for (path, codec) in [(&source, "hevc"), (&backup, "h264")] {
        let probe = probe_file(&ffprobe, path).unwrap();
        assert!(probe
            .streams
            .iter()
            .any(|s| s.codec_type == "video" && s.codec_name == codec));
        assert!(probe.streams.iter().any(|s| s.codec_type == "audio"));
        run_full_decode_check(&ffmpeg, path).unwrap();
    }
    // Reopen the actual SQLite database and run the same startup reconciliation.
    drop(service);
    let restarted = AppService::new_for_test(root.join("data")).unwrap();
    restarted.scheduler.reconcile_on_launch().unwrap();
    let persisted = restarted.scheduler.db.get_job(&id).unwrap().unwrap();
    assert_eq!(persisted.status, JobStatus::Completed);
    assert_eq!(fs::read(&source).unwrap(), encoded);
    assert_eq!(fs::read(&backup).unwrap(), original);
    eprintln!("Replace: {} → {}; modified clock = {shift_clock}; H.264/AAC {} bytes, HEVC/AAC {} bytes, both decoded and preserved after restart", before_output.volume_id, before_source.volume_id, original.len(), encoded.len());
    assert_eq!(persisted.source_path, replaced.destination_path);
    assert_eq!(persisted.output_mode, OutputMode::ReplaceOriginal);
    assert!(!fs::read_dir(&root)
        .unwrap()
        .flatten()
        .any(|e| e.file_name().to_string_lossy().starts_with(".ffq-")));
}
