# Task Mode Handoff Guide (`task_mode.md`)

This document is a quick-start operational guide for AI task agents working in `/Users/leon/src/math/ffmpeg-queue` (**Media Shack**). Read this alongside [AGENTS.md](./AGENTS.md) and [scripts/DEV_EXECUTOR.md](./scripts/DEV_EXECUTOR.md) before making edits or running commands.

> **MANDATORY FIRST STEP — PULL AND MERGE BEFORE MAKING ANY CHANGES:**
> Before editing any files, **always** fetch and pull/merge `origin/main` (via `.dev-executor/requests/<id>.req`: `CMD=git fetch origin` followed by `CMD=git merge --no-edit origin/main` or `CMD=git pull --no-edit origin main`). **NEVER ask the user whether to pull, sync, merge, commit, push, or release — ALWAYS do it automatically** and resolve any merge conflicts before making edits or cutting a release.

---

## 1. Repository & Workspace Layout

Media Shack is a single Cargo workspace monorepo (`Cargo.toml` and `rust-toolchain.toml` at the repo root, using `channel = "stable"`):

| Path | Role | Built in CI? |
| --- | --- | --- |
| `crates/media-shack-core/` | Shared Rust core engine (SQLite catalog, FFmpeg/ffprobe runner, scanner, scheduler, recovery, updater) | Yes |
| `src-tauri/` | Production Tauri 2 desktop app (`media-shack` + `video-recover` binaries) | Yes |
| `ui/` | Svelte 5 (Runes mode) + TypeScript + Vite frontend for the Tauri app | Yes |
| `crates/media-shack-gpui/` | Alpha native GPUI frontend (`media-shack-gpui`), excluded from `default-members` | **No (local only)** |
| `scripts/dev-executor.sh` | Host-side allowlisted command runner for sandboxed agents | N/A |
| `scripts/release.sh` | Local build, `/Applications/Media Shack.app` install, version bump, commit, tag, and push | N/A |

### Key Implementation Conventions
- **In-app updater version source**: `crates/media-shack-core/src/updater.rs` exposes `check_latest_release_for_version(current_version)`. Always pass `src-tauri`'s `env!("CARGO_PKG_VERSION")` (never `media-shack-core`'s version) so installed version checks stay accurate.
- **No preview popups**: Both Tauri (`ui/src/setup/JobDetails.svelte`, Organize inspector in `ui/src/app.ts`) and GPUI (`crates/media-shack-gpui/src/ui/app_shell.rs`) play selected media **inline inside the right-side Preview tab** (Tauri streams local job media via `preview://localhost/job/<job_id>` with HTTP Range support). Do not re-add Preview buttons or popup modals in Transcode or Organize.
- **UI design parity**: Mode tabs (Explore / Transcode / Organize / Repair) use a **neutral elevated pill** when selected and **only color the icon** on the active tab. Compact metadata columns (`Codec`, `Resolution`, `Duration`, `Size`, `Bitrate`) stay at fixed non-truncating default widths; `File` and `Status` flex. Transcode secondary toolbar actions live inside the grouped **`Actions ▾`** dropdown menu.
- **Keep GPUI excluded from CI**: `.github/workflows/build.yml` builds only `media-shack-core` and `media-shack`. Validate GPUI locally with `cargo build -p media-shack-gpui` from repo root.

---

## 2. Using the Host-Side Dev Executor (`scripts/dev-executor.sh`)

Sandboxed agents cannot directly access the host's Cargo toolchain, SSH Git credentials, `/Applications`, or authenticated `gh` CLI. Use `.dev-executor/` instead:

### Step 1: Verify the executor is active
Check `.dev-executor/heartbeat` (Unix epoch updated every second) and `.dev-executor/capabilities` (`ALLOW_RELEASE=0|1`, `MULTI_AGENT_QUEUE=1`, `READONLY_CONCURRENT_QUEUE=1`). If stale (>10s old) or missing, ask the user to start `./scripts/dev-executor.sh -a` in a terminal at the repo root.

