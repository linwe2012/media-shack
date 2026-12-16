use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use uuid::Uuid;

pub const GITHUB_REPO_API_LATEST: &str =
    "https://api.github.com/repos/linwe2012/media-shack/releases/latest";
pub const GITHUB_RELEASES_PAGE: &str = "https://github.com/linwe2012/media-shack/releases";
const ALLOWED_DOWNLOAD_PREFIX: &str = "https://github.com/linwe2012/media-shack/releases/download/";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub tag_name: String,
    pub update_available: bool,
    pub release_name: String,
    pub release_notes: String,
    #[serde(default)]
    pub update_notes: Vec<String>,
    pub html_url: String,
    pub published_at: Option<String>,
    pub asset_name: Option<String>,
    pub asset_url: Option<String>,
    pub asset_size: Option<u64>,
    pub platform_label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateDownloadProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub percent: Option<f64>,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateDownloadResult {
    pub downloaded_path: String,
    pub launched: bool,
    #[serde(default)]
    pub self_updating: bool,
    #[serde(default)]
    pub requires_restart: bool,
    #[serde(default)]
    pub message: String,
    pub platform_os: String,
}

#[derive(Debug, Deserialize)]
struct GhRelease {
    tag_name: String,
    name: Option<String>,
    body: Option<String>,
    html_url: Option<String>,
    published_at: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Debug, Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    size: u64,
}

/// Parse a semver string like `"v0.3.0"` or `"0.3.0-rc.1"` into `(major, minor, patch, is_prerelease)`.
pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64, bool)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let without_build = trimmed.split('+').next()?.trim();
    let (core, is_pre) = match without_build.split_once('-') {
        Some((c, _)) => (c, true),
        None => (without_build, false),
    };
    let mut parts = core.split('.');
    let major: u64 = parts.next()?.parse().ok()?;
    let minor: u64 = parts.next().unwrap_or("0").parse().ok()?;
    let patch: u64 = parts.next().unwrap_or("0").parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch, is_pre))
}

/// Return true when `latest` represents a strictly newer version than `current`.
pub fn is_newer_version(latest: &str, current: &str) -> bool {
    let Some((l_maj, l_min, l_pat, l_pre)) = parse_semver(latest) else {
        return false;
    };
    let Some((c_maj, c_min, c_pat, c_pre)) = parse_semver(current) else {
        return false;
    };
    match (l_maj, l_min, l_pat).cmp(&(c_maj, c_min, c_pat)) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        // Stable release (is_pre == false) is newer than a prerelease of the same tuple.
        std::cmp::Ordering::Equal => !l_pre && c_pre,
    }
}

fn strip_markdown_links(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(open_bracket) = rest.find('[') {
        out.push_str(&rest[..open_bracket]);
        let after_open = &rest[open_bracket + 1..];
        if let Some(close_bracket) = after_open.find(']') {
            let label = &after_open[..close_bracket];
            let after_close = &after_open[close_bracket + 1..];
            if let Some(after_paren) = after_close.strip_prefix('(') {
                if let Some(close_paren) = after_paren.find(')') {
                    out.push_str(label);
                    rest = &after_paren[close_paren + 1..];
                    continue;
                }
            }
        }
        out.push('[');
        rest = after_open;
    }
    out.push_str(rest);
    out
}

fn clean_markdown_inline(input: &str) -> String {
    let no_links = strip_markdown_links(input);
    no_links
        .replace("**", "")
        .replace("__", "")
        .replace('`', "")
        .trim()
        .to_string()
}

fn is_markdown_table_line(trimmed: &str) -> bool {
    if trimmed.starts_with('|') && trimmed.ends_with('|') && trimmed.len() >= 2 {
        return true;
    }
    let pipe_count = trimmed.bytes().filter(|&b| b == b'|').count();
    if pipe_count >= 2 {
        let is_sep = trimmed
            .chars()
            .all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'));
        if is_sep || trimmed.starts_with('|') {
            return true;
        }
    }
    false
}

/// Extract human-readable update messages from a GitHub Release body, excluding
/// the `## Downloads` section, Markdown download tables, and boilerplate links.
pub fn extract_update_notes_without_downloads(raw: &str) -> Vec<String> {
    let normalized = raw.replace("\r\n", "\n");
    let mut items: Vec<String> = Vec::new();
    let mut in_downloads_section = false;

    for line in normalized.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
        if hashes > 0 && hashes <= 6 && trimmed.as_bytes().get(hashes) == Some(&b' ') {
            let heading = clean_markdown_inline(&trimmed[hashes..]);
            let lower = heading.to_ascii_lowercase();
            if lower == "downloads" || lower.starts_with("downloads ") {
                in_downloads_section = true;
                continue;
            }
            in_downloads_section = false;
            if matches!(
                lower.as_str(),
                "what's changed" | "whats changed" | "changelog" | "changes" | "release notes"
            ) {
                continue;
            }
            if !heading.is_empty() {
                items.push(heading);
            }
            continue;
        }

        if in_downloads_section || is_markdown_table_line(trimmed) {
            continue;
        }

        let stripped_bullet = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("+ "))
            .or_else(|| trimmed.strip_prefix("• "))
            .unwrap_or(trimmed);

        let cleaned = clean_markdown_inline(stripped_bullet);
        if cleaned.is_empty() {
            continue;
        }

        let lower = cleaned.to_ascii_lowercase();
        if lower.starts_with("full changelog:") {
            continue;
        }

        let base_key = cleaned
            .rsplit_once(" (")
            .map(|(prefix, _)| prefix.trim())
            .unwrap_or(cleaned.as_str())
            .to_ascii_lowercase();
        let duplicate = items.iter().any(|existing| {
            let ex_key = existing
                .rsplit_once(" (")
                .map(|(prefix, _)| prefix.trim())
                .unwrap_or(existing.as_str())
                .to_ascii_lowercase();
            ex_key == base_key
        });
        if !duplicate {
            items.push(cleaned);
        }
    }

    items
}

/// Format cleaned update notes (without the download table) as a plain-text bulleted list.
pub fn format_release_notes_without_downloads(raw: &str) -> String {
    extract_update_notes_without_downloads(raw)
        .into_iter()
        .map(|item| format!("• {item}"))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn is_portable_install_dir(exe_dir: &Path) -> bool {
    exe_dir.join("portable.flag").is_file()
        || exe_dir.join("portable.txt").is_file()
        || exe_dir.join("data").is_dir()
}

pub fn is_portable_mode() -> bool {
    #[cfg(target_os = "windows")]
    {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                return is_portable_install_dir(dir);
            }
        }
    }
    false
}

pub fn current_platform_label() -> &'static str {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "macOS Apple Silicon (.dmg)"
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        "macOS Intel (.dmg)"
    }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        if is_portable_mode() {
            "Windows x64 Portable (.zip)"
        } else {
            "Windows x64 (.exe)"
        }
    }
    #[cfg(not(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "x86_64"),
    )))]
    {
        "Unsupported auto-installer platform"
    }
}

