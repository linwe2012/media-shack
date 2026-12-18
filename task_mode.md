# Task Mode Handoff Guide (`task_mode.md`)

This document is a quick-start operational guide for AI task agents working in `/Users/leon/src/math/ffmpeg-queue` (**Media Shack**). Read this alongside [AGENTS.md](./AGENTS.md) and [scripts/DEV_EXECUTOR.md](./scripts/DEV_EXECUTOR.md) before making edits or running commands.

> **MANDATORY FIRST STEP — PULL AND MERGE BEFORE MAKING ANY CHANGES:**
> Before editing any files, **always** fetch and pull/merge `origin/main` (via `.dev-executor/requests/<id>.req`: `CMD=git fetch origin` followed by `CMD=git merge --no-edit origin/main` or `CMD=git pull --no-edit origin main`). **NEVER ask the user whether to pull, sync, merge, commit, push, or release — ALWAYS do it automatically** and resolve any merge conflicts before making edits or cutting a release.
>
> **MANDATORY FINAL STEP — PUSH-FIRST RELEASE & CI-FAILURE CHECK:**
> As soon as your code changes are written, **NEVER run `npm run check`, `npm run build`, `cargo build`, `cargo test`, or `git push` separately and NEVER ask whether to commit, push, or release**. Immediately enqueue a scoped release in `.dev-executor/requests/<id>.req`:
> - **Normal release:** `CMD=release -m "<summary>" --files <your changed files>` (auto-compacts with other queued releases once remote CI finishes).
> - **CI fix (auto-expedited):** `CMD=release --fix-ci -m "<summary>" --files <your changed files>` (cancels active local build & remote CI, runs isolated, pushes immediately).
> - **Urgent bug fix (expedited):** `CMD=release --expedite -m "<summary>" --files <your changed files>` (cancels active local build & remote CI and pushes immediately).
>
> **ALWAYS inspect `.dev-executor/responses/<id>.state` ~2s after submitting a `release`:** if it returns **`done id=<id> exit=75 ci_fix_assigned=1`**, read `.dev-executor/responses/<id>.log` — it contains a **previously failed remote CI run** assigned exclusively to you (45m lease). Check if your changes already fix it; if not, **fix the CI failure even if unrelated** and resubmit with `release --fix-ci`. If `.state` shows `running`, `queued ... waiting_for_ci=1`, or `exit=0`, you are done (fire-and-forget). Standalone `npm check`/`build`, `cargo build`/`test`, and `git push` are blocked unless prefixed with `@override`.
>
> **COMMIT CO-AUTHOR ATTRIBUTION (REQUIRED):** Always set `MODEL=<your model>` (e.g., `MODEL=Gemini <200291788+gemini-code-assist@users.noreply.github.com>`) in `.dev-executor/requests/<id>.req` — or pass `--model "<your model>"` to `release` (`CMD=release --model "Gemini <200291788+gemini-code-assist@users.noreply.github.com>" -m "<summary>" --files ...`). `dev-executor.sh` forwards `MODEL=` to `scripts/release.sh` and `git commit` so every commit automatically carries the `Co-authored-by:` trailer. For direct `git commit`, pass `-m "Co-authored-by: Gemini <200291788+gemini-code-assist@users.noreply.github.com>"`.

---

## 1. Repository & Workspace Layout

Media Shack is a single Cargo workspace monorepo (`Cargo.toml` and `rust-toolchain.toml` at the repo root, using `channel = "stable"`):

| Path | Role | Built in CI? |
| --- | --- | --- |
| `crates/media-shack-core/` | Shared Rust core engine (SQLite catalog, FFmpeg/ffprobe runner, scanner, scheduler, recovery, updater) | Yes |
| `src-tauri/` | Production Tauri 2 desktop app (`media-shack` + `video-recover` binaries) | Yes |
| `ui/` | Svelte 5 (Runes mode) + TypeScript + Vite frontend for the Tauri app | Yes |
| `crates/media-shack-gpui/` | Alpha native GPUI frontend (`media-shack-gpui`), excluded from `default-members` | Yes. GPUI packages ship for Apple Silicon and Windows x64. |
| `scripts/dev-executor.sh` | Host-side allowlisted command runner for sandboxed agents | N/A |
| `scripts/release.sh` | Local build, `/Applications/Media Shack.app` install, version bump, commit, tag, and push | N/A |

