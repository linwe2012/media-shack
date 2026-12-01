#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

if [[ -z "${CARGO_TARGET_DIR:-}" && "$(uname -s)" == "Darwin" ]]; then
  export CARGO_TARGET_DIR="$HOME/Library/Caches/media-shack/target"
fi

STATE_DIR="$ROOT_DIR/.dev-executor"
REQUEST_FILE="$STATE_DIR/request"
REQUESTS_DIR="$STATE_DIR/requests"
READONLY_DIR="$STATE_DIR/readonly"
INFLIGHT_DIR="$STATE_DIR/.inflight"
RESPONSES_DIR="$STATE_DIR/responses"
RESPONSE_FILE="$STATE_DIR/response.log"
STATE_FILE="$STATE_DIR/state"
HEARTBEAT_FILE="$STATE_DIR/heartbeat"
PID_FILE="$STATE_DIR/pid"
CAPABILITIES_FILE="$STATE_DIR/capabilities"

POLL_INTERVAL=1
DRY_RUN=0
ALLOW_RELEASE=0
MAX_READONLY_JOBS=6

SEQ_PID=""
RO_PIDS=()

usage() {
  cat <<'EOF'
Usage: ./scripts/dev-executor.sh [options]

Host-side allowlisted command runner for sandboxed agents.
Supports two multi-agent queues plus legacy single-file requests:
  1. Sequential queue (FIFO, 1 at a time, all allowlisted commands):
       .dev-executor/requests/<id>.req  ->  .dev-executor/responses/<id>.state
                                            .dev-executor/responses/<id>.log
  2. Concurrent read-only queue (runs in parallel even during builds/releases):
       .dev-executor/readonly/<id>.req  ->  .dev-executor/responses/<id>.state
                                            .dev-executor/responses/<id>.log
  3. Legacy single-file request (sequential):
       .dev-executor/request            ->  .dev-executor/state
                                            .dev-executor/response.log

Allowed executables (sequential queue):
  - cargo      (default CWD: src-tauri)
  - npm        (default CWD: repo root)
  - gh         (default CWD: repo root)
  - git        (safe subcommands only; default CWD: repo root)
  - df, du, ls (read-only filesystem inspection; default CWD: repo root)
  - release    (runs ./scripts/release.sh; requires -a / --allow-release)

Allowed executables (concurrent read-only queue):
  - df, du, ls
  - git        (read-only subcommands only: status, log, diff, show, rev-parse,
                describe, ls-files, shortlog, blame, cat-file, ls-tree, rev-list,
                merge-base, read-only branch/remote/tag/stash)
  - gh         (read-only subcommands only: status, auth status, run/release/pr/
                issue/workflow list|view, pr checks|diff|status, issue status,
                repo view|list, search, GET-only api)

Note: If a read-only command must run AFTER a mutating command, submit it to
      .dev-executor/requests/<id>.req so it waits in the sequential FIFO queue.

Request file format (.dev-executor/requests/<id>.req or .dev-executor/readonly/<id>.req):
  Plain single-line command:
    cargo test --lib bundled_theme_icons_decode_to_rgba
    gh run list --limit 5
    git status --short
    release -m "Fix Windows CI icon decoding"   (sequential queue only, with -a)

  Or key-value lines:
    ID=agentA-check-01
    CWD=src-tauri
    CMD=cargo clippy --all-targets

Options:
  -a, --allow-release      Allow 'release' command (runs ./scripts/release.sh)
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

mkdir -p "$STATE_DIR" "$REQUESTS_DIR" "$READONLY_DIR" "$INFLIGHT_DIR" "$RESPONSES_DIR"
rm -f "$INFLIGHT_DIR"/* 2>/dev/null || true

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
  if [[ "$queue_mode" == "sequential" ]]; then
    printf '%s\n' "$state_line" > "$STATE_FILE"
  fi
  printf '%s\n' "$state_line" > "$RESPONSES_DIR/${req_id}.state"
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
  if [[ "$queue_mode" == "sequential" ]]; then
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
    df|du|ls)
      if ! command -v "$bin" >/dev/null 2>&1; then
        VALIDATE_ERR="Executable '$bin' not found in host PATH."
        return 1
      fi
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
          if [[ "$gh_act" == "list" || "$gh_act" == "view" ]]; then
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
    *)
      VALIDATE_ERR="Executable '$bin' is not allowed on the read-only queue (allowed: df, du, ls, read-only git, read-only gh). Submit builds/writes/releases to .dev-executor/requests/."
      return 1
      ;;
  esac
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

  local bin="${argv[0]}"

  if [[ "$queue_mode" == "readonly" ]]; then
    if ! validate_readonly_argv "${argv[@]}"; then
      write_error_response "$req_id" "$req_cmd" "$VALIDATE_ERR" "$queue_mode"
      return 0
    fi
  else
    case "$bin" in
      cargo|gh|npm|df|du|ls)
        if ! command -v "$bin" >/dev/null 2>&1; then
          write_error_response "$req_id" "$req_cmd" "Executable '$bin' not found in host PATH." "$queue_mode"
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
        ;;
      release)
        if [[ "$ALLOW_RELEASE" -ne 1 ]]; then
          write_error_response "$req_id" "$req_cmd" "'release' is disabled. Restart with ./scripts/dev-executor.sh -a to allow releases." "$queue_mode"
          return 0
        fi
        argv=("$ROOT_DIR/scripts/release.sh" "${argv[@]:1}")
        req_cwd="."
        ;;
      *)
        local allowed_list="cargo, npm, gh, git, df, du, ls"
        [[ "$ALLOW_RELEASE" -eq 1 ]] && allowed_list="cargo, npm, gh, git, df, du, ls, release"
        write_error_response "$req_id" "$req_cmd" "Executable '$bin' is not on the allowlist (allowed: $allowed_list)." "$queue_mode"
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

  if [[ "$queue_mode" == "sequential" ]]; then
    echo ""
    echo "============================================================"
    echo "[$started_at] [seq:$req_id] ($req_cwd) $ ${argv[*]}"
    echo "============================================================"
  else
    echo "[$started_at] [readonly:$req_id] ($req_cwd) $ ${argv[*]}"
  fi

  local per_log="$RESPONSES_DIR/${req_id}.log"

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
    fi
    write_state_files "$req_id" "done id=$req_id exit=0" "$queue_mode"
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
  fi
  write_state_files "$req_id" "done id=$req_id exit=$status" "$queue_mode"
  echo "[$finished_at] [$queue_mode:$req_id] Finished with exit code $status."
}

reap_workers() {
  local reaped=0
  if [[ -n "$SEQ_PID" ]]; then
    if ! kill -0 "$SEQ_PID" 2>/dev/null; then
      wait "$SEQ_PID" 2>/dev/null || true
      SEQ_PID=""
      reaped=1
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

  if (( reaped == 1 )); then
    prune_old_responses
  fi
}

cleanup() {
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
  rm -f "$INFLIGHT_DIR"/* 2>/dev/null || true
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
  printf 'MULTI_AGENT_QUEUE=1\n'
  printf 'READONLY_CONCURRENT_QUEUE=1\n'
  printf 'MAX_READONLY_JOBS=%s\n' "$MAX_READONLY_JOBS"
} > "$CAPABILITIES_FILE"
date '+%s' > "$HEARTBEAT_FILE"

ALLOWED_DISPLAY="cargo, npm, gh, git, df, du, ls"
[[ "$ALLOW_RELEASE" -eq 1 ]] && ALLOWED_DISPLAY="cargo, npm, gh, git, df, du, ls, release"

echo "Media Shack dev-executor started (PID $$)"
echo "  Sequential queue : $REQUESTS_DIR/<id>.req ($ALLOWED_DISPLAY)"
echo "  Read-only queue  : $READONLY_DIR/<id>.req (concurrent, max $MAX_READONLY_JOBS)"
echo "  Responses dir    : $RESPONSES_DIR/<id>.{state,log}"
echo "  Legacy request   : $REQUEST_FILE"
echo "  Poll interval    : ${POLL_INTERVAL}s"
echo "Press Ctrl+C to stop."

INFLIGHT_SEQ=0

while true; do
  date '+%s' > "$HEARTBEAT_FILE"
  reap_workers

  # 1. Dispatch at most ONE sequential job at a time (legacy request first, then FIFO .req files)
  if [[ -z "$SEQ_PID" ]]; then
    if [[ -e "$REQUEST_FILE" ]]; then
      sleep 0.2
      INFLIGHT_SEQ=$((INFLIGHT_SEQ + 1))
      inflight_file="$INFLIGHT_DIR/seq-${INFLIGHT_SEQ}.req"
      if mv "$REQUEST_FILE" "$inflight_file" 2>/dev/null; then
        process_request_file "$inflight_file" "" "sequential" &
        SEQ_PID=$!
      fi
    else
      # Pick oldest .req file in REQUESTS_DIR for FIFO ordering
      next_seq=""
      while IFS= read -r candidate; do
        [[ -n "$candidate" && -e "$candidate" ]] || continue
        next_seq="$candidate"
        break
      done < <(ls -1tr "$REQUESTS_DIR"/*.req 2>/dev/null || true)

      if [[ -n "$next_seq" ]]; then
        sleep 0.05
        base_name="$(basename "$next_seq" .req)"
        INFLIGHT_SEQ=$((INFLIGHT_SEQ + 1))
        inflight_file="$INFLIGHT_DIR/seq-${INFLIGHT_SEQ}-${base_name}.req"
        if mv "$next_seq" "$inflight_file" 2>/dev/null; then
          process_request_file "$inflight_file" "$base_name" "sequential" &
          SEQ_PID=$!
        fi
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

  sleep "$POLL_INTERVAL"
done
