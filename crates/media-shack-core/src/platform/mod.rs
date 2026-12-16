#![deny(unused_must_use)]
#![cfg_attr(not(test), deny(clippy::let_underscore_must_use))]

pub mod common;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "windows")]
pub mod windows;

use crate::models::{ProcessPriority, SourceFingerprint};
use std::path::{Path, PathBuf};

#[must_use = "PublishOutcome must be handled; never silently discard publish results"]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PublishOutcome {
    Published,
    DestinationExists,
    Error(String),
}

#[derive(Debug, Clone)]
pub struct VolumeStats {
    pub volume_id: String,
    pub mount_point: String,
    pub free_bytes: u64,
    pub total_bytes: u64,
}

#[cfg(target_os = "macos")]
pub use macos::{
    acquire_instance_lock, apply_process_group_priority, apply_process_priority,
    atomic_publish_no_replace, check_trash_support, destination_capabilities, disk_space_for_path,
    move_to_recoverable_trash_verified, run_supervisor_entrypoint, spawn_supervised_ffmpeg,
    InstanceLock, PowerAssertion, SupervisedChild,
};

#[cfg(target_os = "windows")]
pub use windows::{
    acquire_instance_lock, apply_process_group_priority, apply_process_priority,
    atomic_publish_no_replace, check_trash_support, destination_capabilities, disk_space_for_path,
    move_to_recoverable_trash_verified, run_supervisor_entrypoint, spawn_supervised_ffmpeg,
    InstanceLock, PowerAssertion, SupervisedChild,
};

#[cfg(target_os = "linux")]
pub use linux::{
    acquire_instance_lock, apply_process_group_priority, apply_process_priority,
    atomic_publish_no_replace, check_trash_support, destination_capabilities, disk_space_for_path,
    move_to_recoverable_trash_verified, run_supervisor_entrypoint, spawn_supervised_ffmpeg,
    InstanceLock, PowerAssertion, SupervisedChild,
};

#[derive(Debug, Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub struct SystemCpuTimes {
    pub busy: u64,
    pub total: u64,
}

/// Samples cumulative OS-wide CPU busy/total ticks across all logical cores.
pub fn sample_system_cpu_times() -> Option<SystemCpuTimes> {
    #[cfg(target_os = "windows")]
    {
        windows::sample_system_cpu_times()
    }
    #[cfg(target_os = "macos")]
    {
        macos::sample_system_cpu_times()
    }
    #[cfg(target_os = "linux")]
    {
        linux::sample_system_cpu_times()
    }
}

/// Computes whole-system CPU utilization percentage (0.0..=100.0) between two snapshots.
pub fn compute_cpu_usage_percent(prev: SystemCpuTimes, cur: SystemCpuTimes) -> Option<f32> {
    let dt = cur.total.saturating_sub(prev.total);
    if dt == 0 {
        return None;
    }
    let db = cur.busy.saturating_sub(prev.busy).min(dt);
    Some(((db as f64 / dt as f64) * 100.0).clamp(0.0, 100.0) as f32)
}

/// Reports a fatal startup error visibly (native dialog on Windows; stderr elsewhere).
pub fn show_fatal_error(title: &str, message: &str) {
    #[cfg(target_os = "windows")]
    windows::show_fatal_error(title, message);
    #[cfg(not(target_os = "windows"))]
    eprintln!("{title}: {message}");
}

/// Installs an OS-level unhandled crash logger writing diagnostic details to `log_path`.
pub fn install_unhandled_exception_logger(log_path: &Path) {
    #[cfg(target_os = "windows")]
    windows::install_unhandled_exception_logger(log_path);
    #[cfg(not(target_os = "windows"))]
    let _ = log_path;
}

/// Resolves the application data directory with consistent precedence across frontends:
/// 0. A private test window, when explicitly requested (cannot be overridden).
/// 1. `MEDIA_SHACK_DATA_DIR` environment variable (if set and non-empty).
/// 2. Portable `data/` folder next to the executable when `portable.flag`, `portable.txt`,
///    or an existing `data/` directory is present.
/// 3. `default_base` (or `$TMPDIR/media-shack` fallback), suffixed with `-dev` in debug builds.
pub fn resolve_app_data_dir(default_base: Option<PathBuf>) -> PathBuf {
    if let Some(path) = crate::ui_test_window::data_dir() {
        return path.to_path_buf();
    }
    if let Some(custom) = std::env::var_os("MEDIA_SHACK_DATA_DIR") {
        let p = PathBuf::from(custom);
        if !p.as_os_str().is_empty() {
            return p;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            if exe_dir.join("portable.flag").is_file()
                || exe_dir.join("portable.txt").is_file()
                || exe_dir.join("data").is_dir()
            {
                return exe_dir.join("data");
            }
        }
    }
    let base = default_base.unwrap_or_else(|| std::env::temp_dir().join("media-shack"));
    #[cfg(debug_assertions)]
    {
        if let Some(name) = base.file_name().and_then(|n| n.to_str()) {
            return base.with_file_name(format!("{name}-dev"));
        }
    }
    base
}

pub fn capture_file_identity(path: &Path) -> Result<SourceFingerprint, String> {
    common::capture_file_identity_impl(path)
}

pub fn capture_file_stat_identity(path: &Path) -> Result<common::FileStatIdentity, String> {
    common::capture_file_stat_identity_impl(path)
}

pub fn capture_file_identity_with_blake3(path: &Path) -> Result<SourceFingerprint, String> {
    common::capture_file_identity_with_blake3_impl(path, None)
}

pub(crate) fn capture_file_identity_with_blake3_progress(
    path: &Path,
    progress: Option<&(dyn Fn(u64, u64) + Sync)>,
) -> Result<SourceFingerprint, String> {
    common::capture_file_identity_with_blake3_impl(path, progress)
}

pub fn capture_full_blake3_for_path(
    path: &Path,
    cancel_flag: Option<&std::sync::atomic::AtomicBool>,
    progress: Option<&(dyn Fn(u64, u64) + Sync)>,
) -> Result<String, String> {
    common::capture_full_blake3_for_path_impl(path, cancel_flag, progress)
}

pub fn capture_file_identity_with_sampled_blake3(
    path: &Path,
    cancel_flag: Option<&std::sync::atomic::AtomicBool>,
    progress: Option<&(dyn Fn(u64, u64) + Sync)>,
) -> Result<SourceFingerprint, String> {
    common::capture_file_identity_with_sampled_blake3_impl(path, cancel_flag, progress)
}

pub fn verify_no_symlink_ancestors(path: &Path) -> Result<(), String> {
    common::verify_no_symlink_ancestors_impl(path)
}

/// Normalize a path for Windows `explorer.exe`: strip `\\?\` verbatim prefixes
/// (preserving UNC shares) and convert forward slashes to backslashes.
pub fn normalize_windows_explorer_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let stripped = if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        raw.into_owned()
    };
    stripped.replace('/', r"\")
}

