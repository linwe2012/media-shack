# Media Shack — Feature Parity, Cache Redesign & Codebase Sync Plan

> **Agent handoff document** verified against commit `2f633a7` plus the current working tree (`crates/media-shack-core/src/cache.rs`, `src-tauri/`, `ui/src/`, `scripts/release.sh`).
>
> **Mandatory prerequisites:** Read [`AGENTS.md`](./AGENTS.md) and [`FILE_SAFETY_PLAN.md`](./FILE_SAFETY_PLAN.md) before editing files. Test and run GPUI explicitly with `cargo run -p media-shack-gpui`.

---

## Objective & Design Constraints

Bring the **Tauri** app (`src-tauri/` + `ui/src/`) and native **GPUI** app (`crates/media-shack-gpui/`) to full functional and behavioral parity inside the single monorepo and Cargo workspace without deprecating either frontend.

- **Behavioral parity, not pixel-level cloning:** Keep each frontend's native strengths — GPUI's embedded `libmpv` playback (`mpv_player.rs`), scalar `JobRowSummary` RAM table cache + `uniform_list` 100k virtualization, Linux platform support, and quick Organize Settings tab, alongside Tauri's WebView DOM controls and OS vibrancy.
- **No third framework and no big-bang rewrite:** Extract workflows incrementally into `media-shack-core`.
- **Single source of truth for execution:** Never treat a method in `backend*.rs` or `commands.rs` as "done" until wired end-to-end from UI trigger through shared persistence/task tracking/cancellation/error display.
- **Do not contaminate production workspaces:** Keep GPUI on its isolated `-dev` data directory until **Phase 0 + Phase 1** safety gates are verified complete.

### Intentional Scope Cuts (What Was Rejected vs. Earlier Draft Specs)

To avoid churn, false progress, or unnecessary abstractions, implementers **must follow** these cuts:

1. **Do NOT create a speculative 14-file `crates/media-shack-core/src/application/` rewrite upfront.** `crates/media-shack-core/src/queue_ops.rs` (1,763 lines) already exists as a shared workflow module—GPUI uses it while `src-tauri` still duplicates it inline. Adopt `queue_ops.rs` in `src-tauri` first, then extract remaining duplicated orchestration cleanly into existing core modules (adding a light `services/` or `app/` facade only where cross-domain coordination is needed).
2. **Do NOT maintain a separate hand-written `docs/FEATURE_PARITY.md` as the primary drift guard.** Docs go stale (`AGENTS.md` already says GPUI is excluded from CI even though `.github/workflows/build.yml` packages GPUI). Enforce parity via the compiler (removing `#![allow(dead_code)]`), shared core entrypoints, pre-commit/CI checks on both crates, and this single `BRIDGE_GAP.md` checklist.
3. **Do NOT leave the uncommitted `cache.rs` draft isolated or half-enforced.** Finish and expand `crates/media-shack-core/src/cache.rs` into a real SQLite-indexed `CacheManager` governing both frontends before adding any new per-feature temp caches.
4. **Drop `3330ee4` references.** Current baseline is HEAD `2f633a7` + dirty cache/rescan/sandbox working tree changes; verify current symbols before each increment.

---

## Root Causes of Current Drift

1. **Two unshared backend adapter layers:**
   - `crates/media-shack-core/src/queue_ops.rs` and `organize::{tab_get_organize_overview_in_db, tab_untag_resource_in_db}` are called **only** by `media-shack-gpui`; `src-tauri/src/commands.rs` (7,093 lines) re-implements 13 of 14 `queue_ops` functions inline with active drift (e.g., `enqueue_jobs_in_db` disagrees on `plan == None` readiness at `queue_ops.rs:292-293` vs `commands.rs:1915`, and `commands.rs:6086,6157` emit `"snapshot-changed"` instead of `"snapshot_changed"`).
   - Meanwhile GPUI (`backend.rs`, `backend_ext.rs`) copied simplified versions of `run_tab_dedupe_scan`, `forward_resources_to_tab`, `delta_rescan_tab`, `start_queue`, `apply_recipe_to_waiting_jobs`, and `transcode_enqueue_from_catalog`, plus newer Tauri working-tree changes (`remove_tab_source`, `rescan_progress`, `dev_sandbox_enabled`, `cache_*` commands) that are missing from GPUI.
