import type { LivePreviewInfo, SamplePreviewState } from "./preview/preview-types";

/** Values serialized by the Tauri commands in `src-tauri/src/models.rs`. */
export type TabType = "explore" | "encode" | "playground" | "edit" | "organize" | "repair";
export type JobStatus =
  | "listed" | "queued" | "probing" | "ready" | "needs_attention"
  | "encoding" | "verifying" | "publishing" | "completed"
  | "below_savings_target" | "failed" | "canceled" | "interrupted";
export type JobDecision = "unreviewed" | "protected" | "compress_balanced" | "compress_compact" | "repair";
export type VideoCodec = "hevc" | "av1";
export type PresetFamily = "archive" | "remux";
export type PresetVariant = "best" | "balanced";
export type ContainerFormat = "mkv" | "mp4";
export type CleanupPolicy = "keep_originals" | "review_after_completion" | "trash_after_each_file";
export type CleanupOutcome = "none" | "pending" | "kept" | "trashed" | "skipped" | "declined" | "uncertain" | "failed";
export type OutputMode = "template_folder" | "replace_original";
export type ReplaceBehavior = "auto_delete_original" | "keep_for_comparison";
export type ProcessPriority = "background" | "below_normal" | "normal";
export type ErrorPolicy = "continue" | "pause_on_first";

export type DenoiseFilter = "off" | "temporal" | "chroma_speckles" | "general";
export type VideoTransform =
  | "none"
  | "rotate_90_cw"
  | "rotate_180"
  | "rotate_90_ccw"
  | "flip_horizontal"
  | "flip_vertical";

export interface EncodeRecipe {
  schema_version: number;
  family: PresetFamily;
  variant: PresetVariant;
  codec: VideoCodec;
  container: ContainerFormat;
  crf: number;
  effort: string;
  tune: string | null;
  ten_bit: boolean;
  aq_mode: number | null;
  film_grain?: number | null;
  film_grain_denoise?: boolean;
  hevc_denoise?: number | null;
  denoise_filter?: DenoiseFilter;
  video_transform?: VideoTransform;
  max_height?: number | null;
  custom_flags?: string | null;
  tolerant_decode?: boolean;
  compat_overrides?: CompatOverrides;
  is_custom: boolean;
  preset_name: string | null;
}

export interface QueueTab {
  id: string;
  name: string;
  tab_order: number;
  tab_type: TabType;
  profile_id: string | null;
  profile_name: string | null;
  recipe: EncodeRecipe;
  priority: ProcessPriority;
  recursive_import: boolean;
  destination_root: string | null;
  output_config: OutputConfig;
  keep_awake: boolean;
  error_policy: ErrorPolicy;
  min_savings_enabled: boolean;
  min_savings_pct: number;
  min_savings_mb: number;
  cleanup_policy: CleanupPolicy;
  full_decode_verify: boolean;
  is_running: boolean;
  is_paused: boolean;
  pause_after_current: boolean;
  waiting_reason: string | null;
}

export interface OutputConfig {
  mode: OutputMode;
  replace_behavior: ReplaceBehavior;
  path_template: string | null;
  regex_find: string | null;
  regex_replace: string | null;
  early_abort_enabled?: boolean;
  early_abort_check_pct?: number;
  early_abort_min_savings_pct?: number;
}