pub fn reveal_in_file_manager(path: &Path) -> Result<(), String> {
    if crate::ui_test_window::is_active() {
        return Err(crate::ui_test_window::TEST_ONLY.into());
    }
    if !path.exists() {
        return Err(format!("File not found on disk: {}", path.display()));
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg("-R")
            .arg(path)
            .spawn()
            .map_err(|e| format!("Failed to reveal file in Finder: {e}"))?;
        return Ok(());
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let normalized = normalize_windows_explorer_path(path);
        let mut cmd = std::process::Command::new("explorer");
        if path.is_dir() {
            cmd.arg(&normalized);
        } else {
            // Explorer.exe requires `/select,"C:\path with spaces\file.mp4"` with `/select,`
            // unquoted; Rust's `.arg()` would quote the entire token as `"/select,..."`.
            cmd.raw_arg(format!("/select,\"{normalized}\""));
        }
        cmd.spawn()
            .map_err(|e| format!("Failed to reveal file in Explorer: {e}"))?;
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    {
        let target = path.parent().unwrap_or(path);
        std::process::Command::new("xdg-open")
            .arg(target)
            .spawn()
            .map_err(|e| format!("Failed to reveal file in file manager: {e}"))?;
        return Ok(());
    }
    #[allow(unreachable_code)]
    Err("Unsupported platform".to_string())
}

pub fn open_in_default_player(path: &Path) -> Result<(), String> {
    if crate::ui_test_window::is_active() {
        return Err(crate::ui_test_window::TEST_ONLY.into());
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(path)
            .spawn()
            .map_err(|e| format!("Failed to open file: {e}"))?;
        return Ok(());
    }
    #[cfg(target_os = "windows")]
    {
        let mut cmd = std::process::Command::new("cmd");
        cmd.args(["/C", "start", ""]).arg(path);
        crate::analysis::apply_no_window(&mut cmd);
        cmd.spawn()
            .map_err(|e| format!("Failed to open file: {e}"))?;
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map_err(|e| format!("Failed to open file: {e}"))?;
        return Ok(());
    }
    #[allow(unreachable_code)]
    Err("Unsupported platform".to_string())
}

pub fn priority_label(p: ProcessPriority) -> &'static str {
    match p {
        ProcessPriority::Background => "Background",
        ProcessPriority::BelowNormal => "Below normal",
        ProcessPriority::Normal => "Normal",
    }
}

fn sync_parent_dir(path: &Path) {
    #[cfg(unix)]
    if let Some(parent) = path.parent() {
        let sync_res = std::fs::File::open(parent).and_then(|dir_f| dir_f.sync_all());
        if let Err(e) = sync_res {
            eprintln!("[media-shack] sync_parent_dir failed for {}: {e}", parent.display());
        }
    }
    #[cfg(not(unix))]
    let _ = path;
}

pub(crate) fn path_exists_no_follow(path: &Path) -> Result<bool, String> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!(
            "Cannot inspect destination {}: {e}",
            path.display()
        )),
    }
}

#[deny(unused_must_use, clippy::let_underscore_must_use)]
fn copy_and_sync_file(src: &Path, dst: &Path, expected_bytes: u64) -> Result<(), String> {
    std::fs::copy(src, dst)
        .map_err(|e| format!("Failed copying staged output to destination: {e}"))?;
    match std::fs::File::open(dst) {
        Ok(f) => {
            if let Err(e) = f.sync_all() {
                eprintln!(
                    "[media-shack] Failed syncing copied output {}: {e}",
                    dst.display()
                );
            }
        }
        Err(e) => {
            eprintln!(
                "[media-shack] Failed opening copied output {} for sync: {e}",
                dst.display()
            );
        }
    }
    let copied_len = std::fs::metadata(dst)
        .map_err(|e| format!("Failed verifying copied output: {e}"))?
        .len();
    if copied_len != expected_bytes {
        let cleanup_note = match std::fs::remove_file(dst) {
            Ok(()) => String::new(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => format!(" Also failed removing partial file {}: {e}", dst.display()),
        };
        return Err(format!(
            "Copied output size mismatch ({copied_len} bytes != expected {expected_bytes} bytes).{cleanup_note}"
        ));
    }
    Ok(())
}

/// Publish a verified staged file to `final_path` without overwriting an existing destination.
/// First tries strict OS kernel no-replace (`renameatx_np(RENAME_EXCL)` / `MoveFileExW`).
/// If `allow_fault_tolerant_fallback` is true and the filesystem returns ENOTSUP (e.g. exFAT/SMB on macOS)
/// or cross-volume move (`EXDEV`), uses a verified non-overwriting fallback while always preserving `staged_path` on failure.
#[must_use = "PublishOutcome must be handled; never silently discard publish results"]
#[deny(unused_must_use, clippy::let_underscore_must_use)]
pub fn publish_staged_file(
    staged_path: &Path,
    final_path: &Path,
    allow_fault_tolerant_fallback: bool,
) -> PublishOutcome {
    match atomic_publish_no_replace(staged_path, final_path) {
        PublishOutcome::Published => PublishOutcome::Published,
        PublishOutcome::DestinationExists => PublishOutcome::DestinationExists,
        PublishOutcome::Error(orig_err) => {
            if !allow_fault_tolerant_fallback {
                return PublishOutcome::Error(orig_err);
            }
            if let Some(parent) = final_path.parent() {
                if let Err(e) = std::fs::create_dir_all(parent) {
                    return PublishOutcome::Error(format!(
                        "Failed to create destination directory: {e}"
                    ));
                }
            }
            match path_exists_no_follow(final_path) {
                Ok(true) => return PublishOutcome::DestinationExists,
                Ok(false) => {}
                Err(e) => return PublishOutcome::Error(e),
            }
            let staged_size = match std::fs::metadata(staged_path) {
                Ok(m) => m.len(),
                Err(e) => {
                    return PublishOutcome::Error(format!(
                        "Cannot inspect staged output before publish: {e}"
                    ))
                }
            };
            if let Ok(f) = std::fs::File::open(staged_path) {
                if let Err(e) = f.sync_all() {
                    eprintln!("[media-shack] Failed syncing staged file {}: {e}", staged_path.display());
                }
            }

            // Re-check immediately before fallback rename
            if let Ok(true) = path_exists_no_follow(final_path) {
                return PublishOutcome::DestinationExists;
            }
            if std::fs::rename(staged_path, final_path).is_ok() {
                sync_parent_dir(final_path);
                if std::fs::metadata(final_path).map(|m| m.len()).ok() == Some(staged_size) {
                    return PublishOutcome::Published;
                }
                return PublishOutcome::Error(format!(
                    "Published output verification failed after move to {}.",
                    final_path.display()
                ));
            }

            // Fallback for cross-volume moves (EXDEV) or filesystems rejecting direct rename:
            // Copy into hidden temp on target directory, fsync + verify size, then rename into final_path.
            let Some(parent) = final_path.parent() else {
                return PublishOutcome::Error("Destination has no parent directory.".to_string());
            };
            let temp_target = parent.join(format!(".ffq-pub-{}.tmp", uuid::Uuid::new_v4()));
            if let Err(e) = copy_and_sync_file(staged_path, &temp_target, staged_size) {
                let cleanup_note = match std::fs::remove_file(&temp_target) {
                    Ok(()) => String::new(),
                    Err(rm_err) if rm_err.kind() == std::io::ErrorKind::NotFound => String::new(),
                    Err(rm_err) => format!(" (failed removing temp file: {rm_err})"),
                };
                return PublishOutcome::Error(format!("{e}{cleanup_note}"));
            }
            if let Ok(true) = path_exists_no_follow(final_path) {
                if let Err(rm_err) = std::fs::remove_file(&temp_target) {
                    if rm_err.kind() != std::io::ErrorKind::NotFound {
                        eprintln!(
                            "[media-shack] Failed removing publish temp file {}: {rm_err}",
                            temp_target.display()
                        );
                    }
                }
                return PublishOutcome::DestinationExists;
            }
            if let Err(e) = std::fs::rename(&temp_target, final_path) {
                let cleanup_note = match std::fs::remove_file(&temp_target) {
                    Ok(()) => String::new(),
                    Err(rm_err) if rm_err.kind() == std::io::ErrorKind::NotFound => String::new(),
                    Err(rm_err) => format!(" (failed removing temp file: {rm_err})"),
                };
                return PublishOutcome::Error(format!(
                    "Fault-tolerant publish failed moving temp file into destination ({orig_err}): {e}{cleanup_note}"
                ));
            }
            sync_parent_dir(final_path);
            if std::fs::metadata(final_path).map(|m| m.len()).ok() != Some(staged_size) {
                return PublishOutcome::Error(
                    "Destination file size verification failed after copy.".to_string(),
                );
            }
            if let Err(rm_err) = std::fs::remove_file(staged_path) {
                if rm_err.kind() != std::io::ErrorKind::NotFound {
                    eprintln!(
                        "[media-shack] Published {} but failed removing staged file {}: {rm_err}",
                        final_path.display(),
                        staged_path.display()
                    );
                }
            }
            PublishOutcome::Published
        }
    }
}

fn is_transient_file_lock(err: &std::io::Error) -> bool {
    #[cfg(windows)]
    {
        err.kind() == std::io::ErrorKind::PermissionDenied
            || matches!(err.raw_os_error(), Some(32) | Some(33) | Some(5))
    }
    #[cfg(not(windows))]
    {
        let _ = err;
        false
    }
}

#[must_use = "rename result must be checked; never silently discard rename failures"]
fn rename_with_sharing_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut last_err = None;
    for attempt in 0..5 {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) if attempt < 4 && is_transient_file_lock(&e) => {
                last_err = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(40));
            }
            Err(e) => return Err(e),
        }
    }
    Err(last_err.unwrap_or_else(|| std::io::Error::other("rename failed")))
}

