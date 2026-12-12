export interface TaskRecord {
  id: string;
  task_type: string;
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
  budgets: ResourceBudgets | null;
  cache: CacheStats | null;
  policy: BackgroundTaskPolicy;
  actionMessage: string | null;
  actionIsError: boolean;
}

export const tasksView = $state<TasksViewState>({
  tasks: [],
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

export function setTasksView(
  tasks: TaskRecord[],
  budgets: ResourceBudgets,
  cache: CacheStats,
  policy?: BackgroundTaskPolicy,
): void {
  tasksView.tasks = tasks;
  tasksView.budgets = budgets;
  tasksView.cache = cache;
  if (policy) {
    tasksView.policy = policy;
  }
}

export function setBackgroundPolicy(policy: BackgroundTaskPolicy): void {
  tasksView.policy = policy;
}
