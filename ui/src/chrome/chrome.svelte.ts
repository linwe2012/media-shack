import type { ExploreView, ForwardReadyView } from "../explore/explore-types";
import type { JobDetailsView, QueueSetupView } from "../setup/setup-types";
import type { CompatOverrides, EncodeRecipe, JobProgressEvent, NamedPreset, Profile } from "../app-domain";
import type { SamplePreviewState } from "../preview/preview-types";
import type { ImportProgress, TrashPreviewPlan } from "../file-commands";
import type { WorkspaceMode } from "./modes";

export interface ResourceTabView {
  id: string;
  name: string;
  iconPath: string;
  modeLabel: string;
  active: boolean;
  hideDivider: boolean;
  highlightIcon: boolean;
  busy: boolean;
  count: number;
  progress: number | null;
  select: () => void;
  openQueue?: () => void;
  rename: () => void;
  close?: () => void;
}

export interface SettingsTabView {
  active: boolean;
  select: () => void;
  close: () => void;
}

interface FooterView {
  toolsTone: "ok" | "err" | null;
  toolsLabel: string;
  powerTone: "idle" | "active" | "awake";
  powerStatus: string;
  workspaceSummary: string;
  keepAwake: boolean;
  schedulerStatus: string;
  bgLoadingText: string;
  cpuUsagePct: number | null;
}

export interface ToastAction {
  label: string;
  onClick: () => unknown;
}

interface Toast {
  id: number;
  message: string;
  tone: string;
  action: ToastAction | null;
}

export interface MessageEntry {
  id: number;
  message: string;
  tone: string;
  timestamp: string;
  read: boolean;
}

export interface ModalButton {
  label: string;
  cls?: string;
  disabled?: boolean;
  autofocus?: boolean;
  getLabel?: () => string;
  getCls?: () => string;
  getDisabled?: () => boolean;
  onClick: (event: MouseEvent) => unknown;
}

export interface ModalMessageSegment {
  text: string;
  bold?: boolean;
}

export interface ModalMessageParagraph {
  segments: ModalMessageSegment[];
  muted?: boolean;
  compact?: boolean;
}

export interface ReplaceLargerModalState {
  isLarger: boolean;
  hasSizes: boolean;
  srcName: string;
  destName: string;
  inputBytesLabel: string;
  outputBytesLabel: string;
  pctLarger: number;
  diffBytesLabel: string;
  savedPct: number;
  savedBytesLabel: string;
  permanentDelete: boolean;
  trashSupported: boolean;
  trashNote: string | null;
  dontAskAgain: boolean;
  scope: "session" | "forever";
  keepBackup?: boolean;
  reviewToken?: string | null;
  reviewReason?: string | null;
}

export interface RetryPresetModalState {
  fileName: string;
  presets: Array<{ id: string; kind: string; name: string; summary: string }>;
  onPick: (kind: string, id: string) => Promise<void> | void;
}

export interface JobRecipeModalState {
  fileName: string;
  statusLabel: string;
  isEditable: boolean;
  canRequeue: boolean;
  requeueBlockedReason: string | null;
  originalDestinationPath: string;
  recipe: EncodeRecipe;
  compatOverrides: CompatOverrides;
  destinationPath: string;
  presets: NamedPreset[];
  onUpdateRecipe: (mutate: (r: EncodeRecipe) => void) => void;
  onUpdateCompat: (mutate: (ov: CompatOverrides) => void) => void;
  onChoosePreset: (presetId: string) => void;
}

export interface SavePresetModalState {
  name: string;
  currentRecipeSummary: string;
  existingPresets: Array<{ id: string; name: string; summary: string }>;
  submit: () => Promise<void>;
}

export interface ToolsModalState {
  caps: {
    ffmpegPath: string;
    ffmpegVersion: string;
    ffprobePath: string;
    ffprobeVersion: string;
    codecsLabel: string;
  } | null;
  statusError: string;
  repairHint: string;
  toolsError: string | null;
  downloadingLabel: string | null;
  downloadError: string | null;
}