2. **Compiler & CI blind spots:**
   - `crates/media-shack-gpui/src/main.rs:1` sets `#![allow(dead_code)]`, hiding **32 unreferenced `Backend` `pub fn`s** and unrendered `LibraryUiState` fields (`active_detail`, `volumes`, `black_frozen`, `llm_proposal`).
   - Workspace `Cargo.toml` excludes `media-shack-gpui` from `default-members`; `.githooks/pre-commit` only checks `src-tauri/`; `.github/workflows/build.yml` omits GPUI from `cargo test`, sets `build_gpui: false` on `macos-x64`, omits `workers/ml_worker.py` / `video-recover` / `scripts/bundle-libmpv-macos.sh` in GPUI bundles, and stamps GPUI zips with Tauri's `0.3.93` version while GPUI's `Cargo.toml` is `0.4.0-alpha.1` (and MSRV differs: `1.90` vs `1.91` vs `1.92`).
3. **Fragmented caching, persistence, and event loops:**
   - Tauri stores ~20 settings in browser `localStorage` + `"tabs"`/`"library"` JSON in `ws_ui_filters`, while GPUI uses SQLite `AppUiSettings` + a partial `"gpui"` key in `ws_ui_filters`.
   - GPUI polls events every 120 ms and discards non-snapshot/progress events as `BackendEvent::Other(_, _) => {}` (`app_shell.rs:363`).

---

## Implementation Phases

### Phase 0 — Immediate Unblockers & Safety Gates (Do First)

No shared production workspace access may be enabled until every item in Phase 0 lands cleanly:

1. **Fix compile error in local `crates/media-shack-core/src/cache.rs`:**
   - Fix lines `242-243`: `HashCacheStats` (`models.rs:1076-1080`) exposes `entry_count` and `cache_bytes_estimate`, not `total_entries`.
2. **Remove `#![allow(dead_code)]` from `crates/media-shack-gpui/src/main.rs:1`:**
   - Turn the 32 unreferenced `Backend` methods and unrendered UI state fields into compiler errors so progress is machine-tracked; either wire each into GPUI or remove dead endpoints across both crates (e.g., `tasks_set_priority`, currently unused by both UIs).
3. **Fix GPUI process lock & startup contamination (`crates/media-shack-gpui/src/backend.rs`):**
   - Fail startup when `acquire_instance_lock(&app_data_dir)` (`backend.rs:158`) fails, matching `src-tauri/src/lib.rs:147-148`.
   - Gate `seed_mock_workspace_if_empty()` and background 100k stress creation (`backend.rs:204-218`) behind an explicit dev flag / command (`+ 100k` / dev sandbox), never running automatically on normal startup.
   - Keep GPUI data dir separate (`-dev` under `debug_assertions` / feature flag) until Phase 0–1 safety gates and shared persistence compatibility are verified complete.
4. **Fix immediate GPUI data/file-safety bugs:**
   - **`delta_rescan_tab` (`backend.rs:1426-1470`):** Remove fallback that injects 3 fake `DELTA_*.mp4` mock jobs when `resource_source` is empty or non-directory (e.g., after `Add Files`).
   - **`start_queue` (`backend.rs:655-670`):** Run shared preflight + `TrashAfterEachFile` batch consent checks identically to `commands::start_queue`.
   - **Perceptual duplicate role (`backend_ext.rs:1085`):** Assign `"review"`, never `"trash"`, to visual/perceptual matches (required by `FILE_SAFETY_PLAN.md` §1).
   - **Close confirmation:** Port `check_close_status` / `stop_and_quit` handling into GPUI so closing the window while encoding/verifying warns the user cleanly.
   - **Startup probes:** Call `resume_pending_probes_on_startup` in GPUI `Backend::start()` (matching `src-tauri/src/lib.rs:173`).

---

### Phase 1 — Shared Core Workflows, Unified Persistence & Frontend-Aware Updates

