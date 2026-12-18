#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

APP_NAME="Media Shack.app"
INSTALL_PATH="/Applications/$APP_NAME"
GPUI_APP_NAME="Media Shack GPUI.app"
GPUI_INSTALL_PATH="/Applications/$GPUI_APP_NAME"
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
INSTALL_DEV_APPS=false
COMPACT_QUEUE=true
FIX_CI=false
SCOPED_FILES=()
COMPACTED_REQ_IDS=()
CO_AUTHOR_MODELS=()
TAG=""
PUSHED_COMMIT=""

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
    --install-dev-apps)
      INSTALL_DEV_APPS=true
      shift
      ;;
    --skip-dev-apps)
      INSTALL_DEV_APPS=false
      shift
      ;;
    --no-compact)
      COMPACT_QUEUE=false
      shift
      ;;
    --fix-ci)
      FIX_CI=true
      COMPACT_QUEUE=false
      shift
      ;;
    --now|--immediate|--expedite)
      # Handled by dev-executor.sh CI gate / expedite preempt; no-op inside release.sh
      shift
      ;;
    --model|--co-author)
      if [[ -n "${2:-}" ]]; then
        CO_AUTHOR_MODELS+=("$2")
      fi
      shift 2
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

# Trim leading/trailing whitespace from release notes
RELEASE_NOTES="$(printf '%s' "$RELEASE_NOTES" | sed 's/^[[:space:]]*//;s/[[:space:]]*$//')"

