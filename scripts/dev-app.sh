#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "scripts/dev-app.sh is only supported on macOS." >&2
  exit 1
fi

if [[ -z "${CARGO_TARGET_DIR:-}" ]]; then
  export CARGO_TARGET_DIR="$HOME/Library/Caches/media-shack/target"
fi

TARGET_APP="tauri"
PROFILE="release"
FORCE_BUILD=0
NO_LAUNCH=0
REMOVE_APPS=0

usage() {
  cat <<'EOF'
Usage: ./scripts/dev-app.sh [options]

Manages isolated dev `.app` bundles under `~/Applications/` so macOS LaunchServices
and Computer Use can target them without touching `/Applications/Media Shack*.app`:
  - Tauri (default): ~/Applications/Media Shack Dev.app       (com.mediashack.desktop.dev)
  - GPUI (--gpui):   ~/Applications/Media Shack GPUI Dev.app  (com.mediashack.gpui.dev)
  - Both (--all):    Builds/updates or removes both bundles together

Options:
  --tauri              Target the Tauri dev bundle (Media Shack Dev.app, default)
  --gpui               Target the GPUI dev bundle (Media Shack GPUI Dev.app)
  --all, --both        Target both Tauri and GPUI dev bundles
  --remove, --delete   Delete the targeted dev `.app` bundle(s) from ~/Applications/
  --release            Use target/release/<bin> (default; self-contained with built ui/dist)
  --debug              Use target/debug/<bin> (explicit opt-in; Tauri debug expects Vite on :5173)
  -b, --build          Rebuild before updating the .app bundle(s)
  --no-launch          Create/update the .app bundle(s) without launching
  -h, --help           Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --tauri)
      TARGET_APP="tauri"
      shift
      ;;
    --gpui)
      TARGET_APP="gpui"
      shift
      ;;
    --all|--both)
      TARGET_APP="all"
      shift
      ;;
    --remove|--delete|--uninstall)
      REMOVE_APPS=1
      shift
      ;;
    --debug)
      PROFILE="debug"
      shift
      ;;
    --release)
      PROFILE="release"
      shift
      ;;
    -b|--build)
      FORCE_BUILD=1
      shift
      ;;
    --no-launch)
      NO_LAUNCH=1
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

remove_dev_app() {
  local app_kind="$1"
  local bundle_display_name exec_name
  if [[ "$app_kind" == "gpui" ]]; then
    bundle_display_name="Media Shack GPUI Dev"
    exec_name="media-shack-gpui-dev"
  else
    bundle_display_name="Media Shack Dev"
    exec_name="media-shack-dev"
  fi

  local app_dir="$HOME/Applications/${bundle_display_name}.app"
  pkill -x "$exec_name" 2>/dev/null || true

  if [[ -d "$app_dir" ]]; then
    local lsregister="/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"
    if [[ -x "$lsregister" ]]; then
      "$lsregister" -u "$app_dir" >/dev/null 2>&1 || true
    fi
    rm -rf "$app_dir"
    echo "Removed $app_dir"
  else
    echo "Not found (already removed): $app_dir"
  fi
}

if [[ "$REMOVE_APPS" -eq 1 ]]; then
  if [[ "$TARGET_APP" == "all" ]]; then
    remove_dev_app "tauri"
    remove_dev_app "gpui"
  else
    remove_dev_app "$TARGET_APP"
  fi
  exit 0
fi

TAURI_BIN="$CARGO_TARGET_DIR/$PROFILE/media-shack"
GPUI_BIN="$CARGO_TARGET_DIR/$PROFILE/media-shack-gpui"

if [[ "$TARGET_APP" == "all" ]]; then
  if [[ "$FORCE_BUILD" -eq 1 || ! -x "$TAURI_BIN" || ! -x "$GPUI_BIN" ]]; then
    if [[ "$PROFILE" == "release" ]]; then
      echo "Building Tauri + GPUI release binaries in parallel (cargo tauri build --no-bundle -- -p media-shack -p media-shack-gpui)..."
      cargo tauri build --no-bundle -- -p media-shack -p media-shack-gpui
    else
      echo "Building Tauri + GPUI debug binaries in parallel (cargo build -p media-shack -p media-shack-gpui)..."
      cargo build -p media-shack -p media-shack-gpui
    fi
  fi