### Step 2: Choose the right queue and submit a request
1. **Concurrent Read-Only Queue (`.dev-executor/readonly/<id>.req`)** — preferred for fast, independent read-only checks when `READONLY_CONCURRENT_QUEUE=1` is present in `.dev-executor/capabilities`. Runs **in parallel** (up to 6 concurrent jobs) even while a long sequential `cargo build` or `release` is running:
   ```text
   ID=agentB-ci-01
   CWD=.
   CMD=gh run list --limit 5
   ```
   - **Read-only allowlist**: `df`, `du`, `ls`, read-only `git` (`status`, `log`, `diff`, `show`, `rev-parse`, `describe`, `ls-files`, `shortlog`, `blame`, `cat-file`, `ls-tree`, `rev-list`, `merge-base`, read-only `branch`/`remote`/`tag`/`stash`), and read-only `gh` (`status`, `auth status`, `search`, `run|release|workflow list|view`, `pr list|view|checks|diff|status`, `issue list|view|status`, `repo list|view`, GET-only `api`).
   - **When NOT to use `readonly/`**: If a read-only command must execute **after** a queued write, build, or release (for example, checking `git status` after a queued `git pull` or `release`), submit it to `.dev-executor/requests/<id>.req` instead so it stays ordered in the sequential FIFO queue.

2. **Sequential Queue (`.dev-executor/requests/<id>.req`)** — strictly FIFO, 1 job at a time. Required for builds, tests, writes, releases, and ordered post-write reads:
   ```text
   ID=agentB-gpui-01
   CWD=.
   CMD=cargo build -p media-shack-gpui
   ```
   - **Allowlisted commands**: `cargo`, `npm`, `gh`, `df`, `du`, `ls`, safe `git` subcommands (`status`, `log`, `diff`, `show`, `branch`, `rev-parse`, `describe`, `remote`, `ls-files`, `shortlog`, `blame`, `cat-file`, `ls-tree`, `rev-list`, `merge-base`, `fetch`, `add`, `commit`, `pull`, `push`, `tag`, `stash`, `merge`, `rebase`, `cherry-pick`, `restore`, `switch`, `checkout`), and `release` (when `ALLOW_RELEASE=1`).

3. **Background Queue (`.dev-executor/background/<id>.req`)** — non-blocking long-running GUI apps and dev servers (`BACKGROUND_QUEUE=1`, `AUTO_RESTART_SUPPORTED=1`). **Preferred way to launch or relaunch the GPUI app:**
   ```text
   ID=gpui-dev
   CWD=crates/media-shack-gpui
   AUTO_RESTART=1
   CMD=cargo run -p media-shack-gpui
   ```
   - **Auto-replace on relaunch**: Re-writing `.dev-executor/background/gpui-dev.req` with the same `ID=gpui-dev` cleanly terminates the prior instance and launches the newly built binary (note: another agent submitting `ID=gpui-dev` will also replace the currently open window).
   - **Verify startup**: Poll `.dev-executor/responses/gpui-dev.state` (`running id=gpui-dev pid=<pid>`) and check `.dev-executor/responses/gpui-dev.log` for `[media-shack-gpui] window ready` (or a non-zero exit code / compile error if it failed).
   - **`AUTO_RESTART=1` behavior**: Automatically restarts the GPUI window 1s after a clean `exit 0` (window close), but stops without looping on non-zero exits (compile errors or panics).
   - **Stop**: Write `.dev-executor/background/gpui-dev.req` with `ID=gpui-dev` and `CMD=stop`.

