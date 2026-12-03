# Media Shack — Project Map (Token-Saver Index)

> Quick orientation for AI agents and contributors. Read this instead of scanning the repo. Pair with [`AGENTS.md`](./AGENTS.md) (rules/CI) and [`task_mode.md`](./task_mode.md) (sandboxed `.dev-executor` workflow).

## 1. High-Level Architecture

Single Cargo workspace (`Cargo.toml`) with **one shared Rust core** and **two desktop frontends** (both actively maintained at feature parity):

| Crate / Dir | Role | Entrypoint |
| --- | --- | --- |
| `crates/media-shack-core/` | Shared Rust engine: SQLite catalog, FFmpeg/ffprobe runner, planner, scheduler, file safety/cleanup, duplicate detection, MP4/MOV bitstream recovery, native ONNX OCR + SigLIP2 vision, in-app updater | `src/lib.rs` |
| `src-tauri/` | Production Tauri 2 app (`media-shack`) + standalone CLI (`video-recover`) wrapping `media-shack-core` | `src/lib.rs`, `src/main.rs`, `src/bin/video_recover.rs` |
| `ui/src/` | Svelte 5 (Runes) + TypeScript + Vite frontend for Tauri | `src/main.ts`, `src/App.svelte`, `src/app.ts` |
| `crates/media-shack-gpui/` | Native Rust GPUI frontend (`media-shack-gpui`) with `libmpv` inline playback | `src/main.rs`, `src/backend.rs`, `src/ui/app_shell.rs` |
| `workers/` | Optional Python ML worker (`ml_worker.py`) fallback for OCR/embeddings | `workers/ml_worker.py` |
| `scripts/` | Build, release (`release.sh`), host runner (`dev-executor.sh`), UI parity check (`check-ui-parity.py`), libmpv bundler | `scripts/` |

---

## 2. Feature → File Map

### Shared Core (`crates/media-shack-core/src/`)
| Domain | File(s) | Responsibility |
| --- | --- | --- |
| Data models & IPC types | `models.rs` | `QueueTab`, `JobRecord`, `EncodeRecipe`, `Snapshot`, `JobProgressEvent`, settings |
| SQLite persistence | `db.rs` | All schema, migrations, paged job queries, tab state, catalog tables |
| Encoding pipeline | `planner.rs`, `runner.rs`, `scheduler.rs`, `verify.rs` | FFmpeg command/stream planning, process execution & stderr capture, queue scheduling, output verification |
| Queue mutations | `queue_ops.rs`, `scanner.rs`, `analysis.rs` | Bulk enqueue/reorder/remove, folder scanning & ffprobe, collection stats |
| File safety & cleanup | `cleanup.rs` | Protected-file guards, OS Trash, atomic replace/revert, staged output recovery |
| Catalog & Organize | `catalog.rs`, `organize.rs`, `duplicates.rs`, `metadata_interop.rs` | Library roots/volumes, batch rename/move/undo, BLAKE3/perceptual dedupe, ExifTool/sidecars |
| AI / OCR / Vision / Tags | `intelligence.rs` | Native Rust PP-OCRv6 (`pure-onnx-ocr`), SigLIP2 ONNX vision (`tract-onnx`), tag suggestions, face grouping, optional LLM |
| Video repair & integrity | `repair.rs`, `integrity.rs`, `recovery/{mod,isobmff,bitstream,reference,strategies,evaluator}.rs` | MP4/MOV atom inspection, bitstream recovery, PAR2/checksums |
| Previews & caching | `preview.rs`, `cache.rs` | Storyboards, poster frames, 480p inline preview cache, disk budget eviction |
| Tasks, tools, updater, OS | `tasks.rs`, `tools.rs`, `updater.rs`, `platform/{mod,common,macos,windows,linux}.rs` | Background task budgets, FFmpeg/ffprobe discovery, GitHub Releases updater, OS power/trash/vibrancy |

### Tauri Backend (`src-tauri/src/`)
| File | Responsibility |
| --- | --- |
| `lib.rs` | App setup, custom `preview://` & `thumb://` protocols, window vibrancy/decorum, command registration |
| `commands.rs` (~5.6k lines) | Transcode/Explore/Repair/Tab/Preview/Settings/Updater Tauri IPC commands |
| `catalog_commands.rs` (~1.4k lines) | Catalog Library, Duplicates, Organize, People, Integrity, OCR, Vision, Tag suggestions IPC commands |
| `bin/video_recover.rs` | Standalone CLI wrapper around `media-shack-core::recovery` |

