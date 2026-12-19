<script lang="ts">
  import { onDestroy, untrack } from 'svelte';
  import { emitAppEvent } from './chrome/events';
  import { formatBytesBinary as bytes } from './format-media';
  import type { DuplicateGroup, LibraryItem } from './library-view.svelte';
  import { buildComparisonMatrix } from './organize/duplicate-quality';
  import { createLatestFrameRequest } from './preview/latest-frame';

  let { group }: { group: DuplicateGroup } = $props();
  const choices = $derived(group.members.map(m => m.entry)
    .filter(entry => entry.media_type === 'image' || entry.media_type === 'video'));
  const snapshot = $derived(JSON.stringify([group.group_id,
    choices.map(e => [e.file_key, e.location_id, e.volume_id, e.os_file_id, e.path, e.is_online]),
    group.edges.map(edge => edge.id)]));
  let left = $state('');
  let right = $state('');
  let timestamp = $state(0);
  const pair = $derived([left, right].map(key => choices.find(e => e.file_key === key))
    .filter((entry): entry is LibraryItem => entry !== undefined));
  const videos = $derived(pair.filter(entry => entry.media_type === 'video'));
  const knownTimes = $derived(videos.map(entry => entry.duration_secs ?? 0).filter(duration => duration > 0));
  // The shorter clip limits a synchronized seek. A still has no timeline.
  const end = $derived(knownTimes.length
    ? Math.max(0, Math.floor((Math.min(...knownTimes) - 0.001) * 10) / 10) : undefined);
  const offline = $derived(pair.some(entry => !entry.is_online));
  const matrix = $derived(pair.length === 2 ? buildComparisonMatrix(pair[0], pair[1]) : null);
  const reads = createLatestFrameRequest<Blob[]>();
  let revision = 0;
  let frames = $state<string[]>([]);
  let pending = $state(false);
  let error = $state('');

  function thumbnail(path: string | null): string | null {
    const normalized = path?.replace(/\\/g, '/') ?? '';
    const marker = '/analysis_cache/';
    const index = normalized.indexOf(marker);
    return index < 0 ? null : `thumb://localhost/${normalized.slice(index + marker.length).split('/').map(encodeURIComponent).join('/')}`;
  }

  function clear() {
    ++revision;
    reads.reset();
    for (const url of frames) URL.revokeObjectURL(url);
    frames = [];
    pending = false;
    error = '';
  }
  onDestroy(clear);

  $effect(() => {
    // Repeated task refreshes for an unchanged set keep the same pair.
    const signature = snapshot;
    untrack(() => {
      if (!signature) return;
      clear();
      const online = choices.filter(entry => entry.is_online);
      const sorted = [...online, ...choices.filter(entry => !entry.is_online)];
      left = sorted[0]?.file_key ?? '';
      right = sorted[1]?.file_key ?? '';
      timestamp = 0;
    });
  });

  function pick(side: number, key: string) {
    clear();
    if (side === 0) {
      if (key === right) right = left;
      left = key;
    } else {
      if (key === left) left = right;
      right = key;
    }
    timestamp = Math.min(timestamp || 0, end ?? Infinity);
  }

  function swapSides() {
    if (pair.length !== 2) return;
    pick(0, right);
  }

  async function compare() {
    if (pending || offline || pair.length !== 2 || left === right) return;
    clear();
    const version = revision;
    const selected = [...pair];
    const time = timestamp;
    pending = true;
    try {
      const result = await reads.request(JSON.stringify([snapshot, left, right, time]), async () => {
        const blobs: Blob[] = [];
        for (const item of selected) {
          if (version !== revision) return [];
          const edge = group.edges.find(e => e.file_key_a === item.file_key || e.file_key_b === item.file_key);
          if (!edge || !item.location_id || !item.volume_id || !item.os_file_id) {
            throw new Error("This copy is no longer current. Refresh duplicates.");
          }
          try {
            const data = await window.__TAURI__.core.invoke<ArrayBuffer>('duplicate_comparison_frame', {
              target: {
                file_key: item.file_key,
                location_id: item.location_id,
                edge_id: edge.id,
                volume_id: item.volume_id,
                os_file_id: item.os_file_id,
              },
              timestampSecs: item.media_type === 'image' ? 0 : time,
            });
            blobs.push(new Blob([new Uint8Array(data)], {type: 'image/jpeg'}));
          } catch (reason) {
            throw new Error(`${item.filename}: ${String(reason)}`);
          }
        }
        return blobs;
      });
      if (version === revision && result?.length === 2) {
        frames = result.map(blob => URL.createObjectURL(blob));
      }
    } catch (reason) {
      if (version === revision) error = reason instanceof Error ? reason.message : String(reason);
    } finally {
      if (version === revision) pending = false;
    }
  }
</script>

