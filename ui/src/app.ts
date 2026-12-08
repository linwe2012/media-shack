import { isCustomRecipe } from "./setup/recipe";
import type { QueueSettingsPatch } from "./setup/setup-types";
import { asElement, controlChecked, controlValue } from "./dom-controls";
import type { BatchResolveResult, CleanupCandidate, DedupeProgress, FileBatchProgress, ImportProgress, ImportScanResult, MoveByTagResult, ReviewResult, StagedOutputInfo, StartQueueResponse, StatsProgress, TrashBatchResult, TrashPreviewPlan } from "./file-commands";
import type { FrameComparison } from "./preview/preview-types";
import type { EncodeRecipe, RecoveryProgress, TabDedupeGroup } from "./app-domain";
import { MODES as MODE_META, isWorkspaceMode, type WorkspaceMode } from "./chrome/modes";
import { chromeState, defaultActions, showToast, type ModalBody, type ModalButton } from "./chrome/chrome.svelte";
import { settingsView, updateSettingsView, type SettingsModelDownloadProgress, type TagSuggestionRecord } from "./settings-view.svelte";
import { formatBytes as fmtBytes, formatDuration as fmtDuration } from "./format-media";
import type { AppSnapshot, QueueTab, JobRecord, JobProgressEvent, SpeedSample, PreflightReport, CommandArgs, JobDecision, TabOrganizeOverview, OutputConfig, VolumeSpaceInfo, TabWorkspaceMeta, TabJobsPage, TabDedupePage, JobListRow, TabJobRowsPage } from "./app-domain";
import { encodeState, type ColFilterPopoverView } from './encode/encode-state.svelte';
import { queuePageState } from './encode/queue-page-state.svelte';
import { repairWorkspaceState } from './repair/repair-workspace.svelte';
import { sidebarState } from './sidebar/sidebar-state.svelte';
import { organizeState, type OrganizeLargestEntry, type OrganizePagerView, type OrganizeSentinelView, type OrganizeSideTabId, type OrganizeTagExtractProgress } from './organize/organize-state.svelte';
import type { EncodeQueueRow, EncodeQueueSurfaceState } from './encode-queue-types';
import { tasksView } from './tasks-view.svelte';
import type { QueuePageGroupSummary, QueuePageRow, QueuePageViewState, QueuePageVisibleCols } from './queue-page-types';

