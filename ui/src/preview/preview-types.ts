import type { EncodeRecipe } from "../app-domain";

export interface SamplePreviewState {
  job_id: string;
  start_secs: number;
  duration_secs: number;
  status: string;
  progress_pct: number;
  measured_bytes: number | null;
  elapsed_secs: number | null;
  projected_bytes: number | null;
  projected_secs: number | null;
  stale: boolean;
  original_sample_path: string | null;
  encoded_sample_path: string | null;
  recipe_snapshot: EncodeRecipe;
  error: string | null;
  waiting_reason: string | null;
}

export interface LivePreviewInfo {
  job_id: string;
  active: boolean;
  mode: string;
  media_time_secs: number;
  encoded_secs: number;
  seek_target_secs: number | null;
  waiting_first_frame: boolean;
  frame_seq: number;
  worker_pid: number | null;
  limitation: string | null;
}

export interface FrameComparison {
  orig_data_url: string | null;
  enc_data_url: string | null;
  delta_data_url: string | null;
  mae_pct: number | null;
  psnr_db: number | null;
}

export interface LiveComparison extends FrameComparison {
  info: LivePreviewInfo | null;
  matched_ts_secs: number | null;
}

export interface JobComparisonAvailability {
  job_id: string;
  job_status: string;
  is_encoding: boolean;
  source_path: string;
  encoded_path: string | null;
  original_available: boolean;
  encoded_available: boolean;
  can_compare: boolean;
  duration_secs: number;
  reason: string | null;
}

export type ComparisonPane = "orig" | "enc" | "delta";
