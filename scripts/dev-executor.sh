#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

if [[ -z "${CARGO_TARGET_DIR:-}" && "$(uname -s)" == "Darwin" ]]; then
  export CARGO_TARGET_DIR="$HOME/Library/Caches/media-shack/target"
fi

# Never hang on interactive editors or credential prompts inside queued commands
export GIT_EDITOR=true
export EDITOR=true
export VISUAL=true
export GIT_TERMINAL_PROMPT=0

STATE_DIR="$ROOT_DIR/.dev-executor"
REQUEST_FILE="$STATE_DIR/request"
REQUESTS_DIR="$STATE_DIR/requests"
RELEASES_DIR="$STATE_DIR/releases"
READONLY_DIR="$STATE_DIR/readonly"
BG_DIR="$STATE_DIR/background"
BG_PIDS_DIR="$STATE_DIR/bg-pids"
INFLIGHT_DIR="$STATE_DIR/.inflight"
RESPONSES_DIR="$STATE_DIR/responses"
RESPONSE_FILE="$STATE_DIR/response.log"
STATE_FILE="$STATE_DIR/state"
HEARTBEAT_FILE="$STATE_DIR/heartbeat"
PID_FILE="$STATE_DIR/pid"
CAPABILITIES_FILE="$STATE_DIR/capabilities"
CI_HELPER="$ROOT_DIR/scripts/dev-executor-ci.py"
CI_STATUS_FILE="$STATE_DIR/ci-status.json"

POLL_INTERVAL=1
DRY_RUN=0
ALLOW_RELEASE=0
START_APPS=0
CI_WATCH_ENABLED=1
CI_FIX_CLAIM_TTL_SEC="${CI_FIX_CLAIM_TTL_SEC:-2700}"
CI_POLL_INTERVAL_IDLE=30
CI_POLL_INTERVAL_ACTIVE=15
MAX_READONLY_JOBS=6
MAX_BG_JOBS=4

SEQ_PID=""
SEQ_WAS_RELEASE=0
CI_POLL_PID=""
LAST_CI_POLL_EPOCH=0
RO_PIDS=()
BG_PIDS=()

usage() {
  cat <<'EOF'
Usage: ./scripts/dev-executor.sh [options]

Host-side allowlisted command runner & TOML release coordinator for sandboxed agents.
Supports four multi-agent queues plus legacy single-file requests:
  1. Releases queue (TOML manifests, CI-gated, auto-compacting, requires -a):
       .dev-executor/releases/<id>.toml   ->  .dev-executor/responses/<id>.state
                                              .dev-executor/responses/<id>.log
  2. Sequential queue (FIFO, 1 at a time, allowlisted non-release commands):
       .dev-executor/requests/<id>.req    ->  .dev-executor/responses/<id>.state
                                              .dev-executor/responses/<id>.log
  3. Concurrent read-only queue (runs in parallel even during builds/releases):
       .dev-executor/readonly/<id>.req    ->  .dev-executor/responses/<id>.state
                                              .dev-executor/responses/<id>.log
  4. Background queue (long-running GUI/dev servers, non-blocking, auto-replaces by ID):
       .dev-executor/background/<id>.req  ->  .dev-executor/responses/<id>.state
                                              .dev-executor/responses/<id>.log (live-streamed)
       Send CMD=stop with the same ID to terminate a running background task.
  5. Legacy single-file request (sequential, non-release):
       .dev-executor/request              ->  .dev-executor/state
                                              .dev-executor/response.log

Allowed executables (sequential queue):
  - cargo      (default CWD: src-tauri)
  - npm        (default CWD: repo root)
  - gh         (default CWD: repo root)
  - git        (safe subcommands only; default CWD: repo root)
  - ffmpeg     (default CWD: repo root)
  - read-only diagnostics: df, du, ls, stat, file, wc, head, tail (non-follow),
    grep, rg, ps, pgrep, lsof, uptime, uname, sw_vers, mount (no args),
    smbutil (statshares|status), ffprobe
  - dev-app    (runs ./scripts/dev-app.sh; manages/removes ~/Applications/Media Shack{, GPUI} Dev.app)

Releases queue (.dev-executor/releases/<id>.toml; requires -a / --allow-release):
  - Invokes ./scripts/release.sh with CI-gated compaction, 45m CI-failure claim handoff,
    and fix_ci / expedite preemption.
  - Format:
      id = "agentA-release-01"
      model = "Gemini <200291788+gemini-code-assist@users.noreply.github.com>"
      summary = "Fix Windows CI icon decoding"
      files = ["crates/media-shack-gpui/src/ui/icons.rs"]
      # Optional booleans: fix_ci, expedite, now, no_compact, relaunch, install_dev_apps, local_only

Allowed executables (concurrent read-only queue):
  - Filesystem & text: df, du, ls, stat, file, wc, head, tail (non-follow), grep, rg
  - Process & OS     : ps, pgrep, lsof, uptime, uname, sw_vers, mount (no args),
                       smbutil (statshares|status)
  - Media            : ffprobe (no -report)
  - npm        (read-only checks only: npm run check)
  - git        (read-only subcommands only: status, log, diff, show, rev-parse,
                describe, ls-files, shortlog, blame, cat-file, ls-tree, rev-list,
                merge-base, read-only branch/remote/tag/stash)
  - gh         (read-only subcommands only: status, auth status, run/release/pr/
                issue/workflow list|view, run cancel, pr checks|diff|status, issue status,
                repo view|list, search, GET-only api)

Note: If a read-only command must run AFTER a mutating command, submit it to
      .dev-executor/requests/<id>.req so it waits in the sequential FIFO queue.

Options:
  -a, --allow-release      Enable .dev-executor/releases/<id>.toml (runs ./scripts/release.sh)
  -s, --start-apps         Build & launch Media Shack Dev.app + Media Shack GPUI Dev.app (--release)
  --claim-ttl <sec>        CI-failure fix claim lease TTL in seconds (default: 2700 = 45m)
  --no-ci-watch            Disable remote CI gating and failure handoff for releases
  -i, --interval <sec>     Poll interval in seconds (default: 1)
  -j, --max-readonly <n>   Max concurrent read-only jobs (default: 6)
  -n, --dry-run            Validate and print commands without executing
  -h, --help               Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    -a|--allow-release)
      ALLOW_RELEASE=1
      shift
      ;;
    -s|--start|--start-apps)
      START_APPS=1
      shift
      ;;
    -as|-sa)
      ALLOW_RELEASE=1
      START_APPS=1
      shift
      ;;
    --claim-ttl)
      CI_FIX_CLAIM_TTL_SEC="${2:-2700}"
      if ! [[ "$CI_FIX_CLAIM_TTL_SEC" =~ ^[1-9][0-9]*$ ]]; then
        echo "Invalid --claim-ttl value: $CI_FIX_CLAIM_TTL_SEC (must be a positive integer)" >&2
        exit 1
      fi
      shift 2
      ;;
    --no-ci-watch)
      CI_WATCH_ENABLED=0
      shift
      ;;
    -i|--interval)
      POLL_INTERVAL="${2:-1}"
      shift 2
      ;;
    -j|--max-readonly)
      MAX_READONLY_JOBS="${2:-6}"
      if ! [[ "$MAX_READONLY_JOBS" =~ ^[1-9][0-9]*$ ]]; then
        echo "Invalid --max-readonly value: $MAX_READONLY_JOBS (must be a positive integer)" >&2
        exit 1
      fi
      shift 2
      ;;
    -n|--dry-run)
      DRY_RUN=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      usage >&2
      exit 1
      ;;
  esac
done

mkdir -p "$STATE_DIR" "$REQUESTS_DIR" "$RELEASES_DIR" "$READONLY_DIR" "$BG_DIR" "$BG_PIDS_DIR" "$INFLIGHT_DIR" "$RESPONSES_DIR"
rm -f "$INFLIGHT_DIR"/* "$BG_PIDS_DIR"/* 2>/dev/null || true

trim() {
  local s="$1"
  s="${s#"${s%%[![:space:]]*}"}"
  s="${s%"${s##*[![:space:]]}"}"
  printf '%s' "$s"
}

sanitize_id() {
  local raw="$1"
  local clean
  clean="$(printf '%s' "$raw" | tr -c 'A-Za-z0-9._-' '_' | sed 's/^_*//; s/_*$//')"
  if [[ -z "$clean" ]]; then
    clean="req-$(date '+%Y%m%d%H%M%S')"
  fi
  printf '%s' "$clean"
}

prune_old_responses() {
  # Keep the 120 most recent per-request response/state files so .dev-executor/responses stays tidy
  local files=()
  while IFS= read -r f; do
    [[ -n "$f" ]] && files+=("$f")
  done < <(ls -1t "$RESPONSES_DIR" 2>/dev/null || true)
  local count="${#files[@]}"
  if (( count > 120 )); then
    local i
    for (( i = 120; i < count; i++ )); do
      rm -f "$RESPONSES_DIR/${files[$i]}"
    done
  fi
}

write_state_files() {
  local req_id="$1"
  local state_line="$2"
  local queue_mode="$3"
  if [[ "$queue_mode" == "sequential" || "$queue_mode" == "releases" ]]; then
    printf '%s\n' "$state_line" > "$STATE_FILE"
  fi
  printf '%s\n' "$state_line" > "$RESPONSES_DIR/${req_id}.state"
}

