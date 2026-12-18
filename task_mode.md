# Task Mode Handoff Guide (`task_mode.md`)

This document is a quick-start operational guide for AI task agents working in `/Users/leon/src/math/ffmpeg-queue` (**Media Shack**). Read this alongside [AGENTS.md](./AGENTS.md) and [scripts/DEV_EXECUTOR.md](./scripts/DEV_EXECUTOR.md) before making edits or running commands.

> **MANDATORY FIRST STEP — PULL AND MERGE BEFORE MAKING ANY CHANGES:**
> Before editing any files, **always** fetch and pull/merge `origin/main` (via `.dev-executor/requests/<id>.req`: `CMD=git fetch origin` followed by `CMD=git merge --no-edit origin/main` or `CMD=git pull --no-edit origin main`). **NEVER ask the user whether to pull, sync, merge, commit, push, or release — ALWAYS do it automatically** and resolve any merge conflicts before making edits or cutting a release.
>
> **MANDATORY FINAL STEP — PUSH-FIRST RELEASE (LET CI RUN TESTS, BUILD LOCALLY CONCURRENTLY):**
> As soon as your code changes are written, **NEVER run `npm run check`, `npm run build`, `cargo build`, `cargo test`, or `git push` separately and NEVER ask whether to commit, push, or release**. Immediately enqueue a scoped release in `.dev-executor/requests/<id>.req` (`CMD=release -m "<concise summary>" --files <your changed files>`, or `CMD=release -m "<concise summary>"` if no other agent has uncommitted edits). `scripts/release.sh` commits, bumps the version, tags, and **pushes to GitHub FIRST** so CI runs tests while the local build & `/Applications` install run concurrently (skipping local tests). `dev-executor.sh` rejects standalone `npm check`/`npm run check`/`npm run build`/`cargo build`/`cargo test`/`git push` by default; only if the user explicitly allows it or a separate run/push is genuinely needed (e.g., docs-only push), prefix with `@override` (such as `CMD=@override npm run build` or `CMD=@override git push origin main`). If CI or the build fails, fix the issue and repeat the same immediate release step.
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
   CMD=cargo build --release -p media-shack-gpui
   ```
   - **Allowlisted commands**: `cargo`, `npm`, `gh`, `ffmpeg`, `ffprobe`, `df`, `du`, `ls`, safe `git` subcommands (`status`, `log`, `diff`, `show`, `branch`, `rev-parse`, `describe`, `remote`, `ls-files`, `shortlog`, `blame`, `cat-file`, `ls-tree`, `rev-list`, `merge-base`, `fetch`, `add`, `commit`, `pull`, `push`, `tag`, `stash`, `merge`, `rebase`, `cherry-pick`, `restore`, `switch`, `checkout`), and `release` (when `ALLOW_RELEASE=1`).

3. **Background Queue (`.dev-executor/background/<id>.req`)** — non-blocking long-running GUI apps and dev servers (`BACKGROUND_QUEUE=1`, `AUTO_RESTART_SUPPORTED=1`). **Preferred way to launch or relaunch the GPUI app:**
   ```text
   ID=gpui-dev
   CWD=crates/media-shack-gpui
   AUTO_RESTART=1
   CMD=cargo run --release -p media-shack-gpui
   ```
   - **Auto-replace on relaunch**: Re-writing `.dev-executor/background/gpui-dev.req` with the same `ID=gpui-dev` cleanly terminates the prior instance and launches the newly built binary (note: another agent submitting `ID=gpui-dev` will also replace the currently open window).
   - **Verify startup**: Poll `.dev-executor/responses/gpui-dev.state` (`running id=gpui-dev pid=<pid>`) and check `.dev-executor/responses/gpui-dev.log` for `[media-shack-gpui] window ready` (or a non-zero exit code / compile error if it failed).
   - **`AUTO_RESTART=1` behavior**: Automatically restarts the GPUI window 1s after a clean `exit 0` (window close), but stops without looping on non-zero exits (compile errors or panics).
   - **Stop**: Write `.dev-executor/background/gpui-dev.req` with `ID=gpui-dev` and `CMD=stop`.

- **Blocked shell metacharacters** (`EXIT_CODE=126`): `;`, `|`, `&`, `` ` ``, `$(`, `>`, `<`. **Watch out for `&` in release notes or commit messages** — write `and` instead of `&`.
- **Default `CWD`**: `src-tauri` for `cargo`, `.` for `npm`, `gh`, `git`, `ffmpeg`, `ffprobe`, `df`, `du`, `ls`, and `release`. Any `CWD` must be inside the repo root.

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
   - `scripts/release.sh` acquires an atomic release lock (`.git/media-shack-release.lock`), spins up a temporary detached `git worktree` from `HEAD`, copies **only** your `--files` into it, bumps the version, commits, tags, and **pushes to `origin main` FIRST** to kick off remote CI immediately, then runs `npm run check`, `npm run build`, and `cargo tauri build --bundles app` (reusing `node_modules` and `target/`) and installs `/Applications/Media Shack.app` and `/Applications/Media Shack GPUI.app` locally while CI runs concurrently — leaving other agents' uncommitted files untouched.
   - Multiple agents can enqueue scoped `release -m "..." --files ...` (or `push-release -m "..." --files ...`) requests back-to-back. When remote GitHub Actions CI is running, `dev-executor.sh` defers new `release` requests (without blocking non-release sequential commands) and, once remote CI finishes, automatically compacts all waiting releases into **one** combined commit, version bump, tag, and build (preempting any lagging local build if remote CI already finished).
