export type QueuePageAction = { id: string; label: string; title: string; className: string; disabled?: boolean };

export type QueuePageRow = {
  id: string;
  rank: number;
  visible: boolean;
  checked: boolean;
  selected: boolean;
  highlighted?: boolean;
  groupStart?: boolean;
  groupLabel?: string;
  groupPath?: string;
  groupSize?: number;
  busy: boolean;
  canMoveUp: boolean;
  canMoveDown: boolean;
  name: string;
  sourcePath: string;
  queueName: string;
  mediaSummary: string;
  target: string;
  destinationPath: string;
  destinationName: string;
  sourceSize: string;
  jobStatus: string;
  status: string;
  statusClass: string;
  sameSourceCount: number;
  sameSourcePresetCount: number;
  sameSourceFilterActive: boolean;
  progress: { percent: number; summary: string } | null;
  compression: { label: string; detail: string; kind: 'done' | 'live' | 'known' | 'starting' | 'empty'; warn?: boolean };
  actions: QueuePageAction[];
  overflowActions?: QueuePageAction[];
  error: {
    message: string;
    isFailed: boolean;
    recoverable: boolean;
    canRetryTolerant?: boolean;
    sameCount: number;
    diagnostics: string | null;
    command: string | null;
  } | null;
};

export type QueuePageVisibleCols = {
  rank: boolean;
  recipe: boolean;
  source: boolean;
  compression: boolean;
  status: boolean;
};

export type QueuePageViewState = {
  rows: QueuePageRow[];
  allChecked: boolean;
  someChecked: boolean;
  visibleCols: QueuePageVisibleCols;
};
