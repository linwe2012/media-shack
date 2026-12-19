<script lang="ts">
  import { duplicateView } from './duplicate-view.svelte';
  import DuplicateComparison from './DuplicateComparison.svelte';
  import { emitAppEvent as emit } from './chrome/events';
  import { formatBytesBinary as bytes, formatDurationOrDash as duration } from './format-media';
  import { matchKindLabel, scoreDuplicateMembers, type FactorTone } from './organize/duplicate-quality';

  let checkedKeys = $state<string[]>([]);
  let selectedGroup = $derived(duplicateView.groups.find((group) => group.group_id === duplicateView.selectedGroupId) ?? duplicateView.groups[0] ?? null);
  let kept = $derived(selectedGroup?.members.find((member) => member.suggested_keep) ?? selectedGroup?.members[0] ?? null);
  let quality = $derived(selectedGroup ? scoreDuplicateMembers(selectedGroup) : null);
  let anchorMember = $derived(selectedGroup && quality
    ? selectedGroup.members.find((m) => m.entry.file_key === quality.anchorKey) ?? kept
    : kept);
  let otherKeys = $derived(selectedGroup && quality
    ? selectedGroup.members.map((m) => m.entry.file_key).filter((key) => key !== quality.anchorKey)
    : []);
  let checkedBytes = $derived(selectedGroup
    ? selectedGroup.members
        .filter((m) => checkedKeys.includes(m.entry.file_key))
        .reduce((sum, m) => sum + (Number.isFinite(m.entry.size_bytes) ? m.entry.size_bytes : 0), 0)
    : 0);
  let allOthersChecked = $derived(
    otherKeys.length > 0 &&
    checkedKeys.length === otherKeys.length &&
    otherKeys.every((key) => checkedKeys.includes(key)),
  );
  let maxMemberCount = $derived(selectedGroup?.members.length ?? 0);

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
    if (checked && maxMemberCount > 0 && !checkedKeys.includes(fileKey) && checkedKeys.length >= maxMemberCount - 1) {
      return;
    }
    checkedKeys = checked
      ? [...new Set([...checkedKeys, fileKey])]
      : checkedKeys.filter((key) => key !== fileKey);
  }

  function checkOtherCopies(): void {
    if (!otherKeys.length) return;
    checkedKeys = [...otherKeys];
  }

  function clearChecks(): void {
    checkedKeys = [];
  }

  function badgeClass(tone: FactorTone): string {
    if (tone === 'ok') return 'badge-ok';
    if (tone === 'warn') return 'badge-warn';
    if (tone === 'err') return 'badge-err';
    if (tone === 'accent') return 'badge-active';
    return '';
  }

  function memberRoleTitle(fileKey: string, relationshipNote: string | null): string | undefined {
    if (!quality) return undefined;
    const info = quality.byKey[fileKey];
    if (!info) return undefined;
    if (info.isBackendKeep) return 'Primary keep copy chosen by catalog scoring (also used by Merge Tags)';
    if (info.isQualityLeader) return 'Highest-scoring copy by resolution, codec, duration, integrity, and audio';
    if (relationshipNote) return `Derived relationship: ${relationshipNote}`;
    return undefined;
  }
</script>

