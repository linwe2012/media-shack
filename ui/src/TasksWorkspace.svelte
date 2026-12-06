<script lang="ts">
  import { tasksView } from './tasks-view.svelte';
  import type { ResourceBudgets } from './tasks-view.svelte';

  function emit(name: string, detail?: Record<string, unknown>): void {
    window.dispatchEvent(new CustomEvent(name, { detail }));
  }
  function saveBudgets(budgets: ResourceBudgets): void {
    emit('ms-tasks-save-budgets', { budgets: { ...budgets } });
  }
  function bytes(value: number): string {
    if (value === 0) return '0 B';
    const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB'];
    let amount = value; let unit = 0;
    while (amount >= 1024 && unit < units.length - 1) { amount /= 1024; unit += 1; }
    return `${amount.toFixed(unit === 0 ? 0 : amount >= 100 ? 1 : 2)} ${units[unit]}`;
  }
  const activeTasksCount = $derived(
    tasksView.tasks.filter((t) => ['queued', 'running', 'paused'].includes(t.state)).length,
  );
</script>

{#if tasksView.budgets && tasksView.cache}
  <div class="card-panel">
    <h3>Resource Budgets &amp; Cache ({bytes(tasksView.cache.total_bytes)} / {bytes(tasksView.cache.budget_bytes)}, {tasksView.cache.file_count} files)</h3>
    <div class="compact-filter-row">
      <label>CPU Workers <input id="b-cpu" type="number" bind:value={tasksView.budgets.cpu_workers} style="width:60px" /></label>
      <label>GPU Slots <input id="b-gpu" type="number" bind:value={tasksView.budgets.gpu_concurrency} style="width:60px" /></label>
      <label>Disk I/O <input id="b-io" type="number" bind:value={tasksView.budgets.disk_io_concurrency} style="width:60px" /></label>
      <label>Max FFmpeg <input id="b-ff" type="number" bind:value={tasksView.budgets.max_ffmpeg_processes} style="width:60px" /></label>
      <label>Memory MB <input id="b-mem" type="number" bind:value={tasksView.budgets.memory_limit_mb} style="width:80px" /></label>
      <label>Cache MB <input id="b-cache" type="number" bind:value={tasksView.budgets.cache_max_mb} style="width:80px" /></label>
      <label class="toggle-inline"><input id="b-throttle" type="checkbox" bind:checked={tasksView.budgets.throttle_analysis_while_transcoding} /><span>Throttle analysis while transcoding</span></label>
      <button id="btn-save-budgets" class="btn btn-primary btn-sm" type="button" onclick={() => saveBudgets(tasksView.budgets!)}>Save Budgets</button>
    </div>
  </div>
  <div class="card-panel">
    <div class="inline-row" style="justify-content:space-between;align-items:center;margin-bottom:8px;">
      <h3 style="margin:0;">Background Tasks</h3>
      {#if activeTasksCount > 0}
        <button id="btn-stop-all-tasks" class="btn btn-danger-outline btn-sm" type="button" onclick={() => emit('ms-task-cancel-all')}>Stop All ({activeTasksCount})</button>
      {/if}
    </div>
    {#if tasksView.tasks.length === 0}
      <div class="muted" style="font-size:12px;padding:8px 0;">No background tasks running or queued.</div>
    {:else}
      <table class="table-simple">
        <thead><tr><th>Task</th><th>Category</th><th>Priority</th><th>State</th><th>Progress / Throughput</th><th>Controls</th></tr></thead>
        <tbody>
          {#each tasksView.tasks as task (task.id)}
            {@const isStoppable = ['queued', 'running', 'paused'].includes(task.state)}
            <tr>
              <td>{task.task_type}</td>
              <td>{task.category} ({task.resource_kind})</td>
              <td>{task.priority}</td>
              <td><strong>{task.state}</strong>{#if task.error_message}<div class="muted">{task.error_message}</div>{/if}</td>
              <td>{Math.round(task.progress_pct)}% {#if task.throughput_label}· {task.throughput_label}{/if}</td>
              <td>
                {#if isStoppable}
                  {#if task.state === 'paused'}
                    <button class="btn btn-ghost btn-sm" data-tresume={task.id} type="button" onclick={() => emit('ms-task-resume', { taskId: task.id })}>Resume</button>
                  {:else}
                    <button class="btn btn-ghost btn-sm" data-tpause={task.id} type="button" onclick={() => emit('ms-task-pause', { taskId: task.id })}>Pause</button>
                  {/if}
                  <button class="btn btn-danger-outline btn-sm" data-tcancel={task.id} type="button" onclick={() => emit('ms-task-cancel', { taskId: task.id })}>Stop</button>
                {/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
  </div>
{:else}
  <div class="muted">Loading tasks and resource budgets…</div>
{/if}
