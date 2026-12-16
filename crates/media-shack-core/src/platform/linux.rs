use crate::models::{DestinationCapabilities, ProcessPriority, SourceFingerprint};
use crate::platform::common::{
    compute_full_blake3, compute_head_tail_hash, is_cargo_test_executable,
    verify_no_symlink_ancestors_impl,
};
use crate::platform::{PublishOutcome, VolumeStats};
use std::ffi::CString;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::MetadataExt;
use std::os::unix::io::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, Stdio};

pub struct PowerAssertion;

impl PowerAssertion {
    pub fn acquire(_reason: &str) -> Result<Self, String> {
        Ok(Self)
    }
}

pub struct InstanceLock {
    _file: File,
}

pub fn acquire_instance_lock(app_data_dir: &Path) -> Result<InstanceLock, String> {
    std::fs::create_dir_all(app_data_dir).map_err(|e| e.to_string())?;
    let lock_path = app_data_dir.join("media_shack.lock");
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .open(&lock_path)
        .map_err(|e| format!("Failed to open instance lock: {e}"))?;
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc != 0 {
        return Err("Another Media Shack instance is already running.".to_string());
    }
    Ok(InstanceLock { _file: file })
}

pub fn apply_process_priority(pid: u32, priority: ProcessPriority) -> Result<(), String> {
    let nice_val: libc::c_int = match priority {
        ProcessPriority::Background => 10,
        ProcessPriority::BelowNormal => 5,
        ProcessPriority::Normal => 0,
    };
    let rc = unsafe { libc::setpriority(libc::PRIO_PROCESS, pid as libc::id_t, nice_val) };
    if rc != 0 {
        return Err(format!(
            "setpriority(pid={pid}, nice={nice_val}) failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}

pub fn apply_process_group_priority(
    pgid_or_pid: u32,
    priority: ProcessPriority,
) -> Result<(), String> {
    let nice_val: libc::c_int = match priority {
        ProcessPriority::Background => 10,
        ProcessPriority::BelowNormal => 5,
        ProcessPriority::Normal => 0,
    };
    let rc_grp = unsafe { libc::setpriority(libc::PRIO_PGRP, pgid_or_pid as libc::id_t, nice_val) };
    let rc_proc =
        unsafe { libc::setpriority(libc::PRIO_PROCESS, pgid_or_pid as libc::id_t, nice_val) };
    if rc_grp != 0 && rc_proc != 0 {
        return Err(format!(
            "setpriority(pgid={pgid_or_pid}, nice={nice_val}) failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}

pub struct SupervisedChild {
    pub child: Child,
    pub stdin: Option<ChildStdin>,
    pub stdout: Option<ChildStdout>,
    pub stderr: Option<ChildStderr>,
    _control_pipe_write: Option<File>,
    pgid: i32,
}

impl SupervisedChild {
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn suspend_group(&mut self) -> Result<(), String> {
        if let Some(ref mut pipe) = self._control_pipe_write {
            pipe.write_all(b"S")
                .and_then(|_| pipe.flush())
                .map_err(|e| format!("Failed sending suspend signal to supervisor: {e}"))?;
            return Ok(());
        }
        if self.pgid > 0 {
            let rc = unsafe { libc::kill(-self.pgid, libc::SIGSTOP) };
            if rc != 0 {
                return Err(format!("SIGSTOP failed: {}", std::io::Error::last_os_error()));
            }
        }
        Ok(())
    }

    pub fn resume_group(&mut self) -> Result<(), String> {
        if let Some(ref mut pipe) = self._control_pipe_write {
            pipe.write_all(b"R")
                .and_then(|_| pipe.flush())
                .map_err(|e| format!("Failed sending resume signal to supervisor: {e}"))?;
            return Ok(());
        }
        if self.pgid > 0 {
            let rc = unsafe { libc::kill(-self.pgid, libc::SIGCONT) };
            if rc != 0 {
                return Err(format!("SIGCONT failed: {}", std::io::Error::last_os_error()));
            }
        }
        Ok(())
    }

    pub fn kill_group(&mut self) {
        if let Err(e) = self.resume_group() {
            eprintln!("[media-shack] resume_group before kill_group failed: {e}");
        }
        // Close the supervisor control pipe first so the live supervisor receives EOF and
        // terminates ffmpeg's separate process group (-child_pid) cleanly without orphaning it.
        if let Some(control_pipe) = self._control_pipe_write.take() {
            drop(control_pipe);
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
            while std::time::Instant::now() < deadline {
                match self.child.try_wait() {
                    Ok(Some(_)) => return,
                    Ok(None) => std::thread::sleep(std::time::Duration::from_millis(15)),
                    Err(_) => break,
                }
            }
        }
        if self.pgid > 0 {
            unsafe {
                libc::kill(-self.pgid, libc::SIGCONT);
                libc::kill(-self.pgid, libc::SIGKILL);
            }
        }
        match self.child.kill() {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::InvalidInput => {}
            Err(e) => eprintln!("[media-shack] child.kill() failed: {e}"),
        }
    }
}

pub fn spawn_supervised_ffmpeg(
    ffmpeg_path: &Path,
    args: &[String],
    priority: ProcessPriority,
) -> Result<SupervisedChild, String> {
    let mut fds: [RawFd; 2] = [0; 2];
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(format!(
            "pipe() failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    let read_fd = fds[0];
    let write_fd = fds[1];

    unsafe {
        libc::fcntl(write_fd, libc::F_SETFD, libc::FD_CLOEXEC);
        libc::fcntl(read_fd, libc::F_SETFD, 0);
    }

    let mut exe = std::env::current_exe().map_err(|e| format!("current_exe error: {e}"))?;
    let mut use_supervisor = true;
    let is_cargo_test_bin = is_cargo_test_executable(&exe);
    if is_cargo_test_bin {
        if let Some(candidate) = exe
            .ancestors()
            .skip(1)
            .take(5)
            .map(|p| p.join("media-shack"))
            .find(|c| c.is_file())
        {
            exe = candidate;
        } else {
            use_supervisor = false;
        }
    }

    let nice_val: i32 = match priority {
        ProcessPriority::Background => 10,
        ProcessPriority::BelowNormal => 5,
        ProcessPriority::Normal => 0,
    };
    let mut cmd = if use_supervisor {
        let mut c = Command::new(&exe);
        c.arg("--supervise-ffmpeg")
            .arg(read_fd.to_string())
            .arg(nice_val.to_string())
            .arg(ffmpeg_path)
            .args(args);
        c
    } else {
        let mut c = Command::new(ffmpeg_path);
        c.args(args);
        c
    };
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    unsafe {
        cmd.pre_exec(|| {
            libc::setpgid(0, 0);
            Ok(())
        });
    }

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            unsafe {
                libc::close(read_fd);
                libc::close(write_fd);
            }
            return Err(format!("Failed to spawn FFmpeg supervisor: {e}"));
        }
    };

    unsafe {
        libc::close(read_fd);
    }
    let control_write = if use_supervisor {
        Some(unsafe { File::from_raw_fd(write_fd) })
    } else {
        unsafe {
            libc::close(write_fd);
        }
        None
    };
    let pgid = child.id() as i32;
    let stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    Ok(SupervisedChild {
        child,
        stdin,
        stdout,
        stderr,
        _control_pipe_write: control_write,
        pgid,
    })
}

pub fn run_supervisor_entrypoint(args: &[String]) -> i32 {
    if args.len() < 4 {
        return 2;
    }
    let control_fd: RawFd = match args[0].parse() {
        Ok(fd) => fd,
        Err(_) => return 2,
    };
    let nice_val: i32 = args[1].parse().unwrap_or(10);
    let ffmpeg_path = &args[2];
    let ffmpeg_args = &args[3..];

    let mut cmd = Command::new(ffmpeg_path);
    cmd.args(ffmpeg_args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());

    unsafe {
        cmd.pre_exec(move || {
            libc::setpgid(0, 0);
            libc::setpriority(libc::PRIO_PROCESS, 0, nice_val);
            Ok(())
        });
    }

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Supervisor failed to spawn {ffmpeg_path}: {e}");
            return 127;
        }
    };

    let child_pid = child.id() as i32;
    std::thread::spawn(move || {
        let mut pipe_file = unsafe { File::from_raw_fd(control_fd) };
        let mut buf = [0u8; 16];
        loop {
            match pipe_file.read(&mut buf) {
                Ok(0) | Err(_) => {
                    unsafe {
                        libc::kill(child_pid, libc::SIGCONT);
                        if child_pid > 1 {
                            libc::kill(-child_pid, libc::SIGCONT);
                        }
                        libc::kill(child_pid, libc::SIGTERM);
                        if child_pid > 1 {
                            libc::kill(-child_pid, libc::SIGTERM);
                        }
                    }
                    std::thread::sleep(std::time::Duration::from_millis(150));
                    unsafe {
                        libc::kill(child_pid, libc::SIGKILL);
                        if child_pid > 1 {
                            libc::kill(-child_pid, libc::SIGKILL);
                        }
                    }
                    std::process::exit(143);
                }
                Ok(n) => {
                    for &b in &buf[..n] {
                        match b {
                            b'S' => unsafe {
                                libc::kill(child_pid, libc::SIGSTOP);
                                if child_pid > 1 {
                                    libc::kill(-child_pid, libc::SIGSTOP);
                                }
                            },
                            b'R' => unsafe {
                                libc::kill(child_pid, libc::SIGCONT);
                                if child_pid > 1 {
                                    libc::kill(-child_pid, libc::SIGCONT);
                                }
                            },
                            _ => {}
                        }
                    }
                }
            }
        }
    });

    match child.wait() {
        Ok(status) => status.code().unwrap_or(1),
        Err(_) => 1,
    }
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

fn mount_info_for_path(existing: &Path) -> (String, String) {
    let canonical = existing
        .canonicalize()
        .unwrap_or_else(|_| existing.to_path_buf());
    let path_str = canonical.to_string_lossy();
    let Ok(mounts) = std::fs::read_to_string("/proc/self/mounts") else {
        return ("/".to_string(), "unknown".to_string());
    };
    let mut best_mount = "/".to_string();
    let mut best_fs = "unknown".to_string();
    for line in mounts.lines() {
        let mut parts = line.split_whitespace();
        let _dev = parts.next();
        let Some(mnt) = parts.next() else {
            continue;
        };
        let Some(fs) = parts.next() else {
            continue;
        };
        let unescaped = mnt.replace("\\040", " ");
        let matches = unescaped == "/"
            || path_str == unescaped
            || path_str.starts_with(&format!("{unescaped}/"));
        if matches && unescaped.len() >= best_mount.len() {
            best_mount = unescaped;
            best_fs = fs.to_ascii_lowercase();
        }
    }
    (best_mount, best_fs)
}

fn is_network_fs(fs_type: &str) -> bool {
    matches!(
        fs_type,
        "nfs" | "nfs4" | "cifs" | "smb" | "smb2" | "smbfs" | "fuse.sshfs" | "9p"
    )
}

pub fn disk_space_for_path(path: &Path) -> Result<VolumeStats, String> {
    let existing = nearest_existing_ancestor(path)
        .ok_or_else(|| format!("No existing ancestor for {}", path.display()))?;
    let c_path = CString::new(existing.as_os_str().as_encoded_bytes())
        .map_err(|_| "Path contains NUL".to_string())?;

    let mut svfs: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c_path.as_ptr(), &mut svfs) } != 0 {
        return Err(format!(
            "statvfs failed on {}: {}",
            existing.display(),
            std::io::Error::last_os_error()
        ));
    }

    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::stat(c_path.as_ptr(), &mut st) } != 0 {
        return Err(format!(
            "stat failed on {}: {}",
            existing.display(),
            std::io::Error::last_os_error()
        ));
    }

    let (mount_point, _) = mount_info_for_path(&existing);
    let frsize = if svfs.f_frsize > 0 {
        svfs.f_frsize as u64
    } else {
        svfs.f_bsize as u64
    };
    let free_bytes = (svfs.f_bavail as u64).saturating_mul(frsize);
    let total_bytes = (svfs.f_blocks as u64).saturating_mul(frsize);
    let volume_id = format!("dev:{}", st.st_dev);

    Ok(VolumeStats {
        volume_id,
        mount_point,
        free_bytes,
        total_bytes,
    })
}

#[must_use = "PublishOutcome must be handled; never silently discard publish results"]
pub fn atomic_publish_no_replace(staged_path: &Path, final_path: &Path) -> PublishOutcome {
    if let Some(parent) = final_path.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            return PublishOutcome::Error(format!("Failed to create destination directory: {e}"));
        }
    }
    if let Err(e) = File::open(staged_path).and_then(|f| f.sync_all()) {
        eprintln!(
            "[media-shack] sync_all failed for staged file {}: {e}",
            staged_path.display()
        );
    }

    let Ok(c_src) = CString::new(staged_path.as_os_str().as_encoded_bytes()) else {
        return PublishOutcome::Error("Staged path contains NUL".to_string());
    };
    let Ok(c_dst) = CString::new(final_path.as_os_str().as_encoded_bytes()) else {
        return PublishOutcome::Error("Final path contains NUL".to_string());
    };

    let rc = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            c_src.as_ptr(),
            libc::AT_FDCWD,
            c_dst.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if rc == 0 {
        if let Some(parent) = final_path.parent() {
            let sync_res = File::open(parent).and_then(|dir_f| dir_f.sync_all());
            if let Err(e) = sync_res {
                eprintln!(
                    "[media-shack] sync_all failed for parent dir {}: {e}",
                    parent.display()
                );
            }
        }
        return PublishOutcome::Published;
    }

    let err = std::io::Error::last_os_error();
    let raw = err.raw_os_error().unwrap_or(0);
    if raw == libc::EEXIST {
        return PublishOutcome::DestinationExists;
    }
    if matches!(raw, libc::ENOSYS | libc::EINVAL | libc::EOPNOTSUPP) {
        if std::fs::hard_link(staged_path, final_path).is_ok() {
            if let Err(e) = std::fs::remove_file(staged_path) {
                eprintln!(
                    "[media-shack] remove_file failed for staged path {}: {e}",
                    staged_path.display()
                );
            }
            return PublishOutcome::Published;
        }
        let link_err = std::io::Error::last_os_error();
        if link_err.raw_os_error() == Some(libc::EEXIST) {
            return PublishOutcome::DestinationExists;
        }
        return PublishOutcome::Error(format!(
            "Atomic no-replace publish unsupported on destination filesystem: {link_err}"
        ));
    }
    PublishOutcome::Error(format!("Atomic publish failed: {err}"))
}

fn xdg_trash_dir() -> Option<PathBuf> {
    if let Ok(data_home) = std::env::var("XDG_DATA_HOME") {
        let p = PathBuf::from(data_home).join("Trash");
        return Some(p);
    }
    std::env::var("HOME")
        .ok()
        .map(|h| PathBuf::from(h).join(".local").join("share").join("Trash"))
}

pub fn check_trash_support(path: &Path) -> Result<bool, String> {
    let existing = nearest_existing_ancestor(path)
        .ok_or_else(|| format!("Path does not exist: {}", path.display()))?;
    let c_path = CString::new(existing.as_os_str().as_encoded_bytes())
        .map_err(|_| "Path contains NUL".to_string())?;
    let mut svfs: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c_path.as_ptr(), &mut svfs) } != 0 {
        return Err(format!(
            "statvfs failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    if (svfs.f_flag & libc::ST_RDONLY) != 0 {
        return Err("Volume is read-only; Trash is unavailable.".to_string());
    }
    let (_, fs_type) = mount_info_for_path(&existing);
    if is_network_fs(&fs_type) {
        return Err(format!(
            "Network filesystem ({fs_type}) does not guarantee recoverable OS Trash."
        ));
    }
    if xdg_trash_dir().is_none() {
        return Err(
            "HOME / XDG_DATA_HOME is not set; XDG Trash directory unavailable.".to_string(),
        );
    }
    Ok(true)
}

pub fn destination_capabilities(path: &Path) -> Result<DestinationCapabilities, String> {
    let existing = nearest_existing_ancestor(path)
        .ok_or_else(|| format!("Path does not exist: {}", path.display()))?;
    let c_path = CString::new(existing.as_os_str().as_encoded_bytes())
        .map_err(|_| "Path contains NUL".to_string())?;
    let mut svfs: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c_path.as_ptr(), &mut svfs) } != 0 {
        return Err(format!(
            "statvfs failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    let (mount_point, fs_type) = mount_info_for_path(&existing);
    let is_local = !is_network_fs(&fs_type);
    let is_read_only = (svfs.f_flag & libc::ST_RDONLY) != 0;
    let is_writable = !is_read_only && unsafe { libc::access(c_path.as_ptr(), libc::W_OK) } == 0;
    let supports_atomic_no_replace = is_local && !is_read_only;
    let (supports_trash, trash_note) = match check_trash_support(path) {
        Ok(true) => (true, None),
        Ok(false) => (
            false,
            Some("Recoverable Trash is unavailable on this volume.".to_string()),
        ),
        Err(e) => (false, Some(e)),
    };

    Ok(DestinationCapabilities {
        fs_type,
        mount_point,
        is_local,
        is_read_only,
        is_writable,
        supports_atomic_no_replace,
        supports_trash,
        trash_note,
        replace_backup: None,
    })
}

pub fn move_to_recoverable_trash_verified(
    source_path: &Path,
    expected: &SourceFingerprint,
) -> Result<(), String> {
    if !check_trash_support(source_path)? {
        return Err("Recoverable OS Trash is not supported on this volume.".to_string());
    }
    if expected.link_count > 1 {
        return Err(
            "Ambiguous hard-linked file (link count > 1) excluded from automatic Trash."
                .to_string(),
        );
    }
    verify_no_symlink_ancestors_impl(source_path)?;

    let parent = source_path
        .parent()
        .ok_or_else(|| "Source path has no parent directory.".to_string())?;
    let basename = source_path
        .file_name()
        .ok_or_else(|| "Source path has no filename.".to_string())?;
    let c_parent = CString::new(parent.as_os_str().as_encoded_bytes())
        .map_err(|_| "Parent path contains NUL".to_string())?;
    let c_base = CString::new(basename.as_encoded_bytes())
        .map_err(|_| "Filename contains NUL".to_string())?;

    let dir_fd = unsafe {
        libc::open(
            c_parent.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if dir_fd < 0 {
        return Err(format!(
            "Failed safe parent open (O_NOFOLLOW) on {}: {}",
            parent.display(),
            std::io::Error::last_os_error()
        ));
    }
    let _dir_guard = unsafe { File::from_raw_fd(dir_fd) };

    let fd = unsafe {
        libc::openat(
            dir_fd,
            c_base.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(format!(
            "Failed safe openat (O_NOFOLLOW) on {}: {}",
            source_path.display(),
            std::io::Error::last_os_error()
        ));
    }
    let mut file = unsafe { File::from_raw_fd(fd) };

    let resolved_path = std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))
        .map_err(|e| format!("Failed resolving /proc/self/fd path: {e}"))?;
    let canonical_expected = source_path
        .canonicalize()
        .map_err(|e| format!("Canonicalize failed: {e}"))?;
    if resolved_path != canonical_expected {
        return Err("Source path substitution detected before Trash operation.".to_string());
    }

    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(file.as_raw_fd(), &mut st) } != 0 {
        return Err(format!("fstat failed: {}", std::io::Error::last_os_error()));
    }
    if (st.st_mode & libc::S_IFMT) != libc::S_IFREG {
        return Err("Target is not a regular file.".to_string());
    }
    let actual_file_id = format!("dev:{}:ino:{}", st.st_dev, st.st_ino);
    let actual_vol_id = format!("dev:{}", st.st_dev);
    if actual_vol_id != expected.volume_id || actual_file_id != expected.file_id {
        return Err(format!(
            "Source file identity changed (expected {}, got {actual_file_id}).",
            expected.file_id
        ));
    }

    let meta = file.metadata().map_err(|e| e.to_string())?;
    if meta.nlink() > 1 {
        return Err("Source gained extra hard links; keeping original.".to_string());
    }
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0);
    if meta.len() != expected.size_bytes || mtime_ns != expected.mtime_ns {
        return Err("Source file size or mtime changed since verification.".to_string());
    }
    let hash = compute_head_tail_hash(&mut file, meta.len())?;
    if hash != expected.head_hash {
        return Err("Source file content fingerprint changed.".to_string());
    }
    if let Some(ref exp_b3) = expected.full_blake3 {
        let actual_b3 = compute_full_blake3(&mut file)?;
        if &actual_b3 != exp_b3 {
            return Err("Source full BLAKE3 content hash changed before Trash.".to_string());
        }
    }

    let trash_root = xdg_trash_dir().ok_or_else(|| "XDG Trash dir unavailable".to_string())?;
    let files_dir = trash_root.join("files");
    let info_dir = trash_root.join("info");
    std::fs::create_dir_all(&files_dir)
        .map_err(|e| format!("Failed to create XDG Trash files dir: {e}"))?;
    std::fs::create_dir_all(&info_dir)
        .map_err(|e| format!("Failed to create XDG Trash info dir: {e}"))?;

    let base_name = basename.to_string_lossy();
    let deletion_date = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S").to_string();
    let mut attempt: u32 = 0;
    loop {
        let candidate_name = if attempt == 0 {
            base_name.to_string()
        } else {
            format!("{base_name}.{attempt}")
        };
        let info_path = info_dir.join(format!("{candidate_name}.trashinfo"));
        let dest_path = files_dir.join(&candidate_name);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&info_path)
        {
            Ok(mut info_file) => {
                let contents = format!(
                    "[Trash Info]\nPath={}\nDeletionDate={deletion_date}\n",
                    canonical_expected.to_string_lossy()
                );
                if let Err(e) = info_file.write_all(contents.as_bytes()) {
                    if let Err(rm_err) = std::fs::remove_file(&info_path) {
                        eprintln!(
                            "[media-shack] failed removing trashinfo {} after write error: {rm_err}",
                            info_path.display()
                        );
                    }
                    return Err(format!("Failed writing trashinfo: {e}"));
                }
                match atomic_publish_no_replace(&resolved_path, &dest_path) {
                    PublishOutcome::Published => return Ok(()),
                    PublishOutcome::DestinationExists => {
                        if let Err(rm_err) = std::fs::remove_file(&info_path) {
                            eprintln!(
                                "[media-shack] failed removing colliding trashinfo {}: {rm_err}",
                                info_path.display()
                            );
                        }
                        attempt += 1;
                    }
                    PublishOutcome::Error(err) => {
                        if let Err(rm_err) = std::fs::remove_file(&info_path) {
                            eprintln!(
                                "[media-shack] failed removing trashinfo {} after move error: {rm_err}",
                                info_path.display()
                            );
                        }
                        return Err(format!(
                            "Failed atomic move to XDG Trash (cross-volume or unsupported): {err}"
                        ));
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                attempt += 1;
                if attempt > 10_000 {
                    return Err("Exhausted unique filenames in XDG Trash.".to_string());
                }
            }
            Err(e) => return Err(format!("Failed creating trashinfo: {e}")),
        }
    }
}

pub fn sample_system_cpu_times() -> Option<crate::platform::SystemCpuTimes> {
    let raw = std::fs::read_to_string("/proc/stat").ok()?;
    let line = raw.lines().find(|l| l.starts_with("cpu "))?;
    let mut nums = line.split_whitespace().skip(1).filter_map(|s| s.parse::<u64>().ok());
    let user = nums.next()?;
    let nice = nums.next()?;
    let system = nums.next()?;
    let idle = nums.next()?;
    let iowait = nums.next().unwrap_or(0);
    let rest: u64 = nums.sum();
    let total_idle = idle.saturating_add(iowait);
    let total = user
        .saturating_add(nice)
        .saturating_add(system)
        .saturating_add(total_idle)
        .saturating_add(rest);
    let busy = total.saturating_sub(total_idle);
    Some(crate::platform::SystemCpuTimes { busy, total })
}
