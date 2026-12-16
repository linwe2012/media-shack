use crate::models::SourceFingerprint;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Returns whether `exe` looks like a Cargo test executable.
///
/// Cargo places normal test executables under `deps`, but test executables
/// built by package build scripts can be placed under `build/.../out`. The
/// latter path must be recognized by its Cargo directory shape rather than a
/// literal `/target/` substring because `CARGO_TARGET_DIR` is user-configurable.
pub fn is_cargo_test_executable(exe: &Path) -> bool {
    let exe_name = exe.file_name().and_then(|name| name.to_str()).unwrap_or("");
    let parent_name = exe
        .parent()
        .and_then(Path::file_name)
        .and_then(|name| name.to_str());
    let under_cargo_build_output = cargo_build_output_dir(exe);
    let under_target_dir = exe
        .ancestors()
        .skip(1)
        .any(|ancestor| ancestor.file_name().is_some_and(|name| name == "target"));

    parent_name == Some("deps")
        || under_cargo_build_output
        || (under_target_dir
            && !matches!(
                exe_name,
                "media-shack" | "media-shack-gpui" | "video-recover"
            ))
}

fn cargo_build_output_dir(exe: &Path) -> bool {
    let Some(out_dir) = exe
        .parent()
        .filter(|path| path.file_name().is_some_and(|name| name == "out"))
    else {
        return false;
    };
    let Some(package_or_hash_dir) = out_dir.parent() else {
        return false;
    };

    // Cargo commonly uses `build/<package>-<hash>/out`, while some test
    // harnesses are emitted under `build/<package>/<hash>/out`.
    let flat_layout = package_or_hash_dir
        .parent()
        .is_some_and(|path| path.file_name().is_some_and(|name| name == "build"))
        && package_or_hash_dir
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.rsplit_once('-'))
            .is_some_and(|(_, hash)| is_cargo_fingerprint(hash));
    let nested_layout = package_or_hash_dir
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(is_cargo_fingerprint)
        && package_or_hash_dir
            .parent()
            .and_then(Path::parent)
            .is_some_and(|path| path.file_name().is_some_and(|name| name == "build"));

    flat_layout || nested_layout
}

fn is_cargo_fingerprint(value: &str) -> bool {
    value.len() == 16 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileStatIdentity {
    pub volume_id: String,
    pub file_id: String,
    pub size_bytes: u64,
    pub mtime_ns: i64,
    pub link_count: u64,
}

/// Captures physical identity and filesystem metadata without reading media
/// bytes. This is only suitable for deciding whether a catalog row needs a
/// full fingerprint; callers must use capture_file_identity_impl for changes.
#[cfg(unix)]
pub fn capture_file_stat_identity_impl(path: &Path) -> Result<FileStatIdentity, String> {
    use std::os::unix::fs::MetadataExt;

    // lstat obtains the inode and counters in one metadata call and does not
    // open or read the media. This is an optimization hint only; any mismatch
    // still goes through the full no-follow descriptor fingerprint path.
    let meta = std::fs::symlink_metadata(path)
        .map_err(|e| format!("Cannot stat {}: {e}", path.display()))?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err("Target must be a regular non-symlink file.".to_string());
    }
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0);
    Ok(FileStatIdentity {
        volume_id: format!("dev:{}", meta.dev()),
        file_id: format!("dev:{}:ino:{}", meta.dev(), meta.ino()),
        size_bytes: meta.len(),
        mtime_ns,
        link_count: meta.nlink(),
    })
}

#[cfg(windows)]
pub fn capture_file_stat_identity_impl(path: &Path) -> Result<FileStatIdentity, String> {
    use std::os::windows::fs::MetadataExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT,
    };
    let sym = std::fs::symlink_metadata(path)
        .map_err(|e| format!("Cannot stat {}: {e}", path.display()))?;
    if sym.file_type().is_symlink()
        || (sym.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
        || !sym.file_type().is_file()
    {
        return Err("Target must be a regular non-symlink file.".to_string());
    }
    let file = File::open(path).map_err(|e| format!("Cannot open file: {e}"))?;
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) } == 0 {
        return Err(format!(
            "GetFileInformationByHandle failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    if (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
        return Err("File became a reparse point.".to_string());
    }
    let size_bytes = ((info.nFileSizeHigh as u64) << 32) | info.nFileSizeLow as u64;
    let file_index = ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0);
    Ok(FileStatIdentity {
        volume_id: format!("vol:{:08x}", info.dwVolumeSerialNumber),
        file_id: format!("vol:{:08x}:idx:{file_index}", info.dwVolumeSerialNumber),
        size_bytes,
        mtime_ns,
        link_count: info.nNumberOfLinks as u64,
    })
}