pub fn current_platform_label_for_product(product: UpdateTargetProduct) -> &'static str {
    match product {
        UpdateTargetProduct::Tauri => current_platform_label(),
        UpdateTargetProduct::Gpui => {
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            {
                "macOS Apple Silicon (.zip)"
            }
            #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
            {
                "macOS Intel (.zip)"
            }
            #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
            {
                "Windows x64 (.zip)"
            }
            #[cfg(not(any(
                all(target_os = "macos", target_arch = "aarch64"),
                all(target_os = "macos", target_arch = "x86_64"),
                all(target_os = "windows", target_arch = "x86_64"),
            )))]
            {
                "Unsupported auto-installer platform"
            }
        }
    }
}

fn asset_suffix_candidates() -> &'static [&'static str] {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        &["aarch64.dmg", "arm64.dmg"]
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        &["x64.dmg", "x86_64.dmg"]
    }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        if is_portable_mode() {
            &["x64-portable.zip", "-portable.zip"]
        } else {
            &["x64-setup.exe", ".exe"]
        }
    }
    #[cfg(not(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "x86_64"),
    )))]
    {
        &[]
    }
}

#[cfg(test)]
fn select_matching_asset_with_suffixes<'a>(
    assets: &'a [GhAsset],
    suffixes: &[&str],
) -> Option<&'a GhAsset> {
    for suffix in suffixes {
        if let Some(found) = assets
            .iter()
            .find(|a| a.name.to_ascii_lowercase().ends_with(suffix))
        {
            return Some(found);
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateTargetProduct {
    Tauri,
    Gpui,
}

fn select_matching_asset_for_product(
    assets: &[GhAsset],
    product: UpdateTargetProduct,
) -> Option<&GhAsset> {
    match product {
        UpdateTargetProduct::Tauri => {
            let non_gpui: Vec<&GhAsset> = assets
                .iter()
                .filter(|a| !a.name.to_ascii_lowercase().contains("gpui"))
                .collect();
            for suffix in asset_suffix_candidates() {
                if let Some(found) = non_gpui
                    .iter()
                    .find(|a| a.name.to_ascii_lowercase().ends_with(suffix))
                {
                    return Some(*found);
                }
            }
            None
        }
        UpdateTargetProduct::Gpui => {
            let gpui_assets: Vec<&GhAsset> = assets
                .iter()
                .filter(|a| a.name.to_ascii_lowercase().contains("gpui"))
                .collect();
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            let suffixes: &[&str] = &["macos-arm64.zip", "aarch64.dmg", "arm64.dmg", ".zip"];
            #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
            let suffixes: &[&str] = &["macos-x64.zip", "x64.dmg", "x86_64.dmg", ".zip"];
            #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
            let suffixes: &[&str] = &["windows-x64.zip", "x64.zip", ".exe"];
            #[cfg(not(any(
                all(target_os = "macos", target_arch = "aarch64"),
                all(target_os = "macos", target_arch = "x86_64"),
                all(target_os = "windows", target_arch = "x86_64"),
            )))]
            let suffixes: &[&str] = &[];

            for suffix in suffixes {
                if let Some(found) = gpui_assets
                    .iter()
                    .find(|a| a.name.to_ascii_lowercase().ends_with(suffix))
                {
                    return Some(*found);
                }
            }
            None
        }
    }
}

/// Query GitHub Releases for the latest published release and compare against `CARGO_PKG_VERSION`.
pub fn check_latest_release() -> Result<UpdateCheckResult, String> {
    check_latest_release_for_product(env!("CARGO_PKG_VERSION"), UpdateTargetProduct::Tauri)
}

/// Query GitHub Releases for the latest published release and compare against an explicit `current_version`.
pub fn check_latest_release_for_version(
    current_version: &str,
) -> Result<UpdateCheckResult, String> {
    check_latest_release_for_product(current_version, UpdateTargetProduct::Tauri)
}

/// Query GitHub Releases for a specific frontend product (`Tauri` vs `Gpui`) and version.
pub fn check_latest_release_for_product(
    current_version: &str,
    product: UpdateTargetProduct,
) -> Result<UpdateCheckResult, String> {
    let current = current_version.to_string();
    let user_agent = format!("media-shack/{current}");
    let resp = ureq::get(GITHUB_REPO_API_LATEST)
        .set("User-Agent", &user_agent)
        .set("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(15))
        .call()
        .map_err(|e| format!("Failed to reach GitHub Releases: {e}"))?;

    let rel: GhRelease = resp
        .into_json()
        .map_err(|e| format!("Invalid response from GitHub Releases API: {e}"))?;

    let raw_body = rel.body.unwrap_or_default();
    let update_notes = extract_update_notes_without_downloads(&raw_body);
    let release_notes = format_release_notes_without_downloads(&raw_body);

    if rel.draft || rel.prerelease {
        return Ok(UpdateCheckResult {
            current_version: current.clone(),
            latest_version: current,
            tag_name: rel.tag_name,
            update_available: false,
            release_name: rel.name.unwrap_or_default(),
            release_notes,
            update_notes,
            html_url: rel
                .html_url
                .unwrap_or_else(|| GITHUB_RELEASES_PAGE.to_string()),
            published_at: rel.published_at,
            asset_name: None,
            asset_url: None,
            asset_size: None,
            platform_label: current_platform_label_for_product(product).to_string(),
        });
    }

    let latest_version = rel.tag_name.trim_start_matches(['v', 'V']).to_string();
    let update_available = is_newer_version(&rel.tag_name, &current);
    let matched = select_matching_asset_for_product(&rel.assets, product);

    Ok(UpdateCheckResult {
        current_version: current,
        latest_version,
        tag_name: rel.tag_name.clone(),
        update_available,
        release_name: rel
            .name
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(rel.tag_name),
        release_notes,
        update_notes,
        html_url: rel
            .html_url
            .unwrap_or_else(|| GITHUB_RELEASES_PAGE.to_string()),
        published_at: rel.published_at,
        asset_name: matched.map(|a| a.name.clone()),
        asset_url: matched.map(|a| a.browser_download_url.clone()),
        asset_size: matched.map(|a| a.size),
        platform_label: current_platform_label_for_product(product).to_string(),
    })
}

pub(crate) fn is_trusted_update_asset_url(url: &str) -> bool {
    url.starts_with(ALLOWED_DOWNLOAD_PREFIX)
}

fn download_asset_to_updates_dir<F>(
    app_data_dir: &Path,
    asset_url: &str,
    asset_name: &str,
    on_progress: &mut F,
) -> Result<(PathBuf, PathBuf, u64, Option<u64>), String>
where
    F: FnMut(UpdateDownloadProgress),
{
    if !is_trusted_update_asset_url(asset_url) {
        return Err("Refusing update download from untrusted URL.".to_string());
    }

    let safe_name = Path::new(asset_name)
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty() && !s.contains(".."))
        .ok_or_else(|| "Invalid update asset filename.".to_string())?;

    let updates_dir = app_data_dir.join("updates");
    std::fs::create_dir_all(&updates_dir)
        .map_err(|e| format!("Failed creating updates folder: {e}"))?;

    let dest_path = updates_dir.join(safe_name);
    let part_path = updates_dir.join(format!("{safe_name}.part"));

    let user_agent = format!("media-shack/{}", env!("CARGO_PKG_VERSION"));
    let resp = ureq::get(asset_url)
        .set("User-Agent", &user_agent)
        .timeout(Duration::from_secs(300))
        .call()
        .map_err(|e| format!("Failed downloading update asset: {e}"))?;

    let total_bytes = resp
        .header("Content-Length")
        .and_then(|v| v.parse::<u64>().ok());

    on_progress(UpdateDownloadProgress {
        downloaded_bytes: 0,
        total_bytes,
        percent: total_bytes.map(|_| 0.0),
        status: "downloading".to_string(),
    });

    let mut reader = resp.into_reader();
    let mut out = File::create(&part_path)
        .map_err(|e| format!("Failed creating temporary update file: {e}"))?;

    let mut buf = [0u8; 65536];
    let mut downloaded: u64 = 0;
    let mut last_emit = Instant::now();

    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("Error reading update stream: {e}"))?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])
            .map_err(|e| format!("Error writing update file: {e}"))?;
        downloaded += n as u64;

        if last_emit.elapsed() >= Duration::from_millis(100) {
            let pct = total_bytes.and_then(|t| {
                if t > 0 {
                    Some(((downloaded as f64 / t as f64) * 100.0).min(100.0))
                } else {
                    None
                }
            });
            on_progress(UpdateDownloadProgress {
                downloaded_bytes: downloaded,
                total_bytes,
                percent: pct,
                status: "downloading".to_string(),
            });
            last_emit = Instant::now();
        }
    }

    out.flush()
        .map_err(|e| format!("Failed flushing downloaded update: {e}"))?;
    drop(out);

    if downloaded == 0 {
        let _ = std::fs::remove_file(&part_path);
        return Err("Downloaded update file was empty.".to_string());
    }

    on_progress(UpdateDownloadProgress {
        downloaded_bytes: downloaded,
        total_bytes: total_bytes.or(Some(downloaded)),
        percent: Some(100.0),
        status: "downloading".to_string(),
    });

    if dest_path.exists() {
        let _ = std::fs::remove_file(&dest_path);
    }
    std::fs::rename(&part_path, &dest_path)
        .map_err(|e| format!("Failed finalizing downloaded update: {e}"))?;

    Ok((updates_dir, dest_path, downloaded, total_bytes))
}

