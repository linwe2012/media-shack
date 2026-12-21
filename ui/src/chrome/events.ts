import type { LibraryColumn, LibraryItem } from "../library-view.svelte";
import type {
  FaceEngineMode,
  OcrEngineMode,
  SettingsCachePreferences,
  SettingsFaceEngineStatus,
  SettingsLlmConfig,
  SettingsOcrEngineStatus,
  SettingsVisionEngineStatus,
  ThemeMode,
  VisionEngineMode,
  WindowGlassStyle,
  WindowMaterialMode,
} from "../settings-view.svelte";
import type { BackgroundTaskPolicy, ResourceBudgets } from "../tasks-view.svelte";

export type AccentName = "neutral" | "amber" | "sage" | "custom";

export interface CatalogDupStatusDetail {
  status?: string;
  pct?: number;
  count?: number | null;
  phase?: string;
  scanned?: boolean;
}

export interface EngineChangedDetail<TStatus> {
  status?: TStatus;
  downloading?: boolean;
  error?: string;
}

export interface AppEventMap {
  // Navigation & view switching
  "ms-request-switch-view": { view: string };
  "ms-view-changed": { view: string };
  "ms-open-settings-tab": void;
  "ms-settings-back": void;
  "ms-open-tools-modal": void;
  "ms-open-message-center": undefined;
  "ms-open-command-palette": void;
  "ms-open-organize-subtab": { subtab: string };
  "ms-open-tab-encode": void;
  "ms-org-tool-activated": { tool: string };
  "ms-org-tool-deactivated": void;

  // Settings & preferences
  "ms-settings-theme": { theme: ThemeMode };
  "ms-settings-interface-font": { font: string };
  "ms-settings-accent": { accent: AccentName; hex?: string };
  "ms-settings-window-material": { mode: WindowMaterialMode };
  "ms-settings-glass-style": { style: WindowGlassStyle };
  "ms-settings-transparency": { titlebarTransparency?: number; bgTransparency?: number };
  "ms-settings-auto-update": { enabled: boolean };
  "ms-settings-show-status-bar": { enabled: boolean };
  "ms-settings-show-cpu-usage": { enabled: boolean };
  "ms-settings-ffmpeg-source": { mode: "auto" | "managed" | "custom" };
  "ms-settings-show-inline-preview": { enabled: boolean };
  "ms-settings-preview-muted": { enabled: boolean };
  "ms-settings-queue-recovery": { autoRetryInterrupted: boolean; autoResumeQueue: boolean };
  "ms-settings-reset-permanent-replace": Record<string, never>;
  "ms-settings-confirm-replace-original": { enabled?: boolean; sessionMuted?: boolean };
  "ms-settings-confirm-replace-larger": { enabled?: boolean; sessionMuted?: boolean };
  "ms-settings-replace-permanent-delete": { enabled: boolean };
  "ms-settings-quit-on-close-when-idle": { enabled: boolean };
  "ms-settings-table-font-size": { size: number };
  "ms-settings-dev-sandbox": { enabled: boolean };
  "ms-settings-check-updates": void;
  "ms-settings-download-update": { autoInstall: boolean };
  "ms-settings-cancel-update": undefined;
  "ms-settings-open-releases": void;
  "ms-settings-reveal-update": void;
  "ms-settings-open-tools": void;
  "ms-settings-resource-download": { id: string; force?: boolean };
  "ms-settings-backup-catalog": void;
  "ms-settings-faces-enabled": { enabled: boolean };
  "ms-settings-toggle-llm": { enabled: boolean };
  "ms-settings-save-llm": { config: SettingsLlmConfig };
  "ms-settings-ocr-approve-all": void;
  "ms-settings-ocr-refresh": void;
  "ms-settings-ocr-stop": void;
  "ms-settings-add-alias": { alias: string; canonical: string; saved: () => void };
  "ms-settings-ocr-review": { id: string; approve: boolean };
  "ms-settings-ocr-mode": { mode: OcrEngineMode };
  "ms-settings-ocr-download": void;
  "ms-settings-vision-mode": { mode: VisionEngineMode };
  "ms-settings-vision-download": void;
  "ms-settings-face-mode": { mode: FaceEngineMode };
  "ms-settings-face-download": { profile?: string };
  "ms-settings-cache-refresh": void;
  "ms-settings-cache-toggle": { id: keyof SettingsCachePreferences; enabled: boolean; retry?: boolean };
  "ms-settings-cache-clear": { id: string; label?: string };
  "ms-settings-cache-clear-all": void;

