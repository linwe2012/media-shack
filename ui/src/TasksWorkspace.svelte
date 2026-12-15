<script lang="ts">
  import { tasksView, taskName, canControlTask, isLiveTask, isPreviewConversion, taskPercent } from './tasks-view.svelte';
  import type { ResourceBudgets } from './tasks-view.svelte';
  import { emitAppEvent as emit } from './chrome/events';

  function saveBudgets(budgets: ResourceBudgets): void {
    emit('ms-tasks-save-budgets', { budgets: { ...budgets } });
  }
  import { formatBytesBinary as bytes } from './format-media';
  function fmtMb(mb: number): string {
    return mb >= 1024 ? `${(mb / 1024).toFixed(mb % 1024 === 0 ? 0 : 1)} GB` : `${mb} MB`;
  }
  const activeTasksCount = $derived(
    tasksView.tasks.filter(canControlTask).length,
  );

  function recoveryWorkspaceFor(task: { task_type: string; category: string }): string {
    if (task.task_type === 'cache_encryption_migration') return 'Settings → Cache Management';
    const tt = task.task_type.toLowerCase();
    const cat = task.category.toLowerCase();
    if (tt.includes('duplicate') || cat === 'duplicates') return 'Duplicates';
    if (tt.includes('scan_library') || cat === 'scan' || cat === 'catalog') return 'Library';
    if (tt.includes('ocr') || cat === 'ocr' || tt.includes('semantic') || tt.includes('face')) return 'Organize';
    if (tt.includes('repair') || cat === 'repair') return 'Repair';
    if (tt.includes('integrity') || cat === 'integrity') return 'Integrity';
    return 'its workspace';
  }

  function taskDetailMessage(task: { state: string; error_message: string | null }): string | null {
    if (task.error_message) return task.error_message;
    if (task.state === 'failed') return 'Task failed — no details recorded.';
    if (task.state === 'interrupted') return 'Interrupted before completion — re-run from its workspace.';
    if (task.state === 'canceled') return 'Canceled before completion.';
    return null;
  }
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
        <button id="btn-stop-all-tasks" class="btn btn-danger-outline btn-sm" type="button" onclick={() => emit('ms-task-cancel-all')}>Stop tasks ({activeTasksCount})</button>
      {/if}
    </div>
    {#if tasksView.actionMessage}
      <div
        role="status"
        style={`font-size:12px;margin-bottom:8px;padding:6px 10px;border-radius:6px;border:1px solid ${tasksView.actionIsError ? 'var(--err)' : 'var(--border)'};color:${tasksView.actionIsError ? 'var(--err)' : 'var(--text)'};`}
      >{tasksView.actionMessage}</div>
    {/if}
    {#if tasksView.tasks.length === 0}
      <div class="muted" style="font-size:12px;padding:8px 0;">No background tasks running or queued.</div>
    {:else}
      <table class="table-simple">
        <thead><tr><th>Task</th><th>Category</th><th>Priority</th><th>State</th><th>Progress / Throughput</th><th>Controls</th></tr></thead>
        <tbody>
          {#each tasksView.tasks as task (task.id)}
            {@const isStoppable = canControlTask(task)}
            {@const percent = taskPercent(task)}
            {@const isRecoverable = ['failed', 'partial', 'interrupted', 'canceled'].includes(task.state)}
            {@const isErrorState = ['failed', 'partial', 'interrupted'].includes(task.state)}
            {@const detail = taskDetailMessage(task)}
            <tr>
              <td>{taskName(task)}</td>
              <td>{isPreviewConversion(task) ? 'Cached previews' : task.category.replaceAll('_', ' ')}</td>
              <td>{task.priority}</td>
              <td>
                <strong style={isErrorState ? 'color:var(--err);' : ''}>{task.state}</strong>
                {#if detail}<div style={isErrorState ? 'color:var(--err);font-size:11.5px;' : 'font-size:11.5px;'} class:muted={!isErrorState}>{detail}</div>{/if}
              </td>
              <td>{#if percent !== null}{percent}%{/if}{#if task.throughput_label && !isRecoverable}{percent !== null ? ' · ' : ''}{task.throughput_label}{/if}</td>
              <td>
                {#if isStoppable}
                  {#if task.state === 'paused'}
                    <button class="btn btn-ghost btn-sm" data-tresume={task.id} type="button" title="Resume paused task" onclick={() => emit('ms-task-resume', { taskId: task.id })}>Resume</button>
                  {:else}
                    <button class="btn btn-ghost btn-sm" data-tpause={task.id} type="button" title="Pause task" onclick={() => emit('ms-task-pause', { taskId: task.id })}>Pause</button>
                  {/if}
                  <button class="btn btn-danger-outline btn-sm" data-tcancel={task.id} type="button" title="Stop and cancel task" onclick={() => emit('ms-task-cancel', { taskId: task.id })}>Stop</button>
                {:else if isLiveTask(task)}
                  <span class="muted">Cannot stop after launch</span>
                {:else if isRecoverable}
                  <span class="muted" style="font-size:11.5px;">Re-run in {recoveryWorkspaceFor(task)}</span>
                {:else}
                  <span class="muted" style="font-size:11.5px;">Done</span>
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
