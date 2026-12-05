# Media Shack — Agent & Contributor Guidelines

> **Start here to save tokens:** Read [`PROJECT_MAP.md`](./PROJECT_MAP.md) for a concise architecture and file/line index instead of scanning the codebase.
>
> **Sandboxed / Task-Mode Agents Only:** If your shell cannot run `cargo`, `gh`, or `git push` directly on the host, read [`task_mode.md`](./task_mode.md) for the `.dev-executor` host-runner workflow and multi-agent coordination rules. If you already have direct host shell access (e.g., Antigravity or a local CLI agent), **skip `task_mode.md`** and run commands directly.

## Architecture & Platform Targets
- **Stack:** Single Cargo workspace with shared core (`crates/media-shack-core/`), Tauri 2 desktop app (`src-tauri/` + Svelte 5 Runes / TypeScript frontend in `ui/src/`), and a native GPUI frontend (`crates/media-shack-gpui/`, checked, tested, and packaged in CI on selected matrix targets).
- **Supported Targets:** macOS (`aarch64-apple-darwin`, `x86_64-apple-darwin`) and Windows (`x86_64-pc-windows-msvc`).
- **Window Chrome:** Cross-platform Chrome-style overlay titlebar via `tauri-plugin-decorum` (`titleBarStyle: Overlay` + `hiddenTitle: true` on macOS; frameless Snap Layout controls in `#window-controls-slot` on Windows).
- **In-App Updates:** `crates/media-shack-core/src/updater.rs` (`check_latest_release_for_version`) queries GitHub Releases (`linwe2012/media-shack`), compares semver strictly against `src-tauri`'s `CARGO_PKG_VERSION`, skips drafts and prereleases, and downloads the matching `.dmg` / `-setup.exe` installer into `app_data_dir/updates/`.
- **External Cargo Target Directory (macOS Local):** Local Rust build artifacts are stored outside the repo at `~/Library/Caches/media-shack/target` (via `CARGO_TARGET_DIR` in `scripts/release.sh`, `scripts/dev-executor.sh`, `.githooks/pre-commit`, and the gitignored local `.cargo/config.toml`) so the repository stays code-only and avoids bloating folder backups/snapshots. GitHub Actions CI does not use the gitignored `.cargo/config.toml` and continues building into `./target/`.

## Cross-Platform Rust & Compiler Warning Rules
- Keep builds warning-free on **both** macOS and Windows:
  - Gate platform-specific imports right next to their usage with `#[cfg(unix)]`, `#[cfg(target_os = "macos")]`, or `#[cfg(target_os = "windows")]` instead of unconditional top-level `use`.
  - Use `#[cfg_attr(not(unix), allow(unused_mut))]` (or narrow scopes) when a binding is only mutated on one OS.
  - Ensure every `#[cfg(...)]` early-return block has complete fallback returns (avoiding `E0317`), and guard generic OS fallbacks with `#[cfg(not(any(target_os = "windows", target_os = "macos")))]` so `unreachable_code` never fires.
  - Remove dead/leftover imports rather than suppressing warnings globally.

## Linting & Git Pre-Commit Hook
- **Hook location:** `.githooks/pre-commit`
- **Enable locally:** `git config core.hooksPath .githooks`
- **Checks run on every commit:**
  - `npm run check` and `npm run build` for the frontend
  - `node --check` on `stress/mock-tauri.js`
  - JSON syntax validation on `src-tauri/tauri.conf.json`, `src-tauri/tauri.bundle.json`, and `src-tauri/capabilities/default.json`
  - `cargo check --release --all-targets` and `cargo clippy --release --all-targets -- -D unused-imports -D unreachable-code -D unused-mut` (uses `--release` to avoid creating a duplicate `debug/` build tree; enforced in GitHub Actions when `cargo` is unavailable locally)

## Versioning, Tagging & GitHub Releases
- **Use SemVer conservatively:**
  - **Patch (`0.3.1`, `0.3.2`):** bug fixes, compiler warning cleanups, CI/small UI tweaks.
  - **Minor (`0.4.0`, `0.5.0`):** new user-facing features.
  - **Major (`1.0.0`):** milestone or breaking changes.