  // Engine, catalog & tab broadcasts
  "ms-tools-refreshed": void;
  "ms-faces-enabled-changed": { enabled: boolean };
  "ms-ocr-engine-changed": EngineChangedDetail<SettingsOcrEngineStatus>;
  "ms-vision-engine-changed": EngineChangedDetail<SettingsVisionEngineStatus>;
  "ms-face-engine-changed": EngineChangedDetail<SettingsFaceEngineStatus>;
  "ms-catalog-dup-status": CatalogDupStatusDetail;
  "ms-reload-ffprobe": { scope?: "tab" | "selected" | string };
  "ms-dev-create-mock-organize-50k": { count?: number };

  // Background tasks
  "ms-tasks-count-changed": { count: number };
  "ms-bg-refresh-tasks": void;
  "ms-bg-policy-update": { policy: BackgroundTaskPolicy };
  "ms-bg-pause-all": void;
  "ms-bg-resume-all": void;
  "ms-bg-stop-all": void;
  "ms-bg-stop-category": { category: string };
  "ms-bg-previews-paused": void;
  "ms-bg-previews-resumed": void;
  "ms-tasks-save-budgets": { budgets: ResourceBudgets };
  "ms-task-pause": { taskId: string };
  "ms-task-resume": { taskId: string };
  "ms-task-cancel": { taskId: string };
  "ms-task-cancel-all": void;

  // Library, People & Duplicates
  "ms-library-sort": { column: LibraryColumn };
  "ms-library-select": {
    item: LibraryItem;
    index: number;
    shiftKey: boolean;
    ctrlKey: boolean;
    metaKey: boolean;
    checkbox: boolean;
  };
  "ms-library-context": { item: LibraryItem; point: import("../components/queue-row-menu").ContextMenuPoint };
  "ms-library-select-all": { selected: boolean };
  "ms-face-group-select": { id: string };
  "ms-face-label": { id: string; label: string };
  "ms-face-merge": { id: string };
  "ms-face-split": { id: string };
  "ms-face-exclude": { id: string };
  "ms-duplicate-group-select": { groupId: string };
  "ms-duplicate-merge-tags": void;
  "ms-duplicate-dismiss": void;
  "ms-duplicate-retry": undefined;
  "ms-duplicate-trash": { fileKeys: string[] };
}

type AppEventHandler<K extends keyof AppEventMap> = (detail: AppEventMap[K]) => void;

const listeners = new Map<keyof AppEventMap, Set<(detail: unknown) => void>>();

export function onAppEvent<K extends keyof AppEventMap>(
  type: K,
  handler: AppEventHandler<K>,
): () => void {
  let set = listeners.get(type);
  if (!set) {
    set = new Set();
    listeners.set(type, set);
  }
  const wrapped = handler as (detail: unknown) => void;
  set.add(wrapped);
  return () => {
    set?.delete(wrapped);
    if (set && set.size === 0) {
      listeners.delete(type);
    }
  };
}

export function emitAppEvent<K extends keyof AppEventMap>(
  type: K,
  ...args: AppEventMap[K] extends void ? [] : [detail: AppEventMap[K]]
): void {
  const set = listeners.get(type);
  if (!set || set.size === 0) return;
  const detail = args[0];
  for (const fn of Array.from(set)) {
    fn(detail);
  }
}
