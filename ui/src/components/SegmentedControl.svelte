<script lang="ts" module>
  export interface SegmentedOption<V extends string = string> {
    value: V;
    label: string;
    id?: string;
    title?: string;
    ariaLabel?: string;
    disabled?: boolean;
    iconPath?: string;
    className?: string;
    dataAttrs?: Record<string, string | undefined>;
  }
</script>

<script lang="ts" generics="T extends string = string">
  import type { Snippet } from 'svelte';

  interface Props {
    options: SegmentedOption<T>[];
    value: T | null;
    onchange: (value: T, button: HTMLButtonElement) => void;
    size?: 'md' | 'sm';
    variant?: 'switcher' | 'grid';
    bare?: boolean;
    columns?: 2 | 3 | 4 | 5 | 6;
    role?: 'group' | 'tablist';
    id?: string;
    dataSeg?: string;
    ariaLabel?: string;
    className?: string;
    content?: Snippet<[SegmentedOption<T>, boolean]>;
  }

  let {
    options,
    value,
    onchange,
    size = 'md',
    variant = 'switcher',
    bare = false,
    columns,
    role = 'group',
    id,
    dataSeg,
    ariaLabel,
    className = '',
    content,
  }: Props = $props();

  let containerClass = $derived(
    variant === 'grid'
      ? `${columns ? `seg-grid-${columns}` : ''} ${className}`.trim()
      : `mode-switcher ${size === 'sm' ? 'mode-switcher-sm' : ''} ${bare ? 'mode-switcher-bare' : ''} ${className}`.trim()
  );

  let isTabList = $derived(role === 'tablist');
  let baseBtnClass = $derived(variant === 'grid' ? 'seg-btn' : 'tab-mode-btn');

  function handleKeydown(
    event: KeyboardEvent & { currentTarget: HTMLButtonElement },
    index: number
  ) {
    if (!isTabList || event.altKey || event.ctrlKey || event.metaKey) return;
    const enabled = options
      .map((opt, i) => ({ opt, i }))
      .filter(({ opt }) => !opt.disabled);
    if (!enabled.length) return;
    const pos = enabled.findIndex(({ i }) => i === index);
    if (pos === -1) return;

    let nextPos: number | null = null;
    if (event.key === 'Home') nextPos = 0;
    else if (event.key === 'End') nextPos = enabled.length - 1;
    else if (event.key === 'ArrowRight') nextPos = (pos + 1) % enabled.length;
    else if (event.key === 'ArrowLeft') nextPos = (pos + enabled.length - 1) % enabled.length;
    if (nextPos === null) return;

    event.preventDefault();
    const target = enabled[nextPos];
    const buttons = event.currentTarget.parentElement?.querySelectorAll<HTMLButtonElement>('[role=tab]');
    const button = buttons?.[target.i];
    if (button) {
      button.focus();
      onchange(target.opt.value, button);
    }
  }
</script>

<div
  {id}
  class={containerClass}
  data-seg={dataSeg}
  {role}
  aria-label={ariaLabel}
>
  {#each options as opt, index (opt.value)}
    {@const active = value === opt.value}
    <button
      id={opt.id}
      type="button"
      role={isTabList ? 'tab' : undefined}
      class={opt.className ? `${baseBtnClass} ${opt.className}` : baseBtnClass}
      class:active
      disabled={opt.disabled}
      title={opt.title}
      aria-label={opt.ariaLabel}
      aria-pressed={isTabList ? undefined : active}
      aria-selected={isTabList ? active : undefined}
      tabindex={isTabList ? (active || (value === null && index === 0) ? 0 : -1) : undefined}
      {...opt.dataAttrs}
      onclick={(event) => onchange(opt.value, event.currentTarget)}
      onkeydown={(event) => handleKeydown(event, index)}
    >
      {#if content}
        {@render content(opt, active)}
      {:else if opt.iconPath}
        <svg width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.9" viewBox="0 0 24 24" aria-hidden="true">
          <path stroke-linecap="round" stroke-linejoin="round" d={opt.iconPath} />
        </svg>
        <span>{opt.label}</span>
      {:else}
        {opt.label}
      {/if}
    </button>
  {/each}
</div>