export interface JobRecord {
  id: string;
  queue_id: string;
  batch_id: string;
  position: number;
  source_path: string;
  source_rel_path: string;
  source_root: string | null;
  source_fingerprint: SourceFingerprint | null;
  destination_path: string;
  dest_volume_id: string | null;
  output_mode: OutputMode;
  replace_behavior: ReplaceBehavior;
  staged_path: string | null;
  staged_bytes: number | null;
  recipe: EncodeRecipe;
  compat_overrides: CompatOverrides;
  status: JobStatus;
  status_reason: string | null;
  probe: ProbeResult | null;
  original_probe?: ProbeResult | null;
  original_source_path?: string | null;
  plan: TrackPlan | null;
  input_bytes: number;
  output_bytes: number | null;
  output_fingerprint: SourceFingerprint | null;
  error_stage: string | null;
  error_message: string | null;
  diagnostics: string | null;
  cleanup_policy: CleanupPolicy;
  cleanup_outcome: CleanupOutcome;
  cleanup_error: string | null;
  consent_id: string | null;
  full_decode_verified: boolean;
  min_savings_enabled: boolean;
  min_savings_pct: number;
  min_savings_mb: number;
  tool_versions: string | null;
  current_attempt_id: string | null;
  encode_elapsed_secs?: number | null;
  created_at: number;
  updated_at: number;
  completed_at: number | null;
}

export interface SourceFingerprint {
  volume_id: string;
  file_id: string;
  size_bytes: number;
  mtime_ns: number;
  head_hash: string;
  link_count: number;
  full_blake3: string | null;
}

export interface CompatOverrides {
  allow_mp4_audio_aac_fallback: boolean;
  allow_mp4_sub_mov_text_fallback: boolean;
  omit_incompatible_tracks: boolean;
  selected_video_stream: number | null;
  allow_deinterlace?: boolean;
  allow_pix_fmt_convert?: boolean;
  allow_hdr_encode?: boolean;
  tonemap_hdr_to_sdr?: boolean;
  force_override_gates?: boolean;
}

export interface ProbeResult {
  format: FormatInfo;
  streams: ProbeStream[];
  chapters: ChapterInfo[];
}

export interface ProbeStream {
  index: number;
  codec_type: string;
  codec_name: string;
  codec_long_name: string | null;
  profile: string | null;
  width: number | null;
  height: number | null;
  sample_aspect_ratio: string | null;
  display_aspect_ratio: string | null;
  pix_fmt: string | null;
  bit_depth: number | null;
  color_range: string | null;
  color_space: string | null;
  color_transfer: string | null;
  color_primaries: string | null;
  field_order: string | null;
  r_frame_rate: string | null;
  avg_frame_rate: string | null;
  is_vfr: boolean;
  time_base: string | null;
  duration_secs?: number | null;
  bit_rate: number | null;
  channels: number | null;
  channel_layout: string | null;
  sample_rate: number | null;
  nb_frames: number | null;
  language: string | null;
  title: string | null;
  rotation: number | null;
  side_data_types: string[];
  disposition: DispositionInfo;
  tags: Record<string, string>;
}
export interface DispositionInfo { default: number; dub: number; original: number; comment: number; lyrics: number; karaoke: number; forced: number; hearing_impaired: number; visual_impaired: number; attached_pic: number }

export interface TrackPlan {
  tracks: TrackDecision[];
  issues: CompatIssue[];
  is_ready: boolean;
  has_omitted_tracks: boolean;
  has_approved_conversions: boolean;
  argv: string[];
  printable_command: string;
  target_pix_fmt: string | null;
  preserve_rotation: boolean;
  muxer: string;
}

export interface LiveJobPreview {
  destination_path: string;
  plan: TrackPlan | null;
  command: string;
}
export interface FormatInfo {
  format_name: string;
  format_long_name: string | null;
  duration_secs: number | null;
  size_bytes: number | null;
  bit_rate: number | null;
  tags: Record<string, string>;
}
export interface ChapterInfo { id: number; start_time: string | null; end_time: string | null; title: string | null }
export interface TrackDecision { stream_index: number; codec_type: string; codec_name: string; language: string | null; title: string | null; action: "encode_video" | "copy" | "transcode_audio_aac" | "convert_sub_mov_text" | "omit"; reason: string | null; is_attached_pic: boolean; causes_lossy_conversion: boolean; causes_omission: boolean }
export interface CompatIssue { kind: string; stream_index: number | null; summary: string; details: string; can_use_mkv: boolean; can_remux: boolean; can_opt_in_fallback: boolean; fallback_description: string | null }

