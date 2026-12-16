import type { EncodeQueueRow, EncodeQueueSurfaceState } from "../encode-queue-types";

export interface DriveOfflineBannerView {
  mounts: string;
  offlineCount: number;
  totalChecked: number;
  checking: boolean;
  recheck: () => void;
}

export interface WaitingBannerView {
  text: string;
  otherQueueName: string | null;
  jumpToOther: (() => void) | null;
  dismiss?: (() => void) | null;
}

export interface EncodeLoadMoreView {
  shownCount: number;
  totalCount: number;
  totalBytesLabel: string;
  bgMetaText: string;
  step: number;
  loading: boolean;
  onLoadMore: () => void;
}

export interface EncodeRowsControllerHandle {
  update: (next: EncodeQueueSurfaceState) => void;
  updateVisibility: (visibleIds: Set<string>, state: EncodeQueueSurfaceState) => void;
  updateSelection: (id: string, checked: boolean) => void;
  updateMasterSelection: (all: boolean, some: boolean) => void;
  updateSelected: (id: string) => void;
  updateRow: (id: string, patch: Partial<EncodeQueueRow>) => void;
  getTable: () => HTMLTableElement | null;
  updateProgress: (id: string, progress: EncodeQueueRow["progress"]) => void;
}

export interface EncodeRowsSurfaceMount {
  mountKey: string;
  initialState: EncodeQueueSurfaceState;
  onAction: (id: string, action: string) => void;
  getCheckedIds: () => string[];
  onBatchAction: (ids: string[], action: string) => void;
  onSelect: (id: string) => void;
  onToggleSelection: (id: string, checked: boolean, shiftKey?: boolean) => void;
  onToggleAll: (checked: boolean) => void;
  onSort: (column: string) => void;
  onFilter: (column: string, button: HTMLButtonElement) => void;
  onClearFilters: () => void;
  onRetryPoster: (id: string) => void;
  onMounted?: (controller: EncodeRowsControllerHandle) => void;
}

export interface ActiveFilterChip {
  key: string;
  col: string;
  label: string;
  tone?: "exclude" | "error";
}

export interface TextRulePillItem {
  id: string;
  action: "include" | "exclude";
  scopeText: string;
  valueText: string;
  error: string | null;
}

export interface FilterDrawerView {
  open: boolean;
  bestSavingsActive: boolean;
  exclModernActive: boolean;
  bitrate20Active: boolean;
  modernOnlyActive: boolean;
  includeCount: number;
  textIncludeMatch: "all" | "any";
  draftAction: "include" | "exclude";
  draftTarget: "any" | "name" | "path";
  draftMode: "text" | "regex";
  draftValue: string;
  ruleTargetLabel: string;
  rulePlaceholder: string;
  textRules: TextRulePillItem[];
  codecAnyActive: boolean;
  codecEntries: Array<{ name: string; count: number; active: boolean }>;
  statusEntries: Array<{ value: string; label: string; count: number; active: boolean }>;
  sizeOp: "ge" | "lt";
  sizeValStr: string;
  sizeUnit: "GB" | "MB";
  minMb: number;
  bitrateOp: "ge" | "lt";
  mbpsValStr: string;
  minMbps: number;
  resOp: "ge" | "lt";
  resValStr: string;
  resHeight: number;
  durOp: "ge" | "lt";
  durValStr: string;
  durUnit: "s" | "m" | "h";
  durSecs: number;
  selectableMatchCount: number;
  totalMatchCount: number;
  matchBytesLabel: string;
  onClose: () => void;
  onClearAll: () => void;
  onSmartPreset: (key: "best_savings" | "non_modern" | "bitrate_20" | "modern_only") => void;
  onToggleDraftAction: () => void;
  onCycleDraftTarget: () => void;
  onToggleDraftRegex: () => void;
  onDraftValueInput: (value: string) => void;
  onAddTextRule: () => void;
  onSetIncludeMatch: (mode: "all" | "any") => void;
  onFlipTextRule: (id: string) => void;
  onDeleteTextRule: (id: string) => void;
  onCodecQuick: (mode: "all" | "non_modern") => void;
  onToggleCodec: (name: string) => void;
  onSelectStatus: (status: string) => void;
  onToggleSizeOp: () => void;
  onToggleSizeUnit: (currentInput: string) => void;
  onSizeInput: (val: string) => void;
  onSizePreset: (mb: number) => void;
  onToggleBitrateOp: () => void;
  onBitrateInput: (val: string) => void;
  onBitratePreset: (mbps: number) => void;
  onToggleResOp: () => void;
  onResInput: (val: string) => void;
  onResPreset: (height: number) => void;
  onToggleDurOp: () => void;
  onToggleDurUnit: (currentInput: string) => void;
  onDurInput: (val: string) => void;
  onDurPreset: (secs: number) => void;
  onDeselectMatches: () => void;
  onAddMatches: () => void;
  onSelectMatches: () => void;
}

