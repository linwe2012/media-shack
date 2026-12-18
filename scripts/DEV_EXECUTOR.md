# Dev Executor (`scripts/dev-executor.sh`)

Sandboxed AI agents working in this repo often cannot access the host's `cargo` toolchain, `npm`, SSH `git` remotes, or authenticated `gh` CLI directly. `scripts/dev-executor.sh` is a lightweight host-side watcher that executes **allowlisted** commands across four multi-agent queues and writes isolated output back to `.dev-executor/responses/<id>.{state,log}`.

All runtime files live under `.dev-executor/` (gitignored).

---

## For Users: Starting the Executor

Open a terminal in the repo root and run:

```bash
./scripts/dev-executor.sh        # cargo + npm + gh + ffmpeg + safe git + df/du/ls
./scripts/dev-executor.sh -a     # also allow TOML releases (.dev-executor/releases/*.toml -> ./scripts/release.sh)
./scripts/dev-executor.sh -a -s  # also auto-launch GPUI + Tauri apps (--release)
```

Leave it running while working with an agent. Press `Ctrl+C` to stop.

Optional flags:
- `-a, --allow-release` — enable `.dev-executor/releases/<id>.toml` (invokes `./scripts/release.sh`, serialized with sequential jobs, with CI-gated compaction and CI-failure handoff)
- `-s, --start-apps` — auto-launch both GPUI and Tauri dev apps (`--release`; can be combined as `-as` / `-sa`)
- `--claim-ttl <sec>` — exclusive CI-failure fix claim lease TTL in seconds (default: `2700` = 45 minutes)
- `--no-ci-watch` — disable remote CI gating and failure handoff for releases
- `-i, --interval <sec>` — poll interval in seconds (default: `1`)
- `-j, --max-readonly <n>` — max concurrent read-only jobs (default: `6`)
- `-n, --dry-run` — validate requests without running commands

---

## Four Queues: Releases, Sequential, Concurrent Read-Only, and Background

| Queue | Request Path | Execution | Use When |
| --- | --- | --- | --- |
| **Releases (TOML)** | `.dev-executor/releases/<id>.toml` | **CI-gated, auto-compacting**, serialized with sequential jobs (`fix_ci = true` / `expedite = true` preempts active builds & remote CI) | Cutting releases (`scripts/release.sh`). Replaces the old `CMD=release` in `requests/`. |
| **Sequential** | `.dev-executor/requests/<id>.req` | Strictly FIFO, **1 at a time** | Builds (`cargo`, `npm`), mutating `git`/`gh` commands, `dev-app`, **or any read-only command that must run after a queued write/build** |
| **Concurrent Read-Only** | `.dev-executor/readonly/<id>.req` | **Parallel** (up to `MAX_READONLY_JOBS`, default `6`), even while a sequential build or release is running | Fast read-only checks (`gh run list`, `gh run view`, `git status`, `git log`, `git diff`, `df`, `du`, `ls`) that do not depend on a pending write |
| **Background** | `.dev-executor/background/<id>.req` | **Non-blocking**, live-streamed `.log`, auto-replaces any prior task with the same `ID` (max `4`) | Long-running GUI apps or dev servers (`cargo run --release -p media-shack-gpui`, `npm run tauri dev`, `npm run dev`). Send `CMD=stop` with the same `ID` to stop it. |
| **Legacy Single-File** | `.dev-executor/request` | Sequential (runs before `.dev-executor/requests/`) | Backward compatibility for non-release commands |

