#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

STATE_DIR="$ROOT_DIR/.dev-executor"
REQUEST_FILE="$STATE_DIR/request"
RESPONSE_FILE="$STATE_DIR/response.log"
STATE_FILE="$STATE_DIR/state"
HEARTBEAT_FILE="$STATE_DIR/heartbeat"
PID_FILE="$STATE_DIR/pid"
CAPABILITIES_FILE="$STATE_DIR/capabilities"

POLL_INTERVAL=1
DRY_RUN=0
ALLOW_RELEASE=0

usage() {
  cat <<'EOF'
Usage: ./scripts/dev-executor.sh [options]

Host-side allowlisted command runner for sandboxed agents.
Watches .dev-executor/request and writes results to .dev-executor/response.log
and .dev-executor/state.

Allowed executables:
  - cargo    (default CWD: src-tauri)
  - gh       (default CWD: repo root)
  - git      (safe subcommands only; default CWD: repo root)
  - release  (runs ./scripts/release.sh; requires -a / --allow-release)

Request file format (.dev-executor/request):
  Plain single-line command:
    cargo test --lib bundled_theme_icons_decode_to_rgba
    gh run list --limit 5
    git pull --rebase origin main
    release -m "Fix Windows CI icon decoding"   (only with -a)

  Or key-value lines:
    ID=req-001
    CWD=src-tauri
    CMD=cargo clippy --all-targets

Options:
  -a, --allow-release    Allow 'release' command (runs ./scripts/release.sh)
  -i, --interval <sec>   Poll interval in seconds (default: 1)
  -n, --dry-run          Validate and print commands without executing
  -h, --help             Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    -a|--allow-release)
      ALLOW_RELEASE=1
      shift
      ;;
    -i|--interval)
      POLL_INTERVAL="${2:-1}"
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

mkdir -p "$STATE_DIR"

