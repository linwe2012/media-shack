import { hydrateTablePreferencesFromDb, newQueueRowsView, removeTablePreferences, setTablePreference, setTablePreferenceSaver, tablePreference } from "./table-views";
import { dequeueWithProgress } from "./controllers/output-removal";
import { withQueueLaunch } from "./controllers/enqueue-result";
import { createLatestWrite, queueSnapshotDisposition } from "./controllers/latest-write";
import { isCustomRecipe } from "./setup/recipe";
import type { QueueSettingsPatch } from "./setup/setup-types";
import { asElement, controlChecked, controlValue } from "./dom-controls";
import type { BatchResolveResult, CleanupCandidate, DedupeProgress, FileBatchProgress, ImportProgress, ImportSession, ImportScanResult, MoveByTagResult, ReviewResult, StagedOutputInfo, StartQueueResponse, StatsProgress, TrashBatchResult, TrashPreviewPlan } from "./file-commands";
import type { FrameComparison } from "./preview/preview-types";
import type { EncodeRecipe, RecoveryProgress, TabDedupeGroup } from "./app-domain";
import { MODES as MODE_META, type WorkspaceMode } from "./chrome/modes";
import { chromeState, defaultActions, desktopFileDialog, reportWorkspaceRefreshIssue, showToast, type ModalBody, type ModalButton } from "./chrome/chrome.svelte";
import { emitAppEvent, onAppEvent } from "./chrome/events";
import { settingsView, updateSettingsView, type SettingsModelDownloadProgress, type TagSuggestionRecord } from "./settings-view.svelte";
import { encodingProgressPct, formatBytes as fmtBytes, formatDuration as fmtDuration } from "./format-media";
import type { AppSnapshot, QueueTab, JobRecord, JobProgressEvent, SpeedSample, PreflightReport, CommandArgs, JobDecision, TabOrganizeOverview, OutputConfig, VolumeSpaceInfo, TabWorkspaceMeta, TabJobsPage, TabDedupePage, JobListRow, TabJobRowsPage } from "./app-domain";
import { encodeState, type ColFilterPopoverView } from './encode/encode-state.svelte';
import { queuePageState } from './encode/queue-page-state.svelte';
import { beginDrag, endDrag, inspectDrag, takeDrag, type WorkspaceDrag } from './edit/workspace-drag';
import { editWorkspaceState, isM3u8Path, type EditStep, type VideoOpProgress } from './edit/edit-workspace.svelte';
import {
  activatePlaygroundJobs,
  bindPlaygroundQueue,
  playgroundWorkspaceState,
  recordPlaygroundSession,
  type PlaygroundSession,
} from './playground/playground-workspace.svelte';
import { repairWorkspaceState } from './repair/repair-workspace.svelte';
import { sidebarState } from './sidebar/sidebar-state.svelte';
import { organizeState, type OrganizeLargestEntry, type OrganizePagerView, type OrganizeSentinelView, type OrganizeSideTabId, type OrganizeTagExtractProgress } from './organize/organize-state.svelte';
import type { EncodeQueueRow, EncodeQueueSurfaceState } from './encode-queue-types';
import { tasksView } from './tasks-view.svelte';
import type { QueuePageGroupSummary, QueuePageRow, QueuePageViewState, QueuePageVisibleCols } from './queue-page-types';
import type {
  AppContext,
  BgTabBuffer,
  EncodeColumn,
  EncodeFilters,
  EncodeRowsCacheEntry,
  EncodeTableCols,
  OrganizeSideTab,
  PagedDedupeCache,
  PagedJobsCache,
  RescanProgressState,
  TabDriveStatus,
  TabTagExtractProgress,
  TextFilterRule,
} from "./controllers/context";
import {
  activeMode,
  defaultOutputConfig,
  deletableOutputBytes,
  errorGroupKey,
  escapeHtml,
  fmtEncodeTime,
  fmtRatio,
  isEncodeSelectableJob,
  isImagePath,
  isJobOutputLargerThanOriginal,
  isModernCodec,
  isPublishRecoverableJob,
  isQueuedJob,
  isRecord,
  jobFileName,
  jobHasDeletableOutput,
  jobVideoInfo,
  knownJobOutputBytes,
  statusBadgeClass,
  statusLabel,
  toByteArray,
} from "./controllers/helpers";
import { createEncodeController } from "./controllers/encode";
import { createImportController } from "./controllers/import";
import { createModalsController } from "./controllers/modals";
import { catalogDuplicateBadge, createOrganizeController } from "./controllers/organize";
import { createPreviewController } from "./controllers/preview";
import { createQueuePageController } from "./controllers/queue-page";
import { createRepairController, hasRepairOutput, type RepairRun } from "./controllers/repair";
import { createSidebarController } from "./controllers/sidebar";
import { createStatsController } from "./controllers/stats";

