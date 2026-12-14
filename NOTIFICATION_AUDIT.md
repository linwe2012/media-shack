# Desktop notification audit

Rule: if the action is already confirmed by the state on screen, don't also emit a transient notice or a message-center entry. Decide at the action, not by filtering English strings in the global dispatcher. Keep failures, consequences, next steps and useful asynchronous outcomes.

## Inventory

Static call sites at `b20c6bb` and this change (not a runtime notification count):

| Surface | Before → after | Review |
| --- | ---: | --- |
| Tauri `showToast` → overlay + message center | 380 → 358 | 24 fewer routine calls; two new failure handlers for parallelism/priority writes. Includes templated tones, nested callbacks and IPC outcomes. |
| GPUI `set_status` → banner + message center | 217 → 195 | Checked both direct callers and delegated queue, safety, catalog, Tools and Playground outcomes. |
| GPUI settings `set_banner` | 33 → 26 | Engine/saved control echoes removed. |
| GPUI `set_error` / `set_error_banner` | 255 / 26 → 255 / 28 | Two added OCR review failure handlers. Existing error routes retained. |
| Modal/critical surfaces | No generic suppression | 33 Tauri modal calls, native modal renderers, two message-history delegates, direct ffprobe reload progress, and five startup/fatal dialog calls including platform dispatch. |

Scanned TS/Svelte under `ui/src`, GPUI under `crates/media-shack-gpui/src`, and shared Rust / Tauri event producers. Tauri routes: app shell, platform/tasks, Queue and Videos rows/action menus, all notifying controllers, staged compare, setup/details, Edit, Explore, Organize and Playground. GPUI routes: app shell/navigation, filters/sidebar, queue setup, menu and palette, job details, queue row/toolbar, settings/tools, import, Library/Organize, Edit, Playground, Repair and Tasks. Gate changes preserve failures and do not mute an entire message category.

## Decisions and regressions to exercise

- Tab/mode changes, sorting, selection, filters, columns, group toggles, ordinary setup edits, newly visible presets, same-tab preset application, preset visibility/duplication/removal and saved-preset retry: the visible tab, table, control, chip or refreshed row is the acknowledgment. The zero-match selection hint and preset limit remain. Tauri same-name overwrite remains because the list label does not change. Native Playground sending a recipe to a different, non-visible queue still names its target.
- Catalog settings, visual vocabulary list updates, collection changes, visible OCR decisions, tool choice and ordinary run-state switches: use the refreshed values/list. Tauri OCR alias saves still show the mapping because that page does not display the saved aliases; the GPUI alias list does. Preserve explicit tool checks, background downloads, caches, configured paths and offscreen task results.
- Preserve clipboard acknowledgments, batch counts, Apply to Waiting scope, partial failures, cancellation with persistent changes, Undo/retry actions, privilege and sandbox boundaries, gates and warnings, all destructive decisions, and original-kept/backup outcomes. Keep progress for operations that can take time, including verification and path checks.
- Exercise a successful preset click and a rejected write, not just a source scan. Tauri: `node --test scripts/queue-setup.test.mjs`. GPUI: `queue_preset_activation_is_quiet_and_failed_apply_remains_actionable` in the mounted navigation suite. Include the warning/result tests for partial enqueue and guarded removal, and the mounted mode/navigation case. External task providers and operating-system dialogs are not invoked by these synthetic tests.