#[must_use = "remove result must be checked; never silently discard file removal failures"]
fn remove_file_with_sharing_retry(path: &Path) -> std::io::Result<()> {
    let mut last_err = None;
    for attempt in 0..5 {
        match std::fs::remove_file(path) {
            Ok(()) => return Ok(()),
            Err(e) if attempt < 4 && is_transient_file_lock(&e) => {
                last_err = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(40));
            }
            Err(e) => return Err(e),
        }
    }
    Err(last_err.unwrap_or_else(|| std::io::Error::other("remove failed")))
}

/// Returns true when two paths refer to the same underlying file (by lexical equality,
/// canonical path equality, or identical `(volume_id, file_id)` on disk).
pub fn paths_refer_to_same_file(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    let canon_or_parent = |p: &Path| -> Option<PathBuf> {
        if let Ok(c) = p.canonicalize() {
            return Some(c);
        }
        let parent = p.parent()?;
        let name = p.file_name()?;
        let cp = if parent.as_os_str().is_empty() {
            std::env::current_dir().ok()?.canonicalize().ok()?
        } else {
            parent.canonicalize().ok()?
        };
        Some(cp.join(name))
    };
    if let (Some(ca), Some(cb)) = (canon_or_parent(a), canon_or_parent(b)) {
        if ca == cb {
            return true;
        }
    }
    if let (Ok(sa), Ok(sb)) = (capture_file_stat_identity(a), capture_file_stat_identity(b)) {
        if sa.volume_id == sb.volume_id && sa.file_id == sb.file_id {
            return true;
        }
    }
    false
}

/// Fault-tolerant in-place replacement:
/// 1. Refuse to overwrite an existing unrelated sibling file when `final_path` is not `source_path`.
/// 2. Stage verified output onto the target directory (`tmp_new`) first so cross-volume copies never risk originals.
/// 3. Move original (`source_path`) to a safe `.ffq-orig` backup when replacing in place.
/// 4. Rename `tmp_new -> final_path` and verify exact size; on any error, roll back backup & restore staged file.
/// 5. After `final_path` is verified in place, either keep readable `.orig` backup or remove/Trash original backup.
#[must_use = "replacement result must be handled"]
pub fn fault_tolerant_replace_file(
    staged_path: &Path,
    source_path: &Path,
    final_path: &Path,
    expected_staged_bytes: u64,
    expected_source_fp: Option<&SourceFingerprint>,
    prefer_trash: bool,
    keep_backup: bool,
) -> Result<Option<PathBuf>, String> {
    fault_tolerant_replace_file_with_staged_check(
        staged_path, source_path, final_path, expected_staged_bytes, expected_source_fp,
        prefer_trash, keep_backup, None, None,
    )
}

/// Only a direct manual Replace may select the current completed output.
/// Automatic, staged recovery and exact-copy actions still require their receipts.
pub(crate) struct SelectedOutput<'a> {
    pub direct: bool,
    pub live: &'a common::FileStatIdentity,
    pub reviewed: bool,
    pub review_current: &'a dyn Fn() -> String,
    pub staged: &'a dyn Fn(),
}

