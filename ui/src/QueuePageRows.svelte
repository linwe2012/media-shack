<script lang="ts">
  import { flushSync, untrack } from 'svelte';
  import { SvelteMap } from 'svelte/reactivity';
  import type { QueuePageRow, QueuePageViewState } from './queue-page-types';

  type Props = QueuePageViewState & {
    onToggle: (id: string, checked: boolean) => void;
    onToggleAll: (checked: boolean) => void;
    onAction: (id: string, action: string) => void;
  };

  let props: Props = $props();
  let rows: QueuePageRow[] = $state.raw(untrack(() => props.rows));
  let allChecked = $state(untrack(() => props.allChecked));
  let someChecked = $state(untrack(() => props.someChecked));
  let master: HTMLInputElement;
  let table: HTMLTableElement;
  const progressById = new SvelteMap<string, NonNullable<QueuePageRow['progress']>>();
  const compressionById = new SvelteMap<string, QueuePageRow['compression']>();

  $effect(() => { if (master) master.indeterminate = someChecked; });

  export function update(next: QueuePageViewState): void {
    flushSync(() => {
      rows = next.rows; allChecked = next.allChecked; someChecked = next.someChecked;
      const ids = new Set<string>();
      for (const row of next.rows) {
        ids.add(row.id);
        if (row.progress) progressById.set(row.id, row.progress);
        else progressById.delete(row.id);
        compressionById.set(row.id, row.compression);
      }
      for (const id of progressById.keys()) if (!ids.has(id)) progressById.delete(id);
      for (const id of compressionById.keys()) if (!ids.has(id)) compressionById.delete(id);
    });
  }

  export function updateProgress(id: string, progress: QueuePageRow['progress'], compression: QueuePageRow['compression']): void {
    if (progress) progressById.set(id, progress);
    else progressById.delete(id);
    compressionById.set(id, compression);
  }

  export function getTable(): HTMLTableElement | null { return table || null; }
</script>

