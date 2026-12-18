# Media Shack — Agent & Contributor Guidelines

> **Start here to save tokens:** Read [`PROJECT_MAP.md`](./PROJECT_MAP.md) for a concise architecture and file/function index instead of scanning the codebase.
>
> **Every coding agent must read and follow [`UI_UX_GUIDELINES.md`](./UI_UX_GUIDELINES.md) before changing or reviewing GPUI, Tauri, or task-control code.** Include Typography, Motion, and Visual & Interaction Principles. Verify every change against its expected standards, hard failures, flags, and Code Review vs. Computer Use verification split (Hide vs. Deactivate with state preservation, working Stop/Cancel for long-running tasks, viewport-visible non-blocking feedback, destructive vs. regenerable actions, draft-safe forms & double-submit guards, visual hierarchy with at most one primary CTA per card/section, and <150 ms local responsiveness).
>
> **Required for design and workflow reviews:** Read [Design Documents for AI-Assisted Development](./docs/design-review.md) and [Deliberate Design Choices](./docs/DELIBERATE_DESIGN_CHOICES.md). Trace each consequential behavior and hard gate to an approved decision, then verify the user-visible outcome and recovery path across GPUI, Tauri and the shared core. Report untested paths explicitly.
>
> **Rescan, relocation and replacement:** Read the [content and location contract](./docs/rescan-contract.md) before changing how jobs, scans or file actions resolve paths.

> **Sandboxed / Task-Mode Agents Only:** If your shell cannot run `cargo`, `gh`, or `git push` directly on the host, read [`task_mode.md`](./task_mode.md) for the `.dev-executor` host-runner workflow and multi-agent coordination rules. If you already have direct host shell access (e.g., Antigravity or a local CLI agent), **skip `task_mode.md`** and run commands directly.