Eliminate duplicate business logic between `src-tauri/src/{commands,catalog_commands}.rs` and `crates/media-shack-gpui/src/backend*.rs`:

1. **Make `src-tauri` consume existing `media-shack-core` functions first:**
   - Replace inline copies in `src-tauri/src/commands.rs` with `crates/media-shack-core/src/queue_ops.rs` (reconciling `enqueue_jobs_in_db`'s `plan == None` check first) and `organize::{tab_get_organize_overview_in_db, tab_untag_resource_in_db}`.
   - Add progress callbacks / typed event sink traits (`CoreEvent` / `EventSink`) to batch operations (`batch_resolve_staged_publish_in_scheduler`, `trash_selected_originals_in_scheduler`, `revert_jobs_to_original_in_scheduler`) so Tauri keeps emitting IPC events without copying logic.
   - Fix `"snapshot-changed"` → `"snapshot_changed"` at `commands.rs:6086,6157`.
2. **Extract the remaining duplicated orchestration into `media-shack-core`:**
   - **Import, Rescan & Lineage:** Unify staged import + `rescan_tab_folders` + `remove_tab_source` (merging duplicate SQLite tables `tab_dir_mtimes` at `db.rs:744` and `dir_scan_cache` at `db.rs:750`), preserving recursive/hidden/exclusion options, mtime+size delta checks, `Listed`-only pruning, and case-insensitive/case-sensitive path normalization.
   - **Forwarding & Queue Setup:** Extract `forward_resources_to_tab` (with `use_output_file`, `new_tab_name`, decision-based recipe mapping, path recomputation) and `apply_queue_settings_to_waiting` + regex validation + live `apply_process_group_priority`.
   - **Catalog Add Root & Metadata Interop:** Replace GPUI's hardcoded `catalog_add_root` (`recursive=true, exclusions=[], follow_symlinks=false, analysis_level=1` at `backend_ext.rs:1302-1312`) and hardcoded `ConflictPolicy::Merge` (`backend_ext.rs:1507`) with the same request models used by Tauri (`ConflictPolicy` configurable, default Manual); return per-file results/errors (`Vec<MetadataSyncReport>` / `BatchResult`) instead of swallowing failures in `metadata_export_sidecars` (`backend_ext.rs:1516`).
   - **Tab Dedupe, Intelligence & Repair Wrappers:** Share `run_tab_dedupe_scan` (resolution-first keeper ranking, duration-delta check for perceptual matches, `"review"` for visual groups, progress callbacks), `tab_*` OCR/tag/face helpers, `tab_repair_*`, `transcode_enqueue_from_catalog`, and `tools::discover_optional_tools` (replacing GPUI's Unix-only `which` call at `backend.rs:339-360`).
3. **Unify event stream & persistent settings:**
   - Replace `BackendEvent::Other(_, _) => {}` (`app_shell.rs:363`) with typed core events routed to **both** Tauri `app.emit(...)` and GPUI `async_channel` (eliminating GPUI's 120 ms idle poll).
   - Move Tauri's `localStorage` application settings (`auto_update_check`, `preview_muted`, `show_inline_preview`, `dedupe_perceptual_pct`, `checked_jobs`, filter payloads) into shared SQLite `app_settings` / `ws_ui_filters` structs in `media-shack-core` (with a one-time `localStorage` import in `ui/src`), while keeping genuinely frontend-specific chrome/window state cleanly scoped per frontend.
4. **Make the self-updater frontend-aware (`crates/media-shack-core/src/updater.rs`):**
   - Pass target product identity (`Tauri` vs `Gpui`) and explicit crate version into `updater::check_latest_release_for_version(...)`.
   - Update asset matching (`updater.rs:156-167,816-828`) so GPUI checks for `Media-Shack-GPUI_*` artifacts rather than offering `.dmg` / `x64-setup.exe` / `media-shack.exe` Tauri installers to GPUI users (or disable self-update UI in GPUI until dedicated GPUI release assets & restart logic exist). Align crate versions (`0.3.93` or shared workspace version).

---

### Phase 2 — Centralized Cache Manager & Structural Code Improvements

#### 2A. Centralized `CacheManager` (`crates/media-shack-core/src/cache.rs`)

Currently, caching spans separate uncoordinated code paths (`previews/posters` 150 MiB LRU via FNV-1a, `previews/inline_cache` 250 MiB LRU via FNV-1a, unbounded `previews/storyboards`, uncleaned `previews/<job.id>` samples & `repair_*.jpg`, unpruned GPUI `temp_dir()/media_shack_gpui_preview` via `DefaultHasher`, `analysis_cache` mixed with biometric `face_crops`, `tab_hash_cache` + `fingerprints`, `models/`, `updates/`, and unbounded RAM caches).

Implement a single `CacheManager` owning all transient artifacts:

1. **Separate user/biometric data from disposable cache:**
   - Move `face_crops` (`intelligence.rs:2727,3124`) and catalog DB `backups` under `<app_data_dir>/library/` so LRU eviction or `Clear Caches` **never** deletes biometric observations unexpectedly (only explicit biometric purge removes `face_crops`).
   - Consolidate all disposable disk caches under `<app_data_dir>/cache/<namespace>/`:
     - `posters` (shared by Tauri & GPUI; retire `temp_dir()/media_shack_gpui_preview`)
     - `inline_previews` (480p WebView MP4s)
     - `storyboards` (comparison frames, 6-frame strips, repair contact sheets)
     - `samples` (`<job.id>` 15s encodes)
     - `analysis_frames` (keyframe PNGs for OCR / semantic / black-frozen)
     - `updates` (downloaded installers + stale `.part` pruning)
     - `models` (stats/delete management for downloaded ONNX models, excluded from automatic LRU)
2. **SQLite `cache_entries` index + transactional O(1) stats & eviction:**
   - Track `cache_key`, `namespace`, `rel_path`, `owner_id` (`job_id` or `file_key`), `size_bytes`, `created_at`, `last_accessed_at` in SQLite so `get_cache_overview` avoids synchronous `walk_dir_stats` across thousands of files.
   - Replace split `cache_max_mb` / `analysis_cache_budget_bytes` / hardcoded `150`/`250 MiB` constants with one unified `CachePolicy` (global cap + per-namespace limits/TTLs), triggered automatically after writes and on startup.
   - Update/delete referencing DB state (`analysis_results`, `media_files.thumbnail_path`) cleanly whenever `analysis_frames` entries are evicted, and hook `delete_job`, `delete_jobs_batch`, `delete_queue`, and `remove_tab_source` through `CacheManager::purge_owner(...)`.
3. **Canonical hashing, preference enforcement & singleflight:**
   - Replace `fnv1a_64` (`commands.rs:6295`) and `DefaultHasher` (`backend.rs:1765`) with **BLAKE3** over `(algo_version, normalized_path, size_bytes, mtime_ns, params)`.
   - Route every cache read/write (`posters`, `inline_previews`, `storyboards`, `analysis_frames`, `file_hashes`) through `CacheManager` so all 5 `CachePreferences` toggles actually take effect, and deduplicate concurrent work via an in-flight singleflight map.
4. **Model & UI RAM caps:**
   - Replace permanent `OnceLock<Mutex<Option<...>>>` model statics (`RUST_OCR_ENGINE`, `RUST_VISION_MODEL`, `RUST_YUNET_MODEL`, `RUST_FACE_REC_MODEL` in `intelligence.rs`) with an idle-unloadable `ModelCache` respecting `ResourceBudgets.memory_limit_mb`.
   - Cap GPUI `tab_rows_cache` (`app_shell.rs:119`) and Tauri JS `bgBuffersByQueue` / `storyboardCache` (`app.ts:427,1034`) via bounded LRU eviction across tabs/jobs.

#### 2B. Targeted Core, Performance & Maintainability Improvements

- **Stop calling `db.list_all_jobs()` 35 times across the codebase:** Replace full-table JSON deserializations (such as `commands.rs:2644` authorizing 1 frame via `list_all_jobs()`) with targeted indexed SQL lookups (`get_job_by_path`, `list_jobs_by_ids`, `exists_active_job_for_source`).
- **Fix single-`Mutex<Connection>` SQLite bottleneck (`db.rs:8-17`):** Move from 1 shared `Mutex<Connection>` to a WAL read-connection pool + serialized writer so UI queries never block behind probing, hashing, or catalog scans. Configure `PRAGMA cache_size` and `PRAGMA temp_store = MEMORY`.
- **Remove `/tmp/media-shack-perf.log` append in production (`scheduler.rs:1633`):** Replace unconditional file opens inside `build_snapshot` with `tracing` or debug-only instrumentation.
- **Replace sleep-polling loops:** Replace 80–150 ms polling sleeps in `TaskManager` (`tasks.rs:268-312`, which also re-reads SQLite `get_budgets()` every loop) with a `Condvar` + cached `RwLock<ResourceBudgets>`.
- **Typed errors & shared FFmpeg runner (`thiserror`):** Migrate `Result<T, String>` (270+ sites in core) incrementally toward structured `CoreError` variants (replacing string-sentinel checks like `POSTER_PREEMPTED_ERR`) and one `tools::run_ffmpeg_command(...)` helper enforcing `apply_no_window`, timeouts, and cancellation.
- **Incremental monolith splitting (as modules are edited):**
  - `crates/media-shack-gpui/src/ui/app_shell.rs` (14,713 lines) → split by view/panel (`tab_bar`, `filters`, `table`, `queue_view`, `stats_view`, `setup_panel`, `inline_player`, `settings_view`).
  - `ui/src/app.ts` (10,730 lines, 48 `innerHTML` blocks inside `startApp()`) → continue moving DOM/HTML templates into Svelte 5 components.
  - `crates/media-shack-core/src/intelligence.rs` (3,508 lines) & `db.rs` (2,874 lines) → split cleanly into domain submodules (`intelligence/{ocr,vision,faces,llm}`, `db/{migrations,queues_jobs,catalog,cache}`).

---

### Phase 3 — Close Verified Feature & Bug Gaps (Workstation Backlog)

Work in priority order: **(1) Wire existing unused GPUI backend methods** → **(2) Fix GPUI partial/broken controls** → **(3) Complete missing GPUI views & bidirectional Tauri improvements**.

| Area | Verified Gap / Divergence | Target Fix |
| :--- | :--- | :--- |
| **Queue Table & Rows** | GPUI lacks expandable stream-track subrows, inline `FFmpeg Log` + `Copy Log` (truncates to 700 chars in `job_details.rs`), `CompatOverrides` quick-fix pills (`Deinterlace`, `4:2:0`, `10-bit HDR`, `Remux`, `MKV`, `Repair`), row overflow menus, column resize handles, column-header filter popovers, and Queue telemetry SVG charts + `Select Same Error` + `Replace Original`. `qp-dn` indexes `rows` instead of `vis_clone` (`app_shell.rs:7470`). | Add row detail/log drawer, quick-fix chips via shared `queue_ops`, Queue View telemetry & columns; fix `qp-dn` indexing bug. |
| **Queue Setup, Preflight & Cleanup** | GPUI `Custom FFmpeg Flags` has no text input (`app_shell.rs:10187`); `JobEditModal` (`palette.rs:636`) omits `variant`, `effort`, `tune`, `ten_bit`, `aq_mode`, `custom_flags`, `compat_overrides`; template chips don't sync `output_tmpl_input`; Profiles modal lacks arbitrary Update/Delete (`Profiles.svelte`). `set_volume_reserve`, `recheck_volumes`, and `get_cleanup_candidates` are unused; preflight lacks auto-debounced FS check & per-file modal (`openPreflightPreviewModal`); no Review Originals savings-rule modal (`openReviewOriginalsModal`). | Add free-text flags input & full `JobEditModal` fields; sync `output_tmpl_input`; wire `set_volume_reserve`, preflight paths modal, and Review Originals modal with Winners/Underperformers + non-Trash confirmation. |
| **Filters, Import, Lineage & Shell** | GPUI lacks stacked `Path & Text Rules` filter builder; `persist_ui_filters` only saves on search-mode click and `load_persisted_ui_filters` drops bitrate/res/duration (`app_shell.rs:662-699`). Missing drag-and-drop (`ExternalPaths`), right-click context menus, expandable multi-source lineage + `remove_tab_source`, live `rescan_progress`, `Cmd/Ctrl+F`/`A` & `PaletteAction.shortcut` bindings. | Add persisted filter sync on all changes, drag-and-drop handler, context menus, stacked text rules, and expandable multi-source lineage with `rescan_progress` + `remove_tab_source`. |
| **Explore, Preview & Compare** | GPUI Explore lacks sticky `ForwardReady` bar; Top-8 stats click skips `ensure_detail_job_loaded` (`app_shell.rs:6557`). Compare modal (`preview_modal.rs`) lacks pre-encode start-time selector (hardcodes `0.0`), dual synchronized playback, `4×`/`8×`/`16×` delta gain switcher (hardcoded `4.0`), interactive scrub bar, `Resume Live` (`seek(null)`), and solo-pane `Expand` / `Split View`. Inline progress bar cannot be clicked to seek. | Keep `libmpv` native playback; upgrade `preview_modal.rs` + inline seek bar + Explore sticky forward bar for full compare/seek parity. |
| **Organize Mode & Duplicates** | GPUI uses flat file list + sidebar controls instead of Organize subtab workspace. **Catalog Duplicates** (`duplicates_run_scan`, `duplicates_list_groups`, `duplicates_dismiss_edge`, `duplicates_merge_tags`) completely unwired. **Tab Duplicates** hardcodes `&groups[0]` (`app_shell.rs:11771`) regardless of selection and omits timestamp frame compare + `tab_dedupe_progress`. | Expose Catalog Duplicates (`DuplicateGroups`/`DuplicateDetail` workflow) + match-kind filters, timestamp compare, tag merge, dismissal, and selected-row Tab Dedupe detail. |
| **People / Face Management** | `faces_list_groups`, `faces_merge_groups`, `faces_purge_all_biometrics` unused in GPUI; `organize_view.rs:734` caps at 6 text rows sharing one input and lacks crop thumbnails, observation split/exclude, and explicit opt-in gating (`faces_set_enabled` not called on Settings/Sidebar toggle). | Build full People workspace in GPUI (matching `PeopleGroups` + `PeopleDetail`: crops, split, exclude, merge, biometric purge) and sync `faces_set_enabled`. |
| **Catalog Library & Batch Organize** | `library_view.rs` fetches `active_detail`, `volumes`, `black_frozen`, and `llm_proposal` without rendering them; `catalog_update_asset_metadata`, `list_tags`, `add_tag_alias`, `merge_tags`, `collections_delete`, `metadata_write_embedded`, `metadata_import_sidecar` unused; missing Grid view, column customization, pagination (>250), advanced filter bar, context menu, full Batch Rename/Move options, and visible error banners while overlay is open. | Render Library Inspector + Drives/Volumes + Metadata/Tag/Collection management + Batch Rename/Move preview table + visible overlay toast/banner. |
| **Repair, Integrity & Tasks** | GPUI lacks standalone arbitrary-file Repair (`repair_diagnose`/`repair_execute`), `.sha256` manifest export, and full history table (caps at 4 rows). `tasks_view.rs` only edits `cpu_workers` + throttle (omits GPU, disk I/O, max ffmpeg, RAM, cache MB, `cache_evict`), ignores save errors, and hides errors behind modal. | Add standalone Repair panel + `.sha256` export + full Task budget/cache controls (decide whether to implement or delete unused `tasks_set_priority` across **both** UIs). |
| **Settings & Appearance** | GPUI omits **Vision (SigLIP 2)** and **Face** engine UIs (`vision_*`/`faces_*` unused), LLM `api_key` (`None` at `app_shell.rs:14001`), startup `llm_get_config` load, per-detection OCR approval rows, and `"auto"` theme OS detection (`theme.rs:45-50` falls back to Dark). OCR badge hardcodes `"0 pending"` (`app_shell.rs:14056`); alias delete doesn't update SQLite; `"Configure FFmpeg…"` only rechecks PATH (`app_shell.rs:13428`); `st-auto-update` doesn't trigger check on launch; no custom color hex picker, dynamic light/dark dock icon (`set_app_icon_theme`), or native vibrancy (`theme.rs:80-99`); labels `"Window Material (macOS)"` on Linux (`app_shell.rs:12686`). | Wire Vision/Face engine cards, LLM `api_key` + load, live OCR pending badge + per-row review + SQLite alias delete, auto update check, OS theme/accent/dock-icon/vibrancy handling, and the new centralized **Cache Overview & Preferences** card in **both** Tauri and GPUI Settings. |
| **GPUI → Tauri Reverse Gaps** | GPUI has embedded `libmpv` playback (`mpv_player.rs`), Linux platform support (`platform/linux.rs`), `<1 ms` scalar row table + persistent `+ 100k` benchmark tab, and Organize Sidebar `Settings` quick-tab. | Keep documented as **Frontend-specific by design** (`libmpv` vs WebView `preview://`, optional Linux CI for GPUI), and consider bringing Organize quick-settings / 100k benchmark dev trigger parity to Tauri if desired. |

---

### Phase 4 — CI, Pre-Commit & Automated Drift Prevention

1. **Include GPUI in local & CI verification:**
   - Update `.githooks/pre-commit` to run `cargo check -p media-shack-gpui --all-targets` and `cargo clippy -p media-shack-gpui --all-targets -- -D dead_code -D unused-imports -D unreachable-code -D unused-mut`.
   - Update `.github/workflows/build.yml`:
     - Run `cargo test -p media-shack-core -p media-shack -p media-shack-gpui`.
     - Verify `cargo check` across both crates on every matrix OS (either enable `build_gpui` on `macos-x64` or keep a check step on `macos-x64` and `ubuntu-latest` for GPUI Linux support).
     - Bundle `workers/ml_worker.py`, `video-recover`, and run `scripts/bundle-libmpv-macos.sh` into macOS GPUI app artifacts; align GPUI bundle version.
2. **Add headless shared core integration tests (GUI-free):**
   - Test against temp SQLite DBs + synthetic media fixtures: import/delta-rescan, `queue_ops` transitions & `plan == None` guards, metadata conflict policies & sidecars, dedupe keeper/review classification, guarded trash & `FILE_SAFETY_PLAN.md` invariants, batch rename/move/undo, repair/integrity, `CacheManager` eviction/owner-purge/`CachePreferences` toggles, instance lock conflict failure, and interrupted task/staging recovery.
3. **Machine-checked parity guard:**
   - Add a lightweight CI script (e.g., `scripts/check-ui-parity.py`) checking that every core workflow capability / command entrypoint is wired in both `ui/src/` and `crates/media-shack-gpui/src/ui/` unless listed under an explicit `frontend-specific` / `exempt` section in this document. Keep the table in Phase 3 updated in every feature PR.

---

## Verification & Acceptance Checklist

The bridge is complete when:

- [ ] Both `media-shack` (Tauri) and `media-shack-gpui` build cleanly (`-D dead_code` without `#![allow(dead_code)]` in `main.rs`) and pass tests in CI.
- [ ] Phase 0 safety gates pass: failing instance-lock aborts cleanly, zero auto-seeded mock/100k data on normal startup, `delta_rescan_tab` never inserts mock clips into real tabs, `start_queue` enforces preflight/consent, perceptual dedupe uses `"review"`, and all `FILE_SAFETY_PLAN.md` hands-on release gates pass in **both** Tauri and GPUI.
- [ ] `CacheManager` governs posters, inline previews, storyboards, 15s samples, analysis frames, hashes, downloaded updates, and ML model RAM lifecycle across **both** frontends without touching user `face_crops`.
- [ ] `src-tauri` consumes `media-shack-core::queue_ops` and shared core workflows with no duplicated workflow implementations.
- [ ] Shared SQLite preferences/filters work identically without data loss across frontends, and updater resolves frontend-specific release artifacts safely.
- [ ] Every capability in Phase 3 either works end-to-end in both UIs or is explicitly marked **Frontend-specific by design** (`libmpv`, WebView `preview://`/`thumb://`, DevTools, Linux vs OS vibrancy).
