<script lang="ts">
  import type { Snippet } from 'svelte';

  interface Props {
    id?: string;
    title?: string;
    subtitle?: string;
    checked: boolean;
    disabled?: boolean;
    // For settings that must remain at the confirmed value during an async save.
    deferChange?: boolean;
    variant?: 'tile' | 'row' | 'card';
    className?: string;
    style?: string;
    interactiveContent?: boolean;
    onchange: (checked: boolean) => void;
    titleContent?: Snippet;
    subtitleContent?: Snippet;
  }

  let {
    id,
    title = '',
    subtitle,
    checked,
    disabled = false,
    deferChange = false,
    variant = 'tile',
    className = '',
    style,
    interactiveContent = false,
    onchange,
    titleContent,
    subtitleContent,
  }: Props = $props();

  const labelId = $props.id();
  let baseClass = $derived(
    variant === 'tile'
      ? 'check-row-card settings-toggle-tile'
      : variant === 'card'
        ? 'check-row-card'
        : 'settings-toggle-row'
  );
  let rowClass = $derived(`${baseClass} ${className}`.trim());
  let useDiv = $derived(interactiveContent || Boolean(titleContent));
</script>

{#snippet inner()}
  <div class="min-w-0">
    {#if titleContent}
      <div id={labelId} class="check-title">{@render titleContent()}</div>
    {:else if title}
      <div id={labelId} class="check-title">{title}</div>
    {/if}
    {#if subtitleContent}
      <div class="check-sub">{@render subtitleContent()}</div>
    {:else if subtitle}
      <div class="check-sub">{subtitle}</div>
    {/if}
  </div>
  <input
    {id}
    type="checkbox"
    role="switch"
    aria-checked={checked}
    aria-labelledby={title || titleContent ? labelId : undefined}
    class="switch-chk"
    {checked}
    {disabled}
    onchange={(event) => {
      const next = event.currentTarget.checked;
      if (deferChange) event.currentTarget.checked = checked;
      onchange(next);
    }}
  />
{/snippet}

{#if useDiv}
  <div class={rowClass} {style}>
    {@render inner()}
  </div>
{:else}
  <label class={rowClass} {style}>
    {@render inner()}
  </label>
{/if}