impl SelectedOutput<'_> {
    fn matches(&self, actual: &common::FileStatIdentity) -> bool {
        self.live.volume_id == actual.volume_id && self.live.file_id == actual.file_id
            && self.live.size_bytes == actual.size_bytes && self.live.link_count == actual.link_count
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn fault_tolerant_replace_file_with_staged_check(
    staged_path: &Path,
    source_path: &Path,
    final_path: &Path,
    expected_staged_bytes: u64,
    expected_source_fp: Option<&SourceFingerprint>,
    prefer_trash: bool,
    keep_backup: bool,
    expected_staged_fp: Option<&SourceFingerprint>,
    selected_output: Option<&SelectedOutput<'_>>,
) -> Result<Option<PathBuf>, String> {
    fault_tolerant_replace_impl(
        staged_path, source_path, final_path, expected_staged_bytes, expected_source_fp,
        prefer_trash, keep_backup, expected_staged_fp, selected_output, false,
    )
}

#[must_use = "replacement result must be handled"]
#[deny(clippy::let_underscore_must_use)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn fault_tolerant_replace_impl(
    staged_path: &Path,
    source_path: &Path,
    final_path: &Path,
    expected_staged_bytes: u64,
    expected_source_fp: Option<&SourceFingerprint>,
    prefer_trash: bool,
    keep_backup: bool,
    expected_staged_fp: Option<&SourceFingerprint>,
    selected_output: Option<&SelectedOutput<'_>>,
    exact_path: bool,
) -> Result<Option<PathBuf>, String> {
    let direct = selected_output.is_some_and(|s| s.direct);
    if exact_path {
        let expected = expected_source_fp.ok_or("Reviewed original has no recorded identity.")?;
        if expected.link_count != 1 || expected.volume_id.is_empty() || expected.file_id.is_empty() {
            return Err("The reviewed original does not have a unique physical identity.".into());
        }
        if !path_exists_no_follow(source_path)? {
            return Err("The reviewed original is no longer present at that exact path.".into());
        }
    }
    let matches_original = |expected: &SourceFingerprint, actual: &SourceFingerprint| {
        (!exact_path || (expected.volume_id == actual.volume_id
            && expected.file_id == actual.file_id && actual.link_count == 1))
            && replacement_identity_matches(expected, actual)
    };
    let dest_parent = final_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| "Destination has no parent directory.".to_string())?;
    std::fs::create_dir_all(dest_parent)
        .map_err(|e| format!("Failed creating destination folder: {e}"))?;

    let same_path = paths_refer_to_same_file(source_path, final_path);
    let staged_is_final = !same_path && staged_path == final_path;
    if !same_path && !staged_is_final && path_exists_no_follow(final_path).unwrap_or(false) {
        return Err(format!(
            "Refusing to overwrite existing unrelated sibling file '{}' (source is '{}'). Choose a distinct output name.",
            final_path.display(),
            source_path.display()
        ));
    }

    let staged_meta = std::fs::metadata(staged_path)
        .map_err(|e| format!("Output file '{}' does not exist or cannot be accessed: {e}. Original was not touched.", staged_path.display()))?;
    if !staged_meta.is_file() || staged_meta.len() == 0 {
        return Err(format!(
            "Output file '{}' is missing or empty; refusing to touch original.",
            staged_path.display()
        ));
    }
    let staged_len = staged_meta.len();
    if expected_staged_bytes > 0 && staged_len != expected_staged_bytes {
        if let Some(selected) = selected_output {
            return Err((selected.review_current)());
        }
        return Err(format!(
            "Staged file size mismatch ({staged_len} != expected {expected_staged_bytes}); aborted safely."
        ));
    }
    if let Ok(f) = std::fs::File::open(staged_path) {
        f.sync_all().ok();
    }

    if prefer_trash && !keep_backup && path_exists_no_follow(source_path).unwrap_or(false) {
        check_trash_support(source_path).map_err(|e| {
            format!("OS Trash is not available for '{}': {e}", source_path.display())
        })?;
    }

    // Helper: attempt rollback rename; never swallow failure — return an explicit note if it fails.
    let try_restore_path = |from: &Path, to: &Path, label: &str| -> Option<String> {
        if let Err(err) = rename_with_sharing_retry(from, to) {
            Some(format!(
                "Could not restore {label} from '{}' to '{}' ({err}); file remains at '{}'.",
                from.display(),
                to.display(),
                from.display()
            ))
        } else {
            None
        }
    };

    if direct {
        // Direct manual Replace: use an atomic direct rename (no hidden .ffq-new/.ffq-orig
        // dance, no post-move mtime/inode checks, no SMB-broken atomic_publish_no_replace).
        let mut direct_backup: Option<PathBuf> = None;
        if keep_backup && same_path && path_exists_no_follow(source_path).unwrap_or(false) {
            let src_dir = source_path.parent().unwrap_or(dest_parent);
            let stem = source_path
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "video".to_string());
            let ext = source_path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("mp4");
            let mut chosen = src_dir.join(format!("{stem}.orig.{ext}"));
            for n in 2u32..1000 {
                if !path_exists_no_follow(&chosen).unwrap_or(true) {
                    break;
                }
                chosen = src_dir.join(format!("{stem}.orig ({n}).{ext}"));
            }
            if path_exists_no_follow(&chosen).unwrap_or(true) {
                chosen = src_dir.join(format!("{stem}.orig-{}.{ext}", uuid::Uuid::new_v4()));
            }
            rename_with_sharing_retry(source_path, &chosen).map_err(|e| {
                format!(
                    "Cannot move original to backup '{}': {e}. Output was preserved.",
                    chosen.display()
                )
            })?;
            direct_backup = Some(chosen);
        } else if prefer_trash && !keep_backup && same_path && path_exists_no_follow(source_path).unwrap_or(false) {
            let fp = capture_file_identity(source_path).map_err(|e| {
                format!("Cannot inspect original before moving to Trash: {e}. Output was preserved.")
            })?;
            move_to_recoverable_trash_verified(source_path, &fp).map_err(|e| {
                format!("Failed moving original to OS Trash: {e}. Output was preserved.")
            })?;
        }

        if !staged_is_final {
            if let Some(selected) = selected_output {
                (selected.staged)();
            }
            if rename_with_sharing_retry(staged_path, final_path).is_err() {
                let tmp_copy = dest_parent.join(format!(".ffq-new-{}.tmp", uuid::Uuid::new_v4()));
                if let Err(e) = copy_and_sync_file(staged_path, &tmp_copy, staged_len) {
                    if let Err(rm_err) = remove_file_with_sharing_retry(&tmp_copy) {
                        eprintln!("Failed cleaning up temp copy '{}': {rm_err}", tmp_copy.display());
                    }
                    let rollback_note = direct_backup
                        .as_deref()
                        .and_then(|b| try_restore_path(b, source_path, "original backup"));
                    return Err(match rollback_note {
                        Some(note) => format!("Failed copying output to destination: {e}. {note} Output remains at '{}'.", staged_path.display()),
                        None => format!("Failed copying output to destination: {e}. Original and output were preserved."),
                    });
                }
                if let Err(e) = rename_with_sharing_retry(&tmp_copy, final_path) {
                    if let Err(rm_err) = remove_file_with_sharing_retry(&tmp_copy) {
                        eprintln!("Failed cleaning up temp copy '{}': {rm_err}", tmp_copy.display());
                    }
                    let rollback_note = direct_backup
                        .as_deref()
                        .and_then(|b| try_restore_path(b, source_path, "original backup"));
                    return Err(match rollback_note {
                        Some(note) => format!("Failed moving output into '{}': {e}. {note} Output remains at '{}'.", final_path.display(), staged_path.display()),
                        None => format!("Failed moving output into '{}': {e}. Original and output were preserved.", final_path.display()),
                    });
                }
                sync_parent_dir(final_path);
                if let Err(rm_err) = remove_file_with_sharing_retry(staged_path) {
                    eprintln!("Published replacement at '{}', but could not remove old staged copy '{}': {rm_err}", final_path.display(), staged_path.display());
                }
            } else {
                sync_parent_dir(final_path);
            }
        }

        let final_meta = std::fs::metadata(final_path).map_err(|e| {
            format!(
                "Output file is not present at '{}' ({e}); refusing to remove original.",
                final_path.display()
            )
        })?;
        if !final_meta.is_file() || final_meta.len() == 0 {
            return Err(format!(
                "Output file at '{}' is empty or invalid; refusing to remove original.",
                final_path.display()
            ));
        }

        if !same_path && path_exists_no_follow(source_path).unwrap_or(false) {
            if keep_backup {
                return Ok(Some(source_path.to_path_buf()));
            } else if prefer_trash {
                let fp = capture_file_identity(source_path).map_err(|e| {
                    format!(
                        "Replacement published at {}, but failed inspecting original for Trash: {e}",
                        final_path.display()
                    )
                })?;
                move_to_recoverable_trash_verified(source_path, &fp).map_err(|e| {
                    format!(
                        "Replacement published at {}, but moving original to Trash failed: {e}",
                        final_path.display()
                    )
                })?;
            } else {
                remove_file_with_sharing_retry(source_path).map_err(|e| {
                    format!(
                        "Replacement published at {}, but failed removing original '{}': {e}",
                        final_path.display(),
                        source_path.display()
                    )
                })?;
            }
        }

        return Ok(direct_backup);
    }

    if path_exists_no_follow(source_path).unwrap_or(false) {
        if let Some(expected) = expected_source_fp {
            let actual = capture_file_identity(source_path)
                .map_err(|e| format!("Cannot verify original before replacement: {e}"))?;
            if !matches_original(expected, &actual) {
                return Err("Original identity changed before replacement; no files were removed.".into());
            }
        }
    }

    let tmp_new = dest_parent.join(format!(".ffq-new-{}.tmp", uuid::Uuid::new_v4()));
    if let Some(expected) = expected_staged_fp {
        if !expected.file_id.is_empty() && !expected.volume_id.is_empty() {
            let live_stat = capture_file_stat_identity(staged_path).map_err(|e| {
                format!(
                    "Cannot verify the staged encode ({e}). Review the staged file or encode again."
                )
            })?;
            if live_stat.volume_id != expected.volume_id
                || live_stat.file_id != expected.file_id
                || live_stat.size_bytes != expected.size_bytes
                || live_stat.link_count != expected.link_count
            {
                return Err(
                    "Cannot verify the staged encode. Review the staged file or encode again."
                        .into(),
                );
            }
        }
    }
    if let Some(selected) = selected_output {
        if expected_staged_fp.is_some() || exact_path || expected_source_fp.is_none() {
            return Err("Invalid manual replacement scope.".into());
        }
        if !selected.matches(&capture_file_stat_identity(staged_path)?) {
            return Err((selected.review_current)());
        }
    }
    // Some shares assign a new file ID on rename. After an explicit choice
    // use a destination-side copy so another rename cannot loop that review.
    let copy_current = selected_output.is_some_and(|s| s.reviewed) && !staged_is_final;
    let moved_from_staged = if !copy_current && rename_with_sharing_retry(staged_path, &tmp_new).is_ok() {
        true
    } else if staged_is_final {
        return Err(format!(
            "Cannot move verified output '{}' into private staging path before replacing; source and output were preserved.",
            staged_path.display()
        ));
    } else {
        copy_and_sync_file(staged_path, &tmp_new, staged_len)?;
        false
    };

    let restore_staged = |moved: bool| -> Option<String> {
        if moved {
            if staged_is_final && path_exists_no_follow(staged_path).unwrap_or(true) {
                return Some(format!(
                    "Staged path '{}' is occupied; encoded copy remains at '{}'.",
                    staged_path.display(),
                    tmp_new.display()
                ));
            }
            try_restore_path(&tmp_new, staged_path, "encoded output")
        } else if let Err(err) = remove_file_with_sharing_retry(&tmp_new) {
            Some(format!(
                "Could not remove temporary copy '{}' ({err}).",
                tmp_new.display()
            ))
        } else {
            None
        }
    };

    let mut current_staged = None;
    let mut verified_output = None;
    if let Some(selected) = selected_output {
        (selected.staged)();
        let private = capture_file_stat_identity(&tmp_new);
        let size_ok = private.as_ref().is_ok_and(|st| st.size_bytes == staged_len);
        let still_selected = if moved_from_staged {
            if private.as_ref().is_ok_and(|st| selected.matches(st)) {
                true
            } else if size_ok {
                if let Some(expected) = expected_staged_fp {
                    match capture_file_identity_with_sampled_blake3(&tmp_new, None, None) {
                        Ok(actual) => {
                            let content_ok = actual.size_bytes == expected.size_bytes
                                && if expected.sampled_blake3.is_some() {
                                    actual.head_hash == expected.head_hash
                                        && actual.sampled_blake3 == expected.sampled_blake3
                                } else {
                                    !expected.head_hash.is_empty()
                                        && actual.head_hash == expected.head_hash
                                };
                            verified_output = Some(actual);
                            content_ok
                        }
                        Err(e) => {
                            let note = restore_staged(moved_from_staged);
                            return Err(match note {
                                Some(n) => format!(
                                    "Cannot verify the staged encode ({e}). The original was kept. {n}"
                                ),
                                None => format!(
                                    "Cannot verify the staged encode ({e}). Review the staged file or encode again."
                                ),
                            });
                        }
                    }
                } else {
                    private.as_ref().is_ok_and(|st| {
                        st.size_bytes == staged_len && st.volume_id == selected.live.volume_id
                    })
                }
            } else {
                false
            }
        } else {
            capture_file_stat_identity(staged_path).is_ok_and(|st| selected.matches(&st))
        };
        if !still_selected || !size_ok {
            if let Some(note) = restore_staged(moved_from_staged) {
                return Err(format!("Original kept. {note}"));
            }
            return Err((selected.review_current)());
        }
        current_staged = Some(private?);
    }
    if let Some(expected) = expected_staged_fp {
        if verified_output.is_none() {
            match capture_file_identity_with_sampled_blake3(&tmp_new, None, None) {
                Ok(actual) => verified_output = Some(actual),
                Err(e) => {
                    let note = restore_staged(moved_from_staged);
                    return Err(match note {
                        Some(n) => format!(
                            "Cannot verify the staged encode ({e}). The original was kept. {n}"
                        ),
                        None => format!(
                            "Cannot verify the staged encode ({e}). Review the staged file or encode again."
                        ),
                    });
                }
            }
        }
        let verified = verified_output.as_ref().is_some_and(|actual| {
            actual.size_bytes == expected.size_bytes
                && if expected.sampled_blake3.is_some() {
                    actual.head_hash == expected.head_hash
                        && actual.sampled_blake3 == expected.sampled_blake3
                } else {
                    !expected.head_hash.is_empty() && actual.head_hash == expected.head_hash
                }
        });
        if !verified {
            let note = restore_staged(moved_from_staged);
            return Err(match note {
                Some(n) => format!("Cannot verify the staged encode. The original was kept. {n}"),
                None => "Cannot verify the staged encode. Review the staged file or encode again.".into(),
            });
        }
    }

    let still_current = |path: &Path, expected: &SourceFingerprint| {
        capture_file_stat_identity(path).is_ok_and(|stat| {
            stat.file_id == expected.file_id && stat.volume_id == expected.volume_id
                && stat.size_bytes == expected.size_bytes && stat.mtime_ns == expected.mtime_ns
                && stat.link_count == expected.link_count
        })
    };
    if let Some(expected) = expected_source_fp {
        if !still_current(source_path, expected) {
            let note = restore_staged(moved_from_staged);
            return Err(match note {
                Some(n) => format!("Original changed or disappeared during staging. No replacement made. {n}"),
                None => "Original changed or disappeared during staging. Encoded output kept. Refresh and review the target again.".into(),
            });
        }
    }

    if staged_is_final && path_exists_no_follow(final_path).unwrap_or(true) {
        let note = restore_staged(moved_from_staged);
        return Err(match note {
            Some(n) => format!(
                "Verified output path '{}' was not vacated before replacement; source was kept. {n}",
                final_path.display()
            ),
            None => format!(
                "Verified output path '{}' was not vacated before replacement; source and output were preserved.",
                final_path.display()
            ),
        });
    }

    let use_trash_for_source = prefer_trash && !keep_backup;
    let move_source_aside = (!use_trash_for_source && same_path)
        || (!keep_backup && !prefer_trash)
        || (exact_path && keep_backup);
    let mut orig_backup: Option<PathBuf> = None;

    // When moving the original to OS Trash for a same-path replacement, trash the original
    // directly (preserving its real filename and Finder/Explorer Put-Back path) before moving
    // the staged replacement into place.
    if use_trash_for_source && same_path && path_exists_no_follow(source_path).unwrap_or(false) {
        let fp = match capture_file_identity(source_path) {
            Ok(actual) => {
                if let Some(expected) = expected_source_fp {
                    if !matches_original(expected, &actual) {
                        let note = restore_staged(moved_from_staged);
                        return Err(match note {
                            Some(n) => format!("Original identity changed before moving to Trash; no files were removed. {n}"),
                            None => "Original identity changed before moving to Trash; no files were removed.".into(),
                        });
                    }
                }
                actual
            }
            Err(e) => {
                let note = restore_staged(moved_from_staged);
                return Err(match note {
                    Some(n) => format!("Cannot inspect original before moving to Trash: {e}. {n}"),
                    None => format!("Cannot inspect original before moving to Trash: {e}. Staged output preserved."),
                });
            }
        };
        if let Err(e) = move_to_recoverable_trash_verified(source_path, &fp) {
            let note = restore_staged(moved_from_staged);
            return Err(match note {
                Some(n) => format!("Failed moving original to OS Trash: {e}. {n}"),
                None => format!("Failed moving original to OS Trash: {e}. Staged output preserved."),
            });
        }
    } else if move_source_aside && path_exists_no_follow(source_path).unwrap_or(false) {
        // Move original out of the way to a same-volume backup when permanently deleting or
        // keeping a `.orig` backup (catches Windows file locks before publishing final_path).
        let src_dir = source_path.parent().unwrap_or(dest_parent);
        let bak = src_dir.join(format!(".ffq-orig-{}.bak", uuid::Uuid::new_v4()));
        if let Err(e) = rename_with_sharing_retry(source_path, &bak) {
            let note = restore_staged(moved_from_staged);
            return Err(match note {
                Some(n) => format!("Cannot move original aside before replacing: {e}. {n}"),
                None => format!("Cannot move original aside before replacing: {e}. Staged output preserved."),
            });
        }
        if let Some(expected) = expected_source_fp {
            let matches = capture_file_identity(&bak)
                .is_ok_and(|actual| matches_original(expected, &actual));
            if !matches {
                let mut notes = Vec::new();
                if !path_exists_no_follow(source_path).unwrap_or(true) {
                    if let Some(n) = try_restore_path(&bak, source_path, "original") {
                        notes.push(n);
                    }
                } else {
                    notes.push(format!("Original backup remains at '{}'.", bak.display()));
                }
                if let Some(n) = restore_staged(moved_from_staged) {
                    notes.push(n);
                }
                return Err(if notes.is_empty() {
                    "Automatic publication stopped; the previous file was restored.".into()
                } else {
                    format!("Automatic publication stopped. {}", notes.join(" "))
                });
            }
        }
        orig_backup = Some(bak);
    }
    if !same_path && path_exists_no_follow(final_path).unwrap_or(false) {
        let mut notes = Vec::new();
        if let Some(ref b) = orig_backup {
            if let Some(n) = try_restore_path(b, source_path, "original") {
                notes.push(n);
            }
        }
        if let Some(n) = restore_staged(moved_from_staged) {
            notes.push(n);
        }
        return Err(if notes.is_empty() {
            format!(
                "Refusing to overwrite existing unrelated sibling file '{}' (source is '{}'). Original restored and staged output preserved.",
                final_path.display(),
                source_path.display()
            )
        } else {
            format!(
                "Refusing to overwrite existing unrelated sibling file '{}' (source is '{}'). {}",
                final_path.display(),
                source_path.display(),
                notes.join(" ")
            )
        });
    }

    // Move staged tmp_new into final_path using standard rename (works atomically on both APFS and SMB).
    if let Err(e) = rename_with_sharing_retry(&tmp_new, final_path) {
        let mut notes = Vec::new();
        if let Some(ref b) = orig_backup {
            if let Some(n) = try_restore_path(b, source_path, "original") {
                notes.push(n);
            }
        }
        if let Some(n) = restore_staged(moved_from_staged) {
            notes.push(n);
        }
        return Err(if notes.is_empty() {
            format!(
                "Failed moving new file into {}: {e}. Original restored and staged file preserved.",
                final_path.display()
            )
        } else {
            format!(
                "Failed moving new file into {}: {e}. Rollback incomplete: {}",
                final_path.display(),
                notes.join(" ")
            )
        });
    }
    sync_parent_dir(final_path);

    // Never release a backup on the strength of length alone if somebody
    // replaced the freshly published file with an unrelated same-size file.
    let final_ok = match verified_output.as_ref() {
        Some(expected) => still_current(final_path, expected),
        None => match current_staged.as_ref() {
            Some(expected) => capture_file_stat_identity(final_path).is_ok_and(|st| {
                st.file_id == expected.file_id && st.volume_id == expected.volume_id
                    && st.size_bytes == expected.size_bytes && st.link_count == expected.link_count
            }),
            None => std::fs::metadata(final_path).is_ok_and(|m| m.is_file() && m.len() == staged_len && m.len() > 0),
        },
    };
    if !final_ok {
        let failed_tmp = dest_parent.join(format!(".ffq-failed-{}.tmp", uuid::Uuid::new_v4()));
        let mut notes = Vec::new();
        let moved_failed = match rename_with_sharing_retry(final_path, &failed_tmp) {
            Ok(()) => true,
            Err(err) => {
                notes.push(format!("Could not move unverified output '{}' aside ({err}).", final_path.display()));
                false
            }
        };
        if let Some(ref b) = orig_backup {
            if let Some(n) = try_restore_path(b, source_path, "original") {
                notes.push(n);
            }
        }
        if moved_failed && moved_from_staged && !path_exists_no_follow(staged_path).unwrap_or(true) {
            if let Some(n) = try_restore_path(&failed_tmp, staged_path, "encoded output") {
                notes.push(n);
            }
        } else if moved_failed {
            notes.push(format!("Unverified output retained at '{}'.", failed_tmp.display()));
        }
        return Err(if notes.is_empty() {
            "Replaced output failed verification check; original restored.".to_string()
        } else {
            format!("Replaced output failed verification check. {}", notes.join(" "))
        });
    }

    // Replacement verified on disk! Clean up staged source (if copied).
    if !moved_from_staged && !staged_is_final
        && expected_staged_fp.is_none_or(|expected| still_current(staged_path, expected))
        && selected_output.is_none_or(|selected| {
            capture_file_stat_identity(staged_path).is_ok_and(|st| &st == selected.live)
        })
    {
        if let Err(err) = remove_file_with_sharing_retry(staged_path) {
            eprintln!("Replacement published at '{}', but could not remove old staged copy '{}': {err}", final_path.display(), staged_path.display());
        }
    }

    if keep_backup {
        if let Some(bak) = orig_backup {
            let src_dir = source_path.parent().unwrap_or(dest_parent);
            let stem = source_path
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "video".to_string());
            let ext = source_path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("mp4");
            let mut chosen = src_dir.join(format!("{stem}.orig.{ext}"));
            for n in 2u32..1000 {
                if !path_exists_no_follow(&chosen).unwrap_or(true) {
                    break;
                }
                chosen = src_dir.join(format!("{stem}.orig ({n}).{ext}"));
            }
            if path_exists_no_follow(&chosen).unwrap_or(true) {
                chosen = src_dir.join(format!("{stem}.orig-{}.{ext}", uuid::Uuid::new_v4()));
            }
            if rename_with_sharing_retry(&bak, &chosen).is_ok() {
                return Ok(Some(chosen));
            }
            let fallback = src_dir.join(format!("{stem}.orig-{}.{ext}", uuid::Uuid::new_v4()));
            if rename_with_sharing_retry(&bak, &fallback).is_ok() {
                return Ok(Some(fallback));
            }
            return Ok(Some(bak));
        }
        return Ok(Some(source_path.to_path_buf()));
    }

    // Hard guard: verify final_path exists and is non-empty before removing any original.
    let final_guard = std::fs::metadata(final_path).map_err(|e| {
        format!(
            "Output file is not present at '{}' ({e}); refusing to remove original.",
            final_path.display()
        )
    })?;
    if !final_guard.is_file() || final_guard.len() == 0 {
        return Err(format!(
            "Output file at '{}' is empty or invalid; refusing to remove original.",
            final_path.display()
        ));
    }

    // Delete or Trash original after verified replacement
    if let Some(bak) = orig_backup {
        if let Some(expected) = expected_source_fp {
            let matches = capture_file_identity(&bak)
                .is_ok_and(|actual| matches_original(expected, &actual));
            if !matches {
                return Err(format!(
                    "Replacement published at {}, but original identity changed; preserved backup at {}.",
                    final_path.display(), bak.display()
                ));
            }
        }
        remove_file_with_sharing_retry(&bak).map_err(|e| {
            format!(
                "Replacement published at {}, but failed removing original backup {}: {e}",
                final_path.display(),
                bak.display()
            )
        })?;
    } else if !same_path && path_exists_no_follow(source_path).unwrap_or(false) {
        if use_trash_for_source {
            let fp = match capture_file_identity(source_path) {
                Ok(actual) => {
                    if let Some(expected) = expected_source_fp {
                        if !matches_original(expected, &actual) {
                            return Err(format!(
                                "Replacement succeeded at {}, but original identity changed before moving to Trash (original kept safely).",
                                final_path.display()
                            ));
                        }
                    }
                    actual
                }
                Err(e) => {
                    return Err(format!(
                        "Replacement succeeded at {}, but failed inspecting original before moving to Trash: {e}",
                        final_path.display()
                    ));
                }
            };
            move_to_recoverable_trash_verified(source_path, &fp).map_err(|e| {
                format!(
                    "Replacement succeeded at {}, but moving original to OS Trash failed (original kept safely): {e}",
                    final_path.display()
                )
            })?;
        } else {
            remove_file_with_sharing_retry(source_path).map_err(|e| {
                format!(
                    "Replacement succeeded at {}, but failed removing original {}: {e}",
                    final_path.display(),
                    source_path.display()
                )
            })?;
        }
    }

    Ok(None)
}

