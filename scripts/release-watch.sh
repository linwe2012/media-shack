#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

TRIGGER_FILE="$ROOT_DIR/.release-trigger"
LOG_FILE="$ROOT_DIR/.release-watch.log"
POLL_INTERVAL=1
DRY_RUN=0

usage() {
  cat <<'EOF'
Usage: ./scripts/release-watch.sh [options]

Watches for updates to .release-trigger and automatically runs ./scripts/release.sh.

Trigger file format (.release-trigger):
  - Empty file (e.g. `touch .release-trigger`):
      Runs ./scripts/release.sh (auto-bumps patch version)
  - Plain text (single line or paragraph):
      Passed as release notes via ./scripts/release.sh -m "<text>"
  - Key-value lines (optional):
      VERSION=0.2.5
      NOTES=Add developer tools toggle and command palette

Options:
  -f, --file <path>      Path to trigger file (default: .release-trigger)
  -i, --interval <sec>   Poll interval in seconds (default: 1)
  -n, --dry-run          Print the release command without running it
  -h, --help             Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    -f|--file)
      TRIGGER_FILE="${2:-}"
      shift 2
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

notify() {
  local title="$1"
  local message="$2"
  if command -v osascript >/dev/null 2>&1; then
    osascript -e "display notification \"${message//\"/\\\"}\" with title \"${title//\"/\\\"}\"" >/dev/null 2>&1 || true
  fi
}

trim() {
  local s="$1"
  s="${s#"${s%%[![:space:]]*}"}"
  s="${s%"${s##*[![:space:]]}"}"
  printf '%s' "$s"
}

run_release_from_trigger() {
  local raw_content=""
  local version=""
  local notes=""
  local plain_lines=""

  if [[ -f "$TRIGGER_FILE" ]]; then
    raw_content="$(cat "$TRIGGER_FILE")"
  fi

  # Consume the trigger file before running so a new write during build queues another run
  rm -f "$TRIGGER_FILE"

  while IFS= read -r line || [[ -n "$line" ]]; do
    local trimmed
    trimmed="$(trim "$line")"
    [[ -z "$trimmed" || "$trimmed" == \#* ]] && continue

    case "$trimmed" in
      VERSION=*)
        version="$(trim "${trimmed#VERSION=}")"
        ;;
      NOTES=*)
        notes="$(trim "${trimmed#NOTES=}")"
        ;;
      *)
        if [[ -z "$plain_lines" ]]; then
          plain_lines="$trimmed"
        else
          plain_lines="${plain_lines}; ${trimmed}"
        fi
        ;;
    esac
  done <<< "$raw_content"

  if [[ -z "$notes" && -n "$plain_lines" ]]; then
    notes="$plain_lines"
  fi

  local cmd=("$ROOT_DIR/scripts/release.sh")
  if [[ -n "$version" ]]; then
    cmd+=("$version")
  fi
  if [[ -n "$notes" ]]; then
    cmd+=("-m" "$notes")
  fi

  local ts
  ts="$(date '+%Y-%m-%d %H:%M:%S')"
  echo ""
  echo "============================================================"
  echo "[$ts] Trigger detected -> ${cmd[*]}"
  echo "============================================================"

  if [[ "$DRY_RUN" -eq 1 ]]; then
    echo "[dry-run] Would execute: ${cmd[*]}"
    return 0
  fi

  set +e
  {
    echo "[$ts] Running: ${cmd[*]}"
    "${cmd[@]}"
  } 2>&1 | tee "$LOG_FILE"
  local status=${PIPESTATUS[0]}
  set -e

  ts="$(date '+%Y-%m-%d %H:%M:%S')"
  if [[ "$status" -eq 0 ]]; then
    echo "[$ts] Release succeeded."
    notify "Media Shack Release" "Release succeeded."
  else
    echo "[$ts] Release FAILED (exit $status). See $LOG_FILE for details." >&2
    notify "Media Shack Release Failed" "Exit $status — check terminal or .release-watch.log"
  fi
}

cleanup() {
  echo ""
  echo "Stopped release-watch."
  exit 0
}
trap cleanup INT TERM

echo "Watching $TRIGGER_FILE (poll: ${POLL_INTERVAL}s, log: $LOG_FILE)"
echo "Tip: write release notes to .release-trigger (or touch it) to run scripts/release.sh."
echo "Press Ctrl+C to stop."

while true; do
  if [[ -e "$TRIGGER_FILE" ]]; then
    # Brief debounce in case the file is still being written
    sleep 0.5
    run_release_from_trigger
  fi
  sleep "$POLL_INTERVAL"
done
