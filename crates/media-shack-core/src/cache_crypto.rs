//! Authenticated encryption (ChaCha20-Poly1305) for local thumbnail & poster caches.
//!
//! Envelope format (`MSENC01\0`):
//! - `0..8`:   Magic header `b"MSENC01\0"`
//! - `8..24`:  16-byte random salt (per-file subkey derivation via keyed BLAKE3)
//! - `24..36`: 12-byte random nonce
//! - `36..`:   ChaCha20-Poly1305 ciphertext + 16-byte Poly1305 authentication tag
//!
//! Master key storage:
//! - Stored at `<app_data_dir>/.cache-key`.
//! - On Windows, wrapped with Windows DPAPI (`CryptProtectData` / `CryptUnprotectData`,
//!   `CRYPTPROTECT_UI_FORBIDDEN`), bound to the current Windows user account so all
//!   installed Media Shack versions (Tauri, GPUI, upgrades) share the key with zero prompts.
//! - On macOS / Linux, stored as a 32-byte owner-only (`0600`) key file inside
//!   `<app_data_dir>` so all release installs sharing `<app_data_dir>` share the key
//!   without OS Keychain ACL popups across binaries, while `-dev` / portable installs
//!   automatically get isolated keys.

use crate::cache::posters_dir;
use crate::db::Database;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, CHACHA20_POLY1305};
use ring::rand::{SecureRandom, SystemRandom};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use uuid::Uuid;

pub const MAGIC: &[u8; 8] = b"MSENC01\0";
pub const ENCRYPTED_EXT: &str = "msenc";

const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;
const HEADER_LEN: usize = 8 + SALT_LEN + NONCE_LEN;
const MIN_ENCRYPTED_LEN: usize = HEADER_LEN + TAG_LEN;
const KEY_FILE_NAME: &str = ".cache-key";

static KEY_CACHE: OnceLock<Mutex<HashMap<PathBuf, [u8; 32]>>> = OnceLock::new();

pub(crate) fn has_cache_key(dir: &Path) -> bool {
    dir.join(KEY_FILE_NAME).is_file()
}

fn key_cache() -> &'static Mutex<HashMap<PathBuf, [u8; 32]>> {
    KEY_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CacheMigrationReport {
    pub converted: usize,
    pub skipped: usize,
    pub failed: usize,
    pub cancelled: bool,
}

pub fn is_encrypted_bytes(bytes: &[u8]) -> bool {
    bytes.len() >= MIN_ENCRYPTED_LEN && &bytes[..8] == MAGIC
}

pub fn is_encrypted_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case(ENCRYPTED_EXT))
        .unwrap_or(false)
}

pub fn sniff_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("image/png")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else {
        None
    }
}

pub fn sniff_image_ext(bytes: &[u8]) -> &'static str {
    match sniff_image_mime(bytes) {
        Some("image/png") => "png",
        Some("image/webp") => "webp",
        Some("image/gif") => "gif",
        _ => "jpg",
    }
}

fn derive_file_key(master_key: &[u8; 32], salt: &[u8; SALT_LEN]) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new_keyed(master_key);
    hasher.update(b"media-shack-cache-v1");
    hasher.update(salt);
    *hasher.finalize().as_bytes()
}

pub fn encrypt_bytes(master_key: &[u8; 32], plaintext: &[u8]) -> Result<Vec<u8>, String> {
    let rng = SystemRandom::new();
    let mut salt = [0u8; SALT_LEN];
    let mut nonce_bytes = [0u8; NONCE_LEN];
    rng.fill(&mut salt)
        .map_err(|_| "OS CSPRNG failed while generating cache salt".to_string())?;
    rng.fill(&mut nonce_bytes)
        .map_err(|_| "OS CSPRNG failed while generating cache nonce".to_string())?;

    let file_key = derive_file_key(master_key, &salt);
    let unbound = UnboundKey::new(&CHACHA20_POLY1305, &file_key)
        .map_err(|_| "Failed to initialize ChaCha20-Poly1305 key".to_string())?;
    let key = LessSafeKey::new(unbound);

    let mut aad_bytes = [0u8; 8 + SALT_LEN];
    aad_bytes[..8].copy_from_slice(MAGIC);
    aad_bytes[8..].copy_from_slice(&salt);

    let mut payload = Vec::with_capacity(plaintext.len() + TAG_LEN);
    payload.extend_from_slice(plaintext);
    key.seal_in_place_append_tag(
        Nonce::assume_unique_for_key(nonce_bytes),
        Aad::from(&aad_bytes),
        &mut payload,
    )
    .map_err(|_| "Failed to encrypt cache payload".to_string())?;

    let mut out = Vec::with_capacity(HEADER_LEN + payload.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&salt);
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&payload);
    Ok(out)
}