/// Download a release installer asset strictly from the Media Shack GitHub Releases URL
/// into `app_data_dir/updates/` and optionally open/launch it.
pub fn download_release_asset<F>(
    app_data_dir: &Path,
    asset_url: &str,
    asset_name: &str,
    auto_launch: bool,
    mut on_progress: F,
) -> Result<UpdateDownloadResult, String>
where
    F: FnMut(UpdateDownloadProgress),
{
    let (_, dest_path, downloaded, total_bytes) =
        download_asset_to_updates_dir(app_data_dir, asset_url, asset_name, &mut on_progress)?;

    on_progress(UpdateDownloadProgress {
        downloaded_bytes: downloaded,
        total_bytes: total_bytes.or(Some(downloaded)),
        percent: Some(100.0),
        status: "ready".to_string(),
    });

    let launched = if auto_launch {
        launch_installer(&dest_path)?;
        true
    } else {
        false
    };

    Ok(UpdateDownloadResult {
        downloaded_path: dest_path.to_string_lossy().to_string(),
        launched,
        self_updating: false,
        requires_restart: false,
        message: if launched {
            "Opened downloaded installer.".to_string()
        } else {
            "Downloaded installer to updates folder.".to_string()
        },
        platform_os: std::env::consts::OS.to_string(),
    })
}

/// Download a release installer and perform in-place replacement + relaunch when running from
/// a packaged desktop installation (strips macOS quarantine xattrs automatically; uses silent NSIS
/// replacement on Windows). Falls back to opening the installer cleanly in dev builds.
pub fn prepare_and_launch_self_update<F>(
    app_data_dir: &Path,
    asset_url: &str,
    asset_name: &str,
    mut on_progress: F,
) -> Result<UpdateDownloadResult, String>
where
    F: FnMut(UpdateDownloadProgress),
{
    let (updates_dir, dest_path, downloaded, total_bytes) =
        download_asset_to_updates_dir(app_data_dir, asset_url, asset_name, &mut on_progress)?;

    #[cfg(target_os = "macos")]
    {
        prepare_macos_self_update(
            &updates_dir,
            &dest_path,
            downloaded,
            total_bytes,
            &mut on_progress,
        )
    }

    #[cfg(target_os = "windows")]
    {
        prepare_windows_self_update(
            &updates_dir,
            &dest_path,
            downloaded,
            total_bytes,
            &mut on_progress,
        )
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = updates_dir;
        on_progress(UpdateDownloadProgress {
            downloaded_bytes: downloaded,
            total_bytes: total_bytes.or(Some(downloaded)),
            percent: Some(100.0),
            status: "ready".to_string(),
        });
        launch_installer(&dest_path)?;
        Ok(UpdateDownloadResult {
            downloaded_path: dest_path.to_string_lossy().to_string(),
            launched: true,
            self_updating: false,
            requires_restart: false,
            message: "Opened update package.".to_string(),
            platform_os: std::env::consts::OS.to_string(),
        })
    }
}

