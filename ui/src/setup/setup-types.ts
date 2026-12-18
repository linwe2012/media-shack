import type { JobRecord, NamedPreset, Profile, QueueTab, VolumeSpaceInfo } from "../app-domain";

export type QueueSettingsPatch = Pick<QueueTab,
  "recipe" | "priority" | "recursive_import" | "destination_root" | "output_config"
  | "keep_awake" | "error_policy" | "min_savings_enabled" | "min_savings_pct" | "min_savings_mb"
  | "cleanup_policy" | "full_decode_verify"
>;

export type UpdateQueueSettings = (mutator: (patch: QueueSettingsPatch) => void) => Promise<void>;

export interface QueueSetupView {
  queue: QueueTab;
  profiles: Profile[];
  presets: NamedPreset[];
  waitingLabel: string | null;
  canApplyWaiting: boolean;
  waitForSettings: () => Promise<void>;
  completedCount: number;
  keptCompletedCount: number;
  stagedCount: number;
  parallelEncodeLimit: number;
  volume: VolumeSpaceInfo | null;
  selectedJobId: string | null;
  selectedJobName: string | null;
  update: UpdateQueueSettings;
  setParallelLimit: (limit: number) => Promise<void>;
  selectProfile: (id: string) => Promise<void>;
  manageProfiles: () => void;
  applyWaiting: () => Promise<void>;
  chooseDestination: () => Promise<void>;
  configureReserve: () => void;
  previewPaths: () => Promise<void>;
  reviewOriginals: () => Promise<void>;
  compareStaged: () => void;
  savePreset: () => void;
  choosePreset: (id: string) => void;
  deletePreset: (id: string) => Promise<void>;
}

export interface JobDetailsView {
  job: JobRecord;
  name: string;
  duration: number;
  codec: string;
  bitrateMbps: number;
  recoverable: boolean;
  outputBytes: number;
  ratio: string;
  isImage: boolean;
  isMock: boolean;
  origReplaced: boolean;
  mediaUrl: string;
  inQueueView: boolean;
  queueRecipeKey: string;
  openLiveDelta: () => void;
  getPoster: (retry?: boolean) => Promise<{ url: string; sizeBytes: number; cached: boolean }>;
  preparePreview: () => Promise<{ url: string; sizeBytes: number; cached: boolean }>;
  openExternal: () => void;
  reloadProbe: () => void;
  forward: () => void;
  resolve: () => void;
  reveal: () => void;
  canRevealOriginal: boolean;
  canRevealOutput: boolean;
  revealOriginal: () => void;
  revealOutput: () => void;
  canManageSource: boolean;
  renameSource: () => void;
  deleteSource: () => void;
  chooseOutput: () => Promise<void>;
  refreshSnapshot: () => Promise<void>;
  updatePendingJob: (patch: { recipe?: Record<string, any>; compat_overrides?: Record<string, any>; destination_path?: string }) => Promise<JobRecord>;
}
