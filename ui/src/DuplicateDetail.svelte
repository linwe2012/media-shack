<script lang="ts">
  import { duplicateView } from './duplicate-view.svelte';
  import DuplicateComparison from './DuplicateComparison.svelte';
  import { emitAppEvent as emit } from './chrome/events';

  let checkedKeys = $state<string[]>([]);
  let selectedGroup = $derived(duplicateView.groups.find((group) => group.group_id === duplicateView.selectedGroupId) ?? duplicateView.groups[0] ?? null);
  let kept = $derived(selectedGroup?.members.find((member) => member.suggested_keep) ?? selectedGroup?.members[0] ?? null);

  let lastReview = '';
  let lastGroup = '';
  $effect(() => {
    const group = selectedGroup;
    if (!group) return;
    const identity = JSON.stringify([group.group_id, group.match_kind]);
    const review = JSON.stringify([identity, ...group.members.map(({ entry, suggested_keep }) =>
      [entry.file_key, entry.path, entry.blake3_hash, suggested_keep])]);
    if (review === lastReview) return;
    // Never re-arm an unchecked copy on a refresh; changed membership
    // in the same group requires an explicit selection.
    checkedKeys = identity !== lastGroup && group.match_kind === 'exact'
      ? group.members.filter(({ suggested_keep }) => !suggested_keep).map(({ entry }) => entry.file_key) : [];
    lastReview = review;
    lastGroup = identity;
  });

  function toggle(fileKey: string, checked: boolean): void {
    checkedKeys = checked
      ? [...new Set([...checkedKeys, fileKey])]
      : checkedKeys.filter((key) => key !== fileKey);
  }

  import { formatBytesBinary as bytes, formatDurationOrDash as duration } from './format-media';

</script>

{#if duplicateView.loadError}
  <p role="alert">Could not load duplicate groups: {duplicateView.loadError}</p>
  <button class="btn btn-secondary btn-sm" type="button" disabled={duplicateView.refreshing} onclick={() => emit('ms-duplicate-retry')}>Retry</button>
{:else if duplicateView.refreshing && !selectedGroup}
  <p class="muted">Loading duplicate groups…</p>
{:else if !selectedGroup}
  <p class="muted">No duplicate groups found for the selected filter.</p>
{:else if kept}
  <fieldset class="card-panel" disabled={duplicateView.refreshing} aria-busy={duplicateView.refreshing}>
    <div class="inline-row" style="justify-content:space-between">
      <div><strong>Group ({selectedGroup.match_kind})</strong> · Estimated savings: <strong>{bytes(selectedGroup.estimated_savings_bytes)}</strong></div>
      <div class="inline-row">
        <button id="dup-merge-tags" class="btn btn-secondary btn-sm" type="button" onclick={() => emit('ms-duplicate-merge-tags')}>Merge Tags into Kept</button>
        <button id="dup-dismiss" class="btn btn-ghost btn-sm" type="button" onclick={() => emit('ms-duplicate-dismiss')}>Dismiss Group</button>
        <button id="dup-trash-checked" class="btn btn-danger-outline btn-sm" type="button" disabled={checkedKeys.length === 0} onclick={() => emit('ms-duplicate-trash', { fileKeys: [...checkedKeys] })}>Move Checked Copies to Trash</button>
      </div>
    </div>
    <div class="muted" style="margin-top:6px">
      {#each selectedGroup.edges as edge (edge.id)}
        {#if edge.overlap_start_a != null}
          <div>Overlap: A [{duration(edge.overlap_start_a)}–{duration(edge.overlap_end_a)}] ({(edge.overlap_pct_a ?? 0).toFixed(0)}%) ↔ B [{duration(edge.overlap_start_b)}–{duration(edge.overlap_end_b)}] ({(edge.overlap_pct_b ?? 0).toFixed(0)}%)</div>
        {:else}<div>{edge.match_kind} · confidence {(edge.confidence * 100).toFixed(1)}%</div>{/if}
      {/each}
    </div>
    <div class="muted" style="margin-top:4px;font-size:12px;">
      {selectedGroup.match_kind === 'exact'
        ? 'Exact byte-for-byte duplicate (BLAKE3 verified). At least one copy is always protected from deletion.'
        : 'Visual / stream similarity match — audio tracks and endings may differ. Nothing is pre-checked; compare side-by-side before selecting.'}
    </div>
    <DuplicateComparison group={selectedGroup} />
    <div class="dup-files">
    <table class="table-simple">
      <thead><tr><th>Trash?</th><th>Path</th><th>Size</th><th>Res / Codec</th><th>Duration / Bitrate</th><th>Integrity</th><th>Recommendation</th></tr></thead>
      <tbody>
        {#each selectedGroup.members as member (member.entry.file_key)}
          {@const item = member.entry}
          <tr>
            <td><input type="checkbox" class="dup-copy-chk" value={item.file_key} checked={checkedKeys.includes(item.file_key)} onchange={(event) => toggle(item.file_key, event.currentTarget.checked)} aria-label={`Select ${item.filename} for OS Trash`} /></td>
            <td class="mono" style="max-width:260px;word-break:break-all">{item.path}</td>
            <td>{bytes(item.size_bytes)}</td>
            <td>{item.width ? `${item.width}×${item.height}` : '—'} · {item.video_codec || '—'}</td>
            <td>{duration(item.duration_secs)} · {item.bitrate ? `${Math.round(item.bitrate / 1000)}k` : '—'}</td>
            <td>{item.integrity_status}</td>
            <td>{#if member.suggested_keep}<span class="badge badge-ok">Keep</span> {/if}{member.keep_reason}</td>
          </tr>
        {/each}
      </tbody>
    </table>
    </div>
  </fieldset>
{/if}