pub fn decrypt_bytes(master_key: &[u8; 32], ciphertext: &[u8]) -> Result<Vec<u8>, String> {
    if !is_encrypted_bytes(ciphertext) {
        return Err("Not a valid MSENC01 encrypted cache file".to_string());
    }
    let mut salt = [0u8; SALT_LEN];
    salt.copy_from_slice(&ciphertext[8..24]);
    let mut nonce_bytes = [0u8; NONCE_LEN];
    nonce_bytes.copy_from_slice(&ciphertext[24..36]);

    let file_key = derive_file_key(master_key, &salt);
    let unbound = UnboundKey::new(&CHACHA20_POLY1305, &file_key)
        .map_err(|_| "Failed to initialize ChaCha20-Poly1305 key".to_string())?;
    let key = LessSafeKey::new(unbound);

    let mut aad_bytes = [0u8; 8 + SALT_LEN];
    aad_bytes[..8].copy_from_slice(MAGIC);
    aad_bytes[8..].copy_from_slice(&salt);

    let mut buf = ciphertext[HEADER_LEN..].to_vec();
    let plain = key
        .open_in_place(
            Nonce::assume_unique_for_key(nonce_bytes),
            Aad::from(&aad_bytes),
            &mut buf,
        )
        .map_err(|_| "Cache decryption failed (wrong key or tampered file)".to_string())?;
    // The authenticated plaintext is already in this buffer.
    let len = plain.len();
    buf.truncate(len);
    Ok(buf)
}

#[cfg(target_os = "windows")]
fn wrap_key_for_disk(raw: &[u8; 32]) -> Result<Vec<u8>, String> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: raw.len() as u32,
        pbData: raw.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    let ok = unsafe {
        CryptProtectData(
            &in_blob,
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 || out_blob.pbData.is_null() {
        return Err("Windows DPAPI CryptProtectData failed".to_string());
    }
    let slice = unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize) };
    let wrapped = slice.to_vec();
    unsafe {
        LocalFree(out_blob.pbData as _);
    }
    Ok(wrapped)
}

#[cfg(target_os = "windows")]
fn unwrap_key_from_disk(stored: &[u8]) -> Result<[u8; 32], String> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: stored.len() as u32,
        pbData: stored.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    let ok = unsafe {
        CryptUnprotectData(
            &in_blob,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 || out_blob.pbData.is_null() {
        return Err("Windows DPAPI CryptUnprotectData failed".to_string());
    }
    let slice = unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize) };
    let res = if slice.len() == 32 {
        let mut key = [0u8; 32];
        key.copy_from_slice(slice);
        Ok(key)
    } else {
        Err(format!(
            "Unwrapped cache key has invalid length ({} bytes)",
            slice.len()
        ))
    };
    unsafe {
        LocalFree(out_blob.pbData as _);
    }
    res
}

#[cfg(not(target_os = "windows"))]
fn wrap_key_for_disk(raw: &[u8; 32]) -> Result<Vec<u8>, String> {
    Ok(raw.to_vec())
}

#[cfg(not(target_os = "windows"))]
fn unwrap_key_from_disk(stored: &[u8]) -> Result<[u8; 32], String> {
    if stored.len() != 32 {
        return Err(format!(
            "Cache key file has invalid length ({} bytes)",
            stored.len()
        ));
    }
    let mut key = [0u8; 32];
    key.copy_from_slice(stored);
    Ok(key)
}

fn write_key_file_atomic(key_path: &Path, wrapped: &[u8]) -> Result<(), String> {
    if let Some(parent) = key_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create app data dir: {e}"))?;
    }
    let tmp = key_path.with_extension(format!("tmp.{}", Uuid::new_v4()));
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)
            .map_err(|e| format!("Failed to create temp cache key file: {e}"))?;
        file.write_all(wrapped)
            .map_err(|e| format!("Failed to write temp cache key file: {e}"))?;
        file.sync_all()
            .map_err(|e| format!("Failed syncing cache key: {e}"))?;
    }
    #[cfg(not(unix))]
    {
        std::fs::write(&tmp, wrapped)
            .map_err(|e| format!("Failed to write temp cache key file: {e}"))?;
    }

    // Never replace a key another instance may already be using.
    let result = std::fs::hard_link(&tmp, key_path);
    let _ = std::fs::remove_file(&tmp);
    match result {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(format!("Failed to finalize cache key file: {e}")),
    }
}

/// Returns the 256-bit cache encryption master key for `app_data_dir`, creating and
/// persisting it on first use.
pub fn get_or_create_cache_key(app_data_dir: &Path) -> Result<[u8; 32], String> {
    let canonical_dir = app_data_dir
        .canonicalize()
        .unwrap_or_else(|_| app_data_dir.to_path_buf());
    let mut cache = key_cache()
        .lock()
        .map_err(|_| "Cache key mutex poisoned".to_string())?;

    let key_path = app_data_dir.join(KEY_FILE_NAME);
    if let Some(existing) = cache.get(&canonical_dir) {
        return if key_path.is_file() {
            Ok(*existing)
        } else {
            Err("The cache encryption key is missing. Restore the original key.".into())
        };
    }
    if key_path.is_file() {
        let stored =
            std::fs::read(&key_path).map_err(|e| format!("Failed to read cache key file: {e}"))?;
        let key = unwrap_key_from_disk(&stored)?;
        cache.insert(canonical_dir, key);
        return Ok(key);
    }

    let rng = SystemRandom::new();
    let mut key = [0u8; 32];
    rng.fill(&mut key)
        .map_err(|_| "OS CSPRNG failed while generating cache master key".to_string())?;
    let wrapped = wrap_key_for_disk(&key)?;
    write_key_file_atomic(&key_path, &wrapped)?;
    let key = unwrap_key_from_disk(&std::fs::read(&key_path).map_err(|e| e.to_string())?)?;
    cache.insert(canonical_dir, key);
    Ok(key)
}

