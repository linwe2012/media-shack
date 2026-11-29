export type QueuePageRow = {
  id: string;
  rank: number;
  visible: boolean;
  checked: boolean;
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
  status: string;
  statusClass: string;
  progress: { percent: number; summary: string } | null;
  compression: { label: string; detail: string; kind: 'done' | 'live' | 'known' | 'starting' | 'empty' };
  actions: { id: string; label: string; title: string; className: string }[];
  error: { message: string; recoverable: boolean; sameCount: number } | null;
};

export type QueuePageViewState = {
  rows: QueuePageRow[];
  allChecked: boolean;
  someChecked: boolean;
};
