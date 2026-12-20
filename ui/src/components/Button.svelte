<script lang="ts">
  import type { Snippet } from 'svelte';

  export type ButtonSize = 'sm' | 'md' | 'lg';
  export type ButtonVariant = 'primary' | 'accent' | 'secondary' | 'ghost' | 'danger' | 'warn' | 'accent-soft';

  interface Props {
    size?: ButtonSize;
    variant?: ButtonVariant;
    iconOnly?: boolean;
    pill?: boolean;
    type?: 'button' | 'submit' | 'reset';
    disabled?: boolean;
    active?: boolean;
    title?: string;
    ariaLabel?: string;
    ariaPressed?: boolean;
    ariaExpanded?: boolean;
    className?: string;
    id?: string;
    onclick?: (event: MouseEvent) => void;
    children?: Snippet;
  }

  let {
    size = 'md',
    variant = 'secondary',
    iconOnly = false,
    pill = false,
    type = 'button',
    disabled = false,
    active = false,
    title,
    ariaLabel,
    ariaPressed,
    ariaExpanded,
    className = '',
    id,
    onclick,
    children,
  }: Props = $props();

  const classes = $derived(
    [
      'btn',
      `btn-${size}`,
      `btn-${variant}`,
      iconOnly ? 'btn-icon' : '',
      pill ? 'btn-pill' : '',
      active ? 'active' : '',
      className,
    ]
      .filter(Boolean)
      .join(' '),
  );
</script>

<button
  {id}
  {type}
  class={classes}
  {disabled}
  {title}
  aria-label={ariaLabel}
  aria-pressed={ariaPressed}
  aria-expanded={ariaExpanded}
  {onclick}
>
  {@render children?.()}
</button>
