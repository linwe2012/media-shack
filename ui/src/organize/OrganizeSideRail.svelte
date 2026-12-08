<script lang="ts">
  import { organizeState, type OrganizeSideItem, type OrganizeSideTabId } from "./organize-state.svelte";

  const rail = $derived(organizeState.sideRail);

  function showCollapsedDot(item: OrganizeSideItem): boolean {
    return (
      Boolean(rail?.collapsed) &&
      (item.statusCls === "is-running" || item.statusCls === "is-done" || item.statusCls === "is-err")
    );
  }

  function itemTip(item: OrganizeSideItem): string {
    return item.statusText ? `${item.label} · ${item.statusText}` : item.label;
  }
</script>

{#snippet sideIcon(id: OrganizeSideTabId)}
  {#if id === "largest"}
    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><line x1="22" x2="2" y1="12" y2="12"/><path d="M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z"/><line x1="6" x2="6.01" y1="16" y2="16"/><line x1="10" x2="10.01" y1="16" y2="16"/></svg>
  {:else if id === "duplicates"}
    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect width="14" height="14" x="8" y="8" rx="2" ry="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/></svg>
  {:else if id === "watermarks"}
    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12.586 2.586A2 2 0 0 0 11.172 2H4a2 2 0 0 0-2 2v7.172a2 2 0 0 0 .586 1.414l8.704 8.704a2.426 2.426 0 0 0 3.42 0l6.58-6.58a2.426 2.426 0 0 0 0-3.42z"/><circle cx="7.5" cy="7.5" r=".5" fill="currentColor"/></svg>
  {:else if id === "faces" || id === "catalog_people"}
    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><path d="M22 21v-2a4 4 0 0 0-3-3.87"/><path d="M16 3.13a4 4 0 0 1 0 7.75"/></svg>
  {:else if id === "folder"}
    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m6 14 1.5-2.9A2 2 0 0 1 9.24 10H20a2 2 0 0 1 1.94 2.5l-1.54 6a2 2 0 0 1-1.95 1.5H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h3.9a2 2 0 0 1 1.69.9l.81 1.2a2 2 0 0 0 1.67.9H18a2 2 0 0 1 2 2v2"/></svg>
  {:else if id === "library"}
    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><ellipse cx="12" cy="5" rx="9" ry="3"/><path d="M3 5V19A9 3 0 0 0 21 19V5"/><path d="M3 12A9 3 0 0 0 21 12"/></svg>
  {:else if id === "catalog_dups"}
    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m12.83 2.18a2 2 0 0 0-1.66 0L2.6 6.08a1 1 0 0 0 0 1.83l8.58 3.91a2 2 0 0 0 1.66 0l8.58-3.9a1 1 0 0 0 0-1.83Z"/><path d="m22 17.65-9.17 4.16a2 2 0 0 1-1.66 0L2 17.65"/><path d="m22 12.65-9.17 4.16a2 2 0 0 1-1.66 0L2 12.65"/></svg>
  {:else if id === "batch"}
    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z"/><path d="m15 5 4 4"/></svg>
  {:else if id === "integrity"}
    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z"/><path d="m9 12 2 2 4-4"/></svg>
  {:else}
    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="5" width="6" height="6" rx="1"/><path d="m3 17 2 2 4-4"/><path d="M13 6h8"/><path d="M13 12h8"/><path d="M13 18h8"/></svg>
  {/if}
{/snippet}

{#snippet sideButton(s: OrganizeSideItem)}
  <button
    type="button"
    class="org-side-tab"
    class:active={rail?.activeTab === s.id}
    data-org-side={s.id}
    title={itemTip(s)}
    aria-label={itemTip(s)}
    onclick={() => rail?.onSelectTab(s.id)}
  >
    <span class="org-side-main">
      <span class="org-side-icon">{@render sideIcon(s.id)}</span>
      <span class="org-side-label truncate">{s.label}</span>
    </span>
    {#if s.statusText}
      <span class="org-side-status {s.statusCls}">{s.statusText}</span>
    {/if}
    {#if showCollapsedDot(s)}
      <span class="org-side-dot {s.statusCls}" aria-hidden="true"></span>
    {/if}
  </button>
{/snippet}

<aside
  id="org-side-rail"
  class="org-side-rail"
  class:is-collapsed={Boolean(rail?.collapsed)}
  aria-label="Organize tools"
>
  {#if rail}
    {#if rail.collapsed}
      <button
        type="button"
        class="org-side-toggle is-collapsed"
        data-org-side-toggle
        title="Expand sidebar"
        aria-label="Expand sidebar"
        onclick={rail.onToggleCollapse}
      >
        <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m9 18 6-6-6-6"/></svg>
      </button>
    {:else}
      <div class="org-side-group-row">
        <div class="org-side-group-label">This Tab</div>
        <button
          type="button"
          class="org-side-toggle"
          data-org-side-toggle
          title="Collapse sidebar"
          aria-label="Collapse sidebar"
          onclick={rail.onToggleCollapse}
        >
          <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m15 18-6-6 6-6"/></svg>
        </button>
      </div>
    {/if}

    {#each rail.tabItems as item (item.id)}
      {@render sideButton(item)}
    {/each}

    {#if rail.collapsed}
      <div class="org-side-divider"></div>
    {:else}
      <div class="org-side-group-label" style="margin-top:6px;">Library &amp; Tools</div>
    {/if}

    {#each rail.toolItems as item (item.id)}
      {@render sideButton(item)}
    {/each}
  {/if}
</aside>