> **Before parity or deduplication changes:** check the [Intentional Design Differences registry](./UI_UX_GUIDELINES.md#intentional-design-differences-parity-exceptions). Preserve approved presentation differences while reusing behavioral logic and shared primitives.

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
- **Release-only local builds & tests (required):** Always pass `--release` for local `cargo check`, `cargo test`, `cargo build`, and `cargo run` commands (`scripts/dev-app.sh` also defaults to `--release`). Do not build a separate `target/debug/` tree — reuse `target/release/` for both installing and testing.

## Test evidence
- For file workflows, test the production service or installed UI against disposable playable media and real filesystem changes. Verify what actually exists at each path, its contents and the resulting catalog/queue state. Exercise recovery and existing-file protection with real conditions. A mocked command can verify UI wiring, not a move, encode, Trash, or install.
- Keep lower-level checks only when they catch a distinct regression that is not already covered by a stronger test. Do not duplicate arithmetic, wrapper return values, or implementation details to increase the count. For acceptance coverage, see [TEST_PLAN.md](./TEST_PLAN.md).

## Versioning, Tagging & GitHub Releases
- **Only the patch number may advance automatically.** Routine fixes and features use the next patch on the latest release line without separate version approval. Changing the minor or major number requires the repository owner’s explicit permission.
- Keep the three package manifests, workspace `Cargo.lock` and `src-tauri/tauri.conf.json` synchronized when releasing. Record candidate evidence in the [package sign-off matrix](TEST_PLAN.md#package-and-overnight-sign-off).
- **Tagging & deleting bad releases:**
  - Tags (`v*`) trigger `.github/workflows/build.yml` to build `.dmg` / `.exe` installers and publish a GitHub Release.
  - **Fatal-bug release removal (required):** Whenever fixing a fatal bug (e.g., broken in-app updater, startup crash, or data-loss regression), you **must** delete the corresponding GitHub Release(s) carrying that fatal bug (`gh release delete vX.Y.Z --yes --cleanup-tag`, and `git tag -d vX.Y.Z` locally) so users are never offered or left on the broken release.
  - Once a non-fatal version has been live, prefer cutting a new **patch** version (e.g. `v0.3.1`) rather than re-tagging, because the in-app updater checks `is_newer_version(latest, current)` strictly.
  - Mark experimental/test builds as GitHub **prereleases** (or `-rc.1` tags) so the in-app updater ignores them.
- **GitHub Actions workflow edits:** Pushing changes to `.github/workflows/*.yml` requires a token with `workflow` scope (`gh auth refresh -s workflow`) or SSH push access.

## Git Sync & Release Autonomy
- **Before every tag**, the release owner must reread and apply the Versioning and Git Sync & Release Autonomy rules, including the parallel-agent handoff below.
- Apply the patch-only rule even after a rejected push or a rebase. Ordinary Git sync is not itself a release; coordinate tagging and publication with the release owner.
- Keep **one active release** across agents and CI, with one coordinator. Each candidate must include the newest release code plus the combined changes. Versions must increase monotonically. Never publish an earlier candidate after a newer one, move an existing tag or invent a version to resolve a conflict.
- When one agent finishes and another has substantially more work ahead, the finished agent tags its verified changes immediately; the other agent pulls the latest changes and continues on top of them.
- If a newer cumulative candidate is ready while an older release is pending, check actual progress. Let the older run finish first if it is within roughly two minutes of completion or genuinely about halfway through a typical ten-minute build or further along. Queue time is not build progress. Otherwise cancel the queued or early superseded run and replace it with the newer candidate. Confirm the older run has finished or stopped, including publication, before starting the newer release.
- Push and tag the cumulative candidate first, then run the local release build and tests alongside GitHub CI on the **same combined commit**, not as a pre-tag gate. Verify the version follows the rule above, confirm the commit and check for competing publication jobs before tagging or publishing. Record which local and CI checks actually ran.
- If `origin/main` advances, fetch it, reconcile changes, and re-verify the integrated commit before pushing. Recheck the release target and active runs before any release step.
- **Commit Co-Author Attribution (required):** Every agent-authored commit must identify which agent/model made the change using a standard `Co-authored-by:` trailer in the commit message (e.g., `Co-authored-by: Gemini <200291788+gemini-code-assist@users.noreply.github.com>`, `Co-authored-by: claude opus <claude-opus@users.noreply.github.com>`, `Co-authored-by: codex <codex@users.noreply.github.com>`).
  - Via `.dev-executor`: set `MODEL=<model>` in your `.req` file (e.g., `MODEL=Gemini <200291788+gemini-code-assist@users.noreply.github.com>`) or pass `--model "<model>"` to `release` (`release --model "Gemini <200291788+gemini-code-assist@users.noreply.github.com>" -m "<summary>" --files ...`). `scripts/dev-executor.sh` forwards `MODEL=` to `scripts/release.sh` (and appends the trailer to `git commit` calls), and `scripts/release.sh` preserves explicit `Name <email>` values verbatim or otherwise appends `Co-authored-by: <model> <<slug>@users.noreply.github.com>`.
  - For direct `git commit`: pass a trailer paragraph (`git commit -m "<summary>" -m "Co-authored-by: Gemini <200291788+gemini-code-assist@users.noreply.github.com>"`).

## Host-Side Dev Executor & Release Watcher
- **Sandboxed agents only:** If `cargo` or `gh` is unavailable in your shell, use the host-side allowlisted executor (`scripts/dev-executor.sh`, or `./scripts/dev-executor.sh -a` to also allow `release`). See `task_mode.md` and `scripts/DEV_EXECUTOR.md` for the multi-agent queue directories (`.dev-executor/requests/<id>.req`, `.dev-executor/readonly/<id>.req`, `.dev-executor/background/<id>.req` → `.dev-executor/responses/<id>.{state,log}`).
- **Launching / relaunching the GPUI app (preferred pattern):**
  - Via `.dev-executor` (sandboxed agents): write `.dev-executor/background/gpui-dev.req` with `ID=gpui-dev`, `CWD=crates/media-shack-gpui`, `AUTO_RESTART=1`, and `CMD=cargo run --release -p media-shack-gpui`. Re-submitting the same `ID=gpui-dev` cleanly replaces the previous window; check `.dev-executor/responses/gpui-dev.state` (`running id=gpui-dev pid=...`) and `.dev-executor/responses/gpui-dev.log` for `[media-shack-gpui] window ready`. `AUTO_RESTART=1` automatically restarts the app after a clean `exit 0` window close, while stopping cleanly on compile errors or panics so it never spins in a crash loop. Send `CMD=stop` with `ID=gpui-dev` to stop it.
  - Directly on host: run `cargo run --release -p media-shack-gpui` from `crates/media-shack-gpui` (or repo root).
- **Standalone release watcher (optional):** Write release notes to `.release-trigger` if `scripts/release-watch.sh` is running separately (logs to `.release-watch.log`).

