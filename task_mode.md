# Task Mode Handoff Guide (`task_mode.md`)

This document is a quick-start operational guide for sandboxed AI task agents working in `/Users/leon/src/math/ffmpeg-queue` (**Media Shack**). Read this alongside [AGENTS.md](./AGENTS.md) and the standalone [dev-executor README](../dev-executor/README.md) (`linwe2012/dev-executor`) before making edits or running commands.

> **MANDATORY FIRST STEP — PULL AND MERGE BEFORE MAKING ANY CHANGES:**
> Before editing any files, **always** fetch and pull/merge `origin/main` (via `.dev-executor/requests/<id>.req`: `CMD=git fetch origin` followed by `CMD=git merge --no-edit origin/main` or `CMD=git pull --no-edit origin main`). **NEVER ask the user whether to pull, sync, merge, commit, push, or release — ALWAYS do it automatically** and resolve any merge conflicts before making edits or cutting a release.
>
> **MANDATORY FINAL STEP — TOML RELEASE QUEUE & CI-FAILURE CHECK:**
> As soon as your code changes are written, **NEVER run `npm run check`, `npm run build`, `cargo build`, `cargo test`, or `git push` separately and NEVER ask whether to commit, push, or release**. Immediately drop a TOML release manifest in **`.dev-executor/releases/<id>.toml`** (`CMD=release` in `.dev-executor/requests/` is no longer supported):
> - **Normal release:** set `summary`, `model`, and `files = [...]` (auto-compacts with other queued releases once remote CI finishes).
> - **CI fix (auto-expedited):** add `fix_ci = true` (cancels active local build & remote CI, runs isolated, pushes immediately).
> - **Urgent bug fix (expedited):** add `expedite = true` (cancels active local build & remote CI, runs isolated, pushes immediately).
>
> **ALWAYS inspect `.dev-executor/responses/<id>.state` ~2s after submitting a `.toml` release:** if it returns **`done id=<id> exit=75 ci_fix_assigned=1`**, read `.dev-executor/responses/<id>.log` — it contains a **previously failed remote CI run** assigned exclusively to you (45m lease). Check if your changes already fix it; if not, **fix the CI failure even if unrelated** and resubmit a new `.dev-executor/releases/<id>.toml` with `fix_ci = true`. Standalone `npm check`/`build`, `cargo build`/`test`, and `git push` are blocked unless prefixed with `@override`.
>
> **CI BABYSITTING SCHEDULE (MANDATORY DURING ACTIVE WINDOWS):**
> - **Workdays 10:00 AM–7:00 PM** and **after midnight (12:00 AM+)** (local time): **ALWAYS babysit** both the local build/`/Applications` install (poll `.dev-executor/responses/<id>.state` until `exit=0` and verify both apps installed) and remote GitHub Actions CI (`gh run list` via `.dev-executor/readonly/`) until CI passes 100%; if any job fails, inspect logs, fix, and resubmit with `fix_ci = true`.
> - **All other hours** (fast interactive iteration): fire-and-forget once `.state` shows `running`, `queued ... waiting_for_ci=1`, or `exit=0` (still do the ~2s `exit=75` check above), unless the user explicitly asks to babysit.
> - **Temporary overrides**: Per-conversation user instructions (e.g., "do not release yet") apply only to that conversation—do not write temporary overrides into `task_mode.md`. Always propose `task_mode.md` changes to the user before editing it.
>
> **PARALLELIZE WITH SUB-AGENTS WHENEVER POSSIBLE:**
> Whenever a task has independent workstreams (e.g., Tauri UI vs. GPUI vs. `media-shack-core`, multi-file investigations, parallel audits, or multi-part features), **always divide the work and delegate to concurrent sub-agents** so tasks execute in parallel instead of sequentially. Partition each sub-agent into non-overlapping file sets or read-only research scopes, give each a clear self-contained goal, and synthesize/release once they finish.
>
> **COMMIT CO-AUTHOR ATTRIBUTION (REQUIRED):** Always set `model = "Gemini <200291788+gemini-code-assist@users.noreply.github.com>"` (or your agent's `Name <email>`) in `.dev-executor/releases/<id>.toml`, and `MODEL=...` in `.dev-executor/requests/<id>.req` when running `git commit`. `dev-executor.sh` forwards `model` / `MODEL=` to `scripts/release.sh` and `git commit` so every commit automatically carries the `Co-authored-by:` trailer.

---

## 1. Repository & Workspace Layout

Media Shack is a single Cargo workspace monorepo (`Cargo.toml` and `rust-toolchain.toml` at the repo root, using `channel = "stable"`):

| Path | Role | Built in CI? |
| --- | --- | --- |
| `crates/media-shack-core/` | Shared Rust core engine (SQLite catalog, FFmpeg/ffprobe runner, scanner, scheduler, recovery, updater) | Yes |
| `src-tauri/` | Production Tauri 2 desktop app (`media-shack` + `video-recover` binaries) | Yes |
| `ui/` | Svelte 5 (Runes mode) + TypeScript + Vite frontend for the Tauri app | Yes |
| `crates/media-shack-gpui/` | Alpha native GPUI frontend (`media-shack-gpui`), excluded from `default-members` | Yes. GPUI packages ship for Apple Silicon and Windows x64. |
| `scripts/dev-executor.sh` | Symlink to standalone host-side runner (`../../dev-executor/dev-executor.sh`, private repo `linwe2012/dev-executor`) | N/A |
| `scripts/release.sh` | Local build, `/Applications/Media Shack.app` + `Media Shack GPUI.app` install, version bump, commit, tag, and push | N/A |

### Key Implementation Conventions
- **In-app updater version source**: `crates/media-shack-core/src/updater.rs` exposes `check_latest_release_for_version(current_version)`. Always pass `src-tauri`'s `env!("CARGO_PKG_VERSION")` (never `media-shack-core`'s version) so installed version checks stay accurate.
- **No preview popups**: Both Tauri (`ui/src/setup/JobDetails.svelte`, Organize inspector in `ui/src/app.ts`) and GPUI (`crates/media-shack-gpui/src/ui/app_shell.rs`) play selected media **inline inside the right-side Preview tab** (Tauri streams local job media via `preview://localhost/job/<job_id>` with HTTP Range support). Do not re-add Preview buttons or popup modals in Transcode or Organize.
- **UI design parity**: Mode tabs (Explore / Transcode / Organize / Repair) use a **neutral elevated pill** when selected and **only color the icon** on the active tab. Compact metadata columns (`Codec`, `Resolution`, `Duration`, `Size`, `Bitrate`) stay at fixed non-truncating default widths; `File` and `Status` flex. Transcode secondary toolbar actions live inside the grouped **`Actions ▾`** dropdown menu.
- The [release workflow](.github/workflows/build.yml) checks the native GPUI crate and packages it on Apple Silicon and Windows x64.

