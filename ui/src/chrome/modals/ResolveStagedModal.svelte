<script lang="ts">
  import type { ResolveStagedModalState } from "../chrome.svelte";

  let { state: model }: { state: ResolveStagedModalState } = $props();

  let keepBackup = $state(true);
  let busy = $state(false);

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

  <div class="resolve-card">
    <div class="setup-kicker">Choose Output Action (No Re-encoding Required)</div>
    {#if !model.videoReview}
      <label class="inline-row" style="gap:6px;font-size:12px;margin:6px 0 8px;cursor:pointer;">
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
</div>
