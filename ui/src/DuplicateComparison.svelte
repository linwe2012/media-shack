<script lang="ts">
  import { onDestroy, untrack } from 'svelte';
  import { emitAppEvent } from './chrome/events';
  import { formatBytesBinary as bytes } from './format-media';
  import type { DuplicateGroup, LibraryItem } from './library-view.svelte';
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
        <div class="compare-label" title={item.path}>{item.filename} · {bytes(item.size_bytes)}
          {item.media_type === 'video' ? ` · ${item.audio_codec || 'No audio'}` : ''}</div>
        {#if frames[side]}
          <img src={frames[side]} alt={`Comparison frame for ${item.filename}`} />
        {:else if preview && !pending && !error}
          <span class="muted">Thumbnail</span>
          <img src={preview} alt={`Thumbnail for ${item.filename}`} />
        {/if}
      </div>
    {/each}
    <div class="inline-row">
      {#if videos.length && end !== 0}
        <label for="dup-sync-ts">Time {timestamp?.toFixed(1) ?? '0.0'}s</label>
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
      {#if pending}<span role="status">Loading frames…</span>{/if}
      {#if offline || error}
        <span role="alert">{error || 'Reconnect the offline copy or select another.'}</span>
        <button type="button" class="btn btn-ghost btn-sm" onclick={() => emitAppEvent('ms-duplicate-retry')}>Refresh copies</button>
      {/if}
    </div>
  </div>
{/if}

<style>
  .compare-grid { margin-block: 10px; }
  .inline-row { grid-column: 1 / -1; }
  .compare-pane select { width: 100%; min-width: 0; }
  .compare-label { overflow-wrap: anywhere; }
  #dup-sync-ts { flex: 1; min-width: 72px; max-width: 100%; }
</style>
