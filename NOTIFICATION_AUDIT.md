# Desktop feedback: decision and caller audit

[Interaction rules](UI_UX_GUIDELINES.md) · [Per-file index with each call’s line number](docs/notification-callers.md) · [Acceptance plan](TEST_PLAN.md)

Reviewed the two desktop source trees and their common backend from `b737c33` (v0.5.8) through `f00ca4e`. The source index covers 21 Tauri/Svelte and 41 GPUI files with direct message, prompt or history calls, plus their local surfaces, worker starts, event routes and startup dialogs. Use `python3 scripts/list-notification-callers.py` to regenerate it when code moves. This is a static call-site audit plus selected mounted tests, **not** a claim that every branch was executed.

## What belongs where

| Location | Decision at the caller |
| --- | --- |
| Silent | Tab, workspace, sort, filter, selection, saved preset activation, toggling a visible setting, a newly visible chip or metadata field. No matching toast **or** history write. No preview is also a normal table state; don't reflow a row or promote a missing poster to a global job. |
| Local and temporary | Empty vs loading vs failed table; preview/seek and sample results; missing tools or offline drive; form errors; progress in a button, dialog, table, inline report or selected video. Clear on completion or supersession. A loading table is never an item in Background Tasks. |
| Managed activity | User work that outlives a page and needs monitoring or control. Use the worker's identity, not one row per event. Show only meaningful measured progress. The category preferences are not jobs. Never offer a control that cannot be honored. |
| Notice, decision or error | Rejected actions with no row; failures that would otherwise be invisible; partial counts, Undo, an unexpected skip, files kept or removed, off-page outcomes, clipboard or an export destination. Keep destructive confirmations, recovery instructions and access restrictions. Don't also announce ordinary admission. |

## Actual entry points and changes

The index distinguishes a literal toast tone from a conditional caller. Totals count **source calls**, not messages per session. A single call may run zero or many times. No dispatcher filters English strings.

| Source | v0.5.8 → initial audit | Result |
| --- | ---: | --- |
| Tauri `showToast`: info / success or ok | 45 / 52 → 39 / 48 | Fewer routine starts and echoes. |
| Tauri warn / err / conditional | 225 / 20 / 17 → 241 / 20 / 17 | Newly caught rejected operations, partial OCR results and unavailable destinations now have feedback. Total direct calls 359 → 365; adding needed errors is deliberate. |
| Tauri `showRetryToast`, `openModalEl`, confirm / prompt / choose | 3 / 33 / 4 / 8 / 3, unchanged | Explicit decisions, input, retry and unresolved risks; not additional success notifications. |
| GPUI `set_status` / settings `set_banner` | 191 / 25 → 163 / 15 | Removed 38 non-error call sites net. The main banner also enters history. Settings banners stay in Settings. |
| GPUI `set_error` / `set_error_banner` | 262 / 27 → 263 / 27 | Preserve admission failures, localize model and update details and expose missing OCR/scan failures. |

Tauri `chrome/chrome.svelte.ts` writes the toast and 200-message history. `chrome/Overlays.svelte` renders that queue, local pending operations and dialogs. Native `app_shell/mod.rs` owns the main history and persistent workspace refresh issue; `app_shell/state.rs` owns the separate settings banner. The inline settings, inspector, task and preview states, live regions, direct platform startup failures and native crash dialogs are distinct routes. No OS notification feeder or separate message-center writer was found. The index includes seven fatal routes (including platform dispatch) and the Windows MessageBoxW sink, not seven simultaneous dialogs.

