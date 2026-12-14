import type { QueueRowsView } from "../table-views";
import type {
  AppSnapshot,
  CommandArgs,
  JobDecision,
  JobProgressEvent,
  JobRecord,
  PreflightReport,
  QueueTab,
  RecoveryProgress,
  SpeedSample,
  TabDedupeGroup,
  TabOrganizeOverview,
  TabWorkspaceMeta,
  VolumeSpaceInfo,
} from "../app-domain";
import type { ModalBody, ModalButton } from "../chrome/chrome.svelte";
import type { WorkspaceMode } from "../chrome/modes";
import type { EncodeQueueRow } from "../encode-queue-types";
import type {
  DedupeProgress,
  ImportProgress,
  MoveByTagResult,
  StagedOutputInfo,
  StartQueueResponse,
  TrashPreviewPlan,
} from "../file-commands";
import type { QueuePageVisibleCols } from "../queue-page-types";
import type { TagSuggestionRecord } from "../settings-view.svelte";
import type { QueueSettingsPatch } from "../setup/setup-types";

export type SearchMode = "name" | "path" | "regex";

export interface TextFilterRule {
  id: string;
  action: "include" | "exclude";
  target: "any" | "name" | "path";
  mode: "text" | "regex";
  value: string;
}

export type EncodeColumn = "file" | "codec" | "res" | "duration" | "size" | "bitrate" | "target" | "status";

export interface EncodeFilters {
  search: string;
  searchMode: SearchMode;
  searchInvert: boolean;
  textRules: TextFilterRule[];
  textIncludeMatch: "all" | "any";
  codec: string;
  selectedCodecs: Set<string>;
  resOp: "ge" | "lt";
  resHeight: number;
  durOp: "ge" | "lt";
  durSecs: number;
  durUnit: "s" | "m" | "h";
  sizeOp: "ge" | "lt";
  minMb: number;
  sizeUnit: string;
  bitrateOp: "ge" | "lt";
  minMbps: number;
  target: string;
  status: string;
}

export type OrganizeSideTab =
  | "largest"
  | "duplicates"
  | "watermarks"
  | "faces"
  | "folder"
  | "library"
  | "catalog_dups"
  | "batch"
  | "catalog_people"
  | "integrity"
  | "tasks";

export interface PagedJobsCache {
  queueId: string;
  sortBy: string;
  sortDesc: boolean;
  search: string;
  items: JobRecord[];
  totalCount: number;
  totalBytes: number;
  loading: boolean;
  exhausted: boolean;
}

export interface PagedDedupeCache {
  queueId: string;
  groups: TabDedupeGroup[];
  totalGroups: number;
  recommendedCount: number;
  recommendedBytes: number;
  loading: boolean;
  exhausted: boolean;
}

export interface TabTagExtractProgress {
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

export interface EncodeTableCols {
  rowNum: boolean;
  preview: boolean;
  codec: boolean;
  res: boolean;
  duration: boolean;
  size: boolean;
  bitrate: boolean;
  status: boolean;
}

export type QueuePageColKey = "file" | "recipe" | "in" | "out" | "bitrate" | "status";
export type QueuePageCols = Record<QueuePageColKey, boolean>;

export interface TabDriveStatus {
  offline_mounts: Array<{ mount_point: string; affected_count: number; is_network_like: boolean }>;
  total_checked: number;
  offline_count: number;
  all_offline: boolean;
}

export interface PosterWarmState {
  queue_id: string;
  done: number;
  total: number;
  current_file: string;
  active: boolean;
  job_files: [string, string][];
}

export interface PreviewTaskState {
  active: boolean;
  job_id: string;
  file_name: string;
}

export interface RescanProgressState {
  queue_id: string;
  root_path: string | null;
  dirs_checked: number;
  percent: number;
  current_dir: string;
  stage?: string;
  detail?: string;
}

export interface BgTabBuffer {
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
}

export interface EncodeRowsCacheEntry {
  snapshotJobs: JobRecord[] | null;
  queueId: string;
  compact: boolean;
  sortKey: string;
  rows: EncodeQueueRow[];
}

export interface AppContext {
  // Tauri & DOM helpers
  invoke: <T = unknown>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
  dialog: Window["__TAURI__"]["dialog"];
  event: Window["__TAURI__"]["event"];
  $: <T extends HTMLElement = HTMLElement>(id: string) => T | null;
  queryHtml: <T extends HTMLElement = HTMLElement>(root: ParentNode, selector: string) => T | null;
  queryHtmlAll: <T extends HTMLElement = HTMLElement>(root: ParentNode, selector: string) => NodeListOf<T>;
  removePendingJobs: (args: CommandArgs["remove_pending_jobs"]) => Promise<void>;
  deleteQueueTab: (args: CommandArgs["delete_queue_tab"]) => Promise<void>;
  setJobDecision: (args: CommandArgs["set_job_decision"]) => Promise<void>;