All queues write isolated results to `.dev-executor/responses/<id>.state` and `.dev-executor/responses/<id>.log` (read-only jobs do not overwrite legacy `.dev-executor/state` or `.dev-executor/response.log`, and their stdout is written directly to their `.log` file so they never interleave with a running build's terminal output).

---

## For Agents: How to Check, Ask, and Execute

### 1. Check if the executor is running
Read `.dev-executor/heartbeat` (Unix epoch updated every second, even during long builds/releases) and `.dev-executor/capabilities` (`ALLOW_RELEASE=0|1`, `RELEASES_TOML_QUEUE=1`, `MULTI_AGENT_QUEUE=1`, `READONLY_CONCURRENT_QUEUE=1`, `BACKGROUND_QUEUE=1`, `MAX_READONLY_JOBS=<n>`, `MAX_BG_JOBS=<n>`):
- If `.dev-executor/heartbeat` exists and its timestamp is within the last ~10 seconds, the executor is **active**.
- If it is missing or stale, **ask the user to launch it**:
  > Could you start `./scripts/dev-executor.sh` (or `./scripts/dev-executor.sh -a` if you want me to cut releases too) in a terminal at the repo root?

### 2. Submit a release or command

**Releases queue (`.dev-executor/releases/<id>.toml`, requires `-a`):**
Write a uniquely named TOML file to `.dev-executor/releases/<id>.toml`:

```toml
id = "agentA-release-01"
model = "Gemini <200291788+gemini-code-assist@users.noreply.github.com>"
summary = "Fix Windows CI icon decoding"
files = [
  "crates/media-shack-gpui/src/ui/icons.rs",
]
# Optional booleans (default false):
# fix_ci = false
# expedite = false
# now = false
# no_compact = false
# relaunch = false
# install_dev_apps = false
# local_only = false
# version = ""
```

**Concurrent read-only queue (fast path when `.dev-executor/capabilities` has `READONLY_CONCURRENT_QUEUE=1`):**
Write a uniquely named file to `.dev-executor/readonly/<id>.req`:

```text
ID=agentA-ci-01
CWD=.
CMD=gh run list --limit 5
```

**Sequential queue (writes, builds, `dev-app`, or ordered post-write reads):**
Write a uniquely named file to `.dev-executor/requests/<id>.req`:

```text
ID=agentA-check-01
CWD=src-tauri
CMD=cargo check --release --all-targets
```

**Background queue (preferred way to launch or relaunch the GPUI app):**
Write `.dev-executor/background/gpui-dev.req`:

```text
ID=gpui-dev
CWD=crates/media-shack-gpui
AUTO_RESTART=1
CMD=cargo run --release -p media-shack-gpui
```

Re-submitting `ID=gpui-dev` cleanly replaces the previous window. Check `.dev-executor/responses/gpui-dev.state` (`running id=gpui-dev pid=...`) and `.dev-executor/responses/gpui-dev.log` for `[media-shack-gpui] window ready`. With `AUTO_RESTART=1`, closing the window cleanly (`exit 0`) restarts it automatically in 1s, while compile errors or panics (`exit != 0`) stop without looping.

Defaults:
- `ID` / `id`: filename stem (for `.req` / `.toml` files) or auto-generated timestamp if omitted.
- `CWD`: `src-tauri` for `cargo`, repo root (`.`) for `npm`, `gh`, `git`, `ffmpeg`, `df`, `du`, `ls`. Any `CWD` must be a directory inside the repository root.

The executor atomically moves each `.req` or `.toml` file out of its queue directory as soon as it is dispatched.

### 3. Wait for completion and read the result
Poll `.dev-executor/responses/<your_id>.state` until it shows `done id=<your_id> exit=<code>` (while running it shows `running id=<your_id>`; deferred releases show `queued id=<your_id> waiting_for_ci=1 reason=...`).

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

### Releases Queue (`.dev-executor/releases/*.toml`)
- Enabled only when started with `-a` / `--allow-release` (otherwise rejected with `EXIT_CODE=126`).
- Parsed strictly via Python stdlib `tomllib` into safe `argv` elements passed directly to `./scripts/release.sh` (no shell interpretation; `summary` may safely contain `&`, quotes, etc.).
- **CI-gated release compaction & failure handoff (`scripts/dev-executor-ci.py`):**
  - Polls GitHub Actions `build.yml` in the background (`.dev-executor/ci-status.json`).
  - While remote CI is running, incoming `.toml` releases stay deferred (`waiting_for_ci=1`) without blocking `.dev-executor/requests/` commands; once remote CI finishes, all waiting releases compact into one combined commit/tag/build (preempting any lagging local build if remote CI already completed).
  - If remote CI failed and is unclaimed, the next incoming release receives `exit=75` (`ci_fix_assigned=1`) with an exclusive 45-minute fix claim lease and cached failure logs; other agents' releases wait silently until the fix passes CI.
  - `fix_ci = true` (auto-expedited) and `expedite = true` cancel any active local release build and in-progress remote CI run, skip compaction (`--no-compact`), and push immediately. `now = true` bypasses the wait gate without canceling an active run.

### Sequential Queue (`.dev-executor/requests/`)
- **Allowlisted executables:** `cargo`, `npm`, `gh`, safe `git` subcommands, `ffmpeg`, `dev-app` (runs `./scripts/dev-app.sh`), `df`, `du`, `ls`, `ffprobe`. Any other command (including legacy `release` / `push-release`) is rejected with `EXIT_CODE=126`.
- **Safe `git` subcommands:** `status`, `log`, `diff`, `show`, `branch`, `rev-parse`, `describe`, `remote`, `ls-files`, `shortlog`, `blame`, `cat-file`, `ls-tree`, `rev-list`, `merge-base`, `fetch`, `add`, `commit`, `pull`, `push`, `tag`, `stash`, `merge`, `rebase`, `cherry-pick`, `restore`, `switch`, `checkout`.
  - Destructive flags are blocked: force/delete pushes (`push -f`, `--force`, `--force-with-lease`, `--delete`, `:ref`), tag deletion (`tag -d` / `--delete`), force branch deletion (`branch -D`), and destructive commands (`reset`, `clean`, `filter-branch`, `config`, `gc`).

### Concurrent Read-Only Queue (`.dev-executor/readonly/`)
Enforces a strict read-only allowlist (mutating or build commands are rejected with `EXIT_CODE=126` and redirected to `.dev-executor/requests/`):
- **Filesystem & text inspection:** `df`, `du`, `ls`, `stat`, `file`, `wc`, `head`, `tail` (blocks `-f`/`-F`/`--follow`), `grep`, `rg`
- **Process, mount & OS diagnostics:** `ps`, `pgrep`, `lsof`, `uptime`, `uname`, `sw_vers`, `mount` (no arguments only), `smbutil` (`statshares` or `status` only)
- **Media inspection:** `ffprobe` (blocks `-report`)
- **Read-only `git`:** `status`, `log`, `diff`, `show`, `rev-parse`, `describe`, `ls-files`, `shortlog`, `blame`, `cat-file`, `ls-tree`, `rev-list`, `merge-base`, read-only `branch` (listing flags only), `remote` (no-arg / `-v` / `show` / `get-url`), `tag` (no-arg / `-l` / `--list`), and `stash list|show`.
- **Read-only `gh`:** `status`, `auth status`, `search`, `run list|view|cancel`, `release list|view`, `workflow list|view`, `pr list|view|checks|diff|status`, `issue list|view|status`, `repo list|view`, and GET-only `gh api` (blocks `-X`/`--method` other than `GET` and `-f`/`-F`/`--field`/`--raw-field`/`--input`).

### Shared Guardrails
- **Release-first workflow & `@override` prefix:** `npm check`, `npm run check`, `npm build`, `npm run build`, `git push`, `cargo build`, and `cargo test` are rejected by default with a recommendation to submit `.dev-executor/releases/<id>.toml` (so `release.sh` pushes immediately for CI to run tests while building locally concurrently). When the user explicitly allows it or a separate run/push is genuinely needed, prefix the command with `@override` (e.g., `@override npm run build`, `@override git push origin main`, `@override cargo test --release ...`).
- **No shell interpretation:** Commands are parsed into an `argv` array and executed directly (`"${argv[@]}"`), never via `eval` or `sh -c`.
- **Blocked metacharacters (`.req` files):** Requests containing `;`, `|`, `&`, `` ` ``, `$(`, `>`, or `<` are rejected.
- **Confined working directory:** `CWD` is canonicalized and rejected if it resolves outside the repository root.

---

## Common Examples

| Goal | Queue | Request |
| --- | --- | --- |
| Check recent GitHub Actions runs | `.dev-executor/readonly/<id>.req` | `CMD=gh run list --limit 5` |
| Inspect a failed CI run log | `.dev-executor/readonly/<id>.req` | `CMD=gh run view <run_id> --log-failed` |
| Check working tree or commit history | `.dev-executor/readonly/<id>.req` | `CMD=git status --short` / `CMD=git log -n 10 --oneline` |
| Check latest GitHub release | `.dev-executor/readonly/<id>.req` | `CMD=gh release list --limit 5` |
| Fast Rust type-check | `.dev-executor/requests/<id>.req` | `CMD=cargo check --release --all-targets` |
| Run Clippy | `.dev-executor/requests/<id>.req` | `CMD=cargo clippy --release --all-targets -- -D unused-imports -D unreachable-code -D unused-mut` |
| Pull/merge from remote | `.dev-executor/requests/<id>.req` | `CMD=git pull --no-edit origin main` |
| Launch/relaunch GPUI app in background | `.dev-executor/background/gpui-dev.req` | `ID=gpui-dev` + `CWD=crates/media-shack-gpui` + `AUTO_RESTART=1` + `CMD=cargo run --release -p media-shack-gpui` |
| Stop a running background task | `.dev-executor/background/gpui-dev.req` | `CMD=stop` |
| Cut & push a scoped patch release (`-a` only, CI-gated) | `.dev-executor/releases/<id>.toml` | `model = "..."`, `summary = "Fix Windows CI build"`, `files = ["path/to/file.rs"]` |
| Push an expedited CI bug-fix release (cancels active build/CI) | `.dev-executor/releases/<id>.toml` | `fix_ci = true`, `model = "..."`, `summary = "Fix broken CI test"`, `files = ["path/to/file.rs"]` |
| Push an expedited urgent hotfix (cancels active build/CI) | `.dev-executor/releases/<id>.toml` | `expedite = true`, `model = "..."`, `summary = "Hotfix crash"`, `files = ["path/to/file.rs"]` |
