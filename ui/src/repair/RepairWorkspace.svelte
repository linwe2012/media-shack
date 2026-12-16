<script lang="ts">
  import ReviewPages from "../components/ReviewPages.svelte";
  import { repairWorkspaceState } from "./repair-workspace.svelte";

  const v = $derived(repairWorkspaceState.view);
</script>

{#if v}
  <div class="summary-hero-card">
    <div>
      <strong style="font-size:14px;">Non-Destructive Video Diagnosis &amp; Bitstream Recovery</strong>
      <div class="muted" style="font-size:12px;margin-top:3px;">
        Inspects MP4/MOV atoms, matches reference parameters, and writes a fresh recovered file without altering damaged originals.
      </div>
    </div>
    {#if v.busy}
      <span class="muted" role="status">{v.runLabel}</span>
      {#if v.stopAfterFile}
        <button type="button" id="btn-stop-repair" class="btn btn-sm btn-secondary" disabled={v.stopping} onclick={v.stopAfterFile}>
          {v.stopping ? "Stopping…" : "Stop after this clip"}
        </button>
      {/if}
    {/if}
    {#if v.repairedCount > 0}
      <button type="button" id="btn-repair-fwd-all" class="btn btn-sm btn-primary" onclick={() => v.onForwardAllRepaired()}>
        Forward {v.repairedCount} Repaired → Transcode
      </button>
    {/if}
  </div>

  {#key v.queueId}
  <ReviewPages label="repair files" items={v.items} size={60}>
    {#snippet children(items)}
      <div id="repair-cards-list" class="sidebar-panel-stack">
        {#each items as item (item.id)}
          <!-- svelte-ignore a11y_click_events_have_key_events -->
          <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
          <article
            class="repair-item-card"
            class:selected={item.selected}
            onclick={(e) => {
              if ((e.target as Element | null)?.closest("button")) return;
              v.onSelect(item.id);
            }}
          >
            <div class="inline-row" style="justify-content:space-between;gap:12px;flex-wrap:wrap;">
              <div class="min-w-0" style="flex:1;">
                <div class="inline-row" style="gap:7px;flex-wrap:wrap;">
                  <strong style="font-size:13px;">{item.fileName}</strong>
                  <span class={`badge ${item.badgeClass}`}>{item.statusText}</span>
                </div>
                <div class="muted" style="font-size:11.5px;margin-top:4px;">{item.diagSummary}</div>
                {#if item.outputPath}
                  <div style="font-size:11px;color:var(--ok);margin-top:4px;" class="mono truncate">
                    Output: {item.outputPath} ({item.outputBytesLabel})
                  </div>
                {/if}
                {#if item.error}
                  <div style="font-size:11px;color:var(--danger);margin-top:4px;">{item.error}</div>
                {/if}
              </div>
              <div class="inline-row" style="gap:6px;flex-shrink:0;">
                {#if item.isDone && item.outputPath}
                  <button type="button" class="btn btn-sm btn-secondary" onclick={(e) => { e.stopPropagation(); v.onShowOutput(item.id); }}>Show</button>
                  <button type="button" class="accent-pill-btn" onclick={(e) => { e.stopPropagation(); v.onForwardItem(item.id); }}>Forward Output →</button>
                {:else}
                  <button type="button" class="btn btn-sm btn-secondary" disabled={v.busy} title={v.busy ? "Wait for this tab’s current repair or diagnosis" : undefined} onclick={(e) => { e.stopPropagation(); v.onDiagnose(item.id); }}>Diagnose</button>
                  <button type="button" class="btn btn-sm btn-primary" disabled={v.busy} title={v.busy ? "Wait for this tab’s current repair or diagnosis" : undefined} onclick={(e) => { e.stopPropagation(); v.onRunRepair(item.id); }}>Run Repair</button>
                {/if}
                <button type="button" class="btn btn-ghost btn-sm" disabled={item.isBusy} title={item.isBusy ? "Wait for this file to finish" : "Remove from tab"} onclick={(e) => { e.stopPropagation(); v.onRemove(item.id); }}>×</button>
              </div>
            </div>
            {#if item.isBusy && item.progressStage !== null}
              <div class="progress-wrap" style="margin-top:8px;">
                <div class="inline-row" style="justify-content:space-between;font-size:11px;margin-bottom:3px;">
                  <span>{item.progressStage}</span>
                  <span class="mono muted">{item.progressPct}%</span>
                </div>
                <div class="progress-track"><div class="progress-fill" style:width={`${item.progressPct}%`}></div></div>
              </div>
            {/if}
          </article>
        {/each}
      </div>
    {/snippet}
  </ReviewPages>
  {/key}
{/if}
