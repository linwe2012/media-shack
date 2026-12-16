<script lang="ts">
  import { duplicateView } from './duplicate-view.svelte';
  import { emitAppEvent } from './chrome/events';

  function select(groupId: string): void {
    emitAppEvent('ms-duplicate-group-select', { groupId });
  }

  import { formatBytesBinary as bytes } from './format-media';
</script>

{#each duplicateView.groups as group (group.group_id)}
  <button class="dup-group-card" class:active={duplicateView.selectedGroupId === group.group_id} type="button" disabled={duplicateView.refreshing || duplicateView.loadError !== null} onclick={() => select(group.group_id)}>
    <div><strong>{group.match_kind}</strong> · {(group.confidence * 100).toFixed(0)}%</div>
    <div class="muted">{group.members.length} files · Save {bytes(group.estimated_savings_bytes)}</div>
  </button>
{/each}

<style>
  .dup-group-card { font: inherit; color: inherit; text-align: left; width: 100%; }
</style>