export interface ForwardModalState {
  count: number;
  label: string;
  sourceTabName: string;
  totalBytesLabel: string;
  items: Array<{ name: string; bytesLabel: string }>;
  otherTabs: Array<{ id: string; name: string; modeLabel: string; iconPath: string; count: number }>;
  selectedTargetId: string;
  selectedNewMode: WorkspaceMode;
  newTabName: string;
  defaultNameForMode: (mode: WorkspaceMode) => string;
  onSubmit: () => Promise<void> | void;
}

export interface ReviewOriginalsRowView {
  jobId: string;
  sourcePath: string;
  sizesLabel: string;
  savingsKind: "larger" | "pass" | "under";
  savingsText: string;
  statusPrefix: string;
  statusWarn: string | null;
  selected: boolean;
  canSelect: boolean;
}

export interface ReviewOriginalsModalState {
  isRunning: boolean;
  selectableCount: number;
  selectedCount: number;
  winnerCount: number;
  underCount: number;
  ruleMinPct: number;
  ruleMinMb: number;
  progress: { title: string; pct: number; detail: string } | null;
  rows: ReviewOriginalsRowView[];
  onSelectAll: () => void;
  onClearAll: () => void;
  onRulePctChange: (val: number) => void;
  onRuleMbChange: (val: number) => void;
  onApplyPreset: (pct: number, mb: number) => void;
  onSelectWinners: () => void;
  onSelectUnder: () => void;
  onToggleRow: (jobId: string, checked: boolean) => void;
}

export interface PreflightModalState {
  blockingErrors: string[];
  warnings: string[];
  previews: Array<{
    sourcePath: string;
    destinationPath: string;
    fsLabel: string;
    error: string | null;
    targetExists: boolean;
    isReplace: boolean;
  }>;
  onReloadFfprobe: () => void;
}

export interface StagedCompareModalState {
  sourceName: string;
  encodedBytesLabel: string;
  duration: number;
  initialSeek: number;
  loadPair: (
    seek: number,
    fullRes: boolean,
    includeDelta: boolean,
    gain: number
  ) => Promise<import("../preview/preview-types").FrameComparison>;
}

export interface ResolveStagedModalState {
  errorMessage: string;
  sourcePath: string;
  sourceExists: boolean;
  destinationPath: string;
  targetExists: boolean;
  stagedPath: string | null;
  stagedExists: boolean;
  stagedBytesLabel: string;
  capTxt: string;
  isConfirmSideBySide: boolean;
  videoReview: boolean;
  onCompare: () => void;
  onOpenStaged: () => void;
  onOpenDest: () => void;
  onOpenSrc: () => void;
  onAction: (action: string, keepBackup: boolean, pickSavePath: boolean) => Promise<void>;
}

export interface BatchResolveModalState {
  jobCount: number;
  summarySizesLabel: string;
  withStagedCount: number;
  issueSummary: string | null;
  singleIssue: boolean;
  initialTemplate: string;
  initialRegexFind: string;
  initialRegexReplace: string;
  running: boolean;
  progress: { title: string; pct: number; detail: string } | null;
  onPickDir: () => Promise<string | null>;
  onRunBatch: (params: {
    action: string;
    targetDir: string | null;
    pathTemplate: string | null;
    regexFind: string | null;
    regexReplace: string | null;
    keepOriginalBackup: boolean;
  }) => Promise<void>;
}

export type ModalBody =
  | { kind: "trashPlan"; plan: TrashPreviewPlan }
  | { kind: "scan"; queueName: string; progress: ImportProgress | null }
  | { kind: "prompt"; label: string; value: string; submit: () => Promise<void> }
  | { kind: "savePreset"; state: SavePresetModalState }
  | { kind: "profiles"; profiles: Profile[]; save: (profile: Profile) => Promise<void>; remove: (profile: Profile) => Promise<void> }
  | { kind: "sample"; jobId: string; sourcePath: string; duration: number; initialSample: SamplePreviewState | null }
  | { kind: "live"; jobId: string; duration: number; progress: JobProgressEvent | null; jobStatus?: string }
  | { kind: "message"; paragraphs: ModalMessageParagraph[] }
  | { kind: "replaceLarger"; state: ReplaceLargerModalState }
  | { kind: "retryPreset"; state: RetryPresetModalState }
  | { kind: "jobRecipe"; state: JobRecipeModalState }
  | { kind: "tools"; state: ToolsModalState }
  | { kind: "forward"; state: ForwardModalState }
  | { kind: "reviewOriginals"; state: ReviewOriginalsModalState }
  | { kind: "preflight"; state: PreflightModalState }
  | { kind: "stagedCompare"; state: StagedCompareModalState }
  | { kind: "resolveStaged"; state: ResolveStagedModalState }
  | { kind: "batchResolve"; state: BatchResolveModalState };

