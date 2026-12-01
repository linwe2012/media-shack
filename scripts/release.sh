#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

APP_NAME="Media Shack.app"
BUNDLE_PATH="$ROOT_DIR/target/release/bundle/macos/$APP_NAME"
INSTALL_PATH="/Applications/$APP_NAME"

CURRENT_VERSION="$(node -p "require('./src-tauri/tauri.conf.json').version")"
NEW_VERSION=""
RELEASE_NOTES=""
LOCAL_ONLY=false
RELAUNCH=false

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

if [[ "$LOCAL_ONLY" == true ]]; then
  echo "Building and installing Media Shack v${CURRENT_VERSION} locally..."
else
  if [[ -z "$NEW_VERSION" ]]; then
    IFS='.' read -r MAJOR MINOR PATCH <<< "$CURRENT_VERSION"
    NEW_VERSION="${MAJOR}.${MINOR}.$((PATCH + 1))"
  fi

  TAG="v${NEW_VERSION}"
  echo "Releasing Media Shack: ${CURRENT_VERSION} -> ${NEW_VERSION} (${TAG})"

  # 1. Bump version in tauri.conf.json, src-tauri/Cargo.toml, and crates/media-shack-core/Cargo.toml
  node -e "
    const fs = require('fs');
    const ver = '${NEW_VERSION}';

    const conf = JSON.parse(fs.readFileSync('src-tauri/tauri.conf.json', 'utf8'));
    conf.version = ver;
    fs.writeFileSync('src-tauri/tauri.conf.json', JSON.stringify(conf, null, 2) + '\n');

    for (const cargoPath of ['src-tauri/Cargo.toml', 'crates/media-shack-core/Cargo.toml']) {
      const src = fs.readFileSync(cargoPath, 'utf8');
      const updated = src.replace(/(\[package\][\s\S]*?^version\s*=\s*\")[^\"]+(\")/m, '\$1' + ver + '\$2');
      if (updated === src && !src.includes('version = \"' + ver + '\"')) {
        throw new Error('Failed to update version in ' + cargoPath);
      }
      fs.writeFileSync(cargoPath, updated);
    }
  "
fi

# 2. Frontend checks & build
npm run check
npm run build

# 3. Build macOS .app bundle
cargo tauri build --bundles app

# 4. Install to /Applications and clear quarantine attributes
if [[ -d "$INSTALL_PATH" ]]; then
  rm -rf "$INSTALL_PATH"
fi
cp -R "$BUNDLE_PATH" "$INSTALL_PATH"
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

if [[ "$LOCAL_ONLY" == true ]]; then
  echo "Done! Installed v${CURRENT_VERSION} locally."
  exit 0
fi

# 5. Commit, tag, and push to main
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
