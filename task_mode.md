# Task Mode Handoff Guide (`task_mode.md`)

This document is a quick-start operational guide for AI task agents working in `/Users/leon/src/math/ffmpeg-queue` (**Media Shack**). Read this alongside [AGENTS.md](./AGENTS.md) and [scripts/DEV_EXECUTOR.md](./scripts/DEV_EXECUTOR.md) before making edits or running commands.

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
Check `.dev-executor/heartbeat` (Unix epoch updated every second) and `.dev-executor/capabilities` (`ALLOW_RELEASE=0|1`, `MULTI_AGENT_QUEUE=1`). If stale (>10s old) or missing, ask the user to start `./scripts/dev-executor.sh -a` in a terminal at the repo root.

### Step 2: Submit a request (Multi-Agent Queue Preferred)
When `.dev-executor/capabilities` includes `MULTI_AGENT_QUEUE=1`, write a uniquely named file to **`.dev-executor/requests/<id>.req`** (e.g., `.dev-executor/requests/agentB-gpui-01.req`):

```text
ID=agentB-gpui-01
CWD=.
CMD=cargo build -p media-shack-gpui
```

- **Allowlisted commands**: `cargo`, `gh`, safe `git` subcommands (`status`, `log`, `diff`, `show`, `branch`, `rev-parse`, `describe`, `remote`, `ls-files`, `fetch`, `add`, `commit`, `pull`, `push`, `tag`, `stash`, `merge`, `rebase`, `cherry-pick`, `restore`, `switch`, `checkout`), and `release` (when `ALLOW_RELEASE=1`).
- **Blocked shell metacharacters** (`EXIT_CODE=126`): `;`, `|`, `&`, `` ` ``, `$(`, `>`, `<`. **Watch out for `&` in release notes or commit messages** — write `and` instead of `&`.
- **Default `CWD`**: `src-tauri` for `cargo`, `.` for `gh`, `git`, and `release`. Any `CWD` must be inside the repo root.

### Step 3: Poll and read your own isolated response
1. Poll **`.dev-executor/responses/<id>.state`** until it contains `done id=<id> exit=<code>`.
2. Read **`.dev-executor/responses/<id>.log`** — isolated per request ID so concurrent agents never overwrite each other's output.
3. *(Legacy fallback)* If `MULTI_AGENT_QUEUE=1` is absent from `.dev-executor/capabilities` (older running executor instance), fall back to `.dev-executor/request` → `.dev-executor/state` + `.dev-executor/response.log`, and wait for `.dev-executor/state` not to be `running` before writing.

---

## 3. Multi-Agent Coordination Rules (IMPORTANT)

With `MULTI_AGENT_QUEUE=1` (after restarting `./scripts/dev-executor.sh -a`), multiple agents can safely enqueue commands in `.dev-executor/requests/<id>.req` and read back their own `.dev-executor/responses/<id>.{state,log}` in FIFO order without clobbering each other's requests or logs.

Because agents still share the same working tree and `target/` directory, follow these rules:
1. **Use unique agent-prefixed IDs**: e.g., `ID=agentA-test-01`, `ID=agentB-gpui-01`.
2. **Never run `release` or `git add -A` while another agent has uncommitted edits**: `scripts/release.sh` runs `git add -A` and commits everything in the working tree. Coordinate a clean handoff or stage only your own files (`git add <file1> <file2>`) when committing.
3. **Partition file ownership (or use `git worktree`)**: Avoid editing the same files simultaneously (e.g., one agent on `crates/media-shack-gpui/`, another on `ui/` + `src-tauri/`). For heavy parallel work, prefer a separate `git worktree`.

---

## 4. Common Verification & Release Commands

| Goal | How to Run |
| --- | --- |
| Frontend typecheck & build | `export PATH="/opt/homebrew/bin:/usr/local/bin:$PATH" && npm run check && npm run build` |
| Rust check (core + Tauri) | `.dev-executor/request`: `CWD=.` / `CMD=cargo check -p media-shack-core -p media-shack --all-targets` |
| Rust tests (core + Tauri) | `.dev-executor/request`: `CWD=.` / `CMD=cargo test -p media-shack-core -p media-shack` |
| GPUI local build | `.dev-executor/request`: `CWD=.` / `CMD=cargo build -p media-shack-gpui` |
| Check GitHub Actions CI | `.dev-executor/request`: `CWD=.` / `CMD=gh run list --limit 5` |
| Cut & install local release (`-a` only, clean coordination required) | `.dev-executor/request`: `CWD=.` / `CMD=release 0.3.X "Concise release summary"` |