# Release notes are mandatory for every tagged release (used for commit message, annotated tag, and GitHub Release notes)
if [[ "$LOCAL_ONLY" == false ]]; then
  if [[ -z "$RELEASE_NOTES" || "$RELEASE_NOTES" =~ ^release[[:space:]]+[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    echo "ERROR: Release notes are mandatory. Pass -m \"Summary of changes\" (or --notes \"...\")." >&2
    echo "Example: ./scripts/release.sh -m \"Fix queue table sizing and unify status bar\"" >&2
    exit 1
  fi
fi

# Acquire an atomic lock so concurrent callers (direct or queued) serialize cleanly,
# automatically reaping stale locks left behind by interrupted/crashed releases.
LOCK_WAIT=0
while ! mkdir "$LOCK_DIR" 2>/dev/null; do
  if [[ -f "$LOCK_DIR/pid" ]]; then
    LOCK_PID="$(cat "$LOCK_DIR/pid" 2>/dev/null || true)"
    if [[ "$LOCK_PID" =~ ^[0-9]+$ ]] && ! kill -0 "$LOCK_PID" 2>/dev/null; then
      echo "Reaping stale release lock held by dead PID ${LOCK_PID} ($LOCK_DIR)..."
      rm -rf "$LOCK_DIR" 2>/dev/null || true
      continue
    fi
  elif [[ -d "$LOCK_DIR" ]]; then
    # Empty lock dir with no pid file (from an older release.sh or SIGKILL right after mkdir)
    LOCK_AGE="$(python3 -c 'import os,sys,time
try: print(int(time.time() - os.path.getmtime(sys.argv[1])))
except Exception: print(0)' "$LOCK_DIR" 2>/dev/null || echo 0)"
    if [[ "$LOCK_AGE" =~ ^[0-9]+$ ]] && (( LOCK_AGE >= 15 )); then
      echo "Reaping stale pid-less release lock (${LOCK_AGE}s old: $LOCK_DIR)..."
      rm -rf "$LOCK_DIR" 2>/dev/null || true
      continue
    fi
  fi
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
printf '%s\n' "$$" > "$LOCK_DIR/pid"

record_pushed_release() {
  local tag="$1"
  local commit="$2"
  local local_failed="${3:-false}"
  local state_dir="$ROOT_DIR/.dev-executor"
  [[ -d "$state_dir" ]] || return 0
  local now_epoch
  now_epoch="$(date '+%s')"
  local tmp_file="$state_dir/last-pushed-release.json.tmp.$$"
  cat > "$tmp_file" <<EOF
{
  "tag": "${tag}",
  "commit": "${commit}",
  "pushed_at": ${now_epoch},
  "is_fix_ci": ${FIX_CI},
  "local_failed": ${local_failed}
}
EOF
  mv -f "$tmp_file" "$state_dir/last-pushed-release.json" 2>/dev/null || rm -f "$tmp_file"
}

WT_DIR=""
cleanup_release() {
  local rc=$?
  if (( rc != 0 )) && [[ -n "$PUSHED_COMMIT" && -n "$TAG" ]]; then
    record_pushed_release "$TAG" "$PUSHED_COMMIT" true
  fi
  if (( ${#COMPACTED_REQ_IDS[@]} > 0 )); then
    local resp_dir="$ROOT_DIR/.dev-executor/responses"
    local finished_at
    finished_at="$(date '+%Y-%m-%d %H:%M:%S')"
    mkdir -p "$resp_dir"
    local cid
    for cid in "${COMPACTED_REQ_IDS[@]}"; do
      {
        echo "REQUEST_ID=$cid"
        echo "QUEUE=sequential"
        echo "COMPACTED_INTO=${TAG:-release}"
        echo "FINISHED_AT=$finished_at"
        echo "--- OUTPUT ---"
        if (( rc == 0 )); then
          echo "Compacted into ${TAG:-release}: ${RELEASE_NOTES}"
        else
          echo "Compacted release ${TAG:-release} failed (exit $rc): ${RELEASE_NOTES}"
        fi
        echo "--- END ---"
        echo "EXIT_CODE=$rc"
      } > "$resp_dir/${cid}.log"
      printf 'done id=%s exit=%s\n' "$cid" "$rc" > "$resp_dir/${cid}.state"
    done
  fi
  if [[ -n "$WT_DIR" && -d "$WT_DIR" ]]; then
    rm -f "$WT_DIR/node_modules"
    git -C "$ROOT_DIR" worktree remove --force "$WT_DIR" 2>/dev/null || rm -rf "$WT_DIR"
  fi
  rm -rf "$LOCK_DIR" 2>/dev/null || true
}
trap cleanup_release INT TERM EXIT

# Compact any additional queued `release` requests in .dev-executor/requests/ into this
# single release run, stacking their release notes and merging --files scopes.
TAG_NOTES="$RELEASE_NOTES"
if [[ "$LOCAL_ONLY" == false && "$COMPACT_QUEUE" == true && -z "$NEW_VERSION" && -d "$ROOT_DIR/.dev-executor/requests" ]]; then
  COMPACT_JSON="$(node -e '
    const fs = require("fs");
    const path = require("path");

    const rootDir = process.argv[1];
    const baseNotes = process.argv[2];
    const baseRelaunch = process.argv[3] === "true";
    const baseInstallDev = process.argv[4] === "true";
    const baseScoped = process.argv.slice(5);

    const reqDir = path.join(rootDir, ".dev-executor/requests");
    const respDir = path.join(rootDir, ".dev-executor/responses");

    function tokenize(line) {
      const out = [];
      let cur = "";
      let quote = null;
      let esc = false;
      for (let i = 0; i < line.length; i++) {
        const ch = line[i];
        if (esc) { cur += ch; esc = false; continue; }
        if (ch === "\\" && quote !== "\x27") { esc = true; continue; }
        if (quote) {
          if (ch === quote) quote = null;
          else cur += ch;
          continue;
        }
        if (ch === "\"" || ch === "\x27") { quote = ch; continue; }
        if (/\s/.test(ch)) {
          if (cur.length) { out.push(cur); cur = ""; }
          continue;
        }
        cur += ch;
      }
      if (cur.length) out.push(cur);
      return out;
    }

    function extractCommand(text) {
      const lines = text.split(/\r?\n/).map((l) => l.trim()).filter((l) => l && !l.startsWith("#"));
      for (const l of lines) {
        if (l.startsWith("COMMAND=")) return l.slice(8).trim();
        if (l.startsWith("CMD=")) return l.slice(4).trim();
      }
      for (const l of lines) {
        if (/^[A-Z0-9_]+=/.test(l)) continue;
        return l;
      }
      return "";
    }

    function extractModel(text) {
      const lines = text.split(/\r?\n/).map((l) => l.trim()).filter((l) => l && !l.startsWith("#"));
      for (const l of lines) {
        if (l.startsWith("MODEL=")) return l.slice(6).trim();
      }
      return "";
    }

    function parseReleaseArgs(tokens) {
      if (!tokens.length) return null;
      if (tokens[0] === "@override") tokens = tokens.slice(1);
      if (!tokens.length) return null;
      const bin = tokens[0];
      const isRelease = bin === "release" || bin === "push-release" || bin === "./scripts/release.sh" || bin === "scripts/release.sh" || bin.endsWith("/scripts/release.sh");
      if (!isRelease) return null;
      let notes = "";
      let version = "";
      let localOnly = false;
      let noCompact = false;
      let relaunch = false;
      let installDev = false;
      const files = [];
      const models = [];
      for (let i = 1; i < tokens.length; i++) {
        const t = tokens[i];
        if (t === "-m" || t === "--notes") { notes = tokens[++i] || ""; }
        else if (t === "--local" || t === "--install-only") { localOnly = true; }
        else if (t === "--no-compact" || t === "--fix-ci" || t === "--expedite") { noCompact = true; }
        else if (t === "--now" || t === "--immediate") { /* handled by dev-executor CI gate */ }
        else if (t === "--relaunch") { relaunch = true; }
        else if (t === "--install-dev-apps") { installDev = true; }
        else if (t === "--skip-dev-apps") { installDev = false; }
        else if (t === "--model" || t === "--co-author") { if (tokens[i + 1]) models.push(tokens[++i]); }
        else if (t === "--file") { if (tokens[i + 1]) files.push(tokens[++i]); }
        else if (t === "--files") {
          while (i + 1 < tokens.length && !tokens[i + 1].startsWith("-")) {
            files.push(tokens[++i]);
          }
        } else if (!t.startsWith("-")) {
          if (!version && /^v?[0-9]+\.[0-9]+\.[0-9]+$/.test(t)) version = t;
          else if (!notes) notes = t;
        }
      }
      notes = notes.trim();
      if (localOnly || noCompact || version || !notes) return null;
      return { notes, relaunch, installDev, files, models };
    }

    const entries = fs.readdirSync(reqDir).filter((f) => f.endsWith(".req")).sort();
    const compactedIds = [];
    const stackedNotes = [baseNotes];
    let relaunch = baseRelaunch;
    let installDev = baseInstallDev;
    let unscoped = baseScoped.length === 0;
    const mergedFiles = new Set(baseScoped);
    const mergedModels = new Set();

    for (const fname of entries) {
      const full = path.join(reqDir, fname);
      let raw;
      try { raw = fs.readFileSync(full, "utf8"); } catch { continue; }
      const cmd = extractCommand(raw);
      if (!cmd) continue;
      const parsed = parseReleaseArgs(tokenize(cmd));
      if (!parsed) continue;
      try { fs.unlinkSync(full); } catch { continue; }
      const reqId = fname.slice(0, -4);
      compactedIds.push(reqId);
      try {
        fs.mkdirSync(respDir, { recursive: true });
        fs.writeFileSync(path.join(respDir, `${reqId}.state`), `running id=${reqId} compacted=1\n`);
      } catch {}
      if (!stackedNotes.includes(parsed.notes)) stackedNotes.push(parsed.notes);
      if (parsed.relaunch) relaunch = true;
      if (parsed.installDev) installDev = true;
      const reqModel = extractModel(raw);
      if (reqModel) mergedModels.add(reqModel);
      for (const m of parsed.models) mergedModels.add(m);
      if (parsed.files.length === 0) unscoped = true;
      else for (const f of parsed.files) mergedFiles.add(f);
    }

    console.log(JSON.stringify({
      compactedIds,
      summary: stackedNotes.join("; "),
      tagNotes: stackedNotes.length > 1 ? stackedNotes.map((n) => `- ${n}`).join("\n") : stackedNotes[0],
      relaunch,
      installDev,
      scopedFiles: unscoped ? [] : Array.from(mergedFiles),
      models: Array.from(mergedModels),
    }));
  ' "$ROOT_DIR" "$RELEASE_NOTES" "$RELAUNCH" "$INSTALL_DEV_APPS" ${SCOPED_FILES[@]+"${SCOPED_FILES[@]}"})"

  COMPACTED_COUNT="$(printf '%s' "$COMPACT_JSON" | node -e 'const d=JSON.parse(require("fs").readFileSync(0,"utf8")); console.log(d.compactedIds.length);')"
  if (( COMPACTED_COUNT > 0 )); then
    while IFS= read -r cid; do
      [[ -n "$cid" ]] && COMPACTED_REQ_IDS+=("$cid")
    done < <(printf '%s' "$COMPACT_JSON" | node -e 'const d=JSON.parse(require("fs").readFileSync(0,"utf8")); for (const id of d.compactedIds) console.log(id);')
    RELEASE_NOTES="$(printf '%s' "$COMPACT_JSON" | node -e 'const d=JSON.parse(require("fs").readFileSync(0,"utf8")); console.log(d.summary);')"
    TAG_NOTES="$(printf '%s' "$COMPACT_JSON" | node -e 'const d=JSON.parse(require("fs").readFileSync(0,"utf8")); console.log(d.tagNotes);')"
    RELAUNCH="$(printf '%s' "$COMPACT_JSON" | node -e 'const d=JSON.parse(require("fs").readFileSync(0,"utf8")); console.log(d.relaunch ? "true" : "false");')"
    INSTALL_DEV_APPS="$(printf '%s' "$COMPACT_JSON" | node -e 'const d=JSON.parse(require("fs").readFileSync(0,"utf8")); console.log(d.installDev ? "true" : "false");')"
    SCOPED_FILES=()
    while IFS= read -r sf; do
      [[ -n "$sf" ]] && SCOPED_FILES+=("$sf")
    done < <(printf '%s' "$COMPACT_JSON" | node -e 'const d=JSON.parse(require("fs").readFileSync(0,"utf8")); for (const f of d.scopedFiles) console.log(f);')
    while IFS= read -r cm; do
      [[ -n "$cm" ]] && CO_AUTHOR_MODELS+=("$cm")
    done < <(printf '%s' "$COMPACT_JSON" | node -e 'const d=JSON.parse(require("fs").readFileSync(0,"utf8")); for (const m of (d.models || [])) console.log(m);')
    echo "Compacted ${COMPACTED_COUNT} queued release(s) into this release: ${COMPACTED_REQ_IDS[*]}"
  fi
fi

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

verify_commit_version() {
  local repo_dir="$1"
  local commit_ref="$2"
  local expected="$3"
  local tauri_ver
  tauri_ver="$(git -C "$repo_dir" show "${commit_ref}:src-tauri/tauri.conf.json" | node -e "const d = JSON.parse(require('fs').readFileSync(0,'utf8')); console.log(d.version);")"
  if [[ "$tauri_ver" != "$expected" ]]; then
    echo "ERROR: Refusing to tag v${expected} on commit ${commit_ref}: src-tauri/tauri.conf.json has version '${tauri_ver}' (expected '${expected}')." >&2
    exit 1
  fi
  for rel in src-tauri/Cargo.toml crates/media-shack-core/Cargo.toml crates/media-shack-gpui/Cargo.toml; do
    local pkg_ver
    pkg_ver="$(git -C "$repo_dir" show "${commit_ref}:${rel}" | node -e "const s = require('fs').readFileSync(0,'utf8'); const m = s.match(/\[package\][\s\S]*?^version\s*=\s*\"([^\"]+)\"/m); console.log(m ? m[1] : '');")"
    if [[ "$pkg_ver" != "$expected" ]]; then
      echo "ERROR: Refusing to tag v${expected} on commit ${commit_ref}: ${rel} has version '${pkg_ver}' (expected '${expected}')." >&2
      exit 1
    fi
  done
}

ensure_macos_ffmpeg_sidecars() {
  local dest_macos_dir="$1"
  local existing_backup_dir="${2:-}"
  [[ "$(uname -s)" == "Darwin" ]] || return 0
  mkdir -p "$dest_macos_dir"

  local arch mr_arch rust_target
  arch="$(uname -m)"
  if [[ "$arch" == "arm64" ]]; then
    mr_arch="arm64"
    rust_target="aarch64-apple-darwin"
  else
    mr_arch="amd64"
    rust_target="x86_64-apple-darwin"
  fi

  local cache_dir="${CARGO_TARGET_DIR:-$HOME/Library/Caches/media-shack/target}/bundled-tools/$arch"
  mkdir -p "$cache_dir"

  for tool in ffmpeg ffprobe; do
    local dest_bin="$dest_macos_dir/$tool"
    if [[ -x "$dest_bin" ]]; then
      continue
    fi
    if [[ -n "$existing_backup_dir" && -x "$existing_backup_dir/$tool" ]]; then
      cp -p "$existing_backup_dir/$tool" "$dest_bin"
      chmod +x "$dest_bin"
      continue
    fi
    local repo_sidecar="$ROOT_DIR/src-tauri/binaries/${tool}-${rust_target}"
    if [[ -x "$repo_sidecar" ]]; then
      cp -p "$repo_sidecar" "$dest_bin"
      chmod +x "$dest_bin"
      continue
    fi
    local cached_bin="$cache_dir/$tool"
    if [[ ! -x "$cached_bin" ]]; then
      echo "Fetching static macOS $tool sidecar for $APP_NAME ($mr_arch)..."
      local zip_tmp="$cache_dir/${tool}.zip"
      local ext_tmp="$cache_dir/${tool}_extract"
      rm -rf "$ext_tmp" "$zip_tmp"
      mkdir -p "$ext_tmp"
      if curl -fsSL -o "$zip_tmp" "https://ffmpeg.martin-riedl.de/redirect/latest/macos/${mr_arch}/snapshot/${tool}.zip" \
        && unzip -j -o -q "$zip_tmp" -d "$ext_tmp" \
        && [[ -f "$ext_tmp/$tool" ]]; then
        chmod +x "$ext_tmp/$tool"
        xattr -cr "$ext_tmp/$tool" 2>/dev/null || true
        if "$ext_tmp/$tool" -version >/dev/null 2>&1; then
          mv "$ext_tmp/$tool" "$cached_bin"
        fi
      fi
      rm -rf "$ext_tmp" "$zip_tmp"
    fi
    if [[ -x "$cached_bin" ]]; then
      cp -p "$cached_bin" "$dest_bin"
      chmod +x "$dest_bin"
    else
      echo "WARNING: Could not bundle $tool into $dest_macos_dir; app will fall back to external PATH." >&2
    fi
  done
}

install_app_bundle() {
  local bundle_path="$1"
  local backup_sidecars=""
  if [[ -d "$INSTALL_PATH/Contents/MacOS" ]]; then
    backup_sidecars="$(mktemp -d /tmp/media-shack-sidecars.XXXXXX)"
    for tool in ffmpeg ffprobe; do
      if [[ -x "$INSTALL_PATH/Contents/MacOS/$tool" ]]; then
        cp -p "$INSTALL_PATH/Contents/MacOS/$tool" "$backup_sidecars/$tool"
      fi
    done
  fi
  if [[ -d "$INSTALL_PATH" ]]; then
    rm -rf "$INSTALL_PATH"
  fi
  cp -R "$bundle_path" "$INSTALL_PATH"
  ensure_macos_ffmpeg_sidecars "$INSTALL_PATH/Contents/MacOS" "$backup_sidecars"
  if [[ -n "$backup_sidecars" ]]; then
    rm -rf "$backup_sidecars"
  fi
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

install_gpui_app_bundle() {
  local build_dir="$1"
  local ver="${2:-}"
  [[ "$(uname -s)" == "Darwin" ]] || return 0

  local rel_dir="$CARGO_TARGET_DIR/release"
  local gpui_bin="$rel_dir/media-shack-gpui"
  if [[ ! -x "$gpui_bin" ]]; then
    echo "ERROR: Expected GPUI release binary not found at: $gpui_bin" >&2
    return 1
  fi

  if [[ -z "$ver" ]]; then
    ver="$(node -p "require('$build_dir/src-tauri/tauri.conf.json').version" 2>/dev/null || echo "0.0.0")"
  fi

  local backup_sidecars=""
  if [[ -d "$GPUI_INSTALL_PATH/Contents/MacOS" || -d "$INSTALL_PATH/Contents/MacOS" ]]; then
    backup_sidecars="$(mktemp -d /tmp/media-shack-gpui-sidecars.XXXXXX)"
    for tool in ffmpeg ffprobe; do
      if [[ -x "$GPUI_INSTALL_PATH/Contents/MacOS/$tool" ]]; then
        cp -p "$GPUI_INSTALL_PATH/Contents/MacOS/$tool" "$backup_sidecars/$tool"
      elif [[ -x "$INSTALL_PATH/Contents/MacOS/$tool" ]]; then
        cp -p "$INSTALL_PATH/Contents/MacOS/$tool" "$backup_sidecars/$tool"
      fi
    done
  fi

  local stage_root="$(mktemp -d /tmp/media-shack-gpui-bundle.XXXXXX)"
  local stage_app="$stage_root/$GPUI_APP_NAME"
  mkdir -p "$stage_app/Contents/MacOS" "$stage_app/Contents/Resources" "$stage_app/Contents/Resources/workers" "$stage_app/Contents/Frameworks"

  cp "$gpui_bin" "$stage_app/Contents/MacOS/media-shack-gpui"
  chmod +x "$stage_app/Contents/MacOS/media-shack-gpui"
  if [[ -x "$rel_dir/video-recover" ]]; then
    cp "$rel_dir/video-recover" "$stage_app/Contents/MacOS/video-recover"
    chmod +x "$stage_app/Contents/MacOS/video-recover"
  fi

  ensure_macos_ffmpeg_sidecars "$stage_app/Contents/MacOS" "$backup_sidecars"
  if [[ -n "$backup_sidecars" ]]; then
    rm -rf "$backup_sidecars"
  fi

  if [[ -f "$build_dir/workers/ml_worker.py" ]]; then
    cp "$build_dir/workers/ml_worker.py" "$stage_app/Contents/Resources/workers/ml_worker.py"
  fi
  if [[ -f "$build_dir/src-tauri/icons/icon.icns" ]]; then
    cp "$build_dir/src-tauri/icons/icon.icns" "$stage_app/Contents/Resources/icon.icns"
  fi

  if [[ -f "$ROOT_DIR/src-tauri/binaries/libmpv/libmpv.2.dylib" ]]; then
    cp -R "$ROOT_DIR/src-tauri/binaries/libmpv/." "$stage_app/Contents/Frameworks/"
  elif [[ -f "$ROOT_DIR/crates/media-shack-gpui/vendor/libmpv/libmpv.2.dylib" ]]; then
    cp -R "$ROOT_DIR/crates/media-shack-gpui/vendor/libmpv/." "$stage_app/Contents/Frameworks/"
  elif [[ -x "$build_dir/scripts/bundle-libmpv-macos.sh" ]]; then
    bash "$build_dir/scripts/bundle-libmpv-macos.sh" "$stage_app/Contents/Frameworks" || true
  fi

  cat > "$stage_app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleDisplayName</key><string>Media Shack GPUI</string>
  <key>CFBundleExecutable</key><string>media-shack-gpui</string>
  <key>CFBundleIconFile</key><string>icon.icns</string>
  <key>CFBundleIdentifier</key><string>com.mediashack.gpui</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>Media Shack GPUI</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${ver}</string>
  <key>CFBundleVersion</key><string>${ver}</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
EOF

  if [[ -d "$GPUI_INSTALL_PATH" ]]; then
    rm -rf "$GPUI_INSTALL_PATH"
  fi
  cp -R "$stage_app" "$GPUI_INSTALL_PATH"
  rm -rf "$stage_root"

  xattr -cr "$GPUI_INSTALL_PATH"
  codesign --force --deep --sign - "$GPUI_INSTALL_PATH" >/dev/null 2>&1 || true
  echo "Installed to $GPUI_INSTALL_PATH"

  if [[ "$RELAUNCH" == true ]]; then
    pkill -x "media-shack-gpui" 2>/dev/null || true
    sleep 0.5
    open "$GPUI_INSTALL_PATH"
    echo "Relaunched $GPUI_APP_NAME"
  elif pgrep -x "media-shack-gpui" >/dev/null 2>&1; then
    echo "Note: Media Shack GPUI is currently running — quit and reopen it to use the newly installed build."
  fi
}

install_dev_app_bundles() {
  local build_dir="$1"
  if [[ "$INSTALL_DEV_APPS" != true || "$(uname -s)" != "Darwin" ]]; then
    return 0
  fi
  echo "Updating macOS Dev app bundles (~/Applications/Media Shack Dev.app & Media Shack GPUI Dev.app)..."
  bash "$build_dir/scripts/dev-app.sh" --all --release --no-launch
}

cancel_ci_runs_for_commit() {
  local commit_sha="$1"
  local tag="$2"
  echo "Local release build failed for ${tag} (${commit_sha:0:7}); canceling triggered GitHub Actions CI run(s)..." >&2
  if ! command -v gh >/dev/null 2>&1; then
    echo "WARNING: 'gh' CLI not found; please cancel GitHub Actions runs for ${tag} (${commit_sha:0:7}) manually." >&2
    return 0
  fi

  local canceled_any=0
  local attempt
  for attempt in 1 2 3 4 5; do
    local run_ids
    run_ids="$(gh run list --commit "$commit_sha" --limit 20 --json databaseId,status --jq '.[] | select(.status != "completed") | .databaseId' 2>/dev/null || true)"
    if [[ -n "$run_ids" ]]; then
      while IFS= read -r run_id; do
        [[ -z "$run_id" ]] && continue
        if gh run cancel "$run_id" >/dev/null 2>&1; then
          echo "Canceled GitHub Actions run ${run_id} for ${tag} (${commit_sha:0:7})." >&2
          canceled_any=1
        else
          echo "WARNING: Failed to cancel GitHub Actions run ${run_id}." >&2
        fi
      done <<< "$run_ids"
      if (( canceled_any == 1 )); then
        return 0
      fi
    fi
    sleep 2
  done

  if (( canceled_any == 0 )); then
    echo "No active GitHub Actions runs found to cancel for ${tag} (${commit_sha:0:7})." >&2
  fi
}

kill_build_tree() {
  local root_pid="$1"
  local sig="${2:-TERM}"
  [[ -n "$root_pid" ]] || return 0
  if command -v pgrep >/dev/null 2>&1; then
    local child
    while IFS= read -r child; do
      [[ -n "$child" ]] && kill_build_tree "$child" "$sig"
    done < <(pgrep -P "$root_pid" 2>/dev/null || true)
  fi
  kill "-$sig" "$root_pid" 2>/dev/null || true
}

# Runs the local release build (skipping local tests — let CI run tests) in $work_dir
# while watching the triggered GitHub Actions CI run(s) for $commit_sha. If remote CI
# fails first, aborts the local build immediately and cancels any remaining remote jobs.
run_local_build_with_ci_watch() {
  local work_dir="$1"
  local commit_sha="$2"
  local tag="$3"

  (
    cd "$work_dir" \
      && npm run check \
      && npm run build \
      && cargo tauri build --bundles app -- -p media-shack -p media-shack-gpui
  ) &
  local build_pid=$!
  local ci_failed=0
  local poll_tick=0

  while kill -0 "$build_pid" 2>/dev/null; do
    sleep 3
    poll_tick=$((poll_tick + 3))
    if (( poll_tick >= 15 )) && command -v gh >/dev/null 2>&1; then
      poll_tick=0
      local failed_run
      failed_run="$(gh run list --commit "$commit_sha" --limit 10 --json databaseId,status,conclusion --jq '.[] | select(.conclusion == "failure" or .conclusion == "cancelled") | "\(.databaseId):\(.conclusion)"' 2>/dev/null | head -n 1 || true)"
      if [[ -n "$failed_run" ]]; then
        echo "Remote GitHub Actions CI already ended (${failed_run}) for ${tag} (${commit_sha:0:7}); aborting local build!" >&2
        ci_failed=1
        kill_build_tree "$build_pid" TERM
        sleep 1
        if kill -0 "$build_pid" 2>/dev/null; then
          kill_build_tree "$build_pid" KILL
        fi
        break
      fi
    fi
  done

  local build_exit=0
  if wait "$build_pid" 2>/dev/null; then
    build_exit=0
  else
    build_exit=$?
  fi

  if (( ci_failed == 1 )); then
    cancel_ci_runs_for_commit "$commit_sha" "$tag"
    return 1
  fi
  return "$build_exit"
}

prune_cargo_artifacts() {
  local target_dir="${CARGO_TARGET_DIR:-}"
  local ver="${1:-}"
  local sweep_hours="${CARGO_SWEEP_HOURS:-12}"
  local max_gb="${CARGO_TARGET_MAX_GB:-24}"

  [[ -n "$target_dir" && -d "$target_dir" ]] || return 0

  # 1. Always drop previous-version app bundles & stale release incremental graphs
  rm -rf "$target_dir/release/bundle" "$target_dir/release/incremental"

  # 2. Per-crate stale-hash sweep:
  # For every crate stem in debug/release deps/, build/, and incremental/, ALWAYS keep
  # the newest compiled hash (so unchanged 3rd-party crates like gpui-pre/tract-onnx
  # stay cached indefinitely), and remove only superseded older hashes untouched for
  # > sweep_hours (default: 12h), plus superseded workspace media_shack* hashes.
  if [[ "$sweep_hours" =~ ^[0-9]+$ ]] && (( sweep_hours > 0 )); then
    node -e '
      const fs = require("fs");
      const path = require("path");
      const targetDir = process.argv[1];
      const cutoffMs = Date.now() - Number(process.argv[2]) * 3600 * 1000;
      let removedCount = 0;
      let removedBytes = 0;

      const sizeOf = (p) => {
        try {
          const st = fs.lstatSync(p);
          if (!st.isDirectory()) return st.size;
          let sum = 0;
          for (const e of fs.readdirSync(p)) sum += sizeOf(path.join(p, e));
          return sum;
        } catch { return 0; }
      };

      const rmSafe = (p) => {
        const sz = sizeOf(p);
        try {
          fs.rmSync(p, { recursive: true, force: true });
          removedCount++;
          removedBytes += sz;
        } catch {}
      };

      // Group entries by (stem, ext) -> Map<hash, { mtime, paths[] }>
      const sweepHashedDir = (dir, isDirEntries) => {
        if (!fs.existsSync(dir)) return;
        const groups = new Map();
        for (const name of fs.readdirSync(dir)) {
          const full = path.join(dir, name);
          let st;
          try { st = fs.lstatSync(full); } catch { continue; }
          if (isDirEntries && !st.isDirectory()) continue;
          // Match <stem>-<16-hex-hash><optional-ext>
          const m = name.match(/^(.+?)-([0-9a-f]{16})(\..+)?$/);
          if (!m) continue;
          const stem = m[1];
          const hash = m[2];
          const gKey = stem;
          if (!groups.has(gKey)) groups.set(gKey, new Map());
          const byHash = groups.get(gKey);
          if (!byHash.has(hash)) byHash.set(hash, { mtime: st.mtimeMs, paths: [] });
          const rec = byHash.get(hash);
          if (st.mtimeMs > rec.mtime) rec.mtime = st.mtimeMs;
          rec.paths.push(full);
        }

        for (const [stem, byHash] of groups) {
          if (byHash.size <= 1) continue; // Always keep the single active hash for each crate
          const ranked = [...byHash.entries()].sort((a, b) => b[1].mtime - a[1].mtime);
          const isWorkspace = /media[_-]shack/.test(stem);
          // Keep newest hash; remove older superseded hashes if > cutoffMs (or immediately for workspace crates)
          for (let i = 1; i < ranked.length; i++) {
            const [, rec] = ranked[i];
            if (isWorkspace || rec.mtime < cutoffMs) {
              for (const p of rec.paths) rmSafe(p);
            }
          }
        }
      };

      for (const profile of ["debug", "release", "release-fast"]) {
        sweepHashedDir(path.join(targetDir, profile, "deps"), false);
        sweepHashedDir(path.join(targetDir, profile, "build"), true);
        sweepHashedDir(path.join(targetDir, profile, "incremental"), true);
        // Inside each active incremental/<crate>-<hash>/ dir, also prune old session dirs > cutoffMs (keeping newest)
        const incRoot = path.join(targetDir, profile, "incremental");
        if (fs.existsSync(incRoot)) {
          for (const crateDir of fs.readdirSync(incRoot)) {
            const fullCrate = path.join(incRoot, crateDir);
            let st;
            try { st = fs.lstatSync(fullCrate); } catch { continue; }
            if (!st.isDirectory()) continue;
            const sessions = [];
            for (const s of fs.readdirSync(fullCrate)) {
              if (!s.startsWith("s-")) continue;
              const sf = path.join(fullCrate, s);
              try {
                const sst = fs.lstatSync(sf);
                sessions.push({ path: sf, mtime: sst.mtimeMs });
              } catch {}
            }
            if (sessions.length > 1) {
              sessions.sort((a, b) => b.mtime - a.mtime);
              for (let i = 1; i < sessions.length; i++) {
                if (sessions[i].mtime < cutoffMs) rmSafe(sessions[i].path);
              }
            }
          }
        }
      }

      if (removedCount > 0) {
        const mb = (removedBytes / (1024 * 1024)).toFixed(1);
        console.log(`Swept ${removedCount} stale Cargo artifact(s) older than ${process.argv[2]}h (${mb} MiB reclaimed; active module caches kept).`);
      }
    ' "$target_dir" "$sweep_hours"
  fi

  # 3. Last-resort safety net only if target dir STILL exceeds max_gb GiB after stale-hash sweep
  if [[ "$max_gb" =~ ^[0-9]+$ ]] && (( max_gb > 0 )); then
    local size_mb
    size_mb="$(du -sm "$target_dir" 2>/dev/null | awk '{print $1}')"
    if [[ "$size_mb" =~ ^[0-9]+$ ]] && (( size_mb >= max_gb * 1024 )); then
      if [[ -d "$target_dir/debug" ]]; then
        echo "Removing unused debug Cargo target cache (${size_mb} MiB >= ${max_gb} GiB; keeping release deps)..."
        rm -rf "$target_dir/debug"
        size_mb="$(du -sm "$target_dir" 2>/dev/null | awk '{print $1}')"
      fi
      if [[ "$size_mb" =~ ^[0-9]+$ ]] && (( size_mb >= max_gb * 1024 )); then
        echo "Cleaning release Cargo target cache (${size_mb} MiB >= ${max_gb} GiB)..."
        cargo clean --release
      fi
    fi
  fi
}

# Read current version from HEAD when using --files (so concurrent dirty edits in working tree
# never distort the version), or from working tree otherwise.
if (( ${#SCOPED_FILES[@]} > 0 )) && [[ "$LOCAL_ONLY" == false ]]; then
  CURRENT_VERSION="$(git show HEAD:src-tauri/tauri.conf.json | node -e "const d = JSON.parse(require('fs').readFileSync(0,'utf8')); console.log(d.version);")"
else
  CURRENT_VERSION="$(node -p "require('./src-tauri/tauri.conf.json').version")"
fi

if [[ "$LOCAL_ONLY" == true ]]; then
  echo "Building and installing Media Shack + Media Shack GPUI v${CURRENT_VERSION} locally..."
  prune_cargo_artifacts ""
  npm run check
  npm run build
  cargo tauri build --bundles app -- -p media-shack -p media-shack-gpui
  install_app_bundle "$CARGO_TARGET_DIR/release/bundle/macos/$APP_NAME"
  install_gpui_app_bundle "$ROOT_DIR" "$CURRENT_VERSION"
  install_dev_app_bundles "$ROOT_DIR"
  echo "Done! Installed Media Shack + Media Shack GPUI v${CURRENT_VERSION} locally."
  exit 0
fi

if [[ -z "$NEW_VERSION" ]]; then
  LATEST_TAG_VER="$(git tag --sort=-v:refname | grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' | head -n 1 | sed 's/^v//' || true)"
  BASE_VERSION="$(node -e '
    const parse = (v) => (v || "0.0.0").split(".").map((n) => parseInt(n, 10) || 0);
    const a = parse(process.argv[1]);
    const b = parse(process.argv[2]);
    for (let i = 0; i < 3; i++) {
      if (a[i] !== b[i]) { console.log(a[i] > b[i] ? process.argv[1] : process.argv[2]); process.exit(0); }
    }
    console.log(process.argv[1]);
  ' "$CURRENT_VERSION" "$LATEST_TAG_VER")"
  IFS='.' read -r MAJOR MINOR PATCH <<< "$BASE_VERSION"
  NEW_VERSION="${MAJOR}.${MINOR}.$((PATCH + 1))"
fi
TAG="v${NEW_VERSION}"
if git rev-parse -q --verify "refs/tags/${TAG}" >/dev/null 2>&1; then
  echo "ERROR: Tag ${TAG} already exists. Pass a newer version number explicitly." >&2
  exit 1
fi
echo "Releasing Media Shack: ${CURRENT_VERSION} -> ${NEW_VERSION} (${TAG})"

# ============================================================================
# Scoped isolated-worktree release (--files ...):
# Commits, tags, and pushes ONLY the specified files on top of HEAD first to
# trigger CI immediately, then runs the local build & install. If the local
# build fails, any triggered GitHub Actions CI run(s) for that commit are
# canceled automatically.
# ============================================================================
if (( ${#SCOPED_FILES[@]} > 0 )); then
  echo "Scoped release mode (${#SCOPED_FILES[@]} files) — preparing isolated worktree..."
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

  COMMIT_MSG="${TAG}: ${RELEASE_NOTES}"
  CO_AUTHOR_BLOCK=""
  if (( ${#CO_AUTHOR_MODELS[@]} > 0 )); then
    SEEN_MODELS="|"
    for m in "${CO_AUTHOR_MODELS[@]}"; do
      m_trim="$(printf '%s' "$m" | sed 's/^[[:space:]]*//;s/[[:space:]]*$//')"
      [[ -z "$m_trim" ]] && continue
      [[ "$SEEN_MODELS" == *"|${m_trim}|"* ]] && continue
      SEEN_MODELS+="${m_trim}|"
      if [[ "$m_trim" == *"<"*">"* ]]; then
        t_val="$m_trim"
      else
        m_slug="$(printf '%s' "$m_trim" | tr '[:upper:]' '[:lower:]' | sed 's/[^a-z0-9]/-/g; s/-\+/-/g; s/^-//; s/-$//')"
        [[ -z "$m_slug" ]] && m_slug="agent"
        t_val="${m_trim} <${m_slug}@users.noreply.github.com>"
      fi
      CO_AUTHOR_BLOCK+="${CO_AUTHOR_BLOCK:+$'\n'}Co-authored-by: ${t_val}"
    done
  fi
  git -C "$WT_DIR" add -A
  if ! git -C "$WT_DIR" diff --cached --quiet; then
    if [[ -n "$CO_AUTHOR_BLOCK" ]]; then
      git -C "$WT_DIR" commit --no-verify -m "$COMMIT_MSG" -m "$CO_AUTHOR_BLOCK" >/dev/null
    else
      git -C "$WT_DIR" commit --no-verify -m "$COMMIT_MSG" >/dev/null
    fi
  fi
  NEW_COMMIT="$(git -C "$WT_DIR" rev-parse HEAD)"
  verify_commit_version "$WT_DIR" "$NEW_COMMIT" "$NEW_VERSION"

  git -C "$WT_DIR" tag -af "$TAG" -m "$TAG_NOTES"

  git -C "$WT_DIR" push origin "${NEW_COMMIT}:refs/heads/main"
  git -C "$WT_DIR" push origin "$TAG"
  PUSHED_COMMIT="$NEW_COMMIT"
  record_pushed_release "$TAG" "$NEW_COMMIT" false

  # Advance local main ref to match origin/main and refresh index without clobbering
  # other agents' uncommitted working-tree edits.
  git update-ref refs/heads/main "$NEW_COMMIT"
  bump_version_files "$ROOT_DIR" "$NEW_VERSION"
  git reset --mixed HEAD >/dev/null

  echo "Pushed ${TAG} (scoped commit ${NEW_COMMIT:0:7}) and triggered CI; starting local build..."
  prune_cargo_artifacts "$NEW_VERSION"

  # Reuse host node_modules and external Cargo target cache for fast incremental builds
  ln -s "$ROOT_DIR/node_modules" "$WT_DIR/node_modules"
  export CARGO_TARGET_DIR

  if ! run_local_build_with_ci_watch "$WT_DIR" "$NEW_COMMIT" "$TAG"; then
    rm -f "$WT_DIR/node_modules"
    cancel_ci_runs_for_commit "$NEW_COMMIT" "$TAG"
    exit 1
  fi

  # Remove symlink before cleanup
  rm -f "$WT_DIR/node_modules"

  if ! install_app_bundle "$CARGO_TARGET_DIR/release/bundle/macos/$APP_NAME"; then
    cancel_ci_runs_for_commit "$NEW_COMMIT" "$TAG"
    exit 1
  fi

  if ! install_gpui_app_bundle "$WT_DIR" "$NEW_VERSION"; then
    cancel_ci_runs_for_commit "$NEW_COMMIT" "$TAG"
    exit 1
  fi

  if ! install_dev_app_bundles "$WT_DIR"; then
    cancel_ci_runs_for_commit "$NEW_COMMIT" "$TAG"
    exit 1
  fi

  echo "Done! Released ${TAG} (scoped commit ${NEW_COMMIT:0:7})."
  exit 0
fi

# ============================================================================
# Standard full-tree release (when no --files filter is provided):
# Commits, tags, and pushes first to trigger CI immediately, then runs the
# local build & install (canceling triggered CI run(s) if the local build fails).
# ============================================================================
bump_version_files "$ROOT_DIR" "$NEW_VERSION"

CO_AUTHOR_BLOCK=""
if (( ${#CO_AUTHOR_MODELS[@]} > 0 )); then
  SEEN_MODELS="|"
  for m in "${CO_AUTHOR_MODELS[@]}"; do
    m_trim="$(printf '%s' "$m" | sed 's/^[[:space:]]*//;s/[[:space:]]*$//')"
    [[ -z "$m_trim" ]] && continue
    [[ "$SEEN_MODELS" == *"|${m_trim}|"* ]] && continue
    SEEN_MODELS+="${m_trim}|"
    if [[ "$m_trim" == *"<"*">"* ]]; then
      t_val="$m_trim"
    else
      m_slug="$(printf '%s' "$m_trim" | tr '[:upper:]' '[:lower:]' | sed 's/[^a-z0-9]/-/g; s/-\+/-/g; s/^-//; s/-$//')"
      [[ -z "$m_slug" ]] && m_slug="agent"
      t_val="${m_trim} <${m_slug}@users.noreply.github.com>"
    fi
    CO_AUTHOR_BLOCK+="${CO_AUTHOR_BLOCK:+$'\n'}Co-authored-by: ${t_val}"
  done
fi
git add -A
if ! git diff --cached --quiet; then
  if [[ -n "$CO_AUTHOR_BLOCK" ]]; then
    git commit --no-verify -m "${TAG}: ${RELEASE_NOTES}" -m "$CO_AUTHOR_BLOCK"
  else
    git commit --no-verify -m "${TAG}: ${RELEASE_NOTES}"
  fi
fi
NEW_COMMIT="$(git rev-parse HEAD)"
verify_commit_version "$ROOT_DIR" "$NEW_COMMIT" "$NEW_VERSION"

git tag -af "$TAG" -m "$TAG_NOTES"
git push origin main
git push origin "$TAG"
PUSHED_COMMIT="$NEW_COMMIT"
record_pushed_release "$TAG" "$NEW_COMMIT" false

echo "Pushed ${TAG} (${NEW_COMMIT:0:7}) and triggered CI; starting local build..."
prune_cargo_artifacts "$NEW_VERSION"

if ! run_local_build_with_ci_watch "$ROOT_DIR" "$NEW_COMMIT" "$TAG"; then
  cancel_ci_runs_for_commit "$NEW_COMMIT" "$TAG"
  exit 1
fi

if ! install_app_bundle "$CARGO_TARGET_DIR/release/bundle/macos/$APP_NAME"; then
  cancel_ci_runs_for_commit "$NEW_COMMIT" "$TAG"
  exit 1
fi

if ! install_gpui_app_bundle "$ROOT_DIR" "$NEW_VERSION"; then
  cancel_ci_runs_for_commit "$NEW_COMMIT" "$TAG"
  exit 1
fi

if ! install_dev_app_bundles "$ROOT_DIR"; then
  cancel_ci_runs_for_commit "$NEW_COMMIT" "$TAG"
  exit 1
fi

echo "Done! Released ${TAG}."
