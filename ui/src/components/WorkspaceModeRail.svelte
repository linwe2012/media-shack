<script lang="ts">
  import { tick } from 'svelte';
  import { MODES, WORKSPACE_MODES, type WorkspaceMode } from '../chrome/modes';
  import SegmentedControl, { type SegmentedOption } from './SegmentedControl.svelte';

  let { value, onchange, empty = false }: {
    value: WorkspaceMode | null;
    onchange: (mode: WorkspaceMode) => void;
    empty?: boolean;
  } = $props();

  let options = $derived<SegmentedOption<WorkspaceMode>[]>(
    WORKSPACE_MODES.map((mode) => {
      const meta = MODES[mode];
      return {
        value: mode,
        label: meta.label,
        title: meta.desc,
        iconPath: meta.iconPath,
        dataAttrs: {
          'data-workspace-mode': mode,
          'data-tab-mode': empty ? undefined : mode,
          'data-empty-mode': empty ? mode : undefined,
        },
      };
    })
  );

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
</script>

<SegmentedControl
  id={empty ? 'empty-mode-picker' : 'tab-mode-switcher'}
  className="workspace-mode-rail"
  bare
  role="tablist"
  ariaLabel={empty ? 'Empty workspace mode' : 'Tab action mode'}
  {options}
  {value}
  onchange={choose}
/>
