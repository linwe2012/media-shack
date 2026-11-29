export type EncodeQueueRow = {
  id: string;
  name: string;
  sourcePath: string;
  relativePath: string;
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
  actions: { id: string; label: string; title: string; className: string }[];
  overflowActions: { id: string; label: string; title: string; className: string }[];
  error: { message: string; recoverable: boolean; canMkv: boolean; sameCount: number } | null;
  details: { summary: string; tracks: { index: string; type: string; codec: string; language: string; specs: string }[] } | null;
};

export type EncodeQueueSurfaceState = {
  rows: EncodeQueueRow[];
  compact: boolean;
  sortColumn: string | null;
  sortDirection: 'asc' | 'desc';
  activeFilters: Record<string, boolean>;
  allChecked: boolean;
  someChecked: boolean;
};
