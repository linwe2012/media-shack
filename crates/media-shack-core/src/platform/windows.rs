use crate::models::{DestinationCapabilities, ProcessPriority, SourceFingerprint};
use crate::platform::{PublishOutcome, VolumeStats};
use std::fs::File;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, HANDLE};
use windows_sys::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetVolumeInformationW, GetVolumePathNameW, MoveFileExW,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Power::{
    SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED,
};
use windows_sys::Win32::System::Threading::{
    CreateMutexW, OpenProcess, SetPriorityClass, BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW,
    IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, PROCESS_SET_INFORMATION,
};

use windows_sys::Win32::System::Diagnostics::Debug::{
    SetUnhandledExceptionFilter, EXCEPTION_POINTERS,
};
use windows_sys::Win32::UI::Shell::{
    ILCreateFromPathW, ILFindLastID, ILFree, SHOpenFolderAndSelectItems,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};

fn to_wide_null(s: &std::ffi::OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// Normalizes a filesystem path into a plain Win32 path suitable for Windows Shell APIs and `explorer.exe`.
///
/// Converts forward slashes to backslashes, strips verbatim `\\?\` / `\\?\UNC\` prefixes, and resolves
/// relative paths so Explorer navigates to the target folder instead of falling back to Quick Access/Home.
pub(crate) fn normalize_windows_shell_path(path: &Path) -> PathBuf {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut s = abs.to_string_lossy().replace('/', "\\");
    if let Some(rest) = s.strip_prefix("\\\\?\\UNC\\") {
        s = format!("\\\\{rest}");
    } else if let Some(rest) = s.strip_prefix("\\\\?\\") {
        s = rest.to_string();
    }
    let is_drive_root = s.len() == 3
        && s.as_bytes()[0].is_ascii_alphabetic()
        && s.as_bytes()[1] == b':'
        && s.as_bytes()[2] == b'\\';
    if !is_drive_root {
        while s.ends_with('\\') && s.len() > 3 {
            s.pop();
        }
    }
    PathBuf::from(s)
}

struct ComStaGuard(bool);

impl Drop for ComStaGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

fn reveal_via_shell_api(target: &Path, parent: Option<&Path>) -> Result<(), String> {
    let w_target = to_wide_null(target.as_os_str());
    let w_parent = parent.map(|p| to_wide_null(p.as_os_str()));

    unsafe {
        let co_hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if co_hr.is_err() {
            return Err(format!("CoInitializeEx failed: {co_hr:?}"));
        }
        let _com_guard = ComStaGuard(true);

        let pidl_target = ILCreateFromPathW(w_target.as_ptr());
        if pidl_target.is_null() {
            return Err(format!(
                "ILCreateFromPathW returned null for {}",
                target.display()
            ));
        }

        let hr = if let Some(ref w_par) = w_parent {
            let pidl_folder = ILCreateFromPathW(w_par.as_ptr());
            if pidl_folder.is_null() {
                ILFree(pidl_target);
                return Err(format!(
                    "ILCreateFromPathW returned null for parent of {}",
                    target.display()
                ));
            }
            let child = ILFindLastID(pidl_target);
            let apidl = [child.cast_const()];
            let res = SHOpenFolderAndSelectItems(pidl_folder.cast_const(), 1, apidl.as_ptr(), 0);
            ILFree(pidl_folder);
            res
        } else {
            SHOpenFolderAndSelectItems(pidl_target.cast_const(), 0, std::ptr::null(), 0)
        };

        ILFree(pidl_target);
        if hr < 0 {
            return Err(format!("SHOpenFolderAndSelectItems failed: 0x{hr:08x}"));
        }
    }

    Ok(())
}

/// Reveals `path` in Windows Explorer and selects the item inside its parent folder.
pub fn reveal_in_explorer(path: &Path) -> Result<(), String> {
    let target = normalize_windows_shell_path(path);
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf);

    let target_thread = target.clone();
    let parent_thread = parent.clone();
    // Run on a dedicated STA thread so caller apartment state (e.g. Tokio/GPUI MTA) never yields RPC_E_CHANGED_MODE.
    let shell_res = std::thread::spawn(move || {
        reveal_via_shell_api(&target_thread, parent_thread.as_deref())
    })
    .join()
    .map_err(|_| "Explorer shell reveal thread panicked".to_string())?;

    if shell_res.is_ok() {
        return Ok(());
    }

    // Fallback: quote only the path after `/select,` via `raw_arg`, never around `/select,`.
    let clean = target.to_string_lossy().replace('"', "");
    let raw = if parent.is_some() {
        format!("/select,\"{clean}\"")
    } else {
        format!("\"{clean}\"")
    };
    Command::new("explorer")
        .raw_arg(raw)
        .spawn()
        .map_err(|e| format!("Failed to reveal file in Explorer: {e}"))?;
    Ok(())
}

