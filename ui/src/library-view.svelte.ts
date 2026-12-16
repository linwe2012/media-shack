export type LibraryColumn =
  | 'filename'
  | 'media_type'
  | 'resolution'
  | 'codec'
  | 'duration'
  | 'size'
  | 'bitrate'
  | 'integrity'
  | 'tags'
  | 'path';

export interface LibraryTag {
  id?: string;
  name: string;
  source?: string;
  confidence?: number;
  status?: string;
}

export interface LibraryRoot { id: string; path: string; label: string | null; }
export interface LibraryVolume { volume_id: string; mount_point: string; label: string | null; is_online: boolean; free_bytes: number; total_bytes: number; }
export interface LibraryCollection { id: string; name: string; filter: Record<string, unknown>; is_builtin: boolean; }
export interface LibraryTagSummary { id: string; name: string; usage_count: number; }
export interface CatalogPage {
  items: LibraryItem[];
  total_count: number;
  total_bytes: number;
  online_count: number;
  offline_count: number;
}
export interface SemanticHit {
  file_key: string;
  asset_id: string;
  filename: string;
  path: string;
  best_timestamp_secs: number;
  score: number;
  thumbnail_path: string | null;
}

export interface LibraryItem {
  file_key: string;
  asset_id: string;
  location_id?: string;
  root_id?: string | null;
  filename: string;
  path: string;
  parent_dir?: string;
  extension?: string;
  title?: string | null;
  description?: string | null;
  creator?: string | null;
  recorded_at?: string | null;
  media_type: string;
  volume_id?: string;
  os_file_id?: string;
  width: number | null;
  height: number | null;
  video_codec: string | null;
  audio_codec?: string | null;
  duration_secs: number | null;
  size_bytes: number;
  bitrate?: number | null;
  integrity_status: string;
  tags: LibraryTag[];
  thumbnail_path: string | null;
  is_online: boolean;
  vr_projection?: string | null;
  blake3_hash?: string | null;
  duplicate_group_count?: number;
}

export function libraryRowKey(item: LibraryItem): string {
  return item.location_id ?? JSON.stringify([item.file_key, item.path]);
}

export interface LibraryViewState {
  items: LibraryItem[];
  columns: LibraryColumn[];
  selectedRowKeys: string[];
  mode: 'table' | 'grid';
  semantic: boolean;
  totalCount: number;
  totalBytes: number;
  sortBy?: string;
  sortDir?: 'asc' | 'desc';
}

export interface DuplicateMember { entry: LibraryItem; suggested_keep: boolean; keep_reason: string; relationship_note: string | null; }
export interface DuplicateEdge {
  id: string; file_key_a: string; file_key_b: string; match_kind: string; confidence: number;
  overlap_start_a: number | null; overlap_end_a: number | null; overlap_start_b: number | null; overlap_end_b: number | null;
  overlap_pct_a: number | null; overlap_pct_b: number | null; details_json: string | null; review_status: string;
}
export interface DuplicateGroup {
  group_id: string; match_kind: string; confidence: number; estimated_savings_bytes: number;
  members: DuplicateMember[]; edges: DuplicateEdge[];
}

export const libraryView = $state<LibraryViewState>({
  items: [],
  columns: ['filename', 'media_type', 'resolution', 'codec', 'duration', 'size', 'integrity', 'tags'],
  selectedRowKeys: [],
  mode: 'table',
  semantic: false,
  totalCount: 0,
  totalBytes: 0,
  sortBy: 'filename',
  sortDir: 'asc',
});

export function setLibraryView(next: LibraryViewState): void {
  libraryView.items = next.items;
  libraryView.columns = next.columns;
  libraryView.selectedRowKeys = next.selectedRowKeys;
  libraryView.mode = next.mode;
  libraryView.semantic = next.semantic;
  libraryView.totalCount = next.totalCount;
  libraryView.totalBytes = next.totalBytes;
  libraryView.sortBy = next.sortBy ?? 'filename';
  libraryView.sortDir = next.sortDir ?? 'asc';
}