#[cfg(target_os = "macos")]
fn find_macos_app_bundle_from_exe(exe_path: &Path) -> Option<PathBuf> {
    let path_str = exe_path.to_string_lossy();
    if path_str.contains("/target/debug/") || path_str.contains("/target/release/") {
        return None;
    }
    for anc in exe_path.ancestors() {
        if anc.extension().and_then(|e| e.to_str()) == Some("app")
            && anc.join("Contents/MacOS").is_dir()
        {
            return Some(anc.to_path_buf());
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn find_app_bundle_in_dir(
    root: &Path,
    preferred_name: &std::ffi::OsStr,
    expected_exe_name: &std::ffi::OsStr,
) -> Option<PathBuf> {
    let matches_exe = |app_dir: &Path| -> bool {
        app_dir.is_dir()
            && app_dir.extension().and_then(|s| s.to_str()) == Some("app")
            && app_dir
                .join("Contents/MacOS")
                .join(expected_exe_name)
                .is_file()
    };
    let preferred = root.join(preferred_name);
    if matches_exe(&preferred) {
        return Some(preferred);
    }
    let Ok(entries) = std::fs::read_dir(root) else {
        return None;
    };
    let mut subdirs = Vec::new();
    for ent in entries.flatten() {
        let p = ent.path();
        if matches_exe(&p) {
            return Some(p);
        }
        if p.is_dir() && p.extension().and_then(|s| s.to_str()) != Some("app") {
            subdirs.push(p);
        }
    }
    for sub in subdirs {
        let pref2 = sub.join(preferred_name);
        if matches_exe(&pref2) {
            return Some(pref2);
        }
        if let Ok(inner) = std::fs::read_dir(&sub) {
            for ent in inner.flatten() {
                let p = ent.path();
                if matches_exe(&p) {
                    return Some(p);
                }
            }
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

#[cfg(target_os = "macos")]
struct DmgMountGuard {
    mount_point: PathBuf,
}

#[cfg(target_os = "macos")]
impl Drop for DmgMountGuard {
    fn drop(&mut self) {
        let _ = std::process::Command::new("hdiutil")
            .args(["detach", "-quiet"])
            .arg(&self.mount_point)
            .output()
            .or_else(|_| {
                std::process::Command::new("hdiutil")
                    .args(["detach", "-force", "-quiet"])
                    .arg(&self.mount_point)
                    .output()
            });
        let _ = std::fs::remove_dir(&self.mount_point);
    }
}

#[cfg(target_os = "macos")]
fn prepare_macos_self_update<F>(
    updates_dir: &Path,
    dmg_path: &Path,
    downloaded: u64,
    total_bytes: Option<u64>,
    on_progress: &mut F,
) -> Result<UpdateDownloadResult, String>
where
    F: FnMut(UpdateDownloadProgress),
{
    let is_zip = dmg_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.eq_ignore_ascii_case("zip"))
        .unwrap_or(false);
    let pkg_kind = if is_zip { "ZIP" } else { "DMG" };

    let Ok(cur_exe) = std::env::current_exe() else {
        on_progress(UpdateDownloadProgress {
            downloaded_bytes: downloaded,
            total_bytes: total_bytes.or(Some(downloaded)),
            percent: Some(100.0),
            status: "ready".to_string(),
        });
        launch_installer(dmg_path)?;
        return Ok(UpdateDownloadResult {
            downloaded_path: dmg_path.to_string_lossy().to_string(),
            launched: true,
            self_updating: false,
            requires_restart: false,
            message: format!("Could not locate running app executable; opened {pkg_kind} instead."),
            platform_os: std::env::consts::OS.to_string(),
        });
    };

    let Some(target_app) = find_macos_app_bundle_from_exe(&cur_exe) else {
        on_progress(UpdateDownloadProgress {
            downloaded_bytes: downloaded,
            total_bytes: total_bytes.or(Some(downloaded)),
            percent: Some(100.0),
            status: "ready".to_string(),
        });
        launch_installer(dmg_path)?;
        return Ok(UpdateDownloadResult {
            downloaded_path: dmg_path.to_string_lossy().to_string(),
            launched: true,
            self_updating: false,
            requires_restart: false,
            message: format!("Running outside packaged .app bundle; opened {pkg_kind} instead."),
            platform_os: std::env::consts::OS.to_string(),
        });
    };

    on_progress(UpdateDownloadProgress {
        downloaded_bytes: downloaded,
        total_bytes: total_bytes.or(Some(downloaded)),
        percent: Some(100.0),
        status: "preparing".to_string(),
    });

    let uid = Uuid::new_v4().to_string();
    let target_name = target_app
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| std::ffi::OsString::from("Media Shack.app"));
    let expected_exe_name = cur_exe
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| std::ffi::OsString::from("media-shack"));
    let is_zip = dmg_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.eq_ignore_ascii_case("zip"))
        .unwrap_or(false);

    let staged_dir = updates_dir.join("staged-app");
    if staged_dir.exists() {
        let _ = std::fs::remove_dir_all(&staged_dir);
    }
    std::fs::create_dir_all(&staged_dir)
        .map_err(|e| format!("Failed creating staging folder: {e}"))?;
    let staged_app = staged_dir.join(&target_name);

    if is_zip {
        let extract_dir = updates_dir.join(format!("zip-{uid}"));
        std::fs::create_dir_all(&extract_dir)
            .map_err(|e| format!("Failed creating ZIP extraction directory: {e}"))?;
        let unzip_out = std::process::Command::new("ditto")
            .args(["-xk"])
            .arg(dmg_path)
            .arg(&extract_dir)
            .output()
            .map_err(|e| format!("Failed launching ditto to extract ZIP: {e}"))?;
        if !unzip_out.status.success() {
            let _ = std::fs::remove_dir_all(&extract_dir);
            return Err(format!(
                "Failed extracting update ZIP: {}",
                String::from_utf8_lossy(&unzip_out.stderr).trim()
            ));
        }
        let src_app = find_app_bundle_in_dir(&extract_dir, &target_name, &expected_exe_name);
        let Some(src_app) = src_app else {
            let _ = std::fs::remove_dir_all(&extract_dir);
            return Err(format!(
                "Extracted update ZIP does not contain a matching .app bundle with Contents/MacOS/{}.",
                expected_exe_name.to_string_lossy()
            ));
        };
        let ditto_out = std::process::Command::new("ditto")
            .arg(&src_app)
            .arg(&staged_app)
            .output()
            .map_err(|e| format!("Failed staging extracted app bundle: {e}"))?;
        let _ = std::fs::remove_dir_all(&extract_dir);
        if !ditto_out.status.success() {
            return Err(format!(
                "Failed staging updated app bundle: {}",
                String::from_utf8_lossy(&ditto_out.stderr).trim()
            ));
        }
    } else {
        let mount_point = updates_dir.join(format!("mnt-{uid}"));
        std::fs::create_dir_all(&mount_point)
            .map_err(|e| format!("Failed creating DMG mount directory: {e}"))?;

        let attach_out = std::process::Command::new("hdiutil")
            .arg("attach")
            .arg(dmg_path)
            .args(["-nobrowse", "-readonly", "-mountpoint"])
            .arg(&mount_point)
            .output()
            .map_err(|e| format!("Failed launching hdiutil: {e}"))?;
        if !attach_out.status.success() {
            let _ = std::fs::remove_dir(&mount_point);
            return Err(format!(
                "Failed mounting update DMG: {}",
                String::from_utf8_lossy(&attach_out.stderr).trim()
            ));
        }
        let _mount_guard = DmgMountGuard {
            mount_point: mount_point.clone(),
        };

        let Some(src_app) = find_app_bundle_in_dir(&mount_point, &target_name, &expected_exe_name)
        else {
            return Err(format!(
                "Mounted DMG does not contain a matching .app bundle with Contents/MacOS/{}.",
                expected_exe_name.to_string_lossy()
            ));
        };

        let ditto_out = std::process::Command::new("ditto")
            .arg(&src_app)
            .arg(&staged_app)
            .output()
            .map_err(|e| format!("Failed running ditto: {e}"))?;
        if !ditto_out.status.success() {
            return Err(format!(
                "Failed extracting updated app bundle: {}",
                String::from_utf8_lossy(&ditto_out.stderr).trim()
            ));
        }
        drop(_mount_guard);
    }

    if !staged_app
        .join("Contents/MacOS")
        .join(&expected_exe_name)
        .is_file()
    {
        return Err(format!(
            "Updated app bundle failed validation: missing Contents/MacOS/{}.",
            expected_exe_name.to_string_lossy()
        ));
    }

    // Strip any quarantine / extended attributes on staged bundle before swapping.
    let _ = std::process::Command::new("xattr")
        .args(["-cr"])
        .arg(&staged_app)
        .output();

    on_progress(UpdateDownloadProgress {
        downloaded_bytes: downloaded,
        total_bytes: total_bytes.or(Some(downloaded)),
        percent: Some(100.0),
        status: "installing".to_string(),
    });

    let backup_app = updates_dir.join(format!("backup-{uid}.app"));
    let log_file = updates_dir.join("self-update.log");
    let script_path = updates_dir.join(format!("apply-update-{uid}.sh"));
    let admin_script_path = updates_dir.join(format!("admin-swap-{uid}.sh"));

    let q_staged = shell_quote(&staged_app.to_string_lossy());
    let q_target = shell_quote(&target_app.to_string_lossy());
    let q_backup = shell_quote(&backup_app.to_string_lossy());
    let q_script = shell_quote(&script_path.to_string_lossy());
    let q_admin_script = shell_quote(&admin_script_path.to_string_lossy());
    let q_dmg = shell_quote(&dmg_path.to_string_lossy());
    let q_target_parent = shell_quote(
        &target_app
            .parent()
            .unwrap_or_else(|| Path::new("/Applications"))
            .to_string_lossy(),
    );

    let admin_script_body = format!(
        r#"#!/bin/sh
set -u
STAGED={q_staged}
TARGET={q_target}
BACKUP={q_backup}
rm -rf "$BACKUP" 2>/dev/null || true
if [ -e "$TARGET" ]; then
  mv "$TARGET" "$BACKUP" || exit 1
fi
if ! mv "$STAGED" "$TARGET" 2>/dev/null; then
  ditto "$STAGED" "$TARGET" || {{
    rm -rf "$TARGET" 2>/dev/null || true
    if [ -e "$BACKUP" ]; then
      mv "$BACKUP" "$TARGET" 2>/dev/null || true
    fi
    exit 1
  }}
  rm -rf "$STAGED" 2>/dev/null || true
fi
xattr -cr "$TARGET" >/dev/null 2>&1 || true
rm -rf "$BACKUP" 2>/dev/null || true
"#
    );
    std::fs::write(&admin_script_path, admin_script_body)
        .map_err(|e| format!("Failed writing admin updater helper script: {e}"))?;
    {
        use std::os::unix::fs::PermissionsExt;
        let _ =
            std::fs::set_permissions(&admin_script_path, std::fs::Permissions::from_mode(0o700));
    }

    let pid = std::process::id();
    let script_body = build_macos_self_update_script(
        pid,
        &q_staged,
        &q_target,
        &q_target_parent,
        &q_backup,
        &q_script,
        &q_admin_script,
        &q_dmg,
    );

    std::fs::write(&script_path, script_body)
        .map_err(|e| format!("Failed writing updater helper script: {e}"))?;
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o700));
    }

    let log_out = File::create(&log_file).ok();
    let mut cmd = std::process::Command::new("/bin/sh");
    cmd.arg(&script_path).stdin(std::process::Stdio::null());
    if let Some(lf) = log_out {
        if let Ok(lf_err) = lf.try_clone() {
            cmd.stdout(std::process::Stdio::from(lf))
                .stderr(std::process::Stdio::from(lf_err));
        }
    }
    unsafe {
        use std::os::unix::process::CommandExt;
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    cmd.spawn()
        .map_err(|e| format!("Failed starting updater helper: {e}"))?;

    Ok(UpdateDownloadResult {
        downloaded_path: dmg_path.to_string_lossy().to_string(),
        launched: true,
        self_updating: true,
        requires_restart: true,
        message: "Replacing app bundle, stripping quarantine attributes, and relaunching…"
            .to_string(),
        platform_os: std::env::consts::OS.to_string(),
    })
}