export function startApp() {
  const { core, event, dialog, window: tauriWindow } = window.__TAURI__;
  const invoke = core.invoke;
  function $<T extends HTMLElement = HTMLElement>(id: string): T | null {
    return document.getElementById(id) as T | null;
  }
  const queryHtml = <T extends HTMLElement = HTMLElement>(root: ParentNode, selector: string): T | null =>
    root.querySelector(selector) as T | null;
  const queryHtmlAll = <T extends HTMLElement = HTMLElement>(root: ParentNode, selector: string): NodeListOf<T> =>
    root.querySelectorAll(selector) as NodeListOf<T>;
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
  let encodeRowsMountSeq = 0;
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
    if (encodeState.loadMore) {
      encodeState.loadMore.bgMetaText = buf.jobsDone
        ? `All ${buf.jobsLoadedCount.toLocaleString()} cached in memory`
        : `Loading in background: ${buf.jobsLoadedCount.toLocaleString()} / ${buf.totalCount.toLocaleString()}`;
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
    encodeState.rowsController?.updateRow(jobId, { posterUrl: jobPosterUrl(jobId), posterError: null });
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
  let queuePageRowsQueueId: string | null = null;
  let queuePageRowsColsSig: string | null = null;
  let queuePageRowsMountSeq = 0;
  let qpBatchBusy = false;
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
    const body: ModalBody = {
      kind: "message",
      paragraphs: [
        {
          compact: true,
          segments: [
            { text: "Remove " },
            { text: String(targets.length), bold: true },
            { text: ` unused encoded output file${targets.length === 1 ? "" : "s"}${totalBytes > 0 ? ` (${fmtBytes(totalBytes)})` : ""} from disk? Your original or replaced video files will remain untouched.` },
          ],
        },
        {
          muted: true,
          segments: [
            { text: "Move to Trash", bold: true },
            { text: " is recoverable. " },
            { text: "Delete Permanently", bold: true },
            { text: " immediately frees disk space (and works on network/external volumes without Trash)." },
          ],
        },
      ],
    };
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
    const body: ModalBody = {
      kind: "message",
      paragraphs: [
        {
          compact: true,
          segments: [
            { text: String(withOutputs.length), bold: true },
            { text: ` of the ${ids.length} item${ids.length === 1 ? "" : "s"} you are removing still ${withOutputs.length === 1 ? "has" : "have"} an unused encoded or partial output file on disk${totalBytes > 0 ? ` (${fmtBytes(totalBytes)})` : ""}.` },
          ],
        },
        {
          muted: true,
          segments: [{ text: "Choose whether to also clean up those output files or keep them on disk." }],
        },
      ],
    };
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
      let submitting = false;
      const rlState = {
        srcName,
        destName,
        inputBytesLabel: fmtBytes(job.input_bytes),
        outputBytesLabel: fmtBytes(outBytes),
        pctLarger,
        diffBytesLabel: fmtBytes(diffBytes),
        dontAskAgain: false,
        scope: "session" as "session" | "forever",
      };

      openModalEl("Replace with larger output?", { kind: "replaceLarger", state: rlState }, [
        { label: "Cancel", cls: "btn btn-secondary", onClick: closeModal },
        {
          label: "Replace Anyway",
          cls: "btn btn-warn",
          onClick: async () => {
            if (submitting) return;
            submitting = true;
            const { dontAskAgain, scope } = rlState;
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
    const st = tabDriveStatusByQueue.get(queueId);
    if (!st || !st.offline_mounts.length) {
      encodeState.driveOffline = null;
      return;
    }
    const mounts = st.offline_mounts.map((m) => m.mount_point).join(", ");
    encodeState.driveOffline = {
      mounts,
      offlineCount: st.offline_count,
      totalChecked: st.total_checked,
      checking: false,
      recheck: () => {
        if (encodeState.driveOffline) encodeState.driveOffline.checking = true;
        void refreshTabDriveStatus(queueId, true);
      },
    };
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
        renderStatsGraphView(q, jobs, { mode: "encode" });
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
      rescanning: rescanningQueues.has(q.id),
      rescan: () => rescanTabFolders(q),
    };
    if (exploreViewMode === "stats") {
      renderStatsGraphView(q, sorted.map(({ job }) => job), { mode: "explore", totalUnfiltered: jobs.length });
    } else {
      encodeState.exploreStatsView = null;
    }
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

  function updateDualProgressBarsDom(q: QueueTab, jobs: JobRecord[], prog: JobProgressEvent | null) {
    const m = computeDualProgressMetrics(q, jobs, prog);
    if (!m) return;
    if (queuePageState.view?.dualProgress) {
      const dp = queuePageState.view.dualProgress;
      dp.curTitle = m.curTitle;
      dp.curStat = m.curStat;
      dp.curPct = m.curPct;
      dp.curTone = m.curTone;
      dp.totTitle = m.totTitle;
      dp.totStat = m.totStat;
      dp.totOkPct = m.totOkPct;
      dp.totActivePct = m.totActivePct;
      dp.totErrPct = m.totErrPct;
      dp.totWarnPct = m.totWarnPct;
    }
    if (chromeState.encodeStrip) {
      const es = chromeState.encodeStrip;
      es.curPct = m.curPct;
      es.curTone = m.curTone;
      es.curStat = m.activeJob
        ? (["verifying", "publishing"].includes(m.activeJob.status) ? "99%" : `${m.curPct.toFixed(1)}%`)
        : m.curStat;
      es.totOkPct = m.totOkPct;
      es.totActivePct = m.totActivePct;
      es.totErrPct = m.totErrPct;
      es.totWarnPct = m.totWarnPct;
      es.totStat = m.totStat;
    }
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

  function renderBanners(q, _jobs) {
    const otherRunning = snapshot.queues.find((oq) =>
      oq.id !== q.id && oq.is_running && !oq.is_paused && snapshot.jobs.some((j) => j.queue_id === oq.id && ["encoding", "verifying"].includes(j.status))
    );
    if (q.waiting_reason || (otherRunning && q.is_running && !q.is_paused)) {
      const txt = q.waiting_reason || `Waiting: "${otherRunning.name}" is using the single-encoder engine.`;
      encodeState.waitingBanner = {
        text: txt,
        otherQueueName: otherRunning ? otherRunning.name : null,
        jumpToOther: otherRunning ? () => { void invoke("select_queue_tab", { queueId: otherRunning.id }); } : null,
      };
    } else {
      encodeState.waitingBanner = null;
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
    encodeState.colFilterPopover = null;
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
    if ($<HTMLInputElement>("enc-search-input") && document.activeElement !== $<HTMLInputElement>("enc-search-input")) {
      $<HTMLInputElement>("enc-search-input").value = encodeFilters.search;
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
    if ($<HTMLInputElement>("enc-search-input")) $<HTMLInputElement>("enc-search-input").value = "";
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
    const inp = $<HTMLInputElement>("enc-search-input");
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

    encodeState.activeChips = chips;
    encodeState.onEditChip = (col, anchor) => {
      if (col === "textRule") {
        closeColFilterPopover();
        if (!filterDrawerOpen) {
          filterDrawerOpen = true;
          syncEncodeFilterControls();
          renderFilterRulesDrawer();
        }
        requestAnimationFrame(() => $("fr-rule-val")?.focus());
        return;
      }
      if (encodeState.colFilterPopover?.sourceTag === `chip:${col}`) {
        closeColFilterPopover();
        return;
      }
      openColFilterPopover(col, anchor, `chip:${col}`);
    };
    encodeState.onClearChip = (k) => {
      closeColFilterPopover();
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
    encodeState.onClearAllChips = () => {
      closeColFilterPopover();
      resetAllEncodeFilters();
      renderQueueList(activeQueue(), activeQueueJobs());
      renderActionBar();
    };

    const moreBtn = $("btn-more-filters");
    if (moreBtn) {
      const nonSearchCount = chips.filter((c) => c.key !== "search").length;
      const lbl = $("lbl-more-filters");
      if (lbl) lbl.textContent = nonSearchCount > 0 ? `Filters (${nonSearchCount})` : "Filters";
      else moreBtn.textContent = nonSearchCount > 0 ? `Filters (${nonSearchCount})` : "Filters";
      moreBtn.classList.toggle("active", filterDrawerOpen || nonSearchCount > 0);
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
    if (!filterDrawerOpen) {
      encodeState.filterDrawer = null;
      return;
    }

    const sm = compileEncodeSearchMatcher();
    const matched = matchedJobs || allJobs.filter((j) => encodeFilterColumnMatch(j, sm));
    const selectableMatches = matched.filter(isEncodeSelectableJob);
    const matchBytes = selectableMatches.reduce((a, b) => a + (b.input_bytes || 0), 0);

    const codecCounts = new Map([["H.264", 0], ["AV1", 0], ["HEVC", 0], ["ProRes", 0]]);
    for (const j of allJobs) {
      const c = canonicalCodecLabel(j);
      if (!c) continue;
      codecCounts.set(c, (codecCounts.get(c) || 0) + 1);
    }
    const codecEntries = Array.from(codecCounts.entries())
      .filter(([name, cnt]) => cnt > 0 || ["H.264", "AV1", "HEVC", "ProRes"].includes(name))
      .map(([name, count]) => ({ name, count, active: encodeFilters.selectedCodecs.has(name) }));

    const bestSavingsActive = encodeFilters.codec === "non_modern" && encodeFilters.selectedCodecs.size === 0 && encodeFilters.sizeOp === "ge" && encodeFilters.minMb === 1024;
    const exclModernActive = encodeFilters.codec === "non_modern" && encodeFilters.selectedCodecs.size === 0;
    const bitrate20Active = encodeFilters.bitrateOp === "ge" && encodeFilters.minMbps === 20;
    const modernOnlyActive = encodeFilters.codec === "modern_only" && encodeFilters.selectedCodecs.size === 0;

    const includeCount = encodeFilters.textRules.filter((r) => r.action === "include").length;
    const ruleTargetLabel = frRuleDraft.target === "path" ? "Path" : frRuleDraft.target === "name" ? "File Name" : "Path & Name";
    const rulePlaceholder = frRuleDraft.mode === "regex"
      ? `${frRuleDraft.action === "exclude" ? "Exclude" : "Include"} regex pattern (e.g. sample|trailer)…`
      : frRuleDraft.target === "path"
        ? `${frRuleDraft.action === "exclude" ? "Exclude" : "Include"} folder or path text (e.g. /Archive/)…`
        : frRuleDraft.target === "name"
          ? `${frRuleDraft.action === "exclude" ? "Exclude" : "Include"} text in file name (e.g. 1080p, sample)…`
          : `${frRuleDraft.action === "exclude" ? "Exclude" : "Include"} path or text in video (Enter to add)…`;

    const sizeUnit: "GB" | "MB" = encodeFilters.sizeUnit === "MB" ? "MB" : "GB";
    const sizeValStr = encodeFilters.minMb > 0
      ? String(+(encodeFilters.minMb / (sizeUnit === "GB" ? 1024 : 1)).toFixed(2))
      : "";
    const mbpsValStr = encodeFilters.minMbps > 0 ? String(+Number(encodeFilters.minMbps).toFixed(1)) : "";
    const resValStr = encodeFilters.resHeight > 0 ? String(encodeFilters.resHeight) : "";
    const durUnit: "s" | "m" | "h" = ["s", "m", "h"].includes(encodeFilters.durUnit) ? encodeFilters.durUnit : "m";
    const durMult = durUnit === "h" ? 3600 : durUnit === "s" ? 1 : 60;
    const durValStr = encodeFilters.durSecs > 0 ? String(+(encodeFilters.durSecs / durMult).toFixed(2)) : "";

    const statusEntries = ([
      ["all", "All", allJobs.length],
      ["listed", "Ready", allJobs.filter((j) => !isQueuedJob(j) && j.status === "listed").length],
      ["selected", "Selected", allJobs.filter((j) => isEncodeSelectableJob(j) && checkedJobIds.has(j.id)).length],
      ["ready", "In Queue", allJobs.filter((j) => ["queued", "ready"].includes(j.status)).length],
      ["completed", "Completed", allJobs.filter((j) => j.status === "completed").length],
      ["needs_attention", "Needs Attention", allJobs.filter((j) => j.status === "needs_attention").length],
      ["failed", "Failed / Interrupted", allJobs.filter((j) => ["failed", "interrupted", "canceled"].includes(j.status)).length],
    ] as [string, string, number][])
      .filter(([val, , cnt]) => val === "all" || cnt > 0 || encodeFilters.status === val)
      .map(([value, label, count]) => ({ value, label, count, active: encodeFilters.status === value }));

    const refreshAll = () => {
      const q = activeQueue();
      const jobs = activeQueueJobs();
      renderQueueList(q, jobs);
      renderActionBar();
    };

    encodeState.filterDrawer = {
      open: true,
      bestSavingsActive,
      exclModernActive,
      bitrate20Active,
      modernOnlyActive,
      includeCount,
      textIncludeMatch: encodeFilters.textIncludeMatch,
      draftAction: frRuleDraft.action,
      draftTarget: frRuleDraft.target,
      draftMode: frRuleDraft.mode,
      draftValue: frRuleDraft.value,
      ruleTargetLabel,
      rulePlaceholder,
      textRules: encodeFilters.textRules.map((r) => ({
        id: r.id,
        action: r.action,
        scopeText: r.target === "path" ? "Path" : r.target === "name" ? "Name" : "Path & Name",
        valueText: r.mode === "regex" ? `/${r.value}/` : `"${r.value}"`,
        error: sm.ruleErrors?.get(r.id) ?? null,
      })),
      codecAnyActive: encodeFilters.selectedCodecs.size === 0 && encodeFilters.codec === "all",
      codecEntries,
      statusEntries,
      sizeOp: encodeFilters.sizeOp,
      sizeValStr,
      sizeUnit,
      minMb: encodeFilters.minMb,
      bitrateOp: encodeFilters.bitrateOp,
      mbpsValStr,
      minMbps: encodeFilters.minMbps,
      resOp: encodeFilters.resOp,
      resValStr,
      resHeight: encodeFilters.resHeight,
      durOp: encodeFilters.durOp,
      durValStr,
      durUnit,
      durSecs: encodeFilters.durSecs,
      selectableMatchCount: selectableMatches.length,
      totalMatchCount: matched.length,
      matchBytesLabel: fmtBytes(matchBytes),
      onClose: () => {
        filterDrawerOpen = false;
        encodeState.filterDrawer = null;
        syncEncodeFilterControls();
      },
      onClearAll: () => {
        resetAllEncodeFilters();
        refreshAll();
      },
      onSmartPreset: (k) => {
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
      },
      onToggleDraftAction: () => {
        frRuleDraft.action = frRuleDraft.action === "include" ? "exclude" : "include";
        renderFilterRulesDrawer();
      },
      onCycleDraftTarget: () => {
        const order: ("any" | "path" | "name")[] = ["any", "path", "name"];
        frRuleDraft.target = order[(order.indexOf(frRuleDraft.target) + 1) % order.length];
        renderFilterRulesDrawer();
      },
      onToggleDraftRegex: () => {
        frRuleDraft.mode = frRuleDraft.mode === "regex" ? "text" : "regex";
        renderFilterRulesDrawer();
      },
      onDraftValueInput: (value) => {
        frRuleDraft.value = value;
        if (encodeState.filterDrawer) encodeState.filterDrawer.draftValue = value;
      },
      onAddTextRule: () => {
        const val = frRuleDraft.value.trim();
        if (!val) return;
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
        refreshAll();
      },
      onSetIncludeMatch: (m) => {
        encodeFilters.textIncludeMatch = m;
        refreshAll();
      },
      onFlipTextRule: (rid) => {
        const rule = encodeFilters.textRules.find((r) => r.id === rid);
        if (rule) {
          rule.action = rule.action === "include" ? "exclude" : "include";
          refreshAll();
        }
      },
      onDeleteTextRule: (rid) => {
        encodeFilters.textRules = encodeFilters.textRules.filter((r) => r.id !== rid);
        refreshAll();
      },
      onCodecQuick: (mode) => {
        encodeFilters.selectedCodecs.clear();
        encodeFilters.codec = mode === "non_modern" ? "non_modern" : "all";
        refreshAll();
      },
      onToggleCodec: (c) => {
        encodeFilters.codec = "all";
        if (encodeFilters.selectedCodecs.has(c)) encodeFilters.selectedCodecs.delete(c);
        else encodeFilters.selectedCodecs.add(c);
        refreshAll();
      },
      onSelectStatus: (st) => {
        encodeFilters.status = encodeFilters.status === st && st !== "all" ? "all" : st;
        refreshAll();
      },
      onToggleSizeOp: () => {
        encodeFilters.sizeOp = encodeFilters.sizeOp === "lt" ? "ge" : "lt";
        refreshAll();
      },
      onToggleSizeUnit: (currentInput) => {
        encodeFilters.sizeUnit = encodeFilters.sizeUnit === "GB" ? "MB" : "GB";
        const val = parseFloat(currentInput || "");
        if (Number.isFinite(val) && val > 0) {
          encodeFilters.minMb = val * (encodeFilters.sizeUnit === "GB" ? 1024 : 1);
        }
        refreshAll();
      },
      onSizeInput: (raw) => {
        const val = parseFloat(raw);
        encodeFilters.minMb = Number.isFinite(val) && val > 0 ? val * (encodeFilters.sizeUnit === "GB" ? 1024 : 1) : 0;
        refreshAll();
      },
      onSizePreset: (v) => {
        encodeFilters.minMb = v;
        if (v >= 1024) encodeFilters.sizeUnit = "GB";
        else if (v > 0) encodeFilters.sizeUnit = "MB";
        refreshAll();
      },
      onToggleBitrateOp: () => {
        encodeFilters.bitrateOp = encodeFilters.bitrateOp === "lt" ? "ge" : "lt";
        refreshAll();
      },
      onBitrateInput: (raw) => {
        const val = parseFloat(raw);
        encodeFilters.minMbps = Number.isFinite(val) && val > 0 ? val : 0;
        refreshAll();
      },
      onBitratePreset: (v) => {
        encodeFilters.minMbps = v;
        refreshAll();
      },
      onToggleResOp: () => {
        encodeFilters.resOp = encodeFilters.resOp === "lt" ? "ge" : "lt";
        refreshAll();
      },
      onResInput: (raw) => {
        const val = parseFloat(raw);
        encodeFilters.resHeight = Number.isFinite(val) && val > 0 ? Math.round(val) : 0;
        refreshAll();
      },
      onResPreset: (v) => {
        encodeFilters.resHeight = v;
        refreshAll();
      },
      onToggleDurOp: () => {
        encodeFilters.durOp = encodeFilters.durOp === "lt" ? "ge" : "lt";
        refreshAll();
      },
      onToggleDurUnit: (currentInput) => {
        const order: EncodeFilters["durUnit"][] = ["m", "s", "h"];
        encodeFilters.durUnit = order[(order.indexOf(encodeFilters.durUnit) + 1) % order.length];
        const mult = encodeFilters.durUnit === "h" ? 3600 : encodeFilters.durUnit === "s" ? 1 : 60;
        const val = parseFloat(currentInput || "");
        if (Number.isFinite(val) && val > 0) {
          encodeFilters.durSecs = val * mult;
        }
        refreshAll();
      },
      onDurInput: (raw) => {
        const val = parseFloat(raw);
        const mult = encodeFilters.durUnit === "h" ? 3600 : encodeFilters.durUnit === "s" ? 1 : 60;
        encodeFilters.durSecs = Number.isFinite(val) && val > 0 ? val * mult : 0;
        refreshAll();
      },
      onDurPreset: (v) => {
        encodeFilters.durSecs = v;
        if (v >= 3600) encodeFilters.durUnit = "h";
        else if (v > 0) encodeFilters.durUnit = "m";
        refreshAll();
      },
      onDeselectMatches: () => {
        selectableMatches.forEach((j) => checkedJobIds.delete(j.id));
        refreshAll();
        renderSidebar();
      },
      onAddMatches: () => {
        selectableMatches.forEach((j) => checkedJobIds.add(j.id));
        refreshAll();
        renderSidebar();
      },
      onSelectMatches: () => {
        checkedJobIds.clear();
        selectableMatches.forEach((j) => checkedJobIds.add(j.id));
        refreshAll();
        renderSidebar();
      },
    };
  }

  function openColFilterPopover(colKey: string, anchorEl: HTMLElement, sourceTag = `col:${colKey}`) {
    const rect = anchorEl.getBoundingClientRect();
    const anchorLeft = rect.left;
    const anchorBottom = rect.bottom;
    const refreshList = () => {
      renderQueueList(activeQueue(), activeQueueJobs());
      renderActionBar();
    };

    if (colKey === "file") {
      const buildSearch = (): ColFilterPopoverView => {
        const sm = compileEncodeSearchMatcher();
        return {
          kind: "search",
          colKey,
          sourceTag,
          title: "Filter by Name",
          anchorLeft,
          anchorBottom,
          search: encodeFilters.search,
          searchMode: encodeFilters.searchMode,
          searchInvert: encodeFilters.searchInvert,
          valid: sm.valid,
          error: sm.error,
          onSearchInput: (val) => {
            encodeFilters.search = val;
            encodeState.colFilterPopover = buildSearch();
            renderQueueList(activeQueue(), activeQueueJobs());
          },
          onSearchMode: (mode) => {
            encodeFilters.searchMode = mode;
            encodeState.colFilterPopover = buildSearch();
            renderQueueList(activeQueue(), activeQueueJobs());
          },
          onSearchInvert: (checked) => {
            encodeFilters.searchInvert = checked;
            encodeState.colFilterPopover = buildSearch();
            renderQueueList(activeQueue(), activeQueueJobs());
          },
          onClose: closeColFilterPopover,
        };
      };
      encodeState.colFilterPopover = buildSearch();
      return;
    }

    if (colKey === "res") {
      const buildRes = (): ColFilterPopoverView => ({
        kind: "res_slider",
        colKey,
        sourceTag,
        title: "Filter Resolution",
        anchorLeft,
        anchorBottom,
        resOp: encodeFilters.resOp,
        resHeight: encodeFilters.resHeight,
        readout: formatResFilterLabel(encodeFilters.resOp, encodeFilters.resHeight),
        onOp: (op) => {
          encodeFilters.resOp = op;
          encodeState.colFilterPopover = buildRes();
          refreshList();
        },
        onHeight: (h) => {
          encodeFilters.resHeight = h;
          encodeState.colFilterPopover = buildRes();
          refreshList();
        },
        onClose: closeColFilterPopover,
      });
      encodeState.colFilterPopover = buildRes();
      return;
    }

    if (colKey === "duration" || colKey === "size" || colKey === "bitrate") {
      const numericSpecs = {
        duration: {
          title: "Filter Duration",
          opField: "durOp" as const,
          valField: "durSecs" as const,
          options: [[0, "Any Duration"], [60, "1 min"], [300, "5 min"], [900, "15 min"], [3600, "1 hour"]] as Array<[number, string]>,
          units: [["s", "sec", 1], ["m", "min", 60], ["h", "hr", 3600]] as Array<[string, string, number]>,
          placeholder: "e.g. 12",
        },
        size: {
          title: "Filter File Size",
          opField: "sizeOp" as const,
          valField: "minMb" as const,
          options: [[0, "Any Size"], [100, "100 MB"], [500, "500 MB"], [1024, "1 GB"], [2048, "2 GB"], [5120, "5 GB"]] as Array<[number, string]>,
          units: [["MB", "MB", 1], ["GB", "GB", 1024]] as Array<[string, string, number]>,
          placeholder: "e.g. 250",
        },
        bitrate: {
          title: "Filter Bitrate",
          opField: "bitrateOp" as const,
          valField: "minMbps" as const,
          options: [[0, "Any Bitrate"], [5, "5 Mbps"], [10, "10 Mbps"], [20, "20 Mbps"], [50, "50 Mbps"]] as Array<[number, string]>,
          units: [["Mbps", "Mbps", 1]] as Array<[string, string, number]>,
          placeholder: "e.g. 8.5",
        },
      };
      const cfg = numericSpecs[colKey];
      const curRaw = encodeFilters[cfg.valField] || 0;
      let picked = cfg.units[0];
      if (curRaw > 0) {
        for (let i = cfg.units.length - 1; i >= 0; i--) {
          if (curRaw >= cfg.units[i][2]) { picked = cfg.units[i]; break; }
        }
      }
      const initialInput = curRaw > 0 ? String(+(curRaw / picked[2]).toFixed(2)) : "";
      const initialUnit = picked[0];

      const buildNumeric = (): ColFilterPopoverView => ({
        kind: "numeric_custom",
        colKey,
        sourceTag,
        title: cfg.title,
        anchorLeft,
        anchorBottom,
        op: encodeFilters[cfg.opField] || "ge",
        currentVal: encodeFilters[cfg.valField] || 0,
        options: cfg.options,
        units: cfg.units,
        placeholder: cfg.placeholder,
        initialInput,
        initialUnit,
        onOp: (op) => {
          encodeFilters[cfg.opField] = op;
          encodeState.colFilterPopover = buildNumeric();
          if (encodeFilters[cfg.valField] > 0) refreshList();
        },
        onSelectOption: (val) => {
          encodeFilters[cfg.valField] = val;
          closeColFilterPopover();
          refreshList();
        },
        onApplyCustom: (num, mult) => {
          encodeFilters[cfg.valField] = Number.isFinite(num) && num > 0 ? num * mult : 0;
          closeColFilterPopover();
          refreshList();
        },
        onClose: closeColFilterPopover,
      });
      encodeState.colFilterPopover = buildNumeric();
      return;
    }

    if (colKey === "codec") {
      const buildCodec = (): ColFilterPopoverView => {
        const codecCounts = new Map<string, number>([["H.264", 0], ["AV1", 0], ["HEVC", 0], ["ProRes", 0]]);
        for (const j of activeQueueJobs()) {
          const c = canonicalCodecLabel(j);
          if (!c) continue;
          codecCounts.set(c, (codecCounts.get(c) || 0) + 1);
        }
        const entries = Array.from(codecCounts.entries())
          .filter(([name, cnt]) => cnt > 0 || encodeFilters.selectedCodecs.has(name))
          .sort((a, b) => b[1] - a[1])
          .map(([name, count]) => ({ name, count, checked: encodeFilters.selectedCodecs.has(name) }));
        const presets: Array<[string, string]> = [
          ["all", "All Codecs"],
          ["non_modern", "Exclude HEVC & AV1"],
          ["modern_only", "HEVC / AV1 only"],
        ];
        return {
          kind: "codec_multi",
          colKey,
          sourceTag,
          title: "Filter Codec",
          anchorLeft,
          anchorBottom,
          presets: presets.map(([value, label]) => ({
            value,
            label,
            active: encodeFilters.selectedCodecs.size === 0 && encodeFilters.codec === value,
          })),
          entries,
          onPreset: (val) => {
            encodeFilters.selectedCodecs.clear();
            encodeFilters.codec = val;
            closeColFilterPopover();
            refreshList();
          },
          onToggleCodec: (name) => {
            encodeFilters.codec = "all";
            if (encodeFilters.selectedCodecs.has(name)) encodeFilters.selectedCodecs.delete(name);
            else encodeFilters.selectedCodecs.add(name);
            refreshList();
            encodeState.colFilterPopover = buildCodec();
          },
          onClose: closeColFilterPopover,
        };
      };
      encodeState.colFilterPopover = buildCodec();
      return;
    }

    if (colKey === "target" || colKey === "status") {
      const listSpecs = {
        target: {
          title: "Filter Target Recipe",
          field: "target" as const,
          options: [["all", "All Recipes"], ["hevc", "HEVC"], ["av1", "AV1"], ["remux", "Remux"]] as Array<[string, string]>,
        },
        status: {
          title: "Filter Status",
          field: "status" as const,
          options: [
            ["all", "All Statuses"],
            ["listed", "Not Yet Queued"],
            ["selected", "Checked"],
            ["ready", "In Queue"],
            ["completed", "Completed"],
            ["needs_attention", "Needs Attention"],
            ["failed", "Failed / Interrupted"],
          ] as Array<[string, string]>,
        },
      };
      const cfg = listSpecs[colKey];
      const curVal = encodeFilters[cfg.field];
      encodeState.colFilterPopover = {
        kind: "list",
        colKey,
        sourceTag,
        title: cfg.title,
        anchorLeft,
        anchorBottom,
        options: cfg.options.map(([value, label]) => ({ value, label, active: curVal === value })),
        onSelect: (val) => {
          encodeFilters[cfg.field] = val;
          closeColFilterPopover();
          refreshList();
        },
        onClose: closeColFilterPopover,
      };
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
      renderStatsGraphView(q, jobs, { mode: "encode" });
    } else if (activeMode(q) === "explore" && exploreViewMode === "stats") {
      renderStatsGraphView(q, jobs, { mode: "explore" });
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
    encodeState.rowsController?.updateRow(updatedJob.id, {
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

  function renderStatsGraphView(q: QueueTab, rawJobs: JobRecord[], opts: { mode?: WorkspaceMode; totalUnfiltered?: number } = {}) {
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

    const codecMap = new Map<string, { label: string; count: number; bytes: number; isModern: boolean; pending: boolean }>();
    for (const x of infos) {
      const key = x.job.probe ? (x.canon || x.info.codec || "OTHER") : "Computing stats…";
      const cur = codecMap.get(key) || { label: key, count: 0, bytes: 0, isModern: Boolean(x.job.probe && isModernCodec(x.info.codec)), pending: !x.job.probe };
      cur.count += 1;
      cur.bytes += x.job.input_bytes || 0;
      codecMap.set(key, cur);
    }
    const rawCodecBuckets = Array.from(codecMap.values()).sort((a, b) => b.bytes - a.bytes);
    const maxCodecBytes = Math.max(1, ...rawCodecBuckets.map((b) => b.bytes));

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
    const rawSizeBuckets = sizeDefs.map((d) => {
      const items = jobs.filter((j) => (j.input_bytes || 0) >= d.min && (j.input_bytes || 0) < d.max);
      return { label: d.label, count: items.length, bytes: items.reduce((a, j) => a + (j.input_bytes || 0), 0) };
    });
    const maxSizeBytes = Math.max(1, ...rawSizeBuckets.map((b) => b.bytes));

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
      const cur = resMap.get(key)!;
      cur.count += 1;
      cur.bytes += x.job.input_bytes || 0;
    }
    const rawResBuckets = Array.from(resMap.values()).filter((b) => b.count > 0);
    const maxResBytes = Math.max(1, ...rawResBuckets.map((b) => b.bytes));

    const brDefs = [
      { label: "> 20 Mbps (Very High)", match: (m: number) => m > 20 },
      { label: "10 – 20 Mbps (High)", match: (m: number) => m >= 10 && m <= 20 },
      { label: "4 – 10 Mbps (Medium)", match: (m: number) => m >= 4 && m < 10 },
      { label: "< 4 Mbps (Compact)", match: (m: number) => m > 0 && m < 4 },
      { label: "Unknown / Pending", match: (m: number) => !m || m <= 0 },
    ];
    const rawBrBuckets = brDefs.map((d) => {
      const items = infos.filter((x) => d.match(x.info.mbps));
      return { label: d.label, count: items.length, bytes: items.reduce((a, x) => a + (x.job.input_bytes || 0), 0) };
    }).filter((b) => b.count > 0);
    const maxBrBytes = Math.max(1, ...rawBrBuckets.map((b) => b.bytes));

    const durDefs = [
      { label: "< 1 min", min: 0.01, max: 60 },
      { label: "1 – 5 min", min: 60, max: 300 },
      { label: "5 – 15 min", min: 300, max: 900 },
      { label: "15 – 60 min", min: 900, max: 3600 },
      { label: "1h+", min: 3600, max: Infinity },
    ];
    const rawDurBuckets = durDefs.map((d) => {
      const items = infos.filter((x) => (x.info.dur || 0) >= d.min && (x.info.dur || 0) < d.max);
      return { label: d.label, count: items.length, bytes: items.reduce((a, x) => a + (x.job.input_bytes || 0), 0) };
    }).filter((b) => b.count > 0);
    const maxDurBytes = Math.max(1, ...rawDurBuckets.map((b) => b.bytes));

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
    const rawExtBuckets = Array.from(extMap.values()).sort((a, b) => b.bytes - a.bytes).slice(0, 5);
    const maxExtBytes = Math.max(1, ...rawExtBuckets.map((b) => b.bytes));
    const topAudio = Array.from(audioMap.entries()).sort((a, b) => b[1] - a[1]).slice(0, 3);

    const rawTopItems = statsTopMode === "bitrate"
      ? [...infos].filter((x) => x.info.mbps > 0).sort((a, b) => (b.info.mbps || 0) - (a.info.mbps || 0)).slice(0, 8)
      : [...infos].sort((a, b) => (b.job.input_bytes || 0) - (a.job.input_bytes || 0)).slice(0, 8);
    const maxTopVal = statsTopMode === "bitrate"
      ? Math.max(1, rawTopItems[0]?.info?.mbps || 1)
      : Math.max(1, rawTopItems[0]?.job?.input_bytes || 1);

    const pctShare = (bytes: number) => (totalBytes > 0 ? ((bytes / totalBytes) * 100).toFixed(1) : "0.0");
    const view = {
      queueName: q.name,
      isEncodeMode,
      isFiltered,
      totalFiles,
      unfilteredCount,
      probedCount: probedJobs.length,
      totalBytesLabel: fmtBytes(totalBytes),
      totalDurationLabel: fmtDuration(totalDur),
      medianBytesLabel: medianBytes > 0 ? fmtBytes(medianBytes) : "",
      reencodeBytesLabel: fmtBytes(reencodeBytes),
      reencodeCount: reencodeItems.length,
      reencodeSharePct: totalBytes > 0 ? Math.round((reencodeBytes / totalBytes) * 100) : 0,
      modernBytesLabel: fmtBytes(modernBytes),
      modernCount: modernItems.length,
      modernSharePct: totalBytes > 0 ? Math.round((modernBytes / totalBytes) * 100) : 0,
      avgBrMbps,
      peakBrMbps,
      codecBuckets: rawCodecBuckets.map((b) => ({
        label: b.label,
        count: b.count,
        bytesLabel: fmtBytes(b.bytes),
        sharePct: pctShare(b.bytes),
        widthPct: Math.max(2, Math.round((b.bytes / maxCodecBytes) * 100)),
        isModern: b.isModern,
        pending: b.pending,
      })),
      sizeBuckets: rawSizeBuckets.map((b) => ({
        label: b.label,
        count: b.count,
        bytesLabel: fmtBytes(b.bytes),
        sharePct: pctShare(b.bytes),
        widthPct: b.bytes > 0 ? Math.max(2, Math.round((b.bytes / maxSizeBytes) * 100)) : 0,
      })),
      resBuckets: rawResBuckets.map((b) => ({
        label: b.label,
        count: b.count,
        bytesLabel: fmtBytes(b.bytes),
        sharePct: pctShare(b.bytes),
        widthPct: Math.max(2, Math.round((b.bytes / maxResBytes) * 100)),
      })),
      brBuckets: rawBrBuckets.map((b) => ({
        label: b.label,
        count: b.count,
        bytesLabel: fmtBytes(b.bytes),
        sharePct: pctShare(b.bytes),
        widthPct: Math.max(2, Math.round((b.bytes / maxBrBytes) * 100)),
      })),
      durBuckets: rawDurBuckets.map((b) => ({
        label: b.label,
        count: b.count,
        bytesLabel: fmtBytes(b.bytes),
        sharePct: pctShare(b.bytes),
        widthPct: Math.max(2, Math.round((b.bytes / maxDurBytes) * 100)),
      })),
      extBuckets: rawExtBuckets.map((b) => ({
        label: b.label,
        count: b.count,
        bytesLabel: fmtBytes(b.bytes),
        sharePct: pctShare(b.bytes),
        widthPct: Math.max(2, Math.round((b.bytes / maxExtBytes) * 100)),
      })),
      tenBitCount,
      hdrCount,
      highFpsCount,
      vfrCount,
      topAudio,
      topMode: statsTopMode,
      topItems: rawTopItems.map((x) => {
        const val = statsTopMode === "bitrate" ? (x.info.mbps || 0) : (x.job.input_bytes || 0);
        return {
          id: x.job.id,
          fileName: jobFileName(x.job),
          codec: x.info.codec,
          res: x.info.res,
          mbps: x.info.mbps,
          bytesLabel: fmtBytes(x.job.input_bytes),
          isModern: isModernCodec(x.info.codec),
          widthPct: Math.max(2, Math.round((val / maxTopVal) * 100)),
        };
      }),
      onHoverChange: (hovering: boolean) => {
        isChartInteracting = hovering;
        if (!hovering) {
          flushDeferredRender();
          flushDeferredStatsRedraw();
        }
      },
      onClearFilters: () => {
        isChartInteracting = false;
        resetAllEncodeFilters();
        renderStatsGraphView(q, rawJobs, opts);
        renderActionBar();
      },
      onFilterNonModern: () => {
        isChartInteracting = false;
        void (async () => {
          if (activeMode(q) !== "encode") {
            await invoke("set_queue_tab_type", { queueId: q.id, tabType: "encode" });
          }
          resetAllEncodeFilters();
          encodeFilters.codec = "non_modern";
          setActiveEncodeSubView(q, "list");
          renderWorkspace();
          renderActionBar();
        })();
      },
      onBackToList: () => {
        isChartInteracting = false;
        if (opts.mode === "explore") {
          exploreViewMode = "list";
          renderExploreView(q, rawJobs);
        } else {
          setActiveEncodeSubView(q, "list");
          renderWorkspace();
          renderActionBar();
        }
      },
      onChangeTopMode: (nextMode: "largest" | "bitrate") => {
        statsTopMode = nextMode;
        renderStatsGraphView(q, rawJobs, opts);
      },
      onSelectCodec: (codecName: string) => {
        isChartInteracting = false;
        void (async () => {
          if (activeMode(q) !== "encode") {
            await invoke("set_queue_tab_type", { queueId: q.id, tabType: "encode" });
          }
          resetAllEncodeFilters();
          encodeFilters.selectedCodecs.add(codecName);
          setActiveEncodeSubView(q, "list");
          renderWorkspace();
          renderActionBar();
        })();
      },
      onSelectJob: (jobId: string) => {
        selectedJobId = jobId;
        sidebarMode = "job";
        sidebarOpen = true;
        renderSidebar();
      },
    };
    if (opts.mode === "explore") {
      encodeState.exploreStatsView = view;
    } else {
      encodeState.statsView = view;
    }
  }

  function renderEncodeLoadMoreBar(q: QueueTab, cache: PagedJobsCache | null, bgInfo?: { buf: BgTabBuffer; limitKey: string; shown: number } | null) {
    const shownCount = bgInfo ? bgInfo.shown : (cache ? cache.items.length : 0);
    const totalCount = bgInfo ? bgInfo.buf.totalCount : (cache ? cache.totalCount : 0);
    const totalBytes = bgInfo ? bgInfo.buf.totalBytes : (cache ? cache.totalBytes : 0);
    if ((!bgInfo && !cache) || shownCount >= totalCount) {
      encodeState.loadMore = null;
      return;
    }
    const remaining = Math.max(0, totalCount - shownCount);
    const step = Math.min(200, remaining);
    const isLoading = Boolean(cache?.loading);
    const bgMetaText = bgInfo
      ? (bgInfo.buf.jobsDone
          ? `All ${bgInfo.buf.jobs.length.toLocaleString()} cached in memory`
          : `Loading in background: ${bgInfo.buf.jobs.length.toLocaleString()} / ${bgInfo.buf.totalCount.toLocaleString()}`)
      : "from SQLite cache";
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
        if (encodeState.loadMore) encodeState.loadMore.loading = true;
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
    encodeState.loadMore = {
      shownCount,
      totalCount,
      totalBytesLabel: fmtBytes(totalBytes),
      bgMetaText,
      step,
      loading: isLoading,
      onLoadMore: () => { void loadNext(); },
    };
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
    const needsRemount = !encodeState.rowsSurface || encodeRowsQueueId !== q.id || encodeRowsCompact !== compact || encodeRowsViewMode !== encodeViewMode || encodeRowsShowPreview !== showEncodePreviewCol || encodeRowsColsSig !== colsSig;
    if (needsRemount) {
      encodeRowsQueueId = q.id;
      encodeRowsCompact = compact;
      encodeRowsViewMode = encodeViewMode;
      encodeRowsShowPreview = showEncodePreviewCol;
      encodeRowsColsSig = colsSig;
      encodeRowsIsVirtual = false;
      const currentViewMode = encodeViewMode;
      encodeState.rowsSurface = {
        mountKey: `${q.id}:${compact}:${currentViewMode}:${showEncodePreviewCol}:${colsSig}:${++encodeRowsMountSeq}`,
        initialState: surfaceState,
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
                encodeState.rowsController?.updateSelection(jid, targetChecked);
              }
              lastEncodeCheckedId = id;
              syncEncodeSelectionUi(); renderActionBar(); renderSidebar();
              return;
            }
          }
          checked ? checkedJobIds.add(id) : checkedJobIds.delete(id);
          lastEncodeCheckedId = id;
          encodeState.rowsController?.updateSelection(id, checked);
          syncEncodeSelectionUi(id); renderActionBar(); renderSidebar();
        },
        onToggleAll: (checked) => {
          renderedEncodeJobs.filter(isEncodeSelectableJob).forEach((job) => {
            checked ? checkedJobIds.add(job.id) : checkedJobIds.delete(job.id);
            encodeState.rowsController?.updateSelection(job.id, checked);
          });
          if (!checked) lastEncodeCheckedId = null;
          syncEncodeSelectionUi(); renderActionBar(); renderSidebar();
        },
        onSelect: (id) => {
          selectedJobId = id; sidebarMode = "job"; sidebarOpen = true;
          encodeState.rowsController?.updateSelected(id); renderSidebar();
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
          if (encodeState.colFilterPopover?.sourceTag === `col:${col}`) closeColFilterPopover();
          else openColFilterPopover(col, button, `col:${col}`);
        },
        onBatchAction: async (ids, action) => {
          if (!ids.length) return;
          const aq = activeQueue();
          if (!aq) return;
          if (action === "batch-clear-selection") {
            for (const id of ids) {
              checkedJobIds.delete(id);
              encodeState.rowsController?.updateSelection(id, false);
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
        onMounted: (ctrl) => {
          const table = ctrl.getTable();
          if (table && !compact && currentViewMode === "list") {
            initResizableTable(table, encCols, encodeColWidths, ENCODE_COL_DEFAULTS, "ms_encode_col_widths_v8", (next) => { encodeColWidths = next; }, true);
          }
        },
      };
    } else if (encodeState.rowsController) {
      if (cacheMatches && !encodeRowsIsVirtual) encodeState.rowsController.updateVisibility(visibleIds, surfaceState);
      else encodeState.rowsController.update(surfaceState);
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
    if (!encodeState.rowsSurface || encodeRowsQueueId !== q.id || encodeRowsCompact !== false || encodeRowsViewMode !== encodeViewMode || encodeRowsShowPreview !== showEncodePreviewCol || encodeRowsColsSig !== virtualColsSig) {
      renderEncodeRowsSurface(q, loadedJobs, loadedJobs, false);
    }
    encodeRowsCache = null;
    encodeRowsIsVirtual = true;
    encodeState.rowsController?.update(surfaceState);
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
      if (!changedId || job.id === changedId) encodeState.rowsController?.updateSelection(job.id, checked);
    }
    const pill = $("lbl-encode-sel-pill");
    if (pill) {
      pill.textContent = `${checkedCount} selected (${fmtBytes(checkedBytes)})`;
      pill.classList.toggle("hidden", checkedCount === 0);
    }
    $("btn-desel-all")?.classList.toggle("hidden", checkedCount === 0);
    encodeState.rowsController?.updateMasterSelection(
      selectableVisible > 0 && checkedVisible === selectableVisible,
      checkedVisible > 0 && checkedVisible < selectableVisible,
    );
  }

  function updateEncodeProgressRow(id, prog, _detailed) {
    encodeState.rowsController?.updateProgress(id, buildProgressSummary(prog, _detailed));
  }

  function buildProgressSummary(prog, forQueueTable) {
    const dur = prog.duration_secs || 1;
    const pct = Math.min(100, Math.max(0, (prog.out_time_secs / dur) * 100));
    const parts = [`${pct.toFixed(1)}%`];
    if (prog.speed) parts.push(`${prog.speed.toFixed(2)}x`);
    if (!forQueueTable) {
      const ratio = prog.est_final_ratio && prog.est_final_ratio > 0 ? prog.est_final_ratio : null;
      const savedPct = ratio ? Math.round((1 - 1 / ratio) * 100) : 0;
      parts.push(prog.bytes_written > 0 ? fmtBytes(prog.bytes_written) : "0 B");
      if (ratio) parts.push(`${ratio.toFixed(2)}:1 (${savedPct >= 0 ? `-${savedPct}%` : `+${Math.abs(savedPct)}%`})`);
    }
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
        detail: `Now ${prog.bytes_written > 0 ? fmtBytes(prog.bytes_written) : "0 B"}${suffix}`,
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

  function syncQueueTelemetry(job: JobRecord | null, prog: JobProgressEvent | null, history: SpeedSample[]) {
    if (!job) {
      queuePageState.telemetry = null;
      return;
    }
    const targetProg = getJobLiveProgress(job.id, prog);
    const s = computeQueueTelemetryState(job, targetProg, history);
    if (!s) {
      queuePageState.telemetry = null;
      return;
    }
    const runningJobs = getOrderedActiveQueueJobs(job.queue_id);
    const extraCount = Math.max(0, runningJobs.length - 1);
    const summaryParts = [s.progMain];
    if (s.speedMain && s.speedMain !== "—") summaryParts.push(s.speedMain);
    const etaMatch = s.progSub.match(/ETA\s+[^·]+/);
    if (etaMatch) summaryParts.push(etaMatch[0].trim());
    if (s.ratioMain && s.ratioMain !== "Estimating…") summaryParts.push(`Est. ${s.ratioMain}`);
    const runningItems = runningJobs.length > 1
      ? runningJobs.map((rj) => {
          const rp = getJobLiveProgress(rj.id);
          const dur = rp?.duration_secs || rj.probe?.format?.duration_secs || 0;
          const pct = ["verifying", "publishing"].includes(rj.status)
            ? 99
            : (dur > 0 && rp ? Math.min(100, Math.max(0, (rp.out_time_secs / dur) * 100)) : 0);
          const spd = rp?.speed && rp.speed > 0 ? `${rp.speed.toFixed(2)}x` : "";
          const eta = rp?.eta_secs && rp.eta_secs > 0 ? `ETA ${fmtDuration(rp.eta_secs)}` : "";
          const meta = [`${pct.toFixed(1)}%`, spd, eta].filter(Boolean).join(" · ");
          return { id: rj.id, fileName: jobFileName(rj), pct, meta, active: rj.id === job.id };
        })
      : [];
    const refreshTelemetry = () => {
      const aq = activeQueue();
      const aJob = aq ? resolveTelemetryTargetJob(aq.id) : null;
      syncQueueTelemetry(aJob, aJob ? getJobLiveProgress(aJob.id) : null, liveSpeedHistory);
    };
    queuePageState.telemetry = {
      jobId: job.id,
      statusLabel: statusLabel(job.status),
      fileName: jobFileName(job),
      sourcePath: job.source_path,
      oneLineStats: summaryParts.join(" · "),
      extraCount,
      runningCount: runningJobs.length,
      elapsedText: s.elapsedText,
      detailsExpanded: telemetryDetailsExpanded,
      chartExpanded: telemetryChartExpanded,
      chartMetric: telemetryChartMetric,
      runningItems,
      ratioIsLarger: s.ratioIsLarger,
      ratioMain: s.ratioMain,
      ratioSub: s.ratioSub,
      outMain: s.outMain,
      outSub: s.outSub,
      speedMain: s.speedMain,
      speedSub: s.speedSub,
      progMain: s.progMain,
      progSub: s.progSub,
      chartTitle: s.chartTitle,
      chartLegendHtml: s.chartLegend,
      chartBodyHtml: s.chartBody,
      onToggleDetails: () => {
        telemetryDetailsExpanded = !telemetryDetailsExpanded;
        refreshTelemetry();
      },
      onPickJob: (jid) => {
        telemetrySelectedJobId = jid;
        refreshTelemetry();
      },
      onToggleChart: () => {
        telemetryChartExpanded = !telemetryChartExpanded;
        refreshTelemetry();
      },
      onSelectMetric: (nextMetric, fromKpi) => {
        if (fromKpi && telemetryChartExpanded && telemetryChartMetric === nextMetric) {
          telemetryChartExpanded = false;
        } else {
          telemetryChartMetric = nextMetric;
          telemetryChartExpanded = true;
        }
        refreshTelemetry();
      },
    };
  }

  function updateQueueTelemetryDom(prog) {
    const aq = activeQueue();
    if (!aq || !prog?.queue_id || prog.queue_id !== aq.id) return;
    const targetJob = resolveTelemetryTargetJob(aq.id);
    if (!targetJob) return;
    syncQueueTelemetry(targetJob, getJobLiveProgress(targetJob.id, prog), liveSpeedHistory);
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
    queuePageState.rowsController?.updateProgress(job.id, buildProgressSummary(progress, true), buildQueueCompressionView(job, progress), buildQueueBitrateDiffView(job, progress));
  }

  function openEnqueueConsentModal(q, resp, jobIds) {
    openModalEl(
      "Confirm Batch Source Cleanup",
      {
        kind: "message",
        paragraphs: [
          {
            segments: [
              { text: `Automatic Trash is enabled for "${q.name}".`, bold: true },
              { text: ` Move ${resp.consent_jobs.length} verified originals (${fmtBytes(resp.consent_total_bytes)}) to OS Trash after full decode verification?` },
            ],
          },
        ],
      },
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
    openModalEl(
      "Confirm Automatic Cleanup to Resume Queue",
      {
        kind: "message",
        paragraphs: [
          {
            segments: [
              { text: "Trash after verification is enabled", bold: true },
              { text: ` on ${resp.consent_jobs.length} queued file(s) (${fmtBytes(resp.consent_total_bytes)}).` },
            ],
          },
        ],
      },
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
    if (!q || !snapshot) return;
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
    const decidedUnusedJobs = allMultiCodecGroups
      .filter((g) => g.decided)
      .flatMap((g) => g.jobs.filter(jobHasDeletableOutput));

    const telJob = resolveTelemetryTargetJob(q.id, allQueued);
    syncQueueTelemetry(telJob, telJob ? getJobLiveProgress(telJob.id, activeProg) : null, liveSpeedHistory);

    const multiCodecGroupsView = isMultiCodecView
      ? visibleMultiCodecGroups.map((group) => {
          const first = group.jobs[0];
          const info = jobVideoInfo(first);
          const srcMetaParts = [info.codec, info.res !== "—" ? info.res : "", fmtBytes(first.input_bytes)].filter(Boolean);
          const unusedInGroup = group.decided ? group.jobs.filter(jobHasDeletableOutput) : [];
          const unusedBytes = unusedInGroup.reduce((acc, j) => acc + deletableOutputBytes(j), 0);
          return {
            sourcePath: group.sourcePath,
            fileName: jobFileName(first),
            srcMeta: srcMetaParts.join(" · "),
            decided: group.decided,
            unusedCount: unusedInGroup.length,
            unusedBytesLabel: fmtBytes(unusedBytes),
            rows: group.jobs.map((job) => {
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
              let replaceBtnKind: "none" | "done" | "pending_sibling" | "active" = "none";
              if (job.status === "completed") {
                if (isThisReplaced) replaceBtnKind = "done";
                else if (canReplace && hasPendingSibling) replaceBtnKind = "pending_sibling";
                else if (canReplace) replaceBtnKind = "active";
              }
              return {
                jobId: job.id,
                selected: job.id === selectedJobId,
                orderLabel: String(runOrderByJobId.get(job.id) ?? "—"),
                recipeLabel,
                destName,
                completedWithOut: job.status === "completed" && outBytes > 0,
                isLarger,
                ratioLabel: fmtRatio(job.input_bytes, outBytes),
                outSubLabel: `Out ${fmtBytes(outBytes)}${timeStr ? ` · ${timeStr}` : ""}`,
                statusLabel: statusLabel(job.status),
                statusBadgeClass: statusBadgeClass(job.status),
                showOutputBtn: job.status === "completed" && Boolean(job.destination_path),
                replaceBtnKind,
                replaceBtnClass: isLarger ? "btn-replace-warn" : group.decided ? "btn-secondary" : "btn-replace-active",
                replaceBtnLabel: group.decided ? "Use This" : "Replace",
                replaceBtnTitle: isLarger
                  ? "Output is larger than the original file — click to confirm replacing original"
                  : group.decided
                    ? "Replace with this version instead"
                    : "Replace original file with this output (moves original to Trash)",
              };
            }),
          };
        })
      : [];

    const jobById = new Map<string, JobRecord>(allQueued.map((j) => [j.id, j]));
    queuePageState.view = {
      queueId: q.id,
      filter: queuePageFilter,
      counts: {
        all: scopedQueued.length,
        active: activeList.length,
        completed: completedList.length,
        actionable: undecidedList.length,
        failed: failedList.length,
      },
      sameVideoPath: queuePageSameVideoPath,
      sameVideoName,
      groupBySource: queuePageGroupBySource,
      curParallel,
      parallelOpts,
      curParallelLabel,
      prioShortLabel,
      priority: (q.priority === "normal" || q.priority === "below_normal" ? q.priority : "background"),
      visibleCols: { ...queueTableCols },
      allRecoverableCount: allRecoverable.length,
      checkedRecoverableCount: checkedRecoverable.length,
      retryableCount: retryableIds.length,
      finishedCount: finishedIds.length,
      isActionableView,
      isMultiCodecView,
      undecidedCount: undecidedList.length,
      visibleMultiCodecCount: visibleMultiCodecGroups.length,
      allMultiCodecCount: allMultiCodecGroups.length,
      decidedUnusedCount: decidedUnusedJobs.length,
      multiCodecIncludeDecided,
      checkedRemovableCount: checkedRemovable.length,
      sameIssueExpandableCount: sameIssueExpandable.length,
      checkedRetryableCount: checkedRetryable.length,
      checkedRequeueableCount: checkedRequeueable.length,
      multiCodecGroups: multiCodecGroupsView,
      allQueuedCount: allQueued.length,
      visibleCount: visible.length,
      onSelectFilter: (nextFilter) => {
        queuePageFilter = nextFilter;
        persistActiveTabFiltersIfChanged(q);
        renderTabQueueView(q, tabJobs);
      },
      onClearSameVideo: () => {
        queuePageSameVideoPath = null;
        renderTabQueueView(q, tabJobs);
      },
      onToggleGroupBySource: () => {
        queuePageGroupBySource = !queuePageGroupBySource;
        persistActiveTabFiltersIfChanged(q);
        renderTabQueueView(q, tabJobs);
      },
      onSelectParallel: (limit) => {
        if (!Number.isFinite(limit) || limit < 1 || limit > 8 || limit === curParallel) return;
        void (async () => {
          await invoke("set_parallel_encode_limit", { limit });
          await refreshSnapshot();
          showToast(limit === 1 ? "Parallel encodes set to 1." : `Parallel encodes set to ${limit}.`, "success");
        })();
      },
      onSelectPriority: (nextPrio) => {
        void (async () => {
          await patchActiveQueueSettings((p) => { p.priority = nextPrio; });
          const labels = { background: "Low CPU (Background)", below_normal: "Quiet CPU (Below Normal)", normal: "Normal CPU (Full Speed)" };
          showToast(`Queue CPU priority set to ${labels[nextPrio] || nextPrio}.`, "info");
        })();
      },
      onToggleCol: (key) => {
        queueTableCols = { ...queueTableCols, [key]: !queueTableCols[key] };
        try { localStorage.setItem("ms_queue_table_cols", JSON.stringify(queueTableCols)); } catch {}
        renderTabQueueView(q, tabJobs);
      },
      onResetColWidths: () => {
        queueColWidths = { ...QUEUE_COL_DEFAULTS };
        saveColWidths("ms_queue_col_widths_v8", queueColWidths);
        queuePageRowsColsSig = null;
        renderTabQueueView(q, tabJobs);
      },
      onResolveAll: () => openBatchResolveModal(allRecoverable.map((x) => x.id)),
      onRetryAll: () => {
        if (qpBatchBusy || retryableIds.length === 0) return;
        qpBatchBusy = true;
        void invoke("retry_jobs", { jobIds: retryableIds })
          .then(() => { retryableIds.forEach((id) => queueCheckedIds.delete(id)); })
          .catch((error) => showToast(String(error), "warn"))
          .finally(() => { qpBatchBusy = false; });
      },
      onClearFinished: () => {
        const finishedJobs = allQueued.filter((j) => finishedIds.includes(j.id));
        if (qpBatchBusy || !finishedJobs.length) return;
        qpBatchBusy = true;
        void confirmAndDequeueJobs(finishedJobs).finally(() => { qpBatchBusy = false; });
      },
      onSelectActionableSub: (nextSub) => {
        queuePageActionableSubFilter = nextSub;
        persistActiveTabFiltersIfChanged(q);
        renderTabQueueView(q, tabJobs);
      },
      onCleanAllUnused: () => {
        confirmAndDeleteJobOutputs(decidedUnusedJobs, "Clean Up All Unused Outputs");
      },
      onToggleIncludeDecided: (checked) => {
        multiCodecIncludeDecided = checked;
        renderTabQueueView(q, tabJobs);
      },
      onShowDecided: () => {
        multiCodecIncludeDecided = true;
        renderTabQueueView(q, tabJobs);
      },
      onCleanGroupUnused: (srcKey) => {
        const grp = allMultiCodecGroups.find((g) => g.sourcePath === srcKey);
        if (grp) confirmAndDeleteJobOutputs(grp.jobs.filter(jobHasDeletableOutput), "Clean Up Unused Outputs");
      },
      onMcShowOutput: (jid) => {
        const job = jobById.get(jid);
        if (job) void invoke("reveal_output", { path: job.destination_path });
      },
      onMcReplace: (jid) => {
        const job = jobById.get(jid);
        if (job) void replaceOriginalWithCompletedJob(job);
      },
      onMcSelectJob: (jid) => {
        selectedJobId = jid;
        sidebarMode = "job";
        sidebarOpen = true;
        renderSidebar();
        renderTabQueueView(q, tabJobs);
      },
      onSelectSameError: () => {
        sameIssueExpandable.forEach((x) => queueCheckedIds.add(x.id));
        renderTabQueueView(q, tabJobs);
        renderSidebar();
      },
      onBatchResolve: () => openBatchResolveModal(checkedRecoverable.map((x) => x.id)),
      onRetryChecked: () => {
        const ids = checkedRetryable.map((j) => j.id);
        if (qpBatchBusy || !ids.length) return;
        qpBatchBusy = true;
        void invoke("retry_jobs", { jobIds: ids })
          .then(() => {
            ids.forEach((id) => queueCheckedIds.delete(id));
            showToast(`Retried ${ids.length} failed item(s).`, "success");
          })
          .catch((error) => showToast(String(error), "warn"))
          .finally(() => { qpBatchBusy = false; });
      },
      onRequeueChecked: () => {
        const ids = checkedRequeueable.map((j) => j.id);
        if (qpBatchBusy || !ids.length) return;
        qpBatchBusy = true;
        void requeueJobsWithCurrentSetup(q, ids)
          .catch((error) => showToast(String(error), "warn"))
          .finally(() => { qpBatchBusy = false; });
      },
      onRemoveChecked: () => {
        if (qpBatchBusy || !checkedRemovable.length) return;
        qpBatchBusy = true;
        void confirmAndDequeueJobs(checkedRemovable).finally(() => { qpBatchBusy = false; });
      },
      onClearChecked: () => {
        queueCheckedIds.clear();
        renderTabQueueView(q, tabJobs);
        renderSidebar();
      },
      onEmptyBack: () => {
        setActiveEncodeSubView(q, "list");
        renderWorkspace();
        renderActionBar();
      },
    };

    if (isMultiCodecView || visible.length === 0) {
      queuePageState.rowsMount = null;
      queuePageRowsQueueId = null;
      queuePageRowsColsSig = null;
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
    const qpCols = getVisibleQueueColKeys();
    const qpColsSig = qpCols.join(",");
    const needsRemount = !queuePageState.rowsMount || queuePageRowsQueueId !== q.id;
    if (needsRemount) {
      queuePageRowsQueueId = q.id;
      queuePageRowsColsSig = qpColsSig;
      queuePageState.rowsMount = {
        mountKey: `${q.id}:${++queuePageRowsMountSeq}`,
        initialState: tableState,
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
          queuePageState.rowsController?.updateSelected(id);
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
              queuePageState.rowsController?.scrollToRow(targetId);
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
              openModalEl(
                "Retry with Saved Preset",
                {
                  kind: "message",
                  paragraphs: [
                    { segments: [{ text: "You don't have another saved preset yet." }] },
                    {
                      muted: true,
                      segments: [
                        { text: "Save your encode settings using " },
                        { text: "+ Save Preset", bold: true },
                        { text: " in Queue Setup first, then retry this job with it." },
                      ],
                    },
                  ],
                },
                [{ label: "OK", cls: "btn btn-primary", onClick: closeModal }],
              );
              return;
            }
            openModalEl(
              "Retry with Saved Preset",
              {
                kind: "retryPreset",
                state: {
                  fileName: jobFileName(job),
                  presets: allSaved,
                  onPick: async (kind, pid) => {
                    closeModal();
                    if (!pid) return;
                    queueCheckedIds.delete(id);
                    await invoke("retry_job_with_preset", { jobId: id, presetId: pid, presetKind: kind || null })
                      .then(() => showToast("Retrying with saved preset", "ok"))
                      .catch((error) => showToast(String(error), "warn"));
                  },
                },
              },
              [{ label: "Cancel", cls: "btn", onClick: closeModal }],
            );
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
        onMounted: (ctrl) => {
          const table = ctrl.getTable();
          if (table) initResizableTable(table, qpCols, queueColWidths, QUEUE_COL_DEFAULTS, "ms_queue_col_widths_v8", (next) => { queueColWidths = next; }, true);
        },
      };
    } else if (queuePageState.rowsController) {
      queuePageState.rowsController.update(tableState);
      if (queuePageRowsColsSig !== qpColsSig) {
        queuePageRowsColsSig = qpColsSig;
        const table = queuePageState.rowsController.getTable();
        if (table) initResizableTable(table, qpCols, queueColWidths, QUEUE_COL_DEFAULTS, "ms_queue_col_widths_v8", (next) => { queueColWidths = next; }, true);
      }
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
    encodeState.rowsController?.updateRow(jobId, { posterError: errMsg });
  }

  async function getJobPosterForJob(jobId: string): Promise<{ url: string; sizeBytes: number; cached: boolean }> {
    try {
      const res = await invoke<{ rel_path: string; size_bytes: number; cached: boolean }>("get_job_poster_preview", { jobId });
      posterErrorByJob.delete(jobId);
      encodeState.rowsController?.updateRow(jobId, { posterError: null });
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

  function buildOrgLargestRow(
    j: JobRecord,
    rank: number,
    maxBytes: number,
    orgSel: Set<string>,
    jobTags: Record<string, string[]>
  ): OrganizeLargestEntry {
    const isImg = isImagePath(j.source_path);
    const info = jobVideoInfo(j);
    const subParts = isImg
      ? ["Photo / Image"]
      : [info.res && info.res !== "—" ? info.res : "", info.dur > 0 ? fmtDuration(info.dur) : "", info.mbps > 0 ? `${info.mbps} Mbps` : ""].filter(Boolean);
    return {
      kind: "item",
      id: j.id,
      rank,
      name: jobFileName(j),
      sourcePath: j.source_path,
      sizeLabel: fmtBytes(j.input_bytes),
      inputBytes: j.input_bytes || 0,
      pct: Math.max(3, Math.round(((j.input_bytes || 0) / maxBytes) * 100)),
      formatBadge: isImg ? "Image" : (info.codec || "MEDIA"),
      subLine: subParts.join(" · "),
      protected: isProtectedSource(j.source_path),
      selected: selectedJobId === j.id,
      checked: orgSel.has(j.id),
      tags: jobTags?.[j.id] || [],
    };
  }

  function applyOrgSelectionToggle(
    q: QueueTab,
    jid: string,
    checked: boolean,
    shiftKey: boolean,
    orderedIds: string[],
    lookupBytes: (id: string) => number
  ) {
    const s = getOrgSelectedSet(q.id);
    const itemBytesMap = getOrgItemBytesMap(q.id);
    const bytesFor = (id: string): number => {
      const kb = lookupBytes(id) || (itemBytesMap.get(id) || 0);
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
  }

  function renderOrgLargestVirtualWindow(q: QueueTab, buf: BgTabBuffer, force = false): void {
    const listEl = $("org-largest-virtual");
    const wsMain = document.querySelector<HTMLElement>(".ws-main");
    const listOffsetTop = listEl && wsMain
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

    const orgSel = getOrgSelectedSet(q.id);
    const jobTags = (organizeOverview && organizeOverviewQueueId === q.id ? organizeOverview.job_tags : {}) || {};
    const maxBytes = buf.largestSlots[0]?.input_bytes || 1;
    let hasMissing = false;
    const rows: OrganizeLargestEntry[] = [];
    for (let i = start; i < end; i++) {
      const j = buf.largestSlots[i];
      if (j) {
        rows.push(buildOrgLargestRow(j, i + 1, maxBytes, orgSel, jobTags));
      } else {
        hasMissing = true;
        rows.push({ kind: "placeholder", rank: i + 1 });
      }
    }
    if (organizeState.largest && organizeState.largest.virtual) {
      organizeState.largest.vTopPx = start * ORG_LARGEST_ROW_H;
      organizeState.largest.vBottomPx = Math.max(0, (total - end) * ORG_LARGEST_ROW_H);
      organizeState.largest.rows = rows;
    }

    if (hasMissing) {
      void ensureLargestWindowLoaded(buf, start, end);
    }
  }

  function buildTagExtractProgressView(p: TabTagExtractProgress | null): OrganizeTagExtractProgress | null {
    if (!p) return null;
    const pct = p.total ? Math.max(2, Math.min(100, p.percent || 0)) : 5;
    const countStr = p.total ? `${p.done.toLocaleString()}/${p.total.toLocaleString()}` : "";
    const spd = p.speed_per_sec ? formatExtractSpeed(p.speed_per_sec) : "";
    const eta = p.eta_secs != null ? formatExtractEta(p.eta_secs) : "";
    return {
      pct,
      metaText: [countStr, spd, eta].filter(Boolean).join(" · "),
      currentFile: p.current_file || "Preparing files…",
      feed: p.feed || [],
    };
  }

  function renderOrganizeView(q: QueueTab, jobs: JobRecord[]) {
    const embeddedHost = $("org-embedded-tools");
    if (!embeddedHost) return;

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

    organizeState.sideRail = {
      collapsed: organizeSidebarCollapsed,
      activeTab: organizeSideTab as OrganizeSideTabId,
      tabItems: [
        { id: "largest", label: "Largest", statusText: `${totalTabCount.toLocaleString()}`, statusCls: "is-idle" },
        { id: "duplicates", label: "Duplicates", statusText: dedupeStatus.text, statusCls: dedupeStatus.cls },
        { id: "watermarks", label: "Watermarks", statusText: ocrStatus.text, statusCls: ocrStatus.cls },
        { id: "faces", label: "People", statusText: faceStatus.text, statusCls: faceStatus.cls },
        { id: "folder", label: "Sort Folder", statusText: tagCount > 0 ? `${tagCount} tags` : "No tags", statusCls: tagCount > 0 ? "is-done" : "is-idle" },
      ],
      toolItems: [
        { id: "library", label: "Library", statusText: null, statusCls: "" },
        { id: "catalog_dups", label: "Catalog Duplicates", statusText: catDupBadge.text, statusCls: catDupBadge.cls },
        { id: "batch", label: "Batch Rename", statusText: null, statusCls: "" },
        ...(catalogFacesEnabled ? [{ id: "catalog_people" as const, label: "People", statusText: null, statusCls: "" }] : []),
        { id: "integrity", label: "Integrity", statusText: null, statusCls: "" },
        { id: "tasks", label: "Tasks", statusText: latestTasksCount > 0 ? `Running ${latestTasksCount}` : "Idle", statusCls: latestTasksCount > 0 ? "is-running" : "is-idle" },
      ],
      onToggleCollapse: () => {
        organizeSidebarCollapsed = !organizeSidebarCollapsed;
        try { localStorage.setItem("ms_org_sidebar_collapsed", organizeSidebarCollapsed ? "1" : "0"); } catch {}
        renderOrganizeView(q, jobs);
      },
      onSelectTab: (nextTool) => {
        saveCurrentSubtabScroll();
        if (nextTool === organizeSideTab && EMBEDDED_ORG_PANELS[nextTool]) {
          activeEmbeddedTool = null;
        }
        organizeSideTab = nextTool;
        movePreviewResult = null;
        renderOrganizeView(q, jobs);
        renderActionBar();
        renderSidebar();
      },
    };

    const embeddedPanelId = EMBEDDED_ORG_PANELS[organizeSideTab];
    if (embeddedPanelId) {
      organizeState.tabPaneHidden = true;
      organizeState.empty = null;
      organizeState.activeSubtab = null;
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
    organizeState.tabPaneHidden = false;
    organizeState.bgMetaText = null;

    if (jobs.length === 0) {
      organizeState.empty = {
        queueName: q.name,
        onAddFolder: () => $("btn-add-folder")?.click(),
        onAddFiles: () => $("btn-add-files")?.click(),
      };
      organizeState.activeSubtab = null;
      restoreSubtabScrollIfChanged(q);
      return;
    }
    organizeState.empty = null;

    const orgSel = getOrgSelectedSet(q.id);
    if (orgPageQueueId !== q.id) {
      orgPageQueueId = q.id;
      orgPageByTab.largest = 0;
      orgPageByTab.duplicates = 0;
      orgPageByTab.watermarks = 0;
    }
    const buildOrgPager = (tabKey: string, totalItems: number, pageSize: number, unit: string): { start: number; end: number; pager: OrganizePagerView | null } => {
      const totalPages = Math.max(1, Math.ceil(totalItems / pageSize));
      const curPage = Math.max(0, Math.min(totalPages - 1, orgPageByTab[tabKey] || 0));
      orgPageByTab[tabKey] = curPage;
      const start = curPage * pageSize;
      const end = Math.min(totalItems, start + pageSize);
      const pager: OrganizePagerView | null = totalPages > 1 ? {
        tabKey,
        startLabel: (start + 1).toLocaleString(),
        endLabel: end.toLocaleString(),
        totalLabel: totalItems.toLocaleString(),
        unit,
        curPage,
        totalPages,
        onGoPage: (nextPage) => {
          orgPageByTab[tabKey] = Math.max(0, Math.floor(nextPage));
          renderOrganizeView(q, jobs);
          const wsMain = document.querySelector<HTMLElement>(".ws-main");
          if (wsMain) wsMain.scrollTop = 0;
        },
      } : null;
      return { start, end, pager };
    };

    const bgBuf = isPaged ? (bgBuffersByQueue.get(q.id) ?? null) : null;
    const buildSentinel = (
      loaded: number,
      total: number,
      step: number,
      unit: string,
      loading: boolean,
      isDedupe: boolean,
      onLoadMore: () => Promise<void>
    ): OrganizeSentinelView | null => {
      if (loaded >= total) return null;
      const bgMetaText = bgBuf
        ? (isDedupe
            ? (bgBuf.dedupeDone
                ? `All ${bgBuf.dedupeGroups.length.toLocaleString()} cached in memory`
                : `Loading in background: ${bgBuf.dedupeGroups.length.toLocaleString()} / ${bgBuf.totalDedupeGroups.toLocaleString()}`)
            : (bgBuf.jobsDone
                ? `All ${bgBuf.jobs.length.toLocaleString()} cached in memory`
                : `Loading in background: ${bgBuf.jobs.length.toLocaleString()} / ${bgBuf.totalCount.toLocaleString()}`))
        : "from SQLite cache";
      return {
        loadedLabel: loaded.toLocaleString(),
        totalLabel: total.toLocaleString(),
        unit,
        bgMetaText,
        loading,
        nextStep: Math.min(step, total - loaded),
        onLoadMore,
      };
    };

    const onUntag = async (jobId: string, tag: string) => {
      try {
        await invoke("tab_untag_resource", { jobId, tagName: tag });
        await loadOrganizeOverview(q.id, true);
      } catch (err) {
        showToast(String(err), "warn");
      }
    };
    const onAddTag = (jobId: string) => {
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

    if (organizeSideTab === "largest") {
      organizeState.activeSubtab = "largest";
      const selectedTrashBytes = computeOrgSelectedBytes(q.id, orgSel, jobById);
      const useVirtual = Boolean(isPaged && bgBuf && bgBuf.totalCount > 0);
      let pager: OrganizePagerView | null = null;
      let rows: OrganizeLargestEntry[] = [];

      if (useVirtual && bgBuf) {
        if (bgBuf.jobsDone && bgBuf.largestLoadedCount < bgBuf.totalCount) {
          const sorted = getLoadedJobsFromBuffer(bgBuf).sort((a, b) => (b.input_bytes || 0) - (a.input_bytes || 0));
          bgBuf.largestSorted = sorted;
          bgBuf.largestSlots = sorted;
          bgBuf.largestLoadedCount = sorted.length;
        }
      } else {
        lastOrgLargestVirtualRange = null;
        const sorted = [...jobs].sort((a, b) => (b.input_bytes || 0) - (a.input_bytes || 0));
        const maxBytes = sorted[0]?.input_bytes || 1;
        const page = sorted.length > 200 ? buildOrgPager("largest", sorted.length, 100, "files") : { start: 0, end: sorted.length, pager: null };
        pager = page.pager;
        rows = sorted.slice(page.start, page.end).map((j, idx) =>
          buildOrgLargestRow(j, page.start + idx + 1, maxBytes, orgSel, ov.job_tags || {})
        );
      }

      const lookupBytes = (id: string) =>
        jobById.get(id)?.input_bytes ?? bgBuf?.jobsById.get(id)?.input_bytes ?? 0;

      organizeState.largest = {
        selectedCount: orgSel.size,
        selectedBytesLabel: fmtBytes(selectedTrashBytes),
        pager,
        virtual: useVirtual,
        vTopPx: 0,
        vBottomPx: 0,
        rows,
        sentinel: null,
        onForwardSelected: () => {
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
        },
        onTrashSelected: () => trashOrgSelected(q),
        onToggleCheck: (jid, checked, shiftKey, orderedIds) => {
          applyOrgSelectionToggle(q, jid, checked, shiftKey, orderedIds, lookupBytes);
        },
        onSelectCard: (jid, shiftKey, orderedIds) => {
          if (shiftKey) {
            window.getSelection()?.removeAllRanges();
            const s = getOrgSelectedSet(q.id);
            applyOrgSelectionToggle(q, jid, !s.has(jid), true, orderedIds, lookupBytes);
          }
          selectedJobId = jid;
          if (useVirtual && bgBuf) {
            renderOrgLargestVirtualWindow(q, bgBuf, true);
          } else {
            renderOrganizeView(q, jobs);
          }
          renderSidebar();
          void ensureFullJobDetailLoaded(jid);
        },
        onUntag,
        onAddTag,
      };
      if (useVirtual && bgBuf) {
        renderOrgLargestVirtualWindow(q, bgBuf, true);
      }
    } else if (organizeSideTab === "duplicates") {
      organizeState.activeSubtab = "duplicates";
      let activeGroups = groups;
      let totalGroupsCount = groups.length;
      let recommendedCount = groups
        .filter((g) => String(g.match_type || "").startsWith("Exact"))
        .flatMap((g) => g.items)
        .filter((i) => i.role === "trash" && !i.trashed).length;
      let sentinel: OrganizeSentinelView | null = null;

      if (isPaged) {
        const key = `org_dedupe:${q.id}`;
        if (bgBuf && bgBuf.dedupeGroups.length > 0) {
          const limit = getDisplayLimit(key, 50);
          activeGroups = bgBuf.dedupeGroups.slice(0, limit);
          totalGroupsCount = bgBuf.totalDedupeGroups;
          recommendedCount = bgBuf.dedupeRecommendedCount;
          sentinel = buildSentinel(activeGroups.length, totalGroupsCount, 50, "duplicate groups", false, true, async () => {
            if (activeGroups.length < bgBuf.dedupeGroups.length) {
              bumpDisplayLimit(key, 50, 50, bgBuf.totalDedupeGroups);
              const aq = activeQueue();
              if (aq && aq.id === q.id && activeMode(aq) === "organize" && organizeSideTab === "duplicates") {
                renderOrganizeView(aq, activeQueueJobs());
              }
              return;
            }
            if (bgBuf.dedupeDone) return;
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
          });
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
          sentinel = buildSentinel(dCache.groups.length, dCache.totalGroups, 50, "duplicate groups", dCache.loading, true, async () => {
            if (dCache.loading || dCache.exhausted) return;
            dCache.loading = true;
            renderOrganizeView(q, activeQueueJobs());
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
          });
        }
      }

      const dupPage = !isPaged && activeGroups.length > 100
        ? buildOrgPager("duplicates", activeGroups.length, 50, "groups")
        : { start: 0, end: activeGroups.length, pager: null };
      const visibleGroups = activeGroups.slice(dupPage.start, dupPage.end);
      const itemBytesByJobId = new Map<string, number>();
      for (const g of visibleGroups) {
        for (const it of g.items) itemBytesByJobId.set(it.job_id, it.input_bytes || 0);
      }

      organizeState.dedupeProgress = qDedupeScanning ? {
        title: `${dedupeProg?.phase || "Scanning files…"}${dedupeProg?.total ? ` (${dedupeProg.done || 0}/${dedupeProg.total})` : ""}`,
        pct: Math.round(dedupeProg?.pct || 0),
        currentFile: dedupeProg?.current_file || "Preparing…",
      } : null;

      const selectedBytes = computeOrgSelectedBytes(q.id, orgSel, jobById);
      organizeState.duplicates = {
        cacheEntryCount: cacheStats.entry_count || 0,
        cacheSummaryLabel: `${(cacheStats.entry_count || 0).toLocaleString()} files cached · ${fmtBytes(cacheStats.total_hashed_bytes || 0)} indexed · ${fmtBytes(cacheStats.cache_bytes_estimate || 0)} cache DB`,
        totalGroupsCount,
        totalTabCount,
        recommendedCount,
        selectedCount: orgSel.size,
        selectedBytesLabel: fmtBytes(selectedBytes),
        scanning: qDedupeScanning,
        scanPct: Math.round(dedupeProg?.pct || 0),
        pager: dupPage.pager,
        groups: visibleGroups.map((g) => {
          const isExact = String(g.match_type || "").startsWith("Exact");
          return {
            id: g.id,
            matchType: g.match_type,
            isExact,
            countLabel: isExact ? `${g.items.length} copies` : `${g.items.length} clips · Visual Review (check audio & ending)`,
            items: g.items.map((it) => {
              const j = jobById.get(it.job_id);
              const prot = j ? isProtectedSource(j.source_path) : false;
              return {
                jobId: it.job_id,
                name: it.name,
                relPath: it.rel_path,
                sizeLabel: fmtBytes(it.input_bytes),
                inputBytes: it.input_bytes || 0,
                resolution: it.resolution,
                bitrateMbps: it.bitrate_mbps,
                trashed: Boolean(it.trashed),
                protected: prot,
                checked: orgSel.has(it.job_id),
                roleLabel: it.trashed ? "In OS Trash" : it.role === "keep" ? "Master Copy" : isExact ? "Exact Duplicate" : "Visual Review",
                roleCls: it.trashed ? "" : it.role === "keep" ? "badge-ok" : isExact ? "badge-warn" : "",
              };
            }),
          };
        }),
        sentinel,
        onClearCache: async () => {
          try {
            const removed = await invoke("clear_hash_cache");
            showToast(`Deleted ${removed} cached SQLite file hash entr${removed === 1 ? "y" : "ies"}.`, "info");
            await loadOrganizeOverview(q.id, true);
          } catch (err) {
            showToast(String(err), "warn");
          }
        },
        onScan: () => triggerTabDedupeScan(q),
        onSelectRecommended: async () => {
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
        },
        onTrashSelected: () => trashOrgSelected(q),
        onToggleCheck: (jid, checked, shiftKey, orderedIds) => {
          applyOrgSelectionToggle(q, jid, checked, shiftKey, orderedIds, (id) =>
            jobById.get(id)?.input_bytes ?? itemBytesByJobId.get(id) ?? 0
          );
        },
      };
    } else if (organizeSideTab === "watermarks") {
      organizeState.activeSubtab = "watermarks";
      const hits = ov.ocr_detections || [];
      let wmSourceJobs = jobs;
      let sentinel: OrganizeSentinelView | null = null;
      if (isPaged) {
        const key = `org_watermarks:${q.id}`;
        if (bgBuf && bgBuf.jobs.length > 0) {
          const limit = getDisplayLimit(key, 100);
          wmSourceJobs = bgBuf.jobs.slice(0, limit);
          for (const it of wmSourceJobs) jobById.set(it.id, it);
          sentinel = buildSentinel(wmSourceJobs.length, bgBuf.totalCount, 100, "files", false, false, async () => {
            if (wmSourceJobs.length < bgBuf.jobs.length) {
              bumpDisplayLimit(key, 100, 100, bgBuf.totalCount);
              const aq = activeQueue();
              if (aq && aq.id === q.id && activeMode(aq) === "organize" && organizeSideTab === "watermarks") {
                renderOrganizeView(aq, activeQueueJobs());
              }
              return;
            }
            if (bgBuf.jobsDone) return;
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
          });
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
          sentinel = buildSentinel(wmCache.items.length, wmCache.totalCount, 100, "files", wmCache.loading, false, async () => {
            if (wmCache!.loading || wmCache!.exhausted) return;
            wmCache!.loading = true;
            renderOrganizeView(q, activeQueueJobs());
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
          });
        }
      }
      const jobByPath = new Map<string, JobRecord>();
      for (const j of wmSourceJobs) jobByPath.set(j.source_path, j);
      const ocrEng = settingsView.ocrEngine;
      const visionEng = settingsView.visionEngine;
      const tagSuggestions = tabTagSuggestionsByQueue.get(q.id) || [];
      const wmPage = !isPaged && wmSourceJobs.length > 200
        ? buildOrgPager("watermarks", wmSourceJobs.length, 100, "files")
        : { start: 0, end: wmSourceJobs.length, pager: null };
      const visibleWmJobs = wmSourceJobs.slice(wmPage.start, wmPage.end);

      organizeState.tagExtractProgress = qOcrScanning ? buildTagExtractProgressView(tabTagExtractProgressByQueue.get(q.id) || null) : null;
      organizeState.watermarks = {
        ocrEngineLabel: ocrEng?.active_engine_label || null,
        ocrAiActive: Boolean(ocrEng && (ocrEng.active_engine === "rust_ai" || ocrEng.active_engine === "python_rapidocr")),
        visionEngineLabel: visionEng?.active_engine_label || null,
        visionAiActive: Boolean(visionEng && visionEng.active_engine === "rust_ai"),
        showOcrDownload: Boolean(ocrEng && !ocrEng.rust_models_ready),
        ocrDownloading: settingsView.ocrDownloading,
        totalTabCount,
        scanning: qOcrScanning,
        tagSuggesting: tagSuggestingQueues.has(q.id),
        tagSuggestions: tagSuggestions.map((s) => {
          const matchedJob = jobByPath.get(s.path) || wmSourceJobs.find((x) => s.path.endsWith("/" + jobFileName(x)));
          return {
            assetId: s.asset_id,
            jobId: matchedJob?.id ?? null,
            tagName: s.tag_name,
            scorePct: Math.round((s.score || 0) * 100),
            filename: s.filename,
            reason: s.reason,
          };
        }),
        hits: hits.map((h) => {
          const matchedJob = jobByPath.get(h.path) || wmSourceJobs.find((x) => h.path.endsWith("/" + jobFileName(x)));
          return {
            jobId: matchedJob?.id ?? null,
            displayText: h.normalized_text || h.raw_text,
            confidencePct: Math.round((h.confidence || 0) * 100),
            classification: h.classification || "watermark",
            path: h.path,
            timestampLabel: fmtDuration(h.timestamp_secs || 0),
            suggestedTag: h.suggested_creator_tag || h.normalized_text || h.raw_text || "",
          };
        }),
        pager: wmPage.pager,
        files: visibleWmJobs.map((j) => ({
          id: j.id,
          name: jobFileName(j),
          inputBytes: j.input_bytes || 0,
          selected: selectedJobId === j.id,
          checked: orgSel.has(j.id),
          tags: ov.job_tags?.[j.id] || [],
        })),
        sentinel,
        onOcrDownload: () => {
          window.dispatchEvent(new CustomEvent("ms-settings-ocr-download"));
        },
        onSuggestTags: () => triggerTabTagSuggestions(q),
        onOcrScan: () => triggerTabWatermarkScan(q),
        onAcceptSuggestion: async (jobId, assetId, tag) => {
          try {
            await invoke("tab_tag_resources", { jobIds: [jobId], tagNames: [tag] });
            const cur = tabTagSuggestionsByQueue.get(q.id) || [];
            tabTagSuggestionsByQueue.set(q.id, cur.filter((x) => !(x.asset_id === assetId && x.tag_name === tag)));
            showToast(`Applied tag "${tag}"`, "success");
            await loadOrganizeOverview(q.id, true);
          } catch (err) {
            showToast(String(err), "warn");
          }
        },
        onDismissSuggestion: async (assetId, tag) => {
          try {
            await invoke("tags_dismiss_suggestion", { assetId, tagName: tag });
            const cur = tabTagSuggestionsByQueue.get(q.id) || [];
            tabTagSuggestionsByQueue.set(q.id, cur.filter((x) => !(x.asset_id === assetId && x.tag_name === tag)));
            renderOrganizeView(q, jobs);
          } catch (err) {
            showToast(String(err), "warn");
          }
        },
        onApplyWatermarkTag: async (jobId, tag) => {
          try {
            await invoke("tab_tag_resources", { jobIds: [jobId], tagNames: [tag] });
            showToast(`Tagged file with "${tag}"`, "success");
            await loadOrganizeOverview(q.id, true);
          } catch (err) {
            showToast(String(err), "warn");
          }
        },
        onBatchTag: async (val) => {
          if (!val) {
            showToast("Enter a tag name first.", "warn");
            return;
          }
          const s = getOrgSelectedSet(q.id);
          const targets = s.size > 0 ? Array.from(s) : jobs.map((j) => j.id);
          try {
            const count = await invoke("tab_tag_resources", { jobIds: targets, tagNames: [val] });
            showToast(`Tagged ${count} item(s) with "${val}".`, "success");
            await loadOrganizeOverview(q.id, true);
          } catch (err) {
            showToast(String(err), "warn");
          }
        },
        onToggleCheck: (jid, checked, shiftKey, orderedIds) => {
          applyOrgSelectionToggle(q, jid, checked, shiftKey, orderedIds, (id) => jobById.get(id)?.input_bytes ?? 0);
        },
        onSelectCard: (jid) => {
          selectedJobId = jid;
          renderOrganizeView(q, jobs);
          renderSidebar();
          void ensureFullJobDetailLoaded(jid);
        },
        onUntag,
        onAddTag,
      };
    } else if (organizeSideTab === "faces") {
      organizeState.activeSubtab = "faces";
      const clusters = ov.face_groups || [];
      organizeState.faces = {
        facesEnabled: settingsView.facesEnabled,
        scanning: qFaceScanning,
        hasJobs: jobs.length > 0,
        clusters: clusters.map((grp) => ({
          groupId: grp.group_id,
          label: grp.label || "",
          cropPath: grp.sample_crop_path || "",
          observationCount: grp.observation_count,
          matchedCount: grp.matched_job_ids.length,
          sampleJobs: grp.matched_job_ids
            .slice(0, 5)
            .map((jid) => jobById.get(jid))
            .filter((mj): mj is JobRecord => Boolean(mj))
            .map((mj) => ({ id: mj.id, name: jobFileName(mj) })),
        })),
        loadCropUrl: (cp) => loadLocalImageUrl(cp),
        onScan: () => triggerTabFaceScan(q),
        onLabelFace: async (gid, label) => {
          if (!label) {
            showToast("Enter a person name first.", "warn");
            return;
          }
          try {
            const tagged = await invoke("tab_label_face_and_tag", { queueId: q.id, groupId: gid, label });
            showToast(`Named "${label}" and tagged ${tagged} matching file(s).`, "success");
            await loadOrganizeOverview(q.id, true);
          } catch (err) {
            showToast(String(err), "warn");
          }
        },
        onPreviewJob: (jid) => {
          selectedJobId = jid;
          renderSidebar();
          void ensureFullJobDetailLoaded(jid);
        },
      };
    } else if (organizeSideTab === "folder") {
      organizeState.activeSubtab = "folder";
      const availTags = ov.available_tags || [];
      if (!moveFolderTargetDir && q.destination_root) {
        moveFolderTargetDir = q.destination_root;
      }
      const prevRes = movePreviewResult && movePreviewResult._queueId === q.id ? movePreviewResult : null;
      const validMoveCount = prevRes?.items?.filter((x) => x.valid).length || 0;
      organizeState.folder = {
        availTags,
        selectedTag: moveSelectedTag || "",
        targetDir: moveFolderTargetDir || "",
        preserveSubfolders: movePreserveSubfolders,
        collisionPolicy: moveCollisionPolicy,
        copyOnly: moveCopyOnly,
        running: moveByTagRunning,
        preview: prevRes ? {
          tag: prevRes.tag,
          planId: prevRes.plan_id ?? null,
          validCount: validMoveCount,
          items: prevRes.items.map((it) => ({
            filename: it.filename,
            crossVolume: Boolean(it.cross_volume),
            newPath: it.new_path,
            sizeLabel: fmtBytes(it.size_bytes),
            copiedOriginalRetained: Boolean(it.copied_original_retained),
            valid: Boolean(it.valid),
            error: it.error || null,
          })),
        } : null,
        onPickTag: (tag) => {
          moveSelectedTag = tag;
          movePreviewResult = null;
          renderOrganizeView(q, jobs);
        },
        onTagInput: (val) => {
          moveSelectedTag = val;
          movePreviewResult = null;
          if (organizeState.folder) {
            organizeState.folder.selectedTag = val;
            organizeState.folder.preview = null;
          }
        },
        onDestInput: (val) => {
          moveFolderTargetDir = val;
          movePreviewResult = null;
          if (organizeState.folder) {
            organizeState.folder.targetDir = val;
            organizeState.folder.preview = null;
          }
        },
        onBrowse: async () => {
          const dir = await dialog.open({ directory: true, defaultPath: moveFolderTargetDir || q.destination_root || undefined });
          if (dir) {
            moveFolderTargetDir = Array.isArray(dir) ? dir[0] : dir;
            movePreviewResult = null;
            renderOrganizeView(q, jobs);
          }
        },
        onToggleSubfolders: (checked) => {
          movePreserveSubfolders = checked;
          movePreviewResult = null;
          renderOrganizeView(q, jobs);
        },
        onCollisionChange: (policy) => {
          moveCollisionPolicy = policy;
          movePreviewResult = null;
          renderOrganizeView(q, jobs);
        },
        onToggleCopy: (checked) => {
          moveCopyOnly = checked;
          movePreviewResult = null;
          renderOrganizeView(q, jobs);
        },
        onPreview: () => runMoveByTag(q, true),
        onExecute: () => runMoveByTag(q, false),
      };
    }

    restoreSubtabScrollIfChanged(q);
  }

  function renderRepairView(q, jobs) {
    const repairedJobs = jobs.filter((j) => {
      const r = snapshot.tab_repair_items?.[j.id];
      return r && ["recovered", "partial_recovery"].includes(r.status) && r.output_path;
    });
    const statusTextMap: Record<string, string> = {
      idle: "Ready to Diagnose / Repair",
      diagnosing: "Diagnosing container…",
      diagnosed: "Diagnosed",
      recovering: "Recovering streams…",
      recovered: "Repaired & Verified",
      partial_recovery: "Partial Recovery",
      failed: "Recovery Failed",
      unrecoverable: "Unrecoverable",
    };
    repairWorkspaceState.view = {
      repairedCount: repairedJobs.length,
      items: jobs.map((j) => {
        const rState = snapshot.tab_repair_items?.[j.id];
        const st = rState?.status || "idle";
        const isDone = ["recovered", "partial_recovery"].includes(st);
        const isBusy = st === "diagnosing" || st === "recovering";
        const lp = repairLiveProgress.get(j.id);
        const progressPct = lp && lp.total_bytes > 0 ? Math.min(100, Math.round((lp.bytes_scanned / lp.total_bytes) * 100)) : 0;
        const badgeClass = isDone ? "badge-ok" : isBusy ? "badge-active" : st === "failed" || st === "unrecoverable" ? "badge-err" : "badge-warn";
        const diagSummary = rState?.diagnosis
          ? `${rState.diagnosis.anomalies[0] || rState.diagnosis.summary_lines[0] || "Container analyzed"} · Size: ${fmtBytes(rState.diagnosis.file_size)}`
          : (j.error_message || "Click Diagnose or Run Repair to analyze MP4/MOV atoms and streams");
        return {
          id: j.id,
          fileName: jobFileName(j),
          selected: j.id === selectedJobId,
          badgeClass,
          statusText: statusTextMap[st] || st,
          diagSummary,
          outputPath: rState?.output_path || null,
          outputBytesLabel: fmtBytes(rState?.output_bytes || 0),
          error: rState?.error || null,
          isDone,
          isBusy,
          progressStage: isBusy && lp ? (lp.stage || "Working…") : null,
          progressPct,
        };
      }),
      onForwardAllRepaired: () => openForwardModal(repairedJobs.map((j) => j.id), "encode", "verified repaired outputs", true),
      onSelect: (id) => {
        selectedJobId = id;
        sidebarMode = "job";
        sidebarOpen = true;
        renderAll();
      },
      onDiagnose: (id) => {
        selectedJobId = id;
        sidebarMode = "job";
        void invoke("run_tab_repair_diagnosis", { queueId: q.id, jobId: id });
      },
      onRunRepair: (id) => {
        selectedJobId = id;
        sidebarMode = "job";
        void invoke("run_tab_repair_execute", { queueId: q.id, jobIds: [id] });
      },
      onShowOutput: (id) => {
        const outPath = snapshot.tab_repair_items?.[id]?.output_path;
        if (outPath) void invoke("reveal_output", { path: outPath });
      },
      onForwardItem: (id) => openForwardModal([id], "encode", "repaired output", true),
      onRemove: (id) => { void removePendingJobs({ jobIds: [id] }); },
    };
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
        openModalEl(
          "Delete Saved Preset",
          {
            kind: "message",
            paragraphs: [
              {
                segments: [
                  { text: "Delete saved preset " },
                  { text: target.name, bold: true },
                  { text: "? This cannot be undone." },
                ],
              },
            ],
          },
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
    const meta = activeTabMeta(q);
    if (mode === "explore") {
      const totalB = jobs.reduce((a, b) => a + (b.input_bytes || 0), 0);
      const protB = jobs.filter((j) => jobDecision(j) === "protected").reduce((a, b) => a + (b.input_bytes || 0), 0);
      const compB = jobs.filter((j) => ["compress_balanced", "compress_compact"].includes(jobDecision(j))).reduce((a, b) => a + (b.input_bytes || 0), 0);
      sidebarState.modeConfig = {
        mode: "explore",
        resourceSource: meta.resource_source || `${jobs.length} files attached`,
        totalBytesLabel: fmtBytes(totalB),
        protectedBytesLabel: fmtBytes(protB),
        compressBytesLabel: fmtBytes(compB),
      };
    } else if (mode === "organize") {
      const sideTab = organizeSideTab;
      const ov = organizeOverview && organizeOverviewQueueId === q.id ? organizeOverview : null;
      const cacheStats = ov?.hash_cache || snapshot.hash_cache_stats || { entry_count: 0, total_hashed_bytes: 0, cache_bytes_estimate: 0 };
      const tags = ov?.available_tags || [];
      const summary = snapshot?.tab_job_summaries?.[q.id];
      const totalCount = summary ? summary.total_count : jobs.length;
      const totalBytes = summary ? summary.total_bytes : jobs.reduce((a, b) => a + (b.input_bytes || 0), 0);
      const catSha = document.getElementById("chk-dup-sha256") as HTMLInputElement | null;
      const catPerc = document.getElementById("chk-dup-perceptual") as HTMLInputElement | null;
      sidebarState.modeConfig = {
        mode: "organize",
        sideTab,
        dedupeAlsoSha256: sideTab === "catalog_dups" && catSha ? catSha.checked : dedupeAlsoSha256,
        dedupePerceptual: sideTab === "catalog_dups" && catPerc ? catPerc.checked : dedupePerceptual,
        dedupePerceptualPct,
        defaultPerceptualPct: DEFAULT_DEDUPE_PERCEPTUAL_PCT,
        dedupeBusy: dedupeScanningQueues.has(q.id),
        jobsCount: jobs.length,
        cacheEntryCount: cacheStats.entry_count || 0,
        cacheTotalBytesLabel: fmtBytes(cacheStats.total_hashed_bytes || 0),
        cacheEstimateLabel: fmtBytes(cacheStats.cache_bytes_estimate || 0),
        totalCount,
        totalBytesLabel: fmtBytes(totalBytes),
        orgSelectedCount: getOrgSelectedSet(q.id).size,
        tags,
        onToggleSha256: (checked) => {
          dedupeAlsoSha256 = checked;
          if (catSha) catSha.checked = checked;
          renderModeConfigPanel(q, mode, jobs);
        },
        onTogglePerceptual: (checked) => {
          dedupePerceptual = checked;
          if (catPerc) catPerc.checked = checked;
          renderSidebar();
        },
        onPerceptualPctInput: (raw) => {
          const val = Math.max(60, Math.min(99, Math.round(raw || DEFAULT_DEDUPE_PERCEPTUAL_PCT)));
          dedupePerceptualPct = val;
          localStorage.setItem("ms_dedupe_perceptual_pct", String(val));
          if (sidebarState.modeConfig?.mode === "organize") {
            sidebarState.modeConfig.dedupePerceptualPct = val;
          }
        },
        onPerceptualPctReset: () => {
          dedupePerceptualPct = DEFAULT_DEDUPE_PERCEPTUAL_PCT;
          localStorage.setItem("ms_dedupe_perceptual_pct", String(DEFAULT_DEDUPE_PERCEPTUAL_PCT));
          renderSidebar();
        },
        onRunDedupe: () => { void triggerTabDedupeScan(q); },
        onClearHashCache: async () => {
          try {
            const removed = await invoke("clear_hash_cache");
            showToast(`Deleted ${removed} cached SQLite file hash entr${removed === 1 ? "y" : "ies"}.`, "info");
            await loadOrganizeOverview(q.id, true);
          } catch (err) {
            showToast(String(err), "warn");
          }
        },
      };
    } else {
      sidebarState.modeConfig = {
        mode: "repair",
        repairRefs: meta.repair_refs.map((p) => ({ path: p, name: p.split(/[\\/]/).pop() || p })),
        deepScan: Boolean(meta.repair_deep_scan),
        videoOnly: Boolean(meta.repair_video_only),
        timeoutSecs: meta.repair_timeout_secs || 300,
        onAddRef: () => {
          void (async () => {
            const res = await dialog.open({ multiple: true, title: "Select Healthy Reference MP4/MOV Video(s)" });
            if (!res) return;
            const nextRefs = [...meta.repair_refs, ...(Array.isArray(res) ? res : [res])];
            await invoke("set_tab_workspace_meta", { queueId: q.id, meta: { ...meta, repair_refs: Array.from(new Set(nextRefs)) } });
          })();
        },
        onRemoveRef: (idx) => {
          const nextRefs = meta.repair_refs.filter((_, i) => i !== idx);
          void invoke("set_tab_workspace_meta", { queueId: q.id, meta: { ...meta, repair_refs: nextRefs } });
        },
        onSavePolicy: ({ deepScan, videoOnly, timeoutSecs }) => {
          void invoke("set_tab_workspace_meta", {
            queueId: q.id,
            meta: {
              ...meta,
              repair_deep_scan: deepScan,
              repair_video_only: videoOnly,
              repair_timeout_secs: timeoutSecs || 300,
            },
          });
        },
      };
    }
  }

  function renderModeInspectPanel(q, mode, jobs) {
    const j = findJobById(selectedJobId, q, jobs);

    if (mode === "organize") {
      if (!j) {
        sidebarState.modeInspect = { mode: "empty", message: "Select a file in Organize to play it inline or edit tags." };
        return;
      }
      const tags = (organizeOverview && organizeOverviewQueueId === q.id ? organizeOverview.job_tags?.[j.id] : []) || [];
      const isImg = isImagePath(j.source_path);
      const isMock = String(j.source_path || "").startsWith("mock://");
      const info = jobVideoInfo(j);
      sidebarState.modeInspect = {
        mode: "organize",
        jobId: j.id,
        fileName: jobFileName(j),
        sourcePath: j.source_path,
        bytesLabel: fmtBytes(j.input_bytes),
        isImage: isImg,
        isMock,
        mediaUrl: jobMediaStreamUrl(j.id),
        metaSummary: isImg ? "Image" : `${info.res} · ${fmtDuration(info.dur)}`,
        tags,
        loadPoster: (jobId) => getJobPosterForJob(jobId),
        onOpenExternal: () => {
          void invoke("open_output_player", { path: j.source_path }).catch((err) => showToast(String(err), "warn"));
        },
        onUntag: (tagName) => {
          void (async () => {
            await invoke("tab_untag_resource", { jobId: j.id, tagName });
            await loadOrganizeOverview(q.id, true);
          })();
        },
        onAddTag: (tagName) => {
          void (async () => {
            await invoke("tab_tag_resources", { jobIds: [j.id], tagNames: [tagName] });
            await loadOrganizeOverview(q.id, true);
          })();
        },
      };
      return;
    }

    if (!j) {
      sidebarState.modeInspect = { mode: "empty", message: "Select an item on the left to inspect it." };
      return;
    }

    if (mode === "repair") {
      const rState = snapshot.tab_repair_items?.[j.id];
      const diag = rState?.diagnosis;
      const rep = rState?.report;
      const protoBase = navigator.userAgent.includes("Windows") ? "http://preview.localhost" : "preview://localhost";
      const winner = rep?.candidates.find((candidate) => candidate.strategy_name === rep.selected_strategy);
      sidebarState.modeInspect = {
        mode: "repair",
        jobId: j.id,
        fileName: jobFileName(j),
        diagnosis: diag ? {
          fileSizeLabel: fmtBytes(diag.file_size),
          sha256Short: diag.sha256.slice(0, 14),
          anomalies: diag.anomalies,
          atomsSummary: diag.atoms.slice(0, 8).map((a) => `${a.tag}(${fmtBytes(a.declared_size)})`).join(" → "),
        } : null,
        previewSheetUrl: rState?.preview_sheet_filename ? `${protoBase}/${encodeURIComponent(rState.preview_sheet_filename)}` : null,
        report: rep ? {
          selectedStrategy: rep.selected_strategy || "—",
          frames: String(winner?.decoded_video_frames ?? "—"),
          durationLabel: fmtDuration(winner?.recovered_duration_secs || 0),
          integrityLabel: rep.input_untouched_verified ? "Verified ✓" : "Checked",
        } : null,
        onExportJson: () => {
          void (async () => {
            const dest = await dialog.save({ defaultPath: `${jobFileName(j)}.recovery.json` });
            if (dest) void invoke("export_tab_repair_report", { jobId: j.id, destPath: dest, format: "json" });
          })();
        },
        onExportTxt: () => {
          void (async () => {
            const dest = await dialog.save({ defaultPath: `${jobFileName(j)}.recovery.txt` });
            if (dest) void invoke("export_tab_repair_report", { jobId: j.id, destPath: dest, format: "txt" });
          })();
        },
      };
      return;
    }

    const dec = jobDecision(j);
    const info = jobVideoInfo(j);
    const stamps = [0.10, 0.25, 0.40, 0.60, 0.75, 0.90];
    const storyboardKey = storyboardCacheKey(j);
    if (currentStoryboardInspectionKey !== storyboardKey) {
      if (currentStoryboardInspectionKey) clearStoryboardUiCache(currentStoryboardInspectionKey);
      clearStoryboardUiCache(storyboardKey);
      currentStoryboardInspectionKey = storyboardKey;
    }
    const cachedUrls = storyboardCache.get(storyboardKey) ?? null;
    const sbErr = storyboardErrorByJob.get(storyboardKey) ?? null;

    sidebarState.modeInspect = {
      mode: "explore",
      jobId: j.id,
      fileName: jobFileName(j),
      metaLine: `${fmtBytes(j.input_bytes)} · ${fmtDuration(info.dur)} · ${info.codec}${info.mbps > 0 ? " " + info.mbps + " Mbps" : ""}`,
      decision: dec,
      stamps,
      cachedUrls,
      storyboardError: sbErr,
      onRetryStoryboard: () => {
        clearStoryboardUiCache(storyboardKey);
        renderSidebar();
      },
      onPreview15s: () => openSamplePreviewModal(j),
      onSetDecision: (next) => {
        void setJobDecision({ jobId: j.id, decision: next });
      },
      onForwardOne: () => openForwardModal([j.id], dec === "repair" ? "repair" : "encode", "selected file", false),
    };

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

    const forwardState = {
      count: chosenJobs.length,
      label,
      sourceTabName: q.name,
      totalBytesLabel: fmtBytes(totalFwdBytes),
      items: chosenJobs.map((j) => ({
        name: useOut && snapshot.tab_repair_items?.[j.id]?.output_path
          ? (snapshot.tab_repair_items[j.id].output_path.split(/[\\/]/).pop() || jobFileName(j))
          : jobFileName(j),
        bytesLabel: fmtBytes(j.input_bytes),
      })),
      otherTabs: otherTabs.map((ot) => {
        const m = activeMode(ot);
        const meta = MODE_META[m] || MODE_META.encode;
        return {
          id: ot.id,
          name: ot.name,
          modeLabel: meta.label,
          iconPath: meta.iconPath,
          count: tabJobCounts.get(ot.id) || 0,
        };
      }),
      selectedTargetId,
      selectedNewMode: selectedNewMode as WorkspaceMode,
      newTabName: defaultNewName(selectedNewMode),
      defaultNameForMode: (m: WorkspaceMode) => defaultNewName(m),
      onSubmit: async () => {
        const isNew = forwardState.selectedTargetId === "__new__";
        try {
          const dest = await invoke<QueueTab>("forward_resources_to_tab", {
            fromQueueId: q.id,
            targetQueueId: isNew ? null : forwardState.selectedTargetId,
            newTabName: isNew ? (forwardState.newTabName.trim() || defaultNewName(forwardState.selectedNewMode)) : null,
            newTabMode: isNew ? forwardState.selectedNewMode : null,
            jobIds,
            useOutputFile: Boolean(useOut),
          });
          closeModal();
          showToast(`Forwarded ${chosenJobs.length} item${chosenJobs.length === 1 ? "" : "s"} to "${dest.name}"`, "success");
        } catch (err) {
          showToast(String(err), "warn");
        }
      },
    };

    openModalEl("Forward Resources to Tab", { kind: "forward", state: forwardState }, [
      { label: "Cancel", cls: "btn", onClick: closeModal },
      {
        label: "Forward & Open Tab",
        cls: "btn btn-primary",
        onClick: () => forwardState.onSubmit(),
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
  function openModalEl(title: string, bodyEl: ModalBody, buttons: readonly ModalButton[], opts: { wide?: boolean } = {}) {
    const wide = Boolean(opts.wide);
    chromeState.modalExpanded = Boolean(wide && chromeState.modal?.wide && chromeState.modalExpanded);
    chromeState.modal = { title, body: bodyEl, buttons, wide, close: closeModal };
  }

  function closeModal() {
    chromeState.modal = null;
    chromeState.modalExpanded = false;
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
    const pctText = dlProg?.percent != null ? `${dlProg.percent.toFixed(0)}%` : "…";
    const fileText = dlProg?.file_label || "Preparing download…";
    const toolsModalState = {
      caps: caps
        ? {
            ffmpegPath: caps.ffmpeg_path,
            ffmpegVersion: caps.ffmpeg_version,
            ffprobePath: caps.ffprobe_path,
            ffprobeVersion: caps.ffprobe_version,
            codecsLabel: caps.available_codecs.map((c) => c.toUpperCase()).join(", ") || "None (Remux only)",
          }
        : null,
      statusError: ts.error || "Not found",
      repairHint: ts.repair_hint || "",
      toolsError: toolsError || null,
      downloadingLabel: !toolsError && isDownloadingFfmpeg ? `${fileText} (${pctText})` : null,
      downloadError: !toolsError && !isDownloadingFfmpeg ? (settingsView.resourceDownloadError || null) : null,
    };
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
    openModalEl("FFmpeg & ffprobe Tools", { kind: "tools", state: toolsModalState }, [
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

    let progressState: { title: string; pct: number; detail: string } | null = null;
    const draw = () => {
      const selectableIds = candidates.filter(isRowSelectable).map((c) => c.job_id);
      const winnerIds = candidates.filter((c) => isRowDeletable(c) && candStats(c).passes).map((c) => c.job_id);
      const underIds = candidates.filter((c) => isRowRevertable(c) && !candStats(c).passes).map((c) => c.job_id);

      const selectedCands = candidates.filter((c) => selectedIds.has(c.job_id));
      const selectedDeletable = selectedCands.filter(isRowDeletable);
      const selectedRevertable = selectedCands.filter(isRowRevertable);
      const totalDeleteOrigBytes = selectedDeletable.reduce((acc, c) => acc + c.input_bytes, 0);
      const totalRevertOutBytes = selectedRevertable.reduce((acc, c) => acc + c.output_bytes, 0);
      const nonTrashCount = selectedDeletable.filter((c) => !c.trash_supported).length;

      const actionLabel = nonTrashCount > 0
        ? `Delete ${selectedDeletable.length} Original(s) (${fmtBytes(totalDeleteOrigBytes)}; ${nonTrashCount} perm)`
        : `Trash ${selectedDeletable.length} Original(s) (${fmtBytes(totalDeleteOrigBytes)})`;

      const runWithProgress = async (titlePrefix: string, fn: () => Promise<void>) => {
        if (isRunning) return;
        isRunning = true;
        progressState = { title: titlePrefix, pct: 0, detail: "Preparing…" };
        draw();
        let unlisten: (() => void) | null = null;
        try {
          unlisten = await event.listen<FileBatchProgress>("review_originals_progress", (ev) => {
            const p = ev.payload;
            if (!p) return;
            const tot = Math.max(1, p.total || selectedIds.size);
            const done = Math.min(tot, p.done || 0);
            const pct = Math.round((done / tot) * 100);
            progressState = {
              title: `${titlePrefix} ${done} / ${tot}… (${p.succeeded || 0} done${p.failed ? `, ${p.failed} failed` : ""})`,
              pct,
              detail: p.current_file ? `Working on ${p.current_file}…` : "",
            };
            const modalBody = chromeState.modal?.body;
            if (modalBody && modalBody.kind === "reviewOriginals") {
              modalBody.state.progress = progressState;
            }
          });
          await fn();
        } catch (err) {
          isRunning = false;
          progressState = null;
          showToast(String(err), "warn");
          draw();
        } finally {
          if (unlisten) unlisten();
        }
      };

      const rows = candidates.map((c) => {
        const prot = isProtectedSource(c.source_path);
        const canSelect = isRowSelectable(c) && !isRunning;
        const st = candStats(c);
        let statusPrefix = "";
        let statusWarn: string | null = null;
        if (c.cleanup_outcome === "trashed") statusPrefix = "Original Deleted / Trashed";
        else if (prot) statusPrefix = "Protected ★ (revertable)";
        else if (!c.eligible) statusPrefix = c.ineligibility_reason || "Ineligible";
        else if (!c.trash_supported) {
          statusPrefix = `${c.codec_label} · `;
          statusWarn = "Direct delete (no OS Trash)";
        } else {
          statusPrefix = `${c.codec_label} · OS Trash`;
        }
        const savingsKind: "larger" | "pass" | "under" = st.savedBytes <= 0 ? "larger" : st.passes ? "pass" : "under";
        const savingsText = st.savedBytes <= 0
          ? `+${fmtBytes(Math.abs(st.savedBytes))} larger`
          : `-${fmtBytes(st.savedBytes)} (${st.savedPct.toFixed(1)}%)`;
        return {
          jobId: c.job_id,
          sourcePath: c.source_path,
          sizesLabel: `${fmtBytes(c.input_bytes)} → ${fmtBytes(c.output_bytes)}`,
          savingsKind,
          savingsText,
          statusPrefix,
          statusWarn,
          selected: selectedIds.has(c.job_id),
          canSelect,
        };
      });

      openModalEl(
        "Manage Files — Originals & Outputs",
        {
          kind: "reviewOriginals",
          state: {
            isRunning,
            selectableCount: selectableIds.length,
            selectedCount: selectedIds.size,
            winnerCount: winnerIds.length,
            underCount: underIds.length,
            ruleMinPct,
            ruleMinMb,
            progress: progressState,
            rows,
            onSelectAll: () => { selectableIds.forEach((id) => selectedIds.add(id)); draw(); },
            onClearAll: () => { selectedIds.clear(); draw(); },
            onRulePctChange: (val) => { ruleMinPct = Math.max(0, Math.min(95, val)); draw(); },
            onRuleMbChange: (val) => { ruleMinMb = Math.max(0, val); draw(); },
            onApplyPreset: (pVal, mVal) => { ruleMinPct = pVal; ruleMinMb = mVal; draw(); },
            onSelectWinners: () => { selectedIds.clear(); winnerIds.forEach((id) => selectedIds.add(id)); draw(); },
            onSelectUnder: () => { selectedIds.clear(); underIds.forEach((id) => selectedIds.add(id)); draw(); },
            onToggleRow: (jobId, checked) => {
              if (checked) selectedIds.add(jobId);
              else selectedIds.delete(jobId);
              draw();
            },
          },
        },
        [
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
        ],
        { wide: true }
      );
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
    openModalEl(
      "Preflight & Output Path Preview",
      {
        kind: "preflight",
        state: {
          blockingErrors: rep.blocking_errors || [],
          warnings: rep.warnings || [],
          previews: (rep.previews || []).map((p) => ({
            sourcePath: p.source_path,
            destinationPath: p.destination_path,
            fsLabel: `${p.fs_type ? p.fs_type.toUpperCase() : "—"}${p.atomic_no_replace_supported === false ? " (safe fallback)" : ""}`,
            error: p.error || null,
            targetExists: Boolean(p.target_exists),
            isReplace: q.output_config?.mode === "replace_original",
          })),
          onReloadFfprobe: () => {
            closeModal();
            void reloadFfprobeData({ queueId: q.id });
          },
        },
      },
      [
        { label: "Reload ffprobe data", cls: "btn btn-secondary", onClick: () => { closeModal(); void reloadFfprobeData({ queueId: q.id }); } },
        { label: "Close", cls: "btn btn-primary", onClick: closeModal },
      ],
      { wide: true }
    );
  }

  async function openStagedCompareModal(info: StagedOutputInfo) {
    const compPath = info.staged_exists && info.staged_path ? info.staged_path : info.destination_path;
    if (!compPath) return showToast("No encoded file path available to compare.", "warn");
    const jobRec = (snapshot?.jobs || []).find((x) => x.id === info.job_id);
    const dur = Math.max(2, Number(jobRec?.probe?.format?.duration_secs || 60));
    const initialSeek = Math.min(dur * 0.25, Math.max(0, dur - 2));

    openModalEl(
      "Compare Original vs Encoded Output",
      {
        kind: "stagedCompare",
        state: {
          sourceName: (info.source_path || "").split(/[/\\]/).pop() || "",
          encodedBytesLabel: fmtBytes(info.staged_bytes || jobRec?.output_bytes || 0),
          duration: dur,
          initialSeek,
          loadPair: (seek, fullRes, includeDelta, gain) =>
            invoke<FrameComparison>("get_sample_comparison_pair", {
              sourcePath: info.source_path,
              encodedPath: compPath,
              origTs: seek,
              encTs: seek,
              fullResolution: fullRes,
              includeDelta,
              deltaGain: gain,
            }),
        },
      },
      [
        { label: "Resolve Output…", cls: "btn btn-primary", onClick: () => openResolveStagedModal(info.job_id) },
        { label: "Close", cls: "btn", onClick: closeModal },
      ],
      { wide: true }
    );
  }

  async function openResolveStagedModal(jobId: string) {
    let info: StagedOutputInfo;
    try {
      info = await invoke<StagedOutputInfo>("get_staged_output_info", { jobId });
    } catch (err) {
      return showToast(String(err), "warn");
    }

    const isConfirmSideBySide = info.error_stage === "confirm_replace" && !info.staged_exists && info.target_exists;
    const capTxt = info.capabilities
      ? `${info.capabilities.fs_type.toUpperCase()} · ${info.capabilities.mount_point}${info.capabilities.supports_atomic_no_replace ? " · Atomic move" : " · Fault-tolerant fallback"}${info.capabilities.supports_trash ? " · Trash OK" : " · No OS Trash"}`
      : "Unknown destination filesystem";

    openModalEl(
      "Resolve Encoded Output",
      {
        kind: "resolveStaged",
        state: {
          errorMessage: info.error_message || "Output waiting for your decision.",
          sourcePath: info.source_path,
          sourceExists: Boolean(info.source_exists),
          destinationPath: info.destination_path,
          targetExists: Boolean(info.target_exists),
          stagedPath: info.staged_path || null,
          stagedExists: Boolean(info.staged_exists),
          stagedBytesLabel: fmtBytes(info.staged_bytes),
          capTxt,
          isConfirmSideBySide,
          onCompare: () => { void openStagedCompareModal(info); },
          onOpenStaged: () => { void invoke("reveal_staged_file", { jobId }).catch((e) => showToast(String(e), "warn")); },
          onOpenDest: () => { void invoke("reveal_folder", { path: info.destination_path }).catch((e) => showToast(String(e), "warn")); },
          onOpenSrc: () => { void invoke("reveal_folder", { path: info.source_path }).catch((e) => showToast(String(e), "warn")); },
          onAction: async (action, keepBackup, pickSavePath) => {
            let targetPath: string | null = null;
            if (pickSavePath) {
              const picked = await dialog.save({ defaultPath: info.destination_path });
              if (!picked) return;
              targetPath = picked;
            }
            try {
              await invoke("resolve_staged_publish", {
                jobId,
                action,
                targetPath,
                keepOriginalBackup: keepBackup,
              });
              closeModal();
              showToast("Updated output resolution.", "success");
            } catch (err) {
              showToast(String(err), "warn");
            }
          },
        },
      },
      [{ label: "Close", cls: "btn", onClick: closeModal }]
    );
  }

  function openBatchResolveModal(jobIds: string[]) {
    const all = snapshot?.jobs || [];
    const jobs = (jobIds || []).map((id) => all.find((j) => j.id === id)).filter((j): j is JobRecord => Boolean(j));
    if (!jobs.length) return showToast("No recoverable jobs selected.", "info");

    const totalIn = jobs.reduce((a, b) => a + (b.input_bytes || 0), 0);
    const totalOut = jobs.reduce((a, b) => a + knownJobOutputBytes(b), 0);
    const withStagedCount = jobs.filter((j) => Boolean(j.staged_path)).length;
    const distinctErrs = Array.from(new Set(jobs.map((j) => (j.error_message || "").trim()).filter(Boolean)));
    const q = activeQueue();

    const batchState = {
      jobCount: jobs.length,
      summarySizesLabel: `${fmtBytes(totalIn)} input${totalOut > 0 ? ` → ${fmtBytes(totalOut)} encoded (${fmtRatio(totalIn, totalOut)})` : ""}`,
      withStagedCount,
      issueSummary: distinctErrs.length === 1
        ? distinctErrs[0]
        : (distinctErrs.length > 1 ? `${distinctErrs.length} different issues across selection.` : null),
      singleIssue: distinctErrs.length === 1,
      initialTemplate: q?.output_config?.path_template || "",
      initialRegexFind: q?.output_config?.regex_find || "",
      initialRegexReplace: q?.output_config?.regex_replace || "",
      running: false,
      progress: null as { title: string; pct: number; detail: string } | null,
      onPickDir: async () => {
        const dir = await dialog.open({ directory: true });
        return Array.isArray(dir) ? (dir[0] || null) : (dir || null);
      },
      onRunBatch: async (params: {
        action: string;
        targetDir: string | null;
        pathTemplate: string | null;
        regexFind: string | null;
        regexReplace: string | null;
        keepOriginalBackup: boolean;
      }) => {
        if (batchState.running) return;
        batchState.running = true;
        batchState.progress = { title: "Starting batch resolve…", pct: 0, detail: "Preparing…" };
        openModalEl(`Batch Resolve ${jobs.length} Files`, { kind: "batchResolve", state: batchState }, [
          { label: "Close", cls: "btn", disabled: true, onClick: closeModal },
        ]);

        let unlisten: (() => void) | null = null;
        try {
          unlisten = await event.listen<FileBatchProgress>("batch_resolve_progress", (ev) => {
            const p = ev.payload;
            if (!p) return;
            const tot = Math.max(1, p.total || jobs.length);
            const done = Math.min(tot, p.done || 0);
            const pct = Math.round((done / tot) * 100);
            const prog = {
              title: `Resolved ${done} / ${tot}… (${p.succeeded || 0} ok${p.failed ? `, ${p.failed} failed` : ""})`,
              pct,
              detail: p.current_file ? `${p.phase || "Working"}: ${p.current_file}` : "",
            };
            batchState.progress = prog;
            const mb = chromeState.modal?.body;
            if (mb && mb.kind === "batchResolve") mb.state.progress = prog;
          });

          const res = await invoke<BatchResolveResult>("batch_resolve_staged_publish", {
            jobIds: jobs.map((x) => x.id),
            action: params.action,
            targetDir: params.targetDir,
            pathTemplate: params.pathTemplate,
            regexFind: params.regexFind,
            regexReplace: params.regexReplace,
            keepOriginalBackup: params.keepOriginalBackup,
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
          batchState.running = false;
          batchState.progress = null;
          openModalEl(`Batch Resolve ${jobs.length} Files`, { kind: "batchResolve", state: batchState }, [
            { label: "Close", cls: "btn", onClick: closeModal },
          ]);
        } finally {
          if (unlisten) unlisten();
          batchState.running = false;
        }
      },
    };

    openModalEl(`Batch Resolve ${jobs.length} Files`, { kind: "batchResolve", state: batchState }, [
      { label: "Close", cls: "btn", onClick: closeModal },
    ]);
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
    if (organizeState.sideRail) {
      const catItem = organizeState.sideRail.toolItems.find((it) => it.id === "catalog_dups");
      if (catItem) {
        catItem.statusCls = catalogDupStatus.status === "running"
          ? "is-running"
          : catalogDupStatus.status === "failed"
            ? "is-err"
            : catalogDupStatus.scanned
              ? "is-done"
              : "is-idle";
        catItem.statusText = catalogDupStatus.status === "running"
          ? `Running ${Math.round(catalogDupStatus.pct || 0)}%`
          : catalogDupStatus.status === "failed"
            ? "Failed"
            : catalogDupStatus.scanned
              ? `${catalogDupStatus.count ?? 0} grp`
              : "Not started";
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
    filterDrawerOpen = !filterDrawerOpen;
    syncEncodeFilterControls();
    renderFilterRulesDrawer(activeQueueJobs());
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
    if (encodeState.colFilterPopover && !asElement(e.target)?.closest(".col-filter-popover") && !asElement(e.target)?.closest("[data-col-flt]") && !asElement(e.target)?.closest(".enc-chip-edit")) {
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

  event.listen("snapshot_changed", () => scheduleRefreshSnapshot(180));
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
