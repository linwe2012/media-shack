# Tauri Shared UI Components (`ui/src/components/`)

Always import shared controls from `./components/*` (and reuse the canonical CSS primitives in `ui/src/styles.css`) instead of hand-rolling local buttons, segmented groups, toggle switches, progress bars, or dropdown menus.

## Available Components

| File | Use For |
| --- | --- |
| `AddMediaButtons.svelte` | Unified `Files \| Folder` segmented control (shared by the top Action Bar and Status Bar Lineage Popover) |
| `EmptyMediaActions.svelte` | Unified `Browse Folder…` (primary) + `Add Files…` (secondary) empty-state action pair |
| `SwitchRow.svelte` | Unified toggle switch row/tile/card (`<input type="checkbox" class="switch-chk">`) for Settings, Sidebar, and Queue Setup |
| `SegmentedControl.svelte` | Unified segmented switcher (`.mode-switcher`) and compact option grid (`.seg-grid-2..6`), supporting optional `role="tablist"` keyboard nav, `iconPath`, `dataAttrs`, and `{#snippet content}` — canonical geometry via `--seg-radius-outer` (`8px`) / `--seg-radius-inner` (`6px`) / `--seg-pad` (`2px`) / `--seg-gap` (`2px`) |
| `ProgressBar.svelte` | Unified determinate / indeterminate progress bar (`.progress-track`) |
| `DropdownMenu.svelte` | Unified floating dropdown / popover menu container (`.ms-dropdown-menu`) |
