<script lang="ts" module>
  export type QuickAction = {
    id: string;
    label: string;
    caption: string;
    icon: 'reveal' | 'copy-name' | 'copy-path';
    run: () => void;
  };
</script>

<script lang="ts">
  let { actions }: { actions: QuickAction[] } = $props();
</script>

{#if actions.length}
  <div class="ms-context-quick" role="group" aria-label="Quick actions">
    {#each actions as action (action.id)}
      <button type="button" role="menuitem" class="qp-row-menu-item ms-context-quick-item"
        title={action.label} aria-label={action.label}
        onclick={(event) => { event.stopPropagation(); action.run(); }}>
        <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor"
          stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          {#if action.icon === 'reveal'}
            <path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" />
          {:else}
            <rect x="8" y="8" width="12" height="12" rx="2" /><path d="M16 8V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h2" />
            {#if action.icon === 'copy-path'}<path d="m11 15 2 2 4-5" />{/if}
          {/if}
        </svg>
        <span>{action.caption}</span>
      </button>
    {/each}
  </div>
{/if}