---

## 2. Host-Side Dev Executor (`.dev-executor/`)

Sandboxed agents run host commands (`cargo`, `npm`, `git`, `gh`, `dev-app`, and project scripts under `scripts/`) and releases via `.dev-executor/` (full allowlists, `.dev-executor.toml` config, `-A/--allow-all`, and flags live in [../dev-executor/README.md](../dev-executor/README.md)):

1. **Check liveness**: Verify `.dev-executor/capabilities` exists and `.dev-executor/state` is not `stopped`, then confirm a submitted request writes `.dev-executor/responses/<id>.state` (otherwise ask the user to run `./scripts/dev-executor.sh -a`, or `-aA` to allow all commands).
2. **Pick one of the four queues**:
   - **`.dev-executor/releases/<id>.toml`** — dedicated **TOML release queue** (CI-gated, auto-compacting, supports `fix_ci = true` / `expedite = true` preemption). Always use this for releases; `CMD=release` in `requests/` is rejected.
   - **`.dev-executor/readonly/<id>.req`** — concurrent read-only checks (`gh run list/view`, `git status/log/diff`, `df/du/ls`), runs in parallel with builds/releases.
   - **`.dev-executor/requests/<id>.req`** — sequential FIFO queue for mutating commands (`git fetch/merge/pull/add/commit`, `cargo check/clippy`, `dev-app`) and ordered post-write reads.
   - **`.dev-executor/background/<id>.req`** — non-blocking GUI/dev apps (`AUTO_RESTART=1`, `CMD=stop` to terminate).