export interface JobProgressEvent {
  job_id: string;
  queue_id: string;
  status: JobStatus;
  out_time_secs: number;
  duration_secs: number | null;
  speed: number | null;
  fps: number | null;
  bytes_written: number;
  eta_secs: number | null;
  est_final_ratio: number | null;
  elapsed_secs: number;
}

export interface SpeedSample {
  elapsed_secs: number;
  out_time_secs: number;
  speed: number;
  fps: number | null;
  bytes_written: number;
  est_final_ratio: number | null;
}

export interface PreflightReport {
  ok: boolean;
  regex_error: string | null;
  blocking_errors: string[];
  warnings: string[];
  previews: {
    job_id: string;
    source_path: string;
    destination_path: string;
    collides_with_source: boolean;
    target_exists: boolean;
    fs_type: string | null;
    atomic_no_replace_supported: boolean | null;
    trash_supported: boolean | null;
    warnings: string[];
    error: string | null;
  }[];
}
export interface TabOrganizeOverview {
  job_tags: Record<string, string[]>;
  available_tags: string[];
  ocr_detections: OcrDetectionRecord[];
  face_groups: Array<{ group_id: string; label: string | null; sample_crop_path: string | null; observation_count: number; matched_job_ids: string[] }>;
  hash_cache: HashCacheStats;
}

export interface TabSourceSummary {
  path: string;
  kind: "folder" | "file" | string;
  count: number;
  bytes: number;
}

export interface TabJobSummary {
  total_count: number;
  total_bytes: number;
  encoding_count: number;
  active_count: number;
  queued_count?: number;
  queued_bytes?: number;
  done_count?: number;
  done_bytes?: number;
  active_bytes?: number;
  sources?: TabSourceSummary[];
}

export interface TabJobsPage {
  queue_id: string;
  total_count: number;
  total_bytes: number;
  offset: number;
  limit: number;
  items: JobRecord[];
}

export interface JobListRow {
  id: string;
  queue_id: string;
  batch_id: string;
  position: number;
  source_path: string;
  source_rel_path: string;
  destination_path: string;
  status: string;
  status_reason?: string | null;
  input_bytes: number;
  output_bytes?: number | null;
  error_stage?: string | null;
  error_message?: string | null;
  encode_elapsed_secs?: number | null;
  video_codec?: string | null;
  video_width?: number | null;
  video_height?: number | null;
  duration_secs?: number | null;
  bitrate_bps?: number | null;
  cleanup_outcome?: CleanupOutcome;
}

export interface TabJobRowsPage {
  queue_id: string;
  total_count: number;
  total_bytes: number;
  offset: number;
  limit: number;
  items: JobListRow[];
}

export interface TabDedupePage {
  queue_id: string;
  total_groups: number;
  total_items: number;
  recommended_count: number;
  recommended_bytes: number;
  offset: number;
  limit: number;
  groups: TabDedupeGroup[];
}

export interface AppSnapshot {
  queues: QueueTab[];
  active_queue_id: string;
  jobs: JobRecord[];
  jobs_paged?: boolean;
  jobs_revision?: number;
  dedupe_group_count?: number;
  dedupe_recommended_count?: number;
  dedupe_recommended_bytes?: number;
  tab_job_summaries?: Record<string, TabJobSummary>;
  repair_sessions: RepairJobRecord[];
  tab_meta: Record<string, TabWorkspaceMeta>;
  job_decisions: Record<string, string>;
  protected_sources: string[];
  tab_dedupe_groups: Record<string, TabDedupeGroup[]>;
  tab_repair_items: Record<string, TabRepairItemState>;
  hash_cache_stats: HashCacheStats;
  profiles: Profile[];
  named_presets: NamedPreset[];
  tools: ToolStatus;
  volumes: VolumeSpaceInfo[];
  morning_summary: MorningSummary;
  active_progress: JobProgressEvent | null;
  active_progresses?: JobProgressEvent[];
  suspended_job_ids?: string[];
  active_speed_history: SpeedSample[];
  sample_preview: SamplePreviewState | null;
  live_preview: LivePreviewInfo | null;
  power_assertion_active: boolean;
  scheduler_busy_reason: string | null;
  parallel_encode_limit?: number;
  auto_retry_interrupted_jobs?: boolean;
  auto_resume_queue_on_launch?: boolean;
  ui_filters: unknown;
}

