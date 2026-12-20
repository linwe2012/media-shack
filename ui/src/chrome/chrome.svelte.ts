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
  fading: boolean;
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
  backupScopeKey?: string | null;
  lockedPermanentDelete?: boolean;
  dontAskAgain: boolean;
  scope: "session" | "forever" | "share";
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
  isListed: boolean;
  isEditable: boolean;
  canRequeue: boolean;
  requeueBlockedReason: string | null;
  confirmDupRequeue: boolean;
  originalDestinationPath: string;
  recipe: EncodeRecipe;
  compatOverrides: CompatOverrides;
  destinationPath: string;
  presets: NamedPreset[];
  onUpdateRecipe: (mutate: (r: EncodeRecipe) => void) => void;
  onUpdateCompat: (mutate: (ov: CompatOverrides) => void) => void;
  onChoosePreset: (presetId: string) => void;
  onSavePreset?: (name: string, overwriteId: string | null) => Promise<void>;
  onDeletePreset?: (presetId: string) => Promise<void>;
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
  submitting: boolean;
  stopping: boolean;
  canStop: boolean;
  usingOutput: boolean;
  onToggleOriginals: (() => void) | null;
  onStop: () => void;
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

export type CopyDisposition = "keep" | "replace" | "delete";
export interface CopyChoice { path: string; disposition: CopyDisposition }
export interface CopyReview {
  token: string;
  rows: { path: string; replace_blocked: string | null; delete_blocked: string | null; replacement_path?: string | null }[];
}
export interface CopyActionResult extends CopyChoice {
  error: string | null;
  backup_path: string | null;
  replacement_path?: string | null;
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
  copyReview?: CopyReview | null;
  copyReviewError?: string;
  onApplyCopies?: (review: CopyReview, choices: CopyChoice[]) => Promise<CopyActionResult[]>;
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
  deleteCount: number | null;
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
  addToQueueDisabled: boolean;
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
  canStartStoppedQueue: boolean;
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
  onReorderTabs: ((orderedQueueIds: string[]) => void) | null;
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
  probeTasks: FooterTaskItem[];
  runningEncodes: RunningEncodeItem[];
  replacingOriginalJobIds: string[];
  replacingOriginalSourcePaths: string[];
  queueLaunch: string | null;
  fileVerifications: Record<string, {
    label: string;
    progress: import("../controllers/output-removal").OutputRemovalProgress;
  }>;
  footerTasks: FooterTaskItem[];
  posterWarming: boolean;
  bgLastRunAt: Record<string, number>;
  importScan: { queueName: string; label: string; file: string; percent: number | null; stopping: boolean; cancel: () => void } | null;
  actionRead: { label: string; writing?: boolean; stopping?: boolean; done: number; total: number; cancel: () => void } | null;
  actions: ActionBarView;
  emptyWorkspace: EmptyWorkspaceView | null;
  workspaceLoad: { queueName: string; error: string | null; retry: () => void } | null;
  messageCenterOpen: boolean;
  replaceIssue: { message: string; retry: () => void } | null;
  workspaceRefreshIssue: { message: string; retry: () => void } | null;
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
    deleteCount: null,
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
    addToQueueDisabled: true,
  };
}

export const chromeState: ChromeState = $state({
  tabs: [],
  onReorderTabs: null,
  settings: null,
  actions: defaultActions(),
  emptyWorkspace: null,
  workspaceLoad: null,
  lineage: null,
  encodeStrip: null,
  probeProgress: null,
  probeTasks: [],
  runningEncodes: [],
  replacingOriginalJobIds: [],
  replacingOriginalSourcePaths: [],
  queueLaunch: null,
  fileVerifications: {},
  footerTasks: [],
  posterWarming: false,
  bgLastRunAt: {},
  importScan: null,
  actionRead: null,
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
  messageCenterOpen: false,
  replaceIssue: null,
  workspaceRefreshIssue: null,
  toasts: [],
  messages: [],
  modal: null,
  modalExpanded: false,
});