fn replacement_identity_matches(expected: &SourceFingerprint, actual: &SourceFingerprint) -> bool {
    expected.size_bytes == actual.size_bytes
        && expected.mtime_ns == actual.mtime_ns
        && expected.head_hash == actual.head_hash
        && match (expected.sampled_blake3.as_deref(), actual.sampled_blake3.as_deref()) {
            (Some(a), Some(b)) => a == b,
            _ => true,
        }
        && match (expected.full_blake3.as_deref(), actual.full_blake3.as_deref()) {
            (Some(a), Some(b)) => a == b,
            _ => true,
        }
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct OfflineMountInfo {
    pub mount_point: String,
    pub affected_count: usize,
    pub is_network_like: bool,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct TabDriveStatus {
    pub offline_mounts: Vec<OfflineMountInfo>,
    pub total_checked: usize,
    pub offline_count: usize,
    pub all_offline: bool,
}

/// Extract an external/network volume root from a media path if it resides on a
/// removable or network mount. Returns `(mount_root, is_network_like)`.
pub fn extract_external_mount_root(path: &str) -> Option<(String, bool)> {
    let trimmed = path.trim();
    if trimmed.is_empty() || trimmed.starts_with("mock://") {
        return None;
    }

    // Windows UNC network share: \\server\share\...
    if let Some(rest) = trimmed.strip_prefix("\\\\") {
        let mut parts = rest.split('\\').filter(|s| !s.is_empty());
        let server = parts.next()?;
        let share = parts.next()?;
        return Some((format!("\\\\{server}\\{share}"), true));
    }

    // Windows drive letter (non-system C:\): e.g. Z:\Movies\...
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
    {
        let drive = (bytes[0] as char).to_ascii_uppercase();
        if drive != 'C' {
            return Some((format!("{drive}:\\"), false));
        }
        return None;
    }

    // macOS external / SMB / NFS volumes: /Volumes/<VolumeName>/...
    if let Some(rest) = trimmed.strip_prefix("/Volumes/") {
        let vol_name = rest.split('/').next().filter(|s| !s.is_empty())?;
        return Some((format!("/Volumes/{vol_name}"), true));
    }

    // Linux common mount roots: /mnt/<name>, /media/<user>/<name>, /run/media/<user>/<name>
    if let Some(rest) = trimmed.strip_prefix("/mnt/") {
        let name = rest.split('/').next().filter(|s| !s.is_empty())?;
        return Some((format!("/mnt/{name}"), true));
    }
    for prefix in ["/run/media/", "/media/"] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            let mut parts = rest.split('/').filter(|s| !s.is_empty());
            let user = parts.next()?;
            let name = parts.next()?;
            return Some((format!("{prefix}{user}/{name}"), true));
        }
    }

    None
}