pub struct PowerAssertion {
    stop_signal: Arc<(Mutex<bool>, Condvar)>,
    handle: Option<JoinHandle<()>>,
}

impl PowerAssertion {
    pub fn acquire(_reason: &str) -> Result<Self, String> {
        let stop_signal = Arc::new((Mutex::new(false), Condvar::new()));
        let signal_clone = stop_signal.clone();
        let handle = std::thread::spawn(move || {
            unsafe {
                SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED);
            }
            let (lock, cv) = &*signal_clone;
            if let Ok(mut stopped) = lock.lock() {
                while !*stopped {
                    let (guard, _) = cv
                        .wait_timeout(stopped, std::time::Duration::from_secs(15))
                        .unwrap_or_else(|e| e.into_inner());
                    stopped = guard;
                    if !*stopped {
                        unsafe {
                            SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED);
                        }
                    }
                }
            }
            unsafe {
                SetThreadExecutionState(ES_CONTINUOUS);
            }
        });
        Ok(Self {
            stop_signal,
            handle: Some(handle),
        })
    }
}

impl Drop for PowerAssertion {
    fn drop(&mut self) {
        let (lock, cv) = &*self.stop_signal;
        if let Ok(mut stopped) = lock.lock() {
            *stopped = true;
            cv.notify_all();
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

pub struct InstanceLock {
    mutex_handle: HANDLE,
}

unsafe impl Send for InstanceLock {}
unsafe impl Sync for InstanceLock {}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        if !self.mutex_handle.is_null() {
            unsafe {
                CloseHandle(self.mutex_handle);
            }
        }
    }
}

fn instance_mutex_name(app_data_dir: &Path) -> String {
    let _ = std::fs::create_dir_all(app_data_dir);
    let canonical =
        std::fs::canonicalize(app_data_dir).unwrap_or_else(|_| app_data_dir.to_path_buf());
    let normalized = canonical.to_string_lossy().to_ascii_lowercase();
    let digest = blake3::hash(normalized.as_bytes()).to_hex();
    format!("Local\\MediaShackInstance_{}", &digest[..24])
}

/// Acquires a single-instance named mutex scoped to `app_data_dir`, so GPUI, Tauri, and
/// separate portable installs with distinct data directories can run side-by-side.
pub fn acquire_instance_lock(app_data_dir: &Path) -> Result<InstanceLock, String> {
    let mutex_name = instance_mutex_name(app_data_dir);
    let name = to_wide_null(std::ffi::OsStr::new(&mutex_name));
    let h = unsafe { CreateMutexW(std::ptr::null(), 1, name.as_ptr()) };
    if h.is_null() {
        return Err(format!(
            "CreateMutexW failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    if unsafe { windows_sys::Win32::Foundation::GetLastError() } == ERROR_ALREADY_EXISTS {
        unsafe { CloseHandle(h) };
        return Err("Another Media Shack instance is already running.".to_string());
    }
    Ok(InstanceLock { mutex_handle: h })
}

/// Displays a native modal error dialog so GUI-subsystem startup failures are visible.
pub fn show_fatal_error(title: &str, message: &str) {
    let w_title = to_wide_null(std::ffi::OsStr::new(title));
    let w_message = to_wide_null(std::ffi::OsStr::new(message));
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            w_message.as_ptr(),
            w_title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

static CRASH_LOG_PATH: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
static SEH_DIALOG_SHOWN: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn unhandled_exception_filter(
    exception_info: *const EXCEPTION_POINTERS,
) -> i32 {
    const EXCEPTION_EXECUTE_HANDLER: i32 = 1;
    let (code, flags, addr) = if !exception_info.is_null() {
        let rec = (*exception_info).ExceptionRecord;
        if !rec.is_null() {
            (
                (*rec).ExceptionCode as u32,
                (*rec).ExceptionFlags,
                (*rec).ExceptionAddress as usize,
            )
        } else {
            (0, 0, 0)
        }
    } else {
        (0, 0, 0)
    };

    let msg = format!(
        "Unhandled Windows native exception: code=0x{code:08X} flags=0x{flags:08X} address=0x{addr:016X}\n"
    );
    eprintln!("[media-shack] {msg}");
    if let Some(log_path) = CRASH_LOG_PATH.get() {
        let _ = std::fs::write(log_path, &msg);
        if !SEH_DIALOG_SHOWN.swap(true, Ordering::SeqCst) {
            let dialog = format!("{msg}\nCrash log written to:\n{}", log_path.display());
            show_fatal_error("Media Shack GPUI — Native Crash", &dialog);
        }
    } else if !SEH_DIALOG_SHOWN.swap(true, Ordering::SeqCst) {
        show_fatal_error("Media Shack GPUI — Native Crash", &msg);
    }
    EXCEPTION_EXECUTE_HANDLER
}

/// Registers a Windows top-level unhandled exception filter that logs native crashes and
/// displays a modal dialog so GUI-subsystem crashes never disappear silently.
pub fn install_unhandled_exception_logger(log_path: &Path) {
    let _ = CRASH_LOG_PATH.set(log_path.to_path_buf());
    unsafe {
        SetUnhandledExceptionFilter(Some(unhandled_exception_filter));
    }
}

pub fn apply_process_priority(pid: u32, priority: ProcessPriority) -> Result<(), String> {
    let class = match priority {
        ProcessPriority::Background => IDLE_PRIORITY_CLASS,
        ProcessPriority::BelowNormal => BELOW_NORMAL_PRIORITY_CLASS,
        ProcessPriority::Normal => NORMAL_PRIORITY_CLASS,
    };
    let h = unsafe { OpenProcess(PROCESS_SET_INFORMATION, 0, pid) };
    if h.is_null() {
        return Err(format!(
            "OpenProcess failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    let ok = unsafe { SetPriorityClass(h, class) };
    unsafe { CloseHandle(h) };
    if ok == 0 {
        return Err(format!(
            "SetPriorityClass failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}

pub fn apply_process_group_priority(pid: u32, priority: ProcessPriority) -> Result<(), String> {
    apply_process_priority(pid, priority)
}

pub struct SupervisedChild {
    pub child: Child,
    pub stdin: Option<ChildStdin>,
    pub stdout: Option<ChildStdout>,
    pub stderr: Option<ChildStderr>,
    job_handle: HANDLE,
}

unsafe impl Send for SupervisedChild {}

impl Drop for SupervisedChild {
    fn drop(&mut self) {
        if !self.job_handle.is_null() {
            unsafe {
                CloseHandle(self.job_handle);
            }
        }
    }
}

impl SupervisedChild {
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn kill_group(&mut self) {
        let _ = self.child.kill();
    }
}

pub fn spawn_supervised_ffmpeg(
    ffmpeg_path: &Path,
    args: &[String],
    priority: ProcessPriority,
) -> Result<SupervisedChild, String> {
    let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if job.is_null() {
        return Err(format!(
            "CreateJobObjectW failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    let set_ok = unsafe {
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const _,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    };
    if set_ok == 0 {
        unsafe { CloseHandle(job) };
        return Err("SetInformationJobObject failed".to_string());
    }

    let mut cmd = Command::new(ffmpeg_path);
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            unsafe { CloseHandle(job) };
            return Err(format!("Failed to spawn ffmpeg: {e}"));
        }
    };

    let proc_handle = child.as_raw_handle() as HANDLE;
    unsafe {
        let _ = AssignProcessToJobObject(job, proc_handle);
    }
    let _ = apply_process_priority(child.id(), priority);

    let stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    Ok(SupervisedChild {
        child,
        stdin,
        stdout,
        stderr,
        job_handle: job,
    })
}

pub fn run_supervisor_entrypoint(_args: &[String]) -> i32 {
    0
}

pub fn disk_space_for_path(path: &Path) -> Result<VolumeStats, String> {
    let existing = nearest_existing_ancestor(path)
        .ok_or_else(|| format!("No existing ancestor for {}", path.display()))?;
    let wide = to_wide_null(existing.as_os_str());
    let mut vol_root = vec![0u16; 260];
    let ok = unsafe { GetVolumePathNameW(wide.as_ptr(), vol_root.as_mut_ptr(), vol_root.len() as u32) };
    if ok == 0 {
        return Err(format!(
            "GetVolumePathNameW failed: {}",
            std::io::Error::last_os_error()
        ));
    }

    let mut serial: u32 = 0;
    let info_ok = unsafe {
        GetVolumeInformationW(
            vol_root.as_ptr(),
            std::ptr::null_mut(),
            0,
            &mut serial,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
        )
    };
    if info_ok == 0 {
        return Err(format!(
            "GetVolumeInformationW failed: {}",
            std::io::Error::last_os_error()
        ));
    }

    let mut avail: u64 = 0;
    let mut total: u64 = 0;
    let space_ok = unsafe {
        GetDiskFreeSpaceExW(
            vol_root.as_ptr(),
            &mut avail,
            &mut total,
            std::ptr::null_mut(),
        )
    };
    if space_ok == 0 {
        return Err(format!(
            "GetDiskFreeSpaceExW failed: {}",
            std::io::Error::last_os_error()
        ));
    }

    let end = vol_root.iter().position(|&c| c == 0).unwrap_or(vol_root.len());
    let mount_point = String::from_utf16_lossy(&vol_root[..end]);

    Ok(VolumeStats {
        volume_id: format!("vol:{serial:08x}"),
        mount_point,
        free_bytes: avail,
        total_bytes: total,
    })
}

fn nearest_existing_ancestor(path: &Path) -> Option<PathBuf> {
    let mut cur = path.to_path_buf();
    loop {
        if cur.exists() {
            return Some(cur);
        }
        if !cur.pop() {
            return None;
        }
    }
}

pub fn atomic_publish_no_replace(staged_path: &Path, final_path: &Path) -> PublishOutcome {
    if let Some(parent) = final_path.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            return PublishOutcome::Error(format!("Failed to create destination directory: {e}"));
        }
    }
    if let Ok(f) = File::open(staged_path) {
        let _ = f.sync_all();
    }
    let w_src = to_wide_null(staged_path.as_os_str());
    let w_dst = to_wide_null(final_path.as_os_str());
    // MoveFileExW without MOVEFILE_REPLACE_EXISTING fails if target exists
    let ok = unsafe { MoveFileExW(w_src.as_ptr(), w_dst.as_ptr(), 0) };
    if ok != 0 {
        return PublishOutcome::Published;
    }
    let err = std::io::Error::last_os_error();
    if err.kind() == std::io::ErrorKind::AlreadyExists || err.raw_os_error() == Some(183) || err.raw_os_error() == Some(80) {
        return PublishOutcome::DestinationExists;
    }
    PublishOutcome::Error(format!("MoveFileExW failed: {err}"))
}

/// Platform guarantee on Windows:
/// Legacy `SHFileOperationW(FOF_ALLOWUNDO)` requests Recycle Bin only on a best-effort basis and can
/// silently permanently delete when Recycle Bin is disabled or the file exceeds bin capacity, and cannot
/// bind directly to a verified open handle against concurrent ancestor renames.
/// Until handle-verified recoverable-only `IFileOperation` (`FOFX_RECYCLEONDELETE`) + Recycle Bin
/// policy verification is enabled on Windows, fail closed and keep original files intact.
pub fn check_trash_support(_path: &Path) -> Result<bool, String> {
    Err("Recoverable-only OS Trash is disabled on Windows until strict Recycle Bin policy and FOFX_RECYCLEONDELETE enforcement are enabled; keeping original files intact.".to_string())
}

pub fn move_to_recoverable_trash_verified(
    source_path: &Path,
    expected: &SourceFingerprint,
) -> Result<(), String> {
    let _ = (source_path, expected);
    Err("Recoverable-only OS Trash is disabled on Windows until strict Recycle Bin policy and FOFX_RECYCLEONDELETE enforcement are enabled; original file preserved.".to_string())
}

pub fn destination_capabilities(path: &Path) -> Result<DestinationCapabilities, String> {
    let existing = nearest_existing_ancestor(path)
        .ok_or_else(|| format!("Path does not exist: {}", path.display()))?;
    let w_path = to_wide_null(existing.as_os_str());
    let mut vol_root = vec![0u16; 260];
    let ok = unsafe { GetVolumePathNameW(w_path.as_ptr(), vol_root.as_mut_ptr(), vol_root.len() as u32) };
    if ok == 0 {
        return Err(format!(
            "GetVolumePathNameW failed: {}",
            std::io::Error::last_os_error()
        ));
    }

    let mut flags: u32 = 0;
    let mut fs_buf = vec![0u16; 64];
    let info_ok = unsafe {
        GetVolumeInformationW(
            vol_root.as_ptr(),
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut flags,
            fs_buf.as_mut_ptr(),
            fs_buf.len() as u32,
        )
    };
    if info_ok == 0 {
        return Err(format!(
            "GetVolumeInformationW failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    const FILE_READ_ONLY_VOLUME: u32 = 0x0008_0000;
    let fs_end = fs_buf.iter().position(|&c| c == 0).unwrap_or(fs_buf.len());
    let fs_type = String::from_utf16_lossy(&fs_buf[..fs_end]).to_ascii_lowercase();
    let mp_end = vol_root.iter().position(|&c| c == 0).unwrap_or(vol_root.len());
    let mount_point = String::from_utf16_lossy(&vol_root[..mp_end]);
    let is_local = !mount_point.starts_with("\\\\");
    let is_read_only = (flags & FILE_READ_ONLY_VOLUME) != 0;
    let is_writable = !is_read_only
        && std::fs::metadata(&existing)
            .map(|m| !m.permissions().readonly())
            .unwrap_or(true);
    let trash_note = check_trash_support(path).err();

    Ok(DestinationCapabilities {
        fs_type,
        mount_point,
        is_local,
        is_read_only,
        is_writable,
        supports_atomic_no_replace: !is_read_only,
        supports_trash: false,
        trash_note,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instance_lock_allows_distinct_data_dirs_and_blocks_duplicate() {
        let dir_a = tempfile::tempdir().expect("tempdir a");
        let dir_b = tempfile::tempdir().expect("tempdir b");

        let lock_a = acquire_instance_lock(dir_a.path()).expect("first lock for dir_a");
        let dup_a = acquire_instance_lock(dir_a.path());
        assert!(dup_a.is_err(), "second lock on same data dir must fail");

        let lock_b = acquire_instance_lock(dir_b.path())
            .expect("lock on distinct data dir must succeed concurrently");
        drop(lock_b);
        drop(lock_a);
    }

    #[test]
    fn normalize_windows_shell_path_strips_verbatim_and_fixes_slashes() {
        assert_eq!(
            normalize_windows_shell_path(Path::new(r"\\?\D:\p2\Afternoon\Dirty Fuckers.mkv")),
            PathBuf::from(r"D:\p2\Afternoon\Dirty Fuckers.mkv")
        );
        assert_eq!(
            normalize_windows_shell_path(Path::new(r"\\?\UNC\nas\media\video with spaces.mkv")),
            PathBuf::from(r"\\nas\media\video with spaces.mkv")
        );
        assert_eq!(
            normalize_windows_shell_path(Path::new("D:/p2/Afternoon/clip, one.mkv")),
            PathBuf::from(r"D:\p2\Afternoon\clip, one.mkv")
        );
        assert_eq!(
            normalize_windows_shell_path(Path::new(r"D:\")),
            PathBuf::from(r"D:\")
        );
    }

    #[test]
    fn shell_pidl_resolves_paths_with_spaces_commas_and_brackets() {
        let root = tempfile::tempdir().expect("tempdir");
        let folder = root.path().join("Media Output, Folder");
        std::fs::create_dir_all(&folder).expect("create folder");
        let file = folder.join("[Tag] Sample (Alice, Bob) 1080p.mkv");
        std::fs::write(&file, b"test").expect("write file");

        let normalized = normalize_windows_shell_path(&file);
        std::thread::spawn(move || {
            let parent = normalized.parent().expect("parent");
            let w_target = to_wide_null(normalized.as_os_str());
            let w_parent = to_wide_null(parent.as_os_str());

            unsafe {
                let co_hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                assert!(co_hr.is_ok(), "CoInitializeEx failed: {co_hr:?}");
                let _com_guard = ComStaGuard(true);

                let pidl_target = ILCreateFromPathW(w_target.as_ptr());
                assert!(!pidl_target.is_null(), "ILCreateFromPathW target failed");
                let pidl_parent = ILCreateFromPathW(w_parent.as_ptr());
                assert!(!pidl_parent.is_null(), "ILCreateFromPathW parent failed");
                let child = ILFindLastID(pidl_target);
                assert!(!child.is_null(), "ILFindLastID returned null");

                ILFree(pidl_parent);
                ILFree(pidl_target);
            }
        })
        .join()
        .expect("shell PIDL test thread");
    }
}