| Caller groups in the index | Retain, move or remove |
| --- | --- |
| App shell, workspace chrome, navigation, palette, filters, tables, profiles, Queue Setup, advanced recipe and system rules | Keep real failures, minimum-tab/empty-selection constraints, overwrite, cross-tab changes and batch scope. No routine change confirmations. Native preflight shows its existing Checking button and report instead of three messages. An actionable block remains discoverable. |
| Import, rescan, probe, selected rows, queue toolbar and encode controllers | Keep skip/partial, rescan deltas, retry counts, tolerant-decode consequences and clipboard acknowledgments. Drop redundant reload/launch notices. Native queue and removal checks use transient in-flight flags, not sticky history. A confirmation dialog does not also say to review the dialog. |
| Job details, Review, attachment menus, cleanup, rename, Replace, staged output, guarded removal and file progress | Keep warnings, measured verification, batch outcomes, queued copy, destructive decisions, exact paths and kept-original/backup results. Tauri uses the returned staged outcome instead of “Updated output resolution”; it does not infer that deletion succeeded. |
| Library inspector, context menus, selection toolbar, roots and tag/people editing | The five Tauri analysis callers and three native Verify callers share one admission path per toolkit. A real row owns accepted work, a refused start has an error. Don't claim a scan before it starts. Dismiss single-chip and merge echoes, keep rejected writes, partial adds, batch effects and invisible exports. |
| Organize tabs and catalog duplicates, OCR, semantic search, face groups, metadata and AI suggestions | Keep per-operation progress and resulting reports, not a second starting banner. Preserve limitations, no matches, biometrics decisions, affected counts, rejected or incomplete batch review and Undo. Off-page analysis results remain; only a matching **actually visible** successful result can replace a Tauri completion notice. Stop, unknown events and superseded results cannot claim successful verification. |
| Settings, engines, resource installer, FFmpeg Tools, updater, cache, Appearance, local assistant | Visible installed badges, controls and model rows own normal success. Settings and Tools share a per-item installer report: partial failure is not a green success. A closed Tools window stays closed. No “Up to date” before a check, and an update error stays readable even without an available release. Keep forced replacement, manual installation, paths, cache byte counts, alias mapping if not visible, sandbox and privilege consequences. |
| Repair and Integrity | Keep the in-place busy state, real outcomes and non-destructive recovery reports, not a second admission banner. A missing, changed, offline or damaged record is not a valid verification. Preserve separate failed vs flagged counts. |
| Edit, Explore, Playground, frame preview and comparison | Keep explicit errors, limits, exports and clip/chapter counts, off-screen recipe destinations and cancellation with material consequences. No tab or Forward activation notice. Playback, seeks, poster warming and waveform redraws are not task admissions. |

## Result lifetime and source-owned issues (after v0.5.12)

| Caller or state | Visible surface and clearing rule |
| --- | --- |
| Queue admission, clipboard, export/completion and other useful one-off results | The existing caller publishes one 4-second overlay and one Message Center entry. If the center is open, record there only. Do not add success feedback for visible tab, preset, settings, selection, or sort changes. |
| Completed rejection, failure or partial result | Still visible for 8 seconds and retained in Message Center. The style and error filter remain distinct from success; report important details and scope accurately. This is not a sticky indicator that work is still blocked. |
| Explicit Retry/decision, or a currently unresolved problem | Do not auto-expire a live action. Tauri's guarded Replace Retry remains operable until dismissed or used. A failed workspace refresh leaves the last loaded view available and shows one Retry notice until an accepted refresh, with repeated identical failures recorded once for that unresolved period. A failed tab selection still uses the table-local error and retry. Keep settings/resource errors, offline files, paused jobs and destructive confirmations with their owners. |
| Reading history | The footer button and Open Message Center command reach the same history, even with the status bar hidden. Opening history advances plain transient notices into the already-recorded entry, not a second message. |

GPUI's general status/error calls no longer reserve a row above the workspace.
The passive overlay does not capture focus; later results take precedence over
older timers. Tauri pauses a passive notice while its Copy/Dismiss controls
are hovered or focused, bounds its passive stack, and preserves an explicit
action. Both use paint-only motion and respect Reduce Motion.

## All persisted job producers and control ownership