let nextMessageId = 1;
type ToastInteraction = "hover" | "focus";
type ToastTimer = {
  timeout: ReturnType<typeof setTimeout> | null;
  interaction: Set<ToastInteraction>;
  epoch: number;
  duration: number;
};
const toastTimers = new Map<number, ToastTimer>();

function cancelToastClock(timer: ToastTimer) {
  if (timer.timeout !== null) clearTimeout(timer.timeout);
  timer.timeout = null;
  timer.epoch++;
}

function armToastClock(id: number, timer: ToastTimer) {
  if (timer.interaction.size !== 0 || timer.timeout !== null) return;
  const epoch = ++timer.epoch;
  const isCurrent = () => toastTimers.get(id) === timer && timer.epoch === epoch;
  timer.timeout = setTimeout(() => {
    if (!isCurrent()) return;
    const toast = chromeState.toasts.find((entry) => entry.id === id);
    if (!toast || globalThis.matchMedia?.('(prefers-reduced-motion: reduce)').matches) {
      dismissToast(id);
      return;
    }
    toast.fading = true;
    timer.timeout = setTimeout(() => { if (isCurrent()) dismissToast(id); }, 180);
  }, timer.duration);
}

export function setToastInteraction(id: number, interaction: ToastInteraction, active: boolean) {
  const timer = toastTimers.get(id);
  if (!timer) return;
  if (active) {
    timer.interaction.add(interaction);
    cancelToastClock(timer);
    const toast = chromeState.toasts.find((entry) => entry.id === id);
    if (toast) toast.fading = false;
  } else {
    timer.interaction.delete(interaction);
    armToastClock(id, timer);
  }
}

export function dismissToast(id: number) {
  const timer = toastTimers.get(id);
  if (timer) cancelToastClock(timer);
  toastTimers.delete(id);
  chromeState.toasts = chromeState.toasts.filter((toast) => toast.id !== id);
}

export function setMessageCenterOpen(open: boolean) {
  chromeState.messageCenterOpen = open;
  if (open) {
    for (const toast of chromeState.toasts) {
      if (!toast.action) dismissToast(toast.id);
    }
  }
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

function recordMessage(message: string, tone: string): number {
  const id = nextMessageId++;
  const timestamp = new Date().toLocaleTimeString([], {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
  chromeState.messages = [{ id, message, tone, timestamp, read: chromeState.messageCenterOpen }, ...chromeState.messages].slice(0, 200);
  return id;
}

// Only unresolved workspace refresh uses the inline global notice. Retry
// uses the same refresh and a successful accepted snapshot clears the issue.
export function reportWorkspaceRefreshIssue(error: unknown, retry: () => void) {
  const message = String(error);
  if (chromeState.workspaceRefreshIssue?.message === message) return;
  recordMessage("Could not refresh the workspace. " + message, "err");
  chromeState.workspaceRefreshIssue = { message, retry };
}

export function showToast(message: string, tone = "info", action: ToastAction | null = null) {
  const id = recordMessage(message, tone);
  if (chromeState.messageCenterOpen && !action) return;
  // Explicit Retry is not a countdown. Ordinary outcomes, including completed
  // failures/partial results, have a short overlay and one history entry.
  chromeState.toasts.push({ id, message, tone, action, fading: false });
  if (!action) {
    const warning = ["warn", "err", "error", "danger"].includes(tone);
    const timer: ToastTimer = { timeout: null, interaction: new Set(), epoch: 0, duration: warning ? 8000 : 4000 };
    toastTimers.set(id, timer);
    armToastClock(id, timer);
    // Do not obscure the workspace when many results finish together. Keep
    // pending actions and any notification someone is reading or operating.
    const idle = chromeState.toasts.filter((entry) => toastTimers.get(entry.id)?.interaction.size === 0);
    for (const older of idle.slice(0, -3)) dismissToast(older.id);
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