  // Core snapshot & active selection getters/setters
  getSnapshot: () => AppSnapshot | null;
  activeQueue: () => QueueTab | null;
  activateQueueTab: (queueId: string, openQueue?: boolean, jobId?: string) => Promise<void>;
  activeQueueJobs: () => JobRecord[];
  activeTabMeta: (q: QueueTab | null) => TabWorkspaceMeta;
  findJobById: (jobId: string | null, q?: QueueTab | null, fallbackJobs?: JobRecord[]) => JobRecord | null;
  jobDecision: (j: JobRecord) => JobDecision;
  isProtectedSource: (sourcePath: string) => boolean;
  sharedQueueName: (j: JobRecord) => string | null;
  findQueueVolumeInfo: (q: QueueTab | null) => VolumeSpaceInfo | null;
  activeEncodeSubView: (q: QueueTab | null) => "list" | "stats" | "queue";
  setActiveEncodeSubView: (q: QueueTab | null, subView: "list" | "stats" | "queue") => void;

  // Mutable state accessors
  getSelectedJobId: () => string | null;
  setSelectedJobId: (id: string | null) => void;
  getSidebarOpen: () => boolean;
  setSidebarOpen: (open: boolean) => void;
  getSidebarMode: () => "setup" | "job";
  setSidebarMode: (mode: "setup" | "job") => void;
  getExploreViewMode: () => "list" | "gallery" | "stats";
  setExploreViewMode: (mode: "list" | "gallery" | "stats") => void;
  getEncodeViewMode: () => "list" | "gallery";
  setEncodeViewMode: (mode: "list" | "gallery") => void;
  getExploreFilterMode: () => "all" | "unreviewed" | "compress" | "protected" | "repair";
  setExploreFilterMode: (mode: "all" | "unreviewed" | "compress" | "protected" | "repair") => void;
  getSortMode: () => "manual" | "largest" | "bitrate";
  setSortMode: (mode: "manual" | "largest" | "bitrate") => void;
  getCurrentPlatformView: () => string;
  getSettingsTabOpen: () => boolean;
  setSettingsTabOpen: (open: boolean) => void;
  getLatestTasksCount: () => number;
  getCatalogFacesEnabled: () => boolean;

