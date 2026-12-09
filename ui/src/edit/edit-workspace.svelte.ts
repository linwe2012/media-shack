import type { ContainerFormat, JobRecord, QueueTab, VideoTransform } from "../app-domain";

export type EditSubTool = "merge" | "rotate";
export type MergeMode = "auto" | "seamless_ts" | "standard_concat";
export type RotateMode = "lossless_metadata" | "bake_pixels";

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
  addFiles: () => void;
  addFolder: () => void;
  openForwardModal: (jobIds?: string[] | null, targetMode?: "encode" | "explore" | "edit" | "organize" | "repair" | null, label?: string | null) => void;
}

export const editWorkspaceState: {
  queue: QueueTab | null;
  jobs: JobRecord[];
  selectedJobId: string | null;
  activeTool: EditSubTool;
  progress: VideoOpProgress | null;
  hooks: EditWorkspaceHooks | null;
} = $state({
  queue: null,
  jobs: [],
  selectedJobId: null,
  activeTool: "merge",
  progress: null,
  hooks: null,
});

export function isMpegTsPath(path: string): boolean {
  return /\.(m2ts|mts|ts|m2t)$/i.test(path);
}

export function naturalCompareStrings(a: string, b: string): number {
  const nameA = a.split(/[\\/]/).pop() || a;
  const nameB = b.split(/[\\/]/).pop() || b;
  return nameA.localeCompare(nameB, undefined, { numeric: true, sensitivity: "base" });
}
