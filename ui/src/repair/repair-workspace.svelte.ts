export interface RepairItemCardView {
  id: string;
  fileName: string;
  selected: boolean;
  badgeClass: string;
  statusText: string;
  diagSummary: string;
  outputPath: string | null;
  outputBytesLabel: string;
  error: string | null;
  isDone: boolean;
  isBusy: boolean;
  progressStage: string | null;
  progressPct: number;
}

export interface RepairWorkspaceView {
  queueId: string;
  busy: boolean;
  stopping: boolean;
  stopAfterFile: (() => void) | null;
  runLabel: string;
  repairedCount: number;
  items: RepairItemCardView[];
  onForwardAllRepaired: () => void;
  onSelect: (id: string) => void;
  onDiagnose: (id: string) => void;
  onRunRepair: (id: string) => void;
  onShowOutput: (id: string) => void;
  onForwardItem: (id: string) => void;
  onRemove: (id: string) => void;
}

export const repairWorkspaceState: { view: RepairWorkspaceView | null } = $state({
  view: null,
});
