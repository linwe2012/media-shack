import type {
  LibraryCollection,
  LibraryItem,
  LibraryRoot,
  LibraryTagSummary,
  LibraryVolume,
} from '../library-view.svelte';
import type { TagSuggestionRecord } from '../settings-view.svelte';

export type CatalogEntry = LibraryItem & {
  asset_id: string;
  file_key: string;
  tags: Array<LibraryItem['tags'][number]>;
};

export interface AssetDetail {
  entry: CatalogEntry;
  relationships: Array<{ relationship_type: string }>;
  ocr_snippets: string[];
}

export interface FileOperationPreviewItem {
  old_path: string;
  new_path: string;
  op_kind: string;
  validation_error: string | null;
  cross_volume: boolean;
}

export interface FileOperationPreview {
  plan_id: string | null;
  items: FileOperationPreviewItem[];
  valid_count: number;
  error_count: number;
  collision_count: number;
}

export const historyPageSize = 50;

export interface OrganizationHistory {
  id: string;
  created_at: number;
  summary: string;
  entry_count: number;
  pending_count: number;
  state: string;
}

export interface PlatformContextMenuItem {
  label: string;
  quickReveal?: boolean;
  onSelect: () => void;
}

export type BatchOrgMode = 'rename' | 'move' | 'llm' | 'history';

export interface LibrarySidebarState {
  volumes: LibraryVolume[];
  roots: LibraryRoot[];
  collections: LibraryCollection[];
  tags: LibraryTagSummary[];
  activeRootId: string | null;
  activeCollectionId: string | null;
  includeTags: string[];
  onSelectAll: () => void;
  onSelectRoot: (rootId: string) => void;
  onRescanRoot: (rootId: string) => void;
  onRemoveRoot: (root: LibraryRoot) => void;
  onSelectCollection: (collection: LibraryCollection) => void;
  onDeleteCollection: (collectionId: string) => void;
  onToggleTag: (tagName: string) => void;
  onManageTags: () => void;
}

export interface LibraryInspectorState {
  detail: AssetDetail | null;
  thumbUrl: string | null;
  suggestions: TagSuggestionRecord[];
  allTagNames: string[];
  error: string | null;
  onReveal: (path: string) => void;
  onPlay: (path: string) => void;
  onVerify: (fileKey: string) => void;
  onRepair: (path: string) => void;
  onSaveMeta: (assetId: string, fields: { title: string | null; creator: string | null; recordedAt: string | null }) => void;
  onAddTag: (assetId: string, fileKey: string, rawTags: string) => void;
  onRemoveTag: (assetId: string, fileKey: string, tagId: string) => void;
  onAcceptSuggestion: (assetId: string, fileKey: string, tagName: string) => void;
  onDismissSuggestion: (assetId: string, fileKey: string, tagName: string) => void;
  onSyncOs: (fileKey: string, policy: string) => void;
  onPullOs: (fileKey: string, policy: string) => void;
  onWriteEmbedded: (entry: CatalogEntry) => void;
  onExportSidecars: (fileKey: string) => void;
  onImportSidecar: (fileKey: string, policy: string) => void;
}

export interface LibraryContextMenuState {
  point: import("../components/queue-row-menu").ContextMenuPoint | null;
  items: PlatformContextMenuItem[];
}

export interface BatchOrganizeState {
  mode: BatchOrgMode;
  // Rename fields
  renameTemplate: string;
  renamePrefix: string;
  renameSuffix: string;
  renameRemove: string;
  renameFind: string;
  renameReplace: string;
  renameUseRegex: boolean;
  renameStartIndex: number;
  renameIndexPad: number;
  renameCaseMode: string;
  renameNormalizeUnicode: boolean;
  // Move fields
  moveDest: string;
  moveFolderTemplate: string;
  moveOp: 'move' | 'copy';
  moveMultiValuePolicy: string;
  // LLM fields
  llmInstruction: string;
  llmSuggestedTagsCount: number;
  // Preview & history
  preview: FileOperationPreview | null;
  previewNote: string | null;
  history: OrganizationHistory[];
  historyPage: number;
  historyLoading: boolean;
  historyReadError: string | null;
  historyUndoId: string | null;
  historyResult: { summary: string; errors: string[] } | null;
  onReloadHistory: () => void;
  // Callbacks
  onInvalidate: () => void;
  onPickDest: () => void;
  onAskLlm: () => void;
  onApplyLlmTags: () => void;
  onUndoHistory: (operationId: string) => void;
}

const noop = () => {};

export const platformUi = $state<{
  sidebar: LibrarySidebarState;
  inspector: LibraryInspectorState;
  contextMenu: LibraryContextMenuState;
  batchOrganize: BatchOrganizeState;
}>({
  sidebar: {
    volumes: [],
    roots: [],
    collections: [],
    tags: [],
    activeRootId: null,
    activeCollectionId: null,
    includeTags: [],
    onSelectAll: noop,
    onSelectRoot: noop,
    onRescanRoot: noop,
    onRemoveRoot: noop,
    onSelectCollection: noop,
    onDeleteCollection: noop,
    onToggleTag: noop,
    onManageTags: noop,
  },
  inspector: {
    detail: null,
    thumbUrl: null,
    suggestions: [],
    allTagNames: [],
    error: null,
    onReveal: noop,
    onPlay: noop,
    onVerify: noop,
    onRepair: noop,
    onSaveMeta: noop,
    onAddTag: noop,
    onRemoveTag: noop,
    onAcceptSuggestion: noop,
    onDismissSuggestion: noop,
    onSyncOs: noop,
    onPullOs: noop,
    onWriteEmbedded: noop,
    onExportSidecars: noop,
    onImportSidecar: noop,
  },
  contextMenu: {
    point: null,
    items: [],
  },
  batchOrganize: {
    mode: 'rename',
    renameTemplate: '{creator}_{date}_{title}_{resolution}_{index}.{extension}',
    renamePrefix: '',
    renameSuffix: '',
    renameRemove: '',
    renameFind: '',
    renameReplace: '',
    renameUseRegex: false,
    renameStartIndex: 1,
    renameIndexPad: 3,
    renameCaseMode: 'preserve',
    renameNormalizeUnicode: false,
    moveDest: '',
    moveFolderTemplate: 'Media/{creator}/{year}/{title}.{extension}',
    moveOp: 'move',
    moveMultiValuePolicy: 'first',
    llmInstruction: '',
    llmSuggestedTagsCount: 0,
    preview: null,
    previewNote: null,
    history: [],
    historyPage: 0,
    historyLoading: false,
    historyReadError: null,
    historyUndoId: null,
    historyResult: null,
    onReloadHistory: noop,
    onInvalidate: noop,
    onPickDest: noop,
    onAskLlm: noop,
    onApplyLlmTags: noop,
    onUndoHistory: noop,
  },
});
