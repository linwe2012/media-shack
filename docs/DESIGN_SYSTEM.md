# Media Shack Design System

Unified, composable UI primitive specification shared across **Tauri (Svelte 5 + CSS)** and **GPUI (Rust)**.

## Core Principles

1. **Compose, don't override**: Never write page-scoped CSS overrides (`.some-page .btn { height: ... }`). Compose size, variant, and shape classes on the element itself (e.g. `class="btn btn-sm btn-accent"` or `<Button size="sm" variant="primary">`).
2. **Unified height & radius scale** across both frontends:
   - **`sm`**: `24px` height, `6px` border-radius (`CTRL_H_SM` / `CTRL_RADIUS_SM`)
   - **`md`** (default): `30px` height, `8px` border-radius (`CTRL_H_MD` / `CTRL_RADIUS_MD`)
   - **`lg`**: `34px` height, `8px` border-radius (`CTRL_H_LG` / `CTRL_RADIUS_MD`)
3. **Layout & icon parity, independent palettes**: Tauri and GPUI share identical geometry, component structure, and Lucide icons while keeping each app's native theme tokens.
4. **Border Rule — Containment & Contrast (One Border Per Visual Boundary)**:
   A control gets a `1px` border **only** when it sits directly on a surface *and* its fill alone doesn't strongly separate it from that surface:
   - **Tier 1 — Solid, high-contrast fills → No border**: `Primary` (`Start`), `Danger`, `Warn`. Their opaque fill already defines a sharp silhouette; adding a border creates visual noise and double-alpha rings when disabled.
   - **Tier 2 — Nested items inside an already-bordered container → No border (never double-border)**: Active segments inside tracked segmented controls (`Queue Setup | Preview`, `Videos | Queue`, `list | grid | chart`, search-bar mode toggles `Name | Path | .*`), active rows/chips inside `sidebar_multi_select_stack` / `sidebar_multi_select_row_group`. The outer container owns the border; the selected inner item uses fill elevation alone.
   - **Tier 3 — Standalone neutral or faint-tint controls on a surface → `1px` border**: Neutral surface buttons (`Add Files | Folder`, `Filters ▾`, `Columns ▾`, `Actions ▾`, `← Back`, `Secondary` / `.btn-secondary`), outlined buttons (`.btn-danger-outline`), outer segmented tracks, boxed inputs, cards/popovers, and standalone bare faint-tint pills sitting directly on a surface with no outer track (e.g., the top **Workspace Mode Rail** `Explore / Transcode / Playground / Edit / Organize / Repair`, active standalone `AccentSoft` / `DangerSoft` buttons, and active standalone filter/preset/Settings jump chips).
   - **Table Row Utility Actions (`Delta`, quiet `Stop`) → Borderless & Backgroundless at rest**: Per-row utility actions such as **Delta** (`.btn.btn-sm.btn-row-ghost` in Tauri; transparent borderless `div` in GPUI) and quiet **Stop** (`.btn.btn-sm.btn-stop-quiet`) MUST have **no border and no background fill at rest** (muted text only), revealing only a subtle background tint on hover. Never allow base `.btn` rules to cascade a border or surface fill onto row-ghost buttons.
   - **High Contrast accessibility**: `data-theme="high-contrast"` / `Palette::is_high_contrast()` keeps crisp borders everywhere for WCAG AAA separation.

---

## 1. Buttons

- **Tauri CSS**: `.btn` + size (`.btn-sm` | `.btn-md` | `.btn-lg`) + variant (`.btn-primary` / `.btn-accent` | `.btn-secondary` | `.btn-ghost` | `.btn-row-ghost` | `.btn-stop-quiet` | `.btn-row-soft` | `.btn-accent-soft` | `.btn-warn` | `.btn-danger` | `.btn-danger-outline`) + shape (`.btn-icon`, `.btn-pill`).
- **Table Row Utility Buttons**: Use `.btn.btn-sm.btn-row-ghost` (for `Delta` and similar row actions) or `.btn.btn-sm.btn-stop-quiet` (for per-row `Stop`) — strictly borderless and backgroundless at rest with hover-only tint, matching GPUI's transparent borderless row action styling.
- **Tauri Svelte**: `<Button size="sm|md|lg" variant="primary|accent|secondary|ghost|accent-soft|warn|danger" iconOnly pill>`
- **GPUI Rust**: `ui_button`, `ui_button_with_icon`, `ui_icon_button` with `ButtonSize::{Sm, Md, Lg}` and `ButtonVariant::{Primary, Secondary, Ghost, Danger, Warn, AccentSoft}`.
- **Legacy helpers** (`modal_btn`, `modal_btn_when`, `detail_pill_btn`, `empty_media_actions`) delegate directly to `ui_button_with_icon`.

