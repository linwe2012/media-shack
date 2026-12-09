<script lang="ts">
  import type { Snippet } from 'svelte';

  let {
    id,
    title,
    hidden = false,
    solo,
    zoom = false,
    showExpand = true,
    toggleSolo,
    children,
  }: {
    id: string;
    title: string;
    hidden?: boolean;
    solo: boolean;
    zoom?: boolean;
    showExpand?: boolean;
    toggleSolo: () => void;
    children: Snippet;
  } = $props();
</script>

<div {id} class="compare-pane" class:hidden class:pane-solo={solo} class:zoom-100={zoom}>
  <div class="compare-label">
    <span>{title}</span>
    {#if showExpand}
      <button type="button" class="compare-pane-expand-btn" aria-pressed={solo} onclick={toggleSolo}>
        {solo ? 'Split View' : 'Expand'}
      </button>
    {/if}
  </div>
  {@render children()}
</div>