// Unlike a cleanup fingerprint, this follows links and requests no media
// data access. It answers only whether a path aliases a deletion target.
// Keep IO errors typed so absent paths and indeterminate identity differ.
#[cfg(unix)]
pub(crate) fn followed_file_id(path: &Path) -> std::io::Result<(String, String)> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata(path)?;
    Ok((
        format!("dev:{}", meta.dev()),
        format!("dev:{}:ino:{}", meta.dev(), meta.ino()),
    ))
}

#[cfg(windows)]
pub(crate) fn followed_file_id(path: &Path) -> std::io::Result<(String, String)> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS,
    };

    // CreateFileW with desired access 0 queries attributes without asking
    // for GENERIC_READ. Follow reparse points here to catch aliases.
    let file = std::fs::OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    let index = ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64;
    let volume = format!("vol:{:08x}", info.dwVolumeSerialNumber);
    let file_id = format!("{volume}:idx:{index}");
    Ok((volume, file_id))
}

pub fn verify_no_symlink_ancestors_impl(path: &Path) -> Result<(), String> {
    if !path.is_absolute() {
        return Err("Path must be absolute for identity verification.".to_string());
    }
    let mut cur = PathBuf::new();
    for comp in path.components() {
        cur.push(comp);
        if cur.as_os_str() == "/" {
            continue;
        }
        // On macOS, /var and /tmp are symlinks to /private/var and /private/tmp at root level;
        // check the file itself and any user-controlled directories. Better: canonicalize parent vs lstat.
        let meta = std::fs::symlink_metadata(&cur)
            .map_err(|e| format!("Cannot inspect ancestor {}: {e}", cur.display()))?;
        if meta.file_type().is_symlink() {
            // Allow system macOS root symlinks /var -> private/var, /tmp -> private/tmp only if at depth 1
            #[cfg(target_os = "macos")]
            {
                let s = cur.to_string_lossy();
                if s == "/var" || s == "/tmp" || s == "/etc" {
                    continue;
                }
            }
            return Err(format!(
                "Symlink detected in path component: {}",
                cur.display()
            ));
        }
    }
    Ok(())
}

pub fn compute_head_tail_hash(file: &mut File, size: u64) -> Result<String, String> {
    const CHUNK: usize = 65536;
    let mut hash: u64 = 0xcbf29ce484222325;
    let mut fnv_update = |bytes: &[u8]| {
        for &b in bytes {
            hash ^= b as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
    };

    file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; CHUNK];
    let n1 = file.read(&mut buf).map_err(|e| e.to_string())?;
    fnv_update(&buf[..n1]);

    if size > CHUNK as u64 {
        let tail_start = size.saturating_sub(CHUNK as u64);
        file.seek(SeekFrom::Start(tail_start))
            .map_err(|e| e.to_string())?;
        let n2 = file.read(&mut buf).map_err(|e| e.to_string())?;
        fnv_update(&buf[..n2]);
    }

    Ok(format!("{size:016x}:{hash:016x}"))
}

pub fn compute_full_blake3(file: &mut File) -> Result<String, String> {
    compute_full_blake3_with_progress(file, None, None)
}

pub fn compute_full_blake3_with_progress(
    file: &mut File,
    cancel_flag: Option<&AtomicBool>,
    progress: Option<&(dyn Fn(u64, u64) + Sync)>,
) -> Result<String, String> {
    let size = file.metadata().map(|m| m.len()).unwrap_or(0);
    file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut read_bytes = 0u64;
    loop {
        if cancel_flag.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err("Canceled while computing full file hash.".to_string());
        }
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        read_bytes += n as u64;
        if let Some(on_progress) = progress {
            on_progress(read_bytes, size);
        }
    }
    Ok(hasher.finalize().to_hex().to_string())
}

