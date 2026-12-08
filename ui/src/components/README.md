# Tauri Shared UI Components (`ui/src/components/`)

Always import shared controls from `./components/*` (and reuse the canonical CSS primitives in `ui/src/styles.css`) instead of hand-rolling local buttons, segmented groups, toggle switches, progress bars, or dropdown menus.

## Available Components

| File | Use For |
| --- | --- |
| `AddMediaButtons.svelte` | Unified `Files \| Folder` segmented control (shared by the top Action Bar and Status Bar Lineage Popover) |
| `EmptyMediaActions.svelte` | Unified `Browse Folder…` (primary) + `Add Files…` (secondary) empty-state action pair |
| `mediaActionsHtml.ts` | Matching HTML builder (`renderEmptyMediaActionsHtml`) for imperative DOM panes (`app.ts`) so they stay identical to `EmptyMediaActions.svelte` |
| `SwitchRow.svelte` | Unified toggle switch row/tile (`<input type="checkbox" class="switch-chk">`) for Settings and preferences |
| `SegmentedControl.svelte` | Unified segmented switcher (`.mode-switcher`) |
| `ProgressBar.svelte` | Unified determinate / indeterminate progress bar (`.progress-track`) |
| `DropdownMenu.svelte` | Unified floating dropdown / popover menu container (`.ms-dropdown-menu`) |
