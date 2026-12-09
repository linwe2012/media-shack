<script lang="ts">
  import { duplicateView } from './duplicate-view.svelte';
  import { emitAppEvent } from './chrome/events';

  function select(groupId: string): void {
    emitAppEvent('ms-duplicate-group-select', { groupId });
  }

  function bytes(value: number): string {
    if (value === 0) return '0 B';
    const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB'];
    let amount = value;
    let unit = 0;
    while (amount >= 1024 && unit < units.length - 1) { amount /= 1024; unit += 1; }
    return `${amount.toFixed(unit === 0 ? 0 : amount >= 100 ? 1 : 2)} ${units[unit]}`;
  }
</script>

{#each duplicateView.groups as group (group.group_id)}
  <button class="dup-group-card" class:active={duplicateView.selectedGroupId === group.group_id} type="button" onclick={() => select(group.group_id)}>
    <div><strong>{group.match_kind}</strong> · {(group.confidence * 100).toFixed(0)}%</div>
    <div class="muted">{group.members.length} files · Save {bytes(group.estimated_savings_bytes)}</div>
  </button>
{/each}

<style>
  .dup-group-card { font: inherit; color: inherit; text-align: left; width: 100%; }
</style>
