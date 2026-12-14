import { SvelteSet } from "svelte/reactivity";

// Legacy layout values are read-only defaults. Never write a new tab's
// layout to a global key, even when the tab is temporarily unavailable.
const keys = [
  "ms_encode_view_mode", "ms_explore_view_mode", "ms_metric_bar_mode",
  "ms_encode_preview_col", "ms_encode_table_cols", "ms_queue_table_cols",
  "ms_encode_col_widths_v8", "ms_queue_col_widths_v8", "ms_queue_col_order",
];

export function tablePreference(id: string | null | undefined, key: string): string | null {
  try {
    return (id && localStorage.getItem(key + ":" + id)) ?? localStorage.getItem(key);
  } catch { return null; }
}

export function setTablePreference(id: string | null | undefined, key: string, value: string) {
  if (!id) return;
  try { localStorage.setItem(key + ":" + id, value); } catch { /* storage unavailable */ }
}

export function removeTablePreferences(id: string) {
  try {
    for (const key of [...keys, "ms_checked_jobs"]) localStorage.removeItem(key + ":" + id);
  } catch { /* storage unavailable */ }
}

export function newQueueRowsView() {
  return {
    index: 0,
    logs: new SvelteSet<string>(),
    collapsed: new SvelteSet<string>(),
  };
}

export type QueueRowsView = ReturnType<typeof newQueueRowsView>;