/// Returns true if the given mount root currently exists and is actively mounted.
pub fn is_mount_root_online(mount_root: &str) -> bool {
    let p = Path::new(mount_root);
    if !p.exists() {
        return false;
    }
    // On macOS, a dismounted /Volumes/<Name> can occasionally leave behind an empty
    // stub directory on the root filesystem ("/"). Check statfs mount_point to catch that.
    #[cfg(target_os = "macos")]
    if mount_root.starts_with("/Volumes/") {
        if let Ok(stats) = disk_space_for_path(p) {
            if stats.mount_point == "/" {
                return false;
            }
        }
    }
    true
}

/// Validates that an external/network destination path is genuinely mounted online
/// and has not silently fallen back to a local root mount stub (e.g. `/Volumes/<Name>` on `/`).
pub fn validate_destination_volume_mount(
    dest_path: &Path,
    vol_stats: &VolumeStats,
) -> Result<(), String> {
    #[cfg(not(target_os = "macos"))]
    let _ = vol_stats;
    if let Some((mount_root, _)) = extract_external_mount_root(&dest_path.to_string_lossy()) {
        if !is_mount_root_online(&mount_root) {
            return Err(format!(
                "External destination volume '{}' is offline.",
                mount_root
            ));
        }
        #[cfg(target_os = "macos")]
        if mount_root.starts_with("/Volumes/") && vol_stats.mount_point == "/" {
            return Err(format!(
                "External destination '{}' resolved to root filesystem '/'; refusing to write to fallback local mount.",
                mount_root
            ));
        }
    }
    Ok(())
}

