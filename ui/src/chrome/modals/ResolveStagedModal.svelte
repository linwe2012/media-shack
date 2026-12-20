<script lang="ts">
  import type { CopyActionResult, CopyDisposition, ResolveStagedModalState } from "../chrome.svelte";

  let { state: model }: { state: ResolveStagedModalState } = $props();

  let keepBackup = $state(true);
  let busy = $state(false);
  let selected = $state<Record<string, CopyDisposition>>({});
  let outcomes = $state<CopyActionResult[] | null>(null);
  let applyError = $state("");
  let selectedCount = $derived(Object.values(selected).filter((action) => action !== "keep").length);

  async function applyCopies() {
    if (busy || !selectedCount || !model.copyReview || !model.onApplyCopies) return;
    busy = true;
    try {
      outcomes = await model.onApplyCopies(model.copyReview, Object.entries(selected)
        .filter(([, disposition]) => disposition !== "keep")
        .map(([path, disposition]) => ({ path, disposition })));
    } catch (err) {
      applyError = String(err);
    } finally {
      busy = false;
    }
  }

  async function run(action: string, pickSavePath = false) {
    if (busy) return;
    busy = true;
    try {
      await model.onAction(action, keepBackup, pickSavePath);
    } finally {
      busy = false;
    }
  }
</script>

