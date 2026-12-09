<script lang="ts">
  import { peopleView } from './people-view.svelte';
  import { emitAppEvent } from './chrome/events';
  function select(id: string): void { emitAppEvent('ms-face-group-select', { id }); }
</script>

<style>
  .dup-group-card { font: inherit; color: inherit; text-align: left; width: 100%; }
</style>

{#each peopleView.groups as group (group.id)}
  <button type="button" class="dup-group-card" class:active={peopleView.selectedGroupId === group.id} onclick={() => select(group.id)}>
    <strong>{group.label || (group.is_unassigned ? 'Unassigned' : 'Unnamed Person')}</strong>
    <div class="muted">{group.observation_count} observations across {group.media_count} files</div>
  </button>
{/each}
