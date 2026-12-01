#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

STATE_DIR="$ROOT_DIR/.dev-executor"
PID_FILE="$STATE_DIR/auto-pull.pid"
LOG_FILE="$STATE_DIR/auto-pull.log"

INTERVAL=300
REMOTE="origin"
BRANCH=""
MODE="run"
REPLACE=0

usage() {
  cat <<'EOF'
Usage: ./scripts/auto-pull.sh [options]

Periodically fetches and fast-forward pulls updates from the git remote so
a running dev server picks up remote changes automatically.

Options:
  -i, --interval <sec>   Poll interval in seconds (default: 300 = 5 minutes)
  -r, --remote <name>    Git remote name (default: origin)
  -b, --branch <name>    Branch to track (default: current checked-out branch)
  -l, --log <path>       Log file path (default: .dev-executor/auto-pull.log)
      --once             Run a single fetch/pull check and exit
      --replace          Stop an existing auto-pull instance before starting
      --status           Show daemon status and recent log lines
      --stop             Stop the running auto-pull instance
  -h, --help             Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    -i|--interval)
      INTERVAL="${2:-}"
      if ! [[ "$INTERVAL" =~ ^[1-9][0-9]*$ ]]; then
        echo "Invalid --interval value: '$INTERVAL' (must be a positive integer in seconds)" >&2
        exit 1
      fi
      shift 2
      ;;
    -r|--remote)
      REMOTE="${2:-}"
      if [[ -z "$REMOTE" ]]; then
        echo "--remote requires a non-empty value" >&2
        exit 1
      fi
      shift 2
      ;;
    -b|--branch)
      BRANCH="${2:-}"
      if [[ -z "$BRANCH" ]]; then
        echo "--branch requires a non-empty value" >&2
        exit 1
      fi
      shift 2
      ;;
    -l|--log)
      LOG_FILE="${2:-}"
      if [[ -z "$LOG_FILE" ]]; then
        echo "--log requires a non-empty path" >&2
        exit 1
      fi
      shift 2
      ;;
    --once)
      MODE="once"
      shift
      ;;
    --replace)
      REPLACE=1
      shift
      ;;
    --status)
      MODE="status"
      shift
      ;;
    --stop)
      MODE="stop"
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

mkdir -p "$STATE_DIR" "$(dirname "$LOG_FILE")"

log() {
  local ts line
  ts="$(date '+%Y-%m-%d %H:%M:%S')"
  line="[$ts] $*"
  printf '%s\n' "$line"
  printf '%s\n' "$line" >> "$LOG_FILE"
}

trim_log_if_needed() {
  if [[ -f "$LOG_FILE" ]]; then
    local line_count
    line_count="$(wc -l < "$LOG_FILE" | tr -d '[:space:]')"
    if [[ "$line_count" -gt 2000 ]]; then
      local tmp="${LOG_FILE}.tmp.$$"
      tail -n 1000 "$LOG_FILE" > "$tmp" && mv "$tmp" "$LOG_FILE"
    fi
  fi
}

read_pid() {
  if [[ -f "$PID_FILE" ]]; then
    tr -d '[:space:]' < "$PID_FILE"
  fi
}

is_pid_running() {
  local pid="$1"
  [[ -n "$pid" && "$pid" =~ ^[0-9]+$ ]] && kill -0 "$pid" 2>/dev/null
}

stop_existing() {
  local pid
  pid="$(read_pid || true)"
  if ! is_pid_running "${pid:-}"; then
    rm -f "$PID_FILE"
    echo "auto-pull is not running."
    return 0
  fi

  kill "$pid" 2>/dev/null || true
  local waited=0
  while is_pid_running "$pid" && [[ "$waited" -lt 20 ]]; do
    sleep 0.2
    waited=$((waited + 1))
  done
  if is_pid_running "$pid"; then
    kill -9 "$pid" 2>/dev/null || true
  fi
  rm -f "$PID_FILE"
  echo "Stopped auto-pull (pid $pid)."
}

if [[ "$MODE" == "status" ]]; then
  pid="$(read_pid || true)"
  if is_pid_running "${pid:-}"; then
    echo "auto-pull is RUNNING (pid $pid)."
  else
    echo "auto-pull is NOT running."
  fi
  echo "Log: $LOG_FILE"
  if [[ -f "$LOG_FILE" ]]; then
    echo "--- Recent log lines ---"
    tail -n 15 "$LOG_FILE"
  fi
  exit 0
