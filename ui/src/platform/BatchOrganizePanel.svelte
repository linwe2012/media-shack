<script lang="ts">
  import { platformUi } from './platform-ui.svelte';

  const org = $derived(platformUi.batchOrganize);
</script>

<div id="org-controls-panel" class="config-strip">
  {#if org.mode === 'rename'}
    <div class="compact-filter-row">
      <label>Template <input id="org-ren-tmpl" type="text" style="width:280px" bind:value={platformUi.batchOrganize.renameTemplate} oninput={() => org.onInvalidate()} /></label>
      <label>Prefix <input id="org-ren-pfx" type="text" style="width:70px" bind:value={platformUi.batchOrganize.renamePrefix} oninput={() => org.onInvalidate()} /></label>
      <label>Suffix <input id="org-ren-sfx" type="text" style="width:70px" bind:value={platformUi.batchOrganize.renameSuffix} oninput={() => org.onInvalidate()} /></label>
      <label>Remove <input id="org-ren-rem" type="text" style="width:70px" bind:value={platformUi.batchOrganize.renameRemove} oninput={() => org.onInvalidate()} /></label>
      <label>Find <input id="org-ren-find" type="text" style="width:85px" bind:value={platformUi.batchOrganize.renameFind} oninput={() => org.onInvalidate()} /></label>
      <label>Replace <input id="org-ren-rep" type="text" style="width:85px" bind:value={platformUi.batchOrganize.renameReplace} oninput={() => org.onInvalidate()} /></label>
      <label class="toggle-inline"><input type="checkbox" id="org-ren-regex" bind:checked={platformUi.batchOrganize.renameUseRegex} onchange={() => org.onInvalidate()} /><span>Regex</span></label>
      <label>Start# <input id="org-ren-start" type="number" style="width:52px" bind:value={platformUi.batchOrganize.renameStartIndex} oninput={() => org.onInvalidate()} /></label>
      <label>Pad <input id="org-ren-pad" type="number" style="width:46px" bind:value={platformUi.batchOrganize.renameIndexPad} oninput={() => org.onInvalidate()} /></label>
      <label>
        Case
        <select id="org-ren-case" bind:value={platformUi.batchOrganize.renameCaseMode} onchange={() => org.onInvalidate()}>
          <option value="preserve">Preserve</option>
          <option value="lower">lower</option>
          <option value="upper">UPPER</option>
          <option value="title">Title</option>
        </select>
      </label>
      <label class="toggle-inline"><input type="checkbox" id="org-ren-uni" bind:checked={platformUi.batchOrganize.renameNormalizeUnicode} onchange={() => org.onInvalidate()} /><span>Unicode norm</span></label>
    </div>
  {:else if org.mode === 'move'}
    <div class="compact-filter-row">
      <button id="btn-org-pick-dest" class="btn btn-secondary btn-sm" type="button" onclick={() => org.onPickDest()}>Dest Folder…</button>
      <input id="org-mv-dest" type="text" placeholder="Destination root directory…" style="width:240px" bind:value={platformUi.batchOrganize.moveDest} oninput={() => org.onInvalidate()} />
      <label>Folder Template <input id="org-mv-tmpl" type="text" style="width:260px" bind:value={platformUi.batchOrganize.moveFolderTemplate} oninput={() => org.onInvalidate()} /></label>
      <label>
        Op
        <select id="org-mv-copy" bind:value={platformUi.batchOrganize.moveOp} onchange={() => org.onInvalidate()}>
          <option value="move">Move (copy+verify across drives)</option>
          <option value="copy">Copy / Export</option>
        </select>
      </label>
      <label>
        Multi-tag
        <select id="org-mv-multi" bind:value={platformUi.batchOrganize.moveMultiValuePolicy} onchange={() => org.onInvalidate()}>
          <option value="first">First value (no silent dup)</option>
          <option value="join">Join with _</option>
        </select>
      </label>
    </div>
  {:else if org.mode === 'llm'}
    <div class="compact-filter-row">
      <input
        id="org-llm-instr"
        type="text"
        placeholder="e.g. Rename selected videos using detected titles and group by creator…"
        style="flex:1;min-width:340px"
        bind:value={platformUi.batchOrganize.llmInstruction}
      />
      <button id="btn-org-llm-ask" class="btn btn-primary btn-sm" type="button" onclick={() => org.onAskLlm()}>Generate Previewed Proposal</button>
    </div>
    <div id="org-llm-tags-box" class="muted" style="margin-top:6px">
      {#if org.llmSuggestedTagsCount > 0}
        Suggested tags for {org.llmSuggestedTagsCount} item(s).
        <button id="btn-llm-apply-tags" class="btn btn-secondary btn-sm" type="button" onclick={() => org.onApplyLlmTags()}>Apply Suggested Tags</button>
      {/if}
    </div>
  {:else if org.mode === 'history'}
    <div class="muted">Durable operation journal (supports safe Undo when original paths remain free).</div>
  {/if}
</div>

<div id="org-preview-wrap" class="org-preview-wrap">
  {#if org.mode === 'history'}
    <table class="table-simple">
      <thead><tr><th>Date</th><th>Summary</th><th>Items</th><th>State</th><th>Action</th></tr></thead>
      <tbody>
        {#each org.history as h (h.id)}
          <tr>
            <td>{new Date(h.created_at * 1000).toLocaleString()}</td>
            <td>{h.summary}</td>
            <td>{h.entries.length}</td>
            <td>{h.state}</td>
            <td>
              {#if h.state !== 'undone'}
                <button type="button" class="btn btn-ghost btn-sm" onclick={() => org.onUndoHistory(h.id)}>Undo</button>
              {:else}
                Undone
              {/if}
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  {:else if org.preview}
    <div style="margin-bottom:8px">
      {#if org.previewNote}<strong>{org.previewNote}</strong> · {/if}
      Valid: {org.preview.valid_count} · Collisions: {org.preview.collision_count} · Errors: {org.preview.error_count}
    </div>
    <table class="table-simple">
      <thead><tr><th>Op</th><th>Current Path</th><th>New Path</th><th>Cross-Vol</th><th>Status</th></tr></thead>
      <tbody>
        {#each org.preview.items as it, idx (idx)}
          <tr>
            <td>{it.op_kind}</td>
            <td class="mono">{it.old_path}</td>
            <td class="mono">{it.new_path}</td>
            <td>{it.cross_volume ? 'Yes (copy+verify)' : 'Same vol'}</td>
            <td>
              {#if it.validation_error}
                <span class="badge badge-err">{it.validation_error}</span>
              {:else}
                <span class="badge badge-ok">Ready</span>
              {/if}
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  {:else}
    <p class="muted">Select files in Catalog Library, configure a rename or folder template, and click Preview Changes.</p>
  {/if}
</div>
