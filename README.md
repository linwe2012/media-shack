# Media Shack

An all-in-one local desktop media management workstation for **macOS** and **Windows**, built with **Tauri 2**, **Rust**, **Svelte 5**, and **TypeScript**.

Each tab has four workspaces. **Explore** is for browsing and triage, **Transcode** for the encode queue, **Organize** for catalog and file management, and **Repair** for damaged video.

- **Encode Queue Mode:** Drop videos or folders, choose **Archive → Balanced** (`HEVC libx265` or `AV1 libsvtav1`, or `Remux` stream copy), inspect tracks and output paths, preview 15-second clips, and run unattended overnight queues with crash recovery and source-safe Trash cleanup.
- **MP4 Video Repair Mode (`video-recover`):** Diagnose damaged MP4/MOV/MPEG-TS files (`ftyp`, `moov`, `moof`, `mdat`, truncated/corrupt offsets, zero-filled/repetitive regions), analyze optional healthy reference videos (SPS/PPS/VPS, AAC `AudioSpecificConfig`, Quest 2/VR `st3d`/`sv3d` projection tags), run staged lossless container + custom binary H.264/HEVC NAL bitstream recovery, verify SHA-256 non-modification of originals, evaluate every candidate via full FFmpeg decode + contact-sheet thumbnails, and export JSON/Text reports.

---

## Bundled Dependencies & CLI Usage

Prebuilt release installers bundle static `ffmpeg` and `ffprobe` binaries directly alongside Media Shack so users do not need a separate install. When developing from source, Media Shack automatically discovers local tools (`brew install ffmpeg` on macOS, `winget install Gyan.FFmpeg` / BtbN GPL builds on Windows), and optionally leverages `untrunc` if present on `PATH`.

### Standalone CLI (`video-recover`)

```sh
video-recover diagnose broken.mp4 [--json] [--report diag.json]
video-recover recover broken.mp4 --reference healthy.mp4 --output recovered.mp4
video-recover recover broken.mp4 --video-only --deep --timeout-secs 300
video-recover recover broken.mp4 --reference-dir ./references --deep --json
video-recover batch ./damaged --output-dir ./recovered --reference healthy.mp4
```

### Private UI test window (v0.5.4 or later)

**Check the installed version first. Never try this on an older build:** older
binaries ignore unknown flags and may open the regular library. Use a trusted
build and an unlocked desktop. Run **one** command for the edition you want:

```sh
# macOS: -n opens a new process, never an existing library window.
open -n "/Applications/Media Shack.app" --args --ui-test-window
open -n "/Applications/Media Shack GPUI.app" --args --ui-test-window
```

```powershell
# Windows: from the corresponding installed or unpacked application folder.
.\media-shack.exe --ui-test-window
.\media-shack-gpui.exe --ui-test-window
```

Use only `--ui-test-window`, with no file, queue, script, or directory arguments.
For local inspection or Computer Use, target **only** the window titled
`Media Shack UI Test - Tauri - <id>` or `Media Shack UI Test - GPUI - <id>`.
Confirm the visible `UI Test · 226 clips` and `UI Test · Pair` tabs
before interacting. If either the title or tabs are wrong, stop; do not capture
another window or the desktop. To test the picker, open **Playground → Pick
from Video List**, type `Synthetic 226`, or clear the filter and scroll.
The pair shares the first two sources without sharing selection or filters.

Every run creates a new private temporary library, lock, cache, clips and output
directory, even with `MEDIA_SHACK_DATA_DIR` or portable mode configured. Tauri
uses a separate private WebView. The clips are silent two-second generated
animations; initial background poster generation and automatic updates are off.
Native file dialogs, external drops, opening the system player/file manager and
updating the installed app are blocked in this mode. There is no test server,
remote control endpoint or permission change. Quit the test process to discard
its state. A crash or locked files can leave disposable synthetic data in an OS
temporary folder prefixed `media-shack-ui-test-`; a later run never reuses it.

This isolates app data, **not** the operating system. Use synthetic inputs only;
don't enter personal paths, passwords, clipboard contents or network services.
Normal OS permissions and screen-lock rules still apply.

---

## Installing Prebuilt Releases

Download the latest build from **[GitHub Releases (Latest)](../../releases/latest)** (or browse [all releases](../../releases)):

| Platform | Edition | Release Asset | Notes |
| --- | --- | --- | --- |
| **macOS (Apple Silicon / M1–M4)** | Standard (Tauri) | `Media-Shack-v<ver>-macOS-Apple-Silicon-arm64.dmg` | Drag `Media Shack.app` to `/Applications` |
| **macOS (Intel x86_64)** | Standard (Tauri) | `Media-Shack-v<ver>-macOS-Intel-x86_64.dmg` | Drag `Media Shack.app` to `/Applications` |
| **Windows (x64 Installer)** | Standard (Tauri) | `Media-Shack-v<ver>-Windows-x64-setup.exe` | NSIS installer with in-app auto-updater |
| **Windows (x64 Portable)** | Standard (Tauri) | `Media-Shack-v<ver>-Windows-x64-portable.zip` | Unzip and run `media-shack.exe`; stores data in `.\data\` |
| **macOS (Apple Silicon / M1–M4)** | Native GPUI (Alpha) | `Media-Shack-GPUI-v<ver>-Apple-Silicon-macos-arm64.zip` | Unzip `Media Shack GPUI.app` (bundles `libmpv` + FFmpeg) |
| **Windows (x64)** | Native GPUI (Alpha) | `Media-Shack-GPUI-v<ver>-Windows-x64.zip` | Unzip and run `media-shack-gpui.exe` (bundles `libmpv` + FFmpeg) |

### Installing on macOS (Unsigned Build)

Because the GitHub Actions macOS builds are not signed with an Apple Developer ID or notarized, macOS Gatekeeper marks downloaded `.dmg` / `.app` bundles as quarantined and may display **"Media Shack is damaged and can't be opened"** or **"Apple could not verify Media Shack"**.

1. Open the downloaded `.dmg` and drag **Media Shack.app** into `/Applications`.
2. Open **Terminal** and clear the Gatekeeper quarantine attribute:
   ```sh
   xattr -cr "/Applications/Media Shack.app"
   ```
3. If your macOS version also requires a local ad-hoc signature, run:
   ```sh
   codesign --force --deep --sign - "/Applications/Media Shack.app"
   ```
4. Launch **Media Shack** from `/Applications` (or, if prompted in **System Settings → Privacy & Security**, click **Open Anyway**).

### Installing on Windows

1. Download and run the NSIS installer (`Media-Shack-v<ver>-Windows-x64-setup.exe`) or extract the portable archive (`Media-Shack-v<ver>-Windows-x64-portable.zip`).
2. Because the installer is unsigned, Windows Defender SmartScreen may show *"Windows protected your PC"*. Click **More info → Run anyway** if you trust the release source.

---

## Building from Source & CI

- Local clean-machine build instructions: [BUILD.md](BUILD.md)
- [Agent implementation and acceptance plan for Tauri and GPUI](TEST_PLAN.md)
- Automated GitHub Actions workflow (macOS `arm64`, macOS `x86_64`, Windows `x64`): [.github/workflows/build.yml](.github/workflows/build.yml)