pub const SAMPLED_BLAKE3_CHUNK_BYTES: usize = 2 * 1024 * 1024;
pub const SAMPLED_BLAKE3_MAX_FULL_BYTES: u64 = (SAMPLED_BLAKE3_CHUNK_BYTES * 3) as u64;

/// Produce the canonical full and sampled digests from the same sequential
/// read. The sampled digest includes the length and exactly the same windows
/// as compute_sampled_blake3.
fn compute_paired_blake3(file: &mut File, size: u64) -> Result<(String, String), String> {
    let mut full = blake3::Hasher::new();
    let mut sample = blake3::Hasher::new();
    sample.update(&size.to_le_bytes());
    let chunk = SAMPLED_BLAKE3_CHUNK_BYTES as u64;
    let windows = if size <= chunk * 3 {
        [(0, size), (0, 0), (0, 0)]
    } else {
        let mid = (size - chunk) / 2;
        [(0, chunk), (mid, mid + chunk), (size - chunk, size)]
    };
    let mut buf = vec![0u8; 256 * 1024];
    let mut offset = 0;
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 { break; }
        let end = offset + n as u64;
        full.update(&buf[..n]);
        for (lo, hi) in windows {
            let a = lo.max(offset);
            let b = hi.min(end);
            if a < b { sample.update(&buf[(a-offset) as usize..(b-offset) as usize]); }
        }
        offset = end;
    }
    if offset != size { return Err("File size changed while hashing output.".into()); }
    Ok((full.finalize().to_hex().to_string(), sample.finalize().to_hex().to_string()))
}

pub(crate) fn capture_paired_file_identity(path: &Path) -> Result<SourceFingerprint, String> {
    capture_digests_impl(path, None, None, true)
}

pub fn compute_sampled_blake3(
    file: &mut File,
    size: u64,
    cancel_flag: Option<&AtomicBool>,
    progress: Option<&(dyn Fn(u64, u64) + Sync)>,
) -> Result<String, String> {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&size.to_le_bytes());
    let chunk = SAMPLED_BLAKE3_CHUNK_BYTES as u64;
    let mut buf = vec![0u8; 256 * 1024];
    let mut read_bytes = 0u64;

    if size <= chunk * 3 {
        file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        loop {
            if cancel_flag.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                return Err("Canceled while fingerprinting files.".to_string());
            }
            let n = file.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            read_bytes += n as u64;
            if let Some(on_progress) = progress {
                on_progress(read_bytes, size);
            }
        }
    } else {
        let offsets = [0u64, (size - chunk) / 2, size - chunk];
        let total_to_read = chunk * 3;
        for offset in offsets {
            file.seek(SeekFrom::Start(offset))
                .map_err(|e| e.to_string())?;
            let mut remaining = chunk as usize;
            while remaining > 0 {
                if cancel_flag.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                    return Err("Canceled while fingerprinting files.".to_string());
                }
                let to_read = remaining.min(buf.len());
                let n = file.read(&mut buf[..to_read]).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
                remaining -= n;
                read_bytes += n as u64;
                if let Some(on_progress) = progress {
                    on_progress(read_bytes, total_to_read);
                }
            }
        }
    }

    Ok(hasher.finalize().to_hex().to_string())
}

pub fn capture_file_identity_with_sampled_blake3_impl(
    path: &Path,
    cancel_flag: Option<&AtomicBool>,
    progress: Option<&(dyn Fn(u64, u64) + Sync)>,
) -> Result<SourceFingerprint, String> {
    capture_digests_impl(path, cancel_flag, progress, false)
}

