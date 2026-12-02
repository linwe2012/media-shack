#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

APP_NAME="Media Shack.app"
INSTALL_PATH="/Applications/$APP_NAME"
LOCK_DIR="$ROOT_DIR/.git/media-shack-release.lock"

if [[ -z "${CARGO_TARGET_DIR:-}" ]]; then
  if [[ "$(uname -s)" == "Darwin" ]]; then
    export CARGO_TARGET_DIR="$HOME/Library/Caches/media-shack/target"
  else
    export CARGO_TARGET_DIR="$ROOT_DIR/target"
  fi
fi

NEW_VERSION=""
RELEASE_NOTES=""
LOCAL_ONLY=false
RELAUNCH=false
SCOPED_FILES=()

while [[ $# -gt 0 ]]; do
  case "$1" in
    -m|--notes)
      RELEASE_NOTES="${2:-}"
      shift 2
      ;;
    --local|--install-only)
      LOCAL_ONLY=true
      shift
      ;;
    --relaunch)
      RELAUNCH=true
      shift
      ;;
    --file)
      SCOPED_FILES+=("${2:-}")
      shift 2
      ;;
    --files)
      shift
      while [[ $# -gt 0 && "$1" != -* ]]; do
        SCOPED_FILES+=("$1")
        shift
      done
      ;;
    *)
      if [[ -z "$NEW_VERSION" ]]; then
        NEW_VERSION="${1#v}"
      elif [[ -z "$RELEASE_NOTES" ]]; then
        RELEASE_NOTES="$1"
      fi
      shift
      ;;
  esac
done

# Acquire an atomic lock so concurrent callers (direct or queued) serialize cleanly
LOCK_WAIT=0
while ! mkdir "$LOCK_DIR" 2>/dev/null; do
  if (( LOCK_WAIT == 0 )); then
    echo "Another release is in progress; waiting in queue..."
  fi
  sleep 2
  LOCK_WAIT=$((LOCK_WAIT + 2))
  if (( LOCK_WAIT > 1800 )); then
    echo "ERROR: Timed out waiting for release lock ($LOCK_DIR)." >&2
    exit 1
  fi
done

WT_DIR=""
cleanup_release() {
  if [[ -n "$WT_DIR" && -d "$WT_DIR" ]]; then
    rm -f "$WT_DIR/node_modules"
    git -C "$ROOT_DIR" worktree remove --force "$WT_DIR" 2>/dev/null || rm -rf "$WT_DIR"
  fi
  rmdir "$LOCK_DIR" 2>/dev/null || true
}
trap cleanup_release EXIT

bump_version_files() {
  local target_dir="$1"
  local ver="$2"
  node -e "
    const fs = require('fs');
    const path = require('path');
    const dir = process.argv[1];
    const ver = process.argv[2];

    const confPath = path.join(dir, 'src-tauri/tauri.conf.json');
    const conf = JSON.parse(fs.readFileSync(confPath, 'utf8'));
    conf.version = ver;
    fs.writeFileSync(confPath, JSON.stringify(conf, null, 2) + '\n');

    for (const rel of ['src-tauri/Cargo.toml', 'crates/media-shack-core/Cargo.toml', 'crates/media-shack-gpui/Cargo.toml']) {
      const cargoPath = path.join(dir, rel);
      const src = fs.readFileSync(cargoPath, 'utf8');
      const updated = src.replace(/(\[package\][\s\S]*?^version\s*=\s*\")[^\"]+(\")/m, '\$1' + ver + '\$2');
      if (updated === src && !src.includes('version = \"' + ver + '\"')) {
        throw new Error('Failed to update version in ' + cargoPath);
      }
      fs.writeFileSync(cargoPath, updated);
    }
  " "$target_dir" "$ver"
}

install_app_bundle() {
  local bundle_path="$1"
  if [[ -d "$INSTALL_PATH" ]]; then
    rm -rf "$INSTALL_PATH"
  fi
  cp -R "$bundle_path" "$INSTALL_PATH"
  xattr -cr "$INSTALL_PATH"
  echo "Installed to $INSTALL_PATH"

  if [[ "$RELAUNCH" == true ]]; then
    pkill -x "media-shack" 2>/dev/null || true
    sleep 0.5
    open "$INSTALL_PATH"
    echo "Relaunched $APP_NAME"
  elif pgrep -x "media-shack" >/dev/null 2>&1; then
    echo "Note: Media Shack is currently running — quit and reopen it to use the newly installed build."
  fi
}

prune_cargo_artifacts() {
  local target_dir="${CARGO_TARGET_DIR:-}"
  local ver="${1:-}"
  local clean_every="${CARGO_CLEAN_EVERY:-5}"
  local max_gb="${CARGO_TARGET_MAX_GB:-12}"

  [[ -n "$target_dir" && -d "$target_dir" ]] || return 0

  local do_full_clean=false
  local reason=""

  # 1. Full cargo clean every Nth patch version (e.g., v0.3.95, v0.4.0, v0.4.5...)
  if [[ -n "$ver" && "$clean_every" =~ ^[0-9]+$ ]] && (( clean_every > 0 )); then
    local patch="${ver##*.}"
    if [[ "$patch" =~ ^[0-9]+$ ]] && (( patch % clean_every == 0 )); then
      do_full_clean=true
      reason="version v${ver} (every ${clean_every} versions)"
    fi
  fi

  # 2. Safety net: full cargo clean if target dir exceeds max_gb GiB
  if [[ "$do_full_clean" == false && "$max_gb" =~ ^[0-9]+$ ]] && (( max_gb > 0 )); then
    local size_mb
    size_mb="$(du -sm "$target_dir" 2>/dev/null | awk '{print $1}')"
    if [[ "$size_mb" =~ ^[0-9]+$ ]] && (( size_mb >= max_gb * 1024 )); then
      do_full_clean=true
      reason="target cache size ${size_mb} MiB >= ${max_gb} GiB"
    fi
  fi

  if [[ "$do_full_clean" == true ]]; then
    echo "Cleaning Cargo target cache (${reason})..."
    cargo clean
    return 0
  fi

  # 3. Otherwise, drop previous-version workspace artifacts & old app bundles while keeping 3rd-party deps cached
  rm -rf "$target_dir/release/bundle" "$target_dir/release/incremental"
  rm -rf "$target_dir/release/deps/"*media_shack* "$target_dir/release/deps/"*media-shack*
}

# Read current version from HEAD when using --files (so concurrent dirty edits in working tree
# never distort the version), or from working tree otherwise.
if (( ${#SCOPED_FILES[@]} > 0 )) && [[ "$LOCAL_ONLY" == false ]]; then
  CURRENT_VERSION="$(git show HEAD:src-tauri/tauri.conf.json | node -e "const d = JSON.parse(require('fs').readFileSync(0,'utf8')); console.log(d.version);")"
else
  CURRENT_VERSION="$(node -p "require('./src-tauri/tauri.conf.json').version")"
fi

if [[ "$LOCAL_ONLY" == true ]]; then
  echo "Building and installing Media Shack v${CURRENT_VERSION} locally..."
  prune_cargo_artifacts ""
  npm run check
  npm run build
  cargo tauri build --bundles app
  install_app_bundle "$CARGO_TARGET_DIR/release/bundle/macos/$APP_NAME"
  echo "Done! Installed v${CURRENT_VERSION} locally."
  exit 0
fi

if [[ -z "$NEW_VERSION" ]]; then
  IFS='.' read -r MAJOR MINOR PATCH <<< "$CURRENT_VERSION"
  NEW_VERSION="${MAJOR}.${MINOR}.$((PATCH + 1))"
fi
TAG="v${NEW_VERSION}"
echo "Releasing Media Shack: ${CURRENT_VERSION} -> ${NEW_VERSION} (${TAG})"
prune_cargo_artifacts "$NEW_VERSION"

# ============================================================================
# Scoped isolated-worktree release (--files ...):
# Safely builds, installs, commits, tags, and pushes ONLY the specified files
# on top of HEAD without touching or committing other agents' uncommitted edits.
# ============================================================================
if (( ${#SCOPED_FILES[@]} > 0 )); then
  echo "Scoped release mode (${#SCOPED_FILES[@]} files) — building in isolated worktree..."
  WT_DIR="$(mktemp -d /tmp/media-shack-release-wt.XXXXXX)"
  rmdir "$WT_DIR"
  git worktree add --detach "$WT_DIR" HEAD

  for rel in "${SCOPED_FILES[@]}"; do
    rel="${rel#./}"
    if [[ -e "$ROOT_DIR/$rel" ]]; then
      mkdir -p "$WT_DIR/$(dirname "$rel")"
      cp -p "$ROOT_DIR/$rel" "$WT_DIR/$rel"
    else
      rm -f "$WT_DIR/$rel"
    fi
  done

  bump_version_files "$WT_DIR" "$NEW_VERSION"

  # Reuse host node_modules and external Cargo target cache for fast incremental builds
  ln -s "$ROOT_DIR/node_modules" "$WT_DIR/node_modules"
  export CARGO_TARGET_DIR

  (
    cd "$WT_DIR"
    npm run check
    npm run build
    cargo tauri build --bundles app
  )

  # Remove symlink before staging
  rm -f "$WT_DIR/node_modules"

  install_app_bundle "$CARGO_TARGET_DIR/release/bundle/macos/$APP_NAME"

  COMMIT_MSG="${TAG}: ${RELEASE_NOTES:-release ${NEW_VERSION}}"
  NEW_COMMIT="$(
    cd "$WT_DIR"
    git add -A
    if ! git diff --cached --quiet; then
      git commit -m "$COMMIT_MSG" >/dev/null
    fi
    git rev-parse HEAD
  )"

  if [[ -n "$RELEASE_NOTES" ]]; then
    git -C "$WT_DIR" tag -af "$TAG" -m "$RELEASE_NOTES"
  else
    git -C "$WT_DIR" tag -f "$TAG"
  fi

  git -C "$WT_DIR" push origin "${NEW_COMMIT}:refs/heads/main"
  git -C "$WT_DIR" push origin "$TAG"

  # Advance local main ref to match origin/main and refresh index without clobbering
  # other agents' uncommitted working-tree edits.
  git update-ref refs/heads/main "$NEW_COMMIT"
  bump_version_files "$ROOT_DIR" "$NEW_VERSION"
  git reset --mixed HEAD >/dev/null

  echo "Done! Released ${TAG} (scoped commit ${NEW_COMMIT:0:7})."
  exit 0
fi

# ============================================================================
# Standard full-tree release (when no --files filter is provided)
# ============================================================================
bump_version_files "$ROOT_DIR" "$NEW_VERSION"

npm run check
npm run build
cargo tauri build --bundles app
install_app_bundle "$CARGO_TARGET_DIR/release/bundle/macos/$APP_NAME"

git add -A
if ! git diff --cached --quiet; then
  if [[ -n "$RELEASE_NOTES" ]]; then
    git commit -m "${TAG}: ${RELEASE_NOTES}"
  else
    git commit -m "${TAG}: release ${NEW_VERSION}"
  fi
fi

if [[ -n "$RELEASE_NOTES" ]]; then
  git tag -af "$TAG" -m "$RELEASE_NOTES"
else
  git tag -f "$TAG"
fi
git push origin main
git push origin "$TAG"

echo "Done! Released ${TAG}."
