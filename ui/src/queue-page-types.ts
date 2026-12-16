import type { QueueRowsView } from "./table-views";
export type QueuePageAction = { id: string; label: string; shortLabel?: string; title: string; className: string; disabled?: boolean; danger?: boolean };

export type QueuePageGroupSummary = {
  key: string;
  label: string;
  sourcePath: string;
  size: number;
  completedCount: number;
  selectableIds: string[];
  allChecked: boolean;
  someChecked: boolean;
  bestJobId: string | null;
  bestSummary: {
    ratioLabel: string;
    outputSize: string;
    recipeLabel: string;
    bitrateLabel?: string;
    bitrateDetail?: string;
    bitrateWarn?: boolean;
    warn: boolean;
  } | null;
  statusCounts: {
    done: number;
    active: number;
    queued: number;
    stopped: number;
    failed: number;
  };
};

export type QueuePageRow = {
  id: string;
  rank: number;
  visible: boolean;
  checked: boolean;
  selected: boolean;
  highlighted?: boolean;
  groupStart?: boolean;
  groupKey?: string;
  groupIndex?: number;
  groupLabel?: string;
  groupPath?: string;
  groupSize?: number;
  isBestInGroup?: boolean;
  groupSummary?: QueuePageGroupSummary;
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
  duplicateContentCount?: number;
  reusedFrom?: string | null;
  progress: { percent: number; summary: string } | null;
  compression: { label: string; detail: string; kind: 'done' | 'live' | 'known' | 'starting' | 'empty'; warn?: boolean };
  bitrateDiff: { label: string; detail: string; kind: 'done' | 'live' | 'known' | 'empty'; warn?: boolean };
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
    tolerantAdvice?: {
      safety: "likely_safe" | "caution" | "unlikely_to_help";
      headline: string;
      reason: string;
    } | null;
  } | null;
};

export type QueuePageVisibleCols = {
  rank: boolean;
  recipe: boolean;
  source: boolean;
  compression: boolean;
  bitrate: boolean;
  status: boolean;
};

export type QueuePageViewState = {
  queueId?: string;
  rowsView?: QueueRowsView;
  rows: QueuePageRow[];
  allChecked: boolean;
  someChecked: boolean;
  visibleCols: QueuePageVisibleCols;
};
