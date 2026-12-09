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

usage() {
  cat <<'EOF'
Usage: ./scripts/dev-app.sh [options]

Wraps the compiled local `media-shack` (Tauri) or `media-shack-gpui` (GPUI) binary
into an isolated dev `.app` bundle under `~/Applications/` so macOS LaunchServices
and Computer Use can target it without touching `/Applications/Media Shack.app`:
  - Tauri (default): ~/Applications/Media Shack Dev.app       (com.mediashack.desktop.dev)
  - GPUI (--gpui):   ~/Applications/Media Shack GPUI Dev.app  (com.mediashack.gpui.dev)

Options:
  --tauri        Wrap the Tauri UI binary (media-shack, default)
  --gpui         Wrap the GPUI binary (media-shack-gpui)
  --release      Use target/release/<bin> (default; self-contained with built ui/dist)
  --debug        Use target/debug/<bin> (explicit opt-in; Tauri debug expects Vite on :5173)
  -b, --build    Rebuild before updating the .app bundle
  --no-launch    Create/update the .app bundle without launching it
  -h, --help     Show this help message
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

if [[ "$TARGET_APP" == "gpui" ]]; then
  PKG_NAME="media-shack-gpui"
  BIN_NAME="media-shack-gpui"
  BUNDLE_DISPLAY_NAME="Media Shack GPUI Dev"
  BUNDLE_ID="com.mediashack.gpui.dev"
  EXEC_NAME="media-shack-gpui-dev"
else
  PKG_NAME="media-shack"
  BIN_NAME="media-shack"
  BUNDLE_DISPLAY_NAME="Media Shack Dev"
  BUNDLE_ID="com.mediashack.desktop.dev"
  EXEC_NAME="media-shack-dev"
fi

BIN_PATH="$CARGO_TARGET_DIR/$PROFILE/$BIN_NAME"

if [[ "$FORCE_BUILD" -eq 1 || ! -x "$BIN_PATH" ]]; then
  if [[ "$TARGET_APP" == "tauri" && "$PROFILE" == "release" ]]; then
    echo "Building Tauri release binary with embedded UI (cargo tauri build --no-bundle)..."
    cargo tauri build --no-bundle
  elif [[ "$PROFILE" == "release" ]]; then
    echo "Building release binary (cargo build --release -p $PKG_NAME)..."
    cargo build --release -p "$PKG_NAME"
  else
    echo "Building debug binary (cargo build -p $PKG_NAME)..."
    cargo build -p "$PKG_NAME"
  fi
fi

if [[ ! -x "$BIN_PATH" ]]; then
  echo "Expected binary not found at: $BIN_PATH" >&2
  exit 1
fi

APP_DIR="$HOME/Applications/${BUNDLE_DISPLAY_NAME}.app"
CONTENTS_DIR="$APP_DIR/Contents"
MACOS_DIR="$CONTENTS_DIR/MacOS"
RESOURCES_DIR="$CONTENTS_DIR/Resources"
FRAMEWORKS_DIR="$CONTENTS_DIR/Frameworks"
EXECUTABLE_PATH="$MACOS_DIR/$EXEC_NAME"

rm -f "$EXECUTABLE_PATH"
mkdir -p "$MACOS_DIR" "$MACOS_DIR/data" "$RESOURCES_DIR"
: > "$MACOS_DIR/portable.flag"

cp "$BIN_PATH" "$EXECUTABLE_PATH"
chmod +x "$EXECUTABLE_PATH"

if [[ -f "$ROOT_DIR/src-tauri/icons/icon.icns" ]]; then
  cp -f "$ROOT_DIR/src-tauri/icons/icon.icns" "$RESOURCES_DIR/icon.icns"
fi

if [[ "$TARGET_APP" == "gpui" && -d "$ROOT_DIR/crates/media-shack-gpui/vendor/libmpv" ]]; then
  mkdir -p "$FRAMEWORKS_DIR"
  cp -Rf "$ROOT_DIR/crates/media-shack-gpui/vendor/libmpv/"*.dylib "$FRAMEWORKS_DIR/" 2>/dev/null || true
fi

VERSION="$(node -p "require('./src-tauri/tauri.conf.json').version" 2>/dev/null || echo "0.0.0-dev")"

cat > "$CONTENTS_DIR/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>${BUNDLE_DISPLAY_NAME}</string>
  <key>CFBundleExecutable</key>
  <string>${EXEC_NAME}</string>
  <key>CFBundleIconFile</key>
  <string>icon.icns</string>
  <key>CFBundleIdentifier</key>
  <string>${BUNDLE_ID}</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>${BUNDLE_DISPLAY_NAME}</string>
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

xattr -cr "$APP_DIR" 2>/dev/null || true

echo "Updated $APP_DIR ($PROFILE binary: $BIN_PATH)"

if [[ "$NO_LAUNCH" -eq 0 ]]; then
  open -a "$APP_DIR"
  echo "Launched ${BUNDLE_DISPLAY_NAME}."
fi
