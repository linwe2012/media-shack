import type { OrganizeSizeScale } from "./size-scale";
export type OrganizeSideTabId =
  | "largest"
  | "duplicates"
  | "watermarks"
  | "faces"
  | "folder"
  | "library"
  | "catalog_dups"
  | "batch"
  | "catalog_people"
  | "integrity"
  | "tasks";

export interface OrganizeSideItem {
  id: OrganizeSideTabId;
  label: string;
  statusText: string | null;
  statusCls: string;
}

export interface OrganizeSideRailView {
  collapsed: boolean;
  activeTab: OrganizeSideTabId;
  tabItems: OrganizeSideItem[];
  toolItems: OrganizeSideItem[];
  onToggleCollapse: () => void;
  onSelectTab: (tab: OrganizeSideTabId) => void;
}

export interface OrganizePagerView {
  tabKey: string;
  startLabel: string;
  endLabel: string;
  totalLabel: string;
  unit: string;
  curPage: number;
  totalPages: number;
  onGoPage: (page: number) => void;
}

export interface OrganizeSentinelView {
  loadedLabel: string;
  totalLabel: string;
  unit: string;
  bgMetaText: string;
  loading: boolean;
  nextStep: number;
  onLoadMore: () => Promise<void> | void;
}

export interface OrganizeLargestRow {
  kind: "item";
  id: string;
  rank: number;
  name: string;
  sourcePath: string;
  sizeLabel: string;
  inputBytes: number;
  pct: number;
  share: string | null;
  formatBadge: string;
  subLine: string;
  protected: boolean;
  selected: boolean;
  checked: boolean;
  tags: string[];
}

export interface OrganizeLargestPlaceholderRow {
  kind: "placeholder";
  rank: number;
}

export type OrganizeLargestEntry = OrganizeLargestRow | OrganizeLargestPlaceholderRow;

export interface OrganizeLargestView {
  sizeScale: OrganizeSizeScale;
  onScale: (mode: OrganizeSizeScale) => void;
  selectedCount: number;
  selectedBytesLabel: string;
  pager: OrganizePagerView | null;
  virtual: boolean;
  vTopPx: number;
  vBottomPx: number;
  rows: OrganizeLargestEntry[];
  sentinel: OrganizeSentinelView | null;
  onForwardSelected: () => void;
  onTrashSelected: () => void;
  onToggleCheck: (jobId: string, checked: boolean, shiftKey: boolean, orderedIds: string[]) => void;
  onSelectCard: (jobId: string, shiftKey: boolean, orderedIds: string[]) => void;
  onUntag: (jobId: string, tag: string) => Promise<void> | void;
  onAddTag: (jobId: string) => void;
}

export interface OrganizeDedupeProgress {
  title: string;
  pct: number;
  currentFile: string;
}

export interface OrganizeDedupeMember {
  jobId: string;
  name: string;
  relPath: string;
  sizeLabel: string;
  inputBytes: number;
  resolution: string;
  bitrateMbps: number;
  trashed: boolean;
  protected: boolean;
  checked: boolean;
  roleLabel: string;
  roleCls: string;
}

export interface OrganizeDedupeGroupView {
  id: string;
  matchType: string;
  isExact: boolean;
  countLabel: string;
  items: OrganizeDedupeMember[];
}

export interface OrganizeDuplicatesView {
  cacheEntryCount: number;
  cacheSummaryLabel: string;
  totalGroupsCount: number;
  totalTabCount: number;
  recommendedCount: number;
  selectedCount: number;
  selectedBytesLabel: string;
  scanning: boolean;
  scanPct: number;
  pager: OrganizePagerView | null;
  groups: OrganizeDedupeGroupView[];
  sentinel: OrganizeSentinelView | null;
  onClearCache: () => Promise<void> | void;
  onScan: () => void;
  onSelectRecommended: () => Promise<void> | void;
  onTrashSelected: () => void;
  onToggleCheck: (jobId: string, checked: boolean, shiftKey: boolean, orderedIds: string[]) => void;
}

export interface OrganizeTagExtractFeedItem {
  file: string;
  tags: string[];
}

export interface OrganizeTagExtractProgress {
  pct: number;
  metaText: string;
  currentFile: string;
  feed: OrganizeTagExtractFeedItem[];
}

export interface OrganizeTagSuggestionItem {
  assetId: string;
  jobId: string | null;
  tagName: string;
  scorePct: number;
  filename: string;
  reason: string;
}