/// Reads a cached file from disk, transparently decrypting it in memory if it
/// starts with the `MSENC01\0` envelope header.
pub fn read_cache_file_bytes(app_data_dir: &Path, path: &Path) -> Result<Vec<u8>, String> {
    let raw = std::fs::read(path)
        .map_err(|e| format!("Failed to read cached file {}: {e}", path.display()))?;
    if is_encrypted_bytes(&raw) {
        if !app_data_dir.join(KEY_FILE_NAME).is_file() {
            return Err("The original preview encryption key is missing.".into());
        }
        let key = get_or_create_cache_key(app_data_dir)?;
        decrypt_bytes(&key, &raw)
    } else if is_encrypted_path(path) {
        Err("Invalid encrypted cache envelope.".into())
    } else {
        Ok(raw)
    }
}

/// Loads and decodes a cached image (plaintext or encrypted `.msenc`) entirely in memory.
pub fn load_cached_image(app_data_dir: &Path, path: &Path) -> Result<image::DynamicImage, String> {
    let bytes = read_cache_file_bytes(app_data_dir, path)?;
    image::load_from_memory(&bytes)
        .map_err(|e| format!("Failed to decode cached image {}: {e}", path.display()))
}

/// Atomically writes `plaintext` to `dest`, encrypting in memory first when `encrypt` is true.
/// Returns the number of bytes written to disk.
pub fn write_cache_file_atomic(
    app_data_dir: &Path,
    dest: &Path,
    plaintext: &[u8],
    encrypt: bool,
) -> Result<u64, String> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create cache dir {}: {e}", parent.display()))?;
    }
    let data: Vec<u8> = if encrypt {
        let key = get_or_create_cache_key(app_data_dir)?;
        encrypt_bytes(&key, plaintext)?
    } else {
        plaintext.to_vec()
    };

    publish_cache_bytes(dest, &data, false)?;
    Ok(data.len() as u64)
}

fn publish_cache_bytes(dest: &Path, data: &[u8], no_replace: bool) -> Result<(), String> {
    use std::io::Write;
    let parent = dest.parent().ok_or("Invalid cache path")?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    tmp.write_all(data).map_err(|e| e.to_string())?;
    if no_replace {
        tmp.as_file().sync_all().map_err(|e| e.to_string())?;
        tmp.persist_noclobber(dest).map_err(|e| e.to_string())?;
    } else {
        tmp.persist(dest).map_err(|e| e.to_string())?;
    }
    Ok(())
}

// Shared across Tauri, GPUI and separate instances. Writers enter BEFORE reading
// preferences and leave after publishing the file and its index entry.
pub fn cache_writer(db: &Database) -> Result<std::fs::File, String> {
    cache_file_lock(db, ".cache-writers", true, false)
}

pub(crate) fn migration_lease(db: &Database) -> Result<std::fs::File, String> {
    cache_file_lock(db, ".cache-migration", false, true)
}

fn open_cache_lock(db: &Database, name: &str) -> Result<std::fs::File, String> {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(db.app_data_dir.join(name))
        .map_err(|e| format!("Cannot open cache lock: {e}"))
}

fn cache_file_lock(
    db: &Database,
    name: &str,
    shared: bool,
    nonblocking: bool,
) -> Result<std::fs::File, String> {
    let file = open_cache_lock(db, name)?;
    if nonblocking {
        file.try_lock().map_err(|e| {
            format!("Another cache operation is in progress or the cache lock is unavailable: {e}")
        })?;
    } else if shared {
        file.lock_shared()
            .map_err(|e| format!("Cannot lock preview cache: {e}"))?;
    } else {
        file.lock()
            .map_err(|e| format!("Cannot lock preview cache: {e}"))?;
    }
    Ok(file)
}

fn is_plaintext_image_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "jpg" | "jpeg" | "png" | "webp" | "gif"
            )
        })
        .unwrap_or(false)
}

fn collect_migration_files(
    dir: &Path,
    encrypt: bool,
    proxies: bool,
    out: &mut Vec<(PathBuf, u64)>,
    should_stop: &impl Fn() -> bool,
) -> Result<(), String> {
    if !dir.try_exists().map_err(|e| e.to_string())? {
        return Ok(());
    }
    if dir.is_symlink() {
        return Err(format!(
            "Cannot migrate linked cache directory {}",
            dir.display()
        ));
    }
    for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
        if should_stop() {
            break;
        }
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        if kind.is_symlink() {
            return Err(format!(
                "Cannot migrate linked cache entry {}",
                path.display()
            ));
        }
        if kind.is_dir() {
            collect_migration_files(&path, encrypt, proxies, out, should_stop)?;
        } else if kind.is_file() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let relevant = if proxies {
                name.starts_with("preview_")
                    && name.ends_with(if encrypt { "_480p.mp4" } else { "_480p.msenc" })
            } else if encrypt {
                is_plaintext_image_ext(&path)
            } else {
                is_encrypted_path(&path)
            };
            if relevant && !name.contains(".tmp.") {
                let size = entry.metadata().map_err(|e| e.to_string())?.len();
                out.push((path, size));
            }
        }
    }
    Ok(())
}

