<script lang="ts">
  import type { LineageSourceItem } from "./chrome.svelte";

  interface Props {
    queueId: string;
    sources: LineageSourceItem[];
  }

  let { queueId, sources }: Props = $props();

  const ROW_H = 30;
  const OVERSCAN = 6;
  const MAX_LIST_H = 210;

  let query = $state("");
  let scrollTop = $state(0);
  let viewportEl: HTMLDivElement | null = $state(null);
  let viewportH = $state(MAX_LIST_H);
  let armedRemovePath = $state<string | null>(null);
  let armedRemoveTimer: ReturnType<typeof setTimeout> | null = null;
  let lastQueueId = "";

  function clearArmedRemove() {
    armedRemovePath = null;
    if (armedRemoveTimer) {
      clearTimeout(armedRemoveTimer);
      armedRemoveTimer = null;
    }
  }

  function handleRemoveClick(src: LineageSourceItem) {
    if (armedRemovePath === src.path) {
      clearArmedRemove();
      src.remove();
      return;
    }
    clearArmedRemove();
    armedRemovePath = src.path;
    armedRemoveTimer = setTimeout(() => {
      armedRemovePath = null;
      armedRemoveTimer = null;
    }, 4000);
  }

  $effect(() => {
    if (queueId !== lastQueueId) {
      lastQueueId = queueId;
      query = "";
      scrollTop = 0;
      clearArmedRemove();
      if (viewportEl) viewportEl.scrollTop = 0;
    }
  });

  const filtered = $derived.by(() => {
    const q = query.trim().toLowerCase();
    if (!q) return sources;
    return sources.filter(
      (s) =>
        s.path.toLowerCase().includes(q) ||
        s.label.toLowerCase().includes(q)
    );
  });

  const totalHeight = $derived(filtered.length * ROW_H);
  const startIdx = $derived(Math.max(0, Math.floor(scrollTop / ROW_H) - OVERSCAN));
  const endIdx = $derived(
    Math.min(filtered.length, Math.ceil((scrollTop + viewportH) / ROW_H) + OVERSCAN)
  );
  const visibleRows = $derived(filtered.slice(startIdx, endIdx));
  const offsetY = $derived(startIdx * ROW_H);

  function handleScroll(ev: Event) {
    const el = ev.currentTarget as HTMLDivElement;
    scrollTop = el.scrollTop;
    if (el.clientHeight > 0 && el.clientHeight !== viewportH) {
      viewportH = el.clientHeight;
    }
  }

  function handleQueryInput(ev: Event) {
    query = (ev.currentTarget as HTMLInputElement).value;
    scrollTop = 0;
    if (viewportEl) viewportEl.scrollTop = 0;
  }

  function clearQuery() {
    query = "";
    scrollTop = 0;
    if (viewportEl) viewportEl.scrollTop = 0;
  }
</script>

