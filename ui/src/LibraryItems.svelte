<script lang="ts">
  import { libraryView, type LibraryColumn, type LibraryItem } from './library-view.svelte';
  const labels: Record<LibraryColumn, string> = {
    filename: 'Filename', media_type: 'Type', resolution: 'Resolution', codec: 'Codec', duration: 'Duration',
    size: 'Size', bitrate: 'Bitrate', integrity: 'Integrity', tags: 'Tags', path: 'Path',
  };
  function bytes(value: number): string {
    if (value === 0) return '0 B';
    const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB'];
    let amount = value; let unit = 0;
    while (amount >= 1024 && unit < units.length - 1) { amount /= 1024; unit += 1; }
    return `${amount.toFixed(unit === 0 ? 0 : amount >= 100 ? 1 : 2)} ${units[unit]}`;
  }
  function duration(value: number | null): string {
    if (value == null || !Number.isFinite(value) || value === 0) return '—';
    const seconds = Math.floor(value); const hours = Math.floor(seconds / 3600);
    const minutes = Math.floor((seconds % 3600) / 60); const rest = seconds % 60;
    return hours > 0 ? `${hours}:${String(minutes).padStart(2, '0')}:${String(rest).padStart(2, '0')}` : `${minutes}:${String(rest).padStart(2, '0')}`;
  }
  function thumbnail(path: string | null): string | null {
    if (!path) return null;
    const normalized = path.replace(/\\/g, '/'); const marker = '/analysis_cache/'; const index = normalized.indexOf(marker);
    return index < 0 ? null : `thumb://localhost/${normalized.slice(index + marker.length).split('/').map(encodeURIComponent).join('/')}`;
  }
  function sort(column: LibraryColumn): void { window.dispatchEvent(new CustomEvent('ms-library-sort', { detail: { column } })); }
  function select(item: LibraryItem, index: number, event: Event): void {
    const target = event.target;
    const mouse = event instanceof MouseEvent ? event : null;
    window.dispatchEvent(new CustomEvent('ms-library-select', { detail: { item, index, shiftKey: mouse?.shiftKey ?? false, ctrlKey: mouse?.ctrlKey ?? false, metaKey: mouse?.metaKey ?? false, checkbox: target instanceof HTMLInputElement } }));
  }
  function context(event: MouseEvent, item: LibraryItem): void {
    event.preventDefault(); window.dispatchEvent(new CustomEvent('ms-library-context', { detail: { item, x: event.clientX, y: event.clientY } }));
  }
  function toggleAll(event: Event): void {
    const target = event.currentTarget;
    if (target instanceof HTMLInputElement) window.dispatchEvent(new CustomEvent('ms-library-select-all', { detail: { selected: target.checked } }));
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
</script>

{#if libraryView.mode === 'table'}
  <div class="lib-table-wrap">
    <table class="dense-table" id="lib-table">
      <thead><tr><th style="width:26px"><input type="checkbox" aria-label="Select all items on this page" onchange={toggleAll} /></th>{#each libraryView.columns as column (column)}<th data-sort={column} aria-sort={libraryView.sortBy === column ? (libraryView.sortDir === 'desc' ? 'descending' : 'ascending') : 'none'}><button type="button" class="th-sort-btn" onclick={() => sort(column)}>{labels[column] ?? column}</button></th>{/each}</tr></thead>
      <tbody>
        {#each libraryView.items as item, index (item.file_key)}
          {@const tags = item.tags.map((tag) => tag.name).join(', ')}
          <tr tabindex="0" class:selected={libraryView.selectedFileKeys.includes(item.file_key)} class:offline-row={!item.is_online} onclick={(event) => select(item, index, event)} onkeydown={(event) => { if ((event.key === 'Enter' || event.key === ' ') && !(event.target instanceof HTMLInputElement)) { event.preventDefault(); select(item, index, event); } }} oncontextmenu={(event) => context(event, item)}>
            <td><input type="checkbox" aria-label={`Select ${item.filename}`} checked={libraryView.selectedFileKeys.includes(item.file_key)} onclick={(event) => event.stopPropagation()} onchange={(event) => select(item, index, event)} /></td>
            {#each libraryView.columns as column (column)}<td title={column === 'filename' || column === 'path' ? item.path : column === 'tags' ? tags : undefined} class:mono={column === 'path'}>{cell(item, column)}{#if column === 'filename' && !item.is_online}<span class="badge badge-warn">Offline</span>{/if}</td>{/each}
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
{:else}
  <div class="lib-grid-wrap">
    {#each libraryView.items as item, index (item.file_key)}
      {@const src = thumbnail(item.thumbnail_path)}
      <div class="thumb-card" class:selected={libraryView.selectedFileKeys.includes(item.file_key)} role="button" tabindex="0" onclick={(event) => select(item, index, event)} onkeydown={(event) => { if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); select(item, index, event); } }} oncontextmenu={(event) => context(event, item)}>
        {#if src}<img src={src} alt={item.filename} loading="lazy" />{:else}<div class="thumb-placeholder">{item.video_codec || item.media_type}</div>{/if}
        <div class="thumb-meta"><div class="thumb-title" title={item.filename}>{item.filename}</div><div class="muted">{item.width ? `${item.width}×${item.height}` : ''} · {duration(item.duration_secs)}</div></div>
      </div>
    {/each}
  </div>
{/if}
