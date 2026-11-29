<script lang="ts">
  import { peopleView } from './people-view.svelte';
  function select(id: string): void { window.dispatchEvent(new CustomEvent('ms-face-group-select', { detail: { id } })); }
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