3. **CI-failure handoff & expedited bug fixes (`--fix-ci`, `--expedite`, `--now`)**:
   - `dev-executor.sh` watches GitHub Actions `build.yml` in the background (`.dev-executor/ci-status.json`).
   - Right after enqueueing a `release` request, wait ~2 seconds and check `.dev-executor/responses/<id>.state`:
     - If it shows `running`, `queued ... waiting_for_ci=1`, or `done ... exit=0`, you are done (fire-and-forget).
     - If it shows **`done id=<id> exit=75 ci_fix_assigned=1`**, remote CI failed on the previous release and **you have been assigned the exclusive 45-minute CI fix claim** (other agents will not be alerted while you fix it). Read `.dev-executor/responses/<id>.log` for the failing job and log tail, verify whether your changes already fix it, fix the CI failure even if unrelated, and resubmit with **`CMD=release --fix-ci -m "<summary>" --files <your files>`**.
   - **`--fix-ci`** (automatically expedited): cancels any active local release build and any in-progress remote CI run, skips compacting unrelated queued releases (`--no-compact`), and pushes immediately. Other waiting releases stay queued until the fix passes CI.
   - **`--expedite`**: use for any urgent hotfix when an active release/CI is corrupted—cancels the active local build and in-progress remote CI run, runs isolated, and pushes immediately.
   - **`--now`** / **`--immediate`**: bypasses the remote-CI wait gate without canceling an active run.
4. **Partition file ownership**: Avoid editing the exact same files simultaneously. If two agents need to edit the same file, coordinate or use a dedicated `git worktree`.
5. **Push-first release, skip local tests, and `@override` escape hatch (fire-and-forget)**:
   - Immediately after making code edits, enqueue your scoped `release` request in `.dev-executor/requests/<id>.req`. Do **not** run `npm run check`, `npm run build`, `cargo build`, `cargo test`, or `git push` separately — let `release.sh` push immediately so CI runs tests while the local build runs concurrently.
   - Only when the user explicitly allows it or a separate push/build/test is genuinely required, prefix the command with `@override` (e.g. `CMD=@override npm run build`, `CMD=@override git push origin main`, `CMD=@override cargo test --release ...`).
   - If CI or the local build fails, fix the failure and immediately repeat the same `release` step (using `--fix-ci` when fixing a failed remote CI run).
   - Once the `release` request is accepted (`running` or `queued ... waiting_for_ci=1`), you do **not** need to poll `.dev-executor/responses/<id>.{state,log}`, schedule a follow-up check, or poll GitHub Actions (`gh run list`) unless the user explicitly asks you to check a release or CI run.

---

## 4. Common Verification & Release Commands

| Goal | How to Run |
| --- | --- |
| Check GitHub Actions CI (concurrent) | `.dev-executor/readonly/<id>.req`: `CWD=.` / `CMD=gh run list --limit 5` |
| Inspect git status / log / diff (concurrent) | `.dev-executor/readonly/<id>.req`: `CWD=.` / `CMD=git status --short` |
| Frontend typecheck & build (only if explicitly needed) | `.dev-executor/requests/<id>.req`: `CWD=.` / `CMD=@override npm run check` or `CMD=@override npm run build` (prefer `release`) |
| Rust check (core + Tauri) | `.dev-executor/requests/<id>.req`: `CWD=.` / `CMD=cargo check --release -p media-shack-core -p media-shack --all-targets` |
| Rust tests (only if explicitly allowed; prefer CI) | `.dev-executor/requests/<id>.req`: `CWD=.` / `CMD=@override cargo test --release -p media-shack-core -p media-shack` |
| GPUI local build (only if explicitly needed) | `.dev-executor/requests/<id>.req`: `CWD=.` / `CMD=@override cargo build --release -p media-shack-gpui` (prefer `release`) |
| Launch / relaunch GPUI app (background, auto-restart) | `.dev-executor/background/gpui-dev.req`: `ID=gpui-dev` / `CWD=crates/media-shack-gpui` / `AUTO_RESTART=1` / `CMD=cargo run --release -p media-shack-gpui` |
| Stop GPUI background app | `.dev-executor/background/gpui-dev.req`: `ID=gpui-dev` / `CMD=stop` |
| Queue scoped release (auto-bumps patch, safe with concurrent agents) | `.dev-executor/requests/<id>.req`: `CWD=.` / `CMD=release -m "Concise summary" --files path/to/file1 path/to/file2` |
| Cut full-tree release (only when `git status` has no other agent's edits) | `.dev-executor/requests/<id>.req`: `CWD=.` / `CMD=release -m "Concise summary"` |
| Wrap & launch dev app bundle (Tauri / GPUI) | `.dev-executor/requests/<id>.req`: `CWD=.` / `CMD=dev-app --release` or `CMD=dev-app --gpui --release` |

---

## 5. UI validation with Computer Use

For a local UI run on macOS, use the isolated dev bundles under `~/Applications/`. The Tauri launcher is `./scripts/dev-app.sh --release` and the native launcher is `./scripts/dev-app.sh --gpui --release`. The host executor accepts the equivalent `dev-app` commands in the table above. The wrapper can reuse a previously built binary, so establish which build it contains before recording results.

Open **Media Shack Dev** or **Media Shack GPUI Dev** with the computer-use tool. Use a fresh tab and per-edition fixture copies. The [agent implementation and acceptance plan](TEST_PLAN.md) contains the requested fixes, desktop actions, expected file outcomes and evidence record for each edition.