### Key Implementation Conventions
- **In-app updater version source**: `crates/media-shack-core/src/updater.rs` exposes `check_latest_release_for_version(current_version)`. Always pass `src-tauri`'s `env!("CARGO_PKG_VERSION")` (never `media-shack-core`'s version) so installed version checks stay accurate.
- **No preview popups**: Both Tauri (`ui/src/setup/JobDetails.svelte`, Organize inspector in `ui/src/app.ts`) and GPUI (`crates/media-shack-gpui/src/ui/app_shell.rs`) play selected media **inline inside the right-side Preview tab** (Tauri streams local job media via `preview://localhost/job/<job_id>` with HTTP Range support). Do not re-add Preview buttons or popup modals in Transcode or Organize.
- **UI design parity**: Mode tabs (Explore / Transcode / Organize / Repair) use a **neutral elevated pill** when selected and **only color the icon** on the active tab. Compact metadata columns (`Codec`, `Resolution`, `Duration`, `Size`, `Bitrate`) stay at fixed non-truncating default widths; `File` and `Status` flex. Transcode secondary toolbar actions live inside the grouped **`Actions ▾`** dropdown menu.
- The [release workflow](.github/workflows/build.yml) checks the native GPUI crate and packages it on Apple Silicon and Windows x64.

---

## 2. Host-Side Dev Executor (`.dev-executor/`)

Sandboxed agents run host commands (`cargo`, `npm`, `git`, `gh`, `dev-app`, `release`) via `.dev-executor/` (full allowlists and flags live in [scripts/DEV_EXECUTOR.md](./scripts/DEV_EXECUTOR.md)):

1. **Check liveness**: Verify `.dev-executor/heartbeat` is within ~10s (otherwise ask the user to run `./scripts/dev-executor.sh -a`).
2. **Pick a queue** (write `<id>.req` with `ID=`, optional `MODEL=`, `CWD=`, `CMD=`):
   - **`.dev-executor/readonly/<id>.req`** — concurrent read-only checks (`gh run list/view`, `git status/log/diff`, `df/du/ls`), runs in parallel with builds.
   - **`.dev-executor/requests/<id>.req`** — sequential FIFO queue for writes, builds, `dev-app`, `release`, and ordered post-write reads.
   - **`.dev-executor/background/<id>.req`** — non-blocking GUI/dev apps (`AUTO_RESTART=1`, `CMD=stop` to terminate).
