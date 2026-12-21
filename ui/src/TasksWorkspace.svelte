<script lang="ts">
  import { tasksView, taskName, canControlTask, isLiveTask, isPreviewConversion, taskPercent } from './tasks-view.svelte';
  import type { ResourceBudgets } from './tasks-view.svelte';
  import { emitAppEvent as emit } from './chrome/events';
  import { Slider, SwitchRow, type SliderPreset } from './primitives';

  const CPU_PRESETS: SliderPreset[] = [
    { value: 1, label: '1' },
    { value: 4, label: '4' },
    { value: 8, label: '8' },
    { value: 16, label: '16' },
    { value: 32, label: '32' },
  ];
  const IO_PRESETS: SliderPreset[] = [
    { value: 1, label: '1' },
    { value: 2, label: '2' },
    { value: 4, label: '4' },
    { value: 8, label: '8' },
  ];
  const CACHE_PRESETS: SliderPreset[] = [
    { value: 256, label: '256M' },
    { value: 1024, label: '1G' },
    { value: 4096, label: '4G' },
    { value: 8192, label: '8G' },
    { value: 16384, label: '16G' },
  ];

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
      <SwitchRow
        id="b-throttle"
        variant="row"
        title="Pause analysis while transcoding"
        checked={tasksView.budgets.throttle_analysis_while_transcoding}
        onchange={(checked) => {
          tasksView.budgets!.throttle_analysis_while_transcoding = checked;
          saveBudgets(tasksView.budgets!);
        }}
      />
    </div>

    <div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(220px,1fr));gap:12px;">
      <div style="display:flex;flex-direction:column;gap:5px;">
        <Slider
          id="b-cpu"
          label="CPU Workers"
          valueDisplay={String(tasksView.budgets.cpu_workers)}
          scale="piecewise"
          min={1}
          max={32}
          step={1}
          value={tasksView.budgets.cpu_workers}
          presets={CPU_PRESETS}
          oninput={(v) => { tasksView.budgets!.cpu_workers = v; }}
          onchange={(v) => { tasksView.budgets!.cpu_workers = v; saveBudgets(tasksView.budgets!); }}
        />
        <span class="muted" style="font-size:10.5px;">Duplicate scan &amp; catalog analysis threads</span>
      </div>

      <div style="display:flex;flex-direction:column;gap:5px;">
        <Slider
          id="b-io"
          label="Disk I/O Concurrency"
          valueDisplay={String(tasksView.budgets.disk_io_concurrency)}
          scale="linear"
          min={1}
          max={8}
          step={1}
          value={tasksView.budgets.disk_io_concurrency}
          presets={IO_PRESETS}
          oninput={(v) => { tasksView.budgets!.disk_io_concurrency = v; }}
          onchange={(v) => { tasksView.budgets!.disk_io_concurrency = v; saveBudgets(tasksView.budgets!); }}
        />
        <span class="muted" style="font-size:10.5px;">Parallel folder scans &amp; integrity checks</span>
      </div>

      <div style="display:flex;flex-direction:column;gap:5px;">
        <Slider
          id="b-cache"
          label="Analysis Cache Budget"
          valueDisplay={fmtMb(tasksView.budgets.cache_max_mb)}
          scale="piecewise"
          min={256}
          max={16384}
          step={256}
          value={tasksView.budgets.cache_max_mb}
          presets={CACHE_PRESETS}
          oninput={(v) => { tasksView.budgets!.cache_max_mb = v; }}
          onchange={(v) => { tasksView.budgets!.cache_max_mb = v; saveBudgets(tasksView.budgets!); }}
        />
        <span class="muted" style="font-size:10.5px;">Max disk space for sampled visual frames</span>
      </div>
    </div>
  </div>
  <div class="card-panel">
    <div class="inline-row" style="justify-content:space-between;align-items:center;margin-bottom:8px;">
      <h3 style="margin:0;">Background Tasks</h3>
      {#if activeTasksCount > 0}
        <button id="btn-stop-all-tasks" class="btn btn-danger-outline btn-sm" type="button" onclick={() => emit('ms-task-cancel-all')}>Stop tasks ({activeTasksCount})</button>
      {/if}
    </div>
    {#if tasksView.refreshError}
      <div role="alert">{tasksView.refreshError}</div>
    {:else if !tasksView.loaded}
      <div role="status">Loading tasks…</div>
    {/if}
    {#if !tasksView.refreshError && tasksView.loaded && tasksView.tasks.length === 0}
      <div class="muted" style="font-size:12px;padding:8px 0;">No background tasks running or queued.</div>
    {:else if tasksView.tasks.length}
      <table class="table-simple">
        <thead><tr><th>Task</th><th>Category</th><th>Priority</th><th>State</th><th>Progress / Throughput</th><th>Controls</th></tr></thead>
        <tbody>
          {#each tasksView.tasks as task (task.id)}
            {@const isStoppable = canControlTask(task)}
            {@const percent = taskPercent(task)}
            {@const isRecoverable = ['failed', 'partial', 'interrupted', 'canceled'].includes(task.state)}
            {@const isErrorState = ['failed', 'partial', 'interrupted'].includes(task.state)}
            {@const detail = taskDetailMessage(task)}
            <tr data-task-row={task.id} data-task-state={task.state}>
              <td>{taskName(task)}</td>
              <td>{isPreviewConversion(task) ? 'Cached previews' : task.category.replaceAll('_', ' ')}</td>
              <td>{task.priority}</td>
              <td>
                <strong style={isErrorState ? 'color:var(--err);' : ''}>{task.state}</strong>
                {#if detail}<div style={isErrorState ? 'color:var(--err);font-size:11.5px;' : 'font-size:11.5px;'} class:muted={!isErrorState}>{detail}</div>{/if}
              </td>
              <td data-task-result>{#if percent !== null}{percent}%{/if}{#if task.throughput_label && !isRecoverable}{percent !== null ? ' · ' : ''}{task.throughput_label}{/if}</td>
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