#[cfg(target_os = "macos")]
#[allow(clippy::too_many_arguments)]
fn build_macos_self_update_script(
    pid: u32,
    q_staged: &str,
    q_target: &str,
    q_target_parent: &str,
    q_backup: &str,
    q_script: &str,
    q_admin_script: &str,
    q_dmg: &str,
) -> String {
    format!(
        r#"#!/bin/sh
set -u
OLD_PID={pid}
STAGED={q_staged}
TARGET={q_target}
TARGET_DIR={q_target_parent}
BACKUP={q_backup}
SELF_SCRIPT={q_script}
ADMIN_SCRIPT={q_admin_script}
DMG_FILE={q_dmg}

i=0
while kill -0 "$OLD_PID" 2>/dev/null && [ "$i" -lt 120 ]; do
  sleep 0.25
  i=$((i + 1))
done
if kill -0 "$OLD_PID" 2>/dev/null; then
  echo "Previous process PID $OLD_PID did not exit within 30s; aborting self-update." >&2
  exit 1
fi
sleep 0.4

swap_direct() {{
  rm -rf "$BACKUP" 2>/dev/null || true
  if [ -e "$TARGET" ]; then
    mv "$TARGET" "$BACKUP" || return 1
  fi
  if ! mv "$STAGED" "$TARGET" 2>/dev/null; then
    ditto "$STAGED" "$TARGET" || {{
      rm -rf "$TARGET" 2>/dev/null || true
      if [ -e "$BACKUP" ]; then
        mv "$BACKUP" "$TARGET" 2>/dev/null || true
      fi
      return 1
    }}
    rm -rf "$STAGED" 2>/dev/null || true
  fi
  xattr -cr "$TARGET" >/dev/null 2>&1 || true
  rm -rf "$BACKUP" 2>/dev/null || true
  return 0
}}

if [ -w "$TARGET_DIR" ] && ( [ ! -e "$TARGET" ] || [ -w "$TARGET" ] ); then
  if ! swap_direct; then
    exit 1
  fi
else
  /usr/bin/osascript -e 'on run argv' -e 'do shell script (item 1 of argv) with administrator privileges' -e 'end run' "$ADMIN_SCRIPT" || exit 1
fi

rm -f "$DMG_FILE" "$SELF_SCRIPT" "$ADMIN_SCRIPT" 2>/dev/null || true
open -n "$TARGET" >/dev/null 2>&1 || open "$TARGET" >/dev/null 2>&1 || true
"#
    )
}

#[cfg(target_os = "windows")]
fn spawn_detached_powershell(script_path: &Path, log_path: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x00000200;

    let mut cmd = std::process::Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(script_path)
        .stdin(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);

    if let Ok(lf) = File::create(log_path) {
        if let Ok(lf_err) = lf.try_clone() {
            cmd.stdout(std::process::Stdio::from(lf))
                .stderr(std::process::Stdio::from(lf_err));
        } else {
            cmd.stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
        }
    } else {
        cmd.stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
    }

    cmd.spawn()
        .map_err(|e| format!("Failed launching Windows updater helper: {e}"))?;
    Ok(())
}

#[cfg(target_os = "windows")]
fn ps_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

#[cfg(target_os = "windows")]
fn is_packaged_windows_exe(exe_path: &Path) -> bool {
    let lower = exe_path.to_string_lossy().to_ascii_lowercase();
    !(lower.contains("\\target\\debug\\") || lower.contains("\\target\\release\\"))
}

