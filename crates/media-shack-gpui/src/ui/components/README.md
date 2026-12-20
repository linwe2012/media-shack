# GPUI Shared UI Components (`crates/media-shack-gpui/src/ui/components/`)

Always import shared controls from `crate::ui::components::*` (see [`docs/DESIGN_SYSTEM.md`](../../../../../docs/DESIGN_SYSTEM.md)) instead of hand-rolling local `div()` primitives in view files (`app_shell/*`, `organize_view.rs`, `queue_view.rs`, `library_view.rs`, `repair_view.rs`, `job_details.rs`, `preview_modal.rs`, `palette.rs`).

## Unified Sizing & Variants

- **Height & Radius Scale**: `CTRL_H_SM` (`24px` / `6px`), `CTRL_H_MD` (`30px` / `8px`), `CTRL_H_LG` (`34px` / `8px`).
- **Segmented Controls (2 variants)**: tracked (`seg_track`, `seg_track_bar`, `seg_track_grid`) with track background/border, and bare (`seg_bare_bar`) without outer background/border (used for Settings-style pill chips and the Workspace Mode Rail).
- **Inputs (2 variants)**: boxed inputs (`ui_input_box`, `ui_search_box`) with 1px borders; **protected seamless inline inputs** (video table filename search and filter-page compound bars) intentionally keep their own chrome.

## Available Primitives

| Module | Exports | Use For |
| --- | --- | --- |
| `buttons.rs` | `ButtonSize`, `ButtonVariant`, `CTRL_H_SM`, `CTRL_H_MD`, `CTRL_H_LG`, `ui_button`, `ui_button_with_icon`, `ui_icon_button`, `lucide_icon`, `toolbar_control_btn`, `modal_btn`, `detail_pill_btn`, `add_media_segmented_group`, `empty_media_actions` | All composable buttons (sm/md/lg × primary/secondary/ghost/accent-soft/warn/danger/danger-soft), icon buttons, Action Bar & Lineage Popover `Files \| Folder` segmented group, empty-state actions |
| `toggles.rs` | `render_toggle_pill`, `switch_row`, `checkbox`, `choice_pill`, `filter_chip`, `toggle_chip`, `sidebar_multi_select_stack`, `sidebar_multi_select_row`, `sidebar_multi_select_row_group`, `sidebar_multi_select_chip` | 36×20 pill switches, 15×15 selection checkboxes, multi-select filter chips, bordered option toggle chips, sidebar multi-select lists & chip rows |
| `segmented.rs` | `toolbar_seg_group`, `seg_track`, `seg_track_bar`, `seg_bare_bar`, `seg_track_grid`, `seg_grid_row`, `seg_option`, `seg_option_base`, `sidebar_seg_pair` | Tracked and bare segmented tracks & switchers |
| `sliders.rs` | `SliderPreset`, `slider_field`, `slider_with_presets` | Labeled `MediaSlider` fields with optional clickable quick-value preset chips |
| `inputs.rs` | `ui_input_box`, `ui_search_box` | Standard boxed text inputs and search boxes with icon, shortcut hint, count, and clear button |
| `progress.rs` | `progress_track`, `progress_bar` | Determinate progress bars and multi-segment progress tracks |
| `menus.rs` | `dropdown_menu_surface`, `dropdown_menu_header`, `dropdown_menu_item` | Floating `deferred(...)` dropdowns and popovers |
| `surfaces.rs` | `BadgeTone`, `BadgeSize`, `ui_badge`, `settings_status_pill`, `sidebar_card`, `modal_backdrop`, `metric_pill`, `status_badge`, `status_row` | Unified badges/pills, sidebar cards, modal overlays, status rows |