export interface ModalView {
  removalProgress?: import("../controllers/output-removal").OutputRemovalProgress;
  sessionId?: number;
  title: string;
  body: ModalBody;
  buttons: readonly ModalButton[];
  wide: boolean;
  close: () => void;
}

export interface ActionBarView {
  mode: WorkspaceMode | null;
  selectMode: (mode: WorkspaceMode) => void;
  forwardDisabled: boolean;
  forwardCount: number;
  reviewCount: number;
  reviewActive: boolean;
  toggleReview: () => void;
  statsLabel: string;
  queueLabel: string;
  statsActive: boolean;
  queueActive: boolean;
  pauseLabel: string;
  startLabel: string;
  startHidden: boolean;
  startDisabled: boolean;
}

interface EmptyWorkspaceView {
  queueName: string;
}

export interface LineageSourceItem {
  path: string;
  label: string;
  kind: "folder" | "file";
  count: number;
  bytes: number;
  bytesLabel: string;
  rescanning: boolean;
  rescanPercent: number | null;
  rescanStage: string | null;
  rescanDetail: string | null;
  rescan: () => void;
  cancelRescan: () => void;
  removing: boolean;
  remove: () => void;
}

export interface LineageView {
  queueId: string;
  forwardedFrom: string | null;
  source: string;
  firstPath: string;
  totalBytesLabel: string;
  summary: string;
  rescanning: boolean;
  rescanPercent: number | null;
  rescanStage: string | null;
  rescanDetail: string | null;
  rescan: () => void;
  cancelRescan: () => void;
  addFolder: () => void;
  addFiles: () => void;
  sources: LineageSourceItem[];
  expanded: boolean;
  toggleExpanded: () => void;
}

export interface EncodeStripView {
  videosCount: number;
  queueCount: number;
  doneCount: number;
  activeCount: number;
  subView: "list" | "queue" | "stats";
  isRunning: boolean;
  pauseScheduled: boolean;
  hasPausedWaiting: boolean;
  curPct: number;
  curTitle: string;
  curStat: string;
  curTone: string;
  totPct: number;
  totOkPct: number;
  totActivePct: number;
  totErrPct: number;
  totWarnPct: number;
  totStat: string;
  savedLabel: string;
  reviewCount: number;
  selectVideos: () => void;
  selectQueue: () => void;
  pauseAfter: () => void;
  stopAll: () => void;
  resumeQueue: () => void;
  openReview: () => void;
}

interface ProbeProgressView {
  label: string;
  file: string;
  percent: number;
}

export interface FooterTaskItem {
  id: string;
  label: string;
  detail?: string;
  percent: number | null;
  tone?: "accent" | "neutral";
}

export interface RunningEncodeItem {
  jobId: string;
  queueId: string;
  queueName: string;
  fileName: string;
  percent: number | null;
  speedLabel: string;
  etaLabel: string;
  status: string;
  select: () => void;
}

export interface PreflightBannerState {
  queueId: string;
  tone: "pending" | "ok" | "warn" | "err";
  badgeText: string;
  sampleText: string;
  sampleTitle?: string;
}

