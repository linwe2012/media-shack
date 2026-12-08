import { isCustomRecipe } from "./setup/recipe";
import type { QueueSettingsPatch } from "./setup/setup-types";
import { asElement, controlChecked, controlValue } from "./dom-controls";
import type { BatchResolveResult, CleanupCandidate, DedupeProgress, FileBatchProgress, ImportProgress, ImportScanResult, MoveByTagResult, ReviewResult, StagedOutputInfo, StartQueueResponse, StatsProgress, TrashBatchResult, TrashPreviewPlan } from "./file-commands";
import type { FrameComparison } from "./preview/preview-types";
import type { EncodeRecipe, RecoveryProgress, TabDedupeGroup } from "./app-domain";
import { MODES as MODE_META, isWorkspaceMode, type WorkspaceMode } from "./chrome/modes";
import { flushSync, mount, unmount } from "svelte";
import { chromeState, defaultActions, showToast, type ModalBody, type ModalButton } from "./chrome/chrome.svelte";
import { settingsView, updateSettingsView, type SettingsModelDownloadProgress, type TagSuggestionRecord } from "./settings-view.svelte";
import { formatBytes as fmtBytes, formatDuration as fmtDuration } from "./format-media";
import type { AppSnapshot, QueueTab, JobRecord, JobProgressEvent, SpeedSample, PreflightReport, CommandArgs, JobDecision, TabOrganizeOverview, OutputConfig, VolumeSpaceInfo, TabWorkspaceMeta, TabJobsPage, TabDedupePage, JobListRow, TabJobRowsPage } from "./app-domain";
import EncodeQueueRows from './EncodeQueueRows.svelte';
import type { EncodeQueueRow, EncodeQueueSurfaceState } from './encode-queue-types';
import { tasksView } from './tasks-view.svelte';
import QueuePageRows from './QueuePageRows.svelte';
import { renderEmptyMediaActionsHtml } from './components/mediaActionsHtml';
import type { QueuePageGroupSummary, QueuePageRow, QueuePageViewState, QueuePageVisibleCols } from './queue-page-types';

export function startApp() {
  const { core, event, dialog, window: tauriWindow } = window.__TAURI__;
  const invoke = core.invoke;
  type AppControlMap = {
    "enc-search-input": HTMLInputElement; "sel-explore-sort": HTMLSelectElement;
    "fr-rule-val": HTMLInputElement; "fr-size-val": HTMLInputElement; "fr-mbps-val": HTMLInputElement; "fr-res-val": HTMLInputElement; "fr-dur-val": HTMLInputElement;
    "col-pop-regex-inp": HTMLInputElement; "col-pop-sinv": HTMLInputElement; "col-pop-res-slider": HTMLInputElement;
    "col-pop-search": HTMLInputElement; "col-pop-num-val": HTMLInputElement; "col-pop-num-unit": HTMLSelectElement; "col-pop-num-apply": HTMLButtonElement;
    "fr-act-add": HTMLButtonElement; "fr-act-deselect": HTMLButtonElement;
    "qp-sel-priority": HTMLSelectElement; "qp-chk-master": HTMLInputElement;
    "mprev-img": HTMLImageElement; "mprev-status": HTMLElement; "mprev-seek": HTMLInputElement; "mprev-time": HTMLElement;
    "org-batch-tag-input": HTMLInputElement; "org-move-tag": HTMLInputElement; "org-move-dest": HTMLInputElement;
    "org-move-preview": HTMLButtonElement; "org-move-exec": HTMLButtonElement;
    "org-move-copy": HTMLInputElement; "org-move-subfolders": HTMLInputElement; "org-move-collision": HTMLSelectElement;
    "rp-deep": HTMLInputElement; "rp-vonly": HTMLInputElement; "rp-timeout": HTMLInputElement;
    "org-ins-tag-inp": HTMLInputElement; "org-ins-preview": HTMLButtonElement;
    "cfg-ded-sha": HTMLInputElement; "cfg-ded-perc": HTMLInputElement; "cfg-ded-perc-pct": HTMLInputElement; "cfg-ded-run": HTMLButtonElement; "cfg-clear-cache": HTMLButtonElement;
    "rp-add-ref": HTMLButtonElement;
    "sel-family": HTMLSelectElement; "sel-variant": HTMLSelectElement; "sel-codec": HTMLSelectElement; "sel-container": HTMLSelectElement;
    "inp-crf": HTMLInputElement; "rng-crf": HTMLInputElement; "sel-tune": HTMLSelectElement; "sel-aq-mode": HTMLSelectElement;
    "chk-ten-bit": HTMLInputElement; "sel-named-preset": HTMLSelectElement; "sel-replace-behavior": HTMLSelectElement;
    "inp-out-template": HTMLInputElement; "inp-out-regex-find": HTMLInputElement; "inp-out-regex-replace": HTMLInputElement;
    "chk-keep-original-later": HTMLInputElement; "sel-cleanup-policy": HTMLSelectElement; "chk-min-savings": HTMLInputElement;
    "inp-min-savings-pct": HTMLInputElement; "inp-min-savings-mb": HTMLInputElement; "sel-priority": HTMLSelectElement;
    "sel-error-policy": HTMLSelectElement; "chk-recursive": HTMLInputElement; "chk-keep-awake": HTMLInputElement; "chk-full-decode": HTMLInputElement;
    "btn-side-review-originals": HTMLButtonElement;
  };
  type SelectorControlMap = { [K in keyof AppControlMap as `#${K}`]: AppControlMap[K] } & {
    ".qp-row-chk": HTMLInputElement;
    "[data-crop-path]": HTMLImageElement;
    "#fr-act-select": HTMLButtonElement;
    "#col-pop-search": HTMLInputElement;
    "#jd-preview": HTMLButtonElement;
    "#tab-inspector-preview": HTMLButtonElement;
    "#rp-add-ref": HTMLButtonElement;
    "#org-ins-tag-add": HTMLButtonElement;
    "#org-ins-tag-inp": HTMLInputElement;
    "#org-del-chk": HTMLInputElement;
    ".org-del-chk": HTMLInputElement;
    ".job-chk": HTMLInputElement;
    "#fr-act-deselect": HTMLButtonElement;
    "#qp-resume": HTMLButtonElement;
    "#org-move-copy": HTMLInputElement;
    "#org-move-subfolders": HTMLInputElement;
    "#org-move-collision": HTMLSelectElement;
    "[data-qp-flt]": HTMLButtonElement;
    "[data-qp-act-sub]": HTMLButtonElement;
    "[data-org-del-id]": HTMLInputElement;
    "[data-ins-dec]": HTMLButtonElement;
  };
  type SelectorResult<S extends string> = S extends keyof SelectorControlMap ? SelectorControlMap[S] : HTMLElement;
  function $<K extends keyof AppControlMap>(id: K): AppControlMap[K] | null;
  function $<T extends HTMLElement = HTMLElement>(id: string): T | null;
  function $(id: string): HTMLElement | null { return document.getElementById(id); }
  const queryHtml = <S extends string>(root: ParentNode, selector: S): SelectorResult<S> | null =>
    root.querySelector(selector) as SelectorResult<S> | null;
  const queryHtmlAll = <S extends string>(root: ParentNode, selector: S): NodeListOf<SelectorResult<S>> =>
    root.querySelectorAll(selector) as NodeListOf<SelectorResult<S>>;
  const queryHtmlAs = <T extends HTMLElement>(root: ParentNode, selector: string): T | null =>
    root.querySelector(selector) as T | null;
  const removePendingJobs = (args: CommandArgs["remove_pending_jobs"]): Promise<void> =>
    invoke<void>("remove_pending_jobs", args);
  const deleteQueueTab = (args: CommandArgs["delete_queue_tab"]): Promise<void> =>
    invoke<void>("delete_queue_tab", args);
  const setJobDecision = (args: CommandArgs["set_job_decision"]): Promise<void> =>
    invoke<void>("set_job_decision", args);
  const isJobDecision = (value: string | null): value is JobDecision =>
    value === "unreviewed" || value === "protected" || value === "compress_balanced" || value === "compress_compact" || value === "repair";
  type SearchMode = "name" | "path" | "regex";
  type TextFilterRule = {
    id: string;
    action: "include" | "exclude";
    target: "any" | "name" | "path";
    mode: "text" | "regex";
    value: string;
  };
  type EncodeColumn = "file" | "codec" | "res" | "duration" | "size" | "bitrate" | "target" | "status";
  type EncodeFilters = {
    search: string;
    searchMode: SearchMode;
    searchInvert: boolean;
    textRules: TextFilterRule[];
    textIncludeMatch: "all" | "any";
    codec: string;
    selectedCodecs: Set<string>;
    resOp: "ge" | "lt"; resHeight: number;
    durOp: "ge" | "lt"; durSecs: number; durUnit: "s" | "m" | "h";
    sizeOp: "ge" | "lt"; minMb: number; sizeUnit: string;
    bitrateOp: "ge" | "lt"; minMbps: number;
    target: string; status: string;
  };

  // =========================================================================
  // 1. STATE & CONSTANTS
  // =========================================================================
  let snapshot: AppSnapshot | null = null;
  // Rebuilt once per snapshot. Queue rows consult these O(1) indexes instead
  // of scanning every job in every other tab during each table render.
  let protectedSourceSet = new Set<string>();
  let sharedSourceQueue = new Map<string, Map<string, string>>();
  let encodeJobsById = new Map<string, JobRecord>();
  let renderedEncodeJobs: JobRecord[] = [];
  let renderedEncodeAllJobs: JobRecord[] = [];
  let encodeRowsController: { update: (next: EncodeQueueSurfaceState) => void; updateVisibility: (visibleIds: Set<string>, state: EncodeQueueSurfaceState) => void; updateSelection: (id: string, checked: boolean) => void; updateMasterSelection: (all: boolean, some: boolean) => void; updateSelected: (id: string) => void; updateRow: (id: string, patch: Partial<EncodeQueueRow>) => void; getTable: () => HTMLTableElement | null; updateProgress: (id: string, progress: EncodeQueueRow['progress']) => void } | null = null;
  let encodeRowsQueueId: string | null = null;
  let encodeRowsCompact: boolean | null = null;
  let encodeRowsIsVirtual = false;
  let encodeRowsCache: { snapshotJobs: JobRecord[] | null; queueId: string; compact: boolean; sortKey: string; rows: EncodeQueueRow[] } | null = null;
  let selectedJobId: string | null = null;
  let sidebarOpen = true;
  let sidebarMode: "setup" | "job" = "setup";
  let exploreFilterMode: "all" | "unreviewed" | "compress" | "protected" | "repair" = "all";
  let sortMode: "manual" | "largest" | "bitrate" = "manual";
  let encodeSort: { col: EncodeColumn | null; dir: "asc" | "desc" } = { col: null, dir: "desc" };
  let persistedTabFilters: Record<string, unknown> = {};
  let filtersHydratedFromDb = false;
  let appliedFilterTabId: string | null = null;
  let lastSavedFilterSigByTab = new Map<string, string>();
  let saveTabFiltersTimer: ReturnType<typeof setTimeout> | null = null;
  let liveSpeedJobId: string | null = null;
  let liveSpeedHistory: SpeedSample[] = [];
  let telemetryChartMetric = "speed"; // "speed" | "ratio" | "compare"
  let telemetryChartExpanded = false;
  let telemetryDetailsExpanded = false;
  let telemetrySelectedJobId: string | null = null;
  let lastPreflightReport: PreflightReport | null = null;
  let lastPreflightKey = "";
  let preflightTimer: ReturnType<typeof setTimeout> | null = null;

  function defaultOutputConfig(): OutputConfig {
    return {
      mode: "template_folder",
      replace_behavior: "auto_delete_original",
      path_template: null,
      regex_find: null,
      regex_replace: null,
      early_abort_enabled: false,
      early_abort_check_pct: 10,
      early_abort_min_savings_pct: 10,
    };
  }
  function isPublishRecoverableJob(j: JobRecord): boolean {
    if (!j || j.status === "canceled") return false;
    return Boolean(j.staged_path || j.error_stage === "publishing" || j.error_stage === "confirm_replace");
  }
  function knownJobOutputBytes(j: JobRecord): number {
    return Number(j?.output_bytes || j?.staged_bytes || 0);
  }
  function errorGroupKey(j: JobRecord): string {
    if (!j) return "";
    return `${j.error_stage || j.status || ""}::${(j.error_message || "").trim()}`;
  }
  const encodeFilters: EncodeFilters = {
    search: "",
    searchMode: "name", // "name" | "path" | "regex"
    searchInvert: false,
    textRules: [],
    textIncludeMatch: "all",
    codec: "all",
    selectedCodecs: new Set<string>(),
    resOp: "ge",
    resHeight: 0,
    durOp: "ge",
    durSecs: 0,
    durUnit: "m",
    sizeOp: "ge",
    minMb: 0,
    sizeUnit: "GB",
    bitrateOp: "ge",
    minMbps: 0,
    target: "all",
    status: "all",
  };
  let nextTextRuleSeq = 1;
  const frRuleDraft: { action: "include" | "exclude"; target: "any" | "name" | "path"; mode: "text" | "regex"; value: string } = {
    action: "include",
    target: "any",
    mode: "text",
    value: "",
  };
  let activeColPopover: HTMLElement | null = null;
  let dedupeAlsoSha256 = true;
  let dedupePerceptual = true;
  const DEFAULT_DEDUPE_PERCEPTUAL_PCT = 88;
  let dedupePerceptualPct = (() => {
    const raw = Number(localStorage.getItem("ms_dedupe_perceptual_pct") ?? DEFAULT_DEDUPE_PERCEPTUAL_PCT);
    return Number.isFinite(raw) ? Math.max(60, Math.min(99, Math.round(raw))) : DEFAULT_DEDUPE_PERCEPTUAL_PCT;
  })();
  const dedupeScanningQueues = new Set<string>();
  const importScanByQueue = new Map<string, { queueId: string; queueName: string; progress: ImportProgress | null }>();
  let activeImportScanQueueId: string | null = null;
  type OrganizeSideTab = "largest" | "duplicates" | "watermarks" | "faces" | "folder" | "library" | "catalog_dups" | "batch" | "catalog_people" | "integrity" | "tasks";
  let organizeSideTab: OrganizeSideTab = "largest";
  let organizeSidebarCollapsed = (() => {
    try { return localStorage.getItem("ms_org_sidebar_collapsed") === "1"; } catch { return false; }
  })();
  let activeEmbeddedTool: OrganizeSideTab | null = null;
  let organizeOverview: TabOrganizeOverview | null = null;
  let organizeOverviewQueueId: string | null = null;
  let orgPageQueueId: string | null = null;
  const orgPageByTab: Record<string, number> = { largest: 0, duplicates: 0, watermarks: 0 };
  type PagedJobsCache = {
    queueId: string;
    sortBy: string;
    sortDesc: boolean;
    search: string;
    items: JobRecord[];
    totalCount: number;
    totalBytes: number;
    loading: boolean;
    exhausted: boolean;
  };
  const pagedJobsByKey = new Map<string, PagedJobsCache>();
  type PagedDedupeCache = {
    queueId: string;
    groups: TabDedupeGroup[];
    totalGroups: number;
    recommendedCount: number;
    recommendedBytes: number;
    loading: boolean;
    exhausted: boolean;
  };
  let pagedDedupeCache: PagedDedupeCache | null = null;
  const orgBulkBytesByQueue = new Map<string, number>();
  const orgItemBytesByQueue = new Map<string, Map<string, number>>();
  let activeLoadMoreObserver: IntersectionObserver | null = null;
  let encodeLoadMoreObserver: IntersectionObserver | null = null;

  function resetPagedCachesForSnapshot() {
    pagedJobsByKey.clear();
    pagedDedupeCache = null;
    if (activeLoadMoreObserver) {
      activeLoadMoreObserver.disconnect();
      activeLoadMoreObserver = null;
    }
    if (encodeLoadMoreObserver) {
      encodeLoadMoreObserver.disconnect();
      encodeLoadMoreObserver = null;
    }
  }

  function getOrgItemBytesMap(qid = activeQueue()?.id): Map<string, number> {
    if (!qid) return new Map<string, number>();
    let m = orgItemBytesByQueue.get(qid);
    if (!m) {
      m = new Map<string, number>();
      orgItemBytesByQueue.set(qid, m);
    }
    return m;
  }

  function computeOrgSelectedBytes(qid: string, orgSel: Set<string>, jobById: Map<string, JobRecord>): number {
    if (orgSel.size === 0) return 0;
    const bulk = orgBulkBytesByQueue.get(qid);
    if (bulk !== undefined && bulk > 0) return bulk;
    const itemBytes = getOrgItemBytesMap(qid);
    let total = 0;
    for (const jid of orgSel) {
      total += jobById.get(jid)?.input_bytes ?? itemBytes.get(jid) ?? 0;
    }
    return total;
  }

  function attachLoadMoreObserver(sentinelEl: HTMLElement | null, onLoadMore: () => void, isEncode = false) {
    if (isEncode) {
      if (encodeLoadMoreObserver) {
        encodeLoadMoreObserver.disconnect();
        encodeLoadMoreObserver = null;
      }
    } else if (activeLoadMoreObserver) {
      activeLoadMoreObserver.disconnect();
      activeLoadMoreObserver = null;
    }
    if (!sentinelEl || typeof IntersectionObserver === "undefined") return;
    const root = document.querySelector<HTMLElement>(".ws-main") || null;
    const obs = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting)) {
          onLoadMore();
        }
      },
      { root, rootMargin: "320px 0px" }
    );
    obs.observe(sentinelEl);
    if (isEncode) encodeLoadMoreObserver = obs;
    else activeLoadMoreObserver = obs;
  }

  const scrollPosBySubtab = new Map<string, number>();
  let lastScrollKey: string | null = null;
  let isRestoringScroll = false;
  let scrollTrackerBound = false;

  function currentScrollKey(q: QueueTab | null): string | null {
    if (!q) return null;
    const mode = activeMode(q);
    if (mode === "encode") return `${q.id}:encode:${activeEncodeSubView(q)}`;
    if (mode === "organize") return `${q.id}:organize:${organizeSideTab}`;
    if (mode === "explore") return `${q.id}:explore:${exploreViewMode}`;
    return `${q.id}:${mode}`;
  }

  const ENCODE_VIRTUAL_ROW_H = 52;
  const ENCODE_VIRTUAL_HEADER_H = 34;
  const ENCODE_VIRTUAL_MAX_H = 12_000_000;
  const ENCODE_VIRTUAL_OVERSCAN = 6;
  const ENCODE_VIRTUAL_CHUNK = 4;
  const ORG_LARGEST_ROW_H = 52;
  const ORG_LARGEST_OVERSCAN = 10;
  const rescanningQueues = new Set<string>();
  let virtualScrollRaf: number | null = null;
  let virtualForceNext = false;
  let lastEncodeVirtualRange: { queueId: string; start: number; end: number; total: number; topPx: number; mode: 'list' | 'gallery'; cols: number } | null = null;
  let lastOrgLargestVirtualRange: { queueId: string; start: number; end: number; total: number } | null = null;

  function scheduleVirtualWindowRender(force = false) {
    if (force) virtualForceNext = true;
    if (virtualScrollRaf !== null) return;
    virtualScrollRaf = requestAnimationFrame(() => {
      virtualScrollRaf = null;
      const doForce = virtualForceNext;
      virtualForceNext = false;
      updateActiveVirtualWindow(doForce);
    });
  }

  let queueRowsScrollBound = false;

  function getScrollContainerForKey(key: string | null): HTMLElement | null {
    if (key && key.endsWith(":encode:list")) {
      return $("queue-rows") || document.querySelector<HTMLElement>(".ws-main");
    }
    if (key && key.endsWith(":encode:queue")) {
      return $("qp-table-wrap") || document.querySelector<HTMLElement>(".ws-main");
    }
    return document.querySelector<HTMLElement>(".ws-main");
  }

  function bindWorkspaceScrollTracker() {
    const wsMain = document.querySelector<HTMLElement>(".ws-main");
    if (wsMain && !scrollTrackerBound) {
      scrollTrackerBound = true;
      wsMain.addEventListener(
        "scroll",
        () => {
          if (!isRestoringScroll && lastScrollKey && !lastScrollKey.endsWith(":encode:list") && !lastScrollKey.endsWith(":encode:queue")) {
            scrollPosBySubtab.set(lastScrollKey, wsMain.scrollTop);
          }
          scheduleVirtualWindowRender(false);
        },
        { passive: true }
      );
    }
    const queueRowsEl = $("queue-rows");
    if (queueRowsEl && !queueRowsScrollBound) {
      queueRowsScrollBound = true;
      queueRowsEl.addEventListener(
        "scroll",
        () => {
          if (!isRestoringScroll && lastScrollKey && lastScrollKey.endsWith(":encode:list")) {
            scrollPosBySubtab.set(lastScrollKey, queueRowsEl.scrollTop);
          }
          scheduleVirtualWindowRender(false);
        },
        { passive: true }
      );
      if (typeof ResizeObserver !== "undefined") {
        const ro = new ResizeObserver(() => {
          if (encodeViewMode === "gallery") scheduleVirtualWindowRender(true);
        });
        ro.observe(queueRowsEl);
      }
    }
    const qpWrapEl = $("qp-table-wrap");
    if (qpWrapEl && !qpWrapEl.dataset.scrollTracked) {
      qpWrapEl.dataset.scrollTracked = "1";
      qpWrapEl.addEventListener(
        "scroll",
        () => {
          if (!isRestoringScroll && lastScrollKey && lastScrollKey.endsWith(":encode:queue")) {
            scrollPosBySubtab.set(lastScrollKey, qpWrapEl.scrollTop);
          }
        },
        { passive: true }
      );
    }
  }

  function saveCurrentSubtabScroll() {
    if (isRestoringScroll || !lastScrollKey) return;
    const el = getScrollContainerForKey(lastScrollKey);
    if (!el) return;
    scrollPosBySubtab.set(lastScrollKey, el.scrollTop);
  }

  function restoreSubtabScrollIfChanged(q: QueueTab | null) {
    bindWorkspaceScrollTracker();
    const nextKey = currentScrollKey(q);
    if (!nextKey || nextKey === lastScrollKey) return;
    lastScrollKey = nextKey;
    const targetTop = scrollPosBySubtab.get(nextKey) ?? 0;
    const el0 = getScrollContainerForKey(nextKey);
    if (!el0) return;
    isRestoringScroll = true;
    el0.scrollTop = targetTop;
    scheduleVirtualWindowRender(true);
    requestAnimationFrame(() => {
      const el1 = getScrollContainerForKey(nextKey);
      if (el1 && lastScrollKey === nextKey) el1.scrollTop = targetTop;
      scheduleVirtualWindowRender(true);
      requestAnimationFrame(() => {
        const el2 = getScrollContainerForKey(nextKey);
        if (el2 && lastScrollKey === nextKey) el2.scrollTop = targetTop;
        isRestoringScroll = false;
        scheduleVirtualWindowRender(true);
      });
    });
  }

  type BgTabBuffer = {
    queueId: string;
    totalCount: number;
    totalBytes: number;
    jobs: JobRecord[];
    jobsSlots: (JobRecord | undefined)[];
    jobsLoadedCount: number;
    jobsInFlightOffsets: Set<number>;
    jobsById: Map<string, JobRecord>;
    largestSorted: JobRecord[] | null;
    largestSlots: (JobRecord | undefined)[];
    largestLoadedCount: number;
    largestInFlightOffsets: Set<number>;
    dedupeGroups: TabDedupeGroup[];
    dedupeById: Set<string>;
    totalDedupeGroups: number;
    dedupeRecommendedCount: number;
    dedupeRecommendedBytes: number;
    jobsDone: boolean;
    dedupeDone: boolean;
    running: boolean;
    cancelled: boolean;
  };
  const bgBuffersByQueue = new Map<string, BgTabBuffer>();
  const displayLimitByKey = new Map<string, number>();

  function getDisplayLimit(key: string, defaultLimit: number): number {
    return displayLimitByKey.get(key) ?? defaultLimit;
  }

  function bumpDisplayLimit(key: string, defaultLimit: number, step: number, maxLimit: number): number {
    const cur = displayLimitByKey.get(key) ?? defaultLimit;
    const next = Math.min(maxLimit, cur + step);
    displayLimitByKey.set(key, next);
    return next;
  }

  function getLoadedJobsFromBuffer(buf: BgTabBuffer): JobRecord[] {
    const out: JobRecord[] = [];
    for (let i = 0; i < buf.jobsSlots.length; i++) {
      const it = buf.jobsSlots[i];
      if (it) out.push(it);
    }
    return out;
  }

  type LightweightJobRecord = JobRecord & { _lightweight?: boolean };
  const jobDetailInFlight = new Set<string>();

  function hydrateJobListRow(r: JobListRow): LightweightJobRecord {
    const hasProbe = Boolean(r.video_codec || r.video_width || r.video_height || (r.duration_secs && r.duration_secs > 0) || (r.bitrate_bps && r.bitrate_bps > 0));
    const probe = hasProbe ? {
      format: {
        format_name: "",
        duration_secs: r.duration_secs ?? null,
        size_bytes: r.input_bytes,
        bit_rate: r.bitrate_bps ?? null,
        tags: {},
      },
      streams: r.video_codec || r.video_width || r.video_height ? [{
        index: 0,
        codec_type: "video",
        codec_name: r.video_codec || "",
        width: r.video_width ?? null,
        height: r.video_height ?? null,
        duration_secs: r.duration_secs ?? null,
        bit_rate: r.bitrate_bps ?? null,
        disposition: { attached_pic: false },
        tags: {},
      }] : [],
      chapters: [],
    } : null;
    return {
      id: r.id,
      queue_id: r.queue_id,
      batch_id: r.batch_id,
      position: r.position,
      source_path: r.source_path,
      source_rel_path: r.source_rel_path,
      destination_path: r.destination_path,
      status: r.status,
      status_reason: r.status_reason ?? null,
      input_bytes: r.input_bytes,
      output_bytes: r.output_bytes ?? null,
      error_stage: r.error_stage ?? null,
      error_message: r.error_message ?? null,
      encode_elapsed_secs: r.encode_elapsed_secs ?? null,
      probe,
      recipe: snapshot?.queues?.find((q) => q.id === r.queue_id)?.recipe || {
        family: "archive",
        codec: "hevc",
        crf: 24,
        container: "mp4",
        effort: "medium",
        ten_bit: false,
      },
      compat_overrides: {},
      _lightweight: true,
    } as unknown as LightweightJobRecord;
  }

  async function ensureFullJobDetailLoaded(jobId: string) {
    if (!jobId || jobDetailInFlight.has(jobId)) return;
    const q = activeQueue();
    const buf = q ? bgBuffersByQueue.get(q.id) : null;
    const existing = (encodeJobsById.get(jobId) || buf?.jobsById.get(jobId)) as LightweightJobRecord | undefined;
    if (!existing || !existing._lightweight) return;
    jobDetailInFlight.add(jobId);
    try {
      const full = await invoke<JobRecord | null>("get_job_detail", { jobId });
      if (!full) return;
      encodeJobsById.set(jobId, full);
      if (buf) {
        buf.jobsById.set(jobId, full);
        for (let i = 0; i < buf.jobsSlots.length; i++) {
          if (buf.jobsSlots[i]?.id === jobId) { buf.jobsSlots[i] = full; break; }
        }
        for (let i = 0; i < buf.largestSlots.length; i++) {
          if (buf.largestSlots[i]?.id === jobId) { buf.largestSlots[i] = full; break; }
        }
      }
      if (selectedJobId === jobId) renderSidebar();
      if (expandedJobIds.has(jobId)) scheduleVirtualWindowRender(true);
    } catch {
      // Ignore transient detail fetch error.
    } finally {
      jobDetailInFlight.delete(jobId);
    }
  }

  function storeJobRowsPageInBuffer(buf: BgTabBuffer, offset: number, page: TabJobRowsPage) {
    buf.totalCount = page.total_count;
    buf.totalBytes = page.total_bytes;
    if (buf.jobsSlots.length !== page.total_count) {
      buf.jobsSlots.length = page.total_count;
    }
    let added = 0;
    for (let i = 0; i < page.items.length; i++) {
      const idx = offset + i;
      const raw = page.items[i];
      const prev = buf.jobsById.get(raw.id) as LightweightJobRecord | undefined;
      const fresh = hydrateJobListRow(raw);
      const keepFullPrev = Boolean(
        prev && !prev._lightweight
          && (prev.probe || !fresh.probe)
          && prev.status === fresh.status
          && prev.status_reason === fresh.status_reason
          && prev.error_message === fresh.error_message
      );
      const it = keepFullPrev ? prev! : fresh;
      if (idx < buf.totalCount) {
        if (buf.jobsSlots[idx] === undefined) {
          buf.jobsLoadedCount++;
          added++;
        }
        buf.jobsSlots[idx] = it;
      }
      if (!prev) {
        buf.jobs.push(it);
      }
      buf.jobsById.set(it.id, it);
    }
    if (added > 0) {
      buf.largestSorted = null;
    }
    if (buf.totalCount === 0 || buf.jobsLoadedCount >= buf.totalCount) {
      buf.jobsDone = true;
    }
  }

  function storeLargestRowsPageInBuffer(buf: BgTabBuffer, offset: number, page: TabJobRowsPage) {
    buf.totalCount = page.total_count;
    buf.totalBytes = page.total_bytes;
    if (buf.largestSlots.length !== page.total_count) {
      buf.largestSlots.length = page.total_count;
    }
    for (let i = 0; i < page.items.length; i++) {
      const idx = offset + i;
      const raw = page.items[i];
      const prev = buf.jobsById.get(raw.id) as LightweightJobRecord | undefined;
      const fresh = hydrateJobListRow(raw);
      const keepFullPrev = Boolean(
        prev && !prev._lightweight
          && (prev.probe || !fresh.probe)
          && prev.status === fresh.status
          && prev.status_reason === fresh.status_reason
          && prev.error_message === fresh.error_message
      );
      const it = keepFullPrev ? prev! : fresh;
      if (idx < buf.totalCount) {
        if (buf.largestSlots[idx] === undefined) {
          buf.largestLoadedCount++;
        }
        buf.largestSlots[idx] = it;
      }
      buf.jobsById.set(it.id, it);
    }
  }

  function currentBgLoadingText(): string {
    const q = activeQueue();
    if (!q || !snapshot?.jobs_paged || q.id !== snapshot.active_queue_id) return "";
    const buf = bgBuffersByQueue.get(q.id);
    if (!buf || buf.cancelled) return "";
    if (!buf.jobsDone && buf.jobsLoadedCount < buf.totalCount) {
      return `Loading ${buf.jobsLoadedCount.toLocaleString()} / ${buf.totalCount.toLocaleString()} items…`;
    }
    if (!buf.dedupeDone && buf.dedupeGroups.length < buf.totalDedupeGroups) {
      return `Loading ${buf.dedupeGroups.length.toLocaleString()} / ${buf.totalDedupeGroups.toLocaleString()} duplicate groups…`;
    }
    return "";
  }

  function updateBgLoadingIndicator() {
    const text = currentBgLoadingText();
    if (chromeState.footer.bgLoadingText !== text) {
      chromeState.footer.bgLoadingText = text;
    }
    const q = activeQueue();
    if (!q) return;
    const buf = bgBuffersByQueue.get(q.id);
    if (!buf) return;
    const encMeta = $("encode-bg-meta");
    if (encMeta) {
      encMeta.textContent = buf.jobsDone
        ? `All ${buf.jobsLoadedCount.toLocaleString()} cached in memory`
        : `Loading in background: ${buf.jobsLoadedCount.toLocaleString()} / ${buf.totalCount.toLocaleString()}`;
    }
    const orgMeta = $("org-bg-meta");
    if (orgMeta) {
      if (organizeSideTab === "duplicates") {
        orgMeta.textContent = buf.dedupeDone
          ? `All ${buf.dedupeGroups.length.toLocaleString()} cached in memory`
          : `Loading in background: ${buf.dedupeGroups.length.toLocaleString()} / ${buf.totalDedupeGroups.toLocaleString()}`;
      } else {
        orgMeta.textContent = buf.jobsDone
          ? `All ${buf.jobsLoadedCount.toLocaleString()} cached in memory`
          : `Loading in background: ${buf.jobsLoadedCount.toLocaleString()} / ${buf.totalCount.toLocaleString()}`;
      }
    }
  }

  async function ensureJobsWindowLoaded(buf: BgTabBuffer, startIdx: number, endIdx: number) {
    if (buf.cancelled || buf.jobsDone) return;
    const pageSize = 500;
    const firstPage = Math.floor(Math.max(0, startIdx) / pageSize) * pageSize;
    const lastPage = Math.floor(Math.max(0, endIdx - 1) / pageSize) * pageSize;
    for (let pageStart = firstPage; pageStart <= lastPage; pageStart += pageSize) {
      if (pageStart >= buf.totalCount || buf.jobsInFlightOffsets.has(pageStart)) continue;
      const pageEnd = Math.min(buf.totalCount, pageStart + pageSize);
      let hasMissing = false;
      for (let i = pageStart; i < pageEnd; i++) {
        if (buf.jobsSlots[i] === undefined) { hasMissing = true; break; }
      }
      if (!hasMissing) continue;
      buf.jobsInFlightOffsets.add(pageStart);
      void (async () => {
        try {
          const page = await invoke<TabJobRowsPage>("get_tab_job_rows_page", {
            queueId: buf.queueId,
            sortBy: "position",
            sortDesc: false,
            search: null,
            offset: pageStart,
            limit: pageSize,
          });
          if (buf.cancelled) return;
          storeJobRowsPageInBuffer(buf, pageStart, page);
          updateBgLoadingIndicator();
          scheduleVirtualWindowRender(true);
        } catch {
          // Ignore transient IPC error; user can scroll again or background prefetch will retry.
        } finally {
          buf.jobsInFlightOffsets.delete(pageStart);
        }
      })();
    }
  }

  async function ensureLargestWindowLoaded(buf: BgTabBuffer, startIdx: number, endIdx: number) {
    if (buf.cancelled || buf.largestLoadedCount >= buf.totalCount) return;
    const pageSize = 500;
    const firstPage = Math.floor(Math.max(0, startIdx) / pageSize) * pageSize;
    const lastPage = Math.floor(Math.max(0, endIdx - 1) / pageSize) * pageSize;
    for (let pageStart = firstPage; pageStart <= lastPage; pageStart += pageSize) {
      if (pageStart >= buf.totalCount || buf.largestInFlightOffsets.has(pageStart)) continue;
      const pageEnd = Math.min(buf.totalCount, pageStart + pageSize);
      let hasMissing = false;
      for (let i = pageStart; i < pageEnd; i++) {
        if (buf.largestSlots[i] === undefined) { hasMissing = true; break; }
      }
      if (!hasMissing) continue;
      buf.largestInFlightOffsets.add(pageStart);
      void (async () => {
        try {
          const page = await invoke<TabJobRowsPage>("get_tab_job_rows_page", {
            queueId: buf.queueId,
            sortBy: "size",
            sortDesc: true,
            search: null,
            offset: pageStart,
            limit: pageSize,
          });
          if (buf.cancelled) return;
          storeLargestRowsPageInBuffer(buf, pageStart, page);
          scheduleVirtualWindowRender(true);
        } catch {
          // Ignore transient IPC error.
        } finally {
          buf.largestInFlightOffsets.delete(pageStart);
        }
      })();
    }
  }

  async function startBackgroundPrefetch(buf: BgTabBuffer) {
    if (buf.running || buf.cancelled) return;
    buf.running = true;
    updateBgLoadingIndicator();
    try {
      const batchSize = 5000;
      const visiblePageSize = 500;
      let cursor = 0;
      while (!buf.cancelled && !buf.jobsDone && cursor < buf.totalCount) {
        const batchEnd = Math.min(buf.totalCount, cursor + batchSize);
        let hasMissing = false;
        let overlapsVisibleInFlight = false;
        for (let i = cursor; i < batchEnd; i++) {
          if (buf.jobsSlots[i] === undefined) { hasMissing = true; break; }
        }
        if (!hasMissing) {
          cursor = batchEnd;
          continue;
        }
        for (let p = Math.floor(cursor / visiblePageSize) * visiblePageSize; p < batchEnd; p += visiblePageSize) {
          if (buf.jobsInFlightOffsets.has(p)) { overlapsVisibleInFlight = true; break; }
        }
        if (overlapsVisibleInFlight) {
          await new Promise((r) => setTimeout(r, 40));
          continue;
        }
        const claimedOffsets: number[] = [];
        for (let p = Math.floor(cursor / visiblePageSize) * visiblePageSize; p < batchEnd; p += visiblePageSize) {
          buf.jobsInFlightOffsets.add(p);
          claimedOffsets.push(p);
        }
        try {
          const page = await invoke<TabJobRowsPage>("get_tab_job_rows_page", {
            queueId: buf.queueId,
            sortBy: "position",
            sortDesc: false,
            search: null,
            offset: cursor,
            limit: batchSize,
          });
          if (buf.cancelled) break;
          storeJobRowsPageInBuffer(buf, cursor, page);
          updateBgLoadingIndicator();
          if (lastEncodeVirtualRange && lastEncodeVirtualRange.queueId === buf.queueId && cursor < lastEncodeVirtualRange.end && batchEnd > lastEncodeVirtualRange.start) {
            scheduleVirtualWindowRender(true);
          }
          if (page.items.length === 0) {
            buf.jobsDone = true;
            break;
          }
        } finally {
          for (const p of claimedOffsets) buf.jobsInFlightOffsets.delete(p);
        }
        cursor = batchEnd;
        if (!buf.jobsDone && !buf.cancelled) {
          await new Promise((r) => setTimeout(r, 15));
        }
      }
      if (!buf.cancelled && buf.jobsLoadedCount >= buf.totalCount) {
        buf.jobsDone = true;
      }
      if (!buf.cancelled && buf.jobsDone) {
        const aq = activeQueue();
        if (aq && aq.id === buf.queueId && activeMode(aq) === "explore") {
          renderExploreView(aq, activeQueueJobs());
        }
      }
      if (!buf.cancelled && buf.jobsDone && buf.largestLoadedCount < buf.totalCount) {
        const sorted = getLoadedJobsFromBuffer(buf).sort((a, b) => (b.input_bytes || 0) - (a.input_bytes || 0));
        buf.largestSorted = sorted;
        buf.largestSlots = sorted;
        buf.largestLoadedCount = sorted.length;
        if (lastOrgLargestVirtualRange && lastOrgLargestVirtualRange.queueId === buf.queueId) {
          scheduleVirtualWindowRender(true);
        }
      }
      const queueTab = snapshot?.queues.find((q) => q.id === buf.queueId) ?? null;
      const shouldPrefetchDedupe = queueTab ? activeMode(queueTab) === "organize" : false;
      while (shouldPrefetchDedupe && !buf.cancelled && !buf.dedupeDone) {
        if (buf.dedupeGroups.length >= buf.totalDedupeGroups) {
          buf.dedupeDone = true;
          break;
        }
        const page = await invoke<TabDedupePage>("get_tab_dedupe_page", {
          queueId: buf.queueId,
          offset: buf.dedupeGroups.length,
          limit: 500,
        });
        if (buf.cancelled) break;
        for (const g of page.groups) {
          if (!buf.dedupeById.has(g.id)) {
            buf.dedupeGroups.push(g);
            buf.dedupeById.add(g.id);
          }
        }
        buf.totalDedupeGroups = page.total_groups;
        buf.dedupeRecommendedCount = page.recommended_count;
        buf.dedupeRecommendedBytes = page.recommended_bytes;
        if (page.groups.length === 0 || buf.dedupeGroups.length >= page.total_groups) {
          buf.dedupeDone = true;
        }
        updateBgLoadingIndicator();
        if (!buf.dedupeDone && !buf.cancelled) {
          await new Promise((r) => setTimeout(r, 25));
        }
      }
    } catch {
      // Silently pause background prefetch on transient IPC errors; on-demand paging remains available.
    } finally {
      buf.running = false;
      updateBgLoadingIndicator();
    }
  }

  function syncBgBufferFromSnapshot() {
    if (!snapshot || !snapshot.jobs_paged) {
      for (const b of bgBuffersByQueue.values()) {
        b.cancelled = true;
      }
      updateBgLoadingIndicator();
      return;
    }
    const qId = snapshot.active_queue_id;
    if (!qId) {
      updateBgLoadingIndicator();
      return;
    }
    for (const b of bgBuffersByQueue.values()) {
      if (b.queueId !== qId) b.cancelled = true;
    }
    const snapJobs = snapshot.jobs.filter((j) => j.queue_id === qId);
    const summary = snapshot.tab_job_summaries?.[qId];
    const totalCount = summary ? summary.total_count : snapJobs.length;
    const totalBytes = summary ? summary.total_bytes : snapJobs.reduce((a, b) => a + (b.input_bytes || 0), 0);
    const snapDedupe = snapshot.tab_dedupe_groups?.[qId] ?? [];
    const totalDedupeGroups = snapshot.dedupe_group_count ?? snapDedupe.length;
    const dedupeRecommendedCount = snapshot.dedupe_recommended_count ?? 0;
    const dedupeRecommendedBytes = snapshot.dedupe_recommended_bytes ?? 0;

    let buf = bgBuffersByQueue.get(qId);
    if (buf && !buf.cancelled && buf.totalCount === totalCount && buf.totalBytes === totalBytes) {
      for (let i = 0; i < snapJobs.length; i++) {
        const j = snapJobs[i];
        const existing = buf.jobsById.get(j.id) as LightweightJobRecord | undefined;
        if (existing) {
          Object.assign(existing, j);
          delete existing._lightweight;
        } else {
          if (i < buf.totalCount && buf.jobsSlots[i] === undefined) {
            buf.jobsSlots[i] = j;
            buf.jobsLoadedCount++;
          }
          buf.jobs.push(j);
          buf.jobsById.set(j.id, j);
          buf.largestSorted = null;
        }
      }
      if (totalDedupeGroups !== buf.totalDedupeGroups) {
        buf.totalDedupeGroups = totalDedupeGroups;
        buf.dedupeDone = buf.dedupeGroups.length >= totalDedupeGroups;
      }
      buf.dedupeRecommendedCount = dedupeRecommendedCount;
      buf.dedupeRecommendedBytes = dedupeRecommendedBytes;
    } else {
      const jobsCopy = snapJobs.slice();
      const jobsSlots = new Array<JobRecord | undefined>(totalCount);
      for (let i = 0; i < jobsCopy.length && i < totalCount; i++) {
        jobsSlots[i] = jobsCopy[i];
      }
      const largestSlots = new Array<JobRecord | undefined>(totalCount);
      const jobsById = new Map<string, JobRecord>(jobsCopy.map((j) => [j.id, j]));
      const dedupeCopy = snapDedupe.slice();
      const dedupeById = new Set<string>(dedupeCopy.map((g) => g.id));
      buf = {
        queueId: qId,
        totalCount,
        totalBytes,
        jobs: jobsCopy,
        jobsSlots,
        jobsLoadedCount: Math.min(jobsCopy.length, totalCount),
        jobsInFlightOffsets: new Set<number>(),
        jobsById,
        largestSorted: null,
        largestSlots,
        largestLoadedCount: 0,
        largestInFlightOffsets: new Set<number>(),
        dedupeGroups: dedupeCopy,
        dedupeById,
        totalDedupeGroups,
        dedupeRecommendedCount,
        dedupeRecommendedBytes,
        jobsDone: jobsCopy.length >= totalCount,
        dedupeDone: dedupeCopy.length >= totalDedupeGroups,
        running: false,
        cancelled: false,
      };
      bgBuffersByQueue.set(qId, buf);
      lastEncodeVirtualRange = null;
      lastOrgLargestVirtualRange = null;
    }
    updateBgLoadingIndicator();
    if (!buf.running && (!buf.jobsDone || !buf.dedupeDone)) {
      void startBackgroundPrefetch(buf);
    }
  }
  let latestTasksCount = 0;
  let catalogFacesEnabled = false;
  const EMBEDDED_ORG_PANELS = {
    library: "view-library",
    catalog_dups: "view-duplicates",
    batch: "view-organize",
    catalog_people: "view-people",
    integrity: "view-repair",
    tasks: "view-tasks",
  };
  const ocrScanningQueues = new Set<string>();
  const faceScanningQueues = new Set<string>();
  const tagSuggestingQueues = new Set<string>();
  const tabTagSuggestionsByQueue = new Map<string, TagSuggestionRecord[]>();
  const tabDedupeProgressByQueue = new Map<string, DedupeProgress>(); // queue_id -> { phase, done, total, pct, current_file }
  interface TabTagExtractProgress {
    queue_id: string;
    done: number;
    completed: number;
    total: number;
    percent: number;
    speed_per_sec?: number | null;
    eta_secs?: number | null;
    current_file?: string;
    recent_file?: string;
    recent_tags?: string[];
    active: boolean;
    feed: Array<{ file: string; tags: string[] }>;
  }
  const tabTagExtractProgressByQueue = new Map<string, TabTagExtractProgress>();
  let lastLiveTagOverviewRefreshMs = 0;
  const tabDedupeCompletedQueues = new Set<string>();
  const tabOcrCompletedQueues = new Set<string>();
  const tabFacesCompletedQueues = new Set<string>();
  let catalogDupStatus: { status: string; pct: number; count: number | null; scanned: boolean } = { status: "idle", pct: 0, count: null, scanned: false };
  const orgSelectedByQueue = new Map<string, Set<string>>();
  function getOrgSelectedSet(qid = activeQueue()?.id): Set<string> {
    if (!qid) return new Set<string>();
    let s = orgSelectedByQueue.get(qid);
    if (!s) {
      s = new Set();
      orgSelectedByQueue.set(qid, s);
    }
    return s;
  }
  let moveFolderTargetDir = "";
  let moveSelectedTag = "";
  let moveCopyOnly = false;
  let movePreserveSubfolders = false;
  let moveCollisionPolicy: "keep_existing" | "number" | "skip" = "keep_existing";
  let movePreviewResult: (MoveByTagResult & { _queueId: string }) | null = null;
  let moveByTagRunning = false;
  let settingsTabOpen = false;
  let currentPlatformView = "transcode";

  const expandedJobIds = new Set<string>();
  const checkedJobIds = new Set<string>();
  let lastEncodeCheckedId: string | null = null;
  const lastOrgCheckedIdByQueue = new Map<string, string>();
  let checkedJobsLoadedQueueId: string | null = null;
  const queueCheckedIds = new Set<string>();

  function checkedJobsStorageKey(queueId: string): string {
    return `ms_checked_jobs:${queueId}`;
  }

  function persistCheckedJobsForQueue(queueId: string) {
    if (!queueId || checkedJobsLoadedQueueId !== queueId) return;
    try {
      localStorage.setItem(checkedJobsStorageKey(queueId), JSON.stringify(Array.from(checkedJobIds)));
    } catch {
      // Ignore storage quota errors
    }
  }

  function syncCheckedJobsForQueue(queueId: string, loadedJobs: JobRecord[]) {
    if (checkedJobsLoadedQueueId !== queueId) {
      checkedJobIds.clear();
      checkedJobsLoadedQueueId = queueId;
      try {
        const raw = localStorage.getItem(checkedJobsStorageKey(queueId));
        if (raw) {
          const parsed: unknown = JSON.parse(raw);
          if (Array.isArray(parsed)) {
            for (const item of parsed) {
              if (typeof item === "string" && item) checkedJobIds.add(item);
            }
          }
        }
      } catch {
        // Ignore malformed storage
      }
    }
    if (loadedJobs.length > 0) {
      const byId = new Map(loadedJobs.map((j) => [j.id, j]));
      for (const id of Array.from(checkedJobIds)) {
        const j = byId.get(id);
        if (j && !isEncodeSelectableJob(j)) {
          checkedJobIds.delete(id);
        }
      }
    }
  }

  function hasPausedWaitingJobs(q: QueueTab | null | undefined, jobs: JobRecord[]): boolean {
    return Boolean(q?.is_paused) && jobs.some((j) => ["ready", "queued", "interrupted"].includes(j.status));
  }

  async function resumeQueueWithConsent(q: QueueTab) {
    try {
      const resp = await invoke<StartQueueResponse>("start_queue", { queueId: q.id, consentConfirmed: null });
      if (resp && resp.requires_cleanup_consent) openResumeQueueConsentModal(resp);
    } catch (err) {
      showToast(String(err), "warn");
    }
  }
  const encodeSubViewByTab = new Map<string, "list" | "stats" | "queue">();
  let exploreViewMode: "list" | "gallery" | "stats" = localStorage.getItem("ms_explore_view_mode") === "gallery" ? "gallery" : "list";
  let encodeViewMode: "list" | "gallery" = localStorage.getItem("ms_encode_view_mode") === "gallery" ? "gallery" : "list";
  let showEncodePreviewCol: boolean = localStorage.getItem("ms_encode_preview_col") !== "0";
  type EncodeTableCols = { rowNum: boolean; preview: boolean; codec: boolean; res: boolean; duration: boolean; size: boolean; bitrate: boolean; status: boolean };
  let encodeTableCols: EncodeTableCols = (() => {
    const defaults: EncodeTableCols = { rowNum: true, preview: showEncodePreviewCol, codec: true, res: true, duration: true, size: true, bitrate: true, status: true };
    try {
      const raw = localStorage.getItem("ms_encode_table_cols");
      if (raw) {
        const parsed = JSON.parse(raw);
        return { ...defaults, ...parsed, preview: showEncodePreviewCol };
      }
    } catch {}
    return defaults;
  })();
  function syncEncodeColsMenuUi() {
    document.querySelectorAll<HTMLButtonElement>("#lbl-enc-columns [data-enc-col]").forEach((btn) => {
      const key = btn.getAttribute("data-enc-col") as keyof EncodeTableCols | null;
      if (!key) return;
      const on = key === "preview" ? showEncodePreviewCol : Boolean(encodeTableCols[key]);
      btn.setAttribute("aria-checked", on ? "true" : "false");
      btn.classList.toggle("active", on);
      const base = btn.textContent?.replace(/^[✓\s]+/, "") || "";
      btn.textContent = `${on ? "✓ " : "   "}${base}`;
    });
  }
  let metricBarMode: "size" | "bitrate" | "duration" | "off" = (() => {
    const raw = localStorage.getItem("ms_metric_bar_mode");
    return raw === "bitrate" || raw === "duration" || raw === "off" ? raw : "size";
  })();
  let posterRev = 0;
  const posterRevByJob = new Map<string, number>();
  const posterErrorByJob = new Map<string, string>();
  let explorePosterRefreshTimer: ReturnType<typeof setTimeout> | null = null;
  let encodeRowsViewMode: "list" | "gallery" | null = null;
  let encodeRowsShowPreview: boolean | null = null;
  let encodeRowsColsSig: string | null = null;
  function getVisibleEncodeColKeys(): string[] {
    const cols: string[] = ["chk"];
    if (encodeTableCols.rowNum) cols.push("rowNum");
    if (showEncodePreviewCol && encodeTableCols.preview) cols.push("preview");
    cols.push("file");
    if (encodeTableCols.codec) cols.push("codec");
    if (encodeTableCols.res) cols.push("res");
    if (encodeTableCols.duration) cols.push("duration");
    if (encodeTableCols.size) cols.push("size");
    if (encodeTableCols.bitrate) cols.push("bitrate");
    if (encodeTableCols.status) cols.push("status");
    cols.push("actions");
    return cols;
  }
  function jobPosterUrl(jobId: string): string {
    const rev = posterRevByJob.get(jobId) ?? posterRev;
    return `${previewProtoBase()}/poster/${encodeURIComponent(jobId)}?v=${rev}`;
  }
  function bumpJobPoster(jobId: string): void {
    if (!jobId) return;
    posterErrorByJob.delete(jobId);
    const nextRev = Math.max(posterRev, posterRevByJob.get(jobId) ?? 0) + 1;
    posterRevByJob.set(jobId, nextRev);
    encodeRowsCache = null;
    encodeRowsController?.updateRow(jobId, { posterUrl: jobPosterUrl(jobId), posterError: null });
    const q = activeQueue();
    if (q && activeMode(q) === "explore" && exploreViewMode !== "stats") {
      if (!explorePosterRefreshTimer) {
        explorePosterRefreshTimer = setTimeout(() => {
          explorePosterRefreshTimer = null;
          const aq = activeQueue();
          if (aq && activeMode(aq) === "explore" && exploreViewMode !== "stats") {
            renderExploreView(aq, activeQueueJobs());
          }
        }, 140);
      }
    }
  }
  function computeMetricBar(bytes: number, br: number, mbps: number, dur: number, maxBytes: number, maxBr: number, maxDur: number): { percent: number; label: string } {
    if (metricBarMode === "off") return { percent: 0, label: "" };
    if (metricBarMode === "bitrate") {
      if (br <= 0 || maxBr <= 0) return { percent: 0, label: "Bitrate: —" };
      const pct = Math.max(4, Math.min(100, Math.round((100 * br) / maxBr)));
      return { percent: pct, label: `${mbps} Mbps (${pct}% of highest)` };
    }
    if (metricBarMode === "duration") {
      if (dur <= 0 || maxDur <= 0) return { percent: 0, label: "Duration: —" };
      const pct = Math.max(4, Math.min(100, Math.round((100 * dur) / maxDur)));
      return { percent: pct, label: `${fmtDuration(dur)} (${pct}% of longest)` };
    }
    if (bytes <= 0 || maxBytes <= 0) return { percent: 0, label: "Size: —" };
    const pct = Math.max(4, Math.min(100, Math.round((100 * bytes) / maxBytes)));
    return { percent: pct, label: `${pct}% of largest` };
  }
  let queuePageFilter: "all" | "active" | "completed" | "actionable" | "failed" = "all";
  let queuePageActionableSubFilter: "undecided" | "multi_codec" = "undecided";
  let queuePageGroupBySource = false;
  let multiCodecIncludeDecided = true;
  let queuePageSameVideoPath: string | null = null;
  let queuePageHighlightedJobId: string | null = null;
  let queuePageHighlightTimer: ReturnType<typeof setTimeout> | null = null;
  let queuePageRowsController: { update: (state: QueuePageViewState) => void; updateProgress: (id: string, progress: QueuePageRow['progress'], compression: QueuePageRow['compression'], bitrateDiff?: QueuePageRow['bitrateDiff']) => void; updateSelected: (id: string | null) => void; getTable: () => HTMLTableElement | null; scrollToRow: (id: string) => void } | null = null;
  let queuePageRowsMountTarget: HTMLDivElement | null = null;
  let queuePageRowsQueueId: string | null = null;
  let queuePageRowsColsSig: string | null = null;
  let queuePageVisibleIds = new Set<string>();
  let queuePageAllJobs: JobRecord[] = [];
  let queueTableCols: QueuePageVisibleCols = (() => {
    const defaults: QueuePageVisibleCols = { rank: true, recipe: true, source: true, compression: true, bitrate: true, status: true };
    try {
      const raw = localStorage.getItem("ms_queue_table_cols");
      if (raw) {
        const parsed = JSON.parse(raw);
        return { ...defaults, ...parsed };
      }
    } catch {}
    return defaults;
  })();
  function getVisibleQueueColKeys(): string[] {
    const visible = new Set<string>(["chk", "video", "actions"]);
    if (queueTableCols.rank) visible.add("rank");
    if (queueTableCols.recipe) visible.add("recipe");
    if (queueTableCols.source) visible.add("source");
    if (queueTableCols.compression) visible.add("compression");
    if (queueTableCols.bitrate) visible.add("bitrate");
    if (queueTableCols.status) visible.add("status");
    const fallback = ["chk", "rank", "video", "recipe", "source", "compression", "bitrate", "status", "actions"];
    let saved: unknown;
    try { saved = JSON.parse(localStorage.getItem("ms_queue_col_order") || "null"); } catch {}
    const order = Array.isArray(saved) ? saved.filter((key): key is string => typeof key === "string" && fallback.includes(key)) : [];
    for (const key of fallback) if (!order.includes(key)) order.push(key);
    return order.filter((key) => visible.has(key));
  }

  const ENCODE_COL_DEFAULTS = { chk: 32, rowNum: 38, preview: 84, file: 280, codec: 86, res: 106, duration: 104, size: 74, bitrate: 86, status: 140, actions: 300 };
  const QUEUE_COL_DEFAULTS = { chk: 32, rank: 42, video: 190, recipe: 150, source: 76, compression: 156, bitrate: 136, status: 92, actions: 204 };
  const loadColWidths = <T extends Record<string, number>>(key: string, defs: T): T => {
    try {
      const raw = localStorage.getItem(key);
      if (raw) {
        const parsed: unknown = JSON.parse(raw);
        if (isRecord(parsed)) {
          const merged: Record<string, number> = { ...defs };
          for (const key of Object.keys(defs)) {
            const width = parsed[key];
            if (typeof width === "number" && Number.isFinite(width) && (width > 0 || (key === "status" && width === 0))) merged[key] = width;
          }
          return merged as T;
        }
      }
    } catch (_) {}
    return { ...defs };
  };
  const saveColWidths = <T extends Record<string, number>>(key: string, widths: T) => {
    try { localStorage.setItem(key, JSON.stringify(widths)); } catch (_) {}
  };
  let encodeColWidths = loadColWidths("ms_encode_col_widths_v8", ENCODE_COL_DEFAULTS);
  // Older releases saved the full default width map after resizing any one
  // column. Move only unchanged legacy defaults to the denser preset while
  // retaining any width the user actually customized.
  const ENCODE_COL_LEGACY_DEFAULTS = { codec: 90, res: 112, duration: 100, size: 86, bitrate: 98, status: 184 };
  for (const key of Object.keys(ENCODE_COL_LEGACY_DEFAULTS) as (keyof typeof ENCODE_COL_LEGACY_DEFAULTS)[]) {
    if (encodeColWidths[key] === ENCODE_COL_LEGACY_DEFAULTS[key]) encodeColWidths[key] = ENCODE_COL_DEFAULTS[key];
  }
  let queueColWidths = loadColWidths("ms_queue_col_widths_v8", QUEUE_COL_DEFAULTS);
  const QUEUE_COL_LEGACY_DEFAULTS = { chk: 32, rank: 58, video: 260, recipe: 176, source: 88, compression: 216, status: 136, actions: 256 };
  for (const key of Object.keys(QUEUE_COL_LEGACY_DEFAULTS) as (keyof typeof QUEUE_COL_LEGACY_DEFAULTS)[]) {
    if (queueColWidths[key] === QUEUE_COL_LEGACY_DEFAULTS[key]) queueColWidths[key] = QUEUE_COL_DEFAULTS[key];
  }
  let isTableHeaderInteracting = false;
  let isColResizing = false;
  let isChartInteracting = false;
  let isWorkspacePointerDown = false;
  let deferredFullRender = false;
  let deferredStatsRedraw = false;
  let suppressSortClickUntil = 0;

  function isUiInteractionBusy() {
    if (isChartInteracting && !queryHtml(document, ".stats-graph-wrap:hover")) {
      isChartInteracting = false;
    }
    return isColResizing || isChartInteracting || isWorkspacePointerDown;
  }

  function activeEncodeSubView(q: QueueTab | null) {
    return (q && encodeSubViewByTab.get(q.id)) || "list";
  }

  let qpPerfMenuOpen = false;
  let qpColsMenuOpen = false;
  let qpMoreMenuOpen = false;

  function setActiveEncodeSubView(q: QueueTab | null, subView: "list" | "stats" | "queue") {
    if (!q) return;
    saveCurrentSubtabScroll();
    const next = ["queue", "stats"].includes(subView) ? subView : "list";
    encodeSubViewByTab.set(q.id, next);
    qpPerfMenuOpen = false;
    qpMoreMenuOpen = false;
    renderLineageBar();
  }
  let queueJobsById = new Map<string, JobRecord>();
  const storyboardCache = new Map<string, string[]>();
  const storyboardErrorByJob = new Map<string, string>();
  const storyboardInflight = new Set<string>();
  let currentStoryboardInspectionKey: string | null = null;
  function storyboardCacheKey(job: JobRecord): string {
    const fp = job.source_fingerprint;
    return [job.id, job.source_path, job.input_bytes, fp?.size_bytes ?? "", fp?.mtime_ns ?? "", fp?.head_hash ?? ""].join("\u001f");
  }
  function clearStoryboardUiCache(key: string): void {
    const urls = storyboardCache.get(key) ?? [];
    for (const url of urls) if (url.startsWith("blob:")) URL.revokeObjectURL(url);
    storyboardCache.delete(key);
    storyboardErrorByJob.delete(key);
  }
  const repairLiveProgress = new Map<string, RecoveryProgress>(); // job_id -> progress obj


  // =========================================================================
  // 2. SNAPSHOT & HELPERS
  // =========================================================================
  function escapeHtml(s: unknown): string {
    if (s === null || s === undefined) return "";
    return String(s)
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  }

  function isRecord(value: unknown): value is Record<string, unknown> {
    return typeof value === "object" && value !== null && !Array.isArray(value);
  }

  function toByteArray(value: unknown): Uint8Array<ArrayBuffer> {
    if (value instanceof Uint8Array) return Uint8Array.from(value);
    if (value instanceof ArrayBuffer) return new Uint8Array(value);
    if (ArrayBuffer.isView(value)) return Uint8Array.from(new Uint8Array(value.buffer, value.byteOffset, value.byteLength));
    if (Array.isArray(value) && value.every((byte) => Number.isInteger(byte) && byte >= 0 && byte <= 255)) {
      return Uint8Array.from(value);
    }
    throw new TypeError("The Tauri command did not return media bytes.");
  }

  function fmtRatio(inp: number, out: number): string {
    if (!out || out <= 0) return "—";
    const pct = Math.round((1 - out / inp) * 100);
    const delta = pct >= 0 ? `${pct}% smaller` : `+${Math.abs(pct)}% larger`;
    return `${(inp / out).toFixed(2)}:1 · ${delta}`;
  }

  function fmtEncodeTime(job: JobRecord): string {
    const secs = job.encode_elapsed_secs;
    if (secs === null || secs === undefined || !Number.isFinite(secs) || secs < 0) return "";
    return secs < 60 ? `${secs.toFixed(1)}s` : fmtDuration(secs);
  }

  async function requeueJobsWithCurrentSetup(q: QueueTab, jobIds: string[]) {
    if (!jobIds.length) return;
    try {
      const resp = await invoke<StartQueueResponse>("enqueue_jobs", {
        queueId: q.id,
        jobIds,
        startNow: true,
        consentConfirmed: null,
      });
      if (resp && resp.requires_cleanup_consent) {
        openEnqueueConsentModal(q, resp, jobIds);
      } else {
        jobIds.forEach((id) => {
          checkedJobIds.delete(id);
          queueCheckedIds.delete(id);
        });
        showToast(
          `Added ${jobIds.length} video${jobIds.length === 1 ? "" : "s"} to the Encode Queue with current setup.`,
          "success"
        );
      }
    } catch (err) {
      showToast(String(err), "warn");
    }
  }

  async function releaseActiveVideoHandles() {
    let releasedAny = false;
    document.querySelectorAll("video").forEach((v) => {
      if (v instanceof HTMLVideoElement) {
        try {
          v.pause();
          if (v.getAttribute("src") || v.src) {
            v.removeAttribute("src");
            v.load();
            releasedAny = true;
          }
        } catch {
          // ignore media element cleanup error
        }
      }
    });
    if (releasedAny) {
      await new Promise((r) => setTimeout(r, 40));
    }
  }

  function isJobOutputLargerThanOriginal(job: JobRecord): boolean {
    const outBytes = knownJobOutputBytes(job);
    return outBytes > 0 && job.input_bytes > 0 && outBytes > job.input_bytes;
  }

  function jobHasDeletableOutput(job: JobRecord): boolean {
    const hasSeparateCompleted = job.status === "completed"
      && job.cleanup_outcome !== "trashed"
      && Boolean(job.destination_path)
      && job.destination_path !== job.source_path;
    const hasPreservedPartial = Boolean(job.staged_path && job.staged_path.trim().length > 0);
    return hasSeparateCompleted || hasPreservedPartial;
  }

  function deletableOutputBytes(job: JobRecord): number {
    if (job.staged_path && job.staged_path.trim().length > 0) return Number(job.staged_bytes || 0);
    return knownJobOutputBytes(job);
  }

  function confirmAndDeleteJobOutputs(jobs: JobRecord[], heading = "Delete Encoded Output") {
    const targets = jobs.filter(jobHasDeletableOutput);
    if (!targets.length) {
      showToast("No separate encoded output files found to delete.", "info");
      return;
    }
    const totalBytes = targets.reduce((acc, j) => acc + deletableOutputBytes(j), 0);
    const body = document.createElement("div");
    body.innerHTML = `
      <p style="margin:0 0 8px;font-size:12.5px;line-height:1.5;">
        Remove <strong>${targets.length}</strong> unused encoded output file${targets.length === 1 ? "" : "s"}${totalBytes > 0 ? ` (${escapeHtml(fmtBytes(totalBytes))})` : ""} from disk? Your original or replaced video files will remain untouched.
      </p>
      <p class="muted" style="margin:0;font-size:11.5px;line-height:1.45;">
        <strong>Move to Trash</strong> is recoverable. <strong>Delete Permanently</strong> immediately frees disk space (and works on network/external volumes without Trash).
      </p>
    `;
    const runDelete = async (moveToTrash: boolean) => {
      closeModal();
      try {
        await releaseActiveVideoHandles();
        const res = await invoke<ReviewResult[]>("delete_job_outputs", {
          jobIds: targets.map((j) => j.id),
          moveToTrash,
        });
        const errs = (res || []).flatMap(([, r]) => "Err" in r ? [r.Err] : []);
        const okCnt = (res || []).length - errs.length;
        if (errs.length > 0) {
          showToast(`Deleted ${okCnt}/${targets.length}: ${errs[0]}`, "warn");
        } else {
          showToast(
            moveToTrash
              ? `Moved ${okCnt} encoded output${okCnt === 1 ? "" : "s"} to Trash.`
              : `Permanently deleted ${okCnt} encoded output${okCnt === 1 ? "" : "s"}.`,
            "success"
          );
        }
      } catch (err) {
        showToast(String(err), "warn");
      }
    };
    openModalEl(heading, body, [
      { label: "Cancel", cls: "btn", onClick: closeModal },
      { label: "Delete Permanently", cls: "btn btn-danger", onClick: () => { void runDelete(false); } },
      { label: "Move to Trash", cls: "btn btn-primary", onClick: () => { void runDelete(true); } },
    ]);
  }

  async function confirmAndDequeueJobs(jobs: JobRecord[], onAfter?: (removedCount: number) => void) {
    if (!jobs.length) return;
    const ids = jobs.map((j) => j.id);
    const withOutputs = jobs.filter(jobHasDeletableOutput);
    const runDequeue = async (deleteOutputs: boolean | null) => {
      try {
        if (deleteOutputs !== null) await releaseActiveVideoHandles();
        await invoke("dequeue_jobs", { jobIds: ids, deleteOutputs });
        ids.forEach((id) => queueCheckedIds.delete(id));
        if (deleteOutputs === true) {
          showToast(`Removed ${ids.length} item(s) from Queue and moved ${withOutputs.length} unused output(s) to Trash.`, "success");
        } else if (deleteOutputs === false) {
          showToast(`Removed ${ids.length} item(s) from Queue and permanently deleted ${withOutputs.length} unused output(s).`, "success");
        } else {
          showToast(`Removed ${ids.length} item(s) from Queue (files kept on disk).`, "info");
        }
        onAfter?.(ids.length);
      } catch (err) {
        showToast(String(err), "warn");
      }
    };
    if (!withOutputs.length) {
      await runDequeue(null);
      return;
    }
    const totalBytes = withOutputs.reduce((acc, j) => acc + deletableOutputBytes(j), 0);
    const body = document.createElement("div");
    body.innerHTML = `
      <p style="margin:0 0 8px;font-size:12.5px;line-height:1.5;">
        <strong>${withOutputs.length}</strong> of the ${ids.length} item${ids.length === 1 ? "" : "s"} you are removing still ${withOutputs.length === 1 ? "has" : "have"} an unused encoded or partial output file on disk${totalBytes > 0 ? ` (${escapeHtml(fmtBytes(totalBytes))})` : ""}.
      </p>
      <p class="muted" style="margin:0;font-size:11.5px;line-height:1.45;">
        Choose whether to also clean up those output files or keep them on disk.
      </p>
    `;
    openModalEl("Remove from Queue", body, [
      { label: "Cancel", cls: "btn", onClick: closeModal },
      { label: "Keep Files (Queue Only)", cls: "btn btn-secondary", onClick: () => { closeModal(); void runDequeue(null); } },
      { label: "Delete Permanently", cls: "btn btn-danger", onClick: () => { closeModal(); void runDequeue(false); } },
      { label: "Move Outputs to Trash", cls: "btn btn-primary", onClick: () => { closeModal(); void runDequeue(true); } },
    ]);
  }

  async function executeReplaceOriginalWithCompletedJob(job: JobRecord, srcName: string, destName: string) {
    try {
      await releaseActiveVideoHandles();
      await invoke("replace_original_with_completed_output", { jobId: job.id });
      showToast(`Replaced original "${srcName}" with "${destName}".`, "success");
    } catch (err) {
      showToast(String(err), "warn");
    }
  }

  async function replaceOriginalWithCompletedJob(job: JobRecord) {
    const srcName = job.source_path.split(/[\\/]/).pop() || jobFileName(job);
    const destName = job.destination_path.split(/[\\/]/).pop() || job.destination_path;
    if (isJobOutputLargerThanOriginal(job)) {
      if (!settingsView.confirmReplaceLarger || settingsView.confirmReplaceLargerSessionMuted) {
        await executeReplaceOriginalWithCompletedJob(job, srcName, destName);
        return;
      }
      const outBytes = knownJobOutputBytes(job);
      const pctLarger = Math.round(((outBytes - job.input_bytes) / job.input_bytes) * 100);
      const diffBytes = outBytes - job.input_bytes;
      let dontAskAgain = false;
      let scope: "session" | "forever" = "session";
      let submitting = false;

      const bodyEl = document.createElement("div");
      bodyEl.className = "replace-warn-summary";
      bodyEl.innerHTML = `
        <p style="margin:0;">The encoded output <strong>${escapeHtml(destName)}</strong> is larger than the original file <strong>${escapeHtml(srcName)}</strong>.</p>
        <div class="replace-warn-callout">
          <span class="tabular-nums">${escapeHtml(fmtBytes(job.input_bytes))} → ${escapeHtml(fmtBytes(outBytes))}</span>
          <span class="replace-warn-delta">+${pctLarger}% larger (+${escapeHtml(fmtBytes(diffBytes))})</span>
        </div>
        <p class="muted" style="margin:0;font-size:12px;">If you continue, the original file will be moved to Trash and replaced by this larger output in the original folder.</p>
        <div class="replace-warn-pref">
          <label class="inline-row" style="gap:8px;cursor:pointer;font-size:12px;">
            <input id="chk-replace-larger-dont-ask" type="checkbox" />
            <span>Don't ask again when replacing with a larger output</span>
          </label>
          <div id="replace-larger-scope-row" class="replace-warn-scope-row hidden">
            <div class="mode-switcher mode-switcher-sm" role="group" aria-label="Don't ask again duration">
              <button type="button" class="tab-mode-btn active" data-replace-scope="session" aria-pressed="true">This session</button>
              <button type="button" class="tab-mode-btn" data-replace-scope="forever" aria-pressed="false">Forever</button>
            </div>
            <span class="muted" style="font-size:11px;">You can turn this back on in Settings.</span>
          </div>
        </div>
      `;

      const chk = bodyEl.querySelector<HTMLInputElement>("#chk-replace-larger-dont-ask");
      const scopeRow = bodyEl.querySelector<HTMLElement>("#replace-larger-scope-row");
      const scopeBtns = Array.from(bodyEl.querySelectorAll<HTMLButtonElement>("[data-replace-scope]"));
      chk?.addEventListener("change", () => {
        dontAskAgain = Boolean(chk.checked);
        scopeRow?.classList.toggle("hidden", !dontAskAgain);
      });
      scopeBtns.forEach((btn) => {
        btn.addEventListener("click", () => {
          const val = btn.getAttribute("data-replace-scope");
          if (val !== "session" && val !== "forever") return;
          scope = val;
          scopeBtns.forEach((b) => {
            const active = b === btn;
            b.classList.toggle("active", active);
            b.setAttribute("aria-pressed", String(active));
          });
        });
      });

      openModalEl("Replace with larger output?", bodyEl, [
        { label: "Cancel", cls: "btn btn-secondary", onClick: closeModal },
        {
          label: "Replace Anyway",
          cls: "btn btn-warn",
          onClick: async () => {
            if (submitting) return;
            submitting = true;
            if (dontAskAgain) {
              if (scope === "forever") {
                window.dispatchEvent(new CustomEvent("ms-settings-confirm-replace-larger", { detail: { enabled: false, sessionMuted: false } }));
              } else {
                window.dispatchEvent(new CustomEvent("ms-settings-confirm-replace-larger", { detail: { sessionMuted: true } }));
              }
            }
            closeModal();
            await executeReplaceOriginalWithCompletedJob(job, srcName, destName);
          },
        },
      ]);
      return;
    }
    const ok = window.confirm(
      `Replace original "${srcName}" with encoded "${destName}"?\n\nThe original file will be moved to Trash and this output will become the replacement in the original folder.`
    );
    if (!ok) return;
    await executeReplaceOriginalWithCompletedJob(job, srcName, destName);
  }

  function jobFileName(j: JobRecord): string {
    const p = j.source_rel_path || j.source_path || "";
    const parts = p.split(/[\\/]/);
    return parts[parts.length - 1] || p;
  }

  function jobVideoInfo(j: JobRecord) {
    const isPendingStats = !j.probe && !j.error_message && !j.source_path?.startsWith("mock://") && (
      j.status_reason === "Computing media stats…" ||
      ["listed", "ready", "queued", "probing"].includes(j.status)
    );
    const v = j.probe?.streams?.find((s) => s.codec_type === "video" && !s.disposition?.attached_pic);
    const dur = j.probe?.format?.duration_secs || 0;
    const br = j.probe?.format?.bit_rate || v?.bit_rate || (dur > 0 ? Math.round((j.input_bytes * 8) / dur) : 0);
    const mbps = br > 0 ? +(br / 1_000_000).toFixed(1) : 0;
    const codec = v?.codec_name ? v.codec_name.toUpperCase() : (isPendingStats ? "STATS…" : "VIDEO");
    const res = v?.width && v?.height ? `${v.width}×${v.height}` : (isPendingStats ? "Computing stats…" : "—");
    return { v, dur, br, mbps, codec, res, isPendingStats };
  }

  function activeQueue(): QueueTab | null {
    if (!snapshot) return null;
    return snapshot.queues.find((q) => q.id === snapshot.active_queue_id) || snapshot.queues[0] || null;
  }

  function isImagePath(p: string): boolean {
    return /\.(jpg|jpeg|png|webp|bmp|gif|tiff?|heic|heif)$/i.test(p || "");
  }

  function activeMode(q: QueueTab | null | undefined): WorkspaceMode {
    const raw = (q?.tab_type || "encode").toLowerCase();
    if (raw === "dedupe") return "organize";
    if (raw === "transcode") return "encode";
    return isWorkspaceMode(raw) ? raw : "encode";
  }

  function activeTabMeta(q: QueueTab | null): TabWorkspaceMeta {
    if (!q || !snapshot?.tab_meta) return { resource_source: null, forwarded_from: null, repair_refs: [], repair_video_only: false, repair_deep_scan: true, repair_timeout_secs: 300 };
    return snapshot.tab_meta[q.id] || { resource_source: null, forwarded_from: null, repair_refs: [], repair_video_only: false, repair_deep_scan: true, repair_timeout_secs: 300 };
  }

  function activeQueueJobs(): JobRecord[] {
    const q = activeQueue();
    if (!q || !snapshot) return [];
    return snapshot.jobs.filter((j) => j.queue_id === q.id);
  }

  function jobDecision(j: JobRecord): JobDecision {
    const candidate = snapshot?.job_decisions?.[j.id] ?? null;
    return isJobDecision(candidate) ? candidate : "unreviewed";
  }

  function isProtectedSource(sourcePath: string) {
    return protectedSourceSet.has(sourcePath);
  }

  function sharedQueueName(j: JobRecord): string | null {
    if (!snapshot) return null;
    if (isProtectedSource(j.source_path)) return "Protected ★";
    const owners = sharedSourceQueue.get(j.source_path);
    if (!owners) return null;
    if (owners.has(j.queue_id)) {
      for (const [queueId, name] of owners) if (queueId !== j.queue_id) return name;
      return null;
    }
    return owners.values().next().value || null;
  }

  function rebuildSourceLookups() {
    protectedSourceSet = new Set(snapshot?.protected_sources || []);
    sharedSourceQueue = new Map();
    if (!snapshot) return;
    const queueById = new Map(snapshot.queues.map((q) => [q.id, q]));
    for (const job of snapshot.jobs) {
      if (job.status === "completed" || !job.source_path) continue;
      let owners = sharedSourceQueue.get(job.source_path);
      if (!owners) sharedSourceQueue.set(job.source_path, owners = new Map());
      if (!owners.has(job.queue_id)) owners.set(job.queue_id, queueById.get(job.queue_id)?.name || "Other tab");
    }
    const queueOrder = new Map(snapshot.queues.map((q, index) => [q.id, index]));
    for (const [path, owners] of sharedSourceQueue) {
      if (owners.size > 1) {
        sharedSourceQueue.set(path, new Map([...owners].sort((a, b) => (queueOrder.get(a[0]) ?? 0) - (queueOrder.get(b[0]) ?? 0))));
      }
    }
  }

  function findQueueVolumeInfo(q: QueueTab | null): VolumeSpaceInfo | null {
    if (!snapshot || !q) return null;
    if (q.destination_root) {
      const match = snapshot.volumes.find((v) => q.destination_root.startsWith(v.mount_point));
      if (match) return match;
    }
    const jobs = activeQueueJobs();
    if (jobs.length > 0 && jobs[0].dest_volume_id) {
      return snapshot.volumes.find((v) => v.volume_id === jobs[0].dest_volume_id) || snapshot.volumes[0];
    }
    return snapshot.volumes[0] || null;
  }

  function recordLiveSpeedPoint(ev: JobProgressEvent) {
    if (!ev?.job_id) return;
    if (liveSpeedJobId !== ev.job_id) {
      liveSpeedJobId = ev.job_id;
      liveSpeedHistory = [];
    }
    if (ev.speed != null && ev.speed > 0) {
      liveSpeedHistory.push({
        elapsed_secs: ev.elapsed_secs || 0,
        out_time_secs: ev.out_time_secs || 0,
        speed: ev.speed,
        fps: ev.fps ?? null,
        bytes_written: ev.bytes_written || 0,
        est_final_ratio: ev.est_final_ratio ?? null,
      });
      if (liveSpeedHistory.length > 240) {
        liveSpeedHistory = liveSpeedHistory.filter((_, i, a) => i % 2 === 0 || i === a.length - 1);
      }
    }
  }

  let snapshotInFlight = false;
  let snapshotPending = false;
  let snapshotDebounceTimer = null;
  let didStartupProbeResume = false;
  let pendingActiveQueueId: string | null = null;
  const pendingTabTypeByQueue = new Map<string, WorkspaceMode>();

  function scheduleRefreshSnapshot(delayMs = 180) {
    if (snapshotDebounceTimer) clearTimeout(snapshotDebounceTimer);
    snapshotDebounceTimer = setTimeout(() => {
      snapshotDebounceTimer = null;
      refreshSnapshot();
    }, delayMs);
  }

  function flushDeferredRender() {
    if (!deferredFullRender || isUiInteractionBusy()) return;
    deferredFullRender = false;
    renderAll();
  }

  async function refreshSnapshot() {
    if (snapshotInFlight) {
      snapshotPending = true;
      return;
    }
    snapshotInFlight = true;
    const tStart = performance.now();
    try {
      snapshot = await invoke<AppSnapshot>("get_snapshot");
      const ipcMs = performance.now() - tStart;
      resetPagedCachesForSnapshot();
      const tRenderStart = performance.now();
      if (pendingActiveQueueId) {
        if (snapshot.active_queue_id === pendingActiveQueueId) {
          pendingActiveQueueId = null;
        } else if (snapshot.queues.some((q) => q.id === pendingActiveQueueId)) {
          snapshot.active_queue_id = pendingActiveQueueId;
        } else {
          pendingActiveQueueId = null;
        }
      }
      if (pendingTabTypeByQueue.size > 0) {
        for (const qItem of snapshot.queues) {
          const expected = pendingTabTypeByQueue.get(qItem.id);
          if (!expected) continue;
          if (qItem.tab_type === expected) {
            pendingTabTypeByQueue.delete(qItem.id);
          } else {
            qItem.tab_type = expected;
          }
        }
      }
      syncBgBufferFromSnapshot();
      const ap = snapshot.active_progress;
      const srvHist = snapshot.active_speed_history || [];
      if (ap?.job_id) {
        if (liveSpeedJobId !== ap.job_id || srvHist.length >= liveSpeedHistory.length) {
          liveSpeedJobId = ap.job_id;
          liveSpeedHistory = srvHist.slice();
        }
      } else {
        liveSpeedJobId = null;
        liveSpeedHistory = [];
      }
      rebuildSourceLookups();
      const jobs = activeQueueJobs();
      const activeQForSel = activeQueue();
      if (selectedJobId && !findJobById(selectedJobId, activeQForSel)) {
        selectedJobId = null;
      }
      const activeQForProbe = activeQueue();
      const hasPendingStatsJob = jobs.some((j) =>
        !j.probe && !j.error_message && !j.source_path?.startsWith("mock://") && (
          j.status_reason === "Computing media stats…" ||
          ["listed", "ready", "queued", "probing"].includes(j.status)
        )
      );
      if (hasPendingStatsJob && activeQForProbe && !statsProgressByQueue.has(activeQForProbe.id)) {
        const nowMs = Date.now();
        const lastAt = lastAutoProbeResumeAtByQueue.get(activeQForProbe.id) ?? 0;
        if (!didStartupProbeResume || nowMs - lastAt > 8000) {
          didStartupProbeResume = true;
          lastAutoProbeResumeAtByQueue.set(activeQForProbe.id, nowMs);
          invoke("resume_pending_probes").catch(() => {});
        }
      }
      if (!filtersHydratedFromDb && isRecord(snapshot.ui_filters)) {
        filtersHydratedFromDb = true;
        if (isRecord(snapshot.ui_filters.tabs)) {
          persistedTabFilters = { ...snapshot.ui_filters.tabs };
        }
      }
      const qBeforeRender = activeQueue();
      if (qBeforeRender) {
        applySavedTabFilters(qBeforeRender.id);
        syncCheckedJobsForQueue(qBeforeRender.id, jobs);
      }
      if (isUiInteractionBusy()) {
        deferredFullRender = true;
        renderTabs();
        renderActionBar();
        renderLineageBar();
      } else {
        deferredFullRender = false;
        renderAll();
      }
      const q = activeQueue();
      const renderMs = performance.now() - tRenderStart;
      const totalMs = performance.now() - tStart;
      const perfEntry = {
        op: "refreshSnapshot",
        tab: q?.name || "",
        mode: q ? activeMode(q) : "",
        sentJobs: snapshot.jobs.length,
        paged: Boolean(snapshot.jobs_paged),
        ipcMs: +ipcMs.toFixed(1),
        renderMs: +renderMs.toFixed(1),
        totalMs: +totalMs.toFixed(1),
      };
      console.log("[perf]", perfEntry);
      if (q && activeMode(q) === "organize" && !isUiInteractionBusy()) {
        loadOrganizeOverview(q.id, true);
      }
    } finally {
      snapshotInFlight = false;
      if (snapshotPending) {
        snapshotPending = false;
        scheduleRefreshSnapshot(120);
      }
    }
  }

  let orgOverviewInflight: string | null = null;
  async function loadOrganizeOverview(queueId: string, force = false) {
    if (!queueId) return;
    if (!force && organizeOverviewQueueId === queueId && organizeOverview) return;
    if (orgOverviewInflight === queueId && !force) return;
    orgOverviewInflight = queueId;
    try {
      const ov = await invoke<TabOrganizeOverview>("tab_get_organize_overview", { queueId });
      organizeOverview = ov;
      organizeOverviewQueueId = queueId;
      const tags = ov?.available_tags || [];
      if (tags.length > 0 && (!moveSelectedTag || !tags.includes(moveSelectedTag))) {
        moveSelectedTag = tags[0];
      }
      const q = activeQueue();
      if (q && q.id === queueId && activeMode(q) === "organize") {
        renderOrganizeView(q, activeQueueJobs());
        renderActionBar();
        renderSidebar();
      }
    } catch (_) {
    } finally {
      if (orgOverviewInflight === queueId) orgOverviewInflight = null;
    }
  }

  // =========================================================================
  // 3. TOP-LEVEL RENDERERS
  // =========================================================================
  function renderAll() {
    if (!snapshot) return;
    renderTabs();
    renderActionBar();
    renderLineageBar();
    renderWorkspace();
    renderSidebar();
    renderFooter();
  }

  let lastTaskbarProgressSig = "none:";

  function syncTaskbarProgress(): void {
    const current = snapshot;
    let status: "none" | "normal" | "paused" | "indeterminate" = "none";
    let progress: number | null = null;

    if (current) {
      const activePcts: number[] = [];
      const pausedPcts: number[] = [];
      for (const q of current.queues) {
        if (activeMode(q) !== "encode") continue;
        const summary = current.tab_job_summaries?.[q.id];
        const hasActive = summary ? summary.active_count > 0 : false;
        const hasQueued = summary ? (summary.queued_count ?? 0) > (summary.done_count ?? 0) : false;
        if (q.is_running && !q.is_paused && hasActive) {
          const qJobs = current.jobs.filter((j) => j.queue_id === q.id);
          const prog = current.active_progress?.queue_id === q.id ? current.active_progress : null;
          activePcts.push(computeTabTotalProgressPct(q, qJobs, prog));
        } else if (q.is_paused && (hasActive || hasQueued)) {
          const qJobs = current.jobs.filter((j) => j.queue_id === q.id);
          const prog = current.active_progress?.queue_id === q.id ? current.active_progress : null;
          pausedPcts.push(computeTabTotalProgressPct(q, qJobs, prog));
        }
      }
      if (activePcts.length > 0) {
        status = "normal";
        progress = Math.round(activePcts.reduce((a, b) => a + b, 0) / activePcts.length);
      } else if (pausedPcts.length > 0) {
        status = "paused";
        progress = Math.round(pausedPcts.reduce((a, b) => a + b, 0) / pausedPcts.length);
      } else if (chromeState.probeProgress) {
        status = "normal";
        progress = Math.round(chromeState.probeProgress.percent);
      } else if (chromeState.importScan) {
        status = chromeState.importScan.percent > 0 ? "normal" : "indeterminate";
        progress = chromeState.importScan.percent > 0 ? Math.round(chromeState.importScan.percent) : null;
      }
    }

    const clamped = progress !== null ? Math.max(0, Math.min(100, progress)) : null;
    const sig = `${status}:${clamped ?? ""}`;
    if (sig === lastTaskbarProgressSig) return;
    lastTaskbarProgressSig = sig;
    void invoke("set_taskbar_progress", { status, progress: clamped }).catch(() => {});
  }

  function computeTabTotalProgressPct(q: QueueTab, qJobs: JobRecord[], fallbackProg: JobProgressEvent | null): number {
    const summary = snapshot?.tab_job_summaries?.[q.id];
    const isActiveFull = q.id === snapshot?.active_queue_id && !snapshot?.jobs_paged;
    if (isActiveFull && qJobs.length > 0) {
      const dual = computeDualProgressMetrics(q, qJobs, fallbackProg);
      if (dual) return dual.totPct;
    }
    if (summary && (summary.queued_count ?? 0) > 0) {
      const queuedCount = summary.queued_count ?? 0;
      const queuedBytes = summary.queued_bytes ?? 0;
      const doneCount = summary.done_count ?? 0;
      const doneBytes = summary.done_bytes ?? 0;
      const activeBytes = summary.active_bytes ?? 0;
      const totOkPct = queuedBytes > 0
        ? Math.min(100, (doneBytes / queuedBytes) * 100)
        : (queuedCount > 0 ? (doneCount / queuedCount) * 100 : 0);
      let activeFracBytes = 0;
      if (activeBytes > 0) {
        const progs: JobProgressEvent[] = [];
        if (Array.isArray(snapshot?.active_progresses)) {
          for (const p of snapshot.active_progresses) {
            if (p.queue_id === q.id) progs.push(p);
          }
        }
        if (fallbackProg && fallbackProg.queue_id === q.id && !progs.some((p) => p.job_id === fallbackProg.job_id)) {
          progs.push(fallbackProg);
        }
        const pctList = progs
          .map((p) => (p.duration_secs && p.duration_secs > 0 ? Math.min(100, (p.out_time_secs / p.duration_secs) * 100) : null))
          .filter((v): v is number => v !== null);
        const avgPct = pctList.length > 0
          ? pctList.reduce((a, b) => a + b, 0) / pctList.length
          : 0;
        activeFracBytes = activeBytes * (avgPct / 100);
      }
      const totActivePct = queuedBytes > 0
        ? Math.min(Math.max(0, 100 - totOkPct), (activeFracBytes / queuedBytes) * 100)
        : 0;
      return Math.min(100, totOkPct + totActivePct);
    }
    return computeDualProgressMetrics(q, qJobs, fallbackProg)?.totPct ?? 0;
  }

  function renderTabs() {
    const current = snapshot;
    if (!current) return;
    const queues = current.queues;
    const activeIdx = queues.findIndex((queue) => queue.id === current.active_queue_id);
    const jobsByQueue = new Map<string, typeof current.jobs>();
    for (const job of current.jobs) {
      const matching = jobsByQueue.get(job.queue_id);
      if (matching) matching.push(job);
      else jobsByQueue.set(job.queue_id, [job]);
    }

    chromeState.tabs = queues.map((q, idx) => {
      const mode = activeMode(q);
      const qJobs = jobsByQueue.get(q.id) ?? [];
      const summary = current.tab_job_summaries?.[q.id];
      const totalCount = summary ? summary.total_count : qJobs.length;
      const dedupeGroups = current.tab_dedupe_groups?.[q.id] ?? [];
      const isActivePaged = q.id === current.active_queue_id && Boolean(current.jobs_paged);
      const count = !isActivePaged && mode === "organize" && organizeSideTab === "duplicates" && dedupeGroups.length > 0
        ? dedupeGroups.reduce((sum, group) => sum + group.items.length, 0)
        : totalCount;
      const repairBusy = mode === "repair" && qJobs.some((job) => {
        const status = current.tab_repair_items?.[job.id]?.status;
        return status === "diagnosing" || status === "recovering";
      });
      const hasActiveEncode = summary
        ? summary.active_count > 0
        : qJobs.some((job) => ["encoding", "verifying", "publishing"].includes(job.status));
      const hasEncoding = summary
        ? summary.encoding_count > 0
        : qJobs.some((job) => job.status === "encoding");
      const encBusy = mode === "encode" && q.is_running && !q.is_paused && hasActiveEncode;
      const scanBusy = importScanByQueue.has(q.id) || dedupeScanningQueues.has(q.id) || ocrScanningQueues.has(q.id) || faceScanningQueues.has(q.id);
      const busy = repairBusy || encBusy || scanBusy;
      const meta = MODE_META[mode];
      const progress = current.active_progress?.queue_id === q.id ? current.active_progress : null;

      return {
        id: q.id,
        name: q.name,
        iconPath: meta.iconPath,
        modeLabel: meta.fullLabel,
        active: q.id === current.active_queue_id && currentPlatformView === "transcode",
        hideDivider: currentPlatformView === "transcode"
          ? idx === activeIdx - 1
          : settingsTabOpen && currentPlatformView === "settings" && idx === queues.length - 1,
        highlightIcon: mode === "encode" && (encBusy || hasEncoding),
        busy,
        count,
        progress: encBusy ? computeTabTotalProgressPct(q, qJobs, progress) : null,
        select: () => {
          if (currentPlatformView !== "transcode") {
            window.dispatchEvent(new CustomEvent("ms-request-switch-view", { detail: { view: "transcode" } }));
          }
          if (snapshot && q.id !== snapshot.active_queue_id) {
            if (checkedJobsLoadedQueueId) {
              persistCheckedJobsForQueue(checkedJobsLoadedQueueId);
            }
            saveCurrentSubtabScroll();
            pendingActiveQueueId = q.id;
            snapshot.active_queue_id = q.id;
            resetPagedCachesForSnapshot();
            updateBgLoadingIndicator();
            rebuildSourceLookups();
            const qJobs = snapshot.jobs.filter((j) => j.queue_id === q.id);
            if (selectedJobId && !qJobs.some((j) => j.id === selectedJobId)) {
              selectedJobId = null;
            }
            applySavedTabFilters(q.id);
            syncCheckedJobsForQueue(q.id, qJobs);
            renderAll();
            if (activeMode(q) === "organize") {
              loadOrganizeOverview(q.id, false);
            }
            invoke("select_queue_tab", { queueId: q.id })
              .then(() => { void refreshSnapshot(); })
              .catch((err) => {
                if (pendingActiveQueueId === q.id) pendingActiveQueueId = null;
                showToast(String(err), "warn");
              });
          } else {
            renderTabs();
          }
        },
        openQueue: () => {
          if (currentPlatformView !== "transcode") {
            window.dispatchEvent(new CustomEvent("ms-request-switch-view", { detail: { view: "transcode" } }));
          }
          saveCurrentSubtabScroll();
          setActiveEncodeSubView(q, "queue");
          if (snapshot && q.id !== snapshot.active_queue_id) {
            if (checkedJobsLoadedQueueId) {
              persistCheckedJobsForQueue(checkedJobsLoadedQueueId);
            }
            pendingActiveQueueId = q.id;
            snapshot.active_queue_id = q.id;
            resetPagedCachesForSnapshot();
            updateBgLoadingIndicator();
            rebuildSourceLookups();
            const tabJobs = snapshot.jobs.filter((j) => j.queue_id === q.id);
            if (selectedJobId && !tabJobs.some((j) => j.id === selectedJobId)) {
              selectedJobId = null;
            }
            applySavedTabFilters(q.id);
            syncCheckedJobsForQueue(q.id, tabJobs);
            renderAll();
            invoke("select_queue_tab", { queueId: q.id })
              .then(() => { void refreshSnapshot(); })
              .catch((err) => {
                if (pendingActiveQueueId === q.id) pendingActiveQueueId = null;
                showToast(String(err), "warn");
              });
          } else {
            renderWorkspace();
            renderActionBar();
            renderTabs();
          }
        },
        rename: () => {
          openPromptModal("Rename Resource Tab", "Tab name:", q.name, async (name: string) => {
            await invoke("rename_queue_tab", { queueId: q.id, name });
          });
        },
        close: queues.length > 1 ? () => requestCloseTab(q, count, busy) : undefined,
      };
    });

    chromeState.settings = settingsTabOpen ? {
      active: currentPlatformView === "settings",
      select: () => {
        window.dispatchEvent(new CustomEvent("ms-request-switch-view", { detail: { view: "settings" } }));
      },
      close: () => {
        settingsTabOpen = false;
        if (currentPlatformView === "settings") {
          window.dispatchEvent(new CustomEvent("ms-request-switch-view", { detail: { view: "transcode" } }));
        } else {
          renderTabs();
        }
      },
    } : null;
  }

  function requestCloseTab(q, count, isBusy) {
    if (snapshot.queues.length <= 1) {
      return showToast("At least one workspace tab must remain open.", "info");
    }
    if (count === 0 && !isBusy) {
      deleteQueueTab({ queueId: q.id }).catch((e) => showToast(String(e), "warn"));
      return;
    }
    if (isBusy) {
      return showToast("Pause or cancel active work in this tab before closing it.", "warn");
    }
    openModal(
      `Delete "${q.name}" tab?`,
      `<p>This ${(MODE_META[activeMode(q)] || MODE_META.encode).fullLabel} tab holds <strong>${count}</strong> item${count === 1 ? "" : "s"}. Deleting the tab removes its workspace list only — your original videos on disk are never touched.</p>`,
      [
        { label: "Cancel", cls: "btn", onClick: closeModal },
        {
          label: "Delete Tab",
          cls: "btn btn-danger",
          onClick: async () => {
            closeModal();
            try {
              await deleteQueueTab({ queueId: q.id });
              showToast(`Deleted tab "${q.name}"`, "info");
            } catch (err) {
              showToast(String(err), "warn");
            }
          },
        },
      ]
    );
  }

  function resolveAuthoritativeEncodeSelection(q: QueueTab | null, snapshotJobs: JobRecord[]): { readyIds: string[]; probingCount: number } {
    if (!q || checkedJobIds.size === 0) return { readyIds: [], probingCount: 0 };
    const byId = new Map<string, JobRecord>();
    const buf = bgBuffersByQueue.get(q.id);
    if (buf) {
      for (const [id, row] of buf.jobsById) byId.set(id, row);
    }
    for (const j of snapshotJobs) byId.set(j.id, j);

    const readyIds: string[] = [];
    let probingCount = 0;
    for (const id of checkedJobIds) {
      const job = byId.get(id) as LightweightJobRecord | undefined;
      if (!job) {
        // Checked ID on an unloaded page: include it and let backend validate membership & readiness
        readyIds.push(id);
        continue;
      }
      if (!isEncodeSelectableJob(job)) continue;
      const awaitingInitialStats = !job.probe && !job.error_message && (
        job.status_reason === "Computing media stats…" || job.status === "probing"
      );
      if (job._lightweight) {
        if (job.status === "probing" && !job.probe) {
          probingCount++;
        } else {
          readyIds.push(id);
        }
      } else if (awaitingInitialStats) {
        probingCount++;
      } else {
        readyIds.push(id);
      }
    }
    return { readyIds, probingCount };
  }

  function updateEncodeStartControl(q: QueueTab | null, jobs: JobRecord[]) {
    const { readyIds, probingCount } = resolveAuthoritativeEncodeSelection(q, jobs);
    const ready = readyIds.length;
    const probing = probingCount;
    if (ready === 0 && probing === 0 && hasPausedWaitingJobs(q, jobs)) {
      return {
        startDisabled: false,
        startLabel: "Resume Queue",
      };
    }
    return {
      startDisabled: ready === 0,
      startLabel: ready > 0
        ? `Start (${ready})`
        : probing > 0 ? `Waiting Stats (${probing})…` : "Start",
    };
  }

  function renderActionBar() {
    const q = activeQueue();
    if (!q || !snapshot) return;
    const mode = activeMode(q);
    const jobs = activeQueueJobs();
    const actions = defaultActions();
    actions.mode = mode;
    actions.forwardCount = getDefaultForwardPlan(q, jobs).jobIds.length;
    actions.forwardDisabled = actions.forwardCount === 0;

    if (mode === "encode") {
      const tabQueued = jobs.filter(isQueuedJob);
      const activeOrWaitingCount = tabQueued.filter((job) => ["ready", "queued", "probing", "encoding", "verifying", "publishing"].includes(job.status)).length;
      const activeJob = tabQueued.find((job) => ["encoding", "verifying", "publishing"].includes(job.status));
      const subView = activeEncodeSubView(q);
      actions.statsActive = subView === "stats";
      actions.queueActive = subView === "queue";
      actions.statsLabel = jobs.length === 0 ? "" : actions.statsActive ? "← Video List" : "Stats & Graphs";
      actions.queueLabel = jobs.length === 0 && tabQueued.length === 0
        ? ""
        : actions.queueActive ? "← Video List" : `Queue (${activeOrWaitingCount || tabQueued.length})`;
      actions.reviewCount = jobs.filter((job) => job.status === "needs_attention").length;
      actions.reviewActive = encodeFilters.status === "needs_attention";
      actions.toggleReview = () => {
        encodeFilters.status = encodeFilters.status === "needs_attention" ? "all" : "needs_attention";
        renderWorkspace();
        renderActionBar();
      };
      actions.pauseLabel = !actions.queueActive && activeJob ? (q.pause_after_current ? "Cancel pause" : "Pause after file") : "";
      actions.startHidden = actions.queueActive || actions.statsActive;
      persistCheckedJobsForQueue(q.id);
      Object.assign(actions, updateEncodeStartControl(q, jobs));
    } else if (mode === "explore") {
      const compCount = jobs.filter((job) => ["compress_balanced", "compress_compact"].includes(jobDecision(job))).length;
      actions.startDisabled = compCount === 0;
      actions.startLabel = compCount > 0 ? `Send ${compCount} to Transcode` : "Tag Videos to Compress";
    } else if (mode === "organize") {
      const trashCount = getOrgSelectedSet(q.id).size;
      const hasInlineCta = organizeSideTab === "duplicates" || organizeSideTab === "watermarks" || organizeSideTab === "faces" || organizeSideTab === "folder";
      actions.startHidden = Boolean(EMBEDDED_ORG_PANELS[organizeSideTab]) || (hasInlineCta && !(organizeSideTab === "duplicates" && trashCount > 0)) || (organizeSideTab === "largest" && trashCount === 0);
      const qDedupeBusy = dedupeScanningQueues.has(q.id);
      const qOcrBusy = ocrScanningQueues.has(q.id);
      const qFaceBusy = faceScanningQueues.has(q.id);
      actions.startDisabled = jobs.length === 0 || qDedupeBusy || qOcrBusy || qFaceBusy;
      if (trashCount > 0 && (organizeSideTab === "largest" || organizeSideTab === "duplicates")) {
        actions.startLabel = `Delete ${trashCount} Selected`;
      } else {
        actions.startLabel = "Organize";
      }
    } else {
      const repairItems = snapshot.tab_repair_items;
      const unrepaired = jobs.filter((job) => !["recovered", "partial_recovery"].includes(repairItems?.[job.id]?.status ?? ""));
      const busy = jobs.some((job) => ["diagnosing", "recovering"].includes(repairItems?.[job.id]?.status ?? ""));
      const count = unrepaired.length;
      actions.startDisabled = jobs.length === 0 || busy || count === 0;
      actions.startLabel = busy ? "Repairing…" : count ? `Repair ${count} Clip${count > 1 ? "s" : ""}` : "All Clips Repaired";
    }
    chromeState.actions = actions;
    renderEncodeStrip(q, jobs);
  }

  const statsProgressByQueue = new Map<string, StatsProgress>(); // queueId -> { done, total, current_file }
  const lastAutoProbeResumeAtByQueue = new Map<string, number>();
  function renderStatsProgressBanner(q: QueueTab | null, jobs: JobRecord[]) {
    if (!q || jobs.length === 0) {
      chromeState.probeProgress = null;
      return;
    }

    const pending = jobs.reduce((count, job) => {
      const stillProbing = !job.probe && !job.error_message && !job.source_path?.startsWith("mock://") && (
        job.status_reason === "Computing media stats…" ||
        ["listed", "ready", "queued", "probing"].includes(job.status)
      );
      return count + Number(stillProbing);
    }, 0);
    const progress = statsProgressByQueue.get(q.id);
    if (!pending && (!progress || progress.done >= progress.total)) {
      chromeState.probeProgress = null;
      return;
    }
    // Always trust backend progress counts when active: for paged tabs (>500 items),
    // `jobs` only holds the first 200 rows so `pending` drops to 0 while files 201..N
    // are still being probed, which previously pinned the bar at N/N (100%).
    const hasBackendProgress = Boolean(progress && progress.total > 0);
    const total = hasBackendProgress ? progress!.total : jobs.length;
    const done = hasBackendProgress
      ? Math.min(total, Math.max(0, progress!.done))
      : Math.max(0, total - pending);
    const pct = total > 0 ? Math.min(99, Math.floor((100 * done) / total)) : 0;
    chromeState.probeProgress = {
      label: `Stats ${done.toLocaleString()}/${total.toLocaleString()}`,
      file: progress?.current_file ? `· ${progress.current_file}` : "",
      percent: done >= total ? 100 : pct,
    };
  }

  function renderImportScanBanner(q: QueueTab | null) {
    if (!q) {
      chromeState.importScan = null;
      return;
    }
    const st = importScanByQueue.get(q.id);
    if (!st) {
      chromeState.importScan = null;
      return;
    }
    const p = st.progress;
    const done = p ? (p.probed || p.discovered || 0) : 0;
    const total = p?.total ?? 0;
    const pct = total > 0 ? Math.min(100, Math.round((done / total) * 100)) : 0;
    chromeState.importScan = {
      queueName: st.queueName,
      label: total > 0
        ? `Scanning media into "${st.queueName}" (${done.toLocaleString()} / ${total.toLocaleString()})`
        : done > 0
          ? `Scanning media into "${st.queueName}" (${done.toLocaleString()} found)…`
          : `Scanning folder into "${st.queueName}"…`,
      file: p?.current_file ? `· ${p.current_file}` : "",
      percent: pct,
      cancel: () => { void invoke("cancel_import_scan"); },
    };
  }

  const lineageExpandedByQueue = new Set<string>();
  const rescanningTargets = new Set<string>();
  const rescanProgressByKey = new Map<string, { queue_id: string; root_path: string | null; dirs_checked: number; percent: number; current_dir: string }>();
  const removingSourceTargets = new Set<string>();

  async function removeTabSource(q: QueueTab, sourcePath: string, kind: "folder" | "file") {
    const key = `${q.id}::${sourcePath}`;
    if (removingSourceTargets.has(key)) return;
    removingSourceTargets.add(key);
    renderLineageBar();
    syncFooterTasks();
    try {
      const removed = await invoke<number>("remove_tab_source", { queueId: q.id, sourcePath, kind });
      if (removed > 0) {
        bgBuffersByQueue.delete(q.id);
        showToast(`Removed ${removed.toLocaleString()} item${removed === 1 ? "" : "s"} from tab (files kept on disk).`, "info");
        await refreshSnapshot();
      } else {
        showToast("No removable items found for this source (active encodes are skipped).", "info");
      }
    } catch (err) {
      showToast(String(err), "warn");
    } finally {
      removingSourceTargets.delete(key);
      renderLineageBar();
      syncFooterTasks();
    }
  }

  async function rescanTabFolders(q: QueueTab, rootPath?: string) {
    const targetKey = rootPath ? `${q.id}::${rootPath}` : "";
    if (rescanningQueues.has(q.id) || (targetKey && rescanningTargets.has(targetKey))) return;
    if (targetKey) {
      rescanningTargets.add(targetKey);
    } else {
      rescanningQueues.add(q.id);
    }
    renderLineageBar();
    renderFooter();
    if (activeQueue()?.id === q.id && activeMode(q) === "explore") {
      renderExploreView(q, activeQueueJobs());
    }
    try {
      const rep = await invoke<{
        roots_scanned: number;
        dirs_checked: number;
        dirs_skipped_unchanged: number;
        added_count: number;
        updated_count: number;
        removed_count: number;
        unchanged_count: number;
        elapsed_ms: number;
      }>("rescan_tab_folders", { queueId: q.id, rootPath: rootPath ?? null });
      if (rep.roots_scanned === 0) {
        showToast("No local folders attached to this tab to rescan.", "info");
      } else {
        const parts: string[] = [];
        if (rep.added_count > 0) parts.push(`+${rep.added_count} new`);
        if (rep.updated_count > 0) parts.push(`${rep.updated_count} updated`);
        if (rep.removed_count > 0) parts.push(`${rep.removed_count} removed`);
        const summary = parts.length > 0 ? parts.join(", ") : "no changes";
        const skipped = rep.dirs_skipped_unchanged > 0 ? ` · ${rep.dirs_skipped_unchanged} unchanged folders skipped` : "";
        showToast(`Delta rescan (${rep.elapsed_ms} ms): ${summary}${skipped}`, "ok");
        if (rep.added_count > 0 || rep.updated_count > 0) {
          invoke("resume_pending_probes").catch(() => {});
        }
        if (rep.added_count > 0 || rep.updated_count > 0 || rep.removed_count > 0) {
          bgBuffersByQueue.delete(q.id);
          await refreshSnapshot();
        }
      }
    } catch (err) {
      showToast(String(err), "warn");
    } finally {
      if (targetKey) {
        rescanningTargets.delete(targetKey);
        rescanProgressByKey.delete(targetKey);
      } else {
        rescanningQueues.delete(q.id);
        rescanProgressByKey.delete(q.id);
      }
      renderLineageBar();
      renderFooter();
      const aq = activeQueue();
      if (aq && aq.id === q.id && activeMode(aq) === "explore") {
        renderExploreView(aq, activeQueueJobs());
      }
    }
  }

  function renderLineageBar() {
    const q = activeQueue();
    const jobs = activeQueueJobs();
    renderImportScanBanner(q);
    if (!q || jobs.length === 0) {
      chromeState.lineage = null;
      renderStatsProgressBanner(null, []);
      return;
    }
    if (!settingsView.showStatusBar && activeMode(q) === "encode" && activeEncodeSubView(q) === "queue") {
      chromeState.lineage = null;
      renderStatsProgressBanner(q, jobs);
      return;
    }
    const meta = activeTabMeta(q);
    const summary = snapshot?.tab_job_summaries?.[q.id];
    const isPaged = Boolean(snapshot?.jobs_paged && q.id === snapshot.active_queue_id && summary);
    const totalCount = isPaged && summary ? summary.total_count : jobs.length;
    const totalBytes = isPaged && summary
      ? summary.total_bytes
      : jobs.reduce((sum, job) => sum + (job.input_bytes || 0), 0);

    const tabRescanning = rescanningQueues.has(q.id);
    const rawSources: { path: string; kind: "folder" | "file"; count: number; bytes: number }[] =
      summary?.sources && summary.sources.length > 0
        ? summary.sources.map((s) => ({
            path: s.path,
            kind: s.kind === "folder" ? "folder" : "file",
            count: s.count,
            bytes: s.bytes,
          }))
        : (() => {
            const grouped = new Map<string, { path: string; kind: "folder" | "file"; count: number; bytes: number }>();
            for (const job of jobs) {
              const sr = (job.source_root || "").trim();
              const isFolder = Boolean(sr);
              const key = isFolder ? sr : job.source_path;
              const existing = grouped.get(key);
              if (existing) {
                existing.count += 1;
                existing.bytes += job.input_bytes || 0;
              } else {
                grouped.set(key, {
                  path: key,
                  kind: isFolder ? "folder" : "file",
                  count: 1,
                  bytes: job.input_bytes || 0,
                });
              }
            }
            return Array.from(grouped.values()).sort((a, b) =>
              a.kind === b.kind ? b.bytes - a.bytes : a.kind === "folder" ? -1 : 1
            );
          })();
    const tabRescanProg = rescanProgressByKey.get(q.id);
    const sources = rawSources.map((item) => {
      const itemKey = `${q.id}::${item.path}`;
      const itemProg = rescanProgressByKey.get(itemKey);
      const isItemRescanning = tabRescanning || rescanningTargets.has(itemKey);
      return {
        path: item.path,
        label: item.path,
        kind: item.kind,
        count: item.count,
        bytes: item.bytes,
        bytesLabel: fmtBytes(item.bytes),
        rescanning: isItemRescanning,
        rescanPercent: itemProg ? itemProg.percent : (tabRescanning && tabRescanProg ? tabRescanProg.percent : null),
        rescan: () => { void rescanTabFolders(q, item.path); },
        removing: removingSourceTargets.has(itemKey),
        remove: () => { void removeTabSource(q, item.path, item.kind); },
      };
    });

    const firstPath = rawSources[0]?.path || meta.resource_source || `${totalCount.toLocaleString()} attached resource${totalCount === 1 ? "" : "s"}`;
    const totalBytesLabel = fmtBytes(totalBytes);
    chromeState.lineage = {
      queueId: q.id,
      forwardedFrom: meta.forwarded_from,
      source: meta.resource_source || `${totalCount.toLocaleString()} attached resource${totalCount === 1 ? "" : "s"}`,
      firstPath,
      totalBytesLabel,
      summary: `${MODE_META[activeMode(q)].fullLabel} · ${totalCount.toLocaleString()} items · ${totalBytesLabel}`,
      rescanning: tabRescanning,
      rescanPercent: tabRescanProg ? tabRescanProg.percent : null,
      rescan: () => { void rescanTabFolders(q); },
      addFolder: () => { void pickFolder(); },
      addFiles: () => { void pickFiles(); },
      sources,
      expanded: lineageExpandedByQueue.has(q.id),
      toggleExpanded: () => {
        if (lineageExpandedByQueue.has(q.id)) {
          lineageExpandedByQueue.delete(q.id);
        } else {
          lineageExpandedByQueue.add(q.id);
        }
        renderLineageBar();
      },
    };
    renderStatsProgressBanner(q, jobs);
  }

  let lastWarmedPosterTabSig = "";
  let activePreviewTask: { active: boolean; job_id: string; file_name: string } | null = null;
  let activePosterWarm: { queue_id: string; done: number; total: number; current_file: string; active: boolean; job_files: [string, string][] } | null = null;
  let lastPosterWarmState: typeof chromeState.posterWarm = null;
  const posterWarmErrors = new Map<string, string>();
  const posterWarmDoneJobs = new Set<string>();

  function findJobById(jobId: string | null, q: QueueTab | null = activeQueue(), fallbackJobs?: JobRecord[]): JobRecord | null {
    if (jobId) {
      const fromEncode = encodeJobsById.get(jobId);
      if (fromEncode && (!q || fromEncode.queue_id === q.id)) return fromEncode;
      if (q) {
        const fromBuf = bgBuffersByQueue.get(q.id)?.jobsById.get(jobId);
        if (fromBuf) return fromBuf;
      }
      const fromFallback = fallbackJobs?.find((x) => x.id === jobId);
      if (fromFallback) return fromFallback;
      const fromSnap = snapshot?.jobs.find((x) => x.id === jobId && (!q || x.queue_id === q.id));
      if (fromSnap) return fromSnap;
      for (const cache of pagedJobsByKey.values()) {
        if (q && cache.queueId !== q.id) continue;
        const found = cache.items.find((x) => x.id === jobId);
        if (found) return found;
      }
    }
    return fallbackJobs?.[0] ?? null;
  }

  function triggerBackgroundPosterWarm(q: QueueTab | null, jobs: JobRecord[]) {
    const needsPosters = settingsView.showInlinePreview
      || showEncodePreviewCol
      || encodeViewMode === "gallery"
      || exploreViewMode === "gallery"
      || (q != null && activeMode(q) === "explore");
    if (!needsPosters || !tasksView.policy.previews_enabled || tasksView.policy.previews_paused) {
      lastWarmedPosterTabSig = "";
      return;
    }
    if (!q || jobs.length === 0) return;
    const sig = `${q.id}:${jobs.length}`;
    if (sig === lastWarmedPosterTabSig) return;
    lastWarmedPosterTabSig = sig;
    void invoke("warm_tab_posters", { queueId: q.id }).catch(() => {});
  }

  window.addEventListener("ms-bg-previews-resumed", () => {
    lastWarmedPosterTabSig = "";
    const q = activeQueue();
    if (q) triggerBackgroundPosterWarm(q, activeQueueJobs());
  });

  type OfflineMountInfo = { mount_point: string; affected_count: number; is_network_like: boolean };
  type TabDriveStatus = { offline_mounts: OfflineMountInfo[]; total_checked: number; offline_count: number; all_offline: boolean };
  const tabDriveStatusByQueue = new Map<string, TabDriveStatus>();
  let lastDriveCheckSig = "";

  function renderDriveOfflineBanner(queueId: string) {
    const banner = $("drive-offline-banner");
    if (!banner) return;
    const st = tabDriveStatusByQueue.get(queueId);
    if (!st || !st.offline_mounts.length) {
      banner.classList.add("hidden");
      banner.innerHTML = "";
      return;
    }
    const mounts = st.offline_mounts.map((m) => m.mount_point).join(", ");
    banner.classList.remove("hidden");
    banner.innerHTML = `
      <div class="drive-offline-copy">
        <div class="drive-offline-title">Drive dismounted: ${escapeHtml(mounts)} (${st.offline_count.toLocaleString()}/${st.total_checked.toLocaleString()} files offline)</div>
        <div class="drive-offline-sub">Most operations (encoding, previews, scans, moving, deleting) are unavailable until reconnected. Cached metadata remains viewable.</div>
      </div>
      <button type="button" id="btn-recheck-drive" class="btn btn-sm btn-warn-outline">Recheck Drive</button>
    `;
    const btn = queryHtml(banner, "#btn-recheck-drive");
    if (btn) {
      btn.onclick = () => {
        btn.textContent = "Checking…";
        void refreshTabDriveStatus(queueId, true);
      };
    }
  }

  async function refreshTabDriveStatus(queueId: string, force = false) {
    const jobs = activeQueueJobs();
    const sig = `${queueId}:${jobs.length}`;
    if (!force && sig === lastDriveCheckSig && tabDriveStatusByQueue.has(queueId)) {
      renderDriveOfflineBanner(queueId);
      return;
    }
    lastDriveCheckSig = sig;
    try {
      const st = await invoke<TabDriveStatus>("check_tab_drive_status", { queueId });
      tabDriveStatusByQueue.set(queueId, st);
      if (activeQueue()?.id === queueId) {
        renderDriveOfflineBanner(queueId);
      }
    } catch {
      // Ignore transient IPC errors
    }
  }

  function renderWorkspace() {
    const q = activeQueue();
    if (!q) return;
    applySavedTabFilters(q.id);
    const mode = activeMode(q);
    const jobs = activeQueueJobs();
    triggerBackgroundPosterWarm(q, jobs);
    renderDriveOfflineBanner(q.id);
    void refreshTabDriveStatus(q.id);

    const views = {
      explore: $("mode-view-explore"),
      encode: $("mode-view-encode"),
      organize: $("mode-view-organize"),
      repair: $("mode-view-repair"),
    };
    Object.values(views).forEach((el) => el.classList.add("hidden"));
    if (mode !== "explore" || !jobs.length) {
      chromeState.explore = null;
      chromeState.forwardReady = null;
    }

    if (jobs.length === 0 && mode !== "organize") {
      $("empty-drop-state").classList.remove("hidden");
      renderEmptyState(q, mode);
      restoreSubtabScrollIfChanged(q);
      return;
    }
    $("empty-drop-state").classList.add("hidden");

    if (mode !== "organize" && activeEmbeddedTool !== null) {
      activeEmbeddedTool = null;
      window.dispatchEvent(new CustomEvent("ms-org-tool-deactivated"));
    }

    if (mode === "explore") {
      views.explore.classList.remove("hidden");
      renderExploreView(q, jobs);
    } else if (mode === "organize") {
      views.organize.classList.remove("hidden");
      renderOrganizeView(q, jobs);
    } else if (mode === "repair") {
      views.repair.classList.remove("hidden");
      renderRepairView(q, jobs);
    } else {
      views.encode.classList.remove("hidden");
      const listView = $("tab-encode-list-view");
      const statsView = $("tab-encode-stats-view");
      const queueView = $("tab-encode-queue-view");
      const subView = activeEncodeSubView(q);
      listView?.classList.toggle("hidden", subView !== "list");
      statsView?.classList.toggle("hidden", subView !== "stats");
      queueView?.classList.toggle("hidden", subView !== "queue");
      if (subView === "queue") {
        renderTabQueueView(q, jobs);
      } else if (subView === "stats") {
        renderStatsGraphView(statsView, q, jobs, { mode: "encode" });
      } else {
        renderBanners(q, jobs);
        renderQueueList(q, jobs);
      }
    }
    restoreSubtabScrollIfChanged(q);
  }

  async function switchQueueModeOptimistic(q: QueueTab, nextMode: WorkspaceMode, showModeToast = false) {
    const prevMode = activeMode(q);
    if (prevMode === nextMode) return;
    saveCurrentSubtabScroll();
    const t0 = performance.now();
    pendingTabTypeByQueue.set(q.id, nextMode);
    q.tab_type = nextMode;
    sidebarMode = nextMode === "explore" || nextMode === "repair" ? "job" : "setup";
    renderTabs();
    renderActionBar();
    renderWorkspace();
    renderSidebar();
    const optimisticRenderMs = performance.now() - t0;
    if (nextMode === "organize") {
      loadOrganizeOverview(q.id, false);
    }
    if (showModeToast) {
      showToast(`Switched "${q.name}" to ${(MODE_META[nextMode] || MODE_META.encode).fullLabel} mode`, "info");
    }
    try {
      const tIpc = performance.now();
      await invoke("set_queue_tab_type", { queueId: q.id, tabType: nextMode });
      console.log("[perf]", {
        op: "switchQueueMode",
        tab: q.name,
        from: prevMode,
        to: nextMode,
        optimisticRenderMs: +optimisticRenderMs.toFixed(1),
        ipcMs: +(performance.now() - tIpc).toFixed(1),
      });
    } catch (err) {
      pendingTabTypeByQueue.delete(q.id);
      q.tab_type = prevMode;
      renderAll();
      showToast(String(err), "warn");
    }
  }

  function renderEmptyState(q: QueueTab, mode: WorkspaceMode) {
    chromeState.emptyWorkspace = {
      queueName: q.name,
      mode,
      select: async (nextMode) => {
        await switchQueueModeOptimistic(q, nextMode, false);
      },
    };
  }

  function renderExploreView(q: QueueTab, rawJobs: JobRecord[]) {
    const bgBuf = snapshot?.jobs_paged && q.id === snapshot.active_queue_id ? bgBuffersByQueue.get(q.id) : null;
    const jobs = bgBuf && bgBuf.jobsLoadedCount > rawJobs.length ? getLoadedJobsFromBuffer(bgBuf) : rawJobs;
    const counts = { all: jobs.length, unreviewed: 0, compress: 0, protected: 0, repair: 0 };
    const compress: JobRecord[] = [];
    const repair: JobRecord[] = [];
    const visible: JobRecord[] = [];
    let maxBytes = 1;
    let maxBr = 1;
    let maxDur = 1;
    for (const job of jobs) {
      const decision = jobDecision(job);
      const category = decision === "compress_balanced" || decision === "compress_compact" ? "compress" : decision;
      counts[category]++;
      maxBytes = Math.max(maxBytes, job.input_bytes || 0);
      const vi = jobVideoInfo(job);
      maxBr = Math.max(maxBr, vi.br || 0);
      maxDur = Math.max(maxDur, vi.dur || 0);
      if (exploreFilterMode === "all" || category === exploreFilterMode) visible.push(job);
      if (category === "compress") compress.push(job);
      else if (category === "repair") repair.push(job);
    }
    const sorted = visible.map((job) => ({ job, info: jobVideoInfo(job) }));
    sorted.sort(sortMode === "bitrate"
      ? (a, b) => b.info.br - a.info.br
      : (a, b) => b.job.input_bytes - a.job.input_bytes);

    const buildSlice = (start: number, end: number) => {
      if (exploreViewMode === "stats") return [];
      const lo = Math.max(0, Math.min(sorted.length, start));
      const hi = Math.max(lo, Math.min(sorted.length, end));
      const out = [];
      for (let i = lo; i < hi; i++) {
        const { job, info } = sorted[i];
        const m = computeMetricBar(job.input_bytes || 0, info.br || 0, info.mbps || 0, info.dur || 0, maxBytes, maxBr, maxDur);
        out.push({
          id: job.id,
          name: jobFileName(job),
          source: job.source_rel_path,
          posterUrl: jobPosterUrl(job.id),
          decision: jobDecision(job),
          codec: info.codec,
          resolution: info.res,
          bitrate: info.mbps,
          duration: info.dur,
          bytes: job.input_bytes,
          percent: Math.max(4, Math.round(100 * job.input_bytes / maxBytes)),
          metricPercent: m.percent,
          metricLabel: m.label,
          selected: selectedJobId === job.id,
        });
      }
      return out;
    };

    chromeState.explore = {
      display: exploreViewMode,
      filter: exploreFilterMode,
      sort: sortMode === "bitrate" ? "bitrate" : "largest",
      showPreview: showEncodePreviewCol,
      metricBar: metricBarMode,
      counts,
      totalCount: sorted.length,
      selectedId: selectedJobId,
      buildSlice,
      select: (id) => {
        selectedJobId = id;
        sidebarMode = "job";
        sidebarOpen = true;
        renderAll();
      },
      tag: async (id, decision) => {
        selectedJobId = id;
        await setJobDecision({ jobId: id, decision });
      },
      detach: (id) => removePendingJobs({ jobIds: [id] }),
      changeDisplay: (display) => {
        saveCurrentSubtabScroll();
        exploreViewMode = display;
        if (display === "list" || display === "gallery") {
          try { localStorage.setItem("ms_explore_view_mode", display); } catch {}
        }
        renderExploreView(q, jobs);
        restoreSubtabScrollIfChanged(q);
      },
      changeFilter: (filter) => {
        exploreFilterMode = filter;
        persistActiveTabFiltersIfChanged(q);
        renderExploreView(q, jobs);
      },
      changeSort: (sort) => {
        sortMode = sort;
        persistActiveTabFiltersIfChanged(q);
        renderExploreView(q, jobs);
      },
      togglePreview: () => {
        showEncodePreviewCol = !showEncodePreviewCol;
        try { localStorage.setItem("ms_encode_preview_col", showEncodePreviewCol ? "1" : "0"); } catch {}
        triggerBackgroundPosterWarm(q, jobs);
        renderExploreView(q, jobs);
      },
      changeMetricBar: (metric) => {
        metricBarMode = metric;
        try { localStorage.setItem("ms_metric_bar_mode", metric); } catch {}
        renderExploreView(q, jobs);
      },
      renderStats: (container) => renderStatsGraphView(container, q, sorted.map(({ job }) => job), { mode: "explore", totalUnfiltered: jobs.length }),
      rescanning: rescanningQueues.has(q.id),
      rescan: () => rescanTabFolders(q),
    };
    chromeState.forwardReady = exploreViewMode !== "stats" && (compress.length || repair.length) ? {
      compress: compress.length,
      repair: repair.length,
      compressBytes: compress.reduce((sum, job) => sum + job.input_bytes, 0),
      forwardCompress: () => openForwardModal(compress.map((job) => job.id), "encode", "clips tagged for compression", false),
      forwardRepair: () => openForwardModal(repair.map((job) => job.id), "repair", "damaged clips for repair", false),
    } : null;
  }

  function computeDualProgressMetrics(q, jobs, prog) {
    const batchJobs = (jobs || []).filter(isQueuedJob);
    if (batchJobs.length === 0) return null;

    const doneJobs = batchJobs.filter((j) => ["completed", "below_savings_target"].includes(j.status));
    const completedJobs = batchJobs.filter((j) => j.status === "completed");
    const waitingJobs = batchJobs.filter((j) => ["queued", "ready", "probing"].includes(j.status));
    const failedJobs = batchJobs.filter((j) => j.status === "failed");
    const warnJobs = batchJobs.filter((j) => ["interrupted", "needs_attention", "canceled"].includes(j.status));
    const issueCount = failedJobs.length + warnJobs.length;
    const runningJobs = getOrderedActiveQueueJobs(q?.id || "", batchJobs);
    const activeJob = runningJobs[0] || null;
    const liveProg = activeJob ? getJobLiveProgress(activeJob.id, prog) : null;

    let curPct = 0;
    let curTitle = "";
    let curStat = "";
    if (activeJob) {
      if (["verifying", "publishing"].includes(activeJob.status)) {
        curPct = 99;
        curTitle = `${jobFileName(activeJob)} (${statusLabel(activeJob.status)})`;
        curStat = "99%";
      } else {
        const dur = liveProg?.duration_secs || activeJob.probe?.format?.duration_secs || 0;
        const outTime = liveProg?.out_time_secs || 0;
        curPct = dur > 0 ? Math.min(100, (outTime / dur) * 100) : 0;
        const parts = [`${curPct.toFixed(1)}%`];
        if (liveProg?.speed) parts.push(`${liveProg.speed.toFixed(2)}x`);
        if (liveProg?.eta_secs) parts.push(`ETA ${fmtDuration(liveProg.eta_secs)}`);
        curTitle = jobFileName(activeJob);
        curStat = parts.join(" · ");
      }
    } else if (waitingJobs.length > 0) {
      curPct = 0;
      curTitle = `${q?.is_paused ? "Paused · Next" : "Next"}: ${jobFileName(waitingJobs[0])}`;
      curStat = "Waiting";
    } else {
      curPct = 100;
      if (failedJobs.length > 0) {
        curTitle = warnJobs.length > 0
          ? `Finished (${failedJobs.length} failed, ${warnJobs.length} need review)`
          : `Finished (${failedJobs.length} failed)`;
        curStat = "Failed";
      } else if (warnJobs.length > 0) {
        curTitle = `Finished (${warnJobs.length} need review)`;
        curStat = "Review";
      } else {
        curTitle = "All queued videos finished";
        curStat = "100%";
      }
    }

    const totalBytes = batchJobs.reduce((s, j) => s + (j.input_bytes || 0), 0);
    const doneBytes = doneJobs.reduce((s, j) => s + (j.input_bytes || 0), 0);
    const errBytes = failedJobs.reduce((s, j) => s + (j.input_bytes || 0), 0);
    const warnBytes = warnJobs.reduce((s, j) => s + (j.input_bytes || 0), 0);
    const activeFracBytes = runningJobs.reduce((sum, rj) => {
      if (["verifying", "publishing"].includes(rj.status)) return sum + (rj.input_bytes || 0) * 0.99;
      const rp = getJobLiveProgress(rj.id, prog);
      const rDur = rp?.duration_secs || rj.probe?.format?.duration_secs || 0;
      const rPct = rDur > 0 && rp ? Math.min(100, (rp.out_time_secs / rDur) * 100) : 0;
      return sum + (rj.input_bytes || 0) * (rPct / 100);
    }, 0);
    const totOkPct = totalBytes > 0
      ? Math.min(100, (doneBytes / totalBytes) * 100)
      : (batchJobs.length > 0 ? (doneJobs.length / batchJobs.length) * 100 : 0);
    const totActivePct = totalBytes > 0
      ? Math.min(Math.max(0, 100 - totOkPct), (activeFracBytes / totalBytes) * 100)
      : 0;
    const totErrPct = totalBytes > 0
      ? Math.min(Math.max(0, 100 - totOkPct - totActivePct), (errBytes / totalBytes) * 100)
      : (batchJobs.length > 0 ? Math.min(Math.max(0, 100 - totOkPct), (failedJobs.length / batchJobs.length) * 100) : 0);
    const totWarnPct = totalBytes > 0
      ? Math.min(Math.max(0, 100 - totOkPct - totActivePct - totErrPct), (warnBytes / totalBytes) * 100)
      : (batchJobs.length > 0 ? Math.min(Math.max(0, 100 - totOkPct - totErrPct), (warnJobs.length / batchJobs.length) * 100) : 0);
    const totPct = Math.min(100, totOkPct + totActivePct);
    const totTitle = `${doneJobs.length} / ${batchJobs.length} videos · ${fmtBytes(doneBytes + activeFracBytes)} / ${fmtBytes(totalBytes)}`;
    const totStat = `${totPct.toFixed(1)}%`;

    let summaryText = "";
    if (completedJobs.length > 0) {
      const sumIn = completedJobs.reduce((s, j) => s + (j.input_bytes || 0), 0);
      const sumOut = completedJobs.reduce((s, j) => s + (j.output_bytes || 0), 0);
      if (sumIn > 0 && sumOut > 0) {
        const delta = sumIn - sumOut;
        const pctSaved = Math.round((delta / sumIn) * 100);
        const deltaLabel = delta >= 0
          ? `${pctSaved}% smaller · ${fmtBytes(delta)} saved`
          : `+${Math.abs(pctSaved)}% larger · +${fmtBytes(Math.abs(delta))}`;
        const keptCount = completedJobs.filter((j) => j.cleanup_outcome !== "trashed").length;
        summaryText = `${fmtBytes(sumIn)} → ${fmtBytes(sumOut)} (${deltaLabel}) · ${keptCount} kept`;
      }
    }

    const allCleanDone = !activeJob && waitingJobs.length === 0 && issueCount === 0 && completedJobs.length > 0;
    const curTone = !activeJob && waitingJobs.length === 0
      ? (failedJobs.length > 0 ? "is-err" : warnJobs.length > 0 ? "is-warn" : allCleanDone ? "is-ok" : "")
      : "";

    return {
      activeJob,
      completedJobs,
      curPct,
      curTitle,
      curStat,
      curTone,
      totPct,
      totOkPct,
      totActivePct,
      totErrPct,
      totWarnPct,
      totTitle,
      totStat,
      summaryText,
    };
  }

  function buildDualProgressCardHtml(q, jobs, prog, opts: { inQueuePage?: boolean } = {}) {
    const m = computeDualProgressMetrics(q, jobs, prog);
    if (!m) return "";
    const inQueuePage = Boolean(opts.inQueuePage);
    return `
      <div class="dual-progress-card ${inQueuePage ? "in-queue-page" : "is-clickable"}" data-dual-prog-card ${inQueuePage ? "" : `role="button" tabindex="0" title="Click to open Queue page"`}>
        <div class="dual-prog-header">
          <div class="inline-row" style="gap:8px;min-width:0;flex-wrap:wrap;">
            <strong>${m.activeJob ? "Encoding Queue Active" : m.completedJobs.length > 0 ? "Queue Progress" : "Queue Ready"}</strong>
            ${m.summaryText ? `<span class="muted tabular-nums" data-dual-summary>${escapeHtml(m.summaryText)}</span>` : ""}
            ${inQueuePage ? "" : `<span class="dual-prog-open-hint">Open Queue →</span>`}
          </div>
          <div class="inline-row" style="gap:6px;flex-wrap:wrap;">
            ${m.activeJob && !inQueuePage ? `<button type="button" class="btn btn-sm btn-secondary" data-dual-live>Live</button>` : ""}
            ${m.completedJobs.length > 0 ? `<button type="button" class="btn btn-sm btn-secondary" data-dual-show>Show Output</button><button type="button" class="btn btn-sm btn-primary" data-dual-review>Manage Files…</button>` : ""}
          </div>
        </div>
        <div class="dual-prog-bars">
          ${inQueuePage && m.activeJob ? "" : `
          <div class="dual-prog-item">
            <div class="dual-prog-row">
              <span class="truncate" style="min-width:0;" title="${escapeHtml(m.curTitle)}"><strong>Current Video:</strong> <span data-dual-cur-title>${escapeHtml(m.curTitle)}</span></span>
              <span class="tabular-nums muted" style="flex-shrink:0;font-weight:600;" data-dual-cur-stat>${escapeHtml(m.curStat)}</span>
            </div>
            <div class="dual-prog-track"><div class="dual-prog-fill ${m.curTone}" data-dual-cur-fill style="width:${m.curPct.toFixed(1)}%"></div></div>
          </div>`}
          <div class="dual-prog-item">
            <div class="dual-prog-row">
              <span class="truncate" style="min-width:0;"><strong>Total Progress:</strong> <span data-dual-tot-title>${escapeHtml(m.totTitle)}</span></span>
              <span class="tabular-nums muted" style="flex-shrink:0;font-weight:600;" data-dual-tot-stat>${escapeHtml(m.totStat)}</span>
            </div>
            <div class="dual-prog-track is-segmented"><div class="dual-prog-seg is-ok" data-dual-tot-ok style="width:${m.totOkPct.toFixed(2)}%"></div><div class="dual-prog-seg is-active" data-dual-tot-active style="width:${m.totActivePct.toFixed(2)}%"></div><div class="dual-prog-seg is-err" data-dual-tot-err style="width:${m.totErrPct.toFixed(2)}%"></div><div class="dual-prog-seg is-warn" data-dual-tot-warn style="width:${m.totWarnPct.toFixed(2)}%"></div></div>
          </div>
        </div>
      </div>
    `;
  }

  function wireDualProgressCardActions(rootEl, q, jobs, prog) {
    if (!rootEl) return;
    const m = computeDualProgressMetrics(q, jobs, prog);
    if (!m) return;
    const card = queryHtml(rootEl, "[data-dual-prog-card]");
    if (card && card.classList.contains("is-clickable")) {
      const openQueuePage = () => {
        setActiveEncodeSubView(q, "queue");
        renderWorkspace();
        renderActionBar();
      };
      card.addEventListener("click", (ev) => {
        if (asElement(ev.target)?.closest("button, a, input, select")) return;
        openQueuePage();
      });
      card.addEventListener("keydown", (ev) => {
        if (ev.key === "Enter" || ev.key === " ") {
          if (asElement(ev.target)?.closest("button, a, input, select")) return;
          ev.preventDefault();
          openQueuePage();
        }
      });
    }
    queryHtml(rootEl, "[data-dual-live]")?.addEventListener("click", () => {
      if (m.activeJob) openLivePreviewModal(m.activeJob.id);
    });
    queryHtml(rootEl, "[data-dual-show]")?.addEventListener("click", () => {
      if (m.completedJobs.length > 0) invoke("reveal_output", { path: m.completedJobs[0].destination_path });
    });
    queryHtml(rootEl, "[data-dual-review]")?.addEventListener("click", () => openReviewOriginalsModal(q.id));
  }

  function updateDualProgressBarsDom(q, jobs, prog) {
    const m = computeDualProgressMetrics(q, jobs, prog);
    if (!m) return;
    queryHtmlAll(document, "[data-dual-prog-card]").forEach((card) => {
      const cTitle = queryHtml(card, "[data-dual-cur-title]");
      const cStat = queryHtml(card, "[data-dual-cur-stat]");
      const cFill = queryHtml(card, "[data-dual-cur-fill]");
      const tTitle = queryHtml(card, "[data-dual-tot-title]");
      const tStat = queryHtml(card, "[data-dual-tot-stat]");
      const tOk = queryHtml(card, "[data-dual-tot-ok]");
      const tAct = queryHtml(card, "[data-dual-tot-active]");
      const tErr = queryHtml(card, "[data-dual-tot-err]");
      const tWarn = queryHtml(card, "[data-dual-tot-warn]");
      if (cTitle) cTitle.textContent = m.curTitle;
      if (cStat) cStat.textContent = m.curStat;
      if (cFill) {
        cFill.style.width = `${m.curPct.toFixed(1)}%`;
        cFill.className = `dual-prog-fill ${m.curTone}`.trim();
      }
      if (tTitle) tTitle.textContent = m.totTitle;
      if (tStat) tStat.textContent = m.totStat;
      if (tOk) tOk.style.width = `${m.totOkPct.toFixed(2)}%`;
      if (tAct) tAct.style.width = `${m.totActivePct.toFixed(2)}%`;
      if (tErr) tErr.style.width = `${m.totErrPct.toFixed(2)}%`;
      if (tWarn) tWarn.style.width = `${m.totWarnPct.toFixed(2)}%`;
    });
    const curStripStat = m.activeJob
      ? (["verifying", "publishing"].includes(m.activeJob.status) ? "99%" : `${m.curPct.toFixed(1)}%`)
      : m.curStat;
    queryHtmlAll(document, "[data-encode-strip-progress]").forEach((strip) => {
      const cFill = queryHtml(strip, "[data-strip-cur-fill]");
      const cStat = queryHtml(strip, "[data-strip-cur-stat]");
      const tOk = queryHtml(strip, "[data-strip-tot-ok]");
      const tAct = queryHtml(strip, "[data-strip-tot-active]");
      const tErr = queryHtml(strip, "[data-strip-tot-err]");
      const tWarn = queryHtml(strip, "[data-strip-tot-warn]");
      const tStat = queryHtml(strip, "[data-strip-tot-stat]");
      if (cFill) {
        cFill.style.width = `${m.curPct.toFixed(1)}%`;
        cFill.className = `encode-strip-fill ${m.curTone}`.trim();
      }
      if (cStat) cStat.textContent = curStripStat;
      if (tOk) tOk.style.width = `${m.totOkPct.toFixed(2)}%`;
      if (tAct) tAct.style.width = `${m.totActivePct.toFixed(2)}%`;
      if (tErr) tErr.style.width = `${m.totErrPct.toFixed(2)}%`;
      if (tWarn) tWarn.style.width = `${m.totWarnPct.toFixed(2)}%`;
      if (tStat) tStat.textContent = m.totStat;
    });
  }

  let stripStopBusy = false;
  function renderEncodeStrip(q: QueueTab | null, jobs: JobRecord[]) {
    if (!q || !snapshot || activeMode(q) !== "encode" || (jobs.length === 0 && !jobs.some(isQueuedJob))) {
      chromeState.encodeStrip = null;
      return;
    }
    const subView = activeEncodeSubView(q);
    const summary = snapshot.tab_job_summaries?.[q.id];
    const isPaged = Boolean(snapshot.jobs_paged && q.id === snapshot.active_queue_id && summary);
    const videosCount = isPaged && summary ? summary.total_count : jobs.length;
    const allQueued = jobs.filter(isQueuedJob);
    const activeList = allQueued.filter((j) =>
      ["ready", "queued", "probing", "encoding", "verifying", "publishing"].includes(j.status)
    );
    const isEncodingNow = allQueued.find((j) => ["encoding", "verifying", "publishing"].includes(j.status));
    const hasPausedWaiting = Boolean(q.is_paused) && allQueued.some((j) =>
      ["ready", "queued", "interrupted"].includes(j.status)
    );
    const activeProg = snapshot.active_progress && snapshot.active_progress.queue_id === q.id
      ? snapshot.active_progress
      : null;
    const m = computeDualProgressMetrics(q, jobs, activeProg);
    const doneCount = allQueued.filter((j) =>
      j.status === "completed" || j.status === "below_savings_target"
    ).length;
    const completedJobs = allQueued.filter((j) => j.status === "completed");
    const reviewCount = completedJobs.filter((j) => j.cleanup_outcome !== "trashed").length;
    let savedLabel = "";
    if (completedJobs.length > 0) {
      const sumIn = completedJobs.reduce((s, j) => s + (j.input_bytes || 0), 0);
      const sumOut = completedJobs.reduce((s, j) => s + (j.output_bytes || 0), 0);
      if (sumIn > 0 && sumOut > 0) {
        const delta = sumIn - sumOut;
        savedLabel = delta >= 0 ? `${fmtBytes(delta)} saved` : `+${fmtBytes(Math.abs(delta))} larger`;
      }
    }
    chromeState.encodeStrip = {
      videosCount,
      queueCount: allQueued.length,
      doneCount,
      activeCount: activeList.length,
      subView,
      isRunning: Boolean(isEncodingNow),
      pauseScheduled: Boolean(q.pause_after_current),
      hasPausedWaiting,
      curPct: m?.curPct ?? 0,
      curTitle: m?.curTitle ?? "",
      curStat: m?.activeJob
        ? (["verifying", "publishing"].includes(m.activeJob.status) ? "99%" : `${m.curPct.toFixed(1)}%`)
        : (m?.curStat ?? "0%"),
      curTone: m?.curTone ?? "",
      totPct: m?.totPct ?? 0,
      totOkPct: m?.totOkPct ?? 0,
      totActivePct: m?.totActivePct ?? 0,
      totErrPct: m?.totErrPct ?? 0,
      totWarnPct: m?.totWarnPct ?? 0,
      totStat: m?.totStat ?? "0.0%",
      savedLabel,
      reviewCount,
      selectVideos: () => {
        if (activeEncodeSubView(q) === "list") return;
        setActiveEncodeSubView(q, "list");
        renderWorkspace();
        renderActionBar();
        renderLineageBar();
      },
      selectQueue: () => {
        if (activeEncodeSubView(q) === "queue") return;
        setActiveEncodeSubView(q, "queue");
        renderWorkspace();
        renderActionBar();
        renderLineageBar();
      },
      pauseAfter: () => {
        if (isEncodingNow) void invoke("pause_after_current", { queueId: isEncodingNow.queue_id }).catch((e) => showToast(String(e), "warn"));
      },
      stopAll: () => {
        if (stripStopBusy) return;
        stripStopBusy = true;
        void (async () => {
          try {
            const stopped = await invoke<number>("stop_all_queue_jobs", { queueId: q.id });
            await refreshSnapshot();
            showToast(stopped > 0 ? `Stopped ${stopped} queued/active job${stopped === 1 ? "" : "s"}.` : "No active jobs to stop.", "info");
          } catch (e) {
            showToast(String(e), "warn");
          } finally {
            stripStopBusy = false;
          }
        })();
      },
      resumeQueue: () => {
        void resumeQueueWithConsent(q);
      },
      openReview: () => {
        void openReviewOriginalsModal(q.id);
      },
    };
  }

  function renderBanners(q, jobs) {
    const area = $("banner-area");
    area.innerHTML = "";

    const otherRunning = snapshot.queues.find((oq) =>
      oq.id !== q.id && oq.is_running && !oq.is_paused && snapshot.jobs.some((j) => j.queue_id === oq.id && ["encoding", "verifying"].includes(j.status))
    );
    if (q.waiting_reason || (otherRunning && q.is_running && !q.is_paused)) {
      const w = document.createElement("div");
      w.className = "banner-card warn";
      const txt = q.waiting_reason || `Waiting: "${otherRunning.name}" is using the single-encoder engine.`;
      w.innerHTML = `
        <span style="font-size:12px;">${escapeHtml(txt)}</span>
        ${otherRunning ? `<span class="inline-row" style="gap:8px;"><button type="button" id="bn-jump-active" class="btn-link">View ${escapeHtml(otherRunning.name)} →</button></span>` : ""}
      `;
      queryHtml(w, "#bn-jump-active")?.addEventListener("click", () => invoke("select_queue_tab", { queueId: otherRunning.id }));
      area.appendChild(w);
    }
  }

  function isModernCodec(codecUpper) {
    return ["HEVC", "H265", "AV1"].includes((codecUpper || "").toUpperCase());
  }

  function isQueuedJob(j) {
    if (!j) return false;
    if (["queued", "probing", "ready", "encoding", "verifying", "publishing", "completed", "below_savings_target", "failed", "interrupted"].includes(j.status)) {
      return true;
    }
    if (j.status === "canceled" && j.status_reason !== "Not selected") return true;
    if (j.status === "needs_attention" && (["encoding", "verifying", "publishing", "confirm_replace"].includes(j.error_stage) || j.staged_path)) {
      return true;
    }
    return false;
  }

  function isEncodeSelectableJob(j) {
    // Video List selection is orthogonal to Queue state: any video in the list
    // can be selected and added/re-added to the Queue regardless of status.
    return Boolean(j);
  }

  function closeColFilterPopover() {
    if (activeColPopover) {
      activeColPopover.remove();
      activeColPopover = null;
    }
  }

  function serializeActiveTabFilters() {
    return {
      filters: {
        search: encodeFilters.search || "",
        searchMode: encodeFilters.searchMode || "name",
        searchInvert: Boolean(encodeFilters.searchInvert),
        textRules: encodeFilters.textRules.map(({ action, target, mode, value }) => ({ action, target, mode, value })),
        textIncludeMatch: encodeFilters.textIncludeMatch || "all",
        codec: encodeFilters.codec || "all",
        selectedCodecs: Array.from(encodeFilters.selectedCodecs || []),
        resOp: encodeFilters.resOp || "ge",
        resHeight: Number(encodeFilters.resHeight) || 0,
        durOp: encodeFilters.durOp || "ge",
        durSecs: Number(encodeFilters.durSecs) || 0,
        durUnit: encodeFilters.durUnit || "m",
        sizeOp: encodeFilters.sizeOp || "ge",
        minMb: Number(encodeFilters.minMb) || 0,
        sizeUnit: encodeFilters.sizeUnit || "GB",
        bitrateOp: encodeFilters.bitrateOp || "ge",
        minMbps: Number(encodeFilters.minMbps) || 0,
        target: encodeFilters.target || "all",
        status: encodeFilters.status || "all",
      },
      sort: { col: encodeSort.col || null, dir: encodeSort.dir || "desc" },
      queuePageFilter: queuePageFilter || "all",
      queuePageActionableSubFilter: queuePageActionableSubFilter || "undecided",
      queuePageGroupBySource,
      exploreFilterMode: exploreFilterMode || "all",
      sortMode: sortMode || "manual",
    };
  }

  function applySavedTabFilters(queueId: string) {
    if (!queueId || appliedFilterTabId === queueId) return;
    appliedFilterTabId = queueId;
    const saved = persistedTabFilters[queueId] || null;
    resetAllEncodeFilters();
    encodeSort = { col: null, dir: "desc" };
    queuePageFilter = "all";
    queuePageActionableSubFilter = "undecided";
    queuePageGroupBySource = false;
    queuePageSameVideoPath = null;
    exploreFilterMode = "all";
    sortMode = "manual";
    if (isRecord(saved)) {
      const f = isRecord(saved.filters) ? saved.filters : {};
      encodeFilters.search = typeof f.search === "string" ? f.search : "";
      encodeFilters.searchMode = isOneOf(f.searchMode, ["name", "path", "regex"]) ? f.searchMode : "name";
      encodeFilters.searchInvert = f.searchInvert === true;
      encodeFilters.textRules = Array.isArray(f.textRules)
        ? f.textRules
            .filter((item): item is Record<string, unknown> => isRecord(item) && typeof item.value === "string" && item.value.trim().length > 0)
            .map((item) => ({
              id: `tr_${nextTextRuleSeq++}`,
              action: isOneOf(item.action, ["include", "exclude"]) ? item.action : "include",
              target: isOneOf(item.target, ["any", "name", "path"]) ? item.target : "any",
              mode: isOneOf(item.mode, ["text", "regex"]) ? item.mode : "text",
              value: String(item.value).trim(),
            }))
        : [];
      encodeFilters.textIncludeMatch = isOneOf(f.textIncludeMatch, ["all", "any"]) ? f.textIncludeMatch : "all";
      encodeFilters.codec = typeof f.codec === "string" ? f.codec : "all";
      encodeFilters.selectedCodecs = new Set(Array.isArray(f.selectedCodecs) ? f.selectedCodecs.filter((codec): codec is string => typeof codec === "string") : []);
      encodeFilters.resOp = isOneOf(f.resOp, ["ge", "lt"]) ? f.resOp : "ge";
      encodeFilters.resHeight = Number.isFinite(Number(f.resHeight)) ? Number(f.resHeight) : 0;
      encodeFilters.durOp = isOneOf(f.durOp, ["ge", "lt"]) ? f.durOp : "ge";
      encodeFilters.durSecs = Number.isFinite(Number(f.durSecs)) ? Number(f.durSecs) : 0;
      encodeFilters.durUnit = isOneOf(f.durUnit, ["s", "m", "h"]) ? f.durUnit : "m";
      encodeFilters.sizeOp = isOneOf(f.sizeOp, ["ge", "lt"]) ? f.sizeOp : "ge";
      encodeFilters.minMb = Number.isFinite(Number(f.minMb)) ? Number(f.minMb) : 0;
      encodeFilters.sizeUnit = typeof f.sizeUnit === "string" ? f.sizeUnit : "GB";
      encodeFilters.bitrateOp = isOneOf(f.bitrateOp, ["ge", "lt"]) ? f.bitrateOp : "ge";
      encodeFilters.minMbps = Number.isFinite(Number(f.minMbps)) ? Number(f.minMbps) : 0;
      encodeFilters.target = typeof f.target === "string" ? f.target : "all";
      encodeFilters.status = typeof f.status === "string" ? f.status : "all";
      if (isRecord(saved.sort)) {
        encodeSort = {
          col: isOneOf(saved.sort.col, ["file", "codec", "res", "duration", "size", "bitrate", "target", "status"]) ? saved.sort.col : null,
          dir: saved.sort.dir === "asc" ? "asc" : "desc",
        };
      }
      if (saved.queuePageFilter === "undecided" || saved.queuePageFilter === "multi_codec") {
        queuePageFilter = "actionable";
        queuePageActionableSubFilter = saved.queuePageFilter;
      } else {
        queuePageFilter = isOneOf(saved.queuePageFilter, ["all", "active", "completed", "actionable", "failed"]) ? saved.queuePageFilter : "all";
      }
      if (isOneOf(saved.queuePageActionableSubFilter, ["undecided", "multi_codec"])) {
        queuePageActionableSubFilter = saved.queuePageActionableSubFilter;
      }
      queuePageGroupBySource = saved.queuePageGroupBySource === true;
      exploreFilterMode = isOneOf(saved.exploreFilterMode, ["all", "unreviewed", "compress", "protected", "repair"]) ? saved.exploreFilterMode : "all";
      sortMode = isOneOf(saved.sortMode, ["manual", "largest", "bitrate"]) ? saved.sortMode : "manual";
    }
    lastSavedFilterSigByTab.set(queueId, JSON.stringify(serializeActiveTabFilters()));
    if ($("enc-search-input") && document.activeElement !== $("enc-search-input")) {
      $("enc-search-input").value = encodeFilters.search;
    }
  }

  function isOneOf<const T extends readonly string[]>(value: unknown, choices: T): value is T[number] {
    return typeof value === "string" && choices.some((choice) => choice === value);
  }

  function persistActiveTabFiltersIfChanged(q) {
    if (!q || appliedFilterTabId !== q.id) return;
    const cur = serializeActiveTabFilters();
    const sig = JSON.stringify(cur);
    if (lastSavedFilterSigByTab.get(q.id) === sig) return;
    lastSavedFilterSigByTab.set(q.id, sig);
    persistedTabFilters[q.id] = cur;
    if (saveTabFiltersTimer) clearTimeout(saveTabFiltersTimer);
    saveTabFiltersTimer = setTimeout(() => {
      saveTabFiltersTimer = null;
      invoke("save_ui_filters", { section: "tabs", value: persistedTabFilters }).catch(() => {});
    }, 180);
  }

  function resetAllEncodeFilters() {
    encodeFilters.search = "";
    encodeFilters.searchMode = "name";
    encodeFilters.searchInvert = false;
    encodeFilters.textRules = [];
    encodeFilters.textIncludeMatch = "all";
    frRuleDraft.value = "";
    encodeFilters.codec = "all";
    encodeFilters.selectedCodecs.clear();
    encodeFilters.resOp = "ge";
    encodeFilters.resHeight = 0;
    encodeFilters.durOp = "ge";
    encodeFilters.durSecs = 0;
    encodeFilters.sizeOp = "ge";
    encodeFilters.minMb = 0;
    encodeFilters.bitrateOp = "ge";
    encodeFilters.minMbps = 0;
    encodeFilters.target = "all";
    encodeFilters.status = "all";
    if ($("enc-search-input")) $("enc-search-input").value = "";
  }

  function canonicalCodecLabel(j) {
    const raw = String(jobVideoInfo(j).codec || "").toUpperCase();
    if (!raw || raw === "VIDEO" || raw === "STATS…" || raw === "—") return "";
    if (["H264", "AVC", "AVC1"].includes(raw)) return "H.264";
    if (["HEVC", "H265", "HVC1", "HEV1"].includes(raw)) return "HEVC";
    if (["AV1", "AV01"].includes(raw)) return "AV1";
    if (["PRORES", "APCH", "APCN", "APCS", "APCO", "AP4H", "AP4X"].includes(raw)) return "ProRes";
    return raw;
  }

  function compileSingleTextRule(rule: TextFilterRule) {
    const raw = rule.value.trim();
    const getHaystack = (j: JobRecord) => {
      if (rule.target === "name") return jobFileName(j);
      if (rule.target === "path") return `${j.source_path || ""} ${j.source_rel_path || ""}`;
      return `${j.source_path || ""} ${j.source_rel_path || ""} ${jobFileName(j)}`;
    };
    if (rule.mode === "regex") {
      try {
        const re = new RegExp(raw, "i");
        return { rule, valid: true, error: null as string | null, test: (j: JobRecord) => re.test(getHaystack(j)) };
      } catch (err) {
        return { rule, valid: false, error: err instanceof Error ? err.message : "Invalid regex", test: (_j: JobRecord) => false };
      }
    }
    const qLower = raw.toLowerCase();
    return { rule, valid: true, error: null as string | null, test: (j: JobRecord) => getHaystack(j).toLowerCase().includes(qLower) };
  }

  function compileEncodeSearchMatcher() {
    const compiledRules = encodeFilters.textRules.map(compileSingleTextRule);
    const ruleErrors = new Map<string, string>();
    for (const cr of compiledRules) {
      if (!cr.valid && cr.error) ruleErrors.set(cr.rule.id, cr.error);
    }
    const includeRules = compiledRules.filter((cr) => cr.valid && cr.rule.action === "include");
    const excludeRules = compiledRules.filter((cr) => cr.valid && cr.rule.action === "exclude");
    const includeAny = encodeFilters.textIncludeMatch === "any";
    const testTextRules = (j: JobRecord) => {
      for (const cr of excludeRules) {
        if (cr.test(j)) return false;
      }
      if (includeRules.length > 0) {
        return includeAny
          ? includeRules.some((cr) => cr.test(j))
          : includeRules.every((cr) => cr.test(j));
      }
      return true;
    };

    const raw = encodeFilters.search.trim();
    if (!raw) {
      return { active: false, valid: true, error: null, ruleErrors, hasTextRules: compiledRules.length > 0, test: () => true, testTextRules };
    }
    const mode = encodeFilters.searchMode || "name";
    const inv = !!encodeFilters.searchInvert;
    if (mode === "regex") {
      try {
        const re = new RegExp(raw, "i");
        return {
          active: true,
          valid: true,
          error: null,
          ruleErrors,
          hasTextRules: compiledRules.length > 0,
          test: (j: JobRecord) => {
            const hay = `${j.source_path || ""} ${j.source_rel_path || ""} ${jobFileName(j)}`;
            const matched = re.test(hay);
            return inv ? !matched : matched;
          },
          testTextRules,
        };
      } catch (err) {
        return { active: true, valid: false, error: err instanceof Error ? err.message : "Invalid regex", ruleErrors, hasTextRules: compiledRules.length > 0, test: () => false, testTextRules };
      }
    }
    const qLower = raw.toLowerCase();
    return {
      active: true,
      valid: true,
      error: null,
      ruleErrors,
      hasTextRules: compiledRules.length > 0,
      test: (j: JobRecord) => {
        const hay = mode === "path"
          ? `${j.source_path || ""} ${j.source_rel_path || ""}`.toLowerCase()
          : jobFileName(j).toLowerCase();
        const matched = hay.includes(qLower);
        return inv ? !matched : matched;
      },
      testTextRules,
    };
  }

  function encodeFilterColumnMatch(j, searchMatcher = null) {
    const info = jobVideoInfo(j);
    const sm = searchMatcher || compileEncodeSearchMatcher();
    if (sm.active && !sm.test(j)) return false;
    if (sm.hasTextRules && !sm.testTextRules(j)) return false;
    const codec = (info.codec || "").toUpperCase();
    if (encodeFilters.selectedCodecs.size > 0) {
      const canon = canonicalCodecLabel(j);
      if (!canon || !encodeFilters.selectedCodecs.has(canon)) return false;
    } else {
      if (encodeFilters.codec === "non_modern" && (!j.probe || isModernCodec(codec))) return false;
      if (encodeFilters.codec === "only_h264" && !["H264", "AVC", "AVC1"].includes(codec)) return false;
      if (encodeFilters.codec === "only_legacy" && (isModernCodec(codec) || ["H264", "AVC", "AVC1", "VIDEO", "STATS…"].includes(codec))) return false;
      if (encodeFilters.codec === "modern_only" && !isModernCodec(codec)) return false;
    }

    const h = info.v?.height || 0;
    const w = info.v?.width || 0;
    if (encodeFilters.resHeight > 0) {
      if (h === 0 && w === 0) return false;
      const effH = Math.max(Math.min(w, h), Math.round(Math.max(w, h) * 9 / 16));
      if (encodeFilters.resOp === "lt") {
        if (effH >= encodeFilters.resHeight) return false;
      } else if (effH < encodeFilters.resHeight) {
        return false;
      }
    }

    const dur = info.dur || 0;
    if (encodeFilters.durSecs > 0) {
      if (dur <= 0) return false;
      if (encodeFilters.durOp === "lt") {
        if (dur >= encodeFilters.durSecs) return false;
      } else if (dur < encodeFilters.durSecs) {
        return false;
      }
    }

    if (encodeFilters.minMb > 0) {
      const threshBytes = encodeFilters.minMb * 1024 * 1024;
      const sz = j.input_bytes || 0;
      if (encodeFilters.sizeOp === "lt") {
        if (sz >= threshBytes) return false;
      } else if (sz < threshBytes) {
        return false;
      }
    }

    if (encodeFilters.minMbps > 0) {
      const mbpsVal = info.mbps || 0;
      if (mbpsVal <= 0) return false;
      if (encodeFilters.bitrateOp === "lt") {
        if (mbpsVal >= encodeFilters.minMbps) return false;
      } else if (mbpsVal < encodeFilters.minMbps) {
        return false;
      }
    }

    if (encodeFilters.status === "listed" && !(!isQueuedJob(j) && j.status === "listed")) return false;
    if (encodeFilters.status === "selected" && !(isEncodeSelectableJob(j) && checkedJobIds.has(j.id))) return false;
    if (encodeFilters.status === "ready" && !["queued", "ready"].includes(j.status)) return false;
    if (encodeFilters.status === "completed" && j.status !== "completed") return false;
    if (encodeFilters.status === "needs_attention" && j.status !== "needs_attention") return false;
    if (encodeFilters.status === "failed" && !["failed", "interrupted", "canceled"].includes(j.status)) return false;

    return true;
  }

  function sortEncodeJobs(list) {
    if (!encodeSort.col) return list;
    const mul = encodeSort.dir === "asc" ? 1 : -1;
    const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });
    const cmpText = (a, b) => collator.compare(a, b) * mul;
    const cmpNum = (a, b) => (a - b) * mul;
    return list.sort((a, b) => {
      const ia = jobVideoInfo(a);
      const ib = jobVideoInfo(b);
      switch (encodeSort.col) {
        case "file":
          return cmpText(jobFileName(a), jobFileName(b));
        case "codec":
          return cmpText(ia.codec || "", ib.codec || "");
        case "res": {
          const pxA = (ia.v?.width || 0) * (ia.v?.height || 0);
          const pxB = (ib.v?.width || 0) * (ib.v?.height || 0);
          return cmpNum(pxA, pxB);
        }
        case "duration":
          return cmpNum(ia.dur || 0, ib.dur || 0);
        case "size":
          return cmpNum(a.input_bytes || 0, b.input_bytes || 0);
        case "bitrate":
          return cmpNum(ia.br || 0, ib.br || 0);
        case "target": {
          const ta = a.recipe.family === "remux" ? `remux ${a.recipe.container}` : `${a.recipe.codec} ${a.recipe.crf}`;
          const tb = b.recipe.family === "remux" ? `remux ${b.recipe.container}` : `${b.recipe.codec} ${b.recipe.crf}`;
          return cmpText(ta, tb);
        }
        case "status":
          return cmpText(a.status || "", b.status || "");
        default:
          return 0;
      }
    });
  }

  function opSym(op) {
    return op === "lt" ? "<" : "≥";
  }
  function formatResFilterLabel(op, h) {
    if (!h || h <= 0) return "Any";
    const name = h === 2160 ? "4K (2160p)" : `${h}p`;
    return `${opSym(op)} ${name}`;
  }
  function formatDurFilterLabel(op, secs) {
    if (!secs || secs <= 0) return "Any";
    let txt;
    if (secs >= 3600 && secs % 60 === 0) txt = `${+(secs / 3600).toFixed(2)}h`;
    else if (secs >= 60) txt = `${+(secs / 60).toFixed(1)}m`;
    else txt = `${+Number(secs).toFixed(1)}s`;
    return `${opSym(op)} ${txt}`;
  }
  function formatMinSizeLabel(minMb, op = "ge") {
    if (!minMb || minMb <= 0) return "Any Size";
    if (minMb >= 1024) {
      const gb = +(minMb / 1024).toFixed(2);
      return `${opSym(op)} ${gb} GB`;
    }
    const mb = +Number(minMb).toFixed(1);
    return `${opSym(op)} ${mb} MB`;
  }
  function formatBitrateFilterLabel(op, mbps) {
    if (!mbps || mbps <= 0) return "Any";
    return `${opSym(op)} ${+Number(mbps).toFixed(1)} Mbps`;
  }

  function syncEncodeFilterControls(searchMatcher = null) {
    const sm = searchMatcher || compileEncodeSearchMatcher();
    const inp = $("enc-search-input");
    if (inp) {
      if (document.activeElement !== inp) inp.value = encodeFilters.search;
      const ph = {
        name: "Search file name…",
        path: "Search full file path…",
        regex: "Regex pattern (e.g. s01e\\d+.*1080p)…",
      };
      inp.placeholder = ph[encodeFilters.searchMode] || ph.name;
      inp.classList.toggle("has-error", !sm.valid);
      inp.title = sm.error ? `Invalid regex: ${sm.error}` : "";
    }
    $("enc-search-mode-seg")?.querySelectorAll("[data-search-mode]").forEach((b) => {
      b.classList.toggle("active", b.getAttribute("data-search-mode") === encodeFilters.searchMode);
    });

    const chips: { key: string; col: string; label: string; tone?: "exclude" | "error" }[] = [];
    if (encodeFilters.search.trim()) {
      const modeLbl = encodeFilters.searchMode === "path" ? "Path" : encodeFilters.searchMode === "regex" ? "Regex" : "Name";
      const opLbl = encodeFilters.searchInvert ? " ≠ " : ": ";
      const errTag = !sm.valid ? " (invalid regex)" : "";
      chips.push({ key: "search", col: "file", label: `${modeLbl}${opLbl}"${encodeFilters.search.trim()}"${errTag}` });
    }
    for (const r of encodeFilters.textRules) {
      const scopeLbl = r.target === "path" ? "Path" : r.target === "name" ? "Name" : "Text";
      const prefix = r.action === "exclude" ? "Exclude" : "Include";
      const valTxt = r.mode === "regex" ? `/${r.value}/` : `"${r.value}"`;
      const hasErr = sm.ruleErrors?.has(r.id);
      chips.push({
        key: `textRule:${r.id}`,
        col: "textRule",
        label: `${prefix} ${scopeLbl}: ${valTxt}${hasErr ? " (invalid regex)" : ""}`,
        tone: hasErr ? "error" : r.action === "exclude" ? "exclude" : undefined,
      });
    }
    if (encodeFilters.selectedCodecs.size > 0) {
      chips.push({ key: "selectedCodecs", col: "codec", label: `Codec: ${Array.from(encodeFilters.selectedCodecs).join(", ")}` });
    } else if (encodeFilters.codec !== "all") {
      const m = { non_modern: "Exclude HEVC & AV1", only_h264: "Only H.264", only_legacy: "Only Legacy", modern_only: "HEVC / AV1 only" };
      chips.push({ key: "codec", col: "codec", label: `Codec: ${m[encodeFilters.codec] || encodeFilters.codec}` });
    }
    if (encodeFilters.resHeight > 0) {
      chips.push({ key: "resHeight", col: "res", label: `Res: ${formatResFilterLabel(encodeFilters.resOp, encodeFilters.resHeight)}` });
    }
    if (encodeFilters.durSecs > 0) {
      chips.push({ key: "durSecs", col: "duration", label: `Duration: ${formatDurFilterLabel(encodeFilters.durOp, encodeFilters.durSecs)}` });
    }
    if (encodeFilters.minMb > 0) {
      chips.push({ key: "minMb", col: "size", label: `Size: ${formatMinSizeLabel(encodeFilters.minMb, encodeFilters.sizeOp)}` });
    }
    if (encodeFilters.minMbps > 0) {
      chips.push({ key: "minMbps", col: "bitrate", label: `Bitrate: ${formatBitrateFilterLabel(encodeFilters.bitrateOp, encodeFilters.minMbps)}` });
    }
    if (encodeFilters.status !== "all") {
      const m = { listed: "Not Yet Queued", selected: "Checked", ready: "In Queue", completed: "Completed", needs_attention: "Needs Attention", failed: "Failed / Interrupted" };
      chips.push({ key: "status", col: "status", label: `Status: ${m[encodeFilters.status] || encodeFilters.status}` });
    }

    const chipsEl = $("enc-active-chips");
    if (chipsEl) {
      chipsEl.innerHTML = chips.map((c) => `
        <span class="enc-chip ${c.tone === "exclude" ? "is-exclude" : c.tone === "error" ? "is-error" : ""}">
          <button type="button" class="enc-chip-edit" data-edit-chip="${c.col}" title="Click to change filter">
            <span>${escapeHtml(c.label)}</span>
            <span class="enc-chip-caret" aria-hidden="true">▾</span>
          </button>
          <button type="button" class="enc-chip-clear" data-clear-chip="${c.key}" title="Remove filter">×</button>
        </span>
      `).join("") + (chips.length > 1 ? `<button type="button" id="enc-chips-clear-all" class="btn btn-sm btn-ghost" style="height:24px;padding:0 8px;font-size:11px;">Clear all</button>` : "");
      queryHtmlAll(chipsEl, "[data-edit-chip]").forEach((btn) => {
        btn.onclick = (e) => {
          e.stopPropagation();
          const col = btn.getAttribute("data-edit-chip");
          if (col === "textRule") {
            closeColFilterPopover();
            const dr = $("encode-more-filter-drawer");
            if (dr && dr.classList.contains("hidden")) {
              dr.classList.remove("hidden");
              $("btn-more-filters")?.setAttribute("aria-expanded", "true");
              syncEncodeFilterControls();
              renderFilterRulesDrawer();
            }
            $("fr-rule-val")?.focus();
            return;
          }
          if (activeColPopover && activeColPopover.dataset?.chipCol === col) {
            closeColFilterPopover();
            return;
          }
          openColFilterPopover(col, btn);
          if (activeColPopover) activeColPopover.dataset.chipCol = col;
        };
      });
      queryHtmlAll(chipsEl, "[data-clear-chip]").forEach((btn) => {
        btn.onclick = (e) => {
          e.stopPropagation();
          closeColFilterPopover();
          const k = btn.getAttribute("data-clear-chip") || "";
          if (k === "search") {
            encodeFilters.search = "";
            encodeFilters.searchInvert = false;
          } else if (k.startsWith("textRule:")) {
            const rid = k.slice("textRule:".length);
            encodeFilters.textRules = encodeFilters.textRules.filter((r) => r.id !== rid);
          } else if (k === "selectedCodecs") {
            encodeFilters.selectedCodecs.clear();
          } else if (k === "resHeight") {
            encodeFilters.resHeight = 0;
          } else if (k === "durSecs") {
            encodeFilters.durSecs = 0;
          } else if (k === "minMb") {
            encodeFilters.minMb = 0;
          } else if (k === "minMbps") {
            encodeFilters.minMbps = 0;
          } else encodeFilters[k] = "all";
          renderQueueList(activeQueue(), activeQueueJobs());
          renderActionBar();
        };
      });
      queryHtml(chipsEl, "#enc-chips-clear-all")?.addEventListener("click", () => {
        closeColFilterPopover();
        resetAllEncodeFilters();
        renderQueueList(activeQueue(), activeQueueJobs());
        renderActionBar();
      });
    }

    const moreBtn = $("btn-more-filters");
    if (moreBtn) {
      const nonSearchCount = chips.filter((c) => c.key !== "search").length;
      const isOpen = !$("encode-more-filter-drawer")?.classList.contains("hidden");
      const lbl = $("lbl-more-filters");
      if (lbl) lbl.textContent = nonSearchCount > 0 ? `Filters (${nonSearchCount})` : "Filters";
      else moreBtn.textContent = nonSearchCount > 0 ? `Filters (${nonSearchCount})` : "Filters";
      moreBtn.classList.toggle("active", isOpen || nonSearchCount > 0);
    }
    const resetSortBtn = $("btn-reset-col-sort");
    if (resetSortBtn) resetSortBtn.classList.toggle("hidden", !encodeSort.col);
    const listBtn = $("btn-enc-view-list");
    const galBtn = $("btn-enc-view-gallery");
    if (listBtn && galBtn) {
      listBtn.classList.toggle("active", encodeViewMode === "list");
      listBtn.setAttribute("aria-pressed", String(encodeViewMode === "list"));
      galBtn.classList.toggle("active", encodeViewMode === "gallery");
      galBtn.setAttribute("aria-pressed", String(encodeViewMode === "gallery"));
    }

    const barWrap = $("lbl-enc-metric-bar");
    if (barWrap) {
      barWrap.classList.toggle("hidden", encodeViewMode !== "gallery");
      const barLabels: Record<string, string> = { size: "Size", bitrate: "Bitrate", duration: "Duration", off: "Off" };
      const barTrigger = $("btn-enc-metric-bar");
      if (barTrigger) barTrigger.title = `Progress bar: ${barLabels[metricBarMode] ?? "Size"}`;
      barWrap.querySelectorAll<SVGElement>("[data-bar-icon]").forEach((svg) => {
        svg.classList.toggle("hidden", svg.getAttribute("data-bar-icon") !== metricBarMode);
      });
      barWrap.querySelectorAll<HTMLButtonElement>("[data-enc-metric-bar]").forEach((btn) => {
        const on = btn.getAttribute("data-enc-metric-bar") === metricBarMode;
        btn.classList.toggle("active", on);
        btn.setAttribute("aria-checked", String(on));
      });
    }
  }

  function renderFilterRulesDrawer(allJobs = activeQueueJobs(), matchedJobs = null) {
    const dr = $("encode-more-filter-drawer");
    if (!dr || dr.classList.contains("hidden")) return;

    const sm = compileEncodeSearchMatcher();
    const matched = matchedJobs || allJobs.filter((j) => encodeFilterColumnMatch(j, sm));
    const selectableMatches = matched.filter(isEncodeSelectableJob);
    const matchBytes = selectableMatches.reduce((a, b) => a + (b.input_bytes || 0), 0);

    // Build dynamic codec counts in current tab
    const codecCounts = new Map([["H.264", 0], ["AV1", 0], ["HEVC", 0], ["ProRes", 0]]);
    for (const j of allJobs) {
      const c = canonicalCodecLabel(j);
      if (!c) continue;
      codecCounts.set(c, (codecCounts.get(c) || 0) + 1);
    }
    const codecEntries = Array.from(codecCounts.entries()).filter(([name, cnt]) =>
      cnt > 0 || ["H.264", "AV1", "HEVC", "ProRes"].includes(name)
    );

    const bestSavingsActive = encodeFilters.codec === "non_modern" && encodeFilters.selectedCodecs.size === 0 && encodeFilters.sizeOp === "ge" && encodeFilters.minMb === 1024;
    const exclModernActive = encodeFilters.codec === "non_modern" && encodeFilters.selectedCodecs.size === 0;
    const bitrate20Active = encodeFilters.bitrateOp === "ge" && encodeFilters.minMbps === 20;
    const modernOnlyActive = encodeFilters.codec === "modern_only" && encodeFilters.selectedCodecs.size === 0;

    // Preserve active input if user is currently typing inside the drawer
    const activeId = document.activeElement && dr.contains(document.activeElement) ? document.activeElement.id : null;
    if (activeId && ["fr-rule-val", "fr-size-val", "fr-mbps-val", "fr-res-val", "fr-dur-val"].includes(activeId)) {
      const statEl = queryHtml(dr, "#fr-match-stat");
      if (statEl) {
        statEl.innerHTML = `<span class="fr-match-dot"></span><span><strong>${selectableMatches.length}</strong> match${selectableMatches.length === 1 ? "" : "es"} (${fmtBytes(matchBytes)})</span>` +
          (matched.length !== selectableMatches.length ? `<span class="muted">· ${matched.length} total</span>` : "");
      }
      const selBtn = queryHtml(dr, "#fr-act-select");
      if (selBtn) {
        selBtn.textContent = `Select ${selectableMatches.length}`;
        selBtn.disabled = selectableMatches.length === 0;
      }
      const addBtn = queryHtml(dr, "#fr-act-add");
      if (addBtn) addBtn.disabled = selectableMatches.length === 0;
      const deBtn = queryHtml(dr, "#fr-act-deselect");
      if (deBtn) deBtn.disabled = selectableMatches.length === 0;
      return;
    }

    const includeCount = encodeFilters.textRules.filter((r) => r.action === "include").length;
    const ruleTargetLabel = frRuleDraft.target === "path" ? "Path" : frRuleDraft.target === "name" ? "File Name" : "Path & Name";
    const rulePlaceholder = frRuleDraft.mode === "regex"
      ? `${frRuleDraft.action === "exclude" ? "Exclude" : "Include"} regex pattern (e.g. sample|trailer)…`
      : frRuleDraft.target === "path"
        ? `${frRuleDraft.action === "exclude" ? "Exclude" : "Include"} folder or path text (e.g. /Archive/)…`
        : frRuleDraft.target === "name"
          ? `${frRuleDraft.action === "exclude" ? "Exclude" : "Include"} text in file name (e.g. 1080p, sample)…`
          : `${frRuleDraft.action === "exclude" ? "Exclude" : "Include"} path or text in video (Enter to add)…`;

    const sizeUnit = encodeFilters.sizeUnit === "MB" ? "MB" : "GB";
    const sizeValStr = encodeFilters.minMb > 0
      ? String(+(encodeFilters.minMb / (sizeUnit === "GB" ? 1024 : 1)).toFixed(2))
      : "";
    const mbpsValStr = encodeFilters.minMbps > 0 ? String(+Number(encodeFilters.minMbps).toFixed(1)) : "";
    const resValStr = encodeFilters.resHeight > 0 ? String(encodeFilters.resHeight) : "";
    const durUnit = ["s", "m", "h"].includes(encodeFilters.durUnit) ? encodeFilters.durUnit : "m";
    const durMult = durUnit === "h" ? 3600 : durUnit === "s" ? 1 : 60;
    const durValStr = encodeFilters.durSecs > 0 ? String(+(encodeFilters.durSecs / durMult).toFixed(2)) : "";

    dr.innerHTML = `
      <div class="fr-head">
        <span class="fr-title">Filter &amp; Smart Selection Rules</span>
        <div class="fr-head-actions">
          <button type="button" id="fr-clear-all" class="fr-link-btn">Clear all</button>
          <button type="button" id="fr-close" class="fr-close-btn" title="Close filter rules">×</button>
        </div>
      </div>

      <div class="fr-smart-row">
        <button type="button" class="fr-smart-pill ${bestSavingsActive ? "active" : ""}" data-fr-smart="best_savings">Best Savings (≥1 GB)</button>
        <button type="button" class="fr-smart-pill ${exclModernActive ? "active" : ""}" data-fr-smart="non_modern">Exclude HEVC &amp; AV1</button>
        <button type="button" class="fr-smart-pill ${bitrate20Active ? "active" : ""}" data-fr-smart="bitrate_20">Bitrate ≥20 Mbps</button>
        <button type="button" class="fr-smart-pill is-amber ${modernOnlyActive ? "active" : ""}" data-fr-smart="modern_only">HEVC / AV1 Only</button>
      </div>

      <div class="fr-divider"></div>

      <div>
        <div class="fr-sec-head">
          <span class="fr-sec-label"><svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/><circle cx="11.5" cy="12.5" r="2.5"/><path d="m13.3 14.3 1.7 1.7"/></svg>Path &amp; Text Rules</span>
          ${includeCount > 1 ? `
            <div class="fr-quick-links">
              <span>Include match:</span>
              <button type="button" class="fr-qlink ${encodeFilters.textIncludeMatch === "all" ? "active" : ""}" data-fr-inc-match="all">All</button>
              <span>·</span>
              <button type="button" class="fr-qlink ${encodeFilters.textIncludeMatch === "any" ? "active" : ""}" data-fr-inc-match="any">Any</button>
            </div>
          ` : `<span class="muted" style="font-size:11px;">Stack multiple include &amp; exclude rules</span>`}
        </div>
        <div class="fr-rule-builder">
          <div class="fr-compound-input fr-rule-input-bar">
            <button type="button" id="fr-rule-action" class="fr-op-toggle fr-rule-action-btn ${frRuleDraft.action === "exclude" ? "is-exclude" : "is-include"}" title="Click to toggle Include / Exclude">${frRuleDraft.action === "exclude" ? "− Exclude" : "+ Include"}</button>
            <button type="button" id="fr-rule-target" class="fr-unit-toggle fr-rule-target-btn" title="Click to switch Path &amp; Name / Path / File Name">${ruleTargetLabel}</button>
            <input id="fr-rule-val" class="fr-num-input" type="text" autocomplete="off" placeholder="${escapeHtml(rulePlaceholder)}" value="${escapeHtml(frRuleDraft.value)}" />
            <button type="button" id="fr-rule-regex" class="fr-unit-toggle fr-rule-regex-btn ${frRuleDraft.mode === "regex" ? "active" : ""}" title="Toggle Regular Expression mode">.*</button>
          </div>
          <button type="button" id="fr-rule-add" class="btn btn-sm btn-secondary fr-rule-add-btn">Add Rule</button>
        </div>
        ${encodeFilters.textRules.length > 0 ? `
          <div class="fr-rule-list">
            ${encodeFilters.textRules.map((r) => {
              const scopeTxt = r.target === "path" ? "Path" : r.target === "name" ? "Name" : "Path & Name";
              const valTxt = r.mode === "regex" ? `/${r.value}/` : `"${r.value}"`;
              const errMsg = sm.ruleErrors?.get(r.id);
              return `
                <span class="fr-rule-pill ${r.action === "exclude" ? "is-exclude" : "is-include"} ${errMsg ? "is-error" : ""}" ${errMsg ? `title="Invalid regex: ${escapeHtml(errMsg)}"` : ""}>
                  <button type="button" class="fr-rule-pill-flip" data-fr-rule-flip="${r.id}" title="Click to switch Include / Exclude">${r.action === "exclude" ? "− Exclude" : "+ Include"}</button>
                  <span class="fr-rule-pill-scope">${scopeTxt}</span>
                  <span class="fr-rule-pill-val">${escapeHtml(valTxt)}${errMsg ? " (invalid)" : ""}</span>
                  <button type="button" class="fr-rule-pill-del" data-fr-rule-del="${r.id}" title="Remove rule">×</button>
                </span>
              `;
            }).join("")}
          </div>
        ` : ""}
      </div>

      <div class="fr-divider"></div>

      <div>
        <div class="fr-sec-head">
          <span class="fr-sec-label"><svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect width="18" height="18" x="3" y="3" rx="2"/><path d="M7 3v18M17 3v18M3 7.5h4M3 12h18M3 16.5h4M17 7.5h4M17 16.5h4"/></svg>Encodings in Queue</span>
          <div class="fr-quick-links">
            <button type="button" class="fr-qlink ${encodeFilters.selectedCodecs.size === 0 && encodeFilters.codec === "all" ? "active" : ""}" data-fr-codec-quick="all">Any</button>
            <span>·</span>
            <button type="button" class="fr-qlink ${exclModernActive ? "active" : ""}" data-fr-codec-quick="non_modern">Non-HEVC/AV1</button>
          </div>
        </div>
        <div class="fr-codec-grid">
          ${codecEntries.map(([name, cnt]) => {
            const active = encodeFilters.selectedCodecs.has(name);
            return `
              <button type="button" class="fr-codec-chip ${active ? "active" : ""} ${cnt === 0 && !active ? "is-empty" : ""}" data-fr-codec="${escapeHtml(name)}">
                <span class="fr-chk-box" aria-hidden="true">${active ? "✓" : ""}</span>
                <span>${escapeHtml(name)}</span>
                <span class="fr-codec-cnt">(${cnt})</span>
              </button>
            `;
          }).join("")}
        </div>
      </div>

      <div class="fr-divider"></div>

      <div>
        <div class="fr-sec-head">
          <span class="fr-sec-label"><svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M22 12h-2.48a2 2 0 0 0-1.93 1.46l-2.35 8.36a.25.25 0 0 1-.48 0L9.24 2.18a.25.25 0 0 0-.48 0l-2.35 8.36A2 2 0 0 1 4.49 12H2"/></svg>Job Status</span>
        </div>
        <div class="fr-preset-row">
          ${([
            ["all", "All", allJobs.length],
            ["listed", "Ready", allJobs.filter((j) => !isQueuedJob(j) && j.status === "listed").length],
            ["selected", "Selected", allJobs.filter((j) => isEncodeSelectableJob(j) && checkedJobIds.has(j.id)).length],
            ["ready", "In Queue", allJobs.filter((j) => ["queued", "ready"].includes(j.status)).length],
            ["completed", "Completed", allJobs.filter((j) => j.status === "completed").length],
            ["needs_attention", "Needs Attention", allJobs.filter((j) => j.status === "needs_attention").length],
            ["failed", "Failed / Interrupted", allJobs.filter((j) => ["failed", "interrupted", "canceled"].includes(j.status)).length],
          ] as [string, string, number][])
            .filter(([val, , cnt]) => val === "all" || cnt > 0 || encodeFilters.status === val)
            .map(([val, lbl, cnt]) => `
              <button type="button" class="fr-preset-btn ${val === "all" ? "is-any" : ""} ${encodeFilters.status === val ? "active" : ""}" data-fr-status="${val}">${lbl} <span class="fr-codec-cnt">(${cnt})</span></button>
            `).join("")}
        </div>
      </div>

      <div class="fr-divider"></div>

      <div class="fr-thresh-grid">
        <div class="fr-thresh-block">
          <span class="fr-sec-label"><svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><line x1="22" x2="2" y1="12" y2="12"/><path d="M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z"/><line x1="6" x2="6.01" y1="16" y2="16"/><line x1="10" x2="10.01" y1="16" y2="16"/></svg>File Size</span>
          <div class="fr-compound-input">
            <button type="button" id="fr-size-op" class="fr-op-toggle" title="Click to toggle ≥ / <">${opSym(encodeFilters.sizeOp)}</button>
            <input id="fr-size-val" class="fr-num-input" type="number" min="0" step="any" placeholder="Any" value="${escapeHtml(sizeValStr)}" />
            <button type="button" id="fr-size-unit" class="fr-unit-toggle" title="Click to switch GB / MB">${sizeUnit}</button>
          </div>
          <div class="fr-preset-row">
            ${[[0, "Any"], [500, "500 MB"], [1024, "1 GB"], [2560, "2.5 GB"], [5120, "5 GB"]].map(([v, lbl]) => `
              <button type="button" class="fr-preset-btn ${v === 0 ? "is-any" : ""} ${encodeFilters.minMb === v ? "active" : ""}" data-fr-size-preset="${v}">${lbl}</button>
            `).join("")}
          </div>
        </div>

        <div class="fr-thresh-block">
          <span class="fr-sec-label"><svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m12 14 4-4"/><path d="M3.34 19a10 10 0 1 1 17.32 0"/></svg>Bitrate</span>
          <div class="fr-compound-input">
            <button type="button" id="fr-mbps-op" class="fr-op-toggle" title="Click to toggle ≥ / <">${opSym(encodeFilters.bitrateOp)}</button>
            <input id="fr-mbps-val" class="fr-num-input" type="number" min="0" step="any" placeholder="Any" value="${escapeHtml(mbpsValStr)}" />
            <span class="fr-unit-toggle fr-unit-static">Mbps</span>
          </div>
          <div class="fr-preset-row">
            ${[[0, "Any"], [10, "10M"], [20, "20M"], [40, "40M"]].map(([v, lbl]) => `
              <button type="button" class="fr-preset-btn ${v === 0 ? "is-any" : ""} ${encodeFilters.minMbps === v ? "active" : ""}" data-fr-mbps-preset="${v}">${lbl}</button>
            `).join("")}
          </div>
        </div>

        <div class="fr-thresh-block">
          <span class="fr-sec-label"><svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect width="20" height="14" x="2" y="3" rx="2"/><line x1="8" x2="16" y1="21" y2="21"/><line x1="12" x2="12" y1="17" y2="21"/></svg>Resolution</span>
          <div class="fr-compound-input">
            <button type="button" id="fr-res-op" class="fr-op-toggle" title="Click to toggle ≥ / <">${opSym(encodeFilters.resOp)}</button>
            <input id="fr-res-val" class="fr-num-input" type="number" min="0" step="60" placeholder="Any" value="${escapeHtml(resValStr)}" />
            <span class="fr-unit-toggle fr-unit-static">p</span>
          </div>
          <div class="fr-preset-row">
            ${[[0, "Any"], [720, "720p"], [1080, "1080p"], [2160, "4K"]].map(([v, lbl]) => `
              <button type="button" class="fr-preset-btn ${v === 0 ? "is-any" : ""} ${encodeFilters.resHeight === v ? "active" : ""}" data-fr-res-preset="${v}">${lbl}</button>
            `).join("")}
          </div>
        </div>

        <div class="fr-thresh-block">
          <span class="fr-sec-label"><svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="10"/><polyline points="12 6 12 12 16 14"/></svg>Duration</span>
          <div class="fr-compound-input">
            <button type="button" id="fr-dur-op" class="fr-op-toggle" title="Click to toggle ≥ / <">${opSym(encodeFilters.durOp)}</button>
            <input id="fr-dur-val" class="fr-num-input" type="number" min="0" step="any" placeholder="Any" value="${escapeHtml(durValStr)}" />
            <button type="button" id="fr-dur-unit" class="fr-unit-toggle" title="Click to switch min / sec / hr">${durUnit === "h" ? "hr" : durUnit === "s" ? "sec" : "min"}</button>
          </div>
          <div class="fr-preset-row">
            ${[[0, "Any"], [60, "1m"], [300, "5m"], [900, "15m"], [3600, "1h"]].map(([v, lbl]) => `
              <button type="button" class="fr-preset-btn ${v === 0 ? "is-any" : ""} ${encodeFilters.durSecs === v ? "active" : ""}" data-fr-dur-preset="${v}">${lbl}</button>
            `).join("")}
          </div>
        </div>
      </div>

      <div class="fr-divider"></div>

      <div class="fr-footer">
        <div id="fr-match-stat" class="fr-match-stat">
          <span class="fr-match-dot"></span>
          <span><strong>${selectableMatches.length}</strong> match${selectableMatches.length === 1 ? "" : "es"} (${fmtBytes(matchBytes)})</span>
          ${matched.length !== selectableMatches.length ? `<span class="muted">· ${matched.length} total</span>` : ""}
        </div>
        <div class="fr-footer-actions">
          <button type="button" id="fr-act-deselect" class="btn btn-sm btn-secondary" ${selectableMatches.length === 0 ? "disabled" : ""}>− Deselect</button>
          <button type="button" id="fr-act-add" class="btn btn-sm btn-secondary" ${selectableMatches.length === 0 ? "disabled" : ""}>+ Add</button>
          <button type="button" id="fr-act-select" class="btn btn-sm fr-cta-select" ${selectableMatches.length === 0 ? "disabled" : ""}>Select ${selectableMatches.length}</button>
        </div>
      </div>
    `;

    const refreshAll = () => {
      const q = activeQueue();
      const jobs = activeQueueJobs();
      renderQueueList(q, jobs);
      renderActionBar();
    };

    queryHtml(dr, "#fr-close")?.addEventListener("click", () => {
      dr.classList.add("hidden");
      $("btn-more-filters")?.setAttribute("aria-expanded", "false");
      syncEncodeFilterControls();
    });
    queryHtml(dr, "#fr-clear-all")?.addEventListener("click", () => {
      resetAllEncodeFilters();
      refreshAll();
    });

    const addTextFilterRule = (refocus = false) => {
      const val = (queryHtml(dr, "#fr-rule-val")?.value ?? frRuleDraft.value).trim();
      if (!val) {
        queryHtml(dr, "#fr-rule-val")?.focus();
        return;
      }
      const dup = encodeFilters.textRules.some((r) =>
        r.action === frRuleDraft.action && r.target === frRuleDraft.target && r.mode === frRuleDraft.mode && r.value.toLowerCase() === val.toLowerCase()
      );
      if (!dup) {
        encodeFilters.textRules.push({
          id: `tr_${nextTextRuleSeq++}`,
          action: frRuleDraft.action,
          target: frRuleDraft.target,
          mode: frRuleDraft.mode,
          value: val,
        });
      }
      frRuleDraft.value = "";
      if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
      refreshAll();
      if (refocus) $("fr-rule-val")?.focus();
    };
    queryHtml(dr, "#fr-rule-action")?.addEventListener("click", () => {
      frRuleDraft.action = frRuleDraft.action === "include" ? "exclude" : "include";
      renderFilterRulesDrawer();
      $("fr-rule-val")?.focus();
    });
    queryHtml(dr, "#fr-rule-target")?.addEventListener("click", () => {
      const order: ("any" | "path" | "name")[] = ["any", "path", "name"];
      frRuleDraft.target = order[(order.indexOf(frRuleDraft.target) + 1) % order.length];
      renderFilterRulesDrawer();
      $("fr-rule-val")?.focus();
    });
    queryHtml(dr, "#fr-rule-regex")?.addEventListener("click", () => {
      frRuleDraft.mode = frRuleDraft.mode === "regex" ? "text" : "regex";
      renderFilterRulesDrawer();
      $("fr-rule-val")?.focus();
    });
    queryHtml(dr, "#fr-rule-val")?.addEventListener("input", (e) => {
      frRuleDraft.value = controlValue(e);
    });
    queryHtml(dr, "#fr-rule-val")?.addEventListener("keydown", (e: KeyboardEvent) => {
      if (e.key === "Enter") {
        e.preventDefault();
        addTextFilterRule(true);
      }
    });
    queryHtml(dr, "#fr-rule-add")?.addEventListener("click", () => addTextFilterRule(true));
    queryHtmlAll(dr, "[data-fr-inc-match]").forEach((btn) => {
      btn.onclick = () => {
        const m = btn.getAttribute("data-fr-inc-match");
        if (m === "all" || m === "any") {
          encodeFilters.textIncludeMatch = m;
          refreshAll();
        }
      };
    });
    queryHtmlAll(dr, "[data-fr-rule-flip]").forEach((btn) => {
      btn.onclick = () => {
        const rid = btn.getAttribute("data-fr-rule-flip");
        const rule = encodeFilters.textRules.find((r) => r.id === rid);
        if (rule) {
          rule.action = rule.action === "include" ? "exclude" : "include";
          refreshAll();
        }
      };
    });
    queryHtmlAll(dr, "[data-fr-rule-del]").forEach((btn) => {
      btn.onclick = () => {
        const rid = btn.getAttribute("data-fr-rule-del");
        encodeFilters.textRules = encodeFilters.textRules.filter((r) => r.id !== rid);
        refreshAll();
      };
    });

    queryHtmlAll(dr, "[data-fr-smart]").forEach((btn) => {
      btn.onclick = () => {
        const k = btn.getAttribute("data-fr-smart");
        encodeFilters.selectedCodecs.clear();
        if (k === "best_savings") {
          if (bestSavingsActive) {
            encodeFilters.codec = "all";
            encodeFilters.minMb = 0;
          } else {
            encodeFilters.codec = "non_modern";
            encodeFilters.sizeOp = "ge";
            encodeFilters.minMb = 1024;
          }
        } else if (k === "non_modern") {
          encodeFilters.codec = exclModernActive ? "all" : "non_modern";
        } else if (k === "bitrate_20") {
          encodeFilters.minMbps = bitrate20Active ? 0 : 20;
          encodeFilters.bitrateOp = "ge";
        } else if (k === "modern_only") {
          encodeFilters.codec = modernOnlyActive ? "all" : "modern_only";
        }
        refreshAll();
      };
    });

    queryHtmlAll(dr, "[data-fr-codec-quick]").forEach((btn) => {
      btn.onclick = () => {
        const mode = btn.getAttribute("data-fr-codec-quick");
        encodeFilters.selectedCodecs.clear();
        encodeFilters.codec = mode === "non_modern" ? "non_modern" : "all";
        refreshAll();
      };
    });

    queryHtmlAll(dr, "[data-fr-codec]").forEach((btn) => {
      btn.onclick = () => {
        const c = btn.getAttribute("data-fr-codec");
        encodeFilters.codec = "all";
        if (encodeFilters.selectedCodecs.has(c)) encodeFilters.selectedCodecs.delete(c);
        else encodeFilters.selectedCodecs.add(c);
        refreshAll();
      };
    });

    queryHtmlAll(dr, "[data-fr-status]").forEach((btn) => {
      btn.onclick = () => {
        const st = btn.getAttribute("data-fr-status") || "all";
        encodeFilters.status = encodeFilters.status === st && st !== "all" ? "all" : st;
        refreshAll();
      };
    });

    // Clickable >= / < toggles (zero dropdowns)
    queryHtml(dr, "#fr-size-op")?.addEventListener("click", () => {
      encodeFilters.sizeOp = encodeFilters.sizeOp === "lt" ? "ge" : "lt";
      refreshAll();
    });
    queryHtml(dr, "#fr-mbps-op")?.addEventListener("click", () => {
      encodeFilters.bitrateOp = encodeFilters.bitrateOp === "lt" ? "ge" : "lt";
      refreshAll();
    });
    queryHtml(dr, "#fr-res-op")?.addEventListener("click", () => {
      encodeFilters.resOp = encodeFilters.resOp === "lt" ? "ge" : "lt";
      refreshAll();
    });
    queryHtml(dr, "#fr-dur-op")?.addEventListener("click", () => {
      encodeFilters.durOp = encodeFilters.durOp === "lt" ? "ge" : "lt";
      refreshAll();
    });

    // Unit toggles & custom inputs
    queryHtml(dr, "#fr-size-unit")?.addEventListener("click", () => {
      encodeFilters.sizeUnit = encodeFilters.sizeUnit === "GB" ? "MB" : "GB";
      const val = parseFloat(queryHtml(dr, "#fr-size-val")?.value || "");
      if (Number.isFinite(val) && val > 0) {
        encodeFilters.minMb = val * (encodeFilters.sizeUnit === "GB" ? 1024 : 1);
      }
      refreshAll();
    });
    queryHtml(dr, "#fr-size-val")?.addEventListener("input", (e) => {
      const val = parseFloat(controlValue(e));
      encodeFilters.minMb = Number.isFinite(val) && val > 0 ? val * (encodeFilters.sizeUnit === "GB" ? 1024 : 1) : 0;
      refreshAll();
    });
    queryHtmlAll(dr, "[data-fr-size-preset]").forEach((btn) => {
      btn.onclick = () => {
        const v = Number(btn.getAttribute("data-fr-size-preset") || 0);
        encodeFilters.minMb = v;
        if (v >= 1024) encodeFilters.sizeUnit = "GB";
        else if (v > 0) encodeFilters.sizeUnit = "MB";
        refreshAll();
      };
    });

    queryHtml(dr, "#fr-mbps-val")?.addEventListener("input", (e) => {
      const val = parseFloat(controlValue(e));
      encodeFilters.minMbps = Number.isFinite(val) && val > 0 ? val : 0;
      refreshAll();
    });
    queryHtmlAll(dr, "[data-fr-mbps-preset]").forEach((btn) => {
      btn.onclick = () => {
        encodeFilters.minMbps = Number(btn.getAttribute("data-fr-mbps-preset") || 0);
        refreshAll();
      };
    });

    queryHtml(dr, "#fr-res-val")?.addEventListener("input", (e) => {
      const val = parseFloat(controlValue(e));
      encodeFilters.resHeight = Number.isFinite(val) && val > 0 ? Math.round(val) : 0;
      refreshAll();
    });
    queryHtmlAll(dr, "[data-fr-res-preset]").forEach((btn) => {
      btn.onclick = () => {
        encodeFilters.resHeight = Number(btn.getAttribute("data-fr-res-preset") || 0);
        refreshAll();
      };
    });

    queryHtml(dr, "#fr-dur-unit")?.addEventListener("click", () => {
      const order: EncodeFilters["durUnit"][] = ["m", "s", "h"];
      encodeFilters.durUnit = order[(order.indexOf(encodeFilters.durUnit) + 1) % order.length];
      const mult = encodeFilters.durUnit === "h" ? 3600 : encodeFilters.durUnit === "s" ? 1 : 60;
      const val = parseFloat(queryHtml(dr, "#fr-dur-val")?.value || "");
      if (Number.isFinite(val) && val > 0) {
        encodeFilters.durSecs = val * mult;
      }
      refreshAll();
    });
    queryHtml(dr, "#fr-dur-val")?.addEventListener("input", (e) => {
      const val = parseFloat(controlValue(e));
      const mult = encodeFilters.durUnit === "h" ? 3600 : encodeFilters.durUnit === "s" ? 1 : 60;
      encodeFilters.durSecs = Number.isFinite(val) && val > 0 ? val * mult : 0;
      refreshAll();
    });
    queryHtmlAll(dr, "[data-fr-dur-preset]").forEach((btn) => {
      btn.onclick = () => {
        const v = Number(btn.getAttribute("data-fr-dur-preset") || 0);
        encodeFilters.durSecs = v;
        if (v >= 3600) encodeFilters.durUnit = "h";
        else if (v > 0) encodeFilters.durUnit = "m";
        refreshAll();
      };
    });

    // Footer batch selection actions
    queryHtml(dr, "#fr-act-deselect")?.addEventListener("click", () => {
      selectableMatches.forEach((j) => checkedJobIds.delete(j.id));
      refreshAll();
      renderSidebar();
    });
    queryHtml(dr, "#fr-act-add")?.addEventListener("click", () => {
      selectableMatches.forEach((j) => checkedJobIds.add(j.id));
      refreshAll();
      renderSidebar();
    });
    queryHtml(dr, "#fr-act-select")?.addEventListener("click", () => {
      checkedJobIds.clear();
      selectableMatches.forEach((j) => checkedJobIds.add(j.id));
      refreshAll();
      renderSidebar();
    });
  }

  function openColFilterPopover(colKey, anchorEl) {
    closeColFilterPopover();
    const pop = document.createElement("div");
    pop.className = "col-filter-popover";

    const specs = {
      file: { title: "Filter by Name", type: "search" },
      codec: {
        title: "Filter Codec",
        type: "codec_multi",
      },
      res: {
        title: "Filter Resolution",
        type: "res_slider",
      },
      duration: {
        title: "Filter Duration",
        type: "numeric_custom",
        opField: "durOp",
        valField: "durSecs",
        options: [
          [0, "Any Duration"],
          [60, "1 min"],
          [300, "5 min"],
          [900, "15 min"],
          [3600, "1 hour"],
        ],
        units: [["s", "sec", 1], ["m", "min", 60], ["h", "hr", 3600]],
        placeholder: "e.g. 12",
      },
      size: {
        title: "Filter File Size",
        type: "numeric_custom",
        opField: "sizeOp",
        valField: "minMb",
        options: [
          [0, "Any Size"],
          [100, "100 MB"],
          [500, "500 MB"],
          [1024, "1 GB"],
          [2048, "2 GB"],
          [5120, "5 GB"],
        ],
        units: [["MB", "MB", 1], ["GB", "GB", 1024]],
        placeholder: "e.g. 250",
      },
      bitrate: {
        title: "Filter Bitrate",
        type: "numeric_custom",
        opField: "bitrateOp",
        valField: "minMbps",
        options: [
          [0, "Any Bitrate"],
          [5, "5 Mbps"],
          [10, "10 Mbps"],
          [20, "20 Mbps"],
          [50, "50 Mbps"],
        ],
        units: [["Mbps", "Mbps", 1]],
        placeholder: "e.g. 8.5",
      },
      target: {
        title: "Filter Target Recipe",
        field: "target",
        options: [
          ["all", "All Recipes"],
          ["hevc", "HEVC"],
          ["av1", "AV1"],
          ["remux", "Remux"],
        ],
      },
      status: {
        title: "Filter Status",
        field: "status",
        options: [
          ["all", "All Statuses"],
          ["listed", "Not Yet Queued"],
          ["selected", "Checked"],
          ["ready", "In Queue"],
          ["completed", "Completed"],
          ["needs_attention", "Needs Attention"],
          ["failed", "Failed / Interrupted"],
        ],
      },
    };
    const cfg = specs[colKey];
    if (!cfg) return;

    if (cfg.type === "search") {
      const sm = compileEncodeSearchMatcher();
      pop.style.minWidth = "250px";
      pop.innerHTML = `
        <div class="col-filter-popover-title">${cfg.title}</div>
        <input id="col-pop-search" class="full-input ${!sm.valid ? "has-error" : ""}" type="search" value="${escapeHtml(encodeFilters.search)}" placeholder="Pattern or substring…" style="height:28px;font-size:12px;" />
        ${!sm.valid ? `<div id="col-pop-regex-err" style="font-size:11px;color:var(--danger,#e5484d);">${escapeHtml(sm.error)}</div>` : `<div id="col-pop-regex-err" class="hidden" style="font-size:11px;color:var(--danger,#e5484d);"></div>`}
        <div class="col-filter-popover-title" style="margin-top:2px;">Match Scope</div>
        <div class="inline-row" style="gap:4px;">
          ${[
            ["name", "File name"],
            ["path", "Full path"],
            ["regex", "Regex"],
          ].map(([m, lbl]) => `<button type="button" class="pill-filter-btn ${encodeFilters.searchMode === m ? "active" : ""}" data-pop-smode="${m}" style="flex:1;justify-content:center;font-size:11px;padding:3px 6px;">${lbl}</button>`).join("")}
        </div>
        <label class="inline-row" style="gap:6px;font-size:11.5px;margin-top:2px;cursor:pointer;">
          <input id="col-pop-sinv" type="checkbox" class="switch-chk" ${encodeFilters.searchInvert ? "checked" : ""} />
          <span>Exclude matching files (invert)</span>
        </label>
      `;
    } else if (cfg.type === "res_slider") {
      pop.style.minWidth = "250px";
      pop.innerHTML = `
        <div class="col-filter-popover-title">${cfg.title}</div>
        <div class="inline-row" style="gap:4px;">
          <button type="button" class="pill-filter-btn ${encodeFilters.resOp === "ge" ? "active" : ""}" data-pop-res-op="ge" style="flex:1;justify-content:center;font-size:11px;padding:4px 6px;">At least (≥)</button>
          <button type="button" class="pill-filter-btn ${encodeFilters.resOp === "lt" ? "active" : ""}" data-pop-res-op="lt" style="flex:1;justify-content:center;font-size:11px;padding:4px 6px;">Smaller than (&lt;)</button>
        </div>
        <div style="margin-top:4px;">
          <div class="setup-row-between" style="font-size:12px;margin-bottom:3px;">
            <span class="muted">Threshold</span>
            <strong id="col-pop-res-readout">${escapeHtml(formatResFilterLabel(encodeFilters.resOp, encodeFilters.resHeight))}</strong>
          </div>
          <input id="col-pop-res-slider" type="range" min="0" max="2160" step="60" value="${encodeFilters.resHeight || 0}" style="width:100%;accent-color:var(--accent-solid);" />
        </div>
        <div class="inline-row" style="gap:4px;flex-wrap:wrap;margin-top:2px;">
          ${[
            [0, "Any"],
            [480, "480p"],
            [720, "720p"],
            [1080, "1080p"],
            [1440, "1440p"],
            [2160, "4K"],
          ].map(([rv, rlbl]) => `<button type="button" class="pill-filter-btn ${encodeFilters.resHeight === rv ? "active" : ""}" data-pop-res-snap="${rv}" style="font-size:11px;padding:2px 7px;">${rlbl}</button>`).join("")}
        </div>
      `;
    } else if (cfg.type === "numeric_custom") {
      const curOp = encodeFilters[cfg.opField] || "ge";
      const curVal = encodeFilters[cfg.valField] || 0;
      const opSign = opSym(curOp);
      pop.style.minWidth = "235px";
      pop.innerHTML = `
        <div class="col-filter-popover-title">${cfg.title}</div>
        <div class="inline-row" style="gap:4px;margin-bottom:2px;">
          <button type="button" class="pill-filter-btn ${curOp === "ge" ? "active" : ""}" data-pop-num-op="ge" style="flex:1;justify-content:center;font-size:11px;padding:3px 6px;">At least (≥)</button>
          <button type="button" class="pill-filter-btn ${curOp === "lt" ? "active" : ""}" data-pop-num-op="lt" style="flex:1;justify-content:center;font-size:11px;padding:3px 6px;">Smaller than (&lt;)</button>
        </div>
        ${cfg.options.map(([val, lbl]) => `
          <button type="button" class="col-filter-opt ${curVal === val ? "active" : ""}" data-pop-val="${val}">
            <span>${val === 0 ? escapeHtml(lbl) : `<span class="pop-op-txt">${opSign}</span> ${escapeHtml(lbl)}`}</span>
            <span>${curVal === val ? "✓" : ""}</span>
          </button>
        `).join("")}
        <div style="border-top:1px solid var(--border);margin-top:4px;padding-top:6px;">
          <div class="col-filter-popover-title" style="margin-bottom:4px;">Custom Threshold (<span class="pop-op-txt">${opSign}</span>)</div>
          <div class="inline-row" style="gap:4px;">
            <input id="col-pop-num-val" class="full-input" type="number" min="0" step="any" placeholder="${escapeHtml(cfg.placeholder || "")}" style="width:74px;height:26px;font-size:12px;" />
            ${cfg.units.length > 1 ? `
              <select id="col-pop-num-unit" class="compact-sel" style="height:26px;">
                ${cfg.units.map(([u, ul]) => `<option value="${u}">${ul}</option>`).join("")}
              </select>
            ` : `<span class="muted" style="font-size:11px;">${cfg.units[0][1]}</span>`}
            <button id="col-pop-num-apply" class="btn btn-sm btn-primary" type="button" style="height:26px;padding:0 8px;">Apply</button>
          </div>
        </div>
      `;
    } else if (cfg.type === "codec_multi") {
      const codecCounts = new Map<string, number>([["H.264", 0], ["AV1", 0], ["HEVC", 0], ["ProRes", 0]]);
      for (const j of activeQueueJobs()) {
        const c = canonicalCodecLabel(j);
        if (!c) continue;
        codecCounts.set(c, (codecCounts.get(c) || 0) + 1);
      }
      const entries = Array.from(codecCounts.entries())
        .filter(([name, cnt]) => cnt > 0 || encodeFilters.selectedCodecs.has(name))
        .sort((a, b) => b[1] - a[1]);
      const presets: [string, string][] = [
        ["all", "All Codecs"],
        ["non_modern", "Exclude HEVC & AV1"],
        ["modern_only", "HEVC / AV1 only"],
      ];
      pop.style.minWidth = "225px";
      pop.innerHTML = `
        <div class="col-filter-popover-title">Quick Presets</div>
        ${presets.map(([val, lbl]) => {
          const isAct = encodeFilters.selectedCodecs.size === 0 && encodeFilters.codec === val;
          return `
            <button type="button" class="col-filter-opt ${isAct ? "active" : ""}" data-pop-codec-preset="${val}">
              <span>${escapeHtml(lbl)}</span>
              <span>${isAct ? "✓" : ""}</span>
            </button>
          `;
        }).join("")}
        ${entries.length > 0 ? `
          <div style="border-top:1px solid var(--border);margin:4px 0;padding-top:6px;">
            <div class="col-filter-popover-title" style="margin-bottom:4px;">Encodings in Queue (Multi-Select)</div>
            ${entries.map(([name, cnt]) => {
              const checked = encodeFilters.selectedCodecs.has(name);
              return `
                <button type="button" class="col-filter-opt ${checked ? "active" : ""}" data-pop-codec-pick="${escapeHtml(name)}">
                  <span class="inline-row" style="gap:7px;"><span class="fr-chk-box" aria-hidden="true">${checked ? "✓" : ""}</span><span>${escapeHtml(name)}</span></span>
                  <span class="muted tabular-nums" style="font-size:11px;">(${cnt})</span>
                </button>
              `;
            }).join("")}
          </div>
        ` : ""}
      `;
    } else {
      const curVal = encodeFilters[cfg.field];
      pop.innerHTML = `<div class="col-filter-popover-title">${cfg.title}</div>` +
        cfg.options.map(([val, lbl]) => `
          <button type="button" class="col-filter-opt ${curVal === val ? "active" : ""}" data-pop-val="${escapeHtml(String(val))}">
            <span>${escapeHtml(lbl)}</span>
            <span>${curVal === val ? "✓" : ""}</span>
          </button>
        `).join("");
    }

    document.body.appendChild(pop);
    activeColPopover = pop;
    const rect = anchorEl.getBoundingClientRect();
    const left = Math.min(window.innerWidth - pop.offsetWidth - 10, Math.max(8, rect.left - 8));
    pop.style.left = `${left}px`;
    pop.style.top = `${Math.min(window.innerHeight - pop.offsetHeight - 10, rect.bottom + 6)}px`;

    if (cfg.type === "search") {
      const inp = queryHtml(pop, "#col-pop-search");
      const errBox = queryHtml(pop, "#col-pop-regex-err");
      inp.focus();
      if (inp instanceof HTMLInputElement) inp.select();
      const refreshRegexHint = () => {
        const smNow = compileEncodeSearchMatcher();
        inp.classList.toggle("has-error", !smNow.valid);
        if (errBox) {
          errBox.textContent = smNow.error || "";
          errBox.classList.toggle("hidden", smNow.valid);
        }
      };
      inp.addEventListener("input", () => {
        encodeFilters.search = inp.value;
        refreshRegexHint();
        renderQueueList(activeQueue(), activeQueueJobs());
      });
      queryHtmlAll(pop, "[data-pop-smode]").forEach((mb) => {
        mb.onclick = () => {
          const mode = mb.getAttribute("data-pop-smode");
          if (!isOneOf(mode, ["name", "path", "regex"])) return;
          encodeFilters.searchMode = mode;
          queryHtmlAll(pop, "[data-pop-smode]").forEach((x) => x.classList.toggle("active", x === mb));
          refreshRegexHint();
          renderQueueList(activeQueue(), activeQueueJobs());
        };
      });
      queryHtml(pop, "#col-pop-sinv")?.addEventListener("change", (ev) => {
        encodeFilters.searchInvert = controlChecked(ev);
        renderQueueList(activeQueue(), activeQueueJobs());
      });
    } else if (cfg.type === "res_slider") {
      const slider = queryHtml(pop, "#col-pop-res-slider");
      const readout = queryHtml(pop, "#col-pop-res-readout");
      const syncResPopUI = () => {
        readout.textContent = formatResFilterLabel(encodeFilters.resOp, encodeFilters.resHeight);
        slider.value = String(encodeFilters.resHeight || 0);
        queryHtmlAll(pop, "[data-pop-res-op]").forEach((b) => b.classList.toggle("active", b.getAttribute("data-pop-res-op") === encodeFilters.resOp));
        queryHtmlAll(pop, "[data-pop-res-snap]").forEach((b) => b.classList.toggle("active", Number(b.getAttribute("data-pop-res-snap")) === encodeFilters.resHeight));
      };
      queryHtmlAll(pop, "[data-pop-res-op]").forEach((b) => {
        b.onclick = () => {
          const nextOp = b.getAttribute("data-pop-res-op");
          if (!isOneOf(nextOp, ["ge", "lt"])) return;
          encodeFilters.resOp = nextOp;
          syncResPopUI();
          renderQueueList(activeQueue(), activeQueueJobs());
          renderActionBar();
        };
      });
      slider.addEventListener("input", () => {
        encodeFilters.resHeight = Number(slider.value || 0);
        syncResPopUI();
        renderQueueList(activeQueue(), activeQueueJobs());
        renderActionBar();
      });
      queryHtmlAll(pop, "[data-pop-res-snap]").forEach((b) => {
        b.onclick = () => {
          encodeFilters.resHeight = Number(b.getAttribute("data-pop-res-snap") || 0);
          syncResPopUI();
          renderQueueList(activeQueue(), activeQueueJobs());
          renderActionBar();
        };
      });
    } else if (cfg.type === "numeric_custom") {
      const nVal = queryHtml(pop, "#col-pop-num-val");
      const nUnit = queryHtml(pop, "#col-pop-num-unit");
      const nApply = queryHtml(pop, "#col-pop-num-apply");
      const curRaw = encodeFilters[cfg.valField] || 0;
      if (curRaw > 0 && nVal) {
        let picked = cfg.units[0];
        for (let i = cfg.units.length - 1; i >= 0; i--) {
          if (curRaw >= cfg.units[i][2]) { picked = cfg.units[i]; break; }
        }
        if (nUnit) nUnit.value = picked[0];
        nVal.value = String(+(curRaw / picked[2]).toFixed(2));
      }
      queryHtmlAll(pop, "[data-pop-num-op]").forEach((b) => {
        b.onclick = () => {
          const nextOp = b.getAttribute("data-pop-num-op");
          encodeFilters[cfg.opField] = nextOp;
          queryHtmlAll(pop, "[data-pop-num-op]").forEach((x) => x.classList.toggle("active", x === b));
          queryHtmlAll(pop, ".pop-op-txt").forEach((s) => { s.textContent = opSym(nextOp); });
          if (encodeFilters[cfg.valField] > 0) {
            renderQueueList(activeQueue(), activeQueueJobs());
            renderActionBar();
          }
        };
      });
      queryHtmlAll(pop, "[data-pop-val]").forEach((btn) => {
        btn.onclick = () => {
          encodeFilters[cfg.valField] = Number(btn.getAttribute("data-pop-val") || 0);
          closeColFilterPopover();
          renderQueueList(activeQueue(), activeQueueJobs());
          renderActionBar();
        };
      });
      const applyCustomNum = () => {
        const num = parseFloat(nVal?.value || "");
        const mult = nUnit
          ? (cfg.units.find((u) => u[0] === nUnit.value)?.[2] || 1)
          : cfg.units[0][2];
        encodeFilters[cfg.valField] = Number.isFinite(num) && num > 0 ? num * mult : 0;
        closeColFilterPopover();
        renderQueueList(activeQueue(), activeQueueJobs());
        renderActionBar();
      };
      nApply.onclick = applyCustomNum;
      nVal?.addEventListener("keydown", (e: KeyboardEvent) => {
        if (e.key === "Enter") { e.preventDefault(); applyCustomNum(); }
      });
    } else if (cfg.type === "codec_multi") {
      queryHtmlAll(pop, "[data-pop-codec-preset]").forEach((btn) => {
        btn.onclick = () => {
          encodeFilters.selectedCodecs.clear();
          encodeFilters.codec = btn.getAttribute("data-pop-codec-preset") || "all";
          closeColFilterPopover();
          renderQueueList(activeQueue(), activeQueueJobs());
          renderActionBar();
        };
      });
      queryHtmlAll(pop, "[data-pop-codec-pick]").forEach((btn) => {
        btn.onclick = () => {
          const name = btn.getAttribute("data-pop-codec-pick");
          if (!name) return;
          encodeFilters.codec = "all";
          if (encodeFilters.selectedCodecs.has(name)) encodeFilters.selectedCodecs.delete(name);
          else encodeFilters.selectedCodecs.add(name);
          renderQueueList(activeQueue(), activeQueueJobs());
          renderActionBar();
          openColFilterPopover("codec", anchorEl);
        };
      });
    } else {
      queryHtmlAll(pop, "[data-pop-val]").forEach((btn) => {
        btn.onclick = () => {
          encodeFilters[cfg.field] = btn.getAttribute("data-pop-val");
          closeColFilterPopover();
          renderQueueList(activeQueue(), activeQueueJobs());
          renderActionBar();
        };
      });
    }
  }

  let statsRedrawTimer = null;
  function runStatsViewRedrawNow() {
    if (isUiInteractionBusy()) {
      deferredStatsRedraw = true;
      return;
    }
    deferredStatsRedraw = false;
    const q = activeQueue();
    if (!q) return;
    const jobs = activeQueueJobs();
    if (activeMode(q) === "encode" && activeEncodeSubView(q) === "stats") {
      renderStatsGraphView($("tab-encode-stats-view"), q, jobs, { mode: "encode" });
    } else if (activeMode(q) === "explore" && exploreViewMode === "stats") {
      const list = queryHtml(document, "#explore-rows-list");
      if (list) renderStatsGraphView(list, q, jobs, { mode: "explore" });
    }
  }
  function flushDeferredStatsRedraw() {
    if (!deferredStatsRedraw || isUiInteractionBusy()) return;
    runStatsViewRedrawNow();
  }
  function scheduleStatsViewRedraw() {
    if (statsRedrawTimer) return;
    statsRedrawTimer = setTimeout(() => {
      statsRedrawTimer = null;
      runStatsViewRedrawNow();
    }, 650);
  }

  function initResizableTable(tbl, colKeys, widthsMap, defaultsMap, storageKey, onUpdate, freeScroll = true) {
    if (!tbl) return;
    tbl.querySelectorAll(":scope > colgroup").forEach((existing) => existing.remove());
    const colgroup = document.createElement("colgroup");
    colKeys.forEach((key) => {
      const col = document.createElement("col");
      col.dataset.colKey = key;
      colgroup.appendChild(col);
    });
    tbl.insertBefore(colgroup, tbl.firstChild);

    const MIN_COL_WIDTHS: Record<string, number> = {
      chk: 28,
      rowNum: 32,
      preview: 76,
      rank: 40,
      file: 140,
      video: 140,
      recipe: 100,
      codec: 64,
      res: 80,
      duration: 64,
      size: 68,
      source: 64,
      bitrate: 72,
      compression: 120,
      status: 0,
      actions: 116,
    };

    const expandKey = colKeys.includes("video") ? "video" : colKeys.includes("file") ? "file" : null;
    const renderedWidths: Record<string, number> = {};
    let hasManualResize = false;

    const readBaseWidth = (key: string): number => {
      const fallback = defaultsMap[key] ?? 110;
      const raw = Number(widthsMap[key] ?? fallback);
      return Math.max(MIN_COL_WIDTHS[key] ?? 48, Math.round(raw));
    };

    function syncColElements() {
      let total = 0;
      colKeys.forEach((k) => {
        const w = renderedWidths[k] ?? readBaseWidth(k);
        renderedWidths[k] = w;
        total += w;
        const col = queryHtml(colgroup, `col[data-col-key="${k}"]`);
        if (col) col.style.width = `${w}px`;
        if (k === "status") queryHtml(tbl, 'thead th[data-column="status"]')?.classList.toggle("qp-status-collapsed", w === 0);
      });
      tbl.style.width = `${total}px`;
      tbl.style.minWidth = `${total}px`;
    }

    function applyInitialOrAutoFit() {
      const wrap = tbl.parentElement;
      const avail = wrap ? Math.floor(wrap.clientWidth) : 0;
      let totalRaw = 0;
      for (const k of colKeys) {
        renderedWidths[k] = readBaseWidth(k);
        totalRaw += renderedWidths[k];
      }
      if (freeScroll && avail > totalRaw && expandKey) {
        renderedWidths[expandKey] += avail - totalRaw;
      }
      syncColElements();
    }

    applyInitialOrAutoFit();
    const prevRo = (tbl as HTMLTableElement & { __msResizeObserver?: ResizeObserver }).__msResizeObserver;
    if (prevRo) prevRo.disconnect();
    if (typeof ResizeObserver !== "undefined" && tbl.parentElement) {
      const ro = new ResizeObserver(() => {
        if (!tbl.isConnected) { ro.disconnect(); return; }
        if (!isColResizing && !hasManualResize) applyInitialOrAutoFit();
      });
      ro.observe(tbl.parentElement);
      (tbl as HTMLTableElement & { __msResizeObserver?: ResizeObserver }).__msResizeObserver = ro;
    }

    const thead = tbl.tHead;
    if (thead && !thead.dataset.resizeHoverBound) {
      thead.dataset.resizeHoverBound = "1";
      thead.addEventListener("mouseenter", () => { isTableHeaderInteracting = true; });
      thead.addEventListener("mouseleave", () => {
        if (!isColResizing) {
          isTableHeaderInteracting = false;
          flushDeferredRender();
        }
      });
    }

    queryHtmlAll(tbl, ".col-resize-handle[data-resize-col]").forEach((handle) => {
      handle.ondblclick = (ev) => {
        ev.preventDefault();
        ev.stopPropagation();
        hasManualResize = false;
        const next = { ...defaultsMap };
        Object.assign(widthsMap, next);
        onUpdate(next);
        saveColWidths(storageKey, next);
        applyInitialOrAutoFit();
      };

      handle.onmousedown = (ev) => {
        if (ev.button !== 0) return;
        ev.preventDefault();
        ev.stopPropagation();
        const key = handle.getAttribute("data-resize-col");
        const col = queryHtml(colgroup, `col[data-col-key="${key}"]`);
        const th = handle.closest("th");
        if (!col || !th || !key) return;
        const startX = ev.clientX;
        const startWidth = renderedWidths[key] || Math.round(th.getBoundingClientRect().width) || readBaseWidth(key);
        const minColW = MIN_COL_WIDTHS[key] ?? 48;
        hasManualResize = true;
        isColResizing = true;
        isTableHeaderInteracting = true;
        handle.classList.add("active");
        document.body.style.cursor = "col-resize";

        const onMove = (mv: MouseEvent) => {
          const nextW = Math.max(minColW, Math.min(820, Math.round(startWidth + (mv.clientX - startX))));
          widthsMap[key] = nextW;
          renderedWidths[key] = nextW;
          syncColElements();
        };
        const onUp = () => {
          window.removeEventListener("mousemove", onMove);
          window.removeEventListener("mouseup", onUp);
          isColResizing = false;
          suppressSortClickUntil = Date.now() + 240;
          handle.classList.remove("active");
          document.body.style.cursor = "";
          const next = { ...widthsMap };
          onUpdate(next);
          saveColWidths(storageKey, next);
          if (!tbl.tHead?.matches(":hover")) {
            isTableHeaderInteracting = false;
            flushDeferredRender();
          }
        };
        window.addEventListener("mousemove", onMove);
        window.addEventListener("mouseup", onUp);
      };
    });
  }

  let exploreStatsRefreshTimer: ReturnType<typeof setTimeout> | null = null;

  function patchSingleEncodeRowStats(updatedJob) {
    if (!updatedJob || !snapshot) return;
    const idx = (snapshot.jobs || []).findIndex((j) => j.id === updatedJob.id);
    if (idx >= 0) snapshot.jobs[idx] = updatedJob;
    else if (!snapshot.jobs_paged || updatedJob.queue_id !== snapshot.active_queue_id) snapshot.jobs.push(updatedJob);
    const buf = bgBuffersByQueue.get(updatedJob.queue_id);
    if (buf) {
      const existingBufJob = buf.jobsById.get(updatedJob.id) as LightweightJobRecord | undefined;
      if (existingBufJob) {
        Object.assign(existingBufJob, updatedJob);
        delete existingBufJob._lightweight;
      } else {
        buf.jobsById.set(updatedJob.id, updatedJob);
      }
      for (let i = 0; i < buf.jobsSlots.length; i++) {
        if (buf.jobsSlots[i]?.id === updatedJob.id) { buf.jobsSlots[i] = updatedJob; break; }
      }
      for (let i = 0; i < buf.largestSlots.length; i++) {
        if (buf.largestSlots[i]?.id === updatedJob.id) { buf.largestSlots[i] = updatedJob; break; }
      }
    }
    encodeRowsCache = null;
    if (encodeJobsById.has(updatedJob.id)) encodeJobsById.set(updatedJob.id, updatedJob);
    const aIdx = renderedEncodeAllJobs.findIndex((j) => j.id === updatedJob.id);
    if (aIdx >= 0) renderedEncodeAllJobs[aIdx] = updatedJob;
    const rIdx = renderedEncodeJobs.findIndex((j) => j.id === updatedJob.id);
    if (rIdx >= 0) renderedEncodeJobs[rIdx] = updatedJob;

    const q = activeQueue();
    if (!q || q.id !== updatedJob.queue_id) return;
    const qJobs = activeQueueJobs();
    renderStatsProgressBanner(q, qJobs);
    scheduleStatsViewRedraw();

    const info = jobVideoInfo(updatedJob);
    const activeProg = snapshot.active_progress;
    const progress = activeProg?.job_id === updatedJob.id
      ? buildProgressSummary(activeProg, false)
      : null;
    const knownOut = knownJobOutputBytes(updatedJob);
    const selectedStatus = updatedJob.status === "listed" || (updatedJob.status === "canceled" && updatedJob.status_reason === "Not selected");
    let rowStatus = statusLabel(updatedJob.status);
    let statusClass = "";
    if (progress) rowStatus = "Encoding";
    else if (updatedJob.status === "completed" && knownOut > 0) {
      const timeStr = fmtEncodeTime(updatedJob);
      rowStatus = `Done ${fmtRatio(updatedJob.input_bytes, knownOut)} · ${fmtBytes(knownOut)}${timeStr ? ` · ${timeStr}` : ""}`;
      statusClass = "ok";
    }
    else if (["verifying", "publishing", "ready", "queued"].includes(updatedJob.status)) statusClass = "active";
    else if (info.isPendingStats) rowStatus = "Computing stats…";
    else if (selectedStatus) { rowStatus = checkedJobIds.has(updatedJob.id) ? "Selected" : "Ready"; statusClass = checkedJobIds.has(updatedJob.id) ? "active" : ""; }
    else if (knownOut > 0) rowStatus = `${rowStatus} · ${fmtRatio(updatedJob.input_bytes, knownOut)} · ${fmtBytes(knownOut)}`;
    else {
      const badgeClass = statusBadgeClass(updatedJob.status);
      statusClass = badgeClass.includes("ok") ? "ok" : badgeClass.includes("warn") ? "warn" : badgeClass.includes("err") ? "err" : badgeClass.includes("active") ? "active" : "";
    }
    encodeRowsController?.updateRow(updatedJob.id, {
      codec: info.codec,
      modernCodec: isModernCodec(info.codec),
      resolution: info.res,
      duration: info.dur > 0 ? fmtDuration(info.dur) : "—",
      bitrate: info.mbps > 0 ? `${info.mbps} Mbps` : "—",
      iconKind: ["encoding", "verifying", "publishing"].includes(updatedJob.status) ? "running" : updatedJob.status === "completed" ? "done" : ["failed", "needs_attention"].includes(updatedJob.status) ? "failed" : ["interrupted", "canceled"].includes(updatedJob.status) ? "paused" : "waiting",
      selectable: isEncodeSelectableJob(updatedJob),
      status: rowStatus,
      selectionBadge: selectedStatus && !info.isPendingStats,
      statusClass,
      progress,
    });

    if (selectedJobId === updatedJob.id) {
      renderSidebar();
    }

    const alreadyHevc = qJobs.filter((j) => !isQueuedJob(j) && j.status === "listed" && isModernCodec(jobVideoInfo(j).codec));
    const skipBtn = $("btn-triage-skip-hevc");
    if (skipBtn) {
      skipBtn.classList.toggle("hidden", alreadyHevc.length === 0);
      if (alreadyHevc.length > 0) skipBtn.textContent = `Remove ${alreadyHevc.length} HEVC/AV1`;
    }
    if (activeMode(q) === "encode" && activeEncodeSubView(q) === "list") {
      Object.assign(chromeState.actions, updateEncodeStartControl(q, qJobs));
    } else if (activeMode(q) === "explore") {
      if (!exploreStatsRefreshTimer) {
        exploreStatsRefreshTimer = setTimeout(() => {
          exploreStatsRefreshTimer = null;
          const aq = activeQueue();
          if (aq && activeMode(aq) === "explore") {
            renderExploreView(aq, activeQueueJobs());
          }
        }, 160);
      }
    }
  }


  let statsTopMode: "largest" | "bitrate" = "largest";

  function renderStatsGraphView(container: HTMLElement, q: QueueTab, rawJobs: JobRecord[], opts: { mode?: WorkspaceMode; totalUnfiltered?: number } = {}) {
    if (!container) return;
    const isEncodeMode = opts.mode !== "explore";
    const sm = isEncodeMode ? compileEncodeSearchMatcher() : null;
    const jobs = isEncodeMode ? rawJobs.filter((j) => encodeFilterColumnMatch(j, sm)) : rawJobs;
    const unfilteredCount = opts.totalUnfiltered ?? rawJobs.length;
    const isFiltered = jobs.length < unfilteredCount;

    const totalFiles = jobs.length;
    const totalBytes = jobs.reduce((a, b) => a + (b.input_bytes || 0), 0);
    const probedJobs = jobs.filter((j) => Boolean(j.probe));
    const infos = jobs.map((j) => ({ job: j, info: jobVideoInfo(j), canon: canonicalCodecLabel(j) || "PENDING" }));
    const totalDur = infos.reduce((a, x) => a + (x.info.dur || 0), 0);
    const avgBrMbps = totalDur > 0 ? +(((totalBytes * 8) / totalDur) / 1_000_000).toFixed(1) : 0;
    const peakBrMbps = infos.reduce((m, x) => Math.max(m, x.info.mbps || 0), 0);
    const sortedBytes = jobs.map((j) => j.input_bytes || 0).sort((a, b) => a - b);
    const medianBytes = sortedBytes.length > 0 ? sortedBytes[Math.floor(sortedBytes.length / 2)] : 0;

    const modernItems = infos.filter((x) => x.job.probe && isModernCodec(x.info.codec));
    const modernBytes = modernItems.reduce((a, x) => a + (x.job.input_bytes || 0), 0);
    const reencodeItems = infos.filter((x) => x.job.probe && !isModernCodec(x.info.codec));
    const reencodeBytes = reencodeItems.reduce((a, x) => a + (x.job.input_bytes || 0), 0);

    // 1. Format / Codec distribution
    const codecMap = new Map();
    for (const x of infos) {
      const key = x.job.probe ? (x.canon || x.info.codec || "OTHER") : "Computing stats…";
      const cur = codecMap.get(key) || { label: key, count: 0, bytes: 0, isModern: x.job.probe && isModernCodec(x.info.codec), pending: !x.job.probe };
      cur.count += 1;
      cur.bytes += x.job.input_bytes || 0;
      codecMap.set(key, cur);
    }
    const codecBuckets = Array.from(codecMap.values()).sort((a, b) => b.bytes - a.bytes);
    const maxCodecBytes = Math.max(1, ...codecBuckets.map((b) => b.bytes));

    // 2. Size distribution histogram
    const MB = 1024 * 1024;
    const GB = 1024 * MB;
    const sizeDefs = [
      { label: "< 100 MB", min: 0, max: 100 * MB },
      { label: "100 – 500 MB", min: 100 * MB, max: 500 * MB },
      { label: "500 MB – 1 GB", min: 500 * MB, max: 1 * GB },
      { label: "1 – 2 GB", min: 1 * GB, max: 2 * GB },
      { label: "2 – 5 GB", min: 2 * GB, max: 5 * GB },
      { label: "5+ GB", min: 5 * GB, max: Infinity },
    ];
    const sizeBuckets = sizeDefs.map((d) => {
      const items = jobs.filter((j) => (j.input_bytes || 0) >= d.min && (j.input_bytes || 0) < d.max);
      return { label: d.label, count: items.length, bytes: items.reduce((a, j) => a + (j.input_bytes || 0), 0) };
    });
    const maxSizeBytes = Math.max(1, ...sizeBuckets.map((b) => b.bytes));

    // 3. Resolution breakdown
    const resMap = new Map([
      ["4K (2160p+)", { label: "4K (2160p+)", count: 0, bytes: 0 }],
      ["1440p", { label: "1440p", count: 0, bytes: 0 }],
      ["1080p", { label: "1080p", count: 0, bytes: 0 }],
      ["720p", { label: "720p", count: 0, bytes: 0 }],
      ["SD (< 720p)", { label: "SD (< 720p)", count: 0, bytes: 0 }],
      ["Unknown / Pending", { label: "Unknown / Pending", count: 0, bytes: 0 }],
    ]);
    for (const x of infos) {
      const h = x.info.v?.height || 0;
      const w = x.info.v?.width || 0;
      const effH = (h || w) ? Math.max(Math.min(w, h), Math.round(Math.max(w, h) * 9 / 16)) : 0;
      const key = effH >= 2000 ? "4K (2160p+)" : effH >= 1350 ? "1440p" : effH >= 1000 ? "1080p" : effH >= 680 ? "720p" : effH > 0 ? "SD (< 720p)" : "Unknown / Pending";
      const cur = resMap.get(key);
      cur.count += 1;
      cur.bytes += x.job.input_bytes || 0;
    }
    const resBuckets = Array.from(resMap.values()).filter((b) => b.count > 0);
    const maxResBytes = Math.max(1, ...resBuckets.map((b) => b.bytes));

    // 4. Bitrate breakdown
    const brDefs = [
      { label: "> 20 Mbps (Very High)", match: (m) => m > 20 },
      { label: "10 – 20 Mbps (High)", match: (m) => m >= 10 && m <= 20 },
      { label: "4 – 10 Mbps (Medium)", match: (m) => m >= 4 && m < 10 },
      { label: "< 4 Mbps (Compact)", match: (m) => m > 0 && m < 4 },
      { label: "Unknown / Pending", match: (m) => !m || m <= 0 },
    ];
    const brBuckets = brDefs.map((d) => {
      const items = infos.filter((x) => d.match(x.info.mbps));
      return { label: d.label, count: items.length, bytes: items.reduce((a, x) => a + (x.job.input_bytes || 0), 0) };
    }).filter((b) => b.count > 0);
    const maxBrBytes = Math.max(1, ...brBuckets.map((b) => b.bytes));

    // 5. Duration distribution
    const durDefs = [
      { label: "< 1 min", min: 0.01, max: 60 },
      { label: "1 – 5 min", min: 60, max: 300 },
      { label: "5 – 15 min", min: 300, max: 900 },
      { label: "15 – 60 min", min: 900, max: 3600 },
      { label: "1h+", min: 3600, max: Infinity },
    ];
    const durBuckets = durDefs.map((d) => {
      const items = infos.filter((x) => (x.info.dur || 0) >= d.min && (x.info.dur || 0) < d.max);
      return { label: d.label, count: items.length, bytes: items.reduce((a, x) => a + (x.job.input_bytes || 0), 0) };
    }).filter((b) => b.count > 0);
    const maxDurBytes = Math.max(1, ...durBuckets.map((b) => b.bytes));

    // 6. Containers & Technical Mix (10-bit/HDR, 60fps+, VFR, Audio codecs)
    const extMap = new Map<string, { label: string; count: number; bytes: number }>();
    const audioMap = new Map<string, number>();
    let tenBitCount = 0;
    let hdrCount = 0;
    let highFpsCount = 0;
    let vfrCount = 0;
    const parseFps = (raw?: string | null): number => {
      if (!raw) return 0;
      const parts = raw.split("/");
      if (parts.length === 2) {
        const num = Number(parts[0]);
        const den = Number(parts[1]);
        return den > 0 ? num / den : 0;
      }
      return Number(raw) || 0;
    };
    for (const x of infos) {
      const extMatch = (x.job.source_path || "").match(/\.([a-z0-9]+)$/i);
      const ext = extMatch ? extMatch[1].toUpperCase() : "OTHER";
      const cur = extMap.get(ext) || { label: ext, count: 0, bytes: 0 };
      cur.count += 1;
      cur.bytes += x.job.input_bytes || 0;
      extMap.set(ext, cur);

      const v = x.info.v;
      if (v) {
        if ((v.bit_depth && v.bit_depth >= 10) || /10(le|be)?$/i.test(v.pix_fmt || "")) tenBitCount += 1;
        if (/smpte2084|arib-std-b67|bt2020/i.test(`${v.color_transfer || ""} ${v.color_primaries || ""}`)) hdrCount += 1;
        const fps = parseFps(v.avg_frame_rate) || parseFps(v.r_frame_rate);
        if (fps >= 50) highFpsCount += 1;
        if (v.is_vfr) vfrCount += 1;
      }
      const aud = x.job.probe?.streams?.find((s) => s.codec_type === "audio");
      if (aud?.codec_name) {
        const ac = aud.codec_name.toUpperCase();
        audioMap.set(ac, (audioMap.get(ac) || 0) + 1);
      }
    }
    const extBuckets = Array.from(extMap.values()).sort((a, b) => b.bytes - a.bytes).slice(0, 5);
    const maxExtBytes = Math.max(1, ...extBuckets.map((b) => b.bytes));
    const topAudio = Array.from(audioMap.entries()).sort((a, b) => b[1] - a[1]).slice(0, 3);

    const topItems = statsTopMode === "bitrate"
      ? [...infos].filter((x) => x.info.mbps > 0).sort((a, b) => (b.info.mbps || 0) - (a.info.mbps || 0)).slice(0, 8)
      : [...infos].sort((a, b) => (b.job.input_bytes || 0) - (a.job.input_bytes || 0)).slice(0, 8);
    const maxTopVal = statsTopMode === "bitrate"
      ? Math.max(1, topItems[0]?.info?.mbps || 1)
      : Math.max(1, topItems[0]?.job?.input_bytes || 1);

    container.innerHTML = `
      <div class="stats-graph-wrap">
        <div class="summary-hero-card">
          <div>
            <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
              <strong style="font-size:14px;">Collection Distribution &amp; Media Statistics · ${escapeHtml(q.name)}</strong>
              ${isFiltered ? `<span class="badge badge-active">Filtered · ${totalFiles} of ${unfilteredCount} files</span>` : ""}
            </div>
            <div class="muted" style="font-size:12px;margin-top:3px;">${probedJobs.length} / ${totalFiles} probed · Click any encoding format bar to filter &amp; inspect those files in Video List.</div>
          </div>
          <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
            ${isFiltered && isEncodeMode ? `<button type="button" id="st-clear-filters" class="btn btn-sm btn-secondary">Clear Filters</button>` : ""}
            ${reencodeItems.length > 0 ? `<button type="button" id="st-sel-nonmodern" class="btn btn-sm btn-primary">Filter Non-HEVC/AV1 (${reencodeItems.length})</button>` : ""}
            <button type="button" id="st-back-list" class="btn btn-sm btn-secondary">Back to List</button>
          </div>
        </div>

        <div class="stats-kpi-grid">
          <div class="stats-kpi-card">
            <span class="stats-kpi-label">${isFiltered ? "Filtered Selection" : "Total Collection"}</span>
            <span class="stats-kpi-val">${fmtBytes(totalBytes)}</span>
            <span class="stats-kpi-sub">${totalFiles} file(s) · ${fmtDuration(totalDur)}${medianBytes > 0 ? ` · Med ${fmtBytes(medianBytes)}` : ""}</span>
          </div>
          <div class="stats-kpi-card">
            <span class="stats-kpi-label">Re-encodable (H.264 / Legacy)</span>
            <span class="stats-kpi-val" style="color:var(--accent-text);">${fmtBytes(reencodeBytes)}</span>
            <span class="stats-kpi-sub">${reencodeItems.length} file(s) · ${totalBytes > 0 ? Math.round((reencodeBytes / totalBytes) * 100) : 0}% of size</span>
          </div>
          <div class="stats-kpi-card">
            <span class="stats-kpi-label">Already HEVC / AV1</span>
            <span class="stats-kpi-val" style="color:var(--ok);">${fmtBytes(modernBytes)}</span>
            <span class="stats-kpi-sub">${modernItems.length} file(s) · ${totalBytes > 0 ? Math.round((modernBytes / totalBytes) * 100) : 0}% of size</span>
          </div>
          <div class="stats-kpi-card">
            <span class="stats-kpi-label">Weighted Avg Bitrate</span>
            <span class="stats-kpi-val">${avgBrMbps > 0 ? `${avgBrMbps} Mbps` : "—"}</span>
            <span class="stats-kpi-sub">${peakBrMbps > 0 ? `Peak ${peakBrMbps} Mbps · ` : ""}${probedJobs.length}/${totalFiles} probed</span>
          </div>
        </div>

        <div class="stats-chart-grid">
          <section class="stats-chart-card">
            <div class="inline-row" style="justify-content:space-between;">
              <strong>Encoding Format Distribution</strong>
              <span class="muted" style="font-size:11px;">By total size · Click to filter</span>
            </div>
            <div class="stats-bar-list">
              ${codecBuckets.map((b) => {
                const wPct = Math.max(2, Math.round((b.bytes / maxCodecBytes) * 100));
                const sharePct = totalBytes > 0 ? ((b.bytes / totalBytes) * 100).toFixed(1) : "0.0";
                const fillCls = b.isModern ? "is-ok" : b.pending ? "is-warn" : "";
                return `
                  <div class="stats-bar-row ${!b.pending ? "is-clickable" : ""}" ${!b.pending ? `data-st-codec="${escapeHtml(b.label)}"` : ""}>
                    <div class="stats-bar-head">
                      <span><strong>${escapeHtml(b.label)}</strong> <span class="muted">(${b.count} file${b.count === 1 ? "" : "s"})</span></span>
                      <span class="tabular-nums"><strong>${fmtBytes(b.bytes)}</strong> <span class="muted">(${sharePct}%)</span></span>
                    </div>
                    <div class="stats-bar-track"><div class="stats-bar-fill ${fillCls}" style="width:${wPct}%"></div></div>
                  </div>
                `;
              }).join("")}
            </div>
          </section>

          <section class="stats-chart-card">
            <div class="inline-row" style="justify-content:space-between;">
              <strong>File Size Distribution</strong>
              <span class="muted" style="font-size:11px;">Count &amp; storage per bucket</span>
            </div>
            <div class="stats-bar-list">
              ${sizeBuckets.map((b) => {
                const wPct = b.bytes > 0 ? Math.max(2, Math.round((b.bytes / maxSizeBytes) * 100)) : 0;
                const sharePct = totalBytes > 0 ? ((b.bytes / totalBytes) * 100).toFixed(1) : "0.0";
                return `
                  <div class="stats-bar-row">
                    <div class="stats-bar-head">
                      <span><strong>${escapeHtml(b.label)}</strong> <span class="muted">(${b.count} file${b.count === 1 ? "" : "s"})</span></span>
                      <span class="tabular-nums"><strong>${fmtBytes(b.bytes)}</strong> <span class="muted">(${sharePct}%)</span></span>
                    </div>
                    <div class="stats-bar-track"><div class="stats-bar-fill" style="width:${wPct}%"></div></div>
                  </div>
                `;
              }).join("")}
            </div>
          </section>

          <section class="stats-chart-card">
            <div class="inline-row" style="justify-content:space-between;">
              <strong>Resolution Tiers</strong>
              <span class="muted" style="font-size:11px;">Storage by height</span>
            </div>
            <div class="stats-bar-list">
              ${resBuckets.map((b) => {
                const wPct = Math.max(2, Math.round((b.bytes / maxResBytes) * 100));
                return `
                  <div class="stats-bar-row">
                    <div class="stats-bar-head">
                      <span><strong>${escapeHtml(b.label)}</strong> <span class="muted">(${b.count})</span></span>
                      <span class="tabular-nums">${fmtBytes(b.bytes)}</span>
                    </div>
                    <div class="stats-bar-track"><div class="stats-bar-fill" style="width:${wPct}%"></div></div>
                  </div>
                `;
              }).join("")}
            </div>
          </section>

          <section class="stats-chart-card">
            <div class="inline-row" style="justify-content:space-between;">
              <strong>Bitrate Distribution</strong>
              <span class="muted" style="font-size:11px;">Best targets for savings are &gt;10 Mbps</span>
            </div>
            <div class="stats-bar-list">
              ${brBuckets.map((b) => {
                const wPct = Math.max(2, Math.round((b.bytes / maxBrBytes) * 100));
                return `
                  <div class="stats-bar-row">
                    <div class="stats-bar-head">
                      <span><strong>${escapeHtml(b.label)}</strong> <span class="muted">(${b.count})</span></span>
                      <span class="tabular-nums">${fmtBytes(b.bytes)}</span>
                    </div>
                    <div class="stats-bar-track"><div class="stats-bar-fill" style="width:${wPct}%"></div></div>
                  </div>
                `;
              }).join("")}
            </div>
          </section>

          <section class="stats-chart-card">
            <div class="inline-row" style="justify-content:space-between;">
              <strong>Duration Distribution</strong>
              <span class="muted" style="font-size:11px;">Clip length &amp; storage</span>
            </div>
            <div class="stats-bar-list">
              ${durBuckets.length > 0 ? durBuckets.map((b) => {
                const wPct = Math.max(2, Math.round((b.bytes / maxDurBytes) * 100));
                const sharePct = totalBytes > 0 ? ((b.bytes / totalBytes) * 100).toFixed(1) : "0.0";
                return `
                  <div class="stats-bar-row">
                    <div class="stats-bar-head">
                      <span><strong>${escapeHtml(b.label)}</strong> <span class="muted">(${b.count})</span></span>
                      <span class="tabular-nums"><strong>${fmtBytes(b.bytes)}</strong> <span class="muted">(${sharePct}%)</span></span>
                    </div>
                    <div class="stats-bar-track"><div class="stats-bar-fill" style="width:${wPct}%"></div></div>
                  </div>
                `;
              }).join("") : `<div class="muted" style="font-size:12px;">No duration data available.</div>`}
            </div>
          </section>

          <section class="stats-chart-card">
            <div class="inline-row" style="justify-content:space-between;">
              <strong>Containers &amp; Technical Mix</strong>
              <span class="muted" style="font-size:11px;">Format &amp; stream traits</span>
            </div>
            <div class="stats-bar-list">
              ${extBuckets.map((b) => {
                const wPct = Math.max(2, Math.round((b.bytes / maxExtBytes) * 100));
                return `
                  <div class="stats-bar-row">
                    <div class="stats-bar-head">
                      <span><strong>.${escapeHtml(b.label)}</strong> <span class="muted">(${b.count})</span></span>
                      <span class="tabular-nums">${fmtBytes(b.bytes)}</span>
                    </div>
                    <div class="stats-bar-track"><div class="stats-bar-fill" style="width:${wPct}%"></div></div>
                  </div>
                `;
              }).join("")}
            </div>
            <div class="inline-row" style="gap:5px;flex-wrap:wrap;margin-top:auto;padding-top:4px;border-top:1px solid var(--border);">
              <span class="badge">10-bit: ${tenBitCount}</span>
              ${hdrCount > 0 ? `<span class="badge badge-active">HDR: ${hdrCount}</span>` : ""}
              ${highFpsCount > 0 ? `<span class="badge">50fps+: ${highFpsCount}</span>` : ""}
              ${vfrCount > 0 ? `<span class="badge badge-warn">VFR: ${vfrCount}</span>` : ""}
              ${topAudio.map(([ac, cnt]) => `<span class="badge">${escapeHtml(ac)}: ${cnt}</span>`).join("")}
            </div>
          </section>
        </div>

        <section class="stats-chart-card">
          <div class="inline-row" style="justify-content:space-between;flex-wrap:wrap;gap:8px;">
            <div class="inline-row" style="gap:8px;">
              <strong>Top ${topItems.length} ${statsTopMode === "bitrate" ? "Highest-Bitrate" : "Largest"} Files</strong>
              <div class="qp-metric-seg" role="group" aria-label="Top files ranking">
                <button type="button" class="qp-metric-btn ${statsTopMode === "largest" ? "active" : ""}" data-st-top-mode="largest">By Size</button>
                <button type="button" class="qp-metric-btn ${statsTopMode === "bitrate" ? "active" : ""}" data-st-top-mode="bitrate">By Bitrate</button>
              </div>
            </div>
            <span class="muted" style="font-size:11px;">Click a row to inspect in sidebar</span>
          </div>
          <div class="stats-bar-list">
            ${topItems.map((x, idx) => {
              const val = statsTopMode === "bitrate" ? (x.info.mbps || 0) : (x.job.input_bytes || 0);
              const wPct = Math.max(2, Math.round((val / maxTopVal) * 100));
              return `
                <div class="stats-bar-row is-clickable" data-st-job="${escapeHtml(x.job.id)}">
                  <div class="stats-bar-head">
                    <span class="truncate" style="min-width:0;flex:1;">#${idx + 1} <strong>${escapeHtml(jobFileName(x.job))}</strong> <span class="badge">${escapeHtml(x.info.codec)}</span> <span class="muted">${escapeHtml(x.info.res)}${x.info.mbps > 0 ? ` · ${x.info.mbps} Mbps` : ""}</span></span>
                    <span class="tabular-nums" style="flex-shrink:0;"><strong>${statsTopMode === "bitrate" ? `${x.info.mbps} Mbps` : fmtBytes(x.job.input_bytes)}</strong>${statsTopMode === "bitrate" ? ` <span class="muted">(${fmtBytes(x.job.input_bytes)})</span>` : ""}</span>
                  </div>
                  <div class="stats-bar-track"><div class="stats-bar-fill ${isModernCodec(x.info.codec) ? "is-ok" : ""}" style="width:${wPct}%"></div></div>
                </div>
              `;
            }).join("")}
          </div>
        </section>
      </div>
    `;

    const statsWrap = queryHtml(container, ".stats-graph-wrap");
    if (statsWrap) {
      statsWrap.addEventListener("mouseenter", () => { isChartInteracting = true; });
      statsWrap.addEventListener("mouseleave", () => {
        isChartInteracting = false;
        flushDeferredRender();
        flushDeferredStatsRedraw();
      });
    }

    queryHtml(container, "#st-clear-filters")?.addEventListener("click", () => {
      isChartInteracting = false;
      resetAllEncodeFilters();
      renderStatsGraphView(container, q, rawJobs, opts);
      renderActionBar();
    });
    queryHtml(container, "#st-back-list")?.addEventListener("click", () => {
      isChartInteracting = false;
      if (opts.mode === "explore") {
        exploreViewMode = "list";
        renderExploreView(q, rawJobs);
      } else {
        setActiveEncodeSubView(q, "list");
        renderWorkspace();
        renderActionBar();
      }
    });
    queryHtml(container, "#st-sel-nonmodern")?.addEventListener("click", async () => {
      isChartInteracting = false;
      if (activeMode(q) !== "encode") {
        await invoke("set_queue_tab_type", { queueId: q.id, tabType: "encode" });
      }
      resetAllEncodeFilters();
      encodeFilters.codec = "non_modern";
      setActiveEncodeSubView(q, "list");
      renderWorkspace();
      renderActionBar();
    });
    queryHtmlAll(container, "[data-st-top-mode]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const nextMode = btn.getAttribute("data-st-top-mode");
        if (nextMode === "largest" || nextMode === "bitrate") {
          statsTopMode = nextMode;
          renderStatsGraphView(container, q, rawJobs, opts);
        }
      });
    });
    queryHtmlAll(container, "[data-st-codec]").forEach((row) => {
      row.addEventListener("click", async () => {
        const codecName = row.getAttribute("data-st-codec");
        if (!codecName) return;
        isChartInteracting = false;
        if (activeMode(q) !== "encode") {
          await invoke("set_queue_tab_type", { queueId: q.id, tabType: "encode" });
        }
        resetAllEncodeFilters();
        encodeFilters.selectedCodecs.add(codecName);
        setActiveEncodeSubView(q, "list");
        renderWorkspace();
        renderActionBar();
      });
    });
    queryHtmlAll(container, "[data-st-job]").forEach((row) => {
      row.addEventListener("click", () => {
        selectedJobId = row.getAttribute("data-st-job");
        sidebarMode = "job";
        sidebarOpen = true;
        renderSidebar();
      });
    });
  }

  function renderEncodeLoadMoreBar(q: QueueTab, cache: PagedJobsCache | null, bgInfo?: { buf: BgTabBuffer; limitKey: string; shown: number } | null) {
    const existing = $("encode-load-more-bar");
    const shownCount = bgInfo ? bgInfo.shown : (cache ? cache.items.length : 0);
    const totalCount = bgInfo ? bgInfo.buf.totalCount : (cache ? cache.totalCount : 0);
    const totalBytes = bgInfo ? bgInfo.buf.totalBytes : (cache ? cache.totalBytes : 0);
    if ((!bgInfo && !cache) || shownCount >= totalCount) {
      if (existing) existing.remove();
      if (encodeLoadMoreObserver) {
        encodeLoadMoreObserver.disconnect();
        encodeLoadMoreObserver = null;
      }
      return;
    }
    const rowsEl = $("queue-rows");
    if (!rowsEl || !rowsEl.parentElement) return;
    let bar = existing;
    if (!bar) {
      bar = document.createElement("div");
      bar.id = "encode-load-more-bar";
      bar.className = "inline-row";
      bar.style.cssText = "justify-content:space-between;padding:8px 12px;margin-top:8px;border-radius:9px;background:var(--surface);border:1px solid var(--border);font-size:12px;";
      rowsEl.parentElement.appendChild(bar);
    }
    const remaining = Math.max(0, totalCount - shownCount);
    const step = Math.min(200, remaining);
    const isLoading = Boolean(cache?.loading);
    const bgMetaText = bgInfo
      ? (bgInfo.buf.jobsDone
          ? `All ${bgInfo.buf.jobs.length.toLocaleString()} cached in memory`
          : `Loading in background: ${bgInfo.buf.jobs.length.toLocaleString()} / ${bgInfo.buf.totalCount.toLocaleString()}`)
      : "from SQLite cache";
    bar.innerHTML = `
      <span class="muted tabular-nums">Showing <strong>${shownCount.toLocaleString()}</strong> of <strong>${totalCount.toLocaleString()}</strong> videos (${fmtBytes(totalBytes)}) · <span id="encode-bg-meta">${bgMetaText}</span></span>
      <button type="button" id="btn-encode-load-more" class="btn btn-sm btn-secondary" ${isLoading ? "disabled" : ""}>${isLoading ? "Loading…" : `Show +${step} more`}</button>
    `;
    const loadNext = async () => {
      if (bgInfo) {
        const { buf, limitKey } = bgInfo;
        if (shownCount >= buf.totalCount) return;
        if (shownCount < buf.jobs.length) {
          bumpDisplayLimit(limitKey, 200, 200, buf.totalCount);
          encodeRowsCache = null;
          const aq = activeQueue();
          if (aq && aq.id === q.id && activeMode(aq) === "encode" && activeEncodeSubView(aq) === "list") {
            renderQueueList(aq, activeQueueJobs());
          }
          return;
        }
        if (buf.jobsDone) return;
        const btnEl = queryHtml(bar, "#btn-encode-load-more") as HTMLButtonElement | null;
        if (btnEl) { btnEl.disabled = true; btnEl.textContent = "Loading…"; }
        try {
          const page = await invoke<TabJobsPage>("get_tab_jobs_page", {
            queueId: q.id,
            sortBy: "position",
            sortDesc: false,
            search: null,
            offset: buf.jobs.length,
            limit: 200,
          });
          for (const it of page.items) {
            if (!buf.jobsById.has(it.id)) {
              buf.jobs.push(it);
              buf.jobsById.set(it.id, it);
              buf.largestSorted = null;
            }
          }
          buf.totalCount = page.total_count;
          buf.totalBytes = page.total_bytes;
          if (page.items.length === 0 || buf.jobs.length >= page.total_count) {
            buf.jobsDone = true;
          }
          bumpDisplayLimit(limitKey, 200, 200, buf.totalCount);
          encodeRowsCache = null;
          updateBgLoadingIndicator();
        } catch (err) {
          showToast(String(err), "warn");
        } finally {
          const aq = activeQueue();
          if (aq && aq.id === q.id && activeMode(aq) === "encode" && activeEncodeSubView(aq) === "list") {
            renderQueueList(aq, activeQueueJobs());
          }
        }
        return;
      }
      if (!cache || cache.loading || cache.exhausted || cache.items.length >= cache.totalCount) return;
      cache.loading = true;
      renderEncodeLoadMoreBar(q, cache);
      try {
        const page = await invoke<TabJobsPage>("get_tab_jobs_page", {
          queueId: q.id,
          sortBy: "position",
          sortDesc: false,
          search: null,
          offset: cache.items.length,
          limit: 200,
        });
        const seen = new Set(cache.items.map((j) => j.id));
        for (const it of page.items) {
          if (!seen.has(it.id)) {
            cache.items.push(it);
            seen.add(it.id);
          }
        }
        cache.totalCount = page.total_count;
        cache.totalBytes = page.total_bytes;
        if (page.items.length === 0 || cache.items.length >= page.total_count) {
          cache.exhausted = true;
        }
        encodeRowsCache = null;
      } catch (err) {
        showToast(String(err), "warn");
      } finally {
        cache.loading = false;
        const aq = activeQueue();
        if (aq && aq.id === q.id && activeMode(aq) === "encode" && activeEncodeSubView(aq) === "list") {
          renderQueueList(aq, activeQueueJobs());
        }
      }
    };
    queryHtml(bar, "#btn-encode-load-more")?.addEventListener("click", () => { void loadNext(); });
    attachLoadMoreObserver(bar, () => { void loadNext(); }, true);
  }

  function hasActiveEncodeFilterOrSort(): boolean {
    return Boolean(
      encodeSort.col
      || encodeFilters.search.trim()
      || encodeFilters.textRules.length > 0
      || encodeFilters.codec !== "all"
      || encodeFilters.selectedCodecs.size > 0
      || encodeFilters.resHeight > 0
      || encodeFilters.durSecs > 0
      || encodeFilters.minMb > 0
      || encodeFilters.minMbps > 0
      || encodeFilters.target !== "all"
      || encodeFilters.status !== "all"
    );
  }

  function makeEncodePlaceholderRow(idx: number): EncodeQueueRow {
    return {
      id: `__placeholder_${idx}`,
      placeholder: true,
      slotIndex: idx,
      name: `#${(idx + 1).toLocaleString()}`,
      sourcePath: "",
      relativePath: "Loading from cache…",
      posterUrl: "",
      metricPercent: 0,
      metricLabel: "",
      shared: "",
      codec: "",
      modernCodec: false,
      iconKind: "waiting",
      resolution: "",
      duration: "",
      size: "",
      bitrate: "",
      recipe: "",
      visible: true,
      checked: false,
      selectable: false,
      selected: false,
      expanded: false,
      progress: null,
      status: "",
      statusClass: "",
      selectionBadge: false,
      actions: [],
      overflowActions: [],
      error: null,
      details: null,
    };
  }

  function renderEncodeVirtualWindow(q: QueueTab, buf: BgTabBuffer, force = false): void {
    const rowsEl = $("queue-rows");
    if (!rowsEl) return;
    bindWorkspaceScrollTracker();
    const total = buf.totalCount;
    const viewportH = rowsEl.clientHeight || document.querySelector<HTMLElement>(".ws-main")?.clientHeight || 720;
    const isGallery = encodeViewMode === "gallery";
    let start = 0;
    let end = 0;
    let rawTotalPx = 0;
    let virtualTotalPx = 0;
    let virtualTopPx = 0;
    let virtualBottomPx = 0;
    let galleryCols = 0;

    if (isGallery) {
      const gap = 12;
      const gridW = Math.max(236, (rowsEl.clientWidth || 960) - 24);
      galleryCols = Math.max(1, Math.floor((gridW + gap) / (236 + gap)));
      const cardW = (gridW - (galleryCols - 1) * gap) / galleryCols;
      const measuredCard = rowsEl.querySelector<HTMLElement>(".tc-gallery-card:not(.tc-gallery-skeleton)");
      const cardH = measuredCard && measuredCard.offsetHeight > 120
        ? measuredCard.offsetHeight
        : Math.round((cardW * 9) / 16) + 102;
      const rowH = cardH + gap;
      const headerH = 38;
      const totalGridRows = Math.ceil(total / galleryCols);
      rawTotalPx = totalGridRows * rowH + headerH;
      virtualTotalPx = Math.min(ENCODE_VIRTUAL_MAX_H, rawTotalPx);
      const maxScrollTop = Math.max(0, virtualTotalPx - viewportH);
      const rawScrollTop = Math.max(0, Math.min(maxScrollTop, rowsEl.scrollTop || 0));
      const rawMaxScroll = Math.max(1, rawTotalPx - viewportH);
      const virtualScrollTop = rawTotalPx > ENCODE_VIRTUAL_MAX_H && maxScrollTop > 0
        ? (rawScrollTop / maxScrollTop) * rawMaxScroll
        : rawScrollTop;
      const firstRow = Math.floor(Math.max(0, virtualScrollTop - headerH) / rowH);
      const visibleRows = Math.ceil(viewportH / rowH) + 2;
      const overscanRows = 3;
      const maxStartRow = Math.max(0, totalGridRows - visibleRows - overscanRows);
      const startRow = Math.max(0, Math.min(maxStartRow, firstRow - overscanRows));
      const endRow = Math.min(totalGridRows, startRow + visibleRows + overscanRows * 2);
      start = startRow * galleryCols;
      end = Math.min(total, endRow * galleryCols);
      const windowPx = Math.max(0, (endRow - startRow) * rowH);
      virtualTopPx = rawTotalPx > ENCODE_VIRTUAL_MAX_H
        ? Math.max(0, Math.round(rawScrollTop - (virtualScrollTop - startRow * rowH)))
        : startRow * rowH;
      virtualBottomPx = Math.max(0, virtualTotalPx - headerH - virtualTopPx - windowPx);
    } else {
      const bodyViewportH = Math.max(120, viewportH - ENCODE_VIRTUAL_HEADER_H);
      rawTotalPx = total * ENCODE_VIRTUAL_ROW_H + ENCODE_VIRTUAL_HEADER_H;
      virtualTotalPx = Math.min(ENCODE_VIRTUAL_MAX_H, rawTotalPx);
      const maxScrollTop = Math.max(0, virtualTotalPx - viewportH);
      const rawScrollTop = Math.max(0, Math.min(maxScrollTop, rowsEl.scrollTop || 0));
      const rawMaxScroll = Math.max(1, rawTotalPx - viewportH);
      const virtualScrollTop = rawTotalPx > ENCODE_VIRTUAL_MAX_H && maxScrollTop > 0
        ? (rawScrollTop / maxScrollTop) * rawMaxScroll
        : rawScrollTop;
      const firstVisible = Math.floor(virtualScrollTop / ENCODE_VIRTUAL_ROW_H);
      const visibleCount = Math.ceil(bodyViewportH / ENCODE_VIRTUAL_ROW_H) + 2;
      const maxStart = Math.max(0, total - visibleCount - ENCODE_VIRTUAL_OVERSCAN);
      const chunkedFirst = Math.floor(firstVisible / ENCODE_VIRTUAL_CHUNK) * ENCODE_VIRTUAL_CHUNK;
      start = Math.max(0, Math.min(maxStart, chunkedFirst - ENCODE_VIRTUAL_OVERSCAN));
      end = Math.min(total, start + visibleCount + ENCODE_VIRTUAL_OVERSCAN * 2);
      const windowPx = (end - start) * ENCODE_VIRTUAL_ROW_H;
      virtualTopPx = rawTotalPx > ENCODE_VIRTUAL_MAX_H
        ? Math.max(0, Math.round(rawScrollTop - (virtualScrollTop - start * ENCODE_VIRTUAL_ROW_H)))
        : start * ENCODE_VIRTUAL_ROW_H;
      virtualBottomPx = Math.max(0, virtualTotalPx - ENCODE_VIRTUAL_HEADER_H - virtualTopPx - windowPx);
    }
    if (!force && lastEncodeVirtualRange && lastEncodeVirtualRange.queueId === q.id && lastEncodeVirtualRange.mode === encodeViewMode && lastEncodeVirtualRange.cols === galleryCols && lastEncodeVirtualRange.start === start && lastEncodeVirtualRange.end === end && lastEncodeVirtualRange.total === total && (rawTotalPx <= ENCODE_VIRTUAL_MAX_H || Math.abs(lastEncodeVirtualRange.topPx - virtualTopPx) < 4)) {
      return;
    }
    lastEncodeVirtualRange = { queueId: q.id, start, end, total, topPx: virtualTopPx, mode: encodeViewMode, cols: galleryCols };

    const loadedSlice: JobRecord[] = [];
    let hasMissing = false;
    for (let i = start; i < end; i++) {
      const job = buf.jobsSlots[i];
      if (job) loadedSlice.push(job);
      else hasMissing = true;
    }
    const visibleIds = new Set(loadedSlice.map((j) => j.id));
    const builtRows = buildEncodeQueueRows(q, loadedSlice, loadedSlice, visibleIds, false);
    const builtById = new Map<string, EncodeQueueRow>(builtRows.map((r) => [r.id, r]));
    const windowRows: EncodeQueueRow[] = [];
    for (let i = start; i < end; i++) {
      const job = buf.jobsSlots[i];
      if (job) {
        const r = builtById.get(job.id);
        if (r) windowRows.push(r);
      } else {
        windowRows.push(makeEncodePlaceholderRow(i));
      }
    }
    renderEncodeRowsSurfaceVirtual(q, loadedSlice, windowRows, virtualTotalPx, virtualTopPx, virtualBottomPx, galleryCols);
    if (hasMissing) {
      void ensureJobsWindowLoaded(buf, start, end);
    }
  }

  function updateActiveVirtualWindow(force = false): void {
    const q = activeQueue();
    if (!q || q.id !== snapshot?.active_queue_id) return;
    const buf = bgBuffersByQueue.get(q.id);
    if (!buf || buf.totalCount === 0) return;
    const mode = activeMode(q);
    if (mode === "encode" && activeEncodeSubView(q) === "list" && !hasActiveEncodeFilterOrSort()) {
      renderEncodeVirtualWindow(q, buf, force);
    } else if (mode === "organize" && organizeSideTab === "largest") {
      renderOrgLargestVirtualWindow(q, buf, force);
    }
  }

  function renderQueueList(q, allJobs) {
    persistActiveTabFiltersIfChanged(q);
    const summary = q ? snapshot?.tab_job_summaries?.[q.id] : null;
    const isPaged = Boolean(q && q.id === snapshot?.active_queue_id && (snapshot?.jobs_paged || (summary && summary.total_count > 500)));
    let bgBuf = isPaged && q ? (bgBuffersByQueue.get(q.id) ?? null) : null;
    if (isPaged && q && !bgBuf && summary && summary.total_count > 0) {
      const jobsCopy = allJobs.slice();
      const jobsSlots = new Array<JobRecord | undefined>(summary.total_count);
      for (let i = 0; i < jobsCopy.length && i < summary.total_count; i++) {
        jobsSlots[i] = jobsCopy[i];
      }
      bgBuf = {
        queueId: q.id,
        totalCount: summary.total_count,
        totalBytes: summary.total_bytes,
        jobs: jobsCopy,
        jobsSlots,
        jobsLoadedCount: Math.min(jobsCopy.length, summary.total_count),
        jobsInFlightOffsets: new Set<number>(),
        jobsById: new Map<string, JobRecord>(jobsCopy.map((j) => [j.id, j])),
        largestSorted: null,
        largestSlots: new Array<JobRecord | undefined>(summary.total_count),
        largestLoadedCount: 0,
        largestInFlightOffsets: new Set<number>(),
        dedupeGroups: [],
        dedupeById: new Set<string>(),
        totalDedupeGroups: 0,
        dedupeRecommendedCount: 0,
        dedupeRecommendedBytes: 0,
        jobsDone: jobsCopy.length >= summary.total_count,
        dedupeDone: true,
        running: false,
        cancelled: false,
      };
      bgBuffersByQueue.set(q.id, bgBuf);
    }
    const useVirtualEncode = Boolean(isPaged && q && bgBuf && bgBuf.totalCount > 0 && !hasActiveEncodeFilterOrSort());

    if (useVirtualEncode && bgBuf) {
      const loadedJobs = getLoadedJobsFromBuffer(bgBuf);
      const searchMatcher = compileEncodeSearchMatcher();
      const checkedJobs = loadedJobs.filter((j) => checkedJobIds.has(j.id) && isEncodeSelectableJob(j));
      const checkedBytes = checkedJobs.reduce((a, b) => a + (b.input_bytes || 0), 0);
      const filterLbl = $("lbl-queue-filter-bar");
      if (filterLbl) filterLbl.classList.add("hidden");
      if ($("lbl-encode-sel-pill")) {
        $("lbl-encode-sel-pill").textContent = `${checkedJobs.length} selected (${fmtBytes(checkedBytes)})`;
        $("lbl-encode-sel-pill").classList.toggle("hidden", checkedJobs.length === 0);
      }
      if ($("btn-desel-all")) {
        $("btn-desel-all").classList.toggle("hidden", checkedJobs.length === 0);
      }
      syncEncodeFilterControls(searchMatcher);
      renderFilterRulesDrawer(loadedJobs, loadedJobs);

      const alreadyHevc = loadedJobs.filter((j) => !isQueuedJob(j) && j.status === "listed" && isModernCodec(jobVideoInfo(j).codec));
      const skipBtn = $("btn-triage-skip-hevc");
      skipBtn.classList.toggle("hidden", alreadyHevc.length === 0);
      if (alreadyHevc.length > 0) skipBtn.textContent = `Remove ${alreadyHevc.length} HEVC/AV1`;

      const hasRetryable = loadedJobs.some((j) => ["failed", "canceled", "interrupted", "needs_attention"].includes(j.status) && j.status_reason !== "Not selected");
      const hasFinished = loadedJobs.some((j) => ["completed", "below_savings_target", "canceled"].includes(j.status));
      $("btn-retry-failed").classList.toggle("hidden", !hasRetryable);
      $("btn-clear-completed").classList.toggle("hidden", !hasFinished);

      renderEncodeLoadMoreBar(q, null, null);
      renderEncodeVirtualWindow(q, bgBuf, true);
      return;
    }

    lastEncodeVirtualRange = null;
    let encodeCache: PagedJobsCache | null = null;
    let encodeBgInfo: { buf: BgTabBuffer; limitKey: string; shown: number } | null = null;
    if (isPaged && q) {
      if (bgBuf && bgBuf.jobsLoadedCount > 0) {
        allJobs = getLoadedJobsFromBuffer(bgBuf);
      } else {
        const key = `encode:${q.id}`;
        encodeCache = pagedJobsByKey.get(key) || null;
        if (!encodeCache) {
          const summary = snapshot?.tab_job_summaries?.[q.id];
          encodeCache = {
            queueId: q.id,
            sortBy: "position",
            sortDesc: false,
            search: "",
            items: [...allJobs],
            totalCount: summary ? summary.total_count : allJobs.length,
            totalBytes: summary ? summary.total_bytes : allJobs.reduce((a, b) => a + (b.input_bytes || 0), 0),
            loading: false,
            exhausted: summary ? allJobs.length >= summary.total_count : true,
          };
          pagedJobsByKey.set(key, encodeCache);
        }
        allJobs = encodeCache.items;
      }
    }
    const searchMatcher = compileEncodeSearchMatcher();
    const useCompactList = allJobs.length >= 2500;
    const matchingJobs = allJobs.filter((job) => encodeFilterColumnMatch(job, searchMatcher));
    const jobs = useCompactList ? matchingJobs : sortEncodeJobs(matchingJobs);

    const visibleBytes = jobs.reduce((a, b) => a + (b.input_bytes || 0), 0);
    const checkedJobs = allJobs.filter((j) => checkedJobIds.has(j.id) && isEncodeSelectableJob(j));
    const checkedBytes = checkedJobs.reduce((a, b) => a + (b.input_bytes || 0), 0);
    const filterLbl = $("lbl-queue-filter-bar");
    if (filterLbl) {
      const isFiltered = jobs.length !== allJobs.length;
      filterLbl.classList.toggle("hidden", !isFiltered);
      if (isFiltered) {
        filterLbl.textContent = `${jobs.length} of ${allJobs.length} matching (${fmtBytes(visibleBytes)})`;
      }
    }
    if ($("lbl-encode-sel-pill")) {
      $("lbl-encode-sel-pill").textContent = `${checkedJobs.length} selected (${fmtBytes(checkedBytes)})`;
      $("lbl-encode-sel-pill").classList.toggle("hidden", checkedJobs.length === 0);
    }
    if ($("btn-desel-all")) {
      $("btn-desel-all").classList.toggle("hidden", checkedJobs.length === 0);
    }
    syncEncodeFilterControls(searchMatcher);
    renderFilterRulesDrawer(allJobs, jobs);

    const alreadyHevc = allJobs.filter((j) => !isQueuedJob(j) && j.status === "listed" && isModernCodec(jobVideoInfo(j).codec));
    const skipBtn = $("btn-triage-skip-hevc");
    skipBtn.classList.toggle("hidden", alreadyHevc.length === 0);
    if (alreadyHevc.length > 0) skipBtn.textContent = `Remove ${alreadyHevc.length} HEVC/AV1`;

    const hasRetryable = allJobs.some((j) => ["failed", "canceled", "interrupted", "needs_attention"].includes(j.status) && j.status_reason !== "Not selected");
    const hasFinished = allJobs.some((j) => ["completed", "below_savings_target", "canceled"].includes(j.status));
    $("btn-retry-failed").classList.toggle("hidden", !hasRetryable);
    $("btn-clear-completed").classList.toggle("hidden", !hasFinished);

    // Large queues use a keyed, compact full-DOM table. The row nodes survive
    // filtering and progress ticks; only their visibility or changed cells move.
    if (useCompactList) {
      renderCompactEncodeList(q, allJobs, jobs);
      renderEncodeLoadMoreBar(q, encodeCache, encodeBgInfo);
      return;
    }

    renderEncodeRowsSurface(q, allJobs, jobs, false);
    renderEncodeLoadMoreBar(q, encodeCache, encodeBgInfo);
  }

  function renderCompactEncodeList(q, allJobs, visibleJobs) {
    renderEncodeRowsSurface(q, allJobs, visibleJobs, true);
  }

  function findActiveJobProgress(jobId: string): JobProgressEvent | null {
    const fromList = snapshot?.active_progresses?.find((p) => p.job_id === jobId);
    if (fromList) return fromList;
    return snapshot?.active_progress?.job_id === jobId ? snapshot.active_progress : null;
  }

  function buildEncodeQueueRows(q: QueueTab, allJobs: JobRecord[], orderedJobs: JobRecord[], visibleIds: Set<string>, compact: boolean): EncodeQueueRow[] {
    let maxBytes = 1;
    let maxBr = 1;
    let maxDur = 1;
    const variantsBySource = new Map<string, JobRecord[]>();
    const globalQueueOrder = allJobs
      .filter(isQueuedJob)
      .slice()
      .sort((a, b) => (a.position || 0) - (b.position || 0) || (a.created_at || 0) - (b.created_at || 0) || a.id.localeCompare(b.id));
    const runOrderByJobId = new Map(globalQueueOrder.map((candidate, index) => [candidate.id, index + 1] as const));
    for (const j of allJobs) {
      maxBytes = Math.max(maxBytes, j.input_bytes || 0);
      const vi = jobVideoInfo(j);
      maxBr = Math.max(maxBr, vi.br || 0);
      maxDur = Math.max(maxDur, vi.dur || 0);
      if (j.source_path && isQueuedJob(j)) {
        const variants = variantsBySource.get(j.source_path) || [];
        variants.push(j);
        variantsBySource.set(j.source_path, variants);
      }
    }
    for (const variants of variantsBySource.values()) {
      variants.sort((a, b) => (a.position || 0) - (b.position || 0) || (a.created_at || 0) - (b.created_at || 0) || a.id.localeCompare(b.id));
    }
    return orderedJobs.map((job) => {
      const videoVariants = variantsBySource.get(job.source_path) || [];
      const variantIndex = videoVariants.findIndex((candidate) => candidate.id === job.id);
      const variantPrefix = videoVariants.length > 1 && variantIndex >= 0
        ? `#${runOrderByJobId.get(job.id) ?? "—"} · Variant ${variantIndex + 1}/${videoVariants.length} · `
        : "";
      const info = jobVideoInfo(job);
      const metric = computeMetricBar(job.input_bytes || 0, info.br || 0, info.mbps || 0, info.dur || 0, maxBytes, maxBr, maxDur);
      const progressEvent = findActiveJobProgress(job.id);
      const durationSecs = progressEvent?.duration_secs || 1;
      const percent = progressEvent ? Math.min(100, Math.max(0, (progressEvent.out_time_secs / durationSecs) * 100)) : 0;
      const ratio = progressEvent?.est_final_ratio && progressEvent.est_final_ratio > 0 ? progressEvent.est_final_ratio : null;
      const savedPct = ratio ? Math.round((1 - 1 / ratio) * 100) : 0;
      const progressParts = progressEvent ? [`${percent.toFixed(1)}%`] : [];
      if (progressEvent?.speed) progressParts.push(`${progressEvent.speed.toFixed(2)}x`);
      if (progressEvent) progressParts.push(progressEvent.bytes_written > 0 ? fmtBytes(progressEvent.bytes_written) : "0 B");
      if (ratio) progressParts.push(`${ratio.toFixed(2)}:1 (${savedPct >= 0 ? `-${savedPct}%` : `+${Math.abs(savedPct)}%`})`);
      if (progressEvent) progressParts.push(`ETA ${progressEvent.eta_secs ? fmtDuration(progressEvent.eta_secs) : "—"}`);

      const knownOut = knownJobOutputBytes(job);
      const isChecked = checkedJobIds.has(job.id);
      const isSelectable = isEncodeSelectableJob(job);
      const isSelectedStatus = job.status === "listed" || (job.status === "canceled" && job.status_reason === "Not selected");
      let status = `${variantPrefix}${statusLabel(job.status)}`;
      let statusClass = "";
      if (progressEvent) status = `${variantPrefix}Encoding`;
      else if (job.status === "completed" && knownOut > 0) {
        const timeStr = fmtEncodeTime(job);
        status = `${variantPrefix}Done ${fmtRatio(job.input_bytes, knownOut)} · ${fmtBytes(knownOut)}${timeStr ? ` · ${timeStr}` : ""}`;
        statusClass = "ok";
      } else if (["verifying", "publishing", "ready", "queued"].includes(job.status)) {
        statusClass = "active";
        if (["ready", "queued"].includes(job.status)) status = compact ? "In Queue" : "In Queue";
      } else if (info.isPendingStats) status = "Computing stats…";
      else if (isSelectedStatus) {
        status = isChecked ? "Selected" : "Ready";
        statusClass = isChecked ? "active" : "";
      } else if (knownOut > 0) status = `${status} · ${fmtRatio(job.input_bytes, knownOut)} · ${fmtBytes(knownOut)}`;
      else {
        const cls = statusBadgeClass(job.status);
        statusClass = cls.includes("ok") ? "ok" : cls.includes("warn") ? "warn" : cls.includes("err") ? "err" : cls.includes("active") ? "active" : "";
      }

      const actions: EncodeQueueRow['actions'] = [];
      const overflowActions: EncodeQueueRow['overflowActions'] = [];
      const canOpenDelta = !String(job.source_path || "").startsWith("mock://") && (
        job.status === "encoding" ||
        (job.status === "completed" && job.cleanup_outcome !== "trashed" && Boolean(job.destination_path) && job.destination_path !== job.source_path) ||
        Boolean(job.staged_path)
      );
      if (job.status === "encoding" || (job.status === "completed" && canOpenDelta) || (["canceled", "interrupted", "failed"].includes(job.status) && canOpenDelta)) {
        actions.push({ id: "live", label: "Delta", title: "Open Delta Window (Original, Encoded & Delta)", className: "btn btn-sm btn-secondary" });
      }
      if (job.status === "completed") {
        actions.push({ id: "show", label: "Show", title: "Open output in Finder", className: "btn btn-sm btn-secondary" });
        const canReplaceOrig = job.cleanup_outcome !== "trashed" && Boolean(job.destination_path) && job.destination_path !== job.source_path;
        if (canReplaceOrig) {
          const largerThanOrig = isJobOutputLargerThanOriginal(job);
          actions.push({
            id: "replace-orig",
            label: "Replace",
            title: largerThanOrig
              ? "Output is larger than the original file — click to confirm replacing original (moves original to Trash)"
              : "Replace original file with this output (moves original to Trash)",
            className: largerThanOrig ? "btn btn-sm btn-replace-warn" : "btn btn-sm btn-replace-active",
          });
        } else {
          const isReplacedOrig = job.output_mode === "replace_original" || job.destination_path === job.source_path;
          actions.push({ id: "replace-orig", label: "Replaced", title: isReplacedOrig ? "Original file has already been replaced" : "Original file already moved to Trash", className: "btn btn-sm btn-replace-done", disabled: true });
        }
      }
      if (["failed", "interrupted", "needs_attention"].includes(job.status) || (job.status === "canceled" && job.status_reason !== "Not selected")) {
        if (isPublishRecoverableJob(job)) actions.push({ id: "resolve", label: "Resolve…", title: "Resolve staged output", className: "btn btn-sm btn-secondary" });
        else actions.push({ id: "retry", label: "Retry", title: "Retry", className: "btn btn-sm btn-secondary" });
      }
      if (job.status !== "listed") {
        overflowActions.push({ id: "requeue", label: "Add to Queue with current setup", title: "Add another queue job for this file using current Queue Setup", className: "btn btn-sm btn-secondary" });
      }
      if (job.source_path && !job.source_path.startsWith("mock://")) {
        actions.push({ id: "reveal-source", label: "Open in Finder", title: "Open in Finder", className: "btn btn-ghost btn-sm row-finder-btn" });
        if (!["encoding", "verifying", "publishing"].includes(job.status)) {
          overflowActions.push({ id: "reload-probe", label: "Reload ffprobe data", title: "Clear cached probe metadata and re-run ffprobe for this file", className: "btn btn-sm btn-secondary" });
        }
      }
      if (!["probing", "encoding", "verifying", "publishing"].includes(job.status)) {
        actions.push({ id: "remove", label: "×", title: "Remove from file list (keeps file on disk)", className: "btn btn-ghost btn-sm row-remove-x" });
      }

      const error: EncodeQueueRow['error'] = null;

      let details: EncodeQueueRow['details'] = null;
      if (expandedJobIds.has(job.id)) {
        const format = job.probe?.format;
        const summary = format
          ? `Container: ${format.format_long_name || format.format_name || "—"} · Size: ${fmtBytes(job.input_bytes)} · Duration: ${fmtDuration(format.duration_secs)} · Bitrate: ${format.bit_rate ? Math.round(format.bit_rate / 1000) + " kbps" : "—"}`
          : "No ffprobe stream details cached yet.";
        const tracks = (job.probe?.streams || []).map((stream) => {
          let specs: string;
          if (stream.codec_type === "video") {
            const parts = [
              `${stream.width || "?"}×${stream.height || "?"}`,
              `${stream.r_frame_rate || stream.avg_frame_rate || "—"} fps`,
              stream.pix_fmt || "—",
            ];
            if (stream.field_order && stream.field_order !== "progressive" && stream.field_order !== "unknown") {
              parts.push(`field_order=${stream.field_order}`);
            }
            if (stream.color_transfer && stream.color_transfer !== "unknown") {
              parts.push(`trc=${stream.color_transfer}`);
            }
            if (stream.color_primaries && stream.color_primaries !== "unknown") {
              parts.push(`primaries=${stream.color_primaries}`);
            }
            specs = parts.join(" · ");
          } else if (stream.codec_type === "audio") {
            specs = `${stream.channel_layout || (stream.channels ? stream.channels + " ch" : "—")} · ${stream.sample_rate ? stream.sample_rate + " Hz" : "—"}`;
          } else {
            specs = stream.title || "—";
          }
          return {
            index: String(stream.index), type: stream.codec_type, codec: stream.codec_name,
            language: stream.language || "—",
            specs,
          };
        });
        details = { summary, tracks };
      }

      return {
        id: job.id, name: jobFileName(job), sourcePath: job.source_path,
        relativePath: job.source_rel_path || job.source_path,
        posterUrl: jobPosterUrl(job.id), posterError: posterErrorByJob.get(job.id) ?? null, metricPercent: metric.percent, metricLabel: metric.label,
        shared: sharedQueueName(job) || "",
        codec: info.codec, modernCodec: isModernCodec(info.codec), resolution: info.res,
        iconKind: ["encoding", "verifying", "publishing"].includes(job.status) ? "running" : job.status === "completed" ? "done" : ["failed", "needs_attention"].includes(job.status) ? "failed" : ["interrupted", "canceled"].includes(job.status) ? "paused" : "waiting",
        duration: info.dur > 0 ? fmtDuration(info.dur) : "—", size: fmtBytes(job.input_bytes),
        bitrate: info.mbps > 0 ? `${info.mbps} Mbps` : "—",
        recipe: (() => { const rec = job.recipe || q?.recipe; if (!rec) return "—"; return rec.family === "remux" ? `Remux · ${(rec.container || "mp4").toUpperCase()}` : `${(rec.codec || "hevc").toUpperCase()} CRF ${rec.crf ?? 24}${rec.max_height ? ` · ≤${rec.max_height}p` : ""} · ${(rec.container || "mp4").toUpperCase()}`; })(),
        checked: isChecked, selectable: isSelectable, selected: job.id === selectedJobId,
        expanded: expandedJobIds.has(job.id), visible: visibleIds.has(job.id),
        progress: progressEvent ? { percent, summary: progressParts.join(" · ") } : null,
        status, statusClass, selectionBadge: isSelectedStatus && !info.isPendingStats, actions, overflowActions, error, details,
      };
    });
  }

  function renderEncodeRowsSurface(q: QueueTab, allJobs: JobRecord[], visibleJobs: JobRecord[], compact: boolean): void {
    const rowsEl = $("queue-rows");
    if (!rowsEl) return;
    const visibleIds = new Set(visibleJobs.map((job) => job.id));
    renderedEncodeAllJobs = allJobs;
    renderedEncodeJobs = visibleJobs;

    const selectableVisible = visibleJobs.filter(isEncodeSelectableJob);
    const checkedVisible = selectableVisible.filter((job) => checkedJobIds.has(job.id)).length;
    const activeFilters = {
      file: Boolean(encodeFilters.search.trim()) || encodeFilters.textRules.length > 0, codec: encodeFilters.codec !== "all" || encodeFilters.selectedCodecs.size > 0,
      res: encodeFilters.resHeight > 0, duration: encodeFilters.durSecs > 0,
      size: encodeFilters.minMb > 0, bitrate: encodeFilters.minMbps > 0,
      target: encodeFilters.target !== "all", status: encodeFilters.status !== "all",
    };

    const sortKey = `${encodeSort.col || ""}:${encodeSort.dir}:${allJobs.length}:${encodeViewMode}:${showEncodePreviewCol}:${metricBarMode}:${posterRev}`;
    const cacheMatches = encodeRowsCache?.snapshotJobs === snapshot?.jobs && encodeRowsCache.queueId === q.id && encodeRowsCache.compact === compact && encodeRowsCache.sortKey === sortKey;
    let rows: EncodeQueueRow[];
    if (cacheMatches) {
      rows = encodeRowsCache.rows;
    } else {
      const orderedJobs = sortEncodeJobs([...allJobs]);
      rows = buildEncodeQueueRows(q, allJobs, orderedJobs, visibleIds, compact);
      encodeRowsCache = { snapshotJobs: snapshot?.jobs || null, queueId: q.id, compact, sortKey, rows };
      encodeJobsById = new Map(allJobs.map((job) => [job.id, job]));
    }
    const surfaceState: EncodeQueueSurfaceState = {
      rows, compact, viewMode: encodeViewMode, showPreviewCol: showEncodePreviewCol,
      visibleCols: { ...encodeTableCols, preview: showEncodePreviewCol }, metricBarMode,
      sortColumn: encodeSort.col, sortDirection: encodeSort.dir,
      activeFilters, allChecked: selectableVisible.length > 0 && checkedVisible === selectableVisible.length,
      someChecked: checkedVisible > 0 && checkedVisible < selectableVisible.length,
      virtualTotalPx: 0,
      virtualTopPx: 0,
      virtualBottomPx: 0,
      virtualOffsetPx: 0,
    };
    const encCols = getVisibleEncodeColKeys();
    const colsSig = encCols.join(",");
    if (!encodeRowsController || encodeRowsQueueId !== q.id || encodeRowsCompact !== compact || encodeRowsViewMode !== encodeViewMode || encodeRowsShowPreview !== showEncodePreviewCol || encodeRowsColsSig !== colsSig) {
      if (encodeRowsController) unmount(encodeRowsController);
      rowsEl.replaceChildren();
      encodeRowsController = mount(EncodeQueueRows, {
        renderer: undefined,
        target: rowsEl,
        props: {
          ...surfaceState,
          onRetryPoster: (id) => {
            posterErrorByJob.delete(id);
            void getJobPosterForJob(id).then(() => bumpJobPoster(id)).catch(() => {});
          },
          onClearFilters: () => {
            resetAllEncodeFilters();
            const aq = activeQueue();
            if (aq) {
              persistActiveTabFiltersIfChanged(aq);
              renderQueueList(aq, activeQueueJobs());
            }
          },
          onToggleSelection: (id, checked, shiftKey) => {
            if (shiftKey) {
              const anchor = lastEncodeCheckedId ?? selectedJobId;
              const selectable = renderedEncodeJobs.filter(isEncodeSelectableJob);
              const aIdx = anchor ? selectable.findIndex((j) => j.id === anchor) : -1;
              const tIdx = selectable.findIndex((j) => j.id === id);
              if (aIdx >= 0 && tIdx >= 0) {
                const targetChecked = anchor && checkedJobIds.has(anchor) ? true : checked;
                const lo = Math.min(aIdx, tIdx);
                const hi = Math.max(aIdx, tIdx);
                for (let i = lo; i <= hi; i++) {
                  const jid = selectable[i].id;
                  targetChecked ? checkedJobIds.add(jid) : checkedJobIds.delete(jid);
                  encodeRowsController?.updateSelection(jid, targetChecked);
                }
                lastEncodeCheckedId = id;
                syncEncodeSelectionUi(); renderActionBar(); renderSidebar();
                return;
              }
            }
            checked ? checkedJobIds.add(id) : checkedJobIds.delete(id);
            lastEncodeCheckedId = id;
            encodeRowsController?.updateSelection(id, checked);
            syncEncodeSelectionUi(id); renderActionBar(); renderSidebar();
          },
          onToggleAll: (checked) => {
            renderedEncodeJobs.filter(isEncodeSelectableJob).forEach((job) => {
              checked ? checkedJobIds.add(job.id) : checkedJobIds.delete(job.id);
              encodeRowsController?.updateSelection(job.id, checked);
            });
            if (!checked) lastEncodeCheckedId = null;
            syncEncodeSelectionUi(); renderActionBar(); renderSidebar();
          },
          onSelect: (id) => {
            selectedJobId = id; sidebarMode = "job"; sidebarOpen = true;
            encodeRowsController?.updateSelected(id); renderSidebar();
            void ensureFullJobDetailLoaded(id);
          },
          onSort: (col) => {
            if (Date.now() < suppressSortClickUntil) return;
            const numFirst = ["res", "duration", "size", "bitrate"].includes(col);
            const sortCol = col as NonNullable<typeof encodeSort.col>;
            if (encodeSort.col !== sortCol) encodeSort = { col: sortCol, dir: numFirst ? "desc" : "asc" };
            else if (encodeSort.dir === (numFirst ? "desc" : "asc")) encodeSort = { col: sortCol, dir: numFirst ? "asc" : "desc" };
            else encodeSort = { col: null, dir: "desc" };
            renderQueueList(activeQueue(), activeQueueJobs());
          },
          onFilter: (col, button) => {
            if (activeColPopover && activeColPopover.dataset?.col === col) closeColFilterPopover();
            else { openColFilterPopover(col, button); if (activeColPopover) activeColPopover.dataset.col = col; }
          },
          onBatchAction: async (ids, action) => {
            if (!ids.length) return;
            const aq = activeQueue();
            if (!aq) return;
            if (action === "batch-clear-selection") {
              for (const id of ids) {
                checkedJobIds.delete(id);
                encodeRowsController?.updateSelection(id, false);
              }
              syncEncodeSelectionUi(); renderActionBar(); renderSidebar();
              return;
            }
            if (action === "batch-reload-probe") {
              await reloadFfprobeData({ jobIds: ids, label: `${ids.length} selected videos` });
              return;
            }
            if (action === "batch-forward") {
              openForwardModal(ids);
              return;
            }
            if (action === "batch-start") {
              await invoke("start_queue", { queueId: aq.id, selectedJobIds: ids }).catch((error) => showToast(String(error), "warn"));
              await refreshSnapshot();
              return;
            }
            if (action === "batch-remove") {
              await Promise.all(ids.map((jid) => invoke("remove_job", { jobId: jid }).catch(() => {})));
              for (const id of ids) checkedJobIds.delete(id);
              showToast(`Removed ${ids.length} videos from tab.`, "info");
              await refreshSnapshot();
              return;
            }
          },
          onAction: (id, action) => {
            const job = encodeJobsById.get(id);
            if (!job) return;
            if (action === "enqueue-single") {
              const aq = activeQueue();
              if (aq) {
                void invoke("start_queue", { queueId: aq.id, selectedJobIds: [id] })
                  .then(() => refreshSnapshot())
                  .catch((error) => showToast(String(error), "warn"));
              }
              return;
            }
            if (action === "forward-single") {
              openForwardModal([id]);
              return;
            }
            if (action === "details") {
              expandedJobIds.has(id) ? expandedJobIds.delete(id) : expandedJobIds.add(id);
              encodeRowsCache = null;
              renderQueueList(activeQueue(), activeQueueJobs());
              if (expandedJobIds.has(id)) void ensureFullJobDetailLoaded(id);
              return;
            }
            if (action === "live") { openLivePreviewModal(id); return; }
            if (action === "show") { invoke("reveal_output", { path: job.destination_path }).catch((error) => showToast(String(error), "warn")); return; }
            if (action === "reveal-source") { invoke("reveal_output", { path: job.source_path }).catch((error) => showToast(String(error), "warn")); return; }
            if (action === "reload-probe") { void reloadFfprobeData({ jobIds: [id], label: jobFileName(job) }); return; }
            if (action === "requeue") { void requeueJobsWithCurrentSetup(q, [id]); return; }
            if (action === "replace-orig") { void replaceOriginalWithCompletedJob(job); return; }
            if (action === "retry") { invoke("retry_jobs", { jobIds: [id] }).catch((error) => showToast(String(error), "warn")); return; }
            if (action === "retry-tolerant") {
              invoke("retry_jobs_tolerant", { jobIds: [id] })
                .then(() => showToast("Retrying with tolerant decode (ignoring corrupt input frames)", "ok"))
                .catch((error) => showToast(String(error), "warn"));
              return;
            }
            if (action === "resolve") { openResolveStagedModal(id); return; }
            if (action === "repair") { openForwardModal([id] as never, "repair", "file needing repair", false); return; }
            if (action === "fix-mkv") { invoke("update_pending_job", { jobId: id, patch: { recipe: { ...job.recipe, container: "mkv" } } }).then(() => void refreshSnapshot()).catch((e) => showToast(String(e), "warn")); return; }
            if (action === "fix-remux") { invoke("update_pending_job", { jobId: id, patch: { recipe: { ...job.recipe, family: "remux" } } }).then(() => { checkedJobIds.add(id); void refreshSnapshot(); }).catch((e) => showToast(String(e), "warn")); return; }
            if (action === "fix-deinterlace") { invoke("update_pending_job", { jobId: id, patch: { compat_overrides: { ...job.compat_overrides, allow_deinterlace: true } } }).then(() => { checkedJobIds.add(id); void refreshSnapshot(); }).catch((e) => showToast(String(e), "warn")); return; }
            if (action === "fix-pix-fmt") { invoke("update_pending_job", { jobId: id, patch: { compat_overrides: { ...job.compat_overrides, allow_pix_fmt_convert: true } } }).then(() => { checkedJobIds.add(id); void refreshSnapshot(); }).catch((e) => showToast(String(e), "warn")); return; }
            if (action === "fix-hdr") { invoke("update_pending_job", { jobId: id, patch: { compat_overrides: { ...job.compat_overrides, allow_hdr_encode: true } } }).then(() => { checkedJobIds.add(id); void refreshSnapshot(); }).catch((e) => showToast(String(e), "warn")); return; }
            if (action === "open-staged") { invoke("reveal_staged_file", { jobId: id }).catch((error) => showToast(String(error), "warn")); return; }
            if (action === "resolve-same") {
              const ids = renderedEncodeAllJobs.filter((candidate) => isPublishRecoverableJob(candidate) && errorGroupKey(candidate) === errorGroupKey(job)).map((candidate) => candidate.id);
              openBatchResolveModal(ids); return;
            }
            if (action === "remove") {
              checkedJobIds.delete(id);
              void removePendingJobs({ jobIds: [id] }).catch((error) => showToast(String(error), "warn"));
            }
          },
        },
      });
      encodeRowsQueueId = q.id;
      encodeRowsCompact = compact;
      encodeRowsViewMode = encodeViewMode;
      encodeRowsShowPreview = showEncodePreviewCol;
      encodeRowsColsSig = colsSig;
      encodeRowsIsVirtual = false;
      encodeRowsController.update(surfaceState);
      const table = encodeRowsController.getTable();
      if (table && !compact && encodeViewMode === "list") initResizableTable(table, encCols, encodeColWidths, ENCODE_COL_DEFAULTS, "ms_encode_col_widths_v8", (next) => { encodeColWidths = next; }, true);
    } else {
      if (cacheMatches && !encodeRowsIsVirtual) encodeRowsController.updateVisibility(visibleIds, surfaceState);
      else encodeRowsController.update(surfaceState);
      encodeRowsIsVirtual = false;
    }
  }

  function renderEncodeRowsSurfaceVirtual(q: QueueTab, loadedJobs: JobRecord[], windowRows: EncodeQueueRow[], virtualTotalPx: number, virtualTopPx: number, virtualBottomPx: number, galleryCols = 0): void {
    const rowsEl = $("queue-rows");
    if (!rowsEl) return;
    renderedEncodeAllJobs = loadedJobs;
    renderedEncodeJobs = loadedJobs;
    for (const j of loadedJobs) encodeJobsById.set(j.id, j);

    const selectableVisible = loadedJobs.filter(isEncodeSelectableJob);
    const checkedVisible = selectableVisible.filter((job) => checkedJobIds.has(job.id)).length;
    const activeFilters = {
      file: false, codec: false, res: false, duration: false,
      size: false, bitrate: false, target: false, status: false,
    };
    const surfaceState: EncodeQueueSurfaceState = {
      rows: windowRows,
      compact: false,
      viewMode: encodeViewMode,
      showPreviewCol: showEncodePreviewCol,
      visibleCols: { ...encodeTableCols, preview: showEncodePreviewCol },
      metricBarMode,
      sortColumn: encodeSort.col,
      sortDirection: encodeSort.dir,
      activeFilters,
      allChecked: selectableVisible.length > 0 && checkedVisible === selectableVisible.length,
      someChecked: checkedVisible > 0 && checkedVisible < selectableVisible.length,
      virtualTotalPx,
      virtualTopPx,
      virtualBottomPx,
      galleryCols,
    };
    const virtualColsSig = getVisibleEncodeColKeys().join(",");
    if (!encodeRowsController || encodeRowsQueueId !== q.id || encodeRowsCompact !== false || encodeRowsViewMode !== encodeViewMode || encodeRowsShowPreview !== showEncodePreviewCol || encodeRowsColsSig !== virtualColsSig) {
      renderEncodeRowsSurface(q, loadedJobs, loadedJobs, false);
    }
    encodeRowsCache = null;
    encodeRowsIsVirtual = true;
    encodeRowsController?.update(surfaceState);
  }

  function syncEncodeSelectionUi(changedId?: string) {
    let checkedCount = 0;
    let checkedBytes = 0;
    let selectableVisible = 0;
    let checkedVisible = 0;
    for (const job of renderedEncodeAllJobs) {
      if (checkedJobIds.has(job.id) && isEncodeSelectableJob(job)) {
        checkedCount++;
        checkedBytes += job.input_bytes || 0;
      }
    }
    for (const job of renderedEncodeJobs) {
      if (!isEncodeSelectableJob(job)) continue;
      selectableVisible++;
      const checked = checkedJobIds.has(job.id);
      if (checked) checkedVisible++;
      if (!changedId || job.id === changedId) encodeRowsController?.updateSelection(job.id, checked);
    }
    const pill = $("lbl-encode-sel-pill");
    if (pill) {
      pill.textContent = `${checkedCount} selected (${fmtBytes(checkedBytes)})`;
      pill.classList.toggle("hidden", checkedCount === 0);
    }
    $("btn-desel-all")?.classList.toggle("hidden", checkedCount === 0);
    encodeRowsController?.updateMasterSelection(
      selectableVisible > 0 && checkedVisible === selectableVisible,
      checkedVisible > 0 && checkedVisible < selectableVisible,
    );
  }

  function updateEncodeProgressRow(id, prog, _detailed) {
    encodeRowsController?.updateProgress(id, buildProgressSummary(prog, _detailed));
  }

  function buildProgressSummary(prog, _detailed) {
    const dur = prog.duration_secs || 1;
    const pct = Math.min(100, Math.max(0, (prog.out_time_secs / dur) * 100));
    const ratio = prog.est_final_ratio && prog.est_final_ratio > 0 ? prog.est_final_ratio : null;
    const savedPct = ratio ? Math.round((1 - 1 / ratio) * 100) : 0;
    const parts = [`${pct.toFixed(1)}%`];
    if (prog.speed) parts.push(`${prog.speed.toFixed(2)}x`);
    parts.push(prog.bytes_written > 0 ? fmtBytes(prog.bytes_written) : "0 B");
    if (ratio) parts.push(`${ratio.toFixed(2)}:1 (${savedPct >= 0 ? `-${savedPct}%` : `+${Math.abs(savedPct)}%`})`);
    parts.push(`ETA ${prog.eta_secs ? fmtDuration(prog.eta_secs) : "—"}`);
    return { percent: pct, summary: parts.join(" · ") };
  }

  function buildQueueCompressionView(job: JobRecord, prog: JobProgressEvent | null) : QueuePageRow['compression'] {
    const knownOut = knownJobOutputBytes(job);
    if (job.status === "completed" && knownOut > 0) {
      const ratio = job.input_bytes > 0 ? job.input_bytes / knownOut : null;
      const saved = ratio ? Math.round((1 - 1 / ratio) * 100) : null;
      const timeStr = fmtEncodeTime(job);
      const dur = job.probe?.format?.duration_secs;
      const speedStr = (dur && dur > 0 && job.encode_elapsed_secs && job.encode_elapsed_secs > 0)
        ? ` (${(dur / job.encode_elapsed_secs).toFixed(2)}x)`
        : "";
      return {
        label: fmtRatio(job.input_bytes, knownOut),
        detail: `Out ${fmtBytes(knownOut)}${timeStr ? ` · ${timeStr}${speedStr}` : ""}`,
        kind: "done",
        warn: saved !== null && saved < 0,
      };
    }
    if (prog?.job_id === job.id) {
      const ratio = prog.est_final_ratio && prog.est_final_ratio > 0 ? prog.est_final_ratio : null;
      const saved = ratio ? Math.round((1 - 1 / ratio) * 100) : null;
      const estimate = ratio && job.input_bytes > 0 ? Math.round(job.input_bytes / ratio) : null;
      const suffix = estimate ? ` → ~${fmtBytes(estimate)}` : "";
      return {
        label: ratio ? `${ratio.toFixed(2)}:1 · ${saved >= 0 ? `${saved}% smaller` : `+${Math.abs(saved)}% larger`}` : "Estimating…",
        detail: `Now ${prog.bytes_written > 0 ? fmtBytes(prog.bytes_written) : "0 B"}${suffix} · ETA ${prog.eta_secs ? fmtDuration(prog.eta_secs) : "—"}`,
        kind: "live",
        warn: saved !== null && saved < 0,
      };
    }
    if (knownOut > 0) {
      const ratio = job.input_bytes > 0 ? job.input_bytes / knownOut : null;
      const saved = ratio ? Math.round((1 - 1 / ratio) * 100) : null;
      const timeStr = fmtEncodeTime(job);
      const outKind = job.staged_path
        ? "Staged"
        : (job.status === "canceled" || job.status === "below_savings_target")
          ? "Est."
          : "Out";
      return {
        label: fmtRatio(job.input_bytes, knownOut),
        detail: `${outKind} ${fmtBytes(knownOut)}${timeStr ? ` · ${timeStr}` : ""}`,
        kind: "known",
        warn: saved !== null && saved < 0,
      };
    }
    if (["encoding", "verifying", "publishing"].includes(job.status)) return { label: "Starting…", detail: "", kind: "starting" };
    const stopTimeStr = fmtEncodeTime(job);
    if (stopTimeStr && ["canceled", "interrupted", "failed", "below_savings_target"].includes(job.status)) {
      return {
        label: job.status === "canceled" ? "Canceled" : statusLabel(job.status),
        detail: `Ran ${stopTimeStr}`,
        kind: "known",
      };
    }
    return { label: "—", detail: "", kind: "empty" };
  }

  function fmtBitrateVal(mbps: number): string {
    if (mbps >= 10) return `${mbps.toFixed(1)} Mbps`;
    if (mbps >= 1) return `${mbps.toFixed(2)} Mbps`;
    return `${Math.round(mbps * 1000)} kbps`;
  }

  function jobInputBitrateMbps(job: JobRecord): number | null {
    const br = job.probe?.format?.bit_rate;
    if (br && br > 0) return br / 1_000_000;
    const dur = job.probe?.format?.duration_secs;
    if (dur && dur > 0 && job.input_bytes > 0) return (job.input_bytes * 8) / (dur * 1_000_000);
    return null;
  }

  function buildQueueBitrateDiffView(job: JobRecord, prog: JobProgressEvent | null): QueuePageRow['bitrateDiff'] {
    const inMbps = jobInputBitrateMbps(job);
    const dur = job.probe?.format?.duration_secs && job.probe.format.duration_secs > 0 ? job.probe.format.duration_secs : null;
    const knownOut = knownJobOutputBytes(job);
    const formatPair = (inB: number, outB: number, live: boolean) => {
      const diff = outB - inB;
      const pct = Math.round((diff / inB) * 100);
      const isLarger = diff > 0.005;
      const sign = isLarger ? "+" : diff < -0.005 ? "−" : "";
      const pctSign = pct > 0 ? "+" : pct < 0 ? "−" : "";
      const prefix = live ? "~" : "";
      return {
        label: `${prefix}${sign}${fmtBitrateVal(Math.abs(diff))} (${pctSign}${Math.abs(pct)}%)`,
        detail: `${fmtBitrateVal(inB)} → ${fmtBitrateVal(outB)}`,
        warn: isLarger,
      };
    };
    if (job.status === "completed" && knownOut > 0 && inMbps && dur) {
      const outMbps = (knownOut * 8) / (dur * 1_000_000);
      return { ...formatPair(inMbps, outMbps, false), kind: "done" };
    }
    if (prog?.job_id === job.id && inMbps) {
      const ratio = prog.est_final_ratio && prog.est_final_ratio > 0 ? prog.est_final_ratio : null;
      const estOutMbps = ratio
        ? inMbps / ratio
        : (prog.out_time_secs >= 2 && prog.bytes_written > 0 ? (prog.bytes_written * 8) / (prog.out_time_secs * 1_000_000) : null);
      if (estOutMbps && estOutMbps > 0) {
        return { ...formatPair(inMbps, estOutMbps, true), kind: "live" };
      }
      return { label: "Estimating…", detail: `In ${fmtBitrateVal(inMbps)}`, kind: "live" };
    }
    if (knownOut > 0 && inMbps && dur) {
      const outMbps = (knownOut * 8) / (dur * 1_000_000);
      return { ...formatPair(inMbps, outMbps, false), kind: "known" };
    }
    return { label: "—", detail: inMbps ? `In ${fmtBitrateVal(inMbps)}` : "", kind: "empty" };
  }

  function renderSingleMetricChartSvg(pts, opts) {
    const {
      getVal,
      emptyText,
      fmtTick,
      fmtDotTitle,
      refValue = 1.0,
      refLabel = "",
      gradId = "qpMetricGrad",
      strokeColor = "var(--accent-text, var(--accent, #3b82f6))",
      stopColor = "var(--accent, #3b82f6)",
      minScaleFloor = 0.25,
    } = opts;
    const valid = (pts || [])
      .map((p) => ({ t: p.elapsed_secs || 0, v: getVal(p) }))
      .filter((p) => typeof p.v === "number" && Number.isFinite(p.v) && p.v > 0);
    if (valid.length < 2) {
      return `<div class="muted" style="font-size:11px;padding:18px 0;text-align:center;">${escapeHtml(emptyText)}</div>`;
    }
    const minT = valid[0].t;
    const maxT = Math.max(minT + 1, valid[valid.length - 1].t);
    const rawMax = Math.max(...valid.map((p) => p.v));
    const maxV = Math.max(minScaleFloor, rawMax * 1.15);

    const xPct = (t) => ((t - minT) / (maxT - minT)) * 100;
    const yPct = (v) => 100 - (Math.min(v, maxV) / maxV) * 100;

    const polyCoords = valid.map((p) => `${xPct(p.t).toFixed(2)},${yPct(p.v).toFixed(2)}`);
    const linePath = `M ${polyCoords.join(" L ")}`;
    const areaPath = `${linePath} L ${xPct(valid[valid.length - 1].t).toFixed(2)},100 L ${xPct(valid[0].t).toFixed(2)},100 Z`;

    const last = valid[valid.length - 1];
    const peak = valid.reduce((a, b) => (b.v > a.v ? b : a), valid[0]);

    const refY = yPct(refValue);
    const showRef = Boolean(refLabel) && maxV >= refValue;
    const refLine = showRef
      ? `<line x1="0" y1="${refY.toFixed(2)}" x2="100" y2="${refY.toFixed(2)}" stroke="currentColor" stroke-opacity="0.32" stroke-width="1" stroke-dasharray="4 3" vector-effect="non-scaling-stroke" />`
      : "";
    const refTag = showRef
      ? `<span class="qp-ref-tag" style="top:${refY.toFixed(2)}%;">${escapeHtml(refLabel)}</span>`
      : "";

    const midT = (minT + maxT) * 0.5;
    return `
      <div class="qp-chart-layout">
        <div class="qp-y-axis">
          <span>${escapeHtml(fmtTick(maxV))}</span>
          <span>${escapeHtml(fmtTick(maxV * 0.5))}</span>
          <span>${escapeHtml(fmtTick(0))}</span>
        </div>
        <div class="qp-plot-col">
          <div class="qp-plot-area">
            <svg class="qp-speed-svg" viewBox="0 0 100 100" preserveAspectRatio="none" style="color:var(--text);">
              <defs>
                <linearGradient id="${escapeHtml(gradId)}" x1="0" y1="0" x2="0" y2="1">
                  <stop offset="0%" stop-color="${stopColor}" stop-opacity="0.30" />
                  <stop offset="100%" stop-color="${stopColor}" stop-opacity="0.02" />
                </linearGradient>
              </defs>
              <line x1="0" y1="0.5" x2="100" y2="0.5" stroke="currentColor" stroke-opacity="0.12" stroke-width="1" stroke-dasharray="3 3" vector-effect="non-scaling-stroke" />
              <line x1="0" y1="50" x2="100" y2="50" stroke="currentColor" stroke-opacity="0.12" stroke-width="1" stroke-dasharray="3 3" vector-effect="non-scaling-stroke" />
              <line x1="0" y1="99.5" x2="100" y2="99.5" stroke="currentColor" stroke-opacity="0.14" stroke-width="1" vector-effect="non-scaling-stroke" />
              ${refLine}
              <path d="${areaPath}" fill="url(#${escapeHtml(gradId)})" />
              <path d="${linePath}" fill="none" stroke="${strokeColor}" stroke-width="2" stroke-linejoin="round" stroke-linecap="round" vector-effect="non-scaling-stroke" />
            </svg>
            ${refTag}
            <span class="qp-dot-marker qp-dot-peak" style="left:${xPct(peak.t).toFixed(2)}%;top:${yPct(peak.v).toFixed(2)}%;" title="Peak ${escapeHtml(fmtDotTitle(peak.v))}"></span>
            <span class="qp-dot-marker qp-dot-cur" style="left:${xPct(last.t).toFixed(2)}%;top:${yPct(last.v).toFixed(2)}%;background:${strokeColor};" title="Current ${escapeHtml(fmtDotTitle(last.v))}"></span>
          </div>
          <div class="qp-x-axis">
            <span>${fmtDuration(minT)}</span>
            <span>${fmtDuration(midT)}</span>
            <span>${fmtDuration(maxT)}</span>
          </div>
        </div>
      </div>
    `;
  }

  function renderCompareSpeedRatioSvg(pts) {
    const valid = (pts || []).filter(
      (p) => p && typeof p.speed === "number" && p.speed > 0 && typeof p.est_final_ratio === "number" && p.est_final_ratio > 0
    );
    if (valid.length < 2) {
      return `<div class="muted" style="font-size:11px;padding:18px 0;text-align:center;">Collecting simultaneous Speed &amp; Est. Size samples… comparison renders once 2+ progress ticks arrive.</div>`;
    }
    const minT = valid[0].elapsed_secs || 0;
    const maxT = Math.max(minT + 1, valid[valid.length - 1].elapsed_secs || 0);
    const maxSp = Math.max(0.25, Math.max(...valid.map((p) => p.speed)) * 1.15);
    const sizePct = (p) => 100 / p.est_final_ratio;
    const maxPct = Math.max(110, Math.max(...valid.map(sizePct)) * 1.1);

    const xPct = (t) => ((t - minT) / (maxT - minT)) * 100;
    const ySp = (v) => 100 - (Math.min(v, maxSp) / maxSp) * 100;
    const ySz = (v) => 100 - (Math.min(v, maxPct) / maxPct) * 100;

    const spPath = `M ${valid.map((p) => `${xPct(p.elapsed_secs).toFixed(2)},${ySp(p.speed).toFixed(2)}`).join(" L ")}`;
    const szPath = `M ${valid.map((p) => `${xPct(p.elapsed_secs).toFixed(2)},${ySz(sizePct(p)).toFixed(2)}`).join(" L ")}`;
    const last = valid[valid.length - 1];
    const lastSz = sizePct(last);
    const midT = (minT + maxT) * 0.5;
    const fmtSp = (v) => `${v.toFixed(v >= 2 ? 1 : 2)}x`;
    const fmtSz = (v) => `${Math.round(v)}%`;
    const ref100Y = ySz(100);

    return `
      <div class="qp-chart-layout">
        <div class="qp-y-axis qp-y-speed">
          <span>${fmtSp(maxSp)}</span>
          <span>${fmtSp(maxSp * 0.5)}</span>
          <span>0x</span>
        </div>
        <div class="qp-plot-col">
          <div class="qp-plot-area">
            <svg class="qp-speed-svg" viewBox="0 0 100 100" preserveAspectRatio="none" style="color:var(--text);">
              <line x1="0" y1="0.5" x2="100" y2="0.5" stroke="currentColor" stroke-opacity="0.12" stroke-width="1" stroke-dasharray="3 3" vector-effect="non-scaling-stroke" />
              <line x1="0" y1="50" x2="100" y2="50" stroke="currentColor" stroke-opacity="0.12" stroke-width="1" stroke-dasharray="3 3" vector-effect="non-scaling-stroke" />
              <line x1="0" y1="99.5" x2="100" y2="99.5" stroke="currentColor" stroke-opacity="0.14" stroke-width="1" stroke-dasharray="3 3" vector-effect="non-scaling-stroke" />
              <line x1="0" y1="${ref100Y.toFixed(2)}" x2="100" y2="${ref100Y.toFixed(2)}" stroke="var(--ok, #10b981)" stroke-opacity="0.28" stroke-width="1" stroke-dasharray="4 3" vector-effect="non-scaling-stroke" />
              <path d="${spPath}" fill="none" stroke="var(--accent-text, #3b82f6)" stroke-width="2" stroke-linejoin="round" stroke-linecap="round" vector-effect="non-scaling-stroke" />
              <path d="${szPath}" fill="none" stroke="var(--ok, #10b981)" stroke-width="2" stroke-linejoin="round" stroke-linecap="round" stroke-dasharray="5 2.5" vector-effect="non-scaling-stroke" />
            </svg>
            <span class="qp-dot-marker qp-dot-cur" style="left:${xPct(last.elapsed_secs).toFixed(2)}%;top:${ySp(last.speed).toFixed(2)}%;background:var(--accent-text, #3b82f6);" title="Speed ${last.speed.toFixed(2)}x"></span>
            <span class="qp-dot-marker qp-dot-cur" style="left:${xPct(last.elapsed_secs).toFixed(2)}%;top:${ySz(lastSz).toFixed(2)}%;background:var(--ok, #10b981);" title="Est. Size ${lastSz.toFixed(1)}% of original"></span>
          </div>
          <div class="qp-x-axis">
            <span>${fmtDuration(minT)}</span>
            <span>${fmtDuration(midT)}</span>
            <span>${fmtDuration(maxT)}</span>
          </div>
        </div>
        <div class="qp-y-axis qp-y-ratio">
          <span>${fmtSz(maxPct)}</span>
          <span>${fmtSz(maxPct * 0.5)}</span>
          <span>0%</span>
        </div>
      </div>
    `;
  }

  function renderCompressionDistributionHtml(activeJob, liveRatio) {
    const queueJobs = activeQueueJobs() || [];
    const buildEntries = (list) => {
      const items = [];
      for (const j of list) {
        if (activeJob && j.id === activeJob.id && liveRatio && liveRatio > 0) {
          items.push({
            id: j.id,
            name: jobFileName(j),
            codec: (j.recipe?.codec || "").toUpperCase(),
            bytesIn: j.input_bytes || 0,
            bytesOut: j.input_bytes ? Math.round(j.input_bytes / liveRatio) : 0,
            sizePct: 100 / liveRatio,
            isLive: true,
          });
        } else if (j.status === "completed" && j.input_bytes > 0 && j.output_bytes > 0) {
          items.push({
            id: j.id,
            name: jobFileName(j),
            codec: (j.recipe?.codec || "").toUpperCase(),
            bytesIn: j.input_bytes,
            bytesOut: j.output_bytes,
            sizePct: (j.output_bytes / j.input_bytes) * 100,
            isLive: false,
          });
        }
      }
      return items;
    };

    let scopeLabel = "This Tab";
    let entries = buildEntries(queueJobs);
    if (entries.length < 2) {
      const wsEntries = buildEntries(snapshot?.jobs || []);
      if (wsEntries.length > entries.length) {
        entries = wsEntries;
        scopeLabel = "Workspace Files";
      }
    }
    entries.sort((a, b) => a.sizePct - b.sizePct);

    if (entries.length === 0) {
      return `
        <div class="qp-dist-section">
          <div class="qp-dist-head">
            <strong>Output Size Distribution (% of Original)</strong>
            <span class="muted">No completed or estimated file sizes yet</span>
          </div>
        </div>`;
    }

    const avgPct = entries.reduce((s, e) => s + e.sizePct, 0) / entries.length;
    const minPct = entries[0].sizePct;
    const maxPct = entries[entries.length - 1].sizePct;
    const scaleMax = Math.max(100, maxPct * 1.05);

    const buckets = [
      { label: "< 25% of orig", count: entries.filter((e) => e.sizePct < 25).length },
      { label: "25 – 50%", count: entries.filter((e) => e.sizePct >= 25 && e.sizePct < 50).length },
      { label: "50 – 75%", count: entries.filter((e) => e.sizePct >= 50 && e.sizePct < 75).length },
      { label: "75%+", count: entries.filter((e) => e.sizePct >= 75).length },
    ];

    const bucketsHtml = buckets.map((b) => {
      const pct = (b.count / entries.length) * 100;
      return `
        <div class="qp-dist-bucket">
          <div class="qp-dist-bucket-top">
            <span>${b.label}</span>
            <strong class="tabular-nums">${b.count}</strong>
          </div>
          <div class="qp-dist-bucket-bar"><div class="qp-dist-bucket-fill" style="width:${pct.toFixed(1)}%"></div></div>
        </div>`;
    }).join("");

    const barsHtml = entries.map((e) => {
      const savedPct = Math.round(100 - e.sizePct);
      const wPct = Math.min(100, (e.sizePct / scaleMax) * 100);
      return `
        <div class="qp-dist-row ${e.isLive ? "is-live" : ""}" title="${escapeHtml(e.name)} · ${fmtBytes(e.bytesIn)} → ${fmtBytes(e.bytesOut)} (${e.sizePct.toFixed(1)}% of original)">
          <div class="qp-dist-name truncate">
            ${e.isLive ? `<span class="qp-live-tag">LIVE</span>` : ""}
            <span>${escapeHtml(e.name)}</span>
          </div>
          <div class="qp-dist-bar-track">
            <div class="qp-dist-bar-fill ${e.isLive ? "is-live" : ""}" style="width:${wPct.toFixed(1)}%"></div>
          </div>
          <div class="qp-dist-val tabular-nums">${e.sizePct.toFixed(0)}% <span class="muted">(${savedPct >= 0 ? `-${savedPct}%` : `+${Math.abs(savedPct)}%`})</span></div>
        </div>`;
    }).join("");

    return `
      <div class="qp-dist-section">
        <div class="qp-dist-head">
          <strong>Output Size Distribution (% of Original) · ${escapeHtml(scopeLabel)}</strong>
          <span class="muted tabular-nums">${entries.length} file${entries.length === 1 ? "" : "s"} · Avg ${avgPct.toFixed(0)}% · Range ${minPct.toFixed(0)}–${maxPct.toFixed(0)}%</span>
        </div>
        <div class="qp-dist-buckets">${bucketsHtml}</div>
        <div class="qp-dist-list">${barsHtml}</div>
      </div>
    `;
  }

  function computeQueueTelemetryState(job, prog, history) {
    if (!job) return null;
    const p = prog && prog.job_id === job.id ? prog : null;
    const dur = p?.duration_secs || jobVideoInfo(job).dur || 0;
    const outTime = p?.out_time_secs || 0;
    const pct = dur > 0 ? Math.min(100, (outTime / dur) * 100) : 0;
    const bytesOut = p?.bytes_written || 0;
    const ratio = p?.est_final_ratio || null;
    const estFinalBytes = ratio && ratio > 0 ? Math.round(job.input_bytes / ratio) : null;
    const estSizePct = ratio && ratio > 0 ? 100 / ratio : null;
    const savedPct = estSizePct !== null ? Math.round(100 - estSizePct) : null;
    const outMbps = outTime > 1 && bytesOut > 0 ? ((bytesOut * 8) / outTime / 1_000_000).toFixed(2) : null;

    const pts = (history || []).filter((x) => typeof x.speed === "number" && x.speed > 0);
    const curSpeed = p?.speed ?? (pts.length ? pts[pts.length - 1].speed : null);
    const avgSpeed = pts.length ? pts.reduce((s, x) => s + x.speed, 0) / pts.length : curSpeed;
    const peakSpeed = pts.length ? Math.max(...pts.map((x) => x.speed)) : curSpeed;

    const sizePctPts = pts
      .filter((x) => typeof x.est_final_ratio === "number" && x.est_final_ratio > 0)
      .map((x) => 100 / x.est_final_ratio);
    const curRatio = ratio ?? (pts.length ? [...pts].reverse().find((x) => typeof x.est_final_ratio === "number" && x.est_final_ratio > 0)?.est_final_ratio ?? null : null);
    const curSizePct = estSizePct ?? (sizePctPts.length ? sizePctPts[sizePctPts.length - 1] : null);
    const avgSizePct = sizePctPts.length ? sizePctPts.reduce((s, v) => s + v, 0) / sizePctPts.length : curSizePct;
    const minSizePct = sizePctPts.length ? Math.min(...sizePctPts) : curSizePct;

    const ratioIsLarger = estSizePct !== null && estSizePct > 100;
    const ratioMain = estSizePct !== null ? `${estSizePct.toFixed(1)}%` : "Estimating…";
    const ratioDeltaText = savedPct !== null
      ? (savedPct >= 0 ? `${savedPct}% smaller` : `+${Math.abs(savedPct)}% larger`)
      : "";
    const ratioSub = estSizePct !== null
      ? `${ratioDeltaText} · Est. ${fmtBytes(estFinalBytes)}${dur > 0 && outTime / dur < 0.10 ? " (early)" : ""}`
      : (outTime > 0 ? "Waiting for ≥2s output data" : `Original: 100% (${fmtBytes(job.input_bytes)})`);

    const outMain = bytesOut > 0 ? fmtBytes(bytesOut) : "0 B";
    const outSub = `of ${fmtBytes(job.input_bytes)}${outMbps ? ` · ~${outMbps} Mbps out` : ""}`;

    const speedMain = curSpeed ? `${curSpeed.toFixed(2)}x` : "—";
    const speedSubParts = [];
    if (p?.fps) speedSubParts.push(`${p.fps.toFixed(1)} fps`);
    if (avgSpeed) speedSubParts.push(`Avg ${avgSpeed.toFixed(2)}x`);
    if (peakSpeed) speedSubParts.push(`Peak ${peakSpeed.toFixed(2)}x`);
    const speedSub = speedSubParts.length ? speedSubParts.join(" · ") : "Measuring speed…";

    const progMain = `${pct.toFixed(1)}%`;
    const progSub = `${fmtDuration(outTime)} / ${dur > 0 ? fmtDuration(dur) : "—"} · ETA ${p?.eta_secs ? fmtDuration(p.eta_secs) : "—"}`;
    const elapsedText = `Elapsed ${p ? fmtDuration(p.elapsed_secs) : "—"}`;

    let chartTitle = "Encode Speed Over Time";
    let chartLegend = "";
    let chartBody = "";

    if (telemetryChartMetric === "ratio") {
      chartTitle = "Est. Output Size (% of Original) Over Time";
      chartLegend = `Now ${curSizePct !== null ? curSizePct.toFixed(1) + "%" : "—"} · Avg ${avgSizePct !== null ? avgSizePct.toFixed(1) + "%" : "—"} · Min ${minSizePct !== null ? minSizePct.toFixed(1) + "%" : "—"}`;
      chartBody = renderSingleMetricChartSvg(pts, {
        getVal: (x) => (typeof x.est_final_ratio === "number" && x.est_final_ratio > 0 ? 100 / x.est_final_ratio : null),
        emptyText: "Collecting estimated output size samples… curve renders once 2+ progress ticks arrive.",
        fmtTick: (v) => `${Math.round(v)}%`,
        fmtDotTitle: (v) => `${v.toFixed(1)}% of original`,
        refValue: 100,
        refLabel: "100% original",
        gradId: "qpRatioGrad",
        strokeColor: "var(--ok, #10b981)",
        stopColor: "var(--ok, #10b981)",
        minScaleFloor: 110,
      }) + renderCompressionDistributionHtml(job, curRatio);
    } else if (telemetryChartMetric === "compare") {
      chartTitle = "Speed vs. Est. Output Size (%)";
      chartLegend = `<span style="color:var(--accent-text, #3b82f6);">━ Speed ${curSpeed ? curSpeed.toFixed(2) + "x" : "—"}</span> · <span style="color:var(--ok, #10b981);">┅ Est. Size ${curSizePct !== null ? curSizePct.toFixed(1) + "%" : "—"}</span>`;
      chartBody = renderCompareSpeedRatioSvg(pts);
    } else {
      chartBody = renderSingleMetricChartSvg(pts, {
        getVal: (x) => x.speed,
        emptyText: "Collecting live speed samples… diagram renders once 2+ progress ticks arrive.",
        fmtTick: (v) => `${v.toFixed(v >= 2 ? 1 : 2)}x`,
        fmtDotTitle: (v) => `${v.toFixed(2)}x`,
        refValue: 1.0,
        refLabel: "1.0x realtime",
        gradId: "qpSpeedGrad",
        strokeColor: "var(--accent-text, var(--accent, #3b82f6))",
        stopColor: "var(--accent, #3b82f6)",
        minScaleFloor: 0.25,
      });
    }

    return {
      pct,
      elapsedText,
      ratioIsLarger,
      ratioMain,
      ratioSub,
      outMain,
      outSub,
      speedMain,
      speedSub,
      progMain,
      progSub,
      chartTitle,
      chartLegend,
      chartBody,
    };
  }

  function buildQueueTelemetryShellHtml(job, state) {
    if (!job) return "";
    const s = state || {
      pct: 0,
      elapsedText: "Elapsed —",
      ratioIsLarger: false,
      ratioMain: "Estimating…",
      ratioSub: "",
      outMain: "0 B",
      outSub: "",
      speedMain: "—",
      speedSub: "Measuring speed…",
      progMain: "0.0%",
      progSub: "—",
      chartTitle: "",
      chartLegend: "",
      chartBody: "",
    };
    const runningJobs = getOrderedActiveQueueJobs(job.queue_id);
    const extraCount = Math.max(0, runningJobs.length - 1);
    const summaryParts = [s.progMain];
    if (s.speedMain && s.speedMain !== "—") summaryParts.push(s.speedMain);
    const etaMatch = s.progSub.match(/ETA\s+[^·]+/);
    if (etaMatch) summaryParts.push(etaMatch[0].trim());
    if (s.ratioMain && s.ratioMain !== "Estimating…") summaryParts.push(`Est. ${s.ratioMain}`);
    const oneLineStats = summaryParts.join(" · ");
    const runningRowsHtml = runningJobs.length > 1
      ? buildTelemetryRunningListHtml(runningJobs, job.id)
      : "";
    return `
      <div class="qp-telemetry-card ${telemetryDetailsExpanded ? "is-expanded" : "is-compact"}" data-tel-job-id="${escapeHtml(job.id)}" data-tel-running-count="${runningJobs.length}">
        <div class="qp-tel-oneliner" data-tel-toggle-details role="button" tabindex="0" aria-expanded="${telemetryDetailsExpanded ? "true" : "false"}" title="${telemetryDetailsExpanded ? "Collapse encoding details" : "Expand encoding details and live chart"}">
          <div class="qp-tel-oneliner-left">
            <span class="badge badge-active" data-tel-status>${escapeHtml(statusLabel(job.status))}</span>
            <strong class="truncate qp-tel-name" title="${escapeHtml(job.source_path)}">${escapeHtml(jobFileName(job))}</strong>
            <span class="qp-tel-inline-stats tabular-nums truncate" data-tel-oneliner-stats>${escapeHtml(oneLineStats)}</span>
            ${extraCount > 0 ? `<span class="qp-tel-more-badge tabular-nums" data-tel-more-badge title="${runningJobs.length} concurrent encodes running">+${extraCount}</span>` : `<span class="qp-tel-more-badge tabular-nums hidden" data-tel-more-badge></span>`}
          </div>
          <div class="qp-tel-oneliner-right">
            <span class="muted tabular-nums qp-tel-elapsed-inline" data-tel-elapsed>${escapeHtml(s.elapsedText)}</span>
            <button type="button" class="btn btn-sm btn-ghost qp-chart-toggle" data-tel-toggle-details aria-expanded="${telemetryDetailsExpanded ? "true" : "false"}">${telemetryDetailsExpanded ? "Hide ▴" : "Details ▾"}</button>
          </div>
        </div>

        <div class="qp-tel-details-body ${telemetryDetailsExpanded ? "" : "hidden"}" data-tel-details-body>
          <div class="qp-tel-running-list ${runningJobs.length > 1 ? "" : "hidden"}" data-tel-running-list>${runningRowsHtml}</div>

          <div class="qp-tel-grid">
            <button type="button" class="qp-tel-kpi qp-tel-kpi-btn ${telemetryChartExpanded && telemetryChartMetric === "ratio" ? "is-active" : ""}" data-tel-metric="ratio" title="Click to inspect Est. Output Size (%) chart & file distribution (original = 100%)">
              <div class="qp-tel-label">Est. Output Size</div>
              <div class="qp-tel-value ${s.ratioIsLarger ? "is-warn" : ""}" data-tel-ratio-main>${escapeHtml(s.ratioMain)}</div>
              <div class="qp-tel-sub ${s.ratioIsLarger ? "is-warn" : ""}" data-tel-ratio-sub title="${escapeHtml(s.ratioSub)}">${escapeHtml(s.ratioSub)}</div>
            </button>
            <div class="qp-tel-kpi">
              <div class="qp-tel-label">Current Output Size</div>
              <div class="qp-tel-value" data-tel-out-main>${escapeHtml(s.outMain)}</div>
              <div class="qp-tel-sub" data-tel-out-sub title="${escapeHtml(s.outSub)}">${escapeHtml(s.outSub)}</div>
            </div>
            <button type="button" class="qp-tel-kpi qp-tel-kpi-btn ${telemetryChartExpanded && telemetryChartMetric === "speed" ? "is-active" : ""}" data-tel-metric="speed" title="Click to inspect Encode Speed chart">
              <div class="qp-tel-label">Encode Speed</div>
              <div class="qp-tel-value" data-tel-speed-main>${escapeHtml(s.speedMain)}</div>
              <div class="qp-tel-sub" data-tel-speed-sub>${escapeHtml(s.speedSub)}</div>
            </button>
            <div class="qp-tel-kpi">
              <div class="qp-tel-label">Progress &amp; ETA</div>
              <div class="qp-tel-value" data-tel-prog-main>${escapeHtml(s.progMain)}</div>
              <div class="qp-tel-sub" data-tel-prog-sub>${escapeHtml(s.progSub)}</div>
            </div>
          </div>

          <div class="qp-tel-chart-bar">
            <button type="button" class="btn btn-sm btn-ghost qp-chart-toggle" data-tel-toggle-chart aria-expanded="${telemetryChartExpanded ? "true" : "false"}">${telemetryChartExpanded ? "Hide Chart ▴" : "Live Chart ▾"}</button>
          </div>

          <div class="qp-chart-box ${telemetryChartExpanded ? "" : "hidden"}" data-tel-chart-box>
            <div class="qp-chart-head">
              <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
                <strong data-tel-chart-title>${escapeHtml(s.chartTitle)}</strong>
                <div class="qp-metric-seg" role="group" aria-label="Telemetry chart metric">
                  <button type="button" class="qp-metric-btn ${telemetryChartMetric === "speed" ? "active" : ""}" data-tel-metric="speed">Speed</button>
                  <button type="button" class="qp-metric-btn ${telemetryChartMetric === "ratio" ? "active" : ""}" data-tel-metric="ratio">Est. Size % + Files</button>
                  <button type="button" class="qp-metric-btn ${telemetryChartMetric === "compare" ? "active" : ""}" data-tel-metric="compare">Speed vs Size %</button>
                </div>
              </div>
              <span class="muted tabular-nums" data-tel-chart-legend>${s.chartLegend}</span>
            </div>
            <div data-tel-chart-body>${s.chartBody}</div>
          </div>
        </div>
      </div>
    `;
  }

  function getJobLiveProgress(jobId: string, fallbackProg?: JobProgressEvent | null): JobProgressEvent | null {
    if (fallbackProg && fallbackProg.job_id === jobId) return fallbackProg;
    if (Array.isArray(snapshot?.active_progresses)) {
      const found = snapshot.active_progresses.find((p) => p.job_id === jobId);
      if (found) return found;
    }
    if (snapshot?.active_progress?.job_id === jobId) return snapshot.active_progress;
    return null;
  }

  function getOrderedActiveQueueJobs(queueId: string, jobsOverride?: JobRecord[]): JobRecord[] {
    const pool = jobsOverride || (snapshot?.jobs || []).filter((j) => j.queue_id === queueId);
    const active = pool.filter((j) => ["encoding", "verifying", "publishing"].includes(j.status));
    if (active.length <= 1) return active;
    return [...active].sort((a, b) => {
      const oa = encodeRunOrder.get(a.id);
      const ob = encodeRunOrder.get(b.id);
      if (oa !== undefined && ob !== undefined && oa !== ob) return oa - ob;
      if (oa !== undefined) return -1;
      if (ob !== undefined) return 1;
      const ea = getJobLiveProgress(a.id)?.elapsed_secs ?? 0;
      const eb = getJobLiveProgress(b.id)?.elapsed_secs ?? 0;
      if (Math.abs(eb - ea) > 0.001) return eb - ea;
      if (a.position !== b.position) return a.position - b.position;
      return a.id.localeCompare(b.id);
    });
  }

  function resolveTelemetryTargetJob(queueId: string, jobsOverride?: JobRecord[]): JobRecord | null {
    const running = getOrderedActiveQueueJobs(queueId, jobsOverride);
    if (running.length === 0) {
      telemetrySelectedJobId = null;
      return null;
    }
    if (telemetrySelectedJobId) {
      const selected = running.find((j) => j.id === telemetrySelectedJobId);
      if (selected) return selected;
    }
    telemetrySelectedJobId = running[0].id;
    return running[0];
  }

  function buildTelemetryRunningListHtml(runningJobs: JobRecord[], selectedId: string): string {
    return runningJobs.map((rj) => {
      const rp = getJobLiveProgress(rj.id);
      const dur = rp?.duration_secs || rj.probe?.format?.duration_secs || 0;
      const pct = ["verifying", "publishing"].includes(rj.status)
        ? 99
        : (dur > 0 && rp ? Math.min(100, Math.max(0, (rp.out_time_secs / dur) * 100)) : 0);
      const spd = rp?.speed && rp.speed > 0 ? `${rp.speed.toFixed(2)}x` : "";
      const eta = rp?.eta_secs && rp.eta_secs > 0 ? `ETA ${fmtDuration(rp.eta_secs)}` : "";
      const meta = [`${pct.toFixed(1)}%`, spd, eta].filter(Boolean).join(" · ");
      const activeCls = rj.id === selectedId ? "is-active" : "";
      return `<button type="button" class="qp-tel-running-item ${activeCls}" data-tel-pick-job="${escapeHtml(rj.id)}" title="Inspect ${escapeHtml(jobFileName(rj))}">
        <span class="qp-tel-running-name truncate">${escapeHtml(jobFileName(rj))}</span>
        <span class="qp-tel-running-bar"><span class="qp-tel-running-fill" style="width:${Math.max(3, Math.min(100, pct)).toFixed(1)}%"></span></span>
        <span class="qp-tel-running-meta tabular-nums">${escapeHtml(meta)}</span>
      </button>`;
    }).join("");
  }

  function buildQueueTelemetryHtml(job, prog, history) {
    const targetProg = getJobLiveProgress(job.id, prog);
    const s = computeQueueTelemetryState(job, targetProg, history);
    return s ? buildQueueTelemetryShellHtml(job, s) : "";
  }

  // Keep interactive buttons/KPI cards mounted during live progress ticks so clicks never get dropped mid-flight.
  function patchQueueTelemetryCard(wrap, job, prog, history) {
    if (!wrap || !job) return;
    const targetProg = getJobLiveProgress(job.id, prog);
    const s = computeQueueTelemetryState(job, targetProg, history);
    if (!s) return;
    wrap.classList.remove("hidden");

    const card = wrap.firstElementChild;
    if (!card || card.getAttribute("data-tel-job-id") !== job.id) {
      wrap.innerHTML = buildQueueTelemetryShellHtml(job, s);
      return;
    }

    const runningJobs = getOrderedActiveQueueJobs(job.queue_id);
    const extraCount = Math.max(0, runningJobs.length - 1);
    card.classList.toggle("is-expanded", telemetryDetailsExpanded);
    card.classList.toggle("is-compact", !telemetryDetailsExpanded);
    card.setAttribute("data-tel-running-count", String(runningJobs.length));

    const setText = (sel, text) => {
      const n = queryHtml(card, sel);
      if (n && n.textContent !== text) n.textContent = text;
    };
    setText("[data-tel-status]", statusLabel(job.status));
    setText("[data-tel-elapsed]", s.elapsedText);

    const summaryParts = [s.progMain];
    if (s.speedMain && s.speedMain !== "—") summaryParts.push(s.speedMain);
    const etaMatch = s.progSub.match(/ETA\s+[^·]+/);
    if (etaMatch) summaryParts.push(etaMatch[0].trim());
    if (s.ratioMain && s.ratioMain !== "Estimating…") summaryParts.push(`Est. ${s.ratioMain}`);
    setText("[data-tel-oneliner-stats]", summaryParts.join(" · "));

    const moreBadge = queryHtml(card, "[data-tel-more-badge]");
    if (moreBadge) {
      moreBadge.classList.toggle("hidden", extraCount === 0);
      if (extraCount > 0) {
        const txt = `+${extraCount}`;
        if (moreBadge.textContent !== txt) moreBadge.textContent = txt;
      }
    }

    queryHtmlAll(card, "[data-tel-toggle-details]").forEach((btn) => {
      btn.setAttribute("aria-expanded", telemetryDetailsExpanded ? "true" : "false");
      if (btn.tagName === "BUTTON") {
        const lbl = telemetryDetailsExpanded ? "Hide ▴" : "Details ▾";
        if (btn.textContent !== lbl) btn.textContent = lbl;
      }
    });
    queryHtml(card, "[data-tel-details-body]")?.classList.toggle("hidden", !telemetryDetailsExpanded);

    const runningListEl = queryHtml(card, "[data-tel-running-list]");
    if (runningListEl) {
      runningListEl.classList.toggle("hidden", runningJobs.length <= 1);
      if (telemetryDetailsExpanded && runningJobs.length > 1) {
        const nextHtml = buildTelemetryRunningListHtml(runningJobs, job.id);
        if (runningListEl.innerHTML !== nextHtml) runningListEl.innerHTML = nextHtml;
      }
    }

    const toggleBtn = queryHtml(card, "[data-tel-toggle-chart]");
    if (toggleBtn) {
      const label = telemetryChartExpanded ? "Hide Chart ▴" : "Live Chart ▾";
      if (toggleBtn.textContent !== label) toggleBtn.textContent = label;
      toggleBtn.setAttribute("aria-expanded", telemetryChartExpanded ? "true" : "false");
    }
    queryHtml(card, "[data-tel-chart-box]")?.classList.toggle("hidden", !telemetryChartExpanded);

    const ratioMainEl = queryHtml(card, "[data-tel-ratio-main]");
    if (ratioMainEl) {
      if (ratioMainEl.textContent !== s.ratioMain) ratioMainEl.textContent = s.ratioMain;
      ratioMainEl.classList.toggle("is-warn", Boolean(s.ratioIsLarger));
    }
    const ratioSubEl = queryHtml(card, "[data-tel-ratio-sub]");
    if (ratioSubEl) {
      if (ratioSubEl.textContent !== s.ratioSub) ratioSubEl.textContent = s.ratioSub;
      if (ratioSubEl.title !== s.ratioSub) ratioSubEl.title = s.ratioSub;
      ratioSubEl.classList.toggle("is-warn", Boolean(s.ratioIsLarger));
    }
    setText("[data-tel-out-main]", s.outMain);
    const outSubEl = queryHtml(card, "[data-tel-out-sub]");
    if (outSubEl) {
      if (outSubEl.textContent !== s.outSub) outSubEl.textContent = s.outSub;
      if (outSubEl.title !== s.outSub) outSubEl.title = s.outSub;
    }
    setText("[data-tel-speed-main]", s.speedMain);
    setText("[data-tel-speed-sub]", s.speedSub);
    setText("[data-tel-prog-main]", s.progMain);
    setText("[data-tel-prog-sub]", s.progSub);

    queryHtmlAll(card, ".qp-tel-kpi-btn[data-tel-metric]").forEach((btn) => {
      btn.classList.toggle("is-active", telemetryChartExpanded && btn.getAttribute("data-tel-metric") === telemetryChartMetric);
    });
    queryHtmlAll(card, ".qp-metric-btn[data-tel-metric]").forEach((btn) => {
      btn.classList.toggle("active", btn.getAttribute("data-tel-metric") === telemetryChartMetric);
    });

    setText("[data-tel-chart-title]", s.chartTitle);
    const legendEl = queryHtml(card, "[data-tel-chart-legend]");
    if (legendEl && legendEl.innerHTML !== s.chartLegend) {
      legendEl.innerHTML = s.chartLegend;
    }

    const bodyEl = queryHtml(card, "[data-tel-chart-body]");
    if (bodyEl && bodyEl.innerHTML !== s.chartBody) {
      const prevDistScroll = queryHtml(bodyEl, ".qp-dist-list")?.scrollTop || 0;
      bodyEl.innerHTML = s.chartBody;
      if (prevDistScroll > 0) {
        const nextDist = queryHtml(bodyEl, ".qp-dist-list");
        if (nextDist) nextDist.scrollTop = prevDistScroll;
      }
    }
  }

  function updateQueueTelemetryDom(prog) {
    const wrap = $("qp-telemetry-wrap");
    const aq = activeQueue();
    if (!wrap || !aq || !prog?.queue_id || prog.queue_id !== aq.id) return;
    const targetJob = resolveTelemetryTargetJob(aq.id);
    if (!targetJob) return;
    patchQueueTelemetryCard(wrap, targetJob, getJobLiveProgress(targetJob.id, prog), liveSpeedHistory);
  }

  function updateEncodeProgressDom(progress) {
    if (!progress?.job_id) return;
    const aq = activeQueue();
    if (aq && progress.queue_id === aq.id) {
      updateDualProgressBarsDom(aq, activeQueueJobs(), progress);
    }
    const job = encodeJobsById.get(progress.job_id);
    if (!job || job.status !== "encoding") return;
    updateEncodeProgressRow(job.id, progress, false);
  }

  function updateQueuePageProgressDom(progress) {
    const aq = activeQueue();
    if (aq && progress?.queue_id === aq.id) {
      updateDualProgressBarsDom(aq, activeQueueJobs(), progress);
    }
    updateQueueTelemetryDom(progress);
    if (!progress?.job_id) return;
    const job = queueJobsById.get(progress.job_id);
    if (!job || job.status !== "encoding") return;
    queuePageRowsController?.updateProgress(job.id, buildProgressSummary(progress, true), buildQueueCompressionView(job, progress), buildQueueBitrateDiffView(job, progress));
  }

  function openEnqueueConsentModal(q, resp, jobIds) {
    openModal(
      "Confirm Batch Source Cleanup",
      `<p><strong>Automatic Trash is enabled for "${escapeHtml(q.name)}".</strong> Move ${resp.consent_jobs.length} verified originals (${fmtBytes(resp.consent_total_bytes)}) to OS Trash after full decode verification?</p>`,
      [
        {
          label: "Cancel",
          cls: "btn btn-ghost",
          onClick: closeModal,
        },
        {
          label: "Keep originals (recommended)",
          cls: "btn btn-primary",
          onClick: async () => {
            await invoke("update_queue_settings", {
              queueId: q.id,
              patch: { ...q, cleanup_policy: "keep_originals" },
            });
            closeModal();
            await invoke("enqueue_jobs", { queueId: q.id, jobIds, startNow: true, consentConfirmed: false });
            jobIds.forEach((id) => checkedJobIds.delete(id));
            showToast(`Added ${jobIds.length} video${jobIds.length === 1 ? "" : "s"} to the Encode Queue — processing started.`, "success");
          },
        },
        {
          label: `Trash ${resp.consent_jobs.length} verified originals`,
          cls: "btn btn-danger",
          onClick: async () => {
            closeModal();
            await invoke("enqueue_jobs", { queueId: q.id, jobIds, startNow: true, consentConfirmed: true });
            jobIds.forEach((id) => checkedJobIds.delete(id));
            showToast(`Added ${jobIds.length} video${jobIds.length === 1 ? "" : "s"} to the Encode Queue — processing started.`, "success");
          },
        },
      ]
    );
  }

  function openResumeQueueConsentModal(resp) {
    openModal(
      "Confirm Automatic Cleanup to Resume Queue",
      `<p><strong>Trash after verification is enabled</strong> on ${resp.consent_jobs.length} queued file(s) (${fmtBytes(resp.consent_total_bytes)}).</p>`,
      [
        {
          label: "Cancel",
          cls: "btn btn-ghost",
          onClick: closeModal,
        },
        {
          label: "Confirm & Resume Queue",
          cls: "btn btn-danger",
          onClick: async () => {
            closeModal();
            await invoke("start_all_ready_queues", { consentConfirmed: true });
          },
        },
      ]
    );
  }

  function buildQueuePageRows(q: QueueTab, allQueued: JobRecord[], visibleIds: Set<string>, progress: JobProgressEvent | null, activeSameVideoPath: string | null): QueuePageRow[] {
    const waitIndex = new Map<string, { position: number; total: number }>();
    const waitingByQueue = new Map<string, JobRecord[]>();
    const sameSourceCounts = new Map<string, number>();
    const sameSourcePresets = new Map<string, Set<string>>();
    const replacedBySource = new Map<string, { jobId: string; rank: number }>();
    const pendingBySource = new Map<string, number>();
    for (let i = 0; i < allQueued.length; i++) {
      const job = allQueued[i];
      const sp = (job.source_path || "").trim();
      if (sp) {
        if (["queued", "ready", "probing", "encoding", "verifying", "publishing"].includes(job.status)) {
          pendingBySource.set(sp, (pendingBySource.get(sp) || 0) + 1);
        }
        sameSourceCounts.set(sp, (sameSourceCounts.get(sp) || 0) + 1);
        const recipeKey = job.recipe.family === "remux"
          ? `remux:${job.recipe.container}`
          : `${job.recipe.codec}:${job.recipe.crf}:${job.recipe.container}:${job.recipe.preset_name || ""}`;
        let presets = sameSourcePresets.get(sp);
        if (!presets) {
          presets = new Set<string>();
          sameSourcePresets.set(sp, presets);
        }
        presets.add(recipeKey);
        if (
          job.status === "completed"
          && (job.cleanup_outcome === "trashed" || job.output_mode === "replace_original" || job.destination_path === job.source_path)
          && !replacedBySource.has(sp)
        ) {
          replacedBySource.set(sp, { jobId: job.id, rank: i + 1 });
        }
      }
      if (!["ready", "queued"].includes(job.status)) continue;
      const group = waitingByQueue.get(job.queue_id) || [];
      group.push(job);
      waitingByQueue.set(job.queue_id, group);
    }
    for (const [queueId, jobs] of waitingByQueue) jobs.forEach((job, position) => waitIndex.set(job.id, { position, total: jobs.length }));

    return allQueued.map((job, index) => {
      const info = jobVideoInfo(job);
      const isBusy = ["probing", "encoding", "verifying", "publishing"].includes(job.status);
      const isWaiting = ["ready", "queued"].includes(job.status);
      const isStoppable = isBusy || isWaiting;
      const active = findActiveJobProgress(job.id) || (progress?.job_id === job.id ? progress : null);
      let status = job.status === "completed"
        ? "Done"
        : active ? "Encoding"
          : ["encoding", "verifying", "publishing", "probing"].includes(job.status) ? statusLabel(job.status)
            : isWaiting ? (q.is_paused ? "Paused" : "Queued") : statusLabel(job.status);
      let statusClass = job.status === "completed" ? "ok" : isBusy ? "active" : isWaiting && !q.is_paused ? "active" : "";
      if (!statusClass) {
        const badgeClass = statusBadgeClass(job.status);
        statusClass = badgeClass.includes("warn") ? "warn" : badgeClass.includes("err") ? "err" : badgeClass.includes("ok") ? "ok" : "";
      }

      const actions: QueuePageRow['actions'] = [];
      const overflowActions: QueuePageRow['actions'] = [];
      const canOpenDelta = !String(job.source_path || "").startsWith("mock://") && (
        job.status === "encoding" ||
        (job.status === "completed" && job.cleanup_outcome !== "trashed" && Boolean(job.destination_path) && job.destination_path !== job.source_path) ||
        Boolean(job.staged_path)
      );
      const knownOutBytes = Number(job.output_bytes ?? job.staged_bytes ?? 0);
      const isNoticeablyLarger = job.status === "below_savings_target"
        || (knownOutBytes > 0 && job.input_bytes > 0 && knownOutBytes > job.input_bytes * 1.05)
        || Boolean(active?.est_final_ratio && active.est_final_ratio > 0 && active.est_final_ratio < 0.95);
      const canRetryWithPreset = job.cleanup_outcome !== "trashed"
        && !(job.status === "completed" && job.output_mode === "replace_original" && job.destination_path === job.source_path)
        && !String(job.source_path || "").startsWith("mock://");
      const savedPresetOptions = canRetryWithPreset
        ? [
            ...(snapshot?.named_presets || []).filter((p) => JSON.stringify(p.recipe) !== JSON.stringify(job.recipe)).map((p) => ({
              id: p.id, kind: "preset", name: p.name,
              summary: p.recipe.family === "remux" ? `Remux · ${p.recipe.container.toUpperCase()}` : `${p.recipe.codec.toUpperCase()} CRF ${p.recipe.crf} · ${p.recipe.container.toUpperCase()}`,
            })),
            ...(snapshot?.profiles || []).filter((p) => JSON.stringify(p.recipe) !== JSON.stringify(job.recipe)).map((p) => ({
              id: p.id, kind: "profile", name: p.name,
              summary: p.recipe.family === "remux" ? `Remux · ${p.recipe.container.toUpperCase()}` : `${p.recipe.codec.toUpperCase()} CRF ${p.recipe.crf} · ${p.recipe.container.toUpperCase()}`,
            })),
          ]
        : [];
      const isSuspended = job.status === "encoding" && Boolean(snapshot?.suspended_job_ids?.includes(job.id));
      if (job.status === "encoding" || (job.status === "completed" && canOpenDelta) || (["canceled", "interrupted", "failed"].includes(job.status) && canOpenDelta)) {
        actions.push({ id: "live", label: "Delta", title: "Open Delta Window (Original, Encoded & Delta)", className: "btn btn-sm btn-secondary" });
      }
      if (job.status === "encoding") {
        actions.push({
          id: isSuspended ? "resume-encode" : "suspend-encode",
          label: isSuspended ? "Resume" : "Pause",
          title: isSuspended ? "Resume suspended FFmpeg transcode" : "Temporarily suspend FFmpeg transcode",
          className: isSuspended ? "btn btn-sm btn-replace-warn" : "btn btn-sm btn-secondary",
        });
      }
      if (isStoppable) actions.push({ id: "stop", label: "Stop", title: isBusy ? "Stop this active job" : "Stop and cancel this queued job", className: "btn btn-sm btn-danger-outline" });
      if (job.status !== "completed" && job.status !== "below_savings_target" && job.status !== "listed") {
        overflowActions.push({ id: "requeue", label: "Re-queue with current setup", title: "Add this file back to the Queue with current setup", className: "btn btn-sm btn-secondary" });
      }
      if (job.status === "completed") {
        const canReplaceOrig = job.cleanup_outcome !== "trashed" && Boolean(job.destination_path) && job.destination_path !== job.source_path;
        const siblingSrc = (job.source_path || "").trim();
        const replacedSibling = siblingSrc ? replacedBySource.get(siblingSrc) : undefined;
        const pendingSiblingCount = siblingSrc
          ? Math.max(0, (pendingBySource.get(siblingSrc) || 0) - (isStoppable ? 1 : 0))
          : 0;
        const replaceBlockedTitle = `Finish or stop the other ${pendingSiblingCount} queued variant${pendingSiblingCount === 1 ? "" : "s"} before replacing the original; the source is still in use.`;
        if (canReplaceOrig && replacedSibling && replacedSibling.jobId !== job.id) {
          actions.push({
            id: `jump-replaced:${replacedSibling.jobId}`,
            label: `Replaced #${replacedSibling.rank} ↗`,
            title: `Original was already replaced by #${replacedSibling.rank} — click to jump to and highlight that row`,
            className: "btn btn-sm btn-replace-sibling",
          });
          overflowActions.push({
            id: "replace-orig",
            label: "Replace original with this output…",
            title: pendingSiblingCount > 0 ? replaceBlockedTitle : "Replace the original file with this output even though another encode already replaced it",
            className: "btn btn-sm btn-secondary",
            disabled: pendingSiblingCount > 0,
          });
        } else if (canReplaceOrig) {
          const largerThanOrig = isJobOutputLargerThanOriginal(job);
          actions.push({
            id: "replace-orig",
            label: pendingSiblingCount > 0 ? "Replace after variants finish" : "Replace",
            title: pendingSiblingCount > 0 ? replaceBlockedTitle : largerThanOrig
              ? "Output is larger than the original file — click to confirm replacing original (moves original to Trash)"
              : "Replace original file with this output (moves original to Trash)",
            className: largerThanOrig ? "btn btn-sm btn-replace-warn" : "btn btn-sm btn-replace-active",
            disabled: pendingSiblingCount > 0,
          });
        } else {
          const isReplacedOrig = job.output_mode === "replace_original" || job.destination_path === job.source_path;
          actions.push({ id: "replace-orig", label: "Replaced", title: isReplacedOrig ? "Original file has already been replaced" : "Original file already moved to Trash", className: "btn btn-sm btn-replace-done", disabled: true });
        }
        if (job.source_path && !job.source_path.startsWith("mock://") && job.cleanup_outcome !== "trashed" && job.destination_path !== job.source_path) {
          overflowActions.push({ id: "reveal-source", label: "Reveal Original", title: "Reveal original source file in file manager", className: "btn btn-sm btn-ghost" });
        }
        if (job.destination_path && !job.source_path?.startsWith("mock://")) {
          overflowActions.push({ id: "show", label: "Reveal Output", title: "Reveal encoded output file in file manager", className: "btn btn-sm btn-ghost" });
        }
        overflowActions.push({ id: "requeue", label: "Re-queue with current setup", title: "Re-queue with current setup to compare format/size/time", className: "btn btn-sm btn-secondary" });
        if (jobHasDeletableOutput(job)) {
          overflowActions.push({ id: "delete-output", label: "Delete Output…", title: "Move this encoded output to Trash or delete it permanently (keeps original/replaced file)", className: "btn btn-sm btn-danger-outline" });
        }
        overflowActions.push({ id: "remove", label: "Remove from Queue", title: "Remove from Queue (keeps file in Video List)", className: "btn btn-sm btn-ghost" });
      } else {
        if (job.status === "below_savings_target") {
          actions.push({ id: "requeue", label: "Re-queue", title: "Re-queue with current setup", className: "btn btn-sm btn-secondary" });
        }
        if (isPublishRecoverableJob(job)) {
          if (job.staged_path || job.error_stage === "confirm_replace") overflowActions.push({ id: "compare", label: "Compare Staged", title: "Compare staged output", className: "btn btn-sm btn-secondary" });
          actions.push({ id: "resolve", label: "Resolve…", title: "Resolve staged output", className: "btn btn-sm btn-secondary" });
        } else if (["failed", "interrupted", "canceled", "needs_attention"].includes(job.status)) {
          actions.push({ id: "retry", label: "Retry", title: "Retry this job", className: "btn btn-sm btn-secondary" });
          if (job.status === "failed" && !job.recipe?.tolerant_decode) {
            overflowActions.push({ id: "retry-tolerant", label: "Retry Tolerant (skip corrupt frames)", title: "Retry omitting -xerror and adding -err_detect ignore_err -fflags +discardcorrupt+genpts", className: "btn btn-sm btn-secondary" });
          }
        }
        if (job.source_path && !job.source_path.startsWith("mock://")) {
          overflowActions.push({ id: "reveal-source", label: "Reveal Original", title: "Reveal original source file in file manager", className: "btn btn-sm btn-ghost" });
        }
        if (job.staged_path && !job.source_path?.startsWith("mock://")) {
          overflowActions.push({ id: "open-staged", label: "Reveal Output", title: "Reveal staged output file in file manager", className: "btn btn-sm btn-ghost" });
          overflowActions.push({ id: "delete-output", label: "Delete Partial Output…", title: "Delete the preserved partial file from this stopped encode", className: "btn btn-sm btn-danger-outline" });
        }
        if (!isBusy) {
          if (actions.length >= 1) {
            overflowActions.push({ id: "remove", label: "Remove from Queue", title: "Remove from Queue (keeps file in Video List)", className: "btn btn-sm btn-ghost" });
          } else {
            actions.push({ id: "remove", label: "Remove", title: "Remove from Queue (keeps file in Video List)", className: "btn btn-sm btn-ghost" });
          }
        }
      }

      const presetOverflowItems: QueuePageRow['actions'] = [];
      if (canRetryWithPreset) {
        presetOverflowItems.push({
          id: "retry-preset-pick",
          label: isNoticeablyLarger ? "Retry with Preset (Output Larger)…" : "Retry with Preset…",
          title: "Choose a saved preset or workflow profile to retry this job",
          className: "btn btn-sm btn-secondary",
        });
      }
      for (const opt of savedPresetOptions) {
        presetOverflowItems.push({
          id: `retry-preset:${opt.kind}:${opt.id}`,
          label: `Retry preset: ${opt.name} (${opt.summary})`,
          title: `Retry with saved ${opt.kind} "${opt.name}"`,
          className: "btn btn-sm btn-secondary",
        });
      }
      if (isNoticeablyLarger) overflowActions.unshift(...presetOverflowItems);
      else overflowActions.push(...presetOverflowItems);
      const waiting = waitIndex.get(job.id);
      const recoverable = isPublishRecoverableJob(job);
      const sameCount = recoverable ? allQueued.filter((candidate) => isPublishRecoverableJob(candidate) && errorGroupKey(candidate) === errorGroupKey(job)).length : 0;
      const srcKey = (job.source_path || "").trim();
      const sameSourceCount = srcKey ? (sameSourceCounts.get(srcKey) || 1) : 1;
      const sameSourcePresetCount = srcKey ? (sameSourcePresets.get(srcKey)?.size || 1) : 1;
      return {
        id: job.id, rank: index + 1, visible: visibleIds.has(job.id), checked: queueCheckedIds.has(job.id), selected: job.id === selectedJobId,
        highlighted: queuePageHighlightedJobId === job.id,
        busy: isBusy, canMoveUp: Boolean(waiting && waiting.position > 0), canMoveDown: Boolean(waiting && waiting.position < waiting.total - 1),
        name: jobFileName(job), sourcePath: job.source_path, queueName: q.name,
        mediaSummary: `${info.codec} · ${info.res} · ${info.dur > 0 ? fmtDuration(info.dur) : "—"}`,
        target: (job.recipe.family === "remux" ? `Remux · ${job.recipe.container.toUpperCase()}` : `${job.recipe.codec.toUpperCase()} CRF ${job.recipe.crf}${job.recipe.max_height ? ` · ≤${job.recipe.max_height}p` : ""} · ${job.recipe.container.toUpperCase()}`) + (job.recipe.tolerant_decode ? " · Tolerant" : ""),
        destinationPath: job.destination_path, destinationName: job.destination_path.split(/[/\\]/).pop() || "",
        sourceSize: fmtBytes(job.input_bytes),
        status: isSuspended ? "Suspended" : status,
        statusClass: isSuspended ? "status-pill status-paused" : statusClass,
        jobStatus: job.status,
        sameSourceCount,
        sameSourcePresetCount,
        sameSourceFilterActive: Boolean(activeSameVideoPath && srcKey && activeSameVideoPath === srcKey),
        progress: (active && !isSuspended) ? buildProgressSummary(active, true) : null,
        compression: buildQueueCompressionView(job, active), bitrateDiff: buildQueueBitrateDiffView(job, active), actions, overflowActions,
        error: ((
          ["failed", "needs_attention", "interrupted", "below_savings_target"].includes(job.status)
          || (job.status === "canceled" && job.status_reason !== "Not selected")
        ) && (job.error_message || job.status_reason || job.diagnostics)) ? {
          message: (() => {
            const isFailureOrAttention = ["failed", "needs_attention"].includes(job.status);
            const issueDetails = isFailureOrAttention ? job.plan?.issues?.[0]?.details : undefined;
            const baseMsg = (isFailureOrAttention ? job.error_message : (job.status_reason || job.error_message))
              || (job.status === "canceled" ? "Canceled" : job.status === "below_savings_target" ? "Skipped below savings target" : job.status === "interrupted" ? "Interrupted before completion" : "FFmpeg encode failed");
            return issueDetails && !baseMsg.includes(issueDetails)
              ? `${baseMsg} — ${issueDetails}`
              : baseMsg;
          })(),
          isFailed: job.status === "failed",
          recoverable,
          canRetryTolerant: job.status === "failed" && !recoverable && !job.recipe?.tolerant_decode,
          sameCount,
          diagnostics: job.diagnostics?.trim() ? job.diagnostics.trim().split("\n").slice(-80).join("\n") : null,
          command: job.plan?.printable_command || null,
        } : null,
      };
    });
  }

  function renderTabQueueView(q, tabJobs) {
    const el = $("tab-encode-queue-view");
    if (!el || !q || !snapshot) return;
    const existingTableWrap = queryHtmlAs<HTMLDivElement>(el, "#qp-table-wrap");
    const sameQueueTab = queuePageRowsQueueId === q.id;
    const prevElScrollTop = sameQueueTab ? el.scrollTop : 0;
    const prevElScrollLeft = sameQueueTab ? el.scrollLeft : 0;
    const prevWrapScrollTop = sameQueueTab && existingTableWrap ? existingTableWrap.scrollTop : 0;
    const prevWrapScrollLeft = sameQueueTab && existingTableWrap ? existingTableWrap.scrollLeft : 0;
    const existingTableCount = existingTableWrap ? existingTableWrap.querySelectorAll(":scope > table").length : 0;
    const canPreserveMountedTable = Boolean(
      queuePageRowsController &&
      existingTableWrap &&
      queuePageRowsMountTarget === existingTableWrap &&
      queuePageRowsQueueId === q.id &&
      existingTableCount === 1
    );
    if (queuePageRowsController && !canPreserveMountedTable) {
      unmount(queuePageRowsController);
      queuePageRowsController = null;
      queuePageRowsMountTarget = null;
      queuePageRowsQueueId = null;
    }
    // Keep the Svelte target and its mounted component intact only when reusing the exact live mount.
    if (canPreserveMountedTable) {
      existingTableWrap?.remove();
    }
    persistActiveTabFiltersIfChanged(q);

    const allQueued = (tabJobs || [])
      .filter(isQueuedJob)
      .sort((a, b) => a.position - b.position || a.created_at - b.created_at || a.id.localeCompare(b.id));
    const runOrderByJobId = new Map(allQueued.map((job, index) => [job.id, index + 1] as const));

    if (queuePageSameVideoPath && !allQueued.some((j) => (j.source_path || "").trim() === queuePageSameVideoPath)) {
      queuePageSameVideoPath = null;
    }
    const scopedQueued = queuePageSameVideoPath
      ? allQueued.filter((j) => (j.source_path || "").trim() === queuePageSameVideoPath)
      : allQueued;
    const sameVideoName = queuePageSameVideoPath && scopedQueued.length > 0 ? jobFileName(scopedQueued[0]) : "";

    const activeList = scopedQueued.filter((j) =>
      ["ready", "queued", "probing", "encoding", "verifying", "publishing"].includes(j.status)
    );
    const completedList = scopedQueued.filter((j) => j.status === "completed");
    const replacedSourcePaths = new Set<string>();
    for (const j of allQueued) {
      const sp = (j.source_path || "").trim();
      if (
        sp
        && j.status === "completed"
        && (j.cleanup_outcome === "trashed" || j.output_mode === "replace_original" || j.destination_path === j.source_path)
      ) {
        replacedSourcePaths.add(sp);
      }
    }
    const undecidedList = scopedQueued.filter((j) => {
      const sp = (j.source_path || "").trim();
      if (sp && replacedSourcePaths.has(sp)) return false;
      return (
        (j.status === "completed" && j.cleanup_outcome !== "trashed" && Boolean(j.destination_path) && j.destination_path !== j.source_path)
        || (j.status === "needs_attention" && j.error_stage === "confirm_replace")
      );
    });
    const failedList = scopedQueued.filter((j) =>
      ["failed", "interrupted", "below_savings_target", "needs_attention", "canceled"].includes(j.status)
    );

    const multiCodecGroupMap = new Map<string, JobRecord[]>();
    for (const j of scopedQueued) {
      const sp = (j.source_path || "").trim();
      if (!sp) continue;
      let arr = multiCodecGroupMap.get(sp);
      if (!arr) {
        arr = [];
        multiCodecGroupMap.set(sp, arr);
      }
      arr.push(j);
    }
    const allMultiCodecGroups = Array.from(multiCodecGroupMap.entries())
      .filter(([, jobs]) => jobs.length >= 2)
      .map(([sourcePath, jobs]) => ({
        sourcePath,
        jobs,
        decided: replacedSourcePaths.has(sourcePath),
      }));
    const visibleMultiCodecGroups = multiCodecIncludeDecided
      ? allMultiCodecGroups
      : allMultiCodecGroups.filter((g) => !g.decided);
    const isActionableView = queuePageFilter === "actionable";
    const isMultiCodecView = isActionableView && queuePageActionableSubFilter === "multi_codec";

    const visible = queuePageFilter === "active"
      ? activeList
      : queuePageFilter === "completed"
        ? completedList
        : isActionableView
          ? (isMultiCodecView ? [] : undecidedList)
          : queuePageFilter === "failed"
            ? failedList
            : scopedQueued;

    const removableVisible = visible.filter((j) =>
      !["probing", "encoding", "verifying", "publishing"].includes(j.status)
    );
    const checkedRemovable = allQueued.filter((j) =>
      queueCheckedIds.has(j.id) && !["probing", "encoding", "verifying", "publishing"].includes(j.status)
    );
    const checkedRetryable = checkedRemovable.filter((j) =>
      ["failed", "interrupted", "canceled", "needs_attention"].includes(j.status) && !isPublishRecoverableJob(j)
    );
    const checkedRequeueable = checkedRemovable.filter((j) =>
      ["completed", "below_savings_target", "failed", "interrupted", "canceled", "needs_attention"].includes(j.status)
    );
    const allChecked = removableVisible.length > 0 && removableVisible.every((j) => queueCheckedIds.has(j.id));
    const someChecked = removableVisible.some((j) => queueCheckedIds.has(j.id)) && !allChecked;

    const isEncodingNow = allQueued.find((j) => ["encoding", "verifying", "publishing"].includes(j.status));
    const hasPausedWaiting = Boolean(q.is_paused) && allQueued.some((j) =>
      ["ready", "queued", "interrupted"].includes(j.status)
    );
    const retryableIds = allQueued.filter((j) => ["failed", "interrupted", "canceled", "needs_attention"].includes(j.status) && !isPublishRecoverableJob(j)).map((j) => j.id);
    const allRecoverable = allQueued.filter(isPublishRecoverableJob);
    const checkedRecoverable = checkedRemovable.filter(isPublishRecoverableJob);
    const checkedErrKeys = new Set(checkedRemovable.filter((j) => j.error_message).map(errorGroupKey));
    const sameIssueExpandable = checkedErrKeys.size > 0
      ? allQueued.filter((j) => j.error_message && checkedErrKeys.has(errorGroupKey(j)) && !queueCheckedIds.has(j.id) && !["probing", "encoding", "verifying", "publishing"].includes(j.status))
      : [];
    const finishedIds = allQueued.filter((j) => ["completed", "below_savings_target", "canceled"].includes(j.status)).map((j) => j.id);
    const activeProg = snapshot.active_progress && snapshot.active_progress.queue_id === q.id
      ? snapshot.active_progress
      : null;
    const curParallel = Math.max(1, Math.min(8, Number(snapshot.parallel_encode_limit ?? 1)));
    const parallelOpts = [1, 2, 3, 4, 6, 8];
    if (!parallelOpts.includes(curParallel)) {
      parallelOpts.push(curParallel);
      parallelOpts.sort((a, b) => a - b);
    }
    const curParallelLabel = `${curParallel} parallel`;
    const prioShortLabel = q.priority === "normal" ? "Normal CPU" : q.priority === "below_normal" ? "Quiet CPU" : "Low CPU";

    el.innerHTML = `
      <div class="queue-page-header">
        <div class="queue-page-header-left">
          <div class="qp-filter-tabs" role="tablist" aria-label="Filter queued jobs">
            <button type="button" class="qp-filter-tab ${queuePageFilter === "all" ? "active" : ""}" data-qp-flt="all">All <span class="qp-filter-cnt tabular-nums">${scopedQueued.length}</span></button>
            <button type="button" class="qp-filter-tab ${queuePageFilter === "active" ? "active" : ""}" data-qp-flt="active">Active <span class="qp-filter-cnt tabular-nums">${activeList.length}</span></button>
            <button type="button" class="qp-filter-tab ${queuePageFilter === "completed" ? "active" : ""}" data-qp-flt="completed">Done <span class="qp-filter-cnt tabular-nums">${completedList.length}</span></button>
            <button type="button" class="qp-filter-tab ${isActionableView ? "active" : ""}" data-qp-flt="actionable" title="Items awaiting your keep/replace decision or multi-codec comparison">Actionable <span class="qp-filter-cnt tabular-nums">${undecidedList.length}</span></button>
            <button type="button" class="qp-filter-tab ${queuePageFilter === "failed" ? "active" : ""}" data-qp-flt="failed">Stopped <span class="qp-filter-cnt tabular-nums ${failedList.length > 0 ? "is-warn" : ""}">${failedList.length}</span></button>
          </div>
          ${queuePageSameVideoPath ? `<button type="button" id="qp-clear-same-video" class="qp-same-video-chip" title="Showing only encodes of ${escapeHtml(sameVideoName)} — click to show all"><svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polygon points="12 2 2 7 12 12 22 7 12 2"/><polyline points="2 17 12 22 22 17"/><polyline points="2 12 12 17 22 12"/></svg><span class="truncate">${escapeHtml(sameVideoName)}</span><span class="tabular-nums">(${scopedQueued.length})</span><span class="qp-same-video-chip-x" aria-hidden="true">×</span></button>` : ""}
        </div>
        <div class="queue-page-header-right">
          <button type="button" id="qp-group-source-btn" class="btn btn-sm btn-secondary ${queuePageGroupBySource ? "active" : ""}" aria-pressed="${queuePageGroupBySource}" title="Group queue rows by full source file path; ranks keep execution order">Group by file</button>
          <div class="qp-row-menu-wrap">
            <button type="button" id="qp-perf-btn" class="btn btn-sm btn-secondary qp-perf-trigger ${qpPerfMenuOpen ? "active" : ""}" aria-haspopup="menu" aria-expanded="${qpPerfMenuOpen}" title="Parallel encodes and CPU priority">
              <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><line x1="21" x2="14" y1="4" y2="4"/><line x1="10" x2="3" y1="4" y2="4"/><line x1="21" x2="12" y1="12" y2="12"/><line x1="8" x2="3" y1="12" y2="12"/><line x1="21" x2="16" y1="20" y2="20"/><line x1="12" x2="3" y1="20" y2="20"/><line x1="14" x2="14" y1="2" y2="6"/><line x1="8" x2="8" y1="10" y2="14"/><line x1="16" x2="16" y1="18" y2="22"/></svg>
              <span class="tabular-nums" style="font-weight:600;">${curParallelLabel}</span>
              <span class="qp-perf-dot" aria-hidden="true">·</span>
              <span class="muted">${prioShortLabel}</span>
              <svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="6 9 12 15 18 9"/></svg>
            </button>
            <div id="qp-perf-menu" class="qp-row-menu qp-perf-menu ${qpPerfMenuOpen ? "" : "hidden"}" role="menu">
              <div class="qp-perf-section-label">Parallel Encodes</div>
              <div class="qp-perf-section-hint">Each encode uses multiple CPU cores</div>
              ${parallelOpts.map((count) => {
                const active = curParallel === count;
                const lbl = count === 1 ? "1 parallel (Default)" : `${count} in parallel`;
                return `<button type="button" class="qp-row-menu-item qp-prio-opt ${active ? "active" : ""}" data-qp-par="${count}" role="menuitemradio" aria-checked="${active}"><span>${lbl}</span><span class="qp-prio-chk">${active ? "✓" : ""}</span></button>`;
              }).join("")}
              <div class="enc-actions-menu-sep" role="separator"></div>
              <div class="qp-perf-section-label">CPU Priority</div>
              <button type="button" class="qp-row-menu-item qp-prio-opt ${q.priority === "background" ? "active" : ""}" data-qp-prio="background" role="menuitemradio" aria-checked="${q.priority === "background"}"><span>Low CPU (Background)</span><span class="qp-prio-chk">${q.priority === "background" ? "✓" : ""}</span></button>
              <button type="button" class="qp-row-menu-item qp-prio-opt ${q.priority === "below_normal" ? "active" : ""}" data-qp-prio="below_normal" role="menuitemradio" aria-checked="${q.priority === "below_normal"}"><span>Quiet CPU (Below Normal)</span><span class="qp-prio-chk">${q.priority === "below_normal" ? "✓" : ""}</span></button>
              <button type="button" class="qp-row-menu-item qp-prio-opt ${q.priority === "normal" ? "active" : ""}" data-qp-prio="normal" role="menuitemradio" aria-checked="${q.priority === "normal"}"><span>Normal CPU (Full Speed)</span><span class="qp-prio-chk">${q.priority === "normal" ? "✓" : ""}</span></button>
            </div>
          </div>
          <div class="qp-row-menu-wrap">
            <button type="button" id="qp-cols-btn" class="btn btn-sm btn-secondary metric-bar-trigger ${qpColsMenuOpen ? "active" : ""}" aria-haspopup="menu" aria-expanded="${qpColsMenuOpen}" aria-label="Configure visible queue table columns" title="Configure visible queue table columns"><svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="3" width="18" height="18" rx="2"/><line x1="12" y1="3" x2="12" y2="21"/></svg><svg width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="6 9 12 15 18 9"/></svg></button>
            <div id="qp-cols-menu" class="qp-row-menu ${qpColsMenuOpen ? "" : "hidden"}" role="menu">
              <button type="button" class="qp-row-menu-item ${queueTableCols.rank ? "active" : ""}" data-qp-col="rank" role="menuitemcheckbox" aria-checked="${queueTableCols.rank}">${queueTableCols.rank ? "✓ " : "   "}Row #</button>
              <button type="button" class="qp-row-menu-item ${queueTableCols.recipe ? "active" : ""}" data-qp-col="recipe" role="menuitemcheckbox" aria-checked="${queueTableCols.recipe}">${queueTableCols.recipe ? "✓ " : "   "}Target Recipe</button>
              <button type="button" class="qp-row-menu-item ${queueTableCols.source ? "active" : ""}" data-qp-col="source" role="menuitemcheckbox" aria-checked="${queueTableCols.source}">${queueTableCols.source ? "✓ " : "   "}Source</button>
              <button type="button" class="qp-row-menu-item ${queueTableCols.compression ? "active" : ""}" data-qp-col="compression" role="menuitemcheckbox" aria-checked="${queueTableCols.compression}">${queueTableCols.compression ? "✓ " : "   "}Compression &amp; Output</button>
              <button type="button" class="qp-row-menu-item ${queueTableCols.bitrate ? "active" : ""}" data-qp-col="bitrate" role="menuitemcheckbox" aria-checked="${queueTableCols.bitrate}">${queueTableCols.bitrate ? "✓ " : "   "}Bitrate Δ</button>
              <button type="button" class="qp-row-menu-item ${queueTableCols.status ? "active" : ""}" data-qp-col="status" role="menuitemcheckbox" aria-checked="${queueTableCols.status}">${queueTableCols.status ? "✓ " : "   "}Status</button>
              <div class="enc-actions-menu-sep" role="separator"></div>
              <button type="button" id="qp-reset-col-widths" class="qp-row-menu-item" role="menuitem">Reset Column Widths</button>
            </div>
          </div>
          ${checkedRecoverable.length === 0 && allRecoverable.length > 1 ? `<button type="button" id="qp-resolve-all" class="btn btn-sm btn-primary">Resolve All (${allRecoverable.length})…</button>` : ""}
          ${retryableIds.length > 0 ? `<button type="button" id="qp-retry-all" class="btn btn-sm ${checkedRecoverable.length === 0 && allRecoverable.length > 1 ? "btn-secondary" : "btn-primary"}"><svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 12a9 9 0 1 0 3-6.7L3 8"/><path d="M3 3v5h5"/></svg><span>Retry Failed (${retryableIds.length})</span></button>` : ""}
          <div class="qp-row-menu-wrap">
            <button type="button" id="qp-more-btn" class="btn btn-sm btn-secondary qp-hamburger-btn ${qpMoreMenuOpen ? "active" : ""}" aria-haspopup="menu" aria-expanded="${qpMoreMenuOpen}" aria-label="Queue actions" title="Queue actions">
              <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><line x1="4" y1="7" x2="20" y2="7"/><line x1="4" y1="12" x2="20" y2="12"/><line x1="4" y1="17" x2="20" y2="17"/></svg>
            </button>
            <div id="qp-more-menu" class="qp-row-menu ${qpMoreMenuOpen ? "" : "hidden"}" role="menu">
              <button type="button" id="qp-clear-finished" class="qp-row-menu-item" role="menuitem" ${finishedIds.length === 0 ? 'disabled title="No finished jobs to clear"' : 'title="Remove finished jobs from Queue"'}>Clear Finished (${finishedIds.length})</button>
            </div>
          </div>
        </div>
      </div>

      ${isActionableView ? (() => {
        const decidedUnusedJobs = allMultiCodecGroups
          .filter((g) => g.decided)
          .flatMap((g) => g.jobs.filter(jobHasDeletableOutput));
        return `
        <div class="qp-actionable-subbar" role="group" aria-label="Actionable filter">
          <div class="qp-actionable-seg" role="tablist" aria-label="Actionable view">
            <button type="button" class="qp-actionable-pill ${!isMultiCodecView ? "active" : ""}" data-qp-act-sub="undecided" role="tab" aria-selected="${!isMultiCodecView}" title="Completed encodes awaiting your keep/replace decision">Undecided <span class="qp-filter-cnt tabular-nums">${undecidedList.length}</span></button>
            <button type="button" class="qp-actionable-pill ${isMultiCodecView ? "active" : ""}" data-qp-act-sub="multi_codec" role="tab" aria-selected="${isMultiCodecView}" title="Compare multiple encoding presets for the same file and pick one to replace">Multiple Codec <span class="qp-filter-cnt tabular-nums">${visibleMultiCodecGroups.length}</span></button>
          </div>
          ${isMultiCodecView ? `<div class="inline-row" style="gap:10px;align-items:center;">${decidedUnusedJobs.length > 0 ? `<button type="button" id="qp-mc-clean-all-unused" class="btn btn-sm btn-danger-outline" title="Delete all unused sibling outputs for videos that already have a decided replacement">Clean Up Unused Outputs (${decidedUnusedJobs.length})…</button>` : ""}<label class="qp-mc-toggle" title="Show or hide files that have already been replaced"><input type="checkbox" id="qp-mc-include-decided" class="switch-chk" ${multiCodecIncludeDecided ? "checked" : ""} /><span>Include decided</span></label></div>` : ""}
        </div>
      `;
      })() : ""}

      ${(() => { const telJob = resolveTelemetryTargetJob(q.id, allQueued); return telJob ? `<div id="qp-telemetry-wrap">${buildQueueTelemetryHtml(telJob, getJobLiveProgress(telJob.id, activeProg), liveSpeedHistory)}</div>` : `<div id="qp-telemetry-wrap" class="hidden"></div>`; })()}

      ${checkedRemovable.length > 0 ? `
        <div class="qp-selection-bar">
          <span class="tabular-nums" style="font-size:12px;font-weight:600;">${checkedRemovable.length} selected</span>
          <div class="inline-row" style="gap:6px;flex-wrap:wrap;">
            ${sameIssueExpandable.length > 0 ? `<button type="button" id="qp-sel-same-err" class="btn btn-sm btn-secondary">Select +${sameIssueExpandable.length} Same Error</button>` : ""}
            ${checkedRecoverable.length > 0 ? `<button type="button" id="qp-batch-resolve" class="btn btn-sm btn-primary">Batch Resolve (${checkedRecoverable.length})…</button>` : ""}
            ${checkedRetryable.length > 0 ? `<button type="button" id="qp-retry-checked" class="btn btn-sm ${checkedRecoverable.length > 0 ? "btn-secondary" : "btn-primary"}" title="Retry checked failed/interrupted items">Retry Failed (${checkedRetryable.length})</button>` : ""}
            ${checkedRequeueable.length > 0 ? `<button type="button" id="qp-requeue-checked" class="btn btn-sm btn-secondary" title="Restart checked items using the current Queue Setup">Restart (${checkedRequeueable.length})</button>` : ""}
            <button type="button" id="qp-remove-checked" class="btn btn-sm btn-danger-outline">Remove ${checkedRemovable.length} from Queue</button>
            <button type="button" id="qp-clear-checked" class="btn btn-sm btn-ghost">Clear</button>
          </div>
        </div>
      ` : ""}

      ${isMultiCodecView ? (visibleMultiCodecGroups.length === 0 ? `
        <div class="queue-empty-box">
          <strong>${allMultiCodecGroups.length === 0 ? "No files with multiple codecs yet" : "All multiple-codec files are decided"}</strong>
          <p class="muted" style="font-size:12px;margin:6px 0 12px;">${allMultiCodecGroups.length === 0 ? "Re-queue a video with a different encoding setup to compare its outputs side-by-side here." : "Turn on \"Include decided\" above to view files you have already replaced."}</p>
          ${allMultiCodecGroups.length > 0 && !multiCodecIncludeDecided ? `<button type="button" id="qp-mc-show-decided" class="btn btn-sm btn-secondary">Include decided (${allMultiCodecGroups.length})</button>` : ""}
        </div>
      ` : `<div id="qp-mc-list" class="mc-groups-list">${visibleMultiCodecGroups.map((group) => {
        const first = group.jobs[0];
        const info = jobVideoInfo(first);
        const srcMetaParts = [info.codec, info.res !== "—" ? info.res : "", fmtBytes(first.input_bytes)].filter(Boolean);
        const rowsHtml = group.jobs.map((job) => {
          const hasPendingSibling = group.jobs.some((candidate) => candidate.id !== job.id && ["queued", "ready", "probing", "encoding", "verifying", "publishing"].includes(candidate.status));
          const rec = job.recipe || q.recipe;
          const recipeBase = rec.family === "remux"
            ? `Remux · ${(rec.container || "mp4").toUpperCase()}`
            : `${(rec.codec || "hevc").toUpperCase()} CRF ${rec.crf ?? 24} · ${rec.variant || "balanced"} · ${rec.effort || "default"}${rec.max_height ? ` · ≤${rec.max_height}p` : ""} · ${(rec.container || "mp4").toUpperCase()}`;
          const recipeLabel = rec.preset_name ? `${recipeBase} · ${rec.preset_name}` : recipeBase;
          const destName = (job.destination_path || "").split(/[\\/]/).pop() || "";
          const outBytes = knownJobOutputBytes(job);
          const isLarger = isJobOutputLargerThanOriginal(job);
          const timeStr = fmtEncodeTime(job);
          const isThisReplaced = job.status === "completed" && (job.cleanup_outcome === "trashed" || job.output_mode === "replace_original" || job.destination_path === job.source_path);
          const canReplace = job.status === "completed" && !isThisReplaced && Boolean(job.destination_path) && job.destination_path !== job.source_path;
          const outHtml = job.status === "completed" && outBytes > 0
            ? `<div class="mc-format-out tabular-nums ${isLarger ? "is-warn" : "is-ok"}">Done · ${escapeHtml(fmtRatio(job.input_bytes, outBytes))}</div><div class="mc-format-sub tabular-nums">Out ${escapeHtml(fmtBytes(outBytes))}${timeStr ? ` · ${escapeHtml(timeStr)}` : ""}</div>`
            : `<span class="badge ${statusBadgeClass(job.status)}">${escapeHtml(statusLabel(job.status))}</span>`;
          const replaceBtnHtml = job.status !== "completed"
            ? ""
            : isThisReplaced
              ? `<button type="button" class="btn btn-sm btn-replace-done" disabled title="This version replaced the original">Replaced</button>`
              : canReplace && hasPendingSibling
                ? `<button type="button" class="btn btn-sm btn-secondary" disabled title="Finish or stop queued variants before replacing the source">Replace after variants finish</button>`
              : canReplace
                ? `<button type="button" class="btn btn-sm ${isLarger ? "btn-replace-warn" : group.decided ? "btn-secondary" : "btn-replace-active"}" data-mc-act="replace" data-mc-job="${escapeHtml(job.id)}" title="${isLarger ? "Output is larger than the original file — click to confirm replacing original" : group.decided ? "Replace with this version instead" : "Replace original file with this output (moves original to Trash)"}">${group.decided ? "Use This" : "Replace"}</button>`
                : "";
          const showBtnHtml = job.status === "completed" && job.destination_path
            ? `<button type="button" class="btn btn-sm btn-secondary" data-mc-act="show" data-mc-job="${escapeHtml(job.id)}" title="Reveal encoded output in file manager">Show Output</button>`
            : "";
          return `
            <div class="mc-format-row ${job.id === selectedJobId ? "selected" : ""}" data-mc-select="${escapeHtml(job.id)}">
              <div class="mc-format-col">
                <div class="mc-format-recipe truncate"><span class="mc-format-order tabular-nums">#${runOrderByJobId.get(job.id) ?? "—"}</span> ${escapeHtml(recipeLabel)}</div>
                ${destName ? `<div class="mc-format-sub truncate" title="${escapeHtml(destName)}">→ ${escapeHtml(destName)}</div>` : ""}
              </div>
              <div class="mc-format-col">${outHtml}</div>
              <div class="mc-format-actions">${showBtnHtml}${replaceBtnHtml}</div>
            </div>
          `;
        }).join("");
        const unusedInGroup = group.decided ? group.jobs.filter(jobHasDeletableOutput) : [];
        const unusedBytes = unusedInGroup.reduce((acc, j) => acc + deletableOutputBytes(j), 0);
        return `
          <div class="mc-group-box">
            <div class="mc-group-head">
              <div class="mc-group-title-wrap">
                <span class="mc-group-title truncate" title="${escapeHtml(first.source_path)}">${escapeHtml(jobFileName(first))}</span>
                <span class="mc-group-meta tabular-nums">${escapeHtml(srcMetaParts.join(" · "))}</span>
              </div>
              <div class="inline-row" style="gap:6px;align-items:center;">
                ${unusedInGroup.length > 0 ? `<button type="button" class="btn btn-sm btn-danger-outline" data-mc-clean-group="${escapeHtml(group.sourcePath)}" title="Delete ${unusedInGroup.length} unused sibling output(s) (${escapeHtml(fmtBytes(unusedBytes))}) while keeping your decided replacement">Clean Up ${unusedInGroup.length} Unused (${escapeHtml(fmtBytes(unusedBytes))})…</button>` : ""}
                ${group.decided ? `<span class="badge badge-ok">Decided</span>` : ""}
              </div>
            </div>
            ${rowsHtml}
          </div>
        `;
      }).join("")}</div>`) : `
      ${visible.length === 0 ? `
        <div class="queue-empty-box">
          <strong>${allQueued.length === 0 ? "This tab's Queue is empty" : "No queued items match this filter"}</strong>
          <p class="muted" style="font-size:12px;margin:6px 0 12px;">${allQueued.length === 0 ? "Select videos in this tab's Video List and click \"Add to Queue\" — they enter here and begin processing right away." : "Switch filter pills above to inspect other queued items."}</p>
          ${allQueued.length === 0 ? `<button type="button" id="qp-empty-back" class="btn btn-sm btn-primary">Browse Videos in This Tab</button>` : ""}
        </div>
      ` : ""}
      ${visible.length > 0 ? `<div id="qp-table-wrap" class="transcode-table-wrap"></div>` : ""}`}
    `;

    const tableWrapSlot = queryHtmlAs<HTMLDivElement>(el, "#qp-table-wrap");
    if (canPreserveMountedTable && existingTableWrap && tableWrapSlot) {
      tableWrapSlot.replaceWith(existingTableWrap);
    }
    const wrap = tableWrapSlot ? (canPreserveMountedTable && existingTableWrap ? existingTableWrap : tableWrapSlot) : null;

    if (!el.dataset.telBound) {
      el.dataset.telBound = "1";
      el.addEventListener("click", (ev) => {
        const detailsBtn = asElement(ev.target)?.closest("[data-tel-toggle-details]");
        const pickBtn = asElement(ev.target)?.closest("[data-tel-pick-job]");
        const toggleBtn = asElement(ev.target)?.closest("[data-tel-toggle-chart]");
        const metricBtn = asElement(ev.target)?.closest("[data-tel-metric]");
        if (!detailsBtn && !pickBtn && !toggleBtn && !metricBtn) return;
        if (pickBtn) {
          const jid = pickBtn.getAttribute("data-tel-pick-job");
          if (jid) telemetrySelectedJobId = jid;
        } else if (detailsBtn) {
          telemetryDetailsExpanded = !telemetryDetailsExpanded;
        } else if (toggleBtn) {
          telemetryChartExpanded = !telemetryChartExpanded;
        } else if (metricBtn) {
          const nextMetric = metricBtn.getAttribute("data-tel-metric");
          if (!nextMetric || !["speed", "ratio", "compare"].includes(nextMetric)) return;
          if (metricBtn.classList.contains("qp-tel-kpi-btn") && telemetryChartExpanded && telemetryChartMetric === nextMetric) {
            telemetryChartExpanded = false;
          } else {
            telemetryChartMetric = nextMetric;
            telemetryChartExpanded = true;
          }
        }
        const aq = activeQueue();
        const aJob = aq ? resolveTelemetryTargetJob(aq.id) : null;
        if (aJob) {
          const wrap = $("qp-telemetry-wrap");
          if (wrap) patchQueueTelemetryCard(wrap, aJob, getJobLiveProgress(aJob.id), liveSpeedHistory);
        }
      });
    }

    wireDualProgressCardActions(el, q, tabJobs, activeProg);

    queryHtml(el, "#qp-back-videos")?.addEventListener("click", () => {
      setActiveEncodeSubView(q, "list");
      renderWorkspace();
      renderActionBar();
    });
    queryHtml(el, "#qp-empty-back")?.addEventListener("click", () => {
      setActiveEncodeSubView(q, "list");
      renderWorkspace();
      renderActionBar();
    });
    queryHtmlAll(el, "[data-qp-flt]").forEach((b) => {
      b.onclick = () => {
        const nextFilter = b.getAttribute("data-qp-flt");
        if (!isOneOf(nextFilter, ["all", "active", "completed", "actionable", "failed"])) return;
        queuePageFilter = nextFilter;
        persistActiveTabFiltersIfChanged(q);
        renderTabQueueView(q, tabJobs);
      };
    });
    queryHtml(el, "#qp-group-source-btn")?.addEventListener("click", () => {
      queuePageGroupBySource = !queuePageGroupBySource;
      persistActiveTabFiltersIfChanged(q);
      renderTabQueueView(q, tabJobs);
    });
    queryHtmlAll(el, "[data-qp-act-sub]").forEach((b) => {
      b.onclick = () => {
        const nextSub = b.getAttribute("data-qp-act-sub");
        if (!isOneOf(nextSub, ["undecided", "multi_codec"])) return;
        queuePageActionableSubFilter = nextSub;
        persistActiveTabFiltersIfChanged(q);
        renderTabQueueView(q, tabJobs);
      };
    });
    queryHtml(el, "#qp-mc-include-decided")?.addEventListener("change", (ev) => {
      multiCodecIncludeDecided = controlChecked(ev);
      renderTabQueueView(q, tabJobs);
    });
    queryHtml(el, "#qp-mc-show-decided")?.addEventListener("click", () => {
      multiCodecIncludeDecided = true;
      renderTabQueueView(q, tabJobs);
    });
    queryHtml(el, "#qp-mc-clean-all-unused")?.addEventListener("click", () => {
      const unusedAll = allMultiCodecGroups
        .filter((g) => g.decided)
        .flatMap((g) => g.jobs.filter(jobHasDeletableOutput));
      confirmAndDeleteJobOutputs(unusedAll, "Clean Up All Unused Outputs");
    });
    const mcListEl = queryHtml(el, "#qp-mc-list");
    if (mcListEl) {
      const byId = new Map<string, JobRecord>(allQueued.map((j) => [j.id, j]));
      mcListEl.addEventListener("click", (ev) => {
        const target = asElement(ev.target);
        const cleanGroupBtn = target?.closest<HTMLButtonElement>("[data-mc-clean-group]");
        if (cleanGroupBtn) {
          ev.stopPropagation();
          const srcKey = cleanGroupBtn.getAttribute("data-mc-clean-group") || "";
          const grp = allMultiCodecGroups.find((g) => g.sourcePath === srcKey);
          if (grp) {
            confirmAndDeleteJobOutputs(grp.jobs.filter(jobHasDeletableOutput), "Clean Up Unused Outputs");
          }
          return;
        }
        const actBtn = target?.closest<HTMLButtonElement>("[data-mc-act]");
        if (actBtn) {
          ev.stopPropagation();
          const act = actBtn.getAttribute("data-mc-act");
          const jid = actBtn.getAttribute("data-mc-job") || "";
          const job = byId.get(jid);
          if (!job) return;
          if (act === "show") {
            void invoke("reveal_output", { path: job.destination_path });
          } else if (act === "replace") {
            void replaceOriginalWithCompletedJob(job);
          }
          return;
        }
        const rowEl = target?.closest<HTMLElement>("[data-mc-select]");
        if (rowEl) {
          const jid = rowEl.getAttribute("data-mc-select");
          if (jid) {
            selectedJobId = jid;
            sidebarMode = "job";
            sidebarOpen = true;
            renderSidebar();
            renderTabQueueView(q, tabJobs);
          }
        }
      });
    }
    queryHtml(el, "#qp-clear-same-video")?.addEventListener("click", () => {
      queuePageSameVideoPath = null;
      renderTabQueueView(q, tabJobs);
    });
    const closeAllQpMenus = () => {
      qpPerfMenuOpen = false;
      qpColsMenuOpen = false;
      qpMoreMenuOpen = false;
      queryHtml(el, "#qp-perf-menu")?.classList.add("hidden");
      queryHtml(el, "#qp-perf-btn")?.classList.remove("active");
      queryHtml(el, "#qp-perf-btn")?.setAttribute("aria-expanded", "false");
      queryHtml(el, "#qp-cols-menu")?.classList.add("hidden");
      queryHtml(el, "#qp-cols-btn")?.classList.remove("active");
      queryHtml(el, "#qp-cols-btn")?.setAttribute("aria-expanded", "false");
      queryHtml(el, "#qp-more-menu")?.classList.add("hidden");
      queryHtml(el, "#qp-more-btn")?.classList.remove("active");
      queryHtml(el, "#qp-more-btn")?.setAttribute("aria-expanded", "false");
    };
    if (!el.dataset.qpMenuBound) {
      el.dataset.qpMenuBound = "1";
      document.addEventListener("click", (ev) => {
        if (!qpPerfMenuOpen && !qpColsMenuOpen && !qpMoreMenuOpen) return;
        const t = asElement(ev.target);
        if (t?.closest("#qp-perf-btn, #qp-perf-menu, #qp-cols-btn, #qp-cols-menu, #qp-more-btn, #qp-more-menu")) return;
        closeAllQpMenus();
      });
      document.addEventListener("keydown", (ev) => {
        if (ev.key !== "Escape" || (!qpPerfMenuOpen && !qpColsMenuOpen && !qpMoreMenuOpen)) return;
        closeAllQpMenus();
      });
    }
    queryHtml(el, "#qp-perf-btn")?.addEventListener("click", (ev) => {
      ev.stopPropagation();
      const next = !qpPerfMenuOpen;
      closeAllQpMenus();
      qpPerfMenuOpen = next;
      queryHtml(el, "#qp-perf-menu")?.classList.toggle("hidden", !qpPerfMenuOpen);
      queryHtml(el, "#qp-perf-btn")?.classList.toggle("active", qpPerfMenuOpen);
      queryHtml(el, "#qp-perf-btn")?.setAttribute("aria-expanded", String(qpPerfMenuOpen));
    });
    queryHtml(el, "#qp-cols-btn")?.addEventListener("click", (ev) => {
      ev.stopPropagation();
      const next = !qpColsMenuOpen;
      closeAllQpMenus();
      qpColsMenuOpen = next;
      queryHtml(el, "#qp-cols-menu")?.classList.toggle("hidden", !qpColsMenuOpen);
      queryHtml(el, "#qp-cols-btn")?.classList.toggle("active", qpColsMenuOpen);
      queryHtml(el, "#qp-cols-btn")?.setAttribute("aria-expanded", String(qpColsMenuOpen));
    });
    queryHtmlAll(el, "[data-qp-col]").forEach((btn) => {
      btn.addEventListener("click", (ev) => {
        ev.stopPropagation();
        const key = btn.getAttribute("data-qp-col") as keyof QueuePageVisibleCols | null;
        if (!key) return;
        queueTableCols = { ...queueTableCols, [key]: !queueTableCols[key] };
        try { localStorage.setItem("ms_queue_table_cols", JSON.stringify(queueTableCols)); } catch {}
        renderTabQueueView(q, tabJobs);
      });
    });
    queryHtml(el, "#qp-reset-col-widths")?.addEventListener("click", (ev) => {
      ev.stopPropagation();
      queueColWidths = { ...QUEUE_COL_DEFAULTS };
      saveColWidths("ms_queue_col_widths_v8", queueColWidths);
      queuePageRowsColsSig = null;
      closeAllQpMenus();
      renderTabQueueView(q, tabJobs);
    });
    queryHtml(el, "#qp-more-btn")?.addEventListener("click", (ev) => {
      ev.stopPropagation();
      const next = !qpMoreMenuOpen;
      closeAllQpMenus();
      qpMoreMenuOpen = next;
      queryHtml(el, "#qp-more-menu")?.classList.toggle("hidden", !qpMoreMenuOpen);
      queryHtml(el, "#qp-more-btn")?.classList.toggle("active", qpMoreMenuOpen);
      queryHtml(el, "#qp-more-btn")?.setAttribute("aria-expanded", String(qpMoreMenuOpen));
    });
    queryHtmlAll(el, "[data-qp-par]").forEach((btn) => {
      btn.addEventListener("click", async (ev) => {
        ev.stopPropagation();
        const limit = Number(btn.getAttribute("data-qp-par"));
        if (!Number.isFinite(limit) || limit < 1 || limit > 8) return;
        qpPerfMenuOpen = false;
        if (limit === curParallel) {
          queryHtml(el, "#qp-perf-menu")?.classList.add("hidden");
          queryHtml(el, "#qp-perf-btn")?.classList.remove("active");
          queryHtml(el, "#qp-perf-btn")?.setAttribute("aria-expanded", "false");
          return;
        }
        await invoke("set_parallel_encode_limit", { limit });
        await refreshSnapshot();
        showToast(
          limit === 1 ? "Parallel encodes set to 1." : `Parallel encodes set to ${limit}.`,
          "success"
        );
      });
    });
    queryHtmlAll(el, "[data-qp-prio]").forEach((btn) => {
      btn.addEventListener("click", async (ev) => {
        ev.stopPropagation();
        const nextPrio = btn.getAttribute("data-qp-prio");
        if (!isOneOf(nextPrio, ["background", "below_normal", "normal"])) return;
        qpPerfMenuOpen = false;
        await patchActiveQueueSettings((p) => { p.priority = nextPrio; });
        const labels = { background: "Low CPU (Background)", below_normal: "Quiet CPU (Below Normal)", normal: "Normal CPU (Full Speed)" };
        showToast(`Queue CPU priority set to ${labels[nextPrio] || nextPrio}.`, "info");
      });
    });
    queryHtml(el, "#qp-resume")?.addEventListener("click", () => {
      void resumeQueueWithConsent(q);
    });
    let qpBatchBusy = false;
    queryHtml(el, "#qp-pause")?.addEventListener("click", () => {
      if (isEncodingNow) invoke("pause_after_current", { queueId: isEncodingNow.queue_id }).catch((e) => showToast(String(e), "warn"));
    });
    queryHtml(el, "#qp-stop-all")?.addEventListener("click", async () => {
      if (qpBatchBusy) return;
      qpBatchBusy = true;
      try {
        const stopped = await invoke<number>("stop_all_queue_jobs", { queueId: q.id });
        showToast(stopped > 0 ? `Stopped ${stopped} job(s).` : "No active or queued jobs to stop.", "info");
      } catch (error) {
        showToast(String(error), "warn");
      } finally {
        qpBatchBusy = false;
      }
    });
    queryHtml(el, "#qp-sel-same-err")?.addEventListener("click", () => {
      sameIssueExpandable.forEach((x) => queueCheckedIds.add(x.id));
      renderTabQueueView(q, tabJobs);
      renderSidebar();
    });
    queryHtml(el, "#qp-batch-resolve")?.addEventListener("click", () => {
      openBatchResolveModal(checkedRecoverable.map((x) => x.id));
    });
    queryHtml(el, "#qp-resolve-all")?.addEventListener("click", () => {
      openBatchResolveModal(allRecoverable.map((x) => x.id));
    });
    queryHtml(el, "#qp-retry-all")?.addEventListener("click", async () => {
      if (qpBatchBusy || retryableIds.length === 0) return;
      qpBatchBusy = true;
      try {
        await invoke("retry_jobs", { jobIds: retryableIds });
        retryableIds.forEach((id) => queueCheckedIds.delete(id));
      } catch (error) {
        showToast(String(error), "warn");
      } finally {
        qpBatchBusy = false;
      }
    });
    queryHtml(el, "#qp-retry-checked")?.addEventListener("click", async () => {
      const ids = checkedRetryable.map((j) => j.id);
      if (qpBatchBusy || !ids.length) return;
      qpBatchBusy = true;
      try {
        await invoke("retry_jobs", { jobIds: ids });
        ids.forEach((id) => queueCheckedIds.delete(id));
        showToast(`Retried ${ids.length} failed item(s).`, "success");
      } catch (error) {
        showToast(String(error), "warn");
      } finally {
        qpBatchBusy = false;
      }
    });
    queryHtml(el, "#qp-requeue-checked")?.addEventListener("click", async () => {
      const ids = checkedRequeueable.map((j) => j.id);
      if (qpBatchBusy || !ids.length) return;
      qpBatchBusy = true;
      try {
        await requeueJobsWithCurrentSetup(q, ids);
      } catch (error) {
        showToast(String(error), "warn");
      } finally {
        qpBatchBusy = false;
      }
    });
    queryHtml(el, "#qp-remove-checked")?.addEventListener("click", async () => {
      if (qpBatchBusy || !checkedRemovable.length) return;
      qpBatchBusy = true;
      try {
        await confirmAndDequeueJobs(checkedRemovable);
      } finally {
        qpBatchBusy = false;
      }
    });
    queryHtml(el, "#qp-clear-checked")?.addEventListener("click", () => {
      queueCheckedIds.clear();
      renderTabQueueView(q, tabJobs);
      renderSidebar();
    });
    queryHtml(el, "#qp-clear-finished")?.addEventListener("click", async () => {
      qpMoreMenuOpen = false;
      const finishedJobs = allQueued.filter((j) => finishedIds.includes(j.id));
      if (qpBatchBusy || !finishedJobs.length) return;
      qpBatchBusy = true;
      try {
        await confirmAndDequeueJobs(finishedJobs);
      } finally {
        qpBatchBusy = false;
      }
    });

    if (!wrap) {
      if (queuePageRowsController) unmount(queuePageRowsController);
      queuePageRowsController = null;
      queuePageRowsMountTarget = null;
      queuePageRowsQueueId = null;
      return;
    }

    queuePageVisibleIds = new Set(visible.map((job) => job.id));
    queuePageAllJobs = allQueued;
    queueJobsById = new Map(allQueued.map((job) => [job.id, job]));
    const queueRows = buildQueuePageRows(q, allQueued, queuePageVisibleIds, activeProg, queuePageSameVideoPath);
    if (queuePageGroupBySource) {
      const groups = new Map<string, QueuePageRow[]>();
      for (const row of queueRows) {
        if (!row.visible) continue;
        const sourcePath = row.sourcePath.trim();
        const key = sourcePath || `\u0000${row.id}`;
        const group = groups.get(key) || [];
        group.push(row);
        groups.set(key, group);
      }
      const orderedGroups = Array.from(groups.entries())
        .map(([key, group]) => ({ key, rows: group.sort((a, b) => a.rank - b.rank), firstRank: Math.min(...group.map((row) => row.rank)) }))
        .sort((a, b) => a.firstRank - b.firstRank || a.key.localeCompare(b.key));
      const visibleGroupedRows: QueuePageRow[] = [];
      for (const group of orderedGroups) {
        const first = group.rows[0];
        const path = first.sourcePath.trim();
        const label = path.split(/[\\/]/).pop() || first.name;
        if (group.rows.length >= 2) {
          let bestRow: QueuePageRow | null = null;
          let bestOutBytes = Number.POSITIVE_INFINITY;
          let bestInputBytes = 0;
          let completedCount = 0;
          const statusCounts = { done: 0, active: 0, queued: 0, stopped: 0, failed: 0 };
          const selectableIds: string[] = [];
          for (const row of group.rows) {
            const job = queueJobsById.get(row.id);
            if (!row.busy) selectableIds.push(row.id);
            if (row.jobStatus === "completed") {
              statusCounts.done += 1;
              if (job && job.destination_path && !job.source_path.startsWith("mock://")) {
                completedCount += 1;
              }
              const outB = job ? knownJobOutputBytes(job) : 0;
              const inB = job?.input_bytes || 0;
              if (outB > 0 && inB > 0 && outB < bestOutBytes) {
                bestOutBytes = outB;
                bestInputBytes = inB;
                bestRow = row;
              }
            } else if (["probing", "encoding", "verifying", "publishing"].includes(row.jobStatus)) {
              statusCounts.active += 1;
            } else if (["queued", "ready"].includes(row.jobStatus)) {
              statusCounts.queued += 1;
            } else if (row.jobStatus === "failed") {
              statusCounts.failed += 1;
            } else {
              statusCounts.stopped += 1;
            }
          }
          const checkedSelectableCount = selectableIds.filter((id) => queueCheckedIds.has(id)).length;
          let bestSummary: QueuePageGroupSummary["bestSummary"] = null;
          if (bestRow && bestOutBytes < Number.POSITIVE_INFINITY && bestInputBytes > 0) {
            const ratio = (bestInputBytes / bestOutBytes).toFixed(2);
            const pct = Math.round((1 - bestOutBytes / bestInputBytes) * 100);
            const pctText = pct >= 0 ? `−${pct}%` : `+${Math.abs(pct)}%`;
            bestSummary = {
              ratioLabel: `${ratio}:1 · ${pctText}`,
              outputSize: fmtBytes(bestOutBytes),
              recipeLabel: bestRow.target,
              bitrateLabel: bestRow.bitrateDiff.kind !== "empty" ? bestRow.bitrateDiff.label : undefined,
              bitrateDetail: bestRow.bitrateDiff.kind !== "empty" ? bestRow.bitrateDiff.detail : undefined,
              bitrateWarn: bestRow.bitrateDiff.warn,
              warn: bestOutBytes > bestInputBytes,
            };
          }
          const groupSummary: QueuePageGroupSummary = {
            key: group.key,
            label,
            sourcePath: path,
            size: group.rows.length,
            completedCount,
            selectableIds,
            allChecked: selectableIds.length > 0 && checkedSelectableCount === selectableIds.length,
            someChecked: checkedSelectableCount > 0 && checkedSelectableCount < selectableIds.length,
            bestJobId: bestRow?.id ?? null,
            bestSummary,
            statusCounts,
          };
          group.rows.forEach((row, idx) => {
            row.groupKey = group.key;
            row.groupIndex = idx;
            row.groupStart = idx === 0;
            row.groupLabel = label;
            row.groupPath = path;
            row.groupSize = group.rows.length;
            row.isBestInGroup = bestRow?.id === row.id;
            row.groupSummary = groupSummary;
          });
        }
        visibleGroupedRows.push(...group.rows);
      }
      queueRows.splice(0, queueRows.length, ...visibleGroupedRows, ...queueRows.filter((row) => !row.visible));
    }
    const tableState: QueuePageViewState = {
      rows: queueRows,
      allChecked,
      someChecked,
      visibleCols: { ...queueTableCols },
    };
    const props = {
      ...tableState,
      onToggle: (id: string, checked: boolean) => {
        checked ? queueCheckedIds.add(id) : queueCheckedIds.delete(id);
        renderTabQueueView(activeQueue(), activeQueueJobs());
        renderSidebar();
      },
      onToggleAll: (checked: boolean) => {
        for (const job of queuePageAllJobs) {
          if (!queuePageVisibleIds.has(job.id) || ["probing", "encoding", "verifying", "publishing"].includes(job.status)) continue;
          checked ? queueCheckedIds.add(job.id) : queueCheckedIds.delete(job.id);
        }
        renderTabQueueView(activeQueue(), activeQueueJobs());
        renderSidebar();
      },
      onSelect: (id: string) => {
        selectedJobId = id;
        sidebarMode = "job";
        sidebarOpen = true;
        queuePageRowsController?.updateSelected(id);
        renderSidebar();
        void ensureFullJobDetailLoaded(id);
      },
      onBatchAction: async (ids: string[], action: string) => {
        if (!ids.length) return;
        if (action === "batch-select") {
          for (const id of ids) queueCheckedIds.add(id);
          renderTabQueueView(activeQueue(), activeQueueJobs());
          renderSidebar();
          return;
        }
        if (action === "batch-deselect" || action === "batch-clear-selection") {
          for (const id of ids) queueCheckedIds.delete(id);
          renderTabQueueView(activeQueue(), activeQueueJobs());
          renderSidebar();
          return;
        }
        if (action === "batch-retry") {
          await Promise.all(ids.map((jid) => invoke("retry_job", { jobId: jid }).catch(() => {})));
          showToast(`Retried ${ids.length} queued jobs.`, "ok");
          await refreshSnapshot();
          return;
        }
        if (action === "batch-stop") {
          await Promise.all(ids.map((jid) => invoke("stop_job", { jobId: jid }).catch(() => {})));
          showToast(`Stopped ${ids.length} queued jobs.`, "info");
          await refreshSnapshot();
          return;
        }
        if (action === "batch-remove") {
          await Promise.all(ids.map((jid) => invoke("remove_job", { jobId: jid }).catch(() => {})));
          for (const id of ids) queueCheckedIds.delete(id);
          showToast(`Removed ${ids.length} jobs from queue.`, "info");
          await refreshSnapshot();
          return;
        }
      },
      onAction: async (id: string, action: string) => {
        const currentQueue = activeQueue();
        if (!currentQueue || currentQueue.id !== q.id) return;
        const job = queueJobsById.get(id);
        if (!job) return;
        if (action === "filter-same-video") {
          const sp = (job.source_path || "").trim();
          if (!sp) return;
          if (queuePageSameVideoPath === sp) {
            queuePageSameVideoPath = null;
          } else {
            queuePageSameVideoPath = sp;
            queuePageFilter = "all";
          }
          renderTabQueueView(currentQueue, activeQueueJobs());
          return;
        }
        if (action === "compare-group") {
          const sp = (job.source_path || "").trim();
          if (!sp) return;
          queuePageSameVideoPath = sp;
          multiCodecIncludeDecided = true;
          queuePageFilter = "actionable";
          queuePageActionableSubFilter = "multi_codec";
          persistActiveTabFiltersIfChanged(currentQueue);
          renderTabQueueView(currentQueue, activeQueueJobs());
          return;
        }
        if (action === "live") { openLivePreviewModal(id); return; }
        if (action === "suspend-encode") { await invoke("suspend_job_encode", { jobId: id }).catch((error) => showToast(String(error), "warn")); return; }
        if (action === "resume-encode") { await invoke("resume_job_encode", { jobId: id }).catch((error) => showToast(String(error), "warn")); return; }
        if (action === "stop") { await invoke("stop_job", { jobId: id }).catch((error) => showToast(String(error), "warn")); return; }
        if (action === "show") { await invoke("reveal_output", { path: job.destination_path }).catch((error) => showToast(String(error), "warn")); return; }
        if (action === "reveal-source") { await invoke("reveal_output", { path: job.source_path }).catch((error) => showToast(String(error), "warn")); return; }
        if (action === "requeue") { await requeueJobsWithCurrentSetup(currentQueue, [id]); return; }
        if (action.startsWith("jump-replaced:")) {
          const targetId = action.slice("jump-replaced:".length);
          if (!targetId) return;
          if (!queuePageVisibleIds.has(targetId)) {
            queuePageFilter = "all";
          }
          selectedJobId = targetId;
          sidebarMode = "job";
          queuePageHighlightedJobId = targetId;
          if (queuePageHighlightTimer) clearTimeout(queuePageHighlightTimer);
          renderTabQueueView(currentQueue, activeQueueJobs());
          renderSidebar();
          requestAnimationFrame(() => {
            queuePageRowsController?.scrollToRow(targetId);
          });
          queuePageHighlightTimer = setTimeout(() => {
            queuePageHighlightTimer = null;
            if (queuePageHighlightedJobId === targetId) {
              queuePageHighlightedJobId = null;
              const aq = activeQueue();
              if (aq && activeMode(aq) === "encode" && activeEncodeSubView(aq) === "queue") {
                renderTabQueueView(aq, activeQueueJobs());
              }
            }
          }, 2400);
          return;
        }
        if (action === "replace-orig") { await replaceOriginalWithCompletedJob(job); return; }
        if (action === "resolve") { openResolveStagedModal(id); return; }
        if (action === "retry") {
          queueCheckedIds.delete(id);
          await invoke("retry_jobs", { jobIds: [id] }).catch((error) => showToast(String(error), "warn"));
          return;
        }
        if (action === "retry-tolerant") {
          queueCheckedIds.delete(id);
          await invoke("retry_jobs_tolerant", { jobIds: [id] })
            .then(() => showToast("Retrying with tolerant decode (ignoring corrupt input frames)", "ok"))
            .catch((error) => showToast(String(error), "warn"));
          return;
        }
        if (action.startsWith("retry-preset:")) {
          const [, presetKind, presetId] = action.split(":");
          if (presetId) {
            queueCheckedIds.delete(id);
            await invoke("retry_job_with_preset", { jobId: id, presetId, presetKind: presetKind || null })
              .then(() => showToast("Retrying with saved preset", "ok"))
              .catch((error) => showToast(String(error), "warn"));
          }
          return;
        }
        if (action === "retry-preset-pick") {
          const allSaved = [
            ...(snapshot?.named_presets || []).filter((p) => JSON.stringify(p.recipe) !== JSON.stringify(job.recipe)).map((p) => ({
              id: p.id, kind: "preset", name: p.name,
              summary: p.recipe.family === "remux" ? `Remux · ${p.recipe.container.toUpperCase()}` : `${p.recipe.codec.toUpperCase()} CRF ${p.recipe.crf} · ${p.recipe.container.toUpperCase()}`,
            })),
            ...(snapshot?.profiles || []).filter((p) => JSON.stringify(p.recipe) !== JSON.stringify(job.recipe)).map((p) => ({
              id: p.id, kind: "profile", name: p.name,
              summary: p.recipe.family === "remux" ? `Remux · ${p.recipe.container.toUpperCase()}` : `${p.recipe.codec.toUpperCase()} CRF ${p.recipe.crf} · ${p.recipe.container.toUpperCase()}`,
            })),
          ];
          if (!allSaved.length) {
            openModal(
              "Retry with Saved Preset",
              `<p>You don't have another saved preset yet.</p><p class="muted">Save your encode settings using <strong>+ Save Preset</strong> in Queue Setup first, then retry this job with it.</p>`,
              [{ label: "OK", cls: "btn btn-primary", onClick: closeModal }],
            );
            return;
          }
          const html = `<p class="muted" style="margin-bottom:10px;">Choose a saved preset to retry <strong>${escapeHtml(jobFileName(job))}</strong>:</p><div class="col-list" style="display:flex;flex-direction:column;gap:6px;">${allSaved.map((p) => `<button type="button" class="btn btn-secondary" data-pick-preset="${escapeHtml(p.kind)}:${escapeHtml(p.id)}" style="justify-content:space-between;"><strong>${escapeHtml(p.name)}</strong><span class="muted mono">${escapeHtml(p.summary)}</span></button>`).join("")}</div>`;
          openModal("Retry with Saved Preset", html, [{ label: "Cancel", cls: "btn", onClick: closeModal }]);
          setTimeout(() => {
            document.querySelectorAll<HTMLButtonElement>("[data-pick-preset]").forEach((btn) => {
              btn.onclick = async () => {
                const raw = btn.dataset.pickPreset || "";
                const [kind, pid] = raw.split(":");
                closeModal();
                if (!pid) return;
                queueCheckedIds.delete(id);
                await invoke("retry_job_with_preset", { jobId: id, presetId: pid, presetKind: kind || null })
                  .then(() => showToast("Retrying with saved preset", "ok"))
                  .catch((error) => showToast(String(error), "warn"));
              };
            });
          }, 0);
          return;
        }
        if (action === "delete-output") {
          confirmAndDeleteJobOutputs([job], job.staged_path ? "Delete Partial Output" : "Delete Encoded Output");
          return;
        }
        if (action === "remove") {
          await confirmAndDequeueJobs([job]);
          return;
        }
        if (action === "open-staged") {
          await invoke("reveal_staged_file", { jobId: id }).catch((error) => showToast(String(error), "warn"));
          return;
        }
        if (action === "resolve-same") {
          const ids = queuePageAllJobs.filter((candidate) => isPublishRecoverableJob(candidate) && errorGroupKey(candidate) === errorGroupKey(job)).map((candidate) => candidate.id);
          openBatchResolveModal(ids); return;
        }
        if (action === "compare") {
          try {
            const info = await invoke<StagedOutputInfo>("get_staged_output_info", { jobId: id });
            openStagedCompareModal(info);
          } catch (error) { showToast(String(error), "warn"); }
          return;
        }
        if (action === "move-up" || action === "move-down") {
          const ids = (snapshot?.jobs || []).filter((candidate) => candidate.queue_id === job.queue_id).map((candidate) => candidate.id);
          const waiting = (snapshot?.jobs || []).filter((candidate) => candidate.queue_id === job.queue_id && ["ready", "queued"].includes(candidate.status)).map((candidate) => candidate.id);
          const pos = waiting.indexOf(id);
          const neighbor = waiting[pos + (action === "move-up" ? -1 : 1)];
          const a = ids.indexOf(id), b = ids.indexOf(neighbor);
          if (a >= 0 && b >= 0) { [ids[a], ids[b]] = [ids[b], ids[a]]; await invoke("reorder_jobs", { queueId: job.queue_id, orderedJobIds: ids }); }
        }
      },
    };

    const qpCols = getVisibleQueueColKeys();
    const qpColsSig = qpCols.join(",");
    if (!queuePageRowsController) {
      wrap.replaceChildren();
      queuePageRowsController = mount(QueuePageRows, { renderer: undefined, target: wrap, props });
      queuePageRowsController.update(tableState);
      queuePageRowsMountTarget = wrap;
      queuePageRowsQueueId = q.id;
      queuePageRowsColsSig = qpColsSig;
      const table = queuePageRowsController.getTable() || wrap.querySelector<HTMLTableElement>("table");
      if (table) initResizableTable(table, qpCols, queueColWidths, QUEUE_COL_DEFAULTS, "ms_queue_col_widths_v8", (next) => { queueColWidths = next; }, true);
    } else {
      queuePageRowsController.update(tableState);
      if (queuePageRowsColsSig !== qpColsSig) {
        queuePageRowsColsSig = qpColsSig;
        const table = queuePageRowsController.getTable() || wrap.querySelector<HTMLTableElement>("table");
        if (table) initResizableTable(table, qpCols, queueColWidths, QUEUE_COL_DEFAULTS, "ms_queue_col_widths_v8", (next) => { queueColWidths = next; }, true);
      }
    }
    if (sameQueueTab) {
      if (wrap) {
        wrap.scrollTop = prevWrapScrollTop;
        wrap.scrollLeft = prevWrapScrollLeft;
      }
      el.scrollTop = prevElScrollTop;
      el.scrollLeft = prevElScrollLeft;
    }
  }

  function imageMimeFromPath(p) {
    const ext = (p || "").split(".").pop()?.toLowerCase() || "";
    if (ext === "png") return "image/png";
    if (ext === "webp") return "image/webp";
    if (ext === "gif") return "image/gif";
    if (ext === "bmp") return "image/bmp";
    return "image/jpeg";
  }

  async function loadLocalImageUrl(mediaPath) {
    const bytes = await invoke<unknown>("read_local_media_preview", { mediaPath });
    return URL.createObjectURL(new Blob([toByteArray(bytes)], { type: imageMimeFromPath(mediaPath) }));
  }

  function previewProtoBase(): string {
    return navigator.userAgent.includes("Windows") ? "http://preview.localhost" : "preview://localhost";
  }

  function jobMediaStreamUrl(jobId: string): string {
    return `${previewProtoBase()}/job/${encodeURIComponent(jobId)}`;
  }

  function previewCacheStreamUrl(relPath: string): string {
    const encoded = relPath.split("/").map((seg) => encodeURIComponent(seg)).join("/");
    return `${previewProtoBase()}/${encoded}`;
  }

  function recordJobPosterError(jobId: string, errMsg: string): void {
    if (!jobId || !errMsg || errMsg.includes("__POSTER_PREEMPTED__")) return;
    posterErrorByJob.set(jobId, errMsg);
    encodeRowsCache = null;
    encodeRowsController?.updateRow(jobId, { posterError: errMsg });
  }

  async function getJobPosterForJob(jobId: string): Promise<{ url: string; sizeBytes: number; cached: boolean }> {
    try {
      const res = await invoke<{ rel_path: string; size_bytes: number; cached: boolean }>("get_job_poster_preview", { jobId });
      posterErrorByJob.delete(jobId);
      encodeRowsController?.updateRow(jobId, { posterError: null });
      return {
        url: previewCacheStreamUrl(res.rel_path),
        sizeBytes: res.size_bytes,
        cached: res.cached,
      };
    } catch (err) {
      recordJobPosterError(jobId, String(err));
      throw err;
    }
  }

  async function prepareInlinePreviewForJob(jobId: string): Promise<{ url: string; sizeBytes: number; cached: boolean }> {
    const res = await invoke<{ rel_path: string; size_bytes: number; cached: boolean }>("prepare_inline_video_preview", { jobId });
    return {
      url: previewCacheStreamUrl(res.rel_path),
      sizeBytes: res.size_bytes,
      cached: res.cached,
    };
  }

  async function reloadFfprobeData(opts: { queueId?: string | null; jobIds?: string[]; label?: string }) {
    try {
      const count = await invoke<number>("reload_ffprobe_data", {
        queueId: opts.queueId ?? null,
        jobIds: opts.jobIds ?? null,
      });
      if (count > 0) {
        showToast(
          opts.label
            ? `Reloading ffprobe data for ${opts.label}…`
            : `Reloading ffprobe data for ${count.toLocaleString()} item${count === 1 ? "" : "s"}…`,
          "info"
        );
      } else {
        showToast("No eligible local files to re-probe.", "info");
      }
      await refreshSnapshot();
    } catch (err) {
      showToast(`Failed to reload ffprobe data: ${String(err)}`, "warn");
    }
  }

  function renderJobTagsHtml(jobId: string, tags: string[], inline = false) {
    const list = tags;
    return `
      <div class="${inline ? "org-largest-tags" : "inline-row"}" style="${inline ? "" : "gap:4px;flex-wrap:wrap;margin-top:4px;"}">
        ${list.map((t) => `<span class="tag-chip">${escapeHtml(t)}<button type="button" class="tag-chip-x" data-untag="${escapeHtml(jobId)}::${escapeHtml(t)}" title="Remove tag">×</button></span>`).join("")}
        <button type="button" class="btn-link" style="font-size:11px;white-space:nowrap;" data-add-tag-job="${escapeHtml(jobId)}">+ Tag</button>
      </div>
    `;
  }

  function renderOrgLargestCardHtml(j: JobRecord, rank: number, maxBytes: number, orgSel: Set<string>, jobTags: Record<string, string[]>): string {
    const name = jobFileName(j);
    const info = jobVideoInfo(j);
    const isImg = isImagePath(j.source_path);
    const prot = isProtectedSource(j.source_path);
    const tags = jobTags?.[j.id] || [];
    const pct = Math.max(3, Math.round(((j.input_bytes || 0) / maxBytes) * 100));
    const formatBadge = isImg ? "Image" : (info.codec || "MEDIA");
    const subParts = isImg
      ? ["Photo / Image"]
      : [info.res && info.res !== "—" ? info.res : "", info.dur > 0 ? fmtDuration(info.dur) : "", info.mbps > 0 ? `${info.mbps} Mbps` : ""].filter(Boolean);
    const subLine = subParts.join(" · ");
    return `
      <article class="org-largest-row ${selectedJobId === j.id ? "selected" : ""}" data-org-job-card="${escapeHtml(j.id)}">
        <div class="org-size-fill" style="width:${pct}%"></div>
        <div class="org-largest-inner">
          <input type="checkbox" class="org-del-chk" data-org-del-id="${escapeHtml(j.id)}" data-org-del-bytes="${j.input_bytes || 0}" ${orgSel.has(j.id) ? "checked" : ""} ${prot ? "disabled" : ""} />
          <span class="muted tabular-nums org-largest-rank">#${rank.toLocaleString()}</span>
          <div class="org-largest-meta">
            <div class="org-largest-line1">
              <div class="org-largest-title-group">
                <strong style="font-size:13px;" class="truncate">${escapeHtml(name)}</strong>
                ${prot ? `<span class="badge badge-warn" style="flex-shrink:0;">Protected ★</span>` : ""}
                ${renderJobTagsHtml(j.id, tags, true)}
              </div>
              <span class="badge org-largest-format-badge">${escapeHtml(formatBadge)}</span>
            </div>
            <div class="org-largest-line2">
              <div class="mono muted truncate" style="font-size:11px;flex:1;min-width:0;" title="${escapeHtml(j.source_path)}">${escapeHtml(j.source_path)}</div>
              ${subLine ? `<div class="muted tabular-nums" style="font-size:11px;flex-shrink:0;">${escapeHtml(subLine)}</div>` : ""}
            </div>
          </div>
          <div class="org-largest-right">
            <div class="org-largest-size tabular-nums">${fmtBytes(j.input_bytes)}</div>
          </div>
        </div>
      </article>
    `;
  }

  function renderOrgLargestPlaceholderHtml(rank: number): string {
    return `
      <article class="org-largest-row is-placeholder" aria-hidden="true">
        <div class="org-largest-inner">
          <span class="ms-skel-box"></span>
          <div class="org-largest-meta">
            <div class="org-largest-line1" style="gap:8px;">
              <span class="muted tabular-nums" style="font-size:11px;font-weight:700;min-width:44px;">#${rank.toLocaleString()}</span>
              <span class="ms-skel-bar" style="width:46%;height:12px;"></span>
              <span class="ms-skel-bar" style="width:44px;height:14px;"></span>
            </div>
            <span class="ms-skel-bar" style="width:68%;height:10px;margin-top:4px;"></span>
          </div>
          <div class="org-largest-right">
            <div class="org-largest-stats" style="display:flex;flex-direction:column;align-items:flex-end;gap:4px;">
              <span class="ms-skel-bar" style="width:58px;height:12px;"></span>
              <span class="ms-skel-bar" style="width:72px;height:10px;"></span>
            </div>
            <span class="ms-skel-bar" style="width:56px;height:24px;border-radius:6px;"></span>
          </div>
        </div>
      </article>
    `;
  }

  function renderOrgLargestVirtualWindow(q: QueueTab, buf: BgTabBuffer, force = false): void {
    const listEl = $("org-largest-virtual");
    const vtop = $("org-largest-vtop");
    const vitems = $("org-largest-vitems");
    const vbottom = $("org-largest-vbottom");
    if (!listEl || !vtop || !vitems || !vbottom) return;
    const wsMain = document.querySelector<HTMLElement>(".ws-main");
    const listOffsetTop = wsMain
      ? Math.max(0, listEl.getBoundingClientRect().top - wsMain.getBoundingClientRect().top + wsMain.scrollTop)
      : 0;
    const relScrollTop = Math.max(0, (wsMain?.scrollTop || 0) - listOffsetTop);
    const viewportH = wsMain?.clientHeight || 720;
    const total = buf.totalCount;
    const start = Math.max(0, Math.floor(relScrollTop / ORG_LARGEST_ROW_H) - ORG_LARGEST_OVERSCAN);
    const end = Math.min(total, Math.ceil((relScrollTop + viewportH) / ORG_LARGEST_ROW_H) + ORG_LARGEST_OVERSCAN);
    if (!force && lastOrgLargestVirtualRange && lastOrgLargestVirtualRange.queueId === q.id && lastOrgLargestVirtualRange.start === start && lastOrgLargestVirtualRange.end === end && lastOrgLargestVirtualRange.total === total) {
      return;
    }
    lastOrgLargestVirtualRange = { queueId: q.id, start, end, total };
    vtop.style.height = `${start * ORG_LARGEST_ROW_H}px`;
    vbottom.style.height = `${Math.max(0, (total - end) * ORG_LARGEST_ROW_H)}px`;

    const orgSel = getOrgSelectedSet(q.id);
    const jobTags = (organizeOverview && organizeOverviewQueueId === q.id ? organizeOverview.job_tags : {}) || {};
    const maxBytes = buf.largestSlots[0]?.input_bytes || 1;
    const localJobById = new Map<string, JobRecord>();
    let hasMissing = false;
    const parts: string[] = [];
    for (let i = start; i < end; i++) {
      const j = buf.largestSlots[i];
      if (j) {
        localJobById.set(j.id, j);
        parts.push(renderOrgLargestCardHtml(j, i + 1, maxBytes, orgSel, jobTags));
      } else {
        hasMissing = true;
        parts.push(renderOrgLargestPlaceholderHtml(i + 1));
      }
    }
    vitems.innerHTML = parts.join("");

    const applyLargestToggle = (jid: string, checked: boolean, shiftKey: boolean) => {
      const s = getOrgSelectedSet(q.id);
      const itemBytesMap = getOrgItemBytesMap(q.id);
      const orderedChks = Array.from(queryHtmlAll(vitems, ".org-del-chk"));
      const orderedIds = orderedChks.map((c) => c.getAttribute("data-org-del-id") || "").filter(Boolean);
      const bytesFor = (id: string): number => {
        const elChk = orderedChks.find((c) => c.getAttribute("data-org-del-id") === id);
        const rawBytes = Number(elChk?.getAttribute("data-org-del-bytes") || 0);
        const kb = localJobById.get(id)?.input_bytes ?? (Number.isFinite(rawBytes) && rawBytes > 0 ? rawBytes : (itemBytesMap.get(id) || 0));
        if (kb > 0) itemBytesMap.set(id, kb);
        return kb;
      };
      const setOne = (id: string, next: boolean) => {
        const had = s.has(id);
        if (had === next) return;
        const kb = bytesFor(id);
        const curBulk = orgBulkBytesByQueue.get(q.id);
        if (next) {
          s.add(id);
          if (curBulk !== undefined && kb > 0) orgBulkBytesByQueue.set(q.id, curBulk + kb);
        } else {
          s.delete(id);
          if (curBulk !== undefined && kb > 0) orgBulkBytesByQueue.set(q.id, Math.max(0, curBulk - kb));
        }
      };
      const anchor = lastOrgCheckedIdByQueue.get(q.id) ?? selectedJobId;
      const aIdx = shiftKey && anchor ? orderedIds.indexOf(anchor) : -1;
      const tIdx = orderedIds.indexOf(jid);
      if (shiftKey && aIdx >= 0 && tIdx >= 0) {
        const targetChecked = anchor && s.has(anchor) ? true : checked;
        for (let i = Math.min(aIdx, tIdx); i <= Math.max(aIdx, tIdx); i++) {
          setOne(orderedIds[i], targetChecked);
        }
      } else {
        setOne(jid, checked);
      }
      lastOrgCheckedIdByQueue.set(q.id, jid);
      if (s.size === 0) orgBulkBytesByQueue.delete(q.id);
      renderOrganizeView(q, activeQueueJobs());
      renderActionBar();
    };
    queryHtmlAll(vitems, ".org-del-chk").forEach((chk) => {
      let lastShift = false;
      chk.onclick = (ev) => { lastShift = ev.shiftKey; };
      chk.onchange = () => {
        const jid = chk.getAttribute("data-org-del-id");
        const shift = lastShift;
        lastShift = false;
        if (!jid) return;
        applyLargestToggle(jid, chk.checked, shift);
      };
    });
    queryHtmlAll(vitems, "[data-org-job-card]").forEach((card) => {
      card.onclick = (ev) => {
        if (asElement(ev.target)?.closest("button, input")) return;
        const jid = card.getAttribute("data-org-job-card");
        if (ev.shiftKey && jid) {
          window.getSelection()?.removeAllRanges();
          const s = getOrgSelectedSet(q.id);
          applyLargestToggle(jid, !s.has(jid), true);
        }
        selectedJobId = jid;
        renderOrgLargestVirtualWindow(q, buf, true);
        renderSidebar();
        if (jid) void ensureFullJobDetailLoaded(jid);
      };
    });
    queryHtmlAll(vitems, "[data-untag]").forEach((btn) => {
      btn.onclick = async (ev) => {
        ev.stopPropagation();
        const [jobId, ...rest] = (btn.getAttribute("data-untag") || "").split("::");
        const tag = rest.join("::");
        if (!jobId || !tag) return;
        try {
          await invoke("tab_untag_resource", { jobId, tagName: tag });
          await loadOrganizeOverview(q.id, true);
        } catch (err) {
          showToast(String(err), "warn");
        }
      };
    });
    queryHtmlAll(vitems, "[data-add-tag-job]").forEach((btn) => {
      btn.onclick = (ev) => {
        ev.stopPropagation();
        const jobId = btn.getAttribute("data-add-tag-job");
        if (!jobId) return;
        openPromptModal("Add Tag", "Tag name (e.g. creator, vacation, favorite):", "", async (tag: string) => {
          const val = tag.trim();
          if (!val) return;
          try {
            await invoke("tab_tag_resources", { jobIds: [jobId], tagNames: [val] });
            await loadOrganizeOverview(q.id, true);
          } catch (err) {
            showToast(String(err), "warn");
          }
        });
      };
    });

    if (hasMissing) {
      void ensureLargestWindowLoaded(buf, start, end);
    }
  }

  function renderOrganizeView(q: QueueTab, jobs: JobRecord[]) {
    const el = $("mode-view-organize");
    const sideRail = $("org-side-rail");
    const tabPane = $("org-tab-pane");
    const embeddedHost = $("org-embedded-tools");
    if (!el || !sideRail || !tabPane || !embeddedHost) return;

    const currentSnapshot = snapshot;
    if (!currentSnapshot) return;
    if (!organizeOverview || organizeOverviewQueueId !== q.id) {
      loadOrganizeOverview(q.id, false);
    }

    const ov = organizeOverview && organizeOverviewQueueId === q.id
      ? organizeOverview
      : { job_tags: {}, available_tags: [], ocr_detections: [], face_groups: [], hash_cache: currentSnapshot.hash_cache_stats };
    const cacheStats = ov.hash_cache;
    const groups = currentSnapshot.tab_dedupe_groups[q.id] ?? [];
    const jobById = new Map<string, JobRecord>(jobs.map((j) => [j.id, j]));
    const tabSummary = currentSnapshot.tab_job_summaries?.[q.id];
    const isPaged = Boolean(currentSnapshot.jobs_paged && q.id === currentSnapshot.active_queue_id);
    const totalTabCount = isPaged && tabSummary ? tabSummary.total_count : jobs.length;
    const totalTabBytes = isPaged && tabSummary
      ? tabSummary.total_bytes
      : jobs.reduce((a, b) => a + (b.input_bytes || 0), 0);
    const totalDedupeGroups = isPaged
      ? (currentSnapshot.dedupe_group_count ?? groups.length)
      : groups.length;

    const qDedupeScanning = dedupeScanningQueues.has(q.id);
    const qOcrScanning = ocrScanningQueues.has(q.id);
    const qFaceScanning = faceScanningQueues.has(q.id);
    const dedupeProg = tabDedupeProgressByQueue.get(q.id);
    const dedupeStatus = qDedupeScanning
      ? { text: `Running ${Math.round(dedupeProg?.pct || 0)}%`, cls: "is-running" }
      : totalDedupeGroups > 0
        ? { text: `${totalDedupeGroups.toLocaleString()} grp`, cls: "is-done" }
        : tabDedupeCompletedQueues.has(q.id)
          ? { text: "Clean · 0", cls: "is-done" }
          : { text: "Not started", cls: "is-idle" };

    const ocrCount = (ov.ocr_detections || []).length;
    const ocrProg = tabTagExtractProgressByQueue.get(q.id);
    const ocrStatus = qOcrScanning
      ? { text: ocrProg?.total ? `Running ${Math.round(ocrProg.percent || 0)}%` : "Running…", cls: "is-running" }
      : ocrCount > 0
        ? { text: `${ocrCount} found`, cls: "is-done" }
        : tabOcrCompletedQueues.has(q.id)
          ? { text: "Clean · 0", cls: "is-done" }
          : { text: "Not started", cls: "is-idle" };

    const faceCount = (ov.face_groups || []).length;
    const faceStatus = qFaceScanning
      ? { text: "Running…", cls: "is-running" }
      : faceCount > 0
        ? { text: `${faceCount} ppl`, cls: "is-done" }
        : tabFacesCompletedQueues.has(q.id)
          ? { text: "Clean · 0", cls: "is-done" }
          : { text: "Not started", cls: "is-idle" };

    const tagCount = (ov.available_tags || []).length;
    const catDupBadge = catalogDupStatus.status === "running"
      ? { text: `Running ${Math.round(catalogDupStatus.pct || 0)}%`, cls: "is-running" }
      : catalogDupStatus.status === "failed"
        ? { text: "Failed", cls: "is-err" }
        : catalogDupStatus.scanned
          ? { text: `${catalogDupStatus.count ?? 0} grp`, cls: "is-done" }
          : { text: "Not started", cls: "is-idle" };

    const tabSideItems = [
      { id: "largest", label: "Largest", statusText: `${totalTabCount.toLocaleString()}`, statusCls: "is-idle" },
      { id: "duplicates", label: "Duplicates", statusText: dedupeStatus.text, statusCls: dedupeStatus.cls },
      { id: "watermarks", label: "Watermarks", statusText: ocrStatus.text, statusCls: ocrStatus.cls },
      { id: "faces", label: "People", statusText: faceStatus.text, statusCls: faceStatus.cls },
      { id: "folder", label: "Sort Folder", statusText: tagCount > 0 ? `${tagCount} tags` : "No tags", statusCls: tagCount > 0 ? "is-done" : "is-idle" },
    ];
    const toolSideItems = [
      { id: "library", label: "Library", statusText: null, statusCls: "" },
      { id: "catalog_dups", label: "Catalog Duplicates", statusText: catDupBadge.text, statusCls: catDupBadge.cls },
      { id: "batch", label: "Batch Rename", statusText: null, statusCls: "" },
      ...(catalogFacesEnabled ? [{ id: "catalog_people", label: "People", statusText: null, statusCls: "" }] : []),
      { id: "integrity", label: "Integrity", statusText: null, statusCls: "" },
      { id: "tasks", label: "Tasks", statusText: latestTasksCount > 0 ? `Running ${latestTasksCount}` : "Idle", statusCls: latestTasksCount > 0 ? "is-running" : "is-idle" },
    ];

    const orgSideIcons: Record<OrganizeSideTab, string> = {
      largest: `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><line x1="22" x2="2" y1="12" y2="12"/><path d="M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z"/><line x1="6" x2="6.01" y1="16" y2="16"/><line x1="10" x2="10.01" y1="16" y2="16"/></svg>`,
      duplicates: `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect width="14" height="14" x="8" y="8" rx="2" ry="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/></svg>`,
      watermarks: `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12.586 2.586A2 2 0 0 0 11.172 2H4a2 2 0 0 0-2 2v7.172a2 2 0 0 0 .586 1.414l8.704 8.704a2.426 2.426 0 0 0 3.42 0l6.58-6.58a2.426 2.426 0 0 0 0-3.42z"/><circle cx="7.5" cy="7.5" r=".5" fill="currentColor"/></svg>`,
      faces: `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><path d="M22 21v-2a4 4 0 0 0-3-3.87"/><path d="M16 3.13a4 4 0 0 1 0 7.75"/></svg>`,
      folder: `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m6 14 1.5-2.9A2 2 0 0 1 9.24 10H20a2 2 0 0 1 1.94 2.5l-1.54 6a2 2 0 0 1-1.95 1.5H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h3.9a2 2 0 0 1 1.69.9l.81 1.2a2 2 0 0 0 1.67.9H18a2 2 0 0 1 2 2v2"/></svg>`,
      library: `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><ellipse cx="12" cy="5" rx="9" ry="3"/><path d="M3 5V19A9 3 0 0 0 21 19V5"/><path d="M3 12A9 3 0 0 0 21 12"/></svg>`,
      catalog_dups: `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m12.83 2.18a2 2 0 0 0-1.66 0L2.6 6.08a1 1 0 0 0 0 1.83l8.58 3.91a2 2 0 0 0 1.66 0l8.58-3.9a1 1 0 0 0 0-1.83Z"/><path d="m22 17.65-9.17 4.16a2 2 0 0 1-1.66 0L2 17.65"/><path d="m22 12.65-9.17 4.16a2 2 0 0 1-1.66 0L2 12.65"/></svg>`,
      batch: `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z"/><path d="m15 5 4 4"/></svg>`,
      catalog_people: `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><path d="M22 21v-2a4 4 0 0 0-3-3.87"/><path d="M16 3.13a4 4 0 0 1 0 7.75"/></svg>`,
      integrity: `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z"/><path d="m9 12 2 2 4-4"/></svg>`,
      tasks: `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="5" width="6" height="6" rx="1"/><path d="m3 17 2 2 4-4"/><path d="M13 6h8"/><path d="M13 12h8"/><path d="M13 18h8"/></svg>`,
    };
    const toggleSvg = organizeSidebarCollapsed
      ? `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m9 18 6-6-6-6"/></svg>`
      : `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m15 18-6-6 6-6"/></svg>`;

    sideRail.classList.toggle("is-collapsed", organizeSidebarCollapsed);
    const renderSideBtn = (s: { id: OrganizeSideTab; label: string; statusText: string | null; statusCls: string }) => {
      const tip = s.statusText ? `${s.label} · ${s.statusText}` : s.label;
      const showDot = organizeSidebarCollapsed && (s.statusCls === "is-running" || s.statusCls === "is-done" || s.statusCls === "is-err");
      return `
      <button type="button" class="org-side-tab ${organizeSideTab === s.id ? "active" : ""}" data-org-side="${s.id}" title="${escapeHtml(tip)}" aria-label="${escapeHtml(tip)}">
        <span class="org-side-main">
          <span class="org-side-icon">${orgSideIcons[s.id]}</span>
          <span class="org-side-label truncate">${escapeHtml(s.label)}</span>
        </span>
        ${s.statusText !== null && s.statusText !== undefined ? `<span class="org-side-status ${s.statusCls}">${escapeHtml(s.statusText)}</span>` : ""}
        ${showDot ? `<span class="org-side-dot ${s.statusCls}"></span>` : ""}
      </button>
    `;
    };
    sideRail.innerHTML = `
      ${organizeSidebarCollapsed
        ? `<button type="button" class="org-side-toggle is-collapsed" data-org-side-toggle title="Expand sidebar" aria-label="Expand sidebar">${toggleSvg}</button>`
        : `<div class="org-side-group-row"><div class="org-side-group-label">This Tab</div><button type="button" class="org-side-toggle" data-org-side-toggle title="Collapse sidebar" aria-label="Collapse sidebar">${toggleSvg}</button></div>`}
      ${tabSideItems.map((s) => renderSideBtn(s as { id: OrganizeSideTab; label: string; statusText: string | null; statusCls: string })).join("")}
      ${organizeSidebarCollapsed
        ? `<div class="org-side-divider"></div>`
        : `<div class="org-side-group-label" style="margin-top:6px;">Library &amp; Tools</div>`}
      ${toolSideItems.map((s) => renderSideBtn(s as { id: OrganizeSideTab; label: string; statusText: string | null; statusCls: string })).join("")}
    `;

    const toggleBtn = queryHtml(sideRail, "[data-org-side-toggle]");
    if (toggleBtn) {
      toggleBtn.onclick = () => {
        organizeSidebarCollapsed = !organizeSidebarCollapsed;
        try { localStorage.setItem("ms_org_sidebar_collapsed", organizeSidebarCollapsed ? "1" : "0"); } catch {}
        renderOrganizeView(q, jobs);
      };
    }

    queryHtmlAll(sideRail, "[data-org-side]").forEach((btn) => {
      btn.onclick = () => {
        const nextTool = btn.getAttribute("data-org-side");
        if (!isOneOf(nextTool, ["largest", "duplicates", "watermarks", "faces", "folder", "library", "catalog_dups", "batch", "catalog_people", "integrity", "tasks"])) return;
        saveCurrentSubtabScroll();
        if (nextTool === organizeSideTab && EMBEDDED_ORG_PANELS[nextTool]) {
          activeEmbeddedTool = null;
        }
        organizeSideTab = nextTool;
        movePreviewResult = null;
        renderOrganizeView(q, jobs);
        renderActionBar();
        renderSidebar();
      };
    });

    const embeddedPanelId = EMBEDDED_ORG_PANELS[organizeSideTab];
    if (embeddedPanelId) {
      tabPane.classList.add("hidden");
      tabPane.innerHTML = "";
      embeddedHost.classList.remove("hidden");
      Object.values(EMBEDDED_ORG_PANELS).forEach((pid) => {
        const panel = $(pid);
        if (panel) panel.classList.toggle("hidden", pid !== embeddedPanelId);
      });
      const toolChanged = activeEmbeddedTool !== organizeSideTab;
      activeEmbeddedTool = organizeSideTab;
      if (toolChanged) {
        window.dispatchEvent(new CustomEvent("ms-org-tool-activated", { detail: { tool: organizeSideTab } }));
      }
      restoreSubtabScrollIfChanged(q);
      return;
    }

    if (activeEmbeddedTool !== null) {
      activeEmbeddedTool = null;
      window.dispatchEvent(new CustomEvent("ms-org-tool-deactivated"));
    }

    embeddedHost.classList.add("hidden");
    tabPane.classList.remove("hidden");

    if (jobs.length === 0) {
      tabPane.innerHTML = `
        <div class="queue-empty-box">
          <strong>No files attached to "${escapeHtml(q.name)}" yet</strong>
          <p class="muted" style="font-size:12px;margin:6px 0 12px;">Attach videos or a folder to analyze largest files, duplicates, watermarks, faces, and tag sorting in this tab — or browse global tools on the left.</p>
          ${renderEmptyMediaActionsHtml('org-empty-folder', 'org-empty-files')}
        </div>
      `;
      queryHtml(tabPane, "#org-empty-folder")?.addEventListener("click", () => $("btn-add-folder")?.click());
      queryHtml(tabPane, "#org-empty-files")?.addEventListener("click", () => $("btn-add-files")?.click());
      restoreSubtabScrollIfChanged(q);
      return;
    }

    const orgSel = getOrgSelectedSet(q.id);
    if (orgPageQueueId !== q.id) {
      orgPageQueueId = q.id;
      orgPageByTab.largest = 0;
      orgPageByTab.duplicates = 0;
      orgPageByTab.watermarks = 0;
    }
    const renderOrgPager = (tabKey: string, totalItems: number, pageSize: number, unit: string) => {
      const totalPages = Math.max(1, Math.ceil(totalItems / pageSize));
      const curPage = Math.max(0, Math.min(totalPages - 1, orgPageByTab[tabKey] || 0));
      orgPageByTab[tabKey] = curPage;
      const start = curPage * pageSize;
      const end = Math.min(totalItems, start + pageSize);
      const html = totalPages > 1 ? `
        <div class="inline-row" style="justify-content:space-between;padding:6px 10px;border-radius:9px;background:var(--surface);border:1px solid var(--border);font-size:11.5px;">
          <span class="muted tabular-nums">Showing ${(start + 1).toLocaleString()}–${end.toLocaleString()} of ${totalItems.toLocaleString()} ${unit} (Page ${curPage + 1} / ${totalPages})</span>
          <div class="inline-row" style="gap:6px;">
            <button type="button" class="btn btn-sm btn-secondary" data-org-page="${tabKey}:0" ${curPage === 0 ? "disabled" : ""}>First</button>
            <button type="button" class="btn btn-sm btn-secondary" data-org-page="${tabKey}:${curPage - 1}" ${curPage === 0 ? "disabled" : ""}>Prev</button>
            <button type="button" class="btn btn-sm btn-secondary" data-org-page="${tabKey}:${curPage + 1}" ${curPage >= totalPages - 1 ? "disabled" : ""}>Next</button>
            <button type="button" class="btn btn-sm btn-secondary" data-org-page="${tabKey}:${totalPages - 1}" ${curPage >= totalPages - 1 ? "disabled" : ""}>Last</button>
          </div>
        </div>
      ` : "";
      return { start, end, html };
    };
    let mainHtml = "";
    let onOrgLoadMore: (() => Promise<void>) | null = null;
    const bgBuf = isPaged ? (bgBuffersByQueue.get(q.id) ?? null) : null;
    const renderLoadMoreSentinel = (loaded: number, total: number, step: number, unit: string, loading: boolean, isDedupe = false) => {
      if (loaded >= total) return "";
      const nextStep = Math.min(step, total - loaded);
      const bgMetaText = bgBuf
        ? (isDedupe
            ? (bgBuf.dedupeDone
                ? `All ${bgBuf.dedupeGroups.length.toLocaleString()} cached in memory`
                : `Loading in background: ${bgBuf.dedupeGroups.length.toLocaleString()} / ${bgBuf.totalDedupeGroups.toLocaleString()}`)
            : (bgBuf.jobsDone
                ? `All ${bgBuf.jobs.length.toLocaleString()} cached in memory`
                : `Loading in background: ${bgBuf.jobs.length.toLocaleString()} / ${bgBuf.totalCount.toLocaleString()}`))
        : "from SQLite cache";
      return `
        <div id="org-load-more-sentinel" class="inline-row" style="justify-content:space-between;padding:8px 12px;border-radius:9px;background:var(--surface);border:1px solid var(--border);font-size:12px;">
          <span class="muted tabular-nums">Showing <strong>${loaded.toLocaleString()}</strong> of <strong>${total.toLocaleString()}</strong> ${unit} · <span id="org-bg-meta">${bgMetaText}</span></span>
          <button type="button" id="org-load-more-btn" class="btn btn-sm btn-secondary" ${loading ? "disabled" : ""}>${loading ? "Loading…" : `Show +${nextStep} more`}</button>
        </div>
      `;
    };

    let useVirtualOrgLargest = false;
    if (organizeSideTab === "largest") {
      let visibleSorted: JobRecord[] = [];
      let totalFilesCount = jobs.length;
      let totalBytes = 0;
      let maxBytes = 1;
      let rankOffset = 0;
      let pagerHtml = "";
      let sentinelHtml = "";

      if (isPaged && bgBuf && bgBuf.totalCount > 0) {
        useVirtualOrgLargest = true;
        totalFilesCount = bgBuf.totalCount;
        totalBytes = bgBuf.totalBytes;
        if (bgBuf.jobsDone && bgBuf.largestLoadedCount < bgBuf.totalCount) {
          const sorted = getLoadedJobsFromBuffer(bgBuf).sort((a, b) => (b.input_bytes || 0) - (a.input_bytes || 0));
          bgBuf.largestSorted = sorted;
          bgBuf.largestSlots = sorted;
          bgBuf.largestLoadedCount = sorted.length;
        }
      } else {
        lastOrgLargestVirtualRange = null;
        const sorted = [...jobs].sort((a, b) => (b.input_bytes || 0) - (a.input_bytes || 0));
        maxBytes = sorted[0]?.input_bytes || 1;
        totalBytes = sorted.reduce((a, b) => a + (b.input_bytes || 0), 0);
        const page = sorted.length > 200 ? renderOrgPager("largest", sorted.length, 100, "files") : { start: 0, end: sorted.length, html: "" };
        visibleSorted = sorted.slice(page.start, page.end);
        rankOffset = page.start;
        pagerHtml = page.html;
      }

      const selectedTrashBytes = computeOrgSelectedBytes(q.id, orgSel, jobById);

      mainHtml = `
        ${orgSel.size > 0 ? `
          <div class="org-largest-sel-bar">
            <strong class="tabular-nums" style="font-size:12.5px;">${orgSel.size.toLocaleString()} selected · ${fmtBytes(selectedTrashBytes)}</strong>
            <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
              <button type="button" id="org-fwd-largest" class="btn btn-sm btn-primary">Forward Selected to Transcode</button>
              <button type="button" id="org-trash-selected" class="btn btn-sm btn-danger">Delete Selected…</button>
            </div>
          </div>
        ` : ""}
        ${pagerHtml}
        ${useVirtualOrgLargest ? `
          <div id="org-largest-virtual" class="org-largest-list">
            <div id="org-largest-vtop" style="height:0px;"></div>
            <div id="org-largest-vitems" class="org-largest-list-items"></div>
            <div id="org-largest-vbottom" style="height:0px;"></div>
          </div>
        ` : `
          <div class="org-largest-list">
            ${visibleSorted.map((j, idx) => renderOrgLargestCardHtml(j, rankOffset + idx + 1, maxBytes, orgSel, ov.job_tags || {})).join("")}
          </div>
        `}
        ${pagerHtml}
        ${sentinelHtml}
      `;
    } else if (organizeSideTab === "duplicates") {
      let activeGroups = groups;
      let totalGroupsCount = groups.length;
      let recommendedCount = groups
        .filter((g) => String(g.match_type || "").startsWith("Exact"))
        .flatMap((g) => g.items)
        .filter((i) => i.role === "trash" && !i.trashed).length;
      let sentinelHtml = "";

      if (isPaged) {
        const key = `org_dedupe:${q.id}`;
        if (bgBuf && bgBuf.dedupeGroups.length > 0) {
          const limit = getDisplayLimit(key, 50);
          activeGroups = bgBuf.dedupeGroups.slice(0, limit);
          totalGroupsCount = bgBuf.totalDedupeGroups;
          recommendedCount = bgBuf.dedupeRecommendedCount;
          sentinelHtml = renderLoadMoreSentinel(activeGroups.length, totalGroupsCount, 50, "duplicate groups", false, true);
          onOrgLoadMore = async () => {
            if (activeGroups.length < bgBuf.dedupeGroups.length) {
              bumpDisplayLimit(key, 50, 50, bgBuf.totalDedupeGroups);
              const aq = activeQueue();
              if (aq && aq.id === q.id && activeMode(aq) === "organize" && organizeSideTab === "duplicates") {
                renderOrganizeView(aq, activeQueueJobs());
              }
              return;
            }
            if (bgBuf.dedupeDone) return;
            const btnEl = document.getElementById("org-load-more-btn") as HTMLButtonElement | null;
            if (btnEl) { btnEl.disabled = true; btnEl.textContent = "Loading…"; }
            try {
              const pageRes = await invoke<TabDedupePage>("get_tab_dedupe_page", {
                queueId: q.id,
                offset: bgBuf.dedupeGroups.length,
                limit: 50,
              });
              for (const g of pageRes.groups) {
                if (!bgBuf.dedupeById.has(g.id)) {
                  bgBuf.dedupeGroups.push(g);
                  bgBuf.dedupeById.add(g.id);
                }
              }
              bgBuf.totalDedupeGroups = pageRes.total_groups;
              bgBuf.dedupeRecommendedCount = pageRes.recommended_count;
              bgBuf.dedupeRecommendedBytes = pageRes.recommended_bytes;
              if (pageRes.groups.length === 0 || bgBuf.dedupeGroups.length >= pageRes.total_groups) {
                bgBuf.dedupeDone = true;
              }
              bumpDisplayLimit(key, 50, 50, bgBuf.totalDedupeGroups);
              updateBgLoadingIndicator();
            } catch (err) {
              showToast(String(err), "warn");
            } finally {
              const aq = activeQueue();
              if (aq && aq.id === q.id && activeMode(aq) === "organize" && organizeSideTab === "duplicates") {
                renderOrganizeView(aq, activeQueueJobs());
              }
            }
          };
        } else {
          if (!pagedDedupeCache || pagedDedupeCache.queueId !== q.id) {
            pagedDedupeCache = {
              queueId: q.id,
              groups: [...groups],
              totalGroups: currentSnapshot.dedupe_group_count ?? groups.length,
              recommendedCount: currentSnapshot.dedupe_recommended_count ?? recommendedCount,
              recommendedBytes: currentSnapshot.dedupe_recommended_bytes ?? 0,
              loading: false,
              exhausted: groups.length >= (currentSnapshot.dedupe_group_count ?? groups.length),
            };
          }
          const dCache = pagedDedupeCache;
          activeGroups = dCache.groups;
          totalGroupsCount = dCache.totalGroups;
          recommendedCount = dCache.recommendedCount;
          const fetchNextDedupe = async () => {
            if (dCache.loading || dCache.exhausted) return;
            dCache.loading = true;
            const btnEl = document.getElementById("org-load-more-btn") as HTMLButtonElement | null;
            if (btnEl) { btnEl.disabled = true; btnEl.textContent = "Loading…"; }
            try {
              const pageRes = await invoke<TabDedupePage>("get_tab_dedupe_page", {
                queueId: q.id,
                offset: dCache.groups.length,
                limit: 50,
              });
              const seen = new Set(dCache.groups.map((g) => g.id));
              for (const g of pageRes.groups) {
                if (!seen.has(g.id)) {
                  dCache.groups.push(g);
                  seen.add(g.id);
                }
              }
              dCache.totalGroups = pageRes.total_groups;
              dCache.recommendedCount = pageRes.recommended_count;
              dCache.recommendedBytes = pageRes.recommended_bytes;
              if (pageRes.groups.length === 0 || dCache.groups.length >= pageRes.total_groups) {
                dCache.exhausted = true;
              }
            } catch (err) {
              showToast(String(err), "warn");
            } finally {
              dCache.loading = false;
              const aq = activeQueue();
              if (aq && aq.id === q.id && activeMode(aq) === "organize" && organizeSideTab === "duplicates") {
                renderOrganizeView(aq, activeQueueJobs());
              }
            }
          };
          sentinelHtml = renderLoadMoreSentinel(dCache.groups.length, dCache.totalGroups, 50, "duplicate groups", dCache.loading, true);
          onOrgLoadMore = fetchNextDedupe;
        }
      }

      const selectedCount = orgSel.size;
      const selectedBytes = computeOrgSelectedBytes(q.id, orgSel, jobById);

      mainHtml = `
        <div class="org-cache-bar">
          <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
            <strong>SQLite Hash Cache:</strong>
            <span class="tabular-nums">${(cacheStats.entry_count || 0).toLocaleString()} files cached · ${fmtBytes(cacheStats.total_hashed_bytes || 0)} indexed · ${fmtBytes(cacheStats.cache_bytes_estimate || 0)} cache DB</span>
          </div>
          <div class="inline-row" style="gap:8px;">
            <button type="button" id="org-clear-cache" class="btn btn-sm btn-secondary" ${(cacheStats.entry_count || 0) === 0 ? "disabled" : ""} title="${(cacheStats.entry_count || 0) === 0 ? "Hash cache is already empty" : ""}">Delete Hash Cache</button>
          </div>
        </div>
        <div class="summary-hero-card">
          <div>
            <strong style="font-size:14px;">${totalGroupsCount.toLocaleString()} Exact / Similar Group${totalGroupsCount === 1 ? "" : "s"}</strong>
            <div class="muted" style="font-size:12px;margin-top:3px;">Uses cached BLAKE3/SHA-256 + perceptual frame/image hashes in SQLite. Exact copies can be bulk-selected safely; visually similar clips require manual review before Trashing.</div>
          </div>
          <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
            ${totalGroupsCount === 0 ? `<button type="button" id="btn-tab-dedupe-scan" class="btn btn-sm btn-primary" ${qDedupeScanning || totalTabCount < 2 ? "disabled" : ""} title="${totalTabCount < 2 ? "Attach at least 2 files to scan for duplicates" : ""}">${qDedupeScanning ? `Scanning (${Math.round(dedupeProg?.pct || 0)}%)…` : "Scan Duplicates & Similar"}</button>` : ""}
            ${recommendedCount > 0 ? `<button type="button" id="org-select-redundant" class="btn btn-sm btn-secondary">Select Recommended (${recommendedCount.toLocaleString()})</button>` : ""}
            ${selectedCount > 0 ? `<button type="button" id="org-trash-selected" class="btn btn-sm btn-danger">Review Trash (${selectedCount.toLocaleString()} · ${fmtBytes(selectedBytes)})</button>` : ""}
          </div>
        </div>
        ${qDedupeScanning ? `
          <div id="org-dedupe-progress" class="setup-card" style="padding:10px 14px;">
            <div class="inline-row" style="justify-content:space-between;font-size:12px;">
              <strong id="org-dedupe-prog-title">${escapeHtml(dedupeProg?.phase || "Scanning files…")}${dedupeProg?.total ? ` (${dedupeProg.done || 0}/${dedupeProg.total})` : ""}</strong>
              <span id="org-dedupe-prog-pct" class="muted tabular-nums">${Math.round(dedupeProg?.pct || 0)}%</span>
            </div>
            <div style="height:5px;border-radius:999px;background:var(--surface-2);overflow:hidden;margin:6px 0;">
              <div id="org-dedupe-prog-fill" style="height:100%;width:${Math.max(2, Math.min(100, Math.round(dedupeProg?.pct || 0)))}%;background:var(--accent-solid);transition:width .15s ease;"></div>
            </div>
            <div id="org-dedupe-prog-file" class="mono muted truncate" style="font-size:11px;">${escapeHtml(dedupeProg?.current_file || "Preparing…")}</div>
          </div>
        ` : ""}
        ${totalGroupsCount === 0 ? `
          <div class="setup-card" style="padding:24px;text-align:center;">
            <strong style="font-size:13px;">${totalTabCount < 2 ? "Attach at least 2 videos or images to find duplicates" : "No exact or similar duplicates computed yet (or every file is unique)"}</strong>
            <p class="muted" style="font-size:12px;margin:4px 0 0;">Click <strong>Scan Duplicates &amp; Similar</strong> above. File hashes are stored in SQLite so future scans skip re-hashing unchanged files.</p>
          </div>
        ` : (() => {
          const dupPage = !isPaged && activeGroups.length > 100
            ? renderOrgPager("duplicates", activeGroups.length, 50, "groups")
            : { start: 0, end: activeGroups.length, html: "" };
          const visibleGroups = activeGroups.slice(dupPage.start, dupPage.end);
          return `${dupPage.html}<div class="sidebar-panel-stack">
          ${visibleGroups.map((g) => {
            const isExact = String(g.match_type || "").startsWith("Exact");
            return `
            <section class="dedupe-group-box">
              <div class="dedupe-group-head">
                <strong>${escapeHtml(g.match_type)}</strong>
                <span class="muted tabular-nums">${isExact ? `${g.items.length} copies` : `${g.items.length} clips · Visual Review (check audio &amp; ending)`}</span>
              </div>
              <div>
                ${g.items.map((it) => {
                  const j = jobById.get(it.job_id);
                  const prot = j ? isProtectedSource(j.source_path) : false;
                  const checked = orgSel.has(it.job_id);
                  const roleLabel = it.trashed ? "In OS Trash" : it.role === "keep" ? "Master Copy" : isExact ? "Exact Duplicate" : "Visual Review";
                  const roleCls = it.trashed ? "" : it.role === "keep" ? "badge-ok" : isExact ? "badge-warn" : "";
                  return `
                    <div class="dedupe-member-row ${it.trashed ? "trashed" : ""}">
                      <div class="inline-row min-w-0" style="gap:10px;flex:1;">
                        <input type="checkbox" class="org-del-chk" data-org-del-id="${escapeHtml(it.job_id)}" data-org-del-bytes="${it.input_bytes || 0}" ${checked ? "checked" : ""} ${it.trashed || prot ? "disabled" : ""} />
                        <div class="min-w-0" style="flex:1;">
                          <div class="inline-row" style="gap:6px;flex-wrap:wrap;">
                            <strong style="font-size:12.5px;">${escapeHtml(it.name)}</strong>
                            <span class="badge ${roleCls}">${roleLabel}</span>
                            ${prot ? `<span class="badge badge-warn">Protected ★</span>` : ""}
                          </div>
                          <div class="mono muted truncate" style="font-size:11px;margin-top:2px;">${escapeHtml(it.rel_path)}</div>
                        </div>
                      </div>
                      <div class="inline-row tabular-nums" style="gap:8px;">
                        <div style="text-align:right;">
                          <div style="font-size:12px;font-weight:600;">${fmtBytes(it.input_bytes)}</div>
                          <div class="muted" style="font-size:10.5px;">${escapeHtml(it.resolution)} · ${it.bitrate_mbps} Mbps</div>
                        </div>
                      </div>
                    </div>
                  `;
                }).join("")}
              </div>
            </section>
          `;
          }).join("")}
        </div>${dupPage.html}${sentinelHtml}`;
        })()}
      `;
    } else if (organizeSideTab === "watermarks") {
      const hits = ov.ocr_detections || [];
      let wmSourceJobs = jobs;
      let wmSentinelHtml = "";
      if (isPaged) {
        const key = `org_watermarks:${q.id}`;
        if (bgBuf && bgBuf.jobs.length > 0) {
          const limit = getDisplayLimit(key, 100);
          wmSourceJobs = bgBuf.jobs.slice(0, limit);
          for (const it of wmSourceJobs) jobById.set(it.id, it);
          wmSentinelHtml = renderLoadMoreSentinel(wmSourceJobs.length, bgBuf.totalCount, 100, "files", false, false);
          onOrgLoadMore = async () => {
            if (wmSourceJobs.length < bgBuf.jobs.length) {
              bumpDisplayLimit(key, 100, 100, bgBuf.totalCount);
              const aq = activeQueue();
              if (aq && aq.id === q.id && activeMode(aq) === "organize" && organizeSideTab === "watermarks") {
                renderOrganizeView(aq, activeQueueJobs());
              }
              return;
            }
            if (bgBuf.jobsDone) return;
            const btnEl = document.getElementById("org-load-more-btn") as HTMLButtonElement | null;
            if (btnEl) { btnEl.disabled = true; btnEl.textContent = "Loading…"; }
            try {
              const pageRes = await invoke<TabJobsPage>("get_tab_jobs_page", {
                queueId: q.id,
                sortBy: "position",
                sortDesc: false,
                search: null,
                offset: bgBuf.jobs.length,
                limit: 100,
              });
              for (const it of pageRes.items) {
                if (!bgBuf.jobsById.has(it.id)) {
                  bgBuf.jobs.push(it);
                  bgBuf.jobsById.set(it.id, it);
                  bgBuf.largestSorted = null;
                }
              }
              bgBuf.totalCount = pageRes.total_count;
              if (pageRes.items.length === 0 || bgBuf.jobs.length >= pageRes.total_count) {
                bgBuf.jobsDone = true;
              }
              bumpDisplayLimit(key, 100, 100, bgBuf.totalCount);
              updateBgLoadingIndicator();
            } catch (err) {
              showToast(String(err), "warn");
            } finally {
              const aq = activeQueue();
              if (aq && aq.id === q.id && activeMode(aq) === "organize" && organizeSideTab === "watermarks") {
                renderOrganizeView(aq, activeQueueJobs());
              }
            }
          };
        } else {
          let wmCache = pagedJobsByKey.get(key);
          if (!wmCache) {
            wmCache = {
              queueId: q.id,
              sortBy: "position",
              sortDesc: false,
              search: "",
              items: [...jobs],
              totalCount: totalTabCount,
              totalBytes: totalTabBytes,
              loading: false,
              exhausted: jobs.length >= totalTabCount,
            };
            pagedJobsByKey.set(key, wmCache);
          }
          for (const it of wmCache.items) jobById.set(it.id, it);
          wmSourceJobs = wmCache.items;
          const fetchNextWm = async () => {
            if (wmCache!.loading || wmCache!.exhausted) return;
            wmCache!.loading = true;
            const btnEl = document.getElementById("org-load-more-btn") as HTMLButtonElement | null;
            if (btnEl) { btnEl.disabled = true; btnEl.textContent = "Loading…"; }
            try {
              const pageRes = await invoke<TabJobsPage>("get_tab_jobs_page", {
                queueId: q.id,
                sortBy: "position",
                sortDesc: false,
                search: null,
                offset: wmCache!.items.length,
                limit: 100,
              });
              const seen = new Set(wmCache!.items.map((j) => j.id));
              for (const it of pageRes.items) {
                if (!seen.has(it.id)) {
                  wmCache!.items.push(it);
                  seen.add(it.id);
                }
              }
              wmCache!.totalCount = pageRes.total_count;
              if (pageRes.items.length === 0 || wmCache!.items.length >= pageRes.total_count) {
                wmCache!.exhausted = true;
              }
            } catch (err) {
              showToast(String(err), "warn");
            } finally {
              wmCache!.loading = false;
              const aq = activeQueue();
              if (aq && aq.id === q.id && activeMode(aq) === "organize" && organizeSideTab === "watermarks") {
                renderOrganizeView(aq, activeQueueJobs());
              }
            }
          };
          wmSentinelHtml = renderLoadMoreSentinel(wmCache.items.length, wmCache.totalCount, 100, "files", wmCache.loading, false);
          onOrgLoadMore = fetchNextWm;
        }
      }
      const jobByPath = new Map();
      for (const j of wmSourceJobs) jobByPath.set(j.source_path, j);

      const ocrEng = settingsView.ocrEngine;
      const ocrAiActive = ocrEng && (ocrEng.active_engine === "rust_ai" || ocrEng.active_engine === "python_rapidocr");
      const visionEng = settingsView.visionEngine;
      const visionAiActive = visionEng && visionEng.active_engine === "rust_ai";
      const qTagSuggesting = tagSuggestingQueues.has(q.id);
      const tagSuggestions = tabTagSuggestionsByQueue.get(q.id) || [];
      mainHtml = `
        <div class="summary-hero-card">
          <div>
            <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
              <strong style="font-size:14px;">Watermark Extraction &amp; Tagging</strong>
              ${ocrEng ? `<span class="badge ${ocrAiActive ? "badge-ok" : ""}">${escapeHtml(ocrEng.active_engine_label)}</span>` : ""}
              ${visionEng ? `<span class="badge ${visionAiActive ? "badge-ok" : ""}">${escapeHtml(visionEng.active_engine_label)}</span>` : ""}
            </div>
            <div class="muted" style="font-size:12px;margin-top:3px;">Scans watermarks &amp; learns from tags you assign to suggest matching tags for visually similar, co-tagged, or related videos.</div>
          </div>
          <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
            ${ocrEng && !ocrEng.rust_models_ready ? `<button type="button" id="org-ocr-download" class="btn btn-sm btn-secondary" ${settingsView.ocrDownloading ? "disabled" : ""}>${settingsView.ocrDownloading ? "Downloading AI OCR…" : "Download AI OCR Models"}</button>` : ""}
            <button type="button" id="org-suggest-tags" class="btn btn-sm btn-secondary" ${qTagSuggesting || totalTabCount === 0 ? "disabled" : ""}>${qTagSuggesting ? "Suggesting Tags…" : "Suggest Tags"}</button>
            <button type="button" id="org-ocr-scan" class="btn btn-sm btn-primary" ${qOcrScanning || totalTabCount === 0 ? "disabled" : ""}>${qOcrScanning ? "Extracting Watermarks…" : "Extract Watermarks"}</button>
          </div>
        </div>
        ${qOcrScanning ? renderTabTagExtractProgressBannerHtml(tabTagExtractProgressByQueue.get(q.id) || null) : ""}
        ${tagSuggestions.length > 0 ? `
          <div class="setup-card">
            <span class="setup-kicker">Suggested Tags · Learned from Your Tags (${tagSuggestions.length})</span>
            <div class="sidebar-panel-stack" style="gap:8px;">
              ${tagSuggestions.map((s) => {
                const matchedJob = jobByPath.get(s.path) || wmSourceJobs.find((x) => s.path.endsWith("/" + jobFileName(x)));
                return `
                  <div class="dedupe-member-row">
                    <div class="min-w-0" style="flex:1;">
                      <div class="inline-row" style="gap:6px;flex-wrap:wrap;">
                        <strong style="font-size:12.5px;">${escapeHtml(s.tag_name)}</strong>
                        <span class="badge badge-ok">${Math.round((s.score || 0) * 100)}%</span>
                        <span class="muted" style="font-size:11.5px;">${escapeHtml(s.filename)}</span>
                      </div>
                      <div class="muted truncate" style="font-size:11px;margin-top:2px;" title="${escapeHtml(s.reason)}">${escapeHtml(s.reason)}</div>
                    </div>
                    <div class="inline-row" style="gap:6px;">
                      ${matchedJob ? `<button type="button" class="btn btn-sm btn-primary" data-accept-tab-sug="${escapeHtml(matchedJob.id)}::${escapeHtml(s.asset_id)}::${escapeHtml(s.tag_name)}">Accept</button>` : ""}
                      <button type="button" class="btn btn-sm btn-ghost" data-dismiss-tab-sug="${escapeHtml(s.asset_id)}::${escapeHtml(s.tag_name)}">Dismiss</button>
                    </div>
                  </div>
                `;
              }).join("")}
            </div>
          </div>
        ` : ""}
        ${hits.length > 0 ? `
          <div class="setup-card">
            <span class="setup-kicker">Detected Watermarks &amp; Text (${hits.length})</span>
            <div class="sidebar-panel-stack" style="gap:8px;">
              ${hits.map((h) => {
                const matchedJob = jobByPath.get(h.path) || wmSourceJobs.find((x) => h.path.endsWith("/" + jobFileName(x)));
                const suggested = h.suggested_creator_tag || h.normalized_text || h.raw_text;
                return `
                  <div class="dedupe-member-row">
                    <div class="min-w-0" style="flex:1;">
                      <div class="inline-row" style="gap:6px;flex-wrap:wrap;">
                        <strong style="font-size:12.5px;">${escapeHtml(h.normalized_text || h.raw_text)}</strong>
                        <span class="badge badge-ok">${Math.round((h.confidence || 0) * 100)}% conf</span>
                        <span class="badge">${escapeHtml(h.classification || "watermark")}</span>
                      </div>
                      <div class="mono muted truncate" style="font-size:11px;margin-top:2px;">${escapeHtml(h.path)} @ ${fmtDuration(h.timestamp_secs || 0)}</div>
                    </div>
                    <div class="inline-row" style="gap:6px;">
                      ${matchedJob && suggested ? `<button type="button" class="btn btn-sm btn-primary" data-apply-wm-tag="${escapeHtml(matchedJob.id)}::${escapeHtml(suggested)}">Tag "${escapeHtml(suggested)}"</button>` : ""}
                    </div>
                  </div>
                `;
              }).join("")}
            </div>
          </div>
        ` : `
          <div class="setup-card" style="padding:20px;text-align:center;">
            <strong style="font-size:13px;">No watermarks extracted for these files yet</strong>
            <p class="muted" style="font-size:12px;margin:4px 0 0;">Click <strong>Extract Watermarks</strong> above, or apply custom tags directly to any file below.</p>
          </div>
        `}
        <div class="setup-card">
          <div class="setup-row-between" style="flex-wrap:wrap;gap:8px;">
            <span class="setup-kicker" style="margin:0;">Collection Files &amp; Tags (${totalTabCount.toLocaleString()})</span>
            <div class="inline-row" style="gap:6px;">
              <input type="text" id="org-batch-tag-input" class="compact-sel" placeholder="Tag all / selected…" style="min-width:160px;" />
              <button type="button" id="org-batch-tag-btn" class="btn btn-sm btn-secondary">Apply Tag</button>
            </div>
          </div>
          ${(() => {
            const wmPage = !isPaged && wmSourceJobs.length > 200
              ? renderOrgPager("watermarks", wmSourceJobs.length, 100, "files")
              : { start: 0, end: wmSourceJobs.length, html: "" };
            const visibleWmJobs = wmSourceJobs.slice(wmPage.start, wmPage.end);
            return `${wmPage.html}<div class="sidebar-panel-stack" style="gap:6px;margin-top:8px;">
            ${visibleWmJobs.map((j) => `
              <div class="inline-row" data-org-job-card="${escapeHtml(j.id)}" style="justify-content:space-between;padding:8px 10px;border-radius:9px;background:var(--surface-2);border:1px solid ${selectedJobId === j.id ? "var(--accent-border)" : "var(--border)"};gap:10px;cursor:pointer;">
                <div class="min-w-0" style="flex:1;">
                  <div class="inline-row" style="gap:6px;">
                    <input type="checkbox" class="org-del-chk" data-org-del-id="${escapeHtml(j.id)}" data-org-del-bytes="${j.input_bytes || 0}" ${orgSel.has(j.id) ? "checked" : ""} />
                    <strong style="font-size:12.5px;" class="truncate">${escapeHtml(jobFileName(j))}</strong>
                  </div>
                  ${renderJobTagsHtml(j.id, ov.job_tags?.[j.id] || [])}
                </div>
              </div>
            `).join("")}
          </div>${wmPage.html}${wmSentinelHtml}`;
          })()}
        </div>
      `;
    } else if (organizeSideTab === "faces") {
      const clusters = ov.face_groups || [];
      mainHtml = `
        <div class="summary-hero-card">
          <div>
            <strong style="font-size:14px;">People &amp; Face Grouping</strong>
            <div class="muted" style="font-size:12px;margin-top:3px;">Detects &amp; clusters faces locally on your Mac. Name a person once to automatically apply their <code class="mono">person:Name</code> tag to all matching clips.</div>
          </div>
          <div class="inline-row" style="gap:8px;">
            <button type="button" id="org-face-scan" class="btn btn-sm btn-primary" ${qFaceScanning || jobs.length === 0 || !settingsView.facesEnabled ? "disabled" : ""} title="${!settingsView.facesEnabled ? "Enable Anonymous Face Grouping in the Rules sidebar first" : jobs.length === 0 ? "Attach videos or images first" : ""}">${qFaceScanning ? "Detecting Faces…" : "Detect People"}</button>
          </div>
        </div>
        ${clusters.length === 0 ? `
          <div class="setup-card" style="padding:24px;text-align:center;">
            <strong style="font-size:13px;">${!settingsView.facesEnabled ? "Anonymous Face Grouping is currently disabled" : "No face clusters detected in this tab yet"}</strong>
            <p class="muted" style="font-size:12px;margin:4px 0 0;">${!settingsView.facesEnabled ? "Enable <strong>Anonymous Face Grouping</strong> in the Rules sidebar on the right to detect and group recurring faces locally." : "Click <strong>Detect People</strong> above to sample frames &amp; group recurring faces privately offline."}</p>
          </div>
        ` : `
          <div class="face-cluster-grid">
            ${clusters.map((grp) => `
              <div class="face-cluster-card">
                <div class="inline-row" style="gap:10px;">
                  <img class="face-crop-thumb" data-crop-path="${escapeHtml(grp.sample_crop_path || "")}" alt="Face sample" />
                  <div class="min-w-0" style="flex:1;">
                    <div style="font-size:12.5px;font-weight:700;">${escapeHtml(grp.label || "Unnamed Person")}</div>
                    <div class="muted tabular-nums" style="font-size:11px;">${grp.observation_count} sighting${grp.observation_count === 1 ? "" : "s"} · ${grp.matched_job_ids.length} file${grp.matched_job_ids.length === 1 ? "" : "s"}</div>
                  </div>
                </div>
                <div class="inline-row" style="gap:6px;">
                  <input type="text" class="full-input" id="face-name-${escapeHtml(grp.group_id)}" placeholder="Enter person name…" value="${escapeHtml(grp.label || "")}" />
                  <button type="button" class="btn btn-sm btn-primary" data-label-face="${escapeHtml(grp.group_id)}">Name &amp; Tag</button>
                </div>
                <div class="inline-row" style="gap:4px;flex-wrap:wrap;">
                  ${grp.matched_job_ids.slice(0, 5).map((jid) => {
                    const mj = jobById.get(jid);
                    return mj ? `<button type="button" class="tag-chip" style="cursor:pointer;" data-preview-job="${escapeHtml(mj.id)}">${escapeHtml(jobFileName(mj))}</button>` : "";
                  }).join("")}
                </div>
              </div>
            `).join("")}
          </div>
        `}
      `;
    } else if (organizeSideTab === "folder") {
      const availTags = ov.available_tags || [];
      if (!moveFolderTargetDir && q.destination_root) {
        moveFolderTargetDir = q.destination_root;
      }
      const prevRes = movePreviewResult && movePreviewResult._queueId === q.id ? movePreviewResult : null;
      const validMoveCount = prevRes?.items?.filter((x) => x.valid).length || 0;

      mainHtml = `
        <div class="summary-hero-card">
          <div>
            <strong style="font-size:14px;">Sort Files Into Folder by Tag</strong>
            <div class="muted" style="font-size:12px;margin-top:3px;">Pick any watermark, person, or custom tag and move (or copy) matching files into a target folder using a reviewed, atomic plan.</div>
          </div>
        </div>
        <div class="setup-card">
          <span class="setup-kicker">1. Pick Tag &amp; Destination Folder</span>
          ${availTags.length > 0 ? `
            <div class="inline-row" style="gap:6px;flex-wrap:wrap;">
              ${availTags.map((t) => `<button type="button" class="pill-filter-btn ${moveSelectedTag === t ? "active" : ""}" data-pick-move-tag="${escapeHtml(t)}">${escapeHtml(t)}</button>`).join("")}
            </div>
          ` : `<p class="muted" style="font-size:12px;margin:0;">No tags found on files in this tab yet. Add tags in Largest, Watermarks, or People first.</p>`}
          <div class="seg-pair-grid">
            <div class="field-block">
              <label class="field-label" for="org-move-tag">Selected Tag</label>
              <input id="org-move-tag" class="full-input" type="text" value="${escapeHtml(moveSelectedTag)}" placeholder="e.g. person:Alex or channel..." />
            </div>
            <div class="field-block">
              <label class="field-label" for="org-move-dest">Destination Folder</label>
              <div class="inline-row" style="gap:6px;">
                <input id="org-move-dest" class="full-input mono" type="text" value="${escapeHtml(moveFolderTargetDir)}" placeholder="/path/to/target/folder" />
                <button type="button" id="org-move-browse" class="btn btn-sm btn-secondary">Browse…</button>
              </div>
            </div>
          </div>
          <div class="seg-pair-grid" style="margin-top:4px;">
            <label class="check-row" style="gap:8px;"><input type="checkbox" id="org-move-subfolders" class="switch-chk" ${movePreserveSubfolders ? "checked" : ""} /><span>Preserve original subfolders inside target</span></label>
            <div class="field-block">
              <label class="field-label" for="org-move-collision">Filename Collisions</label>
              <select id="org-move-collision" class="compact-sel" style="width:100%;">
                <option value="keep_existing" ${moveCollisionPolicy === "keep_existing" ? "selected" : ""}>Keep existing (skip &amp; warn — safest)</option>
                <option value="number" ${moveCollisionPolicy === "number" ? "selected" : ""}>Auto-number duplicates (e.g. clip (1).mp4)</option>
                <option value="skip" ${moveCollisionPolicy === "skip" ? "selected" : ""}>Skip conflicting files silently</option>
              </select>
            </div>
          </div>
          <div class="setup-row-between" style="flex-wrap:wrap;gap:8px;">
            <label class="check-row" style="gap:8px;"><input type="checkbox" id="org-move-copy" class="switch-chk" ${moveCopyOnly ? "checked" : ""} /><span>Copy files instead of moving them</span></label>
            <div class="inline-row" style="gap:8px;">
              <button type="button" id="org-move-preview" class="btn btn-sm btn-secondary" ${moveByTagRunning || !moveSelectedTag || !moveFolderTargetDir ? "disabled" : ""} title="${!moveSelectedTag || !moveFolderTargetDir ? "Select a tag and destination folder first" : ""}">${moveByTagRunning ? "Working…" : "Preview Matching Files"}</button>
              ${prevRes && validMoveCount > 0 && prevRes.plan_id ? `<button type="button" id="org-move-exec" class="btn btn-sm btn-primary" ${moveByTagRunning ? "disabled" : ""}>${moveByTagRunning ? (moveCopyOnly ? "Copying…" : "Moving…") : `${moveCopyOnly ? "Copy" : "Move"} ${validMoveCount} Matching File(s)`}</button>` : ""}
            </div>
          </div>
        </div>
        ${prevRes ? `
          <div class="setup-card">
            <span class="setup-kicker">Preview (${prevRes.items.length} file${prevRes.items.length === 1 ? "" : "s"} matched "${escapeHtml(prevRes.tag)}")</span>
            ${prevRes.items.length === 0 ? `<p class="muted" style="font-size:12px;margin:0;">No files in this tab carry the tag "${escapeHtml(prevRes.tag)}".</p>` : `
              <table class="table-simple">
                <thead><tr><th>File</th><th>Destination</th><th>Size</th><th>Status</th></tr></thead>
                <tbody>
                  ${prevRes.items.map((it) => `
                    <tr>
                      <td><strong>${escapeHtml(it.filename)}</strong>${it.cross_volume ? ` <span class="badge">Cross-vol</span>` : ""}</td>
                      <td class="mono muted truncate" style="max-width:260px;">${escapeHtml(it.new_path)}</td>
                      <td class="tabular-nums">${fmtBytes(it.size_bytes)}</td>
                      <td>${it.copied_original_retained ? `<span class="badge badge-warn">Copied; original retained</span>` : it.valid ? `<span class="badge badge-ok">Ready</span>` : `<span class="badge badge-err">${escapeHtml(it.error || "Skipped")}</span>`}</td>
                    </tr>
                  `).join("")}
                </tbody>
              </table>
            `}
          </div>
        ` : ""}
      `;
    }

    tabPane.innerHTML = mainHtml;

    if (useVirtualOrgLargest && bgBuf) {
      renderOrgLargestVirtualWindow(q, bgBuf, true);
    }

    const orgSentinel = queryHtml(tabPane, "#org-load-more-sentinel");
    if (orgSentinel && onOrgLoadMore) {
      const triggerMore = onOrgLoadMore;
      queryHtml(tabPane, "#org-load-more-btn")?.addEventListener("click", () => { void triggerMore(); });
      attachLoadMoreObserver(orgSentinel, () => { void triggerMore(); }, false);
    } else if (activeLoadMoreObserver) {
      activeLoadMoreObserver.disconnect();
      activeLoadMoreObserver = null;
    }
    restoreSubtabScrollIfChanged(q);

    queryHtmlAll(tabPane, "[data-org-page]").forEach((btn) => {
      btn.onclick = () => {
        const spec = btn.getAttribute("data-org-page") || "";
        const [tabKey, rawPage] = spec.split(":");
        const nextPage = Number(rawPage);
        if (!tabKey || !Number.isFinite(nextPage)) return;
        orgPageByTab[tabKey] = Math.max(0, Math.floor(nextPage));
        renderOrganizeView(q, jobs);
        const wsMain = document.querySelector<HTMLElement>(".ws-main");
        if (wsMain) wsMain.scrollTop = 0;
      };
    });

    // Wire selection checkboxes (with Shift+Click range selection)
    const orgChks = Array.from(queryHtmlAll(el, ".org-del-chk"));
    const orgOrderedIds = orgChks.map((c) => c.getAttribute("data-org-del-id") || "").filter(Boolean);
    orgChks.forEach((chk) => {
      let lastShift = false;
      chk.onclick = (ev) => { lastShift = ev.shiftKey; };
      chk.onchange = () => {
        const jid = chk.getAttribute("data-org-del-id");
        const shift = lastShift;
        lastShift = false;
        if (!jid) return;
        const s = getOrgSelectedSet(q.id);
        const itemBytesMap = getOrgItemBytesMap(q.id);
        const setOne = (id: string, next: boolean) => {
          const had = s.has(id);
          if (had === next) return;
          const targetChk = orgChks.find((c) => c.getAttribute("data-org-del-id") === id);
          const rawBytes = Number(targetChk?.getAttribute("data-org-del-bytes") || 0);
          const knownBytes = jobById.get(id)?.input_bytes ?? (Number.isFinite(rawBytes) && rawBytes > 0 ? rawBytes : (itemBytesMap.get(id) || 0));
          if (knownBytes > 0) itemBytesMap.set(id, knownBytes);
          const curBulk = orgBulkBytesByQueue.get(q.id);
          if (next) {
            s.add(id);
            if (curBulk !== undefined && knownBytes > 0) orgBulkBytesByQueue.set(q.id, curBulk + knownBytes);
          } else {
            s.delete(id);
            if (curBulk !== undefined && knownBytes > 0) orgBulkBytesByQueue.set(q.id, Math.max(0, curBulk - knownBytes));
          }
        };
        const anchor = lastOrgCheckedIdByQueue.get(q.id) ?? selectedJobId;
        const aIdx = shift && anchor ? orgOrderedIds.indexOf(anchor) : -1;
        const tIdx = orgOrderedIds.indexOf(jid);
        if (shift && aIdx >= 0 && tIdx >= 0) {
          const targetChecked = anchor && s.has(anchor) ? true : chk.checked;
          for (let i = Math.min(aIdx, tIdx); i <= Math.max(aIdx, tIdx); i++) {
            setOne(orgOrderedIds[i], targetChecked);
          }
        } else {
          setOne(jid, chk.checked);
        }
        lastOrgCheckedIdByQueue.set(q.id, jid);
        if (s.size === 0) orgBulkBytesByQueue.delete(q.id);
        renderOrganizeView(q, jobs);
        renderActionBar();
      };
    });

    // Select job and show inline preview in sidebar (no popup modal)
    queryHtmlAll(el, "[data-preview-job]").forEach((btn) => {
      btn.onclick = (ev) => {
        ev.stopPropagation();
        const jid = btn.getAttribute("data-preview-job");
        if (jid) {
          selectedJobId = jid;
          sidebarMode = "job";
          sidebarOpen = true;
          renderSidebar();
        }
      };
    });

    // Wire selecting a job card in Largest view
    queryHtmlAll(el, "[data-org-job-card]").forEach((card) => {
      card.onclick = (ev) => {
        if (asElement(ev.target)?.closest("button, input")) return;
        const jid = card.getAttribute("data-org-job-card");
        selectedJobId = jid;
        renderOrganizeView(q, jobs);
        renderSidebar();
        if (jid) void ensureFullJobDetailLoaded(jid);
      };
    });

    // Wire untag / add-tag
    queryHtmlAll(el, "[data-untag]").forEach((btn) => {
      btn.onclick = async (ev) => {
        ev.stopPropagation();
        const [jobId, ...rest] = btn.getAttribute("data-untag").split("::");
        await invoke("tab_untag_resource", { jobId, tagName: rest.join("::") });
        await loadOrganizeOverview(q.id, true);
      };
    });
    queryHtmlAll(el, "[data-add-tag-job]").forEach((btn) => {
      btn.onclick = (ev) => {
        ev.stopPropagation();
        const jobId = btn.getAttribute("data-add-tag-job");
        openPromptModal("Add Tag", "Tag name:", "", async (val) => {
          await invoke("tab_tag_resources", { jobIds: [jobId], tagNames: [val] });
          await loadOrganizeOverview(q.id, true);
        });
      };
    });

    // Side-tab-specific handlers
    queryHtml(el, "#org-fwd-largest")?.addEventListener("click", () => {
      const selIds = Array.from(getOrgSelectedSet(q.id));
      const bufById = bgBuffersByQueue.get(q.id)?.jobsById;
      const selectedVideoIds = selIds.filter((id) => {
        const j = jobById.get(id) ?? bufById?.get(id);
        return !j || !isImagePath(j.source_path);
      });
      if (selectedVideoIds.length === 0) {
        showToast("Select at least one video to forward to Transcode.", "info");
        return;
      }
      openForwardModal(selectedVideoIds, "encode", "selected videos from Organize", false);
    });

    queryHtml(el, "#org-trash-selected")?.addEventListener("click", () => trashOrgSelected(q));

    queryHtml(el, "#org-select-redundant")?.addEventListener("click", async () => {
      const s = getOrgSelectedSet(q.id);
      if (isPaged) {
        try {
          const [ids, totalBytes] = await invoke<[string[], number]>("get_tab_dedupe_recommended_ids", { queueId: q.id });
          s.clear();
          ids.forEach((id) => s.add(id));
          orgBulkBytesByQueue.set(q.id, totalBytes);
        } catch (err) {
          showToast(String(err), "warn");
          return;
        }
      } else {
        groups
          .filter((g) => String(g.match_type || "").startsWith("Exact"))
          .flatMap((g) => g.items)
          .filter((i) => i.role === "trash" && !i.trashed)
          .forEach((i) => {
            const j = jobById.get(i.job_id);
            if (j && !isProtectedSource(j.source_path)) s.add(i.job_id);
          });
      }
      renderOrganizeView(q, jobs);
      renderActionBar();
    });

    queryHtml(el, "#btn-tab-dedupe-scan")?.addEventListener("click", () => triggerTabDedupeScan(q));

    queryHtml(el, "#org-clear-cache")?.addEventListener("click", async (ev) => {
      const btn = ev.currentTarget as HTMLButtonElement | null;
      if (btn?.disabled) return;
      if (btn) {
        btn.disabled = true;
        btn.textContent = "Deleting…";
      }
      try {
        const removed = await invoke("clear_hash_cache");
        showToast(`Deleted ${removed} cached SQLite file hash entr${removed === 1 ? "y" : "ies"}.`, "info");
        await loadOrganizeOverview(q.id, true);
      } catch (err) {
        showToast(String(err), "warn");
        if (btn) {
          btn.disabled = false;
          btn.textContent = "Delete Hash Cache";
        }
      }
    });

    queryHtml(el, "#org-ocr-scan")?.addEventListener("click", () => triggerTabWatermarkScan(q));
    queryHtml(el, "#org-suggest-tags")?.addEventListener("click", () => triggerTabTagSuggestions(q));
    queryHtml(el, "#org-ocr-download")?.addEventListener("click", () => {
      window.dispatchEvent(new CustomEvent("ms-settings-ocr-download"));
    });
    queryHtmlAll(el, "[data-accept-tab-sug]").forEach((btn) => {
      btn.onclick = async () => {
        if ((btn as HTMLButtonElement).disabled) return;
        const raw = btn.getAttribute("data-accept-tab-sug") || "";
        const parts = raw.split("::");
        const jobId = parts[0];
        const assetId = parts[1];
        const tag = parts.slice(2).join("::");
        if (!jobId || !tag) return;
        (btn as HTMLButtonElement).disabled = true;
        try {
          await invoke("tab_tag_resources", { jobIds: [jobId], tagNames: [tag] });
          const cur = tabTagSuggestionsByQueue.get(q.id) || [];
          tabTagSuggestionsByQueue.set(q.id, cur.filter((x) => !(x.asset_id === assetId && x.tag_name === tag)));
          showToast(`Applied tag "${tag}"`, "success");
          await loadOrganizeOverview(q.id, true);
        } catch (err) {
          showToast(String(err), "warn");
          (btn as HTMLButtonElement).disabled = false;
        }
      };
    });
    queryHtmlAll(el, "[data-dismiss-tab-sug]").forEach((btn) => {
      btn.onclick = async () => {
        if ((btn as HTMLButtonElement).disabled) return;
        const raw = btn.getAttribute("data-dismiss-tab-sug") || "";
        const parts = raw.split("::");
        const assetId = parts[0];
        const tag = parts.slice(1).join("::");
        if (!assetId || !tag) return;
        (btn as HTMLButtonElement).disabled = true;
        try {
          await invoke("tags_dismiss_suggestion", { assetId, tagName: tag });
          const cur = tabTagSuggestionsByQueue.get(q.id) || [];
          tabTagSuggestionsByQueue.set(q.id, cur.filter((x) => !(x.asset_id === assetId && x.tag_name === tag)));
          renderOrganizeView(q, jobs);
        } catch (err) {
          showToast(String(err), "warn");
          (btn as HTMLButtonElement).disabled = false;
        }
      };
    });

    queryHtmlAll(el, "[data-apply-wm-tag]").forEach((btn) => {
      btn.onclick = async () => {
        if ((btn as HTMLButtonElement).disabled) return;
        const [jobId, ...rest] = btn.getAttribute("data-apply-wm-tag").split("::");
        const tag = rest.join("::");
        (btn as HTMLButtonElement).disabled = true;
        try {
          await invoke("tab_tag_resources", { jobIds: [jobId], tagNames: [tag] });
          showToast(`Tagged file with "${tag}"`, "success");
          await loadOrganizeOverview(q.id, true);
        } catch (err) {
          showToast(String(err), "warn");
          (btn as HTMLButtonElement).disabled = false;
        }
      };
    });

    queryHtml(el, "#org-batch-tag-btn")?.addEventListener("click", async (ev) => {
      const btn = ev.currentTarget as HTMLButtonElement | null;
      if (btn?.disabled) return;
      const val = queryHtml(el, "#org-batch-tag-input")?.value.trim();
      if (!val) return showToast("Enter a tag name first.", "warn");
      const s = getOrgSelectedSet(q.id);
      const targets = s.size > 0 ? Array.from(s) : jobs.map((j) => j.id);
      if (btn) btn.disabled = true;
      try {
        const count = await invoke("tab_tag_resources", { jobIds: targets, tagNames: [val] });
        showToast(`Tagged ${count} item(s) with "${val}".`, "success");
        await loadOrganizeOverview(q.id, true);
      } catch (err) {
        showToast(String(err), "warn");
        if (btn) btn.disabled = false;
      }
    });

    queryHtml(el, "#org-face-scan")?.addEventListener("click", () => triggerTabFaceScan(q));

    queryHtmlAll(el, "[data-crop-path]").forEach((imgEl) => {
      const cp = imgEl.getAttribute("data-crop-path");
      if (!cp) return;
      loadLocalImageUrl(cp).then((url) => { imgEl.src = url; }).catch(() => {});
    });

    queryHtmlAll(el, "[data-label-face]").forEach((btn) => {
      btn.onclick = async () => {
        if ((btn as HTMLButtonElement).disabled) return;
        const gid = btn.getAttribute("data-label-face");
        if (!gid) return;
        const inp = queryHtmlAs<HTMLInputElement>(el, `#face-name-${CSS.escape(gid)}`);
        const label = inp?.value.trim();
        if (!label) return showToast("Enter a person name first.", "warn");
        (btn as HTMLButtonElement).disabled = true;
        try {
          const tagged = await invoke("tab_label_face_and_tag", { queueId: q.id, groupId: gid, label });
          showToast(`Named "${label}" and tagged ${tagged} matching file(s).`, "success");
          await loadOrganizeOverview(q.id, true);
        } catch (err) {
          showToast(String(err), "warn");
          (btn as HTMLButtonElement).disabled = false;
        }
      };
    });

    queryHtmlAll(el, "[data-pick-move-tag]").forEach((btn) => {
      btn.onclick = () => {
        moveSelectedTag = btn.getAttribute("data-pick-move-tag");
        movePreviewResult = null;
        renderOrganizeView(q, jobs);
      };
    });

    queryHtml(el, "#org-move-tag")?.addEventListener("input", (e) => {
      moveSelectedTag = controlValue(e);
      movePreviewResult = null;
      const prevBtn = queryHtml(el, "#org-move-preview");
      if (prevBtn) prevBtn.disabled = !moveSelectedTag.trim() || !moveFolderTargetDir.trim();
      const execBtn = queryHtml(el, "#org-move-exec");
      if (execBtn) execBtn.disabled = true;
    });

    queryHtml(el, "#org-move-dest")?.addEventListener("input", (e) => {
      moveFolderTargetDir = controlValue(e);
      movePreviewResult = null;
      const prevBtn = queryHtml(el, "#org-move-preview");
      if (prevBtn) prevBtn.disabled = !moveSelectedTag.trim() || !moveFolderTargetDir.trim();
      const execBtn = queryHtml(el, "#org-move-exec");
      if (execBtn) execBtn.disabled = true;
    });

    queryHtml(el, "#org-move-browse")?.addEventListener("click", async () => {
      const dir = await dialog.open({ directory: true, defaultPath: moveFolderTargetDir || q.destination_root || undefined });
      if (dir) {
        moveFolderTargetDir = Array.isArray(dir) ? dir[0] : dir;
        movePreviewResult = null;
        renderOrganizeView(q, jobs);
      }
    });

    queryHtml(el, "#org-move-copy")?.addEventListener("change", (e) => {
      moveCopyOnly = controlChecked(e);
      movePreviewResult = null;
      renderOrganizeView(q, jobs);
    });

    queryHtml(el, "#org-move-subfolders")?.addEventListener("change", (e) => {
      movePreserveSubfolders = controlChecked(e);
      movePreviewResult = null;
      renderOrganizeView(q, jobs);
    });

    queryHtml(el, "#org-move-collision")?.addEventListener("change", (e) => {
      const nextPolicy = controlValue(e);
      if (!isOneOf(nextPolicy, ["keep_existing", "number", "skip"])) return;
      moveCollisionPolicy = nextPolicy;
      movePreviewResult = null;
      renderOrganizeView(q, jobs);
    });

    queryHtml(el, "#org-move-preview")?.addEventListener("click", () => runMoveByTag(q, true));
    queryHtml(el, "#org-move-exec")?.addEventListener("click", () => runMoveByTag(q, false));
  }

  function renderRepairView(q, jobs) {
    const el = $("mode-view-repair");
    const repairedJobs = jobs.filter((j) => {
      const r = snapshot.tab_repair_items?.[j.id];
      return r && ["recovered", "partial_recovery"].includes(r.status) && r.output_path;
    });

    el.innerHTML = `
      <div class="summary-hero-card">
        <div>
          <strong style="font-size:14px;">Non-Destructive Video Diagnosis &amp; Bitstream Recovery</strong>
          <div class="muted" style="font-size:12px;margin-top:3px;">Inspects MP4/MOV atoms, matches reference parameters, and writes a fresh recovered file without altering damaged originals.</div>
        </div>
        ${repairedJobs.length > 0 ? `<button type="button" id="btn-repair-fwd-all" class="btn btn-sm btn-primary">Forward ${repairedJobs.length} Repaired → Transcode</button>` : ""}
      </div>
      <div id="repair-cards-list" class="sidebar-panel-stack"></div>
    `;

    queryHtml(el, "#btn-repair-fwd-all")?.addEventListener("click", () => {
      openForwardModal(repairedJobs.map((j) => j.id), "encode", "verified repaired outputs", true);
    });

    const list = queryHtml(el, "#repair-cards-list");
    for (const j of jobs) {
      const rState = snapshot.tab_repair_items?.[j.id];
      const st = rState?.status || "idle";
      const isDone = ["recovered", "partial_recovery"].includes(st);
      const isBusy = st === "diagnosing" || st === "recovering";
      const lp = repairLiveProgress.get(j.id);
      const repairProgressPct = lp && lp.total_bytes > 0 ? Math.min(100, Math.round((lp.bytes_scanned / lp.total_bytes) * 100)) : 0;

      const badgeCls = isDone ? "badge-ok" : isBusy ? "badge-active" : st === "failed" || st === "unrecoverable" ? "badge-err" : "badge-warn";
      const stText = {
        idle: "Ready to Diagnose / Repair",
        diagnosing: "Diagnosing container…",
        diagnosed: "Diagnosed",
        recovering: "Recovering streams…",
        recovered: "Repaired & Verified",
        partial_recovery: "Partial Recovery",
        failed: "Recovery Failed",
        unrecoverable: "Unrecoverable",
      }[st] || st;

      const diagSummary = rState?.diagnosis
        ? `${rState.diagnosis.anomalies[0] || rState.diagnosis.summary_lines[0] || "Container analyzed"} · Size: ${fmtBytes(rState.diagnosis.file_size)}`
        : (j.error_message || "Click Diagnose or Run Repair to analyze MP4/MOV atoms and streams");

      const card = document.createElement("article");
      card.className = `repair-item-card ${j.id === selectedJobId ? "selected" : ""}`;
      card.innerHTML = `
        <div class="inline-row" style="justify-content:space-between;gap:12px;flex-wrap:wrap;">
          <div class="min-w-0" style="flex:1;">
            <div class="inline-row" style="gap:7px;flex-wrap:wrap;">
              <strong style="font-size:13px;">${escapeHtml(jobFileName(j))}</strong>
              <span class="badge ${badgeCls}">${escapeHtml(stText)}</span>
            </div>
            <div class="muted" style="font-size:11.5px;margin-top:4px;">${escapeHtml(diagSummary)}</div>
            ${rState?.output_path ? `<div style="font-size:11px;color:var(--ok);margin-top:4px;" class="mono truncate">Output: ${escapeHtml(rState.output_path)} (${fmtBytes(rState.output_bytes || 0)})</div>` : ""}
            ${rState?.error ? `<div style="font-size:11px;color:var(--danger);margin-top:4px;">${escapeHtml(rState.error)}</div>` : ""}
          </div>
          <div class="inline-row" style="gap:6px;flex-shrink:0;">
            ${isDone && rState?.output_path ? `
              <button type="button" class="btn btn-sm btn-secondary" data-show-rep="${j.id}">Show</button>
              <button type="button" class="accent-pill-btn" data-fwd-rep="${j.id}">Forward Output →</button>
            ` : `
              <button type="button" class="btn btn-sm btn-secondary" data-diag="${j.id}" ${isBusy ? "disabled" : ""}>Diagnose</button>
              <button type="button" class="btn btn-sm btn-primary" data-run-rep="${j.id}" ${isBusy ? "disabled" : ""}>Run Repair</button>
            `}
            <button type="button" class="btn btn-ghost btn-sm" data-rm="${j.id}" title="Remove from tab">×</button>
          </div>
        </div>
        ${isBusy && lp ? `
          <div class="progress-wrap" style="margin-top:8px;">
            <div class="inline-row" style="justify-content:space-between;font-size:11px;margin-bottom:3px;">
              <span>${escapeHtml(lp.stage || "Working…")}</span>
              <span class="mono muted">${repairProgressPct}%</span>
            </div>
            <div class="progress-track"><div class="progress-fill" style="width:${repairProgressPct}%"></div></div>
          </div>
        ` : ""}
      `;

      card.addEventListener("click", (e) => {
        if (asElement(e.target)?.closest("button")) return;
        selectedJobId = j.id;
        sidebarMode = "job";
        sidebarOpen = true;
        renderAll();
      });
      queryHtml(card, "[data-diag]")?.addEventListener("click", (e) => {
        e.stopPropagation();
        selectedJobId = j.id;
        sidebarMode = "job";
        invoke("run_tab_repair_diagnosis", { queueId: q.id, jobId: j.id });
      });
      queryHtml(card, "[data-run-rep]")?.addEventListener("click", (e) => {
        e.stopPropagation();
        selectedJobId = j.id;
        sidebarMode = "job";
        invoke("run_tab_repair_execute", { queueId: q.id, jobIds: [j.id] });
      });
      queryHtml(card, "[data-show-rep]")?.addEventListener("click", (e) => {
        e.stopPropagation();
        if (rState?.output_path) invoke("reveal_output", { path: rState.output_path });
      });
      queryHtml(card, "[data-fwd-rep]")?.addEventListener("click", (e) => {
        e.stopPropagation();
        openForwardModal([j.id], "encode", "repaired output", true);
      });
      queryHtml(card, "[data-rm]").onclick = (e) => {
        e.stopPropagation();
        removePendingJobs({ jobIds: [j.id] });
      };

      list.appendChild(card);
    }
  }

  // =========================================================================
  // 5. CONTEXTUAL RIGHT SIDEBAR
  // =========================================================================
  function renderSidebar() {
    const sp = $("side-panel");
    sp.classList.toggle("collapsed", !sidebarOpen);
    $("btn-toggle-inspector").setAttribute("aria-expanded", String(sidebarOpen));
    if (!sidebarOpen) {
      if (currentStoryboardInspectionKey) clearStoryboardUiCache(currentStoryboardInspectionKey);
      currentStoryboardInspectionKey = null;
      return;
    }

    const q = activeQueue();
    if (!q) {
      if (currentStoryboardInspectionKey) clearStoryboardUiCache(currentStoryboardInspectionKey);
      currentStoryboardInspectionKey = null;
      return;
    }
    const mode = activeMode(q);
    const jobs = activeQueueJobs();
    if (sidebarMode !== "job" || mode !== "explore" || !selectedJobId) {
      if (currentStoryboardInspectionKey) clearStoryboardUiCache(currentStoryboardInspectionKey);
      currentStoryboardInspectionKey = null;
    }

    const labels = {
      encode: ["Queue Setup", "Preview"],
      explore: ["Tab Resources", "Inspect & Decide"],
      organize: ["Rules", "Preview"],
      repair: ["Repair Policy", "Diagnosis"],
    }[mode] || ["Setup", "Preview"];

    $("sidebar-tab-setup").textContent = labels[0];
    $("sidebar-tab-job").textContent = labels[1];
    $("sidebar-tab-setup").classList.toggle("active", sidebarMode === "setup");
    $("sidebar-tab-job").classList.toggle("active", sidebarMode === "job");

    $("panel-queue-setup").classList.add("hidden");
    $("side-panel-content").classList.add("hidden");
    $("panel-mode-config").classList.add("hidden");
    $("panel-mode-inspect").classList.add("hidden");

    if (sidebarMode === "setup") {
      if (mode === "encode") {
        $("panel-queue-setup").classList.remove("hidden");
        renderQueueSetupPanel(q, jobs);
      } else {
        $("panel-mode-config").classList.remove("hidden");
        renderModeConfigPanel(q, mode, jobs);
      }
    } else {
      if (mode === "encode") {
        $("side-panel-content").classList.remove("hidden");
        renderEncodeJobDetailsPanel(jobs);
      } else {
        $("panel-mode-inspect").classList.remove("hidden");
        renderModeInspectPanel(q, mode, jobs);
      }
    }
  }

  function renderQueueSetupPanel(q: QueueTab, jobs: JobRecord[]) {
    if (!snapshot) return;
    const editable = ["queued", "ready", "needs_attention", "interrupted", "failed", "canceled"];
    const waiting = activeEncodeSubView(q) === "queue" ? jobs.filter((job) => editable.includes(job.status)) : [];
    const selectedWaiting = waiting.filter((job) => queueCheckedIds.has(job.id)).length;
    const completed = jobs.filter((job) => job.status === "completed");
    const presets = snapshot.named_presets;
    chromeState.queueSetup = {
      queue: q,
      profiles: snapshot.profiles,
      presets,
      waitingLabel: !waiting.length ? null : selectedWaiting > 0
        ? `Apply to ${selectedWaiting} selected in queue`
        : `Apply to ${waiting.length} in queue`,
      completedCount: completed.length,
      keptCompletedCount: completed.filter((job) => job.cleanup_outcome !== "trashed").length,
      stagedCount: jobs.filter(isPublishRecoverableJob).length,
      parallelEncodeLimit: snapshot.parallel_encode_limit ?? 1,
      volume: findQueueVolumeInfo(q) || null,
      update: (mutator) => patchActiveQueueSettings(mutator, q.id),
      setParallelLimit: async (limit) => {
        await invoke("set_parallel_encode_limit", { limit });
        await refreshSnapshot();
      },
      selectProfile: async (profileId) => {
        if (profileId) await invoke("select_profile_for_queue", { queueId: q.id, profileId });
      },
      manageProfiles: openProfilesModal,
      applyWaiting: async () => {
        const selected = waiting.filter((job) => queueCheckedIds.has(job.id));
        const targetIds = (selected.length ? selected : waiting).map((job) => job.id);
        if (!targetIds.length || activeQueue()?.id !== q.id || activeEncodeSubView(q) !== "queue") return;
        const updated = await invoke<number>("apply_queue_settings_to_waiting", { queueId: q.id, jobIds: targetIds });
        showToast(`Updated target recipe on ${updated} queued item${updated === 1 ? "" : "s"}.`, "success");
        renderSidebar();
      },
      chooseDestination: async () => {
        const directory = await dialog.open({ directory: true });
        if (directory) await patchActiveQueueSettings((patch) => { patch.destination_root = directory; }, q.id);
      },
      configureReserve: () => {
        const vol = findQueueVolumeInfo(q);
        if (!vol) return showToast("Choose a destination folder first.", "info");
        openPromptModal("Configure Volume Reserve", `Reserve (GiB) for ${vol.mount_point}:`, (vol.reserve_bytes / (1024 ** 3)).toFixed(1), (value) => {
          return invoke("set_volume_reserve", { volumeId: vol.volume_id, mountHint: vol.mount_point, reserveBytes: Math.round((Number(value) || 0) * 1024 ** 3) });
        });
      },
      previewPaths: () => openPreflightPreviewModal(q),
      reviewOriginals: () => openReviewOriginalsModal(q.id),
      compareStaged: () => {
        if (activeQueue()?.id !== q.id) return;
        const ids = activeQueueJobs().filter(isPublishRecoverableJob).map((job) => job.id);
        if (ids.length) openBatchResolveModal(ids);
      },
      savePreset: () => openPromptModal("Save Encode Preset", "Preset name:", "", (name) => {
        return invoke("save_named_preset", { name, recipe: q.recipe });
      }),
      choosePreset: (id) => {
        const preset = presets.find((entry) => entry.id === id);
        if (preset) void patchActiveQueueSettings((patch) => { patch.recipe = { ...preset.recipe }; }, q.id).catch((error) => showToast(String(error), "warn"));
      },
      deletePreset: async (id) => {
        const target = presets.find((entry) => entry.id === id);
        if (!target) return;
        openModal(
          "Delete Saved Preset",
          `<p>Delete saved preset <strong>${escapeHtml(target.name)}</strong>? This cannot be undone.</p>`,
          [
            { label: "Cancel", cls: "btn btn-secondary", onClick: closeModal },
            {
              label: "Delete Preset",
              cls: "btn btn-danger",
              onClick: async () => {
                closeModal();
                try {
                  await invoke("delete_named_preset", { id });
                  showToast(`Deleted preset "${target.name}".`, "info");
                } catch (error) {
                  showToast(String(error), "warn");
                }
              },
            },
          ],
        );
      },
    };
    schedulePreflightPreview(q, { ...defaultOutputConfig(), ...q.output_config });
  }

  function renderEncodeJobDetailsPanel(jobs: JobRecord[]) {
    const job = findJobById(selectedJobId, activeQueue(), jobs);
    if (!job) {
      chromeState.jobDetails = null;
      return;
    }
    const info = jobVideoInfo(job);
    const outputBytes = knownJobOutputBytes(job);
    const isMock = String(job.source_path || "").startsWith("mock://");
    const origReplaced = job.status === "completed" && (
      job.cleanup_outcome === "trashed" || job.destination_path === job.source_path
    );
    const canRevealOriginal = !isMock && Boolean(job.source_path) && !origReplaced;
    const canRevealOutput = !isMock && Boolean((job.status === "completed" && job.destination_path) || job.staged_path);
    chromeState.jobDetails = {
      job,
      name: jobFileName(job),
      duration: info.dur,
      codec: info.codec,
      bitrateMbps: info.mbps,
      recoverable: isPublishRecoverableJob(job),
      outputBytes,
      ratio: fmtRatio(job.input_bytes, outputBytes),
      isImage: isImagePath(job.source_path),
      isMock,
      mediaUrl: jobMediaStreamUrl(job.id),
      inQueueView: activeEncodeSubView(activeQueue()) === "queue",
      openLiveDelta: () => openLivePreviewModal(job.id),
      getPoster: () => getJobPosterForJob(job.id),
      preparePreview: () => prepareInlinePreviewForJob(job.id),
      openExternal: () => { void invoke("open_output_player", { path: job.source_path }).catch((error) => showToast(String(error), "warn")); },
      reloadProbe: () => { void reloadFfprobeData({ jobIds: [job.id], label: jobFileName(job) }); },
      forward: () => openForwardModal([job.id], job.status === "needs_attention" ? "repair" : "explore", "selected file", job.status === "completed"),
      resolve: () => { void openResolveStagedModal(job.id); },
      reveal: () => { void invoke("reveal_staged_file", { jobId: job.id }).catch((error) => showToast(String(error), "warn")); },
      canRevealOriginal,
      canRevealOutput,
      revealOriginal: () => {
        if (job.source_path) {
          void invoke("reveal_output", { path: job.source_path }).catch((error) => showToast(String(error), "warn"));
        }
      },
      revealOutput: () => {
        if (job.status === "completed" && job.destination_path) {
          void invoke("reveal_output", { path: job.destination_path }).catch((error) => showToast(String(error), "warn"));
        } else if (job.staged_path) {
          void invoke("reveal_staged_file", { jobId: job.id }).catch((error) => showToast(String(error), "warn"));
        }
      },
      chooseOutput: async () => {
        const picked = await dialog.save({ defaultPath: job.destination_path });
        if (picked) {
          await invoke("update_pending_job", { jobId: job.id, patch: { destination_path: picked } });
          await refreshSnapshot();
        }
      },
      updatePendingJob: async (patch) => {
        await invoke("update_pending_job", { jobId: job.id, patch });
        await refreshSnapshot();
      },
    };
  }

  function renderModeConfigPanel(q, mode, jobs) {
    const el = $("panel-mode-config");
    const meta = activeTabMeta(q);

    if (mode === "explore") {
      const totalB = jobs.reduce((a, b) => a + (b.input_bytes || 0), 0);
      const protB = jobs.filter((j) => jobDecision(j) === "protected").reduce((a, b) => a + (b.input_bytes || 0), 0);
      const compB = jobs.filter((j) => ["compress_balanced", "compress_compact"].includes(jobDecision(j))).reduce((a, b) => a + (b.input_bytes || 0), 0);
      el.innerHTML = `
        <div class="setup-card">
          <span class="setup-kicker">Resource Bundle Summary</span>
          <div class="mono muted" style="font-size:11px;word-break:break-all;background:var(--surface);padding:7px;border-radius:7px;border:1px solid var(--border);">${escapeHtml(meta.resource_source || `${jobs.length} files attached`)}</div>
          <div class="seg-pair-grid tabular-nums">
            <div style="padding:7px;border-radius:8px;background:var(--surface);border:1px solid var(--border);">
              <div class="muted" style="font-size:10px;">Total Scanned</div>
              <div style="font-size:12.5px;font-weight:700;">${fmtBytes(totalB)}</div>
            </div>
            <div style="padding:7px;border-radius:8px;background:var(--surface);border:1px solid var(--border);">
              <div style="font-size:10px;color:var(--warn);">Protected ★</div>
              <div style="font-size:12.5px;font-weight:700;">${fmtBytes(protB)}</div>
            </div>
          </div>
          <div style="padding:8px;border-radius:8px;background:rgba(16,185,129,0.1);border:1px solid rgba(16,185,129,0.28);">
            <div style="font-size:10px;color:var(--ok);">Tagged for Compression</div>
            <div style="font-size:12px;font-weight:600;">${fmtBytes(compB)} selected</div>
          </div>
        </div>
        <div class="setup-card">
          <span class="setup-kicker">Pipeline Tip</span>
          <p class="muted" style="font-size:11.5px;line-height:1.45;margin:0;">Click any video to load real extracted storyboard frames in <strong>Inspect &amp; Decide</strong>. Mark key masters <strong>★ Keep</strong>, tag the rest <strong>Balanced</strong> or <strong>Compact</strong>, then click <strong>Forward →</strong> to send them straight to a Transcode tab.</p>
        </div>
      `;
    } else if (mode === "organize") {
      const sideTab = organizeSideTab;
      const ov = organizeOverview && organizeOverviewQueueId === q.id ? organizeOverview : null;
      const cacheStats = ov?.hash_cache || snapshot.hash_cache_stats || { entry_count: 0, total_hashed_bytes: 0, cache_bytes_estimate: 0 };
      const tags = ov?.available_tags || [];
      const ocrEng = settingsView.ocrEngine;
      const ocrAiActive = ocrEng && (ocrEng.active_engine === "rust_ai" || ocrEng.active_engine === "python_rapidocr");
      const visionEng = settingsView.visionEngine;
      const visionAiActive = visionEng && visionEng.active_engine === "rust_ai";

      let bodyHtml = "";

      if (sideTab === "duplicates" || sideTab === "catalog_dups") {
        const pctRange = Math.max(0, Math.min(100, Math.round(((dedupePerceptualPct - 60) / (99 - 60)) * 100)));
        bodyHtml = `
          <div class="setup-card">
            <span class="setup-kicker">Duplicate &amp; Similar Scan Rules</span>
            <label class="check-row-card" style="cursor:pointer;"><span class="check-title">Exact BLAKE3 + SHA-256 hash</span><input type="checkbox" id="cfg-ded-sha" class="switch-chk" ${dedupeAlsoSha256 ? "checked" : ""} /></label>
            <label class="check-row-card" style="cursor:pointer;"><span class="check-title">Perceptual match</span><input type="checkbox" id="cfg-ded-perc" class="switch-chk" ${dedupePerceptual ? "checked" : ""} /></label>
            <div class="field-block" style="margin-top:6px;${dedupePerceptual ? "" : "opacity:0.5;pointer-events:none;"}">
              <div class="setup-row-between">
                <span class="field-label">Perceptual Match Threshold</span>
                <div class="inline-row" style="gap:6px;">
                  <span id="cfg-ded-perc-val" class="mono" style="font-size:11.5px;font-weight:600;">≥${dedupePerceptualPct}%</span>
                  ${dedupePerceptualPct !== DEFAULT_DEDUPE_PERCEPTUAL_PCT ? `<button type="button" id="cfg-ded-perc-reset" class="btn-link" style="font-size:10.5px;">Reset ${DEFAULT_DEDUPE_PERCEPTUAL_PCT}%</button>` : ""}
                </div>
              </div>
              <input type="range" id="cfg-ded-perc-pct" min="60" max="99" step="1" value="${dedupePerceptualPct}" class="crf-range-full" style="--range-pct:${pctRange}%" aria-label="Perceptual match similarity percentage" ${dedupePerceptual ? "" : "disabled"} />
              <div class="setup-row-between muted" style="font-size:10px;"><span>60% (Broader)</span><span>Default ${DEFAULT_DEDUPE_PERCEPTUAL_PCT}%</span><span>99% (Strict)</span></div>
            </div>
            ${sideTab === "duplicates" ? `<button type="button" id="cfg-ded-run" class="btn btn-sm btn-secondary" style="margin-top:8px;" ${dedupeScanningQueues.has(q.id) || jobs.length < 2 ? "disabled" : ""} title="${jobs.length < 2 ? "Attach at least 2 files to scan for duplicates" : ""}">Run Duplicate Scan</button>` : ""}
          </div>
          <div class="setup-card">
            <span class="setup-kicker">SQLite Hash Cache</span>
            <div class="muted tabular-nums" style="font-size:11.5px;">${cacheStats.entry_count || 0} cached files · ${fmtBytes(cacheStats.total_hashed_bytes || 0)} indexed (${fmtBytes(cacheStats.cache_bytes_estimate || 0)})</div>
            <button type="button" id="cfg-clear-cache" class="btn btn-sm btn-secondary" ${(cacheStats.entry_count || 0) === 0 ? "disabled" : ""} title="${(cacheStats.entry_count || 0) === 0 ? "Hash cache is already empty" : ""}">Delete Hash Cache</button>
          </div>
        `;
      } else if (sideTab === "largest") {
        const summary = snapshot?.tab_job_summaries?.[q.id];
        const totalCnt = summary ? summary.total_count : jobs.length;
        const totalB = summary ? summary.total_bytes : jobs.reduce((a, b) => a + (b.input_bytes || 0), 0);
        const orgSel = getOrgSelectedSet(q.id);
        bodyHtml = `
          <div class="setup-card">
            <span class="setup-kicker">Storage Summary</span>
            <div class="muted tabular-nums" style="font-size:11.5px;">${totalCnt.toLocaleString()} item${totalCnt === 1 ? "" : "s"} · ${fmtBytes(totalB)} total${orgSel.size > 0 ? ` · ${orgSel.size} selected` : ""}</div>
          </div>
          <div class="setup-card">
            <span class="setup-kicker">Media Tools (Global)</span>
            <div class="sidebar-panel-stack" style="gap:6px;margin-top:6px;font-size:11.5px;">
              <div class="setup-row-between"><span>ExifTool</span><span class="badge ${settingsView.tools.exiftool_path ? "badge-ok" : ""}" title="${settingsView.tools.exiftool_path ? escapeHtml(settingsView.tools.exiftool_path) : "ExifTool not detected"}">${settingsView.tools.exiftool_path ? "Installed" : "Not installed"}</span></div>
              <div class="setup-row-between"><span>PAR2 Parity</span><span class="badge ${settingsView.tools.par2_path ? "badge-ok" : ""}" title="${settingsView.tools.par2_path ? escapeHtml(settingsView.tools.par2_path) : "PAR2 not detected"}">${settingsView.tools.par2_path ? "Installed" : "Not installed"}</span></div>
            </div>
            <div class="inline-row" style="gap:6px;margin-top:10px;flex-wrap:wrap;">
              <button type="button" id="side-set-ffmpeg" class="btn btn-sm btn-secondary">Configure FFmpeg…</button>
            </div>
          </div>
        `;
      } else if (sideTab === "watermarks") {
        const ocrIsAi = !ocrEng || ocrEng.mode !== "heuristic_only";
        const visionIsAi = !visionEng || visionEng.mode !== "fast_rust";
        bodyHtml = `
          <div class="setup-card">
            <div class="setup-row-between">
              <span class="setup-kicker" style="margin:0;">OCR Engine (Global)</span>
              ${ocrEng ? `<span class="badge ${ocrAiActive ? "badge-ok" : ""}" title="${escapeHtml(ocrEng.active_engine_label)}">${escapeHtml(ocrEng.active_engine_label)}</span>` : `<span class="badge">Checking…</span>`}
            </div>
            <div class="muted" style="font-size:11.5px;margin-top:4px;">Native Rust AI OCR (PP-OCRv6, 50+ languages) or fast classical corner-overlay heuristics.</div>
            <div class="mode-switcher settings-seg" style="margin-top:8px;" role="group" aria-label="OCR Engine Method">
              <button type="button" class="tab-mode-btn ${ocrIsAi ? "active" : ""}" data-side-ocr-mode="rust_ai">AI (PP-OCRv6)</button>
              <button type="button" class="tab-mode-btn ${!ocrIsAi ? "active" : ""}" data-side-ocr-mode="heuristic_only">Classical</button>
            </div>
            ${ocrIsAi ? `
              <div style="margin-top:8px;">
                ${ocrEng && !ocrEng.rust_models_ready
                  ? renderSideModelDownloadBtnHtml("side-set-ocr-dl", "ocr", settingsView.ocrDownloading, "Download AI OCR Models", "Downloading PP-OCRv6…", settingsView.ocrDownloadProgress)
                  : ocrEng?.rust_models_ready
                    ? `<span class="muted mono" style="font-size:11px;">PP-OCRv6 ready (${fmtBytes(ocrEng.rust_models_bytes)})</span>`
                    : ""}
              </div>
            ` : ""}
            ${settingsView.ocrDownloadError ? `<div style="color:var(--err);font-size:11px;margin-top:6px;">${escapeHtml(settingsView.ocrDownloadError)}</div>` : ""}
          </div>
          <div class="setup-card">
            <div class="setup-row-between">
              <span class="setup-kicker" style="margin:0;">Visual Tagging Engine (Global)</span>
              ${visionEng ? `<span class="badge ${visionAiActive ? "badge-ok" : ""}" title="${escapeHtml(visionEng.active_engine_label)}">${escapeHtml(visionEng.active_engine_label)}</span>` : `<span class="badge">Checking…</span>`}
            </div>
            <div class="muted" style="font-size:11.5px;margin-top:4px;">Native Rust SigLIP 2 ONNX embeddings or fast zero-download classical vectors.</div>
            <div class="mode-switcher settings-seg" style="margin-top:8px;" role="group" aria-label="Vision Engine Method">
              <button type="button" class="tab-mode-btn ${visionIsAi ? "active" : ""}" data-side-vision-mode="rust_ai">AI (SigLIP 2)</button>
              <button type="button" class="tab-mode-btn ${!visionIsAi ? "active" : ""}" data-side-vision-mode="fast_rust">Classical</button>
            </div>
            ${visionIsAi ? `
              <div style="margin-top:8px;">
                ${visionEng && !visionEng.rust_model_ready
                  ? renderSideModelDownloadBtnHtml("side-set-vision-dl", "vision", settingsView.visionDownloading, "Download Vision Model", "Downloading SigLIP 2…", settingsView.visionDownloadProgress)
                  : visionEng?.rust_model_ready
                    ? `<span class="muted mono" style="font-size:11px;">SigLIP 2 ready (${fmtBytes(visionEng.rust_model_bytes)})</span>`
                    : ""}
              </div>
            ` : ""}
            ${settingsView.visionDownloadError ? `<div style="color:var(--err);font-size:11px;margin-top:6px;">${escapeHtml(settingsView.visionDownloadError)}</div>` : ""}
          </div>
          <div class="setup-card">
            <span class="setup-kicker">Tags in This Tab (${tags.length})</span>
            <div class="inline-row" style="gap:4px;flex-wrap:wrap;">
              ${tags.length > 0 ? tags.map((t) => `<span class="tag-chip">${escapeHtml(t)}</span>`).join("") : `<span class="muted" style="font-size:11px;">No tags yet — extract watermarks, group faces, or add tags manually.</span>`}
            </div>
          </div>
        `;
      } else if (sideTab === "faces" || sideTab === "catalog_people") {
        const faceEng = settingsView.faceEngine;
        const faceIsAi = !faceEng || faceEng.mode !== "classical";
        const faceIsQuality = faceEng?.mode === "ai_quality";
        const faceSelectedReady = faceIsQuality ? Boolean(faceEng?.quality_models_ready) : Boolean(faceEng?.fast_models_ready);
        const faceSelectedBytes = faceIsQuality ? (faceEng?.quality_models_bytes ?? 0) : (faceEng?.fast_models_bytes ?? 0);
        const faceAiActive = faceEng?.active_engine === "ai_fast" || faceEng?.active_engine === "ai_quality";
        bodyHtml = `
          <div class="setup-card">
            <div class="setup-row-between">
              <span class="setup-kicker" style="margin:0;">People &amp; Face Grouping (Global)</span>
              ${faceEng ? `<span class="badge ${faceAiActive ? "badge-ok" : ""}" title="${escapeHtml(faceEng.active_engine_label)}">${escapeHtml(faceEng.active_engine_label)}</span>` : `<span class="badge">Checking…</span>`}
            </div>
            <label class="check-row-card" style="cursor:pointer;margin-top:6px;">
              <div class="min-w-0">
                <div class="check-title" style="font-size:12px;">Anonymous Face Grouping</div>
                <div class="check-sub" style="font-size:11px;">Enable opt-in local face clustering across all tabs</div>
              </div>
              <input type="checkbox" id="side-set-faces-enabled" class="switch-chk" ${settingsView.facesEnabled ? "checked" : ""} />
            </label>
            <div class="mode-switcher settings-seg" style="margin-top:8px;" role="group" aria-label="Face Grouping Method">
              <button type="button" class="tab-mode-btn ${faceIsAi ? "active" : ""}" data-side-face-mode="${faceIsQuality ? "ai_quality" : "ai_fast"}">AI</button>
              <button type="button" class="tab-mode-btn ${!faceIsAi ? "active" : ""}" data-side-face-mode="classical">Classical</button>
            </div>
            ${faceIsAi ? `
              <div class="mode-switcher settings-seg" style="margin-top:6px;" role="group" aria-label="Face AI Model Tier">
                <button type="button" class="tab-mode-btn ${!faceIsQuality ? "active" : ""}" data-side-face-mode="ai_fast">Fast (MobileFaceNet)</button>
                <button type="button" class="tab-mode-btn ${faceIsQuality ? "active" : ""}" data-side-face-mode="ai_quality">Best (ArcFace)</button>
              </div>
              <div style="margin-top:8px;">
                ${faceEng && !faceSelectedReady
                  ? renderSideModelDownloadBtnHtml("side-set-face-dl", "face", settingsView.faceDownloading, faceIsQuality ? "Download ArcFace Models" : "Download Fast Face Models", faceIsQuality ? "Downloading ArcFace…" : "Downloading Face Models…", settingsView.faceDownloadProgress)
                  : faceEng && faceSelectedReady
                    ? `<span class="muted mono" style="font-size:11px;">${faceIsQuality ? "YuNet + ArcFace" : "YuNet + MobileFaceNet"} ready (${fmtBytes(faceSelectedBytes)})</span>`
                    : ""}
              </div>
            ` : ""}
            ${settingsView.faceDownloadError ? `<div style="color:var(--err);font-size:11px;margin-top:6px;">${escapeHtml(settingsView.faceDownloadError)}</div>` : ""}
            <div class="muted" style="font-size:11px;margin-top:6px;">Face embeddings stay strictly on your device. You can purge biometric data anytime from Settings → Privacy &amp; Biometrics.</div>
          </div>
        `;
      } else if (sideTab === "folder" || sideTab === "batch" || sideTab === "library") {
        bodyHtml = `
          <div class="setup-card">
            <span class="setup-kicker">Metadata &amp; Local AI (Global)</span>
            <div class="sidebar-panel-stack" style="gap:6px;margin-top:6px;font-size:11.5px;">
              <div class="setup-row-between"><span>ExifTool Metadata</span><span class="badge ${settingsView.tools.exiftool_path ? "badge-ok" : ""}" title="${settingsView.tools.exiftool_path ? escapeHtml(settingsView.tools.exiftool_path) : "ExifTool not detected"}">${settingsView.tools.exiftool_path ? "Installed" : "Not installed"}</span></div>
              <div class="setup-row-between"><span>Local LLM Assistant</span><span class="badge ${settingsView.llm.enabled ? "badge-ok" : ""}" title="${settingsView.llm.enabled ? escapeHtml(settingsView.llm.model_name || settingsView.llm.provider) : "Local LLM disabled"}">${settingsView.llm.enabled ? escapeHtml(settingsView.llm.model_name || settingsView.llm.provider) : "Disabled"}</span></div>
              <div class="setup-row-between"><span>AI OCR Engine</span><span class="badge ${ocrAiActive ? "badge-ok" : ""}" title="${escapeHtml(ocrEng?.active_engine_label || "Checking…")}">${escapeHtml(ocrEng?.active_engine_label || "Checking…")}</span></div>
              <div class="setup-row-between"><span>Visual Tagging</span><span class="badge ${visionAiActive ? "badge-ok" : ""}" title="${escapeHtml(visionEng?.active_engine_label || "Checking…")}">${escapeHtml(visionEng?.active_engine_label || "Checking…")}</span></div>
            </div>
          </div>
          ${sideTab === "folder" ? `
            <div class="setup-card">
              <span class="setup-kicker">Tags in This Tab (${tags.length})</span>
              <div class="inline-row" style="gap:4px;flex-wrap:wrap;">
                ${tags.length > 0 ? tags.map((t) => `<span class="tag-chip">${escapeHtml(t)}</span>`).join("") : `<span class="muted" style="font-size:11px;">No tags yet.</span>`}
              </div>
            </div>
          ` : ""}
        `;
      } else {
        bodyHtml = `
          <div class="setup-card">
            <span class="setup-kicker">Archival Tools (Global)</span>
            <div class="sidebar-panel-stack" style="gap:6px;margin-top:6px;font-size:11.5px;">
              <div class="setup-row-between"><span>ExifTool</span><span class="badge ${settingsView.tools.exiftool_path ? "badge-ok" : ""}" title="${settingsView.tools.exiftool_path ? escapeHtml(settingsView.tools.exiftool_path) : "ExifTool not detected"}">${settingsView.tools.exiftool_path ? "Installed" : "Not installed"}</span></div>
              <div class="setup-row-between"><span>PAR2 Parity</span><span class="badge ${settingsView.tools.par2_path ? "badge-ok" : ""}" title="${settingsView.tools.par2_path ? escapeHtml(settingsView.tools.par2_path) : "PAR2 not detected"}">${settingsView.tools.par2_path ? "Installed" : "Not installed"}</span></div>
            </div>
            <div class="inline-row" style="gap:6px;margin-top:10px;flex-wrap:wrap;">
              <button type="button" id="side-set-ffmpeg" class="btn btn-sm btn-secondary">Configure FFmpeg…</button>
              <button type="button" id="side-set-backup" class="btn btn-sm btn-ghost">Backup Catalog…</button>
            </div>
          </div>
        `;
      }

      el.innerHTML = `
        ${bodyHtml}
        <div class="setup-card">
          <button type="button" id="side-set-open-all" class="btn btn-sm btn-secondary" style="width:100%;">Open All Global Settings…</button>
        </div>
      `;

      const dedSha = queryHtmlAs<HTMLInputElement>(el, "#cfg-ded-sha");
      const catSha = document.getElementById("chk-dup-sha256") as HTMLInputElement | null;
      if (dedSha) {
        if (sideTab === "catalog_dups" && catSha) dedSha.checked = catSha.checked;
        dedSha.onchange = (e) => {
          dedupeAlsoSha256 = controlChecked(e);
          if (catSha) catSha.checked = dedupeAlsoSha256;
        };
      }
      const dedPerc = queryHtmlAs<HTMLInputElement>(el, "#cfg-ded-perc");
      const catPerc = document.getElementById("chk-dup-perceptual") as HTMLInputElement | null;
      if (dedPerc) {
        if (sideTab === "catalog_dups" && catPerc) dedPerc.checked = catPerc.checked;
        dedPerc.onchange = (e) => {
          dedupePerceptual = controlChecked(e);
          if (catPerc) catPerc.checked = dedupePerceptual;
          renderSidebar();
        };
      }
      const dedPercRange = queryHtml(el, "#cfg-ded-perc-pct");
      if (dedPercRange) {
        dedPercRange.oninput = (e) => {
          const val = Math.max(60, Math.min(99, Math.round(Number(controlValue(e)) || DEFAULT_DEDUPE_PERCEPTUAL_PCT)));
          dedupePerceptualPct = val;
          localStorage.setItem("ms_dedupe_perceptual_pct", String(val));
          const lbl = queryHtml(el, "#cfg-ded-perc-val");
          if (lbl) lbl.textContent = `≥${val}%`;
          const pct = Math.max(0, Math.min(100, Math.round(((val - 60) / (99 - 60)) * 100)));
          dedPercRange.style.setProperty("--range-pct", `${pct}%`);
        };
        dedPercRange.onchange = () => { renderSidebar(); };
      }
      queryHtml(el, "#cfg-ded-perc-reset")?.addEventListener("click", () => {
        dedupePerceptualPct = DEFAULT_DEDUPE_PERCEPTUAL_PCT;
        localStorage.setItem("ms_dedupe_perceptual_pct", String(DEFAULT_DEDUPE_PERCEPTUAL_PCT));
        renderSidebar();
      });
      const dedRun = queryHtml(el, "#cfg-ded-run");
      if (dedRun) dedRun.onclick = () => triggerTabDedupeScan(q);
      const clearCache = queryHtmlAs<HTMLButtonElement>(el, "#cfg-clear-cache");
      if (clearCache) clearCache.onclick = async () => {
        if (clearCache.disabled) return;
        clearCache.disabled = true;
        clearCache.textContent = "Deleting…";
        try {
          const removed = await invoke("clear_hash_cache");
          showToast(`Deleted ${removed} cached SQLite file hash entr${removed === 1 ? "y" : "ies"}.`, "info");
          await loadOrganizeOverview(q.id, true);
        } catch (err) {
          showToast(String(err), "warn");
          clearCache.disabled = false;
          clearCache.textContent = "Delete Hash Cache";
        }
      };
      queryHtmlAll(el, "[data-side-ocr-mode]").forEach((btn) => {
        btn.addEventListener("click", () => {
          const m = btn.getAttribute("data-side-ocr-mode");
          if (m) window.dispatchEvent(new CustomEvent("ms-settings-ocr-mode", { detail: { mode: m } }));
        });
      });
      queryHtml(el, "#side-set-ocr-dl")?.addEventListener("click", () => {
        window.dispatchEvent(new CustomEvent("ms-settings-ocr-download"));
      });
      queryHtmlAll(el, "[data-side-vision-mode]").forEach((btn) => {
        btn.addEventListener("click", () => {
          const m = btn.getAttribute("data-side-vision-mode");
          if (m) window.dispatchEvent(new CustomEvent("ms-settings-vision-mode", { detail: { mode: m } }));
        });
      });
      queryHtml(el, "#side-set-vision-dl")?.addEventListener("click", () => {
        window.dispatchEvent(new CustomEvent("ms-settings-vision-download"));
      });
      queryHtmlAll(el, "[data-side-face-mode]").forEach((btn) => {
        btn.addEventListener("click", () => {
          const m = btn.getAttribute("data-side-face-mode");
          if (m) window.dispatchEvent(new CustomEvent("ms-settings-face-mode", { detail: { mode: m } }));
        });
      });
      queryHtml(el, "#side-set-face-dl")?.addEventListener("click", () => {
        window.dispatchEvent(new CustomEvent("ms-settings-face-download", { detail: { profile: settingsView.faceEngine?.mode } }));
      });
      queryHtml(el, "#side-set-faces-enabled")?.addEventListener("change", (ev) => {
        const enabled = (ev.currentTarget as HTMLInputElement).checked;
        window.dispatchEvent(new CustomEvent("ms-settings-faces-enabled", { detail: { enabled } }));
      });
      queryHtml(el, "#side-set-ffmpeg")?.addEventListener("click", () => {
        window.dispatchEvent(new CustomEvent("ms-open-tools-modal"));
      });
      queryHtml(el, "#side-set-backup")?.addEventListener("click", () => {
        window.dispatchEvent(new CustomEvent("ms-settings-backup-catalog"));
      });
      queryHtml(el, "#side-set-open-all")?.addEventListener("click", () => {
        window.dispatchEvent(new CustomEvent("ms-open-settings-tab"));
        window.dispatchEvent(new CustomEvent("ms-request-switch-view", { detail: { view: "settings" } }));
      });
    } else {
      el.innerHTML = `
        <div class="setup-card">
          <span class="setup-kicker">Repair Policy &amp; References</span>
          <div class="field-block">
            <div class="setup-row-between">
              <span class="field-label">Reference Videos (${meta.repair_refs.length})</span>
              <button type="button" id="rp-add-ref" class="btn-link">+ Add ref…</button>
            </div>
            <div id="rp-refs-list" class="sidebar-panel-stack" style="gap:4px;">
              ${meta.repair_refs.length === 0 ? `<span class="muted" style="font-size:11px;">None (recommended if moov is missing)</span>` : meta.repair_refs.map((p, idx) => `
                <div class="inline-row" style="justify-content:space-between;padding:4px 7px;border-radius:6px;background:var(--surface);border:1px solid var(--border);font-size:11px;">
                  <span class="truncate mono">${escapeHtml(p.split(/[\\/]/).pop())}</span>
                  <button type="button" class="btn-link" data-rm-ref="${idx}">×</button>
                </div>
              `).join("")}
            </div>
          </div>
          <label class="check-row-card" style="cursor:pointer;"><span class="check-title">Deep bitstream &amp; candidate scan</span><input type="checkbox" id="rp-deep" class="switch-chk" ${meta.repair_deep_scan ? "checked" : ""} /></label>
          <label class="check-row-card" style="cursor:pointer;"><span class="check-title">Prioritize video-only (omit audio)</span><input type="checkbox" id="rp-vonly" class="switch-chk" ${meta.repair_video_only ? "checked" : ""} /></label>
          <div class="setup-row-between">
            <span class="field-label">Timeout (s)</span>
            <input type="number" id="rp-timeout" min="15" max="3600" value="${meta.repair_timeout_secs || 300}" style="width:72px;" />
          </div>
        </div>
      `;
      queryHtml(el, "#rp-add-ref").onclick = async () => {
        const res = await dialog.open({ multiple: true });
        if (!res) return;
        const nextRefs = [...meta.repair_refs, ...(Array.isArray(res) ? res : [res])];
        await invoke("set_tab_workspace_meta", { queueId: q.id, meta: { ...meta, repair_refs: Array.from(new Set(nextRefs)) } });
      };
      queryHtmlAll(el, "[data-rm-ref]").forEach((b) => {
        b.onclick = () => {
          const idx = Number(b.getAttribute("data-rm-ref"));
          const nextRefs = meta.repair_refs.filter((_, i) => i !== idx);
          invoke("set_tab_workspace_meta", { queueId: q.id, meta: { ...meta, repair_refs: nextRefs } });
        };
      });
      const saveRepairMeta = () => {
        invoke("set_tab_workspace_meta", {
          queueId: q.id,
          meta: {
            ...meta,
            repair_deep_scan: queryHtml(el, "#rp-deep").checked,
            repair_video_only: queryHtml(el, "#rp-vonly").checked,
            repair_timeout_secs: Number(queryHtml(el, "#rp-timeout").value) || 300,
          },
        });
      };
      queryHtml(el, "#rp-deep").onchange = saveRepairMeta;
      queryHtml(el, "#rp-vonly").onchange = saveRepairMeta;
      queryHtml(el, "#rp-timeout").onchange = saveRepairMeta;
    }
  }

  function renderModeInspectPanel(q, mode, jobs) {
    const el = $("panel-mode-inspect");
    const j = findJobById(selectedJobId, q, jobs);

    if (mode === "organize") {
      if (!j) {
        el.innerHTML = `<div class="setup-card" style="text-align:center;padding:24px;"><span class="muted" style="font-size:12px;">Select a file in Organize to play it inline or edit tags.</span></div>`;
        return;
      }
      const tags = (organizeOverview && organizeOverviewQueueId === q.id ? organizeOverview.job_tags?.[j.id] : []) || [];
      const isImg = isImagePath(j.source_path);
      const isMock = String(j.source_path || "").startsWith("mock://");
      const mediaUrl = jobMediaStreamUrl(j.id);
      const info = jobVideoInfo(j);
      const showPreview = settingsView.showInlinePreview;
      const previewMuted = settingsView.previewMuted;
      el.innerHTML = `
        <div class="setup-card">
          <div class="setup-card-head">
            <span class="setup-kicker">Preview</span>
            <div class="inline-row" style="gap:8px;">
              ${showPreview && !isImg && !isMock ? `<button type="button" id="org-ins-toggle-mute" class="btn-link" aria-pressed="${previewMuted ? "true" : "false"}" title="${previewMuted ? "Unmute all preview videos" : "Mute all preview videos"}">${previewMuted ? "Muted (All)" : "Mute All"}</button>` : ""}
              <button type="button" id="org-ins-toggle-preview" class="btn-link" title="${showPreview ? "Hide inline media preview" : "Show inline media preview"}">${showPreview ? "Hide Preview" : "Show Preview"}</button>
            </div>
          </div>
          ${showPreview ? `
          <div id="org-inline-stage" class="inline-player-stage">
            ${isMock
              ? `<div class="inline-player-fallback"><span>Synthetic mock video (virtual filesystem — no disk media to play).</span></div>`
              : isImg
                ? `<img id="org-inline-img" src="${escapeHtml(mediaUrl)}" alt="${escapeHtml(jobFileName(j))}" />`
                : `<video id="org-inline-video" controls playsinline ${previewMuted ? "muted" : ""} preload="metadata" src="${escapeHtml(mediaUrl)}"></video><div id="org-inline-loading" class="inline-player-loading-overlay"><div class="inline-player-spinner" aria-hidden="true"></div><span>Loading preview…</span></div>`
            }
          </div>
          <div id="org-inline-notice" class="inline-player-notice hidden" role="status"></div>` : ""}
          <div style="font-size:13px;font-weight:700;word-break:break-all;">${escapeHtml(jobFileName(j))}</div>
          <div class="mono muted" style="font-size:11px;word-break:break-all;">${escapeHtml(j.source_path)}</div>
          <div class="muted tabular-nums" style="font-size:11.5px;">${fmtBytes(j.input_bytes)} · ${isImg ? "Image" : `${escapeHtml(info.res)} · ${fmtDuration(info.dur)}`}</div>
        </div>
        <div class="setup-card">
          <span class="setup-kicker">Tags (${tags.length})</span>
          <div class="inline-row" style="gap:4px;flex-wrap:wrap;">
            ${tags.length > 0 ? tags.map((t) => `<span class="tag-chip">${escapeHtml(t)}<button type="button" class="tag-chip-x" data-ins-untag="${escapeHtml(t)}">×</button></span>`).join("") : `<span class="muted" style="font-size:11px;">No tags yet.</span>`}
          </div>
          <div class="inline-row" style="gap:6px;margin-top:4px;">
            <input type="text" id="org-ins-tag-inp" class="full-input" placeholder="Add tag…" />
            <button type="button" id="org-ins-tag-add" class="btn btn-sm btn-secondary">Add</button>
          </div>
        </div>
      `;
      queryHtml(el, "#org-ins-toggle-preview")?.addEventListener("click", () => {
        window.dispatchEvent(new CustomEvent("ms-settings-show-inline-preview", { detail: { enabled: !settingsView.showInlinePreview } }));
      });
      const vid = showPreview ? (queryHtml(el, "#org-inline-video") as HTMLVideoElement | null) : null;
      if (vid) {
        vid.muted = settingsView.previewMuted;
      }
      queryHtml(el, "#org-ins-toggle-mute")?.addEventListener("click", (ev) => {
        const nextMuted = !settingsView.previewMuted;
        window.dispatchEvent(new CustomEvent("ms-settings-preview-muted", { detail: { enabled: nextMuted } }));
        if (vid) vid.muted = nextMuted;
        const btn = ev.currentTarget as HTMLButtonElement | null;
        if (btn) {
          btn.textContent = nextMuted ? "Muted (All)" : "Mute All";
          btn.setAttribute("aria-pressed", nextMuted ? "true" : "false");
          btn.title = nextMuted ? "Unmute all preview videos" : "Mute all preview videos";
        }
      });
      if (vid) {
        const reqJobId = j.id;
        const openExternalBtn = () => {
          void invoke("open_output_player", { path: j.source_path }).catch((err) => showToast(String(err), "warn"));
        };
        let cachedPosterUrl: string | null = null;
        let videoFailed = false;
        const hideLoadingOverlay = () => {
          queryHtml(el, "#org-inline-loading")?.remove();
        };
        const showPosterFallback = (url: string) => {
          const stage = queryHtml(el, "#org-inline-stage");
          const notice = queryHtml(el, "#org-inline-notice");
          if (!stage || !stage.isConnected || selectedJobId !== reqJobId) return;
          stage.innerHTML = `<img id="org-inline-img" src="${escapeHtml(url)}" alt="${escapeHtml(jobFileName(j))}" />`;
          if (notice && notice.isConnected) {
            notice.className = "inline-player-notice inline-player-notice-col";
            notice.innerHTML = `<div class="inline-player-notice-head"><svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3Z"/><path d="M12 9v4"/><path d="M12 17h.01"/></svg><span>Cached preview image — original format isn't natively playable in the embedded player.</span></div><button type="button" id="org-inline-ext" class="btn btn-sm btn-secondary" style="align-self:flex-start;">Open in Default Player</button>`;
            queryHtml(notice, "#org-inline-ext")?.addEventListener("click", openExternalBtn);
          }
        };
        vid.onloadedmetadata = hideLoadingOverlay;
        vid.onloadeddata = hideLoadingOverlay;
        void getJobPosterForJob(reqJobId)
          .then((res) => {
            if (selectedJobId !== reqJobId || !settingsView.showInlinePreview) return;
            cachedPosterUrl = res.url;
            hideLoadingOverlay();
            if (videoFailed) {
              showPosterFallback(res.url);
            } else if (vid.isConnected) {
              vid.poster = res.url;
            }
          })
          .catch((err) => {
            if (selectedJobId !== reqJobId) return;
            const msg = String(err);
            if (msg.includes("__POSTER_PREEMPTED__")) return;
            hideLoadingOverlay();
            if (!videoFailed) return;
            const stage = queryHtml(el, "#org-inline-stage");
            if (!stage || !stage.isConnected) return;
            stage.innerHTML = `<div class="inline-player-fallback"><span>Preview unavailable: ${escapeHtml(msg)}</span><button type="button" id="org-inline-ext" class="btn btn-sm btn-secondary">Open in Default Player</button></div>`;
            queryHtml(stage, "#org-inline-ext")?.addEventListener("click", openExternalBtn);
          });
        vid.onerror = () => {
          videoFailed = true;
          if (cachedPosterUrl) {
            showPosterFallback(cachedPosterUrl);
            return;
          }
          const stage = queryHtml(el, "#org-inline-stage");
          if (!stage) return;
          stage.innerHTML = `<div class="inline-player-fallback"><div class="inline-player-spinner" aria-hidden="true"></div><span>Loading preview image…</span></div>`;
        };
      }
      queryHtmlAll(el, "[data-ins-untag]").forEach((b) => {
        b.onclick = async () => {
          await invoke("tab_untag_resource", { jobId: j.id, tagName: b.getAttribute("data-ins-untag") });
          await loadOrganizeOverview(q.id, true);
        };
      });
      queryHtml(el, "#org-ins-tag-add").onclick = async () => {
        const val = queryHtml(el, "#org-ins-tag-inp").value.trim();
        if (!val) return;
        await invoke("tab_tag_resources", { jobIds: [j.id], tagNames: [val] });
        await loadOrganizeOverview(q.id, true);
      };
      return;
    }

    if (!j) {
      el.innerHTML = `<div class="setup-card" style="text-align:center;padding:24px;"><span class="muted" style="font-size:12px;">Select an item on the left to inspect it.</span></div>`;
      return;
    }

    if (mode === "repair") {
      const rState = snapshot.tab_repair_items?.[j.id];
      const diag = rState?.diagnosis;
      const rep = rState?.report;
      const protoBase = navigator.userAgent.includes("Windows") ? "http://preview.localhost" : "preview://localhost";
      el.innerHTML = `
        <div class="setup-card">
          <span class="setup-kicker">Repair Diagnosis</span>
          <div style="font-size:12.5px;font-weight:600;word-break:break-all;">${escapeHtml(jobFileName(j))}</div>
          ${diag ? `
            <div class="muted tabular-nums" style="font-size:11px;">
              Size: ${fmtBytes(diag.file_size)} · SHA-256: <span class="mono">${escapeHtml(diag.sha256.slice(0, 14))}…</span>
            </div>
            ${diag.anomalies.length ? `<ul style="margin:4px 0 0 16px;padding:0;font-size:11px;color:var(--warn);">${diag.anomalies.map((x) => `<li>${escapeHtml(x)}</li>`).join("")}</ul>` : ""}
            ${diag.atoms.length ? `<div class="muted mono" style="font-size:10.5px;margin-top:4px;">Atoms: ${diag.atoms.slice(0, 8).map((a) => `${a.tag}(${fmtBytes(a.declared_size)})`).join(" → ")}</div>` : ""}
          ` : `<p class="muted" style="font-size:11.5px;margin:0;">Click <strong>Diagnose</strong> or <strong>Run Repair</strong> to inspect MP4 atoms and recover streams.</p>`}
        </div>
        ${rState?.preview_sheet_filename ? `
          <div class="setup-card">
            <span class="setup-kicker">Recovered Contact Sheet</span>
            <img src="${protoBase}/${encodeURIComponent(rState.preview_sheet_filename)}" style="width:100%;border-radius:8px;border:1px solid var(--border);" alt="Recovered contact sheet" />
          </div>
        ` : ""}
        ${rep ? `
          <div class="setup-card">
            <span class="setup-kicker">Recovery Report</span>
            <div style="font-size:11.5px;">Strategy: <strong>${escapeHtml(rep.selected_strategy || "—")}</strong></div>
            <div class="muted tabular-nums" style="font-size:11px;">Frames: ${rep.candidates.find((candidate) => candidate.strategy_name === rep.selected_strategy)?.decoded_video_frames ?? "—"} · Duration: ${fmtDuration(rep.candidates.find((candidate) => candidate.strategy_name === rep.selected_strategy)?.recovered_duration_secs || 0)} · Integrity: ${rep.input_untouched_verified ? "Original untouched ✓" : "—"}</div>
            <div class="inline-row" style="gap:6px;margin-top:4px;">
              <button type="button" id="rep-exp-json" class="btn btn-sm btn-secondary">Export JSON</button>
              <button type="button" id="rep-exp-txt" class="btn btn-sm btn-secondary">Export TXT</button>
            </div>
          </div>
        ` : ""}
      `;
      queryHtml(el, "#rep-exp-json")?.addEventListener("click", async () => {
        const dest = await dialog.save({ defaultPath: `${jobFileName(j)}.recovery.json` });
        if (dest) invoke("export_tab_repair_report", { jobId: j.id, destPath: dest, format: "json" });
      });
      queryHtml(el, "#rep-exp-txt")?.addEventListener("click", async () => {
        const dest = await dialog.save({ defaultPath: `${jobFileName(j)}.recovery.txt` });
        if (dest) invoke("export_tab_repair_report", { jobId: j.id, destPath: dest, format: "txt" });
      });
      return;
    }

    // Explore Inspector with REAL 6-Frame Storyboard via get_comparison_frame!
    const dec = jobDecision(j);
    const info = jobVideoInfo(j);
    const stamps = [0.10, 0.25, 0.40, 0.60, 0.75, 0.90];
    const storyboardKey = storyboardCacheKey(j);
    if (currentStoryboardInspectionKey !== storyboardKey) {
      if (currentStoryboardInspectionKey) clearStoryboardUiCache(currentStoryboardInspectionKey);
      clearStoryboardUiCache(storyboardKey);
      currentStoryboardInspectionKey = storyboardKey;
    }
    const cachedUrls = storyboardCache.get(storyboardKey);
    const sbErr = storyboardErrorByJob.get(storyboardKey);

    el.innerHTML = `
      <div class="setup-card">
        <div class="setup-card-head">
          <span class="setup-kicker">6-Frame Scene Preview</span>
          <div class="inline-row" style="gap:8px;">
            ${sbErr ? `<button type="button" id="ins-sb-retry" class="btn-link">Retry Frames</button>` : ""}
            <button type="button" id="ins-preview-15" class="btn-link">15s Compare</button>
          </div>
        </div>
        <div class="storyboard-grid">
          ${stamps.map((pct, i) => `
            <div class="storyboard-cell">
              ${cachedUrls && cachedUrls[i] ? `<img src="${cachedUrls[i]}" alt="Frame ${Math.round(pct * 100)}%" />` : `<div style="width:100%;height:100%;display:flex;align-items:center;justify-content:center;color:#71717A;font-size:10px;">${sbErr || cachedUrls ? "Unavailable" : "Loading…"}</div>`}
              <span class="storyboard-ts">${Math.round(pct * 100)}%</span>
            </div>
          `).join("")}
        </div>
        ${sbErr ? `<div class="muted" style="font-size:10.5px;">Preview frame skipped: ${escapeHtml(sbErr)}</div>` : ""}
        <div>
          <div style="font-size:12px;font-weight:600;word-break:break-all;">${escapeHtml(jobFileName(j))}</div>
          <div class="muted tabular-nums" style="font-size:11px;margin-top:2px;">${fmtBytes(j.input_bytes)} · ${fmtDuration(info.dur)} · ${escapeHtml(info.codec)} ${info.mbps > 0 ? info.mbps + " Mbps" : ""}</div>
        </div>
      </div>

      <div class="setup-card">
        <span class="setup-kicker">Decision for This Video</span>
        <button type="button" data-ins-dec="protected" class="decision-btn ${dec === "protected" ? "active" : ""}">
          <span>★ Protect &amp; Keep Original</span><span class="muted" style="font-size:10px;">Lock file</span>
        </button>
        <button type="button" data-ins-dec="compress_balanced" class="decision-btn ${dec === "compress_balanced" ? "active" : ""}">
          <span>Compress · Balanced</span><span class="muted" style="font-size:10px;">HEVC CRF 20</span>
        </button>
        <button type="button" data-ins-dec="compress_compact" class="decision-btn ${dec === "compress_compact" ? "active" : ""}">
          <span>Compress · Compact (Max GB)</span><span class="muted" style="font-size:10px;">AV1 CRF 28</span>
        </button>
        <button type="button" data-ins-dec="repair" class="decision-btn ${dec === "repair" ? "active" : ""}">
          <span>Needs Repair</span><span class="muted" style="font-size:10px;">Fix header</span>
        </button>
        <button type="button" id="ins-fwd-one" class="btn btn-sm btn-primary" style="width:100%;margin-top:4px;">Forward This File to Another Tab →</button>
      </div>
    `;

    queryHtml(el, "#ins-sb-retry")?.addEventListener("click", () => {
      clearStoryboardUiCache(storyboardKey);
      renderSidebar();
    });
    queryHtml(el, "#ins-preview-15").onclick = () => openSamplePreviewModal(j);
    queryHtml(el, "#ins-fwd-one").onclick = () => openForwardModal([j.id], dec === "repair" ? "repair" : "encode", "selected file", false);
    queryHtmlAll(el, "[data-ins-dec]").forEach((b) => {
      b.onclick = () => {
        const val = b.getAttribute("data-ins-dec");
        const next = dec === val ? "unreviewed" : val;
        if (isJobDecision(next)) setJobDecision({ jobId: j.id, decision: next });
      };
    });

    if (!cachedUrls && !sbErr && !storyboardInflight.has(storyboardKey)) {
      loadRealStoryboardFrames(j, info.dur, stamps, storyboardKey);
    }
  }

  async function loadRealStoryboardFrames(job, durSecs, stamps, cacheKey) {
    storyboardInflight.add(cacheKey);
    const dur = Math.max(2, durSecs || 12);
    const urls = [];
    let firstErr = null;
    try {
      for (let i = 0; i < stamps.length; i++) {
        const frac = stamps[i];
        try {
          const ts = Math.min(dur - 0.2, Math.max(0.1, dur * frac));
          const bytes = await invoke<unknown>("get_comparison_frame", {
            mediaPath: job.source_path,
            timestampSecs: ts,
            fullResolution: false,
            jobId: job.id,
          });
          urls.push(URL.createObjectURL(new Blob([toByteArray(bytes)], { type: "image/jpeg" })));
        } catch (err) {
          if (!firstErr) firstErr = String(err || "Unable to decode frame");
          if (i === 0) {
            break;
          }
          urls.push("");
        }
      }
      const latestJob = findJobById(job.id);
      if (latestJob && currentStoryboardInspectionKey === cacheKey && storyboardCacheKey(latestJob) === cacheKey) {
        if (urls.some(Boolean)) {
          storyboardCache.set(cacheKey, urls);
          if (firstErr) storyboardErrorByJob.set(cacheKey, firstErr);
          else storyboardErrorByJob.delete(cacheKey);
        } else if (firstErr) {
          storyboardErrorByJob.set(cacheKey, firstErr);
        }
      }
      if (selectedJobId === job.id && currentStoryboardInspectionKey === cacheKey && latestJob && storyboardCacheKey(latestJob) === cacheKey) renderSidebar();
    } finally {
      storyboardInflight.delete(cacheKey);
    }
  }

  const encodeRunOrder = new Map<string, number>();
  let nextEncodeRunSeq = 1;

  function syncRunningEncodes() {
    if (!snapshot) {
      encodeRunOrder.clear();
      chromeState.runningEncodes = [];
      return;
    }
    const activeStatuses = new Set(["encoding", "verifying", "publishing"]);
    const progByJob = new Map<string, JobProgressEvent>();
    if (Array.isArray(snapshot.active_progresses)) {
      for (const p of snapshot.active_progresses) progByJob.set(p.job_id, p);
    }
    if (snapshot.active_progress && !progByJob.has(snapshot.active_progress.job_id)) {
      progByJob.set(snapshot.active_progress.job_id, snapshot.active_progress);
    }
    const activeJobs = snapshot.jobs.filter((j) => activeStatuses.has(j.status));
    const activeIds = new Set(activeJobs.map((j) => j.id));
    for (const id of Array.from(encodeRunOrder.keys())) {
      if (!activeIds.has(id)) encodeRunOrder.delete(id);
    }
    const unseen = activeJobs.filter((j) => !encodeRunOrder.has(j.id));
    unseen.sort((a, b) => {
      const ea = progByJob.get(a.id)?.elapsed_secs ?? 0;
      const eb = progByJob.get(b.id)?.elapsed_secs ?? 0;
      if (Math.abs(eb - ea) > 0.001) return eb - ea;
      if (a.position !== b.position) return a.position - b.position;
      return a.id.localeCompare(b.id);
    });
    for (const j of unseen) {
      encodeRunOrder.set(j.id, nextEncodeRunSeq++);
    }
    activeJobs.sort((a, b) => (encodeRunOrder.get(a.id) ?? 0) - (encodeRunOrder.get(b.id) ?? 0));
    const queueNames = new Map(snapshot.queues.map((q) => [q.id, q.name]));
    chromeState.runningEncodes = activeJobs.map((job) => {
      const prog = progByJob.get(job.id);
      const pct = job.status === "verifying" || job.status === "publishing"
        ? 99
        : (prog && prog.duration_secs && prog.duration_secs > 0
          ? Math.max(0, Math.min(100, Math.round((prog.out_time_secs / prog.duration_secs) * 100)))
          : null);
      const speedLabel = prog?.speed && prog.speed > 0 ? `${prog.speed.toFixed(2)}×` : "";
      const etaLabel = prog?.eta_secs && prog.eta_secs > 0 ? `ETA ${fmtDuration(prog.eta_secs)}` : "";
      const qid = job.queue_id;
      const jid = job.id;
      return {
        jobId: jid,
        queueId: qid,
        queueName: queueNames.get(qid) || "Queue",
        fileName: jobFileName(job),
        percent: pct,
        speedLabel,
        etaLabel,
        status: job.status,
        select: () => {
          void (async () => {
            if (currentPlatformView !== "transcode") {
              window.dispatchEvent(new CustomEvent("ms-request-switch-view", { detail: { view: "transcode" } }));
            }
            if (snapshot && snapshot.active_queue_id !== qid) {
              await invoke("set_active_queue", { queueId: qid }).catch((err) => showToast(String(err), "warn"));
              await refreshSnapshot();
            }
            const targetQ = snapshot?.queues.find((x) => x.id === qid);
            if (targetQ) {
              if (activeMode(targetQ) !== "encode") {
                await invoke("set_queue_tab_type", { queueId: targetQ.id, tabType: "encode" }).catch((err) => showToast(String(err), "warn"));
                await refreshSnapshot();
              }
              setActiveEncodeSubView(targetQ, "queue");
            }
            selectedJobId = jid;
            sidebarMode = "job";
            renderWorkspace();
            renderActionBar();
            renderSidebar();
          })();
        },
      };
    });
  }

  function syncFooterTasks() {
    syncRunningEncodes();
    syncTaskbarProgress();
    const tasks: typeof chromeState.footerTasks = [];
    for (const [qid, st] of importScanByQueue.entries()) {
      const p = st.progress;
      const done = p ? (p.probed || p.discovered || 0) : 0;
      const total = p?.total ?? 0;
      const pct = total > 0 ? Math.min(100, Math.round((done / total) * 100)) : null;
      tasks.push({
        id: `import-${qid}`,
        label: total > 0 ? `Importing ${done.toLocaleString()}/${total.toLocaleString()}` : `Scanning ${st.queueName}…`,
        detail: p?.current_file || st.queueName,
        percent: pct,
        tone: "accent",
      });
    }
    for (const qid of rescanningQueues) {
      const rp = rescanProgressByKey.get(qid);
      tasks.push({
        id: `rescan-${qid}`,
        label: rp && rp.dirs_checked > 0 ? `Rescanning (${rp.dirs_checked} dirs)` : "Rescanning folders…",
        detail: rp?.current_dir,
        percent: rp ? rp.percent : null,
        tone: "accent",
      });
    }
    for (const key of rescanningTargets) {
      const rp = rescanProgressByKey.get(key);
      const pathPart = key.split("::")[1] || "";
      const shortName = pathPart.split(/[/\\]/).filter(Boolean).pop() || "folder";
      tasks.push({
        id: `rescan-target-${key}`,
        label: rp && rp.dirs_checked > 0 ? `Rescanning ${shortName} (${rp.dirs_checked} dirs)` : `Rescanning ${shortName}…`,
        detail: rp?.current_dir || pathPart,
        percent: rp ? rp.percent : null,
        tone: "accent",
      });
    }
    if (removingSourceTargets.size > 0) {
      tasks.push({ id: "remove-source", label: "Removing source from tab…", percent: null, tone: "neutral" });
    }
    for (const qid of dedupeScanningQueues) {
      const dp = tabDedupeProgressByQueue.get(qid);
      const pct = dp && typeof dp.pct === "number" ? Math.round(dp.pct) : null;
      tasks.push({
        id: `dedupe-${qid}`,
        label: dp?.phase ? `Duplicates: ${dp.phase}` : "Scanning duplicates…",
        detail: dp?.current_file,
        percent: pct,
        tone: "neutral",
      });
    }
    if (ocrScanningQueues.size > 0) {
      const firstQid = Array.from(ocrScanningQueues)[0];
      const tp = tabTagExtractProgressByQueue.get(firstQid);
      const pct = tp?.total ? Math.max(0, Math.min(100, Math.round(tp.percent || 0))) : null;
      const spd = tp?.speed_per_sec ? formatExtractSpeed(tp.speed_per_sec) : "";
      const eta = tp?.eta_secs != null ? formatExtractEta(tp.eta_secs) : "";
      const extra = [spd, eta].filter(Boolean).join(" · ");
      tasks.push({
        id: "ocr-scan",
        label: extra ? `Extracting tags (${extra})…` : "Extracting tags…",
        detail: tp?.current_file,
        percent: pct,
        tone: "accent",
      });
    }
    if (faceScanningQueues.size > 0) {
      tasks.push({ id: "face-scan", label: "Detecting people…", percent: null, tone: "neutral" });
    }
    const repairItems = snapshot?.tab_repair_items ? Object.values(snapshot.tab_repair_items) : [];
    const repairingCount = repairItems.filter((r) => r.status === "diagnosing" || r.status === "recovering").length;
    if (repairingCount > 0 || repairLiveProgress.size > 0) {
      const firstLive = Array.from(repairLiveProgress.values())[0];
      const pct = firstLive && firstLive.total_bytes > 0 ? Math.max(0, Math.min(100, Math.round((firstLive.bytes_scanned / firstLive.total_bytes) * 100))) : null;
      const count = Math.max(repairingCount, repairLiveProgress.size);
      tasks.push({
        id: "tab-repair",
        label: firstLive?.stage ? `Repairing: ${firstLive.stage}` : `Repairing ${count} clip${count === 1 ? "" : "s"}…`,
        percent: pct,
        tone: "accent",
      });
    }
    if (settingsView.ocrDownloading) {
      const pct = settingsView.ocrDownloadProgress?.percent ?? null;
      tasks.push({ id: "ocr-dl", label: "Downloading OCR models…", percent: pct, tone: "accent" });
    }
    if (settingsView.visionDownloading) {
      const pct = settingsView.visionDownloadProgress?.percent ?? null;
      tasks.push({ id: "vision-dl", label: "Downloading Vision model…", percent: pct, tone: "accent" });
    }
    if (settingsView.faceDownloading) {
      const pct = settingsView.faceDownloadProgress?.percent ?? null;
      tasks.push({ id: "face-dl", label: "Downloading Face AI models…", percent: pct, tone: "accent" });
    }
    if (settingsView.updateChecking) {
      tasks.push({ id: "update-chk", label: "Checking for updates…", percent: null, tone: "neutral" });
    }
    if (settingsView.updateDownloading) {
      const pct = settingsView.updateProgress?.percent ?? null;
      tasks.push({ id: "update-dl", label: "Downloading update…", percent: pct, tone: "accent" });
    }
    chromeState.footerTasks = tasks;
  }

  function renderFooter() {
    if (!snapshot) return;
    const tools = snapshot.tools;
    const activeEncCount = snapshot.jobs.filter((job) => job.status === "encoding" || job.status === "verifying" || job.status === "publishing").length;
    const capabilities = tools.discovered ? tools.capabilities : null;
    const keepAwake = Boolean(snapshot.power_assertion_active || activeEncCount > 0);
    const tabCount = snapshot.queues.length;
    const powerTone = activeEncCount > 0 ? "active" : keepAwake ? "awake" : "idle";
    const powerStatus = activeEncCount > 0
      ? (activeEncCount > 1 ? `Encoding (${activeEncCount})` : "Encoding")
      : keepAwake ? "Awake assertion active" : "Idle";
    const workspaceSummary = `${tabCount} workspace tab${tabCount === 1 ? "" : "s"}`;

    const verMatch = capabilities?.ffmpeg_version?.match(/\b(\d+\.\d+(?:\.\d+)?)\b/);
    chromeState.footer = {
      toolsTone: capabilities ? "ok" : "err",
      toolsLabel: capabilities
        ? (verMatch ? `FFmpeg v${verMatch[1]}` : "FFmpeg ready")
        : "Locate FFmpeg",
      keepAwake,
      powerTone,
      powerStatus,
      workspaceSummary,
      schedulerStatus: snapshot.scheduler_busy_reason || "",
      bgLoadingText: currentBgLoadingText(),
    };
    syncFooterTasks();
  }

  // =========================================================================
  // 6. FORWARD MODAL & EXISTING FEATURE MODALS
  // =========================================================================
  function getDefaultForwardPlan(q, jobs) {
    const mode = activeMode(q);
    if (mode === "explore") {
      const comp = jobs.filter((j) => ["compress_balanced", "compress_compact"].includes(jobDecision(j)));
      if (comp.length > 0) return { jobIds: comp.map((j) => j.id), targetMode: "encode", label: "clips tagged for compression", useOutputFile: false };
      const rep = jobs.filter((j) => jobDecision(j) === "repair");
      if (rep.length > 0) return { jobIds: rep.map((j) => j.id), targetMode: "repair", label: "clips tagged for repair", useOutputFile: false };
      const sel = jobs.find((j) => j.id === selectedJobId);
      return { jobIds: sel ? [sel.id] : [], targetMode: "encode", label: "selected clip", useOutputFile: false };
    }
    if (mode === "repair") {
      const sel = jobs.find((j) => j.id === selectedJobId);
      const repDone = jobs.filter((j) => {
        const st = snapshot.tab_repair_items?.[j.id]?.status;
        return ["recovered", "partial_recovery"].includes(st);
      });
      if (repDone.length > 0) return { jobIds: repDone.map((j) => j.id), targetMode: "encode", label: "verified repaired outputs", useOutputFile: true };
      return { jobIds: sel ? [sel.id] : [], targetMode: "encode", label: "selected clip", useOutputFile: false };
    }
    if (mode === "organize") {
      const s = getOrgSelectedSet(q.id);
      const picked = jobs.filter((j) => s.has(j.id));
      return { jobIds: picked.map((j) => j.id), targetMode: "encode", label: "selected items", useOutputFile: false };
    }
    // encode mode: forward only checked items (Queue table selection on Queue subview, Video List selection otherwise)
    const subView = activeEncodeSubView(q);
    const selSet = subView === "queue" ? queueCheckedIds : checkedJobIds;
    const picked = jobs.filter((j) => selSet.has(j.id));
    if (picked.length === 0) {
      return { jobIds: [], targetMode: "explore", label: "selected videos", useOutputFile: false };
    }
    const allCompleted = picked.every((j) => j.status === "completed");
    const allReview = picked.every((j) => ["needs_attention", "failed"].includes(j.status));
    return {
      jobIds: picked.map((j) => j.id),
      targetMode: allReview ? "repair" : "explore",
      label: allCompleted ? "selected completed outputs" : "selected videos",
      useOutputFile: allCompleted,
    };
  }

  function openForwardModal(customJobIds: string[] | null = null, targetMode = null, customLabel = null, useOutputFile = null) {
    const q = activeQueue();
    if (!q) return;
    const jobs = activeQueueJobs();
    const def = getDefaultForwardPlan(q, jobs);
    const jobIds = customJobIds || def.jobIds;
    const destMode = targetMode || def.targetMode;
    const label = customLabel || def.label;
    const useOut = useOutputFile !== null ? useOutputFile : def.useOutputFile;
    if (!jobIds || jobIds.length === 0) {
      return showToast("Select, tag, or finish at least one file to forward it.", "warn");
    }

    const chosenJobs = jobIds.map((id) => snapshot.jobs.find((j) => j.id === id)).filter(Boolean);
    const totalFwdBytes = chosenJobs.reduce((sum, j) => sum + (j.input_bytes || 0), 0);
    const otherTabs = snapshot.queues.filter((oq) => oq.id !== q.id);
    const preferredExisting = otherTabs.find((oq) => activeMode(oq) === destMode);
    let selectedTargetId = preferredExisting ? preferredExisting.id : "__new__";
    let selectedNewMode = destMode;
    const defaultNewName = (m: string) => m === "encode" ? `${q.name} · Compress` : m === "repair" ? `${q.name} · Repair` : m === "organize" ? `${q.name} · Organize` : `${q.name} · Explore`;
    const tabJobCounts = new Map<string, number>();
    if (snapshot.tab_job_summaries) {
      for (const [qid, sum] of Object.entries(snapshot.tab_job_summaries)) {
        tabJobCounts.set(qid, sum.total_count);
      }
    } else {
      for (const j of snapshot.jobs) tabJobCounts.set(j.queue_id, (tabJobCounts.get(j.queue_id) || 0) + 1);
    }

    const wrap = document.createElement("div");
    wrap.className = "sidebar-panel-stack";
    wrap.innerHTML = `
      <div class="inline-row" style="justify-content:space-between;font-size:12px;">
        <span class="muted">Forwarding <strong style="color:var(--text);">${chosenJobs.length}</strong> ${escapeHtml(label)} from "${escapeHtml(q.name)}"</span>
        <span class="muted tabular-nums">${fmtBytes(totalFwdBytes)}</span>
      </div>
      <div style="max-height:140px;overflow-y:auto;padding:8px 10px;border-radius:10px;background:var(--surface-2);border:1px solid var(--border);display:flex;flex-direction:column;gap:5px;">
        ${chosenJobs.map((j) => `
          <div class="inline-row" style="justify-content:space-between;font-size:11.5px;gap:10px;">
            <span class="truncate" style="font-weight:500;">${escapeHtml(useOut && snapshot.tab_repair_items?.[j.id]?.output_path ? snapshot.tab_repair_items[j.id].output_path.split(/[\\/]/).pop() : jobFileName(j))}</span>
            <span class="muted tabular-nums" style="flex-shrink:0;">${fmtBytes(j.input_bytes)}</span>
          </div>
        `).join("")}
      </div>
      <div class="field-block">
        <span class="field-label">Destination Tab</span>
        <div class="fwd-tab-grid" role="radiogroup" aria-label="Destination Tab">
          ${otherTabs.map((ot) => {
            const m = activeMode(ot);
            const meta = MODE_META[m] || MODE_META.encode;
            const cnt = tabJobCounts.get(ot.id) || 0;
            const isSel = selectedTargetId === ot.id;
            return `
              <button type="button" class="fwd-tab-card ${isSel ? "active" : ""}" data-fwd-target="${escapeHtml(ot.id)}" role="radio" aria-checked="${isSel ? "true" : "false"}">
                <div class="fwd-tab-card-top">
                  <span class="inline-row min-w-0" style="gap:6px;">
                    <svg width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.9" viewBox="0 0 24 24" style="flex-shrink:0;"><path stroke-linecap="round" stroke-linejoin="round" d="${meta.iconPath}"/></svg>
                    <strong class="truncate">${escapeHtml(ot.name)}</strong>
                  </span>
                  <span class="fwd-tab-check" aria-hidden="true">${isSel ? "✓" : ""}</span>
                </div>
                <div class="fwd-tab-card-meta">
                  <span>${escapeHtml(meta.label)}</span>
                  <span class="tabular-nums">${cnt} item${cnt === 1 ? "" : "s"}</span>
                </div>
              </button>
            `;
          }).join("")}
          <button type="button" class="fwd-tab-card is-new ${selectedTargetId === "__new__" ? "active" : ""}" data-fwd-target="__new__" role="radio" aria-checked="${selectedTargetId === "__new__" ? "true" : "false"}">
            <div class="fwd-tab-card-top">
              <span class="inline-row min-w-0" style="gap:6px;">
                <svg width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" viewBox="0 0 24 24" style="flex-shrink:0;"><path stroke-linecap="round" stroke-linejoin="round" d="M12 5v14m7-7H5"/></svg>
                <strong>New Tab</strong>
              </span>
              <span class="fwd-tab-check" aria-hidden="true">${selectedTargetId === "__new__" ? "✓" : ""}</span>
            </div>
            <div class="fwd-tab-card-meta">
              <span>Create fresh workspace tab</span>
            </div>
          </button>
        </div>
      </div>
      <div id="fwd-new-row" class="${selectedTargetId === "__new__" ? "" : "hidden"} sidebar-panel-stack" style="gap:10px;padding-top:2px;">
        <div class="field-block">
          <label class="field-label" for="fwd-new-name">New Tab Name</label>
          <input id="fwd-new-name" class="full-input" type="text" value="${escapeHtml(defaultNewName(selectedNewMode))}" />
        </div>
        <div class="field-block">
          <span class="field-label">Action Mode</span>
          <div class="mode-switcher" style="width:100%;display:grid;grid-template-columns:repeat(4,1fr);">
            ${(["explore", "encode", "organize", "repair"] as const).map((m) => {
              const meta = MODE_META[m];
              return `<button type="button" class="tab-mode-btn ${selectedNewMode === m ? "active" : ""}" data-fwd-mode="${m}" style="justify-content:center;">${escapeHtml(meta.label)}</button>`;
            }).join("")}
          </div>
        </div>
      </div>
    `;

    const newRow = queryHtml(wrap, "#fwd-new-row");
    const nameInput = wrap.querySelector<HTMLInputElement>("#fwd-new-name");
    let userEditedName = false;
    nameInput?.addEventListener("input", () => { userEditedName = true; });

    const submitForward = async () => {
      const isNew = selectedTargetId === "__new__";
      try {
        const dest = await invoke<QueueTab>("forward_resources_to_tab", {
          fromQueueId: q.id,
          targetQueueId: isNew ? null : selectedTargetId,
          newTabName: isNew ? (nameInput?.value.trim() || defaultNewName(selectedNewMode)) : null,
          newTabMode: isNew ? selectedNewMode : null,
          jobIds,
          useOutputFile: Boolean(useOut),
        });
        closeModal();
        showToast(`Forwarded ${chosenJobs.length} item${chosenJobs.length === 1 ? "" : "s"} to "${dest.name}"`, "success");
      } catch (err) {
        showToast(String(err), "warn");
      }
    };

    queryHtmlAll(wrap, "[data-fwd-target]").forEach((btn) => {
      btn.addEventListener("click", () => {
        selectedTargetId = btn.getAttribute("data-fwd-target") || "__new__";
        queryHtmlAll(wrap, "[data-fwd-target]").forEach((card) => {
          const active = card.getAttribute("data-fwd-target") === selectedTargetId;
          card.classList.toggle("active", active);
          card.setAttribute("aria-checked", active ? "true" : "false");
          const chk = queryHtml(card, ".fwd-tab-check");
          if (chk) chk.textContent = active ? "✓" : "";
        });
        newRow?.classList.toggle("hidden", selectedTargetId !== "__new__");
        if (selectedTargetId === "__new__") nameInput?.focus();
      });
      if (btn.getAttribute("data-fwd-target") !== "__new__") {
        btn.addEventListener("dblclick", () => {
          selectedTargetId = btn.getAttribute("data-fwd-target") || "__new__";
          void submitForward();
        });
      }
    });

    queryHtmlAll(wrap, "[data-fwd-mode]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const nextMode = btn.getAttribute("data-fwd-mode");
        if (!nextMode) return;
        selectedNewMode = nextMode;
        queryHtmlAll(wrap, "[data-fwd-mode]").forEach((b) => b.classList.toggle("active", b === btn));
        if (!userEditedName && nameInput) nameInput.value = defaultNewName(nextMode);
      });
    });

    openModalEl("Forward Resources to Tab", wrap, [
      { label: "Cancel", cls: "btn", onClick: closeModal },
      {
        label: "Forward & Open Tab",
        cls: "btn btn-primary",
        onClick: submitForward,
      },
    ]);
  }

  // Import & Staging Flow
  async function startImportFlow(paths: string[]) {
    const q = activeQueue();
    if (!q || !paths || paths.length === 0) return;
    if (settingsView.isDevBuild && settingsView.devSandboxEnabled) {
      showToast("Sandbox Mode is enabled (Dev) — disable Sandbox Mode in Settings or the bottom status bar to load real local files.", "warn");
      return;
    }
    if (importScanByQueue.has(q.id)) {
      showToast(`"${q.name}" is already scanning.`, "info");
      return;
    }
    const targetQueueId = q.id;
    const targetQueueName = q.name;
    const mode = activeMode(q);
    activeImportScanQueueId = targetQueueId;
    importScanByQueue.set(targetQueueId, { queueId: targetQueueId, queueName: targetQueueName, progress: null });
    renderImportScanBanner(activeQueue());
    renderTabs();
    try {
      const scan = await invoke<ImportScanResult>("start_import_scan", {
        queueId: targetQueueId,
        paths,
        recursive: q.recursive_import,
        destinationRootOverride: q.destination_root,
        deferProbe: true,
      });
      if (scan.canceled) {
        showToast(`Canceled scan for "${targetQueueName}".`, "info");
        return;
      }

      // In Repair mode, include even unreadable/damaged containers so user can diagnose/recover them
      if (mode === "repair") {
        scan.items.forEach((it) => { if (!it.duplicate_in_queue) it.include = true; });
      }
      // Unified Table / Workspace Flow: always load discovered items directly & compute stats async
      const chosen = scan.items.filter((i) => i.include).map((i) => ({
        source_path: i.source_path,
        source_rel_path: i.source_rel_path,
        source_root: i.source_root,
        destination_path: i.destination_path,
        input_bytes: i.input_bytes,
        probe: i.probe,
        plan: i.plan,
        unreadable_error: i.unreadable_error,
      }));
      if (chosen.length > 0) {
        await invoke("commit_staged_import", {
          queueId: scan.queue_id,
          destinationRoot: scan.destination_root,
          recipe: scan.recipe,
          items: chosen,
        });
        showToast(
          mode === "encode"
            ? `Loaded ${chosen.length} file${chosen.length === 1 ? "" : "s"} into "${targetQueueName}".`
            : `Loaded ${chosen.length} file${chosen.length === 1 ? "" : "s"} into "${targetQueueName}" — computing stats in background.`,
          "success"
        );
        return;
      }
      showToast(`No new files found for "${targetQueueName}" (${scan.skipped_count} skipped).`, "info");
    } catch (err) {
      showToast(`Import error (${targetQueueName}): ${String(err)}`, "warn");
    } finally {
      importScanByQueue.delete(targetQueueId);
      if (activeImportScanQueueId === targetQueueId) activeImportScanQueueId = null;
      renderImportScanBanner(activeQueue());
      renderTabs();
    }
  }

  // Settings & Recipe Helpers
  const settingsWrites = new Map<string, Promise<void>>();

  function patchActiveQueueSettings(mutator: (patch: QueueSettingsPatch) => void, queueId?: string): Promise<void> {
    const active = activeQueue();
    if (!active || (queueId && active.id !== queueId)) return Promise.resolve();
    const id = active.id;
    const previous = settingsWrites.get(id) ?? Promise.resolve();
    const write = previous.catch(() => {}).then(async () => {
      const queue = snapshot?.queues.find((entry) => entry.id === id);
      if (!queue) return;
      const patch: QueueSettingsPatch = {
        recipe: { ...queue.recipe },
        priority: queue.priority,
        recursive_import: queue.recursive_import,
        destination_root: queue.destination_root,
        output_config: { ...defaultOutputConfig(), ...queue.output_config },
        keep_awake: queue.keep_awake,
        error_policy: queue.error_policy,
        min_savings_enabled: queue.min_savings_enabled,
        min_savings_pct: queue.min_savings_pct,
        min_savings_mb: queue.min_savings_mb || 0,
        cleanup_policy: queue.cleanup_policy,
        full_decode_verify: queue.full_decode_verify,
      };
      mutator(patch);
      patch.recipe.is_custom = isCustomRecipe(patch.recipe);
      const updated = await invoke<QueueTab>("update_queue_settings", { queueId: id, patch });
      if (!snapshot || updated?.id !== id) return;
      const index = snapshot.queues.findIndex((entry) => entry.id === id);
      if (index < 0) return;
      snapshot.queues[index] = updated;
      if (activeQueue()?.id === id) renderSidebar();
    });
    settingsWrites.set(id, write);
    return write.finally(() => {
      if (settingsWrites.get(id) === write) settingsWrites.delete(id);
    });
  }

  function statusLabel(st) {
    return { listed: "Ready", queued: "Queued", probing: "Probing", ready: "In Queue", needs_attention: "Needs review", encoding: "Encoding", verifying: "Verifying", publishing: "Publishing", completed: "Verified", below_savings_target: "Kept original (<savings)", failed: "Failed", canceled: "Canceled", interrupted: "Interrupted" }[st] || st;
  }
  function statusBadgeClass(st) {
    if (st === "completed") return "badge-ok";
    if (["encoding", "verifying", "publishing"].includes(st)) return "badge-active";
    if (st === "failed") return "badge-err";
    if (["needs_attention", "interrupted", "below_savings_target"].includes(st)) return "badge-warn";
    return "";
  }

  // Shared Modal Utilities + Preview / Review / Live / Tools / Profiles
  function openModal(title: string, html: string, buttons: readonly ModalButton[], opts?: { wide?: boolean }) {
    const div = document.createElement("div");
    div.innerHTML = html;
    openModalEl(title, div, buttons, opts);
  }

  function openModalEl(title: string, bodyEl: ModalBody, buttons: readonly ModalButton[], opts: { wide?: boolean } = {}) {
    const wide = Boolean(opts.wide);
    flushSync(() => {
      chromeState.modalExpanded = Boolean(wide && chromeState.modal?.wide && chromeState.modalExpanded);
      chromeState.modal = { title, body: bodyEl, buttons, wide, close: closeModal };
    });
  }

  function closeModal() {
    flushSync(() => {
      chromeState.modal = null;
      chromeState.modalExpanded = false;
    });

  }

  function openPromptModal(title: string, label: string, defaultValue: string, onConfirm: (value: string) => unknown) {
    const submit = async () => {
      const body = chromeState.modal?.body;
      if (!body || !("kind" in body) || body.kind !== "prompt" || body.submit !== submit) return;
      const value = body.value.trim();
      if (!value) return;
      closeModal();
      try {
        await onConfirm(value);
      } catch (error) {
        showToast(String(error), "warn");
      }
    };
    openModalEl(title, { kind: "prompt", label, value: defaultValue, submit }, [
      { label: "Cancel", cls: "btn", onClick: closeModal },
      { label: "Save", cls: "btn btn-primary", onClick: submit },
    ]);
  }

  function openToolsModal() {
    renderToolsModal();
  }

  function renderToolsModal(toolsError?: string) {
    const ts = snapshot.tools;
    const caps = ts.capabilities;
    const dlProg = settingsView.resourceDownloadProgress;
    const isDownloadingFfmpeg = settingsView.resourceDownloadingId === "ffmpeg" || settingsView.resourceDownloadingId === "required";
    let html = caps
      ? `<p><strong>ffmpeg:</strong> <span class="mono">${escapeHtml(caps.ffmpeg_path)}</span><br><span class="muted">${escapeHtml(caps.ffmpeg_version)}</span></p>
         <p><strong>ffprobe:</strong> <span class="mono">${escapeHtml(caps.ffprobe_path)}</span><br><span class="muted">${escapeHtml(caps.ffprobe_version)}</span></p>
         <p><strong>Available encoders:</strong> ${caps.available_codecs.map((c) => c.toUpperCase()).join(", ") || "None (Remux only)"}</p>`
      : `<p><strong>Status:</strong> ${escapeHtml(ts.error || "Not found")}</p><p>${escapeHtml(ts.repair_hint || "")}</p>`;
    if (toolsError) {
      html += `<p style="margin-top:8px;color:var(--err);"><strong>Configuration error:</strong> ${escapeHtml(toolsError)}</p>`;
    } else if (isDownloadingFfmpeg) {
      const pctText = dlProg?.percent != null ? `${dlProg.percent.toFixed(0)}%` : "…";
      const fileText = dlProg?.file_label || "Preparing download…";
      html += `<p id="tools-modal-dl-status" style="margin-top:8px;color:var(--accent-text);"><strong>Downloading:</strong> ${escapeHtml(fileText)} (${escapeHtml(pctText)})</p>`;
    } else if (settingsView.resourceDownloadError) {
      html += `<p style="margin-top:8px;color:var(--err);"><strong>Download error:</strong> ${escapeHtml(settingsView.resourceDownloadError)}</p>`;
    }
    const startFfmpegDownload = async (force: boolean) => {
      if (settingsView.resourceDownloadingId !== null) return;
      updateSettingsView({
        resourceDownloadingId: "ffmpeg",
        resourceDownloadError: null,
        resourceDownloadMessage: null,
        resourceDownloadProgress: null,
      });
      renderToolsModal();
      try {
        const outcome = await invoke<{ catalog: import("./settings-view.svelte").ResourceCatalogStatus }>("download_resource", {
          resourceId: "ffmpeg",
          force,
        });
        updateSettingsView({
          resourceCatalog: outcome.catalog,
          resourceDownloadingId: null,
          resourceDownloadProgress: null,
          resourceDownloadError: null,
          resourceDownloadMessage: "Downloaded and verified FFmpeg & ffprobe.",
        });
        await refreshSnapshot();
        renderToolsModal();
      } catch (err) {
        updateSettingsView({
          resourceDownloadingId: null,
          resourceDownloadProgress: null,
          resourceDownloadError: String(err),
        });
        renderToolsModal();
      }
    };
    const applyToolLocation = async (payload: {
      ffmpegPath?: string;
      ffprobePath?: string;
      toolsDir?: string;
      resetToAuto?: boolean;
    }) => {
      try {
        await invoke("locate_ffmpeg_tools", payload);
        await refreshSnapshot();
        void invoke<import("./settings-view.svelte").ResourceCatalogStatus>("get_resource_catalog")
          .then((resourceCatalog) => updateSettingsView({ resourceCatalog }))
          .catch(() => undefined);
        renderToolsModal();
      } catch (err) {
        renderToolsModal(String(err));
      }
    };
    const pickExecutable = async (field: "ffmpegPath" | "ffprobePath") => {
      const picked = await dialog.open({ directory: false, multiple: false });
      const filePath = Array.isArray(picked) ? picked[0] : picked;
      if (filePath) {
        await applyToolLocation({ [field]: filePath });
      }
    };
    openModal("FFmpeg & ffprobe Tools", html, [
      {
        label: isDownloadingFfmpeg
          ? "Downloading…"
          : caps
            ? "Reinstall FFmpeg…"
            : "Download FFmpeg & ffprobe",
        cls: caps ? "btn" : "btn btn-primary",
        onClick: () => { void startFfmpegDownload(Boolean(caps)); },
      },
      { label: "Select ffmpeg…", cls: "btn", onClick: () => { void pickExecutable("ffmpegPath"); } },
      { label: "Select ffprobe…", cls: "btn", onClick: () => { void pickExecutable("ffprobePath"); } },
      {
        label: "Select tools folder…",
        cls: "btn",
        onClick: async () => {
          const picked = await dialog.open({ directory: true });
          const dir = Array.isArray(picked) ? picked[0] : picked;
          if (dir) {
            await applyToolLocation({ toolsDir: dir });
          }
        },
      },
      { label: "Use System / Auto", cls: "btn", onClick: () => { void applyToolLocation({ resetToAuto: true }); } },
      {
        label: "Recheck",
        cls: "btn",
        onClick: async () => {
          try {
            await invoke("recheck_tools");
            await refreshSnapshot();
            renderToolsModal();
          } catch (err) {
            renderToolsModal(String(err));
          }
        },
      },
      { label: "Done", cls: caps ? "btn btn-primary" : "btn", onClick: closeModal },
    ]);
  }

  function openProfilesModal() {
    const q = activeQueue();
    if (!q || !snapshot) return;
    const body: Extract<ModalBody, { kind: "profiles" }> = {
      kind: "profiles",
      profiles: snapshot.profiles,
      save: async (profile) => {
        await invoke("save_profile_from_queue", { queueId: q.id, name: profile.name, existingProfileId: profile.id });
        await refreshSnapshot();
        refreshProfiles();
      },
      remove: async (profile) => {
        await invoke("delete_profile", { profileId: profile.id });
        await refreshSnapshot();
        refreshProfiles();
      },
    };
    function refreshProfiles() {
      const current = chromeState.modal?.body;
      if (current && "kind" in current && current.kind === "profiles" && current.save === body.save && snapshot) {
        current.profiles = snapshot.profiles;
      }
    }

    openModalEl("Manage Workflow Profiles", body, [
      {
        label: "Save current as new profile…",
        cls: "btn btn-primary",
        onClick: () => openPromptModal("Save Workflow Profile", "Profile name:", "Overnight archive", async (name) => {
          await invoke("save_profile_from_queue", { queueId: q.id, name, existingProfileId: null });
          await refreshSnapshot();
          openProfilesModal();
        }),
      },
      { label: "Close", cls: "btn", onClick: closeModal },
    ]);
  }

  async function openReviewOriginalsModal(queueId: string) {
    let candidates: CleanupCandidate[];
    try {
      candidates = await invoke<CleanupCandidate[]>("get_cleanup_candidates", { queueId });
    } catch (err) {
      return showToast(String(err), "warn");
    }
    const qObj = (snapshot.queues || []).find((x) => x.id === queueId);
    const selectedIds = new Set();
    let isRunning = false;
    let ruleMinPct = qObj && qObj.min_savings_enabled ? Number(qObj.min_savings_pct ?? 5) : 5;
    let ruleMinMb = qObj && qObj.min_savings_enabled ? Number(qObj.min_savings_mb ?? 50) : 50;

    const isRowDeletable = (c) => c.eligible && c.cleanup_outcome !== "trashed" && !isProtectedSource(c.source_path);
    const isRowRevertable = (c) => c.cleanup_outcome !== "trashed" && c.source_path !== c.output_path;
    const isRowSelectable = (c) => isRowDeletable(c) || isRowRevertable(c);
    const candStats = (c) => {
      const savedBytes = Number(c.input_bytes || 0) - Number(c.output_bytes || 0);
      const savedPct = c.input_bytes > 0 ? (savedBytes / c.input_bytes) * 100 : 0;
      const savedMb = savedBytes / 1048576;
      const passes = savedBytes > 0 && savedPct >= ruleMinPct && savedMb >= ruleMinMb;
      return { savedBytes, savedPct, savedMb, passes };
    };

    const draw = () => {
      const wrap = document.createElement("div");
      const selectableIds = candidates.filter(isRowSelectable).map((c) => c.job_id);
      const winnerIds = candidates.filter((c) => isRowDeletable(c) && candStats(c).passes).map((c) => c.job_id);
      const underIds = candidates.filter((c) => isRowRevertable(c) && !candStats(c).passes).map((c) => c.job_id);

      const selectedCands = candidates.filter((c) => selectedIds.has(c.job_id));
      const selectedDeletable = selectedCands.filter(isRowDeletable);
      const selectedRevertable = selectedCands.filter(isRowRevertable);
      const totalDeleteOrigBytes = selectedDeletable.reduce((acc, c) => acc + c.input_bytes, 0);
      const totalRevertOutBytes = selectedRevertable.reduce((acc, c) => acc + c.output_bytes, 0);
      const nonTrashCount = selectedDeletable.filter((c) => !c.trash_supported).length;

      wrap.innerHTML = `
        <div class="inline-row" style="justify-content:space-between;align-items:center;margin-bottom:8px;gap:8px;flex-wrap:wrap;">
          <p style="font-size:12px;margin:0;">Choose which completed files keep the new encode (delete original) or switch back to the original (remove encoded file).</p>
          <div class="inline-row" style="gap:6px;">
            <button type="button" id="rev-select-all" class="btn btn-sm btn-secondary" ${isRunning || selectableIds.length === 0 ? "disabled" : ""}>All (${selectableIds.length})</button>
            <button type="button" id="rev-clear-all" class="btn btn-sm btn-ghost" ${isRunning || selectedIds.size === 0 ? "disabled" : ""}>Clear</button>
          </div>
        </div>
        <div class="resolve-card" style="margin-bottom:8px;">
          <div class="inline-row" style="justify-content:space-between;gap:8px;flex-wrap:wrap;margin-bottom:6px;">
            <div class="inline-row" style="gap:6px;flex-wrap:wrap;font-size:12px;">
              <strong>Batch Selection Rule:</strong>
              <span>Keep new if saved ≥</span>
              <input id="rev-rule-pct" type="number" min="0" max="95" step="1" value="${ruleMinPct}" class="pct-inline-inp" ${isRunning ? "disabled" : ""} />%
              <span>AND ≥</span>
              <input id="rev-rule-mb" type="number" min="0" max="50000" step="1" value="${ruleMinMb}" class="pct-inline-inp" style="width:56px;" ${isRunning ? "disabled" : ""} /> MB
            </div>
            <div class="out-preset-chips">
              <button type="button" class="out-chip-btn ${ruleMinPct === 5 && ruleMinMb === 50 ? "active" : ""}" data-rev-preset="5:50" ${isRunning ? "disabled" : ""}>5% &amp; 50 MB</button>
              <button type="button" class="out-chip-btn ${ruleMinPct === 5 && ruleMinMb === 5 ? "active" : ""}" data-rev-preset="5:5" ${isRunning ? "disabled" : ""}>5% &amp; 5 MB</button>
              <button type="button" class="out-chip-btn ${ruleMinPct === 0 && ruleMinMb === 0 ? "active" : ""}" data-rev-preset="0:0" ${isRunning ? "disabled" : ""}>Larger only (&gt; 0%)</button>
            </div>
          </div>
          <div class="inline-row" style="justify-content:space-between;gap:8px;flex-wrap:wrap;font-size:11.5px;">
            <span class="muted">${winnerIds.length} pass (keep new) · ${underIds.length} underperform or grew larger (revert to original)</span>
            <div class="inline-row" style="gap:6px;">
              <button type="button" id="rev-sel-winners" class="btn btn-sm btn-secondary" ${isRunning || winnerIds.length === 0 ? "disabled" : ""}>Select Winners (${winnerIds.length})</button>
              <button type="button" id="rev-sel-under" class="btn btn-sm btn-secondary" ${isRunning || underIds.length === 0 ? "disabled" : ""}>Select Underperformers (${underIds.length})</button>
            </div>
          </div>
        </div>
        <div id="rev-progress-card" class="resolve-card hidden" style="margin-bottom:8px;">
          <div class="inline-row" style="justify-content:space-between;font-size:12px;">
            <strong id="rev-prog-title">Processing…</strong>
            <span id="rev-prog-pct" class="muted tabular-nums">0%</span>
          </div>
          <div style="height:6px;border-radius:999px;background:var(--surface-2);overflow:hidden;margin:6px 0;">
            <div id="rev-prog-fill" style="height:100%;width:0%;background:var(--accent);transition:width .15s ease;"></div>
          </div>
          <div id="rev-prog-detail" class="muted truncate" style="font-size:11px;">Preparing…</div>
        </div>`;

      const tbl = document.createElement("table");
      tbl.className = "table-simple";
      tbl.innerHTML = `<thead><tr><th>Pick</th><th>Source</th><th>Original → Output</th><th>Savings &amp; Rule</th><th>Status</th></tr></thead><tbody></tbody>`;
      const tbody = queryHtml(tbl, "tbody");
      for (const c of candidates) {
        const prot = isProtectedSource(c.source_path);
        const canSelect = isRowSelectable(c) && !isRunning;
        const st = candStats(c);
        const tr = document.createElement("tr");
        let statusHtml = "";
        if (c.cleanup_outcome === "trashed") statusHtml = "Original Deleted / Trashed";
        else if (prot) statusHtml = "Protected ★ (revertable)";
        else if (!c.eligible) statusHtml = escapeHtml(c.ineligibility_reason || "Ineligible");
        else if (!c.trash_supported) statusHtml = `${escapeHtml(c.codec_label)} · <span style="color:var(--warn);">Direct delete (no OS Trash)</span>`;
        else statusHtml = `${escapeHtml(c.codec_label)} · OS Trash`;

        let savingsHtml = "";
        if (st.savedBytes <= 0) {
          savingsHtml = `<span style="color:var(--err);font-weight:600;">+${fmtBytes(Math.abs(st.savedBytes))} larger</span> · <span class="badge badge-warn">Revert</span>`;
        } else if (st.passes) {
          savingsHtml = `<span style="color:var(--ok);font-weight:600;">-${fmtBytes(st.savedBytes)} (${st.savedPct.toFixed(1)}%)</span> · <span class="badge badge-ok">Keep New</span>`;
        } else {
          savingsHtml = `<span style="color:var(--warn);font-weight:600;">-${fmtBytes(st.savedBytes)} (${st.savedPct.toFixed(1)}%)</span> · <span class="badge badge-warn">&lt; Rule</span>`;
        }

        tr.innerHTML = `<td><input type="checkbox" ${selectedIds.has(c.job_id) ? "checked" : ""} ${canSelect ? "" : "disabled"}/></td>
          <td class="mono truncate" style="max-width:220px;" title="${escapeHtml(c.source_path)}">${escapeHtml(c.source_path)}</td>
          <td class="tabular-nums">${fmtBytes(c.input_bytes)} → ${fmtBytes(c.output_bytes)}</td>
          <td class="tabular-nums">${savingsHtml}</td>
          <td>${statusHtml}</td>`;
        queryHtml(tr, "input").addEventListener("change", (e) => {
          if (controlChecked(e)) selectedIds.add(c.job_id);
          else selectedIds.delete(c.job_id);
          draw();
        });
        tbody.appendChild(tr);
      }
      wrap.appendChild(tbl);
    const revColDefs = { chk: 32, file: 260, recipe: 150, compression: 180, status: 160 };
    initResizableTable(tbl, ["chk", "file", "recipe", "compression", "status"], { ...revColDefs }, revColDefs, "ms_review_orig_cols_v1", () => {}, true);

      const actionLabel = nonTrashCount > 0
        ? `Delete ${selectedDeletable.length} Original(s) (${fmtBytes(totalDeleteOrigBytes)}; ${nonTrashCount} perm)`
        : `Trash ${selectedDeletable.length} Original(s) (${fmtBytes(totalDeleteOrigBytes)})`;

      const runWithProgress = async (titlePrefix, fn) => {
        if (isRunning) return;
        isRunning = true;
        wrap.querySelectorAll<HTMLButtonElement | HTMLInputElement>("button, input").forEach((el) => { el.disabled = true; });
        const pCard = queryHtml(wrap, "#rev-progress-card");
        const pTitle = queryHtml(wrap, "#rev-prog-title");
        const pPct = queryHtml(wrap, "#rev-prog-pct");
        const pFill = wrap.querySelector<HTMLElement>("#rev-prog-fill");
        const pDet = queryHtml(wrap, "#rev-prog-detail");
        if (pTitle) pTitle.textContent = titlePrefix;
        pCard?.classList.remove("hidden");
        let unlisten = null;
        try {
          unlisten = await event.listen<FileBatchProgress>("review_originals_progress", (ev) => {
            const p = ev.payload;
          if (!p) return;
            const tot = Math.max(1, p.total || selectedIds.size);
            const done = Math.min(tot, p.done || 0);
            const pct = Math.round((done / tot) * 100);
            if (pTitle) pTitle.textContent = `${titlePrefix} ${done} / ${tot}… (${p.succeeded || 0} done${p.failed ? `, ${p.failed} failed` : ""})`;
            if (pPct) pPct.textContent = `${pct}%`;
            if (pFill) pFill.style.width = `${pct}%`;
            if (pDet) pDet.textContent = p.current_file ? `Working on ${p.current_file}…` : "";
          });
          await fn();
        } catch (err) {
          isRunning = false;
          showToast(String(err), "warn");
          draw();
        } finally {
          if (unlisten) unlisten();
        }
      };

      openModalEl("Manage Files — Originals & Outputs", wrap, [
        { label: "Keep remaining & Close", cls: "btn", disabled: isRunning, onClick: closeModal },
        {
          label: `Switch ${selectedRevertable.length} → Keep Original (${fmtBytes(totalRevertOutBytes)})`,
          cls: "btn btn-secondary",
          disabled: isRunning || selectedRevertable.length === 0,
          onClick: async () => {
            const passingCount = selectedRevertable.filter((c) => candStats(c).passes).length;
            const warnExtra = passingCount > 0 ? `\n\nNote: ${passingCount} selected file(s) actually met your savings rule.` : "";
            const ok = window.confirm(
              `Delete ${selectedRevertable.length} encoded output file(s) (${fmtBytes(totalRevertOutBytes)}) and keep the original source files instead?${warnExtra}`
            );
            if (!ok) return;
            await runWithProgress("Switching back to original", async () => {
              const res = await invoke<ReviewResult[]>("revert_jobs_to_original", { jobIds: selectedRevertable.map((c) => c.job_id) });
              const errs = (res || []).flatMap(([, result]) => "Err" in result ? [result.Err] : []);
              const okCnt = (res || []).length - errs.length;
              await refreshSnapshot();
              if (errs.length > 0) showToast(`Reverted ${okCnt}/${res.length}: ${errs[0]}`, "warn");
              else showToast(`Kept original & removed ${okCnt} encoded output(s).`, "success");
              openReviewOriginalsModal(queueId);
            });
          },
        },
        {
          label: actionLabel,
          cls: "btn btn-danger",
          disabled: isRunning || selectedDeletable.length === 0,
          onClick: async () => {
            if (nonTrashCount > 0) {
              const ok = window.confirm(
                `${nonTrashCount} selected original(s) are on a network or non-Trash volume and will be PERMANENTLY deleted after verifying the encoded outputs. Continue?`
              );
              if (!ok) return;
            }
            await runWithProgress("Deleting originals", async () => {
              const res = await invoke<ReviewResult[]>("trash_selected_originals", {
                jobIds: selectedDeletable.map((c) => c.job_id),
                allowPermanentDelete: nonTrashCount > 0,
              });
              const errs = (res || []).flatMap(([, result]) => "Err" in result ? [result.Err] : []);
              const okCnt = (res || []).length - errs.length;
              await refreshSnapshot();
              if (errs.length > 0) showToast(`Deleted ${okCnt}/${res.length} original(s): ${errs[0]}`, "warn");
              else showToast(`Deleted ${okCnt} verified original(s).`, "success");
              openReviewOriginalsModal(queueId);
            });
          },
        },
      ], { wide: true });

      wrap.querySelector<HTMLInputElement>("#rev-rule-pct")?.addEventListener("change", (e) => {
        ruleMinPct = Math.max(0, Math.min(95, Number(controlValue(e)) || 0));
        draw();
      });
      wrap.querySelector<HTMLInputElement>("#rev-rule-mb")?.addEventListener("change", (e) => {
        ruleMinMb = Math.max(0, Number(controlValue(e)) || 0);
        draw();
      });
      queryHtmlAll(wrap, "[data-rev-preset]").forEach((btn) => {
        btn.addEventListener("click", () => {
          const [pVal, mVal] = (btn.getAttribute("data-rev-preset") || "5:50").split(":").map(Number);
          ruleMinPct = pVal;
          ruleMinMb = mVal;
          draw();
        });
      });
      wrap.querySelector<HTMLButtonElement>("#rev-sel-winners")?.addEventListener("click", () => {
        selectedIds.clear();
        winnerIds.forEach((id) => selectedIds.add(id));
        draw();
      });
      wrap.querySelector<HTMLButtonElement>("#rev-sel-under")?.addEventListener("click", () => {
        selectedIds.clear();
        underIds.forEach((id) => selectedIds.add(id));
        draw();
      });
      wrap.querySelector<HTMLButtonElement>("#rev-select-all")?.addEventListener("click", () => {
        selectableIds.forEach((id) => selectedIds.add(id));
        draw();
      });
      wrap.querySelector<HTMLButtonElement>("#rev-clear-all")?.addEventListener("click", () => {
        selectedIds.clear();
        draw();
      });
    };
    draw();
  }

  function openSamplePreviewModal(job: JobRecord) {
    const sample = snapshot?.sample_preview;
    openModalEl(`15-Second Sample — ${jobFileName(job)}`, {
      kind: "sample",
      jobId: job.id,
      sourcePath: job.source_path,
      duration: job.probe?.format?.duration_secs || 60,
      initialSample: sample?.job_id === job.id ? sample : null,
    }, [{ label: "Done", cls: "btn btn-primary", onClick: closeModal }], { wide: true });
  }

  function renderPreflightBox(report, q) {
    const box = $("out-preflight-box");
    const statusEl = $("lbl-preflight-status");
    const sampleEl = $("lbl-out-preview-sample");
    if (!box || !statusEl || !sampleEl) return;

    box.classList.remove("has-err", "has-warn");
    if (!report) {
      statusEl.className = "badge";
      statusEl.textContent = "Preflight pending";
      sampleEl.textContent = "Add files to preview resolved paths";
      return;
    }

    if (!report.ok || (report.blocking_errors && report.blocking_errors.length > 0)) {
      box.classList.add("has-err");
      statusEl.className = "badge badge-err";
      statusEl.textContent = `${report.blocking_errors.length} preflight error(s)`;
      sampleEl.textContent = report.regex_error || report.blocking_errors[0] || "Fix destination settings";
      return;
    }

    const first = report.previews && report.previews[0];
    if (report.warnings && report.warnings.length > 0) {
      box.classList.add("has-warn");
      statusEl.className = "badge badge-warn";
      statusEl.textContent = first?.fs_type ? `Ready · ${first.fs_type.toUpperCase()} (safe fallback)` : "Preflight warnings";
    } else {
      statusEl.className = "badge badge-ok";
      statusEl.textContent = first?.fs_type ? `Ready · ${first.fs_type.toUpperCase()}` : "Preflight OK";
    }
    if (first) {
      sampleEl.textContent = `→ ${first.destination_path}`;
      sampleEl.title = first.destination_path;
    } else {
      sampleEl.textContent = q?.output_config?.mode === "replace_original" ? "Will replace originals in source folder" : "No waiting files in tab";
    }
  }

  function schedulePreflightPreview(q, overrideCfg) {
    if (!q || q.tab_type !== "encode") return;
    const cfg = overrideCfg || q.output_config || defaultOutputConfig();
    const jobsCount = (snapshot?.jobs || []).filter((j) => j.queue_id === q.id && !["completed", "below_savings_target"].includes(j.status)).length;
    const key = JSON.stringify([q.id, q.destination_root || "", q.recipe?.container, q.recipe?.codec, q.recipe?.crf, q.cleanup_policy, cfg, jobsCount]);
    if (key === lastPreflightKey && lastPreflightReport) {
      renderPreflightBox(lastPreflightReport, q);
      return;
    }
    clearTimeout(preflightTimer);
    preflightTimer = setTimeout(async () => {
      try {
        const rep = await invoke<PreflightReport>("check_queue_preflight", {
          queueId: q.id,
          outputConfigOverride: cfg,
          destinationRootOverride: q.destination_root || null,
        });
        lastPreflightKey = key;
        lastPreflightReport = rep;
        renderPreflightBox(rep, q);
      } catch (err) {
        lastPreflightReport = { ok: false, regex_error: String(err), blocking_errors: [String(err)], warnings: [], previews: [] };
        renderPreflightBox(lastPreflightReport, q);
      }
    }, 180);
  }

  async function openPreflightPreviewModal(q) {
    if (!q) return;
    const rep = await invoke<PreflightReport>("check_queue_preflight", {
      queueId: q.id,
      outputConfigOverride: q.output_config || defaultOutputConfig(),
      destinationRootOverride: q.destination_root || null,
    });
    const wrap = document.createElement("div");
    const errHtml = rep.blocking_errors?.length
      ? `<div class="banner-card warn" style="border-color:rgba(239,68,68,0.45);background:rgba(239,68,68,0.08);margin-bottom:10px;"><div style="flex:1;min-width:0;"><strong>Blocking Preflight Issues:</strong><ul style="margin:4px 0 0 18px;padding:0;font-size:12px;">${rep.blocking_errors.map((e) => `<li>${escapeHtml(e)}</li>`).join("")}</ul></div><button type="button" id="pf-reload-ffprobe" class="btn btn-sm btn-secondary" style="flex-shrink:0;">Reload ffprobe data</button></div>`
      : "";
    const warnHtml = rep.warnings?.length
      ? `<div class="banner-card warn" style="margin-bottom:10px;"><div><strong>Filesystem &amp; Safety Advisories:</strong><ul style="margin:4px 0 0 18px;padding:0;font-size:12px;">${rep.warnings.map((w) => `<li>${escapeHtml(w)}</li>`).join("")}</ul></div></div>`
      : "";
    const rows = (rep.previews || []).map((p) => `
      <tr>
        <td class="mono" style="font-size:11px;word-break:break-all;">${escapeHtml(p.source_path)}</td>
        <td class="mono" style="font-size:11px;word-break:break-all;${p.error ? "color:var(--danger,#ef4444);" : ""}">${escapeHtml(p.destination_path)}</td>
        <td style="font-size:11px;white-space:nowrap;">${p.fs_type ? escapeHtml(p.fs_type.toUpperCase()) : "—"}${p.atomic_no_replace_supported === false ? " (safe fallback)" : ""}</td>
        <td style="font-size:11px;">${p.error ? `<span class="badge badge-err">${escapeHtml(p.error)}</span>` : (p.target_exists ? `<span class="badge badge-warn">${q.output_config?.mode === "replace_original" ? "Replace" : "Exists"}</span>` : `<span class="badge badge-ok">Ready</span>`)}</td>
      </tr>
    `).join("");

    wrap.innerHTML = `
      ${errHtml}
      ${warnHtml}
      ${rep.previews?.length ? `
        <div style="max-height:52vh;overflow:auto;">
          <table class="transcode-table">
            <thead><tr><th>Source</th><th>Resolved Output Path</th><th>FS</th><th>Check</th></tr></thead>
            <tbody>${rows}</tbody>
          </table>
        </div>
      ` : `<p class="muted">No pending files in this tab yet.</p>`}
    `;
    queryHtml(wrap, "#pf-reload-ffprobe")?.addEventListener("click", () => {
      closeModal();
      void reloadFfprobeData({ queueId: q.id });
    });
    openModalEl("Preflight & Output Path Preview", wrap, [
      { label: "Reload ffprobe data", cls: "btn btn-secondary", onClick: () => { closeModal(); void reloadFfprobeData({ queueId: q.id }); } },
      { label: "Close", cls: "btn btn-primary", onClick: closeModal },
    ], { wide: true });
  }

  async function openStagedCompareModal(info: StagedOutputInfo) {
    const compPath = info.staged_exists && info.staged_path ? info.staged_path : info.destination_path;
    if (!compPath) return showToast("No encoded file path available to compare.", "warn");
    const jobRec = (snapshot?.jobs || []).find((x) => x.id === info.job_id);
    const dur = Math.max(2, Number(jobRec?.probe?.format?.duration_secs || 60));
    let seekOffset = Math.min(dur * 0.25, Math.max(0, dur - 2));
    let zoom100 = false;
    let soloPane = null;

    const wrap = document.createElement("div");
    wrap.innerHTML = `
      <div class="inline-row" style="gap:8px;margin-bottom:8px;flex-wrap:wrap;">
        <span class="muted tabular-nums" style="font-size:12px;">Position:</span>
        <input id="stg-cmp-seek" type="range" min="0" max="${Math.max(1, dur - 0.5).toFixed(1)}" step="0.5" value="${seekOffset.toFixed(1)}" style="flex:1;min-width:140px;" />
        <span id="stg-cmp-ts" class="mono tabular-nums" style="font-size:12px;">${fmtDuration(seekOffset)} / ${fmtDuration(dur)}</span>
        <button id="stg-cmp-zoom" class="btn btn-sm" type="button">100%</button>
        <label class="inline-row" style="gap:4px;font-size:12px;cursor:pointer;"><input type="checkbox" id="stg-cmp-delta" checked /> Show Delta</label>
        <select id="stg-cmp-gain" style="width:74px;font-size:11px;"><option value="4" selected>4× diff</option><option value="8">8× diff</option><option value="16">16× diff</option></select>
        <span id="stg-cmp-stats" class="muted tabular-nums" style="font-size:11px;"></span>
      </div>
      <div id="stg-cmp-grid" class="compare-grid cols-3">
        <div id="stg-pane-orig" class="compare-pane"><div class="compare-label"><span>Original (${escapeHtml((info.source_path || "").split(/[/\\]/).pop() || "")})</span><button type="button" class="compare-pane-expand-btn" data-stg-solo="orig">Expand</button></div><img id="stg-img-orig" alt="Original frame" /></div>
        <div id="stg-pane-enc" class="compare-pane"><div class="compare-label"><span>Encoded (${fmtBytes(info.staged_bytes || jobRec?.output_bytes || 0)})</span><button type="button" class="compare-pane-expand-btn" data-stg-solo="enc">Expand</button></div><img id="stg-img-enc" alt="Encoded frame" /></div>
        <div id="stg-pane-delta" class="compare-pane"><div class="compare-label"><span>Delta Diff</span><button type="button" class="compare-pane-expand-btn" data-stg-solo="delta">Expand</button></div><img id="stg-img-delta" alt="Delta diff" /></div>
      </div>
    `;
    openModalEl("Compare Original vs Encoded Output", wrap, [
      { label: "Resolve Output…", cls: "btn btn-primary", onClick: () => openResolveStagedModal(info.job_id) },
      { label: "Close", cls: "btn", onClick: closeModal },
    ], { wide: true });

    const grid = $("stg-cmp-grid");
    const syncSolo = () => {
      if (soloPane === "delta" && $("stg-pane-delta")?.classList.contains("hidden")) soloPane = null;
      grid?.classList.toggle("has-solo", Boolean(soloPane));
      for (const k of ["orig", "enc", "delta"]) {
        $(`stg-pane-${k}`)?.classList.toggle("pane-solo", soloPane === k);
        $(`stg-pane-${k}`)?.classList.toggle("zoom-100", zoom100);
        const btn = queryHtml(wrap, `[data-stg-solo="${k}"]`);
        if (btn) btn.textContent = soloPane === k ? "Split View" : "Expand";
      }
    };
    wrap.querySelectorAll<HTMLButtonElement>("[data-stg-solo]").forEach((btn) => {
      btn.onclick = () => {
        const k = btn.getAttribute("data-stg-solo");
        soloPane = soloPane === k ? null : k;
        syncSolo();
      };
    });

    const loadPair = async () => {
      const showDelta = Boolean($<HTMLInputElement>("stg-cmp-delta")?.checked);
      const gain = Number($<HTMLSelectElement>("stg-cmp-gain")?.value || 4);
      $("stg-cmp-ts").textContent = `${fmtDuration(seekOffset)} / ${fmtDuration(dur)}`;
      const pair = await invoke<FrameComparison>("get_sample_comparison_pair", {
        sourcePath: info.source_path,
        encodedPath: compPath,
        origTs: seekOffset,
        encTs: seekOffset,
        fullResolution: zoom100,
        includeDelta: showDelta,
        deltaGain: gain,
      });
      $<HTMLImageElement>("stg-img-orig").src = pair.orig_data_url;
      $<HTMLImageElement>("stg-img-enc").src = pair.enc_data_url;
      if (showDelta && pair.delta_data_url) {
        $<HTMLImageElement>("stg-img-delta").src = pair.delta_data_url;
        $("stg-pane-delta")?.classList.remove("hidden");
        grid?.classList.add("cols-3");
        $("stg-cmp-stats").textContent = `Diff MAE ${pair.mae_pct?.toFixed(2) ?? "—"}% · PSNR ${pair.psnr_db?.toFixed(1) ?? "—"} dB`;
      } else {
        $("stg-pane-delta")?.classList.add("hidden");
        grid?.classList.remove("cols-3");
        $("stg-cmp-stats").textContent = "";
      }
      syncSolo();
    };
    $<HTMLInputElement>("stg-cmp-seek")?.addEventListener("change", (e) => { seekOffset = Number(controlValue(e)); loadPair().catch((err) => showToast(String(err), "warn")); });
    $<HTMLInputElement>("stg-cmp-seek")?.addEventListener("input", (e) => { seekOffset = Number(controlValue(e)); $("stg-cmp-ts").textContent = `${fmtDuration(seekOffset)} / ${fmtDuration(dur)}`; });
    $<HTMLButtonElement>("stg-cmp-zoom")?.addEventListener("click", () => { zoom100 = !zoom100; $<HTMLButtonElement>("stg-cmp-zoom").textContent = zoom100 ? "Fit" : "100%"; loadPair().catch(() => {}); });
    $<HTMLInputElement>("stg-cmp-delta")?.addEventListener("change", () => { $<HTMLSelectElement>("stg-cmp-gain")?.classList.toggle("hidden", !$<HTMLInputElement>("stg-cmp-delta").checked); loadPair().catch(() => {}); });
    $<HTMLSelectElement>("stg-cmp-gain")?.addEventListener("change", () => loadPair().catch(() => {}));
    loadPair().catch((err) => showToast(String(err), "warn"));
  }

  async function openResolveStagedModal(jobId: string) {
    let info;
    try {
      info = await invoke<StagedOutputInfo>("get_staged_output_info", { jobId });
    } catch (err) {
      return showToast(String(err), "warn");
    }

    const isConfirmSideBySide = info.error_stage === "confirm_replace" && !info.staged_exists && info.target_exists;
    const capTxt = info.capabilities
      ? `${info.capabilities.fs_type.toUpperCase()} · ${info.capabilities.mount_point}${info.capabilities.supports_atomic_no_replace ? " · Atomic move" : " · Fault-tolerant fallback"}${info.capabilities.supports_trash ? " · Trash OK" : " · No OS Trash"}`
      : "Unknown destination filesystem";

    const wrap = document.createElement("div");
    wrap.innerHTML = `
      <div class="banner-card warn" style="margin-bottom:10px;">
        <span style="font-size:12px;"><strong>${escapeHtml(info.error_message || "Output waiting for your decision.")}</strong></span>
      </div>
      <div class="resolve-card">
        <div class="setup-kicker">Preserved Files (Not Deleted)</div>
        <div style="font-size:11.5px;margin-top:4px;"><strong>Source:</strong> <span class="mono">${escapeHtml(info.source_path)}</span> ${info.source_exists ? "" : `<span class="badge badge-warn">missing</span>`}</div>
        <div style="font-size:11.5px;margin-top:4px;"><strong>Planned Destination:</strong> <span class="mono">${escapeHtml(info.destination_path)}</span> ${info.target_exists ? `<span class="badge badge-warn">exists</span>` : ""}</div>
        ${info.staged_path ? `<div style="font-size:11.5px;margin-top:4px;"><strong>Staged Output:</strong> <span class="mono">${escapeHtml(info.staged_path)}</span> ${info.staged_exists ? `<span class="badge badge-ok">${fmtBytes(info.staged_bytes)} ready</span>` : `<span class="badge badge-warn">not on disk</span>`}</div>` : ""}
        <div class="muted" style="font-size:11px;margin-top:6px;">Filesystem: ${escapeHtml(capTxt)}</div>
      </div>

      <div class="resolve-card">
        <div class="setup-kicker">Inspect &amp; Open in Finder / Explorer</div>
        <div class="inline-row" style="gap:8px;flex-wrap:wrap;margin-top:6px;">
          ${(info.staged_exists || info.target_exists) ? `<button type="button" id="res-compare" class="btn btn-sm btn-secondary">Compare Original vs Encoded</button>` : ""}
          ${info.staged_exists ? `<button type="button" id="res-open-staged" class="btn btn-sm btn-secondary">Open Staged File in Finder</button>` : ""}
          <button type="button" id="res-open-dest" class="btn btn-sm btn-secondary">Open Destination Folder</button>
          <button type="button" id="res-open-src" class="btn btn-sm btn-ghost">Open Source Folder</button>
        </div>
      </div>

      <div class="resolve-card">
        <div class="setup-kicker">Choose How to Finish (Without Re-encoding)</div>
        <label class="inline-row" style="gap:6px;font-size:12px;margin:6px 0 8px;cursor:pointer;">
          <input type="checkbox" id="res-keep-backup" checked />
          <span>Do not delete original file (keep original / <code>.orig</code> backup copy)</span>
        </label>
        <div class="resolve-actions-grid">
          ${info.staged_exists ? `
            <button type="button" id="res-save-as" class="btn btn-sm btn-primary">Save / Move to New Path…</button>
            <button type="button" id="res-keep-both" class="btn btn-sm btn-secondary">Keep Both (Auto Name)</button>
            <button type="button" id="res-replace-ft" class="btn btn-sm btn-secondary">Fault-Tolerant Replace Target</button>
          ` : ""}
          ${isConfirmSideBySide ? `
            <button type="button" id="res-confirm-del" class="btn btn-sm btn-primary">Apply Replace / Original Setting</button>
            <button type="button" id="res-keep-both" class="btn btn-sm btn-secondary">Keep Both Files</button>
          ` : ""}
          <button type="button" id="res-mark-done" class="btn btn-sm btn-ghost">I Moved It Manually (Mark Done)</button>
          ${info.staged_exists ? `<button type="button" id="res-discard" class="btn btn-sm btn-danger-outline">Discard Staged &amp; Re-encode</button>` : ""}
        </div>
        <div id="res-busy-banner" class="banner-card hidden" style="margin-top:8px;">
          <span id="res-busy-text" style="font-size:12px;">Applying output action on destination volume…</span>
        </div>
      </div>
    `;

    openModalEl("Resolve Encoded Output", wrap, [{ label: "Close", cls: "btn", onClick: closeModal }]);

    let busy = false;
    const runAction = async (action: string, extra: { targetPath?: string } = {}) => {
      if (busy) return;
      busy = true;
      const keepBackup = Boolean($<HTMLInputElement>("res-keep-backup")?.checked);
      wrap.querySelectorAll<HTMLButtonElement | HTMLInputElement>("button, input").forEach((el) => { el.disabled = true; });
      const banner = queryHtml(wrap, "#res-busy-banner");
      const bTxt = queryHtml(wrap, "#res-busy-text");
      if (banner) banner.classList.remove("hidden");
      if (bTxt) bTxt.textContent = "Applying action & verifying on destination volume…";
      try {
        await invoke("resolve_staged_publish", {
          jobId,
          action,
          targetPath: extra.targetPath || null,
          keepOriginalBackup: keepBackup,
        });
        closeModal();
        showToast("Updated output resolution.", "success");
      } catch (err) {
        showToast(String(err), "warn");
        wrap.querySelectorAll<HTMLButtonElement | HTMLInputElement>("button, input").forEach((el) => { el.disabled = false; });
        if (banner) banner.classList.add("hidden");
      } finally {
        busy = false;
      }
    };

    wrap.querySelector<HTMLButtonElement>("#res-compare")?.addEventListener("click", () => openStagedCompareModal(info));
    wrap.querySelector<HTMLButtonElement>("#res-open-staged")?.addEventListener("click", () => invoke("reveal_staged_file", { jobId }).catch((e) => showToast(String(e), "warn")));
    wrap.querySelector<HTMLButtonElement>("#res-open-dest")?.addEventListener("click", () => invoke("reveal_folder", { path: info.destination_path }).catch((e) => showToast(String(e), "warn")));
    wrap.querySelector<HTMLButtonElement>("#res-open-src")?.addEventListener("click", () => invoke("reveal_folder", { path: info.source_path }).catch((e) => showToast(String(e), "warn")));
    wrap.querySelector<HTMLButtonElement>("#res-save-as")?.addEventListener("click", async () => {
      const picked = await dialog.save({ defaultPath: info.destination_path });
      if (picked) await runAction("publish_no_replace", { targetPath: picked });
    });
    wrap.querySelector<HTMLButtonElement>("#res-keep-both")?.addEventListener("click", () => runAction("keep_both"));
    wrap.querySelector<HTMLButtonElement>("#res-replace-ft")?.addEventListener("click", () => runAction("fault_tolerant_replace"));
    wrap.querySelector<HTMLButtonElement>("#res-confirm-del")?.addEventListener("click", () => runAction("confirm_delete_original"));
    wrap.querySelector<HTMLButtonElement>("#res-mark-done")?.addEventListener("click", () => runAction("mark_completed_manual"));
    wrap.querySelector<HTMLButtonElement>("#res-discard")?.addEventListener("click", () => runAction("discard_staged"));
  }

  function openBatchResolveModal(jobIds: string[]) {
    const all = snapshot?.jobs || [];
    const jobs = (jobIds || []).map((id) => all.find((j) => j.id === id)).filter(Boolean);
    if (!jobs.length) return showToast("No recoverable jobs selected.", "info");

    const totalIn = jobs.reduce((a, b) => a + (b.input_bytes || 0), 0);
    const totalOut = jobs.reduce((a, b) => a + knownJobOutputBytes(b), 0);
    const withStagedCount = jobs.filter((j) => Boolean(j.staged_path)).length;
    const distinctErrs = Array.from(new Set(jobs.map((j) => (j.error_message || "").trim()).filter(Boolean)));
    const q = activeQueue();
    let chosenDir = null;

    const wrap = document.createElement("div");
    wrap.innerHTML = `
      <div class="resolve-card">
        <div class="setup-kicker">Selected Items Summary (${jobs.length} files)</div>
        <div class="tabular-nums" style="font-size:12.5px;font-weight:600;margin-top:4px;">
          ${fmtBytes(totalIn)} input${totalOut > 0 ? ` → ${fmtBytes(totalOut)} encoded (${escapeHtml(fmtRatio(totalIn, totalOut))})` : ""}
        </div>
        <div class="muted" style="font-size:11.5px;margin-top:4px;">
          ${withStagedCount} of ${jobs.length} have verified staged files preserved in <code>.ffq-staging/</code>.
        </div>
        ${distinctErrs.length === 1
          ? `<div style="font-size:11.5px;color:var(--warn);margin-top:6px;"><strong>Shared issue:</strong> ${escapeHtml(distinctErrs[0])}</div>`
          : (distinctErrs.length > 1
            ? `<div style="font-size:11.5px;color:var(--warn);margin-top:6px;">${distinctErrs.length} different issues across selection.</div>`
            : "")}
      </div>

      <div class="resolve-card">
        <div class="setup-kicker">Destination Override (Optional)</div>
        <div class="inline-row" style="gap:8px;margin-top:6px;">
          <button type="button" id="bres-pick-dir" class="btn btn-sm btn-secondary">Choose Target Folder…</button>
          <span id="bres-dir-lbl" class="mono muted truncate" style="font-size:11px;flex:1;">Use each job's planned path / template</span>
          <button type="button" id="bres-clear-dir" class="btn-link hidden" style="font-size:11px;">Clear</button>
        </div>
        <div class="field-block" style="margin-top:8px;">
          <span class="field-label">Or custom path template (applied per file, e.g. <code>$sourceFolder/encoded/$sourceFileName</code>)</span>
          <input id="bres-tmpl" type="text" class="full-input mono" style="font-size:11px;" value="${escapeHtml(q?.output_config?.path_template || "")}" placeholder="Leave empty to use Base / Target Folder" />
        </div>
        <div class="out-regex-row" style="margin-top:6px;">
          <input id="bres-rgx-find" type="text" class="full-input mono" style="font-size:11px;" value="${escapeHtml(q?.output_config?.regex_find || "")}" placeholder="Regex find on stem (optional)" />
          <input id="bres-rgx-rep" type="text" class="full-input mono" style="font-size:11px;" value="${escapeHtml(q?.output_config?.regex_replace || "")}" placeholder="Replace with" />
        </div>
      </div>

      <div class="resolve-card">
        <div class="setup-kicker">Batch Action (No Re-encoding Required)</div>
        <label class="inline-row" style="gap:6px;font-size:12px;margin:6px 0 8px;cursor:pointer;">
          <input type="checkbox" id="bres-keep-backup" checked />
          <span>Do not delete original files (keep originals / <code>.orig</code> backup copies)</span>
        </label>
        <div class="resolve-actions-grid">
          <button type="button" id="bres-publish" class="btn btn-sm btn-primary">Save All to Folder / Template</button>
          <button type="button" id="bres-keep-both" class="btn btn-sm btn-secondary">Keep Both (Auto Name)</button>
          <button type="button" id="bres-replace" class="btn btn-sm btn-secondary">Fault-Tolerant Replace All</button>
          <button type="button" id="bres-discard" class="btn btn-sm btn-danger-outline">Discard Staged &amp; Reset</button>
        </div>
        <div id="bres-progress-card" class="hidden" style="margin-top:10px;padding-top:8px;border-top:1px solid var(--border);">
          <div class="inline-row" style="justify-content:space-between;font-size:12px;">
            <strong id="bres-prog-title">Starting batch resolve…</strong>
            <span id="bres-prog-pct" class="muted tabular-nums">0%</span>
          </div>
          <div style="height:6px;border-radius:999px;background:var(--surface-2);overflow:hidden;margin:6px 0;">
            <div id="bres-prog-fill" style="height:100%;width:0%;background:var(--accent);transition:width .15s ease;"></div>
          </div>
          <div id="bres-prog-detail" class="muted truncate" style="font-size:11px;">Preparing…</div>
        </div>
      </div>
    `;

    openModalEl(`Batch Resolve ${jobs.length} Files`, wrap, [{ label: "Close", cls: "btn", onClick: closeModal }]);

    wrap.querySelector<HTMLButtonElement>("#bres-pick-dir")?.addEventListener("click", async () => {
      const dir = await dialog.open({ directory: true });
      if (dir) {
        chosenDir = dir;
        if ($("bres-dir-lbl")) $("bres-dir-lbl").textContent = dir;
        $<HTMLButtonElement>("bres-clear-dir")?.classList.remove("hidden");
      }
    });
    wrap.querySelector<HTMLButtonElement>("#bres-clear-dir")?.addEventListener("click", () => {
      chosenDir = null;
      if ($("bres-dir-lbl")) $("bres-dir-lbl").textContent = "Use each job's planned path / template";
      $<HTMLButtonElement>("bres-clear-dir")?.classList.add("hidden");
    });

    let batchRunning = false;
    const runBatch = async (action) => {
      if (batchRunning) return;
      batchRunning = true;
      const tmpl = ($<HTMLInputElement>("bres-tmpl")?.value || "").trim() || null;
      const rgxFind = ($<HTMLInputElement>("bres-rgx-find")?.value || "").trim() || null;
      const rgxRep = ($<HTMLInputElement>("bres-rgx-rep")?.value || "");
      const keepBackup = Boolean($<HTMLInputElement>("bres-keep-backup")?.checked);

      wrap.querySelectorAll<HTMLButtonElement | HTMLInputElement>("button, input").forEach((el) => { el.disabled = true; });
      const closeBtn = document.querySelector<HTMLButtonElement>("#modal-box .modal-foot button");
      if (closeBtn) closeBtn.disabled = true;
      const pCard = queryHtml(wrap, "#bres-progress-card");
      const pTitle = queryHtml(wrap, "#bres-prog-title");
      const pPct = queryHtml(wrap, "#bres-prog-pct");
      const pFill = wrap.querySelector<HTMLElement>("#bres-prog-fill");
      const pDet = queryHtml(wrap, "#bres-prog-detail");
      pCard?.classList.remove("hidden");

      let unlisten = null;
      try {
        unlisten = await event.listen<FileBatchProgress>("batch_resolve_progress", (ev) => {
          const p = ev.payload;
          if (!p) return;
          const tot = Math.max(1, p.total || jobs.length);
          const done = Math.min(tot, p.done || 0);
          const pct = Math.round((done / tot) * 100);
          if (pTitle) pTitle.textContent = `Resolved ${done} / ${tot}… (${p.succeeded || 0} ok${p.failed ? `, ${p.failed} failed` : ""})`;
          if (pPct) pPct.textContent = `${pct}%`;
          if (pFill) pFill.style.width = `${pct}%`;
          if (pDet) pDet.textContent = p.current_file ? `${p.phase || "Working"}: ${p.current_file}` : "";
        });

        const res = await invoke<BatchResolveResult>("batch_resolve_staged_publish", {
          jobIds: jobs.map((x) => x.id),
          action,
          targetDir: chosenDir,
          pathTemplate: tmpl,
          regexFind: rgxFind,
          regexReplace: rgxFind ? rgxRep : null,
          keepOriginalBackup: keepBackup,
        });
        jobs.forEach((x) => queueCheckedIds.delete(x.id));
        closeModal();
        if (res.failed === 0) {
          showToast(`Batch resolved all ${res.succeeded} file(s).`, "success");
        } else {
          const firstErr = (res.results || []).find((r) => !r.ok)?.error || "Some items failed";
          showToast(`Resolved ${res.succeeded}/${res.total} file(s) (${res.failed} failed: ${firstErr}).`, "warn");
        }
      } catch (err) {
        showToast(String(err), "warn");
        wrap.querySelectorAll<HTMLButtonElement | HTMLInputElement>("button, input").forEach((el) => { el.disabled = false; });
        if (closeBtn) closeBtn.disabled = false;
      } finally {
        if (unlisten) unlisten();
        batchRunning = false;
      }
    };

    wrap.querySelector<HTMLButtonElement>("#bres-publish")?.addEventListener("click", () => runBatch("publish_no_replace"));
    wrap.querySelector<HTMLButtonElement>("#bres-keep-both")?.addEventListener("click", () => runBatch("keep_both"));
    wrap.querySelector<HTMLButtonElement>("#bres-replace")?.addEventListener("click", () => runBatch("fault_tolerant_replace"));
    wrap.querySelector<HTMLButtonElement>("#bres-discard")?.addEventListener("click", () => runBatch("discard_staged"));
  }

  function openLivePreviewModal(jobId: string) {
    const job = findJobById(jobId, activeQueue(), activeQueueJobs()) || snapshot?.jobs.find((item) => item.id === jobId);
    const progress = findActiveJobProgress(jobId) || (snapshot?.active_progress?.job_id === jobId ? snapshot.active_progress : null);
    const title = job?.status === "encoding"
      ? "Live Delta Window"
      : "Live Delta Window (Finished Output)";
    openModalEl(title, {
      kind: "live",
      jobId,
      duration: job?.probe?.format?.duration_secs ?? 0,
      progress,
      jobStatus: job?.status,
    }, [{ label: "Close", cls: "btn btn-primary", onClick: closeModal }], { wide: true });
  }

  function openTrashReviewModal(plan: TrashPreviewPlan, onConfirm: () => Promise<void>) {
    const buttons: ModalButton[] = [{ label: "Cancel", cls: "btn", onClick: closeModal }];
    if (plan.eligible_count > 0) {
      buttons.push({
        label: `Move ${plan.eligible_count} (${fmtBytes(plan.total_bytes)}) to OS Trash`,
        cls: "btn btn-danger",
        onClick: async () => {
          const body = chromeState.modal?.body;
          if (!body || !("kind" in body) || body.kind !== "trashPlan" || body.plan.plan_id !== plan.plan_id) return;
          closeModal();
          await onConfirm();
        },
      });
    }
    openModalEl("Review Files Before Moving to OS Trash", { kind: "trashPlan", plan }, buttons);
  }

  async function trashOrgSelected(q) {
    const selSet = getOrgSelectedSet(q.id);
    const ids = Array.from(selSet);
    if (ids.length === 0) return;
    try {
      const reason = organizeSideTab === "duplicates" ? "queue_duplicate_group" : "queue_specific_items";
      const plan = await invoke<TrashPreviewPlan>("preview_tab_trash", {
        queueId: q.id,
        itemIds: ids,
        removalReason: reason,
      });
      openTrashReviewModal(plan, async () => {
        try {
          const res = await invoke<TrashBatchResult>("execute_tab_trash_plan", { planId: plan.plan_id });
          for (const o of res.outcomes || []) {
            if (o.moved) {
              selSet.delete(o.item_id);
              orgItemBytesByQueue.get(q.id)?.delete(o.item_id);
            }
          }
          orgBulkBytesByQueue.delete(q.id);
          const firstErr = (res.outcomes || []).find((o) => !o.moved && o.error)?.error;
          if (res.moved_count > 0) {
            showToast(
              `Moved ${res.moved_count} file${res.moved_count === 1 ? "" : "s"} to recoverable OS Trash${res.failed_count > 0 ? ` (${res.failed_count} kept: ${firstErr || "blocked"})` : ""}.`,
              res.failed_count > 0 ? "warn" : "success"
            );
          } else {
            showToast(firstErr || "No files were moved to Trash.", "warn");
          }
          await refreshSnapshot();
        } catch (err) {
          showToast(String(err), "warn");
        }
      });
    } catch (err) {
      showToast(String(err), "warn");
    }
  }

  async function triggerTabWatermarkScan(q) {
    if (!q || ocrScanningQueues.has(q.id)) return;
    ocrScanningQueues.add(q.id);
    renderAll();
    try {
      const count = await invoke<number>("tab_extract_watermarks", { queueId: q.id });
      tabOcrCompletedQueues.add(q.id);
      showToast(`Extracted ${count} watermark / text hit${count === 1 ? "" : "s"}.`, count > 0 ? "success" : "info");
      await loadOrganizeOverview(q.id, true);
    } catch (err) {
      showToast(String(err), "warn");
    } finally {
      ocrScanningQueues.delete(q.id);
      renderAll();
    }
  }

  async function triggerTabTagSuggestions(q) {
    if (!q || tagSuggestingQueues.has(q.id)) return;
    tagSuggestingQueues.add(q.id);
    renderAll();
    try {
      const suggestions = await invoke<TagSuggestionRecord[]>("tab_suggest_tags", {
        queueId: q.id,
        autoIndexVisual: true,
        limitPerFile: 5,
      });
      tabTagSuggestionsByQueue.set(q.id, suggestions || []);
      showToast(
        suggestions.length > 0
          ? `Found ${suggestions.length} tag suggestion${suggestions.length === 1 ? "" : "s"} from your tagging history.`
          : "No new tag suggestions yet — tag a few videos first so Media Shack can learn your tags.",
        suggestions.length > 0 ? "success" : "info"
      );
      await loadOrganizeOverview(q.id, true);
    } catch (err) {
      showToast(String(err), "warn");
    } finally {
      tagSuggestingQueues.delete(q.id);
      renderAll();
    }
  }

  async function triggerTabFaceScan(q) {
    if (!q || faceScanningQueues.has(q.id)) return;
    faceScanningQueues.add(q.id);
    renderAll();
    try {
      const count = await invoke<number>("tab_run_face_grouping", { queueId: q.id });
      tabFacesCompletedQueues.add(q.id);
      showToast(`Detected ${count} face observation${count === 1 ? "" : "s"}.`, count > 0 ? "success" : "info");
      await loadOrganizeOverview(q.id, true);
    } catch (err) {
      showToast(String(err), "warn");
    } finally {
      faceScanningQueues.delete(q.id);
      renderAll();
    }
  }

  async function runMoveByTag(q, dryRun) {
    if (moveByTagRunning) return;
    const tagName = moveSelectedTag.trim();
    const destDir = moveFolderTargetDir.trim();
    if (!tagName || !destDir) return showToast("Pick both a tag and a destination folder.", "warn");
    const planId = dryRun ? null : movePreviewResult?.plan_id || null;
    if (!dryRun && !planId) {
      return showToast("Click Preview Matching Files first to review the exact destinations.", "warn");
    }
    moveByTagRunning = true;
    renderOrganizeView(q, activeQueueJobs());
    try {
      const res = await invoke<MoveByTagResult>("tab_move_by_tag", {
        queueId: q.id,
        tagName,
        destDir,
        copyOnly: moveCopyOnly,
        dryRun,
        preserveSubfolders: movePreserveSubfolders,
        collisionPolicy: moveCollisionPolicy,
        planId,
      });
      movePreviewResult = { ...res, _queueId: q.id };
      if (!dryRun) {
        const retNote = res.retained_count > 0 ? ` · ${res.retained_count} copied; original retained` : "";
        showToast(
          `${moveCopyOnly ? "Copied" : "Moved"} ${res.moved_count} file(s) tagged "${tagName}"${retNote}.`,
          res.moved_count > 0 && res.errors.length === 0 ? "success" : "warn"
        );
        await refreshSnapshot();
      }
    } catch (err) {
      showToast(String(err), "warn");
    } finally {
      moveByTagRunning = false;
      renderOrganizeView(q, activeQueueJobs());
    }
  }

  async function triggerTabDedupeScan(q) {
    if (!q || dedupeScanningQueues.has(q.id)) return;
    dedupeScanningQueues.add(q.id);
    tabDedupeProgressByQueue.set(q.id, { phase: "Starting", done: 0, total: 0, pct: 0, current_file: "", queue_id: q.id });
    renderAll();
    try {
      const res = await invoke<TabDedupeGroup[]>("run_tab_dedupe_scan", {
        queueId: q.id,
        alsoSha256: dedupeAlsoSha256,
        includePerceptual: dedupePerceptual,
        minSimilarityPct: dedupePerceptualPct,
      });
      tabDedupeCompletedQueues.add(q.id);
      showToast(
        `Scan finished: ${res.length} exact / similar group${res.length === 1 ? "" : "s"} found.`,
        res.length > 0 ? "success" : "info"
      );
      await loadOrganizeOverview(q.id, true);
    } catch (err) {
      showToast(String(err), "warn");
    } finally {
      dedupeScanningQueues.delete(q.id);
      await refreshSnapshot();
    }
  }

  // =========================================================================
  // 7. EVENT LISTENERS & BACKEND SUBSCRIPTIONS
  // =========================================================================
  $<HTMLButtonElement>("btn-tools-status").onclick = openToolsModal;
  let creatingQueueTab = false;
  $<HTMLButtonElement>("btn-new-queue").onclick = async () => {
    if (creatingQueueTab) return;
    creatingQueueTab = true;
    try {
      await invoke("create_queue_tab", { name: null, tabType: "encode" });
      if (currentPlatformView !== "transcode") {
        window.dispatchEvent(new CustomEvent("ms-request-switch-view", { detail: { view: "transcode" } }));
      }
    } catch (err) {
      showToast(String(err), "err");
    } finally {
      creatingQueueTab = false;
    }
  };

  window.addEventListener("ms-open-settings-tab", () => {
    settingsTabOpen = true;
    renderTabs();
  });
  window.addEventListener("ms-reload-ffprobe", (e) => {
    const detail = (e as CustomEvent<{ scope?: string }>).detail || {};
    const q = activeQueue();
    if (detail.scope === "selected") {
      const jobs = activeQueueJobs();
      const target = jobs.find((x) => x.id === selectedJobId) || jobs[0];
      if (!target) { showToast("No video selected.", "info"); return; }
      void reloadFfprobeData({ jobIds: [target.id], label: jobFileName(target) });
    } else {
      if (!q) { showToast("No active tab.", "info"); return; }
      void reloadFfprobeData({ queueId: q.id });
    }
  });
  window.addEventListener("ms-dev-create-mock-organize-50k", async (e) => {
    const detail = (e as CustomEvent<{ count?: number }>).detail || {};
    const count = Number(detail.count || 50000);
    showToast(`Generating ${count.toLocaleString()} mock videos for Organize stress test…`, "info");
    try {
      await invoke("create_mock_organize_stress_tab", { count });
      if (currentPlatformView !== "transcode") {
        window.dispatchEvent(new CustomEvent("ms-request-switch-view", { detail: { view: "transcode" } }));
      }
      organizeSideTab = "duplicates";
      await refreshSnapshot();
      showToast(`Created Mock Stress tab with ${count.toLocaleString()} virtual videos. Click Scan Duplicates & Similar to benchmark.`, "success");
    } catch (err) {
      showToast(`Failed creating mock stress tab: ${String(err)}`, "warn");
    }
  });
  window.addEventListener("ms-view-changed", (e) => {
    currentPlatformView = e.detail?.view || "transcode";
    if (currentPlatformView === "settings") settingsTabOpen = true;
    renderTabs();
  });
  window.addEventListener("ms-tasks-count-changed", (e) => {
    latestTasksCount = Number(e.detail?.count || 0);
    const q = activeQueue();
    if (q && activeMode(q) === "organize") renderOrganizeView(q, activeQueueJobs());
  });
  window.addEventListener("ms-catalog-dup-status", (e) => {
    const d = e.detail || {};
    catalogDupStatus = {
      status: d.status || catalogDupStatus.status,
      pct: d.pct ?? catalogDupStatus.pct,
      count: d.count !== undefined ? d.count : catalogDupStatus.count,
      scanned: Boolean(d.scanned || catalogDupStatus.scanned),
    };
    const pill = queryHtml(document, '#org-side-rail [data-org-side="catalog_dups"] .org-side-status');
    if (pill) {
      pill.className = `org-side-status ${
        catalogDupStatus.status === "running"
          ? "is-running"
          : catalogDupStatus.status === "failed"
            ? "is-err"
            : catalogDupStatus.scanned
              ? "is-done"
              : "is-idle"
      }`;
      pill.textContent = catalogDupStatus.status === "running"
        ? `Running ${Math.round(catalogDupStatus.pct || 0)}%`
        : catalogDupStatus.status === "failed"
          ? "Failed"
          : catalogDupStatus.scanned
            ? `${catalogDupStatus.count ?? 0} grp`
            : "Not started";
    }
    syncFooterTasks();
  });
  event.listen<DedupeProgress>("tab_dedupe_progress", (e) => {
    const p = e.payload;
    if (!p) return;
    if (!p.queue_id) return;
    tabDedupeProgressByQueue.set(p.queue_id, p);
    syncFooterTasks();
    const q = activeQueue();
    if (!q || q.id !== p.queue_id || activeMode(q) !== "organize") return;
    const qDedupeBusy = dedupeScanningQueues.has(q.id);
    const pill = queryHtml(document, '#org-side-rail [data-org-side="duplicates"] .org-side-status');
    if (pill && qDedupeBusy) {
      pill.className = "org-side-status is-running";
      pill.textContent = `Running ${Math.round(p.pct || 0)}%`;
    }
    const titleEl = $("org-dedupe-prog-title");
    const pctEl = $("org-dedupe-prog-pct");
    const fillEl = $("org-dedupe-prog-fill");
    const fileEl = $("org-dedupe-prog-file");
    const btnEl = $<HTMLButtonElement>("btn-tab-dedupe-scan");
    const pct = Math.max(0, Math.min(100, Math.round(p.pct || 0)));
    if (titleEl) titleEl.textContent = `${p.phase || "Scanning"}${p.total ? ` (${p.done || 0}/${p.total})` : ""}`;
    if (pctEl) pctEl.textContent = `${pct}%`;
    if (fillEl) fillEl.style.width = `${Math.max(2, pct)}%`;
    if (fileEl) fileEl.textContent = p.current_file || "";
    if (btnEl && qDedupeBusy) btnEl.textContent = `Scanning (${pct}%)…`;
  });
  window.addEventListener("ms-faces-enabled-changed", (e) => {
    const nextEnabled = Boolean(e.detail?.enabled);
    if (catalogFacesEnabled !== nextEnabled) {
      catalogFacesEnabled = nextEnabled;
    }
    const q = activeQueue();
    if (q && activeMode(q) === "organize") {
      renderOrganizeView(q, activeQueueJobs());
      renderSidebar();
    }
  });
  window.addEventListener("ms-ocr-engine-changed", () => {
    const q = activeQueue();
    if (q && activeMode(q) === "organize") {
      if (organizeSideTab === "watermarks") renderOrganizeView(q, activeQueueJobs());
      renderSidebar();
    }
  });
  window.addEventListener("ms-vision-engine-changed", () => {
    const q = activeQueue();
    if (q && activeMode(q) === "organize") {
      if (organizeSideTab === "watermarks") renderOrganizeView(q, activeQueueJobs());
      renderSidebar();
    }
  });
  window.addEventListener("ms-face-engine-changed", () => {
    const q = activeQueue();
    if (q && activeMode(q) === "organize") {
      if (organizeSideTab === "faces") renderOrganizeView(q, activeQueueJobs());
      renderSidebar();
    }
  });
  window.addEventListener("ms-open-organize-subtab", async (e) => {
    const subtab = e.detail?.subtab || "library";
    if (subtab !== "library" && subtab !== "catalog_dups" && subtab !== "batch"
      && subtab !== "catalog_people" && subtab !== "integrity" && subtab !== "tasks"
      && subtab !== "duplicates" && subtab !== "largest" && subtab !== "watermarks"
      && subtab !== "faces" && subtab !== "folder") return;
    if (currentPlatformView !== "transcode") {
      window.dispatchEvent(new CustomEvent("ms-request-switch-view", { detail: { view: "transcode" } }));
    }
    const q = activeQueue();
    if (q && activeMode(q) !== "organize") {
      await invoke("set_queue_tab_type", { queueId: q.id, tabType: "organize" });
    }
    organizeSideTab = subtab;
    activeEmbeddedTool = null;
    const aq = activeQueue();
    if (aq) {
      renderOrganizeView(aq, activeQueueJobs());
      renderActionBar();
      renderSidebar();
    }
  });
  window.addEventListener("ms-open-tab-encode", async () => {
    if (currentPlatformView !== "transcode") {
      window.dispatchEvent(new CustomEvent("ms-request-switch-view", { detail: { view: "transcode" } }));
    }
    const q = activeQueue();
    if (q) {
      setActiveEncodeSubView(q, "list");
      if (activeMode(q) !== "encode") {
        await invoke("set_queue_tab_type", { queueId: q.id, tabType: "encode" });
      }
      renderWorkspace();
      renderActionBar();
      renderSidebar();
    }
  });
  window.addEventListener("ms-open-tools-modal", openToolsModal);
  window.addEventListener("ms-tools-refreshed", () => { void refreshSnapshot(); });

  $<HTMLButtonElement>("btn-toggle-inspector").onclick = () => {
    sidebarOpen = !sidebarOpen;
    renderSidebar();
  };
  $<HTMLButtonElement>("sidebar-tab-setup").onclick = () => { sidebarMode = "setup"; renderSidebar(); };
  $<HTMLButtonElement>("sidebar-tab-job").onclick = () => { sidebarMode = "job"; renderSidebar(); };

  queryHtmlAll(document, "#tab-mode-switcher .tab-mode-btn").forEach((btn) => {
    btn.addEventListener("click", () => {
      const q = activeQueue();
      if (!q) return;
      const nextMode = btn.getAttribute("data-tab-mode");
      if (!nextMode || !isWorkspaceMode(nextMode) || activeMode(q) === nextMode) return;
      void switchQueueModeOptimistic(q, nextMode, true);
    });
  });

  const pickFiles = async () => {
    if (settingsView.isDevBuild && settingsView.devSandboxEnabled) {
      showToast("Sandbox Mode is enabled (Dev) — disable Sandbox Mode in Settings or the bottom status bar to load real local files.", "warn");
      return;
    }
    const res = await dialog.open({ multiple: true });
    if (res) startImportFlow(Array.isArray(res) ? res : [res]);
  };
  const pickFolder = async () => {
    if (settingsView.isDevBuild && settingsView.devSandboxEnabled) {
      showToast("Sandbox Mode is enabled (Dev) — disable Sandbox Mode in Settings or the bottom status bar to load real local files.", "warn");
      return;
    }
    const res = await dialog.open({ directory: true, multiple: true });
    if (res) startImportFlow(Array.isArray(res) ? res : [res]);
  };
  $<HTMLButtonElement>("btn-add-files").onclick = pickFiles;
  $<HTMLButtonElement>("btn-empty-files").onclick = pickFiles;
  $<HTMLButtonElement>("btn-add-folder").onclick = pickFolder;
  $<HTMLButtonElement>("btn-empty-folder").onclick = pickFolder;

  $<HTMLButtonElement>("btn-forward-tab").onclick = () => openForwardModal();

  let startingQueueAction = false;
  $<HTMLButtonElement>("btn-start-queue").onclick = async () => {
    if (startingQueueAction) return;
    const q = activeQueue();
    if (!q) return;
    const mode = activeMode(q);
    const jobs = activeQueueJobs();

    if (mode === "explore") {
      const comp = jobs.filter((j) => ["compress_balanced", "compress_compact"].includes(jobDecision(j)));
      return openForwardModal(comp.map((j) => j.id), "encode", "clips tagged for compression", false);
    }
    if (mode === "organize") {
      if (organizeSideTab === "watermarks") return triggerTabWatermarkScan(q);
      if (organizeSideTab === "faces") return triggerTabFaceScan(q);
      if (organizeSideTab === "folder") return runMoveByTag(q, true);
      if (getOrgSelectedSet(q.id).size > 0) return trashOrgSelected(q);
      return triggerTabDedupeScan(q);
    }
    startingQueueAction = true;
    try {
      if (mode === "repair") {
        const unrepaired = jobs.filter((j) => !["recovered", "partial_recovery"].includes(snapshot.tab_repair_items?.[j.id]?.status)).map((j) => j.id);
        if (unrepaired.length > 0) await invoke("run_tab_repair_execute", { queueId: q.id, jobIds: unrepaired });
        return;
      }

      const { readyIds: selectedIds } = resolveAuthoritativeEncodeSelection(q, jobs);
      if (selectedIds.length === 0) {
        if (hasPausedWaitingJobs(q, jobs)) {
          await resumeQueueWithConsent(q);
          return;
        }
        showToast("Check at least one video in the list before adding to the Queue.", "warn");
        return;
      }
      await requeueJobsWithCurrentSetup(q, selectedIds);
    } catch (err) {
      showToast(String(err), "err");
    } finally {
      startingQueueAction = false;
    }
  };

  $<HTMLButtonElement>("btn-view-encode-stats")?.addEventListener("click", () => {
    const q = activeQueue();
    if (!q) return;
    setActiveEncodeSubView(q, activeEncodeSubView(q) === "stats" ? "list" : "stats");
    renderWorkspace();
    renderActionBar();
  });

  $<HTMLButtonElement>("btn-view-encode-queue")?.addEventListener("click", () => {
    const q = activeQueue();
    if (!q) return;
    setActiveEncodeSubView(q, activeEncodeSubView(q) === "queue" ? "list" : "queue");
    renderWorkspace();
    renderActionBar();
  });

  $<HTMLButtonElement>("btn-pause-after").onclick = () => {
    const q = activeQueue();
    if (!q) return;
    invoke("pause_after_current", { queueId: q.id }).catch((err) => showToast(String(err), "err"));
  };
  $<HTMLButtonElement>("btn-cancel-current").onclick = () => {
    invoke("cancel_current_file", { jobId: null }).catch((err) => showToast(String(err), "err"));
  };
  $<HTMLButtonElement>("btn-reset-col-sort")?.addEventListener("click", () => {
    encodeSort = { col: null, dir: "desc" };
    renderQueueList(activeQueue(), activeQueueJobs());
  });
  $<HTMLInputElement>("enc-search-input")?.addEventListener("input", (e) => {
    encodeFilters.search = controlValue(e);
    renderQueueList(activeQueue(), activeQueueJobs());
  });
  $("enc-search-mode-seg")?.querySelectorAll("[data-search-mode]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const searchMode = btn.getAttribute("data-search-mode");
      if (searchMode !== "name" && searchMode !== "path" && searchMode !== "regex") return;
      encodeFilters.searchMode = searchMode;
      renderQueueList(activeQueue(), activeQueueJobs());
    });
  });
  $<HTMLButtonElement>("btn-more-filters")?.addEventListener("click", () => {
    const dr = $("encode-more-filter-drawer");
    if (!dr) return;
    const isHidden = dr.classList.toggle("hidden");
    $<HTMLButtonElement>("btn-more-filters").setAttribute("aria-expanded", String(!isHidden));
    syncEncodeFilterControls();
    if (!isHidden) renderFilterRulesDrawer(activeQueueJobs());
  });
  const setEncodeViewMode = (mode: "list" | "gallery") => {
    if (encodeViewMode === mode) return;
    encodeViewMode = mode;
    try { localStorage.setItem("ms_encode_view_mode", mode); } catch {}
    encodeRowsCache = null;
    lastEncodeVirtualRange = null;
    const rowsEl = $("queue-rows");
    if (rowsEl) rowsEl.scrollTop = 0;
    const q = activeQueue();
    if (q) {
      triggerBackgroundPosterWarm(q, activeQueueJobs());
      renderQueueList(q, activeQueueJobs());
    }
  };
  $<HTMLButtonElement>("btn-enc-view-list")?.addEventListener("click", () => setEncodeViewMode("list"));
  $<HTMLButtonElement>("btn-enc-view-gallery")?.addEventListener("click", () => setEncodeViewMode("gallery"));

  document.querySelectorAll<HTMLButtonElement>("#lbl-enc-columns [data-enc-col]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const key = btn.getAttribute("data-enc-col") as keyof EncodeTableCols | null;
      if (!key) return;
      if (key === "preview") {
        showEncodePreviewCol = !showEncodePreviewCol;
        encodeTableCols.preview = showEncodePreviewCol;
        try { localStorage.setItem("ms_encode_preview_col", showEncodePreviewCol ? "1" : "0"); } catch {}
      } else {
        encodeTableCols[key] = !encodeTableCols[key];
      }
      try { localStorage.setItem("ms_encode_table_cols", JSON.stringify(encodeTableCols)); } catch {}
      syncEncodeColsMenuUi();
      encodeRowsCache = null;
      const q = activeQueue();
      if (q) {
        if (key === "preview" && showEncodePreviewCol) triggerBackgroundPosterWarm(q, activeQueueJobs());
        renderQueueList(q, activeQueueJobs());
      }
    });
  });
  syncEncodeColsMenuUi();
  document.querySelectorAll<HTMLButtonElement>("#lbl-enc-metric-bar [data-enc-metric-bar]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const v = btn.getAttribute("data-enc-metric-bar");
      metricBarMode = v === "bitrate" || v === "duration" || v === "off" ? v : "size";
      try { localStorage.setItem("ms_metric_bar_mode", metricBarMode); } catch {}
      encodeRowsCache = null;
      const q = activeQueue();
      if (q) renderQueueList(q, activeQueueJobs());
    });
  });
  document.addEventListener("click", (e) => {
    if (activeColPopover && !activeColPopover.contains(asElement(e.target)) && !asElement(e.target)?.closest("[data-col-flt]") && !asElement(e.target)?.closest("[data-edit-chip]")) {
      closeColFilterPopover();
    }
  });
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") closeColFilterPopover();
  });
  $<HTMLButtonElement>("btn-sel-non-modern").onclick = () => {
    const jobs = activeQueueJobs();
    checkedJobIds.clear();
    let count = 0;
    for (const j of jobs) {
      const info = jobVideoInfo(j);
      if (isEncodeSelectableJob(j) && ["listed", "canceled"].includes(j.status) && j.probe && !isModernCodec(info.codec)) {
        checkedJobIds.add(j.id);
        count++;
      }
    }
    syncEncodeSelectionUi();
    renderActionBar();
    renderSidebar();
    showToast(`Selected ${count} non-HEVC/AV1 file${count === 1 ? "" : "s"}.`, "info");
  };
  $<HTMLButtonElement>("btn-desel-all").onclick = () => {
    checkedJobIds.clear();
    syncEncodeSelectionUi();
    renderActionBar();
    renderSidebar();
  };
  let triageSkipBusy = false;
  $<HTMLButtonElement>("btn-triage-skip-hevc").onclick = async () => {
    if (triageSkipBusy) return;
    const ids = activeQueueJobs().filter((j) => !isQueuedJob(j) && j.status === "listed" && isModernCodec(jobVideoInfo(j).codec)).map((j) => j.id);
    if (ids.length > 0) {
      triageSkipBusy = true;
      try {
        ids.forEach((id) => checkedJobIds.delete(id));
        await removePendingJobs({ jobIds: ids });
        showToast(`Removed ${ids.length} already HEVC/AV1 file${ids.length === 1 ? "" : "s"} from tab`, "info");
      } catch (error) {
        showToast(String(error), "warn");
      } finally {
        triageSkipBusy = false;
      }
    }
  };
  $<HTMLButtonElement>("btn-retry-failed").onclick = () => {
    const ids = activeQueueJobs().filter((j) => ["failed", "canceled", "interrupted", "needs_attention"].includes(j.status)).map((j) => j.id);
    if (ids.length > 0) invoke("retry_jobs", { jobIds: ids }).catch((error) => showToast(String(error), "warn"));
  };
  $<HTMLButtonElement>("btn-clear-completed").onclick = () => {
    const ids = activeQueueJobs().filter((j) => ["completed", "below_savings_target", "canceled"].includes(j.status)).map((j) => j.id);
    if (ids.length > 0) invoke("dequeue_jobs", { jobIds: ids }).catch((error) => showToast(String(error), "warn"));
  };

  // Drag & Drop into active Resource Tab
  tauriWindow.getCurrentWindow().onDragDropEvent((ev) => {
    if (ev.payload.type === "over") $("empty-drop-state").classList.add("drag-over");
    else if (ev.payload.type === "leave") $("empty-drop-state").classList.remove("drag-over");
    else if (ev.payload.type === "drop") {
      $("empty-drop-state").classList.remove("drag-over");
      startImportFlow(ev.payload.paths);
    }
  });

  // Safe Close Guard
  let forceAllowClose = false;
  tauriWindow.getCurrentWindow().onCloseRequested(async (ev) => {
    if (forceAllowClose) return;
    ev.preventDefault();
    try {
      const busy = await invoke<boolean>("check_close_status");
      const suspendedCount = await invoke<number>("get_suspended_job_count").catch(() => 0);
      if (!busy && suspendedCount === 0) { forceAllowClose = true; return tauriWindow.getCurrentWindow().close(); }
      const modalTitle = suspendedCount > 0 ? "Suspended Tasks Will Restart" : "Encoding Still in Progress";
      const modalBody = suspendedCount > 0
        ? `<p><strong>Media Shack</strong> has <strong>${suspendedCount}</strong> suspended transcoding task${suspendedCount === 1 ? "" : "s"}. Closing now will terminate them and any suspended tasks will have to restart from the beginning.</p>`
        : `<p><strong>Media Shack</strong> is currently processing jobs.</p>`;
      openModal(modalTitle, modalBody, [
        { label: "Keep Running (Minimize)", cls: "btn btn-primary", onClick: async () => { closeModal(); await tauriWindow.getCurrentWindow().minimize(); } },
        { label: "Stop and Quit", cls: "btn btn-danger", onClick: () => invoke("stop_and_quit") },
        { label: "Stay Here", cls: "btn", onClick: closeModal },
      ]);
    } catch (_) {
      forceAllowClose = true;
      tauriWindow.getCurrentWindow().close();
    }
  });

  // Cross-platform Chrome-style overlay titlebar (tauri-plugin-decorum)
  function initTitlebarChrome() {
    const ua = navigator.userAgent || "";
    const isWindows = ua.includes("Windows");
    const isMac = !isWindows && (ua.includes("Mac") || ua.includes("Macintosh"));
    document.body.classList.toggle("os-windows", isWindows);
    document.body.classList.toggle("os-macos", isMac);
    document.body.classList.toggle("os-other", !isWindows && !isMac);

    const header = $("chrome-header");
    const curWin = tauriWindow?.getCurrentWindow?.();
    if (!curWin) return;

    if (isMac) {
      const setFs = (fs) => document.body.classList.toggle("is-fullscreen", Boolean(fs));
      event.listen("will-enter-fullscreen", () => setFs(true));
      event.listen("did-enter-fullscreen", () => setFs(true));
      event.listen("will-exit-fullscreen", () => setFs(false));
      event.listen("did-exit-fullscreen", () => setFs(false));
      if (typeof curWin.isFullscreen === "function") {
        curWin.isFullscreen().then(setFs).catch(() => {});
      }
      if (typeof curWin.onResized === "function") {
        curWin.onResized(() => {
          if (typeof curWin.isFullscreen === "function") {
            curWin.isFullscreen().then(setFs).catch(() => {});
          }
        });
      }
    }

    if (header) {
      const interactiveSel = "button, a, input, select, textarea, .tab-item, .chrome-tab, .utility-menu, .window-controls-slot";
      header.addEventListener("mousedown", (e) => {
        if (e.button !== 0 || e.detail > 1) return;
        if (asElement(e.target)?.hasAttribute("data-tauri-drag-region")) return;
        if (asElement(e.target)?.closest?.(interactiveSel)) return;
        curWin.startDragging?.().catch(() => {});
      });
      header.addEventListener("dblclick", (e) => {
        if (asElement(e.target)?.hasAttribute("data-tauri-drag-region")) return;
        if (asElement(e.target)?.closest?.(interactiveSel)) return;
        curWin.toggleMaximize?.().catch(() => {});
      });
    }
  }
  initTitlebarChrome();

  event.listen<ImportProgress>("import_scan_progress", (e) => {
    const qid = activeImportScanQueueId;
    if (qid) {
      const st = importScanByQueue.get(qid);
      if (st) {
        st.progress = e.payload;
        if (activeQueue()?.id === qid) renderImportScanBanner(activeQueue());
        syncFooterTasks();
      }
    }
  });
  event.listen<{ active: boolean; job_id: string; file_name: string }>("preview_task_status", (e) => {
    const p = e.payload;
    if (!p) return;
    activePreviewTask = p.active ? p : null;
    chromeState.previewTask = activePreviewTask;
    syncFooterTasks();
    if (!p.active && p.job_id) {
      bumpJobPoster(p.job_id);
    }
  });
  function syncGroupedPosterWarm(): void {
    if (!chromeState.posterWarm) return;
    chromeState.posterWarm = {
      ...chromeState.posterWarm,
      error_jobs: Array.from(posterWarmErrors.entries()),
      done_job_ids: Array.from(posterWarmDoneJobs),
    };
  }
  window.addEventListener("ms-retry-poster", (ev) => {
    const jobId = (ev as CustomEvent<{ jobId?: string }>).detail?.jobId;
    if (!jobId) return;
    posterErrorByJob.delete(jobId);
    posterWarmErrors.delete(jobId);
    posterWarmDoneJobs.delete(jobId);
    syncGroupedPosterWarm();
    void getJobPosterForJob(jobId)
      .then(() => {
        posterWarmDoneJobs.add(jobId);
        bumpJobPoster(jobId);
        syncGroupedPosterWarm();
      })
      .catch((err) => {
        posterWarmErrors.set(jobId, String(err));
        syncGroupedPosterWarm();
      });
  });
  event.listen<{ queue_id: string; done: number; total: number; current_file: string; active: boolean; job_files: [string, string][]; completed_job_id?: string | null; error_job_id?: string | null; error_message?: string | null }>("poster_warm_progress", (e) => {
    const p = e.payload;
    if (!p) return;
    if (p.job_files.length && lastPosterWarmState?.queue_id !== p.queue_id) {
      posterWarmErrors.clear();
      posterWarmDoneJobs.clear();
    }
    if (p.completed_job_id) {
      posterWarmErrors.delete(p.completed_job_id);
      posterWarmDoneJobs.add(p.completed_job_id);
    }
    if (p.error_job_id && p.error_message) {
      posterWarmErrors.set(p.error_job_id, p.error_message);
      posterWarmDoneJobs.delete(p.error_job_id);
    }
    const jobFiles = p.job_files.length ? p.job_files : lastPosterWarmState?.job_files ?? [];
    if (!p.active && p.done >= p.total) {
      for (const [jobId] of jobFiles) {
        if (!posterWarmErrors.has(jobId)) posterWarmDoneJobs.add(jobId);
      }
    }
    if (jobFiles.length) {
      lastPosterWarmState = {
        ...p,
        job_files: jobFiles,
        error_jobs: Array.from(posterWarmErrors.entries()),
        done_job_ids: Array.from(posterWarmDoneJobs),
      };
      chromeState.posterWarm = lastPosterWarmState;
    }
    activePosterWarm = p.active && p.done < p.total ? { ...p, job_files: jobFiles } : null;
    syncFooterTasks();
    const q = activeQueue();
    if (!q || q.id !== p.queue_id) return;
    if (p.completed_job_id) {
      bumpJobPoster(p.completed_job_id);
    }
    if (p.error_job_id && p.error_message) {
      recordJobPosterError(p.error_job_id, p.error_message);
    }
    if (!p.active || p.done >= p.total) {
      posterRev += 1;
      encodeRowsCache = null;
      if (activeMode(q) === "encode" && activeEncodeSubView(q) === "list") {
        renderQueueList(q, activeQueueJobs());
      } else if (activeMode(q) === "explore" && exploreViewMode !== "stats") {
        renderExploreView(q, activeQueueJobs());
      }
    }
  });
  void invoke<{ is_dev_build: boolean; sandbox_enabled: boolean }>("get_dev_sandbox_state")
    .then((st) => {
      settingsView.isDevBuild = st.is_dev_build;
      settingsView.devSandboxEnabled = st.sandbox_enabled;
    })
    .catch(() => {});
  window.addEventListener("ms-settings-dev-sandbox", (ev) => {
    const enabled = Boolean((ev as CustomEvent<{ enabled: boolean }>).detail?.enabled);
    void invoke<{ is_dev_build: boolean; sandbox_enabled: boolean }>("set_dev_sandbox_enabled", { enabled })
      .then((st) => {
        settingsView.isDevBuild = st.is_dev_build;
        settingsView.devSandboxEnabled = st.sandbox_enabled;
        showToast(
          st.sandbox_enabled
            ? "Sandbox Mode enabled (Dev) — restricted to isolated dev catalog."
            : "Sandbox Mode disabled (Dev) — external local file & folder access is now allowed.",
          st.sandbox_enabled ? "info" : "ok",
        );
      })
      .catch((err) => showToast(String(err), "warn"));
  });
  window.addEventListener("ms-settings-show-inline-preview", (ev) => {
    const enabled = (ev as CustomEvent<{ enabled: boolean }>).detail?.enabled !== false;
    if (!enabled) {
      lastWarmedPosterTabSig = "";
      activePosterWarm = null;
      activePreviewTask = null;
      posterWarmErrors.clear();
      chromeState.posterWarm = null;
      chromeState.previewTask = null;
      void invoke("stop_tab_poster_warm").catch(() => {});
    } else {
      triggerBackgroundPosterWarm(activeQueue(), activeQueueJobs());
    }
    renderSidebar();
    syncFooterTasks();
  });
  event.listen<StatsProgress>("probe_stats_progress", (e) => {
    const p = e.payload;
    if (!p || !p.queue_id) return;
    const finished = p.done >= p.total;
    if (finished) {
      statsProgressByQueue.delete(p.queue_id);
      const staleBuf = bgBuffersByQueue.get(p.queue_id);
      if (staleBuf) {
        const hasUnprobed = Array.from(staleBuf.jobsById.values()).some(
          (j) => !j.probe && !j.error_message && !j.source_path?.startsWith("mock://")
        );
        if (hasUnprobed) {
          staleBuf.cancelled = true;
          bgBuffersByQueue.delete(p.queue_id);
        }
      }
    } else {
      statsProgressByQueue.set(p.queue_id, p);
    }
    if (activeQueue()?.id === p.queue_id) {
      renderLineageBar();
      if (finished) {
        scheduleRefreshSnapshot(80);
      }
    }
    syncFooterTasks();
  });
  event.listen<{ queue_id: string; root_path: string | null; dirs_checked: number; percent: number; current_dir: string; active: boolean }>("rescan_progress", (e) => {
    const p = e.payload;
    if (!p || !p.queue_id) return;
    const key = p.root_path ? `${p.queue_id}::${p.root_path}` : p.queue_id;
    if (!p.active) {
      rescanProgressByKey.delete(key);
    } else {
      rescanProgressByKey.set(key, p);
    }
    if (activeQueue()?.id === p.queue_id) renderLineageBar();
    syncFooterTasks();
  });
  event.listen<{ job: JobRecord }>("job_stats_updated", (e) => {
    const updatedJob = e.payload?.job;
    if (!updatedJob || !snapshot) return;
    patchSingleEncodeRowStats(updatedJob);
  });
  function formatModelDownloadMeta(p: SettingsModelDownloadProgress): string {
    const filePart = p.file_count > 1 ? `${p.file_label} (${p.file_index}/${p.file_count})` : p.file_label;
    const bytesPart = p.total_bytes ? `${fmtBytes(p.downloaded_bytes)} / ${fmtBytes(p.total_bytes)}` : fmtBytes(p.downloaded_bytes);
    return `${filePart} · ${bytesPart}`;
  }

  function renderSideModelDownloadBtnHtml(
    btnId: string,
    kind: string,
    downloading: boolean,
    idleLabel: string,
    activeLabel: string,
    prog: SettingsModelDownloadProgress | null,
  ): string {
    if (!downloading) {
      return `<button type="button" id="${btnId}" class="btn btn-sm btn-primary">${escapeHtml(idleLabel)}</button>`;
    }
    const meta = prog ? formatModelDownloadMeta(prog) : "Starting download…";
    const pctText = prog?.percent != null ? `${prog.percent.toFixed(0)}%` : "…";
    const widthPct = prog?.percent != null ? Math.max(3, Math.min(100, prog.percent)).toFixed(1) : "12";
    return `
      <div id="side-dl-prog-${kind}">
        <button type="button" id="${btnId}" class="btn btn-sm btn-dl-progress" style="width:100%;" disabled>
          <span data-dl-fill class="btn-dl-progress-fill" style="width:${widthPct}%;"></span>
          <span class="btn-dl-progress-label">${escapeHtml(activeLabel)}</span>
          <span data-dl-pct class="btn-dl-progress-pct mono">${pctText}</span>
        </button>
        <div data-dl-meta class="btn-dl-progress-meta">${escapeHtml(meta)}</div>
      </div>
    `;
  }

  function patchSideModelDownloadProgressDom(kind: string, prog: SettingsModelDownloadProgress | null): void {
    const host = document.getElementById(`side-dl-prog-${kind}`);
    if (!host) return;
    if (!prog || !prog.active) return;
    const metaEl = host.querySelector("[data-dl-meta]");
    if (metaEl) metaEl.textContent = formatModelDownloadMeta(prog);
    const pctEl = host.querySelector("[data-dl-pct]");
    if (pctEl) pctEl.textContent = prog.percent != null ? `${prog.percent.toFixed(0)}%` : "…";
    const fillEl = host.querySelector("[data-dl-fill]") as HTMLElement | null;
    if (fillEl) {
      const widthPct = prog.percent != null ? Math.max(3, Math.min(100, prog.percent)).toFixed(1) : "12";
      fillEl.style.width = `${widthPct}%`;
    }
  }

  function formatExtractSpeed(rate: number): string {
    if (!(rate > 0)) return "";
    return rate >= 1 ? `${rate.toFixed(1)} files/s` : `${(rate * 60).toFixed(1)} files/min`;
  }

  function formatExtractEta(secs: number): string {
    const s = Math.max(0, Math.round(secs));
    if (s >= 3600) return `ETA ${Math.floor(s / 3600)}h ${String(Math.floor((s % 3600) / 60)).padStart(2, "0")}m`;
    if (s >= 60) return `ETA ${Math.floor(s / 60)}m ${String(s % 60).padStart(2, "0")}s`;
    return `ETA ${s}s`;
  }

  function renderTabTagExtractProgressBannerHtml(p: TabTagExtractProgress | null): string {
    const pct = p?.total ? Math.max(2, Math.min(100, p.percent || 0)) : 5;
    const countStr = p?.total ? `${p.done.toLocaleString()}/${p.total.toLocaleString()}` : "";
    const spd = p?.speed_per_sec ? formatExtractSpeed(p.speed_per_sec) : "";
    const eta = p?.eta_secs != null ? formatExtractEta(p.eta_secs) : "";
    const metaParts = [countStr, spd, eta].filter(Boolean).join(" · ");
    const feed = p?.feed || [];
    return `
      <div id="org-tag-extract-banner" class="setup-card" style="border-color:var(--accent-border, var(--accent));">
        <div class="setup-row-between" style="gap:8px;">
          <strong style="font-size:12px;">Extracting AI Tags &amp; Watermarks</strong>
          <span class="mono" style="font-size:11px;color:var(--muted);">
            <span data-te-meta>${escapeHtml(metaParts)}</span>
            <strong data-te-pct style="color:var(--accent);margin-left:6px;">${Math.round(pct)}%</strong>
          </span>
        </div>
        <div class="update-progress-track" style="margin-top:6px;"><div data-te-fill class="update-progress-fill" style="width:${pct.toFixed(1)}%;"></div></div>
        <div data-te-file class="muted truncate" style="font-size:11px;margin-top:5px;">${escapeHtml(p?.current_file || "Preparing files…")}</div>
        <div data-te-feed style="margin-top:6px;display:flex;flex-direction:column;gap:4px;${feed.length ? "border-top:1px solid var(--border);padding-top:6px;" : "display:none;"}">
          ${feed.slice(0, 5).map((item) => `
            <div style="display:flex;align-items:center;justify-content:space-between;gap:8px;font-size:11px;">
              <span class="muted truncate" style="min-width:0;flex:1;">${escapeHtml(item.file)}</span>
              <span style="display:flex;gap:4px;flex-wrap:wrap;justify-content:flex-end;flex-shrink:0;">
                ${item.tags.length ? item.tags.slice(0, 5).map((t) => `<span class="tag-chip" style="font-size:10px;padding:1px 6px;">${escapeHtml(t)}</span>`).join("") : `<span class="muted" style="font-size:10px;">No tags</span>`}
              </span>
            </div>
          `).join("")}
        </div>
      </div>
    `;
  }

  event.listen("snapshot_changed", () => scheduleRefreshSnapshot(180));
  event.listen<TabTagExtractProgress>("tab-tag-extract-progress", (e) => {
    const p = e.payload;
    if (!p?.queue_id) return;
    if (!p.active) {
      tabTagExtractProgressByQueue.delete(p.queue_id);
      syncFooterTasks();
      return;
    }
    const prev = tabTagExtractProgressByQueue.get(p.queue_id);
    const feed = prev ? [...prev.feed] : [];
    let addedTags = false;
    if (p.recent_file) {
      const tags = Array.isArray(p.recent_tags) ? p.recent_tags : [];
      feed.unshift({ file: p.recent_file, tags });
      if (feed.length > 6) feed.length = 6;
      addedTags = tags.length > 0;
    }
    const next: TabTagExtractProgress = { ...p, feed };
    tabTagExtractProgressByQueue.set(p.queue_id, next);
    syncFooterTasks();
    const aq = activeQueue();
    if (aq && aq.id === p.queue_id && activeMode(aq) === "organize" && organizeSideTab === "watermarks") {
      const banner = document.getElementById("org-tag-extract-banner");
      if (banner) {
        const pct = next.total ? Math.max(2, Math.min(100, next.percent || 0)) : 5;
        const countStr = next.total ? `${next.done.toLocaleString()}/${next.total.toLocaleString()}` : "";
        const spd = next.speed_per_sec ? formatExtractSpeed(next.speed_per_sec) : "";
        const eta = next.eta_secs != null ? formatExtractEta(next.eta_secs) : "";
        const metaEl = banner.querySelector("[data-te-meta]");
        if (metaEl) metaEl.textContent = [countStr, spd, eta].filter(Boolean).join(" · ");
        const pctEl = banner.querySelector("[data-te-pct]");
        if (pctEl) pctEl.textContent = `${Math.round(pct)}%`;
        const fillEl = banner.querySelector("[data-te-fill]") as HTMLElement | null;
        if (fillEl) fillEl.style.width = `${pct.toFixed(1)}%`;
        const fileEl = banner.querySelector("[data-te-file]");
        if (fileEl) fileEl.textContent = next.current_file || "";
        const feedEl = banner.querySelector("[data-te-feed]") as HTMLElement | null;
        if (feedEl && feed.length > 0) {
          feedEl.style.display = "flex";
          feedEl.style.borderTop = "1px solid var(--border)";
          feedEl.style.paddingTop = "6px";
          feedEl.innerHTML = feed.slice(0, 5).map((item) => `
            <div style="display:flex;align-items:center;justify-content:space-between;gap:8px;font-size:11px;">
              <span class="muted truncate" style="min-width:0;flex:1;">${escapeHtml(item.file)}</span>
              <span style="display:flex;gap:4px;flex-wrap:wrap;justify-content:flex-end;flex-shrink:0;">
                ${item.tags.length ? item.tags.slice(0, 5).map((t) => `<span class="tag-chip" style="font-size:10px;padding:1px 6px;">${escapeHtml(t)}</span>`).join("") : `<span class="muted" style="font-size:10px;">No tags</span>`}
              </span>
            </div>
          `).join("");
        }
      }
      const nowMs = Date.now();
      if (addedTags && nowMs - lastLiveTagOverviewRefreshMs >= 1500) {
        lastLiveTagOverviewRefreshMs = nowMs;
        void loadOrganizeOverview(p.queue_id, true);
      }
    }
  });
  event.listen<SettingsModelDownloadProgress>("model-download-progress", (e) => {
    const p = e.payload;
    if (!p?.kind) return;
    const val = p.active ? p : null;
    if (p.kind === "ocr") {
      updateSettingsView({ ocrDownloadProgress: val });
    } else if (p.kind === "vision") {
      updateSettingsView({ visionDownloadProgress: val });
    } else if (p.kind === "face") {
      updateSettingsView({ faceDownloadProgress: val });
    }
    if (
      p.kind === "ffmpeg"
      || p.kind === "exiftool"
      || p.kind === "par2"
      || p.kind === "required"
      || p.kind === "all_missing"
    ) {
      updateSettingsView({ resourceDownloadProgress: val });
      const dlEl = document.getElementById("tools-modal-dl-status");
      if (dlEl && p.active) {
        const pct = p.percent != null ? `${p.percent.toFixed(0)}%` : "…";
        dlEl.textContent = `Downloading: ${p.file_label} (${pct})`;
      }
    }
    patchSideModelDownloadProgressDom(p.kind, val);
    syncFooterTasks();
  });
  function updateTabProgressState(prog: JobProgressEvent) {
    if (!prog?.queue_id || !snapshot) return;
    const tab = chromeState.tabs.find((item) => item.id === prog.queue_id);
    if (!tab || tab.progress === null) return;
    const q = snapshot.queues.find((queue) => queue.id === prog.queue_id);
    if (!q) return;
    const jobs = snapshot.jobs.filter((job) => job.queue_id === q.id);
    tab.progress = computeTabTotalProgressPct(q, jobs, prog);
    syncTaskbarProgress();
  }

  event.listen<JobProgressEvent>("job_progress", (e) => {
    if (!snapshot || !e.payload) return;
    snapshot.active_progress = e.payload;
    const list = Array.isArray(snapshot.active_progresses) ? [...snapshot.active_progresses] : [];
    const idx = list.findIndex((p) => p.job_id === e.payload.job_id);
    if (idx >= 0) list[idx] = e.payload;
    else list.push(e.payload);
    snapshot.active_progresses = list;
    recordLiveSpeedPoint(e.payload);
    updateTabProgressState(e.payload);
    syncFooterTasks();
    const body = chromeState.modal?.body;
    if (body && "kind" in body && body.kind === "live" && body.jobId === e.payload.job_id) {
      body.progress = e.payload;
    }
    const aq = activeQueue();
    if (aq && activeMode(aq) === "encode") {
      if (activeEncodeSubView(aq) === "queue" && e.payload?.queue_id === aq.id) {
        updateQueuePageProgressDom(e.payload);
      } else if (activeEncodeSubView(aq) === "list") {
        updateEncodeProgressDom(e.payload);
      }
    }
  });
  event.listen<{ job_id: string; progress: RecoveryProgress }>("repair_progress", (e) => {
    if (e.payload?.job_id && e.payload?.progress) {
      repairLiveProgress.set(e.payload.job_id, e.payload.progress);
      if (activeMode(activeQueue()) === "repair") renderRepairView(activeQueue(), activeQueueJobs());
    }
  });

  // Custom themed dropdowns replacing macOS WKWebView native NSMenu popups
  function initCustomSelects() {
    let openMenu: HTMLElement | null = null;
    let openTriggerBtn: HTMLButtonElement | null = null;

    const closeOpenMenu = () => {
      if (openMenu) {
        openMenu.remove();
        openMenu = null;
      }
      if (openTriggerBtn) {
        openTriggerBtn.classList.remove("open");
        openTriggerBtn.setAttribute("aria-expanded", "false");
        openTriggerBtn = null;
      }
    };

    const nativeValDesc = Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, "value");
    if (nativeValDesc && !HTMLSelectElement.prototype._msPatched) {
      HTMLSelectElement.prototype._msPatched = true;
      Object.defineProperty(HTMLSelectElement.prototype, "value", {
        configurable: true,
        get() { return nativeValDesc.get.call(this); },
        set(v) {
          nativeValDesc.set.call(this, v);
          if (typeof this._msSync === "function") this._msSync();
        },
      });
      const nativeIdxDesc = Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, "selectedIndex");
      if (nativeIdxDesc) {
        Object.defineProperty(HTMLSelectElement.prototype, "selectedIndex", {
          configurable: true,
          get() { return nativeIdxDesc.get.call(this); },
          set(v) {
            nativeIdxDesc.set.call(this, v);
            if (typeof this._msSync === "function") this._msSync();
          },
        });
      }
    }

    const enhance = (sel: HTMLSelectElement) => {
      if (!sel || sel.dataset.msEnhanced === "1" || sel.multiple || (sel.size && sel.size > 1)) return;
      if (sel.classList.contains("hidden")) return;
      sel.dataset.msEnhanced = "1";

      const isFull = sel.classList.contains("full-input") || sel.style.width === "100%";
      const wrap = document.createElement("div");
      wrap.className = "ms-select-wrap" + (isFull ? " ms-full" : "");
      if (sel.style.width && !isFull) wrap.style.width = sel.style.width;
      if (sel.style.minWidth) wrap.style.minWidth = sel.style.minWidth;

      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "ms-select-btn";
      btn.setAttribute("aria-haspopup", "listbox");
      btn.setAttribute("aria-expanded", "false");
      if (sel.title) btn.title = sel.title;

      const lbl = document.createElement("span");
      lbl.className = "ms-select-label";
      btn.appendChild(lbl);
      btn.insertAdjacentHTML("beforeend", `<svg class="ms-select-chev" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="m6 9 6 6 6-6"/></svg>`);

      const sync = () => {
        const chosen = sel.options[sel.selectedIndex] || sel.options[0];
        lbl.textContent = chosen ? chosen.textContent : "—";
        btn.disabled = Boolean(sel.disabled);
        wrap.classList.toggle("hidden", sel.classList.contains("hidden"));
      };
      sel._msSync = sync;

      sel.parentNode.insertBefore(wrap, sel);
      wrap.appendChild(btn);
      wrap.appendChild(sel);
      sel.classList.add("ms-select-native-hidden");
      sync();

      sel.addEventListener("change", sync);
      const optObs = new MutationObserver(sync);
      optObs.observe(sel, { childList: true, subtree: true, characterData: true, attributes: true, attributeFilter: ["disabled", "class"] });

      btn.addEventListener("click", (ev) => {
        ev.stopPropagation();
        if (btn.disabled) return;
        const wasSame = openTriggerBtn === btn;
        closeOpenMenu();
        if (wasSame) return;

        const rect = btn.getBoundingClientRect();
        const menu = document.createElement("div");
        menu.className = "ms-select-menu";
        menu.setAttribute("role", "listbox");

        Array.from(sel.options).forEach((opt) => {
          const item = document.createElement("button");
          item.type = "button";
          item.className = "ms-select-opt" + (opt.value === sel.value ? " active" : "");
          item.disabled = Boolean(opt.disabled);
          item.setAttribute("role", "option");
          item.setAttribute("aria-selected", opt.value === sel.value ? "true" : "false");
          item.innerHTML = `<span class="truncate">${escapeHtml(opt.textContent)}</span>${opt.value === sel.value ? `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"><polyline points="20 6 9 17 4 12"/></svg>` : ""}`;
          item.addEventListener("click", (e) => {
            e.stopPropagation();
            if (opt.disabled) return;
            const changed = sel.value !== opt.value;
            sel.value = opt.value;
            closeOpenMenu();
            if (changed) sel.dispatchEvent(new Event("change", { bubbles: true }));
          });
          menu.appendChild(item);
        });

        document.body.appendChild(menu);
        menu.style.minWidth = `${Math.max(rect.width, 150)}px`;
        const mRect = menu.getBoundingClientRect();
        const spaceBelow = window.innerHeight - rect.bottom - 8;
        const top = (spaceBelow >= mRect.height || spaceBelow >= rect.top)
          ? Math.min(window.innerHeight - mRect.height - 8, rect.bottom + 4)
          : Math.max(8, rect.top - mRect.height - 4);
        const left = Math.min(Math.max(8, rect.left), window.innerWidth - mRect.width - 8);
        menu.style.top = `${top}px`;
        menu.style.left = `${left}px`;

        btn.classList.add("open");
        btn.setAttribute("aria-expanded", "true");
        openMenu = menu;
        openTriggerBtn = btn;
      });
    };

    document.addEventListener("click", closeOpenMenu);
    window.addEventListener("resize", closeOpenMenu);
    document.addEventListener("keydown", (e) => {
      if (e.key === "Escape") closeOpenMenu();
    });

    document.querySelectorAll("select").forEach(enhance);
    const rootObs = new MutationObserver((muts) => {
      for (const m of muts) {
        for (const node of m.addedNodes) {
          if (node instanceof HTMLSelectElement) enhance(node);
          else if (node instanceof Element) node.querySelectorAll("select").forEach(enhance);
        }
      }
    });
    rootObs.observe(document.body, { childList: true, subtree: true });
  }

  function initWorkspacePointerGuard() {
    const wsEl = $("workspace");
    if (!wsEl || wsEl.dataset.pointerGuardBound) return;
    wsEl.dataset.pointerGuardBound = "1";
    wsEl.addEventListener("mousedown", () => { isWorkspacePointerDown = true; });
    window.addEventListener("mouseup", () => {
      if (!isWorkspacePointerDown) return;
      isWorkspacePointerDown = false;
      // Delay deferred full redraws past the synchronous post-mouseup click dispatch.
      setTimeout(() => {
        if (isWorkspacePointerDown) return;
        if (!queryHtml(document, ".stats-graph-wrap:hover")) isChartInteracting = false;
        flushDeferredRender();
        flushDeferredStatsRedraw();
      }, 30);
    });
    window.addEventListener("blur", () => {
      isWorkspacePointerDown = false;
      isTableHeaderInteracting = false;
      isColResizing = false;
      isChartInteracting = false;
      flushDeferredRender();
      flushDeferredStatsRedraw();
    });
  }

  initWorkspacePointerGuard();
  initCustomSelects();
  refreshSnapshot();
}
