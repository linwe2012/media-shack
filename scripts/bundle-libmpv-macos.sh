#!/usr/bin/env bash
set -euo pipefail

# Bundles libmpv.2.dylib and its transitive Homebrew dependencies into a self-contained
# directory with rewritten @loader_path install names so media-shack-gpui runs with
# zero external libmpv installation required.
#
# Usage:
#   ./scripts/bundle-libmpv-macos.sh                                 # -> crates/media-shack-gpui/vendor/libmpv
#   ./scripts/bundle-libmpv-macos.sh "path/to/Media Shack.app/Contents/Frameworks"

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
RAW_DEST="${1:-$ROOT_DIR/crates/media-shack-gpui/vendor/libmpv}"
RAW_DEST="${RAW_DEST%/}"
if [[ "$RAW_DEST" == *.app ]]; then
  DEST_DIR="$RAW_DEST/Contents/Frameworks"
else
  DEST_DIR="$RAW_DEST"
fi

SRC_LIB=""
for candidate in \
  "${LIBMPV_PATH:-}" \
  "/opt/homebrew/lib/libmpv.2.dylib" \
  "/usr/local/lib/libmpv.2.dylib" \
  "/Applications/IINA.app/Contents/Frameworks/libmpv.2.dylib"; do
  if [[ -n "$candidate" && -f "$candidate" ]]; then
    SRC_LIB="$candidate"
    break
  fi
done

if [[ -z "$SRC_LIB" ]]; then
  echo "Error: libmpv.2.dylib not found."
  echo "Install it once with: brew install mpv"
  exit 1
fi

mkdir -p "$DEST_DIR"
echo "Bundling libmpv from: $SRC_LIB"
echo "Destination:          $DEST_DIR"

# Recursively copy non-system dylibs (Homebrew / /usr/local / @rpath)
copy_recursive() {
  local src="$1"
  local real_src
  real_src="$(python3 -c 'import os,sys; print(os.path.realpath(sys.argv[1]))' "$src")"
  local base
  base="$(basename "$src")"
  local target="$DEST_DIR/$base"

  if [[ -f "$target" ]]; then
    return 0
  fi

  cp -L "$real_src" "$target"
  chmod 755 "$target"

  local dep
  while IFS= read -r dep; do
    [[ -z "$dep" ]] && continue
    case "$dep" in
      /System/*|/usr/lib/*) continue ;;
    esac
    local resolved=""
    if [[ "$dep" == @* ]]; then
      local dep_base
      dep_base="$(basename "$dep")"
      for search_dir in "$(dirname "$real_src")" "$(dirname "$src")" "/opt/homebrew/lib" "/usr/local/lib" /opt/homebrew/opt/*/lib /usr/local/opt/*/lib; do
        if [[ -f "$search_dir/$dep_base" ]]; then
          resolved="$search_dir/$dep_base"
          break
        fi
      done
    elif [[ -f "$dep" ]]; then
      resolved="$dep"
    fi
    if [[ -n "$resolved" ]]; then
      copy_recursive "$resolved"
    fi
  done < <(otool -L "$target" | tail -n +2 | awk '{print $1}')
}

copy_recursive "$SRC_LIB"

if [[ ! -f "$DEST_DIR/libmpv.2.dylib" ]]; then
  echo "Error: expected $DEST_DIR/libmpv.2.dylib after copy." >&2
  exit 1
fi

# Rewrite install_name and all non-system dependency paths to @loader_path/<base>
for dylib in "$DEST_DIR"/*.dylib; do
  base="$(basename "$dylib")"
  install_name_tool -id "@loader_path/$base" "$dylib" 2>/dev/null || true
  while IFS= read -r dep; do
    [[ -z "$dep" ]] && continue
    case "$dep" in
      /System/*|/usr/lib/*|@loader_path/*) continue ;;
    esac
    dep_base="$(basename "$dep")"
    if [[ -f "$DEST_DIR/$dep_base" ]]; then
      install_name_tool -change "$dep" "@loader_path/$dep_base" "$dylib" 2>/dev/null || true
    fi
  done < <(otool -L "$dylib" | tail -n +2 | awk '{print $1}')
  codesign --force --sign - "$dylib" 2>/dev/null || true
done

echo "Done! Bundled $(ls -1 "$DEST_DIR"/*.dylib | wc -l | tr -d ' ') dylib(s) ($(du -sh "$DEST_DIR" | awk '{print $1}'))."