  // Shared mutable maps/sets
  repairLiveProgress: Map<string, RecoveryProgress>;
  liveProgressByJob: Map<string, JobProgressEvent>;
  encodeRunOrder: Map<string, number>;
  getEncodeJobsById: () => Map<string, JobRecord>;
  setEncodeJobsById: (m: Map<string, JobRecord>) => void;
  bgBuffersByQueue: Map<string, BgTabBuffer>;
  importScanByQueue: Map<string, { queueId: string; queueName: string; progress: ImportProgress | null }>;
  getActiveImportScanQueueId: () => string | null;
  setActiveImportScanQueueId: (id: string | null) => void;
  lineageExpandedByQueue: Set<string>;
  rescanningQueues: Set<string>;
  rescanningTargets: Set<string>;
  rescanProgressByKey: Map<string, RescanProgressState>;
  removingSourceTargets: Set<string>;
  tabDriveStatusByQueue: Map<string, TabDriveStatus>;
  tabDriveCheckInFlight: Set<string>;
  checkedJobIds: Set<string>;
  getQueueRowsView: () => QueueRowsView;
  queueCheckedIds: Set<string>;
  expandedJobIds: Set<string>;
  orgSelectedByQueue: Map<string, Set<string>>;
  orgItemBytesByQueue: Map<string, Map<string, number>>;
  getOrgSelectedSet: (qid?: string) => Set<string>;
  getOrgItemBytesMap: (qid?: string) => Map<string, number>;
  computeOrgSelectedBytes: (qid: string, orgSel: Set<string>, jobById: Map<string, JobRecord>) => number;
  orgBulkBytesByQueue: Map<string, number>;
  lastOrgCheckedIdByQueue: Map<string, string>;
  posterRevByJob: Map<string, number>;
  posterErrorByJob: Map<string, string>;
  posterWarmErrors: Map<string, string>;
  posterWarmDoneJobs: Set<string>;
  storyboardCache: Map<string, string[]>;
  storyboardInflight: Set<string>;
  storyboardErrorByJob: Map<string, string>;
  getCurrentStoryboardInspectionKey: () => string | null;
  setCurrentStoryboardInspectionKey: (key: string | null) => void;
  storyboardCacheKey: (job: JobRecord) => string;
  clearStoryboardUiCache: (key: string) => void;
  getPosterRev: () => number;
  setPosterRev: (rev: number) => void;
  getLastWarmedPosterTabSig: () => string;
  setLastWarmedPosterTabSig: (sig: string) => void;
  getActivePreviewTask: () => PreviewTaskState | null;
  setActivePreviewTask: (t: PreviewTaskState | null) => void;
  getActivePosterWarm: () => PosterWarmState | null;
  setActivePosterWarm: (w: PosterWarmState | null) => void;
  getEncodeRowsCache: () => EncodeRowsCacheEntry | null;
  setEncodeRowsCache: (c: EncodeRowsCacheEntry | null) => void;

  // Organize state
  getOrganizeSideTab: () => OrganizeSideTab;
  setOrganizeSideTab: (tab: OrganizeSideTab) => void;
  getOrganizeSidebarCollapsed: () => boolean;
  setOrganizeSidebarCollapsed: (collapsed: boolean) => void;
  getActiveEmbeddedTool: () => OrganizeSideTab | null;
  setActiveEmbeddedTool: (tool: OrganizeSideTab | null) => void;
  getOrganizeOverview: () => TabOrganizeOverview | null;
  setOrganizeOverview: (ov: TabOrganizeOverview | null) => void;
  getOrganizeOverviewQueueId: () => string | null;
  setOrganizeOverviewQueueId: (id: string | null) => void;
  orgPageByTab: Record<string, number>;
  getDedupeAlsoSha256: () => boolean;
  setDedupeAlsoSha256: (v: boolean) => void;
  getDedupePerceptual: () => boolean;
  setDedupePerceptual: (v: boolean) => void;
  getDedupePerceptualPct: () => number;
  setDedupePerceptualPct: (v: number) => void;
  dedupeScanningQueues: Set<string>;
  ocrScanningQueues: Set<string>;
  faceScanningQueues: Set<string>;
  tagSuggestingQueues: Set<string>;
  tabTagSuggestionsByQueue: Map<string, TagSuggestionRecord[]>;
  tabDedupeProgressByQueue: Map<string, DedupeProgress>;
  tabTagExtractProgressByQueue: Map<string, TabTagExtractProgress>;
  tabDedupeCompletedQueues: Set<string>;
  tabOcrCompletedQueues: Set<string>;
  tabFacesCompletedQueues: Set<string>;
  getCatalogDupStatus: () => { status: string; pct: number; count: number | null; scanned: boolean };
  getMoveFolderTargetDir: () => string;
  setMoveFolderTargetDir: (dir: string) => void;
  getMoveSelectedTag: () => string;
  setMoveSelectedTag: (tag: string) => void;
  getMoveCopyOnly: () => boolean;
  setMoveCopyOnly: (v: boolean) => void;
  getMovePreserveSubfolders: () => boolean;
  setMovePreserveSubfolders: (v: boolean) => void;
  getMoveCollisionPolicy: () => "keep_existing" | "number" | "skip";
  setMoveCollisionPolicy: (v: "keep_existing" | "number" | "skip") => void;
  getMovePreviewResult: () => (MoveByTagResult & { _queueId: string }) | null;
  setMovePreviewResult: (r: (MoveByTagResult & { _queueId: string }) | null) => void;
  getMoveByTagRunning: () => boolean;
  setMoveByTagRunning: (v: boolean) => void;
  getPagedDedupeCache: () => PagedDedupeCache | null;
  setPagedDedupeCache: (c: PagedDedupeCache | null) => void;
  pagedJobsByKey: Map<string, PagedJobsCache>;
  getLastOrgLargestVirtualRange: () => { queueId: string; start: number; end: number; total: number } | null;
  setLastOrgLargestVirtualRange: (r: { queueId: string; start: number; end: number; total: number } | null) => void;
  getScrollContainerForKey: (key: string | null) => HTMLElement | null;
  saveCurrentSubtabScroll: () => void;
  restoreSubtabScrollIfChanged: (q: QueueTab | null) => void;
  getLoadedJobsFromBuffer: (buf: BgTabBuffer) => JobRecord[];
  updateBgLoadingIndicator: () => void;
  getDisplayLimit: (key: string, defaultLimit: number) => number;
  bumpDisplayLimit: (key: string, defaultLimit: number, step: number, maxLimit: number) => number;
  attachLoadMoreObserver: (sentinelEl: HTMLElement | null, onLoadMore: () => void, isEncode?: boolean) => void;
  ensureLargestWindowLoaded: (buf: BgTabBuffer, startIdx: number, endIdx: number) => Promise<void>;
  ensureFullJobDetailLoaded: (jobId: string) => Promise<void>;
  loadOrganizeOverview: (queueId: string, force?: boolean) => Promise<void>;

