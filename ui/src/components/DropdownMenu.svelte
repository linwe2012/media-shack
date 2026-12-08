<script lang="ts">
  import type { Snippet } from 'svelte';

  interface Props {
    open: boolean;
    align?: 'left' | 'right';
    width?: number;
    ariaLabel?: string;
    className?: string;
    children: Snippet;
  }

  let {
    open,
    align = 'right',
    width,
    ariaLabel,
    className = '',
    children,
  }: Props = $props();
</script>

{#if open}
  <div
    class={`ms-dropdown-menu align-${align} ${className}`.trim()}
    style={width ? `width:${width}px;` : undefined}
    role="menu"
    aria-label={ariaLabel}
  >
    {@render children()}
  </div>
{/if}
