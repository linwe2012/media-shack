use crate::db::Database;
use crate::models::{SmokeTestResult, ToolCapabilities, ToolStatus, VideoCodec};
use chrono::Utc;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(target_os = "windows")]
const FFMPEG_BIN: &str = "ffmpeg.exe";
#[cfg(not(target_os = "windows"))]
const FFMPEG_BIN: &str = "ffmpeg";

#[cfg(target_os = "windows")]
const FFPROBE_BIN: &str = "ffprobe.exe";
#[cfg(not(target_os = "windows"))]
const FFPROBE_BIN: &str = "ffprobe";

pub fn managed_tools_bin_dir(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("tools").join("bin")
}

pub fn managed_exiftool_dir(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("tools").join("exiftool")
}

pub fn discover_and_probe(
    db: &Database,
    configured_dir: Option<&str>,
    explicit_ffmpeg: Option<&str>,
    explicit_ffprobe: Option<&str>,
    force_recheck: bool,
) -> ToolStatus {
    let pair = find_tool_pair_with_data_dir(
        Some(&db.app_data_dir),
        configured_dir,
        explicit_ffmpeg,
        explicit_ffprobe,
    );
    let (ffmpeg_path, ffprobe_path) = match pair {
        Ok(p) => p,
        Err(err) => {
            return ToolStatus {
                discovered: false,
                capabilities: None,
                error: Some(err),
                repair_hint: Some(repair_hint_text()),
            };
        }
    };

    let identity_key = match compute_pair_identity(&ffmpeg_path, &ffprobe_path) {
        Ok(k) => k,
        Err(e) => {
            return ToolStatus {
                discovered: false,
                capabilities: None,
                error: Some(format!("Cannot inspect tool binaries: {e}")),
                repair_hint: Some(repair_hint_text()),
            };
        }
    };

    if !force_recheck {
        if let Ok(Some(cached)) = db.get_cached_tools(&identity_key) {
            let cached_ff = Path::new(&cached.ffmpeg_path);
            let cached_fp = Path::new(&cached.ffprobe_path);
            if is_executable_file(cached_ff) && is_executable_file(cached_fp) {
                return ToolStatus {
                    discovered: true,
                    capabilities: Some(cached),
                    error: None,
                    repair_hint: None,
                };
            }
        }
    }

    match run_capability_check(&ffmpeg_path, &ffprobe_path, &identity_key) {
        Ok(caps) => {
            let _ = db.save_cached_tools(&caps);
            ToolStatus {
                discovered: true,
                capabilities: Some(caps),
                error: None,
                repair_hint: None,
            }
        }
        Err(err) => ToolStatus {
            discovered: false,
            capabilities: None,
            error: Some(err),
            repair_hint: Some(repair_hint_text()),
        },
    }
}

fn repair_hint_text() -> String {
    if cfg!(target_os = "macos") {
        "Select your custom `ffmpeg`/`ffprobe` executable or tools folder, install via Homebrew (`brew install ffmpeg`), or click \"Download FFmpeg & ffprobe\".".to_string()
    } else if cfg!(target_os = "windows") {
        "Select your custom `ffmpeg`/`ffprobe` executable or tools folder, install FFmpeg (`winget install Gyan.FFmpeg`), or click \"Download FFmpeg & ffprobe\".".to_string()
    } else {
        "Select your custom `ffmpeg`/`ffprobe` executable or tools folder, install ffmpeg and ffprobe on PATH, or click \"Download FFmpeg & ffprobe\".".to_string()
    }
}