/// Inspects an iterator of source paths by deduplicating their external/network mount
/// roots and checking whether each mount is currently online.
pub fn check_paths_drive_status_iter<'a>(
    paths: impl IntoIterator<Item = &'a str>,
) -> TabDriveStatus {
    let mut counts_by_mount: std::collections::BTreeMap<String, (usize, bool)> =
        std::collections::BTreeMap::new();
    let mut total_checked = 0usize;

    for s in paths {
        if s.is_empty() || s.starts_with("mock://") {
            continue;
        }
        total_checked += 1;
        if let Some((mount_root, is_net)) = extract_external_mount_root(s) {
            let entry = counts_by_mount.entry(mount_root).or_insert((0, is_net));
            entry.0 += 1;
            entry.1 = entry.1 || is_net;
        }
    }

    let mut offline_mounts = Vec::new();
    let mut offline_count = 0usize;
    for (mount_point, (count, is_network_like)) in counts_by_mount {
        if !is_mount_root_online(&mount_point) {
            offline_count += count;
            offline_mounts.push(OfflineMountInfo {
                mount_point,
                affected_count: count,
                is_network_like,
            });
        }
    }

    TabDriveStatus {
        all_offline: total_checked > 0 && offline_count >= total_checked,
        offline_mounts,
        total_checked,
        offline_count,
    }
}

/// Inspect a tab's source paths by deduplicating their external/network mount roots
/// and checking whether each mount is currently online.
pub fn check_paths_drive_status<S: AsRef<str>>(paths: &[S]) -> TabDriveStatus {
    check_paths_drive_status_iter(paths.iter().map(|s| s.as_ref()))
}

#[cfg(test)]
mod mount_tests {
    use super::*;