<div class="lineage-sources-drawer">
  {#if sources.length > 3 || query.trim()}
    <div class="lineage-sources-search-row">
      <div class="lineage-search-wrap">
        <svg
          class="lineage-search-icon"
          width="12"
          height="12"
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          stroke-width="2"
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
        >
          <circle cx="11" cy="11" r="8" />
          <line x1="21" y1="21" x2="16.65" y2="16.65" />
        </svg>
        <input
          type="search"
          class="lineage-search-input"
          placeholder="Search source paths…"
          aria-label="Search source paths"
          value={query}
          oninput={handleQueryInput}
        />
        {#if query}
          <button
            type="button"
            class="lineage-search-clear"
            title="Clear search"
            aria-label="Clear source search"
            onclick={clearQuery}
          >×</button>
        {/if}
      </div>
      {#if query.trim()}
        <span class="lineage-search-count tabular-nums muted">
          {filtered.length.toLocaleString()} / {sources.length.toLocaleString()}
        </span>
      {/if}
    </div>
  {/if}

  {#if filtered.length === 0}
    <div class="lineage-sources-empty muted">
      No sources matching "{query.trim()}"
    </div>
  {:else}
    <div
      bind:this={viewportEl}
      class="lineage-sources-viewport"
      style:max-height={`${MAX_LIST_H}px`}
      role="list"
      aria-label="Added folders and files"
      onscroll={handleScroll}
    >
      <div class="lineage-sources-spacer" style:height={`${totalHeight}px`}>
        <div
          class="lineage-sources-window"
          style:transform={`translateY(${offsetY}px)`}
        >
          {#each visibleRows as src (src.path)}
            {@const isVirtual = src.path.startsWith("mock://")}
            <div class="lineage-source-row" style:height={`${ROW_H}px`} role="listitem">
              <div class="lineage-source-left">
                {#if src.kind === "folder"}
                  <svg width="13" height="13" fill="none" stroke="currentColor" stroke-width="1.9" viewBox="0 0 24 24" aria-hidden="true"><path stroke-linecap="round" stroke-linejoin="round" d="M2.25 12.75V12A2.25 2.25 0 0 1 4.5 9.75h15A2.25 2.25 0 0 1 21.75 12v.75m-8.69-6.44-2.12-2.12a1.5 1.5 0 0 0-1.061-.44H4.5A2.25 2.25 0 0 0 2.25 6v12a2.25 2.25 0 0 0 2.25 2.25h15A2.25 2.25 0 0 0 21.75 18V9a2.25 2.25 0 0 0-2.25-2.25h-5.379a1.5 1.5 0 0 1-1.06-.44Z"/></svg>
                {:else}
                  <svg width="13" height="13" fill="none" stroke="currentColor" stroke-width="1.9" viewBox="0 0 24 24" aria-hidden="true"><path stroke-linecap="round" stroke-linejoin="round" d="M19.5 14.25v-2.625a3.375 3.375 0 0 0-3.375-3.375h-1.5A1.125 1.125 0 0 1 13.5 7.125v-1.5a3.375 3.375 0 0 0-3.375-3.375H8.25m2.25 0H5.625c-.621 0-1.125.504-1.125 1.125v17.25c0 .621.504 1.125 1.125 1.125h12.75c.621 0 1.125-.504 1.125-1.125V11.25a9 9 0 0 0-9-9Z"/></svg>
                {/if}
                <span class="lineage-source-path truncate" title={src.path}>{src.label}</span>
                {#if isVirtual}
                  <span class="badge lineage-virtual-badge">Virtual</span>
                {/if}
              </div>
              <div class="lineage-source-right">
                <span class="tabular-nums muted">{src.count.toLocaleString()} {src.count === 1 ? "item" : "items"} · {src.bytesLabel}</span>
                {#if !isVirtual}
                  <button
                    type="button"
                    class="lineage-rescan-btn"
                    class:is-rescanning={src.rescanning}
                    disabled={src.removing}
                    title={src.rescanning && (src.rescanStage || src.rescanDetail)
                      ? [src.rescanStage, src.rescanDetail].filter(Boolean).join(" — ")
                      : `Rescan ${src.path}`}
                    onclick={src.rescanning ? src.cancelRescan : src.rescan}
                  >
                    {#if src.rescanning && src.rescanPercent !== null}
                      <span class="lineage-rescan-fill" style:width={`${Math.max(4, Math.min(100, src.rescanPercent))}%`}></span>
                    {/if}
                    {#if src.rescanning}
                      <svg class="ms-spinner" width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.3" aria-hidden="true"><path d="M21 12a9 9 0 1 1-6.219-8.56" stroke-linecap="round" /></svg>
                      <span class="lineage-rescan-label">Stop · {src.rescanPercent !== null ? `${src.rescanPercent}%` : "Rescanning…"}</span>
                    {:else}
                      <svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M21 12a9 9 0 1 1-2.64-6.36" /><polyline points="21 3 21 9 15 9" /></svg>
                      <span class="lineage-rescan-label">Rescan</span>
                    {/if}
                  </button>
                {/if}
                <button
                  type="button"
                  class="lineage-rescan-btn lineage-remove-btn"
                  class:is-armed={armedRemovePath === src.path}
                  disabled={src.removing || src.rescanning}
                  title={armedRemovePath === src.path ? `Click again to remove ${src.kind} from tab (keeps files on disk)` : `Remove ${src.kind} from tab (keeps files on disk)`}
                  aria-label={armedRemovePath === src.path ? `Confirm removing ${src.label} from tab` : `Remove ${src.label} from tab`}
                  onclick={() => handleRemoveClick(src)}
                >{armedRemovePath === src.path ? "Confirm" : "×"}</button>
              </div>
            </div>
          {/each}
        </div>
      </div>
    </div>
  {/if}
</div>
