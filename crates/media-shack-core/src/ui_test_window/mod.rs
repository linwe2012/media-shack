//! An opt-in, local QA window in the ordinary desktop process. A fresh
//! directory and uniquely titled window are the only inputs; no test server,
//! script interpreter, privileged commands, or path arguments.
use crate::{
    app_service::{AppUiSettings, CommitImportItem},
    cache::CachePreferences,
    models::{JobStatus, ReplaceBehavior, TabType},
    AppService,
};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use tempfile::TempDir;

pub const FLAG: &str = "--ui-test-window";
pub const TEST_ONLY: &str =
    "UI Test uses only synthetic clips. Open a normal window to use external files or updates.";
// The process cannot switch back to persistent storage, even during teardown.
static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();

pub fn data_dir() -> Option<&'static Path> {
    DATA_DIR.get().map(PathBuf::as_path)
}

pub fn is_active() -> bool {
    data_dir().is_some()
}

pub struct UiTestWindow {
    _root: TempDir,
    pub title: String,
}

impl UiTestWindow {
    /// Call once, before looking up any ordinary data directory or window.
    /// Unknown options paired with the flag must fail, not silently fall back
    /// to the live library. No flag leaves ordinary launches untouched.
    pub fn from_args(args: &[String], edition: &str) -> Result<Option<Self>, String> {
        let mut options = args
            .iter()
            .skip(1)
            .filter(|arg| !(cfg!(target_os = "macos") && arg.starts_with("-psn_")));
        if !options.clone().any(|arg| arg.starts_with(FLAG)) {
            return Ok(None);
        }
        if options.next().map(String::as_str) != Some(FLAG) || options.next().is_some() {
            return Err(format!(
                "Launch with {FLAG} alone. No files, flags or directories are accepted."
            ));
        }

        let mut builder = tempfile::Builder::new();
        builder.prefix("media-shack-ui-test-").rand_bytes(16);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        let root = builder
            .tempdir()
            .map_err(|e| format!("Could not create a private UI test folder: {e}"))?;
        let state = root.path().join("state");
        std::fs::create_dir(&state).map_err(|e| e.to_string())?;
        DATA_DIR
            .set(state)
            .map_err(|_| "UI Test already initialized".to_string())?;
        let id = uuid::Uuid::new_v4().simple().to_string();
        Ok(Some(Self {
            _root: root,
            title: format!("Media Shack UI Test - {edition} - {}", &id[..10]),
        }))
    }
}

/// Fail before opening SQLite if a future startup route accidentally passes a
/// normal, portable, or already populated path to the test process.
pub(crate) fn validate_startup_dir(path: &Path) -> Result<(), String> {
    if let Some(required) = data_dir() {
        if path != required
            || path
                .join("media_shack.db")
                .try_exists()
                .map_err(|e| e.to_string())?
        {
            return Err("UI Test requires a fresh, isolated database.".into());
        }
    }
    Ok(())
}

const CLIPS: [(&str, &[u8]); 2] = [
    ("Blue", include_bytes!("blue.mp4")),
    ("Gold", include_bytes!("gold.mp4")),
];