stop_background_task() {
  local req_id="$1"
  local pid_file="$BG_PIDS_DIR/${req_id}.pid"
  if [[ ! -f "$pid_file" ]]; then
    return 1
  fi
  local pid
  pid="$(cat "$pid_file" 2>/dev/null || true)"
  rm -f "$pid_file"
  if [[ -z "$pid" ]] || ! kill -0 "$pid" 2>/dev/null; then
    return 1
  fi
  # Stop child processes (e.g., cargo run -> media-shack-gpui) then parent
  if command -v pkill >/dev/null 2>&1; then
    pkill -TERM -P "$pid" 2>/dev/null || true
  fi
  kill -TERM "$pid" 2>/dev/null || true
  local waited=0
  while kill -0 "$pid" 2>/dev/null && (( waited < 15 )); do
    sleep 0.1
    waited=$((waited + 1))
  done
  if kill -0 "$pid" 2>/dev/null; then
    if command -v pkill >/dev/null 2>&1; then
      pkill -KILL -P "$pid" 2>/dev/null || true
    fi
    kill -KILL "$pid" 2>/dev/null || true
  fi
  return 0
}

write_error_response() {
  local req_id="$1"
  local cmd_str="$2"
  local msg="$3"
  local queue_mode="$4"
  local ts
  ts="$(date '+%Y-%m-%d %H:%M:%S')"
  local per_log="$RESPONSES_DIR/${req_id}.log"
  {
    echo "REQUEST_ID=$req_id"
    echo "QUEUE=$queue_mode"
    echo "COMMAND=$cmd_str"
    echo "STARTED_AT=$ts"
    echo "FINISHED_AT=$ts"
    echo "--- OUTPUT ---"
    echo "ERROR: $msg"
    echo "--- END ---"
    echo "EXIT_CODE=126"
  } > "$per_log"
  if [[ "$queue_mode" == "sequential" || "$queue_mode" == "releases" ]]; then
    cp "$per_log" "$RESPONSE_FILE"
  fi
  write_state_files "$req_id" "done id=$req_id exit=126" "$queue_mode"
  echo "[$ts] Rejected ($queue_mode:$req_id): $msg" >&2
}

