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

export interface CacheStats { total_bytes: number; budget_bytes: number; file_count: number; }
export interface TasksViewState { tasks: TaskRecord[]; budgets: ResourceBudgets | null; cache: CacheStats | null; }

export const tasksView = $state<TasksViewState>({ tasks: [], budgets: null, cache: null });

export function setTasksView(tasks: TaskRecord[], budgets: ResourceBudgets, cache: CacheStats): void {
  tasksView.tasks = tasks;
  tasksView.budgets = budgets;
  tasksView.cache = cache;
}
