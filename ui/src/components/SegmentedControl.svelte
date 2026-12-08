<script lang="ts">
  export interface SegmentedOption<T extends string = string> {
    value: T;
    label: string;
    title?: string;
    disabled?: boolean;
  }

  interface Props<T extends string = string> {
    options: SegmentedOption<T>[];
    value: T;
    onchange: (value: T) => void;
    size?: 'md' | 'sm';
    ariaLabel?: string;
    className?: string;
  }

  let {
    options,
    value,
    onchange,
    size = 'md',
    ariaLabel,
    className = '',
  }: Props = $props();
</script>

<div
  class={`mode-switcher ${size === 'sm' ? 'mode-switcher-sm' : ''} ${className}`.trim()}
  role="group"
  aria-label={ariaLabel}
>
  {#each options as opt (opt.value)}
    <button
      type="button"
      class="tab-mode-btn"
      class:active={value === opt.value}
      disabled={opt.disabled}
      title={opt.title}
      aria-pressed={value === opt.value}
      onclick={() => onchange(opt.value)}
    >
      {opt.label}
    </button>
  {/each}
</div>