resolve_cwd() {
  local raw_cwd="$1"
  local candidate
  if [[ "$raw_cwd" == /* ]]; then
    candidate="$raw_cwd"
  else
    candidate="$ROOT_DIR/$raw_cwd"
  fi
  if [[ ! -d "$candidate" ]]; then
    return 1
  fi
  local resolved
  resolved="$(cd "$candidate" && pwd -P)"
  local root_real
  root_real="$(cd "$ROOT_DIR" && pwd -P)"
  if [[ "$resolved" != "$root_real" && "$resolved" != "$root_real/"* ]]; then
    return 1
  fi
  printf '%s' "$resolved"
}

# Validate strict read-only allowlist for the concurrent readonly queue.
# Sets VALIDATE_ERR on failure and returns 1.
validate_readonly_argv() {
  VALIDATE_ERR=""
  local bin="$1"
  shift
  local args=("$@")
  local argc="${#args[@]}"

  case "$bin" in
    df|du|ls|stat|file|wc|head|grep|rg|ps|pgrep|lsof|uptime|uname|sw_vers)
      if ! command -v "$bin" >/dev/null 2>&1; then
        VALIDATE_ERR="Executable '$bin' not found in host PATH."
        return 1
      fi
      return 0
      ;;
    tail)
      if ! command -v tail >/dev/null 2>&1; then
        VALIDATE_ERR="Executable 'tail' not found in host PATH."
        return 1
      fi
      local i arg
      for (( i = 0; i < argc; i++ )); do
        arg="${args[$i]}"
        case "$arg" in
          -f|-F|--follow|--follow=*)
            VALIDATE_ERR="Follow flag '$arg' is not allowed on 'tail' in the read-only queue."
            return 1
            ;;
          -[a-zA-Z]*[fF]*)
            VALIDATE_ERR="Follow flag '$arg' is not allowed on 'tail' in the read-only queue."
            return 1
            ;;
        esac
      done
      return 0
      ;;
    mount)
      if ! command -v mount >/dev/null 2>&1; then
        VALIDATE_ERR="Executable 'mount' not found in host PATH."
        return 1
      fi
      if (( argc > 0 )); then
        VALIDATE_ERR="'mount' is only allowed with no arguments (to list mounts)."
        return 1
      fi
      return 0
      ;;
    smbutil)
      if ! command -v smbutil >/dev/null 2>&1; then
        VALIDATE_ERR="Executable 'smbutil' not found in host PATH."
        return 1
      fi
      if (( argc < 1 )); then
        VALIDATE_ERR="smbutil requires a read-only subcommand (statshares or status)."
        return 1
      fi
      case "${args[0]}" in
        statshares|status)
          return 0
          ;;
        *)
          VALIDATE_ERR="smbutil subcommand '${args[0]}' is not allowed (only statshares, status)."
          return 1
          ;;
      esac
      ;;
    ffprobe)
      if ! command -v ffprobe >/dev/null 2>&1; then
        VALIDATE_ERR="Executable 'ffprobe' not found in host PATH."
        return 1
      fi
      local i arg
      for (( i = 0; i < argc; i++ )); do
        arg="${args[$i]}"
        if [[ "$arg" == "-report" ]]; then
          VALIDATE_ERR="'ffprobe -report' writes a log file and is not allowed on the read-only queue."
          return 1
        fi
      done
      return 0
      ;;
    git)
      if ! command -v git >/dev/null 2>&1; then
        VALIDATE_ERR="Executable 'git' not found in host PATH."
        return 1
      fi
      if (( argc < 1 )); then
        VALIDATE_ERR="git requires a subcommand."
        return 1
      fi
      local git_sub="${args[0]}"
      case "$git_sub" in
        status|log|diff|show|rev-parse|describe|ls-files|shortlog|blame|cat-file|ls-tree|rev-list|merge-base)
          return 0
          ;;
        branch)
          local i arg
          for (( i = 1; i < argc; i++ )); do
            arg="${args[$i]}"
            case "$arg" in
              -a|--all|-r|--remotes|-v|-vv|--verbose|--show-current|--list|--merged|--no-merged|--no-color|--color|--color=*|--format=*|--sort=*|--abbrev=*|--contains=*|--no-contains=*|--points-at=*)
                ;;
              *)
                VALIDATE_ERR="git branch argument '$arg' is not allowed on the read-only queue; use .dev-executor/requests/ instead."
                return 1
                ;;
            esac
          done
          return 0
          ;;
        remote)
          if (( argc == 1 )); then
            return 0
          fi
          case "${args[1]}" in
            -v|--verbose|show|get-url)
              return 0
              ;;
            *)
              VALIDATE_ERR="git remote subcommand '${args[1]}' is not allowed on the read-only queue; use .dev-executor/requests/ instead."
              return 1
              ;;
          esac
          ;;
        tag)
          if (( argc == 1 )); then
            return 0
          fi
          local i arg has_list=0
          for (( i = 1; i < argc; i++ )); do
            arg="${args[$i]}"
            case "$arg" in
              -l|--list)
                has_list=1
                ;;
              -n|-n*|--sort=*|--format=*|--contains=*|--no-contains=*|--points-at=*|--merged|--no-merged|--no-color|--color|--color=*)
                ;;
              -*)
                VALIDATE_ERR="git tag flag '$arg' is not allowed on the read-only queue; use .dev-executor/requests/ instead."
                return 1
                ;;
              *)
                if (( has_list == 0 )); then
                  VALIDATE_ERR="git tag positional argument '$arg' requires -l/--list on the read-only queue; use .dev-executor/requests/ instead."
                  return 1
                fi
                ;;
            esac
          done
          return 0
          ;;
        stash)
          if (( argc >= 2 )) && [[ "${args[1]}" == "list" || "${args[1]}" == "show" ]]; then
            return 0
          fi
          VALIDATE_ERR="Only 'git stash list' and 'git stash show' are allowed on the read-only queue; use .dev-executor/requests/ instead."
          return 1
          ;;
        *)
          VALIDATE_ERR="git subcommand '$git_sub' is not allowed on the read-only queue; submit it to .dev-executor/requests/ instead."
          return 1
          ;;
      esac
      ;;
    gh)
      if ! command -v gh >/dev/null 2>&1; then
        VALIDATE_ERR="Executable 'gh' not found in host PATH."
        return 1
      fi
      if (( argc < 1 )); then
        VALIDATE_ERR="gh requires a subcommand."
        return 1
      fi
      local gh_sub="${args[0]}"
      local gh_act=""
      if (( argc >= 2 )); then
        gh_act="${args[1]}"
      fi
      case "$gh_sub" in
        status|search)
          return 0
          ;;
        auth)
          if [[ "$gh_act" == "status" ]]; then
            return 0
          fi
          ;;
        run|release|workflow)
          if [[ "$gh_act" == "list" || "$gh_act" == "view" || ("$gh_sub" == "run" && "$gh_act" == "cancel") ]]; then
            return 0
          fi
          ;;
        pr)
          if [[ "$gh_act" == "list" || "$gh_act" == "view" || "$gh_act" == "checks" || "$gh_act" == "diff" || "$gh_act" == "status" ]]; then
            return 0
          fi
          ;;
        issue)
          if [[ "$gh_act" == "list" || "$gh_act" == "view" || "$gh_act" == "status" ]]; then
            return 0
          fi
          ;;
        repo)
          if [[ "$gh_act" == "list" || "$gh_act" == "view" ]]; then
            return 0
          fi
          ;;
        api)
          local i arg next_arg
          for (( i = 1; i < argc; i++ )); do
            arg="${args[$i]}"
            case "$arg" in
              -X|--method)
                next_arg=""
                if (( i + 1 < argc )); then
                  next_arg="${args[$((i + 1))]}"
                fi
                if [[ "$next_arg" != "GET" && "$next_arg" != "get" ]]; then
                  VALIDATE_ERR="Non-GET 'gh api' method '$next_arg' is not allowed on the read-only queue; use .dev-executor/requests/ instead."
                  return 1
                fi
                ;;
              -X*|--method=*)
                if [[ "$arg" != "-XGET" && "$arg" != "-Xget" && "$arg" != "--method=GET" && "$arg" != "--method=get" ]]; then
                  VALIDATE_ERR="Non-GET 'gh api' flag '$arg' is not allowed on the read-only queue; use .dev-executor/requests/ instead."
                  return 1
                fi
                ;;
              -f|-f*|-F|-F*|--field|--field=*|--raw-field|--raw-field=*|--input|--input=*)
                VALIDATE_ERR="Mutating 'gh api' flag '$arg' is not allowed on the read-only queue; use .dev-executor/requests/ instead."
                return 1
                ;;
            esac
          done
          return 0
          ;;
      esac
      VALIDATE_ERR="gh subcommand '$gh_sub${gh_act:+ $gh_act}' is not allowed on the read-only queue; submit it to .dev-executor/requests/ instead."
      return 1
      ;;
    npm)
      if ! command -v npm >/dev/null 2>&1; then
        VALIDATE_ERR="Executable 'npm' not found in host PATH."
        return 1
      fi
      if (( argc == 2 )) && [[ "${args[0]}" == "run" && "${args[1]}" == "check" ]]; then
        return 0
      fi
      VALIDATE_ERR="Only 'npm run check' is allowed on the read-only queue; submit other npm commands to .dev-executor/requests/ instead."
      return 1
      ;;
    *)
      VALIDATE_ERR="Executable '$bin' is not allowed on the read-only queue (allowed: df, du, ls, stat, file, wc, head, tail, grep, rg, ps, pgrep, lsof, uptime, uname, sw_vers, mount, smbutil, ffprobe, npm run check, read-only git, read-only gh). Submit builds/writes to .dev-executor/requests/ or releases to .dev-executor/releases/<id>.toml."
      return 1
      ;;
  esac
}

process_release_toml_file() {
  local toml_path="$1"
  local fallback_id="$2"

  # Ensure subshell exit never invokes parent cleanup trap
  trap - INT TERM EXIT

  local req_id
  req_id="$(sanitize_id "$fallback_id")"

  if [[ "$ALLOW_RELEASE" -ne 1 ]]; then
    rm -f "$toml_path"
    write_error_response "$req_id" "release ($fallback_id.toml)" "Releases are disabled. Restart with ./scripts/dev-executor.sh -a to allow .dev-executor/releases/*.toml." "releases"
    return 0
  fi

  if [[ ! -f "$CI_HELPER" ]] || ! command -v python3 >/dev/null 2>&1; then
    rm -f "$toml_path"
    write_error_response "$req_id" "release ($fallback_id.toml)" "python3 and scripts/dev-executor-ci.py are required to process .dev-executor/releases/*.toml." "releases"
    return 0
  fi

  local parse_json=""
  if ! parse_json="$(python3 "$CI_HELPER" parse-release-toml --file "$toml_path" 2>/dev/null)"; then
    local err_id err_msg
    err_id="$(python3 -c 'import json,sys
try: print(json.loads(sys.argv[1]).get("req_id",""))
except Exception: print("")' "$parse_json" 2>/dev/null || true)"
    err_msg="$(python3 -c 'import json,sys
try: print(json.loads(sys.argv[1]).get("error","Invalid release TOML."))
except Exception: print("Invalid release TOML.")' "$parse_json" 2>/dev/null || true)"
    [[ -n "$err_id" ]] && req_id="$(sanitize_id "$err_id")"
    rm -f "$toml_path"
    write_error_response "$req_id" "release ($fallback_id.toml)" "${err_msg:-Invalid release TOML.}" "releases"
    return 0
  fi

  local parsed_id rel_summary
  parsed_id="$(python3 -c 'import json,sys; print(json.loads(sys.argv[1]).get("release",{}).get("req_id",""))' "$parse_json")"
  rel_summary="$(python3 -c 'import json,sys; print(json.loads(sys.argv[1]).get("release",{}).get("summary",""))' "$parse_json")"
  [[ -n "$parsed_id" ]] && req_id="$(sanitize_id "$parsed_id")"

  local rel_args=()
  while IFS= read -r -d '' token; do
    rel_args+=("$token")
  done < <(python3 "$CI_HELPER" release-argv --file "$toml_path")
  rm -f "$toml_path"

  if [[ -f "$ROOT_DIR/scripts/release.sh" && ! -x "$ROOT_DIR/scripts/release.sh" ]]; then
    chmod +x "$ROOT_DIR/scripts/release.sh" 2>/dev/null || true
  fi
  local argv=()
  if [[ -x "$ROOT_DIR/scripts/release.sh" ]]; then
    argv=("$ROOT_DIR/scripts/release.sh" "${rel_args[@]}")
  else
    argv=(bash "$ROOT_DIR/scripts/release.sh" "${rel_args[@]}")
  fi

  local started_at
  started_at="$(date '+%Y-%m-%d %H:%M:%S')"
  write_state_files "$req_id" "running id=$req_id" "releases"

  local per_log="$RESPONSES_DIR/${req_id}.log"

  echo ""
  echo "============================================================"
  echo "[$started_at] [release:$req_id] ${rel_summary:-local_only}"
  echo "  $ ${argv[*]}"
  echo "============================================================"

  if [[ "$DRY_RUN" -eq 1 ]]; then
    {
      echo "REQUEST_ID=$req_id"
      echo "QUEUE=releases"
      echo "RELEASE_SUMMARY=$rel_summary"
      echo "COMMAND=${argv[*]}"
      echo "CWD=$ROOT_DIR"
      echo "STARTED_AT=$started_at"
      echo "FINISHED_AT=$started_at"
      echo "--- OUTPUT ---"
      echo "[dry-run] Would execute: ${argv[*]}"
      echo "--- END ---"
      echo "EXIT_CODE=0"
    } > "$per_log"
    cp "$per_log" "$RESPONSE_FILE"
    write_state_files "$req_id" "done id=$req_id exit=0" "releases"
    return 0
  fi

  local tmp_out="$RESPONSES_DIR/${req_id}.tmp"
  {
    echo "REQUEST_ID=$req_id"
    echo "QUEUE=releases"
    echo "RELEASE_SUMMARY=$rel_summary"
    echo "COMMAND=${argv[*]}"
    echo "CWD=$ROOT_DIR"
    echo "STARTED_AT=$started_at"
    echo "--- OUTPUT ---"
  } > "$tmp_out"

  local status=0
  set +e
  (
    cd "$ROOT_DIR"
    "${argv[@]}"
  ) 2>&1 | tee -a "$tmp_out"
  status=${PIPESTATUS[0]}
  set -e

  local finished_at
  finished_at="$(date '+%Y-%m-%d %H:%M:%S')"
  {
    echo "--- END ---"
    echo "FINISHED_AT=$finished_at"
    echo "EXIT_CODE=$status"
  } >> "$tmp_out"

  mv "$tmp_out" "$per_log"
  cp "$per_log" "$RESPONSE_FILE"
  write_state_files "$req_id" "done id=$req_id exit=$status" "releases"
  echo "[$finished_at] [release:$req_id] Finished with exit code $status."
}

process_request_file() {
  local req_path="$1"
  local fallback_id="$2"
  local queue_mode="$3"

  # Ensure subshell exit never invokes parent cleanup trap
  trap - INT TERM EXIT

  local raw_content=""
  if [[ -f "$req_path" ]]; then
    raw_content="$(cat "$req_path")"
  fi
  rm -f "$req_path"

  local req_id=""
  local req_cwd=""
  local req_cmd=""
  local req_model=""
  local req_auto_restart=0
  local req_pre_build_ui=0

  while IFS= read -r line || [[ -n "$line" ]]; do
    local trimmed
    trimmed="$(trim "$line")"
    [[ -z "$trimmed" || "$trimmed" == \#* ]] && continue
    case "$trimmed" in
      ID=*)
        req_id="$(trim "${trimmed#ID=}")"
        ;;
      MODEL=*)
        req_model="$(trim "${trimmed#MODEL=}")"
        ;;
      CWD=*)
        req_cwd="$(trim "${trimmed#CWD=}")"
        ;;
      CMD=*)
        req_cmd="$(trim "${trimmed#CMD=}")"
        ;;
      AUTO_RESTART=*)
        local ar_val
        ar_val="$(trim "${trimmed#AUTO_RESTART=}")"
        if [[ "$ar_val" == "1" || "$ar_val" == "true" || "$ar_val" == "yes" ]]; then
          req_auto_restart=1
        fi
        ;;
      PRE_BUILD_UI=*)
        local pb_val
        pb_val="$(trim "${trimmed#PRE_BUILD_UI=}")"
        if [[ "$pb_val" == "1" || "$pb_val" == "true" || "$pb_val" == "yes" ]]; then
          req_pre_build_ui=1
        fi
        ;;
      *)
        if [[ -z "$req_cmd" ]]; then
          req_cmd="$trimmed"
        fi
        ;;
    esac
  done <<< "$raw_content"

  if [[ -z "$req_id" ]]; then
    if [[ -n "$fallback_id" ]]; then
      req_id="$fallback_id"
    else
      req_id="req-$(date '+%Y%m%d%H%M%S')"
    fi
  fi
  req_id="$(sanitize_id "$req_id")"

  if [[ -z "$req_cmd" ]]; then
    write_error_response "$req_id" "" "Empty request." "$queue_mode"
    return 0
  fi

  # Block shell metacharacters / command chaining / redirections
  if [[ "$req_cmd" == *";"* || "$req_cmd" == *"|"* || "$req_cmd" == *"&"* || \
        "$req_cmd" == *'`'* || "$req_cmd" == *'$('* || "$req_cmd" == *">"* || \
        "$req_cmd" == *"<"* ]]; then
    write_error_response "$req_id" "$req_cmd" "Shell metacharacters (;, |, &, \`, \$(, >, <) are not allowed." "$queue_mode"
    return 0
  fi

  # Parse argv safely without eval or sh -c
  local argv=()
  if command -v python3 >/dev/null 2>&1; then
    while IFS= read -r -d '' token; do
      argv+=("$token")
    done < <(python3 -c 'import shlex, sys
try:
    parts = shlex.split(sys.argv[1])
except ValueError as e:
    sys.stderr.write(str(e))
    sys.exit(2)
for p in parts:
    sys.stdout.write(p + "\0")' "$req_cmd") || {
      write_error_response "$req_id" "$req_cmd" "Failed to parse command quotes." "$queue_mode"
      return 0
    }
  else
    read -r -a argv <<< "$req_cmd"
  fi

  if [[ "${#argv[@]}" -eq 0 ]]; then
    write_error_response "$req_id" "$req_cmd" "No executable found in request." "$queue_mode"
    return 0
  fi

  local override_guard=0
  if [[ "${argv[0]}" == "@override" ]]; then
    if [[ "${#argv[@]}" -lt 2 ]]; then
      write_error_response "$req_id" "$req_cmd" "'@override' requires a command (e.g. '@override npm run build')." "$queue_mode"
      return 0
    fi
    override_guard=1
    argv=("${argv[@]:1}")
  fi

  local bin="${argv[0]}"

  # Enforce release-first workflow unless explicitly bypassed with '@override <cmd>'
  if [[ "$override_guard" -eq 0 ]]; then
    local sub1="${argv[1]:-}"
    local sub2="${argv[2]:-}"
    if [[ "$bin" == "cargo" && "$sub1" == "test" ]]; then
      write_error_response "$req_id" "$req_cmd" "Do not run tests locally; let CI run tests. Submit a TOML release manifest to .dev-executor/releases/<id>.toml to push immediately and let CI run tests while the local build runs concurrently. If the user explicitly allows it or a local test run is genuinely needed, prefix with '@override' (e.g., '@override ${argv[*]}')." "$queue_mode"
      return 0
    elif [[ ("$bin" == "npm" && ("$sub1" == "check" || "$sub1" == "build" || ("$sub1" == "run" && ("$sub2" == "check" || "$sub2" == "build")))) || 
            ("$bin" == "git" && "$sub1" == "push") || 
            ("$bin" == "cargo" && "$sub1" == "build") ]]; then
      write_error_response "$req_id" "$req_cmd" "Submit a TOML release manifest to .dev-executor/releases/<id>.toml instead of running '${argv[*]}' separately — release.sh handles all of these at once, pushing changes immediately and running the local build concurrently with CI. If the user specifically allows it or a separate run/push is genuinely needed, prefix with '@override' (e.g., '@override ${argv[*]}')." "$queue_mode"
      return 0
    fi
  fi

  if [[ "$queue_mode" == "background" && "$bin" == "stop" ]]; then
    local ts
    ts="$(date '+%Y-%m-%d %H:%M:%S')"
    local stop_msg="No running background task found for id '$req_id'."
    if stop_background_task "$req_id"; then
      stop_msg="Stopped background task '$req_id'."
    fi
    {
      echo "REQUEST_ID=$req_id"
      echo "QUEUE=background"
      echo "COMMAND=stop"
      echo "STARTED_AT=$ts"
      echo "FINISHED_AT=$ts"
      echo "--- OUTPUT ---"
      echo "$stop_msg"
      echo "--- END ---"
      echo "EXIT_CODE=0"
    } > "$RESPONSES_DIR/${req_id}.log"
    write_state_files "$req_id" "done id=$req_id exit=0" "background"
    echo "[$ts] [background:$req_id] $stop_msg"
    return 0
  fi

  if [[ "$queue_mode" == "readonly" ]]; then
    if ! validate_readonly_argv "${argv[@]}"; then
      write_error_response "$req_id" "$req_cmd" "$VALIDATE_ERR" "$queue_mode"
      return 0
    fi
  else
    case "$bin" in
      cargo|gh|npm|ffmpeg)
        if ! command -v "$bin" >/dev/null 2>&1; then
          write_error_response "$req_id" "$req_cmd" "Executable '$bin' not found in host PATH." "$queue_mode"
          return 0
        fi
        ;;
      df|du|ls|stat|file|wc|head|tail|grep|rg|ps|pgrep|lsof|uptime|uname|sw_vers|mount|smbutil|ffprobe)
        if ! validate_readonly_argv "${argv[@]}"; then
          write_error_response "$req_id" "$req_cmd" "$VALIDATE_ERR" "$queue_mode"
          return 0
        fi
        ;;
      git)
        if ! command -v git >/dev/null 2>&1; then
          write_error_response "$req_id" "$req_cmd" "Executable 'git' not found in host PATH." "$queue_mode"
          return 0
        fi
        if [[ "${#argv[@]}" -lt 2 ]]; then
          write_error_response "$req_id" "$req_cmd" "git requires a subcommand." "$queue_mode"
          return 0
        fi
        local git_sub="${argv[1]}"
        case "$git_sub" in
          status|log|diff|show|branch|rev-parse|describe|remote|ls-files|shortlog|blame|cat-file|ls-tree|rev-list|merge-base|fetch|add|commit|pull|push|tag|stash|merge|rebase|cherry-pick|restore|switch|checkout)
            ;;
          *)
            write_error_response "$req_id" "$req_cmd" "git subcommand '$git_sub' is not on the safe allowlist." "$queue_mode"
            return 0
            ;;
        esac
        # Block destructive git flags
        local arg
        for arg in "${argv[@]:2}"; do
          if [[ "$git_sub" == "push" ]]; then
            case "$arg" in
              -f|--force|--force-with-lease|--force-if-includes|--delete|--mirror|--prune|:*)
                write_error_response "$req_id" "$req_cmd" "Destructive git push flag '$arg' is not allowed." "$queue_mode"
                return 0
                ;;
            esac
          elif [[ "$git_sub" == "tag" ]]; then
            case "$arg" in
              -d|--delete)
                write_error_response "$req_id" "$req_cmd" "Deleting tags with '$arg' is not allowed." "$queue_mode"
                return 0
                ;;
            esac
          elif [[ "$git_sub" == "branch" ]]; then
            case "$arg" in
              -D)
                write_error_response "$req_id" "$req_cmd" "Force-deleting branches with '-D' is not allowed." "$queue_mode"
                return 0
                ;;
            esac
          fi
        done
        if [[ "$git_sub" == "commit" && -n "$req_model" ]]; then
          local has_coauthor=0
          for arg in "${argv[@]:2}"; do
            if [[ "$arg" == *"Co-authored-by:"* ]]; then
              has_coauthor=1
              break
            fi
          done
          if [[ "$has_coauthor" -eq 0 ]]; then
            local trailer_val
            if [[ "$req_model" == *"<"*">"* ]]; then
              trailer_val="$req_model"
            else
              local model_slug
              model_slug="$(printf '%s' "$req_model" | tr '[:upper:]' '[:lower:]' | sed 's/[^a-z0-9]/-/g; s/-\+/-/g; s/^-//; s/-$//')"
              [[ -z "$model_slug" ]] && model_slug="agent"
              trailer_val="${req_model} <${model_slug}@users.noreply.github.com>"
            fi
            argv+=(-m "Co-authored-by: ${trailer_val}")
          fi
        fi
        ;;
      dev-app)
        if [[ "$queue_mode" == "background" ]]; then
          write_error_response "$req_id" "$req_cmd" "'dev-app' must be submitted to the sequential queue (.dev-executor/requests/), not the background queue." "$queue_mode"
          return 0
        fi
        if [[ -f "$ROOT_DIR/scripts/dev-app.sh" && ! -x "$ROOT_DIR/scripts/dev-app.sh" ]]; then
          chmod +x "$ROOT_DIR/scripts/dev-app.sh" 2>/dev/null || true
        fi
        if [[ -x "$ROOT_DIR/scripts/dev-app.sh" ]]; then
          argv=("$ROOT_DIR/scripts/dev-app.sh" "${argv[@]:1}")
        else
          argv=(bash "$ROOT_DIR/scripts/dev-app.sh" "${argv[@]:1}")
        fi
        req_cwd="."
        ;;
      release|push-release)
        write_error_response "$req_id" "$req_cmd" "'$bin' is no longer accepted in .dev-executor/requests/. Submit a TOML release manifest to .dev-executor/releases/<id>.toml instead (see task_mode.md)." "$queue_mode"
        return 0
        ;;
      *)
        local allowed_list="cargo, npm, gh, git, ffmpeg, dev-app, read-only diagnostics (df/du/ls/stat/file/wc/head/tail/grep/rg/ps/pgrep/lsof/uptime/uname/sw_vers/mount/smbutil/ffprobe)"
        write_error_response "$req_id" "$req_cmd" "Executable '$bin' is not on the allowlist (allowed: $allowed_list). For releases, submit a TOML manifest to .dev-executor/releases/<id>.toml." "$queue_mode"
        return 0
        ;;
    esac
  fi

  if [[ -z "$req_cwd" ]]; then
    if [[ "$bin" == "cargo" ]]; then
      req_cwd="src-tauri"
    else
      req_cwd="."
    fi
  fi

  local resolved_cwd=""
  if ! resolved_cwd="$(resolve_cwd "$req_cwd")"; then
    write_error_response "$req_id" "$req_cmd" "Invalid CWD '$req_cwd' (must be an existing directory inside repo root)." "$queue_mode"
    return 0
  fi

  local started_at
  started_at="$(date '+%Y-%m-%d %H:%M:%S')"
  write_state_files "$req_id" "running id=$req_id" "$queue_mode"

  # Automatically coalesce any duplicate queued sequential requests with the exact same (CWD, CMD)
  # so multiple agents queueing identical checks/tests/builds don't run redundantly.
  local coalesced_ids=()
  if [[ "$queue_mode" == "sequential" ]]; then
    local norm_cmd cand_file cand_base cand_raw cand_id cand_cwd cand_cmd cand_line cand_trimmed cand_bin cand_resolved_cwd cand_norm_cmd
    norm_cmd="$(printf '%s' "$req_cmd" | tr -s '[:space:]' ' ' | sed 's/^ //; s/ $//')"
    while IFS= read -r cand_file; do
      [[ -n "$cand_file" && -f "$cand_file" ]] || continue
      cand_base="$(basename "$cand_file" .req)"
      cand_raw="$(cat "$cand_file" 2>/dev/null || true)"
      cand_id=""
      cand_cwd=""
      cand_cmd=""
      while IFS= read -r cand_line || [[ -n "$cand_line" ]]; do
        cand_trimmed="$(trim "$cand_line")"
        [[ -z "$cand_trimmed" || "$cand_trimmed" == \#* ]] && continue
        case "$cand_trimmed" in
          ID=*) cand_id="$(trim "${cand_trimmed#ID=}")" ;;
          MODEL=*) ;;
          CWD=*) cand_cwd="$(trim "${cand_trimmed#CWD=}")" ;;
          CMD=*) cand_cmd="$(trim "${cand_trimmed#CMD=}")" ;;
          AUTO_RESTART=*|PRE_BUILD_UI=*) ;;
          *) [[ -z "$cand_cmd" ]] && cand_cmd="$cand_trimmed" ;;
        esac
      done <<< "$cand_raw"
      [[ -z "$cand_cmd" ]] && continue
      cand_norm_cmd="$(printf '%s' "$cand_cmd" | tr -s '[:space:]' ' ' | sed 's/^ //; s/ $//')"
      [[ "$cand_norm_cmd" != "$norm_cmd" ]] && continue
      if [[ -z "$cand_cwd" ]]; then
        local cand_stripped="${cand_norm_cmd#@override }"
        cand_bin="${cand_stripped%% *}"
        if [[ "$cand_bin" == "cargo" ]]; then cand_cwd="src-tauri"; else cand_cwd="."; fi
      fi
      cand_resolved_cwd="$(resolve_cwd "$cand_cwd" 2>/dev/null || true)"
      [[ "$cand_resolved_cwd" != "$resolved_cwd" ]] && continue
      [[ -z "$cand_id" ]] && cand_id="$cand_base"
      cand_id="$(sanitize_id "$cand_id")"
      if rm -f "$cand_file" 2>/dev/null; then
        coalesced_ids+=("$cand_id")
        printf 'running id=%s coalesced_into=%s\n' "$cand_id" "$req_id" > "$RESPONSES_DIR/${cand_id}.state"
      fi
    done < <(ls -1tr "$REQUESTS_DIR"/*.req 2>/dev/null || true)
  fi

  local per_log="$RESPONSES_DIR/${req_id}.log"

  if [[ "$queue_mode" == "sequential" ]]; then
    echo ""
    echo "============================================================"
    echo "[$started_at] [seq:$req_id] ($req_cwd) $ ${argv[*]}"
    if (( ${#coalesced_ids[@]} > 0 )); then
      echo "  ↳ Coalesced ${#coalesced_ids[@]} duplicate queued request(s): ${coalesced_ids[*]}"
    fi
    echo "============================================================"
  elif [[ "$queue_mode" == "background" ]]; then
    echo "[$started_at] [background:$req_id] ($req_cwd) $ ${argv[*]}"
  else
    echo "[$started_at] [readonly:$req_id] ($req_cwd) $ ${argv[*]}"
  fi

  if [[ "$DRY_RUN" -eq 1 ]]; then
    {
      echo "REQUEST_ID=$req_id"
      echo "QUEUE=$queue_mode"
      echo "COMMAND=${argv[*]}"
      echo "CWD=$resolved_cwd"
      echo "STARTED_AT=$started_at"
      echo "FINISHED_AT=$started_at"
      echo "--- OUTPUT ---"
      echo "[dry-run] Would execute: ${argv[*]}"
      echo "--- END ---"
      echo "EXIT_CODE=0"
    } > "$per_log"
    if [[ "$queue_mode" == "sequential" ]]; then
      cp "$per_log" "$RESPONSE_FILE"
      local cid
      for cid in "${coalesced_ids[@]+"${coalesced_ids[@]}"}"; do
        [[ -n "$cid" ]] || continue
        cp "$per_log" "$RESPONSES_DIR/${cid}.log"
        printf 'done id=%s exit=0 coalesced_into=%s\n' "$cid" "$req_id" > "$RESPONSES_DIR/${cid}.state"
      done
    fi
    write_state_files "$req_id" "done id=$req_id exit=0" "$queue_mode"
    return 0
  fi

  if [[ "$queue_mode" == "background" ]]; then
    # Auto-replace any previous background task with the same ID
    stop_background_task "$req_id" || true
    {
      echo "REQUEST_ID=$req_id"
      echo "QUEUE=background"
      echo "COMMAND=${argv[*]}"
      echo "CWD=$resolved_cwd"
      echo "AUTO_RESTART=$req_auto_restart"
      echo "STARTED_AT=$started_at"
      echo "--- OUTPUT ---"
    } > "$per_log"

    local status=0
    while true; do
      if [[ "$req_pre_build_ui" -eq 1 ]]; then
        local build_ts
        build_ts="$(date '+%Y-%m-%d %H:%M:%S')"
        echo "[$build_ts] [background:$req_id] Running npm run build before launch…" >> "$per_log"
        set +e
        (cd "$ROOT_DIR" && npm run build) >> "$per_log" 2>&1
        local build_status=$?
        set -e
        if [[ "$build_status" -ne 0 ]]; then
          status=$build_status
          break
        fi
      fi
      local child_pid=""
      set +e
      (
        cd "$resolved_cwd"
        exec "${argv[@]}"
      ) >> "$per_log" 2>&1 &
      child_pid=$!
      echo "$child_pid" > "$BG_PIDS_DIR/${req_id}.pid"
      write_state_files "$req_id" "running id=$req_id pid=$child_pid" "background"
      wait "$child_pid"
      status=$?
      set -e

      # If stopped or replaced by a newer task with the same ID, stop immediately
      if [[ ! -f "$BG_PIDS_DIR/${req_id}.pid" || "$(cat "$BG_PIDS_DIR/${req_id}.pid" 2>/dev/null || true)" != "$child_pid" ]]; then
        return 0
      fi

      # Auto-restart cleanly exited apps when AUTO_RESTART=1 (do not spin on build/crash errors)
      if [[ "$req_auto_restart" -eq 1 && "$status" -eq 0 ]]; then
        local restart_at
        restart_at="$(date '+%Y-%m-%d %H:%M:%S')"
        echo "[$restart_at] [background:$req_id] Window closed (exit 0) — auto-restarting in 1s…" | tee -a "$per_log"
        sleep 1
        if [[ ! -f "$BG_PIDS_DIR/${req_id}.pid" || "$(cat "$BG_PIDS_DIR/${req_id}.pid" 2>/dev/null || true)" != "$child_pid" ]]; then
          return 0
        fi
        continue
      fi
      break
    done

    local finished_at
    finished_at="$(date '+%Y-%m-%d %H:%M:%S')"
    if [[ -f "$BG_PIDS_DIR/${req_id}.pid" && "$(cat "$BG_PIDS_DIR/${req_id}.pid" 2>/dev/null || true)" == "$child_pid" ]]; then
      rm -f "$BG_PIDS_DIR/${req_id}.pid"
      {
        echo "--- END ---"
        echo "FINISHED_AT=$finished_at"
        echo "EXIT_CODE=$status"
      } >> "$per_log"
      write_state_files "$req_id" "done id=$req_id exit=$status" "background"
    fi
    echo "[$finished_at] [background:$req_id] Exited with code $status."
    return 0
  fi

  local tmp_out="$RESPONSES_DIR/${req_id}.tmp"
  {
    echo "REQUEST_ID=$req_id"
    echo "QUEUE=$queue_mode"
    echo "COMMAND=${argv[*]}"
    echo "CWD=$resolved_cwd"
    echo "STARTED_AT=$started_at"
    echo "--- OUTPUT ---"
  } > "$tmp_out"

  local status=0
  set +e
  if [[ "$queue_mode" == "sequential" ]]; then
    (
      cd "$resolved_cwd"
      "${argv[@]}"
    ) 2>&1 | tee -a "$tmp_out"
    status=${PIPESTATUS[0]}
  else
    # Keep concurrent read-only output out of stdout so it doesn't interleave with sequential builds
    (
      cd "$resolved_cwd"
      "${argv[@]}"
    ) >> "$tmp_out" 2>&1
    status=$?
  fi
  set -e

  local finished_at
  finished_at="$(date '+%Y-%m-%d %H:%M:%S')"
  {
    echo "--- END ---"
    echo "FINISHED_AT=$finished_at"
    echo "EXIT_CODE=$status"
  } >> "$tmp_out"

  mv "$tmp_out" "$per_log"
  if [[ "$queue_mode" == "sequential" ]]; then
    cp "$per_log" "$RESPONSE_FILE"
    local cid
    for cid in "${coalesced_ids[@]+"${coalesced_ids[@]}"}"; do
      [[ -n "$cid" ]] || continue
      cp "$per_log" "$RESPONSES_DIR/${cid}.log"
      printf 'done id=%s exit=%s coalesced_into=%s\n' "$cid" "$status" "$req_id" > "$RESPONSES_DIR/${cid}.state"
    done
  fi
  write_state_files "$req_id" "done id=$req_id exit=$status" "$queue_mode"
  echo "[$finished_at] [$queue_mode:$req_id] Finished with exit code $status."
}

maybe_poll_ci() {
  local force="${1:-0}"
  if [[ "$ALLOW_RELEASE" -ne 1 || "$CI_WATCH_ENABLED" -ne 1 || "$DRY_RUN" -ne 0 ]]; then
    return 0
  fi
  [[ -f "$CI_HELPER" ]] || return 0
  command -v python3 >/dev/null 2>&1 || return 0

  if [[ -n "$CI_POLL_PID" ]]; then
    if kill -0 "$CI_POLL_PID" 2>/dev/null; then
      return 0
    fi
    wait "$CI_POLL_PID" 2>/dev/null || true
    CI_POLL_PID=""
  fi

  local now interval
  now="$(date '+%s')"
  interval="$CI_POLL_INTERVAL_IDLE"
  if [[ -f "$CI_STATUS_FILE" ]] && grep -q '"status": "running"' "$CI_STATUS_FILE" 2>/dev/null; then
    interval="$CI_POLL_INTERVAL_ACTIVE"
  elif compgen -G "$RELEASES_DIR/*.toml" >/dev/null 2>&1; then
    interval="$CI_POLL_INTERVAL_ACTIVE"
  fi

  if [[ "$force" -eq 1 ]] || (( now - LAST_CI_POLL_EPOCH >= interval )); then
    LAST_CI_POLL_EPOCH="$now"
    python3 "$CI_HELPER" poll --state-dir "$STATE_DIR" --repo-root "$ROOT_DIR" --claim-ttl "$CI_FIX_CLAIM_TTL_SEC" >/dev/null 2>&1 &
    CI_POLL_PID=$!
  fi
}

write_ci_fix_assigned_response() {
  local req_id="$1"
  local rel_summary="$2"
  local run_id="$3"
  local tag="$4"
  local url="$5"
  local ttl_min="$6"
  local failure_summary="$7"
  local ts
  ts="$(date '+%Y-%m-%d %H:%M:%S')"
  local per_log="$RESPONSES_DIR/${req_id}.log"
  {
    echo "REQUEST_ID=$req_id"
    echo "QUEUE=releases"
    echo "RELEASE_SUMMARY=$rel_summary"
    echo "CI_FIX_ASSIGNED=1"
    echo "FAILED_RUN_ID=$run_id"
    echo "FAILED_TAG=$tag"
    echo "FAILED_URL=$url"
    echo "CLAIM_TTL_MINUTES=$ttl_min"
    echo "STARTED_AT=$ts"
    echo "FINISHED_AT=$ts"
    echo "--- OUTPUT ---"
    echo "CI_FIX_ASSIGNED: Remote GitHub Actions CI failed on ${tag:-latest release} (run ${run_id})."
    [[ -n "$url" ]] && echo "Run URL: $url"
    echo ""
    echo "You have been assigned the exclusive ${ttl_min}-minute CI fix claim (claimed_by=${req_id})."
    echo "Other agents will NOT be notified of this failure while you work on it."
    echo ""
    echo "Next steps:"
    echo "  1. Check whether your current changes already fix the failure below."
    echo "  2. If not, fix the CI failure even if it was not caused by your changes (you are the active fixer)."
    [[ -n "$run_id" ]] && echo "     (For full logs, run: gh run view ${run_id} --log-failed via .dev-executor/readonly/)"
    echo "  3. Resubmit a new release manifest to .dev-executor/releases/<id>.toml with fix_ci = true"
    echo "     (auto-expedited: cancels any active local build & remote CI and runs isolated):"
    echo "       id = \"${req_id}-fix\""
    echo "       model = \"<your model>\""
    echo "       summary = \"<summary including CI fix>\""
    echo "       fix_ci = true"
    echo "       files = [\"<your files>\"]"
    if [[ -n "$failure_summary" ]]; then
      echo ""
      echo "$failure_summary"
    fi
    echo "--- END ---"
    echo "EXIT_CODE=75"
  } > "$per_log"
  cp "$per_log" "$RESPONSE_FILE"
  write_state_files "$req_id" "done id=$req_id exit=75 ci_fix_assigned=1" "releases"
  echo "[$ts] [release:$req_id] Assigned exclusive ${ttl_min}m CI fix claim for ${tag:-latest} (run ${run_id})."
}

reap_workers() {
  local reaped=0
  if [[ -n "$CI_POLL_PID" ]]; then
    if ! kill -0 "$CI_POLL_PID" 2>/dev/null; then
      wait "$CI_POLL_PID" 2>/dev/null || true
      CI_POLL_PID=""
    fi
  fi
  if [[ -n "$SEQ_PID" ]]; then
    if ! kill -0 "$SEQ_PID" 2>/dev/null; then
      wait "$SEQ_PID" 2>/dev/null || true
      SEQ_PID=""
      reaped=1
      if [[ "$SEQ_WAS_RELEASE" -eq 1 ]]; then
        SEQ_WAS_RELEASE=0
        maybe_poll_ci 1
      fi
    fi
  fi

  if (( ${#RO_PIDS[@]} > 0 )); then
    local next_ro_pids=()
    local pid
    for pid in "${RO_PIDS[@]}"; do
      if kill -0 "$pid" 2>/dev/null; then
        next_ro_pids+=("$pid")
      else
        wait "$pid" 2>/dev/null || true
        reaped=1
      fi
    done
    if (( ${#next_ro_pids[@]} > 0 )); then
      RO_PIDS=("${next_ro_pids[@]}")
    else
      RO_PIDS=()
    fi
  fi

  if (( ${#BG_PIDS[@]} > 0 )); then
    local next_bg_pids=()
    local pid
    for pid in "${BG_PIDS[@]}"; do
      if kill -0 "$pid" 2>/dev/null; then
        next_bg_pids+=("$pid")
      else
        wait "$pid" 2>/dev/null || true
        reaped=1
      fi
    done
    if (( ${#next_bg_pids[@]} > 0 )); then
      BG_PIDS=("${next_bg_pids[@]}")
    else
      BG_PIDS=()
    fi
  fi

  if (( reaped == 1 )); then
    prune_old_responses
  fi
}

cleanup() {
  if [[ -n "$CI_POLL_PID" ]] && kill -0 "$CI_POLL_PID" 2>/dev/null; then
    kill "$CI_POLL_PID" 2>/dev/null || true
  fi
  if [[ -n "$SEQ_PID" ]] && kill -0 "$SEQ_PID" 2>/dev/null; then
    kill "$SEQ_PID" 2>/dev/null || true
  fi
  if (( ${#RO_PIDS[@]} > 0 )); then
    local pid
    for pid in "${RO_PIDS[@]}"; do
      if kill -0 "$pid" 2>/dev/null; then
        kill "$pid" 2>/dev/null || true
      fi
    done
  fi
  local pf bg_id
  for pf in "$BG_PIDS_DIR"/*.pid; do
    [[ -f "$pf" ]] || continue
    bg_id="$(basename "$pf" .pid)"
    stop_background_task "$bg_id" || true
  done
  if (( ${#BG_PIDS[@]} > 0 )); then
    local pid
    for pid in "${BG_PIDS[@]}"; do
      if kill -0 "$pid" 2>/dev/null; then
        kill "$pid" 2>/dev/null || true
      fi
    done
  fi
  rm -f "$INFLIGHT_DIR"/* "$BG_PIDS_DIR"/* 2>/dev/null || true
  rm -f "$PID_FILE" "$HEARTBEAT_FILE" "$CAPABILITIES_FILE"
  printf 'stopped\n' > "$STATE_FILE"
  echo ""
  echo "Stopped dev-executor."
  exit 0
}
trap cleanup INT TERM EXIT

echo "$$" > "$PID_FILE"
printf 'idle\n' > "$STATE_FILE"
{
  printf 'ALLOW_RELEASE=%s\n' "$ALLOW_RELEASE"
  printf 'RELEASES_TOML_QUEUE=1\n'
  printf 'AUTO_START_APPS=%s\n' "$START_APPS"
  printf 'MULTI_AGENT_QUEUE=1\n'
  printf 'READONLY_CONCURRENT_QUEUE=1\n'
  printf 'READONLY_DIAGNOSTICS=1\n'
  printf 'BACKGROUND_QUEUE=1\n'
  printf 'AUTO_RESTART_SUPPORTED=1\n'
  printf 'REQUEST_COALESCING=1\n'
  printf 'CANCEL_SEQ_SUPPORTED=1\n'
  printf 'OVERRIDE_PREFIX_SUPPORTED=1\n'
  printf 'CI_GATED_RELEASE=%s\n' "$((ALLOW_RELEASE == 1 && CI_WATCH_ENABLED == 1 ? 1 : 0))"
  printf 'CI_FAILURE_HANDOFF=%s\n' "$((ALLOW_RELEASE == 1 && CI_WATCH_ENABLED == 1 ? 1 : 0))"
  printf 'CI_EXPEDITE_PREEMPT=%s\n' "$((ALLOW_RELEASE == 1 && CI_WATCH_ENABLED == 1 ? 1 : 0))"
  printf 'CI_FIX_CLAIM_TTL_SEC=%s\n' "$CI_FIX_CLAIM_TTL_SEC"
  printf 'MAX_READONLY_JOBS=%s\n' "$MAX_READONLY_JOBS"
  printf 'MAX_BG_JOBS=%s\n' "$MAX_BG_JOBS"
} > "$CAPABILITIES_FILE"
date '+%s' > "$HEARTBEAT_FILE"
maybe_poll_ci 1

ALLOWED_DISPLAY="cargo, npm, gh, git, ffmpeg, dev-app, read-only diagnostics"
RELEASES_DISPLAY="disabled (restart with -a to enable)"
[[ "$ALLOW_RELEASE" -eq 1 ]] && RELEASES_DISPLAY="enabled (TOML manifests -> ./scripts/release.sh)"

echo "Media Shack dev-executor started (PID $$)"
echo "  Releases queue   : $RELEASES_DIR/<id>.toml ($RELEASES_DISPLAY)"
echo "  Sequential queue : $REQUESTS_DIR/<id>.req ($ALLOWED_DISPLAY)"
echo "  Read-only queue  : $READONLY_DIR/<id>.req (concurrent, max $MAX_READONLY_JOBS)"
echo "  Background queue : $BG_DIR/<id>.req (long-running, auto-replace by ID, max $MAX_BG_JOBS)"
echo "  Responses dir    : $RESPONSES_DIR/<id>.{state,log}"
echo "  Legacy request   : $REQUEST_FILE"
echo "  Poll interval    : ${POLL_INTERVAL}s"
if [[ "$START_APPS" -eq 1 ]]; then
  if [[ "$(uname -s)" == "Darwin" ]]; then
    echo "  Auto-start apps  : enabled (Media Shack Dev.app + Media Shack GPUI Dev.app via dev-app --all --release --build)"
    cat > "$REQUESTS_DIR/00-startup-all-devapps.req" <<'EOF'
ID=startup-all-devapps
CMD=dev-app --all --release --build
EOF
  else
    echo "  Auto-start apps  : enabled (gpui-release + tauri-release, --release, AUTO_RESTART=1)"
    cat > "$BG_DIR/gpui-release.req" <<'EOF'
ID=gpui-release
CWD=crates/media-shack-gpui
AUTO_RESTART=1
CMD=cargo run --release -p media-shack-gpui
EOF
    cat > "$BG_DIR/tauri-release.req" <<'EOF'
ID=tauri-release
CWD=src-tauri
AUTO_RESTART=1
PRE_BUILD_UI=1
CMD=cargo run --release -p media-shack
EOF
  fi
fi
echo "Press Ctrl+C to stop."

INFLIGHT_SEQ=0
SEQ_REQ_ID=""
CANCEL_SEQ_FILE="$STATE_DIR/cancel-seq"

kill_process_tree() {
  local root_pid="$1"
  local sig="${2:-TERM}"
  [[ -n "$root_pid" ]] || return 0
  if command -v pgrep >/dev/null 2>&1; then
    local child
    while IFS= read -r child; do
      [[ -n "$child" ]] && kill_process_tree "$child" "$sig"
    done < <(pgrep -P "$root_pid" 2>/dev/null || true)
  fi
  kill "-$sig" "$root_pid" 2>/dev/null || true
}

preempt_active_seq_release() {
  local reason="$1"
  local state_flag="$2"
  if [[ -n "$SEQ_PID" ]] && kill -0 "$SEQ_PID" 2>/dev/null; then
    local p_ts
    p_ts="$(date '+%Y-%m-%d %H:%M:%S')"
    echo "[$p_ts] [release:${SEQ_REQ_ID:-active}] Preempting active local release build (${reason}; PID $SEQ_PID)..."
    kill_process_tree "$SEQ_PID" TERM
    sleep 1
    if kill -0 "$SEQ_PID" 2>/dev/null; then
      kill_process_tree "$SEQ_PID" KILL
    fi
    wait "$SEQ_PID" 2>/dev/null || true
    if [[ -n "$SEQ_REQ_ID" ]]; then
      printf 'done id=%s exit=130 %s=1\n' "$SEQ_REQ_ID" "$state_flag" > "$RESPONSES_DIR/${SEQ_REQ_ID}.state"
    fi
    printf 'idle\n' > "$STATE_FILE"
    SEQ_PID=""
    SEQ_REQ_ID=""
    SEQ_WAS_RELEASE=0
  fi
}

while true; do
  date '+%s' > "$HEARTBEAT_FILE"
  reap_workers
  maybe_poll_ci 0
  if [[ -z "$SEQ_PID" ]]; then
    SEQ_REQ_ID=""
  fi

  # 0. Support interrupting the active sequential build/release without stopping dev-executor
  if [[ -e "$CANCEL_SEQ_FILE" ]]; then
    rm -f "$CANCEL_SEQ_FILE" 2>/dev/null || true
    preempt_active_seq_release "cancel-seq requested" "canceled"
  fi

  # 0b. Preemption while a local release build is still running:
  #     (a) An expedited / fix_ci release is queued -> kill active local release build now.
  #     (b) Remote CI for the currently-building tag already finished AND newer release(s) are waiting
  #         -> kill lagging local build so queued releases compact and start fresh CI immediately.
  if [[ -n "$SEQ_PID" && "$SEQ_WAS_RELEASE" -eq 1 && "$ALLOW_RELEASE" -eq 1 && "$CI_WATCH_ENABLED" -eq 1 && "$DRY_RUN" -eq 0 && -f "$CI_HELPER" ]] && command -v python3 >/dev/null 2>&1; then
    if python3 "$CI_HELPER" find-expedite-release --releases-dir "$RELEASES_DIR" >/dev/null 2>&1; then
      preempt_active_seq_release "expedited/fix_ci release queued" "preempted_by_expedite"
    elif preempt_tag="$(python3 "$CI_HELPER" can-preempt-local --state-dir "$STATE_DIR" --releases-dir "$RELEASES_DIR" 2>/dev/null)"; then
      preempt_active_seq_release "remote CI already finished for ${preempt_tag} with newer release queued" "preempted_by_ci_done"
    fi
  fi

  # 1. Dispatch at most ONE sequential or release job at a time:
  #    (a) Legacy .dev-executor/request
  #    (b) Expedited / fix_ci .toml in .dev-executor/releases/
  #    (c) FIFO .req in .dev-executor/requests/ (never blocked by CI-deferred releases)
  #    (d) FIFO .toml in .dev-executor/releases/ (CI-gated when CI_WATCH_ENABLED=1)
  if [[ -z "$SEQ_PID" ]]; then
    if [[ -e "$REQUEST_FILE" ]]; then
      sleep 0.2
      INFLIGHT_SEQ=$((INFLIGHT_SEQ + 1))
      inflight_file="$INFLIGHT_DIR/seq-${INFLIGHT_SEQ}.req"
      if mv "$REQUEST_FILE" "$inflight_file" 2>/dev/null; then
        SEQ_REQ_ID="legacy"
        SEQ_WAS_RELEASE=0
        process_request_file "$inflight_file" "" "sequential" &
        SEQ_PID=$!
      fi
    else
      dispatched_seq=0

      # (b) Prioritize any queued expedite / fix_ci release in RELEASES_DIR
      if [[ "$ALLOW_RELEASE" -eq 1 && "$CI_WATCH_ENABLED" -eq 1 && "$DRY_RUN" -eq 0 && -f "$CI_HELPER" ]] && command -v python3 >/dev/null 2>&1; then
        exp_candidate="$(python3 "$CI_HELPER" find-expedite-release --releases-dir "$RELEASES_DIR" 2>/dev/null || true)"
        if [[ -n "$exp_candidate" && -e "$exp_candidate" ]]; then
          eval_json="$(python3 "$CI_HELPER" evaluate-release --state-dir "$STATE_DIR" --file "$exp_candidate" --claim-ttl "$CI_FIX_CLAIM_TTL_SEC" 2>/dev/null || echo '{"action":"dispatch"}')"
          cand_req_id="$(python3 -c 'import json,sys; print(json.loads(sys.argv[1]).get("req_id",""))' "$eval_json")"
          base_name="$(basename "$exp_candidate" .toml)"
          cand_req_id="$(sanitize_id "${cand_req_id:-$base_name}")"
          canceled_runs="$(python3 "$CI_HELPER" cancel-active --state-dir "$STATE_DIR" --repo-root "$ROOT_DIR" 2>/dev/null || true)"
          if [[ -n "$canceled_runs" ]]; then
            exp_ts="$(date '+%Y-%m-%d %H:%M:%S')"
            echo "[$exp_ts] [release:$cand_req_id] Expedited release canceled in-progress remote CI run(s): ${canceled_runs}"
          fi
          sleep 0.05
          INFLIGHT_SEQ=$((INFLIGHT_SEQ + 1))
          inflight_file="$INFLIGHT_DIR/rel-${INFLIGHT_SEQ}-${base_name}.toml"
          if mv "$exp_candidate" "$inflight_file" 2>/dev/null; then
            SEQ_REQ_ID="$cand_req_id"
            SEQ_WAS_RELEASE=1
            process_release_toml_file "$inflight_file" "$base_name" &
            SEQ_PID=$!
            dispatched_seq=1
          fi
        fi
      fi

      # (c) Dispatch oldest sequential .req in REQUESTS_DIR (non-release commands)
      if (( dispatched_seq == 0 )); then
        next_req="$(ls -1tr "$REQUESTS_DIR"/*.req 2>/dev/null | head -n 1 || true)"
        if [[ -n "$next_req" && -e "$next_req" ]]; then
          sleep 0.05
          base_name="$(basename "$next_req" .req)"
          INFLIGHT_SEQ=$((INFLIGHT_SEQ + 1))
          inflight_file="$INFLIGHT_DIR/seq-${INFLIGHT_SEQ}-${base_name}.req"
          if mv "$next_req" "$inflight_file" 2>/dev/null; then
            SEQ_REQ_ID="$(sanitize_id "$base_name")"
            SEQ_WAS_RELEASE=0
            process_request_file "$inflight_file" "$base_name" "sequential" &
            SEQ_PID=$!
            dispatched_seq=1
          fi
        fi
      fi

      # (d) Dispatch oldest eligible .toml in RELEASES_DIR
      if (( dispatched_seq == 0 )); then
        while IFS= read -r rel_cand; do
          [[ -n "$rel_cand" && -e "$rel_cand" ]] || continue
          base_name="$(basename "$rel_cand" .toml)"
          if [[ "$ALLOW_RELEASE" -ne 1 ]]; then
            INFLIGHT_SEQ=$((INFLIGHT_SEQ + 1))
            inflight_file="$INFLIGHT_DIR/rel-${INFLIGHT_SEQ}-${base_name}.toml"
            if mv "$rel_cand" "$inflight_file" 2>/dev/null; then
              process_release_toml_file "$inflight_file" "$base_name"
            fi
            continue
          fi

          if [[ "$CI_WATCH_ENABLED" -eq 1 && "$DRY_RUN" -eq 0 && -f "$CI_HELPER" ]] && command -v python3 >/dev/null 2>&1; then
            eval_json="$(python3 "$CI_HELPER" evaluate-release --state-dir "$STATE_DIR" --file "$rel_cand" --claim-ttl "$CI_FIX_CLAIM_TTL_SEC" 2>/dev/null || echo '{"action":"dispatch"}')"
            eval_action="$(python3 -c 'import json,sys; print(json.loads(sys.argv[1]).get("action","dispatch"))' "$eval_json")"
            cand_req_id="$(python3 -c 'import json,sys; print(json.loads(sys.argv[1]).get("req_id",""))' "$eval_json")"
            cand_req_id="$(sanitize_id "${cand_req_id:-$base_name}")"

            if [[ "$eval_action" == "invalid" ]]; then
              err_msg="$(python3 -c 'import json,sys; print(json.loads(sys.argv[1]).get("error","Invalid release TOML."))' "$eval_json")"
              rm -f "$rel_cand" 2>/dev/null || true
              write_error_response "$cand_req_id" "release ($base_name.toml)" "$err_msg" "releases"
              continue
            elif [[ "$eval_action" == "defer" ]]; then
              eval_reason="$(python3 -c 'import json,sys; print(json.loads(sys.argv[1]).get("reason","ci_running"))' "$eval_json")"
              eval_detail="$(python3 -c 'import json,sys; print(json.loads(sys.argv[1]).get("detail",""))' "$eval_json")"
              desired_state="queued id=${cand_req_id} waiting_for_ci=1 reason=${eval_reason}"
              cur_state="$(cat "$RESPONSES_DIR/${cand_req_id}.state" 2>/dev/null || true)"
              if [[ "$cur_state" != "$desired_state" ]]; then
                printf '%s\n' "$desired_state" > "$RESPONSES_DIR/${cand_req_id}.state"
                defer_ts="$(date '+%Y-%m-%d %H:%M:%S')"
                echo "[$defer_ts] [release:$cand_req_id] Deferred release (${eval_reason}): ${eval_detail}"
              fi
              continue
            elif [[ "$eval_action" == "assign_fix" ]]; then
              if rm -f "$rel_cand" 2>/dev/null; then
                f_summary_rel="$(python3 -c 'import json,sys; print(json.loads(sys.argv[1]).get("summary",""))' "$eval_json")"
                f_run_id="$(python3 -c 'import json,sys; print(json.loads(sys.argv[1]).get("run_id",""))' "$eval_json")"
                f_tag="$(python3 -c 'import json,sys; print(json.loads(sys.argv[1]).get("tag",""))' "$eval_json")"
                f_url="$(python3 -c 'import json,sys; print(json.loads(sys.argv[1]).get("url",""))' "$eval_json")"
                f_ttl="$(python3 -c 'import json,sys; print(json.loads(sys.argv[1]).get("claim_ttl_min",45))' "$eval_json")"
                f_fail_summary="$(python3 -c 'import json,sys; print(json.loads(sys.argv[1]).get("failure_summary",""))' "$eval_json")"
                write_ci_fix_assigned_response "$cand_req_id" "$f_summary_rel" "$f_run_id" "$f_tag" "$f_url" "$f_ttl" "$f_fail_summary"
              fi
              continue
            fi
          fi

          sleep 0.05
          INFLIGHT_SEQ=$((INFLIGHT_SEQ + 1))
          inflight_file="$INFLIGHT_DIR/rel-${INFLIGHT_SEQ}-${base_name}.toml"
          if mv "$rel_cand" "$inflight_file" 2>/dev/null; then
            SEQ_REQ_ID="${cand_req_id:-$(sanitize_id "$base_name")}"
            SEQ_WAS_RELEASE=1
            process_release_toml_file "$inflight_file" "$base_name" &
            SEQ_PID=$!
            dispatched_seq=1
            break
          fi
        done < <(ls -1tr "$RELEASES_DIR"/*.toml 2>/dev/null || true)
      fi
    fi
  fi

  # 2. Dispatch concurrent read-only jobs up to MAX_READONLY_JOBS (even while a sequential job is running)
  if (( ${#RO_PIDS[@]} < MAX_READONLY_JOBS )); then
    while IFS= read -r ro_file; do
      [[ -n "$ro_file" && -e "$ro_file" ]] || continue
      if (( ${#RO_PIDS[@]} >= MAX_READONLY_JOBS )); then
        break
      fi
      sleep 0.05
      base_name="$(basename "$ro_file" .req)"
      INFLIGHT_SEQ=$((INFLIGHT_SEQ + 1))
      inflight_file="$INFLIGHT_DIR/ro-${INFLIGHT_SEQ}-${base_name}.req"
      if mv "$ro_file" "$inflight_file" 2>/dev/null; then
        process_request_file "$inflight_file" "$base_name" "readonly" &
        RO_PIDS+=("$!")
      fi
    done < <(ls -1tr "$READONLY_DIR"/*.req 2>/dev/null || true)
  fi

  # 3. Dispatch long-running background jobs (GUI apps, dev servers) without blocking sequential builds
  if (( ${#BG_PIDS[@]} < MAX_BG_JOBS )); then
    while IFS= read -r bg_file; do
      [[ -n "$bg_file" && -e "$bg_file" ]] || continue
      if (( ${#BG_PIDS[@]} >= MAX_BG_JOBS )); then
        break
      fi
      sleep 0.05
      base_name="$(basename "$bg_file" .req)"
      INFLIGHT_SEQ=$((INFLIGHT_SEQ + 1))
      inflight_file="$INFLIGHT_DIR/bg-${INFLIGHT_SEQ}-${base_name}.req"
      if mv "$bg_file" "$inflight_file" 2>/dev/null; then
        process_request_file "$inflight_file" "$base_name" "background" &
        BG_PIDS+=("$!")
      fi
    done < <(ls -1tr "$BG_DIR"/*.req 2>/dev/null || true)
  fi

  sleep "$POLL_INTERVAL"
done