#[cfg(unix)]
fn capture_digests_impl(
    path: &Path,
    cancel_flag: Option<&AtomicBool>,
    progress: Option<&(dyn Fn(u64, u64) + Sync)>,
    paired: bool,
) -> Result<SourceFingerprint, String> {
    use std::os::unix::fs::MetadataExt;
    use std::os::unix::io::{AsRawFd, FromRawFd};

    let sym = std::fs::symlink_metadata(path)
        .map_err(|e| format!("Cannot stat {}: {e}", path.display()))?;
    if sym.file_type().is_symlink() {
        return Err("Symlinks are excluded from cleanup and identity binding.".to_string());
    }
    if !sym.file_type().is_file() {
        return Err("Target is not a regular file.".to_string());
    }

    let mut flags = libc::O_RDONLY | libc::O_NOFOLLOW;
    #[cfg(target_os = "macos")]
    {
        flags |= libc::O_CLOEXEC;
    }
    let c_path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes())
        .map_err(|_| "Path contains interior NUL byte".to_string())?;
    let fd = unsafe { libc::open(c_path.as_ptr(), flags) };
    if fd < 0 {
        return Err(format!(
            "Failed to open file safely with O_NOFOLLOW: {}",
            std::io::Error::last_os_error()
        ));
    }

    let mut file = unsafe { File::from_raw_fd(fd) };

    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(file.as_raw_fd(), &mut st) } != 0 {
        return Err(format!("fstat failed: {}", std::io::Error::last_os_error()));
    }
    if (st.st_mode & libc::S_IFMT) != libc::S_IFREG {
        return Err("Opened descriptor is not a regular file.".to_string());
    }

    let meta = file.metadata().map_err(|e| e.to_string())?;
    let size_bytes = meta.len();
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0);
    let head_hash = compute_head_tail_hash(&mut file, size_bytes)?;
    let (full, sampled) = if paired {
        file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        let (full, sampled) = compute_paired_blake3(&mut file, size_bytes)?;
        (Some(full), sampled)
    } else {
        (None, compute_sampled_blake3(&mut file, size_bytes, cancel_flag, progress)?)
    };

    let after = file.metadata().map_err(|e| e.to_string())?;
    if after.len() != size_bytes || after.modified().ok() != meta.modified().ok()
        || after.ctime() != meta.ctime() || after.ctime_nsec() != meta.ctime_nsec()
        || after.nlink() != meta.nlink()
    {
        return Err("File changed while recording its fingerprint.".into());
    }
    Ok(SourceFingerprint {
        volume_id: format!("dev:{}", st.st_dev),
        file_id: format!("dev:{}:ino:{}", st.st_dev, st.st_ino),
        size_bytes,
        mtime_ns,
        head_hash,
        link_count: meta.nlink(),
        sampled_blake3: Some(sampled),
        full_blake3: full,
    })
}

#[cfg(target_os = "windows")]
fn capture_digests_impl(
    path: &Path,
    cancel_flag: Option<&AtomicBool>,
    progress: Option<&(dyn Fn(u64, u64) + Sync)>,
    paired: bool,
) -> Result<SourceFingerprint, String> {
    use std::os::windows::fs::MetadataExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT,
    };

    let sym = std::fs::symlink_metadata(path)
        .map_err(|e| format!("Cannot stat {}: {e}", path.display()))?;
    if sym.file_type().is_symlink() || (sym.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
        return Err("Symlinks and reparse points are excluded.".to_string());
    }
    if !sym.file_type().is_file() {
        return Err("Target is not a regular file.".to_string());
    }

    let mut file = File::open(path).map_err(|e| format!("Cannot open file: {e}"))?;
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) };
    if ok == 0 {
        return Err(format!(
            "GetFileInformationByHandle failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    if (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
        return Err("File became a reparse point.".to_string());
    }

    let size_bytes = ((info.nFileSizeHigh as u64) << 32) | (info.nFileSizeLow as u64);
    let file_index = ((info.nFileIndexHigh as u64) << 32) | (info.nFileIndexLow as u64);
    let meta = file.metadata().map_err(|e| e.to_string())?;
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0);
    let head_hash = compute_head_tail_hash(&mut file, size_bytes)?;
    let (full, sampled) = if paired {
        file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        let (full, sampled) = compute_paired_blake3(&mut file, size_bytes)?;
        (Some(full), sampled)
    } else {
        (None, compute_sampled_blake3(&mut file, size_bytes, cancel_flag, progress)?)
    };

    let after = file.metadata().map_err(|e| e.to_string())?;
    if after.len() != size_bytes || after.modified().ok() != meta.modified().ok() {
        return Err("File changed while recording its fingerprint.".into());
    }
    Ok(SourceFingerprint {
        volume_id: format!("vol:{:08x}", info.dwVolumeSerialNumber),
        file_id: format!("vol:{:08x}:idx:{file_index}", info.dwVolumeSerialNumber),
        size_bytes,
        mtime_ns,
        head_hash,
        link_count: info.nNumberOfLinks as u64,
        sampled_blake3: Some(sampled),
        full_blake3: full,
    })
}

