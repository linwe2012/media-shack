# Media Shack — Project Map (Token-Saver Index)

> Quick orientation for AI agents and contributors. Read this instead of scanning the repo. Pair with [`AGENTS.md`](./AGENTS.md) (rules/CI) and [`task_mode.md`](./task_mode.md) (sandboxed `.dev-executor` workflow).

## 1. High-Level Architecture

Single Cargo workspace (`Cargo.toml`) with **one shared Rust core** and **two desktop frontends**:

| Crate / Dir | Role | Entrypoint |
| --- | --- | --- |
| `crates/media-shack-core/` | Shared Rust engine: SQLite catalog, FFmpeg/ffprobe runner, planner, scheduler, file safety/cleanup, duplicate detection, MP4/MOV bitstream recovery, native ONNX OCR + SigLIP2 vision, in-app updater | `src/lib.rs` |
| `src-tauri/` | Production Tauri 2 app (`media-shack`) + standalone CLI (`video-recover`) wrapping `media-shack-core` | `src/lib.rs`, `src/main.rs`, `src/bin/video_recover.rs` |
| `ui/src/` | Svelte 5 (Runes) + TypeScript + Vite frontend for Tauri | `src/main.ts`, `src/App.svelte`, `src/app.ts` |
| `crates/media-shack-gpui/` | Native Rust GPUI frontend (`media-shack-gpui`) with `libmpv` inline playback | `src/main.rs`, `src/backend.rs`, `src/ui/app_shell/mod.rs` |
| `scripts/` | Build, release (`release.sh`), host runner symlink (`dev-executor.sh` → `../../dev-executor/dev-executor.sh`), UI parity check (`check-ui-parity.py`), libmpv bundler | `scripts/` |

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
| AI / OCR / Vision / Tags | `intelligence/{mod,downloads,ocr,vision,faces,llm}.rs` | Native Rust PP-OCRv6 (`pure-onnx-ocr`), SigLIP2 ONNX vision (`tract-onnx`), tag suggestions, face grouping, optional LLM |
| Video repair & integrity | `repair.rs`, `integrity.rs`, `recovery/{mod,isobmff,bitstream,reference,strategies,evaluator}.rs` | MP4/MOV atom inspection, bitstream recovery, PAR2/checksums |
| Previews & caching | `preview.rs`, `cache.rs` | Storyboards, poster frames, 480p inline preview cache, disk budget eviction |
| Tasks, tools, updater, OS | `tasks.rs`, `tools.rs`, `updater.rs`, `platform/{mod,common,macos,windows,linux}.rs` | Background task budgets, FFmpeg/ffprobe discovery, GitHub Releases updater, OS power/trash/vibrancy |

### Tauri Backend (`src-tauri/src/`)
| File | Responsibility |
| --- | --- |
| `lib.rs` | App setup, custom `preview://` & `thumb://` protocols, window vibrancy/decorum, command registration |
| `commands.rs` | Transcode/Explore/Repair/Tab/Preview/Settings/Updater Tauri IPC commands |
| `catalog_commands.rs` | Catalog Library, Duplicates, Organize, People, Integrity, OCR, Vision, Tag suggestions IPC commands |
| `bin/video_recover.rs` | Standalone CLI wrapper around `media-shack-core::recovery` |

### Tauri Svelte 5 UI (`ui/src/`)
| Area | File(s) |
| --- | --- |
| Shell, header, status bar | `App.svelte`, `chrome/ResourceTabs.svelte`, `chrome/CommandPalette.svelte`, `chrome/Overlays.svelte`, `chrome/chrome.svelte.ts`, `chrome/modes.ts` |
| Main controller | `app.ts` (see the workspace entry points below) |
| Platform / Settings bridge | `platform.ts`, `SettingsWorkspace.svelte`, `settings-view.svelte.ts` |
| Transcode tables | `EncodeQueueRows.svelte`, `encode-queue-types.ts`, `QueuePageRows.svelte`, `queue-page-types.ts` |
| Right contextual sidebar | `setup/QueueSetup.svelte`, `setup/JobDetails.svelte`, `setup/setup-types.ts`, `setup/recipe.ts` |
| Explore / Organize / Repair views | `explore/ExploreWorkspace.svelte`, `explore/ForwardReady.svelte`, `LibraryItems.svelte`, `DuplicateGroups.svelte`, `DuplicateDetail.svelte`, `PeopleGroups.svelte`, `PeopleDetail.svelte`, `RepairResult.svelte`, `IntegrityHistory.svelte`, `TasksWorkspace.svelte` |
| Previews & modals | `preview/SamplePreview.svelte`, `preview/LivePreview.svelte`, `preview/ComparisonPane.svelte`, `chrome/TrashPlan.svelte`, `chrome/Profiles.svelte` |
| Styles | `styles.css` |

### Native GPUI Frontend (`crates/media-shack-gpui/src/`)
| File | Responsibility |
| --- | --- |
| `main.rs`, `backend.rs`, `backend_ext.rs` | Window bootstrap, `media-shack-core` bridge, in-memory scalar row cache, background workers |
| `mpv_player.rs` | Embedded `libmpv` video playback |
| `ui/app_shell/{mod,state,helpers,chrome,filters,import_ops,posters,encode_strip,workspace_views,inline_preview,sidebar,encode_setup,settings_view,tools_modal}.rs` | `MediaShackApp` shell, domain-scoped state structs (`FilterState`, `TranscodeState`, `PreviewState`, `SettingsState`, `PaletteState`), tab strip, filters, virtualized table, inline preview, encode setup, settings, and status bar |
| `ui/queue_view/{mod,helpers,toolbar,telemetry,table_rows,grouped_view}.rs` | Queue page state, toolbar, live telemetry charts, virtualized rows, and grouped/multi-codec views |
| `ui/organize_view/{mod,panes_media,panes_catalog,sidebar_panels}.rs` | Organize workspace, media/catalog panes, and contextual sidebar panels |
| `ui/{job_details,library_view,repair_view,tasks_view,preview_modal,palette,theme,slider}.rs` | Modular GPUI views, theming, command palette, custom slider |

---

## 3. Workspace entry points in `ui/src/app.ts`

| Area | Function |
| --- | --- |
| Shell and sidebar | `renderAll`, `renderSidebar` |
| Explore | `renderExploreView` |
| Transcode list and queue | `renderQueueList`, `renderTabQueueView` |
| Organize and Repair | `renderOrganizeView`, `renderRepairView` |

For desktop behavior and per-edition controls, see the [agent implementation and acceptance plan](TEST_PLAN.md).

## 4. Key Conventions & Guardrails

- **Local build cache:** macOS Cargo artifacts live outside the repo at `~/Library/Caches/media-shack/target` (configured via `CARGO_TARGET_DIR` and gitignored `.cargo/config.toml`).
- **Pre-commit & CI parity:** `.githooks/pre-commit` runs `npm run check`, `npm run build`, `node --check stress/mock-tauri.js`, JSON validation, and `cargo check/clippy --release --all-targets`. `scripts/check-ui-parity.py` checks Tauri/GPUI UI parity.
- **Releases:** Use `scripts/release.sh -m "<msg>" --files <your files>` (via `.dev-executor` in sandboxed mode) so concurrent agents don't collide. Always delete GitHub Releases carrying fatal bugs per [`AGENTS.md`](./AGENTS.md).
- **No popup preview modals:** Transcode and Organize play media inline in the right-side Preview tab.
