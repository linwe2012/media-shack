<script lang="ts">
  import { MODES } from './modes';

  export type SegmentedIcon =
    | 'explore'
    | 'encode'
    | 'organize'
    | 'repair'
    | 'list'
    | 'gallery';

  export interface SegmentedItem {
    key: string;
    id?: string;
    label?: string;
    icon?: SegmentedIcon;
    /** Reactive active flag. Omit (`undefined`) when imperative DOM code manages `.active`. */
    active?: boolean;
    /** Initial `.active` class on mount when `active` is omitted. */
    defaultActive?: boolean;
    iconOnly?: boolean;
    title?: string;
    ariaLabel?: string;
    tabMode?: string;
    expView?: string;
    onclick?: (event: MouseEvent) => void;
  }

  interface Props {
    id?: string;
    ariaLabel: string;
    role?: 'group' | 'tablist';
    size?: 'md' | 'sm';
    fill?: boolean;
    className?: string;
    items: SegmentedItem[];
  }

  let {
    id,
    ariaLabel,
    role = 'group',
    size = 'md',
    fill = false,
    className = '',
    items,
  }: Props = $props();
</script>

{#snippet renderContent(item: SegmentedItem)}
  {#if item.icon === 'explore'}
    <svg width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.9" viewBox="0 0 24 24" aria-hidden="true"><path stroke-linecap="round" stroke-linejoin="round" d="m21 21-5.197-5.197m0 0A7.5 7.5 0 1 0 5.196 5.196a7.5 7.5 0 0 0 10.607 10.607Z"/></svg>
  {:else if item.icon === 'encode'}
    <svg width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.9" viewBox="0 0 24 24" aria-hidden="true"><path stroke-linecap="round" stroke-linejoin="round" d="M3.75 13.5l10.5-11.25L12 10.5h8.25L9.75 21.75 12 13.5H3.75z"/></svg>
  {:else if item.icon === 'organize'}
    <svg width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.9" viewBox="0 0 24 24" aria-hidden="true"><path stroke-linecap="round" stroke-linejoin="round" d="M3.75 9.776c.112-.017.227-.026.344-.026h15.812c.117 0 .232.009.344.026m-16.5 0a2.25 2.25 0 0 0-1.883 2.542l.857 6a2.25 2.25 0 0 0 2.227 1.932H19.05a2.25 2.25 0 0 0 2.227-1.932l.857-6a2.25 2.25 0 0 0-1.883-2.542m-16.5 0V6A2.25 2.25 0 0 1 6 3.75h3.879a1.5 1.5 0 0 1 1.06.44l2.122 2.12a1.5 1.5 0 0 0 1.06.44H18A2.25 2.25 0 0 1 20.25 9v.776"/></svg>
  {:else if item.icon === 'repair'}
    <svg width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.9" viewBox="0 0 24 24" aria-hidden="true"><path stroke-linecap="round" stroke-linejoin="round" d={MODES.repair.iconPath}/></svg>
  {:else if item.icon === 'list'}
    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><line x1="8" y1="6" x2="21" y2="6"/><line x1="8" y1="12" x2="21" y2="12"/><line x1="8" y1="18" x2="21" y2="18"/><line x1="3" y1="6" x2="3.01" y2="6"/><line x1="3" y1="12" x2="3.01" y2="12"/><line x1="3" y1="18" x2="3.01" y2="18"/></svg>
  {:else if item.icon === 'gallery'}
    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="3" width="7" height="7" rx="1"/><rect x="14" y="3" width="7" height="7" rx="1"/><rect x="3" y="14" width="7" height="7" rx="1"/><rect x="14" y="14" width="7" height="7" rx="1"/></svg>
  {/if}
  {#if item.label && item.icon}
    <span>{item.label}</span>
  {:else if item.label}
    {item.label}
  {/if}
{/snippet}

<div
  {id}
  class={`mode-switcher ${size === 'sm' ? 'mode-switcher-sm' : ''} ${fill ? 'mode-switcher-fill' : ''} ${className}`.trim()}
  {role}
  aria-label={ariaLabel}
>
  {#each items as item (item.key)}
    {#if item.active !== undefined}
      <button
        id={item.id}
        type="button"
        class={`tab-mode-btn ${item.iconOnly ? 'mode-icon-btn' : ''}`.trim()}
        class:active={item.active}
        role={role === 'tablist' ? 'tab' : undefined}
        aria-selected={role === 'tablist' ? item.active : undefined}
        aria-pressed={role !== 'tablist' ? item.active : undefined}
        data-tab-mode={item.tabMode}
        data-exp-view={item.expView}
        title={item.title}
        aria-label={item.ariaLabel}
        onclick={item.onclick}
      >
        {@render renderContent(item)}
      </button>
    {:else}
      <button
        id={item.id}
        type="button"
        class={`tab-mode-btn ${item.iconOnly ? 'mode-icon-btn' : ''} ${item.defaultActive ? 'active' : ''}`.trim()}
        role={role === 'tablist' ? 'tab' : undefined}
        aria-pressed={role !== 'tablist' ? Boolean(item.defaultActive) : undefined}
        data-tab-mode={item.tabMode}
        data-exp-view={item.expView}
        title={item.title}
        aria-label={item.ariaLabel}
        onclick={item.onclick}
      >
        {@render renderContent(item)}
      </button>
    {/if}
  {/each}
</div>