<div>
  {#if !model.copyReview && !model.copyReviewError}
  <div class="banner-card warn" style="margin-bottom:10px;">
    <span style="font-size:12px;"><strong>{model.errorMessage}</strong></span>
  </div>
  <div class="resolve-card">
    <div class="setup-kicker">Preserved Files (Not Deleted)</div>
    <div style="font-size:11.5px;margin-top:4px;">
      <strong>Source:</strong> <span class="mono">{model.sourcePath}</span>
      {#if !model.sourceExists}
        <span class="badge badge-warn">missing</span>
      {/if}
    </div>
    <div style="font-size:11.5px;margin-top:4px;">
      <strong>Planned Destination:</strong> <span class="mono">{model.destinationPath}</span>
      {#if model.targetExists}
        <span class="badge badge-warn">exists</span>
      {/if}
    </div>
    {#if model.stagedPath}
      <div style="font-size:11.5px;margin-top:4px;">
        <strong>Staged Output:</strong> <span class="mono">{model.stagedPath}</span>
        {#if model.stagedExists}
          <span class="badge badge-ok">{model.stagedBytesLabel} ready</span>
        {:else}
          <span class="badge badge-warn">not on disk</span>
        {/if}
      </div>
    {/if}
    <div class="muted" style="font-size:11px;margin-top:6px;">Filesystem: {model.capTxt}</div>
  </div>

  <div class="resolve-card">
    <div class="setup-kicker">Inspect &amp; Open in Finder / Explorer</div>
    <div class="inline-row" style="gap:8px;flex-wrap:wrap;margin-top:6px;">
      {#if model.stagedExists || model.targetExists}
        <button type="button" class="btn btn-sm btn-secondary" disabled={busy} onclick={model.onCompare}>Compare Original vs Encoded</button>
      {/if}
      {#if model.stagedExists}
        <button type="button" class="btn btn-sm btn-secondary" disabled={busy} onclick={model.onOpenStaged}>Open Staged File in Finder</button>
      {/if}
      <button type="button" class="btn btn-sm btn-secondary" disabled={busy} onclick={model.onOpenDest}>Open Destination Folder</button>
      <button type="button" class="btn btn-sm btn-ghost" disabled={busy} onclick={model.onOpenSrc}>Open Source Folder</button>
    </div>
  </div>

  {/if}
  {#if model.copyReview || model.copyReviewError}
    <div class="resolve-card">
      <div class="setup-kicker">Review Matching Copies</div>
      <p>Replace keeps a backup. Delete moves the original to Trash.</p>
      {#if model.copyReviewError || applyError}
        <p role="alert">{model.copyReviewError || applyError}</p>
      {:else if outcomes}
        <ul aria-label="Results">
          {#each outcomes as row (row.path)}
            <li style="overflow-wrap:anywhere"><code>{row.path}</code>:
              {row.error ? row.error : row.backup_path ? `Replaced; backup: ${row.backup_path}` : "Moved to Trash"}
            </li>
          {/each}
        </ul>
      {:else if model.copyReview}
        <div style="max-height:32vh;overflow:auto">
          {#each model.copyReview.rows as row (row.path)}
            <label style="display:grid;grid-template-columns:minmax(0,1fr) auto;align-items:center;gap:8px;margin:6px 0">
              <span style="overflow-wrap:anywhere"><code>{row.path}</code>
                {#if row.replacement_path && !row.replace_blocked}<small style="display:block">New file: {row.replacement_path}</small>{/if}
                {#if row.replace_blocked}<small style="display:block">Replace: {row.replace_blocked}</small>{/if}
                {#if row.delete_blocked}<small style="display:block">Delete: {row.delete_blocked}</small>{/if}
              </span>
              <select data-native-select aria-label={`Disposition for ${row.path}`} value={selected[row.path] || "keep"} disabled={busy}
                onchange={(event) => { selected[row.path] = event.currentTarget.value as CopyDisposition; }}>
                <option value="keep">Keep</option>
                <option value="replace" disabled={Boolean(row.replace_blocked)}>Replace</option>
                <option value="delete" disabled={Boolean(row.delete_blocked)}>Delete</option>
              </select>
            </label>
          {/each}
        </div>
        <button type="button" class="btn btn-sm btn-primary" disabled={busy || !selectedCount} onclick={applyCopies}>
          {busy ? "Applying…" : "Apply choices"}
        </button>
      {/if}
      <div class="inline-row" style="gap:8px;flex-wrap:wrap">
        <button type="button" class="btn btn-sm btn-secondary" disabled={busy || !(model.stagedExists || model.targetExists)}
          onclick={model.onCompare}>Compare</button>
        {#if model.stagedExists}
          <button type="button" class="btn btn-sm btn-secondary" disabled={busy}
            onclick={() => run("publish_no_replace", true)}>Save encoded output separately…</button>
        {/if}
      </div>
    </div>
  {:else}
  <div class="resolve-card">
    <div class="setup-kicker">Choose Output Action (No Re-encoding Required)</div>
    {#if !model.videoReview}
      <label class="inline-row" style="gap:6px;font-size:12px;margin:6px 0 8px;cursor: default;">
        <input type="checkbox" bind:checked={keepBackup} disabled={busy} />
        <span>Keep original / <code>.orig</code> backup copy when replacing</span>
      </label>
    {/if}
    <div class="resolve-actions-grid">
      {#if model.videoReview}
        <button type="button" class="btn btn-sm btn-primary" disabled={busy || !model.stagedExists} onclick={() => run("keep_both")}>Keep Both (Save Separate Copy)</button>
      {:else}
        {#if model.stagedExists}
          <button type="button" class="btn btn-sm btn-primary" disabled={busy} onclick={() => run("publish_no_replace", true)}>Save / Move to New Path…</button>
          <button type="button" class="btn btn-sm btn-secondary" disabled={busy} onclick={() => run("keep_both")}>Keep Both (Auto Name)</button>
          <button type="button" class="btn btn-sm btn-secondary" disabled={busy} onclick={() => run("fault_tolerant_replace")}>Fault-Tolerant Replace Target</button>
        {/if}
        {#if model.isConfirmSideBySide}
          <button type="button" class="btn btn-sm btn-primary" disabled={busy} onclick={() => run("confirm_delete_original")}>Apply Replace / Original Setting</button>
          <button type="button" class="btn btn-sm btn-secondary" disabled={busy} onclick={() => run("keep_both")}>Keep Both Files</button>
        {/if}
        <button type="button" class="btn btn-sm btn-ghost" disabled={busy} onclick={() => run("mark_completed_manual")}>I Moved It Manually (Mark Done)</button>
      {/if}
      {#if model.stagedExists}
        <button type="button" class="btn btn-sm btn-danger-outline" disabled={busy} onclick={() => run("discard_staged")}>Discard Staged &amp; Re-encode</button>
      {/if}
    </div>
    {#if busy}
      <div class="banner-card" style="margin-top:8px;">
        <span style="font-size:12px;">Applying action &amp; verifying on destination volume…</span>
      </div>
    {/if}
  </div>
  {/if}
</div>