## 2. Segmented Controls (2 Variants)

Two intentional surface variants exist depending on visual weight:

1. **Tracked (with background & border)** — default for toolbars, settings cards, and sidebar selectors:
   - **Tauri**: `.mode-switcher` / `.seg` (or `<SegmentedControl />` with `bare={false}`).
   - **GPUI**: `seg_track()`, `seg_track_bar()`, `seg_track_grid()`, `toolbar_seg_group()`, `sidebar_seg_pair()`.
2. **Bare (no track background or outer border)** — for lightweight inline switches, header toggles, and dense sub-bars where a recessed box adds clutter:
   - **Tauri**: `.mode-switcher.mode-switcher-bare` / `.seg.seg-bare` (or `<SegmentedControl bare />`).
   - **GPUI**: `seg_bare_bar()` with `seg_option()` / `seg_option_base()`.

## 3. Switches & Toggles

- **Tauri**: `<SwitchRow />` and `.switch-chk` (36×20 pill switch; `.switch-sm` for 30×16 compact rows).
- **GPUI**: `switch_row(...)` + `render_toggle_pill(on)` + `toggle_chip(...)`.

## 4. Sliders with Quick-Value Presets

- **Tauri**: `<Slider min max step bind:value label valueDisplay presets={[...]} />` and `.ui-slider` / `.ui-slider-presets` / `.ui-slider-preset`.
- **GPUI**: `MediaSlider` wrapped by `slider_field(...)` or `slider_with_presets(...)` (`components/sliders.rs`) with clickable `Sm` quick-value preset chips (e.g., CRF `18 / 22 / 26 / 30`, Transparency `60% / 80% / 100%`).

## 5. Single-Item Selectors (`<select>` & Dropdowns)

- **Tauri**: `.ui-select` (`.ui-select-sm` | `.ui-select-md` | `.ui-select-lg`) and `<Select />`, plus `<DropdownMenu />`.
- **GPUI**: `dropdown_menu_item` (`components/menus.rs`) and `seg_option` / `choice_pill` for compact inline selectors.

## 6. Multi-Item Selectors (Checkboxes & Filter Chips)

- **Tauri**: `.ui-checkbox` (15×15 rounded 4px) and `.ui-chip` (`.ui-chip-sm` | `.ui-chip-md` | `.ui-chip-pill` + `.is-active`).
- **GPUI**: `checkbox(...)`, `filter_chip(...)`, `sidebar_multi_select_stack()`, `sidebar_multi_select_row(...)`, `sidebar_multi_select_row_group()`, `sidebar_multi_select_chip(...)`.

## 7. Text & Search Inputs (2 Variants)

Two intentional input variants exist:

1. **Boxed Input / Search Box** — visible `1px solid var(--border)` frame that clearly separates the input from its surrounding surface. Used in forms, modals, Settings search, Sources popover/window search, and inspector fields:
   - **Tauri**: `.ui-input` (`.ui-input-sm` | `.ui-input-md` | `.ui-input-lg`) and `<SearchInput />` (`.ui-search-box`).
   - **GPUI**: `ui_input_box(...)` and `ui_search_box(...)` (`components/inputs.rs`).
2. **Seamless / Specially Designed Inline Inputs (Protected — Do Not Override)**:
   - The **video list table filename search** and the **Filter & Smart Selection page compound inputs** (`.fr-compound-input`, `.fr-rule-input-bar`, and inline table header filter inputs) are intentionally designed without standard box chrome to integrate seamlessly into the table and filter surfaces. Do not replace them with boxed `.ui-input` chrome.

## 8. Badges / Pills / Tags

- **Tauri**: `.ui-badge` (`.ui-badge-sm` | `.ui-badge-md`) + tone (`.ui-badge-neutral` | `.ui-badge-accent` | `.ui-badge-ok` | `.ui-badge-warn` | `.ui-badge-danger`) and `<Badge />`.
- **GPUI**: `ui_badge(label, BadgeTone, BadgeSize)` (`components/surfaces.rs`), alongside `pill_badge`, `status_badge`, `metric_pill`, `settings_status_pill`, and `dismissible_pill`.
