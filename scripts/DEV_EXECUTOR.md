# Dev Executor (`scripts/dev-executor.sh`)

Sandboxed AI agents working in this repo often cannot access the host's `cargo` toolchain, `npm`, SSH `git` remotes, or authenticated `gh` CLI directly. `scripts/dev-executor.sh` is a lightweight host-side watcher that executes **allowlisted** commands across two multi-agent queues and writes isolated output back to `.dev-executor/responses/<id>.{state,log}`.

All runtime files live under `.dev-executor/` (gitignored).

---

## For Users: Starting the Executor

Open a terminal in the repo root and run:

```bash
./scripts/dev-executor.sh        # cargo + npm + gh + ffmpeg + safe git + df/du/ls
./scripts/dev-executor.sh -a     # also allow 'release' (runs ./scripts/release.sh)
./scripts/dev-executor.sh -a -s  # also auto-launch GPUI + Tauri apps in background (--release, auto-restart)
```

Leave it running while working with an agent. Press `Ctrl+C` to stop.

Optional flags:
- `-a, --allow-release` — allow `release` / `push-release` (invokes `./scripts/release.sh`, sequential queue only, with CI-gated compaction and CI-failure handoff)
- `-s, --start-apps` — auto-launch both GPUI (`cargo run --release -p media-shack-gpui`) and Tauri (`npm run build` + `cargo run --release -p media-shack`) in the background queue with `AUTO_RESTART=1` (can be combined as `-as` / `-sa`)
- `--claim-ttl <sec>` — exclusive CI-failure fix claim lease TTL in seconds (default: `2700` = 45 minutes)
- `--no-ci-watch` — disable remote CI gating and failure handoff for releases
- `-i, --interval <sec>` — poll interval in seconds (default: `1`)
- `-j, --max-readonly <n>` — max concurrent read-only jobs (default: `6`)
- `-n, --dry-run` — validate requests without running commands

---

## Three Queues: Sequential, Concurrent Read-Only, and Background

| Queue | Request Path | Execution | Use When |
| --- | --- | --- | --- |
| **Sequential** | `.dev-executor/requests/<id>.req` | Strictly FIFO, **1 at a time** | Builds (`cargo`, `npm`), mutating `git`/`gh` commands, `release`, **or any read-only command that must run after a queued write/build/release** |
| **Concurrent Read-Only** | `.dev-executor/readonly/<id>.req` | **Parallel** (up to `MAX_READONLY_JOBS`, default `6`), even while a sequential build or release is running | Fast read-only checks (`gh run list`, `gh run view`, `git status`, `git log`, `git diff`, `df`, `du`, `ls`) that do not depend on a pending write |
| **Background** | `.dev-executor/background/<id>.req` | **Non-blocking**, live-streamed `.log`, auto-replaces any prior task with the same `ID` (max `4`) | Long-running GUI apps or dev servers (`cargo run -p media-shack-gpui`, `npm run tauri dev`, `npm run dev`). Send `CMD=stop` with the same `ID` to stop it. |
| **Legacy Single-File** | `.dev-executor/request` | Sequential (runs before `.dev-executor/requests/`) | Backward compatibility |