#[cfg(target_os = "windows")]
fn resolve_portable_staged_root(
    staged_dir: &Path,
    expected_exe_name: &str,
) -> Result<PathBuf, String> {
    if staged_dir.join(expected_exe_name).is_file() {
        return Ok(staged_dir.to_path_buf());
    }
    let child_dirs: Vec<PathBuf> = std::fs::read_dir(staged_dir)
        .map_err(|e| format!("Failed inspecting extracted portable update: {e}"))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    if child_dirs.len() == 1 && child_dirs[0].join(expected_exe_name).is_file() {
        return Ok(child_dirs[0].clone());
    }
    Err(format!(
        "Downloaded portable archive does not contain {expected_exe_name}."
    ))
}

#[cfg(target_os = "windows")]
fn build_windows_nsis_update_script(
    pid: u32,
    installer_path: &Path,
    cur_exe: &Path,
    script_path: &Path,
) -> String {
    let ps_installer = ps_single_quote(&installer_path.to_string_lossy());
    let ps_exe = ps_single_quote(&cur_exe.to_string_lossy());
    let ps_script = ps_single_quote(&script_path.to_string_lossy());

    format!(
        r#"$ErrorActionPreference = 'SilentlyContinue'
$oldPid = {pid}
for ($i = 0; $i -lt 240; $i++) {{
  if (-not (Get-Process -Id $oldPid -ErrorAction SilentlyContinue)) {{ break }}
  Start-Sleep -Milliseconds 250
}}
if (Get-Process -Id $oldPid -ErrorAction SilentlyContinue) {{
  Write-Error "Previous process PID $oldPid did not exit within 60s; aborting self-update."
  exit 1
}}
Start-Sleep -Milliseconds 400
$installer = {ps_installer}
$exePath = {ps_exe}
$selfScript = {ps_script}
$proc = Start-Process -FilePath $installer -ArgumentList '/S' -Wait -PassThru
if (Test-Path $exePath) {{
  Start-Process -FilePath $exePath
}}
Remove-Item -Path $selfScript -Force
"#
    )
}

#[cfg(target_os = "windows")]
fn build_windows_portable_update_script(
    pid: u32,
    staged_dir: &Path,
    staged_root: &Path,
    install_dir: &Path,
    zip_path: &Path,
    cur_exe: &Path,
    script_path: &Path,
) -> String {
    let ps_staged_dir = ps_single_quote(&staged_dir.to_string_lossy());
    let ps_staged_root = ps_single_quote(&staged_root.to_string_lossy());
    let ps_install_dir = ps_single_quote(&install_dir.to_string_lossy());
    let ps_zip = ps_single_quote(&zip_path.to_string_lossy());
    let ps_exe = ps_single_quote(&cur_exe.to_string_lossy());
    let ps_script = ps_single_quote(&script_path.to_string_lossy());

    format!(
        r#"$ErrorActionPreference = 'Continue'
$oldPid = {pid}
for ($i = 0; $i -lt 240; $i++) {{
  if (-not (Get-Process -Id $oldPid -ErrorAction SilentlyContinue)) {{ break }}
  Start-Sleep -Milliseconds 250
}}
if (Get-Process -Id $oldPid -ErrorAction SilentlyContinue) {{
  Write-Error "Previous process PID $oldPid did not exit within 60s; aborting portable update."
  exit 1
}}
Start-Sleep -Milliseconds 500
$stagedDir = {ps_staged_dir}
$stagedRoot = {ps_staged_root}
$installDir = {ps_install_dir}
$zipFile = {ps_zip}
$exePath = {ps_exe}
$selfScript = {ps_script}
$copyFailed = $false

Get-ChildItem -LiteralPath $stagedRoot -Force | ForEach-Object {{
  if ($_.Name -ieq 'data') {{ return }}
  $dest = Join-Path $installDir $_.Name
  for ($try = 0; $try -lt 30; $try++) {{
    try {{
      if ($_.PSIsContainer) {{
        New-Item -ItemType Directory -Force -Path $dest | Out-Null
        Copy-Item -Path (Join-Path $_.FullName '*') -Destination $dest -Recurse -Force -ErrorAction Stop
      }} else {{
        Copy-Item -LiteralPath $_.FullName -Destination $dest -Force -ErrorAction Stop
      }}
      break
    }} catch {{
      if ($try -eq 29) {{
        $copyFailed = $true
        Write-Error $_
      }}
      Start-Sleep -Milliseconds 250
    }}
  }}
}}

if ($copyFailed) {{
  Write-Error "Portable update failed copying one or more locked files; keeping staged archive and skipping relaunch."
  exit 1
}}

Get-ChildItem -LiteralPath $installDir -Recurse -File -ErrorAction SilentlyContinue |
  Where-Object {{ $_.FullName -notlike (Join-Path $installDir 'data\*') }} |
  ForEach-Object {{ Unblock-File -LiteralPath $_.FullName -ErrorAction SilentlyContinue }}

if (Test-Path $exePath) {{
  Start-Process -FilePath $exePath
}}
Remove-Item -LiteralPath $stagedDir -Recurse -Force -ErrorAction SilentlyContinue
Remove-Item -LiteralPath $zipFile -Force -ErrorAction SilentlyContinue
Remove-Item -LiteralPath $selfScript -Force -ErrorAction SilentlyContinue
"#
    )
}

#[cfg(target_os = "windows")]
fn prepare_windows_self_update<F>(
    updates_dir: &Path,
    installer_path: &Path,
    downloaded: u64,
    total_bytes: Option<u64>,
    on_progress: &mut F,
) -> Result<UpdateDownloadResult, String>
where
    F: FnMut(UpdateDownloadProgress),
{
    let cur_exe = match std::env::current_exe() {
        Ok(p) if is_packaged_windows_exe(&p) => p,
        _ => {
            on_progress(UpdateDownloadProgress {
                downloaded_bytes: downloaded,
                total_bytes: total_bytes.or(Some(downloaded)),
                percent: Some(100.0),
                status: "ready".to_string(),
            });
            launch_installer(installer_path)?;
            return Ok(UpdateDownloadResult {
                downloaded_path: installer_path.to_string_lossy().to_string(),
                launched: true,
                self_updating: false,
                requires_restart: false,
                message: "Running outside packaged install; launched installer instead."
                    .to_string(),
                platform_os: std::env::consts::OS.to_string(),
            });
        }
    };

    let is_zip_archive = installer_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.eq_ignore_ascii_case("zip"))
        .unwrap_or(false);

    if is_zip_archive {
        return prepare_windows_portable_self_update(
            updates_dir,
            installer_path,
            &cur_exe,
            downloaded,
            total_bytes,
            on_progress,
        );
    }

    on_progress(UpdateDownloadProgress {
        downloaded_bytes: downloaded,
        total_bytes: total_bytes.or(Some(downloaded)),
        percent: Some(100.0),
        status: "installing".to_string(),
    });

    let uid = Uuid::new_v4().to_string();
    let script_path = updates_dir.join(format!("apply-update-{uid}.ps1"));
    let pid = std::process::id();
    let ps_body = build_windows_nsis_update_script(pid, installer_path, &cur_exe, &script_path);

    std::fs::write(&script_path, ps_body)
        .map_err(|e| format!("Failed writing Windows updater script: {e}"))?;

    let log_file = updates_dir.join("self-update.log");
    spawn_detached_powershell(&script_path, &log_file)?;

    Ok(UpdateDownloadResult {
        downloaded_path: installer_path.to_string_lossy().to_string(),
        launched: true,
        self_updating: true,
        requires_restart: true,
        message: "Closing app, running silent installer, and relaunching…".to_string(),
        platform_os: std::env::consts::OS.to_string(),
    })
}