Eleven enqueue sites, ten distinct identifiers. Tauri IPC lives in `src-tauri/src/catalog_commands.rs`; shared service paths below are under `crates/media-shack-core/src/app_service`. The index also traces the invalidation/progress producers, listeners and the dynamic event bridge. A refreshed snapshot is not itself a toast.

| Worker identity | Owner and appropriate controls |
| --- | --- |
| `cache_encryption_migration` | `tools_settings.rs` across both editions. A requested cache conversion is managed work; Pause/Stop at safe boundaries and retry in Settings. The switch, preferences and poster prefetch are not separate jobs. |
| `scan_library_root` | Both IPC and `catalog_tasks.rs`. Long library scan, cancellable/cooperatively pausable. Unknown total has no invented percentage. |
| `duplicate_scan`, `duplicate_similarity_scan` | Native `catalog_tasks.rs` and Tauri IPC. Global scan once, detailed progress in Duplicates. Do not count the same Organize operation twice. |
| `verify_integrity_batch`, `integrity_verification` | Native `repair_integrity.rs` and Tauri IPC. Per-file checking, cooperative controls, distinguish valid / flagged / failed and show appropriate terminal state. |
| `ocr_watermark_analysis`, `semantic_embedding_index`, `face_grouping` | Tauri IPC. Keep genuine catalog jobs, per-item controls, measured work and useful terminal results. A current inference may finish before Stop/Pause takes effect. |
| `video_repair` | Tauri IPC. Controllable while queued. Once launched the one-shot operation has no mid-run Stop/Pause contract. Show why, no fake 15%, no fake group Pause. Media Analysis preferences must not cancel this repair. |

- **Cross-page, not persisted again:** Tauri `controllers/sidebar.ts`, `app.ts`, `App.svelte` and GPUI `app_shell/chrome/status_bar.rs` combine imports, folder rescans, explicit metadata refresh, tab analysis (duplicates, text, face or tag work), downloads, and applicable tab repair/replace or explicit stress generation. The row is a monitor unless that operation supplies controls. Keep cancellation in the owning workflow when available. A probe belonging to the same import isn't another import. Active encodes retain their Queue controls.
- **Not global:** routine table reads, refresh/reconcile events, loading an individual poster, inline or sample preview, preflight, automatic cache warming and one-dialog file checks. Preferences may stop actual thumbnail generation without turning it into a counted job. Unknown task-list state or a failed refresh is shown locally; it isn't proof of an empty list.
- **Terminal and concurrency policy:** stop only live controllable work. Keep partial and interrupted outcomes. Serialize retirement of old control flags with a retry of the same ID. A late terminal event cannot override Stop or a newer attempt. A preference change for a different group must not resume a manually paused operation.

## Evidence and boundaries

- `npm run check`, `npm run build`, `python3 scripts/check-ui-parity.py`. After a build, run `node stress/test-cache-tasks.mjs` with Playwright Core and Chromium. This mounts production Svelte against a synthetic IPC bridge at 1320×800 and 860×640. It checks sampled frames during concurrent conversion, download, delayed refresh and rapid switching; real button/menu interaction; accepted vs rejected analysis; protected row controls; visible, obscured and off-page completion; per-item FFmpeg failure and closing the dialog before completion. No real network or user library.
- `cargo test --release --locked -p media-shack-core --lib`: classification, controls, stale attempts, simultaneous Stop/Retry and conversion invariants. Mounted `media-shack-gpui` tests under `queue-benchmark` include `native_catalog_verify_reports_once_where_the_outcome_lives` (queue confirmation without deletion; click Verify on a vanished selection; reject an empty command), `native_cache_switch_uses_real_worker_and_one_background_snapshot` and `queue_preset_activation_is_quiet_and_failed_apply_remains_actionable`.
- Results on synthetic Linux fixtures do not verify physical macOS/Windows presentation, assistive technology output, online downloads, every OS dialog or every terminal worker outcome. The generated index is lexical: direct calls, named events, common state and live-region anchors, not every ordinary label, dynamic string, or runtime branch. Review the state owner and all its callers when adding an indirect route.
