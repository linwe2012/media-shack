import type { CleanupOutcome, EncodeRecipe, JobRecord, ProbeResult, TrackPlan } from "./app-domain";

export interface ImportSession {
  queueId: string;
  queueName: string;
  progress: ImportProgress | null;
  committing: boolean;
  stopping: boolean;
}

export interface ImportProgress {
  queue_id?: string;
  phase: string;
  discovered: number;
  probed: number;
  total: number;
  current_file: string;
}

export function importProgressView(progress: ImportProgress | null) {
  const total = progress?.total ?? 0;
  const done = total > 0 ? progress?.probed ?? 0 : progress?.discovered ?? 0;
  const phase = progress?.phase === "preparing" ? "Preparing"
    : progress?.phase === "probing" ? "Inspecting"
    : progress?.phase === "loading" ? "Loading"
    : progress?.phase === "fingerprinting" ? "Fingerprinting"
    : progress?.phase === "saving" ? "Saving" : "Scanning";
  const percent = total > 0 ? Math.min(100, Math.round((done / total) * 100)) : null;
  return { done, total, phase, percent };
}

interface ImportItem {
  source_path: string;
  source_rel_path: string;
  source_root: string | null;
  destination_path: string;
  input_bytes: number;
  bit_rate: number | null;
  current_codec: string | null;
  duration_secs: number | null;
  duplicate_in_queue: boolean;
  destination_collision: boolean;
  include: boolean;
  probe: ProbeResult | null;
  plan: TrackPlan | null;
  unreadable_error: string | null;
}

export interface ImportScanResult {
  scan_id: string;
  queue_id: string;
  queue_name: string;
  profile_name: string | null;
  destination_root: string;
  recipe: EncodeRecipe;
  items: ImportItem[];
  skipped_count: number;
  unreadable_count: number;
  canceled: boolean;
}

export interface StartQueueResponse {
  started: boolean;
  requires_cleanup_consent: boolean;
  accepted_input_ids: string[];
  skipped_input_ids: string[];
  skipped_errors: string[];
  consent_batch_id: string | null;
  consent_jobs: JobRecord[];
  consent_total_bytes: number;
  destination_root: string | null;
}

export interface CleanupCandidate {
  job_id: string;
  queue_id: string;
  source_path: string;
  output_path: string;
  input_bytes: number;
  output_bytes: number;
  source_volume_id: string;
  codec_label: string;
  full_decode_verified: boolean;
  eligible: boolean;
  ineligibility_reason: string | null;
  has_approved_conversions: boolean;
  cleanup_outcome: CleanupOutcome;
  trash_supported: boolean;
  trash_note: string | null;
}

export type ReviewResult = [jobId: string, result: { Ok: string } | { Err: string }];

export interface FileBatchProgress {
  total: number;
  done: number;
  succeeded: number;
  failed: number;
  current_file: string;
  phase?: string;
}

export interface StatsProgress {
  queue_id: string;
  done: number;
  total: number;
  current_file: string;
}

export interface DedupeProgress extends StatsProgress {
  phase: string;
  pct: number;
}

export interface DestinationCapabilities {
  fs_type: string;
  mount_point: string;
  is_local: boolean;
  is_read_only: boolean;
  is_writable: boolean;
  supports_atomic_no_replace: boolean;
  supports_trash: boolean;
  trash_note: string | null;
}

export interface StagedOutputInfo {
  job_id: string;
  source_path: string;
  destination_path: string;
  staged_path: string | null;
  staged_exists: boolean;
  staged_bytes: number;
  target_exists: boolean;
  source_exists: boolean;
  error_stage: string | null;
  error_message: string | null;
  capabilities: DestinationCapabilities | null;
}

export interface BatchResolveResult {
  total: number;
  succeeded: number;
  failed: number;
  results: { job_id: string; ok: boolean; destination_path: string | null; error: string | null }[];
}

export interface TrashPreviewPlan {
  plan_id: string;
  queue_id: string | null;
  queue_name: string | null;
  removal_reason: string;
  items: {
    item_id: string;
    filename: string;
    parent_dir: string;
    path: string;
    size_bytes: number;
    eligible: boolean;
    reason: string | null;
  }[];
  eligible_count: number;
  total_bytes: number;
  blocked_count: number;
  trash_supported: boolean;
  trash_support_error: string | null;
}

export interface TrashBatchResult {
  moved_count: number;
  failed_count: number;
  outcomes: { item_id: string; filename: string; path: string; moved: boolean; error: string | null }[];
}

export interface MoveByTagResult {
  plan_id: string | null;
  tag: string;
  dest_dir: string;
  copy_only: boolean;
  preserve_subfolders: boolean;
  collision_policy: string;
  dry_run: boolean;
  items: {
    job_id: string;
    filename: string;
    old_path: string;
    new_path: string;
    size_bytes: number;
    valid: boolean;
    collision: boolean;
    cross_volume: boolean;
    copied_original_retained: boolean;
    error: string | null;
  }[];
  moved_count: number;
  retained_count: number;
  operation_id: string | null;
  errors: string[];
}
