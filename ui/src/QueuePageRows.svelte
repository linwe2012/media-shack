<script lang="ts">
  import { flushSync, untrack } from 'svelte';
  import { SvelteMap, SvelteSet } from 'svelte/reactivity';
  import { showToast } from './chrome/chrome.svelte';
  import type { QueuePageRow, QueuePageViewState } from './queue-page-types';

  type Props = QueuePageViewState & {
    onToggle: (id: string, checked: boolean) => void;
    onToggleAll: (checked: boolean) => void;
    onSelect: (id: string) => void;
    onAction: (id: string, action: string) => void;
    onBatchAction?: (ids: string[], action: string) => void;
  };

  let props: Props = $props();
  let rows: QueuePageRow[] = $state.raw(untrack(() => props.rows));
  let allChecked = $state(untrack(() => props.allChecked));
  let someChecked = $state(untrack(() => props.someChecked));
  let visibleCols = $state(untrack(() => props.visibleCols));
  let visibleColCount = $derived(3 + (visibleCols.rank ? 1 : 0) + (visibleCols.recipe ? 1 : 0) + (visibleCols.source ? 1 : 0) + (visibleCols.compression ? 1 : 0) + (visibleCols.status ? 1 : 0));
  let hasVisibleRows = $derived(rows.some((row) => row.visible));
  let hasSelectableVisible = $derived(rows.some((row) => row.visible && !row.busy));
  let openMenuRowId = $state<string | null>(null);
  let openMenuTriggerEl: HTMLElement | null = null;
  let ctxMenu = $state<{ x: number; y: number; rowId: string; batchIds: string[] } | null>(null);
  const openLogRowIds = new SvelteSet<string>();
  const inFlightRowActions = new SvelteSet<string>();
  const queueColumnFallback = ['chk', 'rank', 'video', 'recipe', 'source', 'compression', 'status', 'actions'];

  function readColumnOrder(): string[] {
    try {
      const saved: unknown = JSON.parse(localStorage.getItem('ms_queue_col_order') || 'null');
      const order = Array.isArray(saved) ? saved.filter((key): key is string => typeof key === 'string' && queueColumnFallback.includes(key)) : [];
      for (const key of queueColumnFallback) if (!order.includes(key)) order.push(key);
      return order;
    } catch {
      return [...queueColumnFallback];
    }
  }

  function applyColumnOrder(): void {
    if (!table) return;
    const order = readColumnOrder();
    const place = (parent: Element, selector: string) => {
      const nodes = Array.from(parent.querySelectorAll<HTMLElement>(selector));
      const byKey = new Map(nodes.map((node) => [node.dataset.column, node]));
      for (const key of order) {
        const node = byKey.get(key);
        if (node) parent.appendChild(node);
      }
    };
    const header = table.tHead?.rows[0];
    if (header) place(header, ':scope > th[data-column]');
    for (const body of Array.from(table.tBodies)) {
      const row = body.querySelector<HTMLTableRowElement>('tr.tc-row');
      if (row) place(row, ':scope > td[data-column]');
    }
    const colgroup = table.querySelector(':scope > colgroup');
    if (colgroup) {
      const byKey = new Map(Array.from(colgroup.children).map((node) => [((node as HTMLElement).dataset.colKey), node]));
      for (const key of order) {
        const node = byKey.get(key);
        if (node) colgroup.appendChild(node);
      }
    }
  }

  function handleColumnDragStart(event: DragEvent, key: string): void {
    if (key !== 'status') { event.preventDefault(); return; }
    event.dataTransfer?.setData('text/plain', key);
    if (event.dataTransfer) event.dataTransfer.effectAllowed = 'move';
  }

  function handleColumnDrop(event: DragEvent, targetKey: string): void {
    const movingKey = event.dataTransfer?.getData('text/plain');
    if (movingKey !== 'status') return;
    event.preventDefault();
    if (targetKey === movingKey || targetKey === 'chk') return;
    const order = readColumnOrder().filter((key) => key !== movingKey);
    const targetIndex = order.indexOf(targetKey);
    const target = event.currentTarget instanceof HTMLElement ? event.currentTarget : null;
    const after = target ? event.clientX > target.getBoundingClientRect().left + target.getBoundingClientRect().width / 2 : false;
    order.splice(Math.max(0, targetIndex + (after ? 1 : 0)), 0, movingKey);
    try { localStorage.setItem('ms_queue_col_order', JSON.stringify(order)); } catch {}
    applyColumnOrder();
  }

  function triggerRowAction(id: string, action: string): void {
    const key = `${id}::${action}`;
    if (inFlightRowActions.has(key)) return;
    inFlightRowActions.add(key);
    try {
      const result = props.onAction(id, action) as unknown;
      Promise.resolve(result).finally(() => {
        setTimeout(() => inFlightRowActions.delete(key), 180);
      });
    } catch {
      inFlightRowActions.delete(key);
    }
  }
  let master: HTMLInputElement;

  function toggleLogRow(id: string) {
    if (openLogRowIds.has(id)) openLogRowIds.delete(id);
    else openLogRowIds.add(id);
  }

  function copyFfmpegLog(err: NonNullable<QueuePageRow['error']>) {
    const parts = [err.message];
    if (err.command) parts.push(`Command:\n${err.command}`);
    if (err.diagnostics) parts.push(`FFmpeg Log:\n${err.diagnostics}`);
    navigator.clipboard?.writeText(parts.join('\n\n')).then(
      () => showToast('Copied FFmpeg log to clipboard', 'ok'),
      () => showToast('Failed to copy log', 'warn'),
    );
  }
  let table: HTMLTableElement;
  const progressById = new SvelteMap<string, NonNullable<QueuePageRow['progress']>>();
  const compressionById = new SvelteMap<string, QueuePageRow['compression']>();

  $effect(() => { if (master) master.indeterminate = someChecked; });

  export function update(next: QueuePageViewState): void {
    flushSync(() => {
      rows = next.rows; allChecked = next.allChecked; someChecked = next.someChecked; visibleCols = next.visibleCols;
      const ids = new Set<string>();
      for (const row of next.rows) {
        ids.add(row.id);
        if (row.progress) progressById.set(row.id, row.progress);
        else progressById.delete(row.id);
        compressionById.set(row.id, row.compression);
      }
      for (const id of progressById.keys()) if (!ids.has(id)) progressById.delete(id);
      for (const id of compressionById.keys()) if (!ids.has(id)) compressionById.delete(id);
      if (openMenuRowId && !ids.has(openMenuRowId)) closeMenu();
    });
    applyColumnOrder();
  }

  export function updateProgress(id: string, progress: QueuePageRow['progress'], compression: QueuePageRow['compression']): void {
    if (progress) progressById.set(id, progress);
    else progressById.delete(id);
    compressionById.set(id, compression);
  }

  export function updateSelected(id: string | null): void {
    flushSync(() => {
      rows = rows.map((row) => (row.selected === (row.id === id) ? row : { ...row, selected: row.id === id }));
    });
  }

  export function getTable(): HTMLTableElement | null { return table || null; }

  export function scrollToRow(id: string): void {
    if (!table) return;
    const rowEl = table.querySelector<HTMLTableRowElement>(`tr[data-job-id="${CSS.escape(id)}"]`);
    rowEl?.scrollIntoView({ behavior: 'smooth', block: 'center' });
  }

  function closeMenu(): void {
    openMenuRowId = null;
    openMenuTriggerEl = null;
    ctxMenu = null;
  }

  function toggleRowMenu(rowId: string, trigger: HTMLElement): void {
    ctxMenu = null;
    if (openMenuRowId === rowId) {
      closeMenu();
    } else {
      openMenuTriggerEl = trigger;
      openMenuRowId = rowId;
    }
  }

  function openContextMenu(event: MouseEvent, row: QueuePageRow): void {
    event.preventDefault();
    event.stopPropagation();
    openMenuRowId = null;
    openMenuTriggerEl = null;
    const checkedIds = rows.filter((r) => r.visible && r.checked).map((r) => r.id);
    if (checkedIds.length > 1 && checkedIds.includes(row.id)) {
      ctxMenu = { x: event.clientX, y: event.clientY, rowId: row.id, batchIds: checkedIds };
    } else {
      props.onSelect(row.id);
      ctxMenu = { x: event.clientX, y: event.clientY, rowId: row.id, batchIds: [] };
    }
  }

  function positionAtPoint(node: HTMLElement, pt: { x: number; y: number }): void {
    const menuRect = node.getBoundingClientRect();
    const pad = 8;
    let left = pt.x;
    if (left + menuRect.width > window.innerWidth - pad) {
      left = Math.max(pad, window.innerWidth - menuRect.width - pad);
    }
    let top = pt.y;
    if (top + menuRect.height > window.innerHeight - pad) {
      top = Math.max(pad, window.innerHeight - menuRect.height - pad);
    }
    node.style.left = `${Math.round(left)}px`;
    node.style.top = `${Math.round(top)}px`;
  }

  function positionMenu(node: HTMLElement): void {
    const trigger = openMenuTriggerEl;
    if (!trigger) return;
    const rect = trigger.getBoundingClientRect();
    const menuRect = node.getBoundingClientRect();
    const pad = 8;
    let left = rect.right - menuRect.width;
    if (left < pad) left = pad;
    if (left + menuRect.width > window.innerWidth - pad) {
      left = Math.max(pad, window.innerWidth - menuRect.width - pad);
    }
    let top = rect.bottom + 4;
    if (top + menuRect.height > window.innerHeight - pad && rect.top - menuRect.height - 4 >= pad) {
      top = rect.top - menuRect.height - 4;
    } else if (top + menuRect.height > window.innerHeight - pad) {
      top = Math.max(pad, window.innerHeight - menuRect.height - pad);
    }
    node.style.left = `${Math.round(left)}px`;
    node.style.top = `${Math.round(top)}px`;
  }

  $effect(() => {
    if (!openMenuRowId && !ctxMenu) return;
    const onScrollOrResize = () => closeMenu();
    window.addEventListener('scroll', onScrollOrResize, true);
    window.addEventListener('resize', onScrollOrResize);
    return () => {
      window.removeEventListener('scroll', onScrollOrResize, true);
      window.removeEventListener('resize', onScrollOrResize);
    };
  });

  function handleWindowClick(event: MouseEvent): void {
    if (!openMenuRowId && !ctxMenu) return;
    const target = event.target as HTMLElement | null;
    if (target?.closest('.qp-row-menu-wrap, .ms-ctx-menu')) return;
    closeMenu();
  }

  function handleWindowKeydown(event: KeyboardEvent): void {
    if (event.key === 'Escape' && (openMenuRowId || ctxMenu)) closeMenu();
  }