export type ColFilterPopoverView =
  | {
      kind: "search";
      colKey: string;
      sourceTag: string;
      title: string;
      anchorLeft: number;
      anchorBottom: number;
      search: string;
      searchMode: "name" | "path" | "regex";
      searchInvert: boolean;
      valid: boolean;
      error: string | null;
      onSearchInput: (val: string) => void;
      onSearchMode: (mode: "name" | "path" | "regex") => void;
      onSearchInvert: (checked: boolean) => void;
      onClose: () => void;
    }
  | {
      kind: "res_slider";
      colKey: string;
      sourceTag: string;
      title: string;
      anchorLeft: number;
      anchorBottom: number;
      resOp: "ge" | "lt";
      resHeight: number;
      readout: string;
      onOp: (op: "ge" | "lt") => void;
      onHeight: (height: number) => void;
      onClose: () => void;
    }
  | {
      kind: "numeric_custom";
      colKey: string;
      sourceTag: string;
      title: string;
      anchorLeft: number;
      anchorBottom: number;
      op: "ge" | "lt";
      currentVal: number;
      options: Array<[number, string]>;
      units: Array<[string, string, number]>;
      placeholder: string;
      initialInput: string;
      initialUnit: string;
      onOp: (op: "ge" | "lt") => void;
      onSelectOption: (val: number) => void;
      onApplyCustom: (num: number, mult: number) => void;
      onClose: () => void;
    }
  | {
      kind: "codec_multi";
      colKey: string;
      sourceTag: string;
      title: string;
      anchorLeft: number;
      anchorBottom: number;
      presets: Array<{ value: string; label: string; active: boolean }>;
      entries: Array<{ name: string; count: number; checked: boolean }>;
      onPreset: (value: string) => void;
      onToggleCodec: (name: string) => void;
      onClose: () => void;
    }
  | {
      kind: "list";
      colKey: string;
      sourceTag: string;
      title: string;
      anchorLeft: number;
      anchorBottom: number;
      options: Array<{ value: string; label: string; active: boolean }>;
      onSelect: (value: string) => void;
      onClose: () => void;
    };

export interface StatsBucketRow {
  label: string;
  count: number;
  bytesLabel: string;
  sharePct: string;
  widthPct: number;
  isModern?: boolean;
  pending?: boolean;
}

export interface StatsTopItem {
  id: string;
  fileName: string;
  codec: string;
  res: string;
  mbps: number;
  bytesLabel: string;
  isModern: boolean;
  widthPct: number;
}

export interface StatsGraphView {
  queueName: string;
  isEncodeMode: boolean;
  isFiltered: boolean;
  totalFiles: number;
  unfilteredCount: number;
  probedCount: number;
  totalBytesLabel: string;
  totalDurationLabel: string;
  medianBytesLabel: string;
  reencodeBytesLabel: string;
  reencodeCount: number;
  reencodeSharePct: number;
  modernBytesLabel: string;
  modernCount: number;
  modernSharePct: number;
  avgBrMbps: number;
  peakBrMbps: number;
  codecBuckets: StatsBucketRow[];
  sizeBuckets: StatsBucketRow[];
  resBuckets: StatsBucketRow[];
  brBuckets: StatsBucketRow[];
  durBuckets: StatsBucketRow[];
  extBuckets: StatsBucketRow[];
  tenBitCount: number;
  hdrCount: number;
  highFpsCount: number;
  vfrCount: number;
  topAudio: Array<[string, number]>;
  topMode: "largest" | "bitrate";
  topItems: StatsTopItem[];
  onHoverChange: (hovering: boolean) => void;
  onClearFilters: () => void;
  onFilterNonModern: () => void;
  onBackToList: () => void;
  onChangeTopMode: (mode: "largest" | "bitrate") => void;
  onSelectCodec: (codecName: string) => void;
  onSelectJob: (jobId: string) => void;
}

export interface EncodeState {
  driveOffline: DriveOfflineBannerView | null;
  waitingBanner: WaitingBannerView | null;
  loadMore: EncodeLoadMoreView | null;
  rowsSurface: EncodeRowsSurfaceMount | null;
  rowsController: EncodeRowsControllerHandle | null;
  activeChips: ActiveFilterChip[];
  onEditChip: (col: string, anchor: HTMLElement) => void;
  onClearChip: (key: string) => void;
  onClearAllChips: () => void;
  filterDrawer: FilterDrawerView | null;
  colFilterPopover: ColFilterPopoverView | null;
  statsView: StatsGraphView | null;
  exploreStatsView: StatsGraphView | null;
  stripFailedCount: number;
  stripWarnCount: number;
}

export const encodeState: EncodeState = $state({
  driveOffline: null,
  waitingBanner: null,
  loadMore: null,
  rowsSurface: null,
  rowsController: null,
  activeChips: [],
  onEditChip: () => {},
  onClearChip: () => {},
  onClearAllChips: () => {},
  filterDrawer: null,
  colFilterPopover: null,
  statsView: null,
  exploreStatsView: null,
  stripFailedCount: 0,
  stripWarnCount: 0,
});