Both queues write isolated results to `.dev-executor/responses/<id>.state` and `.dev-executor/responses/<id>.log` (read-only jobs do not overwrite legacy `.dev-executor/state` or `.dev-executor/response.log`, and their stdout is written directly to their `.log` file so they never interleave with a running build's terminal output).

---

## For Agents: How to Check, Ask, and Execute

### 1. Check if the executor is running
Read `.dev-executor/heartbeat` (Unix epoch updated every second, even during long builds/releases) and `.dev-executor/capabilities` (`ALLOW_RELEASE=0|1`, `MULTI_AGENT_QUEUE=1`, `READONLY_CONCURRENT_QUEUE=1`, `BACKGROUND_QUEUE=1`, `MAX_READONLY_JOBS=<n>`, `MAX_BG_JOBS=<n>`):
- If `.dev-executor/heartbeat` exists and its timestamp is within the last ~10 seconds, the executor is **active**.
- If it is missing or stale, **ask the user to launch it**:
  > Could you start `./scripts/dev-executor.sh` (or `./scripts/dev-executor.sh -a` if you want me to cut releases too) in a terminal at the repo root?

### 2. Submit a command
**Concurrent read-only queue (fast path when `.dev-executor/capabilities` has `READONLY_CONCURRENT_QUEUE=1`):**
Write a uniquely named file to `.dev-executor/readonly/<id>.req`:

```text
ID=agentA-ci-01
CWD=.
CMD=gh run list --limit 5
```

**Sequential queue (writes, builds, releases, or ordered post-write reads):**
Write a uniquely named file to `.dev-executor/requests/<id>.req`:

```text
ID=agentA-check-01
CWD=src-tauri
CMD=cargo check --all-targets
```

**Background queue (preferred way to launch or relaunch the GPUI app):**
Write `.dev-executor/background/gpui-dev.req`:

```text
ID=gpui-dev
CWD=crates/media-shack-gpui
AUTO_RESTART=1
CMD=cargo run -p media-shack-gpui
```

Re-submitting `ID=gpui-dev` cleanly replaces the previous window. Check `.dev-executor/responses/gpui-dev.state` (`running id=gpui-dev pid=...`) and `.dev-executor/responses/gpui-dev.log` for `[media-shack-gpui] window ready`. With `AUTO_RESTART=1`, closing the window cleanly (`exit 0`) restarts it automatically in 1s, while compile errors or panics (`exit != 0`) stop without looping.

Defaults:
- `ID`: filename stem (for `.req` files) or auto-generated timestamp if omitted.
- `CWD`: `src-tauri` for `cargo`, repo root (`.`) for `npm`, `gh`, `git`, `ffmpeg`, `df`, `du`, `ls`, and `release`. Any `CWD` must be a directory inside the repository root.

The executor atomically moves each `.req` file out of the queue directory as soon as it is dispatched.

### 3. Wait for completion and read the result
Poll `.dev-executor/responses/<your_id>.state` until it shows `done id=<your_id> exit=<code>` (while running it shows `running id=<your_id>`).

Then read `.dev-executor/responses/<your_id>.log`, which contains:

```text
REQUEST_ID=agentA-ci-01
QUEUE=readonly
COMMAND=gh run list --limit 5
CWD=/Users/.../ffmpeg-queue
STARTED_AT=2026-12-01 09:00:00
--- OUTPUT ---
...stdout and stderr...
--- END ---
FINISHED_AT=2026-12-01 09:00:01
EXIT_CODE=0
```

---

## Allowed Commands & Security Guardrails

### Sequential Queue (`.dev-executor/requests/`)
- **Allowlisted executables:** `cargo`, `npm`, `gh`, safe `git` subcommands, `ffmpeg`, `dev-app` (runs `./scripts/dev-app.sh`), `df`, `du`, `ls`, `ffprobe`, plus `release` / `push-release` (only when started with `-a` / `--allow-release`). Any other command is rejected with `EXIT_CODE=126`.
- **CI-gated release compaction & failure handoff (`scripts/dev-executor-ci.py`):**
  - Polls GitHub Actions `build.yml` in the background (`.dev-executor/ci-status.json`).
  - While remote CI is running, incoming `release` / `push-release` requests stay deferred (`waiting_for_ci=1`) without blocking non-release sequential commands; once remote CI finishes, all waiting releases compact into one combined commit/tag/build (preempting any lagging local build if remote CI already completed).
  - If remote CI failed and is unclaimed, the next incoming `release` receives `exit=75` (`ci_fix_assigned=1`) with an exclusive 45-minute fix claim lease and cached failure logs; other agents' releases wait silently until the fix passes CI.
  - `--fix-ci` (auto-expedited) and `--expedite` cancel any active local release build and in-progress remote CI run, skip compaction (`--no-compact`), and push immediately. `--now` / `--immediate` bypasses the wait gate without canceling an active run.
- **Safe `git` subcommands:** `status`, `log`, `diff`, `show`, `branch`, `rev-parse`, `describe`, `remote`, `ls-files`, `shortlog`, `blame`, `cat-file`, `ls-tree`, `rev-list`, `merge-base`, `fetch`, `add`, `commit`, `pull`, `push`, `tag`, `stash`, `merge`, `rebase`, `cherry-pick`, `restore`, `switch`, `checkout`.
  - Destructive flags are blocked: force/delete pushes (`push -f`, `--force`, `--force-with-lease`, `--delete`, `:ref`), tag deletion (`tag -d` / `--delete`), force branch deletion (`branch -D`), and destructive commands (`reset`, `clean`, `filter-branch`, `config`, `gc`).

### Concurrent Read-Only Queue (`.dev-executor/readonly/`)
Enforces a strict read-only allowlist (mutating or build commands are rejected with `EXIT_CODE=126` and redirected to `.dev-executor/requests/`):
- **Filesystem & text inspection:** `df`, `du`, `ls`, `stat`, `file`, `wc`, `head`, `tail` (blocks `-f`/`-F`/`--follow`), `grep`, `rg`
- **Process, mount & OS diagnostics:** `ps`, `pgrep`, `lsof`, `uptime`, `uname`, `sw_vers`, `mount` (no arguments only), `smbutil` (`statshares` or `status` only)
- **Media inspection:** `ffprobe` (blocks `-report`)
- **Read-only `git`:** `status`, `log`, `diff`, `show`, `rev-parse`, `describe`, `ls-files`, `shortlog`, `blame`, `cat-file`, `ls-tree`, `rev-list`, `merge-base`, read-only `branch` (listing flags only), `remote` (no-arg / `-v` / `show` / `get-url`), `tag` (no-arg / `-l` / `--list`), and `stash list|show`.
- **Read-only `gh`:** `status`, `auth status`, `search`, `run list|view`, `release list|view`, `workflow list|view`, `pr list|view|checks|diff|status`, `issue list|view|status`, `repo list|view`, and GET-only `gh api` (blocks `-X`/`--method` other than `GET` and `-f`/`-F`/`--field`/`--raw-field`/`--input`).

### Shared Guardrails
- **Release-first workflow & `@override` prefix:** `npm check`, `npm run check`, `npm build`, `npm run build`, `git push`, `cargo build`, and `cargo test` are rejected by default with a recommendation to use `release -m "<summary>" --files <files>` (so `release.sh` pushes immediately for CI to run tests while building locally concurrently). When the user explicitly allows it or a separate run/push is genuinely needed, prefix the command with `@override` (e.g., `@override npm run build`, `@override git push origin main`, `@override cargo test --release ...`).
- **No shell interpretation:** Commands are parsed into an `argv` array and executed directly (`"${argv[@]}"`), never via `eval` or `sh -c`.
- **Blocked metacharacters:** Requests containing `;`, `|`, `&`, `` ` ``, `$(`, `>`, or `<` are rejected.
- **Confined working directory:** `CWD` is canonicalized and rejected if it resolves outside the repository root.

---

## Common Examples

| Goal | Queue | Command |
| --- | --- | --- |
| Check recent GitHub Actions runs | `.dev-executor/readonly/<id>.req` | `gh run list --limit 5` |
| Inspect a failed CI run log | `.dev-executor/readonly/<id>.req` | `gh run view <run_id> --log-failed` |
| Check working tree or commit history | `.dev-executor/readonly/<id>.req` | `git status --short` / `git log -n 10 --oneline` |
| Check latest GitHub release | `.dev-executor/readonly/<id>.req` | `gh release list --limit 5` |
| Fast Rust type-check | `.dev-executor/requests/<id>.req` | `cargo check --all-targets` |
| Run a single unit test | `.dev-executor/requests/<id>.req` | `cargo test --lib bundled_theme_icons_decode_to_rgba` |
| Run Clippy | `.dev-executor/requests/<id>.req` | `cargo clippy --all-targets -- -D unused-imports -D unreachable-code -D unused-mut` |
| Pull/rebase from remote | `.dev-executor/requests/<id>.req` | `git pull --rebase origin main` |
| Launch/relaunch GPUI app in background | `.dev-executor/background/gpui-dev.req` | `ID=gpui-dev` + `CWD=crates/media-shack-gpui` + `AUTO_RESTART=1` + `CMD=cargo run -p media-shack-gpui` |
| Stop a running background task | `.dev-executor/background/gpui-dev.req` | `CMD=stop` |
| Cut & push a scoped patch release (`-a` only, CI-gated) | `.dev-executor/requests/<id>.req` | `release -m "Fix Windows CI build" --files path/to/file.rs` |
| Push an expedited CI bug-fix release (cancels active build/CI) | `.dev-executor/requests/<id>.req` | `release --fix-ci -m "Fix broken CI test" --files path/to/file.rs` |
| Push an expedited urgent hotfix (cancels active build/CI) | `.dev-executor/requests/<id>.req` | `release --expedite -m "Hotfix crash" --files path/to/file.rs` |
