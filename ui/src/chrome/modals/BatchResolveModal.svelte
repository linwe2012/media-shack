<script lang="ts">
  import type { BatchResolveModalState } from "../chrome.svelte";

  let { state: model }: { state: BatchResolveModalState } = $props();

  let chosenDir = $state<string | null>(null);
  let tmpl = $state("");
  let rgxFind = $state("");
  let rgxRep = $state("");
  let keepBackup = $state(true);
  let initialized = false;

  $effect(() => {
    if (!initialized) {
      initialized = true;
      tmpl = model.initialTemplate;
      rgxFind = model.initialRegexFind;
      rgxRep = model.initialRegexReplace;
    }
  });

  async function pickDir() {
    const dir = await model.onPickDir();
    if (dir) chosenDir = dir;
  }

  function runBatch(action: string) {
    if (model.running) return;
    void model.onRunBatch({
      action,
      targetDir: chosenDir,
      pathTemplate: tmpl.trim() || null,
      regexFind: rgxFind.trim() || null,
      regexReplace: rgxFind.trim() ? rgxRep : null,
      keepOriginalBackup: keepBackup,
    });
  }
</script>

<div>
  <div class="resolve-card">
    <div class="setup-kicker">Selected Items Summary ({model.jobCount} files)</div>
    <div class="tabular-nums" style="font-size:12.5px;font-weight:600;margin-top:4px;">
      {model.summarySizesLabel}
    </div>
    <div class="muted" style="font-size:11.5px;margin-top:4px;">
      {model.withStagedCount} of {model.jobCount} have verified staged files preserved in <code>.ffq-staging/</code>.
    </div>
    {#if model.issueSummary}
      <div style="font-size:11.5px;color:var(--warn);margin-top:6px;">
        {#if model.singleIssue}
          <strong>Shared issue:</strong> {model.issueSummary}
        {:else}
          {model.issueSummary}
        {/if}
      </div>
    {/if}
  </div>

  <div class="resolve-card">
    <div class="setup-kicker">Destination Override (Optional)</div>
    <div class="inline-row" style="gap:8px;margin-top:6px;">
      <button type="button" class="btn btn-sm btn-secondary" disabled={model.running} onclick={pickDir}>Choose Target Folder…</button>
      <span class="mono muted truncate" style="font-size:11px;flex:1;">{chosenDir || "Use each job's planned path / template"}</span>
      {#if chosenDir}
        <button type="button" class="btn-link" style="font-size:11px;" disabled={model.running} onclick={() => { chosenDir = null; }}>Clear</button>
      {/if}
    </div>
    <div class="field-block" style="margin-top:8px;">
      <span class="field-label">Or custom path template (applied per file, e.g. <code>$sourceFolder/encoded/$sourceFileName</code>)</span>
      <input type="text" class="full-input mono" style="font-size:11px;" bind:value={tmpl} disabled={model.running} placeholder="Leave empty to use Base / Target Folder" />
    </div>
    <div class="out-regex-row" style="margin-top:6px;">
      <input type="text" class="full-input mono" style="font-size:11px;" bind:value={rgxFind} disabled={model.running} placeholder="Regex find on stem (optional)" />
      <input type="text" class="full-input mono" style="font-size:11px;" bind:value={rgxRep} disabled={model.running} placeholder="Replace with" />
    </div>
  </div>

  <div class="resolve-card">
    <div class="setup-kicker">Batch Action (No Re-encoding Required)</div>
    <label class="inline-row" style="gap:6px;font-size:12px;margin:6px 0 8px;cursor: default;">
      <input type="checkbox" bind:checked={keepBackup} disabled={model.running} />
      <span>Do not delete original files (keep originals / <code>.orig</code> backup copies)</span>
    </label>
    <div class="resolve-actions-grid">
      <button type="button" class="btn btn-sm btn-primary" disabled={model.running} onclick={() => runBatch("publish_no_replace")}>Save All to Folder / Template</button>
      <button type="button" class="btn btn-sm btn-secondary" disabled={model.running} onclick={() => runBatch("keep_both")}>Keep Both (Auto Name)</button>
      <button type="button" class="btn btn-sm btn-secondary" disabled={model.running} onclick={() => runBatch("fault_tolerant_replace")}>Fault-Tolerant Replace All</button>
      <button type="button" class="btn btn-sm btn-danger-outline" disabled={model.running} onclick={() => runBatch("discard_staged")}>Discard Staged &amp; Reset</button>
    </div>
    {#if model.progress}
      <div style="margin-top:10px;padding-top:8px;border-top:1px solid var(--border);">
        <div class="inline-row" style="justify-content:space-between;font-size:12px;">
          <strong>{model.progress.title}</strong>
          <span class="muted tabular-nums">{model.progress.pct}%</span>
        </div>
        <div style="height:6px;border-radius:999px;background:var(--surface-2);overflow:hidden;margin:6px 0;">
          <div style="height:100%;width:{model.progress.pct}%;background:var(--accent);transition:width .15s ease;"></div>
        </div>
        <div class="muted truncate" style="font-size:11px;">{model.progress.detail}</div>
      </div>
    {/if}
  </div>
</div>