  // Telemetry & Preflight state
  getLiveSpeedJobId: () => string | null;
  setLiveSpeedJobId: (id: string | null) => void;
  getLiveSpeedHistory: () => SpeedSample[];
  setLiveSpeedHistory: (h: SpeedSample[]) => void;
  getTelemetryChartMetric: () => string;
  setTelemetryChartMetric: (m: string) => void;
  getTelemetryChartExpanded: () => boolean;
  setTelemetryChartExpanded: (v: boolean) => void;
  getTelemetryDetailsExpanded: () => boolean;
  setTelemetryDetailsExpanded: (v: boolean) => void;
  getTelemetrySelectedJobId: () => string | null;
  setTelemetrySelectedJobId: (id: string | null) => void;
  getQueuePageFilter: () => "all" | "active" | "completed" | "actionable" | "failed";
  setQueuePageFilter: (v: "all" | "active" | "completed" | "actionable" | "failed") => void;
  getQueuePageActionableSubFilter: () => "undecided" | "multi_codec";
  setQueuePageActionableSubFilter: (v: "undecided" | "multi_codec") => void;
  getQueuePageGroupBySource: () => boolean;
  setQueuePageGroupBySource: (v: boolean) => void;
  getMultiCodecIncludeDecided: () => boolean;
  setMultiCodecIncludeDecided: (v: boolean) => void;
  getQueuePageSameVideoPath: () => string | null;
  setQueuePageSameVideoPath: (v: string | null) => void;
  getQueueTableCols: () => QueuePageVisibleCols;
  setQueueTableCols: (v: QueuePageVisibleCols) => void;
  getQueueColWidths: () => Record<string, number>;
  setQueueColWidths: (v: Record<string, number>) => void;
  getVisibleQueueColKeys: () => string[];
  saveColWidths: <T extends Record<string, number>>(key: string, widths: T) => void;
  initResizableTable: (
    tbl: HTMLElement,
    colKeys: string[],
    widthsMap: Record<string, number>,
    defaultsMap: Record<string, number>,
    storageKey: string,
    onUpdate: (next: Record<string, number>) => void,
    freeScroll?: boolean
  ) => void;
  findActiveJobProgress: (jobId: string) => JobProgressEvent | null;
  updateDualProgressBarsDom: (q: QueueTab, jobs: JobRecord[], prog: JobProgressEvent | null) => void;
  updateEncodeProgressRow: (jobId: string, prog: JobProgressEvent, isQueueRow: boolean) => void;
  persistActiveTabFiltersIfChanged: (q: QueueTab | null) => void;
  getLastPreflightReport: () => PreflightReport | null;
  setLastPreflightReport: (r: PreflightReport | null) => void;
  getLastPreflightKey: () => string;
  setLastPreflightKey: (k: string) => void;
  getPreflightTimer: () => ReturnType<typeof setTimeout> | null;
  setPreflightTimer: (t: ReturnType<typeof setTimeout> | null) => void;