trim() {
  local s="$1"
  s="${s#"${s%%[![:space:]]*}"}"
  s="${s%"${s##*[![:space:]]}"}"
  printf '%s' "$s"
}

write_error_response() {
  local req_id="$1"
  local cmd_str="$2"
  local msg="$3"
  local ts
  ts="$(date '+%Y-%m-%d %H:%M:%S')"
  {
    echo "REQUEST_ID=$req_id"
    echo "COMMAND=$cmd_str"
    echo "STARTED_AT=$ts"
    echo "FINISHED_AT=$ts"
    echo "--- OUTPUT ---"
    echo "ERROR: $msg"
    echo "--- END ---"
    echo "EXIT_CODE=126"
  } > "$RESPONSE_FILE"
  printf 'done id=%s exit=126\n' "$req_id" > "$STATE_FILE"
  echo "[$ts] Rejected ($req_id): $msg" >&2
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

process_request() {
  local raw_content=""
  if [[ -f "$REQUEST_FILE" ]]; then
    raw_content="$(cat "$REQUEST_FILE")"
  fi
  # Consume immediately so a new write during execution queues next
  rm -f "$REQUEST_FILE"

  local req_id=""
  local req_cwd=""
  local req_cmd=""

  while IFS= read -r line || [[ -n "$line" ]]; do
    local trimmed
    trimmed="$(trim "$line")"
    [[ -z "$trimmed" || "$trimmed" == \#* ]] && continue
    case "$trimmed" in
      ID=*)
        req_id="$(trim "${trimmed#ID=}")"
        ;;
      CWD=*)
        req_cwd="$(trim "${trimmed#CWD=}")"
        ;;
      CMD=*)
        req_cmd="$(trim "${trimmed#CMD=}")"
        ;;
      *)
        if [[ -z "$req_cmd" ]]; then
          req_cmd="$trimmed"
        fi
        ;;
    esac
  done <<< "$raw_content"

  if [[ -z "$req_id" ]]; then
    req_id="req-$(date '+%Y%m%d%H%M%S')"
  fi

  if [[ -z "$req_cmd" ]]; then
    write_error_response "$req_id" "" "Empty request."
    return 0
  fi

  # Block shell metacharacters / command chaining / redirections
  if [[ "$req_cmd" == *";"* || "$req_cmd" == *"|"* || "$req_cmd" == *"&"* || \
        "$req_cmd" == *'`'* || "$req_cmd" == *'$('* || "$req_cmd" == *">"* || \
        "$req_cmd" == *"<"* ]]; then
    write_error_response "$req_id" "$req_cmd" "Shell metacharacters (;, |, &, \`, \$(, >, <) are not allowed."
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
      write_error_response "$req_id" "$req_cmd" "Failed to parse command quotes."
      return 0
    }
  else
    read -r -a argv <<< "$req_cmd"
  fi

  if [[ "${#argv[@]}" -eq 0 ]]; then
    write_error_response "$req_id" "$req_cmd" "No executable found in request."
    return 0
  fi

  local bin="${argv[0]}"
  case "$bin" in
    cargo|gh)
      if ! command -v "$bin" >/dev/null 2>&1; then
        write_error_response "$req_id" "$req_cmd" "Executable '$bin' not found in host PATH."
        return 0
      fi
      ;;
    git)
      if ! command -v git >/dev/null 2>&1; then
        write_error_response "$req_id" "$req_cmd" "Executable 'git' not found in host PATH."
        return 0
      fi
      if [[ "${#argv[@]}" -lt 2 ]]; then
        write_error_response "$req_id" "$req_cmd" "git requires a subcommand."
        return 0
      fi
      local git_sub="${argv[1]}"
      case "$git_sub" in
        status|log|diff|show|branch|rev-parse|describe|remote|ls-files|fetch|add|commit|pull|push|tag|stash|merge|rebase|cherry-pick|restore|switch|checkout)
          ;;
        *)
          write_error_response "$req_id" "$req_cmd" "git subcommand '$git_sub' is not on the safe allowlist."
          return 0
          ;;
      esac
      # Block destructive git flags
      local arg
      for arg in "${argv[@]:2}"; do
        if [[ "$git_sub" == "push" ]]; then
          case "$arg" in
            -f|--force|--force-with-lease|--force-if-includes|--delete|--mirror|--prune|:*)
              write_error_response "$req_id" "$req_cmd" "Destructive git push flag '$arg' is not allowed."
              return 0
              ;;
          esac
        elif [[ "$git_sub" == "tag" ]]; then
          case "$arg" in
            -d|--delete)
              write_error_response "$req_id" "$req_cmd" "Deleting tags with '$arg' is not allowed."
              return 0
              ;;
          esac
        elif [[ "$git_sub" == "branch" ]]; then
          case "$arg" in
            -D)
              write_error_response "$req_id" "$req_cmd" "Force-deleting branches with '-D' is not allowed."
              return 0
              ;;
          esac
        fi
      done
      ;;
    release)
      if [[ "$ALLOW_RELEASE" -ne 1 ]]; then
        write_error_response "$req_id" "$req_cmd" "'release' is disabled. Restart with ./scripts/dev-executor.sh -a to allow releases."
        return 0
      fi
      argv=("$ROOT_DIR/scripts/release.sh" "${argv[@]:1}")
      req_cwd="."
      ;;
    *)
      local allowed_list="cargo, gh, git"
      [[ "$ALLOW_RELEASE" -eq 1 ]] && allowed_list="cargo, gh, git, release"
      write_error_response "$req_id" "$req_cmd" "Executable '$bin' is not on the allowlist (allowed: $allowed_list)."
      return 0
      ;;
  esac

  if [[ -z "$req_cwd" ]]; then
    if [[ "$bin" == "cargo" ]]; then
      req_cwd="src-tauri"
    else
      req_cwd="."
    fi
  fi

  local resolved_cwd=""
  if ! resolved_cwd="$(resolve_cwd "$req_cwd")"; then
    write_error_response "$req_id" "$req_cmd" "Invalid CWD '$req_cwd' (must be an existing directory inside repo root)."
    return 0
  fi

  local started_at
  started_at="$(date '+%Y-%m-%d %H:%M:%S')"
  printf 'running id=%s\n' "$req_id" > "$STATE_FILE"

  echo ""
  echo "============================================================"
  echo "[$started_at] [$req_id] ($req_cwd) $ ${argv[*]}"
  echo "============================================================"

  if [[ "$DRY_RUN" -eq 1 ]]; then
    {
      echo "REQUEST_ID=$req_id"
      echo "COMMAND=${argv[*]}"
      echo "CWD=$resolved_cwd"
      echo "STARTED_AT=$started_at"
      echo "FINISHED_AT=$started_at"
      echo "--- OUTPUT ---"
      echo "[dry-run] Would execute: ${argv[*]}"
      echo "--- END ---"
      echo "EXIT_CODE=0"
    } > "$RESPONSE_FILE"
    printf 'done id=%s exit=0\n' "$req_id" > "$STATE_FILE"
    return 0
  fi

  local tmp_out="$STATE_DIR/response.tmp"
  {
    echo "REQUEST_ID=$req_id"
    echo "COMMAND=${argv[*]}"
    echo "CWD=$resolved_cwd"
    echo "STARTED_AT=$started_at"
    echo "--- OUTPUT ---"
  } > "$tmp_out"

  set +e
  (
    cd "$resolved_cwd"
    "${argv[@]}"
  ) 2>&1 | tee -a "$tmp_out"
  local status=${PIPESTATUS[0]}
  set -e

  local finished_at
  finished_at="$(date '+%Y-%m-%d %H:%M:%S')"
  {
    echo "--- END ---"
    echo "FINISHED_AT=$finished_at"
    echo "EXIT_CODE=$status"
  } >> "$tmp_out"

  mv "$tmp_out" "$RESPONSE_FILE"
  printf 'done id=%s exit=%s\n' "$req_id" "$status" > "$STATE_FILE"
  echo "[$finished_at] [$req_id] Finished with exit code $status."
}

cleanup() {
  rm -f "$PID_FILE" "$HEARTBEAT_FILE" "$CAPABILITIES_FILE"
  printf 'stopped\n' > "$STATE_FILE"
  echo ""
  echo "Stopped dev-executor."
  exit 0
}
trap cleanup INT TERM EXIT

echo "$$" > "$PID_FILE"
printf 'idle\n' > "$STATE_FILE"
printf 'ALLOW_RELEASE=%s\n' "$ALLOW_RELEASE" > "$CAPABILITIES_FILE"
date '+%s' > "$HEARTBEAT_FILE"

ALLOWED_DISPLAY="cargo, gh, git"
[[ "$ALLOW_RELEASE" -eq 1 ]] && ALLOWED_DISPLAY="cargo, gh, git, release"

echo "Media Shack dev-executor started (PID $$)"
echo "  Allowed commands : $ALLOWED_DISPLAY"
echo "  Request file     : $REQUEST_FILE"
echo "  Response log     : $RESPONSE_FILE"
echo "  State file       : $STATE_FILE"
echo "  Poll interval    : ${POLL_INTERVAL}s"
echo "Press Ctrl+C to stop."

while true; do
  date '+%s' > "$HEARTBEAT_FILE"
  if [[ -e "$REQUEST_FILE" ]]; then
    # Brief debounce so multi-line writes finish cleanly
    sleep 0.2
    process_request
  fi
  sleep "$POLL_INTERVAL"
done