{#if duplicateView.loadError}
  <div class="dup-state-card" role="alert">
    <strong>Could not load duplicate groups</strong>
    <p class="muted">{duplicateView.loadError}</p>
    <button class="btn btn-secondary btn-sm" type="button" disabled={duplicateView.refreshing} onclick={() => emit('ms-duplicate-retry')}>Retry</button>
  </div>
{:else if duplicateView.refreshing && !selectedGroup}
  <div class="dup-state-card"><p class="muted">Loading duplicate groups…</p></div>
{:else if !selectedGroup}
  <div class="dup-state-card"><p class="muted">No duplicate groups found for the selected filter.</p></div>
{:else if kept && quality && anchorMember}
  <fieldset class="card-panel dup-detail-card" disabled={duplicateView.refreshing} aria-busy={duplicateView.refreshing}>
    <header class="dup-detail-head">
      <div class="dup-head-meta">
        <div class="dup-title-line">
          <span class="badge" class:badge-ok={selectedGroup.match_kind === 'exact'}>{matchKindLabel(selectedGroup.match_kind)}</span>
          <strong class="tabular-nums">{selectedGroup.members.length} copies</strong>
          <span class="dup-sep" aria-hidden="true">·</span>
          <span class="muted tabular-nums">{(selectedGroup.confidence * 100).toFixed(selectedGroup.match_kind === 'exact' ? 0 : 1)}% match</span>
          {#if selectedGroup.estimated_savings_bytes > 0}
            <span class="dup-sep" aria-hidden="true">·</span>
            <span class="dup-savings tabular-nums">Save {bytes(selectedGroup.estimated_savings_bytes)}</span>
          {/if}
        </div>
        <div class="dup-sub-note muted">
          {selectedGroup.match_kind === 'exact'
            ? 'Byte-for-byte duplicate (BLAKE3 verified). At least one copy always stays unchecked.'
            : selectedGroup.match_kind === 'equivalent_stream'
              ? 'Equivalent media streams in different containers or remuxes. Review before moving copies to Trash.'
              : 'Visual / stream similarity match — audio tracks and endings may differ. Nothing is pre-checked; compare frames before selecting.'}
        </div>
      </div>
      <div class="dup-head-actions">
        <button
          id="dup-merge-tags"
          class="btn btn-secondary btn-sm"
          type="button"
          title={`Merge tags from other copies into ${kept.entry.filename}`}
          onclick={() => emit('ms-duplicate-merge-tags')}
        >Merge Tags into Kept</button>
        <button id="dup-dismiss" class="btn btn-ghost btn-sm" type="button" onclick={() => emit('ms-duplicate-dismiss')}>Dismiss Group</button>
        <button
          id="dup-trash-checked"
          class="btn btn-danger-outline btn-sm tabular-nums"
          type="button"
          disabled={checkedKeys.length === 0}
          title={checkedKeys.length === 0 ? 'Check at least one copy below to move it to OS Trash' : `Review OS Trash plan for ${checkedKeys.length} checked copy/copies`}
          onclick={() => emit('ms-duplicate-trash', { fileKeys: [...checkedKeys] })}
        >
          {#if checkedKeys.length > 0}
            Move {checkedKeys.length} to Trash ({bytes(checkedBytes)})
          {:else}
            Move Checked Copies to Trash
          {/if}
        </button>
      </div>
    </header>

    <section class="dup-keep-strip" aria-label={quality.hasBackendKeep ? 'Suggested keep summary' : 'Highest-scoring copy summary'}>
      <div class="dup-keep-info">
        <div class="dup-keep-line">
          <span class="dup-keep-kicker">{quality.hasBackendKeep ? 'Suggested keep' : 'Quality leader'}</span>
          <strong class="dup-keep-name" title={anchorMember.entry.path}>{anchorMember.entry.filename}</strong>
          {#if quality.summaryReasons.length > 0}
            <div class="dup-reason-chips">
              {#each quality.summaryReasons as reason (reason)}
                <span class="dup-chip">{reason}</span>
              {/each}
            </div>
          {/if}
        </div>
        {#if quality.leaderDiffersFromBackendKeep}
          <div class="dup-keep-hint muted">
            Another copy leads on technical quality attributes — compare both rows below before choosing.
          </div>
        {:else if !quality.hasBackendKeep}
          <div class="dup-keep-hint muted">
            Advisory ranking from resolution, codec, duration, audio, and integrity — verify side-by-side first.
          </div>
        {/if}
      </div>
      <div class="dup-keep-actions">
        <button
          type="button"
          class="btn btn-secondary btn-sm"
          disabled={otherKeys.length === 0 || allOthersChecked}
          title={otherKeys.length === 0 ? 'Only one copy in this group' : allOthersChecked ? 'All other copies are already checked' : `Check ${otherKeys.length} other ${otherKeys.length === 1 ? 'copy' : 'copies'} without deleting anything`}
          onclick={checkOtherCopies}
        >Check Other Copies</button>
        <button
          type="button"
          class="btn btn-ghost btn-sm"
          disabled={checkedKeys.length === 0}
          title={checkedKeys.length === 0 ? 'No copies are currently checked' : 'Uncheck all copies'}
          onclick={clearChecks}
        >Clear Checks</button>
      </div>
    </section>

    {#if selectedGroup.edges.some((edge) => edge.overlap_start_a != null)}
      <div class="dup-overlap-strip muted tabular-nums">
        {#each selectedGroup.edges as edge (edge.id)}
          {#if edge.overlap_start_a != null}
            <div>Overlap: A [{duration(edge.overlap_start_a)}–{duration(edge.overlap_end_a)}] ({(edge.overlap_pct_a ?? 0).toFixed(0)}%) ↔ B [{duration(edge.overlap_start_b)}–{duration(edge.overlap_end_b)}] ({(edge.overlap_pct_b ?? 0).toFixed(0)}%)</div>
          {/if}
        {/each}
      </div>
    {/if}

    <DuplicateComparison group={selectedGroup} />

    <div class="dup-files">
      <table class="table-simple dup-members-table">
        <thead>
          <tr>
            <th class="col-chk">Trash</th>
            <th>Copy</th>
            <th class="col-num">Size</th>
            <th>Video</th>
            <th class="col-num">Duration / Bitrate</th>
            <th>Integrity</th>
            <th>Why it ranks here</th>
          </tr>
        </thead>
        <tbody>
          {#each selectedGroup.members as member (member.entry.file_key)}
            {@const item = member.entry}
            {@const score = quality.byKey[item.file_key]}
            {@const isChecked = checkedKeys.includes(item.file_key)}
            {@const protectLast = !isChecked && checkedKeys.length >= Math.max(0, maxMemberCount - 1)}
            <tr class:is-anchor={score?.isRecommendedKeep} class:is-checked={isChecked}>
              <td class="col-chk">
                <input
                  type="checkbox"
                  class="dup-copy-chk"
                  value={item.file_key}
                  checked={isChecked}
                  disabled={protectLast}
                  title={protectLast ? 'At least one copy must remain unchecked' : undefined}
                  onchange={(event) => toggle(item.file_key, event.currentTarget.checked)}
                  aria-label={`Select ${item.filename} for OS Trash`}
                />
              </td>
              <td class="col-path">
                <div class="dup-file-name" title={item.filename}>{item.filename}</div>
                <div class="mono muted dup-file-dir" title={item.path}>{item.path}</div>
              </td>
              <td class="col-num tabular-nums">{bytes(item.size_bytes)}</td>
              <td class="tabular-nums">
                {item.width ? `${item.width}×${item.height}` : '—'}
                <span class="muted">· {score?.codecLabel || '—'}</span>
              </td>
              <td class="col-num tabular-nums">
                {duration(item.duration_secs)}
                <span class="muted">· {item.bitrate ? `${Math.round(item.bitrate / 1000)}k` : '—'}</span>
              </td>
              <td>
                <span class="dup-integrity" class:is-ok={item.integrity_status === 'valid'} class:is-err={item.integrity_status === 'corrupted'} class:is-warn={item.integrity_status === 'changed'}>
                  {item.integrity_status}
                </span>
              </td>
              <td class="col-rec">
                <div class="dup-rec-badges" title={memberRoleTitle(item.file_key, member.relationship_note)}>
                  {#if member.suggested_keep}
                    <span class="badge badge-ok">Keep</span>
                  {:else if score?.isQualityLeader && !quality.hasBackendKeep}
                    <span class="badge badge-active">Leader</span>
                  {/if}
                  {#if score}
                    {#each score.badges.slice(0, 3) as b (`${item.file_key}-${b.label}`)}
                      <span class="badge {badgeClass(b.tone)}" title={b.detail}>{b.label}</span>
                    {/each}
                  {/if}
                </div>
                {#if member.relationship_note}
                  <div class="dup-rec-note muted">{member.relationship_note}</div>
                {:else if !quality.hasDifferences && !member.suggested_keep}
                  <div class="dup-rec-note muted">{member.keep_reason}</div>
                {/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  </fieldset>
{/if}

<style>
  .dup-state-card {
    padding: 20px;
    border-radius: 10px;
    background: var(--surface);
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 8px;
  }
  .dup-state-card p { margin: 0; font-size: 13px; }

  .dup-detail-card {
    border: 0;
    border-radius: 10px;
    background: var(--surface);
    padding: 14px 16px;
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-width: 0;
  }

  .dup-detail-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 10px 16px;
  }
  .dup-head-meta {
    min-width: 0;
    flex: 1 1 260px;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .dup-title-line {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 7px;
    font-size: 13.5px;
  }
  .dup-sep { color: var(--text-muted); opacity: 0.6; }
  .dup-savings {
    font-weight: 600;
    color: var(--ok);
  }
  .dup-sub-note {
    font-size: 12px;
    line-height: 1.45;
  }
  .dup-head-actions {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
  }

  .dup-keep-strip {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 10px 14px;
    padding: 10px 12px;
    border-radius: 8px;
    background: color-mix(in srgb, var(--text) 4%, transparent);
  }
  .dup-keep-info {
    min-width: 0;
    flex: 1 1 240px;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .dup-keep-line {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px 8px;
    font-size: 12.5px;
  }
  .dup-keep-kicker {
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--text-muted);
  }
  .dup-keep-name {
    max-width: 320px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .dup-reason-chips {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 4px;
  }
  .dup-chip {
    display: inline-flex;
    align-items: center;
    padding: 1px 6px;
    border-radius: 999px;
    font-size: 11px;
    font-weight: 500;
    background: color-mix(in srgb, var(--text) 7%, transparent);
    color: var(--text);
  }
  .dup-keep-hint { font-size: 11.5px; }
  .dup-keep-actions {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-shrink: 0;
  }

  .dup-overlap-strip {
    display: flex;
    flex-direction: column;
    gap: 2px;
    font-size: 12px;
    padding: 6px 10px;
    border-radius: 6px;
    background: color-mix(in srgb, var(--text) 3%, transparent);
  }

  .dup-members-table {
    width: 100%;
    border-collapse: collapse;
    font-size: 12px;
  }
  .dup-members-table th {
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.03em;
    text-transform: uppercase;
    color: var(--text-muted);
    padding: 6px 8px;
    border-bottom: 1px solid var(--border);
    text-align: left;
    white-space: nowrap;
  }
  .dup-members-table td {
    padding: 8px;
    border-bottom: 1px solid color-mix(in srgb, var(--border) 60%, transparent);
    vertical-align: top;
  }
  .dup-members-table tbody tr:last-child td { border-bottom: none; }
  .dup-members-table tbody tr:hover {
    background: color-mix(in srgb, var(--text) 4%, transparent);
  }
  .dup-members-table tbody tr.is-anchor {
    background: color-mix(in srgb, var(--ok) 6%, transparent);
  }
  .dup-members-table tbody tr.is-checked {
    background: color-mix(in srgb, var(--err) 5%, transparent);
  }
  .dup-members-table tbody tr.is-checked:hover {
    background: color-mix(in srgb, var(--err) 9%, transparent);
  }

  .col-chk { width: 42px; text-align: center; }
  .col-num { text-align: right; white-space: nowrap; }
  .col-path { max-width: 280px; min-width: 160px; }
  .dup-file-name {
    font-weight: 600;
    color: var(--text);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .dup-file-dir {
    font-size: 11px;
    word-break: break-all;
    margin-top: 2px;
  }
  .dup-integrity {
    text-transform: capitalize;
    color: var(--text-muted);
  }
  .dup-integrity.is-ok { color: var(--ok); }
  .dup-integrity.is-warn { color: var(--warn); }
  .dup-integrity.is-err { color: var(--err); font-weight: 600; }
  .col-rec { min-width: 150px; }
  .dup-rec-badges {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    align-items: center;
  }
  .dup-rec-note {
    font-size: 11px;
    margin-top: 3px;
  }
  .tabular-nums { font-variant-numeric: tabular-nums; }
</style>
