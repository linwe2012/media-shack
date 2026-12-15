export interface TaskRecord {
  id: string;
  task_type: string;
  payload_json?: string;
  category: string;
  priority: number;
  state: string;
  progress_pct: number;
  throughput_label: string | null;
  resource_kind: string;
  error_message: string | null;
  created_at?: number;
  updated_at?: number;
  completed_at?: number | null;
}

export function isLiveTask(task: TaskRecord): boolean {
  return ['running', 'queued', 'paused'].includes(task.state);
}

export function canControlTask(task: TaskRecord): boolean {
  return isLiveTask(task) && !(task.task_type === "video_repair" && task.state === "running");
}

export function taskPercent(task: TaskRecord): number | null {
  if (task.state !== "running" || !(task.progress_pct > 0)
      || ["scan_library_root", "duplicate_scan", "video_repair"].includes(task.task_type)) return null;
  return Math.min(100, Math.round(task.progress_pct));
}

export function isPreviewConversion(task: TaskRecord): boolean {
  return task.task_type === 'cache_encryption_migration';
}

export function previewDirection(task: TaskRecord): boolean | undefined {
  if (!isPreviewConversion(task)) return;
  let payload: { encrypt?: unknown; label?: unknown } | null = null;
  try { payload = JSON.parse(task.payload_json ?? '{}'); } catch { /* older task */ }
  if (typeof payload?.encrypt === 'boolean') return payload.encrypt;
  const hint = typeof payload?.label === 'string' ? payload.label : task.throughput_label || '';
  if (/^decrypt/i.test(hint)) return false;
  if (/^encrypt/i.test(hint)) return true;
}

export function taskName(task: TaskRecord): string {
  if (isPreviewConversion(task)) {
    const direction = previewDirection(task);
    if (direction === undefined) return 'Preview cache encryption';
    if (task.state === 'running') return direction ? 'Encrypting preview cache' : 'Decrypting preview cache';
    return direction ? 'Encrypt preview cache' : 'Decrypt preview cache';
  }
  const labels: Record<string, string> = {
    duplicate_scan: 'Find duplicates', duplicate_similarity_scan: 'Find duplicates',
    scan_library: 'Scan library', scan_library_root: 'Scan library',
    integrity_verify: 'Verify file integrity', verify_integrity_batch: 'Verify file integrity', integrity_verification: 'Verify file integrity',
    ocr_watermark_analysis: 'Read text and watermarks', semantic_embedding_index: 'Index semantic search',
    video_repair: 'Repair video', face_grouping: 'Group faces', face_analysis: 'Group faces',
  };
  return labels[task.task_type] ?? task.task_type.replaceAll('_', ' ');
}

export function previewConversion(): TaskRecord | undefined {
  // The backend returns active jobs first and newest first within each group,
  // including the latest conversion when it falls outside the history page.
  return tasksView.tasks.find(isPreviewConversion);
}

export function previewInterrupted(task: TaskRecord, enabled: boolean): boolean {
  return ['failed', 'interrupted', 'canceled'].includes(task.state) && previewDirection(task) === enabled;
}

export function previewStatus(task: TaskRecord): string {
  if (task.state === 'failed') return task.error_message || 'Could not update all cached previews.';
  if (task.state === 'canceled' || task.state === 'interrupted') return 'Some existing previews may still use the previous setting.';
  if (task.state === 'queued') return taskName(task) + ' · Queued';
  if (task.state === 'paused') return taskName(task) + ' · Paused';
  if (task.state === 'running') return taskName(task) + ' · ' + (task.throughput_label || 'Starting…');
  return '';
}

export interface ResourceBudgets {
  cpu_workers: number;
  gpu_concurrency: number;
  disk_io_concurrency: number;
  max_ffmpeg_processes: number;
  memory_limit_mb: number;
  cache_max_mb: number;
  throttle_analysis_while_transcoding: boolean;
}

export interface BackgroundTaskPolicy {
  previews_enabled: boolean;
  previews_paused: boolean;
  probing_enabled: boolean;
  probing_paused: boolean;
  analysis_enabled: boolean;
  analysis_paused: boolean;
  ocr_enabled: boolean;
  ocr_paused: boolean;
  scan_enabled: boolean;
  scan_paused: boolean;
}

export function defaultBackgroundPolicy(): BackgroundTaskPolicy {
  return {
    previews_enabled: true,
    previews_paused: false,
    probing_enabled: true,
    probing_paused: false,
    analysis_enabled: true,
    analysis_paused: false,
    ocr_enabled: true,
    ocr_paused: false,
    scan_enabled: true,
    scan_paused: false,
  };
}

export interface CacheStats { total_bytes: number; budget_bytes: number; file_count: number; }
export interface TasksViewState {
  tasks: TaskRecord[];
  loaded: boolean;
  refreshError: string | null;
  budgets: ResourceBudgets | null;
  cache: CacheStats | null;
  policy: BackgroundTaskPolicy;
  actionMessage: string | null;
  actionIsError: boolean;
}

export const tasksView = $state<TasksViewState>({
  tasks: [],
  loaded: false,
  refreshError: null,
  budgets: null,
  cache: null,
  policy: defaultBackgroundPolicy(),
  actionMessage: null,
  actionIsError: false,
});

export function setTasksFeedback(message: string | null, isError = false): void {
  tasksView.actionMessage = message;
  tasksView.actionIsError = isError;
}

export function setTaskResources(
  budgets: ResourceBudgets,
  cache: CacheStats,
  policy?: BackgroundTaskPolicy,
): void {
  tasksView.budgets = budgets;
  tasksView.cache = cache;
  if (policy) {
    tasksView.policy = policy;
  }
}

export function setBackgroundPolicy(policy: BackgroundTaskPolicy): void {
  tasksView.policy = policy;
}