/// Real, tiny, generated H.264 clips, no probes/downloads needed to start.
/// Exercise the same fingerprint, planning, queue and table path as a staged
/// import. No filesystem scan, no automatic transcode, no shared volume.
pub(crate) fn seed(service: &AppService) -> Result<(), String> {
    let Some(state) = data_dir() else {
        return Ok(());
    };
    let root = state.parent().ok_or("No UI test root")?;
    let input = root.join("clips");
    let output = root.join("output");
    for dir in [&input, &output] {
        std::fs::create_dir(dir).map_err(|e| e.to_string())?;
    }
    let db = &service.scheduler.db;
    service.save_ui_settings(&AppUiSettings {
        auto_update_check: false,
        allow_external_files: false,
        ..AppUiSettings::default()
    })?;
    crate::cache::save_cache_preferences(
        db,
        &CachePreferences {
            posters: false,
            ..CachePreferences::default()
        },
    )?;
    let mut items = Vec::with_capacity(226);
    for index in 1..=226 {
        let (color, bytes) = CLIPS[(index - 1) % CLIPS.len()];
        let name = format!("Synthetic {index:03} - {color}.mp4");
        let path = input.join(&name);
        std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
        let probe = crate::planner::parse_ffprobe_json(
            &serde_json::json!({
                "format": {
                    "format_name": "mov,mp4,m4a,3gp,3g2,mj2", "duration": "2.000000",
                    "size": bytes.len(), "bit_rate": bytes.len() * 4
                },
                "streams": [{
                    "index": 0, "codec_type": "video", "codec_name": "h264",
                    "width": 320, "height": 192, "pix_fmt": "yuv420p",
                    "avg_frame_rate": "20/1", "r_frame_rate": "20/1", "duration": "2.000000"
                }]
            }),
            bytes.len() as u64,
        )?;
        items.push(CommitImportItem {
            source_path: path.to_string_lossy().into_owned(),
            source_rel_path: name,
            source_root: Some(input.to_string_lossy().into_owned()),
            destination_path: String::new(), // resolved by commit_staged_import
            input_bytes: bytes.len() as u64,
            probe: Some(probe),
            plan: None,
            unreadable_error: None,
        });
    }

    // A second tab deliberately shares two sources for checking tab isolation.
    let mut queues = db.list_queues()?;
    if queues.len() != 1 {
        return Err("Expected the fresh database's one empty tab.".into());
    }
    let mut first = queues.remove(0);
    first.name = "UI Test · 226 clips".into();
    let primary_id = first.id.clone();
    let second = service.create_queue_tab(Some("UI Test · Pair".into()), Some(TabType::Encode))?;
    let pair = items[..2].to_vec();
    for (mut queue, clips, folder) in [(first, items, "all"), (second, pair, "pair")] {
        queue.output_config.replace_behavior = ReplaceBehavior::KeepForComparison;
        queue.keep_awake = false;
        db.upsert_queue(&queue)?;
        let dest = output.join(folder);
        std::fs::create_dir(&dest).map_err(|e| e.to_string())?;
        let added = service.commit_staged_import(
            &queue.id,
            &dest.to_string_lossy(),
            queue.recipe,
            clips,
        )?;
        if added.iter().any(|job| {
            job.status != JobStatus::Listed
                || !Path::new(&job.source_path).starts_with(&input)
                || !Path::new(&job.destination_path).starts_with(&dest)
        }) {
            return Err("The synthetic test queue did not initialize safely.".into());
        }
    }
    service.select_queue_tab(&primary_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_test_launch_never_opens_a_normal_window() {
        let args = |flags: &[&str]| {
            std::iter::once("app".to_string())
                .chain(flags.iter().map(|f| f.to_string()))
                .collect::<Vec<_>>()
        };
        assert!(UiTestWindow::from_args(&args(&[]), "test")
            .unwrap()
            .is_none());
        for bad in [
            &["--ui-test-window=path"][..],
            &[FLAG, "clip.mp4"],
            &["--other", FLAG],
            &[FLAG, FLAG],
        ] {
            assert!(UiTestWindow::from_args(&args(bad), "test").is_err());
        }
    }

    #[test]
    fn ui_test_window_ignores_persistent_data_and_uses_real_synthetic_jobs() {
        // Run in fresh app-like processes; no globally mutating environment of
        // parallel tests. The decoy is empty except for a deliberate canary.
        const CHILD: &str = "MS_UI_TEST_ISOLATION_CHECK";
        if std::env::var_os(CHILD).is_none() {
            let fake = tempfile::tempdir().unwrap();
            std::fs::write(fake.path().join("media_shack.db"), b"untouched").unwrap();
            let run = || {
                let out = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact","ui_test_window::tests::ui_test_window_ignores_persistent_data_and_uses_real_synthetic_jobs","--nocapture"])
                    .env(CHILD,"1")
                    .env("MEDIA_SHACK_DATA_DIR", fake.path())
                    .output().unwrap();
                assert!(
                    out.status.success(),
                    "{}",
                    String::from_utf8_lossy(&out.stderr)
                );
                String::from_utf8(out.stdout)
                    .unwrap()
                    .lines()
                    .find(|s| s.contains("SESSION: "))
                    .unwrap()
                    .to_string()
            };
            let a = run();
            let b = run();
            assert_ne!(a, b);
            assert_eq!(
                std::fs::read(fake.path().join("media_shack.db")).unwrap(),
                b"untouched"
            );
            assert_eq!(std::fs::read_dir(fake.path()).unwrap().count(), 1);
            return;
        }
        let decoy = std::env::var_os("MEDIA_SHACK_DATA_DIR").unwrap();
        let guard = UiTestWindow::from_args(&["media-shack".into(), FLAG.into()], "Test")
            .unwrap()
            .unwrap();
        println!("SESSION: {}", guard.title);
        let state = crate::platform::resolve_app_data_dir(Some(PathBuf::from(&decoy)));
        assert_eq!(Some(state.as_path()), data_dir());
        assert_ne!(state, PathBuf::from(&decoy));
        assert!(AppService::open(PathBuf::from(decoy)).is_err());
        let root = state.parent().unwrap().to_path_buf();
        {
            let _lock = crate::platform::acquire_instance_lock(&state).unwrap();
            let app = AppService::open(state.clone()).unwrap();
            let db = &app.scheduler.db;
            assert!(!app.load_ui_settings().auto_update_check);
            assert!(!crate::cache::checked_cache_preferences(db).unwrap().posters);
            let queues = db.list_queues().unwrap();
            assert_eq!(queues.len(), 2);
            assert_eq!(
                db.get_setting::<String>("active_queue_id")
                    .unwrap()
                    .as_deref(),
                Some(queues[0].id.as_str())
            );
            let jobs = db.list_jobs_for_queue(&queues[0].id).unwrap();
            assert_eq!(jobs.len(), 226);
            let pair = db.list_jobs_for_queue(&queues[1].id).unwrap();
            assert_eq!(pair.len(), 2);
            assert_eq!(jobs[0].source_path, pair[0].source_path);
            assert_ne!(jobs[0].destination_path, pair[0].destination_path);
            for job in jobs.iter().chain(pair.iter()) {
                assert!(Path::new(&job.source_path).starts_with(root.join("clips")));
                assert!(Path::new(&job.destination_path).starts_with(root.join("output")));
                let actual = std::fs::read(&job.source_path).unwrap();
                assert!(CLIPS.iter().any(|(_, buf)| actual == *buf));
                assert!(job.consent_id.is_none());
            }
            assert!(AppService::open(state).is_err());
        }
        drop(guard);
        #[cfg(unix)]
        assert!(!root.exists());
    }
}
