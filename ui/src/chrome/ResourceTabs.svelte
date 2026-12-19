<script lang="ts">
  import { chromeState } from './chrome.svelte';
  import SettingsIcon from './SettingsIcon.svelte';

  let stripEl = $state<HTMLDivElement | null>(null);
  let canScrollLeft = $state(false);
  let canScrollRight = $state(false);

  function updateScrollChevrons() {
    const el = stripEl;
    if (!el) {
      canScrollLeft = false;
      canScrollRight = false;
      return;
    }
    const maxScroll = el.scrollWidth - el.clientWidth;
    canScrollLeft = el.scrollLeft > 2;
    canScrollRight = maxScroll - el.scrollLeft > 2;
  }

  function scrollTabsBy(direction: -1 | 1) {
    const el = stripEl;
    if (!el) return;
    const step = Math.max(160, Math.round(el.clientWidth * 0.6));
    el.scrollBy({ left: direction * step, behavior: 'smooth' });
  }

  $effect(() => {
    const el = stripEl;
    if (!el) return;
    updateScrollChevrons();
    const ro = new ResizeObserver(() => updateScrollChevrons());
    ro.observe(el);
    return () => ro.disconnect();
  });

  $effect(() => {
    void chromeState.tabs.length;
    void chromeState.settings;
    requestAnimationFrame(updateScrollChevrons);
  });
</script>

{#snippet closeIcon()}
  <svg aria-hidden="true" width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2">
    <path stroke-linecap="round" stroke-linejoin="round" d="M6 18 18 6M6 6l12 12"/>
  </svg>
{/snippet}

<div class="tabs-scroll-shell" data-tauri-drag-region>
  {#if canScrollLeft}
    <button
      type="button"
      class="tabs-scroll-btn"
      aria-label="Scroll tabs left"
      title="Scroll tabs left"
      onmousedown={(e) => e.stopPropagation()}
      onclick={() => scrollTabsBy(-1)}
    >
      <svg aria-hidden="true" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4">
        <path stroke-linecap="round" stroke-linejoin="round" d="M15 18l-6-6 6-6"/>
      </svg>
    </button>
  {/if}

  <div
    bind:this={stripEl}
    class="tabs-strip"
    role="tablist"
    aria-label="Resource Tabs"
    id="tabs-strip"
    data-tauri-drag-region
    onscroll={updateScrollChevrons}
  >
    {#each chromeState.tabs as tab (tab.id)}
      <div
        data-tab-qid={tab.id}
        class="tab-item chrome-tab"
        class:active={tab.active}
        class:chrome-tab-active={tab.active}
        class:chrome-tab-inactive={!tab.active}
        class:hide-divider={tab.hideDivider}
      >
        <button type="button" role="tab" class="tab-select-btn" aria-selected={tab.active} onmousedown={(e) => e.stopPropagation()} onclick={tab.select} ondblclick={tab.rename}>
          <span class="tab-mode-icon" style:color={tab.highlightIcon ? '#F59E0B' : undefined} title={tab.modeLabel}>
            {#if tab.busy}<span class="dot pulse" style:margin-right="2px"></span>{/if}
            <svg aria-hidden="true" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" viewBox="0 0 24 24">
              <path stroke-linecap="round" stroke-linejoin="round" d={tab.iconPath}/>
            </svg>
          </span>
          <span class="tab-label">{tab.name}</span>
          {#if tab.progress === null}
            <span class="tab-count-pill">{tab.count}</span>
          {/if}
        </button>

        {#if tab.progress !== null}
          <button
            type="button"
            class="tab-prog-pill"
            data-tab-prog-pct
            title={`Open Queue · ${tab.count} items · Total queue progress ${tab.progress.toFixed(1)}%`}
            onmousedown={(e) => e.stopPropagation()}
            onclick={(e) => { e.stopPropagation(); tab.openQueue ? tab.openQueue() : tab.select(); }}
          >
            {Math.round(tab.progress)}%
          </button>
        {/if}

        {#if tab.close}
          <button type="button" class="tab-close" title="Close tab" aria-label={`Close ${tab.name} tab`} onmousedown={(e) => e.stopPropagation()} onclick={tab.close}>
            {@render closeIcon()}
          </button>
        {/if}
        {#if tab.progress !== null}
          <div class="tab-prog-track">
            <div class="tab-prog-fill" data-tab-prog-fill style:width={`${Math.max(2, tab.progress).toFixed(1)}%`}></div>
          </div>
        {/if}
      </div>
    {/each}

    {#if chromeState.settings}
      {@const settings = chromeState.settings}
      <div
        class="tab-item chrome-tab"
        class:active={settings.active}
        class:chrome-tab-active={settings.active}
        class:chrome-tab-inactive={!settings.active}
      >
        <button type="button" role="tab" class="tab-select-btn" aria-selected={settings.active} onmousedown={(e) => e.stopPropagation()} onclick={settings.select}>
          <SettingsIcon size={13} />
          <span class="tab-label">Settings</span>
        </button>
        <button type="button" class="tab-close" title="Close Settings tab" aria-label="Close Settings tab" onmousedown={(e) => e.stopPropagation()} onclick={settings.close}>
          {@render closeIcon()}
        </button>
      </div>
    {/if}
  </div>

  {#if canScrollRight}
    <button
      type="button"
      class="tabs-scroll-btn"
      aria-label="Scroll tabs right"
      title="Scroll tabs right"
      onmousedown={(e) => e.stopPropagation()}
      onclick={() => scrollTabsBy(1)}
    >
      <svg aria-hidden="true" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4">
        <path stroke-linecap="round" stroke-linejoin="round" d="M9 6l6 6-6 6"/>
      </svg>
    </button>
  {/if}
</div>

<style>
  .tabs-scroll-shell {
    display: flex;
    align-items: flex-end;
    min-width: 0;
    flex: 0 1 auto;
    height: 100%;
    gap: 2px;
  }
  .tabs-scroll-btn {
    flex: 0 0 auto;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 22px;
    height: 26px;
    margin-bottom: 4px;
    padding: 0;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--surface-2);
    color: var(--muted);
    cursor: pointer;
    -webkit-app-region: no-drag;
  }
  .tabs-scroll-btn:hover {
    color: var(--text);
    background: var(--surface);
  }
</style>
