<script lang="ts">
  import { formatBytes, formatDuration } from '../format-media';
  import { platformUi } from './platform-ui.svelte';

  const insp = $derived(platformUi.inspector);
  const detail = $derived(insp.detail);
  const entry = $derived(detail?.entry ?? null);

  let titleVal = $state('');
  let creatorVal = $state('');
  let dateVal = $state('');
  let newTagVal = $state('');
  let syncPolicy = $state('merge');

  $effect(() => {
    const e = entry;
    if (e) {
      titleVal = e.title || '';
      creatorVal = e.creator || '';
      dateVal = e.recorded_at || '';
      newTagVal = '';
    }
  });
</script>

<div id="lib-inspector-content" class="side-panel-content">
  {#if insp.error}
    <p class="muted">{insp.error}</p>
  {:else if !detail || !entry}
    <p class="muted">Select a media item to inspect metadata, tags, relationships, OCR text, and integrity.</p>
  {:else}
    <div class="side-section">
      {#if insp.thumbUrl}
        <img
          src={insp.thumbUrl}
          alt={entry.filename}
          style="width:100%;max-height:160px;object-fit:contain;border-radius:6px;background:#000;margin-bottom:8px"
        />
      {/if}
      <h3 style="word-break:break-all">{entry.filename}</h3>
      <div class="mono muted" style="word-break:break-all;margin-bottom:6px">{entry.path}</div>
      <div class="inline-row">
        <button id="insp-reveal" class="btn btn-ghost btn-sm" type="button" onclick={() => insp.onReveal(entry.path)}>Reveal</button>
        <button id="insp-open" class="btn btn-ghost btn-sm" type="button" onclick={() => insp.onPlay(entry.path)}>Play</button>
        <button id="insp-verify" class="btn btn-ghost btn-sm" type="button" onclick={() => insp.onVerify(entry.file_key)}>Verify</button>
        <button id="insp-repair" class="btn btn-ghost btn-sm" type="button" onclick={() => insp.onRepair(entry.path)}>Repair</button>
      </div>
    </div>

    <div class="side-section">
      <h3>Metadata</h3>
      <div class="field">
        <label for="insp-title">Title</label>
        <input id="insp-title" type="text" bind:value={titleVal} />
      </div>
      <div class="field">
        <label for="insp-creator">Creator</label>
        <input id="insp-creator" type="text" bind:value={creatorVal} />
      </div>
      <div class="field">
        <label for="insp-date">Date</label>
        <input id="insp-date" type="text" bind:value={dateVal} placeholder="YYYY-MM-DD" />
      </div>
      <button
        id="insp-save-meta"
        class="btn btn-secondary btn-sm"
        type="button"
        style="margin-top:6px"
        onclick={() => insp.onSaveMeta(entry.asset_id, {
          title: titleVal || null,
          creator: creatorVal || null,
          recordedAt: dateVal || null,
        })}
      >Save Metadata</button>
    </div>

    <div class="side-section">
      <h3>Tags</h3>
      <div id="insp-tags-wrap">
        {#if entry.tags && entry.tags.length > 0}
          {#each entry.tags as t (t.id)}
            <span class="tag-chip" class:ai={t.source === 'ai_suggested'}>
              {t.name}
              <button
                type="button"
                title="Remove tag"
                onclick={() => { if (t.id) insp.onRemoveTag(entry.asset_id, entry.file_key, t.id); }}
              >×</button>
            </span>
          {/each}
        {:else}
          <span class="muted">No tags</span>
        {/if}
      </div>

      <div id="insp-suggested-tags-wrap" style="margin-top:6px">
        {#if insp.suggestions.length > 0}
          <div class="muted" style="font-size:11px;margin-bottom:4px;">Suggested (from your tags):</div>
          {#each insp.suggestions as s (s.tag_name)}
            <span class="tag-chip ai" title={`${s.reason} (${Math.round(s.score * 100)}%)`}>
              <button
                type="button"
                title="Accept tag"
                onclick={() => insp.onAcceptSuggestion(entry.asset_id, entry.file_key, s.tag_name)}
              >+ {s.tag_name}</button>
              <button
                type="button"
                title="Dismiss suggestion"
                onclick={() => insp.onDismissSuggestion(entry.asset_id, entry.file_key, s.tag_name)}
              >×</button>
            </span>
          {/each}
        {/if}
      </div>

      <div class="inline-row" style="margin-top:6px">
        <input
          id="insp-add-tag"
          type="text"
          list="dl-tag-suggest"
          placeholder="creator:Name or tag…"
          style="flex:1;padding:4px 6px"
          bind:value={newTagVal}
        />
        <datalist id="dl-tag-suggest">
          {#each insp.allTagNames as name (name)}
            <option value={name}></option>
          {/each}
        </datalist>
        <button
          id="insp-btn-add-tag"
          class="btn btn-primary btn-sm"
          type="button"
          onclick={() => {
            const val = newTagVal.trim();
            if (!val) return;
            newTagVal = '';
            insp.onAddTag(entry.asset_id, entry.file_key, val);
          }}
        >Add</button>
      </div>
    </div>

    <div class="side-section">
      <h3>Technical &amp; Integrity</h3>
      <div>Type: <strong>{entry.media_type}</strong> · {entry.width ? `${entry.width}×${entry.height}` : '—'} · {entry.video_codec || '—'}</div>
      <div>Size: {formatBytes(entry.size_bytes)} · Dur: {formatDuration(entry.duration_secs)} · VR: {entry.vr_projection || 'No'}</div>
      <div>Integrity: <strong>{entry.integrity_status}</strong></div>
      <div class="mono muted" style="font-size:10px;word-break:break-all">BLAKE3: {entry.blake3_hash || 'not hashed'}</div>
    </div>

    <div class="side-section">
      <h3>Relationships &amp; OCR</h3>
      {#if detail.relationships.length > 0}
        {#each detail.relationships as r, i (i)}
          <div class="muted">{r.relationship_type}</div>
        {/each}
      {:else}
        <span class="muted">None</span>
      {/if}
      <div style="margin-top:6px">
        {#if detail.ocr_snippets.length > 0}
          {#each detail.ocr_snippets as o, i (i)}
            <span class="tag-chip">{o}</span>
          {/each}
        {:else}
          <span class="muted">No OCR text extracted</span>
        {/if}
      </div>
    </div>

    <div class="side-section">
      <h3>Interoperability</h3>
      <div class="inline-row" style="flex-wrap:wrap;gap:4px">
        <select id="insp-sync-policy" class="compact-sel" bind:value={syncPolicy}>
          <option value="merge">Policy: Merge</option>
          <option value="manual">Policy: Manual Conflict</option>
          <option value="prefer_db">Policy: Prefer DB</option>
          <option value="prefer_external">Policy: Prefer External</option>
        </select>
        <button id="insp-sync-os" class="btn btn-ghost btn-sm" type="button" onclick={() => insp.onSyncOs(entry.file_key, syncPolicy)}>Push OS Tags</button>
        <button id="insp-pull-os" class="btn btn-ghost btn-sm" type="button" onclick={() => insp.onPullOs(entry.file_key, syncPolicy)}>Pull OS Tags</button>
        <button id="insp-write-emb" class="btn btn-ghost btn-sm" type="button" onclick={() => insp.onWriteEmbedded(entry)}>Write Embedded</button>
        <button id="insp-exp-sidecar" class="btn btn-ghost btn-sm" type="button" onclick={() => insp.onExportSidecars(entry.file_key)}>Export Sidecars</button>
        <button id="insp-imp-sidecar" class="btn btn-ghost btn-sm" type="button" onclick={() => insp.onImportSidecar(entry.file_key, syncPolicy)}>Import Sidecar</button>
      </div>
    </div>
  {/if}
</div>
