import { mount, type Component } from 'svelte';
import { showToast } from './chrome/chrome.svelte';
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
import {
  settingsView as settingsRune,
  updateSettingsView,
  type FaceEngineMode,
  type OcrEngineMode,
  type ResourceCatalogStatus,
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
import { duplicateView, setDuplicateFrame, setDuplicateGroups, setDuplicateLoadError, clearDuplicateFrames } from './duplicate-view.svelte';
import { setIntegrityHistory, setRepairDiagnosis, setRepairResult, type IntegrityHistory as IntegrityHistoryRecord, type RepairDiagnosis, type RepairResult as RepairResultData } from './repair-view.svelte';
import { setTasksView, type CacheStats, type ResourceBudgets, type TaskRecord } from './tasks-view.svelte';

type AccentName = 'neutral' | 'amber' | 'sage' | 'custom';
interface WindowMaterialInfo {
  platform: string;
  macos_major: number | null;
  supports_blur: boolean;
  supports_liquid_glass: boolean;
  supports_mica: boolean;
}

type CatalogEntry = LibraryItem & { asset_id: string; file_key: string; tags: Array<LibraryItem['tags'][number]> };
interface AssetDetail { entry: CatalogEntry; relationships: Array<{ relationship_type: string }>; ocr_snippets: string[]; }
interface IntegrityCheck { status: string; details: string | null; }
interface MetadataSyncReport { target: string; status: string; message: string; }
interface BlackFrozenReport { sampled_frames: number; black_ratio: number; frozen_intervals: Array<[number, number]>; }
interface TrashPreviewItem { filename: string; parent_dir: string; size_bytes: number; eligible: boolean; reason: string | null; }
interface TrashPreviewPlan { items: TrashPreviewItem[]; trash_supported: boolean; trash_support_error: string | null; eligible_count: number; total_bytes: number; blocked_count: number; plan_id: string; }
interface TrashResult { outcomes: Array<{ moved: boolean; filename: string; error: string | null }>; moved_count: number; failed_count: number; }
interface FileOperationPreview { plan_id: string | null; items: Array<{ old_path: string; new_path: string; op_kind: string; validation_error: string | null; cross_volume: boolean }>; valid_count: number; error_count: number; collision_count: number; }
interface LlmProposal { summary: string; suggested_tags: Array<[string, string[]]>; rename_preview: FileOperationPreview | null; move_preview: FileOperationPreview | null; }
interface OrganizationExecuteResult { errors: string[]; succeeded: number; failed: number; }
interface OrganizationHistory { id: string; created_at: number; summary: string; entries: unknown[]; state: string; }
interface CacheBudgetStats extends CacheStats {}

export function startPlatform() {
  const { core, event, dialog } = window.__TAURI__;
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

  window.addEventListener('ms-library-sort', (event) => {
    const column = (event as CustomEvent<{ column: LibraryColumn }>).detail.column;
    const sortMap: Partial<Record<LibraryColumn, string>> = { size: 'size', duration: 'duration', resolution: 'resolution', codec: 'codec', bitrate: 'bitrate', filename: 'filename' };
    const sortBy = sortMap[column];
    if (!sortBy) return;
    if (state.filter.sort_by === sortBy) state.filter.sort_dir = state.filter.sort_dir === 'asc' ? 'desc' : 'asc';
    else { state.filter.sort_by = sortBy; state.filter.sort_dir = 'asc'; }
    refreshLibrary();
  });
  window.addEventListener('ms-library-select', (event) => {
    const detail = (event as CustomEvent<{ item: LibraryItem; index: number; shiftKey: boolean; ctrlKey: boolean; metaKey: boolean; checkbox: boolean }>).detail;
    handleRowSelect(detail.item, detail.index, state.semanticResults ? libraryViewItems() : state.catalogPage.items, {
      shiftKey: detail.shiftKey, ctrlKey: detail.ctrlKey, metaKey: detail.metaKey, target: { type: detail.checkbox ? 'checkbox' : 'row' },
    });
  });
  window.addEventListener('ms-library-context', (event) => {
    const detail = (event as CustomEvent<{ item: LibraryItem; x: number; y: number }>).detail;
    if (!state.selectedFileKeys.has(detail.item.file_key)) {
      state.selectedFileKeys.clear(); state.selectedFileKeys.add(detail.item.file_key); state.activeFileKey = detail.item.file_key;
      renderLibraryItems(); updateSelectionPill();
    }
    openLibraryContextMenu(detail.x, detail.y, detail.item);
  });
  window.addEventListener('ms-library-select-all', (event) => {
    const selected = (event as CustomEvent<{ selected: boolean }>).detail.selected;
    const items = libraryViewItems();
    items.forEach((item) => selected ? state.selectedFileKeys.add(item.file_key) : state.selectedFileKeys.delete(item.file_key));
    renderLibraryItems(); updateSelectionPill();
  });
  window.addEventListener('ms-face-group-select', (event) => {
    state.selectedFaceGroupId = (event as CustomEvent<{ id: string }>).detail.id;
    refreshPeopleView();
  });
  window.addEventListener('ms-face-label', (event) => {
    const { id, label } = (event as CustomEvent<{ id: string; label: string }>).detail;
    void invoke('faces_label_group', { groupId: id, label }).then(refreshPeopleView);
  });
  window.addEventListener('ms-face-merge', (event) => {
    const { id } = (event as CustomEvent<{ id: string }>).detail;
    const target = prompt('Target group ID to merge into:', state.faceGroups.find((group) => group.id !== id)?.id || '');
    if (target) void invoke('faces_merge_groups', { sourceGroupId: id, targetGroupId: target }).then(refreshPeopleView);
  });
  window.addEventListener('ms-face-split', (event) => {
    const { id } = (event as CustomEvent<{ id: string }>).detail;
    void invoke('faces_split_observation', { observationId: id }).then(refreshPeopleView);
  });
  window.addEventListener('ms-face-exclude', (event) => {
    const { id } = (event as CustomEvent<{ id: string }>).detail;
    void invoke('faces_exclude_observation', { observationId: id }).then(refreshPeopleView);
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
    selectedFileKeys: new Set<string>(),
    activeFileKey: null as string | null,
    lastClickedIndex: -1,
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
    dupScanProgress: null as { state?: string; phase?: string; done?: number; total?: number; pct?: number; current_file?: string; label?: string } | null,
    autoUpdateCheck: localStorage.getItem("ms_auto_update_check") !== "false",
    showStatusBar: localStorage.getItem("ms_show_status_bar") !== "false",
    showInlinePreview: localStorage.getItem("ms_show_inline_preview") !== "false",
    previewMuted: localStorage.getItem("ms_preview_muted") === "true",
    confirmReplaceLarger: localStorage.getItem("ms_confirm_replace_larger") !== "false",
    confirmReplaceLargerSessionMuted: false,
    tableFontSize: Math.min(16, Math.max(9, Number(localStorage.getItem("ms_table_font_size")) || 11)),
  };

  function esc(s) {
    if (s === null || s === undefined) return "";
    return String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
  }

  function fmtBytes(bytes) {
    if (bytes === null || bytes === undefined) return "—";
    if (bytes === 0) return "0 B";
    const u = ["B", "KiB", "MiB", "GiB", "TiB"];
    let v = bytes;
    let i = 0;
    while (v >= 1024 && i < u.length - 1) { v /= 1024; i++; }
    return `${v.toFixed(i === 0 ? 0 : v >= 100 ? 1 : 2)} ${u[i]}`;
  }

  function fmtDur(secs) {
    if (!secs || !isFinite(secs)) return "—";
    const s = Math.floor(secs);
    const h = Math.floor(s / 3600);
    const m = Math.floor((s % 3600) / 60);
    const r = s % 60;
    return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${String(r).padStart(2, "0")}` : `${m}:${String(r).padStart(2, "0")}`;
  }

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
    updateSettingsView({ accent: currentAccent, customHex: currentCustomHex });
  }
  applyAccent(currentAccent);

  // Theme management (auto / dark / light / high-contrast)
  function syncAppIconTheme() {
    const effectiveTheme = isEffectiveDark() ? "dark" : "light";
    void invoke("set_app_icon_theme", { theme: effectiveTheme }).catch(() => {});
  }

  function applyTableFontSize() {
    const size = Math.min(16, Math.max(9, Math.round(state.tableFontSize || 11)));
    state.tableFontSize = size;
    document.documentElement.style.setProperty("--table-font-size", `${size}px`);
    document.documentElement.style.setProperty("--table-sub-font-size", `${Math.max(9, size - 1)}px`);
    updateSettingsView({ tableFontSize: size });
  }

  function applyStatusBarVisibility() {
    if (state.showStatusBar) {
      document.documentElement.removeAttribute("data-status-bar");
    } else {
      document.documentElement.setAttribute("data-status-bar", "hidden");
    }
    updateSettingsView({ showStatusBar: state.showStatusBar });
  }

  function applyTheme() {
    if (state.theme === "dark" || state.theme === "light" || state.theme === "high-contrast") {
      document.documentElement.setAttribute("data-theme", state.theme);
    } else {
      document.documentElement.removeAttribute("data-theme");
    }
    updateSettingsView({ theme: state.theme as ThemeMode, autoUpdateCheck: state.autoUpdateCheck, showStatusBar: state.showStatusBar, showInlinePreview: state.showInlinePreview, previewMuted: state.previewMuted, confirmReplaceLarger: state.confirmReplaceLarger, tableFontSize: state.tableFontSize });
    if (currentAccent === "custom") applyCustomAccentVars(currentCustomHex);
    syncAppIconTheme();
  }
  applyTheme();
  applyStatusBarVisibility();
  applyTableFontSize();
  if (window.matchMedia) {
    window.matchMedia("(prefers-color-scheme: dark)").addEventListener("change", () => {
      if (currentAccent === "custom") applyCustomAccentVars(currentCustomHex);
      if (state.theme === "auto") syncAppIconTheme();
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
      startAppUpdate(true);
    });
  }

  function switchView(view) {
    const next = view === "settings" ? "settings" : "transcode";
    state.currentView = next;
    document.querySelectorAll<HTMLElement>(".nav-view").forEach((el) => {
      el.classList.toggle("hidden", el.id !== `view-${next}`);
    });
    window.dispatchEvent(new CustomEvent("ms-view-changed", { detail: { view: next } }));
    if (next === "settings") {
      refreshSettingsView();
      if (!state.updateDownloading) {
        runUpdateCheck({ silent: false });
      }
    }
  }

  window.addEventListener("ms-request-switch-view", (e) => {
    if (e.detail?.view) switchView(e.detail.view);
  });

  window.addEventListener("ms-org-tool-activated", (e) => {
    const tool = e.detail?.tool;
    state.activeOrgTool = tool || null;
    if (tool === "library") refreshLibrary();
    if (tool === "catalog_dups") refreshDuplicates();
    if (tool === "batch") renderOrganizeView();
    if (tool === "catalog_people") refreshPeopleView();
    if (tool === "integrity") refreshRepairView();
    if (tool === "tasks") refreshTasksView();
  });
  window.addEventListener("ms-org-tool-deactivated", () => {
    state.activeOrgTool = null;
  });

  function openOrganizeSubtab(subtab) {
    window.dispatchEvent(new CustomEvent("ms-open-organize-subtab", { detail: { subtab } }));
  }

  function updateSelectionPill() {
    const cnt = state.selectedFileKeys.size;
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
        window.dispatchEvent(new CustomEvent("ms-faces-enabled-changed", { detail: { enabled: nextFaces } }));
      }

      void stats;

      if (input("chk-lib-semantic").checked && state.filter.search_text.trim()) {
        state.semanticResults = await invoke<SemanticHit[]>("semantic_search", {
          query: state.filter.search_text.trim(),
          filter: state.filter,
          limit: 100,
        });
      } else {
        state.semanticResults = null;
        state.catalogPage = await invoke<CatalogPage>("catalog_query", { filter: state.filter });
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
    const volList = $("lib-volumes-list");
    volList.innerHTML = "";
    for (const v of state.volumes) {
      const row = document.createElement("div");
      row.className = "sb-item";
      row.innerHTML = `<span><span class="dot ${v.is_online ? "ok" : "err"}" style="display:inline-block;margin-right:5px"></span>${esc(v.mount_point)}</span><span class="muted">${v.is_online ? fmtBytes(v.free_bytes) : "Offline"}</span>`;
      volList.appendChild(row);
    }

    const rootList = $("lib-roots-list");
    rootList.innerHTML = "";
    const allBtn = document.createElement("button");
    allBtn.type = "button";
    allBtn.className = "sb-item" + (!state.filter.root_id && !state.activeCollectionId ? " active" : "");
    allBtn.textContent = "All Indexed Media";
    allBtn.onclick = () => {
      state.filter.root_id = null;
      state.activeCollectionId = null;
      state.filter.offset = 0;
      refreshLibrary();
    };
    rootList.appendChild(allBtn);

    for (const r of state.roots) {
      const wrap = document.createElement("div");
      wrap.className = "sb-item" + (state.filter.root_id === r.id ? " active" : "");
      const lbl = document.createElement("span");
      lbl.textContent = r.label || r.path;
      lbl.title = r.path;
      lbl.style.flex = "1";
      lbl.style.overflow = "hidden";
      lbl.style.textOverflow = "ellipsis";
      lbl.onclick = () => {
        state.filter.root_id = r.id;
        state.activeCollectionId = null;
        state.filter.offset = 0;
        refreshLibrary();
      };
      const scanBtn = document.createElement("button");
      scanBtn.type = "button";
      scanBtn.className = "btn btn-ghost btn-sm";
      scanBtn.textContent = "↻";
      scanBtn.title = "Rescan root";
      scanBtn.onclick = async (e) => {
        e.stopPropagation();
        await invoke("catalog_scan_root", { rootId: r.id, targetLevel: 1 });
        refreshTasksView();
      };
      wrap.appendChild(lbl);
      wrap.appendChild(scanBtn);
      rootList.appendChild(wrap);
    }

    const colList = $("lib-collections-list");
    colList.innerHTML = "";
    for (const c of state.collections) {
      const row = document.createElement("div");
      row.className = "sb-item" + (state.activeCollectionId === c.id ? " active" : "");
      const lbl = document.createElement("span");
      lbl.textContent = c.name;
      lbl.style.flex = "1";
      lbl.onclick = () => {
        state.activeCollectionId = c.id;
        state.filter = { ...state.filter, ...c.filter, offset: 0 };
        localStorage.setItem("ms_lib_filter", JSON.stringify(state.filter));
        refreshLibrary();
      };
      row.appendChild(lbl);
      if (!c.is_builtin) {
        const del = document.createElement("button");
        del.type = "button";
        del.className = "btn btn-ghost btn-sm";
        del.textContent = "×";
        del.title = "Delete collection";
        del.onclick = async (ev) => {
          ev.stopPropagation();
          await invoke("collections_delete", { id: c.id });
          if (state.activeCollectionId === c.id) state.activeCollectionId = null;
          refreshLibrary();
        };
        row.appendChild(del);
      }
      colList.appendChild(row);
    }

    const tagList = $("lib-tags-list");
    tagList.innerHTML = "";
    for (const t of state.tags.slice(0, 40)) {
      const active = state.filter.include_tags.includes(t.name);
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "sb-item" + (active ? " active" : "");
      btn.innerHTML = `<span>${esc(t.name)}</span><span class="muted">${t.usage_count}</span>`;
      btn.onclick = () => {
        if (active) {
          state.filter.include_tags = state.filter.include_tags.filter((x) => x !== t.name);
        } else {
          state.filter.include_tags = [...state.filter.include_tags, t.name];
        }
        state.filter.offset = 0;
        refreshLibrary();
      };
      tagList.appendChild(btn);
    }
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
      selectedFileKeys: [...state.selectedFileKeys],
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

  function handleRowSelect(item, idx, items, ev) {
    if (ev.shiftKey && state.lastClickedIndex >= 0) {
      const lo = Math.min(state.lastClickedIndex, idx);
      const hi = Math.max(state.lastClickedIndex, idx);
      for (let i = lo; i <= hi; i++) state.selectedFileKeys.add(items[i].file_key);
    } else if (ev.ctrlKey || ev.metaKey || ev.target.type === "checkbox") {
      if (state.selectedFileKeys.has(item.file_key)) state.selectedFileKeys.delete(item.file_key);
      else state.selectedFileKeys.add(item.file_key);
    } else {
      state.selectedFileKeys.clear();
      state.selectedFileKeys.add(item.file_key);
    }
    state.lastClickedIndex = idx;
    state.activeFileKey = item.file_key;
    updateSelectionPill();
    renderLibraryItems();
    loadInspector(item.file_key);
  }

  async function loadInspector(fileKey) {
    const box = $("lib-inspector-content");
    try {
      const detail = await invoke<AssetDetail>("catalog_get_asset_detail", { fileKey });
      const e = detail.entry;
      const turl = thumbUrlFromAbs(e.thumbnail_path);
      const tagChips = (e.tags || [])
        .map((t) => `<span class="tag-chip ${t.source === "ai_suggested" ? "ai" : ""}">${esc(t.name)}<button data-rm-tag="${esc(t.id)}" title="Remove tag">×</button></span>`)
        .join("");
      const relHtml = detail.relationships.length
        ? detail.relationships.map((r) => `<div class="muted">${esc(r.relationship_type)}</div>`).join("")
        : `<span class="muted">None</span>`;
      const ocrHtml = detail.ocr_snippets.length
        ? detail.ocr_snippets.map((o) => `<span class="tag-chip">${esc(o)}</span>`).join("")
        : `<span class="muted">No OCR text extracted</span>`;

      box.innerHTML = `
        <div class="side-section">
          ${turl ? `<img src="${turl}" style="width:100%;max-height:160px;object-fit:contain;border-radius:6px;background:#000;margin-bottom:8px" />` : ""}
          <h3 style="word-break:break-all">${esc(e.filename)}</h3>
          <div class="mono muted" style="word-break:break-all;margin-bottom:6px">${esc(e.path)}</div>
          <div class="inline-row">
            <button id="insp-reveal" class="btn btn-ghost btn-sm" type="button">Reveal</button>
            <button id="insp-open" class="btn btn-ghost btn-sm" type="button">Play</button>
            <button id="insp-verify" class="btn btn-ghost btn-sm" type="button">Verify</button>
            <button id="insp-repair" class="btn btn-ghost btn-sm" type="button">Repair</button>
          </div>
        </div>
        <div class="side-section">
          <h3>Metadata</h3>
          <div class="field"><label>Title</label><input id="insp-title" type="text" value="${esc(e.title || "")}" /></div>
          <div class="field"><label>Creator</label><input id="insp-creator" type="text" value="${esc(e.creator || "")}" /></div>
          <div class="field"><label>Date</label><input id="insp-date" type="text" value="${esc(e.recorded_at || "")}" placeholder="YYYY-MM-DD" /></div>
          <button id="insp-save-meta" class="btn btn-secondary btn-sm" type="button" style="margin-top:6px">Save Metadata</button>
        </div>
        <div class="side-section">
          <h3>Tags</h3>
          <div id="insp-tags-wrap">${tagChips || '<span class="muted">No tags</span>'}</div>
          <div id="insp-suggested-tags-wrap" style="margin-top:6px"></div>
          <div class="inline-row" style="margin-top:6px">
            <input id="insp-add-tag" type="text" list="dl-tag-suggest" placeholder="creator:Name or tag…" style="flex:1;padding:4px 6px" />
            <datalist id="dl-tag-suggest"></datalist>
            <button id="insp-btn-add-tag" class="btn btn-primary btn-sm" type="button">Add</button>
          </div>
        </div>
        <div class="side-section">
          <h3>Technical &amp; Integrity</h3>
          <div>Type: <strong>${esc(e.media_type)}</strong> · ${e.width ? `${e.width}×${e.height}` : "—"} · ${esc(e.video_codec || "—")}</div>
          <div>Size: ${fmtBytes(e.size_bytes)} · Dur: ${fmtDur(e.duration_secs)} · VR: ${esc(e.vr_projection || "No")}</div>
          <div>Integrity: <strong>${esc(e.integrity_status)}</strong></div>
          <div class="mono muted" style="font-size:10px;word-break:break-all">BLAKE3: ${esc(e.blake3_hash || "not hashed")}</div>
        </div>
        <div class="side-section">
          <h3>Relationships &amp; OCR</h3>
          ${relHtml}
          <div style="margin-top:6px">${ocrHtml}</div>
        </div>
        <div class="side-section">
          <h3>Interoperability</h3>
          <div class="inline-row" style="flex-wrap:wrap;gap:4px">
            <select id="insp-sync-policy" class="compact-sel">
              <option value="merge">Policy: Merge</option>
              <option value="manual">Policy: Manual Conflict</option>
              <option value="prefer_db">Policy: Prefer DB</option>
              <option value="prefer_external">Policy: Prefer External</option>
            </select>
            <button id="insp-sync-os" class="btn btn-ghost btn-sm" type="button">Push OS Tags</button>
            <button id="insp-pull-os" class="btn btn-ghost btn-sm" type="button">Pull OS Tags</button>
            <button id="insp-write-emb" class="btn btn-ghost btn-sm" type="button">Write Embedded</button>
            <button id="insp-exp-sidecar" class="btn btn-ghost btn-sm" type="button">Export Sidecars</button>
            <button id="insp-imp-sidecar" class="btn btn-ghost btn-sm" type="button">Import Sidecar</button>
          </div>
        </div>`;

      const dl = $("dl-tag-suggest");
      state.tags.forEach((t) => {
        const opt = document.createElement("option");
        opt.value = t.name;
        dl.appendChild(opt);
      });

      $("insp-reveal").onclick = () => invoke("reveal_output", { path: e.path });
      $("insp-open").onclick = () => invoke("open_output_player", { path: e.path });
      $("insp-verify").onclick = async () => {
        const res = await invoke<IntegrityCheck[]>("integrity_verify_files", { fileKeys: [e.file_key], fullDecode: false });
        alert(res[0] ? `${res[0].status}: ${res[0].details}` : "Checked");
        refreshLibrary();
        loadInspector(e.file_key);
      };
      $("insp-repair").onclick = () => {
        control("inp-rep-damaged").value = e.path;
        openOrganizeSubtab("integrity");
      };
      $("insp-save-meta").onclick = async () => {
        await invoke("catalog_update_asset_metadata", {
          assetId: e.asset_id,
          title: control("insp-title").value || null,
          description: null,
          creator: control("insp-creator").value || null,
          recordedAt: control("insp-date").value || null,
        });
        refreshLibrary();
      };
      $("insp-btn-add-tag").onclick = async () => {
        const val = control("insp-add-tag").value.trim();
        if (!val) return;
        await invoke("tags_assign_bulk", {
          assetIds: [e.asset_id],
          tagNames: val.split(",").map((s) => s.trim()).filter(Boolean),
          source: "manual",
          confidence: 1.0,
        });
        refreshLibrary();
        loadInspector(e.file_key);
      };
      box.querySelectorAll<HTMLElement>("[data-rm-tag]").forEach((btn) => {
        btn.onclick = async () => {
          await invoke("tags_remove_bulk", {
            assetIds: [e.asset_id],
            tagIds: [btn.dataset.rmTag],
            markRejected: true,
          });
          refreshLibrary();
          loadInspector(e.file_key);
        };
      });

      void invoke<TagSuggestionRecord[]>("tags_suggest_for_files", {
        fileKeys: [e.file_key],
        autoIndexVisual: false,
        limitPerFile: 5,
      })
        .then((suggestions) => {
          const wrap = $("insp-suggested-tags-wrap");
          if (!wrap || !suggestions || suggestions.length === 0) return;
          wrap.innerHTML = `<div class="muted" style="font-size:11px;margin-bottom:4px;">Suggested (from your tags):</div>` +
            suggestions
              .map((s) => `<span class="tag-chip ai" title="${esc(s.reason)} (${Math.round(s.score * 100)}%)"><button type="button" data-accept-sug="${esc(s.tag_name)}" title="Accept tag">+ ${esc(s.tag_name)}</button><button type="button" data-dismiss-sug="${esc(s.tag_name)}" title="Dismiss suggestion">×</button></span>`)
              .join("");
          wrap.querySelectorAll<HTMLElement>("[data-accept-sug]").forEach((btn) => {
            btn.onclick = async () => {
              const tagName = btn.dataset.acceptSug;
              if (!tagName) return;
              await invoke("tags_assign_bulk", {
                assetIds: [e.asset_id],
                tagNames: [tagName],
                source: "manual",
                confidence: 1.0,
              });
              refreshLibrary();
              loadInspector(e.file_key);
            };
          });
          wrap.querySelectorAll<HTMLElement>("[data-dismiss-sug]").forEach((btn) => {
            btn.onclick = async () => {
              const tagName = btn.dataset.dismissSug;
              if (!tagName) return;
              await invoke("tags_dismiss_suggestion", { assetId: e.asset_id, tagName });
              loadInspector(e.file_key);
            };
          });
        })
        .catch(() => {});
      $("insp-sync-os").onclick = async () => {
        const rep = await invoke<MetadataSyncReport>("metadata_sync_os_tags", { fileKey: e.file_key, direction: "push", policy: control("insp-sync-policy").value });
        alert(`${rep.target}: ${rep.status} — ${rep.message}`);
      };
      $("insp-pull-os").onclick = async () => {
        const rep = await invoke<MetadataSyncReport>("metadata_sync_os_tags", { fileKey: e.file_key, direction: "pull", policy: control("insp-sync-policy").value });
        alert(`${rep.target}: ${rep.status} — ${rep.message}`);
        refreshLibrary();
        loadInspector(e.file_key);
      };
      $("insp-write-emb").onclick = async () => {
        try {
          const msg = await invoke<string>("metadata_write_embedded", {
            fileKey: e.file_key,
            tags: (e.tags || []).map((t) => t.name),
            title: e.title,
            creator: e.creator,
          });
          alert(msg);
          refreshLibrary();
        } catch (err) { alert(err); }
      };
      $("insp-exp-sidecar").onclick = async () => {
        const files = await invoke<string[]>("metadata_export_sidecars", { fileKey: e.file_key, writeJson: true, writeXmp: true });
        alert(`Exported:\n${files.join("\n")}`);
      };
      $("insp-imp-sidecar").onclick = async () => {
        const rep = await invoke<MetadataSyncReport>("metadata_import_sidecar", { fileKey: e.file_key, policy: control("insp-sync-policy").value });
        alert(`${rep.status}: ${rep.message}`);
        refreshLibrary();
        loadInspector(e.file_key);
      };
    } catch (err) {
      box.innerHTML = `<p class="muted">${esc(err)}</p>`;
    }
  }

  function openLibraryContextMenu(x, y, item) {
    const menu = $("ctx-menu");
    const keys = Array.from(state.selectedFileKeys);
    const items = [
      { label: `Assign Tags (${keys.length})…`, fn: () => promptBulkTag() },
      { label: "Verify Integrity (BLAKE3 + Probe)", fn: () => invoke<IntegrityCheck[]>("integrity_verify_files", { fileKeys: keys, fullDecode: false }).then(() => refreshLibrary()) },
      { label: "Analyze OCR & Watermarks", fn: () => invoke("ocr_analyze_files", { fileKeys: keys }).then(() => refreshLibrary()) },
      { label: "Index Semantic Search", fn: () => invoke("semantic_index_files", { fileKeys: keys }).then((n) => alert(`Indexed ${n} frame vectors.`)) },
      { label: "Detect Black / Frozen Frames", fn: () => invoke<BlackFrozenReport>("analyze_black_frozen", { fileKey: item.file_key }).then((r) => alert(`Sampled ${r.sampled_frames} frames · Black ratio ${(r.black_ratio * 100).toFixed(0)}% · Frozen segments: ${r.frozen_intervals.length}`)) },
      { label: "Send to Organize", fn: () => openOrganizeSubtab("batch") },
      { label: "Send to Transcode Queue", fn: () => sendSelectionToTranscode() },
      { label: "Send to Repair", fn: () => { control("inp-rep-damaged").value = item.path; openOrganizeSubtab("integrity"); } },
      { label: "Reveal in File Manager", fn: () => invoke("reveal_output", { path: item.path }) },
    ];
    menu.innerHTML = "";
    items.forEach((it) => {
      const b = document.createElement("button");
      b.type = "button";
      b.className = "ctx-item";
      b.textContent = it.label;
      b.onclick = () => { menu.classList.add("hidden"); it.fn(); };
      menu.appendChild(b);
    });
    menu.style.left = `${Math.min(x, window.innerWidth - 210)}px`;
    menu.style.top = `${Math.min(y, window.innerHeight - 280)}px`;
    menu.classList.remove("hidden");
  }
  document.addEventListener("click", () => $("ctx-menu").classList.add("hidden"));

  async function promptBulkTag() {
    const keys = Array.from(state.selectedFileKeys);
    if (!keys.length) return alert("Select one or more items in the Library first.");
    const entryMap = new Map(state.catalogPage.items.map((e) => [e.file_key, e]));
    const assetIds = keys.map((k) => entryMap.get(k)?.asset_id).filter(Boolean);
    const raw = prompt(`Assign comma-separated tags to ${assetIds.length} items:`, "status:Archived");
    if (!raw) return;
    await invoke("tags_assign_bulk", {
      assetIds,
      tagNames: raw.split(",").map((s) => s.trim()).filter(Boolean),
      source: "manual",
      confidence: 1.0,
    });
    refreshLibrary();
  }

  async function sendSelectionToTranscode() {
    const keys = Array.from(state.selectedFileKeys);
    if (!keys.length) return alert("Select video items in the Library first.");
    const snap = await invoke<AppSnapshot>("get_snapshot");
    const qid = snap.active_queue_id || snap.queues[0]?.id;
    if (!qid) return;
    const n = await invoke("transcode_enqueue_from_catalog", { queueId: qid, fileKeys: keys });
    alert(`Added ${n} video(s) to Transcode list.`);
    window.dispatchEvent(new CustomEvent("ms-open-tab-encode"));
  }

  // Library Toolbar Listeners
  $("btn-lib-add-folder").onclick = async () => {
    const res = await dialog.open({ directory: true, multiple: true });
    if (!res) return;
    const dirs = Array.isArray(res) ? res : [res];
    for (const d of dirs) {
      const root = await invoke<LibraryRoot>("catalog_add_root", { path: d, recursive: true, autoAnalysisLevel: 1 });
      await invoke("catalog_scan_root", { rootId: root.id, targetLevel: 1 });
    }
    refreshLibrary();
  };
  $("btn-lib-add-file").onclick = async () => {
    const res = await dialog.open({ multiple: true });
    if (!res) return;
    const files = Array.isArray(res) ? res : [res];
    for (const f of files) {
      const root = await invoke<LibraryRoot>("catalog_add_root", { path: f, recursive: false, autoAnalysisLevel: 1 });
      await invoke("catalog_scan_root", { rootId: root.id, targetLevel: 1 });
    }
    refreshLibrary();
  };
  $("btn-lib-refresh-vols").onclick = async () => {
    await invoke("catalog_refresh_volumes");
    refreshLibrary();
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

  $("inp-lib-search").oninput = (e) => {
    state.filter.search_text = controlValue(e);
    state.filter.offset = 0;
    persistLibraryFilter();
    refreshLibrary();
  };
  $("chk-lib-semantic").onchange = () => refreshLibrary();
  $("sel-lib-type").onchange = (e) => { state.filter.media_type = controlValue(e); state.filter.offset = 0; persistLibraryFilter(); refreshLibrary(); };
  $("sel-lib-online").onchange = (e) => {
    state.filter.online_only = controlValue(e) === "online" ? true : controlValue(e) === "offline" ? false : null;
    state.filter.offset = 0;
    persistLibraryFilter();
    refreshLibrary();
  };
  $("btn-lib-adv-filters").onclick = () => $("lib-adv-filters-bar").classList.toggle("hidden");
  $("btn-flt-apply").onclick = () => {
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
    const action = prompt("Tag action: 1=Merge source tag into target tag, 2=Add alias to tag", "1");
    if (action === "1") {
      const src = prompt("Source tag name to merge from:", "");
      const dst = prompt("Target tag name to merge into:", "");
      if (!src || !dst) return;
      const t1 = state.tags.find((t) => t.name.toLowerCase() === src.trim().toLowerCase());
      const t2 = state.tags.find((t) => t.name.toLowerCase() === dst.trim().toLowerCase());
      if (!t1 || !t2) return alert("Both tags must exist in catalog.");
      const n = await invoke("tags_merge", { sourceTagId: t1.id, targetTagId: t2.id });
      alert(`Merged ${t1.name} into ${t2.name} (${n} asset links updated).`);
      refreshLibrary();
    } else if (action === "2") {
      const target = prompt("Existing tag name:", "");
      const alias = prompt("Alias to add:", "");
      if (!target || !alias) return;
      const t = state.tags.find((x) => x.name.toLowerCase() === target.trim().toLowerCase());
      if (!t) return alert("Tag not found.");
      await invoke("tags_add_alias", { tagId: t.id, alias });
      alert(`Added alias '${alias}' to '${t.name}'.`);
    }
  };
  $("btn-flt-save-col").onclick = async () => {
    const name = prompt("Virtual collection name:");
    if (!name) return;
    await invoke("collections_save", { id: null, name, description: null, filter: state.filter });
    refreshLibrary();
  };
  $("btn-lib-view-mode").onclick = () => {
    state.viewMode = state.viewMode === "table" ? "grid" : "table";
    $("btn-lib-view-mode").textContent = state.viewMode === "table" ? "Grid" : "Table";
    renderLibraryItems();
  };
  $("btn-lib-columns").onclick = () => {
    const all = ["filename", "media_type", "resolution", "codec", "duration", "size", "bitrate", "integrity", "tags", "path"];
    const next = prompt(`Visible columns (comma-separated from: ${all.join(", ")}):`, state.columns.join(","));
    if (!next) return;
    state.columns = next.split(",").map((s) => s.trim()).filter((c): c is LibraryColumn => all.includes(c));
    localStorage.setItem("ms_lib_cols", JSON.stringify(state.columns));
    renderLibraryItems();
  };
  $("btn-lib-bulk-tag").onclick = promptBulkTag;
  $("btn-lib-send-organize").onclick = () => openOrganizeSubtab("batch");
  $("btn-lib-send-transcode").onclick = sendSelectionToTranscode;
  $("btn-lib-analyze-menu").onclick = async () => {
    const keys = Array.from(state.selectedFileKeys);
    if (!keys.length) return alert("Select files in Library first.");
    const choice = prompt("Enter analysis action: 1=OCR+Watermarks, 2=Semantic Embeddings, 3=Integrity Verify", "1");
    if (choice === "1") await invoke("ocr_analyze_files", { fileKeys: keys });
    if (choice === "2") await invoke("semantic_index_files", { fileKeys: keys });
    if (choice === "3") await invoke<IntegrityCheck[]>("integrity_verify_files", { fileKeys: keys, fullDecode: false });
    refreshLibrary();
  };
  $("btn-lib-select-all").onclick = () => {
    state.catalogPage.items.forEach((it) => state.selectedFileKeys.add(it.file_key));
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
      state.catalogPage.items.forEach((it) => state.selectedFileKeys.add(it.file_key));
      renderLibraryItems();
      updateSelectionPill();
    }
  });

  // =========================================================================
  // DUPLICATES VIEW
  // =========================================================================

  $("btn-dup-scan").onclick = async () => {
    const btn = $("btn-dup-scan") as HTMLButtonElement | null;
    try {
      if (btn) {
        btn.disabled = true;
        btn.textContent = "Scanning…";
      }
      renderDupScanProgress({ state: "running", pct: 2, phase: "Starting", done: 0, total: 0, label: "Starting duplicate scan…" });
      const savedPct = Number(localStorage.getItem("ms_dedupe_perceptual_pct") ?? 88);
      const minSimilarityPct = Number.isFinite(savedPct) ? Math.max(60, Math.min(99, Math.round(savedPct))) : 88;
      await invoke("duplicates_run_scan", {
        alsoSha256: input("chk-dup-sha256").checked,
        includePerceptual: input("chk-dup-perceptual").checked,
        minSimilarityPct,
      });
    } catch (err) {
      renderDupScanProgress({ state: "failed", pct: 0, label: String(err) });
      if (btn) {
        btn.disabled = false;
        btn.textContent = "Scan Duplicates & Similar";
      }
    }
  };
  $("sel-dup-filter").onchange = () => refreshDuplicates();

  function renderDupScanProgress(p) {
    state.dupScanProgress = p || null;
    const box = $("dup-scan-progress");
    const btn = $("btn-dup-scan") as HTMLButtonElement | null;
    const title = $("dup-prog-title");
    const pctEl = $("dup-prog-pct");
    const fill = $("dup-prog-fill");
    const detail = $("dup-prog-detail");
    const pct = Math.max(0, Math.min(100, Math.round(p?.pct || 0)));

    if (!p || p.state === "idle") {
      if (box) box.classList.add("hidden");
      if (btn) {
        btn.disabled = false;
        btn.textContent = "Scan Duplicates & Similar";
      }
      return;
    }

    if (p.state === "running") {
      if (box) box.classList.remove("hidden");
      if (btn) {
        btn.disabled = true;
        btn.textContent = `Scanning (${pct}%)…`;
      }
      if (title) title.textContent = p.phase || "Scanning duplicates…";
      if (pctEl) pctEl.textContent = `${pct}%`;
      if (fill) fill.style.width = `${pct}%`;
      if (detail) {
        detail.textContent = p.current_file
          ? `${p.label || p.phase} · ${p.current_file}`
          : (p.label || "Working…");
      }
      window.dispatchEvent(new CustomEvent("ms-catalog-dup-status", {
        detail: { status: "running", pct, phase: p.phase || "", count: state.dupGroups?.length ?? null },
      }));
    } else if (p.state === "completed") {
      if (box) box.classList.add("hidden");
      if (btn) {
        btn.disabled = false;
        btn.textContent = "Scan Duplicates & Similar";
      }
      refreshDuplicates();
    } else if (p.state === "failed") {
      if (box) box.classList.remove("hidden");
      if (btn) {
        btn.disabled = false;
        btn.textContent = "Scan Duplicates & Similar";
      }
      if (title) title.textContent = "Duplicate scan failed";
      if (pctEl) pctEl.textContent = "Error";
      if (fill) fill.style.width = "0%";
      if (detail) detail.textContent = p.label || "Scan error";
      window.dispatchEvent(new CustomEvent("ms-catalog-dup-status", {
        detail: { status: "failed", pct: 0, phase: p.label || "", count: state.dupGroups?.length ?? null },
      }));
    }
  }

  let dupRefreshInFlight = false;
  let dupRefreshQueued = false;

  async function refreshDuplicates() {
    if (dupRefreshInFlight) {
      dupRefreshQueued = true;
      return;
    }
    dupRefreshInFlight = true;
    const summaryEl = $("lbl-dup-summary");
    if (summaryEl) summaryEl.textContent = "Loading duplicate groups…";
    try {
      const kind = control("sel-dup-filter").value;
      state.dupGroups = await invoke<DuplicateGroup[]>("duplicates_list_groups", { matchKind: kind === "all" ? null : kind });
      let totalSave = 0;
      if (!state.selectedDupGroupId || !state.dupGroups.some((g) => g.group_id === state.selectedDupGroupId)) {
        state.selectedDupGroupId = state.dupGroups[0]?.group_id || null;
      }
      state.dupGroups.forEach((g) => { totalSave += g.estimated_savings_bytes; });
      setDuplicateGroups(state.dupGroups, state.selectedDupGroupId);
      if (summaryEl) summaryEl.textContent = `${state.dupGroups.length} groups · Est. savings ${fmtBytes(totalSave)}`;
      window.dispatchEvent(new CustomEvent("ms-catalog-dup-status", {
        detail: {
          status: state.dupScanProgress?.state === "running" ? "running" : "done",
          pct: state.dupScanProgress?.pct || 100,
          count: state.dupGroups.length,
          scanned: true,
        },
      }));
    } catch (err) {
      console.error("refreshDuplicates error:", err);
      if (summaryEl) summaryEl.textContent = "Failed to load duplicate groups";
      setDuplicateLoadError(String(err));
    } finally {
      dupRefreshInFlight = false;
      if (dupRefreshQueued) {
        dupRefreshQueued = false;
        refreshDuplicates();
      }
    }
  }

  function getSelectedDuplicateGroup(): DuplicateGroup | null {
    return state.dupGroups.find((group) => group.group_id === state.selectedDupGroupId) ?? state.dupGroups[0] ?? null;
  }

  function clearDuplicateFrameUrls(): void {
    Object.values(duplicateView.comparisonFrames).forEach((url) => URL.revokeObjectURL(url));
    clearDuplicateFrames();
  }

  window.addEventListener("ms-duplicate-group-select", (event) => {
    state.selectedDupGroupId = (event as CustomEvent<{ groupId: string }>).detail.groupId;
    clearDuplicateFrameUrls();
    setDuplicateGroups(state.dupGroups, state.selectedDupGroupId);
  });
  window.addEventListener("ms-duplicate-merge-tags", async () => {
    const group = getSelectedDuplicateGroup();
    if (!group) return;
    const kept = group.members.find((member) => member.suggested_keep) || group.members[0];
    if (!kept) return;
    const fromIds = group.members.filter((member) => member.entry.file_key !== kept.entry.file_key).map((member) => member.entry.asset_id);
    const count = await invoke<number>("duplicates_merge_tags", { fromAssetIds: fromIds, intoAssetId: kept.entry.asset_id });
    alert(`Merged ${count} tag assignment(s) into ${kept.entry.filename}.`);
  });
  window.addEventListener("ms-duplicate-dismiss", async () => {
    const group = getSelectedDuplicateGroup();
    if (!group) return;
    for (const edge of group.edges) await invoke("duplicates_dismiss_edge", { edgeId: edge.id });
    refreshDuplicates();
  });
  window.addEventListener("ms-duplicate-load-frames", async (event) => {
    const group = getSelectedDuplicateGroup();
    if (!group) return;
    const timestampSecs = (event as CustomEvent<{ timestampSecs: number }>).detail.timestampSecs;
    for (const member of group.members.slice(0, 2)) {
      try {
        const bytes = await invoke<number[]>("get_comparison_frame", {
          mediaPath: member.entry.path,
          timestampSecs,
          fullResolution: false,
        });
        const url = URL.createObjectURL(new Blob([new Uint8Array(bytes)], { type: "image/jpeg" }));
        const previous = duplicateView.comparisonFrames[member.entry.file_key];
        if (previous) URL.revokeObjectURL(previous);
        setDuplicateFrame(member.entry.file_key, url);
      } catch (error) {
        console.warn("Could not decode comparison frame:", error);
      }
    }
  });
  window.addEventListener("ms-duplicate-trash", async (event) => {
    const group = getSelectedDuplicateGroup();
    const fileKeys = (event as CustomEvent<{ fileKeys: string[] }>).detail.fileKeys;
    if (!group || !fileKeys.length) return;
    try {
      const plan = await invoke<TrashPreviewPlan>("preview_tab_trash", {
        queueId: null,
        itemIds: fileKeys,
        removalReason: "library_duplicate_copy",
      });
      const listLines = plan.items.map((item) => `• ${item.filename} (${item.parent_dir}) — ${fmtBytes(item.size_bytes)} [${item.eligible ? "Ready" : `BLOCKED: ${item.reason || "Protected"}`}]`).join("\n");
      const supportWarn = !plan.trash_supported && plan.trash_support_error
        ? `\nWARNING — OS Trash unavailable: ${plan.trash_support_error}\n`
        : "";
      if (plan.eligible_count === 0) {
        alert(`No checked files can be moved to OS Trash.${supportWarn}\n${listLines}`);
        return;
      }
      const confirmed = confirm(
        `Scope: Library Duplicate Group (${group.match_kind})\nMove ${plan.eligible_count} file(s) (${fmtBytes(plan.total_bytes)}) to recoverable OS Trash?${plan.blocked_count ? ` (${plan.blocked_count} blocked/protected will be kept)` : ""}${supportWarn}\n\n${listLines}`
      );
      if (!confirmed) return;
      const result = await invoke<TrashResult>("execute_tab_trash_plan", { planId: plan.plan_id });
      const errors = result.outcomes.filter((outcome) => !outcome.moved).map((outcome) => `${outcome.filename}: ${outcome.error || "Kept"}`);
      if (errors.length) alert(`Moved ${result.moved_count} to OS Trash; ${result.failed_count} kept:\n${errors.join("\n")}`);
      refreshDuplicates();
    } catch (error) {
      alert(String(error));
    }
  });

  // =========================================================================
  // ORGANIZE VIEW (Rename, Move/Copy, Local LLM, History/Undo)
  // =========================================================================

  function invalidateOrgPreview() {
    state.orgPreview = null;
    button("btn-org-execute").disabled = true;
    const w = $("org-preview-wrap");
    if (w && state.orgMode !== "history") w.innerHTML = "";
  }

  $("btn-org-mode-rename").onclick = () => { state.orgMode = "rename"; state.orgPreview = null; renderOrganizeView(); };
  $("btn-org-mode-move").onclick = () => { state.orgMode = "move"; state.orgPreview = null; renderOrganizeView(); };
  $("btn-org-mode-llm").onclick = () => { state.orgMode = "llm"; state.orgPreview = null; renderOrganizeView(); };
  $("btn-org-mode-history").onclick = () => { state.orgMode = "history"; state.orgPreview = null; renderOrganizeView(); };

  async function renderOrganizeView() {
    updateSelectionPill();
    const panel = $("org-controls-panel");
    const prevWrap = $("org-preview-wrap");
    button("btn-org-execute").disabled = !state.orgPreview || state.orgPreview.valid_count === 0;

    if (state.orgMode === "rename") {
      panel.innerHTML = `
        <div class="compact-filter-row">
          <label>Template <input id="org-ren-tmpl" type="text" value="{creator}_{date}_{title}_{resolution}_{index}.{extension}" style="width:280px" /></label>
          <label>Prefix <input id="org-ren-pfx" type="text" style="width:70px" /></label>
          <label>Suffix <input id="org-ren-sfx" type="text" style="width:70px" /></label>
          <label>Remove <input id="org-ren-rem" type="text" style="width:70px" /></label>
          <label>Find <input id="org-ren-find" type="text" style="width:85px" /></label>
          <label>Replace <input id="org-ren-rep" type="text" style="width:85px" /></label>
          <label class="toggle-inline"><input type="checkbox" id="org-ren-regex" /><span>Regex</span></label>
          <label>Start# <input id="org-ren-start" type="number" value="1" style="width:52px" /></label>
          <label>Pad <input id="org-ren-pad" type="number" value="3" style="width:46px" /></label>
          <label>Case <select id="org-ren-case"><option value="preserve">Preserve</option><option value="lower">lower</option><option value="upper">UPPER</option><option value="title">Title</option></select></label>
          <label class="toggle-inline"><input type="checkbox" id="org-ren-uni" /><span>Unicode norm</span></label>
        </div>`;
      panel.querySelectorAll<HTMLElement>("input, select").forEach((inp) => {
        inp.addEventListener("input", invalidateOrgPreview);
        inp.addEventListener("change", invalidateOrgPreview);
      });
    } else if (state.orgMode === "move") {
      panel.innerHTML = `
        <div class="compact-filter-row">
          <button id="btn-org-pick-dest" class="btn btn-secondary btn-sm" type="button">Dest Folder…</button>
          <input id="org-mv-dest" type="text" placeholder="Destination root directory…" style="width:240px" />
          <label>Folder Template <input id="org-mv-tmpl" type="text" value="Media/{creator}/{year}/{title}.{extension}" style="width:260px" /></label>
          <label>Op <select id="org-mv-copy"><option value="move">Move (copy+verify across drives)</option><option value="copy">Copy / Export</option></select></label>
          <label>Multi-tag <select id="org-mv-multi"><option value="first">First value (no silent dup)</option><option value="join">Join with _</option></select></label>
        </div>`;
      panel.querySelectorAll<HTMLElement>("input, select").forEach((inp) => {
        inp.addEventListener("input", invalidateOrgPreview);
        inp.addEventListener("change", invalidateOrgPreview);
      });
      $("btn-org-pick-dest").onclick = async () => {
        const d = await dialog.open({ directory: true });
        if (d) {
          control("org-mv-dest").value = d;
          invalidateOrgPreview();
        }
      };
    } else if (state.orgMode === "llm") {
      panel.innerHTML = `
        <div class="compact-filter-row">
          <input id="org-llm-instr" type="text" placeholder="e.g. Rename selected videos using detected titles and group by creator…" style="flex:1;min-width:340px" />
          <button id="btn-org-llm-ask" class="btn btn-primary btn-sm" type="button">Generate Previewed Proposal</button>
        </div>
        <div id="org-llm-tags-box" class="muted" style="margin-top:6px"></div>`;
      $("btn-org-llm-ask").onclick = async () => {
        const keys = Array.from(state.selectedFileKeys);
        if (!keys.length) return alert("Select files in Library first.");
        try {
          const prop = await invoke<LlmProposal>("llm_propose_organization", { instruction: control("org-llm-instr").value, fileKeys: keys });
          const tagsBox = $("org-llm-tags-box");
          if (prop.suggested_tags && prop.suggested_tags.length) {
            tagsBox.innerHTML = `Suggested tags for ${prop.suggested_tags.length} item(s). <button id="btn-llm-apply-tags" class="btn btn-secondary btn-sm" type="button">Apply Suggested Tags</button>`;
            $("btn-llm-apply-tags").onclick = async () => {
              const entryMap = new Map(state.catalogPage.items.map((e) => [e.file_key, e]));
              for (const [fk, tnames] of prop.suggested_tags) {
                const e = entryMap.get(fk);
                if (e) await invoke("tags_assign_bulk", { assetIds: [e.asset_id], tagNames: tnames, source: "ai_suggested", confidence: 0.85 });
              }
              alert("Applied AI-suggested tags (manual tags remain protected).");
              refreshLibrary();
            };
          }
          if (prop.rename_preview && prop.move_preview) {
            const useMove = confirm("Proposal includes both Rename and Move previews. Click OK to preview Move, or Cancel to preview Rename.");
            state.orgPreview = useMove ? prop.move_preview : prop.rename_preview;
          } else {
            state.orgPreview = prop.rename_preview || prop.move_preview;
          }
          renderOrgPreviewTable(prop.summary);
        } catch (err) { alert(err); }
      };
    } else if (state.orgMode === "history") {
      panel.innerHTML = `<div class="muted">Durable operation journal (supports safe Undo when original paths remain free).</div>`;
      const hist = await invoke<OrganizationHistory[]>("organize_list_history");
      prevWrap.innerHTML = `<table class="table-simple">
        <thead><tr><th>Date</th><th>Summary</th><th>Items</th><th>State</th><th>Action</th></tr></thead>
        <tbody>${hist.map((h) => `<tr>
          <td>${new Date(h.created_at * 1000).toLocaleString()}</td>
          <td>${esc(h.summary)}</td>
          <td>${h.entries.length}</td>
          <td>${esc(h.state)}</td>
          <td>${h.state !== "undone" ? `<button class="btn btn-ghost btn-sm" data-undo="${esc(h.id)}">Undo</button>` : "Undone"}</td>
        </tr>`).join("")}</tbody></table>`;
      prevWrap.querySelectorAll<HTMLElement>("[data-undo]").forEach((b) => {
        b.onclick = async () => {
          try {
            const res = await invoke<{ succeeded: number }>("organize_undo", { operationId: b.dataset.undo });
            alert(`Undid ${res.succeeded} item(s).`);
            renderOrganizeView();
            refreshLibrary();
          } catch (err) { alert(err); }
        };
      });
    }
  }

  $("btn-org-preview").onclick = async () => {
    const keys = Array.from(state.selectedFileKeys);
    if (!keys.length) return alert("Select files in Library first.");
    try {
      if (state.orgMode === "rename") {
        state.orgPreview = await invoke<FileOperationPreview>("organize_preview_rename", {
          fileKeys: keys,
          options: {
            template: control("org-ren-tmpl").value,
            prefix: control("org-ren-pfx").value || null,
            suffix: control("org-ren-sfx").value || null,
            remove_text: control("org-ren-rem").value || null,
            find_text: control("org-ren-find").value || null,
            replace_text: control("org-ren-rep").value || null,
            use_regex: input("org-ren-regex").checked,
            start_index: Number(control("org-ren-start").value) || 1,
            index_pad: Number(control("org-ren-pad").value) || 3,
            case_mode: control("org-ren-case").value,
            normalize_unicode: input("org-ren-uni").checked,
          },
        });
      } else if (state.orgMode === "move") {
        const dest = control("org-mv-dest").value.trim();
        if (!dest) return alert("Choose a destination directory.");
        state.orgPreview = await invoke<FileOperationPreview>("organize_preview_move_copy", {
          fileKeys: keys,
          destRoot: dest,
          folderTemplate: control("org-mv-tmpl").value || null,
          isCopy: control("org-mv-copy").value === "copy",
          multiValuePolicy: control("org-mv-multi").value,
        });
      }
      renderOrgPreviewTable();
    } catch (err) { alert(err); }
  };

  function renderOrgPreviewTable(note = null) {
    const p = state.orgPreview;
    if (!p) return;
    button("btn-org-execute").disabled = p.valid_count === 0 || p.error_count > 0;
    $("org-preview-wrap").innerHTML = `
      <div style="margin-bottom:8px">${note ? `<strong>${esc(note)}</strong> · ` : ""}Valid: ${p.valid_count} · Collisions: ${p.collision_count} · Errors: ${p.error_count}</div>
      <table class="table-simple">
        <thead><tr><th>Op</th><th>Current Path</th><th>New Path</th><th>Cross-Vol</th><th>Status</th></tr></thead>
        <tbody>${p.items.map((it) => `<tr>
          <td>${esc(it.op_kind)}</td>
          <td class="mono">${esc(it.old_path)}</td>
          <td class="mono">${esc(it.new_path)}</td>
          <td>${it.cross_volume ? "Yes (copy+verify)" : "Same vol"}</td>
          <td>${it.validation_error ? `<span class="badge badge-err">${esc(it.validation_error)}</span>` : '<span class="badge badge-ok">Ready</span>'}</td>
        </tr>`).join("")}</tbody>
      </table>`;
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
    const keys = Array.from(state.selectedFileKeys);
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
    if (!confirm("Permanently delete all locally stored face crops, embeddings, and person groups?")) return;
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

  async function refreshPeopleView() {
    state.faceGroups = await invoke<FaceGroup[]>("faces_list_groups");
    const selected = state.faceGroups.find((group) => group.id === state.selectedFaceGroupId) || state.faceGroups[0] || null;
    state.selectedFaceGroupId = selected?.id ?? null;
    const observations = selected
      ? await invoke<FaceObservation[]>("faces_list_observations", { groupId: selected.id })
      : [];
    updatePeopleView(state.faceGroups, state.selectedFaceGroupId, observations);
  }

  // =========================================================================
  // REPAIR & INTEGRITY VIEW
  // =========================================================================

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
    if (!path) return alert("Select a damaged video file first.");
    try {
      const d = await invoke<RepairDiagnosis>("repair_diagnose", { path, fileKey: state.activeFileKey });
      setRepairDiagnosis(d);
      refreshRepairView();
    } catch (err) { alert(err); }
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
        sourceFileKey: state.activeFileKey,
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

  async function refreshTasksView() {
    const [tasks, budgets, cache, policy] = await Promise.all([
      invoke<TaskRecord[]>("tasks_list"),
      invoke<ResourceBudgets>("tasks_get_budgets"),
      invoke<CacheStats>("cache_get_stats"),
      invoke<import("./tasks-view.svelte").BackgroundTaskPolicy>("tasks_get_policy").catch(() => undefined),
    ]);
    state.tasks = tasks;
    state.budgets = budgets;
    setTasksView(tasks, budgets, cache, policy);
    const activeCount = tasks.filter((task) => task.state === "running" || task.state === "queued").length;
    window.dispatchEvent(new CustomEvent("ms-tasks-count-changed", { detail: { count: activeCount } }));
  }

  void refreshTasksView().catch(() => {});

  window.addEventListener("ms-bg-refresh-tasks", () => {
    void refreshTasksView().catch(() => {});
  });
  window.addEventListener("ms-bg-policy-update", async (event) => {
    const nextPolicy = (event as CustomEvent<{ policy: import("./tasks-view.svelte").BackgroundTaskPolicy }>).detail.policy;
    try {
      const saved = await invoke<import("./tasks-view.svelte").BackgroundTaskPolicy>("tasks_save_policy", { policy: nextPolicy });
      const { setBackgroundPolicy } = await import("./tasks-view.svelte");
      setBackgroundPolicy(saved);
      if (saved.previews_enabled && !saved.previews_paused) {
        window.dispatchEvent(new CustomEvent("ms-bg-previews-resumed"));
      }
      await refreshTasksView();
    } catch (err) {
      showToast(String(err), "warn");
    }
  });
  window.addEventListener("ms-bg-pause-all", async () => {
    try {
      const { tasksView, setBackgroundPolicy } = await import("./tasks-view.svelte");
      const next = {
        ...tasksView.policy,
        previews_paused: true,
        probing_paused: true,
        analysis_paused: true,
        ocr_paused: true,
        scan_paused: true,
      };
      const saved = await invoke<import("./tasks-view.svelte").BackgroundTaskPolicy>("tasks_save_policy", { policy: next });
      setBackgroundPolicy(saved);
      await invoke("tasks_pause_all").catch(() => {});
      await refreshTasksView();
    } catch (err) {
      showToast(String(err), "warn");
    }
  });
  window.addEventListener("ms-bg-resume-all", async () => {
    try {
      const { tasksView, setBackgroundPolicy } = await import("./tasks-view.svelte");
      const next = {
        ...tasksView.policy,
        previews_paused: false,
        probing_paused: false,
        analysis_paused: false,
        ocr_paused: false,
        scan_paused: false,
      };
      const saved = await invoke<import("./tasks-view.svelte").BackgroundTaskPolicy>("tasks_save_policy", { policy: next });
      setBackgroundPolicy(saved);
      await invoke("tasks_resume_all").catch(() => {});
      if (saved.previews_enabled) {
        window.dispatchEvent(new CustomEvent("ms-bg-previews-resumed"));
      }
      await refreshTasksView();
    } catch (err) {
      showToast(String(err), "warn");
    }
  });
  window.addEventListener("ms-bg-stop-all", async () => {
    try {
      await invoke("stop_tab_poster_warm").catch(() => {});
      await invoke("tasks_cancel_all").catch(() => {});
      await refreshTasksView();
    } catch (err) {
      showToast(String(err), "warn");
    }
  });
  window.addEventListener("ms-bg-stop-category", async (event) => {
    const { category } = (event as CustomEvent<{ category: string }>).detail;
    try {
      await invoke("tasks_stop_category", { category });
      await refreshTasksView();
    } catch (err) {
      showToast(String(err), "warn");
    }
  });

  window.addEventListener("ms-tasks-save-budgets", async (event) => {
    const budgets = (event as CustomEvent<{ budgets: ResourceBudgets }>).detail.budgets;
    try {
      await invoke("tasks_save_budgets", { budgets });
      showToast("Saved resource budgets.", "success");
      refreshTasksView();
    } catch (err) {
      showToast(String(err), "warn");
    }
  });
  window.addEventListener("ms-task-pause", (event) => {
    const { taskId } = (event as CustomEvent<{ taskId: string }>).detail;
    void invoke("tasks_pause", { taskId }).then(refreshTasksView).catch((err) => showToast(String(err), "warn"));
  });
  window.addEventListener("ms-task-resume", (event) => {
    const { taskId } = (event as CustomEvent<{ taskId: string }>).detail;
    void invoke("tasks_resume", { taskId }).then(refreshTasksView).catch((err) => showToast(String(err), "warn"));
  });
  window.addEventListener("ms-task-cancel", (event) => {
    const { taskId } = (event as CustomEvent<{ taskId: string }>).detail;
    void invoke("tasks_cancel", { taskId }).then(refreshTasksView).catch((err) => showToast(String(err), "warn"));
  });
  window.addEventListener("ms-task-cancel-all", () => {
    void invoke("tasks_cancel_all").then(refreshTasksView).catch((err) => showToast(String(err), "warn"));
  });

  // =========================================================================
  // SETTINGS, OCR REVIEW & DATABASE BACKUP VIEW
  // =========================================================================

  function syncUpdatePill() {
    const pill = $("btn-update-pill");
    const lbl = $("lbl-update-pill");
    const fill = $("update-pill-fill");
    if (!pill || !lbl) return;
    const upd = state.updateCheck;
    const prog = state.updateProgress;
    if (state.updateDownloading) {
      const pct = prog?.percent != null ? Math.max(0, Math.min(100, prog.percent)) : null;
      const barPct = prog?.status === "checking"
        ? 15
        : prog?.status === "preparing" || prog?.status === "installing"
          ? 100
          : (pct != null ? Math.max(4, pct) : 25);
      pill.classList.remove("hidden");
      pill.classList.add("is-downloading");
      required<HTMLButtonElement>("btn-update-pill").disabled = true;
      if (fill) fill.style.width = `${barPct.toFixed(1)}%`;
      lbl.textContent = prog?.status === "checking"
        ? "Checking…"
        : prog?.status === "preparing"
          ? "Preparing…"
          : prog?.status === "installing"
            ? "Restarting…"
            : pct != null
              ? `Updating ${Math.round(pct)}%`
              : "Updating…";
      pill.title = prog?.status === "checking"
        ? "Checking for the latest release…"
        : "Downloading & installing update…";
      return;
    }

    pill.classList.remove("is-downloading");
    required<HTMLButtonElement>("btn-update-pill").disabled = false;
    if (fill) fill.style.width = "0%";
    if (upd && upd.update_available) {
      const ver = upd.tag_name || (upd.latest_version ? `v${upd.latest_version}` : "");
      lbl.textContent = "Update & Restart";
      pill.title = ver ? `Download ${ver}, install, and restart Media Shack` : "Download, install, and restart Media Shack";
      pill.classList.remove("hidden");
    } else {
      pill.classList.add("hidden");
    }
  }

  async function startAppUpdate(autoInstall = true) {
    if (state.updateDownloading) return;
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
        const fresh = await invoke<SettingsUpdateCheck>("check_for_updates");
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

      const runInvoke = (forceQuitActive: boolean) => invoke("download_and_install_update", {
        assetUrl: target.asset_url,
        assetName: target.asset_name,
        autoLaunch: true,
        autoInstall,
        forceQuitActive,
      });

      let res;
      try {
        res = await runInvoke(false);
      } catch (err) {
        const msg = String(err);
        if (autoInstall && msg.toLowerCase().includes("currently running")) {
          const ok = window.confirm(
            "An encode or active queue is currently running. Pause active encodes and install the update & restart now?"
          );
          if (!ok) {
            state.updateError = msg;
            return;
          }
          res = await runInvoke(true);
        } else {
          throw err;
        }
      }
      state.updateDownloadedPath = res.downloaded_path;
      if (res.message) state.updateStatusMessage = res.message;
    } catch (e) {
      state.updateError = String(e);
      if (state.currentView !== "settings") {
        alert(`Update failed: ${state.updateError}`);
      }
    } finally {
      state.updateDownloading = false;
      syncUpdatePill();
      if (state.currentView === "settings") refreshSettingsCardUpdatesOnly();
    }
  }

  async function runUpdateCheck({ silent = false } = {}) {
    if (state.updateChecking) return;
    state.updateChecking = true;
    state.updateError = null;
    if (!silent && state.currentView === "settings") refreshSettingsCardUpdatesOnly();
    try {
      const res = await invoke<SettingsUpdateCheck>("check_for_updates");
      state.updateCheck = res;
      syncUpdatePill();
    } catch (e) {
      if (!silent) state.updateError = String(e);
    } finally {
      state.updateChecking = false;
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
      showInlinePreview: state.showInlinePreview,
      previewMuted: state.previewMuted,
      confirmReplaceLarger: state.confirmReplaceLarger,
      tableFontSize: state.tableFontSize,
      theme: state.theme as ThemeMode,
      accent: currentAccent,
      customHex: currentCustomHex,
    });
  }

  async function refreshCacheOverview() {
    updateSettingsView({ cacheLoading: true });
    try {
      const cacheOverview = await invoke<SettingsCacheOverview>("cache_get_overview");
      updateSettingsView({ cacheOverview, cacheLoading: false });
    } catch (err) {
      updateSettingsView({ cacheLoading: false, cacheMessage: String(err) });
    }
  }

  async function refreshSettingsView() {
    updateSettingsView({ cacheLoading: true });
    const [tools, ocrEngine, visionEngine, faceEngine, faceEnabled, llm, ocr, aliases, cacheOverview, recovery, resourceCatalog] = await Promise.all([
      invoke<{ exiftool_path: string | null; par2_path: string | null; ml_worker_path: string | null }>("metadata_check_tools"),
      invoke<SettingsOcrEngineStatus>("ocr_get_engine_status").catch(() => null),
      invoke<SettingsVisionEngineStatus>("vision_get_engine_status").catch(() => null),
      invoke<SettingsFaceEngineStatus>("faces_get_engine_status").catch(() => null),
      invoke<boolean>("faces_get_enabled"),
      invoke<SettingsLlmConfig>("llm_get_config"),
      invoke<SettingsOcrDetection[]>("ocr_list_detections", { reviewStatus: "pending" }),
      invoke<Record<string, string>>("ocr_list_creator_aliases"),
      invoke<SettingsCacheOverview>("cache_get_overview").catch(() => null),
      invoke<[boolean, boolean]>("get_queue_recovery_settings").catch((): [boolean, boolean] => [false, false]),
      invoke<ResourceCatalogStatus>("get_resource_catalog").catch(() => null),
    ]);
    updateSettingsView({
      tools,
      ocrEngine,
      visionEngine,
      faceEngine,
      facesEnabled: faceEnabled,
      llm,
      ocr,
      aliasCount: Object.keys(aliases).length,
      cacheOverview,
      cacheLoading: false,
      autoRetryInterrupted: Boolean(recovery?.[0]),
      autoResumeQueue: Boolean(recovery?.[1]),
      resourceCatalog,
    });
    refreshSettingsCardUpdatesOnly();
  }

  window.addEventListener("ms-settings-back", () => switchView("transcode"));
  window.addEventListener("ms-settings-theme", (event) => {
    const { theme } = (event as CustomEvent<{ theme: ThemeMode }>).detail;
    state.theme = theme;
    localStorage.setItem("ms_theme", theme);
    applyTheme();
  });
  window.addEventListener("ms-settings-accent", (event) => {
    const { accent, hex } = (event as CustomEvent<{ accent: AccentName; hex?: string }>).detail;
    localStorage.setItem("ms_accent_user_set", "1");
    applyAccent(accent, hex ?? null);
  });
  window.addEventListener("ms-settings-window-material", (event) => {
    const { mode } = (event as CustomEvent<{ mode: WindowMaterialMode }>).detail;
    if (mode === "liquid_glass" && !windowMaterialCaps.supports_liquid_glass) return;
    if (mode === "mica" && !windowMaterialCaps.supports_mica) return;
    void applyWindowMaterial(mode, currentGlassStyle);
  });
  window.addEventListener("ms-settings-glass-style", (event) => {
    const { style } = (event as CustomEvent<{ style: WindowGlassStyle }>).detail;
    void applyWindowMaterial(currentWindowMaterial, style);
  });
  window.addEventListener("ms-settings-transparency", (event) => {
    const detail = (event as CustomEvent<{ titlebarTransparency?: number; bgTransparency?: number }>).detail;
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
  window.addEventListener("ms-settings-auto-update", (event) => {
    state.autoUpdateCheck = (event as CustomEvent<{ enabled: boolean }>).detail.enabled;
    localStorage.setItem("ms_auto_update_check", state.autoUpdateCheck ? "true" : "false");
    refreshSettingsCardUpdatesOnly();
  });
  window.addEventListener("ms-settings-show-status-bar", (event) => {
    state.showStatusBar = (event as CustomEvent<{ enabled: boolean }>).detail.enabled;
    localStorage.setItem("ms_show_status_bar", state.showStatusBar ? "true" : "false");
    applyStatusBarVisibility();
  });
  window.addEventListener("ms-settings-show-inline-preview", (event) => {
    state.showInlinePreview = (event as CustomEvent<{ enabled: boolean }>).detail.enabled;
    localStorage.setItem("ms_show_inline_preview", state.showInlinePreview ? "true" : "false");
    updateSettingsView({ showInlinePreview: state.showInlinePreview });
  });
  window.addEventListener("ms-settings-queue-recovery", async (event) => {
    const detail = (event as CustomEvent<{ autoRetryInterrupted: boolean; autoResumeQueue: boolean }>).detail;
    try {
      const [retry, resume] = await invoke<[boolean, boolean]>("set_queue_recovery_settings", {
        autoRetryInterrupted: Boolean(detail?.autoRetryInterrupted),
        autoResumeQueue: Boolean(detail?.autoResumeQueue),
      });
      updateSettingsView({ autoRetryInterrupted: retry, autoResumeQueue: resume });
    } catch {}
  });
  window.addEventListener("ms-settings-preview-muted", (event) => {
    state.previewMuted = (event as CustomEvent<{ enabled: boolean }>).detail.enabled;
    localStorage.setItem("ms_preview_muted", state.previewMuted ? "true" : "false");
    updateSettingsView({ previewMuted: state.previewMuted });
  });
  window.addEventListener("ms-settings-confirm-replace-larger", (event) => {
    const detail = (event as CustomEvent<{ enabled?: boolean; sessionMuted?: boolean }>).detail || {};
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
  window.addEventListener("ms-settings-table-font-size", (event) => {
    const raw = (event as CustomEvent<{ size: number }>).detail?.size;
    state.tableFontSize = Math.min(16, Math.max(9, Number(raw) || 11));
    localStorage.setItem("ms_table_font_size", String(state.tableFontSize));
    applyTableFontSize();
  });
  window.addEventListener("ms-settings-check-updates", () => runUpdateCheck({ silent: false }));
  window.addEventListener("ms-settings-download-update", (event) => {
    const autoInstall = (event as CustomEvent<{ autoInstall: boolean }>).detail.autoInstall;
    startAppUpdate(autoInstall);
  });
  window.addEventListener("ms-settings-open-releases", () => {
    const url = state.updateCheck?.html_url || "https://github.com/linwe2012/media-shack/releases";
    void invoke("open_external_url", { url }).catch((error) => alert(String(error)));
  });
  window.addEventListener("ms-settings-reveal-update", () => {
    if (state.updateDownloadedPath) void invoke("reveal_output", { path: state.updateDownloadedPath }).catch((error) => alert(String(error)));
  });
  window.addEventListener("ms-settings-open-tools", () => window.dispatchEvent(new CustomEvent("ms-open-tools-modal")));
  window.addEventListener("ms-settings-resource-download", async (event) => {
    const detail = (event as CustomEvent<{ id: string; force?: boolean }>).detail;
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
      const parts: string[] = [];
      if (outcome.downloaded.length) parts.push(`Downloaded ${outcome.downloaded.join(", ")}`);
      if (outcome.failed.length) {
        parts.push(`Failed: ${outcome.failed.map((f) => `${f.id} (${f.error})`).join("; ")}`);
      }
      updateSettingsView({
        resourceCatalog: outcome.catalog,
        resourceDownloadingId: null,
        resourceDownloadProgress: null,
        resourceDownloadError: outcome.failed.length
          ? outcome.failed.map((f) => `${f.id}: ${f.error}`).join("\n")
          : null,
        resourceDownloadMessage: parts.length ? parts.join(" · ") : "Selected resources are already installed.",
      });
      await refreshSettingsView();
      window.dispatchEvent(new CustomEvent("ms-tools-refreshed"));
    } catch (err) {
      updateSettingsView({
        resourceDownloadingId: null,
        resourceDownloadProgress: null,
        resourceDownloadError: String(err),
      });
    }
  });
  window.addEventListener("ms-settings-backup-catalog", async () => {
    try {
      const destination = await dialog.save({ defaultPath: "media_shack_backup.db" });
      if (!destination) return;
      await invoke("catalog_backup_database", { destPath: destination });
      showToast(`Catalog backed up to ${destination}`, "success");
    } catch (err) {
      showToast(`Catalog backup failed: ${String(err)}`, "warn");
    }
  });
  window.addEventListener("ms-settings-faces-enabled", async (event) => {
    const enabled = (event as CustomEvent<{ enabled: boolean }>).detail.enabled;
    try {
      await invoke("faces_set_enabled", { enabled });
      updateSettingsView({ facesEnabled: enabled });
      window.dispatchEvent(new CustomEvent("ms-faces-enabled-changed", { detail: { enabled } }));
    } catch (err) {
      updateSettingsView({ facesEnabled: !enabled });
      showToast(`Failed to update Face Grouping setting: ${String(err)}`, "warn");
    }
  });
  window.addEventListener("ms-settings-save-llm", async (event) => {
    if (settingsRune.llmSaving) return;
    const config = (event as CustomEvent<{ config: SettingsLlmConfig }>).detail.config;
    updateSettingsView({ llmSaving: true });
    try {
      await invoke("llm_save_config", { config });
      showToast(config.enabled ? "Saved Local LLM configuration." : "Local LLM Assistant disabled (settings kept).", "success");
    } catch (err) {
      showToast(`Failed to save LLM config: ${String(err)}`, "warn");
    } finally {
      updateSettingsView({ llmSaving: false });
    }
  });
  window.addEventListener("ms-settings-ocr-approve-all", async () => {
    if (settingsRune.ocrReviewBusy) return;
    const ids = settingsRune.ocr.filter((item) => item.suggested_creator_tag).map((item) => item.id);
    if (!ids.length) return showToast("No pending detections have reliable creator tag suggestions.", "info");
    updateSettingsView({ ocrReviewBusy: true });
    try {
      const count = await invoke<number>("ocr_review_batch", { detectionIds: ids, approve: true, tagPrefix: "creator" });
      showToast(`Approved ${count} creator suggestion(s).`, "success");
      await refreshSettingsView();
    } catch (err) {
      showToast(`Failed to approve creator suggestions: ${String(err)}`, "warn");
    } finally {
      updateSettingsView({ ocrReviewBusy: false });
    }
  });
  window.addEventListener("ms-settings-add-alias", async (event) => {
    if (settingsRune.aliasSaving) return;
    const raw = (event as CustomEvent<{ alias: string; canonical: string }>).detail;
    const alias = (raw?.alias ?? "").trim();
    const canonical = (raw?.canonical ?? "").trim();
    if (!alias || !canonical) {
      showToast("Enter both an OCR alias and a canonical creator name.", "warn");
      return;
    }
    updateSettingsView({ aliasSaving: true });
    try {
      await invoke("ocr_save_creator_alias", { alias, canonical });
      const fromEl = document.getElementById("settings-alias-from");
      const toEl = document.getElementById("settings-alias-to");
      if (fromEl instanceof HTMLInputElement) fromEl.value = "";
      if (toEl instanceof HTMLInputElement) toEl.value = "";
      showToast(`Saved alias ${alias} → ${canonical}.`, "success");
      await refreshSettingsView();
    } catch (err) {
      showToast(`Failed to save alias: ${String(err)}`, "warn");
    } finally {
      updateSettingsView({ aliasSaving: false });
    }
  });
  window.addEventListener("ms-settings-ocr-review", async (event) => {
    if (settingsRune.ocrReviewBusy) return;
    const { id, approve } = (event as CustomEvent<{ id: string; approve: boolean }>).detail;
    updateSettingsView({ ocrReviewBusy: true });
    try {
      await invoke("ocr_review_batch", { detectionIds: [id], approve, tagPrefix: approve ? "creator" : null });
      showToast(approve ? "Approved OCR detection." : "Rejected OCR detection.", "info");
      await refreshSettingsView();
    } catch (err) {
      showToast(`Failed to review OCR detection: ${String(err)}`, "warn");
    } finally {
      updateSettingsView({ ocrReviewBusy: false });
    }
  });
  window.addEventListener("ms-settings-ocr-mode", async (event) => {
    const { mode } = (event as CustomEvent<{ mode: OcrEngineMode }>).detail;
    try {
      const ocrEngine = await invoke<SettingsOcrEngineStatus>("ocr_set_engine_mode", { mode });
      updateSettingsView({ ocrEngine, ocrDownloadError: null });
      window.dispatchEvent(new CustomEvent("ms-ocr-engine-changed", { detail: { status: ocrEngine } }));
    } catch (err) {
      updateSettingsView({ ocrDownloadError: String(err) });
    }
  });
  window.addEventListener("ms-settings-ocr-download", async () => {
    if (settingsRune.ocrDownloading) return;
    updateSettingsView({ ocrDownloading: true, ocrDownloadError: null, ocrDownloadProgress: null });
    window.dispatchEvent(new CustomEvent("ms-ocr-engine-changed", { detail: { downloading: true } }));
    try {
      const ocrEngine = await invoke<SettingsOcrEngineStatus>("ocr_download_models");
      updateSettingsView({ ocrEngine, ocrDownloading: false, ocrDownloadError: null, ocrDownloadProgress: null });
      window.dispatchEvent(new CustomEvent("ms-ocr-engine-changed", { detail: { status: ocrEngine, downloading: false } }));
    } catch (err) {
      updateSettingsView({ ocrDownloading: false, ocrDownloadError: String(err), ocrDownloadProgress: null });
      window.dispatchEvent(new CustomEvent("ms-ocr-engine-changed", { detail: { downloading: false, error: String(err) } }));
    }
  });
  window.addEventListener("ms-settings-vision-mode", async (event) => {
    const { mode } = (event as CustomEvent<{ mode: VisionEngineMode }>).detail;
    try {
      const visionEngine = await invoke<SettingsVisionEngineStatus>("vision_set_engine_mode", { mode });
      updateSettingsView({ visionEngine, visionDownloadError: null });
      window.dispatchEvent(new CustomEvent("ms-vision-engine-changed", { detail: { status: visionEngine } }));
    } catch (err) {
      updateSettingsView({ visionDownloadError: String(err) });
    }
  });
  window.addEventListener("ms-settings-vision-download", async () => {
    if (settingsRune.visionDownloading) return;
    updateSettingsView({ visionDownloading: true, visionDownloadError: null, visionDownloadProgress: null });
    window.dispatchEvent(new CustomEvent("ms-vision-engine-changed", { detail: { downloading: true } }));
    try {
      const visionEngine = await invoke<SettingsVisionEngineStatus>("vision_download_model");
      updateSettingsView({ visionEngine, visionDownloading: false, visionDownloadError: null, visionDownloadProgress: null });
      window.dispatchEvent(new CustomEvent("ms-vision-engine-changed", { detail: { status: visionEngine, downloading: false } }));
    } catch (err) {
      updateSettingsView({ visionDownloading: false, visionDownloadError: String(err), visionDownloadProgress: null });
      window.dispatchEvent(new CustomEvent("ms-vision-engine-changed", { detail: { downloading: false, error: String(err) } }));
    }
  });
  window.addEventListener("ms-settings-face-mode", async (event) => {
    const { mode } = (event as CustomEvent<{ mode: FaceEngineMode }>).detail;
    try {
      const faceEngine = await invoke<SettingsFaceEngineStatus>("faces_set_engine_mode", { mode });
      updateSettingsView({ faceEngine, faceDownloadError: null });
      window.dispatchEvent(new CustomEvent("ms-face-engine-changed", { detail: { status: faceEngine } }));
    } catch (err) {
      updateSettingsView({ faceDownloadError: String(err) });
    }
  });
  window.addEventListener("ms-settings-face-download", async (event) => {
    if (settingsRune.faceDownloading) return;
    const profile = (event as CustomEvent<{ profile?: string }>).detail?.profile ?? settingsRune.faceEngine?.mode ?? null;
    updateSettingsView({ faceDownloading: true, faceDownloadError: null, faceDownloadProgress: null });
    window.dispatchEvent(new CustomEvent("ms-face-engine-changed", { detail: { downloading: true } }));
    try {
      const faceEngine = await invoke<SettingsFaceEngineStatus>("faces_download_models", { profile });
      updateSettingsView({ faceEngine, faceDownloading: false, faceDownloadError: null, faceDownloadProgress: null });
      window.dispatchEvent(new CustomEvent("ms-face-engine-changed", { detail: { status: faceEngine, downloading: false } }));
    } catch (err) {
      updateSettingsView({ faceDownloading: false, faceDownloadError: String(err), faceDownloadProgress: null });
      window.dispatchEvent(new CustomEvent("ms-face-engine-changed", { detail: { downloading: false, error: String(err) } }));
    }
  });
  window.addEventListener("ms-settings-cache-refresh", () => {
    updateSettingsView({ cacheMessage: null });
    void refreshCacheOverview();
  });
  window.addEventListener("ms-settings-cache-toggle", async (event) => {
    const { id, enabled } = (event as CustomEvent<{ id: keyof SettingsCachePreferences; enabled: boolean }>).detail;
    const cur = settingsRune.cacheOverview?.preferences ?? {
      posters: true,
      inline_previews: true,
      storyboards: true,
      analysis_frames: true,
      file_hashes: true,
    };
    const nextPrefs: SettingsCachePreferences = { ...cur, [id]: enabled };
    try {
      const cacheOverview = await invoke<SettingsCacheOverview>("cache_save_preferences", { preferences: nextPrefs });
      updateSettingsView({ cacheOverview, cacheMessage: null });
      if (id === "posters" && !enabled) {
        void invoke("stop_tab_poster_warm").catch(() => {});
      }
    } catch (err) {
      updateSettingsView({ cacheMessage: String(err) });
    }
  });
  window.addEventListener("ms-settings-cache-clear", async (event) => {
    const { id, label } = (event as CustomEvent<{ id: string; label?: string }>).detail;
    if (settingsRune.cacheBusyId !== null) return;
    updateSettingsView({ cacheBusyId: id, cacheMessage: null });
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
  window.addEventListener("ms-settings-cache-clear-all", async () => {
    if (settingsRune.cacheBusyId !== null) return;
    updateSettingsView({ cacheBusyId: "all", cacheMessage: null });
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
  event.listen("catalog_changed", () => { if (state.currentView === "transcode" && state.activeOrgTool === "library") refreshLibrary(); });
  event.listen("duplicates_changed", () => { if (state.currentView === "transcode" && state.activeOrgTool === "catalog_dups") refreshDuplicates(); });
  event.listen<{ state: string; pct: number; phase?: string; done?: number; total?: number; current_file?: string; label?: string }>("catalog_dup_progress", (e) => renderDupScanProgress(e.payload));
  event.listen("tasks_changed", () => { refreshTasksView(); });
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
  invoke("faces_get_enabled")
    .then((en) => {
      const enabled = Boolean(en);
      updateSettingsView({ facesEnabled: enabled });
      window.dispatchEvent(new CustomEvent("ms-faces-enabled-changed", { detail: { enabled } }));
    })
    .catch(() => {});
  invoke<SettingsOcrEngineStatus>("ocr_get_engine_status")
    .then((ocrEngine) => {
      updateSettingsView({ ocrEngine });
      window.dispatchEvent(new CustomEvent("ms-ocr-engine-changed", { detail: { status: ocrEngine } }));
    })
    .catch(() => {});
  invoke<SettingsVisionEngineStatus>("vision_get_engine_status")
    .then((visionEngine) => {
      updateSettingsView({ visionEngine });
      window.dispatchEvent(new CustomEvent("ms-vision-engine-changed", { detail: { status: visionEngine } }));
    })
    .catch(() => {});
  invoke<SettingsFaceEngineStatus>("faces_get_engine_status")
    .then((faceEngine) => {
      updateSettingsView({ faceEngine });
      window.dispatchEvent(new CustomEvent("ms-face-engine-changed", { detail: { status: faceEngine } }));
    })
    .catch(() => {});
  invoke<{ exiftool_path: string | null; par2_path: string | null; ml_worker_path: string | null }>("metadata_check_tools")
    .then((tools) => updateSettingsView({ tools }))
    .catch(() => {});
  invoke<SettingsLlmConfig>("llm_get_config")
    .then((llm) => updateSettingsView({ llm }))
    .catch(() => {});
  invoke<[boolean, boolean]>("get_queue_recovery_settings")
    .then(([autoRetryInterrupted, autoResumeQueue]) => {
      updateSettingsView({ autoRetryInterrupted, autoResumeQueue });
    })
    .catch(() => {});
  invoke<ResourceCatalogStatus>("get_resource_catalog")
    .then((resourceCatalog) => updateSettingsView({ resourceCatalog }))
    .catch(() => {});
  if (state.autoUpdateCheck) {
    setTimeout(() => runUpdateCheck({ silent: true }), 2500);
  }

}