</script>

<svelte:window onclick={handleWindowClick} onkeydown={handleWindowKeydown} />

<table bind:this={table} class="transcode-table tc-fixed qp-table">
  <thead><tr>
    <th class="col-chk" data-column="chk" ondragover={(event) => { if (event.dataTransfer?.types.includes('text/plain')) event.preventDefault(); }} ondrop={(event) => handleColumnDrop(event, 'chk')} onclick={(event) => {
      if (event.target instanceof Element && event.target.closest('input')) return;
      if (master && !master.disabled) props.onToggleAll(!(allChecked || someChecked));
    }}><input id="qp-chk-master" bind:this={master} type="checkbox" checked={allChecked} disabled={!hasSelectableVisible} title={!hasSelectableVisible ? 'No idle visible jobs available to select' : (allChecked || someChecked) ? 'Clear selection' : 'Select all visible jobs'} onchange={(event) => {
      const next = !(allChecked || someChecked);
      event.currentTarget.checked = next;
      props.onToggleAll(next);
    }} /></th>
    {#if visibleCols.rank}<th class="col-th col-rank" data-column="rank" ondragstart={(event) => handleColumnDragStart(event, 'rank')} ondragover={(event) => { if (event.dataTransfer?.types.includes('text/plain')) event.preventDefault(); }} ondrop={(event) => handleColumnDrop(event, 'rank')}>#<span class="col-resize-handle" data-resize-col="rank" title="Drag to resize · Double-click to reset"></span></th>{/if}
    <th class="col-th" data-column="video" ondragstart={(event) => handleColumnDragStart(event, 'video')} ondragover={(event) => { if (event.dataTransfer?.types.includes('text/plain')) event.preventDefault(); }} ondrop={(event) => handleColumnDrop(event, 'video')}>Video<span class="col-resize-handle" data-resize-col="video" title="Drag to resize · Double-click to reset"></span></th>
    {#if visibleCols.recipe}<th class="col-th" data-column="recipe" ondragstart={(event) => handleColumnDragStart(event, 'recipe')} ondragover={(event) => { if (event.dataTransfer?.types.includes('text/plain')) event.preventDefault(); }} ondrop={(event) => handleColumnDrop(event, 'recipe')}>Target Recipe<span class="col-resize-handle" data-resize-col="recipe" title="Drag to resize · Double-click to reset"></span></th>{/if}
    {#if visibleCols.source}<th class="col-th" data-column="source" style="text-align:right;" ondragstart={(event) => handleColumnDragStart(event, 'source')} ondragover={(event) => { if (event.dataTransfer?.types.includes('text/plain')) event.preventDefault(); }} ondrop={(event) => handleColumnDrop(event, 'source')}>Source<span class="col-resize-handle" data-resize-col="source" title="Drag to resize · Double-click to reset"></span></th>{/if}
    {#if visibleCols.compression}<th class="col-th" data-column="compression" ondragstart={(event) => handleColumnDragStart(event, 'compression')} ondragover={(event) => { if (event.dataTransfer?.types.includes('text/plain')) event.preventDefault(); }} ondrop={(event) => handleColumnDrop(event, 'compression')}>Compression &amp; Output<span class="col-resize-handle" data-resize-col="compression" title="Drag to resize · Double-click to reset"></span></th>{/if}
    {#if visibleCols.status}<th class="col-th qp-status-draggable" data-column="status" draggable="true" title="Drag to move this column" ondragstart={(event) => handleColumnDragStart(event, 'status')} ondragover={(event) => { if (event.dataTransfer?.types.includes('text/plain')) event.preventDefault(); }} ondrop={(event) => handleColumnDrop(event, 'status')}>Status<span class="col-resize-handle" data-resize-col="status" title="Drag to resize · Double-click to reset"></span></th>{/if}
    <th class="col-th" data-column="actions" style="text-align:left;" ondragover={(event) => { if (event.dataTransfer?.types.includes('text/plain')) event.preventDefault(); }} ondrop={(event) => handleColumnDrop(event, 'actions')}>Actions<span class="col-resize-handle" data-resize-col="actions" title="Drag to resize · Double-click to reset"></span></th>
  </tr></thead>
  {#each rows as row (row.id)}
    {@const progress = progressById.get(row.id) ?? row.progress}
    {@const compression = compressionById.get(row.id) ?? row.compression}
    <tbody>
      {#if row.visible && row.groupStart}
        <tr class="qp-source-group-heading">
          <td colspan={visibleColCount} title={row.groupPath}>
            <span class="qp-source-group-name truncate">{row.groupLabel}</span>
            <span class="qp-source-group-count tabular-nums">{row.groupSize} {row.groupSize === 1 ? 'output' : 'outputs'}</span>
          </td>
        </tr>
      {/if}
      <tr class="tc-row" class:selected={row.selected} class:qp-row-highlight={Boolean(row.highlighted)} class:menu-open={openMenuRowId === row.id || ctxMenu?.rowId === row.id} hidden={!row.visible} data-job-id={row.id} style="cursor:pointer;" oncontextmenu={(event) => openContextMenu(event, row)} onclick={(event) => {
        if (event.target instanceof Element && event.target.closest('button, input, a, .col-chk, .qp-row-menu-wrap')) return;
        props.onSelect(row.id);
      }}>
        <td class="col-chk" data-column="chk" onclick={(event) => {
          if (event.target instanceof Element && event.target.closest('input')) return;
          if (!row.busy) props.onToggle(row.id, !row.checked);
        }}><input type="checkbox" class="qp-row-chk" checked={row.checked} disabled={row.busy} title={row.busy ? 'Cannot select while job is active' : `Select ${row.name}`} aria-label={`Select ${row.name}`} onchange={(event) => props.onToggle(row.id, event.currentTarget.checked)} /></td>
        {#if visibleCols.rank}<td class="tabular-nums col-rank" data-column="rank"><div class="inline-row" style="gap:2px;"><span class="muted" style="min-width:16px;">{row.rank}</span>
          {#if row.canMoveUp}<button type="button" class="btn btn-ghost btn-sm qp-mv-up" title="Move earlier" aria-label={`Move ${row.name} earlier`} style="padding:0 3px;" onclick={() => props.onAction(row.id, 'move-up')}><svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><line x1="12" y1="19" x2="12" y2="5"/><polyline points="5 12 12 5 19 12"/></svg></button>{/if}
          {#if row.canMoveDown}<button type="button" class="btn btn-ghost btn-sm qp-mv-dn" title="Move later" aria-label={`Move ${row.name} later`} style="padding:0 3px;" onclick={() => props.onAction(row.id, 'move-down')}><svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><line x1="12" y1="5" x2="12" y2="19"/><polyline points="19 12 12 19 5 12"/></svg></button>{/if}
        </div></td>{/if}
        <td class="min-w-0" data-column="video"><div class="inline-row" style="gap:6px;">
          {#if row.sameSourceCount > 1}
            <button
              type="button"
              class="job-status-icon job-same-video-marker"
              class:running={['probing','encoding','verifying','publishing'].includes(row.jobStatus)}
              class:done={row.jobStatus === 'completed'}
              class:failed={['failed','needs_attention'].includes(row.jobStatus)}
              class:paused={['interrupted','canceled'].includes(row.jobStatus)}
              class:is-active={row.sameSourceFilterActive}
              title={row.sameSourceFilterActive
                ? `Showing only this video (${row.sameSourceCount} encodes · ${row.sameSourcePresetCount} ${row.sameSourcePresetCount === 1 ? 'preset' : 'presets'}) — click to show all`
                : `Encoded ${row.sameSourceCount}× in queue (${row.sameSourcePresetCount} ${row.sameSourcePresetCount === 1 ? 'preset' : 'presets'}) — click to filter to this video`}
              aria-label={`Filter queue to ${row.name} (${row.sameSourceCount} encodes)`}
              aria-pressed={row.sameSourceFilterActive}
              onclick={(event) => { event.stopPropagation(); props.onAction(row.id, 'filter-same-video'); }}
            >
              <svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polygon points="12 2 2 7 12 12 22 7 12 2"/><polyline points="2 17 12 22 22 17"/><polyline points="2 12 12 17 22 12"/></svg>
              <span class="tabular-nums">{row.sameSourceCount}</span>
            </button>
          {:else}
            <span class="job-status-icon" class:running={['probing','encoding','verifying','publishing'].includes(row.jobStatus)} class:done={row.jobStatus === 'completed'} class:failed={['failed','needs_attention'].includes(row.jobStatus)} class:paused={['interrupted','canceled'].includes(row.jobStatus)} aria-hidden="true">
              {#if row.jobStatus === 'completed'}<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.3" stroke-linecap="round" stroke-linejoin="round"><path d="M22 11.08V12a10 10 0 1 1-5.93-9.14" /><polyline points="22 4 12 14.01 9 11.01" /></svg>
              {:else if ['failed','needs_attention'].includes(row.jobStatus)}<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10" /><line x1="12" y1="8" x2="12" y2="12" /><line x1="12" y1="16" x2="12.01" y2="16" /></svg>
              {:else if ['probing','encoding','verifying','publishing'].includes(row.jobStatus) && progress}<svg class="ms-spinner" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><path d="M21 12a9 9 0 1 1-6.219-8.56" stroke-linecap="round" /></svg>
              {:else}<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="12" cy="12" r="9" /><polyline points="12 7 12 12 15 14" /></svg>{/if}
            </span>
          {/if}
          <div class="min-w-0" style="flex:1;">
            <div class="truncate"><strong title={row.sourcePath}>{row.name}</strong></div>
            <div class="mono muted truncate" style="font-size:10.5px;">{row.mediaSummary}</div>
          </div>
        </div></td>
        {#if visibleCols.recipe}<td class="min-w-0" data-column="recipe"><div class="truncate">{row.target}</div><div class="mono muted truncate" style="font-size:10.5px;" title={row.destinationPath}>→ {row.destinationName}</div></td>{/if}
        {#if visibleCols.source}<td class="tabular-nums" data-column="source" style="text-align:right;font-weight:600;">{row.sourceSize}</td>{/if}
        {#if visibleCols.compression}<td data-column="compression" data-q-ratio-cell><div class="tabular-nums">
          <div class="truncate" style:font-weight="600" style:color={compression.warn ? 'var(--warn, #f59e0b)' : compression.kind === 'done' ? 'var(--ok)' : compression.kind === 'live' ? 'var(--accent-text)' : compression.kind === 'known' ? 'var(--warn, #f59e0b)' : undefined} title={compression.label}>{compression.label}</div>
          {#if compression.detail}<div class="mono muted truncate" style="font-size:10.5px;" title={compression.detail}>{compression.detail}</div>{/if}
        </div></td>{/if}
        {#if visibleCols.status}<td data-column="status" data-q-status-cell>
          {#if progress}<div class="tabular-nums"><div class="truncate" style="font-size:11px;font-weight:600;color:var(--accent-text);" title={progress.summary}>{progress.summary}</div><div class="progress-track" style="height:5px;margin-top:3px;"><div class="progress-fill" style:width={`${progress.percent}%`}></div></div></div>
          {:else}<span class="badge" class:badge-active={row.statusClass === 'active'} class:badge-ok={row.statusClass === 'ok'} class:badge-warn={row.statusClass === 'warn'} class:badge-err={row.statusClass === 'err'} title={row.status}>{row.status}</span>{/if}
        </td>{/if}
        <td class="col-actions" data-column="actions" style="text-align:left;">
          <div class="qp-actions-slots">
            <div class="qp-act-left">
              {#each row.actions.filter((a) => !a.id.startsWith('replace-') && !a.id.startsWith('jump-replaced:') && a.id !== 'stop' && a.id !== 'reveal-source' && a.id !== 'remove') as action (action.id)}
                {@const actionBusy = inFlightRowActions.has(`${row.id}::${action.id}`)}
                <button type="button" class={action.className} title={actionBusy ? 'Working…' : action.title} aria-label={action.title} disabled={Boolean(action.disabled) || actionBusy} onclick={(event) => { event.stopPropagation(); if (!action.disabled && !actionBusy) triggerRowAction(row.id, action.id); }}>{action.label}</button>
              {/each}
            </div>
            <div class="qp-act-right">
              {#each row.actions.filter((a) => a.id.startsWith('replace-') || a.id.startsWith('jump-replaced:') || a.id === 'stop' || a.id === 'reveal-source' || a.id === 'remove') as action (action.id)}
                {@const actionBusy = inFlightRowActions.has(`${row.id}::${action.id}`)}
                <button type="button" class={action.className} title={actionBusy ? 'Working…' : action.title} aria-label={action.title} disabled={Boolean(action.disabled) || actionBusy} onclick={(event) => { event.stopPropagation(); if (!action.disabled && !actionBusy) triggerRowAction(row.id, action.id); }}>
                  {#if action.id === 'reveal-source'}
                    <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z" /></svg>
                  {:else}{action.label}{/if}
                </button>
              {/each}
            </div>
            <div class="qp-act-menu">
              {#if row.overflowActions && row.overflowActions.length > 0}
                <div class="qp-row-menu-wrap">
                  <button type="button" class="btn btn-sm btn-ghost qp-row-menu-trigger" aria-haspopup="menu" aria-expanded={openMenuRowId === row.id} title="More actions" onclick={(event) => { event.stopPropagation(); toggleRowMenu(row.id, event.currentTarget); }}>⋯</button>
                  {#if openMenuRowId === row.id}
                    <div class="qp-row-menu is-fixed" role="menu" use:positionMenu>
                      {#each row.overflowActions as action (action.id)}
                        <button type="button" role="menuitem" class="qp-row-menu-item" class:is-danger={action.id === 'remove' || action.id === 'delete-output'} title={action.title} onclick={(event) => { event.stopPropagation(); closeMenu(); triggerRowAction(row.id, action.id); }}>{action.label}</button>
                      {/each}
                    </div>
                  {/if}
                </div>
              {/if}
            </div>
          </div>
        </td>
      </tr>
      {#if row.error}{@const logOpen = openLogRowIds.has(row.id)}<tr class="tc-subrow" hidden={!row.visible}><td colspan={visibleColCount}><div class="inline-row" style="justify-content:space-between;gap:8px;flex-wrap:wrap;"><span style:font-size="11.5px" style:color={row.error.isFailed ? 'var(--danger, var(--err))' : 'var(--warn)'}><strong>{row.error.message}</strong></span><div class="inline-row" style="gap:6px;">
        {#if row.error.diagnostics || row.error.command}<button type="button" class="btn btn-sm btn-ghost" onclick={() => toggleLogRow(row.id)}>{logOpen ? 'Hide FFmpeg Log' : 'FFmpeg Log'}</button>{/if}
        {#if row.error.canRetryTolerant}<button type="button" class="btn btn-sm btn-secondary" disabled={inFlightRowActions.has(`${row.id}::retry-tolerant`)} title="Retry omitting -xerror and adding -err_detect ignore_err -fflags +discardcorrupt+genpts" onclick={() => triggerRowAction(row.id, 'retry-tolerant')}>Retry Tolerant</button>{/if}
        {#if row.error.recoverable}<button type="button" class="btn btn-sm btn-secondary" onclick={() => triggerRowAction(row.id, 'open-staged')}>Open Staged Folder</button>{#if row.error.sameCount > 1}<button type="button" class="btn btn-sm btn-secondary" disabled={inFlightRowActions.has(`${row.id}::resolve-same`)} onclick={() => triggerRowAction(row.id, 'resolve-same')}>Resolve All {row.error.sameCount} Same…</button>{/if}{/if}
      </div></div>
      {#if logOpen && (row.error.diagnostics || row.error.command)}
        <div class="tc-error-log-wrap">
          <div class="inline-row" style="justify-content:space-between;gap:8px;margin-bottom:4px;">
            <span class="muted" style="font-size:10.5px;font-weight:600;">FFmpeg Output (last 80 lines)</span>
            <button type="button" class="btn-link" style="font-size:11px;" onclick={() => row.error && copyFfmpegLog(row.error)}>Copy Log</button>
          </div>
          {#if row.error.command}<pre class="mono muted tc-error-log-cmd">{row.error.command}</pre>{/if}
          {#if row.error.diagnostics}<pre class="mono tc-error-log-pre">{row.error.diagnostics}</pre>{/if}
        </div>
      {/if}
      </td></tr>{/if}
    </tbody>
  {/each}
  {#if rows.length > 0 && !hasVisibleRows}
    <tbody>
      <tr>
        <td colspan={visibleColCount}>
          <div class="tc-filter-empty">
            <strong>No queued items match this filter</strong>
            <p class="muted">Switch filter tabs above to view other queued items.</p>
          </div>
        </td>
      </tr>
    </tbody>
  {/if}
</table>

{#if ctxMenu}
  {@const ctxRow = rows.find((r) => r.id === ctxMenu?.rowId)}
  <div class="qp-row-menu is-fixed ms-ctx-menu" role="menu" use:positionAtPoint={{ x: ctxMenu.x, y: ctxMenu.y }}>
    {#if ctxMenu.batchIds.length > 1}
      <div class="muted truncate" style="font-size:10.5px;padding:4px 10px 6px;border-bottom:1px solid var(--border);margin-bottom:3px;font-weight:600;">
        {ctxMenu.batchIds.length} queued jobs selected
      </div>
      <button type="button" role="menuitem" class="qp-row-menu-item" onclick={() => { const ids = ctxMenu!.batchIds; closeMenu(); props.onBatchAction?.(ids, 'batch-retry'); }}>Retry {ctxMenu.batchIds.length} Jobs</button>
      <button type="button" role="menuitem" class="qp-row-menu-item" onclick={() => { const ids = ctxMenu!.batchIds; closeMenu(); props.onBatchAction?.(ids, 'batch-stop'); }}>Stop {ctxMenu.batchIds.length} Jobs</button>
      <button type="button" role="menuitem" class="qp-row-menu-item" onclick={() => { const ids = ctxMenu!.batchIds; closeMenu(); props.onBatchAction?.(ids, 'batch-clear-selection'); }}>Clear Selection</button>
      <button type="button" role="menuitem" class="qp-row-menu-item is-danger" onclick={() => { const ids = ctxMenu!.batchIds; closeMenu(); props.onBatchAction?.(ids, 'batch-remove'); }}>Remove {ctxMenu.batchIds.length} from Queue</button>
    {:else if ctxRow}
      <div class="muted truncate" style="font-size:10.5px;padding:4px 10px 6px;border-bottom:1px solid var(--border);margin-bottom:3px;max-width:240px;" title={ctxRow.name}>
        {ctxRow.name}
      </div>
      {#each ctxRow.actions.filter((a) => a.id !== 'remove') as action (action.id)}
        <button type="button" role="menuitem" class="qp-row-menu-item" disabled={Boolean(action.disabled)} title={action.title} onclick={() => { const id = ctxRow.id; closeMenu(); if (!action.disabled) triggerRowAction(id, action.id); }}>{action.label}</button>
      {/each}
      {#each (ctxRow.overflowActions || []).filter((a) => a.id !== 'remove') as action (action.id)}
        <button type="button" role="menuitem" class="qp-row-menu-item" title={action.title} onclick={() => { const id = ctxRow.id; closeMenu(); triggerRowAction(id, action.id); }}>{action.label}</button>
      {/each}
      {#if ctxRow.sourcePath && !ctxRow.sourcePath.startsWith('mock://')}
        <button type="button" role="menuitem" class="qp-row-menu-item" onclick={() => { const p = ctxRow.sourcePath; closeMenu(); navigator.clipboard?.writeText(p).then(() => showToast('Copied source path', 'ok'), () => showToast('Failed to copy path', 'warn')); }}>Copy Source Path</button>
      {/if}
      {#if ctxRow.destinationPath}
        <button type="button" role="menuitem" class="qp-row-menu-item" onclick={() => { const p = ctxRow.destinationPath; closeMenu(); navigator.clipboard?.writeText(p).then(() => showToast('Copied output path', 'ok'), () => showToast('Failed to copy path', 'warn')); }}>Copy Output Path</button>
      {/if}
      {#if !ctxRow.busy && (ctxRow.actions.some((a) => a.id === 'remove') || (ctxRow.overflowActions || []).some((a) => a.id === 'remove'))}
        <button type="button" role="menuitem" class="qp-row-menu-item is-danger" onclick={() => { const id = ctxRow.id; closeMenu(); triggerRowAction(id, 'remove'); }}>Remove from Queue</button>
      {/if}
    {/if}
  </div>
{/if}
