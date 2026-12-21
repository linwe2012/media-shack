import { formatBytesBinary, formatDurationOrDash } from './format-media';
import { mount, tick, type Component } from 'svelte';
import { createLatestWrite } from './controllers/latest-write';
import { chromeState, desktopFileDialog, showToast } from './chrome/chrome.svelte';
import { emitAppEvent, onAppEvent } from './chrome/events';
import { historyPageSize, platformUi, type AssetDetail, type CatalogEntry, type FileOperationPreview, type OrganizationHistory } from './platform/platform-ui.svelte';
import LibraryItems from './LibraryItems.svelte';
import PeopleGroups from './PeopleGroups.svelte';
import PeopleDetail from './PeopleDetail.svelte';
import SettingsWorkspace from './SettingsWorkspace.svelte';
import DuplicateGroups from './DuplicateGroups.svelte';
import DuplicateDetail from './DuplicateDetail.svelte';
import RepairResult from './RepairResult.svelte';
import IntegrityHistory from './IntegrityHistory.svelte';
import TasksWorkspace from './TasksWorkspace.svelte';
import {
  setLibraryView,
  libraryRowKey,
  type CatalogPage,
  type LibraryCollection,
  type LibraryColumn,
  type LibraryItem,
  type LibraryRoot,
  type LibraryTagSummary,
  type LibraryVolume,
  type SemanticHit,
  type DuplicateGroup,
} from './library-view.svelte';
import { updatePeopleView, type FaceGroup, type FaceObservation } from './people-view.svelte';
import { controlChecked, controlValue } from './dom-controls';
import type { AppSnapshot } from './app-domain';
import type { TrashPreviewPlan } from './file-commands';
import {
  settingsView as settingsRune,
  updateSettingsView,
  interfaceFontKey,
  type FaceEngineMode,
  type OcrEngineMode,
  type ResourceCatalogStatus,
  resourceReport,
  type ResourceDownloadOutcome,
  type SettingsCacheOverview,
  type SettingsCachePreferences,
  type SettingsFaceEngineStatus,
  type SettingsLlmConfig,
  type SettingsOcrDetection,
  type SettingsOcrEngineStatus,
  type SettingsVisionEngineStatus,
  type TagSuggestionRecord,
  type VisionEngineMode,
  type SettingsUpdateCheck,
  type SettingsUpdateProgress,
  type ThemeMode,
  type WindowGlassStyle,
  type WindowMaterialMode,
} from './settings-view.svelte';
import { duplicateView, setDuplicateGroups, setDuplicateLoadError } from './duplicate-view.svelte';
import { setIntegrityHistory, setRepairDiagnosis, setRepairResult, type IntegrityHistory as IntegrityHistoryRecord, type RepairDiagnosis, type RepairResult as RepairResultData } from './repair-view.svelte';
import { isLiveTask, previewConversion, previewInterrupted, setBackgroundPolicy, setTaskResources, tasksView, type BackgroundTaskPolicy, type CacheStats, type ResourceBudgets, type TaskRecord } from './tasks-view.svelte';

interface DuplicateProgress {
  task_id?: string;
  state: string;
  pct: number;
  phase?: string;
  done?: number;
  total?: number;
  current_file?: string;
  label?: string;
  reduced_coverage_buckets?: number;
}

type AccentName = 'neutral' | 'amber' | 'sage' | 'custom';
interface WindowMaterialInfo {
  platform: string;
  macos_major: number | null;
  supports_blur: boolean;
  supports_liquid_glass: boolean;
  supports_mica: boolean;
}

interface IntegrityCheck { status: string; details: string | null; }
interface MetadataSyncReport { target: string; status: string; message: string; }
interface BlackFrozenReport { sampled_frames: number; black_ratio: number; frozen_intervals: Array<[number, number]>; }
interface TrashResult { outcomes: Array<{ moved: boolean; filename: string; error: string | null }>; moved_count: number; failed_count: number; }
interface LlmProposal { summary: string; suggested_tags: Array<[string, string[]]>; rename_preview: FileOperationPreview | null; move_preview: FileOperationPreview | null; }
interface OrganizationExecuteResult { errors: string[]; succeeded: number; failed: number; }
interface CacheBudgetStats extends CacheStats {}

