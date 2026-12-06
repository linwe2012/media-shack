export type MetricBarMode = 'size' | 'bitrate' | 'duration' | 'off';
export type EncodeViewMode = 'list' | 'gallery';

export type EncodeQueueRow = {
  id: string;
  name: string;
  sourcePath: string;
  relativePath: string;
  posterUrl?: string;
  metricPercent: number;
  metricLabel: string;
  shared: string;
  codec: string;
  modernCodec: boolean;
  iconKind: 'running' | 'done' | 'failed' | 'paused' | 'waiting';
  resolution: string;
  duration: string;
  size: string;
  bitrate: string;
  recipe: string;
  visible: boolean;
  checked: boolean;
  selectable: boolean;
  selected: boolean;
  expanded: boolean;
  progress: { percent: number; summary: string } | null;
  status: string;
  statusClass: string;
  selectionBadge: boolean;
  actions: { id: string; label: string; title: string; className: string; disabled?: boolean }[];
  overflowActions: { id: string; label: string; title: string; className: string; disabled?: boolean }[];
  error: {
    message: string;
    isFailed: boolean;
    recoverable: boolean;
    canMkv: boolean;
    canRemux?: boolean;
    canDeinterlace?: boolean;
    canConvertPixFmt?: boolean;
    canEncodeHdr?: boolean;
    canRetryTolerant?: boolean;
    sameCount: number;
    diagnostics: string | null;
    command: string | null;
  } | null;
  details: { summary: string; tracks: { index: string; type: string; codec: string; language: string; specs: string }[] } | null;
  placeholder?: boolean;
  slotIndex?: number;
};

export type TableColumnsConfig = {
  rowNum: boolean;
  preview: boolean;
  codec: boolean;
  res: boolean;
  duration: boolean;
  size: boolean;
  bitrate: boolean;
  status: boolean;
};

export type EncodeQueueSurfaceState = {
  rows: EncodeQueueRow[];
  compact: boolean;
  viewMode: EncodeViewMode;
  showPreviewCol: boolean;
  visibleCols?: TableColumnsConfig;
  metricBarMode: MetricBarMode;
  sortColumn: string | null;
  sortDirection: 'asc' | 'desc';
  activeFilters: Record<string, boolean>;
  allChecked: boolean;
  someChecked: boolean;
  virtualTotalPx?: number;
  virtualTopPx?: number;
  virtualBottomPx?: number;
  virtualOffsetPx?: number;
  galleryCols?: number;
};
