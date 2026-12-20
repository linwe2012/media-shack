<script lang="ts">
  import type { HTMLSelectAttributes } from 'svelte/elements';
  import type { Snippet } from 'svelte';

  interface Props extends Omit<HTMLSelectAttributes, 'size' | 'class' | 'value'> {
    value?: string | number;
    size?: 'sm' | 'md' | 'lg';
    className?: string;
    children?: Snippet;
  }

  let {
    value = $bindable(''),
    size = 'md',
    className = '',
    children,
    ...rest
  }: Props = $props();

  let classes = $derived(
    ['ui-select', size !== 'md' ? `ui-select-${size}` : '', className]
      .filter(Boolean)
      .join(' ')
  );
</script>

<select class={classes} bind:value {...rest}>
  {#if children}
    {@render children()}
  {/if}
</select>
