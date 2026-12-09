<script lang="ts">
  import { platformUi } from './platform-ui.svelte';

  const menu = $derived(platformUi.contextMenu);
</script>

<div
  id="ctx-menu"
  class="ctx-menu"
  class:hidden={!menu.open}
  role="menu"
  style:left={`${menu.x}px`}
  style:top={`${menu.y}px`}
>
  {#each menu.items as item (item.label)}
    <button
      type="button"
      class="ctx-item"
      role="menuitem"
      onclick={() => {
        platformUi.contextMenu.open = false;
        item.onSelect();
      }}
    >{item.label}</button>
  {/each}
</div>
