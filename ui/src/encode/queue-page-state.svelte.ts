import type { QueuePageRow, QueuePageViewState, QueuePageVisibleCols } from "../queue-page-types";

export interface QueuePageRowsControllerHandle {
  update: (state: QueuePageViewState) => void;
  updateProgress: (
    id: string,
    progress: QueuePageRow["progress"],
    compression: QueuePageRow["compression"],
    bitrateDiff?: QueuePageRow["bitrateDiff"],
  ) => void;
  updateSelected: (id: string | null) => void;
  getTable: () => HTMLTableElement | null;
  scrollToRow: (id: string) => void;
}

export interface TelemetryRunningItem {
  id: string;
  fileName: string;
  pct: number;
  meta: string;
  active: boolean;
}

export interface QueueTelemetryView {
  jobId: string;
  statusLabel: string;
  fileName: string;
  sourcePath: string;
  oneLineStats: string;
  extraCount: number;
  runningCount: number;
  elapsedText: string;
  detailsExpanded: boolean;
  chartExpanded: boolean;
  chartMetric: string;
  runningItems: TelemetryRunningItem[];
  ratioIsLarger: boolean;
  ratioMain: string;
  ratioSub: string;
  outMain: string;
  outSub: string;
  speedMain: string;
  speedSub: string;
  progMain: string;
  progSub: string;
  chartTitle: string;
  chartLegendHtml: string;
  chartBodyHtml: string;
  onToggleDetails: () => void;
  onPickJob: (jobId: string) => void;
  onToggleChart: () => void;
  onSelectMetric: (metric: "speed" | "ratio" | "compare", fromKpi?: boolean) => void;
}

export interface MultiCodecFormatRow {
  jobId: string;
  selected: boolean;
  orderLabel: string;
  recipeLabel: string;
  destName: string;
  completedWithOut: boolean;
  isLarger: boolean;
  ratioLabel: string;
  outSubLabel: string;
  statusLabel: string;
  statusBadgeClass: string;
  showOutputBtn: boolean;
  replaceBtnKind: "none" | "done" | "pending_sibling" | "active";
  replaceBtnClass: string;
  replaceBtnLabel: string;
  replaceBtnTitle: string;
}

export interface MultiCodecGroupView {
  sourcePath: string;
  fileName: string;
  srcMeta: string;
  decided: boolean;
  unusedCount: number;
  unusedBytesLabel: string;
  rows: MultiCodecFormatRow[];
}

export interface QueuePageRowsMount {
  mountKey: string;
  initialState: QueuePageViewState;
  onToggle: (id: string, checked: boolean) => void;
  onToggleAll: (checked: boolean) => void;
  onSelect: (id: string) => void;
  onBatchAction: (ids: string[], action: string) => void;
  onAction: (id: string, action: string) => void;
  onMounted?: (controller: QueuePageRowsControllerHandle) => void;
}

export interface QueuePageViewModel {
  queueId: string;
  filter: "all" | "active" | "completed" | "actionable" | "failed";
  isLoadingRows: boolean;
  loadingRowsLabel: string | null;
  counts: {
    all: number;
    active: number;
    completed: number;
    actionable: number;
    failed: number;
  };
  sameVideoPath: string | null;
  sameVideoName: string;
  groupBySource: boolean;
  curParallel: number;
  parallelOpts: number[];
  curParallelLabel: string;
  prioShortLabel: string;
  priority: "background" | "below_normal" | "normal";
  visibleCols: QueuePageVisibleCols;
  allRecoverableCount: number;
  checkedRecoverableCount: number;
  retryableCount: number;
  finishedCount: number;
  isActionableView: boolean;
  isMultiCodecView: boolean;
  undecidedCount: number;
  visibleMultiCodecCount: number;
  allMultiCodecCount: number;
  decidedUnusedCount: number;
  multiCodecIncludeDecided: boolean;
  checkedRemovableCount: number;
  sameIssueExpandableCount: number;
  checkedRetryableCount: number;
  checkedRequeueableCount: number;
  multiCodecGroups: MultiCodecGroupView[];
  allQueuedCount: number;
  visibleCount: number;
  allRowsLoaded: boolean;
  displayedRows: number;
  totalDisplayedRows: number;
  pageNumber: number;
  pageCount: number;
  onPreviousPage: () => void;
  onNextPage: () => void;
  onLastPage: () => void;
  onSelectFilter: (flt: "all" | "active" | "completed" | "actionable" | "failed") => void;
  onClearSameVideo: () => void;
  onToggleGroupBySource: () => void;
  onSelectParallel: (limit: number) => void;
  onSelectPriority: (prio: "background" | "below_normal" | "normal") => void;
  onToggleCol: (key: keyof QueuePageVisibleCols) => void;
  onResetColWidths: () => void;
  onResolveAll: () => void;
  onRetryAll: () => void;
  onClearFinished: () => void;
  onRecoverLeakedOutputs: () => void;
  onCleanEmptyOutputFolders: () => void;
  onSelectActionableSub: (sub: "undecided" | "multi_codec") => void;
  onCleanAllUnused: () => void;
  onToggleIncludeDecided: (checked: boolean) => void;
  onShowDecided: () => void;
  onCleanGroupUnused: (sourcePath: string) => void;
  onMcShowOutput: (jobId: string) => void;
  onMcReplace: (jobId: string) => void;
  onMcSelectJob: (jobId: string) => void;
  onSelectSameError: () => void;
  onBatchResolve: () => void;
  onRetryChecked: () => void;
  onRequeueChecked: () => void;
  onRemoveChecked: () => void;
  onClearChecked: () => void;
  onEmptyBack: () => void;
}

export interface QueuePageState {
  view: QueuePageViewModel | null;
  telemetry: QueueTelemetryView | null;
  rowsMount: QueuePageRowsMount | null;
  rowsController: QueuePageRowsControllerHandle | null;
}

export const queuePageState: QueuePageState = $state({
  view: null,
  telemetry: null,
  rowsMount: null,
  rowsController: null,
});
