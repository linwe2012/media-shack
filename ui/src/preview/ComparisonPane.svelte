<script lang="ts">
  import type { Snippet } from 'svelte';

  let {
    id,
    title,
    hidden = false,
    solo,
    zoom = false,
    toggleSolo,
    children,
  }: {
    id: string;
    title: string;
    hidden?: boolean;
    solo: boolean;
    zoom?: boolean;
    toggleSolo: () => void;
    children: Snippet;
  } = $props();
</script>

<div {id} class="compare-pane" class:hidden class:pane-solo={solo} class:zoom-100={zoom}>
  <div class="compare-label">
    <span>{title}</span>
    <button type="button" class="compare-pane-expand-btn" aria-pressed={solo} onclick={toggleSolo}>
      {solo ? 'Split View' : 'Expand'}
    </button>
  </div>
  {@render children()}
</div>
