# Building Media Shack

Media Shack is built with **Tauri 2**, **Rust**, and a **Svelte 5 + TypeScript** frontend (`ui/src/`) built with Vite. Node.js and npm are required for frontend builds.

## Toolchain

- **Node.js:** 22 or later (npm lockfile in `package-lock.json`)
- **Frontend:** Svelte 5, TypeScript, Vite
- `npm run check` checks the full frontend, then checks components and shared modules with implicit `any` and unchecked null access disabled. The two existing controllers still use relaxed checks for those cases.

- Local Rust builds use the stable channel selected in [rust-toolchain.toml](rust-toolchain.toml). See the [release workflow](.github/workflows/build.yml) for its CI toolchain.
- **Tauri CLI:** `cargo-tauri 2.12.6`
- Cargo dependencies are locked in the [workspace lockfile](Cargo.lock).

## Application Icon

The macOS bundle uses the square artwork in `src-tauri/icons/icon.icns`. Windows uses the transparent artwork in `src-tauri/icons/icon.ico`; the PNG icons are transparent as well. The in-app showcase and SVG download use `ui/icons/media-shack.svg`.

The source artwork variants are in `src-tauri/icons/source/`. To regenerate after editing them, run `cargo tauri icon` on each SVG into separate temporary directories, then copy `icon.icns` from the macOS output and `icon.ico`, `icon.png`, `32x32.png`, `64x64.png`, `128x128.png`, and `128x128@2x.png` from the transparent output into `src-tauri/icons/`.

## macOS Clean-Machine Build Recipe (arm64 and x86_64)

1. Install Xcode Command Line Tools:
   ```sh
   xcode-select --install
   ```
2. Install Rust via `rustup`:
   ```sh
   curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
   ```
3. Install the pinned Cargo Tauri CLI:
   ```sh
   cargo install tauri-cli --version 2.12.6 --locked
   ```
4. Install FFmpeg and ffprobe separately (with `libx265` and `libsvtav1`):
   ```sh
   brew install ffmpeg
   ```
   On first launch, Media Shack searches configured tools directories, `/opt/homebrew/bin`, `/usr/local/bin`, `/opt/local/bin`, and trusted `PATH` entries (skipping the current working directory). You can also click **Locate FFmpeg tools** in the app.
5. Run in development or build the native bundle (`.app` and `.dmg`) from the project root:
   ```sh
   npm ci
   cargo tauri dev
   cargo tauri build
   ```
   For public macOS distribution, sign with Developer ID Application and notarize via `xcrun notarytool`.

## Windows 11 x64 Clean-Machine Build Recipe

1. Install **Microsoft C++ Build Tools** (Desktop development with C++ workload) and ensure **Microsoft Edge WebView2 Runtime** is installed (preinstalled on Windows 11).
2. Install Rust via `rustup-init.exe`. Open a shell in the workspace to use its configured toolchain.
3. Install the pinned Cargo Tauri CLI:
   ```powershell
   cargo install tauri-cli --version 2.12.6 --locked
   ```
4. Install FFmpeg and ffprobe (e.g. `winget install Gyan.FFmpeg` or place `ffmpeg.exe` and `ffprobe.exe` in `C:\ffmpeg\bin` or `%LOCALAPPDATA%\Programs\ffmpeg\bin`).
5. Run from the project root:
   ```powershell
   npm ci
   cargo tauri dev
   cargo tauri build
   ```
   The NSIS installer is under `release/bundle/nsis/` in the Cargo target directory for the build. For public Windows releases, Authenticode-sign both the app executable and NSIS installer.

## Running Automated Tests

```sh
cd src-tauri
cargo test
```

## Desktop verification

The [agent implementation and acceptance plan](TEST_PLAN.md) covers testing both desktop editions and recording packaged-build results.