fn clean_setting_path(opt: Option<&str>) -> Option<PathBuf> {
    opt.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

fn is_executable_file(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::metadata(path) {
            return (meta.permissions().mode() & 0o111) != 0;
        }
        false
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Validates and persists FFmpeg/ffprobe path overrides or resets them to auto-discovery.
pub fn apply_tool_location_settings(
    db: &Database,
    ffmpeg_path: Option<&str>,
    ffprobe_path: Option<&str>,
    tools_dir: Option<&str>,
    reset_to_auto: bool,
) -> Result<(), String> {
    if reset_to_auto {
        db.delete_setting("ffmpeg_path")?;
        db.delete_setting("ffprobe_path")?;
        db.delete_setting("tools_dir")?;
        return Ok(());
    }

    if let Some(dir) = tools_dir {
        let trimmed = dir.trim();
        if trimmed.is_empty() {
            db.delete_setting("tools_dir")?;
        } else {
            let dir_path = Path::new(trimmed);
            if !dir_path.is_dir() {
                return Err(format!("Selected tools folder does not exist: {trimmed}"));
            }
            let has_ff = is_executable_file(&dir_path.join(FFMPEG_BIN));
            let has_fp = is_executable_file(&dir_path.join(FFPROBE_BIN));
            if !has_ff && !has_fp {
                return Err(format!(
                    "Selected folder does not contain executable `{FFMPEG_BIN}` or `{FFPROBE_BIN}`: {trimmed}"
                ));
            }
            db.set_setting("tools_dir", &trimmed)?;
            if ffmpeg_path.is_none() {
                db.delete_setting("ffmpeg_path")?;
            }
            if ffprobe_path.is_none() {
                db.delete_setting("ffprobe_path")?;
            }
        }
    }

    if let Some(ff) = ffmpeg_path {
        let trimmed = ff.trim();
        if trimmed.is_empty() {
            db.delete_setting("ffmpeg_path")?;
        } else {
            let p = Path::new(trimmed);
            if !is_executable_file(p) {
                return Err(format!(
                    "Selected ffmpeg is not an executable file: {trimmed}"
                ));
            }
            db.set_setting("ffmpeg_path", &trimmed)?;
        }
    }

    if let Some(fp) = ffprobe_path {
        let trimmed = fp.trim();
        if trimmed.is_empty() {
            db.delete_setting("ffprobe_path")?;
        } else {
            let p = Path::new(trimmed);
            if !is_executable_file(p) {
                return Err(format!(
                    "Selected ffprobe is not an executable file: {trimmed}"
                ));
            }
            db.set_setting("ffprobe_path", &trimmed)?;
        }
    }

    Ok(())
}

fn find_in_dirs(dirs: &[PathBuf], bin_name: &str) -> Option<PathBuf> {
    for dir in dirs {
        let candidate = dir.join(bin_name);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

#[allow(dead_code)]
fn pair_in_dir(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let ff = dir.join(FFMPEG_BIN);
    let fp = dir.join(FFPROBE_BIN);
    if is_executable_file(&ff) && is_executable_file(&fp) {
        // Preserve stable symlink paths (e.g. /opt/homebrew/bin/ffprobe) instead of
        // canonicalizing into versioned Cellar paths that break on `brew upgrade`.
        Some((ff, fp))
    } else {
        None
    }
}

pub fn find_tool_pair(
    configured_dir: Option<&str>,
    explicit_ffmpeg: Option<&str>,
    explicit_ffprobe: Option<&str>,
) -> Result<(PathBuf, PathBuf), String> {
    find_tool_pair_with_data_dir(None, configured_dir, explicit_ffmpeg, explicit_ffprobe)
}

pub fn find_tool_pair_with_data_dir(
    app_data_dir: Option<&Path>,
    configured_dir: Option<&str>,
    explicit_ffmpeg: Option<&str>,
    explicit_ffprobe: Option<&str>,
) -> Result<(PathBuf, PathBuf), String> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    let path_dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|v| std::env::split_paths(&v).collect())
        .unwrap_or_default();
    find_tool_pair_with_context(
        app_data_dir,
        configured_dir,
        explicit_ffmpeg,
        explicit_ffprobe,
        &path_dirs,
        exe_dir.as_deref(),
        true,
    )
}

pub(crate) fn find_tool_pair_with_context(
    app_data_dir: Option<&Path>,
    configured_dir: Option<&str>,
    explicit_ffmpeg: Option<&str>,
    explicit_ffprobe: Option<&str>,
    path_dirs: &[PathBuf],
    exe_dir: Option<&Path>,
    include_system_fallbacks: bool,
) -> Result<(PathBuf, PathBuf), String> {
    let explicit_ff = clean_setting_path(explicit_ffmpeg).filter(|p| is_executable_file(p));
    let explicit_fp = clean_setting_path(explicit_ffprobe).filter(|p| is_executable_file(p));

    if let (Some(ff), Some(fp)) = (&explicit_ff, &explicit_fp) {
        return Ok((ff.clone(), fp.clone()));
    }

    let cwd = std::env::current_dir()
        .ok()
        .and_then(|p| p.canonicalize().ok());
    let bundled_canon: Option<PathBuf> = exe_dir.and_then(|d| d.canonicalize().ok());

    let mut search_dirs: Vec<PathBuf> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();

    let push_dir = |search_dirs: &mut Vec<PathBuf>,
                    seen: &mut HashSet<PathBuf>,
                    p: PathBuf,
                    allow_bundled: bool| {
        if !p.is_absolute() {
            return;
        }
        if let Ok(canon) = p.canonicalize() {
            if let Some(ref c) = cwd {
                if &canon == c {
                    return;
                }
            }
            if !allow_bundled {
                if let Some(ref b) = bundled_canon {
                    if &canon == b {
                        return;
                    }
                }
            }
            if seen.insert(canon) {
                search_dirs.push(p);
            }
        }
    };

    // 1. User-configured tools folder takes highest directory priority
    if let Some(dir) = clean_setting_path(configured_dir) {
        push_dir(&mut search_dirs, &mut seen, dir, true);
    }

    // 2a. User's trusted PATH directories (e.g. ~/.local/bin, ~/bin, Homebrew on shell PATH)
    for dir in path_dirs {
        if dir.as_os_str().is_empty() || dir == Path::new(".") || !dir.is_absolute() {
            continue;
        }
        push_dir(&mut search_dirs, &mut seen, dir.clone(), false);
    }

    // 2b. User-local & standard OS install locations (essential when macOS Dock/Finder launches omit shell PATH)
    if include_system_fallbacks {
        #[cfg(unix)]
        if let Some(home) = std::env::var_os("HOME").filter(|h| !h.is_empty()) {
            let home_path = PathBuf::from(home);
            push_dir(
                &mut search_dirs,
                &mut seen,
                home_path.join(".local").join("bin"),
                false,
            );
            push_dir(&mut search_dirs, &mut seen, home_path.join("bin"), false);
        }

        #[cfg(target_os = "macos")]
        {
            push_dir(
                &mut search_dirs,
                &mut seen,
                PathBuf::from("/opt/homebrew/bin"),
                false,
            );
            push_dir(
                &mut search_dirs,
                &mut seen,
                PathBuf::from("/usr/local/bin"),
                false,
            );
            push_dir(
                &mut search_dirs,
                &mut seen,
                PathBuf::from("/opt/local/bin"),
                false,
            );
        }

        #[cfg(target_os = "windows")]
        {
            push_dir(
                &mut search_dirs,
                &mut seen,
                PathBuf::from(r"C:\ffmpeg\bin"),
                false,
            );
            if let Ok(pf) = std::env::var("ProgramFiles") {
                push_dir(
                    &mut search_dirs,
                    &mut seen,
                    PathBuf::from(&pf).join("ffmpeg").join("bin"),
                    false,
                );
            }
            if let Ok(la) = std::env::var("LOCALAPPDATA") {
                push_dir(
                    &mut search_dirs,
                    &mut seen,
                    PathBuf::from(&la)
                        .join("Programs")
                        .join("ffmpeg")
                        .join("bin"),
                    false,
                );
                push_dir(
                    &mut search_dirs,
                    &mut seen,
                    PathBuf::from(&la)
                        .join("Microsoft")
                        .join("WinGet")
                        .join("Links"),
                    false,
                );
            }
            if let Ok(up) = std::env::var("USERPROFILE") {
                push_dir(
                    &mut search_dirs,
                    &mut seen,
                    PathBuf::from(&up).join("scoop").join("shims"),
                    false,
                );
            }
            push_dir(
                &mut search_dirs,
                &mut seen,
                PathBuf::from(r"C:\ProgramData\chocolatey\bin"),
                false,
            );
        }

        #[cfg(all(unix, not(target_os = "macos")))]
        {
            push_dir(
                &mut search_dirs,
                &mut seen,
                PathBuf::from("/usr/local/bin"),
                false,
            );
            push_dir(
                &mut search_dirs,
                &mut seen,
                PathBuf::from("/usr/bin"),
                false,
            );
        }
    }

    // 3. Managed Resource Downloader directory under app_data_dir/tools/bin
    if let Some(data_dir) = app_data_dir {
        push_dir(
            &mut search_dirs,
            &mut seen,
            managed_tools_bin_dir(data_dir),
            true,
        );
    }

    // 4. Bundled app sidecars (fallback when user has not installed FFmpeg on their system)
    if let Some(dir) = exe_dir {
        push_dir(&mut search_dirs, &mut seen, dir.to_path_buf(), true);
        push_dir(&mut search_dirs, &mut seen, dir.join("binaries"), true);
        #[cfg(target_os = "macos")]
        push_dir(&mut search_dirs, &mut seen, dir.join("../Resources"), true);
    }

    // Resolve ffmpeg and ffprobe, honoring explicit choices even if their partner lives in another directory.
    let ffmpeg = explicit_ff.or_else(|| {
        if let Some(ref fp) = explicit_fp {
            if let Some(sibling_ff) = fp
                .parent()
                .map(|d| d.join(FFMPEG_BIN))
                .filter(|p| is_executable_file(p))
            {
                return Some(sibling_ff);
            }
        }
        find_in_dirs(&search_dirs, FFMPEG_BIN)
    });

    let ffprobe = explicit_fp.or_else(|| {
        if let Some(ref ff) = ffmpeg {
            if let Some(sibling_fp) = ff
                .parent()
                .map(|d| d.join(FFPROBE_BIN))
                .filter(|p| is_executable_file(p))
            {
                return Some(sibling_fp);
            }
        }
        find_in_dirs(&search_dirs, FFPROBE_BIN)
    });

    match (ffmpeg, ffprobe) {
        (Some(ff), Some(fp)) => Ok((ff, fp)),
        _ => Err("Could not find ffmpeg and ffprobe in configured tools, system PATH, Homebrew, or bundled sidecars.".to_string()),
    }
}

fn compute_pair_identity(ffmpeg: &Path, ffprobe: &Path) -> Result<String, String> {
    let ff_meta = std::fs::metadata(ffmpeg).map_err(|e| e.to_string())?;
    let fp_meta = std::fs::metadata(ffprobe).map_err(|e| e.to_string())?;
    let ff_canon = ffmpeg
        .canonicalize()
        .unwrap_or_else(|_| ffmpeg.to_path_buf());
    let fp_canon = ffprobe
        .canonicalize()
        .unwrap_or_else(|_| ffprobe.to_path_buf());
    let ff_mt = ff_meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let fp_mt = fp_meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Ok(format!(
        "{}->{}:{}:{}|{}->{}:{}:{}",
        ffmpeg.display(),
        ff_canon.display(),
        ff_meta.len(),
        ff_mt,
        ffprobe.display(),
        fp_canon.display(),
        fp_meta.len(),
        fp_mt
    ))
}

fn run_cmd_capture(bin: &Path, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new(bin);
    cmd.args(args);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd
        .output()
        .map_err(|e| format!("Failed to run {}: {e}", bin.display()))?;
    let mut combined = String::from_utf8_lossy(&out.stdout).to_string();
    if combined.trim().is_empty() {
        combined = String::from_utf8_lossy(&out.stderr).to_string();
    }
    if !out.status.success() && combined.trim().is_empty() {
        return Err(format!(
            "{} exited with {:?}",
            bin.display(),
            out.status.code()
        ));
    }
    Ok(combined)
}

fn run_capability_check(
    ffmpeg: &Path,
    ffprobe: &Path,
    identity_key: &str,
) -> Result<ToolCapabilities, String> {
    let ff_ver_raw = run_cmd_capture(ffmpeg, &["-version"])?;
    let fp_ver_raw = run_cmd_capture(ffprobe, &["-version"])?;
    let ffmpeg_version = ff_ver_raw
        .lines()
        .next()
        .unwrap_or("unknown")
        .trim()
        .to_string();
    let ffprobe_version = fp_ver_raw
        .lines()
        .next()
        .unwrap_or("unknown")
        .trim()
        .to_string();

    let encoders_txt = run_cmd_capture(ffmpeg, &["-hide_banner", "-encoders"])?;
    let muxers_txt = run_cmd_capture(ffmpeg, &["-hide_banner", "-muxers"])?;

    let has_libx265_listed = encoders_txt.contains("libx265");
    let has_libsvtav1_listed = encoders_txt.contains("libsvtav1");
    let has_aac = encoders_txt.lines().any(|l| l.contains(" aac "));
    let has_mov_text = encoders_txt.lines().any(|l| l.contains(" mov_text "));
    let has_matroska = muxers_txt.lines().any(|l| l.contains(" matroska "));
    let has_mp4 = muxers_txt.lines().any(|l| l.contains(" mp4 "));

    // Encoder help checks
    let x265_help_ok = has_libx265_listed
        && run_cmd_capture(ffmpeg, &["-hide_banner", "-h", "encoder=libx265"])
            .map(|s| s.contains("crf") || s.contains("preset"))
            .unwrap_or(false);
    let svtav1_help_ok = has_libsvtav1_listed
        && run_cmd_capture(ffmpeg, &["-hide_banner", "-h", "encoder=libsvtav1"])
            .map(|s| s.contains("crf") || s.contains("preset"))
            .unwrap_or(false);

    let mut smoke_tests = Vec::new();
    let tmp_dir = std::env::temp_dir().join(format!("ffq-smoke-{}", uuid::Uuid::new_v4()));
    let _ = std::fs::create_dir_all(&tmp_dir);

    let mut x265_smoke_ok = false;
    if x265_help_ok && has_matroska {
        let out_file = tmp_dir.join("smoke_hevc.mkv");
        let res = run_smoke_encode(
            ffmpeg,
            &[
                "-hide_banner",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=64x64:d=0.1:r=10",
                "-c:v",
                "libx265",
                "-preset",
                "ultrafast",
                "-crf",
                "28",
                "-pix_fmt",
                "yuv420p",
                "-f",
                "matroska",
                &out_file.to_string_lossy(),
            ],
            &out_file,
        );
        x265_smoke_ok = res.passed;
        smoke_tests.push(SmokeTestResult {
            name: "libx265 + matroska".to_string(),
            passed: res.passed,
            details: res.details,
        });
    } else {
        smoke_tests.push(SmokeTestResult {
            name: "libx265 + matroska".to_string(),
            passed: false,
            details: "libx265 or matroska muxer unavailable".to_string(),
        });
    }

    let mut svtav1_smoke_ok = false;
    if svtav1_help_ok && has_matroska {
        let out_file = tmp_dir.join("smoke_av1.mkv");
        let res = run_smoke_encode(
            ffmpeg,
            &[
                "-hide_banner",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=64x64:d=0.1:r=10",
                "-c:v",
                "libsvtav1",
                "-preset",
                "8",
                "-crf",
                "35",
                "-pix_fmt",
                "yuv420p",
                "-f",
                "matroska",
                &out_file.to_string_lossy(),
            ],
            &out_file,
        );
        svtav1_smoke_ok = res.passed;
        smoke_tests.push(SmokeTestResult {
            name: "libsvtav1 + matroska".to_string(),
            passed: res.passed,
            details: res.details,
        });
    } else {
        smoke_tests.push(SmokeTestResult {
            name: "libsvtav1 + matroska".to_string(),
            passed: false,
            details: "libsvtav1 or matroska muxer unavailable".to_string(),
        });
    }

    if has_mp4 {
        let out_file = tmp_dir.join("smoke_remux.mp4");
        let res = run_smoke_encode(
            ffmpeg,
            &[
                "-hide_banner",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=0.1",
                "-c:a",
                if has_aac { "aac" } else { "copy" },
                "-f",
                "mp4",
                &out_file.to_string_lossy(),
            ],
            &out_file,
        );
        smoke_tests.push(SmokeTestResult {
            name: "mp4 muxer".to_string(),
            passed: res.passed,
            details: res.details,
        });
    }

    let _ = std::fs::remove_dir_all(&tmp_dir);

    let mut available_codecs = Vec::new();
    if x265_smoke_ok {
        available_codecs.push(VideoCodec::Hevc);
    }
    if svtav1_smoke_ok {
        available_codecs.push(VideoCodec::Av1);
    }

    Ok(ToolCapabilities {
        ffmpeg_path: ffmpeg.to_string_lossy().to_string(),
        ffprobe_path: ffprobe.to_string_lossy().to_string(),
        ffmpeg_version,
        ffprobe_version,
        has_libx265: x265_smoke_ok,
        has_libsvtav1: svtav1_smoke_ok,
        has_aac,
        has_matroska,
        has_mp4,
        has_mov_text,
        available_codecs,
        smoke_tests,
        checked_at: Utc::now().timestamp(),
        identity_key: identity_key.to_string(),
    })
}

struct SmokeOutcome {
    passed: bool,
    details: String,
}

fn run_smoke_encode(ffmpeg: &Path, args: &[&str], out_file: &Path) -> SmokeOutcome {
    let mut cmd = Command::new(ffmpeg);
    cmd.args(args);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    match cmd.output() {
        Ok(o) if o.status.success() => {
            let size = std::fs::metadata(out_file).map(|m| m.len()).unwrap_or(0);
            if size > 0 {
                SmokeOutcome {
                    passed: true,
                    details: format!("OK ({size} bytes)"),
                }
            } else {
                SmokeOutcome {
                    passed: false,
                    details: "Produced 0-byte output".to_string(),
                }
            }
        }
        Ok(o) => {
            let err = String::from_utf8_lossy(&o.stderr);
            let tail: String = err
                .lines()
                .rev()
                .take(2)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join(" | ");
            SmokeOutcome {
                passed: false,
                details: format!("Exit {:?}: {}", o.status.code(), tail),
            }
        }
        Err(e) => SmokeOutcome {
            passed: false,
            details: format!("Spawn error: {e}"),
        },
    }
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct OptionalToolsInfo {
    pub exiftool_path: Option<String>,
    pub par2_path: Option<String>,
    pub ml_worker_path: Option<String>,
}

/// Cross-platform discovery for optional helper binaries (`exiftool`, `par2`, `ml_worker`).
pub fn discover_optional_tools(db: &Database) -> OptionalToolsInfo {
    let et_setting: Option<String> = db.get_setting("exiftool_path").ok().flatten();
    let et_dirs = [
        managed_exiftool_dir(&db.app_data_dir),
        managed_tools_bin_dir(&db.app_data_dir),
    ];
    OptionalToolsInfo {
        exiftool_path: crate::metadata_interop::discover_exiftool_in(
            et_setting.as_deref(),
            &et_dirs,
        )
        .map(|p| p.to_string_lossy().to_string()),
        par2_path: crate::integrity::discover_par2_with_db(db)
            .map(|p| p.to_string_lossy().to_string()),
        ml_worker_path: crate::intelligence::discover_ml_worker()
            .map(|p| p.to_string_lossy().to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_exec(dir: &Path, name: &str) -> PathBuf {
        std::fs::create_dir_all(dir).expect("create dir");
        let p = dir.join(name);
        std::fs::write(&p, b"#!/bin/sh\necho ok\n").expect("write mock binary");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&p).expect("meta").permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&p, perms).expect("chmod");
        }
        p
    }

    #[test]
    fn user_path_and_explicit_single_ffmpeg_win_over_bundled_sidecars() {
        let base = std::env::temp_dir().join(format!("ffq-tools-test-{}", uuid::Uuid::new_v4()));
        let bundled_dir = base.join("bundled");
        let user_path_dir = base.join("user_path");
        let custom_dir = base.join("custom");
        let data_dir = base.join("data");
        let managed_dir = managed_tools_bin_dir(&data_dir);

        let bundled_ff = write_exec(&bundled_dir, FFMPEG_BIN);
        let bundled_fp = write_exec(&bundled_dir, FFPROBE_BIN);
        let user_ff = write_exec(&user_path_dir, FFMPEG_BIN);
        let user_fp = write_exec(&user_path_dir, FFPROBE_BIN);
        let _managed_ff = write_exec(&managed_dir, FFMPEG_BIN);
        let _managed_fp = write_exec(&managed_dir, FFPROBE_BIN);
        let custom_ff = write_exec(&custom_dir, "ffmpeg-custom");

        // 1. User's PATH binary must beat managed downloads and bundled app sidecars.
        let (ff1, fp1) = find_tool_pair_with_context(
            Some(&data_dir),
            None,
            None,
            None,
            std::slice::from_ref(&user_path_dir),
            Some(&bundled_dir),
            true,
        )
        .expect("resolve user PATH pair");
        assert_eq!(ff1, user_ff);
        assert_eq!(fp1, user_fp);

        // 2. Explicit custom ffmpeg without sibling ffprobe still uses user's ffmpeg + fallback ffprobe.
        let (ff2, fp2) = find_tool_pair_with_context(
            Some(&data_dir),
            None,
            Some(custom_ff.to_str().unwrap()),
            None,
            std::slice::from_ref(&user_path_dir),
            Some(&bundled_dir),
            true,
        )
        .expect("resolve custom ffmpeg + fallback ffprobe");
        assert_eq!(ff2, custom_ff);
        assert_eq!(fp2, user_fp);

        // 3. When no user PATH binaries exist, managed/bundled sidecars still provide zero-config fallback.
        let (ff3, fp3) =
            find_tool_pair_with_context(None, None, None, None, &[], Some(&bundled_dir), false)
                .expect("resolve bundled fallback");
        assert_eq!(ff3, bundled_ff);
        assert_eq!(fp3, bundled_fp);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn apply_tool_location_settings_validates_and_resets_cleanly() {
        let base = std::env::temp_dir().join(format!("ffq-tools-db-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&base).expect("create temp db dir");
        let db = Database::open(&base.join("test.db")).expect("open db");
        let tools_dir = base.join("tools");
        let custom_ff = write_exec(&tools_dir, FFMPEG_BIN);
        let _custom_fp = write_exec(&tools_dir, FFPROBE_BIN);

        // Setting explicit binary persists it.
        apply_tool_location_settings(&db, custom_ff.to_str(), None, None, false).expect("set ff");
        assert_eq!(
            db.get_setting::<String>("ffmpeg_path").unwrap().as_deref(),
            custom_ff.to_str()
        );

        // Selecting a tools_dir clears stale explicit ffmpeg_path/ffprobe_path so directory takes effect.
        apply_tool_location_settings(&db, None, None, tools_dir.to_str(), false).expect("set dir");
        assert_eq!(db.get_setting::<String>("ffmpeg_path").unwrap(), None);
        assert_eq!(
            db.get_setting::<String>("tools_dir").unwrap().as_deref(),
            tools_dir.to_str()
        );

        // Reset to auto deletes all three settings.
        apply_tool_location_settings(&db, None, None, None, true).expect("reset");
        assert_eq!(db.get_setting::<String>("tools_dir").unwrap(), None);
        assert_eq!(db.get_setting::<String>("ffmpeg_path").unwrap(), None);
        assert_eq!(db.get_setting::<String>("ffprobe_path").unwrap(), None);

        // Non-executable / missing path returns an error instead of breaking settings.
        let bad = apply_tool_location_settings(
            &db,
            Some(base.join("does-not-exist").to_str().unwrap()),
            None,
            None,
            false,
        );
        assert!(bad.is_err());

        let _ = std::fs::remove_dir_all(&base);
    }
}
