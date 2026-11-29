<script lang="ts">
  import { peopleView } from './people-view.svelte';
  let label = $state('');
  $effect(() => { label = peopleView.groups.find((group) => group.id === peopleView.selectedGroupId)?.label ?? ''; });
  function thumb(path: string | null): string | null {
    if (!path) return null;
    const normalized = path.replace(/\\/g, '/'); const marker = '/analysis_cache/'; const index = normalized.indexOf(marker);
    return index < 0 ? null : `thumb://localhost/${normalized.slice(index + marker.length).split('/').map(encodeURIComponent).join('/')}`;
  }
  function dispatch(name: string, detail: Record<string, string>): void { window.dispatchEvent(new CustomEvent(name, { detail })); }
  function duration(seconds: number): string {
    const total = Math.floor(seconds); const hours = Math.floor(total / 3600); const minutes = Math.floor((total % 3600) / 60); const rest = total % 60;
    return hours > 0 ? `${hours}:${String(minutes).padStart(2, '0')}:${String(rest).padStart(2, '0')}` : `${minutes}:${String(rest).padStart(2, '0')}`;
  }
</script>

{#if !peopleView.groups.length}
  <p class="muted">No face groups yet.</p>
{:else}
  {@const selected = peopleView.groups.find((group) => group.id === peopleView.selectedGroupId) ?? peopleView.groups[0]}
  <div class="card-panel">
    <div class="inline-row">
      <input type="text" bind:value={label} placeholder="Label person…" aria-label="Person label" />
      <button class="btn btn-primary btn-sm" type="button" onclick={() => dispatch('ms-face-label', { id: selected.id, label })}>Save Label</button>
      <button class="btn btn-secondary btn-sm" type="button" onclick={() => dispatch('ms-face-merge', { id: selected.id })}>Merge into Group…</button>
    </div>
  </div>
  <div class="lib-grid-wrap">
    {#each peopleView.observations as observation (observation.id)}
      {@const src = thumb(observation.crop_path)}
      <div class="thumb-card">
        {#if src}<img src={src} alt={`Face observation at ${duration(observation.timestamp_secs)}`} loading="lazy" />{:else}<div class="thumb-placeholder">Face</div>{/if}
        <div class="thumb-meta">
          <div class="thumb-title">{duration(observation.timestamp_secs)}</div>
          <div class="inline-row">
            <button class="btn btn-ghost btn-sm" type="button" onclick={() => dispatch('ms-face-split', { id: observation.id })}>Split</button>
            <button class="btn btn-ghost btn-sm" type="button" onclick={() => dispatch('ms-face-exclude', { id: observation.id })}>Exclude</button>
          </div>
        </div>
      </div>
    {/each}
  </div>
{/if}
