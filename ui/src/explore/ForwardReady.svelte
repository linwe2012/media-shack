<script lang="ts">
  import { chromeState } from '../chrome/chrome.svelte';
  import { formatBytes } from '../format-media';

  const ready = $derived(chromeState.forwardReady);
</script>

<div id="forward-sticky-bar" class="forward-sticky-bar" class:hidden={!ready}>
  {#if ready}
    <div class="tabular-nums" style:font-size="12px">
      <strong>Ready to forward:</strong>
      {#if ready.compress > 0}<span style="color:var(--ok);margin-left:8px;">{ready.compress} to Compress ({formatBytes(ready.compressBytes)})</span>{/if}
      {#if ready.repair > 0}<span style="color:var(--danger);margin-left:8px;">{ready.repair} to Repair</span>{/if}
    </div>
    <div class="inline-row">
      {#if ready.repair > 0}<button type="button" id="stk-fwd-repair" class="btn btn-sm btn-danger-outline" onclick={ready.forwardRepair}>Forward {ready.repair} → Repair Tab</button>{/if}
      {#if ready.compress > 0}<button type="button" id="stk-fwd-transcode" class="btn btn-sm btn-primary" onclick={ready.forwardCompress}>Forward {ready.compress} → Transcode Tab</button>{/if}
    </div>
  {/if}
</div>
