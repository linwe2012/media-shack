//! Shared, reusable UI component primitives for the Media Shack GPUI frontend.
//!
//! **Agent & Contributor Rule**: Always import controls from `crate::ui::components::*`
//! instead of hand-rolling inline `div()` buttons, checkboxes, toggle switches,
//! segmented groups, sliders, inputs, badges, dropdown surfaces, progress bars,
//! cards, or modal backdrops. See `docs/DESIGN_SYSTEM.md` for full guidelines.

pub mod buttons;
pub mod inputs;
pub mod menus;
pub mod motion;
pub mod progress;
pub mod review;
pub mod segmented;
pub mod sliders;
pub mod surfaces;
pub mod toggles;

pub use buttons::{
    add_media_segmented_group, detail_pill_btn, empty_media_actions, lucide_icon, modal_btn,
    modal_btn_when, status_bar_btn, status_bar_sep, toolbar_control_btn, ui_button,
    ui_button_with_icon, ui_icon_button, ButtonSize, ButtonVariant, CTRL_BAR_HEIGHT,
    CTRL_BAR_INNER_HEIGHT, CTRL_BAR_INNER_RADIUS, CTRL_BAR_RADIUS, CTRL_H_LG, CTRL_H_MD,
    CTRL_H_SM, CTRL_RADIUS_MD, CTRL_RADIUS_SM,
};
pub use inputs::{ui_input_box, ui_search_box};
pub use menus::{
    dropdown_menu_header, dropdown_menu_item, dropdown_menu_surface, dropdown_menu_surface_base,
};
pub use motion::play_pause_icon;
pub use progress::{progress_bar, progress_track};
pub use segmented::{
    seg_bare_bar, seg_grid_row, seg_option, seg_option_base, seg_track, seg_track_bar,
    seg_track_grid, sidebar_seg_pair, toolbar_seg_group,
};
pub use crate::ui::slider::SliderScale;
pub use sliders::{
    slider_field, slider_marker_row, slider_value_pill, slider_with_presets, SliderPreset,
};
pub use surfaces::{
    dismissible_pill, metric_pill, modal_backdrop, modal_scroll_region, pill_badge,
    popover_backdrop, settings_status_pill, sidebar_card, status_badge, status_dot, status_row,
    ui_badge, BadgeSize, BadgeTone, SettingsPillTone,
};
pub use toggles::{
    checkbox, choice_pill, filter_chip, render_toggle_pill, sidebar_multi_select_chip,
    sidebar_multi_select_row, sidebar_multi_select_row_group, sidebar_multi_select_stack,
    toggle_chip,
};
