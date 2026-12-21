// Canonical UI primitives for Media Shack (Tauri / Svelte 5).
// Feature workspaces should import controls from here (or ../components)
// rather than hand-rolling raw <button>, <input>, or <select> elements.
export { default as Badge } from '../components/Badge.svelte';
export { default as Button } from '../components/Button.svelte';
export { default as SearchInput } from '../components/SearchInput.svelte';
export { default as SegmentedControl } from '../components/SegmentedControl.svelte';
export { default as Select } from '../components/Select.svelte';
export { default as Slider } from '../components/Slider.svelte';
export type { SliderPreset, SliderScale } from '../components/Slider.svelte';
export { default as SwitchRow } from '../components/SwitchRow.svelte';
export { default as WorkspaceModeRail } from '../components/WorkspaceModeRail.svelte';