#[cfg(target_os = "windows")]
fn prepare_windows_portable_self_update<F>(
    updates_dir: &Path,
    zip_path: &Path,
    cur_exe: &Path,
    downloaded: u64,
    total_bytes: Option<u64>,
    on_progress: &mut F,
) -> Result<UpdateDownloadResult, String>
where
    F: FnMut(UpdateDownloadProgress),
{
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x08000000;

    let install_dir = cur_exe
        .parent()
        .ok_or_else(|| "Could not determine portable installation directory.".to_string())?;

    on_progress(UpdateDownloadProgress {
        downloaded_bytes: downloaded,
        total_bytes: total_bytes.or(Some(downloaded)),
        percent: Some(100.0),
        status: "preparing".to_string(),
    });

    let uid = Uuid::new_v4().to_string();
    let staged_dir = updates_dir.join(format!("staged-portable-{uid}"));
    if staged_dir.exists() {
        let _ = std::fs::remove_dir_all(&staged_dir);
    }
    std::fs::create_dir_all(&staged_dir)
        .map_err(|e| format!("Failed creating portable staging directory: {e}"))?;

    let expand_cmd = format!(
        "Expand-Archive -LiteralPath {} -DestinationPath {} -Force",
        ps_single_quote(&zip_path.to_string_lossy()),
        ps_single_quote(&staged_dir.to_string_lossy())
    );
    let expand_out = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &expand_cmd])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("Failed running Expand-Archive: {e}"))?;
    if !expand_out.status.success() {
        let _ = std::fs::remove_dir_all(&staged_dir);
        return Err(format!(
            "Failed extracting portable update archive: {}",
            String::from_utf8_lossy(&expand_out.stderr).trim()
        ));
    }

    let expected_exe_name = cur_exe
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("media-shack.exe");
    let staged_root = match resolve_portable_staged_root(&staged_dir, expected_exe_name) {
        Ok(root) => root,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&staged_dir);
            return Err(e);
        }
    };

    on_progress(UpdateDownloadProgress {
        downloaded_bytes: downloaded,
        total_bytes: total_bytes.or(Some(downloaded)),
        percent: Some(100.0),
        status: "installing".to_string(),
    });

    let script_path = updates_dir.join(format!("apply-portable-update-{uid}.ps1"));
    let pid = std::process::id();
    let ps_body = build_windows_portable_update_script(
        pid,
        &staged_dir,
        &staged_root,
        install_dir,
        zip_path,
        cur_exe,
        &script_path,
    );

    std::fs::write(&script_path, ps_body)
        .map_err(|e| format!("Failed writing portable updater script: {e}"))?;

    let log_file = updates_dir.join("self-update.log");
    spawn_detached_powershell(&script_path, &log_file)?;

    Ok(UpdateDownloadResult {
        downloaded_path: zip_path.to_string_lossy().to_string(),
        launched: true,
        self_updating: true,
        requires_restart: true,
        message: "Closing app, updating portable files (preserving data), and relaunching…"
            .to_string(),
        platform_os: std::env::consts::OS.to_string(),
    })
}

fn launch_installer(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(path)
            .spawn()
            .map_err(|e| format!("Failed to open installer image: {e}"))?;
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        let is_zip = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.eq_ignore_ascii_case("zip"))
            .unwrap_or(false);
        if is_zip {
            std::process::Command::new("explorer")
                .arg(path)
                .spawn()
                .map_err(|e| format!("Failed to open portable archive: {e}"))?;
        } else {
            std::process::Command::new(path)
                .spawn()
                .map_err(|e| format!("Failed to launch installer: {e}"))?;
        }
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map_err(|e| format!("Failed to open installer: {e}"))?;
        Ok(())
    }
}

