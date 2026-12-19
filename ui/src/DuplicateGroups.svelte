<script lang="ts">
  import { duplicateView } from './duplicate-view.svelte';
  import { emitAppEvent } from './chrome/events';
  import { formatBytesBinary as bytes } from './format-media';
  import { matchKindLabel } from './organize/duplicate-quality';

  let maxSavings = $derived(
    Math.max(1, ...duplicateView.groups.map((g) => g.estimated_savings_bytes || 0)),
  );
  let totalSavings = $derived(
    duplicateView.groups.reduce((sum, g) => sum + (g.estimated_savings_bytes || 0), 0),
  );
  let exactCount = $derived(
    duplicateView.groups.filter((g) => g.match_kind === 'exact').length,
  );
  let similarCount = $derived(duplicateView.groups.length - exactCount);

  function select(groupId: string): void {
    emitAppEvent('ms-duplicate-group-select', { groupId });
  }

  function hasIssue(group: typeof duplicateView.groups[number]): boolean {
    return group.members.some((m) => !m.entry.is_online || m.entry.integrity_status === 'corrupted');
  }

  function savingsPct(amount: number): number {
    if (!amount || amount <= 0) return 0;
    return Math.max(4, Math.min(100, Math.round((amount / maxSavings) * 100)));
  }

  function primaryLabel(group: typeof duplicateView.groups[number]): string {
    const kept = group.members.find((m) => m.suggested_keep) ?? group.members[0];
    return kept?.entry.filename || 'Untitled group';
  }
</script>

{#if duplicateView.groups.length > 0}
  <div class="dup-list-summary tabular-nums" aria-label="Duplicate groups summary">
    <span class="dup-sum-counts">
      <strong>{duplicateView.groups.length}</strong> group{duplicateView.groups.length === 1 ? '' : 's'}
      {#if exactCount > 0 && similarCount > 0}
        <span class="muted">· {exactCount} exact, {similarCount} similar</span>
      {/if}
    </span>
    {#if totalSavings > 0}
      <span class="dup-sum-save">{bytes(totalSavings)}</span>
    {/if}
  </div>
{/if}

{#each duplicateView.groups as group (group.group_id)}
  {@const issue = hasIssue(group)}
  {@const barPct = savingsPct(group.estimated_savings_bytes)}
  <button
    class="dup-group-card"
    class:active={duplicateView.selectedGroupId === group.group_id}
    type="button"
    disabled={duplicateView.refreshing || duplicateView.loadError !== null}
    onclick={() => select(group.group_id)}
  >
    <div class="dup-card-top">
      <span class="badge" class:badge-ok={group.match_kind === 'exact'}>{matchKindLabel(group.match_kind)}</span>
      <span class="dup-card-conf muted tabular-nums">
        {#if issue}<span class="dup-issue-dot" title="Contains an offline or corrupted copy" aria-label="Attention needed"></span>{/if}
        {(group.confidence * 100).toFixed(0)}%
      </span>
    </div>
    <div class="dup-card-name" title={primaryLabel(group)}>{primaryLabel(group)}</div>
    <div class="dup-card-meta muted tabular-nums">
      <span>{group.members.length} files</span>
      {#if group.estimated_savings_bytes > 0}
        <span class="dup-card-save">Save {bytes(group.estimated_savings_bytes)}</span>
      {:else}
        <span>Review</span>
      {/if}
    </div>
    {#if barPct > 0}
      <span class="dup-card-bar" aria-hidden="true">
        <span class="dup-card-bar-fill" style:width={`${barPct}%`}></span>
      </span>
    {/if}
  </button>
{/each}

<style>
  .dup-list-summary {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 8px;
    padding: 4px 6px 6px;
    font-size: 11.5px;
    border-bottom: 1px solid color-mix(in srgb, var(--border) 65%, transparent);
    margin-bottom: 2px;
    flex-shrink: 0;
  }
  .dup-sum-counts { min-width: 0; white-space: nowrap; }
  .dup-sum-save {
    font-weight: 600;
    color: var(--ok);
    white-space: nowrap;
  }

  .dup-group-card {
    position: relative;
    overflow: hidden;
    font: inherit;
    color: inherit;
    text-align: left;
    width: 100%;
    border: 1px solid transparent;
    border-radius: 8px;
    padding: 8px 10px 9px;
    background: transparent;
    display: flex;
    flex-direction: column;
    gap: 3px;
    transition: background-color var(--motion-press, 150ms) var(--motion-ease, cubic-bezier(0.22, 1, 0.36, 1));
  }
  .dup-group-card:hover:not(:disabled) {
    background: color-mix(in srgb, var(--text) 7%, transparent);
  }
  .dup-group-card.active {
    background: color-mix(in srgb, var(--accent) 10%, transparent);
    border-color: color-mix(in srgb, var(--accent) 32%, transparent);
  }
  .dup-card-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }
  .dup-card-conf {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-size: 11px;
  }
  .dup-issue-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--warn);
    flex-shrink: 0;
  }
  .dup-card-name {
    font-size: 12.5px;
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .dup-card-meta {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    font-size: 11.5px;
  }
  .dup-card-save {
    color: var(--ok);
    font-weight: 500;
  }
  .dup-card-bar {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    height: 2px;
    background: transparent;
    pointer-events: none;
  }
  .dup-card-bar-fill {
    display: block;
    height: 100%;
    background: color-mix(in srgb, var(--ok) 55%, transparent);
  }
  .tabular-nums { font-variant-numeric: tabular-nums; }
</style>
