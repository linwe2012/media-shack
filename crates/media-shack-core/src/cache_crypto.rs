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

use crate::analysis::analysis_cache_dir;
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
    Ok(plain.to_vec())
}

#[cfg(target_os = "windows")]
fn wrap_key_for_disk(raw: &[u8; 32]) -> Result<Vec<u8>, String> {
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    use windows_sys::Win32::System::Memory::LocalFree;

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
    use windows_sys::Win32::Security::Cryptography::{
        CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    use windows_sys::Win32::System::Memory::LocalFree;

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
        let _ = file.sync_all();
    }
    #[cfg(not(unix))]
    {
        std::fs::write(&tmp, wrapped)
            .map_err(|e| format!("Failed to write temp cache key file: {e}"))?;
    }

    if let Err(e) = std::fs::rename(&tmp, key_path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("Failed to finalize cache key file: {e}"));
    }
    Ok(())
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

    if let Some(existing) = cache.get(&canonical_dir) {
        return Ok(*existing);
    }

    let key_path = app_data_dir.join(KEY_FILE_NAME);
    if key_path.is_file() {
        let stored = std::fs::read(&key_path)
            .map_err(|e| format!("Failed to read cache key file: {e}"))?;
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
    cache.insert(canonical_dir, key);
    Ok(key)
}

/// Reads a cached file from disk, transparently decrypting it in memory if it
/// starts with the `MSENC01\0` envelope header.
pub fn read_cache_file_bytes(app_data_dir: &Path, path: &Path) -> Result<Vec<u8>, String> {
    let raw = std::fs::read(path)
        .map_err(|e| format!("Failed to read cached file {}: {e}", path.display()))?;
    if is_encrypted_bytes(&raw) {
        let key = get_or_create_cache_key(app_data_dir)?;
        decrypt_bytes(&key, &raw)
    } else {
        Ok(raw)
    }
}

/// Loads and decodes a cached image (plaintext or encrypted `.msenc`) entirely in memory.
pub fn load_cached_image(
    app_data_dir: &Path,
    path: &Path,
) -> Result<image::DynamicImage, String> {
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

    let tmp_name = format!(
        ".{}.tmp.{}",
        dest.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("cache"),
        Uuid::new_v4()
    );
    let tmp = dest.with_file_name(tmp_name);
    std::fs::write(&tmp, &data)
        .map_err(|e| format!("Failed to write temp cache file {}: {e}", tmp.display()))?;
    #[cfg(target_os = "windows")]
    if dest.exists() {
        let _ = std::fs::remove_file(dest);
    }
    if let Err(e) = std::fs::rename(&tmp, dest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!(
            "Failed to finalize cache file {}: {e}",
            dest.display()
        ));
    }
    Ok(data.len() as u64)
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

fn collect_migration_files(dir: &Path, encrypt: bool, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_migration_files(&path, encrypt, out);
        } else if path.is_file() {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            if name.starts_with('.') || name.contains(".tmp.") {
                continue;
            }
            if encrypt {
                if is_plaintext_image_ext(&path) {
                    out.push(path);
                }
            } else if is_encrypted_path(&path) {
                out.push(path);
            }
        }
    }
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
) {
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

    if let Ok(conn) = db.lock_conn() {
        // Update cache_entries row(s) referencing the old path.
        let matching: Vec<(String, String)> = conn
            .prepare("SELECT cache_key, namespace FROM cache_entries WHERE rel_path = ?1 OR rel_path = ?2")
            .ok()
            .and_then(|mut stmt| {
                stmt.query_map(params![&old_rel, &old_abs], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })
                .ok()
                .map(|it| it.flatten().collect())
            })
            .unwrap_or_default();
        for (cache_key, ns) in matching {
            let next_ns = map_namespace_for_mode(&ns, encrypt);
            let _ = conn.execute(
                "UPDATE cache_entries SET rel_path = ?1, namespace = ?2, bytes = ?3 WHERE cache_key = ?4",
                params![&new_rel, &next_ns, new_bytes as i64, &cache_key],
            );
        }
        // Update catalog media_files.thumbnail_path if it pointed to this cached file.
        let _ = conn.execute(
            "UPDATE media_files SET thumbnail_path = ?1 WHERE thumbnail_path = ?2",
            params![&new_abs, &old_abs],
        );
    }
}

