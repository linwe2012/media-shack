<script lang="ts">
  import type { Snippet } from 'svelte';

  interface Props {
    id?: string;
    title: string;
    subtitle?: string;
    checked: boolean;
    disabled?: boolean;
    variant?: 'tile' | 'row';
    onchange: (checked: boolean) => void;
    subtitleContent?: Snippet;
  }

  let {
    id,
    title,
    subtitle,
    checked,
    disabled = false,
    variant = 'tile',
    onchange,
    subtitleContent,
  }: Props = $props();
</script>

<label
  class={variant === 'tile'
    ? 'check-row-card settings-toggle-tile'
    : 'settings-toggle-row'}
>
  <div class="min-w-0">
    <div class="check-title">{title}</div>
    {#if subtitleContent}
      <div class="check-sub">{@render subtitleContent()}</div>
    {:else if subtitle}
      <div class="check-sub">{subtitle}</div>
    {/if}
  </div>
  <input
    {id}
    type="checkbox"
    class="switch-chk"
    {checked}
    {disabled}
    onchange={(event) => onchange(event.currentTarget.checked)}
  />
</label>