3. **Read isolated output**: Poll `.dev-executor/responses/<id>.state` (`running` / `queued` / `done id=<id> exit=<code>`) and inspect `.dev-executor/responses/<id>.log`.
4. **Constraints**: No shell metacharacters in `CMD=` (`;`, `|`, `&`, `` ` ``, `$(`, `>`, `<` — write `and` instead of `&` in messages; keep `<email>` in `MODEL=`, not `CMD=`). Default `CWD` is `src-tauri` for `cargo`, `.` otherwise.

---

## 3. Multi-Agent Releases, CI-Failure Handoff & Expedite

1. **Always use unique IDs and scoped `--files`**: Omit version numbers (auto-incremented) and list only the files you changed so other agents' uncommitted work stays untouched:
   ```text
   ID=agentA-release-01
   MODEL=Gemini <200291788+gemini-code-assist@users.noreply.github.com>
   CWD=.
   CMD=release -m "Add background poster caching" --files src-tauri/src/commands.rs ui/src/app.ts
   ```
2. **CI-gated compaction**: While remote GitHub Actions CI is running, `dev-executor.sh` defers new `release` (or `push-release`) requests without blocking non-release commands. Once remote CI finishes, all waiting releases compact into **one** commit, tag, and build (preempting any lagging local build).
3. **Always check release output for failed CI (`exit=75 ci_fix_assigned=1`)**:
   - Wait ~2 seconds after enqueueing a `release` and check `.dev-executor/responses/<id>.state`.
   - If it shows `running`, `queued ... waiting_for_ci=1`, or `exit=0`, stop there (fire-and-forget; don't poll CI unless the user asked).
   - If it shows **`done id=<id> exit=75 ci_fix_assigned=1`**, read **`.dev-executor/responses/<id>.log`** — it contains the failing job and log tail from a previous remote CI failure, and grants you an **exclusive 45-minute fix claim** (other agents won't be alerted while you fix it). Fix the failure (even if unrelated to your task) and resubmit with **`release --fix-ci`**.
4. **Expediting CI fixes and urgent bug fixes**:
   - **`release --fix-ci -m "..." --files ...`** — **always use for CI fixes**; automatically expedited (cancels any active local release build and in-progress remote CI run, skips compacting unrelated queued releases, and pushes immediately).
   - **`release --expedite -m "..." --files ...`** — use for urgent bug fixes / hotfixes when an in-flight release is corrupted (also cancels active local build & remote CI and runs isolated).
   - **`release --now -m "..." --files ...`** — skips the remote-CI wait gate without canceling an active run.
5. **Partition file ownership**: Avoid editing the same files simultaneously with another agent. Use `@override <cmd>` only when a standalone `npm`/`cargo`/`git push` is genuinely required.

---

## 4. Common Verification & Release Commands

| Goal | How to Run |
| --- | --- |
| Check GitHub Actions CI (concurrent) | `.dev-executor/readonly/<id>.req`: `CWD=.` / `CMD=gh run list --limit 5` |
| Inspect git status / log / diff (concurrent) | `.dev-executor/readonly/<id>.req`: `CWD=.` / `CMD=git status --short` |
| Rust check (core + Tauri) | `.dev-executor/requests/<id>.req`: `CWD=.` / `CMD=cargo check --release -p media-shack-core -p media-shack --all-targets` |
| Standalone build / test (only if explicitly needed) | `.dev-executor/requests/<id>.req`: `CMD=@override npm run build` or `CMD=@override cargo test --release ...` |
| Launch / relaunch GPUI app (background) | `.dev-executor/background/gpui-dev.req`: `ID=gpui-dev` / `CWD=crates/media-shack-gpui` / `AUTO_RESTART=1` / `CMD=cargo run --release -p media-shack-gpui` |
| Stop GPUI background app | `.dev-executor/background/gpui-dev.req`: `ID=gpui-dev` / `CMD=stop` |
| Queue scoped release (CI-gated, auto-compacts) | `.dev-executor/requests/<id>.req`: `CWD=.` / `CMD=release -m "Concise summary" --files path/to/file1 path/to/file2` |
| Push expedited CI fix (cancels active build & CI) | `.dev-executor/requests/<id>.req`: `CWD=.` / `CMD=release --fix-ci -m "Fix failing CI check" --files path/to/file1` |
| Push expedited urgent bug fix (cancels active build & CI) | `.dev-executor/requests/<id>.req`: `CWD=.` / `CMD=release --expedite -m "Hotfix crash" --files path/to/file1` |
| Wrap & launch dev app bundle (Tauri / GPUI) | `.dev-executor/requests/<id>.req`: `CWD=.` / `CMD=dev-app --release` or `CMD=dev-app --gpui --release` |

---

## 5. UI validation with Computer Use

For a local UI run on macOS, use the isolated dev bundles under `~/Applications/`. The Tauri launcher is `./scripts/dev-app.sh --release` and the native launcher is `./scripts/dev-app.sh --gpui --release`. The host executor accepts the equivalent `dev-app` commands in the table above. The wrapper can reuse a previously built binary, so establish which build it contains before recording results.

Open **Media Shack Dev** or **Media Shack GPUI Dev** with the computer-use tool. Use a fresh tab and per-edition fixture copies. The [agent implementation and acceptance plan](TEST_PLAN.md) contains the requested fixes, desktop actions, expected file outcomes and evidence record for each edition.