{#if choices.length > 1 && pair.length === 2}
  <div class="compare-grid" id="dup-compare-frames" aria-busy={pending}>
    {#each pair as item, side (side)}
      {@const preview = thumbnail(item.thumbnail_path)}
      <div class="compare-pane">
        {#if choices.length > 2}
          <select data-native-select class="compact-sel" aria-label={side === 0 ? 'Left comparison copy' : 'Right comparison copy'}
            value={item.file_key} title={item.path} onchange={e => pick(side, e.currentTarget.value)}>
            {#each choices as entry (entry.file_key)}
              <option value={entry.file_key} title={entry.path}>{entry.filename} · {entry.path}{entry.is_online ? '' : ' · Offline'}</option>
            {/each}
          </select>
        {/if}
        <div class="compare-label" title={item.path}>
          <span class="compare-side-tag" aria-hidden="true">{side === 0 ? 'A' : 'B'}</span>
          <span class="compare-label-text">
            <strong>{item.filename}</strong>
            <span class="muted tabular-nums">
              · {bytes(item.size_bytes)}{item.media_type === 'video' ? ` · ${item.audio_codec || 'No audio'}` : ''}
            </span>
          </span>
        </div>
        <div class="compare-frame-box">
          {#if frames[side]}
            <img src={frames[side]} alt={`Comparison frame for ${item.filename}`} />
          {:else if preview && !pending && !error}
            <img src={preview} alt={`Thumbnail for ${item.filename}`} />
            <span class="compare-frame-tag">Thumbnail</span>
          {:else}
            <div class="compare-frame-empty muted">{pending ? 'Loading frame…' : 'No preview'}</div>
          {/if}
        </div>
      </div>
    {/each}
    <div class="inline-row compare-controls">
      {#if videos.length && end !== 0}
        <label class="tabular-nums" for="dup-sync-ts">Time {timestamp?.toFixed(1) ?? '0.0'}s</label>
        {#if end !== undefined}
          <input id="dup-sync-ts" type="range" min="0" max={end} step="0.1" bind:value={timestamp} oninput={clear} />
        {:else}
          <input id="dup-sync-ts" type="number" min="0" step="0.1" bind:value={timestamp} oninput={clear} />
        {/if}
      {/if}
      <button id="btn-dup-sync-load" class="btn btn-secondary btn-sm" type="button"
        disabled={pending || offline || !Number.isFinite(timestamp) || timestamp < 0} onclick={compare}>
        {error ? 'Retry comparison' : videos.length ? 'Compare Frames' : 'Compare Images'}
      </button>
      <button type="button" class="btn btn-ghost btn-sm" title="Swap left and right copies" onclick={swapSides}>Swap A ↔ B</button>
      {#if pending}<span class="muted" role="status">Loading frames…</span>{/if}
      {#if offline || error}
        <span class="compare-err" role="alert">{error || 'Reconnect the offline copy or select another.'}</span>
        <button type="button" class="btn btn-ghost btn-sm" onclick={() => emitAppEvent('ms-duplicate-retry')}>Refresh copies</button>
      {/if}
    </div>

    {#if matrix && matrix.rows.length > 0}
      <section class="delta-matrix-wrap" aria-label="Side-by-side comparison matrix">
        <div class="delta-matrix-head">
          <span class="delta-kicker">Attribute delta</span>
          <span class="delta-headline tabular-nums" class:is-same={matrix.diffCount === 0}>{matrix.headline}</span>
        </div>
        <div class="delta-scroll">
          <table class="delta-table">
            <thead>
              <tr>
                <th class="col-attr">Attribute</th>
                <th class="col-val" title={pair[0].path}><span class="compare-side-tag">A</span> {pair[0].filename}</th>
                <th class="col-delta">Delta</th>
                <th class="col-val" title={pair[1].path}><span class="compare-side-tag">B</span> {pair[1].filename}</th>
              </tr>
            </thead>
            <tbody>
              {#each matrix.rows as row (row.key)}
                <tr class:is-diff={row.deltaText !== 'Same'}>
                  <td class="col-attr muted">{row.label}</td>
                  <td class="col-val tabular-nums" class:is-win={row.winner === 'left'}>
                    <span>{row.leftText}</span>
                    {#if row.leftSub}<span class="delta-sub muted">{row.leftSub}</span>{/if}
                    {#if row.winner === 'left'}
                      <span class="delta-check" aria-label="Better value">✓</span>
                    {/if}
                  </td>
                  <td class="col-delta tabular-nums">
                    <span
                      class="delta-pill"
                      class:tone-ok={row.deltaTone === 'ok'}
                      class:tone-warn={row.deltaTone === 'warn'}
                      class:tone-err={row.deltaTone === 'err'}
                      class:tone-accent={row.deltaTone === 'accent'}
                      class:is-same={row.deltaText === 'Same'}
                      title={row.deltaTitle}
                    >{row.deltaText}</span>
                  </td>
                  <td class="col-val tabular-nums" class:is-win={row.winner === 'right'}>
                    <span>{row.rightText}</span>
                    {#if row.rightSub}<span class="delta-sub muted">{row.rightSub}</span>{/if}
                    {#if row.winner === 'right'}
                      <span class="delta-check" aria-label="Better value">✓</span>
                    {/if}
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      </section>
    {/if}
  </div>
{/if}

<style>
  .compare-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 10px;
    margin-block: 2px;
  }
  .compare-pane {
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-width: 0;
  }
  .compare-pane select { width: 100%; min-width: 0; }
  .compare-label {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .compare-label-text {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .compare-side-tag {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 17px;
    height: 17px;
    border-radius: 4px;
    font-size: 10px;
    font-weight: 600;
    background: color-mix(in srgb, var(--text) 10%, transparent);
    color: var(--text);
    flex-shrink: 0;
  }
  .compare-frame-box {
    position: relative;
    border-radius: 8px;
    overflow: hidden;
    background: color-mix(in srgb, var(--text) 5%, transparent);
    aspect-ratio: 16 / 9;
    display: flex;
    align-items: center;
    justify-content: center;
  }
  .compare-frame-box img {
    width: 100%;
    height: 100%;
    object-fit: contain;
    display: block;
  }
  .compare-frame-tag {
    position: absolute;
    left: 6px;
    bottom: 6px;
    padding: 1px 6px;
    border-radius: 4px;
    font-size: 10px;
    font-weight: 600;
    background: color-mix(in srgb, var(--surface) 88%, transparent);
    color: var(--text-muted);
  }
  .compare-frame-empty {
    font-size: 12px;
  }
  .compare-controls {
    grid-column: 1 / -1;
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
  }
  .compare-err {
    color: var(--err);
    font-size: 12px;
  }
  #dup-sync-ts { flex: 1; min-width: 72px; max-width: 100%; }

  .delta-matrix-wrap {
    grid-column: 1 / -1;
    border-radius: 8px;
    background: color-mix(in srgb, var(--text) 3.5%, transparent);
    padding: 8px 10px;
    min-width: 0;
  }
  .delta-matrix-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin-bottom: 6px;
  }
  .delta-kicker {
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--text-muted);
  }
  .delta-headline {
    font-size: 11.5px;
    font-weight: 500;
    color: var(--text);
  }
  .delta-headline.is-same { color: var(--text-muted); }
  .delta-scroll { overflow-x: auto; }
  .delta-table {
    width: 100%;
    border-collapse: collapse;
    font-size: 12px;
  }
  .delta-table th {
    font-size: 11px;
    font-weight: 600;
    color: var(--text-muted);
    padding: 4px 6px 6px;
    border-bottom: 1px solid color-mix(in srgb, var(--border) 70%, transparent);
    text-align: left;
    white-space: nowrap;
    max-width: 220px;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .delta-table td {
    padding: 5px 6px;
    border-bottom: 1px solid color-mix(in srgb, var(--border) 40%, transparent);
    white-space: nowrap;
  }
  .delta-table tbody tr:last-child td { border-bottom: none; }
  .delta-table tbody tr.is-diff {
    background: color-mix(in srgb, var(--text) 2.5%, transparent);
  }
  .col-attr { width: 96px; font-weight: 500; }
  .col-val { min-width: 100px; }
  .col-val.is-win {
    color: var(--text);
    font-weight: 600;
  }
  .col-delta { text-align: center; width: 1%; white-space: nowrap; }
  .delta-table th.col-delta { text-align: center; }
  .delta-sub {
    font-size: 10.5px;
    font-weight: 400;
    margin-left: 4px;
  }
  .delta-check {
    display: inline-block;
    margin-left: 4px;
    font-size: 11px;
    color: var(--ok);
    font-weight: 600;
  }
  .delta-pill {
    display: inline-flex;
    align-items: center;
    padding: 1px 7px;
    border-radius: 999px;
    font-size: 11px;
    font-weight: 500;
    background: color-mix(in srgb, var(--text) 7%, transparent);
    color: var(--text);
  }
  .delta-pill.is-same {
    background: transparent;
    color: var(--text-muted);
    font-weight: 400;
  }
  .delta-pill.tone-ok {
    background: var(--ok-bg);
    color: var(--ok);
  }
  .delta-pill.tone-warn {
    background: var(--warn-bg);
    color: var(--warn);
  }
  .delta-pill.tone-err {
    background: var(--err-bg);
    color: var(--err);
  }
  .delta-pill.tone-accent {
    background: color-mix(in srgb, var(--accent) 14%, transparent);
    color: var(--accent-text, var(--accent));
  }
  .tabular-nums { font-variant-numeric: tabular-nums; }
</style>
