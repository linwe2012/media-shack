#!/usr/bin/env bash
# GitHub's macos-15 ARM image defaults to Xcode 16.4; it also ships Xcode
# 26.3, which supports macOS 15 and provides the macOS 26.2 SDK.
set -euo pipefail

if [[ "${RUNNER_OS:-}" != "macOS" || "$(uname -m)" != "arm64" ]]; then
  echo "::error::Apple Silicon CI requires a hosted ARM64 macOS runner."
  exit 1
fi

: "${GITHUB_ENV:?Must run inside GitHub Actions}"
export DEVELOPER_DIR=/Applications/Xcode_26.3.app/Contents/Developer
if [[ ! -d "$DEVELOPER_DIR" ]]; then
  echo "::error::Xcode 26.3 is not installed at $DEVELOPER_DIR."
  exit 1
fi

sdk="$(xcrun --sdk macosx --show-sdk-version)"
if [[ "$sdk" != 26.* ]]; then
  echo "::error::Expected the macOS 26 SDK from Xcode 26.3, found '$sdk'."
  exit 1
fi

sw_vers -productVersion
xcodebuild -version
printf 'macOS SDK: %s\n' "$sdk"
if ! xcrun --sdk macosx metal --version; then
  # Apple ships the shader compiler as an optional component in Xcode 26.
  xcodebuild -downloadComponent metalToolchain
  xcrun --sdk macosx metal --version
fi
printf 'DEVELOPER_DIR=%s\n' "$DEVELOPER_DIR" >> "$GITHUB_ENV"
