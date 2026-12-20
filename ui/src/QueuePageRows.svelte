<script lang="ts">
  import { setTablePreference, tablePreference } from "./table-views";
  import { contextMenuKey, contextMenuPoint, navigateRowMenu, positionElementBelowTrigger, restoreMenuFocus, viewportContextMenu, type ContextMenuPoint } from './components/queue-row-menu';
  import { flushSync, untrack } from 'svelte';
  import { SvelteMap, SvelteSet } from 'svelte/reactivity';
  import { showToast } from './chrome/chrome.svelte';
  import { queueInlineActions } from './encode/row-actions';
  import ProgressBar from './components/ProgressBar.svelte';
  import QueueRowActionMenu from './components/QueueRowActionMenu.svelte';
  import type { QueuePageGroupSummary, QueuePageRow, QueuePageViewState } from './queue-page-types';

  type Props = QueuePageViewState & {
    onToggle: (id: string, checked: boolean) => void;
    onToggleAll: (checked: boolean) => void;
    onSelect: (id: string) => void;
    onAction: (id: string, action: string) => void;
    onBatchAction?: (ids: string[], action: string) => void;
  };

  type DisplayChunk =
    | { type: 'single'; key: string; row: QueuePageRow }
    | { type: 'group'; key: string; summary: QueuePageGroupSummary; rows: QueuePageRow[] };

  let props: Props = $props();
  let rows: QueuePageRow[] = $state.raw(untrack(() => props.rows));
  let allChecked = $state(untrack(() => props.allChecked));
  let someChecked = $state(untrack(() => props.someChecked));
  let visibleCols = $state(untrack(() => props.visibleCols));
  let visibleColCount = $derived(3 + (visibleCols.rank ? 1 : 0) + (visibleCols.recipe ? 1 : 0) + (visibleCols.source ? 1 : 0) + (visibleCols.compression ? 1 : 0) + (visibleCols.bitrate ? 1 : 0) + (visibleCols.status ? 1 : 0));
  let hasVisibleRows = $derived(rows.some((row) => row.visible));
  let hasSelectableVisible = $derived(rows.some((row) => row.visible && !row.busy));
  let actionWidth = $state(204);
  let openMenuRowId = $state<string | null>(null);
  let openMenuTriggerEl: HTMLElement | null = null;
  let ctxMenu = $state<{ point: ContextMenuPoint; rowId: string; batchIds: string[] } | null>(null);
  let draggingRowId = $state<string | null>(null);
  let dragTarget = $state<{ id: string; before: boolean } | null>(null);
  let dragGhost = $state<{ label: string; x: number; y: number } | null>(null);
  let pointerDrag: {
    pointerId: number;
    rowId: string;
    label: string;
    startX: number;
    startY: number;
    fromRankCell: boolean;
    initialRows: QueuePageRow[];
    initialWaitingIds: string[];
    orderChanged: boolean;
    active: boolean;
  } | null = null;
  let suppressNextRankClick = false;

  function isRowReorderable(row: QueuePageRow): boolean {
    return row.canMoveUp || row.canMoveDown;
  }

  function clearRowDrag(): void {
    pointerDrag = null;
    draggingRowId = null;
    dragTarget = null;
    dragGhost = null;
  }

  function reorderRowsLive(sourceId: string, targetId: string, placeBefore: boolean): boolean {
    const waiting = rows.filter((r) => isRowReorderable(r)).map((r) => r.id);
    if (!waiting.includes(sourceId) || !waiting.includes(targetId)) return false;
    const nextWaiting = waiting.filter((id) => id !== sourceId);
    const targetIdx = nextWaiting.indexOf(targetId);
    if (targetIdx < 0) return false;
    nextWaiting.splice(placeBefore ? targetIdx : targetIdx + 1, 0, sourceId);
    if (nextWaiting.every((id, i) => id === waiting[i])) return false;
    const byId = new Map(rows.map((r) => [r.id, r]));
    const waitingSet = new Set(waiting);
    let cursor = 0;
    const reordered = rows.map((r) => (waitingSet.has(r.id) ? (byId.get(nextWaiting[cursor++]) ?? r) : r));
    let wPos = 0;
    const wTotal = nextWaiting.length;
    const nextRows = reordered.map((r, idx) => {
      const rank = idx + 1;
      if (!waitingSet.has(r.id)) return r.rank === rank ? r : { ...r, rank };
      const canMoveUp = wPos > 0;
      const canMoveDown = wPos + 1 < wTotal;
      wPos += 1;
      return { ...r, rank, canMoveUp, canMoveDown };
    });
    flushSync(() => {
      rows = nextRows;
    });
    return true;
  }

  function findDropTarget(clientX: number, clientY: number, sourceId: string): { id: string; before: boolean } | null {
    const hit = document.elementFromPoint(clientX, clientY);
    const tr = hit instanceof Element ? hit.closest<HTMLTableRowElement>('tr[data-job-id]') : null;
    if (!tr || (table && !table.contains(tr))) return null;
    const targetId = tr.dataset.jobId || '';
    if (!targetId || targetId === sourceId) return null;
    const targetRow = rows.find((r) => r.id === targetId && r.visible);
    if (!targetRow || !isRowReorderable(targetRow)) return null;
    const rect = tr.getBoundingClientRect();
    return { id: targetId, before: clientY < rect.top + rect.height / 2 };
  }

  function startQueueRowDrag(event: PointerEvent, row: QueuePageRow, fromRankCell: boolean): void {
    if (event.button !== 0 || !isRowReorderable(row)) return;
    if (!fromRankCell && event.target instanceof Element) {
      if (event.target.closest('button, input, a, .col-chk, .qp-row-menu-wrap, .qp-merged-video-cell, .tc-error-msg, .tc-tolerant-advice, .tc-error-log-wrap')) {
        return;
      }
    }
    suppressNextRankClick = false;
    pointerDrag = {
      pointerId: event.pointerId,
      rowId: row.id,
      label: `#${row.rank} ${row.name}`,
      startX: event.clientX,
      startY: event.clientY,
      fromRankCell,
      initialRows: rows,
      initialWaitingIds: rows.filter((r) => isRowReorderable(r)).map((r) => r.id),
      orderChanged: false,
      active: false,
    };
  }

  function onRankPointerDown(event: PointerEvent, row: QueuePageRow): void {
    event.stopPropagation();
    startQueueRowDrag(event, row, true);
  }

  function onRowPointerDown(event: PointerEvent, row: QueuePageRow): void {
    startQueueRowDrag(event, row, false);
  }

  function onWindowPointerMove(event: PointerEvent): void {
    if (!pointerDrag || event.pointerId !== pointerDrag.pointerId) return;
    const dx = event.clientX - pointerDrag.startX;
    const dy = event.clientY - pointerDrag.startY;
    if (!pointerDrag.active) {
      if (pointerDrag.fromRankCell) {
        if (Math.hypot(dx, dy) < 5) return;
      } else {
        // Allow horizontal text selection on copyable filenames; start row drag on vertical intent.
        if (Math.abs(dx) > 10 && Math.abs(dx) > Math.abs(dy) * 1.4) {
          clearRowDrag();
          return;
        }
        if (Math.abs(dy) < 6 || Math.abs(dy) <= Math.abs(dx) * 1.1) return;
      }
      pointerDrag.active = true;
      suppressNextRankClick = true;
      draggingRowId = pointerDrag.rowId;
      window.getSelection()?.removeAllRanges();
    }
    event.preventDefault();
    dragGhost = { label: pointerDrag.label, x: event.clientX + 14, y: event.clientY + 10 };
    const nextTarget = findDropTarget(event.clientX, event.clientY, pointerDrag.rowId);
    if (nextTarget && reorderRowsLive(pointerDrag.rowId, nextTarget.id, nextTarget.before)) {
      pointerDrag.orderChanged = true;
      dragTarget = null;
    }
  }

  function onWindowPointerUp(event: PointerEvent): void {
    if (!pointerDrag || event.pointerId !== pointerDrag.pointerId) return;
    const state = pointerDrag;
    const finalWaitingIds = rows.filter((r) => isRowReorderable(r)).map((r) => r.id);
    clearRowDrag();
    if (state.active) {
      // Clear suppression on the next tick if no click event fires (e.g. released off-button).
      queueMicrotask(() => { suppressNextRankClick = false; });
      if (
        state.orderChanged &&
        finalWaitingIds.some((id, i) => id !== state.initialWaitingIds[i])
      ) {
        props.onAction(state.rowId, `reorder-waiting:${JSON.stringify(finalWaitingIds)}`);
      }
    }
  }

  function onWindowPointerCancel(event: PointerEvent): void {
    if (!pointerDrag || event.pointerId !== pointerDrag.pointerId) return;
    const state = pointerDrag;
    clearRowDrag();
    suppressNextRankClick = false;
    if (state.orderChanged) {
      flushSync(() => { rows = state.initialRows; });
    }
  }

  function onRankClickCapture(event: MouseEvent): void {
    if (!suppressNextRankClick) return;
    suppressNextRankClick = false;
    event.preventDefault();
    event.stopPropagation();
  }
  const queueId = untrack(() => props.queueId);
  const openLogRowIds = untrack(() => props.rowsView?.logs) ?? new SvelteSet<string>();
  const collapsedGroupKeys = untrack(() => props.rowsView?.collapsed) ?? new SvelteSet<string>();
  const inFlightRowActions = new SvelteSet<string>();
  const queueColumnFallback = ['chk', 'rank', 'video', 'recipe', 'source', 'compression', 'bitrate', 'status', 'actions'];

  let displayChunks = $derived.by<DisplayChunk[]>(() => {
    const out: DisplayChunk[] = [];
    let i = 0;
    while (i < rows.length) {
      const row = rows[i];
      if (row.visible && row.groupKey && row.groupSummary && (row.groupSize ?? 1) >= 2) {
        const key = row.groupKey;
        const summary = row.groupSummary;
        const groupRows: QueuePageRow[] = [row];
        i += 1;
        while (i < rows.length && rows[i].visible && rows[i].groupKey === key) {
          groupRows.push(rows[i]);
          i += 1;
        }
        out.push({ type: 'group', key, summary, rows: groupRows });
      } else {
        out.push({ type: 'single', key: row.id, row });
        i += 1;
      }
    }
    return out;
  });

  function toggleGroupCollapsed(key: string): void {
    if (collapsedGroupKeys.has(key)) collapsedGroupKeys.delete(key);
    else collapsedGroupKeys.add(key);
    queueMicrotask(() => applyColumnOrder());
  }

  function setIndeterminate(node: HTMLInputElement, value: boolean) {
    node.indeterminate = value;
    return {
      update(next: boolean) {
        node.indeterminate = next;
      },
    };
  }

  function readColumnOrder(): string[] {
    try {
      const saved: unknown = JSON.parse(tablePreference(queueId, 'ms_queue_col_order') || 'null');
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
      for (const row of Array.from(body.querySelectorAll<HTMLTableRowElement>('tr.tc-row'))) {
        place(row, ':scope > td[data-column]');
      }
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
    setTablePreference(queueId, 'ms_queue_col_order', JSON.stringify(order));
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

  function copyErrorMessage(message: string) {
    navigator.clipboard?.writeText(message).then(
      () => showToast('Copied error message to clipboard', 'ok'),
      () => showToast('Failed to copy error message', 'warn'),
    );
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
  const bitrateById = new SvelteMap<string, QueuePageRow['bitrateDiff']>();

  $effect(() => { if (master) master.indeterminate = someChecked; });
  $effect(() => {
    void collapsedGroupKeys.size;
    void visibleCols;
    queueMicrotask(() => applyColumnOrder());
  });

  export function update(next: QueuePageViewState): void {
    flushSync(() => {
      rows = next.rows; allChecked = next.allChecked; someChecked = next.someChecked; visibleCols = next.visibleCols;
      const ids = new Set<string>();
      for (const row of next.rows) {
        ids.add(row.id);
        if (row.progress) progressById.set(row.id, row.progress);
        else progressById.delete(row.id);
        compressionById.set(row.id, row.compression);
        bitrateById.set(row.id, row.bitrateDiff);
      }
      for (const id of progressById.keys()) if (!ids.has(id)) progressById.delete(id);
      for (const id of compressionById.keys()) if (!ids.has(id)) compressionById.delete(id);
      for (const id of bitrateById.keys()) if (!ids.has(id)) bitrateById.delete(id);
      if ((openMenuRowId && !ids.has(openMenuRowId))
        || (ctxMenu && !next.rows.some((row) => row.id === ctxMenu?.rowId && row.visible))) closeMenu();
      if (draggingRowId && !ids.has(draggingRowId)) clearRowDrag();
      else if (dragTarget && !ids.has(dragTarget.id)) dragTarget = null;
    });
    applyColumnOrder();
  }

  export function updateProgress(id: string, progress: QueuePageRow['progress'], compression: QueuePageRow['compression'], bitrateDiff?: QueuePageRow['bitrateDiff']): void {
    if (progress) progressById.set(id, progress);
    else progressById.delete(id);
    compressionById.set(id, compression);
    if (bitrateDiff) bitrateById.set(id, bitrateDiff);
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

  function closeMenu(restore = false): void {
    const invoker = ctxMenu?.point.invoker;
    openMenuRowId = null;
    openMenuTriggerEl = null;
    ctxMenu = null;
    if (restore) restoreMenuFocus(invoker);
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

  function openContextMenu(event: MouseEvent | KeyboardEvent, row: QueuePageRow): void {
    const point = contextMenuPoint(event);
    if (!point) return;
    event.preventDefault();
    event.stopPropagation();
    openMenuRowId = null;
    openMenuTriggerEl = null;
    const checkedIds = rows.filter((r) => r.visible && r.checked).map((r) => r.id);
    if (checkedIds.length > 1 && checkedIds.includes(row.id)) {
      ctxMenu = { point, rowId: row.id, batchIds: checkedIds };
    } else {
      props.onSelect(row.id);
      ctxMenu = { point, rowId: row.id, batchIds: [] };
    }
  }

  function positionMenu(node: HTMLElement): void {
    positionElementBelowTrigger(node, openMenuTriggerEl);
  }

  $effect(() => {
    if (!openMenuRowId) return;
    const onScrollOrResize = (event: Event) => {
      if (event.target instanceof Element && event.target.closest('.qp-row-menu')) return;
      closeMenu();
    };
    window.addEventListener('scroll', onScrollOrResize, true);
    window.addEventListener('resize', onScrollOrResize);
    return () => {
      window.removeEventListener('scroll', onScrollOrResize, true);
      window.removeEventListener('resize', onScrollOrResize);
    };
  });

  function handleWindowClick(event: MouseEvent): void {
    if (!openMenuRowId) return;
    const target = event.target as HTMLElement | null;
    if (target?.closest('.qp-row-menu-wrap, .ms-ctx-menu')) return;
    closeMenu();
  }

  function handleWindowKeydown(event: KeyboardEvent): void {
    if (!openMenuRowId) return;
    if (event.key === 'Escape') {
      const trigger = openMenuTriggerEl;
      closeMenu();
      trigger?.focus({ preventScroll: true });
      return;
    }
    navigateRowMenu(event);
  }
</script>

<svelte:window
  onclick={handleWindowClick}
  onkeydown={(event) => {
    if (event.key === 'Escape' && pointerDrag) {
      const initial = pointerDrag.orderChanged ? pointerDrag.initialRows : null;
      clearRowDrag();
      suppressNextRankClick = false;
      if (initial) flushSync(() => { rows = initial; });
      return;
    }
    handleWindowKeydown(event);
  }}
  onpointermove={onWindowPointerMove}
  onpointerup={onWindowPointerUp}
  onpointercancel={onWindowPointerCancel}
/>

{#snippet rowActions(row: QueuePageRow)}
  <div class="tc-row-actions qp-actions-slots">
    {#each queueInlineActions(row.actions, actionWidth) as { action, width } (action.id)}
      {@const actionBusy = inFlightRowActions.has(`${row.id}::${action.id}`)}
      <button type="button" class={action.className} style:width={`${width}px`}
        title={actionBusy ? 'Working…' : action.title} aria-label={action.title}
        disabled={Boolean(action.disabled) || actionBusy}
        onclick={(event) => { event.stopPropagation(); if (!action.disabled && !actionBusy) triggerRowAction(row.id, action.id); }}>
        {#if action.id === 'reveal-source'}
          <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z" /></svg>
        {:else}{action.shortLabel ?? action.label}{/if}
      </button>
    {/each}
    <div class="qp-row-menu-wrap">
      <button type="button" class="btn btn-sm btn-ghost qp-row-menu-trigger" aria-haspopup="menu" aria-expanded={openMenuRowId === row.id} aria-label={`More actions for ${row.name}`} title="More actions" onclick={(event) => { event.stopPropagation(); toggleRowMenu(row.id, event.currentTarget); }}>⋯</button>
      {#if openMenuRowId === row.id}
        <div class="qp-row-menu is-fixed" role="menu" use:positionMenu>
          <QueueRowActionMenu {row} showHeader={false} onAction={triggerRowAction} onClose={closeMenu} />
        </div>
      {/if}
    </div>
  </div>
{/snippet}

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
    {#if visibleCols.bitrate}<th class="col-th" data-column="bitrate" ondragstart={(event) => handleColumnDragStart(event, 'bitrate')} ondragover={(event) => { if (event.dataTransfer?.types.includes('text/plain')) event.preventDefault(); }} ondrop={(event) => handleColumnDrop(event, 'bitrate')}>Bitrate Δ<span class="col-resize-handle" data-resize-col="bitrate" title="Drag to resize · Double-click to reset"></span></th>{/if}
    {#if visibleCols.status}<th class="col-th qp-status-draggable" data-column="status" draggable="true" title="Drag to move this column" ondragstart={(event) => handleColumnDragStart(event, 'status')} ondragover={(event) => { if (event.dataTransfer?.types.includes('text/plain')) event.preventDefault(); }} ondrop={(event) => handleColumnDrop(event, 'status')}>Status<span class="col-resize-handle" data-resize-col="status" title="Drag to resize · Double-click to reset"></span></th>{/if}
    <th class="col-th" bind:offsetWidth={actionWidth} data-column="actions" style="text-align:left;" ondragover={(event) => { if (event.dataTransfer?.types.includes('text/plain')) event.preventDefault(); }} ondrop={(event) => handleColumnDrop(event, 'actions')}>Actions<span class="col-resize-handle" data-resize-col="actions" title="Drag to resize · Double-click to reset"></span></th>
  </tr></thead>
  {#each displayChunks as chunk (chunk.key)}
    {#if chunk.type === 'group'}
      {@const summary = chunk.summary}
      {@const first = chunk.rows[0]}
      {@const collapsed = collapsedGroupKeys.has(chunk.key)}
      <tbody class="qp-group-tbody" class:is-collapsed={collapsed}>
        {#if collapsed}
          <tr class="tc-row qp-group-folded-row" data-job-id={first.id} style="cursor: default;" onclick={(event) => {
            if (event.target instanceof Element && event.target.closest('button, input, a, .col-chk')) return;
            toggleGroupCollapsed(chunk.key);
          }}>
            <td class="col-chk" data-column="chk" onclick={(event) => {
              if (event.target instanceof Element && event.target.closest('input')) return;
              if (summary.selectableIds.length > 0) {
                props.onBatchAction?.(summary.selectableIds, summary.allChecked ? 'batch-deselect' : 'batch-select');
              }
            }}>
              <input
                type="checkbox"
                class="qp-row-chk"
                checked={summary.allChecked}
                disabled={summary.selectableIds.length === 0}
                use:setIndeterminate={summary.someChecked}
                title={summary.selectableIds.length === 0 ? 'All variants are currently active' : summary.allChecked ? `Deselect all ${summary.size} variants` : `Select all ${summary.size} variants`}
                aria-label={`Select all ${summary.size} variants of ${summary.label}`}
                onchange={() => {
                  if (summary.selectableIds.length > 0) {
                    props.onBatchAction?.(summary.selectableIds, summary.allChecked ? 'batch-deselect' : 'batch-select');
                  }
                }}
              />
            </td>
            {#if visibleCols.rank}<td class="tabular-nums col-rank" data-column="rank"><span class="muted">{first.rank}</span></td>{/if}
            <td class="min-w-0" data-column="video">
              <div class="qp-group-video-head">
                <button
                  type="button"
                  class="qp-group-chevron"
                  aria-expanded="false"
                  title="Expand variants"
                  onclick={(event) => { event.stopPropagation(); toggleGroupCollapsed(chunk.key); }}
                >
                  <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="9 18 15 12 9 6"/></svg>
                </button>
                <div class="min-w-0" style="flex:1;">
                  <div class="qp-group-title-line">
                    <strong class="truncate" title={summary.sourcePath}>{summary.label}</strong>
                    <span class="qp-group-count-pill tabular-nums" title={`${summary.size} queued variants`}>
                      <svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polygon points="12 2 2 7 12 12 22 7 12 2"/><polyline points="2 17 12 22 22 17"/><polyline points="2 12 12 17 22 12"/></svg>
                      <span>{summary.size}</span>
                    </span>
                  </div>
                  <div class="mono muted truncate" style="font-size:10.5px;">{first.mediaSummary}</div>
                </div>
              </div>
            </td>
            {#if visibleCols.recipe}
              <td class="min-w-0" data-column="recipe">
                <div class="truncate" style="font-weight:600;">{summary.size} variants</div>
                <div class="mono muted truncate" style="font-size:10.5px;">
                  {summary.bestSummary ? `Best: ${summary.bestSummary.recipeLabel}` : first.target}
                </div>
              </td>
            {/if}
            {#if visibleCols.source}
              <td class="tabular-nums" data-column="source" style="text-align:right;font-weight:600;">{first.sourceSize}</td>
            {/if}
            {#if visibleCols.compression}
              <td data-column="compression">
                {#if summary.bestSummary}
                  <div class="tabular-nums">
                    <div class="truncate" style="font-weight:600;" style:color={summary.bestSummary.warn ? 'var(--warn, #f59e0b)' : 'var(--ok)'}>
                      Best: {summary.bestSummary.ratioLabel}
                    </div>
                    <div class="mono muted truncate" style="font-size:11px;">({summary.bestSummary.outputSize})</div>
                  </div>
                {:else if summary.statusCounts.active > 0}
                  <span style="font-weight:600;color:var(--accent-text);">Encoding…</span>
                {:else}
                  <span class="muted">—</span>
                {/if}
              </td>
            {/if}
            {#if visibleCols.bitrate}
              <td data-column="bitrate">
                {#if summary.bestSummary?.bitrateLabel}
                  <div class="tabular-nums">
                    <div class="truncate" style="font-weight:600;" style:color={summary.bestSummary.bitrateWarn ? 'var(--warn, #f59e0b)' : 'var(--ok)'} title={summary.bestSummary.bitrateLabel}>{summary.bestSummary.bitrateLabel}</div>
                    {#if summary.bestSummary.bitrateDetail}<div class="mono muted truncate" style="font-size:10.5px;" title={summary.bestSummary.bitrateDetail}>{summary.bestSummary.bitrateDetail}</div>{/if}
                  </div>
                {:else if summary.statusCounts.active > 0}
                  <span style="font-weight:600;color:var(--accent-text);">Encoding…</span>
                {:else}
                  <span class="muted">—</span>
                {/if}
              </td>
            {/if}
            {#if visibleCols.status}
              <td data-column="status">
                <div class="qp-group-status-stack tabular-nums">
                  {#if summary.statusCounts.done > 0}<span class="qp-gst-done">{summary.statusCounts.done} done</span>{/if}
                  {#if summary.statusCounts.active > 0}<span class="qp-gst-active">{summary.statusCounts.active} active</span>{/if}
                  {#if summary.statusCounts.queued > 0}<span class="qp-gst-queued">{summary.statusCounts.queued} queued</span>{/if}
                  {#if summary.statusCounts.stopped > 0}<span class="qp-gst-stopped">{summary.statusCounts.stopped} stopped</span>{/if}
                  {#if summary.statusCounts.failed > 0}<span class="qp-gst-failed">{summary.statusCounts.failed} failed</span>{/if}
                </div>
              </td>
            {/if}
            <td class="col-actions" data-column="actions" style="text-align:left;">
              <div class="inline-row" style="gap:4px;flex-wrap:wrap;">
                {#if summary.completedCount >= 2}
                  <button type="button" class="btn btn-sm btn-secondary qp-group-compare-btn" title="Compare completed outputs for this video" onclick={(event) => { event.stopPropagation(); triggerRowAction(first.id, 'compare-group'); }}>
                    <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect width="18" height="18" x="3" y="3" rx="2"/><line x1="12" x2="12" y1="3" y2="21"/></svg>
                    <span>{actionWidth < 145 ? 'Compare' : `Compare (${summary.completedCount})`}</span>
                  </button>
                {/if}
                <button type="button" class="btn btn-sm btn-ghost" onclick={(event) => { event.stopPropagation(); toggleGroupCollapsed(chunk.key); }}>Expand</button>
              </div>
            </td>
          </tr>
        {:else}
          {#each chunk.rows as row, rowIdx (row.id)}
            {@const progress = progressById.get(row.id) ?? row.progress}
            {@const compression = compressionById.get(row.id) ?? row.compression}
            {@const bitrateDiff = bitrateById.get(row.id) ?? row.bitrateDiff}
            {@const isLastInGroup = rowIdx === chunk.rows.length - 1}
            {@const logOpen = openLogRowIds.has(row.id)}
            {@const reorderable = isRowReorderable(row)}
            <tr
              class="tc-row qp-group-variant-row"
              class:qp-group-first={rowIdx === 0}
              class:qp-group-last={isLastInGroup}
              class:selected={row.selected}
              class:qp-row-highlight={Boolean(row.highlighted)}
              class:qp-is-dragging={draggingRowId === row.id}
              class:qp-drop-before={dragTarget?.id === row.id && dragTarget.before}
              class:qp-drop-after={dragTarget?.id === row.id && !dragTarget.before}
              class:menu-open={openMenuRowId === row.id || ctxMenu?.rowId === row.id}
              data-job-id={row.id}
              style="cursor: default;"
              tabindex="-1"
              onpointerdown={(event) => onRowPointerDown(event, row)}
              onclickcapture={onRankClickCapture}
              onkeydown={(event) => { if (contextMenuKey(event)) openContextMenu(event, row); }}
              oncontextmenu={(event) => openContextMenu(event, row)}
              onclick={(event) => {
                if (event.target instanceof Element && event.target.closest('button, input, a, .col-chk, .qp-row-menu-wrap, .qp-merged-video-cell, .tc-error-msg, .tc-tolerant-advice, .tc-error-log-wrap')) return;
                props.onSelect(row.id);
              }}
            >
              <td class="col-chk" data-column="chk" onclick={(event) => {
                if (event.target instanceof Element && event.target.closest('input')) return;
                if (!row.busy) props.onToggle(row.id, !row.checked);
              }}><input type="checkbox" class="qp-row-chk" checked={row.checked} disabled={row.busy} title={row.busy ? 'Cannot select while job is active' : `Select ${row.name}`} aria-label={`Select ${row.name}`} onchange={(event) => props.onToggle(row.id, event.currentTarget.checked)} /></td>
              {#if visibleCols.rank}<td class="tabular-nums col-rank" data-column="rank" class:qp-rank-drag={reorderable} onpointerdown={(event) => onRankPointerDown(event, row)} onclickcapture={onRankClickCapture}><div class="inline-row" class:qp-rank-drag={reorderable} style="gap:2px;" title={reorderable ? 'Drag to reorder queued job' : undefined}><span class="muted" style="min-width:16px;">{row.rank}</span>
                {#if row.canMoveUp}<button type="button" class="btn btn-ghost btn-sm qp-mv-up" title="Move earlier" aria-label={`Move ${row.name} earlier`} style="padding:0 3px;" onclick={() => props.onAction(row.id, 'move-up')}><svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><line x1="12" y1="19" x2="12" y2="5"/><polyline points="5 12 12 5 19 12"/></svg></button>{/if}
                {#if row.canMoveDown}<button type="button" class="btn btn-ghost btn-sm qp-mv-dn" title="Move later" aria-label={`Move ${row.name} later`} style="padding:0 3px;" onclick={() => props.onAction(row.id, 'move-down')}><svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><line x1="12" y1="5" x2="12" y2="19"/><polyline points="19 12 12 19 5 12"/></svg></button>{/if}
              </div></td>{/if}
              {#if rowIdx === 0}
                <td class="min-w-0 qp-merged-video-cell" data-column="video" rowspan={chunk.rows.length}>
                  <div class="qp-group-video-body">
                    <button
                      type="button"
                      class="qp-group-chevron"
                      aria-expanded="true"
                      title="Collapse variants"
                      onclick={(event) => { event.stopPropagation(); toggleGroupCollapsed(chunk.key); }}
                    >
                      <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="6 9 12 15 18 9"/></svg>
                    </button>
                    <div class="qp-group-video-meta min-w-0">
                      <div class="qp-group-title-line">
                        <strong class="truncate" title={summary.sourcePath}>{summary.label}</strong>
                        <span class="qp-group-count-pill tabular-nums" title={`${summary.size} queued variants`}>
                          <svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polygon points="12 2 2 7 12 12 22 7 12 2"/><polyline points="2 17 12 22 22 17"/><polyline points="2 12 12 17 22 12"/></svg>
                          <span>{summary.size}</span>
                        </span>
                      </div>
                      <div class="mono muted truncate" style="font-size:10.5px;">{first.mediaSummary}</div>
                      {#if summary.selectableIds.length > 0}
                        <button
                          type="button"
                          class="qp-group-select-link"
                          onclick={(event) => {
                            event.stopPropagation();
                            props.onBatchAction?.(summary.selectableIds, summary.allChecked ? 'batch-deselect' : 'batch-select');
                          }}
                        >
                          {summary.allChecked ? `Deselect all ${summary.size}` : `Select all ${summary.size}`}
                        </button>
                      {/if}
                      {#if summary.completedCount >= 2}
                        <div class="qp-group-compare-wrap">
                          <button
                            type="button"
                            class="btn btn-sm btn-secondary qp-group-compare-btn"
                            title="Compare completed outputs for this video"
                            onclick={(event) => { event.stopPropagation(); triggerRowAction(first.id, 'compare-group'); }}
                          >
                            <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect width="18" height="18" x="3" y="3" rx="2"/><line x1="12" x2="12" y1="3" y2="21"/></svg>
                            <span>{actionWidth < 145 ? 'Compare' : `Compare (${summary.completedCount})`}</span>
                          </button>
                        </div>
                      {/if}
                    </div>
                  </div>
                </td>
              {/if}
              {#if visibleCols.recipe}
                <td class="min-w-0 qp-group-recipe-cell" data-column="recipe">
                  <div class="qp-tree-row">
                    <span class="qp-tree-branch" aria-hidden="true">{isLastInGroup ? '└' : '├'}</span>
                    <button type="button" class="qp-recipe-btn" title="View full recipe details, edit, or re-queue with a modified recipe" onclick={(event) => { event.stopPropagation(); triggerRowAction(row.id, 'inspect-recipe'); }}>
                      <div class="truncate" style="font-weight:600;">{row.target}</div>
                      <div class="mono muted truncate" style="font-size:10.5px;" title={row.destinationPath}>→ {row.destinationName}</div>
                    </button>
                  </div>
                </td>
              {/if}
              {#if visibleCols.source && rowIdx === 0}
                <td class="tabular-nums qp-merged-source-cell" data-column="source" rowspan={chunk.rows.length}>{first.sourceSize}</td>
              {/if}
              {#if visibleCols.compression}
                <td data-column="compression" data-q-ratio-cell>
                  {#if row.error && compression.kind === 'empty'}
                    <div class="qp-inline-err-row">
                      <span class="truncate tc-error-msg" style:font-size="11.5px" style:font-weight="600" style:color={row.error.isFailed ? 'var(--danger, var(--err))' : 'var(--warn)'} title={row.error.message}>{row.error.message}</span>
                      <button type="button" class="btn btn-sm btn-ghost qp-inline-log-btn" title="Copy error message" onclick={(event) => { event.stopPropagation(); row.error && copyErrorMessage(row.error.message); }}>Copy</button>
                      {#if row.error.diagnostics || row.error.command}
                        <button type="button" class="btn btn-sm btn-ghost qp-inline-log-btn" onclick={(event) => { event.stopPropagation(); toggleLogRow(row.id); }}>&gt;_ {logOpen ? 'Hide' : 'Log'}</button>
                      {/if}
                    </div>
                    {#if row.error.tolerantAdvice}
                      <div class="tc-tolerant-advice" class:likely-safe={row.error.tolerantAdvice.safety === 'likely_safe'} class:caution={row.error.tolerantAdvice.safety === 'caution'} class:unlikely={row.error.tolerantAdvice.safety === 'unlikely_to_help'}>
                        <span class="tc-tolerant-advice-badge">{row.error.tolerantAdvice.headline}:</span>
                        <span class="muted">{row.error.tolerantAdvice.reason}</span>
                      </div>
                    {/if}
                  {:else}
                    <div class="tabular-nums">
                      <div class="qp-comp-head-line">
                        <span class="truncate" style:font-weight="600" style:color={compression.warn ? 'var(--warn, #f59e0b)' : compression.kind === 'done' ? 'var(--ok)' : compression.kind === 'live' ? 'var(--accent-text)' : compression.kind === 'known' ? 'var(--warn, #f59e0b)' : undefined} title={compression.label}>{compression.label}</span>
                        {#if row.isBestInGroup}
                          <span class="qp-best-badge">BEST</span>
                        {/if}
                      </div>
                      {#if compression.detail}<div class="mono muted truncate" style="font-size:10.5px;" title={compression.detail}>{compression.detail}</div>{/if}
                    </div>
                    {#if row.error}
                      <div class="qp-inline-err-row" style="margin-top:3px;">
                        <span class="truncate tc-error-msg" style:font-size="11px" style:color={row.error.isFailed ? 'var(--danger, var(--err))' : 'var(--warn)'} title={row.error.message}>{row.error.message}</span>
                        <button type="button" class="btn btn-sm btn-ghost qp-inline-log-btn" title="Copy error message" onclick={(event) => { event.stopPropagation(); row.error && copyErrorMessage(row.error.message); }}>Copy</button>
                        {#if row.error.diagnostics || row.error.command}
                          <button type="button" class="btn btn-sm btn-ghost qp-inline-log-btn" onclick={(event) => { event.stopPropagation(); toggleLogRow(row.id); }}>&gt;_ {logOpen ? 'Hide' : 'Log'}</button>
                        {/if}
                      </div>
                      {#if row.error.tolerantAdvice}
                        <div class="tc-tolerant-advice" class:likely-safe={row.error.tolerantAdvice.safety === 'likely_safe'} class:caution={row.error.tolerantAdvice.safety === 'caution'} class:unlikely={row.error.tolerantAdvice.safety === 'unlikely_to_help'}>
                          <span class="tc-tolerant-advice-badge">{row.error.tolerantAdvice.headline}:</span>
                          <span class="muted">{row.error.tolerantAdvice.reason}</span>
                        </div>
                      {/if}
                    {/if}
                  {/if}
                  {#if row.error && logOpen && (row.error.diagnostics || row.error.command)}
                    <div class="tc-error-log-wrap" style="margin-top:6px;">
                      <div class="inline-row" style="justify-content:space-between;gap:8px;margin-bottom:4px;">
                        <span class="muted" style="font-size:10.5px;font-weight:600;">FFmpeg Output (last 80 lines)</span>
                        <button type="button" class="btn-link" style="font-size:11px;" onclick={(event) => { event.stopPropagation(); row.error && copyFfmpegLog(row.error); }}>Copy Log</button>
                      </div>
                      {#if row.error.command}<pre class="mono muted tc-error-log-cmd">{row.error.command}</pre>{/if}
                      {#if row.error.diagnostics}<pre class="mono tc-error-log-pre">{row.error.diagnostics}</pre>{/if}
                    </div>
                  {/if}
                </td>
              {/if}
              {#if visibleCols.bitrate}<td data-column="bitrate"><div class="tabular-nums">
                <div class="truncate" style:font-weight="600" style:color={bitrateDiff.warn ? 'var(--warn, #f59e0b)' : bitrateDiff.kind === 'done' ? 'var(--ok)' : bitrateDiff.kind === 'live' ? 'var(--accent-text)' : bitrateDiff.kind === 'known' ? 'var(--warn, #f59e0b)' : undefined} title={bitrateDiff.label}>{bitrateDiff.label}</div>
                {#if bitrateDiff.detail}<div class="mono muted truncate" style="font-size:10.5px;" title={bitrateDiff.detail}>{bitrateDiff.detail}</div>{/if}
              </div></td>{/if}
              {#if visibleCols.status}<td data-column="status" data-q-status-cell>
                {#if progress}<div class="tabular-nums"><div class="truncate" style="font-size:11px;font-weight:600;color:var(--accent-text);" title={progress.summary}>{progress.summary}</div><ProgressBar pct={progress.percent} height={5} style="margin-top:3px;" ariaLabel={progress.summary} /></div>
                {:else}<span class="badge" class:badge-active={row.statusClass === 'active'} class:badge-neutral={row.statusClass === 'neutral'} class:badge-ok={row.statusClass === 'ok'} class:badge-warn={row.statusClass === 'warn'} class:badge-err={row.statusClass === 'err'} title={row.status}>{row.status}</span>{/if}
              </td>{/if}
              <td class="col-actions" data-column="actions" style="text-align:left;">
                {@render rowActions(row)}
              </td>
            </tr>
          {/each}
        {/if}
      </tbody>
    {:else}
      {@const row = chunk.row}
      {@const reorderable = isRowReorderable(row)}
      {@const progress = progressById.get(row.id) ?? row.progress}
      {@const compression = compressionById.get(row.id) ?? row.compression}
      {@const bitrateDiff = bitrateById.get(row.id) ?? row.bitrateDiff}
      <tbody>
        <tr class="tc-row" class:selected={row.selected} class:qp-row-highlight={Boolean(row.highlighted)} class:qp-is-dragging={draggingRowId === row.id} class:qp-drop-before={dragTarget?.id === row.id && dragTarget.before} class:qp-drop-after={dragTarget?.id === row.id && !dragTarget.before} class:menu-open={openMenuRowId === row.id || ctxMenu?.rowId === row.id} hidden={!row.visible} data-job-id={row.id} style="cursor: default;" tabindex="-1" onpointerdown={(event) => onRowPointerDown(event, row)} onclickcapture={onRankClickCapture} onkeydown={(event) => { if (contextMenuKey(event)) openContextMenu(event, row); }} oncontextmenu={(event) => openContextMenu(event, row)} onclick={(event) => {
          if (event.target instanceof Element && event.target.closest('button, input, a, .col-chk, .qp-row-menu-wrap, .tc-error-msg, .tc-tolerant-advice, .tc-error-log-wrap')) return;
          props.onSelect(row.id);
        }}>
          <td class="col-chk" data-column="chk" onclick={(event) => {
            if (event.target instanceof Element && event.target.closest('input')) return;
            if (!row.busy) props.onToggle(row.id, !row.checked);
          }}><input type="checkbox" class="qp-row-chk" checked={row.checked} disabled={row.busy} title={row.busy ? 'Cannot select while job is active' : `Select ${row.name}`} aria-label={`Select ${row.name}`} onchange={(event) => props.onToggle(row.id, event.currentTarget.checked)} /></td>
          {#if visibleCols.rank}<td class="tabular-nums col-rank" data-column="rank" class:qp-rank-drag={reorderable} onpointerdown={(event) => onRankPointerDown(event, row)} onclickcapture={onRankClickCapture}><div class="inline-row" class:qp-rank-drag={reorderable} style="gap:2px;" title={reorderable ? 'Drag to reorder queued job' : undefined}><span class="muted" style="min-width:16px;">{row.rank}</span>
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
              <div class="inline-row" style="gap:5px;min-width:0;">
                <strong class="truncate" title={row.sourcePath}>{row.name}</strong>
                {#if (row.duplicateContentCount ?? 1) >= 2}
                  <span class="qp-dup-badge tabular-nums" title={`Duplicate file (${row.duplicateContentCount} copies in queue) — encodes once and applies to all copies`}>Dup {row.duplicateContentCount}×</span>
                {/if}
                {#if row.reusedFrom}
                  <span class="qp-reused-badge" title={`Reused verified encode from ${row.reusedFrom} without re-encoding`}>Reused</span>
                {/if}
              </div>
              <div class="mono muted truncate" style="font-size:10.5px;">{row.mediaSummary}</div>
            </div>
          </div></td>
          {#if visibleCols.recipe}<td class="min-w-0" data-column="recipe"><button type="button" class="qp-recipe-btn" title="View full recipe details, edit, or re-queue with a modified recipe" onclick={(event) => { event.stopPropagation(); triggerRowAction(row.id, 'inspect-recipe'); }}><div class="truncate">{row.target}</div><div class="mono muted truncate" style="font-size:10.5px;" title={row.destinationPath}>→ {row.destinationName}</div></button></td>{/if}
          {#if visibleCols.source}<td class="tabular-nums" data-column="source" style="text-align:right;font-weight:600;">{row.sourceSize}</td>{/if}
          {#if visibleCols.compression}<td data-column="compression" data-q-ratio-cell><div class="tabular-nums">
            <div class="truncate" style:font-weight="600" style:color={compression.warn ? 'var(--warn, #f59e0b)' : compression.kind === 'done' ? 'var(--ok)' : compression.kind === 'live' ? 'var(--accent-text)' : compression.kind === 'known' ? 'var(--warn, #f59e0b)' : undefined} title={compression.label}>{compression.label}</div>
            {#if compression.detail}<div class="mono muted truncate" style="font-size:10.5px;" title={compression.detail}>{compression.detail}</div>{/if}
          </div></td>{/if}
          {#if visibleCols.bitrate}<td data-column="bitrate"><div class="tabular-nums">
            <div class="truncate" style:font-weight="600" style:color={bitrateDiff.warn ? 'var(--warn, #f59e0b)' : bitrateDiff.kind === 'done' ? 'var(--ok)' : bitrateDiff.kind === 'live' ? 'var(--accent-text)' : bitrateDiff.kind === 'known' ? 'var(--warn, #f59e0b)' : undefined} title={bitrateDiff.label}>{bitrateDiff.label}</div>
            {#if bitrateDiff.detail}<div class="mono muted truncate" style="font-size:10.5px;" title={bitrateDiff.detail}>{bitrateDiff.detail}</div>{/if}
          </div></td>{/if}
          {#if visibleCols.status}<td data-column="status" data-q-status-cell>
            {#if progress}<div class="tabular-nums"><div class="truncate" style="font-size:11px;font-weight:600;color:var(--accent-text);" title={progress.summary}>{progress.summary}</div><ProgressBar pct={progress.percent} height={5} style="margin-top:3px;" ariaLabel={progress.summary} /></div>
            {:else}<span class="badge" class:badge-active={row.statusClass === 'active'} class:badge-neutral={row.statusClass === 'neutral'} class:badge-ok={row.statusClass === 'ok'} class:badge-warn={row.statusClass === 'warn'} class:badge-err={row.statusClass === 'err'} title={row.status}>{row.status}</span>{/if}
          </td>{/if}
          <td class="col-actions" data-column="actions" style="text-align:left;">
            {@render rowActions(row)}
          </td>
        </tr>
        {#if row.error}{@const logOpen = openLogRowIds.has(row.id)}<tr class="tc-subrow" hidden={!row.visible}><td colspan={visibleColCount}><div class="inline-row" style="justify-content:space-between;gap:8px;flex-wrap:wrap;"><span class="tc-error-msg" style:font-size="11.5px" style:color={row.error.isFailed ? 'var(--danger, var(--err))' : 'var(--warn)'}><strong>{row.error.message}</strong></span><div class="inline-row" style="gap:6px;">
          <button type="button" class="btn btn-sm btn-ghost" title="Copy error message to clipboard" onclick={() => row.error && copyErrorMessage(row.error.message)}>Copy Error</button>
          {#if row.error.diagnostics || row.error.command}<button type="button" class="btn btn-sm btn-ghost" onclick={() => toggleLogRow(row.id)}>{logOpen ? 'Hide FFmpeg Log' : 'FFmpeg Log'}</button>{/if}
          {#if row.error.canRetryTolerant}<button type="button" class="btn btn-sm btn-secondary" disabled={inFlightRowActions.has(`${row.id}::retry-tolerant`)} title="Retry omitting -xerror and adding -err_detect ignore_err -fflags +discardcorrupt+genpts" onclick={() => triggerRowAction(row.id, 'retry-tolerant')}>Retry Tolerant</button>{/if}
          {#if row.error.recoverable}<button type="button" class="btn btn-sm btn-secondary" onclick={() => triggerRowAction(row.id, 'open-staged')}>Open Staged Folder</button>{#if row.error.sameCount > 1}<button type="button" class="btn btn-sm btn-secondary" disabled={inFlightRowActions.has(`${row.id}::resolve-same`)} onclick={() => triggerRowAction(row.id, 'resolve-same')}>Resolve All {row.error.sameCount} Same…</button>{/if}{/if}
        </div></div>
        {#if row.error.tolerantAdvice}
          <div class="tc-tolerant-advice" class:likely-safe={row.error.tolerantAdvice.safety === 'likely_safe'} class:caution={row.error.tolerantAdvice.safety === 'caution'} class:unlikely={row.error.tolerantAdvice.safety === 'unlikely_to_help'}>
            <span class="tc-tolerant-advice-badge">{row.error.tolerantAdvice.headline}:</span>
            <span class="muted">{row.error.tolerantAdvice.reason}</span>
          </div>
        {/if}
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
    {/if}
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
  <div class="qp-row-menu is-fixed ms-ctx-menu" role="menu" aria-label="Row actions" use:viewportContextMenu={{ point: ctxMenu.point, dismiss: closeMenu }}>
    {#if ctxMenu.batchIds.length > 1}
      <div class="muted truncate" style="font-size:10.5px;padding:4px 10px 6px;border-bottom:1px solid var(--border);margin-bottom:3px;font-weight:600;">
        {ctxMenu.batchIds.length} queued jobs selected
      </div>
      <button type="button" role="menuitem" class="qp-row-menu-item" onclick={() => { const ids = ctxMenu!.batchIds; closeMenu(true); props.onBatchAction?.(ids, 'batch-retry'); }}>Retry {ctxMenu.batchIds.length} Jobs</button>
      <button type="button" role="menuitem" class="qp-row-menu-item" onclick={() => { const ids = ctxMenu!.batchIds; closeMenu(true); props.onBatchAction?.(ids, 'batch-stop'); }}>Stop {ctxMenu.batchIds.length} Jobs</button>
      <button type="button" role="menuitem" class="qp-row-menu-item" onclick={() => { const ids = ctxMenu!.batchIds; closeMenu(true); props.onBatchAction?.(ids, 'batch-clear-selection'); }}>Clear Selection</button>
      <button type="button" role="menuitem" class="qp-row-menu-item is-danger" onclick={() => { const ids = ctxMenu!.batchIds; closeMenu(true); props.onBatchAction?.(ids, 'batch-remove'); }}>Remove {ctxMenu.batchIds.length} from Queue</button>
    {:else if ctxRow}
      <QueueRowActionMenu row={ctxRow} showHeader={true} compactQuickActions onAction={triggerRowAction} onClose={() => closeMenu(true)} />
    {/if}
  </div>
{/if}

{#if dragGhost}
  <div class="qp-drag-ghost" style:left={`${dragGhost.x}px`} style:top={`${dragGhost.y}px`}>{dragGhost.label}</div>
{/if}

<style>
  .qp-recipe-btn {
    display: block;
    width: 100%;
    flex: 1;
    min-width: 0;
    text-align: left;
    background: transparent;
    border: none;
    padding: 2px 4px;
    margin: -2px -4px;
    border-radius: 6px;
    cursor: default;
    color: inherit;
    font: inherit;
  }
  .qp-recipe-btn:hover {
    background: var(--hover-bg, rgba(255, 255, 255, 0.06));
  }
  .qp-rank-drag {
    cursor: default;
    user-select: none;
    touch-action: none;
  }
  .qp-rank-drag:active {
    cursor: default;
  }
  .qp-drag-ghost {
    position: fixed;
    z-index: 9999;
    pointer-events: none;
    max-width: 260px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    padding: 4px 9px;
    border-radius: 6px;
    background: var(--surface-3, var(--surface-2));
    border: 1px solid var(--accent);
    color: var(--text);
    font-size: 11.5px;
    font-weight: 500;
    box-shadow: 0 6px 18px rgba(0, 0, 0, 0.32);
  }
  .qp-is-dragging > td:not(.qp-merged-video-cell) {
    opacity: 0.45;
  }
  .qp-drop-before > td:not(.qp-merged-video-cell) {
    box-shadow: inset 0 2px 0 0 var(--accent);
  }
  .qp-drop-after > td:not(.qp-merged-video-cell) {
    box-shadow: inset 0 -2px 0 0 var(--accent);
  }
</style>