fn map_namespace_for_mode(ns: &str, encrypt: bool) -> String {
    if encrypt {
        match ns {
            "posters" => "posters_enc".to_string(),
            "storyboards" => "storyboards_enc".to_string(),
            "analysis_frames" => "analysis_frames_enc".to_string(),
            other => other.to_string(),
        }
    } else {
        match ns {
            "posters_enc" => "posters".to_string(),
            "storyboards_enc" => "storyboards".to_string(),
            "analysis_frames_enc" => "analysis_frames".to_string(),
            other => other.to_string(),
        }
    }
}

fn update_db_paths_after_migration(
    db: &Database,
    old_path: &Path,
    new_path: &Path,
    new_bytes: u64,
    encrypt: bool,
) -> Result<(), String> {
    let old_abs = old_path.to_string_lossy().to_string();
    let new_abs = new_path.to_string_lossy().to_string();
    let old_rel = old_path
        .strip_prefix(&db.app_data_dir)
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| old_abs.clone());
    let new_rel = new_path
        .strip_prefix(&db.app_data_dir)
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| new_abs.clone());

    let mut conn = db.lock_conn()?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    {
        let mut stmt = tx
            .prepare("SELECT cache_key, namespace FROM cache_entries WHERE rel_path IN (?1,?2)")
            .map_err(|e| e.to_string())?;
        let matching = stmt
            .query_map(params![&old_rel, &old_abs], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        for (key, ns) in matching {
            tx.execute(
                "UPDATE cache_entries SET rel_path=?1,namespace=?2,bytes=?3 WHERE cache_key=?4",
                params![
                    &new_rel,
                    map_namespace_for_mode(&ns, encrypt),
                    new_bytes as i64,
                    key
                ],
            )
            .map_err(|e| e.to_string())?;
        }
    }
    tx.execute(
        "UPDATE media_files SET thumbnail_path=?1 WHERE thumbnail_path=?2",
        params![&new_abs, &old_abs],
    )
    .map_err(|e| e.to_string())?;
    if old_path.starts_with(db.app_data_dir.join("analysis_cache")) {
        // Sample lists also store absolute paths inside JSON, not just cache_entries.
        let key = old_path
            .parent()
            .and_then(Path::file_name)
            .and_then(|s| s.to_str())
            .ok_or("Invalid analysis cache path")?;
        let mut stmt = tx.prepare("SELECT id,result_json FROM analysis_results WHERE file_key=?1 AND analysis_type='sampled_frames'").map_err(|e| e.to_string())?;
        let results = stmt
            .query_map([key], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        for (id, json) in results {
            let mut frames: Vec<serde_json::Value> =
                serde_json::from_str(&json).map_err(|e| e.to_string())?;
            let mut changed = false;
            for frame in &mut frames {
                if frame["path"].as_str() == Some(&old_abs) {
                    frame["path"] = serde_json::Value::String(new_abs.clone());
                    changed = true;
                }
            }
            if changed {
                tx.execute(
                    "UPDATE analysis_results SET result_json=?1 WHERE id=?2",
                    params![
                        serde_json::to_string(&frames).map_err(|e| e.to_string())?,
                        id
                    ],
                )
                .map_err(|e| e.to_string())?;
            }
        }
    }
    tx.commit().map_err(|e| e.to_string())
}

/// A migration publishes an authenticated second copy, commits its SQLite
/// references, then retires the source. Interrupted runs resume from either copy.
pub fn migrate_image_caches(
    db: &Database,
    encrypt: bool,
    cancel: Option<&AtomicBool>,
    mut on_progress: impl FnMut(usize, usize),
) -> Result<CacheMigrationReport, String> {
    migrate_previews(db, encrypt, cancel, None, |progress| {
        if progress.phase == MigrationPhase::Committed {
            on_progress(progress.done, progress.total);
        }
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MigrationPhase {
    Waiting,
    Scanning,
    Converting,
    LargePreview,
    Committed,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct MigrationProgress {
    pub phase: MigrationPhase,
    pub done: usize,
    pub total: usize,
    pub bytes: u64,
    pub total_bytes: u64,
}

impl MigrationProgress {
    pub fn percent(self) -> f64 {
        if self.total_bytes == 0 {
            return 0.0;
        }
        // Do not show completion until the task reaches its terminal state.
        (100.0 * self.bytes as f64 / self.total_bytes as f64).min(99.0)
    }

    pub fn summary(self) -> String {
        fn size(n: u64) -> String {
            if n < 1024 {
                format!("{n} B")
            } else if n < 1024 * 1024 {
                format!("{:.1} KiB", n as f64 / 1024.)
            } else {
                crate::scheduler::format_bytes_short(n)
            }
        }
        let phase = match self.phase {
            MigrationPhase::Waiting => "Waiting for an active preview to finish writing",
            MigrationPhase::Scanning => "Counting cached previews…",
            MigrationPhase::LargePreview => "Processing a large preview",
            _ => "",
        };
        if self.total == 0 {
            return phase.to_owned();
        }
        let counts = format!(
            "{}/{} files · {} of {}",
            self.done, self.total, size(self.bytes), size(self.total_bytes)
        );
        if phase.is_empty() { counts } else { format!("{phase} · {counts}") }
    }
}

pub(crate) fn migrate_previews(
    db: &Database,
    encrypt: bool,
    cancel: Option<&AtomicBool>,
    pause: Option<&AtomicBool>,
    mut on_progress: impl FnMut(MigrationProgress),
) -> Result<CacheMigrationReport, String> {
    let cancelled = || cancel.is_some_and(|flag| flag.load(Ordering::Relaxed));
    let should_stop = || {
        while pause.is_some_and(|flag| flag.load(Ordering::Relaxed)) && !cancelled() {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        cancelled()
    };
    let mut progress = MigrationProgress {
        phase: MigrationPhase::Scanning, done: 0, total: 0, bytes: 0, total_bytes: 0,
    };
    let mut report = CacheMigrationReport::default();
    // Never block Stop indefinitely behind a decoder with an outstanding writer.
    // No SQLite lock or publication lock is held while waiting or paused.
    let wait_for_writers = |mut at: MigrationProgress, notify: &mut dyn FnMut(MigrationProgress)| {
        let file = open_cache_lock(db, ".cache-writers")?;
        let started = std::time::Instant::now();
        while !should_stop() {
            match file.try_lock() {
                Ok(()) => return Ok::<_, String>(Some(file)),
                Err(std::fs::TryLockError::WouldBlock) => {
                    if at.phase != MigrationPhase::Waiting && started.elapsed().as_millis() >= 150 {
                        at.phase = MigrationPhase::Waiting;
                        notify(at);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(40));
                }
                Err(std::fs::TryLockError::Error(e)) => return Err(format!("Cannot lock preview cache: {e}")),
            }
        }
        Ok(None)
    };
    if wait_for_writers(progress, &mut on_progress)?.is_none() {
        report.cancelled = true;
        return Ok(report);
    }
    on_progress(progress);
    let mut candidates = Vec::new();
    let previews = db.app_data_dir.join("previews");
    if previews.is_symlink() {
        return Err("Cannot migrate a linked preview directory.".into());
    }
    let proxies = previews.join("inline_cache");
    for dir in [
        posters_dir(db),
        previews.join("storyboards"),
        db.app_data_dir.join("analysis_cache"),
        proxies.clone(),
    ] {
        collect_migration_files(&dir, encrypt, dir == proxies, &mut candidates, &should_stop)?;
    }
    let total = candidates.len();
    progress.total = total;
    progress.total_bytes = candidates.iter().map(|(_, bytes)| *bytes).sum();
    progress.phase = MigrationPhase::Converting;
    if total > 0 {
        on_progress(progress);
    }
    if should_stop() {
        report.cancelled = true;
        return Ok(report);
    }
    if !encrypt && total > 0 && !db.app_data_dir.join(KEY_FILE_NAME).is_file() {
        return Err("The original preview encryption key is missing.".into());
    }
    let key = get_or_create_cache_key(&db.app_data_dir)?;
    // Ensure the actual on-disk key is still usable before removing any originals.
    let stored = std::fs::read(db.app_data_dir.join(KEY_FILE_NAME)).map_err(|e| e.to_string())?;
    if unwrap_key_from_disk(&stored)? != key {
        return Err("The preview encryption key changed.".into());
    }
    for (idx, (src, expected_size)) in candidates.into_iter().enumerate() {
        if should_stop() {
            report.cancelled = true;
            break;
        }
        {
            if expected_size >= 8 * 1024 * 1024 {
                on_progress(MigrationProgress { phase: MigrationPhase::LargePreview, ..progress });
            }
            // Conversion and authentication can be slow for large legacy proxies.
            // Do not hold the publication lock or SQLite mutex during this work.
            let meta = std::fs::symlink_metadata(&src).map_err(|e| e.to_string())?;
            if !meta.is_file() || meta.len() != expected_size || meta.len() > 256 * 1024 * 1024 {
                return Err(format!(
                    "Unsafe or oversized preview cache entry: {}",
                    src.display()
                ));
            }
            let raw = std::fs::read(&src).map_err(|e| e.to_string())?;
            // Authenticate a source once, and compare the separately re-read
            // publication to those very bytes before changing any references.
            let (dest, plain) = if encrypt {
                if is_encrypted_bytes(&raw) {
                    return Err("Unexpected encrypted data in plaintext cache".into());
                }
                (src.with_extension(ENCRYPTED_EXT), raw)
            } else {
                let plain = decrypt_bytes(&key, &raw)?;
                let ext = if src.starts_with(&proxies) { "mp4" } else { sniff_image_ext(&plain) };
                (src.with_extension(ext), plain)
            };
            // Do the CPU-heavy transformation before acquiring the writer
            // fence. Stop and Pause can still interrupt here: nothing from
            // this attempt has reached disk, including decrypted bytes.
            let encoded = if encrypt && !dest.try_exists().map_err(|e| e.to_string())? {
                Some(encrypt_bytes(&key, &plain)?)
            } else {
                None
            };
            let Some(_exclusive) = wait_for_writers(progress, &mut on_progress)? else {
                report.cancelled = true;
                break;
            };
            if cancelled() {
                report.cancelled = true;
                break;
            }

            // From this point finish the current file before honoring Stop.
            // Never delete another writer's destination on cancellation.
            let current = std::fs::symlink_metadata(&src).map_err(|e| e.to_string())?;
            if !current.is_file() || current.len() != meta.len()
                || current.modified().ok() != meta.modified().ok()
            {
                return Err("A preview changed during conversion. Retry the cache operation.".into());
            }
            if dest.is_symlink() {
                return Err("Refusing linked cache destination.".into());
            }
            if !dest.try_exists().map_err(|e| e.to_string())? {
                let data = if encrypt {
                    encoded.as_deref().ok_or("The preview destination changed. Retry the cache operation.")?
                } else {
                    plain.as_slice()
                };
                publish_cache_bytes(&dest, data, true)?;
            }
            drop(encoded);
            let published = std::fs::metadata(&dest).map_err(|e| e.to_string())?;
            let bytes = published.len();
            if bytes > 257 * 1024 * 1024 {
                return Err("Unexpected cache destination size.".into());
            }
            let matches = if encrypt {
                read_cache_file_bytes(&db.app_data_dir, &dest)? == plain
            } else {
                std::fs::read(&dest).map_err(|e| e.to_string())? == plain
            };
            if !matches {
                return Err(format!("Conflicting cached preview: {}", dest.display()));
            }
            // On an I/O failure the original remains intact and Retry can
            // adopt a previously published destination only after verification.
            for (path, before) in [(&src, &meta), (&dest, &published)] {
                let now = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
                if !now.is_file()
                    || now.len() != before.len()
                    || now.modified().ok() != before.modified().ok()
                {
                    return Err(
                        "A preview changed during conversion. Retry the cache operation.".into(),
                    );
                }
            }
            update_db_paths_after_migration(db, &src, &dest, bytes, encrypt)?;
            std::fs::remove_file(&src)
                .map_err(|e| format!("Could not retire previous cached preview: {e}"))?;
            report.converted += 1;
        }
        progress.done = idx + 1;
        progress.bytes += expected_size;
        progress.phase = MigrationPhase::Committed;
        on_progress(progress);
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::register_cache_entry;

    fn temp_app_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ms_cache_crypto_test_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn key_is_persisted_and_shared_across_reloads() {
        let dir = temp_app_dir();
        let k1 = get_or_create_cache_key(&dir).unwrap();
        // Clear in-memory cache to simulate a second process / different app version
        if let Ok(mut guard) = key_cache().lock() {
            guard.clear();
        }
        let k2 = get_or_create_cache_key(&dir).unwrap();
        assert_eq!(k1, k2);
        assert!(dir.join(KEY_FILE_NAME).is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn encrypt_decrypt_roundtrip_and_tamper_detection() {
        let dir = temp_app_dir();
        let key = get_or_create_cache_key(&dir).unwrap();
        let jpeg_sample = [0xFFu8, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46];

        let enc1 = encrypt_bytes(&key, &jpeg_sample).unwrap();
        let enc2 = encrypt_bytes(&key, &jpeg_sample).unwrap();
        assert!(is_encrypted_bytes(&enc1));
        assert_ne!(
            enc1, enc2,
            "random salt + nonce must produce unique ciphertexts"
        );

        let dec = decrypt_bytes(&key, &enc1).unwrap();
        assert_eq!(dec, jpeg_sample);
        assert_eq!(sniff_image_mime(&dec), Some("image/jpeg"));

        // Flip a ciphertext bit -> Poly1305 must reject
        let mut tampered = enc1.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0x01;
        assert!(decrypt_bytes(&key, &tampered).is_err());

        // Flip a salt byte (covered by AAD & subkey) -> must reject
        let mut tampered_salt = enc1.clone();
        tampered_salt[10] ^= 0x80;
        assert!(decrypt_bytes(&key, &tampered_salt).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_cache_file_bytes_handles_plaintext_and_encrypted() {
        let dir = temp_app_dir();
        let plain_path = dir.join("plain.jpg");
        let enc_path = dir.join("enc.msenc");
        let sample = vec![0xFFu8, 0xD8, 0xFF, 0xDB, 1, 2, 3, 4, 5, 6];

        write_cache_file_atomic(&dir, &plain_path, &sample, false).unwrap();
        write_cache_file_atomic(&dir, &enc_path, &sample, true).unwrap();

        let raw_enc = std::fs::read(&enc_path).unwrap();
        assert!(is_encrypted_bytes(&raw_enc));
        assert_eq!(read_cache_file_bytes(&dir, &plain_path).unwrap(), sample);
        assert_eq!(read_cache_file_bytes(&dir, &enc_path).unwrap(), sample);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn migrate_image_caches_roundtrip_updates_files_and_db() {
        let dir = temp_app_dir();
        let db = Database::open(&dir).unwrap();
        let p_dir = posters_dir(&db);
        std::fs::create_dir_all(&p_dir).unwrap();
        let jpg_path = p_dir.join("poster_abcdef1234567890abcdef12.jpg");
        let jpeg_bytes = vec![
            0xFFu8, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46, 0x00,
        ];
        std::fs::write(&jpg_path, &jpeg_bytes).unwrap();
        register_cache_entry(
            &db,
            "abcdef1234567890abcdef12",
            "posters",
            &jpg_path,
            Some("job"),
            Some("j1"),
            jpeg_bytes.len() as u64,
        );

        let rep_enc = migrate_image_caches(&db, true, None, |_, _| {}).unwrap();
        assert_eq!(rep_enc.converted, 1);
        assert_eq!(rep_enc.failed, 0);
        let enc_path = p_dir.join("poster_abcdef1234567890abcdef12.msenc");
        assert!(!jpg_path.exists());
        assert!(enc_path.is_file());
        assert!(is_encrypted_bytes(&std::fs::read(&enc_path).unwrap()));
        assert_eq!(read_cache_file_bytes(&dir, &enc_path).unwrap(), jpeg_bytes);

        // Migrate back to plaintext
        let rep_dec = migrate_image_caches(&db, false, None, |_, _| {}).unwrap();
        assert_eq!(rep_dec.converted, 1);
        assert_eq!(rep_dec.failed, 0);
        assert!(jpg_path.is_file());
        assert!(!enc_path.exists());
        assert_eq!(std::fs::read(&jpg_path).unwrap(), jpeg_bytes);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn disabled_warming_does_not_block_background_encryption_or_cached_preview_hits() {
        use std::time::{Duration, Instant};
        let dir = tempfile::tempdir().unwrap();
        let app = crate::AppService::new_for_test(dir.path().to_owned()).unwrap();
        let db = &app.scheduler.db;
        let mut policy = app.tasks_get_policy().unwrap();
        policy.previews_enabled = false;
        policy.previews_paused = true;
        policy.analysis_enabled = false;
        app.tasks_save_policy(policy).unwrap();
        let src = dir.path().join("video.mp4");
        std::fs::write(&src, b"not real media").unwrap();
        let preview = dir.path().join("previews");
        let image = image::DynamicImage::new_rgb8(64, 64);
        let poster = crate::preview::publish_poster_image(&preview, &src, &image, false).unwrap();
        let original = std::fs::read(&poster.abs_path).unwrap();
        let board = preview.join("storyboards/old.jpg");
        let analysis = dir.path().join("analysis_cache/f/thumb.jpg");
        let proxy = preview.join("inline_cache/preview_abc_480p.mp4");
        for path in [&board, &analysis, &proxy] {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, &original).unwrap();
        }
        // Hold a pre-toggle publisher open. Scheduling must return immediately;
        // the worker must not miss anything published with that old preference.
        let writer = cache_writer(db).unwrap();
        let start = Instant::now();
        assert!(app.set_cache_encryption(true).unwrap().encrypt_image_caches);
        assert!(start.elapsed() < Duration::from_secs(2));
        assert!(app.set_cache_encryption(false).is_err());
        let late = posters_dir(db).join("late.jpg");
        std::fs::write(&late, &original).unwrap();
        drop(writer);
        loop {
            let task = app
                .tasks_list()
                .unwrap()
                .into_iter()
                .find(|task| task.task_type == "cache_encryption_migration")
                .unwrap();
            assert_ne!(task.state, "failed", "{:?}", task.error_message);
            if task.state == "completed" {
                assert_eq!(task.progress_pct, 100.);
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(10), "{task:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
        for path in [&poster.abs_path, &board, &analysis, &proxy, &late] {
            assert!(!path.exists());
            assert_eq!(
                read_cache_file_bytes(dir.path(), &path.with_extension(ENCRYPTED_EXT)).unwrap(),
                original
            );
        }
        assert_eq!(
            app.cached_poster_path(src.to_str().unwrap()),
            Some(poster.abs_path.with_extension(ENCRYPTED_EXT))
        );
        assert!(app.cached_poster_path("no-such-media.mp4").is_none());
        assert_eq!(std::fs::read(&src).unwrap(), b"not real media");
        assert!(!app.tasks_get_policy().unwrap().previews_enabled);
    }

    #[test]
    fn migration_resumes_after_sql_failure_and_never_clobbers_a_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(dir.path()).unwrap();
        let src = posters_dir(&db).join("old.jpg");
        let dest = src.with_extension(ENCRYPTED_EXT);
        write_cache_file_atomic(dir.path(), &src, b"original", false).unwrap();
        write_cache_file_atomic(dir.path(), &dest, b"different", true).unwrap();
        register_cache_entry(&db, "key", "posters", &src, Some("job"), Some("job"), 8);
        assert!(migrate_image_caches(&db, true, None, |_, _| {}).is_err());
        assert_eq!(
            read_cache_file_bytes(dir.path(), &dest).unwrap(),
            b"different"
        );
        assert!(src.exists());
        std::fs::remove_file(&dest).unwrap();
        db.lock_conn().unwrap().execute_batch("CREATE TRIGGER fail_update BEFORE UPDATE ON cache_entries BEGIN SELECT RAISE(ABORT, 'forced failure'); END;").unwrap();
        assert!(migrate_image_caches(&db, true, None, |_, _| {}).is_err());
        assert!(src.exists() && dest.exists());
        assert_eq!(
            read_cache_file_bytes(dir.path(), &dest).unwrap(),
            b"original"
        );
        db.lock_conn()
            .unwrap()
            .execute_batch("DROP TRIGGER fail_update;")
            .unwrap();
        let stop = AtomicBool::new(true);
        assert!(
            migrate_image_caches(&db, true, Some(&stop), |_, _| {})
                .unwrap()
                .cancelled
        );
        assert!(src.exists());
        assert_eq!(
            migrate_image_caches(&db, true, None, |_, _| {})
                .unwrap()
                .converted,
            1
        );
        assert!(!src.exists());
        let ns: String = db
            .lock_conn()
            .unwrap()
            .query_row(
                "SELECT namespace FROM cache_entries WHERE cache_key='key'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(ns, "posters_enc");
        assert_eq!(
            migrate_image_caches(&db, true, None, |_, _| {})
                .unwrap()
                .converted,
            0
        );
        std::fs::remove_file(dir.path().join(KEY_FILE_NAME)).unwrap();
        assert!(migrate_image_caches(&db, false, None, |_, _| {}).is_err());
        assert!(dest.exists() && !src.exists());
        assert!(!dir.path().join(KEY_FILE_NAME).exists());
    }

    #[test]
    fn stop_while_waiting_for_a_late_writer_never_publishes_an_uncommitted_copy() {
        let dir = tempfile::tempdir().unwrap();
        let app = crate::AppService::new_for_test(dir.path().to_owned()).unwrap();
        let db = &app.scheduler.db;
        let poster = posters_dir(db).join("late.jpg");
        let protected = poster.with_extension("msenc");
        let bytes = [0xff, 0xd8, 0xff, 0xdb, 1, 2, 3];
        for encrypt in [true, false] {
            let (src, dst) = if encrypt { (&poster, &protected) } else { (&protected, &poster) };
            write_cache_file_atomic(dir.path(), src, &bytes, !encrypt).unwrap();
            let mut writer = None;
            let stop = AtomicBool::new(false);
            let result = migrate_previews(db, encrypt, Some(&stop), None, |p| {
                match p.phase {
                    // The initial barrier and inventory are already complete.
                    MigrationPhase::Converting => writer = Some(cache_writer(db).unwrap()),
                    MigrationPhase::Waiting => {
                        assert!(writer.is_some());
                        assert_eq!((p.done, p.bytes), (0, 0));
                        assert!(!dst.exists(), "destination published before writer fence");
                        stop.store(true, Ordering::Relaxed);
                    }
                    _ => {}
                }
            }).unwrap();
            drop(writer);
            assert!(result.cancelled && result.converted == 0);
            assert!(!dst.exists());
            assert_eq!(read_cache_file_bytes(dir.path(), src).unwrap(), bytes);
            std::fs::remove_file(src).unwrap();
        }
    }

    #[test]
    fn preview_progress_counts_only_verified_files_and_cancels_during_writer_wait() {
        use std::time::{Duration, Instant};
        let dir = tempfile::tempdir().unwrap();
        let app = crate::AppService::new_for_test(dir.path().to_owned()).unwrap();
        let db = &app.scheduler.db;
        let posters = posters_dir(db);
        std::fs::create_dir_all(&posters).unwrap();
        std::fs::write(posters.join("a.jpg"), [1; 100]).unwrap();
        let board = dir.path().join("previews/storyboards");
        std::fs::create_dir_all(&board).unwrap();
        std::fs::write(board.join("b.jpg"), [2; 900]).unwrap();

        let writer = cache_writer(db).unwrap();
        let stop = AtomicBool::new(false);
        let before = Instant::now();
        let report = migrate_previews(db, true, Some(&stop), None, |p| {
            assert_eq!(p.phase, MigrationPhase::Waiting);
            assert_eq!(p.percent(), 0.0);
            stop.store(true, Ordering::Relaxed);
        }).unwrap();
        assert!(before.elapsed() < Duration::from_secs(3));
        assert!(report.cancelled);
        assert!(posters.join("a.jpg").is_file());
        drop(writer);

        let mut committed = vec![];
        let report = migrate_previews(db, true, None, None, |p| {
            if p.phase == MigrationPhase::Committed {
                committed.push((p.done, p.total, p.bytes, p.total_bytes, p.percent()));
            }
        }).unwrap();
        assert_eq!(report.converted, 2);
        assert_eq!(committed, vec![(1, 2, 100, 1000, 10.0), (2, 2, 1000, 1000, 99.0)]);
        assert!(migrate_image_caches(db, false, None, |_, _| {}).is_ok());
        assert_eq!(std::fs::read(board.join("b.jpg")).unwrap(), vec![2; 900]);
    }
}
