<script lang="ts">
  import type { Snippet } from 'svelte';

  let {
    id,
    active = false,
    iconOnly = false,
    className = '',
    title,
    ariaLabel,
    ariaExpanded,
    ariaHaspopup,
    onclick,
    children,
  }: {
    id?: string;
    active?: boolean;
    iconOnly?: boolean;
    className?: string;
    title?: string;
    ariaLabel?: string;
    ariaExpanded?: boolean;
    ariaHaspopup?: 'dialog' | 'menu' | 'listbox' | 'tree' | 'grid' | boolean;
    onclick?: (e: MouseEvent) => void;
    children: Snippet;
  } = $props();
</script>

<button
  {id}
  type="button"
  class={`status-bar-btn${iconOnly ? ' is-icon-only' : ''}${className ? ` ${className}` : ''}`}
  class:active
  {title}
  aria-label={ariaLabel}
  aria-expanded={ariaExpanded}
  aria-haspopup={ariaHaspopup}
  {onclick}
>
  {@render children()}
</button>
