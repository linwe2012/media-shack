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
    run_workflow(false);
}

#[test]
#[ignore = "isolated FFmpeg/GPUI system test; run alone: cargo test -p media-shack-gpui --features queue-benchmark native_real_playground -- --ignored --nocapture --test-threads=1"]
fn native_real_playground_forward_pick_sweep_and_compare() {
    run_workflow(true);
}

fn run_workflow(playground: bool) {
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
    let mut inputs = vec![source.clone()];
    if playground {
        for (name, color) in [("B", "green"), ("C", "blue")] {
            let file = input_dir.join(format!("Synthetic {name}.mp4"));
            let status = Command::new(&ffmpeg)
                .args(["-v", "error", "-nostdin", "-f", "lavfi", "-i"])
                .arg(format!("color={color}:size=320x192:rate=20:duration=2"))
                .args(["-c:v", "libx264", "-pix_fmt", "yuv420p"])
                .arg(&file)
                .status()
                .unwrap();
            assert!(status.success());
            inputs.push(file);
        }
    }
    let originals: Vec<_> = inputs
        .iter()
        .map(|path| std::fs::read(path).unwrap())
        .collect();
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
    if playground {
        alt.max_height = Some(720);
        alt.aq_mode = Some(3);
    }
    let preset = backend.save_named_preset("Second run", &alt).unwrap();

    if playground {
        let mut policy = backend.tasks_get_policy().unwrap();
        policy.previews_enabled = false;
        backend.tasks_save_policy(policy).unwrap();
    }
    let mut context = TestAppContext::build(TestDispatcher::new(0), None);
    context.update(|cx| {
        gpui_kit::init(cx);
        // Exercise the same mounted controls with the two system preferences.
        cx.set_reduce_motion(playground);
        crate::ui::theme::apply_warm_charcoal_theme(cx);
        assert_eq!(cx.reduce_motion(), playground);
        assert!(crate::ui::typography::available(cx));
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
        app.start_real_import(q.id.clone(), inputs.clone(), "Synthetic".into(), false, cx)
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
    if playground {
        use media_shack_core::playground::{
            PlaygroundAxisKind, PlaygroundRunMode, PlaygroundVariantStatus,
        };
        wait(cx, 3, false);
        let initial_tab_count = view.update(cx, |app, _| app.meta.as_ref().unwrap().queues.len());
        let rows = backend.load_tab_rows(&q.id).unwrap();
        let sources: Vec<_> = rows.iter().map(|r| r.source_path.clone()).collect();
        let key = |id: String| -> &'static str { Box::leak(id.into_boxed_str()) };
        // A disabled background policy still hydrates the visible cached row.
        // The selected row can decode; the untouched third row must stay cold.
        backend
            .warm_poster_for_source_result(&sources[0], rows[0].duration_secs)
            .unwrap();
        view.update(cx, |app, cx| {
            assert!(!app.settings.bg_task_policy.previews_enabled);
            app.transcode.show_preview_col = true;
            app.settings.ui_settings.show_inline_preview = true;
            app.preview.poster_cache_paths.clear();
            app.schedule_posters_for_filtered_range(0..3, cx);
        });
        tick(cx);
        tick(cx);
        view.update(cx, |app, _| {
            assert!(app.preview.poster_cache_paths.contains_key(&sources[0]));
            assert!(!app.preview.poster_cache_paths.contains_key(&sources[2]));
        });
        assert!(backend.cached_poster_path(&sources[1]).is_none());
        assert!(backend.cached_poster_path(&sources[2]).is_none());
        click(cx, key(format!("vrow-{}", rows[1].id)));
        tick(cx);
        tick(cx);
        assert!(backend.cached_poster_path(&sources[1]).is_some());
        assert!(backend.cached_poster_path(&sources[2]).is_none());
        eprintln!("PASS: background previews off; cache hit displayed, click decoded one row, untouched row not generated");
        let check = key(format!("chk-{}", rows[1].id));
        click(cx, check);
        click(cx, "btn-forward-tab");
        assert!(cx.debug_bounds("forward-modal").is_some());
        click(cx, "fwd-Open in Transcode");
        tick(cx);
        view.update(cx, |app, _| {
            assert_eq!(app.active_queue_id(), q.id);
            assert_eq!(app.active_tab().unwrap().tab_type, TabType::Encode);
            assert_eq!(app.meta.as_ref().unwrap().queues.len(), initial_tab_count);
            assert_eq!(app.selected_ids.len(), 1);
            assert_eq!(app.selected_job_id.as_deref(), Some(rows[1].id.as_str()));
            assert!(app.selected_ids.contains(&rows[1].id));
            assert!(!app.transcode.queue_view_active);
        });
        assert_eq!(backend.load_tab_rows(&q.id).unwrap().len(), rows.len());
        click(cx, "btn-forward-tab");
        click(cx, "fwd-Open in Playground");
        tick(cx);
        view.update(cx, |app, _| {
            assert_eq!(app.active_tab().unwrap().tab_type, TabType::Playground);
            assert_eq!(app.meta.as_ref().unwrap().queues.len(), initial_tab_count);
            assert_eq!(app.active_queue_id(), q.id);
            assert_eq!(app.playground_ui.source_path, sources[1]);
            assert_eq!(app.playground_ui.source_paths, [sources[1].clone()]);
            assert!(!app.playground_ui.picker_open);
        });
        eprintln!("PASS: toolbar Forward modal activated the checked source, same queue, no second picker");
        click(cx, "pg-pick-list-btn");
        assert!(cx.debug_bounds("pg-picker-modal").is_some());
        assert!(cx.debug_bounds("pg-picker-card-2").is_some());
        click(cx, "pg-picker-card-0");
        click(cx, "pg-picker-confirm");
        tick(cx);
        let working = vec![sources[1].clone(), sources[0].clone()];
        view.update(cx, |app, _| {
            assert_eq!(app.playground_ui.source_paths, working);
            assert_eq!(app.playground_ui.source_path, sources[0]);
            assert_eq!(app.playground_ui.run_mode, PlaygroundRunMode::Presets);
        });
        cx.simulate_resize(size(px(1760.), px(1460.)));
        draw(cx);
        click(cx, "pg-mode-matrix");
        click(cx, key(format!("pg-base-named-{}", preset.id)));
        click(cx, "pg-setting-hevc-Crf-Parameterized");
        for n in [18, 22, 26, 30] {
            click(cx, key(format!("pg-setting-hevc-Crf-value-{n}")));
        }
        click(cx, "pg-run-all-clips");
        assert!(backend.playground_get_session().is_none(), "an empty CRF sweep must not run");
        for n in [18, 22, 26] {
            click(cx, key(format!("pg-setting-hevc-Crf-value-{n}")));
        }
        click(cx, "pg-setting-hevc-TenBit-Parameterized");
        click(cx, "pg-setting-hevc-Effort-Parameterized");
        click(cx, "pg-setting-hevc-Effort-value-medium");
        click(cx, "pg-setting-hevc-Effort-value-slow");
        click(cx, "pg-setting-hevc-Effort-Fixed");
        click(cx, "pg-setting-hevc-Effort-Parameterized");
        view.update(cx, |app, _| {
            let pg = &app.playground_ui;
            assert_eq!(pg.base_recipe.max_height, Some(720));
            assert_eq!(pg.base_recipe.aq_mode, Some(3));
            let matrices = pg.codec_matrices();
            assert_eq!(matrices[0].axes.len(), 3);
            assert_eq!(matrices[0].axes[0].values, ["18", "22", "26"]);
            assert_eq!(matrices[0].axes[1].kind, PlaygroundAxisKind::Effort);
            assert_eq!(matrices[0].axes[1].values, ["fast"]);
        });
        eprintln!("PASS: preset base, empty parameter blocked, fixed/sweep restored, three settings parameterized by GPUI controls");
        cx.simulate_resize(size(px(820.), px(520.)));
        draw(cx);
        for id in ["pg-mode-matrix", "pg-run-all-clips", "pg-start-run"] {
            let bounds = cx.debug_bounds(id).unwrap();
            eprintln!("{id} at 820 x 520: {bounds:?}");
            assert!(bounds.left() >= px(0.) && bounds.right() <= px(820.));
            assert!(bounds.top() >= px(0.) && bounds.bottom() <= px(520.));
        }
        cx.simulate_resize(size(px(1760.), px(1460.)));
        draw(cx);
        let before = cx.debug_bounds("pg-start-run").unwrap();
        click(cx, "pg-run-all-clips");
        assert_eq!(cx.debug_bounds("pg-start-run").unwrap(), before, "Run must keep its position while busy");
        assert!(cx.debug_bounds("pg-stop-run").is_some());
        // Change the controls *and* the displayed clip while the first job is running.
        click(cx, "pg-setting-hevc-Crf-value-18");
        click(cx, "pg-clip-sel-1");
        let await_count = |cx: &mut gpui_kit::VisualTestContext, count, codec, clips: &[String]| {
            let start = Instant::now();
            loop {
                tick(cx);
                let result = view.update(cx, |app, _| {
                    let sessions = &app.playground_ui.sessions_by_source;
                    for session in sessions.values() {
                        assert!(session.error.is_none(), "{:?}", session.error);
                        for v in &session.variants {
                            assert_ne!(v.status, PlaygroundVariantStatus::Failed, "{:?}", v.error);
                        }
                    }
                    clips.iter().all(|path| {
                        sessions.get(path).is_some_and(|s| {
                            !s.running
                                && s.variants.len() == count
                                && s.variants.iter().all(|v| {
                                    v.status == PlaygroundVariantStatus::Ready
                                        && v.recipe.codec == codec
                                })
                        })
                    })
                });
                if result {
                    break;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(120),
                    "batch timeout: {:?}; {:?}",
                    backend.playground_get_session(),
                    view.update(cx, |app, _| app.status_message.clone())
                );
                std::thread::sleep(Duration::from_millis(60));
            }
        };
        await_count(cx, 6, VideoCodec::Hevc, &working);
        let verify_video = |path: &str, codec: &str| {
            assert!(
                Path::new(path).starts_with(&dir),
                "unexpected cache root: {path}"
            );
            let probe = Command::new(&ffprobe)
                .args([
                    "-v",
                    "error",
                    "-count_frames",
                    "-select_streams",
                    "v:0",
                    "-show_entries",
                    "stream=codec_name,nb_read_frames",
                    "-of",
                    "json",
                ])
                .arg(path)
                .output()
                .unwrap();
            let info: serde_json::Value = serde_json::from_slice(&probe.stdout).unwrap();
            assert_eq!(info["streams"][0]["codec_name"], codec);
            assert_eq!(info["streams"][0]["nb_read_frames"], "40");
        };
        let compared = view.update(cx, |app, _| {
            assert_eq!(app.playground_ui.source_path, sources[0]);
            app.playground_ui.sessions_by_source.clone()
        });
        for clip in &working {
            let session = &compared[clip];
            assert_eq!(session.source_path, *clip);
            assert_eq!(
                session
                    .variants
                    .iter()
                    .map(|v| v.recipe.crf)
                    .collect::<Vec<_>>(),
                [18, 18, 22, 22, 26, 26]
            );
            for variant in &session.variants {
                assert_eq!(variant.recipe.max_height, Some(720));
                assert_eq!(variant.recipe.container, ContainerFormat::Mkv);
                assert_eq!(variant.recipe.effort, "fast");
                assert_eq!(variant.recipe.aq_mode, Some(3));
                verify_video(variant.output_path.as_deref().unwrap(), "hevc");
            }
        }
        eprintln!("PASS: 12 real HEVC files, each 40 decoded frames, two independently grouped results, same saved unswept settings despite edits");
        click(cx, "mode-Transcode");
        tick(cx);
        click(cx, "btn-forward-tab");
        click(cx, "fwd-Open in Playground");
        tick(cx);
        view.update(cx, |app, _| {
            assert_eq!(app.playground_ui.source_path, sources[1]);
            assert_eq!(app.playground_ui.source_paths, working);
            assert_eq!(
                app.playground_ui.session.as_ref().unwrap().session_id,
                compared[&sources[1]].session_id
            );
        });
        click(cx, "mode-Transcode");
        tick(cx);
        click(cx, check);
        click(cx, key(format!("chk-{}", rows[2].id)));
        click(cx, "btn-forward-tab");
        click(cx, "fwd-Open in Playground");
        tick(cx);
        view.update(cx, |app, _| {
            assert_eq!(app.playground_ui.source_path, sources[2]);
            assert_eq!(app.playground_ui.source_paths.len(), 3);
            assert!(app.playground_ui.session.is_none());
        });
        eprintln!("PASS: forwarding a previous or new video preserved the explicit working set and activated the exact source");
        click(cx, "pg-codec-av1");
        click(cx, "pg-setting-av1-Effort-value-8");
        click(cx, "pg-setting-av1-FilmGrain-Parameterized");
        click(cx, "pg-setting-av1-FilmGrain-value-0");
        click(cx, "pg-setting-av1-FilmGrain-value-4");
        view.update(cx, |app, _| {
            let matrices = app.playground_ui.codec_matrices();
            assert_eq!(matrices[0].axes[0].kind, PlaygroundAxisKind::FilmGrain);
            assert_eq!(matrices[0].axes[0].values, ["8"]);
            assert_eq!(matrices[0].fixed[0].value, "8");
        });
        click(cx, "pg-start-run");
        await_count(cx, 1, VideoCodec::Av1, &sources[2..3]);
        let session = backend.playground_get_session().unwrap();
        verify_video(session.variants[0].output_path.as_deref().unwrap(), "av1");
        assert_eq!(session.variants[0].recipe.film_grain, Some(8));
        assert_eq!(session.variants[0].recipe.max_height, Some(720));
        eprintln!("PASS: AV1 Film Grain, actual SVT-AV1 output decoded 40 frames");
        click(cx, "pg-run-all-clips");
        click(cx, "pg-stop-run");
        for _ in 0..80 {
            tick(cx);
            if backend.playground_get_session().is_some_and(|s| s.canceled && !s.running) {
                break;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        tick(cx);
        assert!(cx.debug_bounds("pg-run-all-clips").is_some());
        let stopped = backend.playground_get_session().unwrap();
        assert_eq!(stopped.source_path, sources[1]);
        assert!(stopped.canceled);
        for (path, expected) in inputs.iter().zip(&originals) {
            assert_eq!(std::fs::read(path).unwrap(), *expected);
        }
        assert_eq!(jobs().len(), 3);
        eprintln!("PASS: Stop cancels the active clip, no later clip launched; original bytes and queue unchanged");
        drop(context);
        drop(backend);
        let _ = std::fs::remove_dir_all(dir);
        return;
    }

    wait(cx, 1, false);
    let listed = jobs().remove(0);
    eprintln!("imported and probed a synthetic input through the picker completion handler");
    let check: &'static str = Box::leak(format!("chk-{}", listed.id).into_boxed_str());
    click(cx, check);
    assert!(view.update(cx, |app, _| app.selected_ids.contains(&listed.id)));
    cx.simulate_resize(size(px(820.), px(520.)));
    tick(cx);
    let add = cx.debug_bounds("btn-add-to-queue").expect("Add to Queue at narrow size");
    let start = cx.debug_bounds("btn-start-queue").expect("Start at narrow size");
    assert!(add.origin.x >= px(0.0) && add.origin.x + add.size.width <= start.origin.x);
    assert!(start.origin.x + start.size.width <= px(820.0));

    cx.simulate_click(add.center(), Modifiers::default());
    // Do not pump the executor between clicks: both buttons share the
    // submission guard even before the disabled frame has painted.
    cx.simulate_click(start.center(), Modifiers::default());
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        tick(cx);
        if view.update(cx, |app, _| {
            !app.transcode.queue_launch_in_flight && app.filter.cached_ready_count == 1
        }) {
            break;
        }
        assert!(Instant::now() < deadline, "queue admission did not finish");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(cx.debug_bounds("btn-add-to-queue"), Some(add));
    assert_eq!(cx.debug_bounds("btn-start-queue"), Some(start));
    let staged = jobs();
    assert_eq!(staged.len(), 1);
    assert_eq!(staged[0].status, JobStatus::Ready);
    assert!(!backend.scheduler.db.get_queue(&q.id).unwrap().unwrap().is_running);
    assert!(!Path::new(&staged[0].destination_path).exists());
    click(cx, "btn-start-queue");
    wait(cx, 1, true);
    cx.simulate_resize(size(px(1520.), px(940.)));
    tick(cx);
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

#[test]
fn native_edit_workspace_drag_new_and_move_existing() {
    use gpui_kit::{point, MouseButton};
    let _guard = crate::ui::theme::PALETTE_TEST_LOCK.lock().unwrap();
    let dir = std::env::temp_dir().join(format!("media-shack-edit-gpui-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    let source = dir.join("Synthetic selected clip.mkv");
    let source_bytes = b"synthetic placeholder: this native drag test never decodes media";
    std::fs::write(&source, source_bytes).unwrap();
    let state = dir.join("state");
    std::fs::create_dir(&state).unwrap();
    let lock = crate::platform::acquire_instance_lock(&state).unwrap();
    let backend = Backend::start_with_lock(state, lock).unwrap();
    let db = &backend.scheduler.db;
    let transcode = db
        .list_queues()
        .unwrap()
        .into_iter()
        .find(|q| q.tab_type == TabType::Encode)
        .unwrap();
    let existing = backend
        .create_queue_tab(Some("Other Edit tab".into()), Some(TabType::Edit))
        .unwrap();
    let mut job = media_shack_core::app_service::build_mock_job(
        &transcode.id,
        "edit-native",
        0,
        "Synthetic selected clip.mkv",
        "h264",
        320,
        240,
        1.,
        1000,
        1000,
        JobStatus::Listed,
        &transcode.recipe,
        0,
    );
    job.source_path = source.to_string_lossy().into_owned();
    db.upsert_job(&job).unwrap();
    backend.service.select_queue_tab(&transcode.id).unwrap();
    let mut context = TestAppContext::build(TestDispatcher::new(0), None);
    context.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
        crate::ui::theme::apply_warm_charcoal_theme(cx);
    });
    let (_, cx) = context.add_window_view(|window, cx| {
        let view = cx.new(|cx| MediaShackApp::new(backend.clone(), window, cx));
        Root::new(view, window, cx)
    });
    cx.simulate_resize(size(px(1320.), px(800.)));
    let draw = |cx: &mut gpui_kit::VisualTestContext| {
        cx.executor().advance_clock(Duration::from_millis(180));
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    let wait = |cx: &mut gpui_kit::VisualTestContext, k: &'static str| {
        let start = Instant::now();
        loop {
            draw(cx);
            if let Some(b) = cx.debug_bounds(k) {
                break b.center();
            }
            assert!(
                start.elapsed() < Duration::from_secs(8),
                "No visible control: {k}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let drag =
        |cx: &mut gpui_kit::VisualTestContext, from: gpui_kit::Point<gpui_kit::Pixels>, to| {
            let mods = Modifiers::default();
            cx.simulate_mouse_move(from, None, mods);
            cx.simulate_mouse_down(from, MouseButton::Left, mods);
            cx.simulate_mouse_move(point(from.x + px(12.), from.y), MouseButton::Left, mods);
            cx.simulate_mouse_move(to, MouseButton::Left, mods);
            draw(cx);
            cx.simulate_mouse_up(to, MouseButton::Left, mods);
            draw(cx);
        };
    let row = wait(cx, Box::leak(format!("vrow-{}", job.id).into_boxed_str()));
    let rail = wait(cx, "mode-Edit");
    drag(cx, row, rail);
    let _ = wait(cx, "edit-add-clips");
    let new = db
        .list_queues()
        .unwrap()
        .into_iter()
        .find(|q| q.tab_type == TabType::Edit && q.id != existing.id)
        .unwrap();
    assert_eq!(
        backend.service.edit_workspace_clips(&new.id).unwrap(),
        vec![job.source_path.clone()]
    );
    assert_eq!(db.list_jobs_for_queue(&transcode.id).unwrap().len(), 1);
    let move_btn = wait(cx, Box::leak(format!("edit-move-{}", existing.id).into_boxed_str()));
    cx.simulate_click(move_btn, Modifiers::default());
    let start = Instant::now();
    while backend
        .service
        .edit_workspace_clips(&existing.id)
        .unwrap()
        .is_empty()
    {
        draw(cx);
        assert!(start.elapsed() < Duration::from_secs(8));
    }
    assert!(backend
        .service
        .edit_workspace_clips(&new.id)
        .unwrap()
        .is_empty());
    assert_eq!(
        backend.service.edit_workspace_clips(&existing.id).unwrap(),
        vec![job.source_path]
    );
    assert_eq!(std::fs::read(source).unwrap(), source_bytes);
    drop(context);
    drop(backend);
    std::fs::remove_dir_all(dir).unwrap();
}