pub fn capture_file_identity_with_blake3_impl(
    path: &Path,
    progress: Option<&(dyn Fn(u64, u64) + Sync)>,
) -> Result<SourceFingerprint, String> {
    let mut fp = capture_file_identity_impl(path)?;
    let b3 = capture_full_blake3_for_path_impl(path, None, progress)?;
    fp.full_blake3 = Some(b3);
    Ok(fp)
}

pub fn capture_full_blake3_for_path_impl(
    path: &Path,
    cancel_flag: Option<&AtomicBool>,
    progress: Option<&(dyn Fn(u64, u64) + Sync)>,
) -> Result<String, String> {
    let mut flags_open = std::fs::OpenOptions::new();
    flags_open.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        flags_open.custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = flags_open
        .open(path)
        .map_err(|e| format!("Failed opening file for BLAKE3 hash: {e}"))?;
    compute_full_blake3_with_progress(&mut file, cancel_flag, progress)
}

#[cfg(unix)]
pub fn capture_file_identity_impl(path: &Path) -> Result<SourceFingerprint, String> {
    use std::os::unix::fs::MetadataExt;
    use std::os::unix::io::AsRawFd;

    let sym = std::fs::symlink_metadata(path)
        .map_err(|e| format!("Cannot stat {}: {e}", path.display()))?;
    if sym.file_type().is_symlink() {
        return Err("Symlinks are excluded from cleanup and identity binding.".to_string());
    }
    if !sym.file_type().is_file() {
        return Err("Target is not a regular file.".to_string());
    }

    let mut flags = libc::O_RDONLY | libc::O_NOFOLLOW;
    #[cfg(target_os = "macos")]
    {
        flags |= libc::O_CLOEXEC;
    }
    let c_path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes())
        .map_err(|_| "Path contains interior NUL byte".to_string())?;
    let fd = unsafe { libc::open(c_path.as_ptr(), flags) };
    if fd < 0 {
        return Err(format!(
            "Failed to open file safely with O_NOFOLLOW: {}",
            std::io::Error::last_os_error()
        ));
    }

    use std::os::unix::io::FromRawFd;
    let mut file = unsafe { File::from_raw_fd(fd) };

    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(file.as_raw_fd(), &mut st) } != 0 {
        return Err(format!("fstat failed: {}", std::io::Error::last_os_error()));
    }
    if (st.st_mode & libc::S_IFMT) != libc::S_IFREG {
        return Err("Opened descriptor is not a regular file.".to_string());
    }

    let meta = file.metadata().map_err(|e| e.to_string())?;
    let size_bytes = meta.len();
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0);
    let head_hash = compute_head_tail_hash(&mut file, size_bytes)?;

    Ok(SourceFingerprint {
        volume_id: format!("dev:{}", st.st_dev),
        file_id: format!("dev:{}:ino:{}", st.st_dev, st.st_ino),
        size_bytes,
        mtime_ns,
        head_hash,
        link_count: meta.nlink(),
        sampled_blake3: None,
        full_blake3: None,
    })
}

#[cfg(test)]
mod cargo_test_executable_tests {
    use super::is_cargo_test_executable;
    use std::path::Path;

    #[test]
    fn recognizes_cargo_test_output_with_default_and_custom_target_dirs() {
        assert!(is_cargo_test_executable(Path::new(
            "/repo/target/aarch64-apple-darwin/release/build/media-shack-core/0123456789abcdef/out/media_shack_core_test"
        )));
        assert!(is_cargo_test_executable(Path::new(
            "/tmp/build-cache/release/build/media-shack-core-0123456789abcdef/out/media_shack_core_test"
        )));
        assert!(is_cargo_test_executable(Path::new(
            "/tmp/build-cache/x86_64-unknown-linux-gnu/release/deps/media_shack_core_test-0123456789abcdef"
        )));
    }