- Keep versions synchronized across `src-tauri/Cargo.toml`, `src-tauri/Cargo.lock` (`media-shack`), `src-tauri/tauri.conf.json`, and `RELEASE_CHECKLIST.md` when releasing.
- **Tagging & deleting bad releases:**
  - Tags (`v*`) trigger `.github/workflows/build.yml` to build `.dmg` / `.exe` installers and publish a GitHub Release.
  - **Fatal-bug release removal (required):** Whenever fixing a fatal bug (e.g., broken in-app updater, startup crash, or data-loss regression), you **must** delete the corresponding GitHub Release(s) carrying that fatal bug (`gh release delete vX.Y.Z --yes --cleanup-tag`, and `git tag -d vX.Y.Z` locally) so users are never offered or left on the broken release.
  - Once a non-fatal version has been live, prefer cutting a new **patch** version (e.g. `v0.3.1`) rather than re-tagging, because the in-app updater checks `is_newer_version(latest, current)` strictly.
  - Mark experimental/test builds as GitHub **prereleases** (or `-rc.1` tags) so the in-app updater ignores them.
- **GitHub Actions workflow edits:** Pushing changes to `.github/workflows/*.yml` requires a token with `workflow` scope (`gh auth refresh -s workflow`) or SSH push access.

## Git Sync & Release Autonomy
- **NEVER ask the user whether to pull, sync, merge, commit, push, or cut a release — ALWAYS do it automatically.**
- Whenever `origin/main` is ahead or diverged (or a push/release is rejected with `fetch first`), immediately fetch, pull/merge (or rebase) `origin/main`, resolve any conflicts, re-verify builds, and push/release without pausing to ask for permission.

## Host-Side Dev Executor & Release Watcher
- **Sandboxed agents only:** If `cargo` or `gh` is unavailable in your shell, use the host-side allowlisted executor (`scripts/dev-executor.sh`, or `./scripts/dev-executor.sh -a` to also allow `release`). See `task_mode.md` and `scripts/DEV_EXECUTOR.md` for the multi-agent queue directories (`.dev-executor/requests/<id>.req`, `.dev-executor/readonly/<id>.req`, `.dev-executor/background/<id>.req` → `.dev-executor/responses/<id>.{state,log}`).
- **Launching / relaunching the GPUI app (preferred pattern):**
  - Via `.dev-executor` (sandboxed agents): write `.dev-executor/background/gpui-dev.req` with `ID=gpui-dev`, `CWD=crates/media-shack-gpui`, `AUTO_RESTART=1`, and `CMD=cargo run -p media-shack-gpui`. Re-submitting the same `ID=gpui-dev` cleanly replaces the previous window; check `.dev-executor/responses/gpui-dev.state` (`running id=gpui-dev pid=...`) and `.dev-executor/responses/gpui-dev.log` for `[media-shack-gpui] window ready`. `AUTO_RESTART=1` automatically restarts the app after a clean `exit 0` window close, while stopping cleanly on compile errors or panics so it never spins in a crash loop. Send `CMD=stop` with `ID=gpui-dev` to stop it.
  - Directly on host: run `cargo run -p media-shack-gpui` from `crates/media-shack-gpui` (or repo root).
- **Standalone release watcher (optional):** Write release notes to `.release-trigger` if `scripts/release-watch.sh` is running separately (logs to `.release-watch.log`).

## UI Validation Workflow (Computer Use)
Run this end-to-end validation workflow via **Computer Use** against the **`media-shack` dev instance** (never the installed `/Applications/Media Shack.app`) to verify tab loading, inline preview playback, and selective queue addition:

1. **Launch / focus the `media-shack` dev instance & open a new tab:**
   - Ensure the dev `.app` bundle is created and running via `./scripts/dev-app.sh` (or `./scripts/dev-app.sh --release --build` for a self-contained bundle), which wraps the local `media-shack` binary into `~/Applications/Media Shack Dev.app` (`com.mediashack.desktop.dev`), then focus it via Computer Use (`client:open_app("Media Shack Dev")`). Do **not** run tests against the installed `/Applications/Media Shack.app`.
   - Open a **new tab** (do not modify or inspect existing tabs) and open the folder `/Volumes/MEDIA/tmp/数学漫步之旅`.
2. **Verify Transcode inline Preview:**
   - Switch to the **Transcode** tab.
   - Open the **Preview** page/pane and verify that:
     - The preview loads cleanly (video frame/player visible, no load error).
     - The preview plays cleanly (playback starts and advances without error).
3. **Add a single selected item to the queue:**
   - Select **one** item in the Transcode list by checking its checkbox (for example, the first item in the list).
   - Click **Start**.
   - **Expected:** The selected item is added to the queue with **no errors** (no error toast, banner, or dialog).
4. **Verify queue contents:**
   - Click the **Queue** icon.
   - **Expected:** **Only** the single selected item was added to the queue (no unselected items from the folder are queued).

