import type { ContainerFormat, JobRecord, QueueTab, VideoTransform } from "../app-domain";

export type EditSubTool = "merge" | "rotate" | "chapters" | "hls";
export type MergeMode = "auto" | "seamless_ts" | "standard_concat";
export type RotateMode = "lossless_metadata" | "bake_pixels";

export interface HlsPlaylistCandidate {
  path: string;
  file_name: string;
  is_master: boolean;
  segment_count: number;
  missing_count: number;
  duration_secs: number;
}

export interface HlsMissingGap {
  start_index: number;
  end_index: number;
  missing_count: number;
  missing_duration_secs: number;
  first_uri: string;
}

export interface HlsInspection {
  input_path: string;
  is_directory: boolean;
  source_label: string;
  playlists: HlsPlaylistCandidate[];
  selected_playlist: string;
  total_segments: number;
  present_segments: number;
  missing_segments: number;
  missing_gaps: HlsMissingGap[];
  total_duration_secs: number;
  present_duration_secs: number;
  missing_duration_secs: number;
  present_bytes: number;
  encryption_method: string | null;
  key_resolved: boolean;
  key_path: string | null;
  video_codec: string | null;
  width: number | null;
  height: number | null;
  audio_codec: string | null;
  recommended_container: ContainerFormat;
  suggested_output_path: string;
  warnings: string[];
  blocking_errors: string[];
  can_merge: boolean;
}

export interface HlsMergeRequest {
  queue_id: string;
  input_path: string;
  playlist_path: string | null;
  output_path: string | null;
  container: ContainerFormat;
}

export interface MergeClipInspection {
  path: string;
  file_name: string;
  size_bytes: number;
  duration_secs: number | null;
  container: string | null;
  video_codec: string | null;
  width: number | null;
  height: number | null;
  fps: string | null;
  pix_fmt: string | null;
  audio_codec: string | null;
  audio_channels: number | null;
  audio_sample_rate: number | null;
  has_subtitle: boolean;
  is_mpeg_ts: boolean;
  compatible: boolean;
  warnings: string[];
  error: string | null;
}

export interface MergePreflightReport {
  clips: MergeClipInspection[];
  all_compatible: boolean;
  all_mpeg_ts: boolean;
  recommended_mode: MergeMode;
  recommended_container: ContainerFormat;
  suggested_output_path: string;
  total_duration_secs: number;
  total_bytes: number;
  warnings: string[];
  blocking_errors: string[];
}

export interface MergeRequest {
  queue_id: string;
  input_paths: string[];
  output_path: string | null;
  container: ContainerFormat;
  mode: MergeMode;
  add_chapters: boolean;
}

export interface RotateRequest {
  queue_id: string;
  input_path: string;
  output_path: string | null;
  transform: VideoTransform;
  mode: RotateMode;
  container: ContainerFormat;
}

export interface ChapterMarker {
  start_secs: number;
  end_secs?: number | null;
  title: string;
}

export interface VideoChaptersInspection {
  path: string;
  file_name: string;
  container: string | null;
  duration_secs: number | null;
  is_mpeg_ts: boolean;
  recommended_container: ContainerFormat;
  suggested_output_path: string;
  chapters: ChapterMarker[];
  warnings: string[];
}

export interface ChaptersRequest {
  queue_id: string;
  input_path: string;
  output_path: string | null;
  container: ContainerFormat;
  chapters: ChapterMarker[];
}

export interface VideoOpProgress {
  op_id: string;
  queue_id: string;
  kind: string;
  stage: string;
  percent: number;
  out_time_secs: number;
  total_duration_secs: number | null;
  bytes_written: number;
}

export interface VideoOpResult {
  op_id: string;
  kind: string;
  output_path: string;
  output_bytes: number;
  duration_secs: number | null;
  elapsed_secs: number;
  warnings: string[];
}

export interface EditWorkspaceHooks {
  invoke: <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
  saveDialog: (defaultPath?: string) => Promise<string | null>;
  selectJob: (jobId: string) => void;
  pickFiles: () => Promise<string[]>;
  pickFolder: () => Promise<string | null>;
  pickM3u8File: () => Promise<string | null>;
  targets: () => QueueTab[];
  refresh: () => Promise<void>;
}