- **Blocked shell metacharacters** (`EXIT_CODE=126`): `;`, `|`, `&`, `` ` ``, `$(`, `>`, `<`. **Watch out for `&` in release notes or commit messages** — write `and` instead of `&`.
- **Default `CWD`**: `src-tauri` for `cargo`, `.` for `npm`, `gh`, `git`, `df`, `du`, `ls`, and `release`. Any `CWD` must be inside the repo root.

### Step 3: Poll and read your own isolated response
1. Poll **`.dev-executor/responses/<id>.state`** until it contains `done id=<id> exit=<code>`.
2. Read **`.dev-executor/responses/<id>.log`** — isolated per request ID so concurrent agents never overwrite each other's output (both `requests/` and `readonly/` write here).
3. *(Legacy fallback)* If `MULTI_AGENT_QUEUE=1` is absent from `.dev-executor/capabilities` (older running executor instance), fall back to `.dev-executor/request` → `.dev-executor/state` + `.dev-executor/response.log`, and wait for `.dev-executor/state` not to be `running` before writing.

---

## 3. Multi-Agent Coordination & Queued Releases (IMPORTANT)

With `MULTI_AGENT_QUEUE=1` and `READONLY_CONCURRENT_QUEUE=1` (via `./scripts/dev-executor.sh -a`), multiple agents can run independent read-only queries concurrently in `.dev-executor/readonly/<id>.req` while mutating/build/release commands execute FIFO in `.dev-executor/requests/<id>.req`, with every job writing to its own `.dev-executor/responses/<id>.{state,log}`.

Because agents still share the same working tree and `target/` directory, follow these rules:
1. **Use unique agent-prefixed IDs**: e.g., `ID=agentA-test-01`, `ID=agentB-gpui-01`.
2. **Use queued scoped releases (`--files`) instead of waiting on other agents**:
   - Never run a bare `release` (`git add -A`) while another agent has uncommitted edits.
   - Instead, omit the hardcoded version number (so `scripts/release.sh` auto-increments the patch version at execution time) and pass **`--files <file1> <file2> ...`** listing only the files *you* changed:
     ```text
     ID=agentA-release-01
     CWD=.
     CMD=release -m "Add background poster caching" --files src-tauri/src/commands.rs src-tauri/src/lib.rs ui/src/app.ts
     ```
   - `scripts/release.sh` acquires an atomic release lock (`.git/media-shack-release.lock`), spins up a temporary detached `git worktree` from `HEAD`, copies **only** your `--files` into it, bumps the version cleanly, runs `npm run check`, `npm run build`, and `cargo tauri build --bundles app` (reusing `node_modules` and `target/`), installs `/Applications/Media Shack.app`, commits, tags, pushes to `origin main`, and advances local `main` with `git reset --mixed HEAD` — leaving the other agent's uncommitted files completely untouched.
   - Multiple agents can enqueue scoped `release -m "..." --files ...` requests back-to-back; `dev-executor.sh` executes them FIFO and each automatically gets the next patch version (`v0.3.61`, `v0.3.62`, …).
3. **Partition file ownership**: Avoid editing the exact same files simultaneously. If two agents need to edit the same file, coordinate or use a dedicated `git worktree`.
4. **Fire-and-forget queued releases (no need to check release script results or GitHub Actions)**:
   - Once your local verification checks (`npm run check`, `cargo check`, etc.) pass and you enqueue your `release` request in `.dev-executor/requests/<id>.req`, your task is **finished**.
   - You do **not** need to poll or wait for the `release` script results (`.dev-executor/responses/<id>.{state,log}`), schedule a follow-up check, or check GitHub Actions CI status (`gh run list`) to complete a task unless the user explicitly asks you to check a release or CI run.

---

## 4. Common Verification & Release Commands

| Goal | How to Run |
| --- | --- |
| Check GitHub Actions CI (concurrent) | `.dev-executor/readonly/<id>.req`: `CWD=.` / `CMD=gh run list --limit 5` |
| Inspect git status / log / diff (concurrent) | `.dev-executor/readonly/<id>.req`: `CWD=.` / `CMD=git status --short` |
| Frontend typecheck & build | `.dev-executor/requests/<id>.req`: `CWD=.` / `CMD=npm run check` and `CMD=npm run build` |
| Rust check (core + Tauri) | `.dev-executor/requests/<id>.req`: `CWD=.` / `CMD=cargo check -p media-shack-core -p media-shack --all-targets` |
| Rust tests (core + Tauri) | `.dev-executor/requests/<id>.req`: `CWD=.` / `CMD=cargo test -p media-shack-core -p media-shack` |
| GPUI local build | `.dev-executor/requests/<id>.req`: `CWD=.` / `CMD=cargo build -p media-shack-gpui` |
| Launch / relaunch GPUI app (background, auto-restart) | `.dev-executor/background/gpui-dev.req`: `ID=gpui-dev` / `CWD=crates/media-shack-gpui` / `AUTO_RESTART=1` / `CMD=cargo run -p media-shack-gpui` |
| Stop GPUI background app | `.dev-executor/background/gpui-dev.req`: `ID=gpui-dev` / `CMD=stop` |
| Queue scoped release (auto-bumps patch, safe with concurrent agents) | `.dev-executor/requests/<id>.req`: `CWD=.` / `CMD=release -m "Concise summary" --files path/to/file1 path/to/file2` |
| Cut full-tree release (only when `git status` has no other agent's edits) | `.dev-executor/requests/<id>.req`: `CWD=.` / `CMD=release -m "Concise summary"` |
| Wrap & launch dev app bundle (Tauri / GPUI) | `.dev-executor/requests/<id>.req`: `CWD=.` / `CMD=dev-app --release` or `CMD=dev-app --gpui --release` |

---

## 5. UI Validation Workflow (Computer Use)

Run this end-to-end validation workflow via **Computer Use** against the isolated **dev app bundles** — **`Media Shack Dev`** (Tauri UI) and **`Media Shack GPUI Dev`** (GPUI) — never the installed `/Applications/Media Shack.app`:

1. **Launch / focus the dev app bundle & open a new tab:**
   - **Tauri UI:** Run `dev-app --release` (via `.dev-executor/requests/<id>.req` or `./scripts/dev-app.sh --release`), which wraps `media-shack` into `~/Applications/Media Shack Dev.app` (`com.mediashack.desktop.dev`, isolated via `portable.flag`), then focus it via `client:open_app("Media Shack Dev")`.
   - **GPUI:** Run `dev-app --gpui --release` (or `./scripts/dev-app.sh --gpui --release`), which wraps `media-shack-gpui` into `~/Applications/Media Shack GPUI Dev.app` (`com.mediashack.gpui.dev`, isolated via `portable.flag`), then focus it via `client:open_app("Media Shack GPUI Dev")`.
   - Do **not** run tests against the installed `/Applications/Media Shack.app`.
   - Open a **new tab** (do not modify or inspect existing tabs) and open the folder `/Volumes/MEDIA/tmp/数学漫步之旅`.
2. **Verify Transcode inline Preview:**
   - Switch to the **Transcode** tab.
   - Open the **Preview** page/pane and verify that:
     - The preview loads cleanly (video frame/player visible, no load error).
     - The fallback notice `"original format isn't natively playable in the embedded player"` is **allowed**, **provided the cached preview image is visibly shown** (not blank or broken).
     - For natively playable formats, inline playback starts and advances cleanly without error.
3. **Add a single selected item to the queue:**
   - Select **one** item in the Transcode list by checking its checkbox (for example, the first item in the list).
   - Click **Start**.
   - **Expected:** The selected item is added to the queue with **no errors** (no error toast, banner, or dialog).
4. **Verify queue contents:**
   - Click the **Queue** icon.
   - **Expected:** **Only** the single selected item was added to the queue (no unselected items from the folder are queued).
5. **Verify Queue Cancel & Start controls:**
   - In the Queue view, verify that the active item can be **canceled** and **started** again cleanly without errors (including row-level controls such as `Retry`, not just header controls).
6. **Verify ongoing encode Live Comparison Preview:**
   - Let the active item encode for ~1 minute, then open the **Live Preview** for the ongoing item.
   - **Expected:** All three comparison views are visibly rendered:
     - **Original** video/frame
     - **New output** (encoded) video/frame
     - **Delta** (difference view)

- **Strict Pass/Fail Rule:** Never mark a step as **PASS** (or "PASS with note") if any unexpected behavior occurs—especially if any button, checkbox, or UI control does not function as expected. Report it explicitly as **FAIL**.