### Tauri Svelte 5 UI (`ui/src/`)
| Area | File(s) |
| --- | --- |
| Shell, header, status bar | `App.svelte`, `chrome/ResourceTabs.svelte`, `chrome/CommandPalette.svelte`, `chrome/Overlays.svelte`, `chrome/chrome.svelte.ts`, `chrome/modes.ts` |
| Main controller (~10.8k lines) | `app.ts` (use line index below — avoid reading whole file) |
| Platform / Settings bridge | `platform.ts`, `SettingsWorkspace.svelte`, `settings-view.svelte.ts` |
| Transcode tables | `EncodeQueueRows.svelte`, `encode-queue-types.ts`, `QueuePageRows.svelte`, `queue-page-types.ts` |
| Right contextual sidebar | `setup/QueueSetup.svelte`, `setup/JobDetails.svelte`, `setup/setup-types.ts`, `setup/recipe.ts` |
| Explore / Organize / Repair views | `explore/ExploreWorkspace.svelte`, `explore/ForwardReady.svelte`, `LibraryItems.svelte`, `DuplicateGroups.svelte`, `DuplicateDetail.svelte`, `PeopleGroups.svelte`, `PeopleDetail.svelte`, `RepairResult.svelte`, `IntegrityHistory.svelte`, `TasksWorkspace.svelte` |
| Previews & modals | `preview/SamplePreview.svelte`, `preview/LivePreview.svelte`, `preview/ComparisonPane.svelte`, `chrome/TrashPlan.svelte`, `chrome/Profiles.svelte` |
| Styles | `styles.css` (~8k lines; search by class name rather than reading sequentially) |

### Native GPUI Frontend (`crates/media-shack-gpui/src/`)
| File | Responsibility |
| --- | --- |
| `main.rs`, `backend.rs`, `backend_ext.rs` | Window bootstrap, `media-shack-core` bridge, in-memory scalar row cache, background workers |
| `mpv_player.rs` | Embedded `libmpv` video playback |
| `ui/app_shell.rs` (~15k lines) | Top tab strip, action bar, virtualized table, stats, settings, status bar |
| `ui/{job_details,organize_view,library_view,repair_view,tasks_view,preview_modal,palette,theme,slider}.rs` | Modular GPUI views, theming, command palette, custom slider |

---

## 3. Line Index for `ui/src/app.ts` (Save Tokens — Jump Directly)

- **~1410–2115**: `renderAll`, `renderTabs`, `renderActionBar`, banners, `renderLineageBar`, `renderWorkspace`, `renderEmptyState`
- **~2116–2958**: `renderExploreView`, `renderBanners`
- **~2959–4562**: `renderFilterRulesDrawer`, `renderStatsGraphView`
- **~4563–5336**: Virtualized/paged Transcode list (`renderEncodeLoadMoreBar`, `renderEncodeVirtualWindow`, `renderQueueList`, `renderEncodeRowsSurface`)
- **~5337–6402**: Telemetry SVG charts & per-tab Queue view (`renderTabQueueView`)
- **~6403–7660**: Organize workspace (`renderOrganizeView`, largest files, tags, dedupe, watermarks, faces)
- **~7661–7778**: Repair workspace (`renderRepairView`)
- **~7782–8747**: Right sidebar (`renderSidebar`, `renderQueueSetupPanel`, `renderEncodeJobDetailsPanel`, `renderModeConfigPanel`, `renderModeInspectPanel`, `renderFooter`)
- **~8750–end**: Modals (Forward, FFmpeg tools, Preflight, Batch Resolve) & event wiring

---

## 4. Key Conventions & Guardrails

- **Local build cache:** macOS Cargo artifacts live outside the repo at `~/Library/Caches/media-shack/target` (configured via `CARGO_TARGET_DIR` and gitignored `.cargo/config.toml`).
- **Pre-commit & CI parity:** `.githooks/pre-commit` runs `npm run check`, `npm run build`, `node --check stress/mock-tauri.js`, JSON validation, and `cargo check/clippy --release --all-targets`. `scripts/check-ui-parity.py` checks Tauri/GPUI UI parity.
- **Releases:** Use `scripts/release.sh -m "<msg>" --files <your files>` (via `.dev-executor` in sandboxed mode) so concurrent agents don't collide. Always delete GitHub Releases carrying fatal bugs per [`AGENTS.md`](./AGENTS.md).
- **No popup preview modals:** Transcode and Organize play media inline in the right-side Preview tab.
