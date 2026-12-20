<script lang="ts">
  import { libraryRowKey, libraryView, type LibraryColumn, type LibraryItem } from './library-view.svelte';
  import { contextMenuKey, contextMenuPoint } from './components/queue-row-menu';
  import { emitAppEvent } from './chrome/events';
  import { formatBytesBinary as bytes, formatDurationOrDash as duration } from './format-media';

  const labels: Record<LibraryColumn, string> = {
    filename: 'Filename', media_type: 'Type', resolution: 'Resolution', codec: 'Codec', duration: 'Duration',
    size: 'Size', bitrate: 'Bitrate', integrity: 'Integrity', tags: 'Tags', path: 'Path',
  };

  interface TypeSegment {
    key: 'video' | 'image' | 'audio' | 'other';
    label: string;
    count: number;
    bytes: number;
    pct: number;
  }

  let pageStats = $derived.by(() => {
    const items = libraryView.items;
    let totalBytes = 0;
    let maxBytes = 0;
    let offlineCount = 0;
    let dupCount = 0;
    let selectedOnPage = 0;
    let selectedBytes = 0;
    const selectedSet = new Set(libraryView.selectedRowKeys);
    const buckets: Record<TypeSegment['key'], { label: string; count: number; bytes: number }> = {
      video: { label: 'Video', count: 0, bytes: 0 },
      image: { label: 'Image', count: 0, bytes: 0 },
      audio: { label: 'Audio', count: 0, bytes: 0 },
      other: { label: 'Other', count: 0, bytes: 0 },
    };

    for (const item of items) {
      const sz = Number.isFinite(item.size_bytes) && item.size_bytes > 0 ? item.size_bytes : 0;
      totalBytes += sz;
      if (sz > maxBytes) maxBytes = sz;
      if (!item.is_online) offlineCount++;
      if ((item.duplicate_group_count ?? 0) > 0) dupCount++;
      if (selectedSet.has(libraryRowKey(item))) {
        selectedOnPage++;
        selectedBytes += sz;
      }
      const key: TypeSegment['key'] = item.media_type === 'video' || item.media_type === 'image' || item.media_type === 'audio'
        ? item.media_type
        : 'other';
      buckets[key].count++;
      buckets[key].bytes += sz;
    }

    const segments: TypeSegment[] = (['video', 'image', 'audio', 'other'] as const)
      .filter((key) => buckets[key].count > 0)
      .map((key) => ({
        key,
        label: buckets[key].label,
        count: buckets[key].count,
        bytes: buckets[key].bytes,
        pct: totalBytes > 0 ? (buckets[key].bytes / totalBytes) * 100 : (buckets[key].count / Math.max(1, items.length)) * 100,
      }));

    return { totalBytes, maxBytes, offlineCount, dupCount, selectedOnPage, selectedBytes, segments };
  });

  let allPageSelected = $derived(
    libraryView.items.length > 0 && pageStats.selectedOnPage === libraryView.items.length,
  );
  let somePageSelected = $derived(
    pageStats.selectedOnPage > 0 && pageStats.selectedOnPage < libraryView.items.length,
  );

  function syncIndeterminate(node: HTMLInputElement, active: boolean) {
    node.indeterminate = active;
    return {
      update(next: boolean) {
        node.indeterminate = next;
      },
    };
  }

  function sizeBarPct(item: LibraryItem): number {
    if (!pageStats.maxBytes || !item.size_bytes || item.size_bytes <= 0) return 0;
    return Math.max(2, Math.min(100, Math.round((item.size_bytes / pageStats.maxBytes) * 100)));
  }

  function thumbnail(path: string | null): string | null {
    if (!path) return null;
    const normalized = path.replace(/\\/g, '/'); const marker = '/analysis_cache/'; const index = normalized.indexOf(marker);
    return index < 0 ? null : `thumb://localhost/${normalized.slice(index + marker.length).split('/').map(encodeURIComponent).join('/')}`;
  }
  function sort(column: LibraryColumn): void { emitAppEvent('ms-library-sort', { column }); }
  function select(item: LibraryItem, index: number, event: Event): void {
    const target = event.target;
    const mouse = event instanceof MouseEvent ? event : null;
    emitAppEvent('ms-library-select', { item, index, shiftKey: mouse?.shiftKey ?? false, ctrlKey: mouse?.ctrlKey ?? false, metaKey: mouse?.metaKey ?? false, checkbox: target instanceof HTMLInputElement });
  }
  function context(event: MouseEvent | KeyboardEvent, item: LibraryItem): void {
    const point = contextMenuPoint(event);
    if (!point) return;
    event.preventDefault();
    event.stopPropagation();
    emitAppEvent('ms-library-context', { item, point });
  }
  function toggleAll(event: Event): void {
    const target = event.currentTarget;
    if (target instanceof HTMLInputElement) emitAppEvent('ms-library-select-all', { selected: target.checked });
  }
  function cell(item: LibraryItem, column: LibraryColumn): string {
    switch (column) {
      case 'filename': return item.filename;
      case 'media_type': return item.media_type;
      case 'resolution': return item.width && item.height ? `${item.width}×${item.height}` : '—';
      case 'codec': return item.video_codec || '—';
      case 'duration': return libraryView.semantic ? item.integrity_status || '—' : duration(item.duration_secs);
      case 'size': return item.size_bytes ? bytes(item.size_bytes) : '—';
      case 'bitrate': return item.bitrate ? `${Math.round(item.bitrate / 1000)} kbps` : '—';
      case 'integrity': return item.integrity_status || '—';
      case 'tags': return item.tags.map((tag) => tag.name).join(', ') || '—';
      case 'path': return item.path;
    }
  }
  function isNumericCol(column: LibraryColumn): boolean {
    return column === 'size' || column === 'bitrate' || column === 'duration' || column === 'resolution';
  }
