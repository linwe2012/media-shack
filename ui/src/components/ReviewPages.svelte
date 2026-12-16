<script lang="ts" generics="T">
  import type { Snippet } from "svelte";

  // Page the presentation only. The caller retains the complete selection/plan.
  let { label, items, size = 50, children }: {
    label: string;
    items: T[];
    size?: number;
    children: Snippet<[T[]]>;
  } = $props();

  let page = $state(0);
  const count = $derived(Math.max(1, Math.ceil(items.length / size)));
  const current = $derived(Math.min(page, count - 1));
  const start = $derived(current * size);
</script>

{#if count > 1}
  <nav class="inline-row" style="justify-content:space-between;gap:5px;flex-wrap:wrap" aria-label={label}>
    <button class="btn btn-ghost btn-sm" type="button" disabled={!current}
      aria-label={`Previous ${label}`} title={current ? "Previous page" : "First page"}
      onclick={() => page = current - 1}>‹ Prev</button>
    <span class="muted tabular-nums" style="font-size:11px" aria-live="polite">
      {(start + 1).toLocaleString()}–{Math.min(items.length, start + size).toLocaleString()} / {items.length.toLocaleString()}
    </span>
    <button class="btn btn-ghost btn-sm" type="button" disabled={current >= count - 1}
      aria-label={`Next ${label}`} title={current < count - 1 ? "Next page" : "Last page"}
      onclick={() => page = current + 1}>Next ›</button>
  </nav>
{/if}
{#key current}
  {@render children(items.slice(start, start + size))}
{/key}