  // Cross-controller render & action hooks
  getSnapshotSeq: () => number;
  refreshSnapshot: () => Promise<void>;
  scheduleRefreshSnapshot: (delayMs?: number) => void;
  renderAll: () => void;
  renderTabs: () => void;
  renderActionBar: () => void;
  renderLineageBar: () => void;
  renderStatsProgressBanner: (q: QueueTab | null, jobs: JobRecord[]) => void;
  renderWorkspace: () => void;
  renderExploreView: (q: QueueTab, rawJobs: JobRecord[]) => void;
  renderOrganizeView: (q: QueueTab, jobs: JobRecord[]) => void;
  renderRepairView: (q: QueueTab, jobs: JobRecord[]) => void;
  renderSidebar: () => void;
  renderFooter: () => void;
  syncFooterTasks: () => void;
  syncTaskbarProgress: () => void;
  currentBgLoadingText: () => string;
  pickFolder: () => Promise<void>;
  pickFiles: () => Promise<void>;
  reloadFfprobeData: (opts: { queueId?: string | null; jobIds?: string[]; label?: string }) => Promise<void>;
  persistCheckedJobsForQueue: (queueId: string) => void;
  hasPausedWaitingJobs: (q: QueueTab | null | undefined, jobs: JobRecord[]) => boolean;
  resumeQueueWithConsent: (q: QueueTab) => Promise<void>;
  openModalEl: (title: string, bodyEl: ModalBody, buttons: readonly ModalButton[], opts?: { wide?: boolean }) => void;
  closeModal: () => void;
  openPromptModal: (title: string, label: string, defaultValue: string, onConfirm: (value: string) => void) => void;
  openProfilesModal: () => void;
  openPreflightPreviewModal: (q: QueueTab | null) => Promise<void>;
  schedulePreflightPreview: (q: QueueTab | null, overrideCfg?: import("../app-domain").OutputConfig | null) => void;
  triggerTabDedupeScan: (q: QueueTab | null) => Promise<void>;
  openForwardModal: (customJobIds?: string[] | null, targetMode?: WorkspaceMode | null, customLabel?: string | null, useOutputFile?: boolean | null) => void;
  switchQueueModeOptimistic: (q: QueueTab, mode: WorkspaceMode) => Promise<boolean>;
  sendJobsToPlayground: (jobIds: string[]) => void;
  openLivePreviewModal: (jobId: string) => void;
  openSamplePreviewModal: (job: JobRecord) => void;
  openStagedCompareModal: (info: StagedOutputInfo) => Promise<void>;
  openResolveStagedModal: (jobId: string) => Promise<void>;
  openBatchResolveModal: (jobIds: string[]) => void;
  openReviewOriginalsModal: (queueId: string) => Promise<void>;
  openEnqueueConsentModal: (q: QueueTab, resp: StartQueueResponse, jobIds: string[]) => void;
  openResumeQueueConsentModal: (queueId: string, resp: StartQueueResponse) => void;
  openTrashReviewModal: (plan: TrashPreviewPlan, onConfirm: () => Promise<void>) => void;
  openRenameSourceVideoModal: (job: JobRecord) => void;
  confirmAndDeleteJobSources: (jobs: JobRecord[]) => void;
  confirmAndDeleteJobOutputs: (jobs: JobRecord[], heading?: string) => void;
  confirmAndDequeueJobs: (jobs: JobRecord[], onAfter?: (removedCount: number) => void) => Promise<void>;
  replaceOriginalWithCompletedJob: (job: JobRecord) => Promise<void>;
  requeueJobsWithCurrentSetup: (q: QueueTab, jobIds: string[]) => Promise<void>;
  releaseActiveVideoHandles: () => Promise<void>;
  waitForQueueSettings: (id: string) => Promise<void>;
  patchActiveQueueSettings: (mutator: (patch: QueueSettingsPatch) => void, queueId?: string) => Promise<void>;
  jobPosterUrl: (jobId: string) => string;
  bumpJobPoster: (jobId: string) => void;
  getJobPosterForJob: (jobId: string, retry?: boolean) => Promise<{ url: string; sizeBytes: number; cached: boolean }>;
  prepareInlinePreviewForJob: (jobId: string) => Promise<{ url: string; sizeBytes: number; cached: boolean }>;
  loadLocalImageUrl: (mediaPath: string) => Promise<string>;
  loadRealStoryboardFrames: (job: JobRecord, durSecs: number, stamps: number[], cacheKey: string) => Promise<void>;
  triggerBackgroundPosterWarm: (q: QueueTab | null, jobs: JobRecord[]) => void;
  syncGroupedPosterWarm: () => void;
  renderStatsGraphView: (
    q: QueueTab,
    rawJobs: JobRecord[],
    opts?: { mode?: WorkspaceMode; totalUnfiltered?: number }
  ) => void;
  // Stats & Encode shared state/hooks
  encodeFilters: EncodeFilters;
  getEncodeSort: () => { col: EncodeColumn | null; dir: "asc" | "desc" };
  setEncodeSort: (s: { col: EncodeColumn | null; dir: "asc" | "desc" }) => void;
  getShowEncodePreviewCol: () => boolean;
  setShowEncodePreviewCol: (v: boolean) => void;
  getMetricBarMode: () => "size" | "bitrate" | "duration" | "off";
  setMetricBarMode: (v: "size" | "bitrate" | "duration" | "off") => void;
  getRenderedEncodeAllJobs: () => JobRecord[];
  setRenderedEncodeAllJobs: (jobs: JobRecord[]) => void;
  getRenderedEncodeJobs: () => JobRecord[];
  setRenderedEncodeJobs: (jobs: JobRecord[]) => void;
  isUiInteractionBusy: () => boolean;
  flushDeferredRender: () => void;
  getIsColResizing: () => boolean;
  setIsColResizing: (v: boolean) => void;
  setIsTableHeaderInteracting: (v: boolean) => void;
  getSuppressSortClickUntil: () => number;
  setSuppressSortClickUntil: (ts: number) => void;
  setIsChartInteracting: (v: boolean) => void;
  filterEncodeJobs: (jobs: JobRecord[]) => JobRecord[];
  resetAllEncodeFilters: () => void;
  updateEncodeStartControl: (q: QueueTab, jobs: JobRecord[]) => Record<string, unknown>;
  rescanTabFolders: (q: QueueTab) => Promise<void>;
  bindWorkspaceScrollTracker: () => void;
  ensureEncodeWindowLoaded: (buf: BgTabBuffer, startIdx: number, endIdx: number) => Promise<void>;
  getOrderedActiveQueueJobs: (queueId: string, jobsOverride?: JobRecord[]) => JobRecord[];
  getJobLiveProgress: (jobId: string, fallbackProg?: JobProgressEvent | null) => JobProgressEvent | null;
  getEncodeTableCols: () => EncodeTableCols;
  setEncodeTableCols: (v: EncodeTableCols) => void;
  getEncodeColWidths: () => Record<string, number>;
  setEncodeColWidths: (v: Record<string, number>) => void;
  getVisibleEncodeColKeys: () => string[];
  getPersistedTabFilters: () => Record<string, unknown>;
  getLastEncodeVirtualRange: () => { queueId: string; start: number; end: number; total: number; topPx: number; mode: "list" | "gallery"; cols: number } | null;
  setLastEncodeVirtualRange: (r: { queueId: string; start: number; end: number; total: number; topPx: number; mode: "list" | "gallery"; cols: number } | null) => void;
  renderOrgLargestVirtualWindow: (q: QueueTab, buf: BgTabBuffer, force?: boolean) => void;
  getLastCheckedJobId: () => string | null;
  setLastCheckedJobId: (id: string | null) => void;
  getFilterDrawerOpen: () => boolean;
  setFilterDrawerOpen: (v: boolean) => void;
  renderTabQueueView: (q: QueueTab | null, tabJobs: JobRecord[]) => void;
}