interface ChromeState {
  tabs: ResourceTabView[];
  settings: SettingsTabView | null;
  footer: FooterView;
  queueSetup: QueueSetupView | null;
  jobDetails: JobDetailsView | null;
  preflight: PreflightBannerState | null;
  explore: ExploreView | null;
  forwardReady: ForwardReadyView | null;
  lineage: LineageView | null;
  encodeStrip: EncodeStripView | null;
  probeProgress: ProbeProgressView | null;
  runningEncodes: RunningEncodeItem[];
  replacingOriginalJobIds: string[];
  replacingOriginalSourcePaths: string[];
  queueLaunch: string | null;
  fileVerifications: Record<string, {
    label: string;
    progress: import("../controllers/output-removal").OutputRemovalProgress;
  }>;
  footerTasks: FooterTaskItem[];
  posterWarm: { queue_id: string; done: number; total: number; current_file: string; active: boolean; job_files: [string, string][]; completed_job_id?: string | null; error_job_id?: string | null; error_message?: string | null; error_jobs?: [string, string][]; done_job_ids?: string[] } | null;
  bgLastRunAt: Record<string, number>;
  previewTask: { active: boolean; job_id: string; file_name: string } | null;
  importScan: { queueName: string; label: string; file: string; percent: number; cancel: () => void } | null;
  actions: ActionBarView;
  emptyWorkspace: EmptyWorkspaceView | null;
  workspaceLoad: { queueName: string; error: string | null; retry: () => void } | null;
  toasts: Toast[];
  messages: MessageEntry[];
  modal: ModalView | null;
  modalExpanded: boolean;
}

export function defaultActions(): ActionBarView {
  return {
    mode: null,
    selectMode: () => {},
    forwardDisabled: true,
    forwardCount: 0,
    reviewCount: 0,
    reviewActive: false,
    toggleReview: () => {},
    statsLabel: "",
    queueLabel: "",
    statsActive: false,
    queueActive: false,
    pauseLabel: "",
    startLabel: "Start",
    startHidden: false,
    startDisabled: true,
  };
}

export const chromeState: ChromeState = $state({
  tabs: [],
  settings: null,
  actions: defaultActions(),
  emptyWorkspace: null,
  workspaceLoad: null,
  lineage: null,
  encodeStrip: null,
  probeProgress: null,
  runningEncodes: [],
  replacingOriginalJobIds: [],
  replacingOriginalSourcePaths: [],
  queueLaunch: null,
  fileVerifications: {},
  footerTasks: [],
  posterWarm: null,
  bgLastRunAt: {},
  previewTask: null,
  importScan: null,
  queueSetup: null,
  jobDetails: null,
  preflight: null,
  explore: null,
  forwardReady: null,
  footer: {
    toolsTone: null,
    toolsLabel: "Checking FFmpeg…",
    powerTone: "idle",
    powerStatus: "Idle",
    workspaceSummary: "",
    keepAwake: false,
    schedulerStatus: "",
    bgLoadingText: "",
    cpuUsagePct: null,
  },
  toasts: [],
  messages: [],
  modal: null,
  modalExpanded: false,
});

let nextToastId = 0;
let nextMessageId = 1;

export function dismissToast(id: number) {
  chromeState.toasts = chromeState.toasts.filter((toast) => toast.id !== id);
}

export function markAllMessagesRead() {
  chromeState.messages = chromeState.messages.map((m) => (m.read ? m : { ...m, read: true }));
}

export function dismissMessage(id: number) {
  chromeState.messages = chromeState.messages.filter((m) => m.id !== id);
}

export function clearMessages() {
  chromeState.messages = [];
}

export function showToast(message: string, tone = "info", action: ToastAction | null = null) {
  const id = nextToastId++;
  chromeState.toasts.push({ id, message, tone, action });
  const timestamp = new Date().toLocaleTimeString([], {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
  chromeState.messages = [
    { id: nextMessageId++, message, tone, timestamp, read: false },
    ...chromeState.messages,
  ].slice(0, 200);
  const isSticky = tone === "warn" || tone === "err" || tone === "error" || tone === "danger";
  if (!isSticky) {
    setTimeout(() => dismissToast(id), action ? 6500 : 5000);
  }
}

// Private test windows never register the native dialog plugin. Even a
// canceled picker can reveal real Recents and directory contents.
export function desktopFileDialog(): Window["__TAURI__"]["dialog"] {
  if (!window.__MEDIA_SHACK_UI_TEST__) return window.__TAURI__.dialog;
  const blocked = async () => {
    showToast("UI Test uses only synthetic clips. Open a normal window to use external files.", "warn");
    return null;
  };
  return { open: blocked, save: blocked };
}