/// Migrates existing cached thumbnails, posters, storyboards, and analysis frames
/// between plaintext and encrypted (`.msenc`) storage in place, updating SQLite
/// `cache_entries` and `assets.thumbnail_path`.
pub fn migrate_image_caches(
    db: &Database,
    encrypt: bool,
    cancel: Option<&AtomicBool>,
    mut on_progress: impl FnMut(usize, usize),
) -> Result<CacheMigrationReport, String> {
    let mut candidates = Vec::new();
    collect_migration_files(&posters_dir(db), encrypt, &mut candidates);
    collect_migration_files(
        &db.app_data_dir.join("previews").join("storyboards"),
        encrypt,
        &mut candidates,
    );
    collect_migration_files(&analysis_cache_dir(db), encrypt, &mut candidates);

    let total = candidates.len();
    let mut report = CacheMigrationReport::default();
    if total == 0 {
        on_progress(0, 0);
        return Ok(report);
    }

    // Ensure key exists once up front so per-file work hits the in-memory cache.
    let key = get_or_create_cache_key(&db.app_data_dir)?;

    for (idx, src) in candidates.into_iter().enumerate() {
        if cancel.map(|c| c.load(Ordering::Relaxed)).unwrap_or(false) {
            report.cancelled = true;
            break;
        }
        let Ok(raw) = std::fs::read(&src) else {
            report.skipped += 1;
            on_progress(idx + 1, total);
            continue;
        };
        if encrypt {
            if is_encrypted_bytes(&raw) {
                report.skipped += 1;
                on_progress(idx + 1, total);
                continue;
            }
            let dest = src.with_extension(ENCRYPTED_EXT);
            match encrypt_bytes(&key, &raw) {
                Ok(enc) => {
                    let written = write_raw_atomic(&dest, &enc);
                    match written {
                        Ok(n) => {
                            let _ = std::fs::remove_file(&src);
                            update_db_paths_after_migration(db, &src, &dest, n, true);
                            report.converted += 1;
                        }
                        Err(_) => report.failed += 1,
                    }
                }
                Err(_) => report.failed += 1,
            }
        } else {
            if !is_encrypted_bytes(&raw) {
                report.skipped += 1;
                on_progress(idx + 1, total);
                continue;
            }
            match decrypt_bytes(&key, &raw) {
                Ok(plain) => {
                    let ext = sniff_image_ext(&plain);
                    let dest = src.with_extension(ext);
                    match write_raw_atomic(&dest, &plain) {
                        Ok(n) => {
                            let _ = std::fs::remove_file(&src);
                            update_db_paths_after_migration(db, &src, &dest, n, false);
                            report.converted += 1;
                        }
                        Err(_) => report.failed += 1,
                    }
                }
                Err(_) => report.failed += 1,
            }
        }
        on_progress(idx + 1, total);
    }

    Ok(report)
}

fn write_raw_atomic(dest: &Path, bytes: &[u8]) -> Result<u64, String> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create dir {}: {e}", parent.display()))?;
    }
    let tmp_name = format!(
        ".{}.tmp.{}",
        dest.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("cache"),
        Uuid::new_v4()
    );
    let tmp = dest.with_file_name(tmp_name);
    std::fs::write(&tmp, bytes)
        .map_err(|e| format!("Failed to write temp file {}: {e}", tmp.display()))?;
    #[cfg(target_os = "windows")]
    if dest.exists() {
        let _ = std::fs::remove_file(dest);
    }
    if let Err(e) = std::fs::rename(&tmp, dest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("Failed to rename temp file {}: {e}", dest.display()));
    }
    Ok(bytes.len() as u64)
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
        assert_ne!(enc1, enc2, "random salt + nonce must produce unique ciphertexts");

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
        let jpeg_bytes = vec![0xFFu8, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46, 0x00];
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
}