elif [[ "$TARGET_APP" == "tauri" ]]; then
  if [[ "$FORCE_BUILD" -eq 1 || ! -x "$TAURI_BIN" ]]; then
    if [[ "$PROFILE" == "release" ]]; then
      echo "Building Tauri release binary with embedded UI (cargo tauri build --no-bundle)..."
      cargo tauri build --no-bundle
    else
      echo "Building debug binary (cargo build -p media-shack)..."
      cargo build -p media-shack
    fi
  fi
else
  if [[ "$FORCE_BUILD" -eq 1 || ! -x "$GPUI_BIN" ]]; then
    if [[ "$PROFILE" == "release" ]]; then
      echo "Building release binary (cargo build --release -p media-shack-gpui)..."
      cargo build --release -p media-shack-gpui
    else
      echo "Building debug binary (cargo build -p media-shack-gpui)..."
      cargo build -p media-shack-gpui
    fi
  fi
fi

VERSION="$(node -p "require('./src-tauri/tauri.conf.json').version" 2>/dev/null || echo "0.0.0-dev")"

package_dev_app() {
  local app_kind="$1"
  local bin_name bundle_display_name bundle_id exec_name
  if [[ "$app_kind" == "gpui" ]]; then
    bin_name="media-shack-gpui"
    bundle_display_name="Media Shack GPUI Dev"
    bundle_id="com.mediashack.gpui.dev"
    exec_name="media-shack-gpui-dev"
  else
    bin_name="media-shack"
    bundle_display_name="Media Shack Dev"
    bundle_id="com.mediashack.desktop.dev"
    exec_name="media-shack-dev"
  fi

  local bin_path="$CARGO_TARGET_DIR/$PROFILE/$bin_name"
  if [[ ! -x "$bin_path" ]]; then
    echo "Expected binary not found at: $bin_path" >&2
    exit 1
  fi

  local app_dir="$HOME/Applications/${bundle_display_name}.app"
  local contents_dir="$app_dir/Contents"
  local macos_dir="$contents_dir/MacOS"
  local resources_dir="$contents_dir/Resources"
  local frameworks_dir="$contents_dir/Frameworks"
  local executable_path="$macos_dir/$exec_name"

  rm -f "$executable_path"
  mkdir -p "$macos_dir" "$macos_dir/data" "$resources_dir"
  : > "$macos_dir/portable.flag"

  cp "$bin_path" "$executable_path"
  chmod +x "$executable_path"

  if [[ -f "$ROOT_DIR/src-tauri/icons/icon.icns" ]]; then
    cp -f "$ROOT_DIR/src-tauri/icons/icon.icns" "$resources_dir/icon.icns"
  fi

  if [[ "$app_kind" == "gpui" ]]; then
    if [[ -d "$ROOT_DIR/crates/media-shack-gpui/vendor/libmpv" ]]; then
      mkdir -p "$frameworks_dir"
      cp -Rf "$ROOT_DIR/crates/media-shack-gpui/vendor/libmpv/"*.dylib "$frameworks_dir/" 2>/dev/null || true
    elif [[ -d "$ROOT_DIR/src-tauri/binaries/libmpv" ]]; then
      mkdir -p "$frameworks_dir"
      cp -Rf "$ROOT_DIR/src-tauri/binaries/libmpv/"*.dylib "$frameworks_dir/" 2>/dev/null || true
    fi
  fi

  cat > "$contents_dir/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>${bundle_display_name}</string>
  <key>CFBundleExecutable</key>
  <string>${exec_name}</string>
  <key>CFBundleIconFile</key>
  <string>icon.icns</string>
  <key>CFBundleIdentifier</key>
  <string>${bundle_id}</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>${bundle_display_name}</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${VERSION}</string>
  <key>CFBundleVersion</key>
  <string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key>
  <string>12.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
EOF

  xattr -cr "$app_dir" 2>/dev/null || true
  echo "Updated $app_dir ($PROFILE binary: $bin_path)"

  if [[ "$NO_LAUNCH" -eq 0 ]]; then
    open -a "$app_dir"
    echo "Launched ${bundle_display_name}."
  fi
}

if [[ "$TARGET_APP" == "all" ]]; then
  package_dev_app "tauri"
  package_dev_app "gpui"
else
  package_dev_app "$TARGET_APP"
fi
