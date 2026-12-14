<script lang="ts">
  import { tick } from 'svelte';
  import { MODES, WORKSPACE_MODES, type WorkspaceMode } from '../chrome/modes';

  let { value, onchange, empty = false }: {
    value: WorkspaceMode | null;
    onchange: (mode: WorkspaceMode) => void;
    empty?: boolean;
  } = $props();

  function choose(mode: WorkspaceMode, button: HTMLButtonElement) {
    if (mode === value) return;
    onchange(mode);
    // Playground and Organize have an independent empty view. Keep keyboard
    // focus on the corresponding header tab when this rail disappears.
    if (empty && document.activeElement === button) {
      void tick().then(() => {
        if (!button.getClientRects().length && document.activeElement === document.body) {
          document.querySelector<HTMLButtonElement>('[data-tab-mode="' + mode + '"]')?.focus();
        }
      });
    }
  }

  function navigate(event: KeyboardEvent & { currentTarget: HTMLButtonElement }, index: number) {
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    const count = WORKSPACE_MODES.length;
    const next = event.key === 'Home' ? 0 : event.key === 'End' ? count - 1
      : event.key === 'ArrowRight' ? (index + 1) % count
      : event.key === 'ArrowLeft' ? (index + count - 1) % count : null;
    if (next === null) return;
    event.preventDefault();
    const button = event.currentTarget.parentElement?.querySelectorAll<HTMLButtonElement>('[role=tab]')[next];
    if (button) {
      button.focus();
      choose(WORKSPACE_MODES[next], button);
    }
  }
</script>

<div
  id={empty ? 'empty-mode-picker' : 'tab-mode-switcher'}
  class="mode-switcher workspace-mode-rail"
  role="tablist"
  aria-label={empty ? 'Empty workspace mode' : 'Tab action mode'}
>
  {#each WORKSPACE_MODES as mode, index (mode)}
    {@const meta = MODES[mode]}
    <button
      type="button"
      role="tab"
      data-workspace-mode={mode}
      data-tab-mode={empty ? undefined : mode}
      data-empty-mode={empty ? mode : undefined}
      class="tab-mode-btn"
      class:active={value === mode}
      aria-selected={value === mode}
      tabindex={value === mode || (!value && index === 0) ? 0 : -1}
      title={meta.desc}
      onclick={(event) => choose(mode, event.currentTarget)}
      onkeydown={(event) => navigate(event, index)}
    >
      <svg width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.9" viewBox="0 0 24 24" aria-hidden="true">
        <path stroke-linecap="round" stroke-linejoin="round" d={meta.iconPath} />
      </svg>
      <span>{meta.label}</span>
    </button>
  {/each}
</div>