export interface TabWorkspaceMeta {
  resource_source: string | null;
  forwarded_from: string | null;
  repair_refs: string[];
  repair_video_only: boolean;
  repair_deep_scan: boolean;
  repair_timeout_secs: number;
}
export interface TabDedupeItem { job_id: string; path: string; name: string; rel_path: string; input_bytes: number; resolution: string; bitrate_mbps: number; codec: string; duration_secs: number; role: string; trashed: boolean }
export interface OcrDetectionRecord { id: string; file_key: string; path: string; raw_text: string; normalized_text: string; confidence: number; timestamp_secs: number; bbox_json: string; frequency: number; classification: string; review_status: string; suggested_creator_tag: string | null }
export interface TabDedupeGroup { id: string; match_type: string; similarity: number; items: TabDedupeItem[] }
export interface TabRepairItemState { job_id: string; queue_id: string; status: string; diagnosis: DiagnosisReport | null; report: RecoveryReport | null; error: string | null; output_path: string | null; output_bytes: number | null; preview_sheet_filename: string | null; updated_at: number }
export type ContainerKind = "conventional_mp4" | "fragmented_mp4" | "mpeg_ts" | "raw_bitstream" | "unknown";
export interface OrphanSignature { offset: number; tag: string; confidence: string }
export interface CorruptionRegion { start: number; end: number; kind: string; detail: string }
export interface DiagnosisReport { file_path: string; file_size: number; sha256: string; container_kind: ContainerKind; atoms: AtomNode[]; has_ftyp: boolean; has_moov: boolean; has_moof: boolean; has_mdat: boolean; mdat_ranges: Array<[number, number]>; missing_atoms: string[]; anomalies: string[]; orphan_signatures: OrphanSignature[]; corruption_regions: CorruptionRegion[]; summary_lines: string[]; recommended_strategies: string[] }
export interface AtomNode { tag: string; offset: number; declared_size: number; physical_end: number; header_size: number; size_mode: string; truncated: boolean; malformed_reason: string | null; children: AtomNode[] }
export interface RecoveryCandidate { strategy_name: string; output_path: string; segment_paths: string[]; succeeded: boolean; score: number; decoded_video_frames: number; decode_error_count: number; recovered_duration_secs: number | null; audio_duration_secs: number | null; width: number | null; height: number | null; idr_frames: number; timestamps_monotonic: boolean; av_sync_diff_secs: number | null; input_bytes_mapped_pct: number; black_frame_ratio: number | null; frozen_frame_ratio: number | null; output_bytes: number; notes: string[]; rejection_reason: string | null }
export interface ReferenceProfile { file_path: string; compatibility_score: number; compatibility_notes: string[]; video_codec: string | null; codec_tag: string | null; width: number | null; height: number | null; fps_num: number | null; fps_den: number | null; fps: number | null; timescale: number | null; has_b_frames: boolean; pix_fmt: string | null; bit_depth: number | null; profile: string | null; level: number | null; color_primaries: string | null; color_transfer: string | null; color_space: string | null; color_range: string | null; sample_aspect_ratio: string | null; display_aspect_ratio: string | null; nal_length_size: number; audio_codec: string | null; audio_sample_rate: number | null; audio_channels: number | null; audio_sample_rate_index: number | null; audio_object_type: number | null; typical_gop_frames: number | null; avg_video_packet_bytes: number | null; avg_audio_packet_bytes: number | null; interleave_pattern: string | null; vr_info: VrMetadataInfo }
export interface RecoveredSegmentInfo { index: number; source_byte_start: number; source_byte_end: number; frame_count: number; idr_count: number; output_path: string | null }
export interface UncertaintyGap { source_byte_start: number; source_byte_end: number; reason: string }
export interface ProvenanceSummary { recovered_data: string[]; inferred_metadata: string[]; irrecoverable_or_omitted: string[] }
export interface VrMetadataInfo { is_stereoscopic: boolean; stereo_mode: string | null; projection: string | null; raw_st3d_detected: boolean; raw_sv3d_detected: boolean; limitation_note: string | null }
export interface RecoveryReport { input_path: string; output_path: string | null; sha256_before: string; sha256_after: string; input_untouched_verified: boolean; diagnosis: DiagnosisReport; references: ReferenceProfile[]; candidates: RecoveryCandidate[]; selected_strategy: string | null; segments: RecoveredSegmentInfo[]; gaps: UncertaintyGap[]; provenance: ProvenanceSummary; vr_status: VrMetadataInfo; contact_sheet_path: string | null; elapsed_secs: number; overall_status: string; honest_summary: string }
export interface HashCacheStats { entry_count: number; total_hashed_bytes: number; cache_bytes_estimate: number }
export interface RepairJobRecord { queue_id: string; input_path: string; reference_paths: string[]; output_path: string | null; video_only: boolean; deep_scan: boolean; timeout_secs: number; status: string; diagnosis: DiagnosisReport | null; report: RecoveryReport | null; progress: RecoveryProgress | null; error: string | null; preview_sheet_filename: string | null; updated_at: number }
export interface RecoveryProgress { stage: string; current_strategy: string; bytes_scanned: number; total_bytes: number; recognized_packets: number; recovered_frames: number; elapsed_secs: number }
export interface Profile { id: string; name: string; recipe: EncodeRecipe; priority: ProcessPriority; recursive_import: boolean; destination_root: string | null; output_config: OutputConfig; keep_awake: boolean; error_policy: ErrorPolicy; min_savings_enabled: boolean; min_savings_pct: number; min_savings_mb: number; cleanup_policy: CleanupPolicy; full_decode_verify: boolean; created_at: number; updated_at: number }
export interface NamedPreset { id: string; name: string; recipe: EncodeRecipe; created_at: number; playground_only?: boolean }
export interface ToolStatus { discovered: boolean; capabilities: ToolCapabilities | null; error: string | null; repair_hint: string | null }
export interface ToolCapabilities { ffmpeg_path: string; ffprobe_path: string; ffmpeg_version: string; ffprobe_version: string; has_libx265: boolean; has_libsvtav1: boolean; has_aac: boolean; has_matroska: boolean; has_mp4: boolean; has_mov_text: boolean; available_codecs: VideoCodec[]; smoke_tests: Array<{ name: string; passed: boolean; details: string }>; checked_at: number; identity_key: string }
export interface VolumeSpaceInfo { volume_id: string; mount_point: string; free_bytes: number; total_bytes: number; reserve_bytes: number; blocked_reason: string | null }
export interface MorningSummary { queue_id: string; completed_count: number; failed_count: number; needs_attention_count: number; below_savings_count: number; canceled_count: number; interrupted_count: number; total_input_bytes: number; total_output_bytes: number; trashed_count: number; kept_count: number; cleanup_failed_count: number; cleanup_uncertain_count: number; recoverable_bytes_by_volume: Record<string, number> }

/** Tauri command arguments are camelCase because command parameters use that convention. */
export interface CommandArgs {
  get_snapshot: undefined;
  get_comparison_frame: { mediaPath: string; timestampSecs: number; width?: number };
  delete_queue_tab: { queueId: string };
  remove_pending_jobs: { jobIds: string[] };
  set_job_decision: { jobId: string; decision: JobDecision };
}
