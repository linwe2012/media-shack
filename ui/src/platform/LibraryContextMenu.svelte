<script lang="ts">
  import ContextQuickActions from '../components/ContextQuickActions.svelte';
  import { restoreMenuFocus, viewportContextMenu } from '../components/queue-row-menu';
  import { platformUi, type PlatformContextMenuItem } from './platform-ui.svelte';

  const menu = $derived(platformUi.contextMenu);
  const reveal = $derived(menu.items.find((item) => item.quickReveal));
  function close(restore: boolean) {
    const invoker = menu.point?.invoker;
    platformUi.contextMenu = { point: null, items: [] };
    if (restore) restoreMenuFocus(invoker);
  }
  function select(item: PlatformContextMenuItem) {
    close(true);
    item.onSelect();
  }
</script>

{#if menu.point}
  <div id="ctx-menu" class="qp-row-menu is-fixed ms-ctx-menu" role="menu" aria-label="Library actions"
    use:viewportContextMenu={{ point: menu.point, dismiss: close }}>
    {#if reveal}
      <ContextQuickActions actions={[{ id: 'reveal', label: reveal.label, caption: 'Reveal', icon: 'reveal',
        run: () => { if (reveal) select(reveal); } }]} />
    {/if}
    {#each menu.items.filter((item) => !item.quickReveal) as item (item.label)}
      <button type="button" class="qp-row-menu-item" role="menuitem"
        onclick={() => select(item)}>{item.label}</button>
    {/each}
  </div>
{/if}