    #[test]
    fn extracts_macos_windows_and_linux_mounts() {
        assert_eq!(
            extract_external_mount_root("/Volumes/NAS-Media/Movies/a.mp4"),
            Some(("/Volumes/NAS-Media".to_string(), true))
        );
        assert_eq!(
            extract_external_mount_root(r"\\nas-box\videos\clip.mkv"),
            Some((r"\\nas-box\videos".to_string(), true))
        );
        assert_eq!(
            extract_external_mount_root(r"Z:\Archive\clip.mp4"),
            Some((r"Z:\".to_string(), false))
        );
        assert_eq!(extract_external_mount_root(r"C:\Users\me\clip.mp4"), None);
        assert_eq!(
            extract_external_mount_root("/Users/leon/Movies/a.mp4"),
            None
        );
        assert_eq!(
            extract_external_mount_root("/mnt/nas/videos/a.mp4"),
            Some(("/mnt/nas".to_string(), true))
        );
    }

    #[test]
    fn detects_missing_volume_as_offline() {
        let paths = vec![
            "/Volumes/__media_shack_nonexistent_test_vol__/a.mp4",
            "/Volumes/__media_shack_nonexistent_test_vol__/b.mp4",
        ];
        let st = check_paths_drive_status(&paths);
        assert_eq!(st.total_checked, 2);
        assert_eq!(st.offline_count, 2);
        assert!(st.all_offline);
        assert_eq!(st.offline_mounts.len(), 1);
        assert_eq!(
            st.offline_mounts[0].mount_point,
            "/Volumes/__media_shack_nonexistent_test_vol__"
        );
    }

    #[test]
    fn normalizes_windows_explorer_paths() {
        assert_eq!(
            normalize_windows_explorer_path(Path::new(r"\\?\C:\My Videos\clip 1.mp4")),
            r"C:\My Videos\clip 1.mp4"
        );
        assert_eq!(
            normalize_windows_explorer_path(Path::new(r"\\?\UNC\nas-box\share\clip.mkv")),
            r"\\nas-box\share\clip.mkv"
        );
        assert_eq!(
            normalize_windows_explorer_path(Path::new("C:/My Videos/sub/clip.mp4")),
            r"C:\My Videos\sub\clip.mp4"
        );
    }

    #[test]
    fn fault_tolerant_replace_permanent_delete_same_path() {
        let dir = std::env::temp_dir().join(format!("ms-replace-same-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("clip.mp4");
        let staged = dir.join("clip.encoded.mp4");
        std::fs::write(&src, b"original-video-bytes-12345").unwrap();
        std::fs::write(&staged, b"encoded-smaller").unwrap();

        let backup = fault_tolerant_replace_file(
            &staged,
            &src,
            &src,
            b"encoded-smaller".len() as u64,
            None,
            false,
            false,
        )
        .expect("same-path permanent delete replace should succeed");

        assert!(backup.is_none());
        assert_eq!(std::fs::read(&src).unwrap(), b"encoded-smaller");
        assert!(!staged.exists());
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(leftovers, vec!["clip.mp4".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fault_tolerant_replace_permanent_delete_cross_extension() {
        let dir = std::env::temp_dir().join(format!("ms-replace-ext-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("clip.mov");
        let staged = dir.join("clip.staged.mp4");
        let final_path = dir.join("clip.mp4");
        std::fs::write(&src, b"original-mov-bytes-12345").unwrap();
        std::fs::write(&staged, b"encoded-mp4").unwrap();

        let backup = fault_tolerant_replace_file(
            &staged,
            &src,
            &final_path,
            b"encoded-mp4".len() as u64,
            None,
            false,
            false,
        )
        .expect("cross-extension permanent delete replace should succeed");

        assert!(backup.is_none());
        assert!(!src.exists());
        assert!(!staged.exists());
        assert_eq!(std::fs::read(&final_path).unwrap(), b"encoded-mp4");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fault_tolerant_replace_keeps_orig_backup_when_requested() {
        let dir = std::env::temp_dir().join(format!("ms-replace-bak-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("clip.mp4");
        let staged = dir.join("clip.staged.mp4");
        std::fs::write(&src, b"original-content").unwrap();
        std::fs::write(&staged, b"new-content").unwrap();

        let backup = fault_tolerant_replace_file(
            &staged,
            &src,
            &src,
            b"new-content".len() as u64,
            None,
            false,
            true,
        )
        .expect("keep_backup replace should succeed")
        .expect("backup path should be returned");

        assert_eq!(std::fs::read(&src).unwrap(), b"new-content");
        assert_eq!(std::fs::read(&backup).unwrap(), b"original-content");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn replace_staging_rejects_changed_output_without_touching_original() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("clip.mp4");
        let staged = dir.path().join("encoded.mp4");
        std::fs::write(&src, b"original-content").unwrap();
        std::fs::write(&staged, vec![41; 8 * 1024 * 1024]).unwrap();
        let saved = capture_file_identity_with_sampled_blake3(&staged, None, None).unwrap();
        let mut changed = std::fs::read(&staged).unwrap();
        let middle = changed.len() / 2;
        changed[middle] ^= 1;
        std::fs::write(&staged, &changed).unwrap();
        let error = fault_tolerant_replace_file_with_staged_check(
            &staged, &src, &src, saved.size_bytes, None, false, true, Some(&saved), None,
        ).unwrap_err();
        assert!(error.contains("Cannot verify the staged encode"), "{error}");
        assert_eq!(std::fs::read(&src).unwrap(), b"original-content");
        assert_eq!(std::fs::read(&staged).unwrap(), changed);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn exact_path_replace_refuses_another_inode_with_identical_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("original.mkv");
        let twin = dir.path().join("other-location.mkv");
        let stage = dir.path().join("encoded.stage");
        std::fs::write(&original, b"original").unwrap();
        std::fs::write(&twin, b"original").unwrap();
        std::fs::write(&stage, b"encoded").unwrap();
        let expected = super::capture_file_identity(&original).unwrap();
        let recorded = std::fs::metadata(&original).unwrap().modified().unwrap();
        std::fs::File::options().write(true).open(&twin).unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(recorded)).unwrap();
        let err = super::fault_tolerant_replace_impl(
            &stage, &twin, &twin, 7, Some(&expected), false, true, None, None, true,
        )
        .unwrap_err();
        assert!(err.contains("identity changed"), "{err}");
        assert_eq!(std::fs::read(original).unwrap(), b"original");
        assert_eq!(std::fs::read(twin).unwrap(), b"original");
        assert_eq!(std::fs::read(stage).unwrap(), b"encoded");
    }

    #[test]
    fn replacement_identity_matches_content_without_dev_or_inode_checks() {
        let a = SourceFingerprint {
            volume_id: "dev:100".to_string(),
            file_id: "dev:100:ino:42".to_string(),
            size_bytes: 4096,
            mtime_ns: 1_700_000_000_000_000_000,
            head_hash: "abc123head".to_string(),
            link_count: 1,
            sampled_blake3: Some("sample1".to_string()),
            full_blake3: Some("full1".to_string()),
        };
        // Both device ID and inode can change freely as long as content matches.
        let mut b = a.clone();
        b.volume_id = "dev:999".to_string();
        b.file_id = "dev:999:ino:88888".to_string();
        assert!(replacement_identity_matches(&a, &b));

        // Contradictory content/metadata still fails.
        let mut diff_size = b.clone();
        diff_size.size_bytes += 1;
        assert!(!replacement_identity_matches(&a, &diff_size));

        let mut diff_mtime = b.clone();
        diff_mtime.mtime_ns += 1;
        assert!(!replacement_identity_matches(&a, &diff_mtime));

        let mut diff_head = b.clone();
        diff_head.head_hash = "other".to_string();
        assert!(!replacement_identity_matches(&a, &diff_head));

        let mut diff_full = b.clone();
        diff_full.full_blake3 = Some("other-full".to_string());
        assert!(!replacement_identity_matches(&a, &diff_full));
    }
}
