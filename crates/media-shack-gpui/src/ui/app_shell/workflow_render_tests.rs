//! Exercise the real GPUI controls, scheduler, SQLite and FFmpeg as a single
//! workflow. The native OS picker is the only input seam: import is handed a
//! generated path, exactly like the picker's completion callback.
use super::{Backend, MediaShackApp, TabType};
use crate::models::{CleanupPolicy, ContainerFormat, JobStatus, VideoCodec};
use gpui_kit::{component::Root, px, size, AppContext, Modifiers, TestAppContext, TestDispatcher};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

fn check_encode(ffmpeg: &Path, ffprobe: &Path, output: &Path) {
    let probe = Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-count_frames",
            "-show_streams",
            "-of",
            "json",
        ])
        .arg(output)
        .output()
        .unwrap();
    assert!(
        probe.status.success(),
        "{}",
        String::from_utf8_lossy(&probe.stderr)
    );
    let info: serde_json::Value = serde_json::from_slice(&probe.stdout).unwrap();
    let streams = info["streams"].as_array().unwrap();
    let video = streams.iter().find(|s| s["codec_type"] == "video").unwrap();
    assert_eq!(video["codec_name"], "hevc");
    assert_eq!(video["nb_read_frames"], "40");
    let audio = streams.iter().find(|s| s["codec_type"] == "audio").unwrap();
    assert_eq!(audio["codec_name"], "aac");
    let decode = Command::new(ffmpeg)
        .args(["-v", "error", "-xerror", "-nostdin", "-i"])
        .arg(output)
        .args([
            "-map",
            "0:v:0",
            "-vf",
            "scale=1:1",
            "-pix_fmt",
            "rgb24",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .output()
        .unwrap();
    assert!(
        decode.status.success(),
        "{}",
        String::from_utf8_lossy(&decode.stderr)
    );
    assert_eq!(decode.stdout.len(), 40 * 3);
    let last = &decode.stdout[decode.stdout.len() - 3..];
    assert!(
        last[0] > 210 && last[1] < 55 && last[2] < 55,
        "wrong ending: {last:?}"
    );
    eprintln!("verified HEVC + AAC, all 40 pictures decode and the red ending is present");
}

#[test]
#[ignore = "isolated FFmpeg/GPUI system test; run alone: cargo test -p media-shack-gpui --features queue-benchmark native_real_encode -- --ignored --nocapture --test-threads=1"]
fn native_real_encode_review_inspect_and_requeue() {
    let _guard = crate::ui::theme::PALETTE_TEST_LOCK.lock().unwrap();
    let dir = std::env::temp_dir().join(format!("media-shack-workflow-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    // macOS resolves temporary paths through /private; compare canonical roots.
    let dir = dir.canonicalize().unwrap();
    let input_dir = dir.join("input");
    let output_dir = dir.join("encoded");
    let app_dir = dir.join("state");
    for path in [&input_dir, &output_dir, &app_dir] {
        std::fs::create_dir(path).unwrap();
    }
    let (ffmpeg, ffprobe) = media_shack_core::tools::find_tool_pair(None, None, None).unwrap();
    let source = input_dir.join("Synthetic A 样本.mp4");
    let output = Command::new(&ffmpeg)
        .args([
            "-v",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x192:rate=20:duration=2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=880:sample_rate=48000:duration=2",
            "-vf",
            "drawbox=x=0:y=0:w=iw:h=ih:color=red:t=fill:enable='gte(t,1.5)'",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
        ])
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let source_bytes = std::fs::read(&source).unwrap();
    let lock = crate::platform::acquire_instance_lock(&app_dir).unwrap();
    let backend = Backend::start_with_lock(app_dir, lock).unwrap();
    backend
        .locate_ffmpeg_tools(ffmpeg.to_str(), ffprobe.to_str(), None)
        .unwrap();
    let mut q = backend
        .create_queue_tab(Some("Workflow".into()), Some(TabType::Encode))
        .unwrap();
    q.destination_root = Some(output_dir.to_string_lossy().into_owned());
    q.cleanup_policy = CleanupPolicy::KeepOriginals;
    q.min_savings_enabled = false;
    q.keep_awake = false;
    q.recipe.codec = VideoCodec::Hevc;
    q.recipe.container = ContainerFormat::Mkv;
    q.recipe.effort = "fast".into();
    q.recipe.ten_bit = false;
    q.recipe.crf = 26;
    q.full_decode_verify = true;
    backend.scheduler.db.upsert_queue(&q).unwrap();
    let mut alt = q.recipe.clone();
    alt.crf = 30;
    let preset = backend.save_named_preset("Second run", &alt).unwrap();

    let mut context = TestAppContext::build(TestDispatcher::new(0), None);
    context.update(|cx| {
        gpui_kit::init(cx);
        crate::ui::theme::apply_warm_charcoal_theme(cx);
    });
    let mut mounted = None;
    let (_, cx) = context.add_window_view(|window, cx| {
        let view = cx.new(|cx| MediaShackApp::new(backend.clone(), window, cx));
        mounted = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = mounted.unwrap();
    cx.simulate_resize(size(px(1520.), px(940.)));
    let draw = |cx: &mut gpui_kit::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    let click = |cx: &mut gpui_kit::VisualTestContext, key: &'static str| {
        let bounds = cx
            .debug_bounds(key)
            .unwrap_or_else(|| panic!("missing control {key}"));
        cx.simulate_click(bounds.center(), Modifiers::default());
        draw(cx);
    };
    let tick = |cx: &mut gpui_kit::VisualTestContext| {
        cx.executor().advance_clock(Duration::from_millis(160));
        draw(cx);
    };
    draw(cx);
    view.update(cx, |app, cx| {
        app.start_real_import(
            q.id.clone(),
            vec![source.clone()],
            "Synthetic".into(),
            false,
            cx,
        )
    });
    draw(cx);
    let jobs = || backend.scheduler.db.list_jobs_for_queue(&q.id).unwrap();
    let wait = |cx: &mut gpui_kit::VisualTestContext, total: usize, completed: bool| {
        let start = Instant::now();
        loop {
            tick(cx);
            let rows = jobs();
            let healthy = if completed {
                rows.iter().all(|j| j.status == JobStatus::Completed)
            } else {
                rows.iter()
                    .all(|j| j.status == JobStatus::Listed && j.probe.is_some())
            };
            if rows.len() == total && healthy {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(45)
                    && rows.iter().all(|j| !matches!(
                        j.status,
                        JobStatus::Failed | JobStatus::NeedsAttention
                    )),
                "unexpected rows: {:?}; UI: {:?}",
                rows.iter()
                    .map(|j| (&j.status, &j.status_reason, &j.error_message))
                    .collect::<Vec<_>>(),
                view.update(cx, |app, _| app.status_message.clone())
            );
            std::thread::sleep(Duration::from_millis(80));
        }
        tick(cx);
    };
    wait(cx, 1, false);
    let listed = jobs().remove(0);
    eprintln!("imported and probed a synthetic input through the picker completion handler");
    let check: &'static str = Box::leak(format!("chk-{}", listed.id).into_boxed_str());
    click(cx, check);
    assert!(view.update(cx, |app, _| app.selected_ids.contains(&listed.id)));
    click(cx, "btn-start-queue");
    wait(cx, 1, true);
    let done = jobs().remove(0);
    assert_eq!(done.recipe.crf, 26);
    assert!(done.full_decode_verified);
    let first = Path::new(&done.destination_path);
    assert!(first.starts_with(&dir));
    let first_bytes = std::fs::read(first).unwrap();
    check_encode(&ffmpeg, &ffprobe, first);
    click(cx, "btn-strip-queue");
    tick(cx);
    click(cx, "btn-strip-review");
    tick(cx);
    view.update(cx, |app, _| {
        assert!(app.transcode.batch_resolve_open);
        assert!(app.transcode.batch_resolve_error.is_none());
        assert!(app
            .transcode
            .batch_resolve_candidates
            .iter()
            .any(|c| c.job_id == done.id));
    });
    click(cx, "br-close");
    assert!(!view.update(cx, |app, _| app.transcode.batch_resolve_open));
    let recipe: &'static str = Box::leak(format!("recipe-for-{}", done.id).into_boxed_str());
    click(cx, recipe);
    assert_eq!(
        view.update(cx, |app, _| app.transcode.job_edit_id.clone())
            .as_deref(),
        Some(done.id.as_str())
    );
    let chip: &'static str = Box::leak(format!("je-preset-{}", preset.id).into_boxed_str());
    click(cx, chip);
    assert_eq!(
        view.update(cx, |app, _| app.transcode.job_edit_recipe.crf),
        30
    );
    click(cx, "je-requeue");
    eprintln!(
        "opened Review, inspected the exact completed job, chose Second run and clicked Re-queue"
    );
    wait(cx, 2, true);
    let second = jobs().into_iter().find(|j| j.id != done.id).unwrap();
    assert_ne!(second.destination_path, done.destination_path);
    assert_eq!(second.recipe.crf, 30);
    assert!(second.full_decode_verified);
    let second_path = Path::new(&second.destination_path);
    assert!(second_path.starts_with(&dir));
    check_encode(&ffmpeg, &ffprobe, second_path);
    assert_eq!(std::fs::read(first).unwrap(), first_bytes);
    assert_eq!(std::fs::read(&source).unwrap(), source_bytes);
    assert_eq!(backend.get_job(&done.id).unwrap().unwrap().recipe.crf, 26);
    eprintln!("original and first output unchanged; re-queue produced an independently verified second output");
    // Render all populated resource modes against the same disposable real
    // queue. These are navigation checks, not authorizations for other jobs.
    for (key, mode) in [
        ("mode-Explore", TabType::Explore),
        ("mode-Playground", TabType::Playground),
        ("mode-Edit", TabType::Edit),
        ("mode-Organize", TabType::Organize),
        ("mode-Repair", TabType::Repair),
        ("mode-Transcode", TabType::Encode),
    ] {
        click(cx, key);
        tick(cx);
        view.update(cx, |app, _| {
            assert_eq!(app.active_queue_id(), q.id);
            assert_eq!(app.active_tab().unwrap().tab_type, mode);
        });
        assert_eq!(jobs().len(), 2);
        eprintln!("mounted {key} on the same queue");
    }
    assert_eq!(std::fs::read(&source).unwrap(), source_bytes);
    drop(context);
    // This ignored test runs as a dedicated process because the application
    // scheduler owns background threads until process exit.
    drop(backend);
    let _ = std::fs::remove_dir_all(dir);
}
