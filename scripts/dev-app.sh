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

PROFILE="debug"
FORCE_BUILD=0
NO_LAUNCH=0

usage() {
  cat <<'EOF'
Usage: ./scripts/dev-app.sh [options]

Wraps the compiled local `media-shack` binary into `~/Applications/Media Shack Dev.app`
(`com.mediashack.desktop.dev`) so macOS LaunchServices and Computer Use
(`client:open_app("Media Shack Dev")`) can target the dev instance without touching
the installed `/Applications/Media Shack.app`.

Options:
  --debug        Use target/debug/media-shack (default; expects Vite dev server on :5173)
  --release      Use target/release/media-shack (self-contained with built ui/dist)
  -b, --build    Rebuild before updating the .app bundle
  --no-launch    Create/update the .app bundle without launching it
  -h, --help     Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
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

BIN_PATH="$CARGO_TARGET_DIR/$PROFILE/media-shack"

if [[ "$FORCE_BUILD" -eq 1 || ! -x "$BIN_PATH" ]]; then
  if [[ "$PROFILE" == "release" ]]; then
    echo "Building frontend (npm run build)..."
    npm run build
    echo "Building release binary (cargo build --release -p media-shack)..."
    cargo build --release -p media-shack
  else
    echo "Building debug binary (cargo build -p media-shack)..."
    cargo build -p media-shack
  fi
fi

if [[ ! -x "$BIN_PATH" ]]; then
  echo "Expected binary not found at: $BIN_PATH" >&2
  exit 1
fi

APP_DIR="$HOME/Applications/Media Shack Dev.app"
CONTENTS_DIR="$APP_DIR/Contents"
MACOS_DIR="$CONTENTS_DIR/MacOS"
RESOURCES_DIR="$CONTENTS_DIR/Resources"
EXECUTABLE_PATH="$MACOS_DIR/media-shack-dev"

mkdir -p "$MACOS_DIR" "$RESOURCES_DIR"

cp -f "$BIN_PATH" "$EXECUTABLE_PATH"
chmod +x "$EXECUTABLE_PATH"

if [[ -f "$ROOT_DIR/src-tauri/icons/icon.icns" ]]; then
  cp -f "$ROOT_DIR/src-tauri/icons/icon.icns" "$RESOURCES_DIR/icon.icns"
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
  <string>Media Shack Dev</string>
  <key>CFBundleExecutable</key>
  <string>media-shack-dev</string>
  <key>CFBundleIconFile</key>
  <string>icon.icns</string>
  <key>CFBundleIdentifier</key>
  <string>com.mediashack.desktop.dev</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>Media Shack Dev</string>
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

echo "Updated $APP_DIR ($PROFILE binary: $BIN_PATH)"

if [[ "$NO_LAUNCH" -eq 0 ]]; then
  open -a "$APP_DIR"
  echo "Launched Media Shack Dev."
fi