export interface OrganizeWatermarkHitItem {
  jobId: string | null;
  displayText: string;
  confidencePct: number;
  classification: string;
  path: string;
  timestampLabel: string;
  suggestedTag: string;
}

export interface OrganizeWatermarkFileRow {
  id: string;
  name: string;
  inputBytes: number;
  selected: boolean;
  checked: boolean;
  tags: string[];
}

export interface OrganizeWatermarksView {
  ocrEngineLabel: string | null;
  ocrAiActive: boolean;
  visionEngineLabel: string | null;
  visionAiActive: boolean;
  showOcrDownload: boolean;
  ocrDownloading: boolean;
  totalTabCount: number;
  scanning: boolean;
  tagSuggesting: boolean;
  tagStopping: boolean;
  tagProgress: string;
  tagSkipped: string[];
  onStopSuggestions: () => Promise<void>;
  tagSuggestions: OrganizeTagSuggestionItem[];
  hits: OrganizeWatermarkHitItem[];
  pager: OrganizePagerView | null;
  files: OrganizeWatermarkFileRow[];
  sentinel: OrganizeSentinelView | null;
  onOcrDownload: () => void;
  onSuggestTags: () => void;
  onOcrScan: () => void;
  onAcceptSuggestion: (jobId: string, assetId: string, tagName: string) => Promise<void> | void;
  onDismissSuggestion: (assetId: string, tagName: string) => Promise<void> | void;
  onApplyWatermarkTag: (jobId: string, tag: string) => Promise<void> | void;
  onBatchTag: (tag: string) => Promise<void> | void;
  onToggleCheck: (jobId: string, checked: boolean, shiftKey: boolean, orderedIds: string[]) => void;
  onSelectCard: (jobId: string) => void;
  onUntag: (jobId: string, tag: string) => Promise<void> | void;
  onAddTag: (jobId: string) => void;
}

export interface OrganizeFaceClusterView {
  groupId: string;
  label: string;
  cropPath: string;
  observationCount: number;
  matchedCount: number;
  sampleJobs: Array<{ id: string; name: string }>;
}

export interface OrganizeFacesView {
  facesEnabled: boolean;
  scanning: boolean;
  hasJobs: boolean;
  clusters: OrganizeFaceClusterView[];
  loadCropUrl: (cropPath: string) => Promise<string>;
  onScan: () => void;
  onLabelFace: (groupId: string, label: string) => Promise<void> | void;
  onPreviewJob: (jobId: string) => void;
}

export interface OrganizeMovePreviewItem {
  filename: string;
  crossVolume: boolean;
  newPath: string;
  sizeLabel: string;
  copiedOriginalRetained: boolean;
  valid: boolean;
  error: string | null;
}

export interface OrganizeFolderView {
  availTags: string[];
  selectedTag: string;
  targetDir: string;
  preserveSubfolders: boolean;
  collisionPolicy: "keep_existing" | "number" | "skip";
  copyOnly: boolean;
  running: boolean;
  preview: {
    tag: string;
    planId: string | null;
    validCount: number;
    items: OrganizeMovePreviewItem[];
  } | null;
  onPickTag: (tag: string) => void;
  onTagInput: (val: string) => void;
  onDestInput: (val: string) => void;
  onBrowse: () => Promise<void> | void;
  onToggleSubfolders: (checked: boolean) => void;
  onCollisionChange: (policy: "keep_existing" | "number" | "skip") => void;
  onToggleCopy: (checked: boolean) => void;
  onPreview: () => void;
  onExecute: () => void;
}

export interface OrganizeEmptyView {
  queueName: string;
  onAddFolder: () => void;
  onAddFiles: () => void;
}

class OrganizeState {
  sideRail = $state<OrganizeSideRailView | null>(null);
  tabPaneHidden = $state(false);
  empty = $state<OrganizeEmptyView | null>(null);
  activeSubtab = $state<"largest" | "duplicates" | "watermarks" | "faces" | "folder" | null>(null);
  largest = $state<OrganizeLargestView | null>(null);
  duplicates = $state<OrganizeDuplicatesView | null>(null);
  watermarks = $state<OrganizeWatermarksView | null>(null);
  faces = $state<OrganizeFacesView | null>(null);
  folder = $state<OrganizeFolderView | null>(null);
  dedupeProgress = $state<OrganizeDedupeProgress | null>(null);
  tagExtractProgress = $state<OrganizeTagExtractProgress | null>(null);
  bgMetaText = $state<string | null>(null);
}

export const organizeState = new OrganizeState();
