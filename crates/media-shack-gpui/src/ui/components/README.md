# GPUI Shared UI Components (`crates/media-shack-gpui/src/ui/components/`)

Always import shared controls from `crate::ui::components::*` instead of hand-rolling local `div()` primitives in view files (`app_shell.rs`, `organize_view.rs`, `queue_view.rs`, `library_view.rs`, `repair_view.rs`, `job_details.rs`, `preview_modal.rs`, `palette.rs`).

## Available Primitives

| Module | Exports | Use For |
| --- | --- | --- |
| `buttons.rs` | `CTRL_BAR_HEIGHT`, `CTRL_BAR_RADIUS`, `CTRL_BAR_INNER_HEIGHT`, `CTRL_BAR_INNER_RADIUS`, `lucide_icon`, `toolbar_control_btn`, `modal_btn`, `detail_pill_btn`, `add_media_segmented_group`, `empty_media_actions` | Toolbar buttons, primary/secondary modal/panel buttons, inspector icon+label pills, unified Action Bar & Lineage Popover `Files \| Folder` segmented group, unified empty-state `Browse Folder…` + `Add Files…` actions |
| `toggles.rs` | `render_toggle_pill`, `checkbox`, `choice_pill`, `toggle_chip`, `sidebar_multi_select_stack`, `sidebar_multi_select_row`, `sidebar_multi_select_row_group`, `sidebar_multi_select_chip` | 36×20 pill switches, 15×15 selection checkboxes, choice/filter pills, bordered option toggle chips, sidebar multi-select lists & chip rows |
| `segmented.rs` | `toolbar_seg_group`, `seg_track`, `seg_track_bar`, `seg_track_grid`, `seg_grid_row`, `seg_option`, `seg_option_base`, `sidebar_seg_pair` | All segmented tracks & switchers (canonical `CTRL_BAR_RADIUS = 8px` outer, `CTRL_BAR_INNER_RADIUS = 6px` inner, `2px` padding/gap) |
| `progress.rs` | `progress_track`, `progress_bar` | Determinate progress bars and multi-segment progress tracks |
| `menus.rs` | `dropdown_menu_surface`, `dropdown_menu_header`, `dropdown_menu_item` | Floating `deferred(...)` dropdowns and popovers |
| `surfaces.rs` | `sidebar_card`, `modal_backdrop`, `metric_pill`, `status_badge`, `status_row` | Sidebar cards, modal overlays, metric badges, status pills and status rows |