    #[test]
    fn does_not_classify_unrelated_out_paths_or_named_app_binaries_as_tests() {
        assert!(!is_cargo_test_executable(Path::new(
            "/opt/tools/out/worker"
        )));
        assert!(!is_cargo_test_executable(Path::new(
            "/opt/build/scripts/out/worker"
        )));
        assert!(is_cargo_test_executable(Path::new(
            "/repo/target/release/other-bin"
        )));
        assert!(!is_cargo_test_executable(Path::new(
            "/repo/not-target/release/other-bin"
        )));
        assert!(!is_cargo_test_executable(Path::new(
            "/repo/target/release/media-shack"
        )));
    }
}

#[cfg(target_os = "windows")]
pub fn capture_file_identity_impl(path: &Path) -> Result<SourceFingerprint, String> {
    use std::os::windows::fs::MetadataExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT,
    };

    let sym = std::fs::symlink_metadata(path)
        .map_err(|e| format!("Cannot stat {}: {e}", path.display()))?;
    if sym.file_type().is_symlink() || (sym.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
        return Err("Symlinks and reparse points are excluded.".to_string());
    }
    if !sym.file_type().is_file() {
        return Err("Target is not a regular file.".to_string());
    }

    let mut file = File::open(path).map_err(|e| format!("Cannot open file: {e}"))?;
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) };
    if ok == 0 {
        return Err(format!(
            "GetFileInformationByHandle failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    if (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
        return Err("File became a reparse point.".to_string());
    }

    let size_bytes = ((info.nFileSizeHigh as u64) << 32) | (info.nFileSizeLow as u64);
    let file_index = ((info.nFileIndexHigh as u64) << 32) | (info.nFileIndexLow as u64);
    let meta = file.metadata().map_err(|e| e.to_string())?;
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0);
    let head_hash = compute_head_tail_hash(&mut file, size_bytes)?;

    Ok(SourceFingerprint {
        volume_id: format!("vol:{:08x}", info.dwVolumeSerialNumber),
        file_id: format!("vol:{:08x}:idx:{file_index}", info.dwVolumeSerialNumber),
        size_bytes,
        mtime_ns,
        head_hash,
        link_count: info.nNumberOfLinks as u64,
        sampled_blake3: None,
        full_blake3: None,
    })
}


/// Hash the kernel-reported SMB locator without persisting credentials or a
/// mount alias. Reject opaque, incomplete, or path-like mount descriptions.
pub(crate) fn smb_replace_backup_key(locator: &str) -> Option<String> {
    let (authority, share) = locator.strip_prefix("//")?.split_once('/')?;
    let host = authority.rsplit('@').next()?;
    if host.is_empty() || share.is_empty()
        || share.contains('/') || share.contains('\\')
        || matches!(share, "." | "..")
        || locator.chars().any(char::is_control)
    {
        return None;
    }
    Some(blake3::derive_key("Media Shack Replace SMB backup consent v1", locator.as_bytes())
        .iter().map(|byte| format!("{byte:02x}")).collect())
}

pub(crate) const REPLACE_PERMANENT_GLOBAL_KEY: &str = "replace_permanent_confirmation_v1:global";

pub(crate) fn replace_permanent_share_key(scope: &str) -> String {
    format!("replace_permanent_confirmation_v1:share:{scope}")
}

pub(crate) fn replace_backup_preference_key(scope: &str, larger: bool) -> String {
    format!("replace_backup_v1:{scope}:{}", if larger { "larger" } else { "normal" })
}

#[cfg(test)]
#[test]
fn replace_backup_key_rejects_unverified_and_separates_shares_and_sizes() {
    let a = smb_replace_backup_key("//user@server/media").unwrap();
    let b = smb_replace_backup_key("//user@server/other").unwrap();
    assert_ne!(a, b);
    assert_ne!(a, smb_replace_backup_key("//user@other/media").unwrap());
    assert_eq!(a, smb_replace_backup_key("//user@server/media").unwrap());
    assert!(!a.contains("server"));
    assert!(smb_replace_backup_key("/Volumes/media").is_none());
    assert!(smb_replace_backup_key("//user@server/").is_none());
    assert!(smb_replace_backup_key("//user@server/media/subdir").is_none());
    assert_ne!(replace_backup_preference_key(&a, true), replace_backup_preference_key(&a, false));
}