export function startApp() {
  const { core, event, window: tauriWindow } = window.__TAURI__;
  const dialog = desktopFileDialog();
  const invoke = core.invoke;
  function $<T extends HTMLElement = HTMLElement>(id: string): T | null {
    return document.getElementById(id) as T | null;
  }
  const queryHtml = <T extends HTMLElement = HTMLElement>(root: ParentNode, selector: string): T | null =>
    root.querySelector(selector) as T | null;
  const queryHtmlAll = <T extends HTMLElement = HTMLElement>(root: ParentNode, selector: string): NodeListOf<T> =>
    root.querySelectorAll(selector) as NodeListOf<T>;
  const removePendingJobs = (args: CommandArgs["remove_pending_jobs"]): Promise<void> =>
    runJobBatches("Removing from tab", args.jobIds, (jobIds) => invoke<number>("remove_pending_jobs", { jobIds }));
  const deleteQueueTab = async (args: CommandArgs["delete_queue_tab"]): Promise<void> => {
    await invoke<void>("delete_queue_tab", args);
    forgetTable(args.queueId);
  };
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
  let filterDrawerOpen = false;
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
  let tableOwner: string | null = null;
  setTablePreferenceSaver((payload) => {
    void invoke("save_ui_filters", { section: "table_views", value: payload }).catch(() => {});
  });
  let liveSpeedJobId: string | null = null;
  let liveSpeedHistory: SpeedSample[] = [];
  let telemetryChartMetric = "speed"; // "speed" | "ratio" | "compare"
  let telemetryChartExpanded = false;
  let telemetryDetailsExpanded = false;
  let telemetrySelectedJobId: string | null = null;
  let lastPreflightReport: PreflightReport | null = null;
  let lastPreflightKey = "";
  let preflightTimer: ReturnType<typeof setTimeout> | null = null;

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
  let encodeRowsMountSeq = 0;
  let dedupeAlsoSha256 = true;
  let dedupePerceptual = true;
  const DEFAULT_DEDUPE_PERCEPTUAL_PCT = 88;
  let dedupePerceptualPct = (() => {
    const raw = Number(localStorage.getItem("ms_dedupe_perceptual_pct") ?? DEFAULT_DEDUPE_PERCEPTUAL_PCT);
    return Number.isFinite(raw) ? Math.max(60, Math.min(99, Math.round(raw))) : DEFAULT_DEDUPE_PERCEPTUAL_PCT;
  })();
  const dedupeScanningQueues = new Set<string>();
  const importScanByQueue = new Map<string, ImportSession>();
  type OrganizeSideTab = "largest" | "duplicates" | "watermarks" | "faces" | "folder" | "library" | "catalog_dups" | "batch" | "catalog_people" | "integrity" | "tasks";
  let organizeSideTab: OrganizeSideTab = "largest";
  let organizeSidebarCollapsed = (() => {
    try { return localStorage.getItem("ms_org_sidebar_collapsed") === "1"; } catch { return false; }
  })();
  let activeEmbeddedTool: OrganizeSideTab | null = null;
  let organizeOverview: TabOrganizeOverview | null = null;
  let organizeOverviewQueueId: string | null = null;
  let orgPageByTab: Record<string, number> = { largest: 0, duplicates: 0, watermarks: 0 };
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
  let restoreVersion = 0;
  let isRestoringScroll = false;
  let scrollTrackerBound = false;

  function currentScrollKey(q: QueueTab | null): string | null {
    if (!q) return null;
    const mode = activeMode(q);
    if (mode === "encode") {
      const view = activeEncodeSubView(q);
      return `${q.id}:encode:${view === "list" ? encodeViewMode : view}`;
    }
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
    if (key && (key.endsWith(":encode:list") || key.endsWith(":encode:gallery"))) {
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
          if (!isRestoringScroll && lastScrollKey && !(lastScrollKey.endsWith(":encode:list") || lastScrollKey.endsWith(":encode:gallery")) && !lastScrollKey.endsWith(":encode:queue")) {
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
          if (!isRestoringScroll && lastScrollKey && (lastScrollKey.endsWith(":encode:list") || lastScrollKey.endsWith(":encode:gallery"))) {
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
    const version = ++restoreVersion;
    lastScrollKey = nextKey;
    const targetTop = scrollPosBySubtab.get(nextKey) ?? 0;
    const el0 = getScrollContainerForKey(nextKey);
    if (!el0) { isRestoringScroll = false; return; }
    isRestoringScroll = true;
    el0.scrollTop = targetTop;
    scheduleVirtualWindowRender(true);
    requestAnimationFrame(() => {
      if (version !== restoreVersion || lastScrollKey !== nextKey) return;
      const el1 = getScrollContainerForKey(nextKey);
      if (el1 && lastScrollKey === nextKey) el1.scrollTop = targetTop;
      scheduleVirtualWindowRender(true);
      requestAnimationFrame(() => {
        if (version !== restoreVersion || lastScrollKey !== nextKey) return;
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
      cleanup_outcome: r.cleanup_outcome ?? "none",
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
          && prev.cleanup_outcome === fresh.cleanup_outcome
          && prev.source_path === fresh.source_path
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
          && prev.cleanup_outcome === fresh.cleanup_outcome
          && prev.source_path === fresh.source_path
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
    const isEncodeList = activeMode(q) === "encode" && activeEncodeSubView(q) === "list";
    const jobsLoading = !buf.jobsDone
      && buf.jobsLoadedCount < buf.totalCount
      && (buf.jobsInFlightOffsets.size > 0 || (buf.running && !isEncodeList));
    if (jobsLoading) {
      return `Loading ${buf.jobsLoadedCount.toLocaleString()} / ${buf.totalCount.toLocaleString()} items…`;
    }
    if (activeMode(q) === "organize" && buf.running && !buf.dedupeDone && buf.dedupeGroups.length < buf.totalDedupeGroups) {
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
    if (encodeState.loadMore) {
      encodeState.loadMore.bgMetaText = buf.jobsDone
        ? `All ${buf.jobsLoadedCount.toLocaleString()} cached in memory`
        : buf.running || buf.jobsInFlightOffsets.size > 0
          ? `Loading in background: ${buf.jobsLoadedCount.toLocaleString()} / ${buf.totalCount.toLocaleString()}`
          : `Loads as you scroll · ${buf.jobsLoadedCount.toLocaleString()} of ${buf.totalCount.toLocaleString()} cached`;
    }
    if (organizeState.activeSubtab === "duplicates") {
      organizeState.bgMetaText = buf.dedupeDone
        ? `All ${buf.dedupeGroups.length.toLocaleString()} cached in memory`
        : `Loading in background: ${buf.dedupeGroups.length.toLocaleString()} / ${buf.totalDedupeGroups.toLocaleString()}`;
    } else if (organizeState.activeSubtab === "watermarks" || organizeState.activeSubtab === "largest") {
      organizeState.bgMetaText = buf.jobsDone
        ? `All ${buf.jobsLoadedCount.toLocaleString()} cached in memory`
        : `Loading in background: ${buf.jobsLoadedCount.toLocaleString()} / ${buf.totalCount.toLocaleString()}`;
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
      updateBgLoadingIndicator();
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
          updateBgLoadingIndicator();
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
      const queueTab = snapshot?.queues.find((q) => q.id === buf.queueId) ?? null;
      const deferEncodeRows = Boolean(
        queueTab && activeMode(queueTab) === "encode" && activeEncodeSubView(queueTab) === "list",
      );
      const batchSize = 5000;
      const visiblePageSize = 500;
      let cursor = 0;
      while (!deferEncodeRows && !buf.cancelled && !buf.jobsDone && cursor < buf.totalCount) {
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
        let nextCursor = cursor;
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
          if (page.queue_id !== buf.queueId || page.offset !== cursor || page.total_count !== buf.totalCount ||
              !page.items.length || page.items.some((item) => item.queue_id !== buf.queueId)) {
            throw new Error("The file list changed. Reload this tab to continue.");
          }
          nextCursor = cursor + page.items.length;
          storeJobRowsPageInBuffer(buf, cursor, page);
          updateBgLoadingIndicator();
          if (lastEncodeVirtualRange && lastEncodeVirtualRange.queueId === buf.queueId && cursor < lastEncodeVirtualRange.end && batchEnd > lastEncodeVirtualRange.start) {
            scheduleVirtualWindowRender(true);
          }

        } finally {
          for (const p of claimedOffsets) buf.jobsInFlightOffsets.delete(p);
        }
        cursor = nextCursor;
        if (!buf.jobsDone && !buf.cancelled) {
          await new Promise((r) => setTimeout(r, 15));
        }
      }
      if (!buf.cancelled && buf.jobsLoadedCount >= buf.totalCount) {
        buf.jobsDone = true;
      }
      if (!buf.cancelled && buf.jobsDone) {
        const aq = activeQueue();
        if (aq && aq.id === buf.queueId && activeMode(aq) === "encode" && activeEncodeSubView(aq) === "queue") {
          renderTabQueueView(aq, getLoadedJobsFromBuffer(buf));
        }
        if (aq && aq.id === buf.queueId && activeMode(aq) === "explore") {
          renderExploreView(aq, activeQueueJobs());
        }
        if (aq && aq.id === buf.queueId && activeMode(aq) === "repair") {
          renderRepairView(aq, activeQueueJobs());
        }
        if (aq && aq.id === buf.queueId) renderActionBar();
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
    const encodePageCache = pagedJobsByKey.get(`encode:${qId}`);
    if (encodePageCache?.search) pagedJobsByKey.delete(`encode:${qId}`);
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

    // The snapshot appends queued rows after its first 200 ordered jobs.
    // They are valid by ID, but are not the next positions in the list.
    const prefix = snapshot.jobs_paged ? Math.min(200, snapJobs.length) : snapJobs.length;
    let buf = bgBuffersByQueue.get(qId);
    if (buf && !buf.cancelled && buf.totalCount === totalCount && buf.totalBytes === totalBytes) {
      for (let i = 0; i < snapJobs.length; i++) {
        const j = snapJobs[i];
        const existing = buf.jobsById.get(j.id) as LightweightJobRecord | undefined;
        if (existing) {
          Object.assign(existing, j);
          delete existing._lightweight;
        } else {
          if (i < prefix && i < buf.totalCount && buf.jobsSlots[i] === undefined) {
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
      for (let i = 0; i < prefix && i < totalCount; i++) {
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
        jobsLoadedCount: Math.min(prefix, totalCount),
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
        jobsDone: prefix >= totalCount,
        dedupeDone: dedupeCopy.length >= totalDedupeGroups,
        running: false,
        cancelled: false,
      };
      bgBuffersByQueue.set(qId, buf);
      lastEncodeVirtualRange = null;
      lastOrgLargestVirtualRange = null;
    }
    updateBgLoadingIndicator();
    const activeQ = activeQueue();
    const deferEncodeRows = Boolean(
      activeQ?.id === buf.queueId && activeMode(activeQ) === "encode" && activeEncodeSubView(activeQ) === "list",
    );
    const shouldPrefetchDedupe = activeQ?.id === buf.queueId && activeMode(activeQ) === "organize";
    if (!buf.running && ((!deferEncodeRows && !buf.jobsDone) || (shouldPrefetchDedupe && !buf.dedupeDone))) {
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
  const tagSuggestingQueues = new Map<string, { label: string; stopping: boolean; percent: number | null }>();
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

  let expandedJobIds = new Set<string>();
  const checkedJobIds = new Set<string>();
  let lastEncodeCheckedId: string | null = null;
  const lastOrgCheckedIdByQueue = new Map<string, string>();
  let checkedJobsLoadedQueueId: string | null = null;
  let queueCheckedIds = new Set<string>();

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

  function canStartWaitingJobs(q: QueueTab | null, jobs: JobRecord[]): boolean {
    // Snapshots include every pending queue job even when the Video List is paged.
    return Boolean(q && (hasPausedWaitingJobs(q, jobs) ||
      (!q.is_running && jobs.some((j) => ["ready", "queued"].includes(j.status)))));
  }

  async function resumeQueueWithConsent(q: QueueTab) {
    const queueId = q.id;
    await withQueueLaunch("Checking waiting jobs and output paths…", async () => {
      const resp = await invoke<StartQueueResponse>("start_queue", { queueId, consentConfirmed: null });
      if (resp?.requires_cleanup_consent) {
        if (chromeState.modal) throw new Error("Cleanup approval needed. Return to the queue to review it.");
        openResumeQueueConsentModal(queueId, resp);
      }
    });
  }
  const encodeSubViewByTab = new Map<string, "list" | "stats" | "queue">();
  let exploreViewMode: "list" | "gallery" | "stats" = localStorage.getItem("ms_explore_view_mode") === "gallery" ? "gallery" : "list";
  let encodeViewMode: "list" | "gallery" = localStorage.getItem("ms_encode_view_mode") === "gallery" ? "gallery" : "list";
  let showEncodePreviewCol: boolean = localStorage.getItem("ms_encode_preview_col") !== "0";
  type EncodeTableCols = { rowNum: boolean; preview: boolean; codec: boolean; res: boolean; duration: boolean; size: boolean; bitrate: boolean; status: boolean };
  function readEncodeColumns(queueId: string | null): EncodeTableCols {
    const defaults: EncodeTableCols = { rowNum: true, preview: showEncodePreviewCol, codec: true, res: true, duration: true, size: true, bitrate: true, status: true };
    try {
      const raw = tablePreference(queueId, "ms_encode_table_cols");
      if (raw) {
        const parsed = JSON.parse(raw);
        return { ...defaults, ...parsed, preview: showEncodePreviewCol };
      }
    } catch {}
    return defaults;
  }
  let encodeTableCols = readEncodeColumns(null);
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
  function readMetricMode(queueId: string | null): "size" | "bitrate" | "duration" | "off" {
    const raw = tablePreference(queueId, "ms_metric_bar_mode");
    return raw === "bitrate" || raw === "duration" || raw === "off" ? raw : "size";
  }
  let metricBarMode = readMetricMode(null);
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
  let queuePageFilter: "all" | "active" | "completed" | "actionable" | "failed" = "all";
  let queuePageActionableSubFilter: "undecided" | "multi_codec" = "undecided";
  let queuePageGroupBySource = false;
  let multiCodecIncludeDecided = true;
  let queuePageSameVideoPath: string | null = null;
  let queuePageHighlightedJobId: string | null = null;
  let queuePageHighlightTimer: ReturnType<typeof setTimeout> | null = null;
  let queuePageRowsQueueId: string | null = null;
  let queuePageRowsColsSig: string | null = null;
  let queuePageRowsMountSeq = 0;
  let qpBatchBusy = false;
  let queuePageVisibleIds = new Set<string>();
  let queuePageAllJobs: JobRecord[] = [];
  function readQueueColumns(queueId: string | null): QueuePageVisibleCols {
    const defaults: QueuePageVisibleCols = { rank: true, recipe: true, source: true, compression: true, bitrate: true, status: true };
    try {
      const raw = tablePreference(queueId, "ms_queue_table_cols");
      if (raw) {
        const parsed = JSON.parse(raw);
        return { ...defaults, ...parsed };
      }
    } catch {}
    return defaults;
  }
  let queueTableCols = readQueueColumns(null);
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
    try { saved = JSON.parse(tablePreference(tableOwner, "ms_queue_col_order") || "null"); } catch {}
    const order = Array.isArray(saved) ? saved.filter((key): key is string => typeof key === "string" && fallback.includes(key)) : [];
    for (const key of fallback) if (!order.includes(key)) order.push(key);
    return order.filter((key) => visible.has(key));
  }

  const ENCODE_COL_DEFAULTS = { chk: 32, rowNum: 38, preview: 84, file: 280, codec: 86, res: 106, duration: 104, size: 74, bitrate: 86, status: 140, actions: 300 };
  const QUEUE_COL_DEFAULTS = { chk: 32, rank: 42, video: 190, recipe: 150, source: 76, compression: 156, bitrate: 136, status: 92, actions: 204 };
  const loadColWidths = <T extends Record<string, number>>(key: string, defs: T): T => {
    try {
      const raw = tablePreference(tableOwner, key);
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
    setTablePreference(tableOwner, key, JSON.stringify(widths));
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
  const legacyEncodeWidths = { ...encodeColWidths };
  const legacyQueueWidths = { ...queueColWidths };
  // Keep only the table's presentation and selection. Media, job indexes,
  // thumbnails and preview caches still belong to their existing shared owners.
  let queueRowsView = newQueueRowsView();
  function captureTableSession() {
    return {
      selectedJobId, lastEncodeCheckedId, expandedJobIds, queueCheckedIds,
      queueRowsView, queuePageSameVideoPath, multiCodecIncludeDecided,
      filterDrawerOpen, organizeSideTab, orgPageByTab, telemetryChartMetric,
      telemetryChartExpanded, telemetryDetailsExpanded, telemetrySelectedJobId,
    };
  }
  const sessions = new Map<string, ReturnType<typeof captureTableSession>>();

  function switchTable(queueId: string) {
    if (tableOwner === queueId) return;
    if (tableOwner && snapshot?.queues.some((queue) => queue.id === tableOwner)) {
      sessions.set(tableOwner, captureTableSession());
    }
    tableOwner = queueId;
    const saved = sessions.get(queueId);
    sessions.delete(queueId);
    selectedJobId = saved?.selectedJobId ?? null;
    lastEncodeCheckedId = saved?.lastEncodeCheckedId ?? null;
    expandedJobIds = saved?.expandedJobIds ?? new Set();
    queueCheckedIds = saved?.queueCheckedIds ?? new Set();
    queueRowsView = saved?.queueRowsView ?? newQueueRowsView();
    queuePageSameVideoPath = saved?.queuePageSameVideoPath ?? null;
    multiCodecIncludeDecided = saved?.multiCodecIncludeDecided ?? true;
    filterDrawerOpen = saved?.filterDrawerOpen ?? (tablePreference(queueId, "ms_filter_drawer_open") === "1");
    if (!encodeSubViewByTab.has(queueId)) {
      const savedSub = tablePreference(queueId, "ms_encode_subview");
      if (savedSub === "queue" || savedSub === "stats") encodeSubViewByTab.set(queueId, savedSub);
    }
    organizeSideTab = saved?.organizeSideTab ?? "largest";
    orgPageByTab = saved?.orgPageByTab ?? { largest: 0, duplicates: 0, watermarks: 0 };
    telemetryChartMetric = saved?.telemetryChartMetric ?? "speed";
    telemetryChartExpanded = saved?.telemetryChartExpanded ?? false;
    telemetryDetailsExpanded = saved?.telemetryDetailsExpanded ?? false;
    telemetrySelectedJobId = saved?.telemetrySelectedJobId ?? null;
    encodeViewMode = tablePreference(queueId, "ms_encode_view_mode") === "gallery" ? "gallery" : "list";
    exploreViewMode = tablePreference(queueId, "ms_explore_view_mode") === "gallery" ? "gallery" : "list";
    showEncodePreviewCol = tablePreference(queueId, "ms_encode_preview_col") !== "0";
    metricBarMode = readMetricMode(queueId);
    encodeTableCols = readEncodeColumns(queueId);
    queueTableCols = readQueueColumns(queueId);
    encodeColWidths = loadColWidths("ms_encode_col_widths_v8", legacyEncodeWidths);
    queueColWidths = loadColWidths("ms_queue_col_widths_v8", legacyQueueWidths);
    syncEncodeColsMenuUi();
    closeColFilterPopover();
  }

  function forgetTable(id: string) {
    sessions.delete(id);
    encodeSubViewByTab.delete(id);
    orgSelectedByQueue.delete(id);
    lastOrgCheckedIdByQueue.delete(id);
    removeTablePreferences(id);
    if (checkedJobsLoadedQueueId === id) checkedJobsLoadedQueueId = null;
    for (const key of scrollPosBySubtab.keys()) {
      if (key.startsWith(id + ":")) scrollPosBySubtab.delete(key);
    }
    encodeCtrl.forgetTabFilters(id);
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
    setTablePreference(q.id, "ms_encode_subview", next);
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
  const repairRuns = new Map<string, RepairRun>();
  const repairLiveProgress = new Map<string, RecoveryProgress>(); // job_id -> progress obj


  // =========================================================================
  // 2. SNAPSHOT & HELPERS
  // =========================================================================
  function activeQueue(): QueueTab | null {
    if (!snapshot) return null;
    return snapshot.queues.find((q) => q.id === snapshot.active_queue_id) || snapshot.queues[0] || null;
  }

  function activeTabMeta(q: QueueTab | null): TabWorkspaceMeta {
    const defaults: TabWorkspaceMeta = {
      resource_source: null, forwarded_from: null, repair_refs: [],
      repair_video_only: false, repair_deep_scan: true, repair_timeout_secs: 300,
    };
    const meta = q && snapshot?.tab_meta?.[q.id];
    return meta ? { ...defaults, ...meta, repair_refs: meta.repair_refs ?? [] } : defaults;
  }

  function activeQueueJobs(): JobRecord[] {
    const q = activeQueue();
    // A background encoding row is not a loaded queue. Never expose partial rows
    // (including keyboard delete targets) while selecting another resource tab.
    if (!q || !snapshot || pendingActiveQueueId === q.id) return [];
    const buf = bgBuffersByQueue.get(q.id);
    if (buf?.jobsDone && !buf.cancelled && (["explore", "repair"].includes(activeMode(q)) ||
        (activeMode(q) === "encode" && activeEncodeSubView(q) === "queue"))) {
      return getLoadedJobsFromBuffer(buf);
    }
    return snapshot.jobs.filter((j) => j.queue_id === q.id);
  }

  function sourceSelection(q: QueueTab): Set<string> | null {
    if (activeMode(q) !== "encode") return null;
    switch (activeEncodeSubView(q)) {
      case "list": return checkedJobIds;
      case "queue": return queueCheckedIds;
      default: return null;
    }
  }

  // Never submit the visible prefix of a virtual table. Read bounded pages, then
  // check the original intent again *before* opening a dialog or mutating anything.
  async function resolveActionJobs(q: QueueTab, ids?: string[]): Promise<JobRecord[] | null> {
    if (!snapshot || pendingActiveQueueId || activeQueue()?.id !== q.id) return null;
    const intent = navigationVersion;
    const mode = activeMode(q);
    const view = activeEncodeSubView(q);
    const platform = currentPlatformView;
    const modal = chromeState.modal;
    const filters = () => JSON.stringify([encodeFilters, [...encodeFilters.selectedCodecs], encodeSort]);
    const filterKey = filters();
    const selection = () => mode === "organize" ? getOrgSelectedSet(q.id) : sourceSelection(q);
    const initial = [...(selection() ?? [])];
    const total = snapshot.tab_job_summaries?.[q.id]?.total_count;
    const requested = ids ? new Set(ids) : null;
    const byId = new Map<string, JobRecord>();
    const rows = snapshot.jobs.filter((job) => job.queue_id === q.id);
    const paged = total != null && (snapshot.jobs_paged || rows.length < total);
    const snapshotIds = new Set(rows.map((row) => row.id));
    const current = () => !pendingActiveQueueId && navigationVersion === intent &&
      activeQueue()?.id === q.id && activeMode(activeQueue()) === mode && activeEncodeSubView(q) === view &&
      platform === currentPlatformView && chromeState.modal === modal;
    const changed = "This list changed. Check your selection and try again.";
    if (chromeState.actionRead) {
      showToast("Still reading files. Finish or cancel that action first.", "info");
      return null;
    }
    let canceled = false;
    const cancel = () => { canceled = true; chromeState.actionRead = null; };
    try {
      if (paged && (!requested || [...requested].some((id) => !snapshotIds.has(id)))) {
        chromeState.actionRead = { label: "Reading files", done: 0, total, cancel };
        for (let offset = 0; offset < total;) {
          const page = await invoke<TabJobRowsPage>("get_tab_job_rows_page", {
            queueId: q.id, sortBy: "position", sortDesc: false, search: null, offset, limit: 1000,
          });
          if (canceled || !current()) return null;
          if (page.queue_id !== q.id || page.offset !== offset || page.total_count !== total ||
              !page.items.length || page.items.length + offset > total) throw new Error(changed);
          for (const row of page.items) {
            if (row.queue_id !== q.id || !row.id || byId.has(row.id)) throw new Error(changed);
            byId.set(row.id, hydrateJobListRow(row));
          }
          offset += page.items.length;
          if (chromeState.actionRead) chromeState.actionRead.done = offset;
          if (offset < total) await new Promise((resolve) => setTimeout(resolve, 0));
          if (canceled || !current()) return null;
        }
        const selected = selection();
        if (filterKey !== filters() || (selected?.size ?? 0) !== initial.length ||
            initial.some((id) => !selected?.has(id)) ||
            snapshot?.tab_job_summaries?.[q.id]?.total_count !== total) throw new Error(changed);
      } else {
        for (const job of rows) byId.set(job.id, job);
        if (!requested && total != null && total !== byId.size) throw new Error(changed);
      }
      if (!requested) return [...byId.values()];
      const chosen: JobRecord[] = [];
      for (const id of requested) {
        const job = byId.get(id);
        if (!job || job.queue_id !== q.id) throw new Error(changed);
        chosen.push(job);
      }
      return chosen;
    } catch (error) {
      if (!canceled && current()) showToast(String(error), "warn");
      return null;
    } finally {
      if (chromeState.actionRead?.cancel === cancel) chromeState.actionRead = null;
    }
  }

  async function requestDeleteSources(q: QueueTab, ids: string[]) {
    const targets = await resolveActionJobs(q, ids);
    if (targets?.length) confirmAndDeleteJobSources(targets);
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

  let snapshotInFlight: Promise<void> | null = null;
  let snapshotPending = false;
  let snapshotDebounceTimer = null;
  let didStartupProbeResume = false;
  let pendingActiveQueueId: string | null = null;
  let pendingActiveMinSeq = 0;
  let queueLoadError: string | null = null;
  let navigationVersion = 0;
  const writeSelection = createLatestWrite();
  const writeMode = createLatestWrite();
  const pendingTabTypeByQueue = new Map<string, { mode: WorkspaceMode; minSeq: number }>();

  function scheduleRefreshSnapshot(delayMs = 180) {
    if (snapshotDebounceTimer) clearTimeout(snapshotDebounceTimer);
    snapshotDebounceTimer = setTimeout(() => {
      snapshotDebounceTimer = null;
      void refreshSnapshot().catch(() => {}); // The workspace or its tab already owns the error.
    }, delayMs);
  }

  function flushDeferredRender() {
    if (!deferredFullRender || isUiInteractionBusy()) return;
    deferredFullRender = false;
    renderAll();
  }

  let snapshotSeq = 0;

  function refreshSnapshot(): Promise<void> {
    if (snapshotInFlight) {
      snapshotPending = true;
      return snapshotInFlight;
    }
    snapshotInFlight = Promise.resolve().then(loadSnapshot);
    return snapshotInFlight;
  }

  async function refreshAfterWrite() {
    // The snapshot already in flight may predate this write.
    if (snapshotInFlight) await snapshotInFlight.catch(() => {});
    await (snapshotInFlight ?? refreshSnapshot());
  }

  async function loadSnapshot() {
    const startedSeq = ++snapshotSeq;
    const tStart = performance.now();
    try {
      const next = await invoke<AppSnapshot>("get_snapshot");
      const selecting = pendingActiveQueueId !== null;
      if (pendingActiveQueueId) {
        // The Rust snapshot carries rows for its own active queue only. Do not
        // relabel an old response with a new queue ID, even on a fast A→B→A.
        const disposition = queueSnapshotDisposition(
          pendingActiveQueueId, pendingActiveMinSeq, startedSeq, next,
        );
        if (disposition === "defer") return;
        if (disposition === "removed") showToast("The selected tab is no longer available.", "warn");
        pendingActiveQueueId = null;
        queueLoadError = null;
      }
      snapshot = next;
      chromeState.workspaceRefreshIssue = null;
      sidebarCtrl.reconcilePendingQueueSettings(snapshot, startedSeq);
      const ipcMs = performance.now() - tStart;
      resetPagedCachesForSnapshot();
      const tRenderStart = performance.now();
      if (pendingTabTypeByQueue.size > 0) {
        for (const qItem of snapshot.queues) {
          const expected = pendingTabTypeByQueue.get(qItem.id);
          if (!expected) continue;
          if (startedSeq >= expected.minSeq && qItem.tab_type === expected.mode) {
            pendingTabTypeByQueue.delete(qItem.id);
          } else {
            qItem.tab_type = expected.mode;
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
      if (tableOwner === activeQForSel?.id && selectedJobId && !snapshot.jobs_paged && !findJobById(selectedJobId, activeQForSel)) {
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
          persistedTabFilters = { ...snapshot.ui_filters.tabs, ...persistedTabFilters };
        }
        if (isRecord(snapshot.ui_filters.table_views)) {
          hydrateTablePreferencesFromDb(snapshot.ui_filters.table_views);
        }
      }
      const qBeforeRender = activeQueue();
      if (qBeforeRender) {
        applySavedTabFilters(qBeforeRender.id);
        syncCheckedJobsForQueue(qBeforeRender.id, jobs);
        if (activeMode(qBeforeRender) === "encode") {
          (encodeCtrl as { pruneFilteredOutCheckedJobs?: (q: QueueTab, jobs: JobRecord[]) => void }).pruneFilteredOutCheckedJobs?.(qBeforeRender, jobs);
        }
      }
      if (!selecting && isUiInteractionBusy()) {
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
    } catch (error) {
      // A failed selection has its own table-local error and Retry. Only an
      // already-open workspace with stale retained data needs a global issue.
      if (snapshot && !pendingActiveQueueId) {
        reportWorkspaceRefreshIssue(error, () => { void refreshSnapshot().catch(() => {}); });
      }
      throw error;
    } finally {
      snapshotInFlight = null;
      if (snapshotPending) {
        snapshotPending = false;
        scheduleRefreshSnapshot(120);
      }
    }
  }

  let orgOverviewInflight: string | null = null;
  let organizeOverviewReqSeq = 0;
  async function loadOrganizeOverview(queueId: string, force = false) {
    if (!queueId) return;
    if (!force && organizeOverviewQueueId === queueId && organizeOverview) return;
    if (orgOverviewInflight === queueId && !force) return;
    orgOverviewInflight = queueId;
    const reqSeq = ++organizeOverviewReqSeq;
    try {
      const ov = await invoke<TabOrganizeOverview>("tab_get_organize_overview", { queueId });
      if (reqSeq !== organizeOverviewReqSeq) return;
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
      if (reqSeq === organizeOverviewReqSeq && orgOverviewInflight === queueId) {
        orgOverviewInflight = null;
      }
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
        progress = chromeState.importScan.percent;
        status = progress === null ? "indeterminate" : "normal";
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
          .map((p) => (p.duration_secs && p.duration_secs > 0 ? encodingProgressPct(p.out_time_secs, p.duration_secs) : null))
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

  async function activateQueueTab(queueId: string, openQueue = false, jobId?: string) {
    const q = snapshot?.queues.find((item) => item.id === queueId);
    if (!q || !snapshot) return;
    const intent = ++navigationVersion;
    if (currentPlatformView !== "transcode") {
      emitAppEvent("ms-request-switch-view", { view: "transcode" });
    }
    const switching = snapshot.active_queue_id !== queueId;
    if (switching || openQueue) saveCurrentSubtabScroll();
    if (openQueue) setActiveEncodeSubView(q, "queue");
    if (switching || pendingActiveQueueId === queueId) {
      queueLoadError = null;
      if (checkedJobsLoadedQueueId) persistCheckedJobsForQueue(checkedJobsLoadedQueueId);
      pendingActiveQueueId = queueId;
      pendingActiveMinSeq = Number.MAX_SAFE_INTEGER;
      snapshot.active_queue_id = queueId;
      resetPagedCachesForSnapshot();
      updateBgLoadingIndicator();
      rebuildSourceLookups();
      applySavedTabFilters(queueId);
      syncCheckedJobsForQueue(queueId, []);
      renderAll();
    } else if (openQueue) {
      renderWorkspace();
      renderActionBar();
      renderTabs();
    } else {
      renderTabs();
    }
    try {
      if (switching || pendingActiveQueueId === queueId) {
        const latest = await writeSelection("active", () => invoke("select_queue_tab", { queueId }));
        if (!latest || intent !== navigationVersion) return;
        pendingActiveMinSeq = snapshotSeq + 1;
        await refreshAfterWrite();
        if (intent === navigationVersion && pendingActiveQueueId === queueId) {
          throw new Error("The selected tab has not finished loading.");
        }
      }
      if (!jobId || intent !== navigationVersion || activeQueue()?.id !== queueId) return;
      const target = activeQueue();
      if (!target || pendingActiveQueueId !== null) return;
      if (activeMode(target) !== "encode") {
        if (!await switchQueueModeOptimistic(target, "encode")) return;
      }
      if (intent !== navigationVersion || activeQueue()?.id !== queueId) return;
      setActiveEncodeSubView(target, "queue");
      selectedJobId = jobId;
      sidebarMode = "job";
      renderWorkspace();
      renderActionBar();
      renderSidebar();
    } catch (error) {
      if (intent !== navigationVersion) return;
      if (pendingActiveQueueId === queueId) {
        // Keep partial/foreign rows inaccessible after a failed write or read.
        // A successful fresh read, a new selection or Retry may clear this state.
        queueLoadError = String(error);
        renderWorkspace();
        return;
      }
      showToast(String(error), "warn");
      void refreshAfterWrite().catch(() => {});
    }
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
      const repairBusy = repairRuns.has(q.id);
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
        select: () => { void activateQueueTab(q.id); },
        openQueue: () => { void activateQueueTab(q.id, true); },
        rename: () => {
          openPromptModal("Rename Resource Tab", "Tab name:", q.name, async (name: string) => {
            await invoke("rename_queue_tab", { queueId: q.id, name });
          });
        },
        close: queues.length > 1 ? () => requestCloseTab(q, count, busy) : undefined,
      };
    });

    chromeState.onReorderTabs = (orderedQueueIds: string[]) => {
      const orderIndex = new Map(orderedQueueIds.map((id, i) => [id, i]));
      chromeState.tabs = [...chromeState.tabs].sort(
        (a, b) => (orderIndex.get(a.id) ?? 9999) - (orderIndex.get(b.id) ?? 9999)
      );
      void invoke("reorder_queue_tabs", { orderedQueueIds }).catch((err) => {
        showToast("Could not reorder tabs: " + String(err), "err");
      });
    };

    chromeState.settings = settingsTabOpen ? {
      active: currentPlatformView === "settings",
      select: () => {
        emitAppEvent("ms-request-switch-view", { view: "settings" });
      },
      close: () => {
        settingsTabOpen = false;
        if (currentPlatformView === "settings") {
          emitAppEvent("ms-request-switch-view", { view: "transcode" });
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
    openModalEl(
      `Delete "${q.name}" tab?`,
      {
        kind: "message",
        paragraphs: [
          {
            segments: [
              { text: `This ${(MODE_META[activeMode(q)] || MODE_META.encode).fullLabel} tab holds ` },
              { text: String(count), bold: true },
              { text: ` item${count === 1 ? "" : "s"}. Deleting the tab removes its workspace list only — your original videos on disk are never touched.` },
            ],
          },
        ],
      },
      [
        { label: "Cancel", cls: "btn", onClick: closeModal },
        {
          label: "Delete Tab",
          cls: "btn btn-danger",
          onClick: async () => {
            closeModal();
            try {
              await deleteQueueTab({ queueId: q.id });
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
    const startWaiting = ready === 0 && probing === 0 && canStartWaitingJobs(q, jobs);
    return {
      addToQueueDisabled: ready === 0,
      startDisabled: ready === 0 && !startWaiting,
      startLabel: ready > 0
        ? `Start (${ready})`
        : probing > 0 ? "Waiting Stats…" : startWaiting && q?.is_paused ? "Resume Queue" : "Start",
    };
  }

  function renderActionBar() {
    const q = activeQueue();
    if (!q || !snapshot) return;
    const mode = activeMode(q);
    const jobs = activeQueueJobs();
    const actions = defaultActions();
    actions.mode = mode;
    actions.deleteCount = sourceSelection(q)?.size ?? null;
    actions.selectMode = (nextMode) => {
      const current = activeQueue();
      if (current?.id === q.id) void switchQueueModeOptimistic(current, nextMode);
    };
    if (pendingActiveQueueId === q.id) {
      if (actions.deleteCount !== null) actions.deleteCount = 0;
      chromeState.actions = actions;
      return;
    }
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
    } else if (mode === "playground") {
      actions.startHidden = true;
      actions.startDisabled = true;
      actions.startLabel = "Playground";
    } else if (mode === "edit") {
      actions.startHidden = true;
      actions.startDisabled = true;
      actions.startLabel = "Edit";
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
      const count = jobs.filter((job) => !hasRepairOutput(repairItems?.[job.id])).length;
      const partial = (snapshot.tab_job_summaries?.[q.id]?.total_count ?? 0) > jobs.length;
      const run = repairRuns.get(q.id);
      actions.startDisabled = Boolean(run) || (!partial && count === 0);
      actions.startLabel = run ? run.diagnosing ? "Diagnosing…" : "Repairing…"
        : partial ? "Repair remaining" : count ? `Repair ${count} Clip${count > 1 ? "s" : ""}`
        : jobs.length ? "All Clips Repaired" : "Add clips to repair";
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

  let editRead = 0;
  async function refreshEdit(queueId: string) {
    const ticket = ++editRead;
    const isCurrent = () => ticket === editRead && activeQueue()?.id === queueId && activeMode(activeQueue()) === "edit";
    try {
      const [paths, steps] = await Promise.all([
        invoke<string[]>("edit_workspace_clips", { queueId }), invoke<EditStep[]>("edit_queue_steps", { queueId }),
      ]);
      if (!isCurrent()) return;
      editWorkspaceState.jobs = paths.map(path => ({ id: path, source_path: path }));
      editWorkspaceState.steps = steps;
      if (!paths.includes(editWorkspaceState.selectedJobId ?? "")) editWorkspaceState.selectedJobId = paths[0] ?? null;
      editWorkspaceState.error = null;
    } catch (error) {
      if (isCurrent()) editWorkspaceState.error = String(error);
    } finally {
      if (isCurrent()) editWorkspaceState.loading = false;
    }
  }
  function dropTarget(e: DragEvent, drag: WorkspaceDrag) {
    const el = e.target instanceof Element ? e.target : null;
    const mode = el?.closest<HTMLElement>("[data-tab-mode]")?.dataset.tabMode;
    if (drag.kind === "jobs" && (mode === "edit" || mode === "playground")) return { mode, targetId: null };
    const tabId = el?.closest<HTMLElement>("[data-tab-qid]")?.dataset.tabQid;
    const tab = tabId && snapshot?.queues.find(q => q.id === tabId);
    return tab && tab.id !== drag.queueId && activeMode(tab) === "edit" ? { mode: "edit", targetId: tab.id } : null;
  }
  document.addEventListener("dragstart", e => {
    const el = e.target instanceof Element ? e.target : null;
    const id = el?.closest<HTMLElement>("[data-workspace-job]")?.dataset.workspaceJob;
    const q = activeQueue();
    if (id && q && activeMode(q) === "encode" && !el?.closest("button,a,input,label")) {
      const ids = checkedJobIds.has(id) ? [id, ...Array.from(checkedJobIds).filter(other => id !== other)] : [id];
      beginDrag(e, { kind: "jobs", queueId: q.id, ids });
    }
  });
  document.addEventListener("dragend", endDrag);
  document.addEventListener("dragover", e => {
    const drag = inspectDrag(e);
    if (!drag || drag.queueId !== activeQueue()?.id || !dropTarget(e, drag)) return;
    e.preventDefault();
    if (e.dataTransfer) e.dataTransfer.dropEffect = drag.kind === "jobs" ? "copy" : "move";
  });
  document.addEventListener("drop", e => {
    const drag = inspectDrag(e);
    if (!drag || drag.queueId !== activeQueue()?.id) return;
    const target = dropTarget(e, drag);
    if (!target || !takeDrag(e)) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    const version = navigationVersion;
    if (drag.kind === "jobs" && target.mode === "playground") { ctx.sendJobsToPlayground(drag.ids); return; }
    void (async () => {
      try {
        if (drag.kind === "clip") {
          if (target.targetId) await invoke("edit_move_clip", { queueId: drag.queueId, targetQueueId: target.targetId, path: drag.path });
          if (activeQueue()?.id === drag.queueId) await refreshEdit(drag.queueId);
        } else {
          const dest = await invoke<QueueTab>("edit_forward_jobs", {
            fromQueueId: drag.queueId, targetQueueId: target.targetId, jobIds: drag.ids,
          });
          await refreshAfterWrite();
          if (navigationVersion === version && activeQueue()?.id === drag.queueId) await activateQueueTab(dest.id);
        }
      } catch (error) { showToast(String(error),"warn"); }
    })();
  }, true);

  function renderWorkspace() {
    const q = activeQueue();
    if (!q) return;
    applySavedTabFilters(q.id);
    const mode = activeMode(q);
    if (mode !== "edit" && editWorkspaceState.queue) { editRead++; editWorkspaceState.queue = null; }

    const views = {
      explore: $("mode-view-explore"),
      encode: $("mode-view-encode"),
      playground: $("mode-view-playground"),
      edit: $("mode-view-edit"),
      organize: $("mode-view-organize"),
      repair: $("mode-view-repair"),
    };
    Object.values(views).forEach((el) => el?.classList.add("hidden"));
    if (pendingActiveQueueId === q.id) {
      $("empty-drop-state").classList.add("hidden");
      chromeState.explore = null;
      chromeState.forwardReady = null;
      chromeState.emptyWorkspace = null;
      encodeState.driveOffline = null;
      chromeState.workspaceLoad = {
        queueName: q.name,
        error: queueLoadError,
        retry: () => { void activateQueueTab(q.id); },
      };
      return;
    }
    chromeState.workspaceLoad = null;
    const queueSubView = mode === "encode" && activeEncodeSubView(q) === "queue";
    const queueBuf = queueSubView ? bgBuffersByQueue.get(q.id) : null;
    const jobs = queueBuf ? getLoadedJobsFromBuffer(queueBuf) : activeQueueJobs();
    if (queueSubView && queueBuf && !queueBuf.running && !queueBuf.jobsDone) void startBackgroundPrefetch(queueBuf);
    triggerBackgroundPosterWarm(q, jobs);
    renderDriveOfflineBanner(q.id);
    void refreshTabDriveStatus(q.id);

    if (!jobs.length) {
      chromeState.explore = null;
      chromeState.forwardReady = null;
    }

    if (jobs.length === 0 && mode !== "organize" && mode !== "playground" && mode !== "edit") {
      $("empty-drop-state").classList.remove("hidden");
      chromeState.emptyWorkspace = { queueName: q.name };
      restoreSubtabScrollIfChanged(q);
      return;
    }
    $("empty-drop-state").classList.add("hidden");

    if (mode !== "organize" && activeEmbeddedTool !== null) {
      activeEmbeddedTool = null;
      emitAppEvent("ms-org-tool-deactivated");
    }

    if (mode === "explore") {
      views.explore.classList.remove("hidden");
      renderExploreView(q, jobs);
    } else if (mode === "playground") {
      views.playground?.classList.remove("hidden");
      bindPlaygroundQueue(q.id, snapshot?.queues.map((queue) => queue.id));
      playgroundWorkspaceState.queue = q;
      playgroundWorkspaceState.jobs = jobs;
      playgroundWorkspaceState.profiles = snapshot?.profiles ?? [];
      playgroundWorkspaceState.namedPresets = snapshot?.named_presets ?? [];
      playgroundWorkspaceState.hooks = {
        invoke,
        pickVideoFile: async () => {
          if (settingsView.isDevBuild && settingsView.devSandboxEnabled) {
            showToast("Sandbox Mode is enabled (Dev) — disable Sandbox Mode to load real local files.", "warn");
            return null;
          }
          const res = await dialog.open({ multiple: false });
          if (!res) return null;
          return Array.isArray(res) ? (res[0] ?? null) : res;
        },
        applyRecipeToQueue: async (recipe) => {
          await patchActiveQueueSettings((patch) => { patch.recipe = { ...recipe }; }, q.id);
          await switchQueueModeOptimistic(q, "encode");
        },
        getJobPosterUrl: (jobId) => jobPosterUrl(jobId),
        refreshSnapshot: async () => {
          await refreshSnapshot();
        },
      };
    } else if (mode === "edit") {
      views.edit?.classList.remove("hidden");
      const changed = editWorkspaceState.queue?.id !== q.id;
      if (changed) {
        editWorkspaceState.jobs = [];
        editWorkspaceState.steps = [];
        editWorkspaceState.selectedJobId = null;
        editWorkspaceState.error = null;
        editWorkspaceState.loading = true;
      }
      editWorkspaceState.queue = q;
      editWorkspaceState.hooks = {
        invoke,
        saveDialog: async (defaultPath?: string) => {
          const path = await dialog.save({defaultPath});
          return typeof path === "string" ? path : null;
        },
        selectJob: path => { if (activeQueue()?.id === q.id) editWorkspaceState.selectedJobId = path; },
        pickFiles: async () => {
          if (settingsView.isDevBuild && settingsView.devSandboxEnabled) return [];
          const result = await dialog.open({multiple:true});
          return result ? Array.isArray(result) ? result : [result] : [];
        },
        pickFolder: async () => {
          if (settingsView.isDevBuild && settingsView.devSandboxEnabled) return null;
          const result = await dialog.open({ directory: true, multiple: false });
          return result ? (Array.isArray(result) ? (result[0] ?? null) : result) : null;
        },
        pickM3u8File: async () => {
          if (settingsView.isDevBuild && settingsView.devSandboxEnabled) return null;
          const result = await dialog.open({
            multiple: false,
            filters: [{ name: "HLS Playlist", extensions: ["m3u8", "m3u"] }],
          });
          return result ? (Array.isArray(result) ? (result[0] ?? null) : result) : null;
        },
        targets: () => snapshot?.queues.filter(tab=>tab.id!==q.id && activeMode(tab)==="edit") ?? [],
        refresh: () => refreshEdit(q.id),
      };
      if (changed) void refreshEdit(q.id);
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
        renderStatsGraphView(q, jobs, { mode: "encode" });
      } else {
        renderBanners(q, jobs);
        renderQueueList(q, jobs);
      }
    }
    restoreSubtabScrollIfChanged(q);
  }

  async function switchQueueModeOptimistic(q: QueueTab, nextMode: WorkspaceMode) {
    const prevMode = activeMode(q);
    if (prevMode === nextMode) return true;
    saveCurrentSubtabScroll();
    const t0 = performance.now();
    const intent = { mode: nextMode, minSeq: Number.MAX_SAFE_INTEGER };
    pendingTabTypeByQueue.set(q.id, intent);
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
    try {
      const tIpc = performance.now();
      const latest = await writeMode(q.id, () =>
        invoke("set_queue_tab_type", { queueId: q.id, tabType: nextMode }));
      if (!latest || pendingTabTypeByQueue.get(q.id) !== intent) return false;
      intent.minSeq = snapshotSeq + 1;
      scheduleRefreshSnapshot();
      console.log("[perf]", {
        op: "switchQueueMode",
        tab: q.name,
        from: prevMode,
        to: nextMode,
        optimisticRenderMs: +optimisticRenderMs.toFixed(1),
        ipcMs: +(performance.now() - tIpc).toFixed(1),
      });
      return true;
    } catch (err) {
      if (pendingTabTypeByQueue.get(q.id) !== intent) return false;
      pendingTabTypeByQueue.delete(q.id);
      // The prior optimistic mode may itself have failed. Prefer canonical state.
      showToast(String(err), "warn");
      try {
        await refreshAfterWrite();
      } catch {
        const current = snapshot?.queues.find((item) => item.id === q.id);
        if (current && !pendingTabTypeByQueue.has(q.id)) current.tab_type = prevMode;
        renderAll();
      }
      return false;
    }
  }

  // =========================================================================
  // 6. SHARED CONTROLLER CONTEXT & DOMAIN CONTROLLERS
  // =========================================================================
  const encodeRunOrder = new Map<string, number>();
  const liveProgressByJob = new Map<string, JobProgressEvent>();
  const lineageExpandedByQueue = new Set<string>();
  const rescanningTargets = new Set<string>();
  const rescanProgressByKey = new Map<string, RescanProgressState>();
  const removingSourceTargets = new Set<string>();
  const tabDriveStatusByQueue = new Map<string, TabDriveStatus>();
  const tabDriveCheckInFlight = new Set<string>();
  let lastWarmedPosterTabSig = "";

  const ctx: AppContext = {
    invoke,
    dialog,
    event,
    $,
    queryHtml,
    queryHtmlAll,
    removePendingJobs,
    deleteQueueTab,
    setJobDecision,

    getSnapshot: () => snapshot,
    activeQueue,
    activeQueueJobs,
    resolveActionJobs,
    requestDeleteSources,
    activeTabMeta,
    findJobById,
    jobDecision,
    isProtectedSource,
    sharedQueueName,
    findQueueVolumeInfo,
    activeEncodeSubView,
    setActiveEncodeSubView,

    getSelectedJobId: () => selectedJobId,
    setSelectedJobId: (id) => { selectedJobId = id; },
    getSidebarOpen: () => sidebarOpen,
    setSidebarOpen: (open) => { sidebarOpen = open; },
    getSidebarMode: () => sidebarMode,
    setSidebarMode: (mode) => { sidebarMode = mode; },
    getExploreViewMode: () => exploreViewMode,
    setExploreViewMode: (mode) => { exploreViewMode = mode; },
    getEncodeViewMode: () => encodeViewMode,
    setEncodeViewMode: (mode) => { encodeViewMode = mode; },
    getExploreFilterMode: () => exploreFilterMode,
    setExploreFilterMode: (mode) => { exploreFilterMode = mode; },
    getSortMode: () => sortMode,
    setSortMode: (mode) => { sortMode = mode; },
    getCurrentPlatformView: () => currentPlatformView,
    getSettingsTabOpen: () => settingsTabOpen,
    setSettingsTabOpen: (open) => { settingsTabOpen = open; },
    getLatestTasksCount: () => latestTasksCount,
    getCatalogFacesEnabled: () => catalogFacesEnabled,

    repairLiveProgress,
    repairRuns,
    liveProgressByJob,
    encodeRunOrder,
    getEncodeJobsById: () => encodeJobsById,
    setEncodeJobsById: (m) => { encodeJobsById = m; },
    bgBuffersByQueue,
    importScanByQueue,
    lineageExpandedByQueue,
    rescanningQueues,
    rescanningTargets,
    rescanProgressByKey,
    removingSourceTargets,
    tabDriveStatusByQueue,
    tabDriveCheckInFlight,
    checkedJobIds,
    get queueCheckedIds() { return queueCheckedIds; },
    get expandedJobIds() { return expandedJobIds; },
    getQueueRowsView: () => queueRowsView,
    orgSelectedByQueue,
    orgItemBytesByQueue,
    getOrgSelectedSet,
    getOrgItemBytesMap,
    computeOrgSelectedBytes,
    orgBulkBytesByQueue,
    lastOrgCheckedIdByQueue,
    posterRevByJob,
    posterErrorByJob,
    storyboardCache,
    storyboardInflight,
    storyboardErrorByJob,
    getCurrentStoryboardInspectionKey: () => currentStoryboardInspectionKey,
    setCurrentStoryboardInspectionKey: (key) => { currentStoryboardInspectionKey = key; },
    storyboardCacheKey,
    clearStoryboardUiCache,
    getPosterRev: () => posterRev,
    setPosterRev: (rev) => { posterRev = rev; },
    getLastWarmedPosterTabSig: () => lastWarmedPosterTabSig,
    setLastWarmedPosterTabSig: (sig) => { lastWarmedPosterTabSig = sig; },
    getEncodeRowsCache: () => encodeRowsCache,
    setEncodeRowsCache: (c) => { encodeRowsCache = c; },

    getOrganizeSideTab: () => organizeSideTab,
    setOrganizeSideTab: (tab) => { organizeSideTab = tab; },
    getOrganizeSidebarCollapsed: () => organizeSidebarCollapsed,
    setOrganizeSidebarCollapsed: (collapsed) => { organizeSidebarCollapsed = collapsed; },
    getActiveEmbeddedTool: () => activeEmbeddedTool,
    setActiveEmbeddedTool: (tool) => { activeEmbeddedTool = tool; },
    getOrganizeOverview: () => organizeOverview,
    setOrganizeOverview: (ov) => { organizeOverview = ov; },
    getOrganizeOverviewQueueId: () => organizeOverviewQueueId,
    setOrganizeOverviewQueueId: (id) => { organizeOverviewQueueId = id; },
    get orgPageByTab() { return orgPageByTab; },
    getDedupeAlsoSha256: () => dedupeAlsoSha256,
    setDedupeAlsoSha256: (v) => { dedupeAlsoSha256 = v; },
    getDedupePerceptual: () => dedupePerceptual,
    setDedupePerceptual: (v) => { dedupePerceptual = v; },
    getDedupePerceptualPct: () => dedupePerceptualPct,
    setDedupePerceptualPct: (v) => { dedupePerceptualPct = v; },
    dedupeScanningQueues,
    ocrScanningQueues,
    faceScanningQueues,
    tagSuggestingQueues,
    tabTagSuggestionsByQueue,
    tabDedupeProgressByQueue,
    tabTagExtractProgressByQueue,
    tabDedupeCompletedQueues,
    tabOcrCompletedQueues,
    tabFacesCompletedQueues,
    getCatalogDupStatus: () => catalogDupStatus,
    getMoveFolderTargetDir: () => moveFolderTargetDir,
    setMoveFolderTargetDir: (dir) => { moveFolderTargetDir = dir; },
    getMoveSelectedTag: () => moveSelectedTag,
    setMoveSelectedTag: (tag) => { moveSelectedTag = tag; },
    getMoveCopyOnly: () => moveCopyOnly,
    setMoveCopyOnly: (v) => { moveCopyOnly = v; },
    getMovePreserveSubfolders: () => movePreserveSubfolders,
    setMovePreserveSubfolders: (v) => { movePreserveSubfolders = v; },
    getMoveCollisionPolicy: () => moveCollisionPolicy,
    setMoveCollisionPolicy: (v) => { moveCollisionPolicy = v; },
    getMovePreviewResult: () => movePreviewResult,
    setMovePreviewResult: (r) => { movePreviewResult = r; },
    getMoveByTagRunning: () => moveByTagRunning,
    setMoveByTagRunning: (v) => { moveByTagRunning = v; },
    getPagedDedupeCache: () => pagedDedupeCache,
    setPagedDedupeCache: (c) => { pagedDedupeCache = c; },
    pagedJobsByKey,
    getLastOrgLargestVirtualRange: () => lastOrgLargestVirtualRange,
    setLastOrgLargestVirtualRange: (r) => { lastOrgLargestVirtualRange = r; },
    getScrollContainerForKey,
    saveCurrentSubtabScroll,
    restoreSubtabScrollIfChanged,
    getLoadedJobsFromBuffer,
    updateBgLoadingIndicator,
    getDisplayLimit,
    bumpDisplayLimit,
    attachLoadMoreObserver,
    ensureLargestWindowLoaded,
    ensureFullJobDetailLoaded,
    loadOrganizeOverview,

    getLiveSpeedJobId: () => liveSpeedJobId,
    setLiveSpeedJobId: (id) => { liveSpeedJobId = id; },
    getLiveSpeedHistory: () => liveSpeedHistory,
    setLiveSpeedHistory: (h) => { liveSpeedHistory = h; },
    getTelemetryChartMetric: () => telemetryChartMetric,
    setTelemetryChartMetric: (m) => { telemetryChartMetric = m; },
    getTelemetryChartExpanded: () => telemetryChartExpanded,
    setTelemetryChartExpanded: (v) => { telemetryChartExpanded = v; },
    getTelemetryDetailsExpanded: () => telemetryDetailsExpanded,
    setTelemetryDetailsExpanded: (v) => { telemetryDetailsExpanded = v; },
    getTelemetrySelectedJobId: () => telemetrySelectedJobId,
    setTelemetrySelectedJobId: (id) => { telemetrySelectedJobId = id; },
    getQueuePageFilter: () => queuePageFilter,
    setQueuePageFilter: (v) => { queuePageFilter = v; },
    getQueuePageActionableSubFilter: () => queuePageActionableSubFilter,
    setQueuePageActionableSubFilter: (v) => { queuePageActionableSubFilter = v; },
    getQueuePageGroupBySource: () => queuePageGroupBySource,
    setQueuePageGroupBySource: (v) => { queuePageGroupBySource = v; },
    getMultiCodecIncludeDecided: () => multiCodecIncludeDecided,
    setMultiCodecIncludeDecided: (v) => { multiCodecIncludeDecided = v; },
    getQueuePageSameVideoPath: () => queuePageSameVideoPath,
    setQueuePageSameVideoPath: (v) => { queuePageSameVideoPath = v; },
    getQueueTableCols: () => queueTableCols,
    setQueueTableCols: (v) => { queueTableCols = v; },
    getQueueColWidths: () => queueColWidths,
    setQueueColWidths: (v) => { queueColWidths = v as typeof queueColWidths; },
    getVisibleQueueColKeys,
    saveColWidths,
    initResizableTable: (tbl, colKeys, widthsMap, defaultsMap, storageKey, onUpdate, freeScroll) =>
      statsCtrl.initResizableTable(tbl, colKeys, widthsMap, defaultsMap, storageKey, onUpdate, freeScroll),
    findActiveJobProgress: (jobId) => encodeCtrl.findActiveJobProgress(jobId),
    updateDualProgressBarsDom: (q, jobs, prog) => encodeCtrl.updateDualProgressBarsDom(q, jobs, prog),
    updateEncodeProgressRow: (jobId, prog, isQueueRow) => encodeCtrl.updateEncodeProgressRow(jobId, prog, isQueueRow),
    persistActiveTabFiltersIfChanged: (q) => encodeCtrl.persistActiveTabFiltersIfChanged(q),
    getLastPreflightReport: () => lastPreflightReport,
    setLastPreflightReport: (r) => { lastPreflightReport = r; },
    getLastPreflightKey: () => lastPreflightKey,
    setLastPreflightKey: (k) => { lastPreflightKey = k; },
    getPreflightTimer: () => preflightTimer,
    setPreflightTimer: (t) => { preflightTimer = t; },

    getSnapshotSeq: () => snapshotSeq,
    refreshSnapshot,
    scheduleRefreshSnapshot,
    renderAll,
    renderTabs,
    renderActionBar,
    renderLineageBar: () => importCtrl.renderLineageBar(),
    renderStatsProgressBanner,
    renderWorkspace,
    renderExploreView: (q, rawJobs) => encodeCtrl.renderExploreView(q, rawJobs),
    renderOrganizeView: (q, jobs) => organizeCtrl.renderOrganizeView(q, jobs),
    renderRepairView: (q, jobs) => repairCtrl.renderRepairView(q, jobs),
    renderSidebar: () => sidebarCtrl.renderSidebar(),
    renderFooter: () => sidebarCtrl.renderFooter(),
    syncFooterTasks: () => sidebarCtrl.syncFooterTasks(),
    syncTaskbarProgress,
    currentBgLoadingText,
    pickFolder: () => pickFolder(),
    pickFiles: () => pickFiles(),
    reloadFfprobeData: (opts) => importCtrl.reloadFfprobeData(opts),
    persistCheckedJobsForQueue,
    hasPausedWaitingJobs,
    resumeQueueWithConsent,
    openModalEl: (title, bodyEl, buttons, opts) => modalsCtrl.openModalEl(title, bodyEl, buttons, opts),
    closeModal: () => modalsCtrl.closeModal(),
    openPromptModal: (title, label, defaultValue, onConfirm) => modalsCtrl.openPromptModal(title, label, defaultValue, onConfirm),
    openProfilesModal: () => modalsCtrl.openProfilesModal(),
    openPreflightPreviewModal: (q) => modalsCtrl.openPreflightPreviewModal(q),
    schedulePreflightPreview: (q, overrideCfg) => modalsCtrl.schedulePreflightPreview(q, overrideCfg),
    triggerTabDedupeScan: (q) => organizeCtrl.triggerTabDedupeScan(q),
    openForwardModal: (customJobIds, targetMode, customLabel, useOutputFile) =>
      importCtrl.openForwardModal(customJobIds, targetMode, customLabel, useOutputFile),
    switchQueueModeOptimistic,
    sendJobsToPlayground: async (jobIds) => {
      const q = activeQueue();
      if (!q) return;
      const jobs = await resolveActionJobs(q, jobIds);
      if (!jobs) return;
      if (!activatePlaygroundJobs(q.id, jobs, jobIds)) {
        showToast("The selection is no longer available. Choose local videos in this tab.", "warn");
        return;
      }
      void switchQueueModeOptimistic(q, "playground");
    },
    openLivePreviewModal: (jobId) => previewCtrl.openLivePreviewModal(jobId),
    openSamplePreviewModal: (job) => previewCtrl.openSamplePreviewModal(job),
    openStagedCompareModal: (info) => previewCtrl.openStagedCompareModal(info),
    openResolveStagedModal: (jobId) => modalsCtrl.openResolveStagedModal(jobId),
    openBatchResolveModal: (jobIds) => modalsCtrl.openBatchResolveModal(jobIds),
    openReviewOriginalsModal: (queueId) => modalsCtrl.openReviewOriginalsModal(queueId),
    openEnqueueConsentModal: (q, resp, jobIds, startNow) => queuePageCtrl.openEnqueueConsentModal(q, resp, jobIds, startNow),
    openResumeQueueConsentModal: (queueId, resp) => queuePageCtrl.openResumeQueueConsentModal(queueId, resp),
    openTrashReviewModal: (plan, onConfirm) => modalsCtrl.openTrashReviewModal(plan, onConfirm),
    openRenameSourceVideoModal: (job) => modalsCtrl.openRenameSourceVideoModal(job),
    confirmAndDeleteJobSources: (jobs) => modalsCtrl.confirmAndDeleteJobSources(jobs),
    confirmAndDeleteJobOutputs: (jobs, heading) => modalsCtrl.confirmAndDeleteJobOutputs(jobs, heading),
    confirmAndDequeueJobs: (jobs, onAfter) => modalsCtrl.confirmAndDequeueJobs(jobs, onAfter),
    replaceOriginalWithCompletedJob: (job) => modalsCtrl.replaceOriginalWithCompletedJob(job),
    requeueJobsWithCurrentSetup: (q, jobIds, startNow) => modalsCtrl.requeueJobsWithCurrentSetup(q, jobIds, startNow),
    releaseActiveVideoHandles: () => modalsCtrl.releaseActiveVideoHandles(),
    activateQueueTab,
    waitForQueueSettings: (id) => sidebarCtrl.waitForQueueSettings(id),
    patchActiveQueueSettings: (mutator, queueId) => sidebarCtrl.patchActiveQueueSettings(mutator, queueId),
    jobPosterUrl: (jobId) => previewCtrl.jobPosterUrl(jobId),
    bumpJobPoster: (jobId) => previewCtrl.bumpJobPoster(jobId),
    getJobPosterForJob: (jobId, retry) => previewCtrl.getJobPosterForJob(jobId, retry),
    prepareInlinePreviewForJob: (jobId) => previewCtrl.prepareInlinePreviewForJob(jobId),
    loadLocalImageUrl: (mediaPath) => previewCtrl.loadLocalImageUrl(mediaPath),
    loadRealStoryboardFrames: (job, durSecs, stamps, cacheKey) =>
      previewCtrl.loadRealStoryboardFrames(job, durSecs, stamps, cacheKey),
    triggerBackgroundPosterWarm: (q, jobs) => previewCtrl.triggerBackgroundPosterWarm(q, jobs),
    renderStatsGraphView: (q, rawJobs, opts) => statsCtrl.renderStatsGraphView(q, rawJobs, opts),

    encodeFilters,
    getEncodeSort: () => encodeSort,
    setEncodeSort: (s) => { encodeSort = s; },
    getShowEncodePreviewCol: () => showEncodePreviewCol,
    setShowEncodePreviewCol: (v) => { showEncodePreviewCol = v; },
    getMetricBarMode: () => metricBarMode,
    setMetricBarMode: (v) => { metricBarMode = v; },
    getRenderedEncodeAllJobs: () => renderedEncodeAllJobs,
    setRenderedEncodeAllJobs: (jobs) => { renderedEncodeAllJobs = jobs; },
    getRenderedEncodeJobs: () => renderedEncodeJobs,
    setRenderedEncodeJobs: (jobs) => { renderedEncodeJobs = jobs; },
    isUiInteractionBusy,
    flushDeferredRender,
    getIsColResizing: () => isColResizing,
    setIsColResizing: (v) => { isColResizing = v; },
    setIsTableHeaderInteracting: (v) => { isTableHeaderInteracting = v; },
    getSuppressSortClickUntil: () => suppressSortClickUntil,
    setSuppressSortClickUntil: (ts) => { suppressSortClickUntil = ts; },
    setIsChartInteracting: (v) => { isChartInteracting = v; },
    filterEncodeJobs: (jobs) => encodeCtrl.filterEncodeJobs(jobs),
    resetAllEncodeFilters: () => encodeCtrl.resetAllEncodeFilters(),
    updateEncodeStartControl,
    rescanTabFolders: (q) => importCtrl.rescanTabFolders(q),
    bindWorkspaceScrollTracker,
    ensureEncodeWindowLoaded: (buf, startIdx, endIdx) => ensureJobsWindowLoaded(buf, startIdx, endIdx),
    getOrderedActiveQueueJobs: (queueId, jobsOverride) => queuePageCtrl.getOrderedActiveQueueJobs(queueId, jobsOverride),
    getJobLiveProgress: (jobId, fallbackProg) => queuePageCtrl.getJobLiveProgress(jobId, fallbackProg),
    getEncodeTableCols: () => encodeTableCols,
    setEncodeTableCols: (v) => { encodeTableCols = v; },
    getEncodeColWidths: () => encodeColWidths,
    setEncodeColWidths: (v) => { encodeColWidths = v as typeof encodeColWidths; },
    getVisibleEncodeColKeys,
    getPersistedTabFilters: () => persistedTabFilters,
    getLastEncodeVirtualRange: () => lastEncodeVirtualRange,
    setLastEncodeVirtualRange: (r) => { lastEncodeVirtualRange = r; },
    renderOrgLargestVirtualWindow: (q, buf, force) => organizeCtrl.renderOrgLargestVirtualWindow(q, buf, force),
    getLastCheckedJobId: () => lastEncodeCheckedId,
    setLastCheckedJobId: (id) => { lastEncodeCheckedId = id; },
    getFilterDrawerOpen: () => filterDrawerOpen,
    setFilterDrawerOpen: (v) => {
      filterDrawerOpen = v;
      setTablePreference(tableOwner, "ms_filter_drawer_open", v ? "1" : "0");
    },
    renderTabQueueView: (q, tabJobs) => queuePageCtrl.renderTabQueueView(q, tabJobs),
  };

  const repairCtrl = createRepairController(ctx);
  const previewCtrl = createPreviewController(ctx);
  const importCtrl = createImportController(ctx);
  const modalsCtrl = createModalsController(ctx);
  const organizeCtrl = createOrganizeController(ctx);
  const sidebarCtrl = createSidebarController(ctx);
  const queuePageCtrl = createQueuePageController(ctx);
  const statsCtrl = createStatsController(ctx);
  const encodeCtrl = createEncodeController(ctx);

  const {
    renderRepairView,
  } = repairCtrl;
  const {
    jobPosterUrl,
    bumpJobPoster,
    triggerBackgroundPosterWarm,
    getJobPosterForJob,
    recordJobPosterError,
  } = previewCtrl;
  const {
    renderImportScanBanner,
    rescanTabFolders,
    renderLineageBar,
    renderDriveOfflineBanner,
    refreshTabDriveStatus,
    reloadFfprobeData,
    getDefaultForwardPlan,
    openForwardModal,
    startImportFlow,
  } = importCtrl;
  const {
    openModalEl,
    closeModal,
    openPromptModal,
    openToolsModal,
    openProfilesModal,
    openReviewOriginalsModal,
    schedulePreflightPreview,
    openPreflightPreviewModal,
    openRenameSourceVideoModal,
    confirmAndDeleteJobSources,
    confirmAndDeleteJobOutputs,
    confirmAndDequeueJobs,
    replaceOriginalWithCompletedJob,
    requeueJobsWithCurrentSetup,
    releaseActiveVideoHandles,
  } = modalsCtrl;
  const {
    renderOrganizeView,
    renderOrgLargestVirtualWindow,
    buildTagExtractProgressView,
    trashOrgSelected,
    triggerTabWatermarkScan,
    triggerTabFaceScan,
    runMoveByTag,
    triggerTabDedupeScan,
  } = organizeCtrl;
  const {
    renderSidebar,
    syncRunningEncodes,
    syncFooterTasks,
    renderFooter,
    patchActiveQueueSettings,
  } = sidebarCtrl;
  const {
    getJobLiveProgress,
    getOrderedActiveQueueJobs,
    updateQueueTelemetryDom,
    updateEncodeProgressDom,
    updateQueuePageProgressDom,
    openEnqueueConsentModal,
    openResumeQueueConsentModal,
    renderTabQueueView,
  } = queuePageCtrl;
  const {
    flushDeferredStatsRedraw,
    scheduleStatsViewRedraw,
    patchSingleEncodeRowStats,
    renderStatsGraphView,
  } = statsCtrl;
  const {
    renderExploreView,
    computeDualProgressMetrics,
    updateDualProgressBarsDom,
    renderEncodeStrip,
    renderBanners,
    closeColFilterPopover,
    applySavedTabFilters: hydrateTabFilters,
    persistActiveTabFiltersIfChanged,
    resetAllEncodeFilters,
    syncEncodeFilterControls,
    renderFilterRulesDrawer,
    openColFilterPopover,
    renderEncodeVirtualWindow,
    updateActiveVirtualWindow,
    renderQueueList,
    syncEncodeSelectionUi,
    updateEncodeProgressRow,
  } = encodeCtrl;
  function applySavedTabFilters(queueId: string) {
    if (tableOwner === queueId) return;
    switchTable(queueId);
    hydrateTabFilters(queueId);
    syncEncodeFilterControls();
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
        emitAppEvent("ms-request-switch-view", { view: "transcode" });
      }
    } catch (err) {
      showToast(String(err), "err");
    } finally {
      creatingQueueTab = false;
    }
  };

  onAppEvent("ms-open-settings-tab", () => {
    settingsTabOpen = true;
    renderTabs();
  });
  onAppEvent("ms-reload-ffprobe", (detail) => {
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
  onAppEvent("ms-dev-create-mock-organize-50k", async (detail) => {
    const count = Number(detail.count || 50000);
    showToast(`Generating ${count.toLocaleString()} mock videos for Organize stress test…`, "info");
    try {
      await invoke("create_mock_organize_stress_tab", { count });
      if (currentPlatformView !== "transcode") {
        emitAppEvent("ms-request-switch-view", { view: "transcode" });
      }
      organizeSideTab = "duplicates";
      await refreshSnapshot();
      showToast(`Created Mock Stress tab with ${count.toLocaleString()} virtual videos. Click Scan Duplicates & Similar to benchmark.`, "success");
    } catch (err) {
      showToast(`Failed creating mock stress tab: ${String(err)}`, "warn");
    }
  });
  onAppEvent("ms-view-changed", (detail) => {
    currentPlatformView = detail?.view || "transcode";
    if (currentPlatformView === "settings") settingsTabOpen = true;
    renderTabs();
  });
  onAppEvent("ms-tasks-count-changed", (detail) => {
    latestTasksCount = Number(detail?.count || 0);
    const q = activeQueue();
    if (q && activeMode(q) === "organize") renderOrganizeView(q, activeQueueJobs());
  });
  onAppEvent("ms-catalog-dup-status", (d) => {
    catalogDupStatus = {
      status: d.status || catalogDupStatus.status,
      pct: d.pct ?? catalogDupStatus.pct,
      count: d.count !== undefined ? d.count : catalogDupStatus.count,
      scanned: Boolean(d.scanned || catalogDupStatus.scanned),
    };
    if (organizeState.sideRail) {
      const catItem = organizeState.sideRail.toolItems.find((it) => it.id === "catalog_dups");
      if (catItem) {
        const badge = catalogDuplicateBadge(catalogDupStatus);
        catItem.statusCls = badge.cls;
        catItem.statusText = badge.text;
      }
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
    const pct = Math.max(0, Math.min(100, Math.round(p.pct || 0)));
    if (qDedupeBusy && organizeState.sideRail) {
      const dupItem = organizeState.sideRail.tabItems.find((it) => it.id === "duplicates");
      if (dupItem) {
        dupItem.statusCls = "is-running";
        dupItem.statusText = `Running ${pct}%`;
      }
    }
    organizeState.dedupeProgress = {
      title: `${p.phase || "Scanning"}${p.total ? ` (${p.done || 0}/${p.total})` : ""}`,
      pct,
      currentFile: p.current_file || "",
    };
  });
  onAppEvent("ms-faces-enabled-changed", (detail) => {
    const nextEnabled = Boolean(detail?.enabled);
    if (catalogFacesEnabled !== nextEnabled) {
      catalogFacesEnabled = nextEnabled;
    }
    const q = activeQueue();
    if (q && activeMode(q) === "organize") {
      renderOrganizeView(q, activeQueueJobs());
      renderSidebar();
    }
  });
  onAppEvent("ms-ocr-engine-changed", () => {
    const q = activeQueue();
    if (q && activeMode(q) === "organize") {
      if (organizeSideTab === "watermarks") renderOrganizeView(q, activeQueueJobs());
      renderSidebar();
    }
  });
  onAppEvent("ms-vision-engine-changed", () => {
    const q = activeQueue();
    if (q && activeMode(q) === "organize") {
      if (organizeSideTab === "watermarks") renderOrganizeView(q, activeQueueJobs());
      renderSidebar();
    }
  });
  onAppEvent("ms-face-engine-changed", () => {
    const q = activeQueue();
    if (q && activeMode(q) === "organize") {
      if (organizeSideTab === "faces") renderOrganizeView(q, activeQueueJobs());
      renderSidebar();
    }
  });
  onAppEvent("ms-open-organize-subtab", async (detail) => {
    const subtab = detail?.subtab || "library";
    if (subtab !== "library" && subtab !== "catalog_dups" && subtab !== "batch"
      && subtab !== "catalog_people" && subtab !== "integrity" && subtab !== "tasks"
      && subtab !== "duplicates" && subtab !== "largest" && subtab !== "watermarks"
      && subtab !== "faces" && subtab !== "folder") return;
    if (currentPlatformView !== "transcode") {
      emitAppEvent("ms-request-switch-view", { view: "transcode" });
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
  onAppEvent("ms-open-tab-encode", async () => {
    if (currentPlatformView !== "transcode") {
      emitAppEvent("ms-request-switch-view", { view: "transcode" });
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
  onAppEvent("ms-open-tools-modal", openToolsModal);
  onAppEvent("ms-tools-refreshed", () => { void refreshSnapshot(); });

  $<HTMLButtonElement>("btn-toggle-inspector").onclick = () => {
    sidebarOpen = !sidebarOpen;
    renderSidebar();
  };
  $<HTMLButtonElement>("sidebar-tab-setup").onclick = () => { sidebarMode = "setup"; renderSidebar(); };
  $<HTMLButtonElement>("sidebar-tab-job").onclick = () => { sidebarMode = "job"; renderSidebar(); };

  const pickFiles = async () => {
    if (settingsView.isDevBuild && settingsView.devSandboxEnabled) {
      showToast("Sandbox Mode is enabled (Dev) — disable Sandbox Mode in Settings or the bottom status bar to load real local files.", "warn");
      return;
    }
    const q = activeQueue();
    const res = await dialog.open({ multiple: true });
    if (!res) return;
    const paths = Array.isArray(res) ? res : [res];
    if (q && activeMode(q) === "edit") {
      if (activeQueue()?.id !== q.id || activeMode(activeQueue()) !== "edit") return;
      try { await invoke("edit_add_local_clips", { queueId:q.id, paths }); await refreshEdit(q.id); }
      catch (error) { showToast(String(error),"warn"); }
    } else startImportFlow(paths);
  };
  const pickFolder = async () => {
    if (activeMode(activeQueue()) === "edit") return;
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
  $<HTMLButtonElement>("btn-delete-selected").onclick = () => {
    const q = activeQueue();
    const selected = q && sourceSelection(q);
    if (q && selected?.size) void requestDeleteSources(q, [...selected]);
  };

  async function admitEncodeSelection(q: QueueTab, jobs: JobRecord[], startNow: boolean) {
    if (chromeState.modal || chromeState.queueLaunch || activeEncodeSubView(q) !== "list") return;
    const { readyIds, probingCount } = resolveAuthoritativeEncodeSelection(q, jobs);
    if (readyIds.length > 0) {
      await requeueJobsWithCurrentSetup(q, readyIds, startNow);
    } else if (startNow && probingCount === 0 && canStartWaitingJobs(q, jobs)) {
      await resumeQueueWithConsent(q);
    }
  }

  let startingQueueAction = false;
  $<HTMLButtonElement>("btn-start-queue").onclick = async () => {
    if (startingQueueAction) return;
    const q = activeQueue();
    if (!q) return;
    const mode = activeMode(q);
    const jobs = activeQueueJobs();

    if (mode === "explore") {
      const rows = await resolveActionJobs(q);
      if (!rows) return;
      const comp = rows.filter((j) => ["compress_balanced", "compress_compact"].includes(jobDecision(j)));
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
        const all = await resolveActionJobs(q);
        if (!all) return;
        const ids = all.filter((j) => !hasRepairOutput(snapshot?.tab_repair_items?.[j.id])).map((j) => j.id);
        if (ids.length) void repairCtrl.runRepair(q, ids);
        else showToast("All clips already have repaired outputs.", "info");
        return;
      }

      if (mode === "encode") await admitEncodeSelection(q, jobs, true);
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
    filterDrawerOpen = !filterDrawerOpen;
    setTablePreference(tableOwner, "ms_filter_drawer_open", filterDrawerOpen ? "1" : "0");
    syncEncodeFilterControls();
    renderFilterRulesDrawer(activeQueueJobs());
  });
  const setEncodeViewMode = (mode: "list" | "gallery") => {
    if (encodeViewMode === mode) return;
    saveCurrentSubtabScroll();
    encodeViewMode = mode;
    setTablePreference(tableOwner, "ms_encode_view_mode", mode);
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
        setTablePreference(tableOwner, "ms_encode_preview_col", showEncodePreviewCol ? "1" : "0");
      } else {
        encodeTableCols[key] = !encodeTableCols[key];
      }
      setTablePreference(tableOwner, "ms_encode_table_cols", JSON.stringify(encodeTableCols));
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
      setTablePreference(tableOwner, "ms_metric_bar_mode", metricBarMode);
      encodeRowsCache = null;
      const q = activeQueue();
      if (q) renderQueueList(q, activeQueueJobs());
    });
  });
  document.addEventListener("click", (e) => {
    if (encodeState.colFilterPopover && !asElement(e.target)?.closest(".col-filter-popover") && !asElement(e.target)?.closest("[data-col-flt]") && !asElement(e.target)?.closest(".enc-chip-edit")) {
      closeColFilterPopover();
    }
  });
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      closeColFilterPopover();
      return;
    }
    if (chromeState.modal) return;
    const activeEl = document.activeElement as HTMLElement | null;
    const tag = activeEl?.tagName?.toLowerCase() || "";
    if (tag === "input" || tag === "textarea" || tag === "select" || activeEl?.isContentEditable) return;
    if (currentPlatformView !== "transcode") return;
    const q = activeQueue();
    const selected = q && sourceSelection(q);
    if (!q || !selected || pendingActiveQueueId) return;
    if (e.key === "F2" && activeEncodeSubView(q) === "list" && selectedJobId) {
      e.preventDefault();
      void resolveActionJobs(q, [selectedJobId]).then((jobs) => {
        if (jobs?.[0]) openRenameSourceVideoModal(jobs[0]);
      });
      return;
    }
    if (e.key === "Delete" || ((e.metaKey || e.ctrlKey) && e.key === "Backspace")) {
      const ids = selected.size ? [...selected] : activeEncodeSubView(q) === "list" && selectedJobId ? [selectedJobId] : [];
      if (ids.length) {
        e.preventDefault();
        void requestDeleteSources(q, ids);
      }
    }
  });

  async function selectMatching(nonModern: boolean) {
    const q = activeQueue();
    if (!q || sourceSelection(q) !== checkedJobIds) return;
    const all = await resolveActionJobs(q);
    if (!all) return;
    const candidates = encodeCtrl.filterEncodeJobs(all).filter((j) =>
      isEncodeSelectableJob(j) && (!nonModern || (["listed", "canceled"].includes(j.status) &&
        Boolean(j.probe && jobVideoInfo(j).codec) && !isModernCodec(jobVideoInfo(j).codec))));
    if (!candidates.length) {
      showToast(nonModern ? "No matching non-HEVC/AV1 videos found." : "No matching videos found.", "info");
      return;
    }
    checkedJobIds.clear();
    candidates.forEach(({ id }) => checkedJobIds.add(id));
    lastEncodeCheckedId = candidates.at(-1)?.id ?? null;
    syncEncodeSelectionUi();
    renderActionBar();
    renderSidebar();
  }
  $<HTMLButtonElement>("btn-sel-all-matching").onclick = () => selectMatching(false);
  $<HTMLButtonElement>("btn-sel-non-modern").onclick = () => selectMatching(true);
  $<HTMLButtonElement>("btn-desel-all").onclick = () => {
    checkedJobIds.clear();
    lastEncodeCheckedId = null;
    syncEncodeSelectionUi();
    renderActionBar();
    renderSidebar();
  };
  // Keep IPC work serial and bounded. A stopped batch has a distinct result
  // from a completed one; never claim that missing or rejected jobs succeeded.
  async function runJobBatches(label: string, ids: string[], submit: (batch: string[]) => Promise<number | null>) {
    if (!ids.length) return;
    if (chromeState.actionRead) throw new Error("Finish or cancel the current file action first.");
    let stopping = false;
    let changed = 0;
    const cancel = () => {
      stopping = true;
      if (chromeState.actionRead) chromeState.actionRead.stopping = true;
    };
    if (ids.length > 100) chromeState.actionRead = { label, writing: true, done: 0, total: ids.length, cancel };
    try {
      for (let offset = 0; offset < ids.length && !stopping; offset += 100) {
        const batch = ids.slice(offset, offset + 100);
        const count = await submit(batch);
        if (count === null || !Number.isInteger(count) || count < 0 || count > batch.length) {
          throw new Error("No result returned for this batch.");
        }
        changed += count;
        if (chromeState.actionRead) chromeState.actionRead.done = offset + batch.length;
      }
    } catch (error) {
      throw new Error(`${label}: ${changed} of ${ids.length} confirmed. ${String(error)}`);
    } finally {
      if (chromeState.actionRead?.cancel === cancel) chromeState.actionRead = null;
    }
    if (changed !== ids.length) {
      throw new Error(`${stopping ? "Stopped" : label}: ${changed} of ${ids.length} changed. Check the remaining files before retrying.`);
    }
  }

  let bulkBusy = false;
  async function runTabBulkAction(action: "modern" | "retry" | "finished") {
    const q = activeQueue();
    if (!q || bulkBusy || sourceSelection(q) !== checkedJobIds) return;
    bulkBusy = true;
    try {
      const all = await resolveActionJobs(q);
      if (!all) return;
      const ids = all.filter((j) => {
        if (action === "modern") return !isQueuedJob(j) && j.status === "listed" && isModernCodec(jobVideoInfo(j).codec);
        if (j.status_reason === "Not selected") return false;
        return action === "retry" ? ["failed", "interrupted", "needs_attention"].includes(j.status)
          : ["completed", "below_savings_target", "canceled"].includes(j.status);
      }).map((j) => j.id);
      if (!ids.length) {
        showToast(action === "retry" ? "No failed jobs to retry." : "No matching files to remove.", "info");
        return;
      }
      if (action === "retry") {
        await runJobBatches("Retrying", ids, (jobIds) => invoke<number>("retry_jobs", { jobIds }));
      } else if (action === "finished") {
        await runJobBatches("Removing from queue", ids, (jobIds) => dequeueWithProgress(ctx, jobIds, null, false));
      } else {
        await removePendingJobs({ jobIds: ids });
        if (activeQueue()?.id === q.id) {
          ids.forEach((id) => checkedJobIds.delete(id));
          syncEncodeSelectionUi();
          renderActionBar();
          renderSidebar();
        }
      }
    } catch (error) {
      showToast(String(error), "warn");
    } finally {
      bulkBusy = false;
    }
  }
  $<HTMLButtonElement>("btn-triage-skip-hevc").onclick = () => runTabBulkAction("modern");
  $<HTMLButtonElement>("btn-retry-failed").onclick = () => runTabBulkAction("retry");
  $<HTMLButtonElement>("btn-clear-completed").onclick = () => runTabBulkAction("finished");

  // Drag & Drop into active Resource Tab
  if (window.__MEDIA_SHACK_UI_TEST__) {
    // Native drops are off; prevent default WebView file navigation too.
    for (const type of ["dragover", "drop"]) {
      window.addEventListener(type, event => {
        if ((event as DragEvent).dataTransfer?.types.includes("Files")) {
          event.preventDefault();
          event.stopImmediatePropagation();
        }
      }, true);
    }
  } else tauriWindow.getCurrentWindow().onDragDropEvent((ev) => {
    if (ev.payload.type === "over") $("empty-drop-state").classList.add("drag-over");
    else if (ev.payload.type === "leave") $("empty-drop-state").classList.remove("drag-over");
    else if (ev.payload.type === "drop") {
      $("empty-drop-state").classList.remove("drag-over");
      const q = activeQueue();
      if (q && activeMode(q) === "edit") {
        const paths = ev.payload.paths;
        const singlePath = paths.length === 1 ? paths[0] : null;
        const looksLikeFolder = singlePath !== null && !/\.[a-z0-9]{2,5}$/i.test(singlePath);
        if (paths.length > 0 && (editWorkspaceState.activeTool === "hls" || (singlePath !== null && (isM3u8Path(singlePath) || looksLikeFolder)))) {
          editWorkspaceState.activeTool = "hls";
          editWorkspaceState.hlsDroppedPath = paths[0];
          editWorkspaceState.hlsDropNonce += 1;
        } else {
          void invoke("edit_add_local_clips", { queueId:q.id, paths }).then(() => {
            if (activeQueue()?.id === q.id && activeMode(activeQueue()) === "edit") return refreshEdit(q.id);
          }).catch(err => showToast(String(err),"warn"));
        }
      } else startImportFlow(ev.payload.paths);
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
      if (!busy && suspendedCount === 0) {
        if (settingsView.quitOnCloseWhenIdle) {
          await invoke("stop_and_quit");
          return;
        }
        forceAllowClose = true;
        return tauriWindow.getCurrentWindow().close();
      }
      const modalTitle = suspendedCount > 0 ? "Suspended Tasks Will Restart" : "Encoding Still in Progress";
      const modalBody: ModalBody = {
        kind: "message",
        paragraphs: [
          {
            segments: suspendedCount > 0
              ? [
                  { text: "Media Shack", bold: true },
                  { text: " has " },
                  { text: String(suspendedCount), bold: true },
                  { text: ` suspended transcoding task${suspendedCount === 1 ? "" : "s"}. Closing now will terminate them and any suspended tasks will have to restart from the beginning.` },
                ]
              : [
                  { text: "Media Shack", bold: true },
                  { text: " is currently processing jobs." },
                ],
          },
        ],
      };
      openModalEl(modalTitle, modalBody, [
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
      const interactiveSel = 'button, a, input, select, textarea, [role="tab"], .tab-item, .chrome-tab, .utility-menu, .window-controls-slot';
      header.addEventListener("mousedown", (e) => {
        if (e.buttons !== 1 || e.detail > 1) return;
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

  event.listen<{ message: string }>("forward_summary", (e) => {
    if (e.payload?.message) showToast(e.payload.message, "info");
  });
  event.listen<ImportProgress>("import_scan_progress", (e) => {
    const qid = e.payload.queue_id;
    if (qid) {
      const st = importScanByQueue.get(qid);
      if (st && !st.stopping && (!st.committing || e.payload.phase === "fingerprinting" || e.payload.phase === "saving")) {
        st.progress = e.payload;
        if (activeQueue()?.id === qid) renderImportScanBanner(activeQueue());
        syncFooterTasks();
      }
    }
  });
  event.listen<{ queue_id: string; done: number; total: number; current_file: string; active: boolean; job_files: [string, string][]; completed_job_id?: string | null; error_job_id?: string | null; error_message?: string | null }>("poster_warm_progress", (e) => {
    const p = e.payload;
    if (!p) return;
    if (p.completed_job_id || p.error_job_id || !p.active) {
      chromeState.bgLastRunAt = { ...chromeState.bgLastRunAt, previews: Math.floor(Date.now() / 1000) };
    }
    // Poster prefetch is a cache optimization, not a user job. Do not copy
    // thousands of filenames and rescan the whole task footer for every frame.
    chromeState.posterWarming = tasksView.policy.previews_enabled
      && !tasksView.policy.previews_paused && p.active && p.done < p.total;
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
  onAppEvent("ms-settings-dev-sandbox", (detail) => {
    const enabled = Boolean(detail?.enabled);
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
  onAppEvent("ms-bg-previews-paused", () => {
    lastWarmedPosterTabSig = "";
    chromeState.posterWarming = false;
  });
  onAppEvent("ms-settings-show-inline-preview", (detail) => {
    const enabled = detail?.enabled !== false;
    if (!enabled) {
      lastWarmedPosterTabSig = "";
      chromeState.posterWarming = false;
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
      chromeState.bgLastRunAt = { ...chromeState.bgLastRunAt, probing: Math.floor(Date.now() / 1000) };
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
    // A missing field in a visible row is not evidence of an active
    // background probe. Track only real worker events, keyed by queue.
    chromeState.probeTasks = Array.from(statsProgressByQueue, ([queueId, progress]) => ({
      id: "probe-" + queueId,
      label: "Reading media info " + progress.done.toLocaleString() + "/" + progress.total.toLocaleString(),
      detail: progress.current_file,
      percent: progress.total ? Math.min(99, Math.floor(100 * progress.done / progress.total)) : null,
    }));
    if (activeQueue()?.id === p.queue_id) {
      renderLineageBar();
      if (finished) {
        scheduleRefreshSnapshot(80);
      }
    }
    syncFooterTasks();
  });
  event.listen<{ queue_id: string; root_path: string | null; dirs_checked: number; percent: number; current_dir: string; stage?: string; detail?: string; active: boolean }>("rescan_progress", (e) => {
    const p = e.payload;
    if (!p || !p.queue_id) return;
    const key = p.root_path ? `${p.queue_id}::${p.root_path}` : p.queue_id;
    if (!p.active) {
      chromeState.bgLastRunAt = { ...chromeState.bgLastRunAt, scan: Math.floor(Date.now() / 1000) };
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

  event.listen("snapshot_changed", () => scheduleRefreshSnapshot(180));
  event.listen<{ queue_id: string; phase: string; done: number; total: number }>("tab_suggestion_progress", (e) => {
    const { queue_id, phase, done, total } = e.payload;
    const run = tagSuggestingQueues.get(queue_id);
    if (!run || run.stopping) return;
    run.label = total ? `${phase}: ${done.toLocaleString()} / ${total.toLocaleString()}` : phase;
    run.percent = total ? Math.floor(done * 100 / total) : null;
    if (activeQueue()?.id === queue_id && organizeState.watermarks) {
      organizeState.watermarks.tagProgress = run.label;
    }
    syncFooterTasks();
  });
  event.listen<TabTagExtractProgress>("tab-tag-extract-progress", (e) => {
    const p = e.payload;
    if (!p?.queue_id) return;
    if (!p.active) {
      tabTagExtractProgressByQueue.delete(p.queue_id);
      if (activeQueue()?.id === p.queue_id) {
        organizeState.tagExtractProgress = null;
      }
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
      organizeState.tagExtractProgress = buildTagExtractProgressView(next);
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
  event.listen<{ queue_id: string; job_id: string; progress: RecoveryProgress }>("repair_progress", (e) => {
    const p = e.payload;
    if (!p?.job_id || !p.progress || repairRuns.get(p.queue_id)?.current !== p.job_id) return;
    repairLiveProgress.set(p.job_id, p.progress);
    const q = activeQueue();
    if (q?.id === p.queue_id && activeMode(q) === "repair") renderRepairView(q, activeQueueJobs());
    syncFooterTasks();
  });
  event.listen<{ queue_id: string }>("edit_queue_changed", e => {
    if (activeMode(activeQueue()) === "edit" && activeQueue()?.id === e.payload.queue_id) void refreshEdit(e.payload.queue_id);
  });
  event.listen<VideoOpProgress>("video_op_progress", (e) => {
    if (e.payload) {
      editWorkspaceState.progress = e.payload;
    }
  });
  event.listen<PlaygroundSession>("playground_updated", (e) => {
    if (e.payload) {
      recordPlaygroundSession(e.payload);
    }
  });
  void invoke<PlaygroundSession | null>("playground_get_session")
    .then((sess) => {
      if (sess && !playgroundWorkspaceState.latestSession) recordPlaygroundSession(sess);
    })
    .catch(() => {});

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
      if (!sel || sel.dataset.msEnhanced === "1" || sel.hasAttribute("data-native-select") || sel.multiple || (sel.size && sel.size > 1)) return;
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
        const name = sel.getAttribute("aria-label");
        if (name && sel.hasAttribute("data-playground-select")) btn.setAttribute("aria-label", name);
        btn.disabled = Boolean(sel.disabled);
        wrap.classList.toggle("hidden", sel.classList.contains("hidden"));
      };
      sel._msSync = sync;
      // Keyboard navigation for the matrix pickers, including dynamically
      // disabled axes. Keep the same themed dropdown and change event.
      if (sel.hasAttribute("data-playground-select")) {
        btn.addEventListener("keydown", (event) => {
          if (!["ArrowUp", "ArrowDown", "Home", "End"].includes(event.key) || btn.disabled) return;
          event.preventDefault();
          event.stopPropagation();
          closeOpenMenu();
          const opts = Array.from(sel.options).filter((o) => !o.disabled);
          const current = opts.findIndex((o) => o.selected);
          const next = event.key === "Home" ? 0 : event.key === "End" ? opts.length - 1 :
            current + (event.key === "ArrowDown" ? 1 : -1);
          if (opts[next] && next !== current) {
            sel.value = opts[next].value;
            sel.dispatchEvent(new Event("change", { bubbles: true }));
          }
        });
      }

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
          const lblSpan = document.createElement("span");
          lblSpan.className = "truncate";
          lblSpan.textContent = opt.textContent || "";
          item.appendChild(lblSpan);
          if (opt.value === sel.value) {
            const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
            svg.setAttribute("width", "13");
            svg.setAttribute("height", "13");
            svg.setAttribute("viewBox", "0 0 24 24");
            svg.setAttribute("fill", "none");
            svg.setAttribute("stroke", "currentColor");
            svg.setAttribute("stroke-width", "2.5");
            svg.setAttribute("stroke-linecap", "round");
            svg.setAttribute("stroke-linejoin", "round");
            const poly = document.createElementNS("http://www.w3.org/2000/svg", "polyline");
            poly.setAttribute("points", "20 6 9 17 4 12");
            svg.appendChild(poly);
            item.appendChild(svg);
          }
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
    const pendingSelectRoots = new Set<Element>();
    let enhanceRaf = 0;
    const flushPendingSelects = () => {
      enhanceRaf = 0;
      for (const root of pendingSelectRoots) {
        if (!root.isConnected) continue;
        if (root instanceof HTMLSelectElement) enhance(root);
        else root.querySelectorAll("select").forEach(enhance);
      }
      pendingSelectRoots.clear();
    };
    const rootObs = new MutationObserver((muts) => {
      for (const m of muts) {
        if (m.target instanceof Element && m.target.closest("tbody, .tc-gallery-grid")) continue;
        for (const node of m.addedNodes) {
          if (node instanceof HTMLSelectElement) {
            pendingSelectRoots.add(node);
          } else if (node instanceof Element && node.childElementCount > 0) {
            pendingSelectRoots.add(node);
          }
        }
      }
      if (pendingSelectRoots.size > 0 && !enhanceRaf) {
        enhanceRaf = requestAnimationFrame(flushPendingSelects);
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
