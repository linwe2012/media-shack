<script lang="ts">
  import { flushSync } from 'svelte';
  import { chromeState } from './chrome.svelte';
  import SettingsIcon from './SettingsIcon.svelte';

  let stripEl = $state<HTMLDivElement | null>(null);
  let canScrollLeft = $state(false);
  let canScrollRight = $state(false);
  let draggingTabId = $state<string | null>(null);
  let dragOffsetX = $state(0);
  let suppressNextClickTabId: string | null = null;

  function applyTabOrderLocally(orderedIds: string[]) {
    const byId = new Map(chromeState.tabs.map((t) => [t.id, t]));
    const next = orderedIds.map((id) => byId.get(id)).filter((t): t is NonNullable<typeof t> => Boolean(t));
    for (const tab of chromeState.tabs) {
      if (!next.includes(tab)) next.push(tab);
    }
    chromeState.tabs = next;
  }

  function startTabPointerDrag(e: PointerEvent, tabId: string) {
    if (e.button !== 0 || chromeState.tabs.length < 2) return;
    const target = e.target as HTMLElement | null;
    if (target?.closest('.tab-close, .tab-prog-pill')) return;
    e.stopPropagation();

    let anchorX = e.clientX;
    let activeDrag = false;
    const initialOrder = chromeState.tabs.map((t) => t.id);
    let orderChanged = false;

    const onMove = (ev: PointerEvent) => {
      if (!activeDrag) {
        if (Math.abs(ev.clientX - anchorX) < 5) return;
        activeDrag = true;
        draggingTabId = tabId;
        window.getSelection()?.removeAllRanges();
      }
      const strip = stripEl;
      if (!strip) return;
      dragOffsetX = ev.clientX - anchorX;
      const tabEls = Array.from(strip.querySelectorAll<HTMLElement>('[data-tab-qid]'));
      const curIdx = chromeState.tabs.findIndex((t) => t.id === tabId);
      if (curIdx < 0) return;
      const dragEl = tabEls.find((el) => el.dataset.tabQid === tabId);
      const prevLeft = dragEl ? dragEl.getBoundingClientRect().left - dragOffsetX : 0;

      let targetIdx = curIdx;
      for (let i = 0; i < tabEls.length; i++) {
        const el = tabEls[i];
        const id = el.dataset.tabQid;
        if (!id || id === tabId) continue;
        const rect = el.getBoundingClientRect();
        const midX = rect.left + rect.width / 2;
        if (i < curIdx && ev.clientX < midX) {
          targetIdx = i;
          break;
        }
        if (i > curIdx && ev.clientX > midX) {
          targetIdx = i;
        }
      }

      if (targetIdx !== curIdx) {
        const ids = chromeState.tabs.map((t) => t.id);
        const [moved] = ids.splice(curIdx, 1);
        ids.splice(targetIdx, 0, moved);
        orderChanged = true;
        flushSync(() => {
          applyTabOrderLocally(ids);
        });
        const updatedEl = strip.querySelector<HTMLElement>(`[data-tab-qid="${CSS.escape(tabId)}"]`);
        if (updatedEl) {
          const nextLeft = updatedEl.getBoundingClientRect().left - dragOffsetX;
          anchorX += nextLeft - prevLeft;
          dragOffsetX = ev.clientX - anchorX;
        }
      }
    };

    const cleanup = () => {
      window.removeEventListener('pointermove', onMove);
      window.removeEventListener('pointerup', onUp);
      window.removeEventListener('pointercancel', onCancel);
      window.removeEventListener('keydown', onKeyDown);
    };

    const onKeyDown = (ev: KeyboardEvent) => {
      if (ev.key === 'Escape' && activeDrag) {
        onCancel();
      }
    };

    const onUp = () => {
      cleanup();
      if (activeDrag) {
        suppressNextClickTabId = tabId;
        requestAnimationFrame(() => {
          if (suppressNextClickTabId === tabId) suppressNextClickTabId = null;
        });
        const finalOrder = chromeState.tabs.map((t) => t.id);
        if (orderChanged && finalOrder.some((id, i) => id !== initialOrder[i])) {
          chromeState.onReorderTabs?.(finalOrder);
        }
      }
      draggingTabId = null;
      dragOffsetX = 0;
    };

    const onCancel = () => {
      cleanup();
      if (orderChanged) {
        applyTabOrderLocally(initialOrder);
      }
      draggingTabId = null;
      dragOffsetX = 0;
    };

    window.addEventListener('pointermove', onMove);
    window.addEventListener('pointerup', onUp);
    window.addEventListener('pointercancel', onCancel);
    window.addEventListener('keydown', onKeyDown);
  }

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
        role="presentation"
        data-tab-qid={tab.id}
        class="tab-item chrome-tab"
        class:active={tab.active}
        class:chrome-tab-active={tab.active}
        class:chrome-tab-inactive={!tab.active}
        class:hide-divider={tab.hideDivider}
        class:is-dragging={draggingTabId === tab.id}
        style:transform={draggingTabId === tab.id ? `translateX(${dragOffsetX}px)` : undefined}
        onpointerdown={(e) => startTabPointerDrag(e, tab.id)}
      >
        <button
          type="button"
          role="tab"
          class="tab-select-btn"
          aria-selected={tab.active}
          onmousedown={(e) => e.stopPropagation()}
          onclick={() => {
            if (suppressNextClickTabId === tab.id) {
              suppressNextClickTabId = null;
              return;
            }
            tab.select();
          }}
          ondblclick={tab.rename}
        >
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
    cursor: default;
    -webkit-app-region: no-drag;
  }
  .tabs-scroll-btn:hover {
    color: var(--text);
    background: var(--surface);
  }
</style>