export function startPlatform() {
  const { core, event } = window.__TAURI__;
  const dialog = desktopFileDialog();
  const invoke = core.invoke;
  const $ = (id: string): HTMLElement | null => document.getElementById(id);
  const required = <T extends HTMLElement>(id: string): T => {
    const element = $(id);
    if (!element) throw new Error(`Missing required platform UI element: #${id}`);
    return element as T;
  };
  const control = (id: string): HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement => {
    const element = $(id);
    if (!(element instanceof HTMLInputElement || element instanceof HTMLSelectElement || element instanceof HTMLTextAreaElement)) {
      throw new Error(`Missing or invalid platform control: #${id}`);
    }
    return element;
  };
  const input = (id: string): HTMLInputElement => required<HTMLInputElement>(id);
  const select = (id: string): HTMLSelectElement => required<HTMLSelectElement>(id);
  const button = (id: string): HTMLButtonElement => required<HTMLButtonElement>(id);

  const libraryMain = document.querySelector('.lib-main');
  if (libraryMain) {
    const slot = document.createElement('div');
    slot.className = 'lib-items-svelte-root';
    Object.assign(slot.style, { flex: '1', minHeight: '0', display: 'flex', flexDirection: 'column' });
    libraryMain.insertBefore(slot, libraryMain.firstChild);
    document.getElementById('lib-table-wrap')?.remove();
    document.getElementById('lib-grid-wrap')?.remove();
    mount(LibraryItems as Component<Record<string, never>>, { target: slot, renderer: undefined });
  }
  const peopleGroupsRoot = document.getElementById('people-groups-list');
  const peopleDetailRoot = document.getElementById('people-detail-pane');
  if (peopleGroupsRoot && peopleDetailRoot) {
    peopleGroupsRoot.replaceChildren();
    peopleDetailRoot.replaceChildren();
    mount(PeopleGroups as Component<Record<string, never>>, { target: peopleGroupsRoot, renderer: undefined });
    mount(PeopleDetail as Component<Record<string, never>>, { target: peopleDetailRoot, renderer: undefined });
  }
  const settingsRoot = document.getElementById('settings-workspace');
  if (settingsRoot) mount(SettingsWorkspace as Component<Record<string, never>>, { target: settingsRoot, renderer: undefined });
  const duplicateGroupsRoot = document.getElementById('dup-groups-list');
  const duplicateDetailRoot = document.getElementById('dup-detail-pane');
  if (duplicateGroupsRoot && duplicateDetailRoot) {
    duplicateGroupsRoot.replaceChildren();
    duplicateDetailRoot.replaceChildren();
    mount(DuplicateGroups as Component<Record<string, never>>, { target: duplicateGroupsRoot, renderer: undefined });
    mount(DuplicateDetail as Component<Record<string, never>>, { target: duplicateDetailRoot, renderer: undefined });
  }
  const repairResultRoot = document.getElementById('repair-result-panel');
  const integrityHistoryRoot = document.getElementById('integrity-history-panel');
  if (repairResultRoot && integrityHistoryRoot) {
    repairResultRoot.replaceChildren();
    integrityHistoryRoot.replaceChildren();
    mount(RepairResult as Component<Record<string, never>>, { target: repairResultRoot, renderer: undefined });
    mount(IntegrityHistory as Component<Record<string, never>>, { target: integrityHistoryRoot, renderer: undefined });
  }
  const tasksRoot = document.getElementById('tasks-workspace');
  if (tasksRoot) mount(TasksWorkspace as Component<Record<string, never>>, { target: tasksRoot, renderer: undefined });

  onAppEvent('ms-library-sort', ({ column }) => {
    const sortMap: Partial<Record<LibraryColumn, string>> = { size: 'size', duration: 'duration', resolution: 'resolution', codec: 'codec', bitrate: 'bitrate', filename: 'filename' };
    const sortBy = sortMap[column];
    if (!sortBy) return;
    if (state.filter.sort_by === sortBy) state.filter.sort_dir = state.filter.sort_dir === 'asc' ? 'desc' : 'asc';
    else { state.filter.sort_by = sortBy; state.filter.sort_dir = 'asc'; }
    refreshLibrary();
  });
  onAppEvent('ms-library-select', (detail) => {
    handleRowSelect(detail.item, detail.index, state.semanticResults ? libraryViewItems() : state.catalogPage.items, {
      shiftKey: detail.shiftKey, ctrlKey: detail.ctrlKey, metaKey: detail.metaKey, target: { type: detail.checkbox ? 'checkbox' : 'row' },
    });
  });
  onAppEvent('ms-library-context', (detail) => {
    const rowKey = libraryRowKey(detail.item);
    if (!state.selectedRows.has(rowKey)) {
      state.selectedRows.clear();
      state.selectedRows.set(rowKey, detail.item);
      state.activeFileKey = detail.item.file_key;
      state.activeRowKey = rowKey;
      renderLibraryItems(); updateSelectionPill();
    }
    openLibraryContextMenu(detail.point, detail.item);
  });
  onAppEvent('ms-library-select-all', ({ selected }) => {
    const items = libraryViewItems();
    items.forEach((item) => selected ? state.selectedRows.set(libraryRowKey(item), item) : state.selectedRows.delete(libraryRowKey(item)));
    renderLibraryItems(); updateSelectionPill();
  });
  onAppEvent('ms-face-group-select', ({ id }) => {
    state.selectedFaceGroupId = id;
    refreshPeopleView();
  });
  onAppEvent('ms-face-label', ({ id, label }) => {
    void invoke('faces_label_group', { groupId: id, label }).then(refreshPeopleView)
      .catch((err) => showToast(`Could not rename the face group: ${String(err)}`, "warn"));
  });
  onAppEvent('ms-face-merge', async ({ id }) => {
    const defaultTarget = state.faceGroups.find((group) => group.id !== id)?.id || '';
    const target = await promptInAppModal('Merge Face Group', 'Target group ID to merge into:', defaultTarget, 'Merge');
    if (target) {
      void invoke('faces_merge_groups', { sourceGroupId: id, targetGroupId: target })
        .then(refreshPeopleView)
        .catch((err) => showToast(`Failed to merge face groups: ${String(err)}`, 'err'));
    }
  });
  onAppEvent('ms-face-split', ({ id }) => {
    void invoke('faces_split_observation', { observationId: id }).then(refreshPeopleView)
      .catch((err) => showToast(`Could not split the face group: ${String(err)}`, "warn"));
  });
  onAppEvent('ms-face-exclude', ({ id }) => {
    void invoke('faces_exclude_observation', { observationId: id }).then(refreshPeopleView)
      .catch((err) => showToast(`Could not exclude this face: ${String(err)}`, "warn"));
  });

  // Shared platform state & selection across Resource Tabs, Library, Organize, Duplicates, Repair
  const state = {
    currentView: "transcode" as "transcode" | "settings" | "library",
    activeOrgTool: null as string | null,
    lastFacesEnabled: null as boolean | null,
    theme: localStorage.getItem("ms_theme") || "auto",
    viewMode: "table" as "table" | "grid",
    roots: [] as LibraryRoot[],
    volumes: [] as LibraryVolume[],
    collections: [] as LibraryCollection[],
    tags: [] as LibraryTagSummary[],
    catalogPage: { items: [], total_count: 0, total_bytes: 0, online_count: 0, offline_count: 0 } as CatalogPage,
    selectedRows: new Map<string, LibraryItem>(),
    activeRowKey: null as string | null,
    activeFileKey: null as string | null,
    rangeAnchor: null as string | null,
    activeCollectionId: null as string | null,
    filter: Object.assign({
      search_text: "",
      root_id: null,
      directory_prefix: null,
      include_tags: [],
      exclude_tags: [],
      tag_match_mode: "and",
      media_type: "all",
      codec: null,
      min_width: null,
      min_size_bytes: null,
      min_duration: null,
      max_duration: null,
      creator: null,
      ocr_query: null,
      integrity_status: null,
      vr_only: false,
      only_duplicates: false,
      only_untagged: false,
      only_watermarked: false,
      online_only: null,
      sort_by: "filename",
      sort_dir: "asc",
      limit: 200,
      offset: 0,
    }, JSON.parse(localStorage.getItem("ms_lib_filter") || "{}")),
    columns: JSON.parse(localStorage.getItem("ms_lib_cols") || '["filename","media_type","resolution","codec","duration","size","integrity","tags"]') as LibraryColumn[],
    semanticResults: null as SemanticHit[] | null,
    dupGroups: [] as DuplicateGroup[],
    selectedDupGroupId: null as string | null,
    orgMode: "rename" as "rename" | "move" | "llm" | "history",
    orgPreview: null as (FileOperationPreview & { suggested_tags?: Array<[string, string[]]>; summary?: string; succeeded?: number }) | null,
    faceGroups: [] as FaceGroup[],
    selectedFaceGroupId: null as string | null,
    tasks: [] as TaskRecord[],
    budgets: null as ResourceBudgets | null,
    updateCheck: null as SettingsUpdateCheck | null,
    updateChecking: false,
    updateError: null,
    updateStatusMessage: null,
    updateDownloading: false,
    updateProgress: null as SettingsUpdateProgress | null,
    updateDownloadedPath: null as string | null,
    dupScanProgress: null as DuplicateProgress | null,
    autoUpdateCheck: !window.__MEDIA_SHACK_UI_TEST__ && localStorage.getItem("ms_auto_update_check") !== "false",
    showStatusBar: localStorage.getItem("ms_show_status_bar") !== "false",
    showCpuUsage: localStorage.getItem("ms_show_cpu_usage") === "true",
    showInlinePreview: localStorage.getItem("ms_show_inline_preview") !== "false",
    previewMuted: localStorage.getItem("ms_preview_muted") === "true",
    confirmReplaceOriginal: localStorage.getItem("ms_confirm_replace_original") === "true",
    confirmReplaceOriginalSessionMuted: false,
    confirmReplaceLarger: localStorage.getItem("ms_confirm_replace_larger") === "true",
    confirmReplaceLargerSessionMuted: false,
    replaceOriginalPermanentDelete: localStorage.getItem("ms_replace_original_permanent_delete") === "true",
    quitOnCloseWhenIdle: localStorage.getItem("ms_quit_on_close_when_idle") !== "false",
    tableFontSize: Math.min(16, Math.max(9, Number(localStorage.getItem("ms_table_font_size")) || 11)),
  };

  const fmtBytes = formatBytesBinary;
  const fmtDur = formatDurationOrDash;

  function thumbUrlFromAbs(absPath) {
    if (!absPath) return null;
    const norm = absPath.replace(/\\/g, "/");
    const marker = "/analysis_cache/";
    const idx = norm.indexOf(marker);
    if (idx === -1) return null;
    const rel = norm.slice(idx + marker.length);
    return `thumb://localhost/${rel.split("/").map(encodeURIComponent).join("/")}`;
  }

  // Accent tone management (neutral / amber / sage / custom hex)
  const PRESET_ACCENT_HEX = {
    neutral: "#71717A",
    amber: "#F59E0B",
    sage: "#5FA78E",
  };
  const savedAccentRaw = localStorage.getItem("ms_accent");
  const accentUserSet = localStorage.getItem("ms_accent_user_set") === "1";
  const savedAccent = (!savedAccentRaw || (savedAccentRaw === "neutral" && !accentUserSet)) ? "sage" : savedAccentRaw;
  let currentAccent: AccentName = ["neutral", "amber", "sage", "custom"].includes(savedAccent) ? savedAccent as AccentName : "sage";
  let currentCustomHex = localStorage.getItem("ms_custom_accent") || "#3B82F6";

  function normalizeHex(hex) {
    if (!hex) return "#3B82F6";
    const m = String(hex).trim().match(/^#?([0-9a-fA-F]{6})$/);
    return m ? `#${m[1].toUpperCase()}` : "#3B82F6";
  }

  function hexToRgb(hex) {
    const clean = normalizeHex(hex).slice(1);
    return {
      r: parseInt(clean.slice(0, 2), 16),
      g: parseInt(clean.slice(2, 4), 16),
      b: parseInt(clean.slice(4, 6), 16),
    };
  }

  function rgbToHex(r, g, b) {
    const clamp = (n) => Math.max(0, Math.min(255, Math.round(n)));
    return `#${[clamp(r), clamp(g), clamp(b)].map((v) => v.toString(16).padStart(2, "0")).join("").toUpperCase()}`;
  }

  function mixRgb(a, b, t) {
    return {
      r: a.r + (b.r - a.r) * t,
      g: a.g + (b.g - a.g) * t,
      b: a.b + (b.b - a.b) * t,
    };
  }

  function isEffectiveDark() {
    if (state.theme === "dark" || state.theme === "high-contrast") return true;
    if (state.theme === "light") return false;
    return window.matchMedia && window.matchMedia("(prefers-color-scheme: dark)").matches;
  }

  function clearCustomAccentVars() {
    const st = document.documentElement.style;
    ["--accent", "--accent-hover", "--accent-solid", "--accent-solid-text", "--accent-soft", "--accent-border", "--accent-text", "--accent-progress"].forEach((k) => st.removeProperty(k));
  }

  function relativeLuminance(rgb: { r: number; g: number; b: number }): number {
    const ch = (v: number) => {
      const s = v / 255;
      return s <= 0.03928 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
    };
    return 0.2126 * ch(rgb.r) + 0.7152 * ch(rgb.g) + 0.0722 * ch(rgb.b);
  }

  // Keep the active switch track true to the accent (only nudging near-black
  // accents in dark mode or near-white accents in light mode off the surface)
  // and pick a high-contrast black or white thumb against the track.
  function syncAccentTokens() {
    const root = document.documentElement;
    const color = getComputedStyle(root).getPropertyValue("--accent-solid").trim();
    updateSettingsView({ effectiveAccentHex: normalizeHex(color) });
    let track = hexToRgb(color);
    const dark = isEffectiveDark();
    for (let i = 0; i < 16; i++) {
      const light = relativeLuminance(track);
      const target =
        dark && light < 0.21
          ? 255
          : !dark && (light > 0.78 || (light > 0.18 && light < 0.21))
            ? 0
            : null;
      if (target === null) break;
      const channel = (v: number) => Math.round((v * 9 + target) / 10);
      track = { r: channel(track.r), g: channel(track.g), b: channel(track.b) };
    }
    const trackLum = relativeLuminance(track);
    const darkThumbLum = relativeLuminance({ r: 20, g: 20, b: 20 });
    const contrastWhite = 1.05 / (trackLum + 0.05);
    const contrastDark = (Math.max(trackLum, darkThumbLum) + 0.05) / (Math.min(trackLum, darkThumbLum) + 0.05);
    root.style.setProperty("--switch-track", rgbToHex(track.r, track.g, track.b));
    root.setAttribute("data-switch-thumb-dark", contrastDark >= contrastWhite ? "true" : "false");
  }

  function applyCustomAccentVars(hex) {
    const norm = normalizeHex(hex);
    const rgb = hexToRgb(norm);
    const relLum = relativeLuminance(rgb);
    const dark = isEffectiveDark();
    const st = document.documentElement.style;
    const white = { r: 255, g: 255, b: 255 };
    const black = { r: 15, g: 15, b: 18 };
    const hoverRgb = dark ? mixRgb(rgb, white, 0.2) : mixRgb(rgb, black, 0.16);
    const darkFgLum = relativeLuminance({ r: 20, g: 20, b: 20 });
    const contrastWhite = 1.05 / (relLum + 0.05);
    const contrastDark = (Math.max(relLum, darkFgLum) + 0.05) / (Math.min(relLum, darkFgLum) + 0.05);
    const preferDarkText = contrastDark >= contrastWhite;
    const textRgb = dark ? (relLum < 0.22 ? mixRgb(rgb, white, 0.42) : rgb) : (relLum > 0.28 ? mixRgb(rgb, black, 0.45) : rgb);
    const hoverHex = rgbToHex(hoverRgb.r, hoverRgb.g, hoverRgb.b);
    const textHex = rgbToHex(textRgb.r, textRgb.g, textRgb.b);

    st.setProperty("--accent", norm);
    st.setProperty("--accent-hover", hoverHex);
    st.setProperty("--accent-solid", norm);
    st.setProperty("--accent-solid-text", preferDarkText ? "#141414" : "#FFFFFF");
    document.documentElement.setAttribute("data-accent-bright", preferDarkText ? "true" : "false");
    st.setProperty("--accent-soft", `rgba(${rgb.r}, ${rgb.g}, ${rgb.b}, ${dark ? 0.16 : 0.12})`);
    st.setProperty("--accent-border", `rgba(${rgb.r}, ${rgb.g}, ${rgb.b}, ${dark ? 0.42 : 0.36})`);
    st.setProperty("--accent-text", textHex);
    st.setProperty("--accent-progress", `linear-gradient(90deg, ${norm} 0%, ${hoverHex} 100%)`);
  }

  function applyAccent(accent: AccentName, customHex: string | null = null) {
    if (customHex) currentCustomHex = normalizeHex(customHex);
    currentAccent = accent;
    localStorage.setItem("ms_accent", currentAccent);
    localStorage.setItem("ms_custom_accent", currentCustomHex);
    document.documentElement.setAttribute("data-accent", currentAccent);
    if (currentAccent === "custom") {
      applyCustomAccentVars(currentCustomHex);
    } else {
      clearCustomAccentVars();
      document.documentElement.removeAttribute("data-accent-bright");
    }
    syncAccentTokens();
    updateSettingsView({ accent: currentAccent, customHex: currentCustomHex });
  }
  applyAccent(currentAccent);

  // Theme management (auto / dark / light / high-contrast)
  function syncAppIconTheme() {
    const effectiveTheme = isEffectiveDark() ? "dark" : "light";
    void invoke("set_app_icon_theme", { theme: effectiveTheme }).catch(() => {});
  }

  function applyInterfaceFont(value: unknown) {
    const interfaceFont = interfaceFontKey(value);
    document.documentElement.dataset.uiFont = interfaceFont;
    updateSettingsView({ interfaceFont });
  }

  function applyTableFontSize() {
    const size = Math.min(16, Math.max(9, Math.round(state.tableFontSize || 11)));
    state.tableFontSize = size;
    document.documentElement.style.setProperty("--table-font-size", `${size}px`);
    document.documentElement.style.setProperty("--table-sub-font-size", `${Math.max(9, size - 1)}px`);
    updateSettingsView({ tableFontSize: size });
  }

  let cpuPollTimer: ReturnType<typeof setInterval> | null = null;
  let prevCpuSample: { busy: number; total: number } | null = null;

  function syncCpuUsagePolling() {
    const active = Boolean(state.showCpuUsage && state.showStatusBar);
    updateSettingsView({ showCpuUsage: state.showCpuUsage });
    if (!active) {
      if (cpuPollTimer !== null) {
        clearInterval(cpuPollTimer);
        cpuPollTimer = null;
      }
      prevCpuSample = null;
      chromeState.footer = { ...chromeState.footer, cpuUsagePct: null };
      return;
    }
    if (cpuPollTimer !== null) return;
    const poll = async () => {
      try {
        const cur = await invoke<{ busy: number; total: number } | null>("get_system_cpu_times");
        if (cur && prevCpuSample) {
          const dt = cur.total - prevCpuSample.total;
          if (dt > 0) {
            const db = Math.min(dt, Math.max(0, cur.busy - prevCpuSample.busy));
            chromeState.footer = {
              ...chromeState.footer,
              cpuUsagePct: Math.max(0, Math.min(100, (db / dt) * 100)),
            };
          }
        }
        if (cur) prevCpuSample = cur;
      } catch {}
    };
    void poll();
    cpuPollTimer = setInterval(() => {
      void poll();
    }, 2000);
  }

  function applyStatusBarVisibility() {
    if (state.showStatusBar) {
      document.documentElement.removeAttribute("data-status-bar");
    } else {
      document.documentElement.setAttribute("data-status-bar", "hidden");
    }
    updateSettingsView({ showStatusBar: state.showStatusBar });
    syncCpuUsagePolling();
  }

  function applyTheme() {
    if (state.theme === "dark" || state.theme === "light" || state.theme === "high-contrast") {
      document.documentElement.setAttribute("data-theme", state.theme);
    } else {
      document.documentElement.removeAttribute("data-theme");
    }
    updateSettingsView({ theme: state.theme as ThemeMode, autoUpdateCheck: state.autoUpdateCheck, showStatusBar: state.showStatusBar, showInlinePreview: state.showInlinePreview, previewMuted: state.previewMuted, confirmReplaceOriginal: state.confirmReplaceOriginal, confirmReplaceOriginalSessionMuted: state.confirmReplaceOriginalSessionMuted, confirmReplaceLarger: state.confirmReplaceLarger, confirmReplaceLargerSessionMuted: state.confirmReplaceLargerSessionMuted, replaceOriginalPermanentDelete: state.replaceOriginalPermanentDelete, quitOnCloseWhenIdle: state.quitOnCloseWhenIdle, tableFontSize: state.tableFontSize });
    if (currentAccent === "custom") applyCustomAccentVars(currentCustomHex);
    syncAccentTokens();
    syncAppIconTheme();
  }
  applyTheme();
  applyStatusBarVisibility();
  applyInterfaceFont(localStorage.getItem("ms_interface_font"));
  applyTableFontSize();
  if (window.matchMedia) {
    window.matchMedia("(prefers-color-scheme: dark)").addEventListener("change", () => {
      if (currentAccent === "custom") applyCustomAccentVars(currentCustomHex);
      if (state.theme === "auto") {
        syncAccentTokens();
        syncAppIconTheme();
      }
    });
  }

  // Window material & transparency management (macOS Classic Blur / Liquid Glass & Windows Acrylic / Mica)
  const savedMaterial = localStorage.getItem("ms_window_material") || "opaque";
  let currentWindowMaterial: WindowMaterialMode = (["opaque", "blur", "liquid_glass", "mica"].includes(savedMaterial) ? savedMaterial : "opaque") as WindowMaterialMode;
  const savedGlassStyle = localStorage.getItem("ms_glass_style") || "regular";
  let currentGlassStyle: WindowGlassStyle = (savedGlassStyle === "clear" ? "clear" : "regular");
  const clampPct = (val: number, fallback: number): number => (Number.isFinite(val) ? Math.max(0, Math.min(100, Math.round(val))) : fallback);
  let currentTitlebarTransparency = clampPct(Number(localStorage.getItem("ms_titlebar_transparency") ?? 65), 65);
  let currentBgTransparency = clampPct(Number(localStorage.getItem("ms_bg_transparency") ?? 25), 25);
  let windowMaterialCaps: WindowMaterialInfo = { platform: "", macos_major: null, supports_blur: false, supports_liquid_glass: false, supports_mica: false };

  function applyTransparencyCssVars() {
    const st = document.documentElement.style;
    const tbAlpha = (100 - currentTitlebarTransparency) / 100;
    const bgAlpha = (100 - currentBgTransparency) / 100;
    st.setProperty("--ms-titlebar-alpha", tbAlpha.toFixed(3));
    st.setProperty("--ms-surface-alpha", bgAlpha.toFixed(3));
    updateSettingsView({
      titlebarTransparency: currentTitlebarTransparency,
      bgTransparency: currentBgTransparency,
    });
  }

  async function applyWindowMaterial(mode: WindowMaterialMode, glassStyle: WindowGlassStyle = currentGlassStyle) {
    currentWindowMaterial = mode;
    currentGlassStyle = glassStyle;
    localStorage.setItem("ms_window_material", mode);
    localStorage.setItem("ms_glass_style", glassStyle);
    applyTransparencyCssVars();
    try {
      const effective = await invoke<string>("set_window_material", { mode, glassStyle });
      const resolvedMode: WindowMaterialMode =
        effective === "liquid_glass" || effective === "blur" || effective === "mica" ? effective : "opaque";
      currentWindowMaterial = resolvedMode;
      if (resolvedMode === "opaque") {
        document.documentElement.removeAttribute("data-backdrop");
      } else {
        document.documentElement.setAttribute("data-backdrop", resolvedMode === "liquid_glass" ? "liquid_glass" : "blur");
      }
      updateSettingsView({
        windowMaterial: resolvedMode,
        windowGlassStyle: currentGlassStyle,
      });
    } catch (err) {
      console.warn("set_window_material failed:", err);
      document.documentElement.removeAttribute("data-backdrop");
      currentWindowMaterial = "opaque";
      updateSettingsView({ windowMaterial: "opaque" });
    }
  }

  applyTransparencyCssVars();
  void invoke<WindowMaterialInfo>("get_window_material_info")
    .then((info) => {
      windowMaterialCaps = info;
      updateSettingsView({
        windowMaterialPlatform: info.platform,
        windowMaterialMacosMajor: info.macos_major,
        supportsBlur: info.supports_blur,
        supportsLiquidGlass: info.supports_liquid_glass,
        supportsMica: Boolean(info.supports_mica),
      });
      if (info.supports_blur || info.supports_liquid_glass || info.supports_mica) {
        let initialMode: WindowMaterialMode = currentWindowMaterial;
        if (initialMode === "liquid_glass" && !info.supports_liquid_glass) initialMode = "blur";
        if (initialMode === "mica" && !info.supports_mica) initialMode = "blur";
        if (initialMode !== "opaque") {
          void applyWindowMaterial(initialMode, currentGlassStyle);
        } else {
          updateSettingsView({ windowMaterial: "opaque", windowGlassStyle: currentGlassStyle });
        }
      } else {
        document.documentElement.removeAttribute("data-backdrop");
        updateSettingsView({ windowMaterial: "opaque" });
      }
    })
    .catch(() => {});

  // Primary navigation (Resource Tabs + Settings)
  const updatePillBtn = $("btn-update-pill");
  if (updatePillBtn) {
    updatePillBtn.addEventListener("click", () => {
      if (state.updateDownloading && state.updateProgress?.status === "waiting_for_queue") void cancelUpdateWait();
      else void startAppUpdate(true);
    });
  }

  function switchView(view) {
    const next = view === "settings" ? "settings" : "transcode";
    state.currentView = next;
    document.querySelectorAll<HTMLElement>(".nav-view").forEach((el) => {
      el.classList.toggle("hidden", el.id !== `view-${next}`);
    });
    emitAppEvent("ms-view-changed", { view: next });
    if (next === "settings") {
      void refreshSettingsView().catch((err) => showToast(`Could not refresh Settings: ${err}`, "warn"));
      if (!window.__MEDIA_SHACK_UI_TEST__ && !state.updateDownloading) {
        runUpdateCheck({ silent: false });
      }
    }
  }

  onAppEvent("ms-request-switch-view", (detail) => {
    if (detail?.view) switchView(detail.view);
  });

  onAppEvent("ms-org-tool-activated", (detail) => {
    const tool = detail?.tool;
    state.activeOrgTool = tool || null;
    if (tool === "library") refreshLibrary();
    if (tool === "catalog_dups") refreshDuplicates();
    if (tool === "batch") renderOrganizeView();
    if (tool === "catalog_people") refreshPeopleView();
    if (tool === "integrity") refreshRepairView();
    if (tool === "tasks") refreshTasksView();
  });
  onAppEvent("ms-org-tool-deactivated", () => {
    state.activeOrgTool = null;
  });

  function openOrganizeSubtab(subtab) {
    emitAppEvent("ms-open-organize-subtab", { subtab });
  }

  function selectedFileKeys(): string[] {
    return [...new Set([...state.selectedRows.values()].map((item) => item.file_key))];
  }

  function updateSelectionPill() {
    const cnt = state.selectedRows.size;
    const libPill = $("lbl-lib-selected");
    if (libPill) {
      libPill.textContent = `${cnt} selected`;
      libPill.classList.toggle("hidden", cnt === 0);
    }
    if ($("lbl-org-selected")) {
      $("lbl-org-selected").textContent = `${cnt} files selected from Library`;
    }
  }

  // Resizable panels
  document.querySelectorAll<HTMLElement>(".resizer-v").forEach((handle) => {
    handle.addEventListener("mousedown", (ev) => {
      ev.preventDefault();
      const target = $(handle.dataset.target);
      const side = handle.dataset.side;
      const startX = ev.clientX;
      const startW = target.getBoundingClientRect().width;
      const onMove = (e) => {
        const dx = e.clientX - startX;
        const nextW = side === "left" ? startW + dx : startW - dx;
        target.style.width = `${Math.max(160, Math.min(540, nextW))}px`;
      };
      const onUp = () => {
        window.removeEventListener("mousemove", onMove);
        window.removeEventListener("mouseup", onUp);
      };
      window.addEventListener("mousemove", onMove);
      window.addEventListener("mouseup", onUp);
    });
  });

  // =========================================================================
  // LIBRARY VIEW
  // =========================================================================

  let libRefreshInFlight = false;
  let libRefreshQueued = false;

  async function refreshLibrary() {
    if (libRefreshInFlight) {
      libRefreshQueued = true;
      return;
    }
    libRefreshInFlight = true;
    try {
      const [roots, vols, cols, tags, stats, faceEnabled] = await Promise.all([
        invoke<LibraryRoot[]>("catalog_list_roots"),
        invoke<LibraryVolume[]>("catalog_refresh_volumes").catch((): LibraryVolume[] => []),
        invoke<LibraryCollection[]>("collections_list"),
        invoke<LibraryTagSummary[]>("tags_list"),
        invoke<{ total_files: number; online_files: number; offline_files: number; total_bytes: number; total_tags: number }>("catalog_get_stats"),
        invoke<boolean>("faces_get_enabled").catch(() => false),
      ]);
      state.roots = roots;
      state.volumes = vols;
      state.collections = cols;
      state.tags = tags;
      const nextFaces = Boolean(faceEnabled);
      if (state.lastFacesEnabled !== nextFaces) {
        state.lastFacesEnabled = nextFaces;
        emitAppEvent("ms-faces-enabled-changed", { enabled: nextFaces });
      }

      void stats;

      if (input("chk-lib-semantic").checked && state.filter.search_text.trim()) {
        state.semanticResults = await invoke<SemanticHit[]>("semantic_search", {
          query: state.filter.search_text.trim(),
          filter: state.filter,
          limit: 100,
        });
      } else if (state.activeCollectionId) {
        state.semanticResults = null;
        state.catalogPage = await invoke<CatalogPage>("collections_evaluate", { id: state.activeCollectionId });
      } else {
        state.semanticResults = null;
        const filter = { ...state.filter };
        let page = await invoke<CatalogPage>("catalog_query", { filter });
        if (!page.items.length && filter.offset > 0 && filter.offset >= page.total_count
            && JSON.stringify(state.filter) === JSON.stringify(filter)) {
          const limit = Math.max(1, filter.limit);
          const offset = Math.floor(Math.max(0, page.total_count - 1) / limit) * limit;
          state.filter.offset = offset;
          page = await invoke<CatalogPage>("catalog_query", { filter: { ...filter, offset } });
        }
        state.catalogPage = page;
      }
      renderLibrarySidebar();
      renderLibraryItems();
      updateSelectionPill();
    } catch (err) {
      console.error("refreshLibrary error:", err);
      showToast(`Failed to refresh library: ${String(err)}`, "warn");
    } finally {
      libRefreshInFlight = false;
      if (libRefreshQueued) {
        libRefreshQueued = false;
        refreshLibrary();
      }
    }
  }

  function renderLibrarySidebar() {
    platformUi.sidebar = {
      volumes: state.volumes,
      roots: state.roots,
      collections: state.collections,
      tags: state.tags,
      activeRootId: state.filter.root_id,
      activeCollectionId: state.activeCollectionId,
      includeTags: state.filter.include_tags,
      onSelectAll: () => {
        state.filter.root_id = null;
        state.activeCollectionId = null;
        state.filter.offset = 0;
        refreshLibrary();
      },
      onSelectRoot: (rootId) => {
        state.filter.root_id = rootId;
        state.activeCollectionId = null;
        state.filter.offset = 0;
        refreshLibrary();
      },
      onRescanRoot: async (rootId) => {
        try {
          await invoke("catalog_scan_root", { rootId, targetLevel: 1 });
          await refreshTaskRows();
        } catch (err) {
          showToast(`Failed to rescan library root: ${String(err)}`, "warn");
        }
      },
      onRemoveRoot: async (root) => {
        const ok = await confirmInAppModal(
          "Remove Library Root?",
          `Remove "${root.label || root.path}" and its indexed catalog entries? Your files on disk will not be deleted.`,
          "Remove Root",
        );
        if (!ok) return;
        try {
          await invoke("catalog_remove_root", { rootId: root.id, removeEntries: true });
          if (state.filter.root_id === root.id) state.filter.root_id = null;
          showToast(`Removed library root "${root.label || root.path}".`, "info");
          refreshLibrary();
        } catch (err) {
          showToast(`Failed to remove library root: ${String(err)}`, "warn");
        }
      },
      onSelectCollection: (c) => {
        state.activeCollectionId = c.id;
        state.filter = { ...state.filter, ...c.filter, offset: 0 };
        localStorage.setItem("ms_lib_filter", JSON.stringify(state.filter));
        refreshLibrary();
      },
      onDeleteCollection: async (id) => {
        const col = state.collections.find((c) => c.id === id);
        const ok = await confirmInAppModal(
          "Delete Collection?",
          `Delete saved collection "${col?.name || id}"? Your media files on disk will not be affected.`,
          "Delete",
        );
        if (!ok) return;
        try {
          await invoke("collections_delete", { id });
          if (state.activeCollectionId === id) state.activeCollectionId = null;
          refreshLibrary();
        } catch (err) {
          showToast(`Failed to delete collection: ${String(err)}`, "warn");
        }
      },
      onToggleTag: (tagName) => {
        const active = state.filter.include_tags.includes(tagName);
        state.filter.include_tags = active
          ? state.filter.include_tags.filter((x) => x !== tagName)
          : [...state.filter.include_tags, tagName];
        state.filter.offset = 0;
        refreshLibrary();
      },
      onManageTags: platformUi.sidebar.onManageTags,
    };
  }

  function libraryViewItems(): LibraryItem[] {
    return state.semanticResults
      ? state.semanticResults.map((hit) => ({
          file_key: hit.file_key,
          asset_id: hit.asset_id,
          filename: hit.filename,
          path: hit.path,
          media_type: "video",
          width: null,
          height: null,
          video_codec: null,
          duration_secs: hit.best_timestamp_secs,
          size_bytes: 0,
          integrity_status: `score ${(hit.score * 100).toFixed(0)}% @ ${fmtDur(hit.best_timestamp_secs)}`,
          tags: [],
          thumbnail_path: hit.thumbnail_path,
          is_online: true,
        }))
      : state.catalogPage.items;
  }

  function renderLibraryItems() {
    const items = libraryViewItems();
    const page = state.catalogPage;
    setLibraryView({
      items,
      columns: state.columns as LibraryColumn[],
      selectedRowKeys: [...state.selectedRows.keys()],
      mode: state.viewMode,
      semantic: Boolean(state.semanticResults),
      totalCount: state.semanticResults ? items.length : page.total_count,
      totalBytes: page.total_bytes,
      sortBy: state.filter.sort_by,
      sortDir: state.filter.sort_dir === 'desc' ? 'desc' : 'asc',
    });
    $("lib-page-info").textContent = state.semanticResults
      ? `${items.length} semantic visual matches`
      : `${page.items.length} of ${page.total_count} items · ${fmtBytes(page.total_bytes)}`;
  }

  function handleRowSelect(item: LibraryItem, _idx: number, items: LibraryItem[], ev: {
    shiftKey: boolean; ctrlKey: boolean; metaKey: boolean; target: { type: string };
  }) {
    const key = libraryRowKey(item);
    const idx = items.findIndex((row) => libraryRowKey(row) === key);
    if (idx < 0) return;
    const anchor = items.findIndex((row) => libraryRowKey(row) === state.rangeAnchor);
    if (ev.shiftKey && anchor >= 0) {
      for (const row of items.slice(Math.min(anchor, idx), Math.max(anchor, idx) + 1)) {
        state.selectedRows.set(libraryRowKey(row), row);
      }
    } else if (ev.ctrlKey || ev.metaKey || ev.target.type === "checkbox") {
      if (!state.selectedRows.delete(key)) state.selectedRows.set(key, item);
    } else {
      state.selectedRows.clear();
      state.selectedRows.set(key, item);
    }
    state.rangeAnchor = key;
    state.activeRowKey = key;
    state.activeFileKey = item.file_key;
    updateSelectionPill();
    renderLibraryItems();
    loadInspector(item.file_key);
  }

  // Inspector, context menu and bulk selection enter the same real worker.
  // Admission is visible in the task list; a rejection has no row of its own.
  async function startLibraryAnalysis(
    command: "integrity_verify_files" | "ocr_analyze_files" | "semantic_index_files",
    fileKeys: string[],
  ) {
    try {
      const task = await invoke<TaskRecord>(command, command === "integrity_verify_files"
        ? { fileKeys, fullDecode: false } : { fileKeys });
      if (task.state === "paused") showToast("Analysis paused. Resume it in Background Tasks.", "info");
      await refreshTaskRows();
    } catch (err) {
      showToast(`Could not start analysis: ${String(err)}`, "warn");
    }
  }

  let inspectorLoadSeq = 0;

  async function loadInspector(fileKey: string) {
    const seq = ++inspectorLoadSeq;
    try {
      const detail = await invoke<AssetDetail>("catalog_get_asset_detail", { fileKey });
      if (seq !== inspectorLoadSeq) return;
      const rowKey = state.activeRowKey;
      const row = rowKey && (state.selectedRows.get(rowKey)
        ?? libraryViewItems().find((item) => libraryRowKey(item) === rowKey));
      if (row && row.file_key === fileKey) {
        // Asset metadata is shared; the displayed locator and Reveal/Play
        // still belong to the exact row the user selected.
        Object.assign(detail.entry, {
          location_id: row.location_id, root_id: row.root_id,
          path: row.path, filename: row.filename, parent_dir: row.parent_dir,
          extension: row.extension, is_online: row.is_online,
        });
      }
      const e = detail.entry;
      platformUi.inspector = {
        detail,
        thumbUrl: thumbUrlFromAbs(e.thumbnail_path),
        suggestions: [],
        allTagNames: state.tags.map((t) => t.name),
        error: null,
        onReveal: (path) => { void invoke("reveal_output", { path }).catch((err) => showToast(`Could not reveal file: ${String(err)}`, "warn")); },
        onPlay: (path) => { void invoke("open_output_player", { path }).catch((err) => showToast(`Could not open player: ${String(err)}`, "warn")); },
        onVerify: (fk) => startLibraryAnalysis("integrity_verify_files", [fk]),
        onRepair: (path) => {
          control("inp-rep-damaged").value = path;
          openOrganizeSubtab("integrity");
        },
        onSaveMeta: async (assetId, fields) => {
          try {
            await invoke("catalog_update_asset_metadata", {
              assetId,
              title: fields.title,
              description: null,
              creator: fields.creator,
              recordedAt: fields.recordedAt,
            });
            refreshLibrary();
          } catch (err) {
            showToast(`Could not save metadata: ${String(err)}`, "warn");
          }
        },
        onAddTag: async (assetId, fk, rawTags) => {
          try {
            const tagNames = rawTags.split(",").map((s) => s.trim()).filter(Boolean);
            if (!tagNames.length) return;
            await invoke("tags_assign_bulk", {
              assetIds: [assetId],
              tagNames,
              source: "manual",
              confidence: 1.0,
            });
            refreshLibrary();
            if (fk === state.activeFileKey) void loadInspector(fk);
          } catch (err) {
            showToast(`Could not add tags: ${String(err)}`, "warn");
          }
        },
        onRemoveTag: async (assetId, fk, tagId) => {
          try {
            await invoke("tags_remove_bulk", {
              assetIds: [assetId],
              tagIds: [tagId],
              markRejected: true,
            });
            refreshLibrary();
            if (fk === state.activeFileKey) void loadInspector(fk);
          } catch (err) {
            showToast(`Failed to remove tag: ${String(err)}`, "warn");
          }
        },
        onAcceptSuggestion: async (assetId, fk, tagName) => {
          try {
            await invoke("tags_assign_bulk", {
              assetIds: [assetId],
              tagNames: [tagName],
              source: "manual",
              confidence: 1.0,
            });
            refreshLibrary();
            if (fk === state.activeFileKey) void loadInspector(fk);
          } catch (err) {
            showToast(`Failed to accept tag suggestion: ${String(err)}`, "warn");
          }
        },
        onDismissSuggestion: async (assetId, fk, tagName) => {
          try {
            await invoke("tags_dismiss_suggestion", { assetId, tagName });
            if (fk === state.activeFileKey) void loadInspector(fk);
          } catch (err) {
            showToast(`Failed to dismiss tag suggestion: ${String(err)}`, "warn");
          }
        },
        onSyncOs: async (fk, policy) => {
          try {
            const rep = await invoke<MetadataSyncReport>("metadata_sync_os_tags", { fileKey: fk, direction: "push", policy });
            showToast(`${rep.target}: ${rep.status} — ${rep.message}`, rep.status === "error" ? "err" : "info");
          } catch (err) {
            showToast(`Failed to push OS tags: ${String(err)}`, "warn");
          }
        },
        onPullOs: async (fk, policy) => {
          try {
            const rep = await invoke<MetadataSyncReport>("metadata_sync_os_tags", { fileKey: fk, direction: "pull", policy });
            showToast(`${rep.target}: ${rep.status} — ${rep.message}`, rep.status === "error" ? "err" : "info");
            if (rep.status !== "error") {
              refreshLibrary();
              if (fk === state.activeFileKey) void loadInspector(fk);
            }
          } catch (err) {
            showToast(`Failed to pull OS tags: ${String(err)}`, "warn");
          }
        },
        onWriteEmbedded: async (entry: CatalogEntry) => {
          try {
            const msg = await invoke<string>("metadata_write_embedded", {
              fileKey: entry.file_key,
              tags: (entry.tags || []).map((t) => t.name),
              title: entry.title,
              creator: entry.creator,
            });
            showToast(msg, "success");
            refreshLibrary();
          } catch (err) { showToast(String(err), "err"); }
        },
        onExportSidecars: async (fk) => {
          try {
            const files = await invoke<string[]>("metadata_export_sidecars", { fileKey: fk, writeJson: true, writeXmp: true });
            showToast(`Exported sidecars: ${files.join(", ")}`, "success");
          } catch (err) {
            showToast(`Failed to export sidecars: ${String(err)}`, "warn");
          }
        },
        onImportSidecar: async (fk, policy) => {
          try {
            const rep = await invoke<MetadataSyncReport>("metadata_import_sidecar", { fileKey: fk, policy });
            showToast(`${rep.status}: ${rep.message}`, rep.status === "error" ? "err" : "info");
            if (rep.status !== "error") {
              refreshLibrary();
              if (fk === state.activeFileKey) void loadInspector(fk);
            }
          } catch (err) {
            showToast(`Failed to import sidecar: ${String(err)}`, "warn");
          }
        },
      };

      void invoke<TagSuggestionRecord[]>("tags_suggest_for_files", {
        fileKeys: [e.file_key],
        autoIndexVisual: false,
        limitPerFile: 5,
      })
        .then((suggestions) => {
          if (seq !== inspectorLoadSeq || !suggestions || suggestions.length === 0) return;
          platformUi.inspector.suggestions = suggestions;
        })
        .catch(() => {});
    } catch (err) {
      if (seq !== inspectorLoadSeq) return;
      platformUi.inspector.detail = null;
      platformUi.inspector.error = String(err);
    }
  }

  function openLibraryContextMenu(point: import("./components/queue-row-menu").ContextMenuPoint, item: LibraryItem) {
    const keys = selectedFileKeys();
    platformUi.contextMenu = {
      point,
      items: [
        { label: `Assign Tags (${keys.length})…`, onSelect: () => { void promptBulkTag(); } },
        { label: "Verify Integrity (BLAKE3 + Probe)", onSelect: () => { void startLibraryAnalysis("integrity_verify_files", keys); } },
        { label: "Analyze OCR & Watermarks", onSelect: () => { void startLibraryAnalysis("ocr_analyze_files", keys); } },
        { label: "Index Semantic Search", onSelect: () => { void startLibraryAnalysis("semantic_index_files", keys); } },
        { label: "Detect Black / Frozen Frames", onSelect: () => { void invoke<BlackFrozenReport>("analyze_black_frozen", { fileKey: item.file_key }).then((r) => showToast(`Sampled ${r.sampled_frames} frames · Black ratio ${(r.black_ratio * 100).toFixed(0)}% · Frozen segments: ${r.frozen_intervals.length}`, "info")).catch((err) => showToast(`Black/frozen analysis failed: ${String(err)}`, "warn")); } },
        { label: "Send to Organize", onSelect: () => openOrganizeSubtab("batch") },
        { label: "Send to Transcode Queue", onSelect: () => { void sendSelectionToTranscode(); } },
        { label: "Send to Repair", onSelect: () => { control("inp-rep-damaged").value = item.path; openOrganizeSubtab("integrity"); } },
        { label: "Reveal in File Manager", quickReveal: true, onSelect: () => { void invoke("reveal_output", { path: item.path }).catch((err) => showToast(`Failed to reveal file: ${String(err)}`, "warn")); } },
      ],
    };
  }

  async function promptBulkTag() {
    try {
      const keys = selectedFileKeys();
      if (!keys.length) return showToast("Select one or more items in the Library first.", "warn");
      const entryMap = new Map(state.catalogPage.items.map((e) => [e.file_key, e]));
      const assetIds = keys.map((k) => entryMap.get(k)?.asset_id).filter(Boolean);
      const raw = await promptInAppModal("Assign Tags", `Comma-separated tags for ${assetIds.length} item(s):`, "status:Archived", "Assign");
      if (!raw) return;
      await invoke("tags_assign_bulk", {
        assetIds,
        tagNames: raw.split(",").map((s) => s.trim()).filter(Boolean),
        source: "manual",
        confidence: 1.0,
      });
      showToast(`Assigned tags to ${assetIds.length} item(s).`, "success");
      refreshLibrary();
    } catch (err) {
      showToast(`Could not assign tags: ${String(err)}`, "warn");
    }
  }

  async function sendSelectionToTranscode() {
    try {
      const keys = selectedFileKeys();
      if (!keys.length) return showToast("Select video items in the Library first.", "warn");
      const snap = await invoke<AppSnapshot>("get_snapshot");
      const qid = snap.active_queue_id || snap.queues[0]?.id;
      if (!qid) return showToast("Open a queue before sending files to Transcode.", "warn");
      const n = await invoke<number>("transcode_enqueue_from_catalog", { queueId: qid, fileKeys: keys });
      if (n !== keys.length) showToast(`Added ${n} of ${keys.length} selected entries to Transcode.`, "warn");
      emitAppEvent("ms-open-tab-encode");
    } catch (err) {
      showToast(`Could not send files to Transcode: ${String(err)}`, "warn");
    }
  }

  // Library Toolbar Listeners
  async function addLibraryPaths(directory: boolean) {
    try {
      const chosen = await dialog.open({ directory, multiple: true });
      if (!chosen) return;
      const issues: string[] = [];
      for (const path of Array.isArray(chosen) ? chosen : [chosen]) {
        let added = false;
        try {
          const root = await invoke<LibraryRoot>("catalog_add_root", { path, recursive: directory, autoAnalysisLevel: 1 });
          added = true;
          await invoke("catalog_scan_root", { rootId: root.id, targetLevel: 1 });
        } catch (err) {
          issues.push(`${path}: ${added ? "added, but the scan could not start" : "could not add"} (${String(err)})`);
        }
      }
      if (issues.length) showToast(issues.join("\n"), "warn");
      await Promise.all([refreshLibrary(), refreshTaskRows()]);
    } catch (err) {
      showToast(`Could not select library files: ${String(err)}`, "warn");
    }
  }
  $("btn-lib-add-folder").onclick = () => addLibraryPaths(true);
  $("btn-lib-add-file").onclick = () => addLibraryPaths(false);
  $("btn-lib-refresh-vols").onclick = async () => {
    try {
      await invoke("catalog_refresh_volumes");
      await refreshLibrary();
    } catch (err) {
      showToast(`Could not refresh volumes: ${String(err)}`, "warn");
    }
  };
  function syncLibraryFilterDomFromState() {
    const f = state.filter || {};
    if ($("inp-lib-search")) control("inp-lib-search").value = f.search_text || "";
    if ($("sel-lib-type")) control("sel-lib-type").value = f.media_type || "all";
    if ($("sel-lib-online")) control("sel-lib-online").value = f.online_only === true ? "online" : f.online_only === false ? "offline" : "all";
    if ($("flt-dir")) control("flt-dir").value = f.directory_prefix || "";
    if ($("flt-codec")) control("flt-codec").value = f.codec || "";
    if ($("flt-min-w")) control("flt-min-w").value = f.min_width ?? "";
    if ($("flt-min-mb")) control("flt-min-mb").value = f.min_size_bytes ? String(Math.round(f.min_size_bytes / (1024 * 1024))) : "";
    if ($("flt-min-dur")) control("flt-min-dur").value = f.min_duration ?? "";
    if ($("flt-max-dur")) control("flt-max-dur").value = f.max_duration ?? "";
    if ($("flt-inc-tags")) control("flt-inc-tags").value = Array.isArray(f.include_tags) ? f.include_tags.join(", ") : "";
    if ($("flt-exc-tags")) control("flt-exc-tags").value = Array.isArray(f.exclude_tags) ? f.exclude_tags.join(", ") : "";
    if ($("flt-tag-mode")) control("flt-tag-mode").value = f.tag_match_mode || "and";
    if ($("flt-creator")) control("flt-creator").value = f.creator || "";
    if ($("flt-ocr")) control("flt-ocr").value = f.ocr_query || "";
    if ($("flt-integrity")) control("flt-integrity").value = f.integrity_status || "all";
    if ($("flt-vr-only")) input("flt-vr-only").checked = Boolean(f.vr_only);
    if ($("flt-dup-only")) input("flt-dup-only").checked = Boolean(f.only_duplicates);
    if ($("flt-untagged-only")) input("flt-untagged-only").checked = Boolean(f.only_untagged);
    if ($("flt-wm-only")) input("flt-wm-only").checked = Boolean(f.only_watermarked);
  }

  let saveLibFilterTimer = null;
  function persistLibraryFilter() {
    try { localStorage.setItem("ms_lib_filter", JSON.stringify(state.filter)); } catch (_) {}
    if (saveLibFilterTimer) clearTimeout(saveLibFilterTimer);
    saveLibFilterTimer = setTimeout(() => {
      saveLibFilterTimer = null;
      invoke("save_ui_filters", { section: "library", value: state.filter }).catch(() => {});
    }, 180);
  }

  let libSearchTimer: ReturnType<typeof setTimeout> | null = null;
  $("inp-lib-search").oninput = (e) => {
    state.activeCollectionId = null;
    state.filter.search_text = controlValue(e);
    state.filter.offset = 0;
    persistLibraryFilter();
    if (libSearchTimer) clearTimeout(libSearchTimer);
    libSearchTimer = setTimeout(() => {
      libSearchTimer = null;
      void refreshLibrary();
    }, 250);
  };
  $("chk-lib-semantic").onchange = () => refreshLibrary();
  $("sel-lib-type").onchange = (e) => { state.activeCollectionId = null; state.filter.media_type = controlValue(e); state.filter.offset = 0; persistLibraryFilter(); refreshLibrary(); };
  $("sel-lib-online").onchange = (e) => {
    state.activeCollectionId = null;
    state.filter.online_only = controlValue(e) === "online" ? true : controlValue(e) === "offline" ? false : null;
    state.filter.offset = 0;
    persistLibraryFilter();
    refreshLibrary();
  };
  $("btn-lib-adv-filters").onclick = () => $("lib-adv-filters-bar").classList.toggle("hidden");
  $("btn-flt-apply").onclick = () => {
    state.activeCollectionId = null;
    state.filter.directory_prefix = control("flt-dir").value.trim() || null;
    state.filter.codec = control("flt-codec").value.trim() || null;
    state.filter.min_width = control("flt-min-w").value ? Number(control("flt-min-w").value) : null;
    state.filter.min_size_bytes = control("flt-min-mb").value ? Number(control("flt-min-mb").value) * 1024 * 1024 : null;
    state.filter.min_duration = control("flt-min-dur").value ? Number(control("flt-min-dur").value) : null;
    state.filter.max_duration = control("flt-max-dur").value ? Number(control("flt-max-dur").value) : null;
    state.filter.include_tags = control("flt-inc-tags").value.split(",").map((s) => s.trim()).filter(Boolean);
    state.filter.exclude_tags = control("flt-exc-tags").value.split(",").map((s) => s.trim()).filter(Boolean);
    state.filter.tag_match_mode = control("flt-tag-mode").value;
    state.filter.creator = control("flt-creator").value.trim() || null;
    state.filter.ocr_query = control("flt-ocr").value.trim() || null;
    state.filter.integrity_status = control("flt-integrity").value;
    state.filter.vr_only = input("flt-vr-only").checked;
    state.filter.only_duplicates = input("flt-dup-only").checked;
    state.filter.only_untagged = input("flt-untagged-only").checked;
    state.filter.only_watermarked = input("flt-wm-only").checked;
    state.filter.offset = 0;
    persistLibraryFilter();
    refreshLibrary();
  };
  $("btn-flt-clear").onclick = () => {
    state.activeCollectionId = null;
    state.filter = {
      ...state.filter,
      search_text: "", root_id: null, directory_prefix: null, include_tags: [], exclude_tags: [],
      media_type: "all", online_only: null,
      codec: null, min_width: null, min_size_bytes: null, min_duration: null, max_duration: null,
      creator: null, ocr_query: null, integrity_status: null, vr_only: false,
      only_duplicates: false, only_untagged: false, only_watermarked: false, offset: 0,
    };
    persistLibraryFilter();
    syncLibraryFilterDomFromState();
    refreshLibrary();
  };
  $("btn-manage-tags").onclick = async () => {
    const action = await chooseInAppModal("Manage Tags", "Choose a catalog tag operation:", [
      { value: "merge", label: "Merge Tags", cls: "btn btn-primary" },
      { value: "alias", label: "Add Alias" },
    ]);
    if (action === "merge") {
      const src = await promptInAppModal("Merge Tags (1/2)", "Source tag name to merge from:", "", "Next");
      if (!src) return;
      const dst = await promptInAppModal("Merge Tags (2/2)", `Target tag name to merge "${src}" into:`, "", "Merge");
      if (!dst) return;
      const t1 = state.tags.find((t) => t.name.toLowerCase() === src.trim().toLowerCase());
      const t2 = state.tags.find((t) => t.name.toLowerCase() === dst.trim().toLowerCase());
      if (!t1 || !t2) return showToast("Both tags must exist in catalog.", "warn");
      const n = await invoke("tags_merge", { sourceTagId: t1.id, targetTagId: t2.id });
      showToast(`Merged ${t1.name} into ${t2.name} (${n} asset links updated).`, "success");
      refreshLibrary();
    } else if (action === "alias") {
      const target = await promptInAppModal("Add Tag Alias (1/2)", "Existing tag name:", "", "Next");
      if (!target) return;
      const alias = await promptInAppModal("Add Tag Alias (2/2)", `Alias to add to "${target}":`, "", "Add Alias");
      if (!alias) return;
      const t = state.tags.find((x) => x.name.toLowerCase() === target.trim().toLowerCase());
      if (!t) return showToast("Tag not found.", "warn");
      await invoke("tags_add_alias", { tagId: t.id, alias });
      showToast(`Added alias '${alias}' to '${t.name}'.`, "success");
    }
  };
  $("btn-flt-save-col").onclick = async () => {
    const name = await promptInAppModal("Save Virtual Collection", "Virtual collection name:", "", "Save");
    if (!name) return;
    await invoke("collections_save", { id: null, name, description: null, filter: state.filter });
    refreshLibrary();
  };
  $("btn-lib-view-mode").onclick = () => {
    state.viewMode = state.viewMode === "table" ? "grid" : "table";
    $("btn-lib-view-mode").textContent = state.viewMode === "table" ? "Grid" : "Table";
    renderLibraryItems();
  };
  $("btn-lib-columns").onclick = async () => {
    const all = ["filename", "media_type", "resolution", "codec", "duration", "size", "bitrate", "integrity", "tags", "path"];
    const next = await promptInAppModal("Visible Columns", `Comma-separated from: ${all.join(", ")}`, state.columns.join(","), "Apply");
    if (!next) return;
    state.columns = next.split(",").map((s) => s.trim()).filter((c): c is LibraryColumn => all.includes(c));
    localStorage.setItem("ms_lib_cols", JSON.stringify(state.columns));
    renderLibraryItems();
  };
  $("btn-lib-bulk-tag").onclick = promptBulkTag;
  $("btn-lib-send-organize").onclick = () => openOrganizeSubtab("batch");
  $("btn-lib-send-transcode").onclick = sendSelectionToTranscode;
  let analyzeSelectedBusy = false;
  const analyzeSelectedButton = button("btn-lib-analyze-menu");
  const analyzeSelectedLabel = analyzeSelectedButton.innerHTML;
  analyzeSelectedButton.onclick = async () => {
    if (analyzeSelectedBusy) return;
    const keys = selectedFileKeys();
    if (!keys.length) return showToast("Select files in Library first.", "warn");
    analyzeSelectedBusy = true;
    analyzeSelectedButton.disabled = true;
    analyzeSelectedButton.textContent = "Choose Analysis…";
    try {
      const choice = await chooseInAppModal("Analyze Selected Files", `Choose an analysis action for ${keys.length} selected file(s):`, [
        { value: "ocr", label: "OCR & Watermarks", cls: "btn btn-primary" },
        { value: "semantic", label: "Semantic Embeddings" },
        { value: "integrity", label: "Integrity Verify" },
      ]);
      if (!choice) return;
      analyzeSelectedButton.textContent = "Starting…";
      const command = choice === "ocr" ? "ocr_analyze_files" : choice === "semantic" ? "semantic_index_files" : "integrity_verify_files";
      await startLibraryAnalysis(command, keys);
    } catch (err) {
      showToast(`Could not start analysis: ${String(err)}`, "warn");
    } finally {
      analyzeSelectedBusy = false;
      analyzeSelectedButton.disabled = false;
      analyzeSelectedButton.innerHTML = analyzeSelectedLabel;
    }
  };
  $("btn-lib-select-all").onclick = () => {
    state.catalogPage.items.forEach((it) => state.selectedRows.set(libraryRowKey(it), it));
    renderLibraryItems();
    updateSelectionPill();
  };
  $("btn-lib-prev").onclick = () => {
    state.filter.offset = Math.max(0, state.filter.offset - state.filter.limit);
    refreshLibrary();
  };
  $("btn-lib-next").onclick = () => {
    if (state.filter.offset + state.filter.limit < state.catalogPage.total_count) {
      state.filter.offset += state.filter.limit;
      refreshLibrary();
    }
  };

  // Keyboard shortcuts
  document.addEventListener("keydown", (ev) => {
    if (ev.ctrlKey && ev.key.toLowerCase() === "f" && state.currentView === "library") {
      ev.preventDefault();
      $("inp-lib-search").focus();
    } else if (ev.ctrlKey && ev.key.toLowerCase() === "a" && state.currentView === "library" && document.activeElement.tagName !== "INPUT") {
      ev.preventDefault();
      state.catalogPage.items.forEach((it) => state.selectedRows.set(libraryRowKey(it), it));
      renderLibraryItems();
      updateSelectionPill();
    }
  });

  // =========================================================================
  // DUPLICATES VIEW
  // =========================================================================

  let scanTaskId: string | null = null;
  let earlyScanEvents: Map<string, DuplicateProgress> | null = null;

  function receiveDuplicateProgress(progress: DuplicateProgress): void {
    const id = progress.task_id;
    // A queued scan can be stopped before invoke resolves. Keep the latest
    // event for this attempt; older tasks must never change the new button.
    if (earlyScanEvents && id) {
      const prior = earlyScanEvents.get(id);
      if (!prior || prior.state === "running") earlyScanEvents.set(id, progress);
      return;
    }
    if (id && scanTaskId && scanTaskId !== id) return;
    if (state.dupScanProgress && state.dupScanProgress.state !== "running") return;
    if (id) scanTaskId = id;
    renderDupScanProgress(progress);
  }

  $("btn-dup-scan").onclick = async () => {
    if (earlyScanEvents || state.dupScanProgress?.state === "running") return;
    earlyScanEvents = new Map();
    try {
      renderDupScanProgress({ state: "running", pct: 2, phase: "Starting", label: "Starting duplicate scan…" });
      const savedPct = Number(localStorage.getItem("ms_dedupe_perceptual_pct") ?? 88);
      const minSimilarityPct = Number.isFinite(savedPct) ? Math.max(60, Math.min(99, Math.round(savedPct))) : 88;
      const task = await invoke<TaskRecord>("duplicates_run_scan", {
        alsoSha256: input("chk-dup-sha256").checked,
        includePerceptual: input("chk-dup-perceptual").checked,
        minSimilarityPct,
      });
      scanTaskId = task.id;
      const pending = earlyScanEvents.get(task.id);
      earlyScanEvents = null;
      if (pending) receiveDuplicateProgress(pending);
    } catch (err) {
      earlyScanEvents = null;
      renderDupScanProgress({ state: "failed", pct: 0, label: String(err) });
    }
  };
  $("sel-dup-filter").onchange = () => refreshDuplicates();
  onAppEvent("ms-duplicate-retry", () => void refreshDuplicates());

  function emitDuplicateStatus(): void {
    const progress = state.dupScanProgress;
    emitAppEvent("ms-catalog-dup-status", {
      status: progress?.state === "completed" ? "done" : progress?.state ?? "idle",
      pct: progress?.pct ?? 0,
      phase: progress?.phase ?? "",
      count: state.dupGroups.length,
      scanned: progress?.state === "completed" || state.dupGroups.length > 0,
    });
  }

  function renderDupScanProgress(p: DuplicateProgress): void {
    state.dupScanProgress = p;
    const running = p.state === "running";
    const stopped = p.state === "canceled";
    const sampled = p.state === "completed" && (p.reduced_coverage_buckets ?? 0) > 0;
    const pct = Math.max(0, Math.min(100, Math.round(p.pct || 0)));
    button("btn-dup-scan").disabled = running;
    $("dup-scan-progress").classList.toggle("hidden", p.state === "completed" && !sampled);
    $("dup-prog-title").textContent = running ? p.phase || "Scanning duplicates…"
      : stopped ? "Scan stopped" : sampled ? "Scan finished" : "Duplicate scan failed";
    $("dup-prog-pct").textContent = running ? `${pct}%` : "";
    $("dup-prog-fill").style.width = `${pct}%`;
    $("dup-prog-fill").parentElement?.classList.toggle("hidden", !running);
    $("dup-prog-detail").textContent = stopped ? "Results may be incomplete. Scan again to finish."
      : sampled ? "Large image sets were sampled. Some similar images may be missing."
      : p.current_file ? `${p.label || p.phase} · ${p.current_file}` : p.label || "";
    emitDuplicateStatus();
    if (stopped || p.state === "completed") void refreshDuplicates();
  }

  let dupRefreshInFlight = false;
  let dupRefreshQueued = false;

  async function refreshDuplicates() {
    if (dupRefreshInFlight) {
      dupRefreshQueued = true;
      return;
    }
    dupRefreshInFlight = true;
    duplicateView.refreshing = true;
    const summaryEl = $("lbl-dup-summary");
    if (summaryEl) summaryEl.textContent = "Loading duplicate groups…";
    try {
      const kind = control("sel-dup-filter").value;
      const groups = await invoke<DuplicateGroup[]>("duplicates_list_groups", { matchKind: kind === "all" ? null : kind });
      if (dupRefreshQueued || kind !== control("sel-dup-filter").value) return;
      state.dupGroups = groups;
      let totalSave = 0;
      if (!state.selectedDupGroupId || !state.dupGroups.some((g) => g.group_id === state.selectedDupGroupId)) {
        state.selectedDupGroupId = state.dupGroups[0]?.group_id || null;
      }
      state.dupGroups.forEach((g) => { totalSave += g.estimated_savings_bytes; });
      setDuplicateGroups(state.dupGroups, state.selectedDupGroupId);
      if (summaryEl) summaryEl.textContent = `${state.dupGroups.length} groups · Est. savings ${fmtBytes(totalSave)}`;
      emitDuplicateStatus();
    } catch (err) {
      if (dupRefreshQueued) return;
      console.error("refreshDuplicates error:", err);
      if (summaryEl) summaryEl.textContent = "Failed to load duplicate groups";
      setDuplicateLoadError(String(err));
    } finally {
      dupRefreshInFlight = false;
      duplicateView.refreshing = dupRefreshQueued;
      if (dupRefreshQueued) {
        dupRefreshQueued = false;
        refreshDuplicates();
      }
    }
  }

  function getSelectedDuplicateGroup(): DuplicateGroup | null {
    return state.dupGroups.find((group) => group.group_id === state.selectedDupGroupId) ?? state.dupGroups[0] ?? null;
  }

  onAppEvent("ms-duplicate-group-select", ({ groupId }) => {
    state.selectedDupGroupId = groupId;
    setDuplicateGroups(state.dupGroups, state.selectedDupGroupId);
  });
  onAppEvent("ms-duplicate-merge-tags", async () => {
    const group = getSelectedDuplicateGroup();
    if (!group) return;
    const kept = group.members.find((member) => member.suggested_keep) || group.members[0];
    if (!kept) return;
    const fromIds = group.members.filter((member) => member.entry.file_key !== kept.entry.file_key).map((member) => member.entry.asset_id);
    const count = await invoke<number>("duplicates_merge_tags", { fromAssetIds: fromIds, intoAssetId: kept.entry.asset_id });
    showToast(`Merged ${count} tag assignment(s) into ${kept.entry.filename}.`, "success");
  });
  onAppEvent("ms-duplicate-dismiss", async () => {
    const group = getSelectedDuplicateGroup();
    if (!group) return;
    for (const edge of group.edges) await invoke("duplicates_dismiss_edge", { edgeId: edge.id });
    refreshDuplicates();
  });
  onAppEvent("ms-duplicate-trash", async ({ fileKeys }) => {
    const group = getSelectedDuplicateGroup();
    if (!group || !fileKeys.length) return;
    try {
      const plan = await invoke<TrashPreviewPlan>("preview_tab_trash", {
        queueId: null,
        itemIds: fileKeys,
        removalReason: "library_duplicate_copy",
      });
      if (plan.eligible_count === 0) {
        const reason = !plan.trash_supported && plan.trash_support_error
          ? `OS Trash unavailable: ${plan.trash_support_error}`
          : "All checked files are protected or blocked.";
        showToast(`No checked files can be moved to OS Trash. ${reason}`, "warn");
        return;
      }
      const confirmed = await confirmTrashPlanModal(`Move Duplicates to OS Trash (${group.match_kind})`, plan);
      if (!confirmed) return;
      const result = await invoke<TrashResult>("execute_tab_trash_plan", { planId: plan.plan_id });
      const errors = result.outcomes.filter((outcome) => !outcome.moved).map((outcome) => `${outcome.filename}: ${outcome.error || "Kept"}`);
      if (errors.length) {
        showToast(`Moved ${result.moved_count} to OS Trash; ${result.failed_count} kept (${errors[0]}).`, "warn");
      } else {
        showToast(`Moved ${result.moved_count} duplicate(s) to OS Trash.`, "success");
      }
      refreshDuplicates();
    } catch (error) {
      showToast(String(error), "err");
    }
  });

  // =========================================================================
  // ORGANIZE VIEW (Rename, Move/Copy, Local LLM, History/Undo)
  // =========================================================================

  let latestLlmSuggestedTags: Array<[string, string[]]> = [];

  function invalidateOrgPreview() {
    state.orgPreview = null;
    button("btn-org-execute").disabled = true;
    if (state.orgMode !== "history") {
      platformUi.batchOrganize.preview = null;
      platformUi.batchOrganize.previewNote = null;
    }
  }

  platformUi.batchOrganize.onInvalidate = invalidateOrgPreview;
  platformUi.batchOrganize.onPickDest = async () => {
    const d = await dialog.open({ directory: true });
    if (d && typeof d === "string") {
      platformUi.batchOrganize.moveDest = d;
      invalidateOrgPreview();
    }
  };
  platformUi.batchOrganize.onAskLlm = async () => {
    const keys = selectedFileKeys();
    if (!keys.length) return showToast("Select files in Library first.", "warn");
    try {
      const prop = await invoke<LlmProposal & { preview_errors?: string[]; analyzed_count?: number; omitted_count?: number }>("llm_propose_organization", {
        instruction: platformUi.batchOrganize.llmInstruction,
        fileKeys: keys,
      });
      latestLlmSuggestedTags = prop.suggested_tags || [];
      platformUi.batchOrganize.llmSuggestedTagsCount = latestLlmSuggestedTags.length;
      if (prop.preview_errors && prop.preview_errors.length > 0) {
        showToast(prop.preview_errors.join(" · "), "warn");
      } else if (prop.omitted_count && prop.omitted_count > 0) {
        showToast(`Analyzed first ${prop.analyzed_count ?? 40} selected items (${prop.omitted_count} omitted).`, "info");
      }
      if (prop.rename_preview && prop.move_preview) {
        const choice = await chooseInAppModal(
          "Choose Preview Mode",
          "Proposal includes both Rename and Move previews. Which preview would you like to inspect?",
          [
            { value: "rename", label: "Preview Rename" },
            { value: "move", label: "Preview Move", cls: "btn btn-primary" },
          ],
        );
        if (!choice) return;
        state.orgPreview = choice === "move" ? prop.move_preview : prop.rename_preview;
      } else {
        state.orgPreview = prop.rename_preview || prop.move_preview;
      }
      renderOrgPreviewTable(prop.summary);
    } catch (err) { showToast(String(err), "err"); }
  };
  platformUi.batchOrganize.onApplyLlmTags = async () => {
    const entryMap = new Map(state.catalogPage.items.map((e) => [e.file_key, e]));
    let applied = 0;
    let skipped = 0;
    const failed: string[] = [];
    for (const [fk, tnames] of latestLlmSuggestedTags) {
      let assetId = entryMap.get(fk)?.asset_id;
      if (!assetId) {
        try {
          const detail = await invoke<CatalogEntry | null>("catalog_get_asset_detail", { fileKey: fk });
          assetId = detail?.asset_id;
        } catch {
          assetId = undefined;
        }
      }
      if (!assetId) {
        skipped += 1;
        continue;
      }
      try {
        await invoke("tags_assign_bulk", { assetIds: [assetId], tagNames: tnames, source: "ai_suggested", confidence: 0.85 });
        applied += 1;
      } catch (err) {
        failed.push(`${fk}: ${String(err)}`);
      }
    }
    if (failed.length > 0 || skipped > 0) {
      const detail = failed.length > 0 ? ` (${failed[0]})` : "";
      showToast(`AI tags: ${applied} applied, ${skipped} skipped, ${failed.length} failed${detail}.`, applied > 0 ? "warn" : "err");
    } else {
      showToast(`Applied AI-suggested tags to ${applied} item${applied === 1 ? "" : "s"} (manual tags remain protected).`, "success");
    }
    if (applied > 0) refreshLibrary();
  };
  let historyRevision = 0;
  async function loadOperationHistory() {
    const bo = platformUi.batchOrganize;
    const revision = ++historyRevision;
    bo.historyLoading = true;
    try {
      const list = await invoke<OrganizationHistory[]>("organize_list_history");
      if (revision !== historyRevision) return;
      bo.history = list;
      bo.historyPage = Math.min(bo.historyPage, Math.max(0, Math.ceil(list.length / historyPageSize) - 1));
      bo.historyReadError = null;
    } catch (err) {
      if (revision === historyRevision) bo.historyReadError = `Couldn’t refresh history: ${String(err)}`;
    } finally {
      if (revision === historyRevision) bo.historyLoading = false;
    }
  }
  platformUi.batchOrganize.onReloadHistory = () => void loadOperationHistory();
  platformUi.batchOrganize.onUndoHistory = async (operationId: string) => {
    const bo = platformUi.batchOrganize;
    if (bo.historyUndoId || bo.historyLoading || bo.historyReadError ||
        !bo.history.some(h => h.id === operationId && h.pending_count > 0)) return;
    bo.historyUndoId = operationId;
    bo.historyResult = null;
    try {
      const result = await invoke<OrganizationExecuteResult>("organize_undo", { operationId });
      const summary = `${result.succeeded} undone${result.failed ? ` · ${result.failed} issue(s)` : ""}`;
      bo.historyResult = { summary, errors: result.errors };
      if (state.orgMode !== "history") showToast(summary, result.failed ? "warn" : "success");
      if (result.succeeded) void refreshLibrary();
    } catch (err) {
      bo.historyResult = { summary: "Undo couldn’t finish", errors: [String(err)] };
      if (state.orgMode !== "history") showToast(String(err), "warn");
    } finally {
      // A successful write and a failed list refresh are separate outcomes.
      await loadOperationHistory();
      bo.historyUndoId = null;
    }
  };

  $("btn-org-mode-rename").onclick = () => { state.orgMode = "rename"; state.orgPreview = null; renderOrganizeView(); };
  $("btn-org-mode-move").onclick = () => { state.orgMode = "move"; state.orgPreview = null; renderOrganizeView(); };
  $("btn-org-mode-llm").onclick = () => { state.orgMode = "llm"; state.orgPreview = null; renderOrganizeView(); };
  $("btn-org-mode-history").onclick = () => { state.orgMode = "history"; state.orgPreview = null; renderOrganizeView(); };

  async function renderOrganizeView() {
    updateSelectionPill();
    const history = state.orgMode === "history";
    $("btn-org-preview").classList.toggle("hidden", history);
    $("btn-org-execute").classList.toggle("hidden", history);
    button("btn-org-execute").disabled = history || !state.orgPreview ||
      state.orgPreview.valid_count === 0 || state.orgPreview.error_count > 0;
    platformUi.batchOrganize.mode = state.orgMode;
    if (state.orgMode !== "llm") {
      latestLlmSuggestedTags = [];
      platformUi.batchOrganize.llmSuggestedTagsCount = 0;
    }
    if (state.orgMode === "history") {
      platformUi.batchOrganize.preview = null;
      platformUi.batchOrganize.previewNote = null;
      if (!platformUi.batchOrganize.historyUndoId) await loadOperationHistory();
    } else {
      platformUi.batchOrganize.preview = state.orgPreview;
      if (!state.orgPreview) platformUi.batchOrganize.previewNote = null;
    }
  }

  $("btn-org-preview").onclick = async () => {
    const keys = selectedFileKeys();
    if (!keys.length) return showToast("Select files in Library first.", "warn");
    const bo = platformUi.batchOrganize;
    try {
      if (state.orgMode === "rename") {
        state.orgPreview = await invoke<FileOperationPreview>("organize_preview_rename", {
          fileKeys: keys,
          options: {
            template: bo.renameTemplate,
            prefix: bo.renamePrefix || null,
            suffix: bo.renameSuffix || null,
            remove_text: bo.renameRemove || null,
            find_text: bo.renameFind || null,
            replace_text: bo.renameReplace || null,
            use_regex: bo.renameUseRegex,
            start_index: Number(bo.renameStartIndex) || 1,
            index_pad: Number(bo.renameIndexPad) || 3,
            case_mode: bo.renameCaseMode,
            normalize_unicode: bo.renameNormalizeUnicode,
          },
        });
      } else if (state.orgMode === "move") {
        const dest = bo.moveDest.trim();
        if (!dest) return showToast("Choose a destination directory.", "warn");
        state.orgPreview = await invoke<FileOperationPreview>("organize_preview_move_copy", {
          fileKeys: keys,
          destRoot: dest,
          folderTemplate: bo.moveFolderTemplate || null,
          isCopy: bo.moveOp === "copy",
          multiValuePolicy: bo.moveMultiValuePolicy,
        });
      }
      renderOrgPreviewTable();
    } catch (err) { showToast(String(err), "err"); }
  };

  function renderOrgPreviewTable(note: string | null = null) {
    const p = state.orgPreview;
    if (!p) return;
    button("btn-org-execute").disabled = p.valid_count === 0 || p.error_count > 0;
    platformUi.batchOrganize.preview = p;
    platformUi.batchOrganize.previewNote = note;
  }

  $("btn-org-execute").onclick = async () => {
    if (!state.orgPreview) return;
    const execBtn = $("btn-org-execute") as HTMLButtonElement | null;
    if (execBtn?.disabled) return;
    const prevText = execBtn?.textContent || "Execute Operation";
    if (execBtn) { execBtn.disabled = true; execBtn.textContent = "Executing…"; }
    try {
      const res = await invoke<OrganizationExecuteResult>("organize_execute_batch", {
        items: state.orgPreview.plan_id ? null : state.orgPreview.items,
        summary: `${state.orgMode} (${state.orgPreview.items.length} items)`,
        planId: state.orgPreview.plan_id || null,
      });
      const errNote = res.errors && res.errors.length ? ` (${res.errors[0]})` : "";
      showToast(`Executed: ${res.succeeded} succeeded, ${res.failed} failed.${errNote}`, res.failed > 0 ? "warn" : "success");
      state.orgPreview = null;
      refreshLibrary();
      renderOrganizeView();
    } catch (err) {
      showToast(String(err), "warn");
      if (execBtn) { execBtn.disabled = false; execBtn.textContent = prevText; }
    }
  };

  // =========================================================================
  // PEOPLE VIEW (Opt-in Face Grouping)
  // =========================================================================

  $("btn-people-refresh").onclick = refreshPeopleView;
  $("btn-people-scan-selected").onclick = async () => {
    const keys = selectedFileKeys();
    if (!keys.length) return showToast("Select files in Library first.", "warn");
    const scanBtn = $("btn-people-scan-selected") as HTMLButtonElement | null;
    if (scanBtn?.disabled) return;
    const prevText = scanBtn?.textContent || "Group Faces in Selected Library Files";
    if (scanBtn) { scanBtn.disabled = true; scanBtn.textContent = "Grouping Faces…"; }
    try {
      const n = await invoke("faces_run_grouping", { fileKeys: keys });
      showToast(`Detected ${n} face observation(s).`, "success");
      refreshPeopleView();
    } catch (err) {
      showToast(String(err), "warn");
    } finally {
      if (scanBtn) { scanBtn.disabled = false; scanBtn.textContent = prevText; }
    }
  };
  $("btn-people-purge").onclick = async () => {
    const ok = await confirmInAppModal(
      "Purge All Biometrics?",
      "Permanently delete all locally stored face crops, embeddings, and person groups? This cannot be undone.",
      "Purge All Biometrics",
      { danger: true },
    );
    if (!ok) return;
    const purgeBtn = $("btn-people-purge") as HTMLButtonElement | null;
    if (purgeBtn?.disabled) return;
    if (purgeBtn) purgeBtn.disabled = true;
    try {
      const n = await invoke("faces_purge_all_biometrics");
      showToast(`Deleted ${n} biometric observations.`, "info");
      refreshPeopleView();
    } catch (err) {
      showToast(String(err), "warn");
    } finally {
      if (purgeBtn) purgeBtn.disabled = false;
    }
  };

  let peopleRefreshSeq = 0;
  async function refreshPeopleView() {
    const reqSeq = ++peopleRefreshSeq;
    try {
      const groups = await invoke<FaceGroup[]>("faces_list_groups");
      if (reqSeq !== peopleRefreshSeq) return;
      state.faceGroups = groups;
      const selected = state.faceGroups.find((group) => group.id === state.selectedFaceGroupId) || state.faceGroups[0] || null;
      state.selectedFaceGroupId = selected?.id ?? null;
      const observations = selected
        ? await invoke<FaceObservation[]>("faces_list_observations", { groupId: selected.id })
        : [];
      if (reqSeq !== peopleRefreshSeq) return;
      updatePeopleView(state.faceGroups, state.selectedFaceGroupId, observations);
    } catch (err) {
      if (reqSeq === peopleRefreshSeq) showToast(`Failed to refresh people view: ${String(err)}`, "warn");
    }
  }

  // =========================================================================
  // REPAIR & INTEGRITY VIEW
  // =========================================================================

  const repairFileKeyForPath = (path: string): string | null => (
    state.activeFileKey && state.catalogPage.items.some((it) => it.file_key === state.activeFileKey && it.path === path)
      ? state.activeFileKey
      : null
  );

  $("btn-rep-pick-damaged").onclick = async () => {
    const p = await dialog.open({ multiple: false });
    if (p) control("inp-rep-damaged").value = p;
  };
  $("btn-rep-pick-ref").onclick = async () => {
    const p = await dialog.open({ multiple: false });
    if (p) control("inp-rep-ref").value = p;
  };
  $("btn-rep-diagnose").onclick = async () => {
    const path = control("inp-rep-damaged").value.trim();
    if (!path) return showToast("Select a damaged video file first.", "warn");
    try {
      const d = await invoke<RepairDiagnosis>("repair_diagnose", { path, fileKey: repairFileKeyForPath(path) });
      setRepairDiagnosis(d);
      refreshRepairView();
    } catch (err) { showToast(String(err), "err"); }
  };
  $("btn-rep-run").onclick = async () => {
    const damagedPath = control("inp-rep-damaged").value.trim();
    if (!damagedPath) return showToast("Select a damaged video file first.", "warn");
    const repBtn = $("btn-rep-run") as HTMLButtonElement | null;
    if (repBtn?.disabled) return;
    const prevText = repBtn?.textContent || "Repair (Non-Destructive)";
    if (repBtn) { repBtn.disabled = true; repBtn.textContent = "Repairing…"; }
    try {
      const res = await invoke<RepairResultData>("repair_execute", {
        damagedPath,
        referencePath: control("inp-rep-ref").value.trim() || null,
        outputDir: null,
        sourceFileKey: repairFileKeyForPath(damagedPath),
      });
      setRepairResult(res);
      refreshLibrary();
      refreshRepairView();
    } catch (err) {
      showToast(String(err), "warn");
    } finally {
      if (repBtn) { repBtn.disabled = false; repBtn.textContent = prevText; }
    }
  };
  $("btn-int-par2").onclick = async () => {
    const target = control("inp-rep-damaged").value.trim();
    if (!target) return showToast("Select a file path first.", "warn");
    const parBtn = $("btn-int-par2") as HTMLButtonElement | null;
    if (parBtn?.disabled) return;
    const prevText = parBtn?.textContent || "Create PAR2 Parity";
    if (parBtn) { parBtn.disabled = true; parBtn.textContent = "Creating PAR2…"; }
    try {
      const msg = await invoke("integrity_create_par2", { targetPath: target, redundancyPct: 10 });
      showToast(String(msg), "success");
    } catch (err) {
      showToast(String(err), "warn");
    } finally {
      if (parBtn) { parBtn.disabled = false; parBtn.textContent = prevText; }
    }
  };
  $("btn-int-export").onclick = async () => {
    const expBtn = $("btn-int-export") as HTMLButtonElement | null;
    if (expBtn?.disabled) return;
    const prevText = expBtn?.textContent || "Export Checksum Manifest";
    if (expBtn) { expBtn.disabled = true; expBtn.textContent = "Exporting…"; }
    try {
      const dest = await dialog.save({ defaultPath: "mediashack-checksums.json" });
      if (!dest) return;
      const fmt = dest.endsWith(".sha256") ? "sha256sum" : "json";
      const cnt = await invoke("integrity_export_manifest", { destPath: dest, format: fmt, fileKeys: null });
      showToast(`Exported ${cnt} checksum entries to ${dest}.`, "success");
    } catch (err) {
      showToast(String(err), "warn");
    } finally {
      if (expBtn) { expBtn.disabled = false; expBtn.textContent = prevText; }
    }
  };

  async function refreshRepairView() {
    try {
      const history = await invoke<IntegrityHistoryRecord[]>("integrity_list_history", { limit: 50 });
      setIntegrityHistory(history);
    } catch (err) {
      showToast(`Failed to load integrity history: ${String(err)}`, "warn");
    }
  }

  // =========================================================================
  // TASKS & RESOURCE BUDGETS VIEW
  // =========================================================================

  $("btn-tasks-refresh").onclick = refreshTasksView;
  $("btn-cache-evict").onclick = async () => {
    const evictBtn = $("btn-cache-evict") as HTMLButtonElement | null;
    if (evictBtn?.disabled) return;
    const prevText = evictBtn?.textContent || "Enforce Cache Budget";
    if (evictBtn) { evictBtn.disabled = true; evictBtn.textContent = "Evicting…"; }
    try {
      const stats = await invoke<CacheStats>("cache_get_stats");
      const freed = await invoke<number>("cache_evict", { maxBytes: stats.budget_bytes });
      showToast(`Evicted ${fmtBytes(freed)} from analysis cache.`, "info");
      refreshTasksView();
    } catch (err) {
      showToast(String(err), "warn");
    } finally {
      if (evictBtn) { evictBtn.disabled = false; evictBtn.textContent = prevText; }
    }
  };
  $("btn-cache-clear").onclick = async () => {
    const clearBtn = $("btn-cache-clear") as HTMLButtonElement | null;
    if (clearBtn?.disabled) return;
    const prevText = clearBtn?.textContent || "Clear Visual Cache";
    if (clearBtn) { clearBtn.disabled = true; clearBtn.textContent = "Clearing…"; }
    try {
      const freed = await invoke<number>("cache_clear");
      showToast(`Cleared ${fmtBytes(freed)} from visual cache.`, "info");
      refreshTasksView();
    } catch (err) {
      showToast(String(err), "warn");
    } finally {
      if (clearBtn) { clearBtn.disabled = false; clearBtn.textContent = prevText; }
    }
  };

  // All task events and refreshes share one writer. A slow overview scan
  // must never put an old task list back or suppress a more recent terminal row.
  let tasksRefreshSequence = 0;
  let taskFlight: Promise<void> | null = null;
  let taskDirty = false;
  let taskPoll: ReturnType<typeof setTimeout> | undefined;

  function refreshTaskRows(): Promise<void> {
    if (taskFlight) {
      taskDirty = true;
      return taskFlight;
    }
    clearTimeout(taskPoll);
    taskFlight = (async () => {
      do {
        taskDirty = false;
        try {
          const tasks = await invoke<TaskRecord[]>("tasks_list");
          if (taskDirty) continue;
          const before = previewConversion();
          state.tasks = tasks;
          tasksView.tasks = tasks;
          tasksView.loaded = true;
          tasksView.refreshError = null;
          // Stop may retire a task just before the worker commits its
          // terminal event. The task row is authoritative in that race.
          if (!earlyScanEvents && scanTaskId && state.dupScanProgress?.state === "running") {
            const scan = tasks.find((task) => task.id === scanTaskId);
            if (scan?.state === "canceled" || scan?.state === "failed") {
              receiveDuplicateProgress({
                task_id: scan.id, state: scan.state, pct: 0, label: scan.error_message || "",
              });
            }
          }
          const after = previewConversion();
          if (before && isLiveTask(before) && (!after || !isLiveTask(after))) {
            void refreshCacheOverview();
          }
          const count = tasks.filter((task) => task.state === "running" || task.state === "queued").length;
          emitAppEvent("ms-tasks-count-changed", { count });
        } catch {
          if (!taskDirty) tasksView.refreshError = "Task status unavailable. Retrying…";
        }
      } while (taskDirty);
    })().finally(() => {
      taskFlight = null;
      if (tasksView.refreshError || tasksView.tasks.some(isLiveTask)) {
        taskPoll = setTimeout(() => void refreshTaskRows(), 1800);
      }
    });
    return taskFlight;
  }

  async function refreshTasksView() {
    const requestSequence = ++tasksRefreshSequence;
    const [budgets, cache, policy] = await Promise.all([
      invoke<ResourceBudgets>("tasks_get_budgets"),
      invoke<CacheStats>("cache_get_stats"),
      invoke<BackgroundTaskPolicy>("tasks_get_policy").catch(() => undefined),
      refreshTaskRows(),
    ]);
    if (requestSequence !== tasksRefreshSequence) return;
    state.budgets = budgets;
    setTaskResources(budgets, cache, policy);
  }

  void refreshTasksView().catch(() => {});

  onAppEvent("ms-bg-refresh-tasks", () => {
    void refreshTaskRows();
  });
  onAppEvent("ms-bg-policy-update", async ({ policy: nextPolicy }) => {
    try {
      const saved = await invoke<BackgroundTaskPolicy>("tasks_save_policy", { policy: nextPolicy });
      setBackgroundPolicy(saved);
      if (saved.previews_enabled && !saved.previews_paused) {
        emitAppEvent("ms-bg-previews-resumed");
      } else {
        await invoke("stop_tab_poster_warm").catch(() => {});
        emitAppEvent("ms-bg-previews-paused");
      }
      await refreshTasksView();
    } catch (err) {
      showToast(String(err), "warn");
    }
  });
  // Bulk controls affect only the visible registered tasks, never the
  // persistent policy for future work or a hidden automatic preview request.
  onAppEvent("ms-bg-pause-all", () => {
    void invoke("tasks_pause_all").then(refreshTaskRows).catch((err) => showToast(String(err), "warn"));
  });
  onAppEvent("ms-bg-resume-all", () => {
    void invoke("tasks_resume_all").then(refreshTaskRows).catch((err) => showToast(String(err), "warn"));
  });
  onAppEvent("ms-bg-stop-all", () => {
    void invoke("tasks_cancel_all").then(refreshTaskRows).catch((err) => showToast(String(err), "warn"));
  });
  onAppEvent("ms-bg-stop-category", async ({ category }) => {
    try {
      await invoke("tasks_stop_category", { category });
      if (category === "previews") emitAppEvent("ms-bg-previews-paused");
      await refreshTaskRows();
    } catch (err) {
      showToast(String(err), "warn");
    }
  });

  onAppEvent("ms-tasks-save-budgets", async ({ budgets }) => {
    try {
      await invoke("tasks_save_budgets", { budgets });
      refreshTasksView();
    } catch (err) {
      showToast(String(err), "warn");
    }
  });
  onAppEvent("ms-task-pause", ({ taskId }) => {
    void invoke("tasks_pause", { taskId }).then(refreshTaskRows).catch((err) => showToast(String(err), "warn"));
  });
  onAppEvent("ms-task-resume", ({ taskId }) => {
    void invoke("tasks_resume", { taskId }).then(refreshTaskRows).catch((err) => showToast(String(err), "warn"));
  });
  onAppEvent("ms-task-cancel", ({ taskId }) => {
    void invoke("tasks_cancel", { taskId }).then(refreshTaskRows).catch((err) => showToast(String(err), "warn"));
  });
  onAppEvent("ms-task-cancel-all", () => {
    void invoke("tasks_cancel_all").then(refreshTaskRows).catch((err) => showToast(String(err), "warn"));
  });

  // =========================================================================
  // SETTINGS, OCR REVIEW & DATABASE BACKUP VIEW
  // =========================================================================

  function syncUpdatePill() {
    const pill = $("btn-update-pill");
    const lbl = $("lbl-update-pill");
    const fill = $("update-pill-fill");
    if (!(pill instanceof HTMLButtonElement) || !lbl || !fill) return;
    const upd = state.updateCheck;
    const busy = state.updateDownloading;
    pill.classList.toggle("hidden", !busy && !upd?.update_available);
    pill.classList.toggle("is-downloading", busy);
    const waiting = busy && state.updateProgress?.status === "waiting_for_queue";
    pill.disabled = (busy && !waiting) || state.updateChecking;

    let label = "Update";
    const version = upd?.tag_name || (upd?.latest_version ? `v${upd.latest_version}` : "");
    let detail = `Download${version ? " " + version : ""}, install, and restart Media Shack`;
    let fillPct = 0;
    if (busy) {
      const prog = state.updateProgress;
      const pct = prog?.percent != null && Number.isFinite(prog.percent)
        ? Math.max(0, Math.min(100, prog.percent)) : null;
      switch (prog?.status) {
        case "checking":
          label = "Check…";
          detail = "Checking for the latest release…";
          break;
        case "waiting_for_queue":
          label = "Waiting…";
          detail = "Waiting for running jobs to finish before updating. Click to cancel.";
          break;
        case "ready":
          label = "Ready";
          detail = "Update downloaded, installer ready";
          fillPct = 100;
          break;
        case "preparing":
          label = "Prepare…";
          detail = "Preparing update…";
          fillPct = 100;
          break;
        case "installing":
          label = "Install…";
          detail = "Installing update and restarting Media Shack…";
          fillPct = 100;
          break;
        default:
          // Don't invent progress for an unknown download size.
          label = pct == null ? "Update…" : Math.floor(pct) + "%";
          detail = pct == null ? "Downloading update…" : "Downloading update: " + label;
          fillPct = pct ?? 0;
      }
    }

    lbl.textContent = label;
    pill.title = detail;
    pill.setAttribute("aria-label", detail);
    fill.style.width = fillPct + "%";
  }

  async function startAppUpdate(autoInstall = true) {
    if (state.updateDownloading || state.updateChecking) return;
    state.updateDownloading = true;
    state.updateError = null;
    state.updateStatusMessage = null;
    state.updateProgress = { downloaded_bytes: 0, total_bytes: null, percent: null, status: "checking" };
    syncUpdatePill();
    if (state.currentView === "settings") refreshSettingsCardUpdatesOnly();

    try {
      // Always re-check GitHub Releases first so we download the true latest version
      // in one click instead of installing a stale cached release.
      try {
        const fresh = normalizeUpdateCheck(await invoke<SettingsUpdateCheck>("check_for_updates"));
        state.updateCheck = fresh;
        if (!fresh.update_available) {
          state.updateStatusMessage = `Already up to date (v${fresh.current_version}).`;
          return;
        }
      } catch (checkErr) {
        if (!state.updateCheck?.asset_url || !state.updateCheck?.asset_name) {
          throw checkErr;
        }
      }

      const target = state.updateCheck;
      if (!target?.asset_url || !target?.asset_name) {
        throw new Error(
          target?.tag_name
            ? `No compatible installer asset found for ${target.tag_name}.`
            : "No update installer available for this platform."
        );
      }

      state.updateProgress = {
        downloaded_bytes: 0,
        total_bytes: target.asset_size || null,
        percent: 0,
        status: "downloading",
      };
      syncUpdatePill();
      if (state.currentView === "settings") refreshSettingsCardUpdatesOnly();

      const res = await invoke<{ downloaded_path: string; message?: string }>("download_and_install_update", {
        assetUrl: target.asset_url,
        assetName: target.asset_name,
        autoLaunch: true,
        autoInstall,
        waitForRunningJobs: autoInstall,
      });
      state.updateDownloadedPath = res.downloaded_path;
      if (res.message) state.updateStatusMessage = res.message;
    } catch (e) {
      if (String(e).includes("Update canceled.")) {
        state.updateProgress = null;
        state.updateStatusMessage = String(e);
        return;
      }
      state.updateError = String(e);
      if (state.currentView !== "settings") {
        showToast(`Update failed: ${state.updateError}`, "err");
      }
    } finally {
      state.updateDownloading = false;
      syncUpdatePill();
      if (state.currentView === "settings") refreshSettingsCardUpdatesOnly();
    }
  }

  function extractUpdateNotesWithoutDownloads(raw: string): string[] {
    if (!raw) return [];
    const lines = raw.replace(/\r\n/g, "\n").split("\n");
    const items: string[] = [];
    let inDownloads = false;

    for (const line of lines) {
      const trimmed = line.trim();
      if (!trimmed) continue;

      const headingMatch = trimmed.match(/^#{1,6}\s+(.+)$/);
      if (headingMatch) {
        const title = headingMatch[1]
          .replace(/\[([^\]]+)\]\(([^)]+)\)/g, "$1")
          .replace(/\*\*(.+?)\*\*/g, "$1")
          .replace(/__(.+?)__/g, "$1")
          .replace(/`([^`]+)`/g, "$1")
          .trim();
        const lower = title.toLowerCase();
        if (lower === "downloads" || lower.startsWith("downloads ")) {
          inDownloads = true;
          continue;
        }
        inDownloads = false;
        if (["what's changed", "whats changed", "changelog", "changes", "release notes"].includes(lower)) {
          continue;
        }
        if (title) items.push(title);
        continue;
      }

      if (inDownloads) continue;

      // Skip Markdown table rows and separator lines.
      if ((trimmed.startsWith("|") && trimmed.endsWith("|")) || /^[\|\-:\s]+$/.test(trimmed) && trimmed.includes("|")) {
        continue;
      }

      const cleaned = trimmed
        .replace(/^\s*[-*+•]\s+/, "")
        .replace(/\[([^\]]+)\]\(([^)]+)\)/g, "$1")
        .replace(/\*\*(.+?)\*\*/g, "$1")
        .replace(/__(.+?)__/g, "$1")
        .replace(/`([^`]+)`/g, "$1")
        .trim();

      if (!cleaned) continue;
      if (cleaned.toLowerCase().startsWith("full changelog:")) continue;

      const baseKey = cleaned.replace(/\s+\([^)]*\)$/, "").trim().toLowerCase();
      if (!items.some((ex) => ex.replace(/\s+\([^)]*\)$/, "").trim().toLowerCase() === baseKey)) {
        items.push(cleaned);
      }
    }

    return items;
  }

  function formatReleaseNotesForDisplay(raw: string): string {
    const items = extractUpdateNotesWithoutDownloads(raw);
    return items.map((item) => `• ${item}`).join("\n");
  }

  function normalizeUpdateCheck(res: SettingsUpdateCheck): SettingsUpdateCheck {
    const notes = Array.isArray(res.update_notes) && res.update_notes.length > 0
      ? res.update_notes
      : extractUpdateNotesWithoutDownloads(res.release_notes || "");
    return {
      ...res,
      update_notes: notes,
      release_notes: notes.length > 0
        ? notes.map((item) => `• ${item}`).join("\n")
        : formatReleaseNotesForDisplay(res.release_notes || ""),
    };
  }

  function confirmInAppModal(
    title: string,
    message: string,
    confirmLabel: string,
    opts?: { danger?: boolean; cancelLabel?: string },
  ): Promise<boolean> {
    return new Promise((resolve) => {
      let settled = false;
      const finish = (ok: boolean) => {
        if (settled) return;
        settled = true;
        chromeState.modal = null;
        resolve(ok);
      };
      chromeState.modal = {
        title,
        body: {
          kind: "message",
          paragraphs: [{ segments: [{ text: message }] }],
        },
        buttons: [
          { label: opts?.cancelLabel ?? "Cancel", cls: "btn btn-secondary", onClick: () => finish(false) },
          { label: confirmLabel, cls: opts?.danger ? "btn btn-danger" : "btn btn-primary", onClick: () => finish(true) },
        ],
        wide: false,
        close: () => finish(false),
      };
    });
  }

  function promptInAppModal(
    title: string,
    label: string,
    initialValue = "",
    confirmLabel = "Confirm",
  ): Promise<string | null> {
    return new Promise((resolve) => {
      let settled = false;
      const finish = (val: string | null) => {
        if (settled) return;
        settled = true;
        chromeState.modal = null;
        resolve(val);
      };
      const body = {
        kind: "prompt" as const,
        label,
        value: initialValue,
        submit: async () => {
          const current = chromeState.modal?.body.kind === "prompt" ? chromeState.modal.body.value : body.value;
          const trimmed = current.trim();
          finish(trimmed.length > 0 ? trimmed : null);
        },
      };
      chromeState.modal = {
        title,
        body,
        buttons: [
          { label: "Cancel", cls: "btn btn-secondary", onClick: () => finish(null) },
          { label: confirmLabel, cls: "btn btn-primary", onClick: () => void body.submit() },
        ],
        wide: false,
        close: () => finish(null),
      };
    });
  }

  function chooseInAppModal<T extends string>(
    title: string,
    message: string,
    choices: Array<{ value: T; label: string; cls?: string }>,
  ): Promise<T | null> {
    return new Promise((resolve) => {
      let settled = false;
      const finish = (val: T | null) => {
        if (settled) return;
        settled = true;
        chromeState.modal = null;
        resolve(val);
      };
      chromeState.modal = {
        title,
        body: {
          kind: "message",
          paragraphs: [{ segments: [{ text: message }] }],
        },
        buttons: [
          { label: "Cancel", cls: "btn btn-secondary", onClick: () => finish(null) },
          ...choices.map((c) => ({
            label: c.label,
            cls: c.cls ?? "btn btn-secondary",
            onClick: () => finish(c.value),
          })),
        ],
        wide: false,
        close: () => finish(null),
      };
    });
  }

  function confirmTrashPlanModal(title: string, plan: TrashPreviewPlan): Promise<boolean> {
    return new Promise((resolve) => {
      let settled = false;
      const finish = (ok: boolean) => {
        if (settled) return;
        settled = true;
        chromeState.modal = null;
        resolve(ok);
      };
      chromeState.modal = {
        title,
        body: { kind: "trashPlan", plan },
        buttons: [
          { label: "Cancel", cls: "btn btn-secondary", onClick: () => finish(false) },
          { label: "Move to OS Trash", cls: "btn btn-danger", onClick: () => finish(true) },
        ],
        wide: false,
        close: () => finish(false),
      };
    });
  }

  async function runUpdateCheck({ silent = false } = {}) {
    if (state.updateChecking || state.updateDownloading) return;
    state.updateChecking = true;
    // A silent startup poll must not clear an actionable failure or an
    // explicit download outcome. A new requested check owns its own result.
    if (!silent) {
      state.updateError = null;
      state.updateStatusMessage = null;
    }
    syncUpdatePill();
    if (state.currentView === "settings") refreshSettingsCardUpdatesOnly();
    try {
      const res = normalizeUpdateCheck(await invoke<SettingsUpdateCheck>("check_for_updates"));
      state.updateCheck = res;
    } catch (e) {
      if (!silent) state.updateError = String(e);
    } finally {
      state.updateChecking = false;
      syncUpdatePill();
      if (state.currentView === "settings") refreshSettingsCardUpdatesOnly();
    }
  }

  function refreshSettingsCardUpdatesOnly() {
    updateSettingsView({
      updateCheck: state.updateCheck,
      updateProgress: state.updateProgress,
      updateChecking: state.updateChecking,
      updateError: state.updateError,
      updateStatusMessage: state.updateStatusMessage,
      updateDownloading: state.updateDownloading,
      updateDownloadedPath: state.updateDownloadedPath,
      autoUpdateCheck: state.autoUpdateCheck,
      showStatusBar: state.showStatusBar,
      showCpuUsage: state.showCpuUsage,
      showInlinePreview: state.showInlinePreview,
      previewMuted: state.previewMuted,
      confirmReplaceOriginal: state.confirmReplaceOriginal,
      confirmReplaceOriginalSessionMuted: state.confirmReplaceOriginalSessionMuted,
      confirmReplaceLarger: state.confirmReplaceLarger,
      confirmReplaceLargerSessionMuted: state.confirmReplaceLargerSessionMuted,
      replaceOriginalPermanentDelete: state.replaceOriginalPermanentDelete,
      quitOnCloseWhenIdle: state.quitOnCloseWhenIdle,
      tableFontSize: state.tableFontSize,
      theme: state.theme as ThemeMode,
      accent: currentAccent,
      customHex: currentCustomHex,
    });
  }

  let cacheRead = 0;
  function cacheLocked(): boolean {
    const task = previewConversion();
    return settingsRune.cacheBusyId !== null || Boolean(task && isLiveTask(task));
  }

  async function refreshCacheOverview() {
    if (settingsRune.cacheBusyId !== null) return;
    const epoch = ++cacheRead;
    updateSettingsView({ cacheLoading: true });
    try {
      const cacheOverview = await invoke<SettingsCacheOverview>("cache_get_overview");
      if (epoch === cacheRead) updateSettingsView({ cacheOverview, cacheLoading: false });
    } catch (err) {
      if (epoch === cacheRead) updateSettingsView({ cacheLoading: false, cacheMessage: String(err) });
    }
  }

  // The recovery switches share one persisted pair. Publish the entire latest
  // pair immediately, but serialize writes and only roll back to acknowledged data.
  const writePreference = createLatestWrite();
  let recoveryEpoch = 0;
  let savedRecovery = { autoRetryInterrupted: false, autoResumeQueue: false };

  async function refreshRecovery() {
    if (settingsRune.recoverySaving) return;
    const epoch = ++recoveryEpoch;
    try {
      const [autoRetryInterrupted, autoResumeQueue] = await invoke<[boolean, boolean]>("get_queue_recovery_settings");
      if (epoch !== recoveryEpoch) return;
      savedRecovery = { autoRetryInterrupted, autoResumeQueue };
      updateSettingsView({ ...savedRecovery, recoveryLoaded: true, recoveryError: null });
    } catch (err) {
      if (epoch === recoveryEpoch) updateSettingsView({
        recoveryError: `Could not read queue recovery settings. Reopen Settings to retry: ${err}`,
      });
    }
  }

  let llmEpoch = 0;
  let savedLlm: SettingsLlmConfig | undefined;
  let requestedLlm: SettingsLlmConfig | undefined;

  function hasLlmDraft() {
    const saved = savedLlm;
    if (!saved) return false;
    return (Object.keys(saved) as (keyof SettingsLlmConfig)[])
      .some(key => saved[key] !== settingsRune.llm[key]);
  }

  async function refreshLlm() {
    if (settingsRune.llmSaving || hasLlmDraft()) return;
    const epoch = ++llmEpoch;
    try {
      const llm = await invoke<SettingsLlmConfig>("llm_get_config");
      if (epoch !== llmEpoch || hasLlmDraft()) return;
      savedLlm = { ...llm };
      updateSettingsView({ llm, llmLoaded: true, llmError: null });
    } catch (err) {
      if (epoch === llmEpoch) updateSettingsView({
        llmError: `Could not read assistant settings. Reopen Settings to retry: ${err}`,
      });
    }
  }

  async function saveLlm(config: SettingsLlmConfig) {
    const epoch = ++llmEpoch;
    requestedLlm = config;
    updateSettingsView({ llmSaving: true, llmError: null });
    try {
      await writePreference("llm", async () => {
        await invoke("llm_save_config", { config });
        savedLlm = config;
      });
    } catch (err) {
      if (epoch !== llmEpoch) return;
      // Keep the editable fields for retry, not the rejected enabled state.
      settingsRune.llm.enabled = Boolean(savedLlm?.enabled);
      updateSettingsView({ llmError: `Could not save assistant settings. The assistant is still ${savedLlm?.enabled ? "on" : "off"}: ${err}` });
    } finally {
      if (epoch === llmEpoch) {
        requestedLlm = undefined;
        updateSettingsView({ llmSaving: false });
      }
    }
  }

  let reviewEpoch = 0;
  async function refreshOcrReview() {
    const epoch = ++reviewEpoch;
    try {
      const [aliases, ocr] = await Promise.all([
        invoke<Record<string, string>>("ocr_list_creator_aliases"),
        invoke<SettingsOcrDetection[]>("ocr_list_detections", { reviewStatus: "pending" }),
      ]);
      if (epoch === reviewEpoch) updateSettingsView({
        aliasCount: Object.keys(aliases).length,
        ocr: ocr.filter(item => item.review_status === "pending"),
        ocrReviewError: null,
      });
    } catch (err) {
      if (epoch !== reviewEpoch) return;
      updateSettingsView({ ocrReviewError: `Could not refresh OCR review: ${err}` });
      throw err;
    }
  }

  async function refreshSettingsView() {
    void refreshCacheOverview();
    void refreshTaskRows();
    void refreshRecovery();
    void refreshLlm();
    const [tools, ocrEngine, visionEngine, faceEngine, faceEnabled, resourceCatalog, ffmpegSourceMode] = await Promise.all([
      invoke<{ exiftool_path: string | null; par2_path: string | null }>("metadata_check_tools"),
      invoke<SettingsOcrEngineStatus>("ocr_get_engine_status").catch(() => null),
      invoke<SettingsVisionEngineStatus>("vision_get_engine_status").catch(() => null),
      invoke<SettingsFaceEngineStatus>("faces_get_engine_status").catch(() => null),
      invoke<boolean>("faces_get_enabled"),
      invoke<ResourceCatalogStatus>("get_resource_catalog").catch(() => null),
      invoke<"auto" | "managed" | "custom">("get_ffmpeg_source_mode").catch((): "auto" => "auto"),
      // OCR read failures have their own Retry. Keep unrelated Settings available.
      refreshOcrReview().catch(() => undefined),
    ]);
    updateSettingsView({
      tools,
      ffmpegSourceMode,
      ocrEngine,
      visionEngine,
      faceEngine,
      facesEnabled: faceEnabled,
      resourceCatalog,
    });
    refreshSettingsCardUpdatesOnly();
  }

  onAppEvent("ms-settings-back", () => switchView("transcode"));
  onAppEvent("ms-settings-theme", ({ theme }) => {
    state.theme = theme;
    localStorage.setItem("ms_theme", theme);
    applyTheme();
  });
  onAppEvent("ms-settings-accent", ({ accent, hex }) => {
    localStorage.setItem("ms_accent_user_set", "1");
    applyAccent(accent, hex ?? null);
  });
  onAppEvent("ms-settings-window-material", ({ mode }) => {
    if (mode === "liquid_glass" && !windowMaterialCaps.supports_liquid_glass) return;
    if (mode === "mica" && !windowMaterialCaps.supports_mica) return;
    void applyWindowMaterial(mode, currentGlassStyle);
  });
  onAppEvent("ms-settings-glass-style", ({ style }) => {
    void applyWindowMaterial(currentWindowMaterial, style);
  });
  onAppEvent("ms-settings-transparency", (detail) => {
    if (typeof detail.titlebarTransparency === "number") {
      currentTitlebarTransparency = clampPct(detail.titlebarTransparency, currentTitlebarTransparency);
      localStorage.setItem("ms_titlebar_transparency", String(currentTitlebarTransparency));
    }
    if (typeof detail.bgTransparency === "number") {
      currentBgTransparency = clampPct(detail.bgTransparency, currentBgTransparency);
      localStorage.setItem("ms_bg_transparency", String(currentBgTransparency));
    }
    applyTransparencyCssVars();
  });
  onAppEvent("ms-settings-auto-update", ({ enabled }) => {
    state.autoUpdateCheck = enabled;
    localStorage.setItem("ms_auto_update_check", state.autoUpdateCheck ? "true" : "false");
    refreshSettingsCardUpdatesOnly();
  });
  onAppEvent("ms-settings-show-status-bar", ({ enabled }) => {
    state.showStatusBar = enabled;
    localStorage.setItem("ms_show_status_bar", state.showStatusBar ? "true" : "false");
    applyStatusBarVisibility();
  });
  onAppEvent("ms-settings-show-cpu-usage", ({ enabled }) => {
    state.showCpuUsage = enabled;
    localStorage.setItem("ms_show_cpu_usage", state.showCpuUsage ? "true" : "false");
    syncCpuUsagePolling();
  });
  onAppEvent("ms-settings-ffmpeg-source", async ({ mode }) => {
    if (mode === "auto") {
      try {
        await invoke("locate_ffmpeg_tools", { resetToAuto: true });
        await refreshSettingsView();
        emitAppEvent("ms-tools-refreshed");
      } catch (err) {
        updateSettingsView({ resourceDownloadError: String(err) });
      }
    } else if (mode === "managed") {
      try {
        const ts = await invoke<{ discovered?: boolean }>("use_managed_ffmpeg_tools");
        await refreshSettingsView();
        emitAppEvent("ms-tools-refreshed");
        if (!ts?.discovered) {
          emitAppEvent("ms-settings-resource-download", { id: "ffmpeg", force: false });
        }
      } catch {
        emitAppEvent("ms-settings-resource-download", { id: "ffmpeg", force: false });
      }
    } else {
      updateSettingsView({ ffmpegSourceMode: "custom" });
      emitAppEvent("ms-settings-open-tools");
    }
  });
  onAppEvent("ms-settings-show-inline-preview", ({ enabled }) => {
    state.showInlinePreview = enabled;
    localStorage.setItem("ms_show_inline_preview", state.showInlinePreview ? "true" : "false");
    updateSettingsView({ showInlinePreview: state.showInlinePreview });
  });
  onAppEvent("ms-settings-queue-recovery", async (next) => {
    if (!settingsRune.recoveryLoaded) return;
    const epoch = ++recoveryEpoch;
    updateSettingsView({ ...next, recoverySaving: true, recoveryError: null });
    try {
      const latest = await writePreference("recovery", async () => {
        const [autoRetryInterrupted, autoResumeQueue] = await invoke<[boolean, boolean]>("set_queue_recovery_settings", next);
        savedRecovery = { autoRetryInterrupted, autoResumeQueue };
      });
      if (latest && epoch === recoveryEpoch) updateSettingsView(savedRecovery);
    } catch (err) {
      if (epoch === recoveryEpoch) updateSettingsView({
        ...savedRecovery, recoveryError: `Could not save queue recovery settings. Previous settings restored: ${err}`,
      });
    } finally {
      if (epoch === recoveryEpoch) updateSettingsView({ recoverySaving: false });
    }
  });
  onAppEvent("ms-settings-preview-muted", ({ enabled }) => {
    state.previewMuted = enabled;
    localStorage.setItem("ms_preview_muted", state.previewMuted ? "true" : "false");
    updateSettingsView({ previewMuted: state.previewMuted });
  });
  onAppEvent("ms-settings-reset-permanent-replace", async () => {
    try {
      await invoke("reset_permanent_replace_confirmations");
      showToast("Permanent replacement confirmations reset.", "success");
    } catch (err) {
      showToast(`Could not reset replacement confirmations: ${err}`, "warn");
    }
  });
  onAppEvent("ms-settings-confirm-replace-original", (detail) => {
    if (typeof detail.enabled === "boolean") {
      state.confirmReplaceOriginal = detail.enabled;
      localStorage.setItem("ms_confirm_replace_original", state.confirmReplaceOriginal ? "true" : "false");
    }
    if (typeof detail.sessionMuted === "boolean") {
      state.confirmReplaceOriginalSessionMuted = detail.sessionMuted;
    } else if (detail.enabled === true) {
      state.confirmReplaceOriginalSessionMuted = false;
    }
    updateSettingsView({
      confirmReplaceOriginal: state.confirmReplaceOriginal,
      confirmReplaceOriginalSessionMuted: state.confirmReplaceOriginalSessionMuted,
    });
  });
  onAppEvent("ms-settings-confirm-replace-larger", (detail) => {
    if (typeof detail.enabled === "boolean") {
      state.confirmReplaceLarger = detail.enabled;
      localStorage.setItem("ms_confirm_replace_larger", state.confirmReplaceLarger ? "true" : "false");
    }
    if (typeof detail.sessionMuted === "boolean") {
      state.confirmReplaceLargerSessionMuted = detail.sessionMuted;
    } else if (detail.enabled === true) {
      state.confirmReplaceLargerSessionMuted = false;
    }
    updateSettingsView({
      confirmReplaceLarger: state.confirmReplaceLarger,
      confirmReplaceLargerSessionMuted: state.confirmReplaceLargerSessionMuted,
    });
  });
  onAppEvent("ms-settings-replace-permanent-delete", ({ enabled }) => {
    state.replaceOriginalPermanentDelete = Boolean(enabled);
    localStorage.setItem("ms_replace_original_permanent_delete", state.replaceOriginalPermanentDelete ? "true" : "false");
    updateSettingsView({
      replaceOriginalPermanentDelete: state.replaceOriginalPermanentDelete,
    });
  });
  onAppEvent("ms-settings-quit-on-close-when-idle", ({ enabled }) => {
    state.quitOnCloseWhenIdle = Boolean(enabled);
    localStorage.setItem("ms_quit_on_close_when_idle", state.quitOnCloseWhenIdle ? "true" : "false");
    updateSettingsView({
      quitOnCloseWhenIdle: state.quitOnCloseWhenIdle,
    });
  });
  onAppEvent("ms-settings-interface-font", ({ font }) => {
    const key = interfaceFontKey(font);
    applyInterfaceFont(key);
    try {
      localStorage.setItem("ms_interface_font", key);
    } catch {
      showToast("Font changed for this session, but could not be saved.", "warn");
    }
  });
  onAppEvent("ms-settings-table-font-size", (detail) => {
    const raw = detail?.size;
    state.tableFontSize = Math.min(16, Math.max(9, Number(raw) || 11));
    localStorage.setItem("ms_table_font_size", String(state.tableFontSize));
    applyTableFontSize();
  });
  onAppEvent("ms-settings-check-updates", () => runUpdateCheck({ silent: false }));
  async function cancelUpdateWait() {
    if (state.updateProgress?.status !== "waiting_for_queue") return;
    try {
      await invoke("cancel_update_wait");
    } catch (e) {
      showToast(String(e), "warn");
    }
  }
  onAppEvent("ms-settings-cancel-update", () => { void cancelUpdateWait(); });

  onAppEvent("ms-settings-download-update", ({ autoInstall }) => {
    startAppUpdate(autoInstall);
  });
  onAppEvent("ms-settings-open-releases", () => {
    const url = state.updateCheck?.html_url || "https://github.com/linwe2012/media-shack/releases";
    void invoke("open_external_url", { url }).catch((error) => showToast(String(error), "err"));
  });
  onAppEvent("ms-settings-reveal-update", () => {
    if (state.updateDownloadedPath) void invoke("reveal_output", { path: state.updateDownloadedPath }).catch((error) => showToast(String(error), "err"));
  });
  onAppEvent("ms-settings-open-tools", () => emitAppEvent("ms-open-tools-modal"));
  onAppEvent("ms-settings-resource-download", async (detail) => {
    const id = detail?.id;
    if (!id || settingsRune.resourceDownloadingId !== null) return;
    updateSettingsView({
      resourceDownloadingId: id,
      resourceDownloadError: null,
      resourceDownloadMessage: null,
      resourceDownloadProgress: null,
    });
    try {
      const outcome = await invoke<ResourceDownloadOutcome>("download_resource", {
        resourceId: id,
        force: Boolean(detail?.force),
      });
      updateSettingsView(resourceReport(outcome, Boolean(detail?.force)));
      await refreshSettingsView();
      emitAppEvent("ms-tools-refreshed");
    } catch (err) {
      updateSettingsView({
        resourceDownloadingId: null,
        resourceDownloadProgress: null,
        resourceDownloadError: String(err),
      });
    }
  });
  onAppEvent("ms-settings-backup-catalog", async () => {
    try {
      const destination = await dialog.save({ defaultPath: "media_shack_backup.db" });
      if (!destination) return;
      await invoke("catalog_backup_database", { destPath: destination });
      showToast(`Catalog backed up to ${destination}`, "success");
    } catch (err) {
      showToast(`Catalog backup failed: ${String(err)}`, "warn");
    }
  });
  onAppEvent("ms-settings-faces-enabled", async ({ enabled }) => {
    try {
      await invoke("faces_set_enabled", { enabled });
      updateSettingsView({ facesEnabled: enabled });
      emitAppEvent("ms-faces-enabled-changed", { enabled });
    } catch (err) {
      updateSettingsView({ facesEnabled: !enabled });
      showToast(`Failed to update Face Grouping setting: ${String(err)}`, "warn");
    }
  });
  onAppEvent("ms-settings-toggle-llm", ({ enabled }) => {
    if (!savedLlm) return;
    settingsRune.llm.enabled = enabled;
    settingsRune.llmError = null;
    // Enabling from rest still opens the draft for an explicit Save. Turning
    // off, or reversing a pending toggle, never commits unrelated draft edits.
    if (requestedLlm || (!enabled && savedLlm.enabled)) {
      void saveLlm({ ...(requestedLlm ?? savedLlm), enabled });
    }
  });
  onAppEvent("ms-settings-save-llm", ({ config }) => {
    if (!settingsRune.llmSaving && savedLlm) void saveLlm(config);
  });
  let stopOcrReview = false;
  async function reviewOcr(ids: string[], approve: boolean, creator: boolean) {
    if (settingsRune.ocrReviewBusy || !ids.length) return;
    const requested = [...new Set(ids)];
    let saved = 0;
    let failure = "";
    stopOcrReview = false;
    ++reviewEpoch;
    updateSettingsView({
      ocrReviewBusy: true, ocrReviewProgress: `0 / ${requested.length}`,
      ocrReviewStoppable: requested.length > 100,
    });
    try {
      for (let start = 0; start < requested.length && !stopOcrReview; start += 100) {
        const detectionIds = requested.slice(start, start + 100);
        updateSettingsView({ ocrReviewStoppable: start + detectionIds.length < requested.length });
        const count = await invoke<number>("ocr_review_batch", {
          detectionIds, approve, tagPrefix: creator ? "creator" : null,
        });
        if (!Number.isInteger(count) || count < 0 || count > detectionIds.length) {
          throw Error("Unexpected OCR review receipt. Refresh to check the remaining items.");
        }
        saved += count;
        ++reviewEpoch;
        // A count can't identify which rows changed in a short receipt.
        // Never remove individual rows speculatively if refresh also fails.
        if (count === detectionIds.length) {
          const done = new Set(detectionIds);
          updateSettingsView({ ocr: settingsRune.ocr.filter(item => !done.has(item.id)) });
        }
        updateSettingsView({ ocrReviewProgress: `${saved} / ${requested.length}` });
      }
    } catch (err) {
      failure = String(err);
    }
    updateSettingsView({ ocrReviewStoppable: false });
    try {
      await refreshOcrReview();
    } catch {
      // The read has its own inline Retry and does not undo the committed write.
    } finally {
      updateSettingsView({ ocrReviewBusy: false, ocrReviewProgress: "" });
    }
    const outcome = `${approve ? "Approved" : "Rejected"} ${saved} of ${requested.length} ${creator ? "creator suggestions" : "OCR detections"}.`;
    if (failure || saved !== requested.length) {
      const reason = failure || (stopOcrReview ? "Stopped." : "Some detections are no longer eligible. Review the remaining items.");
      showToast(`${outcome} ${reason}`, "warn");
    } else if (requested.length > 1 || settingsRune.ocrReviewError) {
      showToast(outcome, "success");
    }
  }
  onAppEvent("ms-settings-ocr-approve-all", () => {
    const ids = settingsRune.ocr.filter(item => item.suggested_creator_tag).map(item => item.id);
    void reviewOcr(ids, true, true);
  });
  onAppEvent("ms-settings-ocr-stop", () => {
    if (!settingsRune.ocrReviewStoppable) return;
    stopOcrReview = true;
    updateSettingsView({ ocrReviewStoppable: false, ocrReviewProgress: "Stopping…" });
  });
  onAppEvent("ms-settings-ocr-refresh", async () => {
    if (settingsRune.ocrReviewBusy) return;
    updateSettingsView({ ocrReviewBusy: true });
    try {
      await refreshOcrReview();
    } catch {
      // Scoped error and Retry remain on the review card.
    } finally {
      updateSettingsView({ ocrReviewBusy: false });
    }
  });
  onAppEvent("ms-settings-add-alias", async (raw) => {
    if (settingsRune.aliasSaving) return;
    const alias = (raw?.alias ?? "").trim();
    const canonical = (raw?.canonical ?? "").trim();
    if (!alias || !canonical) {
      showToast("Enter both an OCR alias and a canonical creator name.", "warn");
      return;
    }
    updateSettingsView({ aliasSaving: true });
    try {
      await invoke("ocr_save_creator_alias", { alias, canonical });
      raw.saved();
      // Persisting an alias and reading the review list are separate results.
      // Give one receipt, never a second message contradicting the first.
      try {
        await refreshOcrReview();
        showToast(`Saved alias ${alias} → ${canonical}.`, "success");
      } catch (err) {
        showToast(`Saved alias ${alias} → ${canonical}. Could not refresh OCR review: ${err}`, "warn");
      }
    } catch (err) {
      showToast(`Failed to save alias: ${String(err)}`, "warn");
    } finally {
      updateSettingsView({ aliasSaving: false });
    }
  });
  onAppEvent("ms-settings-ocr-review", ({ id, approve }) => {
    const detection = settingsRune.ocr.find(item => item.id === id);
    if (detection) void reviewOcr([id], approve, approve && Boolean(detection.suggested_creator_tag));
  });
  onAppEvent("ms-settings-ocr-mode", async ({ mode }) => {
    try {
      const ocrEngine = await invoke<SettingsOcrEngineStatus>("ocr_set_engine_mode", { mode });
      updateSettingsView({ ocrEngine, ocrDownloadError: null });
      emitAppEvent("ms-ocr-engine-changed", { status: ocrEngine });
    } catch (err) {
      updateSettingsView({ ocrDownloadError: String(err) });
    }
  });
  onAppEvent("ms-settings-ocr-download", async () => {
    if (settingsRune.ocrDownloading) return;
    updateSettingsView({ ocrDownloading: true, ocrDownloadError: null, ocrDownloadProgress: null });
    emitAppEvent("ms-ocr-engine-changed", { downloading: true });
    try {
      const ocrEngine = await invoke<SettingsOcrEngineStatus>("ocr_download_models");
      updateSettingsView({ ocrEngine, ocrDownloading: false, ocrDownloadError: null, ocrDownloadProgress: null });
      emitAppEvent("ms-ocr-engine-changed", { status: ocrEngine, downloading: false });
    } catch (err) {
      updateSettingsView({ ocrDownloading: false, ocrDownloadError: String(err), ocrDownloadProgress: null });
      emitAppEvent("ms-ocr-engine-changed", { downloading: false, error: String(err) });
    }
  });
  onAppEvent("ms-settings-vision-mode", async ({ mode }) => {
    try {
      const visionEngine = await invoke<SettingsVisionEngineStatus>("vision_set_engine_mode", { mode });
      updateSettingsView({ visionEngine, visionDownloadError: null });
      emitAppEvent("ms-vision-engine-changed", { status: visionEngine });
    } catch (err) {
      updateSettingsView({ visionDownloadError: String(err) });
    }
  });
  onAppEvent("ms-settings-vision-download", async () => {
    if (settingsRune.visionDownloading) return;
    updateSettingsView({ visionDownloading: true, visionDownloadError: null, visionDownloadProgress: null });
    emitAppEvent("ms-vision-engine-changed", { downloading: true });
    try {
      const visionEngine = await invoke<SettingsVisionEngineStatus>("vision_download_model");
      updateSettingsView({ visionEngine, visionDownloading: false, visionDownloadError: null, visionDownloadProgress: null });
      emitAppEvent("ms-vision-engine-changed", { status: visionEngine, downloading: false });
    } catch (err) {
      updateSettingsView({ visionDownloading: false, visionDownloadError: String(err), visionDownloadProgress: null });
      emitAppEvent("ms-vision-engine-changed", { downloading: false, error: String(err) });
    }
  });
  onAppEvent("ms-settings-face-mode", async ({ mode }) => {
    try {
      const faceEngine = await invoke<SettingsFaceEngineStatus>("faces_set_engine_mode", { mode });
      updateSettingsView({ faceEngine, faceDownloadError: null });
      emitAppEvent("ms-face-engine-changed", { status: faceEngine });
    } catch (err) {
      updateSettingsView({ faceDownloadError: String(err) });
    }
  });
  onAppEvent("ms-settings-face-download", async (detail) => {
    if (settingsRune.faceDownloading) return;
    const profile = detail?.profile ?? settingsRune.faceEngine?.mode ?? null;
    updateSettingsView({ faceDownloading: true, faceDownloadError: null, faceDownloadProgress: null });
    emitAppEvent("ms-face-engine-changed", { downloading: true });
    try {
      const faceEngine = await invoke<SettingsFaceEngineStatus>("faces_download_models", { profile });
      updateSettingsView({ faceEngine, faceDownloading: false, faceDownloadError: null, faceDownloadProgress: null });
      emitAppEvent("ms-face-engine-changed", { status: faceEngine, downloading: false });
    } catch (err) {
      updateSettingsView({ faceDownloading: false, faceDownloadError: String(err), faceDownloadProgress: null });
      emitAppEvent("ms-face-engine-changed", { downloading: false, error: String(err) });
    }
  });
  onAppEvent("ms-settings-cache-refresh", () => {
    updateSettingsView({ cacheMessage: null });
    void refreshCacheOverview();
    void refreshTaskRows();
  });
  onAppEvent("ms-settings-cache-toggle", async ({ id, enabled, retry }) => {
    if (cacheLocked() || typeof enabled !== "boolean") return;
    const current = settingsRune.cacheOverview;
    if (!current) return;
    const encryption = id === "encrypt_image_caches";
    if (encryption) {
      if (!tasksView.loaded || tasksView.refreshError) return;
      const task = previewConversion();
      if (retry ? (!task || !previewInterrupted(task, enabled) || enabled !== current.preferences[id])
        : enabled === current.preferences[id]) return;
    }
    ++cacheRead;
    updateSettingsView({
      cacheBusyId: id, cacheMessage: null, cacheLoading: false,
      ...(encryption ? { encryptionError: null } : {}),
    });
    try {
      if (encryption) {
        const preferences = await invoke<SettingsCachePreferences>("cache_set_encryption", { encrypt: enabled });
        updateSettingsView({ cacheOverview: { ...current, preferences } });
        // The command confirms a preference, not the conversion. Keep both
        // entry points locked until a post-command task snapshot is current.
        await refreshTaskRows();
      } else {
        const preferences = { ...current.preferences, [id]: enabled };
        const cacheOverview = await invoke<SettingsCacheOverview>("cache_save_preferences", { preferences });
        updateSettingsView({ cacheOverview });
        if (id === "posters" && !enabled) void invoke("stop_tab_poster_warm").catch(() => {});
      }
    } catch (err) {
      updateSettingsView(encryption ? { encryptionError: String(err) } : { cacheMessage: String(err) });
      if (encryption) await refreshTaskRows();
    } finally {
      updateSettingsView({ cacheBusyId: null });
      // A very short task (or worker startup error after the preference
      // commit) may finish before the command reply.
      if (encryption && !cacheLocked()) void refreshCacheOverview();
    }
  });
  onAppEvent("ms-settings-cache-clear", async ({ id, label }) => {
    if (cacheLocked()) return;
    ++cacheRead;
    updateSettingsView({ cacheLoading: false, cacheBusyId: id, cacheMessage: null });
    try {
      const res = await invoke<{ freed_bytes: number; removed_items: number; overview: SettingsCacheOverview }>("cache_clear_category", { categoryId: id });
      const detail = res.freed_bytes > 0
        ? `${fmtBytes(res.freed_bytes)} (${res.removed_items} ${res.removed_items === 1 ? "item" : "items"})`
        : `${res.removed_items} ${res.removed_items === 1 ? "entry" : "entries"}`;
      updateSettingsView({
        cacheOverview: res.overview,
        cacheBusyId: null,
        cacheMessage: `Cleared ${label || id}: removed ${detail}.`,
      });
    } catch (err) {
      updateSettingsView({ cacheBusyId: null, cacheMessage: String(err) });
    }
  });
  onAppEvent("ms-settings-cache-clear-all", async () => {
    if (cacheLocked()) return;
    ++cacheRead;
    updateSettingsView({ cacheLoading: false, cacheBusyId: "all", cacheMessage: null });
    try {
      const res = await invoke<{ freed_bytes: number; removed_items: number; overview: SettingsCacheOverview }>("cache_clear_all");
      updateSettingsView({
        cacheOverview: res.overview,
        cacheBusyId: null,
        cacheMessage: `Cleared all caches: freed ${fmtBytes(res.freed_bytes)} (${res.removed_items} items).`,
      });
    } catch (err) {
      updateSettingsView({ cacheBusyId: null, cacheMessage: String(err) });
    }
  });

  // Listen to backend catalog/tasks/duplicates events
  event.listen<{ retired_file_keys?: string[]; retired_location_ids?: string[] }>("catalog_changed", ({ payload }) => {
    const retiredFiles = new Set(payload?.retired_file_keys ?? []);
    const retiredLocations = new Set(payload?.retired_location_ids ?? []);
    for (const [key, row] of state.selectedRows) {
      if (retiredLocations.has(key) || retiredFiles.has(row.file_key)) state.selectedRows.delete(key);
    }
    if (state.rangeAnchor && retiredLocations.has(state.rangeAnchor)) state.rangeAnchor = null;
    const activeRetired = (state.activeRowKey !== null && retiredLocations.has(state.activeRowKey))
      || (state.activeFileKey !== null && retiredFiles.has(state.activeFileKey));
    const detail = platformUi.inspector.detail?.entry;
    if (activeRetired) {
      state.activeRowKey = null;
      state.activeFileKey = null;
      inspectorLoadSeq += 1;
    }
    if (activeRetired || (detail && (retiredLocations.has(libraryRowKey(detail)) || retiredFiles.has(detail.file_key)))) {
      platformUi.inspector.detail = null;
      platformUi.inspector.error = null;
      platformUi.inspector.suggestions = [];
    }
    if (state.currentView !== "transcode") return;
    if (state.activeOrgTool === "library") void refreshLibrary();
    if (state.activeOrgTool === "catalog_dups") void refreshDuplicates();
  });
  event.listen("duplicates_changed", () => { if (state.currentView === "transcode" && state.activeOrgTool === "catalog_dups") refreshDuplicates(); });
  event.listen<DuplicateProgress>("catalog_dup_progress", (e) => receiveDuplicateProgress(e.payload));
  // Progress notifications invalidate a snapshot; a delayed event cannot
  // directly overwrite the active task or its message.
  for (const name of ["cache_migration", "task_updated", "tasks_updated", "tasks_changed"]) {
    event.listen(name, () => { void refreshTaskRows(); });
  }
  event.listen<{ task_id?: string; task_type?: string; state?: string; message?: string; failed?: number }>("background_task_finished", async ({ payload }) => {
    const label = ({
      integrity_verification: "Integrity verification",
      ocr_watermark_analysis: "OCR & watermark analysis",
      semantic_embedding_index: "Semantic indexing",
    } as Record<string, string>)[payload.task_type || ""];
    if (!label || !["completed", "failed", "partial"].includes(payload.state || "")) return;
    const warning = payload.state !== "completed" || (payload.failed ?? 0) > 0;
    // Keep off-page outcomes and all warnings. A visible *completed* task
    // with the same result already communicates an ordinary success.
    if (!warning && payload.task_id && payload.message) {
      await refreshTaskRows();
      await tick();
      const result = document.querySelector(`[data-task-row="${CSS.escape(payload.task_id)}"][data-task-state="completed"] [data-task-result]`);
      if (result?.textContent?.trim() === payload.message) {
        const box = result.getBoundingClientRect();
        if (result.contains(document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2))) return;
      }
    }
    const message = payload.message ? `${label}: ${payload.message}` : `${label} ${payload.state}.`;
    showToast(message, warning ? "warn" : "success");
  });
  event.listen<SettingsUpdateProgress>("update_download_progress", (e) => {
    state.updateProgress = e.payload;
    syncUpdatePill();
    if (state.currentView === "settings") refreshSettingsCardUpdatesOnly();
  });

  // Boot into Resource Tabs Workspace while hydrating footer catalog stats
  switchView("transcode");
  invoke<{ library?: Record<string, unknown> }>("get_ui_filters")
    .then((saved) => {
      if (saved && saved.library && typeof saved.library === "object") {
        state.filter = Object.assign({}, state.filter, saved.library);
      }
      syncLibraryFilterDomFromState();
      if (state.currentView === "transcode" && state.activeOrgTool === "library") refreshLibrary();
    })
    .catch(() => { syncLibraryFilterDomFromState(); });
  // Don't probe optional AI runtimes, host tool paths or updates at startup
  // in a synthetic window. Core settings already belong to its private DB.
  if (window.__MEDIA_SHACK_UI_TEST__) return;
  invoke("faces_get_enabled")
    .then((en) => {
      const enabled = Boolean(en);
      updateSettingsView({ facesEnabled: enabled });
      emitAppEvent("ms-faces-enabled-changed", { enabled });
    })
    .catch(() => {});
  invoke<SettingsOcrEngineStatus>("ocr_get_engine_status")
    .then((ocrEngine) => {
      updateSettingsView({ ocrEngine });
      emitAppEvent("ms-ocr-engine-changed", { status: ocrEngine });
    })
    .catch(() => {});
  invoke<SettingsVisionEngineStatus>("vision_get_engine_status")
    .then((visionEngine) => {
      updateSettingsView({ visionEngine });
      emitAppEvent("ms-vision-engine-changed", { status: visionEngine });
    })
    .catch(() => {});
  invoke<SettingsFaceEngineStatus>("faces_get_engine_status")
    .then((faceEngine) => {
      updateSettingsView({ faceEngine });
      emitAppEvent("ms-face-engine-changed", { status: faceEngine });
    })
    .catch(() => {});
  invoke<{ exiftool_path: string | null; par2_path: string | null }>("metadata_check_tools")
    .then((tools) => updateSettingsView({ tools }))
    .catch(() => {});
  void refreshLlm();
  void refreshRecovery();
  invoke<ResourceCatalogStatus>("get_resource_catalog")
    .then((resourceCatalog) => updateSettingsView({ resourceCatalog }))
    .catch(() => {});
  if (state.autoUpdateCheck) {
    setTimeout(() => runUpdateCheck({ silent: true }), 2500);
  }

}
