<script lang="ts">
  import type { Snippet } from 'svelte';

  interface Props {
    tone?: 'neutral' | 'accent' | 'ok' | 'warn' | 'danger';
    size?: 'sm' | 'md';
    label?: string;
    className?: string;
    ondismiss?: () => void;
    children?: Snippet;
  }

  let {
    tone = 'neutral',
    size = 'sm',
    label = '',
    className = '',
    ondismiss,
    children,
  }: Props = $props();

  let classes = $derived(
    ['ui-badge', `ui-badge-${tone}`, `ui-badge-${size}`, className]
      .filter(Boolean)
      .join(' ')
  );
</script>

<span class={classes}>
  {#if children}
    {@render children()}
  {:else}
    {label}
  {/if}
  {#if ondismiss}
    <button
      type="button"
      class="ui-search-box-clear"
      aria-label="Remove {label}"
      onclick={ondismiss}
    >
      ×
    </button>
  {/if}
</span>
