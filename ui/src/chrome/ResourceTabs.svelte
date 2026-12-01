<script lang="ts">
  import { chromeState } from './chrome.svelte';
  import SettingsIcon from './SettingsIcon.svelte';
</script>

{#snippet closeIcon()}
  <svg aria-hidden="true" width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2">
    <path stroke-linecap="round" stroke-linejoin="round" d="M6 18 18 6M6 6l12 12"/>
  </svg>
{/snippet}

<div class="tabs-strip" role="tablist" aria-label="Resource Tabs" id="tabs-strip">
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
