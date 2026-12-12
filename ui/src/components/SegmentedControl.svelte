<script lang="ts" module>
  export interface SegmentedOption<V extends string = string> {
    value: V;
    label: string;
    title?: string;
    disabled?: boolean;
  }
</script>

<script lang="ts" generics="T extends string = string">

  interface Props {
    options: SegmentedOption<T>[];
    value: T;
    onchange: (value: T) => void;
    size?: 'md' | 'sm';
    variant?: 'switcher' | 'grid';
    columns?: 2 | 3 | 4 | 5 | 6;
    id?: string;
    dataSeg?: string;
    ariaLabel?: string;
    className?: string;
  }

  let {
    options,
    value,
    onchange,
    size = 'md',
    variant = 'switcher',
    columns,
    id,
    dataSeg,
    ariaLabel,
    className = '',
  }: Props = $props();

  let containerClass = $derived(
    variant === 'grid'
      ? `${columns && columns !== 5 && columns !== 6 ? `seg-grid-${columns}` : ''} ${className}`.trim()
      : `mode-switcher ${size === 'sm' ? 'mode-switcher-sm' : ''} ${className}`.trim()
  );

  let containerStyle = $derived(
    variant === 'grid' && (columns === 5 || columns === 6)
      ? `display:grid;grid-template-columns:repeat(${columns},minmax(0,1fr));gap:3px;`
      : undefined
  );
</script>

<div
  {id}
  class={containerClass}
  style={containerStyle}
  data-seg={dataSeg}
  role="group"
  aria-label={ariaLabel}
>
  {#each options as opt (opt.value)}
    <button
      type="button"
      class={variant === 'grid' ? 'seg-btn' : 'tab-mode-btn'}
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
