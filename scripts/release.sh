#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

APP_NAME="Media Shack.app"
BUNDLE_PATH="$ROOT_DIR/src-tauri/target/release/bundle/macos/$APP_NAME"
INSTALL_PATH="/Applications/$APP_NAME"

CURRENT_VERSION="$(node -p "require('./src-tauri/tauri.conf.json').version")"

if [[ $# -ge 1 ]]; then
  NEW_VERSION="${1#v}"
else
  IFS='.' read -r MAJOR MINOR PATCH <<< "$CURRENT_VERSION"
  NEW_VERSION="${MAJOR}.${MINOR}.$((PATCH + 1))"
fi

TAG="v${NEW_VERSION}"
echo "Releasing Media Shack: ${CURRENT_VERSION} -> ${NEW_VERSION} (${TAG})"

# 1. Bump version in tauri.conf.json and Cargo.toml
node -e "
  const fs = require('fs');
  const conf = JSON.parse(fs.readFileSync('src-tauri/tauri.conf.json', 'utf8'));
  conf.version = '${NEW_VERSION}';
  fs.writeFileSync('src-tauri/tauri.conf.json', JSON.stringify(conf, null, 2) + '\n');
"
sed -i '' "s/^version = \"${CURRENT_VERSION}\"/version = \"${NEW_VERSION}\"/" src-tauri/Cargo.toml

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

# 5. Commit, tag, and push to main
git add -A
if ! git diff --cached --quiet; then
  git commit -m "${TAG}: release ${NEW_VERSION}"
fi
git tag -f "$TAG"
git push origin main
git push origin "$TAG"

echo "Done! Released ${TAG}."
