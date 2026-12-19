<script lang="ts">
  import { chromeState } from '../chrome/chrome.svelte';
  import { formatBytes } from '../format-media';
  import { formatSavingsRange } from './explore-types';

  const ready = $derived(chromeState.forwardReady);
  const estLabel = $derived(
    ready && (ready.compressEstHighBytes ?? 0) > 0
      ? formatSavingsRange(ready.compressEstLowBytes ?? 0, ready.compressEstHighBytes ?? 0, formatBytes)
      : ''
  );
  const unprobedSuffix = $derived(
    ready && (ready.compressUnprobedCount ?? 0) > 0
      ? ` · ${ready.compressUnprobedCount} unprobed excluded`
      : ''
  );
</script>

<div id="forward-sticky-bar" class="forward-sticky-bar" class:hidden={!ready}>
  {#if ready}
    <div class="tabular-nums forward-summary">
      <strong>Ready to forward:</strong>
      {#if ready.compress > 0}
        <span class="forward-compress">{ready.compress} to Compress ({formatBytes(ready.compressBytes)})</span>
        {#if estLabel}
          <span
            class="forward-estimate"
            title={`Conservative estimate from probed codec & file size (${estLabel} saved${unprobedSuffix}). Actual savings depend on scene complexity and chosen recipe.`}
          >
            Est. save {estLabel}{unprobedSuffix}
          </span>
        {/if}
      {/if}
      {#if ready.repair > 0}<span class="forward-repair">{ready.repair} to Repair</span>{/if}
    </div>
    <div class="inline-row">
      {#if ready.repair > 0}<button type="button" id="stk-fwd-repair" class="btn btn-sm btn-danger-outline" onclick={ready.forwardRepair}>Forward {ready.repair} → Repair Tab</button>{/if}
      {#if ready.compress > 0}<button type="button" id="stk-fwd-transcode" class="btn btn-sm btn-primary" onclick={ready.forwardCompress}>Forward {ready.compress} → Transcode Tab</button>{/if}
    </div>
  {/if}
</div>

<style>
  .forward-summary {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 6px 10px;
    font-size: 12px;
  }

  .forward-compress {
    color: var(--ok);
    font-weight: 550;
  }

  .forward-estimate {
    font-size: 11px;
    color: var(--muted);
    padding: 1px 6px;
    border-radius: 999px;
    background: var(--surface-2);
    border: 1px solid var(--border);
  }

  .forward-repair {
    color: var(--danger, var(--err));
    font-weight: 550;
  }
</style>
