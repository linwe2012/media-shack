# Tauri Shared UI Components (`ui/src/components/`)

Always import shared controls from `./components/*` and compose the canonical CSS primitives in `ui/src/styles/design-system.css` (see [`docs/DESIGN_SYSTEM.md`](../../../docs/DESIGN_SYSTEM.md)) instead of hand-rolling local buttons, segmented groups, sliders, inputs, toggle switches, or badges.

## Composable CSS System (`ui/src/styles/design-system.css`)

- **Buttons**: `.btn` + size (`.btn-sm` 24px / `.btn-md` 30px / `.btn-lg` 34px) + variant (`.btn-primary`, `.btn-accent`, `.btn-secondary`, `.btn-ghost`, `.btn-accent-soft`, `.btn-warn`, `.btn-danger`, `.btn-danger-outline`) + optional shape (`.btn-icon`, `.btn-pill`).
- **Segmented Controls (2 variants)**: tracked (`.seg` / `.mode-switcher`) with track background & border, and bare (`.seg.seg-bare` / `.mode-switcher.mode-switcher-bare`) without outer background/border.
- **Inputs (2 variants)**: boxed inputs (`.ui-input`, `.ui-search-box`) with 1px borders for forms, modals, and popovers; **protected seamless inline inputs** (video table filename search and filter-page compound inputs) keep their own borderless design and must not be altered.

## Available Components

| File | Use For |
| --- | --- |
| `Button.svelte` | Unified composable button (`size`: `sm`/`md`/`lg`, `variant`: `primary`/`accent`/`secondary`/`ghost`/`accent-soft`/`warn`/`danger`/`danger-outline`, `iconOnly`, `pill`) |
| `AddMediaButtons.svelte` | Unified `Files \| Folder` segmented control (shared by the top Action Bar and Status Bar Lineage Popover) |
| `EmptyMediaActions.svelte` | Unified `Browse Folder…` (primary) + `Add Files…` (secondary) empty-state action pair |
| `SwitchRow.svelte` | Unified toggle switch row/tile/card (`<input type="checkbox" class="switch-chk">`) for Settings, Sidebar, and Queue Setup |
| `SegmentedControl.svelte` | Unified segmented switcher (`.mode-switcher`), supporting `bare` (no outer background/border), `variant="grid"`, `role="tablist"` keyboard nav, `iconPath`, `dataAttrs`, and `{#snippet content}` |
| `WorkspaceModeRail.svelte` | Bare Settings-style pill-chip workspace mode switcher (`Explore`, `Transcode`, `Playground`, `Edit`, `Organize`, `Repair`) preserving each mode's icon and per-mode accent color |
| `Slider.svelte` | Unified range slider (`.ui-slider`) with fill percentage and optional quick-value `presets` chips |
| `Select.svelte` | Unified composable `<select>` (`.ui-select`, `sm`/`md`/`lg`) |
| `SearchInput.svelte` | Unified boxed search input (`.ui-search-box`) with icon, optional `/` shortcut badge, match count, and clear button |
| `Badge.svelte` | Unified status/count pill (`.ui-badge`, `neutral`/`accent`/`ok`/`warn`/`danger` × `sm`/`md`, optional `ondismiss`) |
| `ProgressBar.svelte` | Unified determinate / indeterminate progress bar (`.progress-track`) |
| `DropdownMenu.svelte` | Unified floating dropdown / popover menu container (`.ms-dropdown-menu`) |
