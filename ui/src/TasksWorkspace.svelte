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
  function fmtMb(mb: number): string {
    return mb >= 1024 ? `${(mb / 1024).toFixed(mb % 1024 === 0 ? 0 : 1)} GB` : `${mb} MB`;
  }
  const activeTasksCount = $derived(
    tasksView.tasks.filter((t) => ['queued', 'running', 'paused'].includes(t.state)).length,
  );
</script>

{#if tasksView.budgets && tasksView.cache}
  <div class="card-panel">
    <div class="inline-row" style="justify-content:space-between;align-items:center;margin-bottom:10px;gap:8px;flex-wrap:wrap;">
      <div>
        <h3 style="margin:0;">Organize Resource Budgets &amp; Cache</h3>
        <div class="muted" style="font-size:11.5px;margin-top:2px;">
          Visual cache: {bytes(tasksView.cache.total_bytes)} / {bytes(tasksView.cache.budget_bytes)} ({tasksView.cache.file_count} files)
        </div>
      </div>
      <label class="toggle-inline" style="font-size:12px;">
        <input
          id="b-throttle"
          type="checkbox"
          bind:checked={tasksView.budgets.throttle_analysis_while_transcoding}
          onchange={() => saveBudgets(tasksView.budgets!)}
        />
        <span>Pause analysis while transcoding</span>
      </label>
    </div>

    <div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(220px,1fr));gap:12px;">
      <label style="display:flex;flex-direction:column;gap:5px;">
        <div class="inline-row" style="justify-content:space-between;font-size:12px;">
          <span>CPU Workers</span>
          <strong class="tabular-nums">{tasksView.budgets.cpu_workers}</strong>
        </div>
        <input
          id="b-cpu"
          type="range"
          min="1"
          max="32"
          step="1"
          bind:value={tasksView.budgets.cpu_workers}
          onchange={() => saveBudgets(tasksView.budgets!)}
        />
        <span class="muted" style="font-size:10.5px;">Duplicate scan &amp; catalog analysis threads</span>
      </label>

      <label style="display:flex;flex-direction:column;gap:5px;">
        <div class="inline-row" style="justify-content:space-between;font-size:12px;">
          <span>Disk I/O Concurrency</span>
          <strong class="tabular-nums">{tasksView.budgets.disk_io_concurrency}</strong>
        </div>
        <input
          id="b-io"
          type="range"
          min="1"
          max="8"
          step="1"
          bind:value={tasksView.budgets.disk_io_concurrency}
          onchange={() => saveBudgets(tasksView.budgets!)}
        />
        <span class="muted" style="font-size:10.5px;">Parallel folder scans &amp; integrity checks</span>
      </label>

      <label style="display:flex;flex-direction:column;gap:5px;">
        <div class="inline-row" style="justify-content:space-between;font-size:12px;">
          <span>Analysis Cache Budget</span>
          <strong class="tabular-nums">{fmtMb(tasksView.budgets.cache_max_mb)}</strong>
        </div>
        <input
          id="b-cache"
          type="range"
          min="256"
          max="16384"
          step="256"
          bind:value={tasksView.budgets.cache_max_mb}
          onchange={() => saveBudgets(tasksView.budgets!)}
        />
        <span class="muted" style="font-size:10.5px;">Max disk space for sampled visual frames</span>
      </label>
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
