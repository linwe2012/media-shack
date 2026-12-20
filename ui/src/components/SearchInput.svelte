<script lang="ts">
  interface Props {
    id?: string;
    value?: string;
    placeholder?: string;
    ariaLabel?: string;
    size?: 'sm' | 'md' | 'lg';
    shortcutHint?: string;
    countLabel?: string;
    className?: string;
    inputEl?: HTMLInputElement | null;
    oninput?: (value: string) => void;
    onclear?: () => void;
  }

  let {
    id,
    value = $bindable(''),
    placeholder = 'Search…',
    ariaLabel,
    size = 'md',
    shortcutHint = '',
    countLabel = '',
    className = '',
    inputEl = $bindable(null),
    oninput,
    onclear,
  }: Props = $props();

  let hasQuery = $derived(value.trim().length > 0);
  let boxClass = $derived(
    [
      'ui-search-box',
      size !== 'md' ? `ui-search-box-${size}` : '',
      hasQuery ? 'has-query' : '',
      className,
    ]
      .filter(Boolean)
      .join(' ')
  );

  function handleClear() {
    value = '';
    oninput?.('');
    onclear?.();
    inputEl?.focus();
  }
</script>

<div class={boxClass}>
  <svg
    class="ui-search-box-icon"
    width="13"
    height="13"
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    stroke-width="2"
    aria-hidden="true"
  >
    <circle cx="11" cy="11" r="8" />
    <path d="m21 21-4.3-4.3" stroke-linecap="round" />
  </svg>
  <input
    bind:this={inputEl}
    {id}
    type="search"
    class="ui-search-box-input"
    {placeholder}
    aria-label={ariaLabel ?? placeholder}
    bind:value
    oninput={(e) => oninput?.(e.currentTarget.value)}
  />
  {#if !hasQuery && shortcutHint}
    <kbd class="ui-search-box-kbd">{shortcutHint}</kbd>
  {/if}
  {#if hasQuery && countLabel}
    <span class="ui-search-box-count">{countLabel}</span>
  {/if}
  {#if hasQuery}
    <button
      type="button"
      class="ui-search-box-clear"
      aria-label="Clear search"
      onclick={handleClear}
    >
      <svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2">
        <path d="M18 6 6 18M6 6l12 12" stroke-linecap="round" />
      </svg>
    </button>
  {/if}
</div>
