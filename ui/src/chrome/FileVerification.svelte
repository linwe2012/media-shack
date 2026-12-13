<script lang="ts">
  import ProgressBar from '../components/ProgressBar.svelte';
  import { formatBytes } from '../format-media';
  import { removalPassPercent, type OutputRemovalProgress } from '../controllers/output-removal';

  let { p }: { p: OutputRemovalProgress } = $props();
  const pct = $derived(removalPassPercent(p));
</script>

<div class="sidebar-panel-stack" style="width:100%;min-width:0;gap:6px;" aria-busy="true">
  <strong role="status">{p.status}{p.items > 1 && p.item > 0 ? ' (' + p.item + '/' + p.items + ')' : ''}</strong>
  <ProgressBar pct={pct ?? 0} indeterminate={pct === null} ariaLabel={p.status} />
  {#if p.bytes_read > 0}
    <span class="muted" style="font-variant-numeric:tabular-nums;">
      {#if pct !== null && p.pass_total}
        {formatBytes(p.pass_read)} / {formatBytes(p.pass_total)} this pass ·
      {/if}
      {formatBytes(p.bytes_read)} in hash reads
    </span>
  {/if}
</div>