</script>

{#if libraryView.items.length > 0 && !libraryView.semantic}
  <div class="lib-summary-strip" aria-label="Storage composition summary">
    <div class="lib-summary-bar" role="img" aria-label={pageStats.segments.map((s) => `${s.label} ${Math.round(s.pct)}%`).join(', ')}>
      {#each pageStats.segments as seg (seg.key)}
        <span
          class="lib-seg lib-seg-{seg.key}"
          style:width={`${seg.pct.toFixed(2)}%`}
          title={`${seg.label}: ${seg.count} item${seg.count === 1 ? '' : 's'} · ${bytes(seg.bytes)} (${seg.pct.toFixed(1)}%)`}
        ></span>
      {/each}
    </div>
    <div class="lib-summary-meta tabular-nums">
      <div class="lib-summary-legend">
        {#each pageStats.segments as seg (seg.key)}
          <span class="lib-legend-item" title={`${bytes(seg.bytes)} (${seg.pct.toFixed(1)}% of this page)`}>
            <span class="lib-dot lib-seg-{seg.key}" aria-hidden="true"></span>
            <span class="lib-legend-name">{seg.label}</span>
            <span class="muted">{seg.count}</span>
            {#if seg.bytes > 0}
              <span class="muted lib-legend-bytes">· {bytes(seg.bytes)}</span>
            {/if}
          </span>
        {/each}
        {#if pageStats.dupCount > 0}
          <span class="badge" title="Items on this page linked to duplicate groups">{pageStats.dupCount} in dup groups</span>
        {/if}
        {#if pageStats.offlineCount > 0}
          <span class="badge badge-warn" title="Items on disconnected volumes">{pageStats.offlineCount} offline</span>
        {/if}
      </div>
      <div class="lib-summary-right">
        {#if pageStats.selectedOnPage > 0}
          <span class="lib-sel-readout">
            {pageStats.selectedOnPage} selected{#if libraryView.selectedRowKeys.length > pageStats.selectedOnPage} on page{/if} · {bytes(pageStats.selectedBytes)}
          </span>
        {:else if libraryView.totalCount > libraryView.items.length && libraryView.totalBytes > 0}
          <span class="muted">Page {bytes(pageStats.totalBytes)} / {bytes(libraryView.totalBytes)} total</span>
        {/if}
      </div>
    </div>
  </div>
{/if}

{#if libraryView.items.length === 0}
  <div class="lib-empty-state">
    <strong>No matching media items</strong>
    <span class="muted">Adjust your search or filters, or scan a library folder to populate the catalog.</span>
  </div>
{:else if libraryView.mode === 'table'}
  <div class="lib-table-wrap">
    <table class="dense-table" id="lib-table">
      <thead>
        <tr>
          <th style="width:28px">
            <input
              type="checkbox"
              checked={allPageSelected}
              use:syncIndeterminate={somePageSelected}
              aria-label="Select all items on this page"
              onchange={toggleAll}
            />
          </th>
          {#each libraryView.columns as column (column)}
            {@const isSorted = libraryView.sortBy === column}
            <th
              data-sort={column}
              class:is-num={isNumericCol(column)}
              aria-sort={isSorted ? (libraryView.sortDir === 'desc' ? 'descending' : 'ascending') : 'none'}
            >
              <button type="button" class="th-sort-btn" class:is-active={isSorted} onclick={() => sort(column)}>
                <span>{labels[column] ?? column}</span>
                {#if isSorted}
                  <svg class="sort-chevron" width="10" height="10" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                    {#if libraryView.sortDir === 'desc'}
                      <path d="M2.5 4.5 6 8l3.5-3.5" />
                    {:else}
                      <path d="M2.5 7.5 6 4l3.5 3.5" />
                    {/if}
                  </svg>
                {/if}
              </button>
            </th>
          {/each}
        </tr>
      </thead>
      <tbody>
        {#each libraryView.items as item, index (libraryRowKey(item))}
          {@const tags = item.tags.map((tag) => tag.name).join(', ')}
          {@const rowSelected = libraryView.selectedRowKeys.includes(libraryRowKey(item))}
          <tr
            tabindex="0"
            class:selected={rowSelected}
            class:offline-row={!item.is_online}
            onclick={(event) => select(item, index, event)}
            onkeydown={(event) => {
              if (contextMenuKey(event)) context(event, item);
              else if ((event.key === 'Enter' || event.key === ' ') && !(event.target instanceof HTMLInputElement)) {
                event.preventDefault();
                select(item, index, event);
              }
            }}
            oncontextmenu={(event) => context(event, item)}
          >
            <td>
              <input
                type="checkbox"
                aria-label={`Select ${item.filename}`}
                checked={rowSelected}
                onclick={(event) => event.stopPropagation()}
                onchange={(event) => select(item, index, event)}
              />
            </td>
            {#each libraryView.columns as column (column)}
              <td
                title={column === 'filename' || column === 'path' ? item.path : column === 'tags' ? tags : undefined}
                class:mono={column === 'path'}
                class:is-num={isNumericCol(column)}
                class:tabular-nums={isNumericCol(column)}
                class:size-cell={column === 'size'}
              >
                {#if column === 'size' && item.size_bytes > 0}
                  <span class="size-bar-fill" style:width={`${sizeBarPct(item)}%`} aria-hidden="true"></span>
                  <span class="size-cell-text">{cell(item, column)}</span>
                {:else}
                  {cell(item, column)}
                {/if}
                {#if column === 'filename'}
                  {#if !item.is_online}<span class="badge badge-warn lib-inline-badge">Offline</span>{/if}
                  {#if item.vr_projection}<span class="badge lib-inline-badge" title={`VR projection: ${item.vr_projection}`}>VR</span>{/if}
                  {#if (item.duplicate_group_count ?? 0) > 0}<span class="badge lib-inline-badge tabular-nums" title={`Appears in ${item.duplicate_group_count} duplicate group(s)`}>{item.duplicate_group_count} dup</span>{/if}
                {/if}
              </td>
            {/each}
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
{:else}
  <div class="lib-grid-wrap">
    {#each libraryView.items as item, index (libraryRowKey(item))}
      {@const src = thumbnail(item.thumbnail_path)}
      <div
        class="thumb-card"
        class:selected={libraryView.selectedRowKeys.includes(libraryRowKey(item))}
        role="button"
        tabindex="0"
        onclick={(event) => select(item, index, event)}
        onkeydown={(event) => {
          if (contextMenuKey(event)) context(event, item);
          else if (event.key === 'Enter' || event.key === ' ') {
            event.preventDefault();
            select(item, index, event);
          }
        }}
        oncontextmenu={(event) => context(event, item)}
      >
        {#if src}<img src={src} alt={item.filename} loading="lazy" />{:else}<div class="thumb-placeholder">{item.video_codec || item.media_type}</div>{/if}
        <div class="thumb-meta">
          <div class="thumb-title" title={item.filename}>{item.filename}</div>
          <div class="thumb-sub muted tabular-nums">
            <span>{item.width ? `${item.width}×${item.height}` : item.media_type}{item.duration_secs ? ` · ${duration(item.duration_secs)}` : ''}</span>
            {#if item.size_bytes > 0}<span>{bytes(item.size_bytes)}</span>{/if}
          </div>
          {#if !item.is_online || item.integrity_status === 'corrupted' || item.vr_projection || (item.duplicate_group_count ?? 0) > 0}
            <div class="thumb-badges">
              {#if !item.is_online}<span class="badge badge-warn">Offline</span>{/if}
              {#if item.integrity_status === 'corrupted'}<span class="badge badge-err">Corrupt</span>{/if}
              {#if item.vr_projection}<span class="badge">VR</span>{/if}
              {#if (item.duplicate_group_count ?? 0) > 0}<span class="badge tabular-nums">{item.duplicate_group_count} dup</span>{/if}
            </div>
          {/if}
        </div>
      </div>
    {/each}
  </div>
{/if}

<style>
  .lib-summary-strip {
    display: flex;
    flex-direction: column;
    gap: 5px;
    padding: 7px 10px 6px;
    background: var(--surface);
    border-bottom: 1px solid color-mix(in srgb, var(--border) 70%, transparent);
    flex-shrink: 0;
  }
  .lib-summary-bar {
    display: flex;
    width: 100%;
    height: 4px;
    border-radius: 999px;
    overflow: hidden;
    gap: 1px;
    background: color-mix(in srgb, var(--text) 7%, transparent);
  }
  .lib-seg {
    display: block;
    height: 100%;
    min-width: 3px;
  }
  .lib-seg-video { background: color-mix(in srgb, var(--accent) 72%, transparent); }
  .lib-seg-image { background: color-mix(in srgb, var(--ok) 68%, transparent); }
  .lib-seg-audio { background: color-mix(in srgb, var(--warn) 72%, transparent); }
  .lib-seg-other { background: color-mix(in srgb, var(--text-muted) 55%, transparent); }

  .lib-summary-meta {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 6px 12px;
    font-size: 11.5px;
  }
  .lib-summary-legend {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px 10px;
    min-width: 0;
  }
  .lib-legend-item {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    white-space: nowrap;
  }
  .lib-dot {
    width: 7px;
    height: 7px;
    border-radius: 2px;
    flex-shrink: 0;
  }
  .lib-legend-name { font-weight: 500; }
  .lib-summary-right {
    font-size: 11.5px;
    white-space: nowrap;
  }
  .lib-sel-readout {
    font-weight: 600;
    color: var(--text);
  }

  .lib-empty-state {
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 6px;
    padding: 36px 20px;
    text-align: center;
    font-size: 13px;
  }

  .th-sort-btn {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    border: 0;
    background: transparent;
    color: inherit;
    font: inherit;
    padding: 0;
    cursor: default;
    width: 100%;
    text-align: inherit;
  }
  .th-sort-btn.is-active { color: var(--text); }
  .is-num { text-align: right; }
  .is-num .th-sort-btn { justify-content: flex-end; }
  .sort-chevron { opacity: 0.85; flex-shrink: 0; }

  .size-cell {
    position: relative;
    min-width: 96px;
  }
  .size-bar-fill {
    position: absolute;
    inset: 3px 0 3px auto;
    border-radius: 3px 0 0 3px;
    background: color-mix(in srgb, var(--text) 7%, transparent);
    pointer-events: none;
  }
  .size-cell-text {
    position: relative;
    z-index: 1;
  }

  .lib-inline-badge {
    margin-left: 5px;
    vertical-align: middle;
  }

  .thumb-sub {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    margin-top: 2px;
  }
  .thumb-badges {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    margin-top: 4px;
  }

  .tabular-nums { font-variant-numeric: tabular-nums; }
</style>
