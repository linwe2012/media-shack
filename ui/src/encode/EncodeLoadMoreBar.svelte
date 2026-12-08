<script lang="ts">
  import { encodeState } from "./encode-state.svelte";

  let barEl: HTMLDivElement | undefined = $state(undefined);

  $effect(() => {
    const info = encodeState.loadMore;
    const el = barEl;
    if (!info || !el || typeof IntersectionObserver === "undefined") return;
    const root = document.querySelector<HTMLElement>(".ws-main") || null;
    const obs = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting)) {
          info.onLoadMore();
        }
      },
      { root, rootMargin: "320px 0px" }
    );
    obs.observe(el);
    return () => obs.disconnect();
  });
</script>

{#if encodeState.loadMore}
  {@const info = encodeState.loadMore}
  <div
    bind:this={barEl}
    id="encode-load-more-bar"
    class="inline-row"
    style="justify-content:space-between;padding:8px 12px;margin-top:8px;border-radius:9px;background:var(--surface);border:1px solid var(--border);font-size:12px;"
  >
    <span class="muted tabular-nums">
      Showing <strong>{info.shownCount.toLocaleString()}</strong> of <strong>{info.totalCount.toLocaleString()}</strong> videos ({info.totalBytesLabel}) · <span id="encode-bg-meta">{info.bgMetaText}</span>
    </span>
    <button
      type="button"
      id="btn-encode-load-more"
      class="btn btn-sm btn-secondary"
      disabled={info.loading}
      onclick={() => info.onLoadMore()}
    >
      {info.loading ? "Loading…" : `Show +${info.step} more`}
    </button>
  </div>
{/if}
