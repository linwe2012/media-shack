<script lang="ts">
  import { contextMenuKey, contextMenuPoint, navigateRowMenu, positionElementBelowTrigger, restoreMenuFocus, viewportContextMenu, type ContextMenuPoint } from './components/queue-row-menu';
  import { flushSync, untrack } from 'svelte';
  import { showToast } from './chrome/chrome.svelte';
  import ContextQuickActions, { type QuickAction } from './components/ContextQuickActions.svelte';
  import ProgressBar from './components/ProgressBar.svelte';
  import { planVideoActions } from './encode/row-actions';
  import type { EncodeQueueRow, EncodeQueueSurfaceState, EncodeViewMode, MetricBarMode, TableColumnsConfig } from './encode-queue-types';

  type Props = EncodeQueueSurfaceState & {
    onAction: (id: string, action: string) => void;
    getCheckedIds?: () => string[];
    onBatchAction?: (ids: string[], action: string) => void;
    onSelect: (id: string) => void;
    onToggleSelection: (id: string, checked: boolean, shiftKey?: boolean) => void;
    onToggleAll: (checked: boolean) => void;
    onSort: (column: string) => void;
    onFilter: (column: string, button: HTMLButtonElement) => void;
    onClearFilters?: () => void;
    onRetryPoster?: (id: string) => void;
  };

  const VISIBLE = 1;
  const CHECKED = 2;
  const SELECTED = 4;

  class QueueRowState {
    readonly id: string;
    data: EncodeQueueRow = $state.raw({} as EncodeQueueRow);
    progress: EncodeQueueRow['progress'] = $state.raw(null);
    private flags = $state(0);

    constructor(data: EncodeQueueRow) {
      this.id = data.id;
      this.replace(data);
    }

    replace(data: EncodeQueueRow) {
      this.data = data;
      this.progress = data.progress;
      this.flags = (data.visible ? VISIBLE : 0)
        | (data.checked ? CHECKED : 0)
        | (data.selected ? SELECTED : 0);
    }

    get visible() { return Boolean(this.flags & VISIBLE); }
    set visible(value: boolean) { this.toggle(VISIBLE, value); }
    get checked() { return Boolean(this.flags & CHECKED); }
    set checked(value: boolean) { this.toggle(CHECKED, value); }
    get selected() { return Boolean(this.flags & SELECTED); }
    set selected(value: boolean) { this.toggle(SELECTED, value); }

    private toggle(flag: number, enabled: boolean) {
      this.flags = enabled ? (this.flags | flag) : (this.flags & ~flag);
    }
  }

  let props: Props = $props();
  const initialRows = untrack(() => props.rows);
  let rows: QueueRowState[] = $state.raw(initialRows.map((row) => new QueueRowState(row)));
  let rowsById = $state.raw(untrack(() => new Map(rows.map((row) => [row.id, row]))));
  let selectedId = initialRows.find((row) => row.selected)?.id ?? null;
  let compact = $state(untrack(() => props.compact));
  let viewMode = $state<EncodeViewMode>(untrack(() => props.viewMode ?? 'list'));
  const defaultVisibleCols = (preview: boolean): TableColumnsConfig => ({
    rowNum: true,
    preview,
    codec: true,
    res: true,
    duration: true,
    size: true,
    bitrate: true,
    status: true,
  });
  let showPreviewCol = $state(untrack(() => props.showPreviewCol ?? true));
  let visibleCols = $state<TableColumnsConfig>(untrack(() => props.visibleCols ?? defaultVisibleCols(props.showPreviewCol ?? true)));
  let metricBarMode = $state<MetricBarMode>(untrack(() => props.metricBarMode ?? 'size'));
  let sortColumn = $state(untrack(() => props.sortColumn));
  let sortDirection = $state(untrack(() => props.sortDirection));
  let activeFilters = $state(untrack(() => props.activeFilters));
  let allChecked = $state(untrack(() => props.allChecked));
  let someChecked = $state(untrack(() => props.someChecked));
  let emptyMessage = $state(untrack(() => props.emptyMessage ?? null));
  let virtualTotalPx = $state(untrack(() => props.virtualTotalPx ?? 0));
  let virtualTopPx = $state(untrack(() => props.virtualTopPx ?? 0));
  let virtualBottomPx = $state(untrack(() => props.virtualBottomPx ?? 0));
  let galleryCols = $state(untrack(() => props.galleryCols ?? 0));
  let openMenuRowId = $state<string | null>(null);
  let openMenuTriggerEl: HTMLElement | null = null;
  let ctxMenu = $state<{ point: ContextMenuPoint; rowId: string; batchIds: string[] } | null>(null);
  let masterInput: HTMLInputElement | undefined = $state();
  let tableElement: HTMLTableElement | undefined = $state();
  // One observed header, not one layout read or observer per media row.
  let actionWidth = $state(300);
  // Observe the grid once, not every virtual card. Match the auto-fill
  // fallback (236px cards, 12px gap) and explicit virtual-grid columns.
  let galleryGridWidth = $state(0);
  let galleryActionWidth = $derived.by(() => {
    const cols = galleryCols || Math.max(1, Math.floor((galleryGridWidth + 12) / 248));
    const card = (galleryGridWidth - (cols - 1) * 12) / cols;
    return Math.max(0, Math.floor(card) - 22); // card borders + body padding
  });
  let hasVisibleRows = $derived(rows.some((row) => row.visible));
  let hasSelectableVisible = $derived(rows.some((row) => row.data.selectable && row.visible));

  function isColVisible(key: string): boolean {
    if (key === 'codec') return visibleCols.codec;
    if (key === 'res') return visibleCols.res;
    if (key === 'duration') return visibleCols.duration;
    if (key === 'size') return visibleCols.size;
    if (key === 'bitrate') return visibleCols.bitrate;
    if (key === 'status') return visibleCols.status;
    return true;
  }

  let colSpan = $derived(
    3
    + (visibleCols.rowNum ? 1 : 0)
    + ((visibleCols.preview && showPreviewCol) ? 1 : 0)
    + (visibleCols.codec ? 1 : 0)
    + (visibleCols.res ? 1 : 0)
    + (visibleCols.duration ? 1 : 0)
    + (visibleCols.size ? 1 : 0)
    + (visibleCols.bitrate ? 1 : 0)
    + (compact ? 1 : 0)
    + (visibleCols.status ? 1 : 0)
  );


  function onThumbError(event: Event) {
    (event.currentTarget as HTMLImageElement).classList.add('is-empty');
  }

  function onThumbLoad(event: Event) {
    (event.currentTarget as HTMLImageElement).classList.remove('is-empty');
  }

  let rowGroups = $derived.by(() => {
    const groups: QueueRowState[][] = [];
    for (let index = 0; index < rows.length; index += 200) groups.push(rows.slice(index, index + 200));
    return groups;
  });
  const columns: [string, string][] = [
    ['file', 'File'], ['codec', 'Codec'], ['res', 'Resolution'], ['duration', 'Duration'],
    ['size', 'Size'], ['bitrate', 'Bitrate'], ['target', 'Target Recipe'], ['status', 'Status'],
  ];

  $effect(() => {
    if (masterInput) masterInput.indeterminate = someChecked;
  });

  function updateHeader(next: EncodeQueueSurfaceState) {
    compact = next.compact;
    viewMode = next.viewMode ?? 'list';
    showPreviewCol = next.showPreviewCol ?? true;
    visibleCols = next.visibleCols ?? defaultVisibleCols(showPreviewCol);
    metricBarMode = next.metricBarMode ?? 'size';
    sortColumn = next.sortColumn;
    sortDirection = next.sortDirection;
    activeFilters = next.activeFilters;
    allChecked = next.allChecked;
    someChecked = next.someChecked;
    emptyMessage = next.emptyMessage ?? null;
    virtualTotalPx = next.virtualTotalPx ?? 0;
    virtualTopPx = next.virtualTopPx ?? 0;
    virtualBottomPx = next.virtualBottomPx ?? 0;
    galleryCols = next.galleryCols ?? 0;
  }

  export function update(next: EncodeQueueSurfaceState): void {
    flushSync(() => {
      updateHeader(next);
      const nextRows = next.rows.map((data) => {
        const existing = rowsById.get(data.id);
        if (!existing) return new QueueRowState(data);
        existing.replace(data);
        return existing;
      });
      selectedId = next.rows.find((row) => row.selected)?.id ?? null;
      if (openMenuRowId && !nextRows.some((row) => row.id === openMenuRowId)) openMenuRowId = null;
      if (rows.length === nextRows.length && rows.every((row, index) => row === nextRows[index])) return;
      rows = nextRows;
      rowsById = new Map(nextRows.map((row) => [row.id, row]));
    });
  }

  export function updateProgress(id: string, progress: EncodeQueueRow['progress']): void {
    const row = rowsById.get(id);
    if (row) row.progress = progress;
  }

  export function updateRow(id: string, patch: Partial<EncodeQueueRow>): void {
    const row = rowsById.get(id);
    if (!row) return;
    if ('progress' in patch) row.progress = patch.progress ?? null;
    row.data = { ...row.data, ...patch };
  }

  export function updateVisibility(visibleIds: Set<string>, state: EncodeQueueSurfaceState): void {
    if (rows.length !== state.rows.length) {
      update({
        ...state,
        rows: state.rows.map((row) => ({ ...row, visible: visibleIds.has(row.id) })),
      });
      return;
    }
    flushSync(() => {
      updateHeader(state);
      for (const row of rows) row.visible = visibleIds.has(row.id);
    });
  }

  export function updateSelection(id: string, checked: boolean): void {
    const row = rowsById.get(id);
    if (row) row.checked = checked;
  }

  export function updateSelected(id: string): void {
    flushSync(() => {
      const previous = selectedId && rowsById.get(selectedId);
      const next = rowsById.get(id);
      if (previous) previous.selected = false;
      if (next) next.selected = true;
      selectedId = id;
    });
  }

  export function getTable(): HTMLTableElement | null {
    return tableElement || null;
  }

  export function updateMasterSelection(all: boolean, some: boolean): void {
    flushSync(() => {
      allChecked = all;
      someChecked = some;
    });
  }

  const inFlightRowActions = new Set<string>();

  function runGuardedAction(id: string, action: string): void {
    if (action === 'details') {
      props.onAction(id, action);
      return;
    }
    const key = `${id}:${action}`;
    if (inFlightRowActions.has(key)) return;
    inFlightRowActions.add(key);
    try {
      const res = props.onAction(id, action) as unknown;
      Promise.resolve(res).finally(() => {
        setTimeout(() => {
          inFlightRowActions.delete(key);
        }, 180);
      });
    } catch {
      inFlightRowActions.delete(key);
    }
  }

  let lastCheckboxShiftKey = false;

  function onTableClick(event: MouseEvent) {
    if (!(event.target instanceof Element)) return;
    const target = event.target;
    const directChk = target.closest<HTMLInputElement>('input.job-chk');
    if (directChk) {
      lastCheckboxShiftKey = event.shiftKey;
      return;
    }
    const chkCell = target.closest<HTMLTableCellElement>('td.col-chk');
    if (chkCell && !target.closest('input')) {
      const chk = chkCell.querySelector<HTMLInputElement>('input.job-chk');
      const rowId = chkCell.closest<HTMLTableRowElement>('tr[data-job-id]')?.dataset.jobId;
      if (chk && !chk.disabled && rowId) {
        if (event.shiftKey) window.getSelection()?.removeAllRanges();
        props.onToggleSelection(rowId, !chk.checked, event.shiftKey);
      }
      return;
    }
    const row = target.closest<HTMLTableRowElement>('tr[data-job-id], tr[data-detail-job-id]');
    const id = row?.dataset.jobId ?? row?.dataset.detailJobId;
    if (!id) return;
    const button = target.closest<HTMLButtonElement>('button');
    if (button?.dataset.rowAction) {
      if (button.disabled) return;
      const action = button.dataset.rowAction;
      openMenuRowId = null;
      if (action === 'details') {
        props.onAction(id, action);
        return;
      }
      if (button.dataset.inFlight === '1') return;
      button.dataset.inFlight = '1';
      button.disabled = true;
      try {
        const res = props.onAction(id, action) as unknown;
        Promise.resolve(res).finally(() => {
          setTimeout(() => {
            delete button.dataset.inFlight;
            button.disabled = false;
          }, 180);
        });
      } catch {
        delete button.dataset.inFlight;
        button.disabled = false;
      }
    } else if (!button && !target.closest('input') && !target.closest('.qp-row-menu-wrap') && row?.dataset.jobId) {
      if (event.shiftKey) {
        window.getSelection()?.removeAllRanges();
        const chk = row.querySelector<HTMLInputElement>('input.job-chk');
        if (chk && !chk.disabled) {
          props.onToggleSelection(id, !chk.checked, true);
        }
      }
      props.onSelect(id);
    }
  }

  function onTableChange(event: Event) {
    const input = event.target;
    if (!(input instanceof HTMLInputElement) || !input.classList.contains('job-chk')) return;
    const id = input.closest<HTMLTableRowElement>('tr[data-job-id]')?.dataset.jobId;
    const shift = lastCheckboxShiftKey;
    lastCheckboxShiftKey = false;
    if (id) props.onToggleSelection(id, input.checked, shift);
  }

  function delegateRowEvents(table: HTMLTableElement) {
    table.addEventListener('click', onTableClick);
    table.addEventListener('change', onTableChange);
    return {
      destroy() {
        table.removeEventListener('click', onTableClick);
        table.removeEventListener('change', onTableChange);
      },
    };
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

  function openContextMenu(event: MouseEvent | KeyboardEvent, row: EncodeQueueRow): void {
    if (row.placeholder) return;
    const point = contextMenuPoint(event);
    if (!point) return;
    event.preventDefault();
    event.stopPropagation();
    openMenuRowId = null;
    openMenuTriggerEl = null;
    const checkedIds = props.getCheckedIds?.() ?? rows
      .filter((r) => r.visible && r.checked && !r.data.placeholder)
      .map((r) => r.id);
    if (checkedIds.length > 1 && checkedIds.includes(row.id)) {
      ctxMenu = { point, rowId: row.id, batchIds: checkedIds };
    } else {
      props.onSelect(row.id);
      ctxMenu = { point, rowId: row.id, batchIds: [] };
    }
  }

  function contextQuickActions(row: EncodeQueueRow): QuickAction[] {
    const entries: QuickAction[] = [];
    const reveal = [...row.actions, ...(row.overflowActions || [])].find((a) => a.id === 'reveal-source');
    if (reveal && !reveal.disabled) entries.push({
      id: reveal.id, label: reveal.label, caption: 'Reveal', icon: 'reveal',
      run: () => { closeMenu(true); runGuardedAction(row.id, reveal.id); },
    });
    entries.push({
      id: 'copy-name', label: 'Copy File Name', caption: 'Name', icon: 'copy-name',
      run: () => {
        closeMenu(true);
        navigator.clipboard?.writeText(row.name).then(() => showToast('Copied file name', 'ok'), () => showToast('Failed to copy file name', 'warn'));
      },
    });
    if (row.sourcePath && !row.sourcePath.startsWith('mock://')) entries.push({
      id: 'copy-source', label: 'Copy Source Path', caption: 'Path', icon: 'copy-path',
      run: () => {
        closeMenu(true);
        navigator.clipboard?.writeText(row.sourcePath).then(() => showToast('Copied source path', 'ok'), () => showToast('Failed to copy path', 'warn'));
      },
    });
    return entries;
  }

  $effect(() => {
    if (ctxMenu && !rowsById.get(ctxMenu.rowId)?.visible) closeMenu();
  });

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

<svelte:window onclick={handleWindowClick} onkeydown={handleWindowKeydown} />

{#if viewMode === 'gallery'}
  <div class="tc-gallery-wrap">
    <div class="tc-gallery-head">
      <label class="inline-row" style="gap:6px;cursor: default;font-size:12px;" title={!hasSelectableVisible ? 'No visible selectable files to toggle' : (allChecked || someChecked) ? 'Clear selection' : 'Select all visible files'}>
        <input id="tc-chk-master" bind:this={masterInput} type="checkbox" checked={allChecked} disabled={!hasSelectableVisible} title={!hasSelectableVisible ? 'No visible selectable files to toggle' : (allChecked || someChecked) ? 'Clear selection' : 'Select all visible files'} aria-label="Toggle all visible selectable files" onchange={(event) => { const next = !(allChecked || someChecked); event.currentTarget.checked = next; props.onToggleAll(next); }} />
        <span class="muted">Select all visible</span>
      </label>
    </div>
    {#if rows.length === 0 && emptyMessage}
      <div class="tc-filter-empty"><strong>{emptyMessage}</strong></div>
    {:else if rows.length > 0 && !hasVisibleRows}
      <div class="tc-filter-empty">
        <strong>No videos match the current filters</strong>
        <p class="muted">Adjust or clear active search and filter rules to see all {rows.length.toLocaleString()} videos in this tab.</p>
        {#if props.onClearFilters}
          <button type="button" class="btn btn-sm btn-secondary" onclick={() => props.onClearFilters?.()}>Clear Filters</button>
        {/if}
      </div>
    {:else}
    {#if virtualTopPx > 0}
      <div class="tc-virtual-gallery-spacer" style:height={`${virtualTopPx}px`} aria-hidden="true"></div>
    {/if}
    <div class="tc-gallery-grid" bind:clientWidth={galleryGridWidth} style:grid-template-columns={galleryCols > 0 ? `repeat(${galleryCols}, minmax(0, 1fr))` : undefined}>
      {#each rows as state (state.id)}
        {@const row = state.data}
        {@const progress = state.progress}
        {#if state.visible}
          {#if row.placeholder}
            <div class="tc-gallery-card tc-gallery-skeleton" aria-hidden="true">
              <div class="tc-gallery-thumb"><span class="ms-skel-bar" style="width:100%;height:100%;"></span></div>
              <div class="tc-gallery-body">
                <span class="ms-skel-bar" style="width:70%;height:12px;"></span>
                <span class="ms-skel-bar" style="width:45%;height:10px;margin-top:6px;"></span>
              </div>
            </div>
          {:else}
            {@const plan = planVideoActions(row, galleryActionWidth)}
            {@const badgeLabel = row.selectionBadge ? (state.checked ? 'Selected' : 'Ready') : row.status}
            <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
            <article
              class="tc-gallery-card"
              class:selected={state.selected}
              class:tc-unchecked={row.selectable && !state.checked}
              data-job-id={row.id}
              data-workspace-job={row.id}
              draggable="true"
              tabindex="-1"
              oncontextmenu={(event) => openContextMenu(event, row)}
              onclick={(event) => {
                const target = event.target as Element | null;
                if (target?.closest('button, input, label')) return;
                if (event.shiftKey && row.selectable) {
                  window.getSelection()?.removeAllRanges();
                  props.onToggleSelection(row.id, !state.checked, true);
                }
                props.onSelect(row.id);
              }}
              onkeydown={(event) => {
                if (contextMenuKey(event)) openContextMenu(event, row);
                else if (event.key === 'Enter' && event.target === event.currentTarget) props.onSelect(row.id);
              }}
            >
              <div class="tc-gallery-thumb" title={row.posterError ? `Preview unavailable: ${row.posterError}` : undefined}>
                <div class="tc-thumb-placeholder" aria-hidden="true">
                  {#if row.posterError}
                    <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="var(--warn, #f59e0b)" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3Z"/><path d="M12 9v4"/><path d="M12 17h.01"/></svg>
                    <button type="button" class="btn-link" style="font-size:10px;" title={`Retry preview: ${row.posterError}`} onclick={(event) => { event.stopPropagation(); props.onRetryPoster?.(row.id); }}>Retry</button>
                  {:else}
                    <svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6"><rect x="2" y="4" width="20" height="16" rx="2"/><polygon points="10 9 15 12 10 15 10 9" fill="currentColor" stroke="none"/></svg>
                  {/if}
                </div>
                {#if row.posterUrl}
                  <img src={row.posterUrl} alt="" decoding="async" onload={onThumbLoad} onerror={onThumbError} />
                {/if}
                <label class="tc-card-chk" title={row.selectable ? `Select ${row.name}` : 'Already queued'}>
                  <input type="checkbox" class="job-chk" checked={state.checked} disabled={!row.selectable} onclick={(event) => { lastCheckboxShiftKey = event.shiftKey; }} onchange={(event) => { const shift = lastCheckboxShiftKey; lastCheckboxShiftKey = false; props.onToggleSelection(row.id, event.currentTarget.checked, shift); }} />
                </label>
                {#if !row.selectionBadge || state.checked}
                  <span class="badge tc-card-status"
                    class:badge-active={row.selectionBadge ? state.checked : row.statusClass === 'active'}
                    class:badge-neutral={!row.selectionBadge && row.statusClass === 'neutral'}
                    class:badge-ok={row.statusClass === 'ok'}
                    class:badge-warn={row.statusClass === 'warn'}
                    class:badge-err={row.statusClass === 'err'}
                    title={badgeLabel}
                  >{badgeLabel}</span>
                {/if}
                <div class="tc-gallery-thumb-meta">
                  <span class="tc-thumb-pill" class:is-warn={row.modernCodec}>{row.codec}</span>
                  {#if row.resolution && row.resolution !== '—'}<span class="tc-thumb-pill">{row.resolution}</span>{/if}
                  {#if row.duration && row.duration !== '—'}<span class="tc-thumb-pill tc-thumb-pill-right">{row.duration}</span>{/if}
                </div>
              </div>
              <div class="tc-gallery-body">
                {#if metricBarMode !== 'off' && row.metricPercent > 0}
                  <div class="tc-gallery-metric-bg" class:is-bitrate={metricBarMode === 'bitrate'} class:is-duration={metricBarMode === 'duration'} style:width={`${row.metricPercent}%`} aria-hidden="true"></div>
                {/if}
                <div class="inline-row" style="gap:5px;min-width:0;">
                  <div class="tc-gallery-title truncate" title={row.sourcePath}>{row.name}</div>
                  {#if (row.duplicateContentCount ?? 1) >= 2}
                    <span class="qp-dup-badge tabular-nums" title={`Duplicate file (${row.duplicateContentCount} copies) — encodes once and applies to all copies`}>Dup {row.duplicateContentCount}×</span>
                  {/if}
                  {#if row.reusedFrom}
                    <span class="qp-reused-badge" title={`Reused verified encode from ${row.reusedFrom}`}>Reused</span>
                  {/if}
                </div>
                <div class="tc-gallery-sub tabular-nums">
                  <strong>{row.size}</strong>
                  <span>·</span>
                  <span>{row.bitrate}</span>
                  {#if row.shared}<span class="badge badge-warn" title={row.shared}>{row.shared}</span>{/if}
                </div>
                {#if progress}
                  <div class="tabular-nums" style="margin-top:4px;">
                    <div style="font-size:10.5px;font-weight:600;color:var(--accent-text);" class="truncate">{progress.summary}</div>
                    <ProgressBar pct={progress.percent} height={4} style="margin-top:2px;" ariaLabel={progress.summary} />
                  </div>
                {/if}
                <div class="tc-gallery-actions tc-row-actions">
                  {#each plan.inline as { action, width } (action.id)}
                    <button type="button" class={action.className} style:width={width + 'px'} title={action.title} aria-label={action.title} disabled={Boolean(action.disabled)} onclick={() => { if (!action.disabled) runGuardedAction(row.id, action.id); }}>
                      {#if action.id === 'reveal-source'}
                        <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z" /></svg>
                      {:else}{action.shortLabel ?? action.label}{/if}
                    </button>
                  {/each}
                  {#if plan.overflow.length > 0}
                    <div class="qp-row-menu-wrap">
                      <button type="button" class="btn btn-sm btn-ghost qp-row-menu-trigger" aria-haspopup="menu" aria-expanded={openMenuRowId === row.id} aria-label={`More actions for ${row.name}`} title="More actions" onclick={(event) => { event.stopPropagation(); toggleRowMenu(row.id, event.currentTarget); }}>⋯</button>
                      {#if openMenuRowId === row.id}
                        <div class="qp-row-menu is-fixed" role="menu" use:positionMenu>
                          {#each plan.overflow as action (action.id)}
                            <button type="button" role="menuitem" class="qp-row-menu-item" class:is-danger={action.id === 'delete-source' || action.id === 'remove'} title={action.title} disabled={Boolean(action.disabled)} onclick={(event) => { event.stopPropagation(); closeMenu(); if (!action.disabled) runGuardedAction(row.id, action.id); }}>{action.label}</button>
                          {/each}
                        </div>
                      {/if}
                    </div>
                  {/if}
                  {#if plan.remove}
                    {@const action = plan.remove}
                    <button type="button" class={action.className} title={action.title} aria-label={action.title} disabled={Boolean(action.disabled)} onclick={() => { if (!action.disabled) runGuardedAction(row.id, action.id); }}>{action.label}</button>
                  {/if}
                </div>
              </div>
            </article>
          {/if}
        {/if}
      {/each}
    </div>
    {#if virtualBottomPx > 0}
      <div class="tc-virtual-gallery-spacer" style:height={`${virtualBottomPx}px`} aria-hidden="true"></div>
    {/if}
    {/if}
  </div>
{:else}
<table bind:this={tableElement} use:delegateRowEvents class="transcode-table tc-fixed encode-queue-surface" class:tc-compact-table={compact} class:tc-virtual-table={virtualTotalPx > 0}>
  <thead>
    <tr>
      <th class="col-chk" onclick={(event) => {
        if (event.target instanceof Element && event.target.closest('input')) return;
        if (masterInput && !masterInput.disabled) props.onToggleAll(!(allChecked || someChecked));
      }}><input id="tc-chk-master" bind:this={masterInput} type="checkbox" checked={allChecked} disabled={!hasSelectableVisible} title={!hasSelectableVisible ? 'No visible selectable files to toggle' : (allChecked || someChecked) ? 'Clear selection' : 'Select all visible files'} aria-label="Toggle all visible selectable files" onchange={(event) => { const next = !(allChecked || someChecked); event.currentTarget.checked = next; props.onToggleAll(next); }} /></th>
      {#if visibleCols.rowNum}
        <th class="col-rownum muted tabular-nums">#</th>
      {/if}
      {#if showPreviewCol && visibleCols.preview}
        <th class="col-preview">Preview</th>
      {/if}
      {#each columns.filter(([key]) => (compact || key !== 'target') && isColVisible(key)) as [key, label] (key)}
        <th class:col-th={!compact} class:col-th-right={key === 'size' || key === 'bitrate'} data-col-hdr={key} aria-sort={sortColumn === key ? (sortDirection === 'asc' ? 'ascending' : 'descending') : 'none'} style={key === 'size' || key === 'bitrate' ? 'text-align:right;' : ''}>
          <span class="col-th-inner" class:col-th-has-tight-icon={key === 'duration'}>
            <button type="button" class="col-sort-btn" class:is-sorted={sortColumn === key} data-col-sort={key} title={`Sort by ${label}`} aria-label={`Sort by ${label}`} onclick={() => props.onSort(key)}>
              <span class="col-hdr-label">{label}</span>{#if key === 'duration'}<span class="col-hdr-icon-tight" aria-hidden="true"><svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><polyline points="12 7 12 12 15.5 14"/></svg></span>{/if}<span class="col-sort-icon" aria-hidden="true">{sortColumn === key ? (sortDirection === 'asc' ? '↑' : '↓') : '⇅'}</span>
            </button>
            <button type="button" class="col-flt-btn" class:is-filtered={activeFilters[key]} data-col-flt={key} title={`Filter ${label}`} aria-label={`Filter by ${label}`} onclick={(event) => props.onFilter(key, event.currentTarget)}>
              <svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polygon points="22 3 2 3 10 12.46 10 19 14 21 14 12.46 22 3" /></svg>
            </button>
          </span>
          {#if !compact}<span class="col-resize-handle" data-resize-col={key} title="Drag to resize · Double-click to reset widths"></span>{/if}
        </th>
      {/each}
      {#if compact}<th>Actions</th>{:else}<th class="col-th" style="text-align:right;" bind:offsetWidth={actionWidth}>Actions<span class="col-resize-handle" data-resize-col="actions" title="Drag to resize · Double-click to reset widths"></span></th>{/if}
    </tr>
  </thead>
  {#if virtualTopPx > 0}
    <tbody aria-hidden="true" class="tc-virtual-spacer"><tr style:height={`${virtualTopPx}px`}><td colspan={colSpan}></td></tr></tbody>
  {/if}
  {#each rowGroups as group, groupIndex (groupIndex)}
    <tbody class:tc-compact-group={compact} style={virtualTotalPx === 0 && compact ? `--tc-estimated-group-height:${group.filter((row) => row.visible).length * 48}px` : undefined}>
    {#each group as state, rowInGroupIndex (state.id)}
      {@const row = state.data}
      {@const rowNum = row.slotIndex != null ? row.slotIndex + 1 : groupIndex * 200 + rowInGroupIndex + 1}
      {@const progress = state.progress}
      {#if row.placeholder}
      <tr class="tc-row tc-placeholder-row" class:tc-compact-row={compact} aria-hidden="true">
        <td class="col-chk"><span class="ms-skel-box"></span></td>
        {#if visibleCols.rowNum}<td data-col="rowNum" class="col-rownum muted tabular-nums" style="font-size:11px;">{rowNum}</td>{/if}
        {#if showPreviewCol && visibleCols.preview}<td data-col="preview" class="col-preview"><span class="ms-skel-bar" style="width:68px;height:38px;border-radius:5px;display:block;"></span></td>{/if}
        <td data-col="file" class="min-w-0">
          <div class="inline-row" style="gap:8px;min-width:0;">
            <span class="muted tabular-nums" style="font-size:11px;min-width:44px;">{row.name}</span>
            <div class="min-w-0" style="flex:1;display:flex;flex-direction:column;gap:4px;">
              <span class="ms-skel-bar" style="width:58%;height:11px;"></span>
              <span class="ms-skel-bar" style="width:38%;height:9px;"></span>
            </div>
          </div>
        </td>
        {#if visibleCols.codec}<td data-col="codec"><span class="ms-skel-bar" style="width:44px;height:14px;"></span></td>{/if}
        {#if visibleCols.res}<td data-col="res"><span class="ms-skel-bar" style="width:52px;height:12px;"></span></td>{/if}
        {#if visibleCols.duration}<td data-col="duration"><span class="ms-skel-bar" style="width:40px;height:12px;"></span></td>{/if}
        {#if visibleCols.size}<td data-col="size" style="text-align:right;"><span class="ms-skel-bar" style="width:54px;height:12px;margin-left:auto;"></span></td>{/if}
        {#if visibleCols.bitrate}<td data-col="bitrate" style="text-align:right;"><span class="ms-skel-bar" style="width:46px;height:12px;margin-left:auto;"></span></td>{/if}
        {#if compact}<td><span class="ms-skel-bar" style="width:60px;height:12px;"></span></td>{/if}
        {#if visibleCols.status}<td data-col="status"><span class="ms-skel-bar" style="width:52px;height:16px;border-radius:999px;"></span></td>{/if}
        <td data-col="actions" style="text-align:right;"><span class="ms-skel-bar" style="width:42px;height:18px;margin-left:auto;"></span></td>
      </tr>
      {:else}
      <tr hidden={!state.visible} class="tc-row" class:tc-compact-row={compact} class:selected={state.selected} class:tc-unchecked={row.selectable && !(state.checked)} class:menu-open={openMenuRowId === row.id || ctxMenu?.rowId === row.id} tabindex="-1" data-job-id={row.id} data-workspace-job={row.id} draggable="true" onkeydown={(event) => { if (contextMenuKey(event)) openContextMenu(event, row); }} oncontextmenu={(event) => openContextMenu(event, row)}>
        <td class="col-chk"><input type="checkbox" class="job-chk" checked={state.checked} disabled={!row.selectable} title={row.selectable ? `Select ${row.name}` : 'Already queued'} aria-label={`Select ${row.name}`} /></td>
        {#if visibleCols.rowNum}<td data-col="rowNum" class="col-rownum muted tabular-nums" style="font-size:11px;">{rowNum}</td>{/if}
        {#if showPreviewCol && visibleCols.preview}
          <td data-col="preview" class="col-preview">
            <div class="tc-thumb" title={row.posterError ? `Preview unavailable: ${row.posterError}` : undefined}>
              <div class="tc-thumb-placeholder" aria-hidden="true">
                {#if row.posterError}
                  <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="var(--warn, #f59e0b)" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3Z"/><path d="M12 9v4"/><path d="M12 17h.01"/></svg>
                  <button type="button" class="btn-link" style="font-size:10px;" title={`Retry preview: ${row.posterError}`} onclick={(event) => { event.stopPropagation(); props.onRetryPoster?.(row.id); }}>Retry</button>
                {:else}
                  <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><rect x="2" y="4" width="20" height="16" rx="2"/><polygon points="10 9 15 12 10 15 10 9" fill="currentColor" stroke="none"/></svg>
                {/if}
              </div>
              {#if row.posterUrl}
                <img src={row.posterUrl} alt="" decoding="async" onload={onThumbLoad} onerror={onThumbError} />
              {/if}
            </div>
          </td>
        {/if}
        <td data-col="file" class="min-w-0" class:tc-compact-file={compact}>
          {#if compact}
            <button type="button" class="job-chevron" class:open={row.expanded} aria-expanded={row.expanded} title="Toggle stream tracks" aria-label={row.expanded ? 'Hide stream tracks' : 'Show stream tracks'} data-row-action="details">
              <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="9 18 15 12 9 6" /></svg>
            </button>
            <div class="tc-compact-file-text">
              <div class="inline-row" style="gap:5px;min-width:0;">
                <span class="job-name truncate" title={row.sourcePath}>{row.name}</span>
                {#if (row.duplicateContentCount ?? 1) >= 2}
                  <span class="qp-dup-badge tabular-nums" title={`Duplicate file (${row.duplicateContentCount} copies) — encodes once and applies to all copies`}>Dup {row.duplicateContentCount}×</span>
                {/if}
                {#if row.reusedFrom}
                  <span class="qp-reused-badge" title={`Reused verified encode from ${row.reusedFrom}`}>Reused</span>
                {/if}
              </div>
              <small class="tc-compact-path mono muted truncate" title={row.relativePath}>{row.relativePath}</small>
              {#if row.shared}<span class="tc-compact-shared badge badge-warn">{row.shared}</span>{/if}
            </div>
          {:else}
          <div class="inline-row" style="gap:6px;min-width:0;">
            <button type="button" class="job-chevron" class:open={row.expanded} aria-expanded={row.expanded} title="Toggle stream tracks" aria-label={row.expanded ? 'Hide stream tracks' : 'Show stream tracks'} data-row-action="details">
              <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><polyline points="9 18 15 12 9 6" /></svg>
            </button>
            <span class="job-status-icon" class:running={row.iconKind === 'running'} class:done={row.iconKind === 'done'} class:failed={row.iconKind === 'failed'} class:paused={row.iconKind === 'paused'}>
              {#if row.iconKind === 'running'}<svg class="ms-spinner" width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><path d="M21 12a9 9 0 1 1-6.219-8.56" stroke-linecap="round" /></svg>
              {:else if row.iconKind === 'done'}<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.3" stroke-linecap="round" stroke-linejoin="round"><path d="M22 11.08V12a10 10 0 1 1-5.93-9.14" /><polyline points="22 4 12 14.01 9 11.01" /></svg>
              {:else if row.iconKind === 'failed'}<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10" /><line x1="12" y1="8" x2="12" y2="12" /><line x1="12" y1="16" x2="12.01" y2="16" /></svg>
              {:else if row.iconKind === 'paused'}<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10" /><line x1="10" y1="15" x2="10" y2="9" /><line x1="14" y1="15" x2="14" y2="9" /></svg>
              {:else}<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="12" cy="12" r="9" /><polyline points="12 7 12 12 15 14" /></svg>{/if}
            </span>
            <div class="min-w-0" class:tc-compact-file-text={compact} style="flex:1;overflow:hidden;">
              <div class="inline-row" style="gap:5px;min-width:0;">
                <span class="job-name truncate" title={row.sourcePath}>{row.name}</span>
                {#if (row.duplicateContentCount ?? 1) >= 2}
                  <span class="qp-dup-badge tabular-nums" title={`Duplicate file (${row.duplicateContentCount} copies) — encodes once and applies to all copies`}>Dup {row.duplicateContentCount}×</span>
                {/if}
                {#if row.reusedFrom}
                  <span class="qp-reused-badge" title={`Reused verified encode from ${row.reusedFrom}`}>Reused</span>
                {/if}
                {#if row.shared}<span class="badge badge-warn" style="flex-shrink:0;">{row.shared}</span>{/if}
              </div>
              <div class="mono muted truncate" class:tc-compact-path={compact} style="font-size:10.5px;" title={row.relativePath}>{row.relativePath}</div>
            </div>
          </div>
          {/if}
        </td>
        {#if visibleCols.codec}<td data-col="codec" class:tc-compact-codec={compact}>{#if compact}{row.codec}{:else}<span class="badge" class:badge-warn={row.modernCodec}>{row.codec}</span>{/if}</td>{/if}
        {#if visibleCols.res}<td data-col="res" class="tabular-nums muted" class:tc-compact-res={compact} title={row.resolution}>{row.resolution}</td>{/if}
        {#if visibleCols.duration}<td data-col="duration" class="tabular-nums muted" class:tc-compact-duration={compact}>{row.duration}</td>{/if}
        {#if visibleCols.size}<td data-col="size" class="tabular-nums" class:tc-compact-size={compact} style="text-align:right;font-weight:600;">{row.size}</td>{/if}
        {#if visibleCols.bitrate}<td data-col="bitrate" class="tabular-nums muted" class:tc-compact-bitrate={compact} style="text-align:right;">{row.bitrate}</td>{/if}
        {#if compact}<td class="tc-compact-recipe muted">{row.recipe}</td>{/if}
        {#if visibleCols.status}<td data-col="status" data-status-cell class:tc-compact-status={compact}>
          {#if progress}
            <div class="tabular-nums" style:min-width="0">
              <div class="truncate" style="font-size:11px;font-weight:600;color:var(--accent-text);" title={progress.summary}>{progress.summary}</div>
              <ProgressBar pct={progress.percent} height={5} style="margin-top:3px;" ariaLabel={progress.summary} />
            </div>
          {:else}
            {@const badgeLabel = row.selectionBadge ? (state.checked ? 'Selected' : 'Ready') : row.status}
            <div class="tc-video-status" title={badgeLabel}>
              <span class="badge"
                class:badge-active={row.selectionBadge ? state.checked : row.statusClass === 'active'}
                class:badge-neutral={!row.selectionBadge && row.statusClass === 'neutral'}
                class:badge-ok={row.statusClass === 'ok'}
                class:badge-warn={row.statusClass === 'warn'}
                class:badge-err={row.statusClass === 'err'}
                title={badgeLabel}
              >{compact || row.selectionBadge ? badgeLabel : (row.statusSummary ?? badgeLabel)}</span>
              {#if !compact && row.statusDetail}
                <span class="tc-video-status-detail muted tabular-nums">{row.statusDetail}</span>
              {/if}
            </div>
          {/if}
        </td>{/if}
        <td data-col="actions" class:col-actions={!compact} class:tc-compact-actions={compact} style="text-align:right;">
          {#if compact}
            {#each row.actions as action (action.id)}
              <button type="button" class={action.className} title={action.title} aria-label={action.title} disabled={Boolean(action.disabled)} data-row-action={action.id}>
                {#if action.id === 'reveal-source'}
                  <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z" /></svg>
                {:else}{action.label}{/if}
              </button>
            {/each}
          {:else}
            {@const plan = planVideoActions(row, actionWidth)}
            <div class="tc-row-actions">
              {#each plan.inline as { action, width } (action.id)}
                <button type="button" class={action.className} style:width={`${width}px`} title={action.title} aria-label={action.title} disabled={Boolean(action.disabled)} data-row-action={action.id}>
                  {#if action.id === 'reveal-source'}
                    <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z" /></svg>
                  {:else}{action.shortLabel ?? action.label}{/if}
                </button>
              {/each}
              {#if plan.overflow.length > 0}
                <div class="qp-row-menu-wrap">
                  <button type="button" class="btn btn-sm btn-ghost qp-row-menu-trigger" aria-haspopup="menu" aria-expanded={openMenuRowId === row.id} aria-label={`More actions for ${row.name}`} title="More actions" onclick={(event) => { event.stopPropagation(); toggleRowMenu(row.id, event.currentTarget); }}>⋯</button>
                  {#if openMenuRowId === row.id}
                    <div class="qp-row-menu is-fixed" role="menu" use:positionMenu>
                      {#each plan.overflow as action (action.id)}
                        <button type="button" role="menuitem" class="qp-row-menu-item" class:is-danger={action.id === 'delete-source'} title={action.title} disabled={Boolean(action.disabled)} data-row-action={action.id}>{action.label}</button>
                      {/each}
                    </div>
                  {/if}
                </div>
              {/if}
              {#if plan.remove}
                <button type="button" class={plan.remove.className} title={plan.remove.title} aria-label={plan.remove.title} disabled={Boolean(plan.remove.disabled)} data-row-action={plan.remove.id}>{plan.remove.label}</button>
              {/if}
            </div>
          {/if}
        </td>
      </tr>
      {#if row.details}
      <tr class="tc-subrow tc-compact-detail" hidden={!state.visible}><td colspan={colSpan}>
          <div>{row.details.summary}</div>
          <table class="media-tracks-table"><thead><tr><th>#</th><th>Type</th><th>Codec</th><th>Lang</th><th>Specs</th></tr></thead><tbody>
            {#each row.details.tracks as track (`${track.index}-${track.type}`)}<tr><td>#{track.index}</td><td>{track.type}</td><td>{track.codec}</td><td>{track.language}</td><td>{track.specs}</td></tr>{/each}
          </tbody></table>
        </td></tr>
      {/if}
      {/if}
    {/each}
    </tbody>
  {/each}
  {#if virtualBottomPx > 0}
    <tbody aria-hidden="true" class="tc-virtual-spacer"><tr style:height={`${virtualBottomPx}px`}><td colspan={colSpan}></td></tr></tbody>
  {/if}
</table>
{#if rows.length > 0 && !hasVisibleRows}
  <div class="tc-filter-empty">
    <strong>No videos match the current filters</strong>
    <p class="muted">Adjust or clear active search and filter rules to see all {rows.length.toLocaleString()} videos in this tab.</p>
    {#if props.onClearFilters}
      <button type="button" class="btn btn-sm btn-secondary" onclick={() => props.onClearFilters?.()}>Clear Filters</button>
    {/if}
  </div>
{:else if rows.length === 0 && emptyMessage}
  <div class="tc-filter-empty"><strong>{emptyMessage}</strong></div>
{/if}
{/if}

{#if ctxMenu}
  {@const ctxRowState = rowsById.get(ctxMenu.rowId)}
  {@const ctxRow = ctxRowState?.data}
  <div class="qp-row-menu is-fixed ms-ctx-menu" role="menu" aria-label="Row actions" use:viewportContextMenu={{ point: ctxMenu.point, dismiss: closeMenu }}>
    {#if ctxMenu.batchIds.length > 1}
      <div class="muted truncate" style="font-size:10.5px;padding:4px 10px 6px;border-bottom:1px solid var(--border);margin-bottom:3px;font-weight:600;">
        {ctxMenu.batchIds.length} videos selected
      </div>
      <button type="button" role="menuitem" class="qp-row-menu-item" onclick={() => { const ids = ctxMenu!.batchIds; closeMenu(true); props.onBatchAction?.(ids, 'batch-start'); }}>Start / Add {ctxMenu.batchIds.length} to Queue</button>
      <button type="button" role="menuitem" class="qp-row-menu-item" onclick={() => { const ids = ctxMenu!.batchIds; closeMenu(true); props.onBatchAction?.(ids, 'batch-reload-probe'); }}>Reload ffprobe for {ctxMenu.batchIds.length} videos</button>
      <button type="button" role="menuitem" class="qp-row-menu-item" onclick={() => { const ids = ctxMenu!.batchIds; closeMenu(true); props.onBatchAction?.(ids, 'batch-forward'); }}>Forward {ctxMenu.batchIds.length} to Tab…</button>
      <button type="button" role="menuitem" class="qp-row-menu-item" onclick={() => { const ids = ctxMenu!.batchIds; closeMenu(true); props.onBatchAction?.(ids, 'batch-send-playground'); }}>Send {ctxMenu.batchIds.length} to Playground</button>
      <button type="button" role="menuitem" class="qp-row-menu-item" onclick={() => { const ids = ctxMenu!.batchIds; closeMenu(true); props.onBatchAction?.(ids, 'batch-clear-selection'); }}>Clear Selection</button>
      <button type="button" role="menuitem" class="qp-row-menu-item is-danger" onclick={() => { const ids = ctxMenu!.batchIds; closeMenu(true); props.onBatchAction?.(ids, 'batch-delete-sources'); }}>Delete {ctxMenu.batchIds.length} Source Video{ctxMenu.batchIds.length === 1 ? '' : 's'}…</button>
      <button type="button" role="menuitem" class="qp-row-menu-item is-danger" onclick={() => { const ids = ctxMenu!.batchIds; closeMenu(true); props.onBatchAction?.(ids, 'batch-remove'); }}>Remove {ctxMenu.batchIds.length} from Tab</button>
    {:else if ctxRow}
      {@const quickActions = contextQuickActions(ctxRow)}
      {@const revealInStrip = quickActions.some((a) => a.id === "reveal-source")}
      <div class="muted truncate" style="font-size:10.5px;padding:4px 10px 6px;border-bottom:1px solid var(--border);margin-bottom:3px;max-width:240px;" title={ctxRow.name}>
        {ctxRow.name}
      </div>
      <ContextQuickActions actions={quickActions} />
      {#if ctxRow.selectable}
        <button type="button" role="menuitem" class="qp-row-menu-item" onclick={() => { const id = ctxRow.id; closeMenu(true); runGuardedAction(id, 'enqueue-single'); }}>Add to Queue &amp; Start</button>
      {/if}
      {#each ctxRow.actions.filter((a) => a.id !== 'remove' && !(revealInStrip && a.id === 'reveal-source')) as action (action.id)}
        <button type="button" role="menuitem" class="qp-row-menu-item" disabled={Boolean(action.disabled)} title={action.title} onclick={() => { const id = ctxRow.id; closeMenu(true); if (!action.disabled) runGuardedAction(id, action.id); }}>{action.label}</button>
      {/each}
      {#each (ctxRow.overflowActions || []).filter((a) => a.id !== 'remove' && !(revealInStrip && a.id === 'reveal-source')) as action (action.id)}
        <button type="button" role="menuitem" class="qp-row-menu-item" class:is-danger={action.id === 'delete-source'} title={action.title} onclick={() => { const id = ctxRow.id; closeMenu(true); runGuardedAction(id, action.id); }}>{action.label}</button>
      {/each}
      <button type="button" role="menuitem" class="qp-row-menu-item" onclick={() => { const id = ctxRow.id; closeMenu(true); runGuardedAction(id, 'forward-single'); }}>Forward to Tab…</button>
      {#if ctxRow.sourcePath && !ctxRow.sourcePath.startsWith('mock://')}
        <button type="button" role="menuitem" class="qp-row-menu-item" onclick={() => { const id = ctxRow.id; closeMenu(true); runGuardedAction(id, 'send-playground'); }}>Send to Playground</button>
      {/if}
      {#if ctxRow.actions.some((a) => a.id === 'remove') || (ctxRow.overflowActions || []).some((a) => a.id === 'remove')}
        <button type="button" role="menuitem" class="qp-row-menu-item is-danger" onclick={() => { const id = ctxRow.id; closeMenu(true); runGuardedAction(id, 'remove'); }}>Remove from Tab</button>
      {/if}
    {/if}
  </div>
{/if}