<table bind:this={table} class="transcode-table tc-fixed">
  <thead><tr>
    <th style="width:34px;"><input id="qp-chk-master" bind:this={master} type="checkbox" checked={allChecked} disabled={!rows.some((row) => row.visible && !row.busy)} title="Toggle all removable visible jobs" onchange={(event) => props.onToggleAll(event.currentTarget.checked)} /></th>
    <th class="col-th" style="width:76px;">#<span class="col-resize-handle" data-resize-col="rank" title="Drag to resize · Double-click to reset"></span></th>
    <th class="col-th">Video &amp; Tab<span class="col-resize-handle" data-resize-col="video" title="Drag to resize · Double-click to reset"></span></th>
    <th class="col-th">Target Recipe<span class="col-resize-handle" data-resize-col="recipe" title="Drag to resize · Double-click to reset"></span></th>
    <th class="col-th" style="text-align:right;">Source<span class="col-resize-handle" data-resize-col="source" title="Drag to resize · Double-click to reset"></span></th>
    <th class="col-th">Compression &amp; Output<span class="col-resize-handle" data-resize-col="compression" title="Drag to resize · Double-click to reset"></span></th>
    <th class="col-th">Queue Status<span class="col-resize-handle" data-resize-col="status" title="Drag to resize · Double-click to reset"></span></th>
    <th class="col-th" style="text-align:right;">Actions<span class="col-resize-handle" data-resize-col="actions" title="Drag to resize · Double-click to reset"></span></th>
  </tr></thead>
  {#each rows as row (row.id)}
    {@const progress = progressById.get(row.id) ?? row.progress}
    {@const compression = compressionById.get(row.id) ?? row.compression}
    <tbody>
      <tr class="tc-row" hidden={!row.visible} data-job-id={row.id}>
        <td><input type="checkbox" class="qp-row-chk" checked={row.checked} disabled={row.busy} aria-label={`Select ${row.name}`} onchange={(event) => props.onToggle(row.id, event.currentTarget.checked)} /></td>
        <td class="tabular-nums"><div class="inline-row" style="gap:3px;"><span class="muted" style="min-width:18px;">{row.rank}</span>
          {#if row.canMoveUp}<button type="button" class="btn btn-ghost btn-sm qp-mv-up" title="Move earlier" style="padding:0 4px;" onclick={() => props.onAction(row.id, 'move-up')}>↑</button>{/if}
          {#if row.canMoveDown}<button type="button" class="btn btn-ghost btn-sm qp-mv-dn" title="Move later" style="padding:0 4px;" onclick={() => props.onAction(row.id, 'move-down')}>↓</button>{/if}
        </div></td>
        <td class="min-w-0" style="max-width:300px;"><div class="inline-row" style="gap:6px;">
          <span class="job-status-icon" class:running={['encoding','verifying','publishing'].includes(row.status)} class:done={row.status === 'completed'} class:failed={['failed','needs_attention'].includes(row.status)} class:paused={['interrupted','canceled'].includes(row.status)}>{row.status === 'completed' ? '✓' : ['failed','needs_attention'].includes(row.status) ? '!' : ['encoding','verifying','publishing'].includes(row.status) ? '◌' : '◷'}</span>
          <div class="min-w-0" style="flex:1;"><div class="inline-row" style="gap:6px;flex-wrap:wrap;"><strong class="truncate" title={row.sourcePath}>{row.name}</strong>{#if row.queueName}<span class="badge">{row.queueName}</span>{/if}</div>
            <div class="mono muted truncate" style="font-size:10.5px;">{row.mediaSummary}</div></div>
        </div></td>
        <td class="min-w-0" style="max-width:220px;"><div>{row.target}</div><div class="mono muted truncate" style="font-size:10.5px;" title={row.destinationPath}>→ {row.destinationName}</div></td>
        <td class="tabular-nums" style="text-align:right;font-weight:600;">{row.sourceSize}</td>
        <td data-q-ratio-cell><div class="tabular-nums">
          <div style:font-weight="600" style:color={compression.kind === 'done' ? 'var(--ok)' : compression.kind === 'live' ? 'var(--accent-text)' : compression.kind === 'known' ? 'var(--warn, #f59e0b)' : undefined}>{compression.label}</div>
          {#if compression.detail}<div class="mono muted" style="font-size:10.5px;">{compression.detail}</div>{/if}
        </div></td>
        <td data-q-status-cell>
          {#if progress}<div class="tabular-nums" style:min-width="210px;"><div style="font-size:11px;font-weight:600;color:var(--accent-text);">{progress.summary}</div><div class="progress-track" style="height:5px;margin-top:3px;"><div class="progress-fill" style:width={`${progress.percent}%`}></div></div></div>
          {:else}<span class="badge" class:badge-active={row.statusClass === 'active'} class:badge-ok={row.statusClass === 'ok'} class:badge-warn={row.statusClass === 'warn'} class:badge-err={row.statusClass === 'err'}>{row.status}</span>{/if}
        </td>
        <td style="text-align:right;"><div class="inline-row" style="justify-content:flex-end;gap:4px;">
          {#each row.actions as action (action.id)}<button type="button" class={action.className} title={action.title} onclick={() => props.onAction(row.id, action.id)}>{action.label}</button>{/each}
        </div></td>
      </tr>
      {#if row.error}<tr class="tc-subrow"><td colspan="8"><div class="inline-row" style="justify-content:space-between;gap:8px;flex-wrap:wrap;"><span style="font-size:11.5px;color:var(--warn);"><strong>{row.error.message}</strong></span><div class="inline-row" style="gap:6px;">
        {#if row.error.recoverable}<button type="button" class="btn btn-sm btn-secondary" onclick={() => props.onAction(row.id, 'open-staged')}>Open Staged Folder</button>{#if row.error.sameCount > 1}<button type="button" class="btn btn-sm btn-primary" onclick={() => props.onAction(row.id, 'resolve-same')}>Resolve All {row.error.sameCount} Same…</button>{/if}{/if}
      </div></div></td></tr>{/if}
    </tbody>
  {/each}
</table>