3. **Read isolated output**: Poll `.dev-executor/responses/<id>.state` (`running` / `queued` / `done id=<id> exit=<code>`) and inspect `.dev-executor/responses/<id>.log`.
4. **Constraints for `.req` files**: No shell metacharacters in `CMD=` (`;`, `|`, `&`, `` ` ``, `$(`, `>`, `<` — keep `<email>` in `MODEL=`, not `CMD=`). Default `CWD` is `src-tauri` for `cargo`, `.` otherwise. (TOML `.dev-executor/releases/<id>.toml` files are parsed directly by Python `tomllib` into safe `argv` elements, so `summary` can safely contain `&`, quotes, etc.)

---

## 3. Writing `.dev-executor/releases/<id>.toml` (Releases, CI-Failure Handoff & Expedite)

### TOML Schema & Fields

Write a uniquely named `.toml` file to `.dev-executor/releases/<id>.toml`:

```toml
id = "agentA-release-01"          # optional; defaults to filename stem
model = "Gemini <200291788+gemini-code-assist@users.noreply.github.com>" # required for agent commits
summary = "Add background poster caching and fix queue status bar"       # required (unless local_only = true)
files = [                          # changed files relative to repo root; omit or [] for full-tree release
  "src-tauri/src/commands.rs",
  "ui/src/app.ts",
]
```

Optional boolean flags (all default to `false`):
- `fix_ci = true` — **always use for CI fixes**; automatically expedited (cancels any active local release build and in-progress remote CI run, skips compacting unrelated queued releases, and pushes immediately).
- `expedite = true` — use for urgent bug fixes / hotfixes when an in-flight release is corrupted (cancels active local build & remote CI, runs isolated, pushes immediately).
- `now = true` — skips the remote-CI wait gate without canceling an active run.
- `no_compact = true` — runs isolated without compacting other waiting `.toml` releases.
- `relaunch = true` — relaunches installed macOS app bundles after the local build.
- `install_dev_apps = true` — also refreshes `~/Applications/Media Shack Dev.app` and `Media Shack GPUI Dev.app`.
- `local_only = true` — builds & installs locally without bumping version, committing, tagging, or pushing (`summary` optional).
- `version = "0.7.0"` — optional explicit version override (rare; omit for automatic patch bump).

### Examples

**1. Standard scoped release (CI-gated, auto-compacts):**
```toml
# .dev-executor/releases/agentA-poster-cache-01.toml
id = "agentA-poster-cache-01"
model = "Gemini <200291788+gemini-code-assist@users.noreply.github.com>"
summary = "Add background poster caching"
files = [
  "src-tauri/src/commands.rs",
  "ui/src/app.ts",
]
```

**2. Expedited CI fix (`fix_ci = true`):**
```toml
# .dev-executor/releases/agentA-fix-ci-01.toml
id = "agentA-fix-ci-01"
model = "Gemini <200291788+gemini-code-assist@users.noreply.github.com>"
summary = "Fix Windows unused import warning in GPUI status bar"
fix_ci = true
files = [
  "crates/media-shack-gpui/src/ui/status_bar.rs",
]
```

### Multi-Agent Release Lifecycle
1. **Always use unique filenames/IDs and scoped `files = [...]`**: Omit `version` (auto-incremented patch) and list only the files you changed so other agents' uncommitted work stays untouched.
2. **CI-gated compaction**: While remote GitHub Actions CI is running, `dev-executor.sh` defers new `.dev-executor/releases/*.toml` manifests without blocking `.dev-executor/requests/` commands. Once remote CI finishes, all waiting releases compact into **one** commit, tag, and build (preempting any lagging local build).
3. **Always check release output for failed CI (`exit=75 ci_fix_assigned=1`) & follow the CI babysitting schedule**:
   - Wait ~2 seconds after dropping `.dev-executor/releases/<id>.toml` and check `.dev-executor/responses/<id>.state`.
   - If it shows **`done id=<id> exit=75 ci_fix_assigned=1`**, read **`.dev-executor/responses/<id>.log`** — it contains the failing job and log tail from a previous remote CI failure, and grants you an **exclusive 45-minute fix claim** (other agents won't be alerted while you fix it). Fix the failure (even if unrelated to your task) and resubmit a new `.dev-executor/releases/<id>.toml` with **`fix_ci = true`**.
   - **During workdays 10:00 AM–7:00 PM or after midnight (12:00 AM+)** (or whenever the user asks): do **not** fire-and-forget—poll `.dev-executor/responses/<id>.state` until `exit=0` (confirming both `/Applications` bundles installed) and poll remote GitHub Actions CI (`gh run list` via `.dev-executor/readonly/`) until all jobs pass (`conclusion: success`), fixing and resubmitting with `fix_ci = true` if anything fails.
   - **Outside those windows**: if `.state` shows `running`, `queued ... waiting_for_ci=1`, or `exit=0`, stop there (fire-and-forget).
4. **Partition file ownership**: Avoid editing the same files simultaneously with another agent. Use `@override <cmd>` in `.dev-executor/requests/` only when a standalone `npm`/`cargo`/`git push` is genuinely required.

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
| Queue scoped release (CI-gated, auto-compacts) | `.dev-executor/releases/<id>.toml`: `model = "..."`, `summary = "..."`, `files = [...]` |
| Push expedited CI fix (cancels active build & CI) | `.dev-executor/releases/<id>.toml`: `fix_ci = true`, `model = "..."`, `summary = "..."`, `files = [...]` |
| Push expedited urgent bug fix (cancels active build & CI) | `.dev-executor/releases/<id>.toml`: `expedite = true`, `model = "..."`, `summary = "..."`, `files = [...]` |
| Wrap & launch dev app bundle (Tauri / GPUI) | `.dev-executor/requests/<id>.req`: `CWD=.` / `CMD=dev-app --release` or `CMD=dev-app --gpui --release` |

---

## 5. UI validation with Computer Use

For a local UI run on macOS, use the isolated dev bundles under `~/Applications/`. The Tauri launcher is `./scripts/dev-app.sh --release` and the native launcher is `./scripts/dev-app.sh --gpui --release`. The host executor accepts the equivalent `dev-app` commands in the table above. The wrapper can reuse a previously built binary, so establish which build it contains before recording results.

Open **Media Shack Dev** or **Media Shack GPUI Dev** with the computer-use tool. Use a fresh tab and per-edition fixture copies. The [agent implementation and acceptance plan](TEST_PLAN.md) contains the requested fixes, desktop actions, expected file outcomes and evidence record for each edition.
