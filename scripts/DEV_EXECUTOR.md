# Dev Executor (`scripts/dev-executor.sh`)

Sandboxed AI agents working in this repo often cannot access the host's `cargo` toolchain, SSH `git` remotes, or authenticated `gh` CLI directly. `scripts/dev-executor.sh` is a lightweight host-side watcher that executes **allowlisted** `cargo`, `gh`, and safe `git` commands (plus `release` when opted in) written to `.dev-executor/request` and writes structured output back to `.dev-executor/response.log` and `.dev-executor/state`.

All runtime files live under `.dev-executor/` (gitignored).

---

## For Users: Starting the Executor

Open a terminal in the repo root and run:

```bash
./scripts/dev-executor.sh        # cargo + gh + safe git
./scripts/dev-executor.sh -a     # also allow 'release' (runs ./scripts/release.sh)
```

Leave it running while working with an agent. Press `Ctrl+C` to stop.

Optional flags:
- `-a, --allow-release` — allow the `release` command (invokes `./scripts/release.sh`)
- `-i, --interval <sec>` — poll interval in seconds (default: `1`)
- `-n, --dry-run` — validate requests without running commands

---

## For Agents: How to Check, Ask, and Execute

### 1. Check if the executor is running
Read `.dev-executor/heartbeat` (Unix epoch updated every second) and `.dev-executor/capabilities` (`ALLOW_RELEASE=0|1`):
- If `.dev-executor/heartbeat` exists and its timestamp is within the last ~10 seconds, the executor is **active**.
- If it is missing or stale, **ask the user to launch it**:
  > Could you start `./scripts/dev-executor.sh` (or `./scripts/dev-executor.sh -a` if you want me to cut releases too) in a terminal at the repo root?

### 2. Submit a command
**Multi-agent queue (recommended when `.dev-executor/capabilities` has `MULTI_AGENT_QUEUE=1`):**
Write a uniquely named file to `.dev-executor/requests/<id>.req`:

```text
ID=agentA-check-01
CWD=src-tauri
CMD=cargo check --all-targets
```

**Legacy single-file format (still supported):**
Write to `.dev-executor/request` (plain single-line command or key-value format).

Defaults:
- `ID`: filename stem (for `.req` files) or auto-generated timestamp if omitted.
- `CWD`: `src-tauri` for `cargo`, repo root (`.`) for `gh`, `git`, and `release`. Any `CWD` must be a directory inside the repository root.

The executor deletes the request file immediately when it picks up the job and executes queued `.req` files in FIFO order.

### 3. Wait for completion and read the result
Poll `.dev-executor/responses/<your_id>.state` (or legacy `.dev-executor/state`) until it shows `done id=<your_id> exit=<code>` (while running it shows `running id=<your_id>`).

Then read `.dev-executor/responses/<your_id>.log` (or legacy `.dev-executor/response.log`), which contains:

```text
REQUEST_ID=check-01
COMMAND=cargo check --all-targets
CWD=/Users/.../ffmpeg-queue/src-tauri
STARTED_AT=2026-11-29 15:50:00
--- OUTPUT ---
...stdout and stderr...
--- END ---
FINISHED_AT=2026-11-29 15:50:03
EXIT_CODE=0
```

---

## Allowed Commands & Security Guardrails

- **Allowlisted executables only:** `cargo`, `gh`, safe `git` subcommands, plus `release` (only when started with `-a` / `--allow-release`). Any other command is rejected with `EXIT_CODE=126`.
- **Safe `git` subcommands:** `status`, `log`, `diff`, `show`, `branch`, `rev-parse`, `describe`, `remote`, `ls-files`, `fetch`, `add`, `commit`, `pull`, `push`, `tag`, `stash`, `merge`, `rebase`, `cherry-pick`, `restore`, `switch`, `checkout`.
  - Destructive flags are blocked: force/delete pushes (`push -f`, `--force`, `--force-with-lease`, `--delete`, `:ref`), tag deletion (`tag -d` / `--delete`), force branch deletion (`branch -D`), and destructive commands (`reset`, `clean`, `filter-branch`, `config`, `gc`).
- **No shell interpretation:** Commands are parsed into an `argv` array and executed directly (`"${argv[@]}"`), never via `eval` or `sh -c`.
- **Blocked metacharacters:** Requests containing `;`, `|`, `&`, `` ` ``, `$(`, `>`, or `<` are rejected.
- **Confined working directory:** `CWD` is canonicalized and rejected if it resolves outside the repository root.

---

## Common Examples

| Goal | `.dev-executor/request` |
| --- | --- |
| Fast Rust type-check | `cargo check --all-targets` |
| Run a single unit test | `cargo test --lib bundled_theme_icons_decode_to_rgba` |
| Run integration tests | `cargo test --test integration_tests` |
| Run Clippy | `cargo clippy --all-targets -- -D unused-imports -D unreachable-code -D unused-mut` |
| Pull/rebase from remote | `git pull --rebase origin main` |
| Update release tag & push | `git tag -f v0.3.46` then `git push origin main v0.3.46` |
| Check recent GitHub Actions runs | `gh run list --limit 5` |
| Inspect a failed CI run log | `gh run view <run_id> --log-failed` |
| Check latest GitHub release | `gh release list --limit 5` |
| Cut & push a patch release (`-a` only) | `release -m "Fix Windows CI build"` |