export type EditClip = Pick<JobRecord, "id" | "source_path"> & Partial<Pick<JobRecord, "probe" | "input_bytes">>;
export interface EditStep {
  id: string;
  status: "waiting" | "running" | "completed" | "failed" | "stopped" | "interrupted";
  request: { input_path: string; transform: string };
  result: VideoOpResult | null;
  error: string | null;
}
export const editWorkspaceState: {
  queue: QueueTab | null;
  jobs: EditClip[];
  steps: EditStep[];
  loading: boolean;
  error: string | null;
  selectedJobId: string | null;
  activeTool: EditSubTool;
  progress: VideoOpProgress | null;
  hlsDroppedPath: string | null;
  hlsDropNonce: number;
  hooks: EditWorkspaceHooks | null;
} = $state({
  queue: null,
  jobs: [],
  steps: [],
  loading: false,
  error: null,
  selectedJobId: null,
  activeTool: "merge",
  progress: null,
  hlsDroppedPath: null,
  hlsDropNonce: 0,
  hooks: null,
});

export function isM3u8Path(path: string): boolean {
  return /\.(m3u8|m3u)$/i.test(path);
}

export function isMpegTsPath(path: string): boolean {
  return /\.(m2ts|mts|ts|m2t)$/i.test(path);
}

export function naturalCompareStrings(a: string, b: string): number {
  const nameA = a.split(/[\\/]/).pop() || a;
  const nameB = b.split(/[\\/]/).pop() || b;
  return nameA.localeCompare(nameB, undefined, { numeric: true, sensitivity: "base" });
}

export function formatChapterTimestamp(secs: number): string {
  const clamped = Number.isFinite(secs) && secs >= 0 ? secs : 0;
  const totalMs = Math.round(clamped * 1000);
  const ms = totalMs % 1000;
  const totalS = Math.floor(totalMs / 1000);
  const h = Math.floor(totalS / 3600);
  const m = Math.floor((totalS % 3600) / 60);
  const s = totalS % 60;
  const pad = (n: number) => String(n).padStart(2, "0");
  const base = h > 0 ? `${pad(h)}:${pad(m)}:${pad(s)}` : `${pad(m)}:${pad(s)}`;
  return ms > 0 ? `${base}.${String(ms).padStart(3, "0")}` : base;
}

export function parseChapterTimestamp(raw: string): number | null {
  const s = raw.trim();
  if (!s) return null;
  const parts = s.split(":");
  let secs: number;
  if (parts.length === 1) {
    secs = Number(parts[0]);
  } else if (parts.length === 2) {
    const m = Number(parts[0]);
    const sc = Number(parts[1]);
    if (!Number.isInteger(m) || m < 0 || !Number.isFinite(sc) || sc < 0 || sc >= 60) return null;
    secs = m * 60 + sc;
  } else if (parts.length === 3) {
    const h = Number(parts[0]);
    const m = Number(parts[1]);
    const sc = Number(parts[2]);
    if (!Number.isInteger(h) || h < 0 || !Number.isInteger(m) || m < 0 || m >= 60 || !Number.isFinite(sc) || sc < 0 || sc >= 60) return null;
    secs = h * 3600 + m * 60 + sc;
  } else {
    return null;
  }
  return Number.isFinite(secs) && secs >= 0 ? secs : null;
}

export function parseChapterLines(text: string): { chapters: ChapterMarker[]; error: string | null } {
  const chapters: ChapterMarker[] = [];
  const lines = text.split(/\r?\n/);
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i].trim();
    if (!line || line.startsWith("#") || line.startsWith(";")) continue;
    const match = line.match(/^(\S+)(?:\s+(.*))?$/);
    if (!match) continue;
    const startSecs = parseChapterTimestamp(match[1]);
    if (startSecs === null) {
      return { chapters: [], error: `Line ${i + 1}: invalid timestamp "${match[1]}". Use MM:SS or HH:MM:SS.` };
    }
    const rawTitle = (match[2] ?? "").replace(/^[-–—|:]+\s*/, "").trim();
    chapters.push({
      start_secs: startSecs,
      end_secs: null,
      title: rawTitle || `Chapter ${chapters.length + 1}`,
    });
  }
  if (chapters.length === 0) {
    return { chapters: [], error: "No valid chapter lines found. Example: 00:00 Intro" };
  }
  chapters.sort((a, b) => a.start_secs - b.start_secs);
  return { chapters, error: null };
}

export function formatChapterLines(chapters: ChapterMarker[]): string {
  return chapters
    .map((c) => `${formatChapterTimestamp(c.start_secs)} ${c.title.trim()}`)
    .join("\n");
}