/// Open an HTTPS URL (restricted to github.com/linwe2012/media-shack) in the default browser.
pub fn open_github_url(url: &str) -> Result<(), String> {
    if !url.starts_with("https://github.com/linwe2012/media-shack") {
        return Err("Refusing to open untrusted external URL.".to_string());
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(url)
            .spawn()
            .map_err(|e| format!("Failed to open browser: {e}"))?;
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(url)
            .spawn()
            .map_err(|e| format!("Failed to open browser: {e}"))?;
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(url)
            .spawn()
            .map_err(|e| format!("Failed to open browser: {e}"))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_parsing_and_comparison() {
        assert_eq!(parse_semver("v0.2.0"), Some((0, 2, 0, false)));
        assert_eq!(parse_semver("0.3.1-rc.1"), Some((0, 3, 1, true)));
        assert!(is_newer_version("v0.3.0", "0.2.0"));
        assert!(is_newer_version("v0.10.0", "0.2.9"));
        assert!(is_newer_version("v1.0.0", "0.99.99"));
        assert!(!is_newer_version("v0.2.0", "0.2.0"));
        assert!(!is_newer_version("v0.1.9", "0.2.0"));
        assert!(is_newer_version("v0.3.0", "0.3.0-rc.1"));
        assert!(!is_newer_version("v0.3.0-rc.1", "0.3.0"));
    }

    #[test]
    fn rejects_untrusted_download_url() {
        let tmp = std::env::temp_dir().join("ms-updater-test");
        let err = download_release_asset(
            &tmp,
            "https://evil.example.com/payload.exe",
            "payload.exe",
            false,
            |_| {},
        )
        .unwrap_err();
        assert!(err.contains("untrusted URL"));
    }

    #[test]
    fn rejects_untrusted_external_url() {
        let err = open_github_url("https://evil.example.com").unwrap_err();
        assert!(err.contains("untrusted"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_bundle_lookup_and_shell_quote() {
        assert_eq!(
            shell_quote("/Applications/Media Shack.app"),
            "'/Applications/Media Shack.app'"
        );
        assert_eq!(shell_quote("a'b"), "'a'\\''b'");
        assert!(
            find_macos_app_bundle_from_exe(Path::new("/repo/target/debug/media-shack")).is_none()
        );
        let tmp = tempfile::TempDir::new().unwrap();
        let macos_dir = tmp.path().join("Media Shack.app/Contents/MacOS");
        std::fs::create_dir_all(&macos_dir).unwrap();
        let exe = macos_dir.join("media-shack");
        std::fs::write(&exe, b"").unwrap();
        assert_eq!(
            find_macos_app_bundle_from_exe(&exe),
            Some(tmp.path().join("Media Shack.app"))
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_ps_quote_and_dev_guard() {
        assert_eq!(ps_single_quote("C:\\Media'Shack"), "'C:\\Media''Shack'");
        assert!(!is_packaged_windows_exe(Path::new(
            "C:\\repo\\src-tauri\\target\\debug\\media-shack.exe"
        )));
        assert!(is_packaged_windows_exe(Path::new(
            "C:\\Users\\test\\AppData\\Local\\Media Shack\\media-shack.exe"
        )));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_portable_detection_and_staging_lookup() {
        let tmp = tempfile::TempDir::new().unwrap();
        assert!(!is_portable_install_dir(tmp.path()));

        std::fs::write(tmp.path().join("portable.flag"), "portable=true\n").unwrap();
        assert!(is_portable_install_dir(tmp.path()));

        let flat = tempfile::TempDir::new().unwrap();
        std::fs::write(flat.path().join("media-shack.exe"), b"").unwrap();
        assert_eq!(
            resolve_portable_staged_root(flat.path(), "media-shack.exe").unwrap(),
            flat.path()
        );

        let nested = tempfile::TempDir::new().unwrap();
        let inner = nested.path().join("Media-Shack_0.3.10_x64-portable");
        std::fs::create_dir_all(&inner).unwrap();
        std::fs::write(inner.join("media-shack.exe"), b"").unwrap();
        assert_eq!(
            resolve_portable_staged_root(nested.path(), "media-shack.exe").unwrap(),
            inner
        );

        let gpui_nested = tempfile::TempDir::new().unwrap();
        let gpui_inner = gpui_nested
            .path()
            .join("Media-Shack-GPUI_0.3.10_windows-x64");
        std::fs::create_dir_all(&gpui_inner).unwrap();
        std::fs::write(gpui_inner.join("media-shack-gpui.exe"), b"").unwrap();
        assert_eq!(
            resolve_portable_staged_root(gpui_nested.path(), "media-shack-gpui.exe").unwrap(),
            gpui_inner
        );
        assert!(resolve_portable_staged_root(gpui_nested.path(), "media-shack.exe").is_err());

        let empty = tempfile::TempDir::new().unwrap();
        assert!(resolve_portable_staged_root(empty.path(), "media-shack.exe").is_err());
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_update_scripts_abort_when_old_pid_lingers_or_copy_fails() {
        let portable = build_windows_portable_update_script(
            4242,
            Path::new(r"C:\updates\staged"),
            Path::new(r"C:\updates\staged\root"),
            Path::new(r"E:\Programs\media-shack-gpui"),
            Path::new(r"C:\updates\update.zip"),
            Path::new(r"E:\Programs\media-shack-gpui\media-shack-gpui.exe"),
            Path::new(r"C:\updates\apply.ps1"),
        );
        assert!(portable.contains("$oldPid = 4242"));
        assert!(portable.contains("aborting portable update"));
        assert!(portable.contains("if ($copyFailed)"));
        assert!(portable.contains("exit 1"));

        let nsis = build_windows_nsis_update_script(
            4242,
            Path::new(r"C:\updates\setup.exe"),
            Path::new(r"C:\Program Files\Media Shack\media-shack.exe"),
            Path::new(r"C:\updates\apply.ps1"),
        );
        assert!(nsis.contains("aborting self-update"));
        assert!(nsis.contains("exit 1"));
    }

    #[test]
    fn selects_portable_zip_or_nsis_exe_by_suffix() {
        let assets = vec![
            GhAsset {
                name: "Media Shack_0.3.10_x64-setup.exe".to_string(),
                browser_download_url: "https://github.com/linwe2012/media-shack/releases/download/v0.3.10/setup.exe".to_string(),
                size: 100,
            },
            GhAsset {
                name: "Media-Shack_0.3.10_x64-portable.zip".to_string(),
                browser_download_url: "https://github.com/linwe2012/media-shack/releases/download/v0.3.10/portable.zip".to_string(),
                size: 200,
            },
        ];
        assert_eq!(
            select_matching_asset_with_suffixes(&assets, &["x64-portable.zip", "-portable.zip"])
                .unwrap()
                .name,
            "Media-Shack_0.3.10_x64-portable.zip"
        );
        assert_eq!(
            select_matching_asset_with_suffixes(&assets, &["x64-setup.exe", ".exe"])
                .unwrap()
                .name,
            "Media Shack_0.3.10_x64-setup.exe"
        );
    }

    #[test]
    fn extracts_update_notes_excluding_download_table() {
        let body = r#"Transcode Playground & update notes

## Downloads

| Platform | Edition | Download |
| --- | --- | --- |
| macOS (Apple Silicon) | Standard (Tauri) | [Media-Shack_0.4.48_aarch64.dmg](https://example.invalid/release/mac.dmg) |
| Windows (x64) | Native (GPUI) | [Media-Shack-GPUI_0.4.48_windows-x64.zip](https://example.invalid/release/win.zip) |

## What's Changed

- Add **Transcode Playground** with synchronized playback and seek bar (a1b2c3d)
- Fix `GPUI` software update notes display ([PR #42](https://example.invalid/pull/42))

**Full Changelog**: https://example.invalid/compare/v0.4.47...v0.4.48
"#;

        let notes = extract_update_notes_without_downloads(body);
        assert_eq!(
            notes,
            vec![
                "Transcode Playground & update notes".to_string(),
                "Add Transcode Playground with synchronized playback and seek bar (a1b2c3d)"
                    .to_string(),
                "Fix GPUI software update notes display (PR #42)".to_string(),
            ]
        );

        let formatted = format_release_notes_without_downloads(body);
        assert!(!formatted.contains("Downloads"));
        assert!(!formatted.contains("| Platform |"));
        assert!(!formatted.contains("example.invalid"));
        assert!(!formatted.contains("Full Changelog"));
        assert!(formatted.contains("• Add Transcode Playground"));
    }

    #[test]
    fn deduplicates_tag_message_matching_commit_bullet() {
        let body = r#"Fix updater changelog list

## Downloads

| Platform | Download |
| --- | --- |
| Windows | [installer.zip](https://example.invalid/installer.zip) |

## What's Changed

- Fix updater changelog list (9f8e7d6)
- Show update notes in GPUI settings (1a2b3c4)
"#;
        let notes = extract_update_notes_without_downloads(body);
        assert_eq!(
            notes,
            vec![
                "Fix updater changelog list".to_string(),
                "Show update notes in GPUI settings (1a2b3c4)".to_string(),
            ]
        );
    }

    #[test]
    fn platform_label_matches_target_product() {
        let tauri_label = current_platform_label_for_product(UpdateTargetProduct::Tauri);
        let gpui_label = current_platform_label_for_product(UpdateTargetProduct::Gpui);
        assert_eq!(tauri_label, current_platform_label());
        #[cfg(target_os = "macos")]
        {
            assert!(tauri_label.contains(".dmg"));
            assert!(gpui_label.contains(".zip"));
        }
        #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
        {
            assert!(gpui_label.contains(".zip"));
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_self_update_script_aborts_if_old_pid_lingers_and_waits_before_relaunch() {
        let script = build_macos_self_update_script(
            4242,
            "'/tmp/staged.app'",
            "'/Applications/Media Shack GPUI.app'",
            "'/Applications'",
            "'/tmp/backup.app'",
            "'/tmp/apply.sh'",
            "'/tmp/admin.sh'",
            "'/tmp/update.zip'",
        );
        assert!(script.contains("OLD_PID=4242"));
        assert!(script.contains("aborting self-update"));
        assert!(script.contains("exit 1"));
        assert!(script.contains("sleep 0.4"));
    }
}
