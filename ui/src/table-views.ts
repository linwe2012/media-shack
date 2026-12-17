import { SvelteSet } from "svelte/reactivity";

// Legacy layout values are read-only defaults. Never write a new tab's
// layout to a global key, even when the tab is temporarily unavailable.
const keys = [
  "ms_encode_view_mode", "ms_explore_view_mode", "ms_metric_bar_mode",
  "ms_encode_preview_col", "ms_encode_table_cols", "ms_queue_table_cols",
  "ms_encode_col_widths_v8", "ms_queue_col_widths_v8", "ms_queue_col_order",
  "ms_encode_subview", "ms_filter_drawer_open",
];

let dbTablePrefs: Record<string, Record<string, string>> = {};
let saveTablePrefsFn: ((payload: Record<string, Record<string, string>>) => void) | null = null;
let saveTablePrefsTimer: ReturnType<typeof setTimeout> | null = null;

function scheduleDbTablePrefsSave() {
  if (!saveTablePrefsFn) return;
  if (saveTablePrefsTimer) clearTimeout(saveTablePrefsTimer);
  saveTablePrefsTimer = setTimeout(() => {
    saveTablePrefsTimer = null;
    try {
      saveTablePrefsFn?.(structuredClone(dbTablePrefs));
    } catch { /* ignore */ }
  }, 180);
}

export function setTablePreferenceSaver(fn: (payload: Record<string, Record<string, string>>) => void) {
  saveTablePrefsFn = fn;
}

export function hydrateTablePreferencesFromDb(raw: unknown) {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return;
  const merged: Record<string, Record<string, string>> = {};
  for (const [tabId, entries] of Object.entries(raw as Record<string, unknown>)) {
    if (!entries || typeof entries !== "object" || Array.isArray(entries)) continue;
    const clean: Record<string, string> = {};
    for (const [k, v] of Object.entries(entries as Record<string, unknown>)) {
      if (typeof v === "string") clean[k] = v;
    }
    if (Object.keys(clean).length > 0) merged[tabId] = clean;
  }
  for (const [tabId, entries] of Object.entries(dbTablePrefs)) {
    merged[tabId] = { ...(merged[tabId] || {}), ...entries };
  }
  dbTablePrefs = merged;
}

export function tablePreference(id: string | null | undefined, key: string): string | null {
  if (id && dbTablePrefs[id] && typeof dbTablePrefs[id][key] === "string") {
    return dbTablePrefs[id][key];
  }
  try {
    return (id && localStorage.getItem(key + ":" + id)) ?? localStorage.getItem(key);
  } catch { return null; }
}

export function setTablePreference(id: string | null | undefined, key: string, value: string) {
  if (!id) return;
  if (!dbTablePrefs[id]) dbTablePrefs[id] = {};
  const changed = dbTablePrefs[id][key] !== value;
  dbTablePrefs[id][key] = value;
  try { localStorage.setItem(key + ":" + id, value); } catch { /* storage unavailable */ }
  if (changed) scheduleDbTablePrefsSave();
}

export function removeTablePreferences(id: string) {
  if (id in dbTablePrefs) {
    delete dbTablePrefs[id];
    scheduleDbTablePrefsSave();
  }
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