fi

if [[ "$MODE" == "stop" ]]; then
  stop_existing
  exit 0
fi

pull_once() {
  trim_log_if_needed

  local git_dir
  git_dir="$(git rev-parse --git-dir)"
  if [[ -f "$git_dir/MERGE_HEAD" || -d "$git_dir/rebase-merge" || -d "$git_dir/rebase-apply" || -f "$git_dir/CHERRY_PICK_HEAD" || -f "$git_dir/REVERT_HEAD" ]]; then
    log "[skip] git merge/rebase/cherry-pick in progress"
    return 0
  fi

  local target_branch="$BRANCH"
  if [[ -z "$target_branch" ]]; then
    target_branch="$(git symbolic-ref --quiet --short HEAD || true)"
  fi
  if [[ -z "$target_branch" ]]; then
    log "[skip] detached HEAD and no --branch specified"
    return 0
  fi

  local fetch_out
  if ! fetch_out="$(git fetch --prune "$REMOTE" "$target_branch" 2>&1)"; then
    log "[warn] git fetch $REMOTE $target_branch failed: ${fetch_out//$'\n'/ | }"
    return 0
  fi

  local local_sha remote_sha
  local_sha="$(git rev-parse HEAD)"
  remote_sha="$(git rev-parse --verify "$REMOTE/$target_branch" 2>/dev/null || true)"
  if [[ -z "$remote_sha" ]]; then
    log "[warn] remote ref $REMOTE/$target_branch not found after fetch"
    return 0
  fi

  if [[ "$local_sha" == "$remote_sha" ]]; then
    log "[ok] up to date ($target_branch @ ${local_sha:0:7})"
    return 0
  fi

  if git merge-base --is-ancestor "$remote_sha" HEAD; then
    log "[ok] local ahead of $REMOTE/$target_branch (${local_sha:0:7} > ${remote_sha:0:7}); skipping pull"
    return 0
  fi

  if git merge-base --is-ancestor HEAD "$remote_sha"; then
    if [[ -n "$(git status --porcelain --untracked-files=no)" ]]; then
      log "[skip] tracked files have uncommitted changes; skipping pull (${local_sha:0:7} -> ${remote_sha:0:7})"
      return 0
    fi

    local pull_out
    if pull_out="$(git pull --ff-only "$REMOTE" "$target_branch" 2>&1)"; then
      local head_summary
      head_summary="$(git log -1 --oneline)"
      log "[pulled] updated $target_branch: ${local_sha:0:7} -> ${remote_sha:0:7} ($head_summary)"
    else
      log "[warn] git pull --ff-only failed: ${pull_out//$'\n'/ | }"
    fi
    return 0
  fi

  log "[warn] branch $target_branch (${local_sha:0:7}) has diverged from $REMOTE/$target_branch (${remote_sha:0:7}); manual reconcile required"
}

if [[ "$MODE" == "once" ]]; then
  pull_once
  exit 0
fi

existing_pid="$(read_pid || true)"
if is_pid_running "${existing_pid:-}"; then
  if [[ "$REPLACE" -eq 1 ]]; then
    stop_existing
  else
    echo "auto-pull is already running (pid $existing_pid). Use --replace to restart or --stop to stop."
    exit 0
  fi
fi

echo "$$" > "$PID_FILE"
SLEEP_PID=""

cleanup() {
  if [[ -n "$SLEEP_PID" ]] && kill -0 "$SLEEP_PID" 2>/dev/null; then
    kill "$SLEEP_PID" 2>/dev/null || true
  fi
  if [[ -f "$PID_FILE" ]] && [[ "$(cat "$PID_FILE" 2>/dev/null || true)" == "$$" ]]; then
    rm -f "$PID_FILE"
  fi
  log "[stop] auto-pull stopped (pid $$)"
}
trap cleanup EXIT INT TERM

log "[start] auto-pull running (pid $$, interval=${INTERVAL}s, remote=$REMOTE, branch=${BRANCH:-<current>})"

while true; do
  pull_once
  sleep "$INTERVAL" &
  SLEEP_PID=$!
  wait "$SLEEP_PID" || true
  SLEEP_PID=""
done
