<script lang="ts">
  import { onDestroy } from 'svelte';
  import { repairView, type RepairDiagnosis, type RepairResult } from './repair-view.svelte';
  import { formatBytesBinary as bytes, formatDurationOrDash as duration } from './format-media';

  let copyState = $state<'idle' | 'copied' | 'error'>('idle');
  let copyTimer: ReturnType<typeof setTimeout> | null = null;
  let lastSnapshot: RepairResult | RepairDiagnosis | null = null;

  function resetCopy(): void {
    if (copyTimer) {
      clearTimeout(copyTimer);
      copyTimer = null;
    }
    copyState = 'idle';
  }

  $effect(() => {
    const snap = repairView.result ?? repairView.diagnosis;
    if (snap !== lastSnapshot) {
      lastSnapshot = snap;
      resetCopy();
    }
  });

  onDestroy(resetCopy);

  function buildResultSummary(result: RepairResult): string {
    const lines = [
      `Recovery Succeeded (${result.strategy_used})`,
      `Output: ${result.output_path} (${bytes(result.output_bytes)} · ${duration(result.duration_secs)})`,
      `Verified decoded: ${result.verified_decoded}`,
      `Partial recovery: ${result.partial_recovery}`,
    ];
    if (result.logs.length > 0) {
      lines.push('', 'Logs:', ...result.logs);
    }
    return lines.join('\n');
  }

  function buildDiagnosisSummary(diagnosis: RepairDiagnosis): string {
    const lines = [
      `Diagnosis: ${diagnosis.container_integrity}`,
      diagnosis.summary,
      `FFprobe readable: ${diagnosis.ffprobe_readable}`,
      `Missing moov: ${diagnosis.missing_moov_atom}`,
      `Truncated mdat: ${diagnosis.truncated_mdat}`,
      `Decoder errors: ${diagnosis.decoder_errors}`,
    ];
    if (diagnosis.atoms.length > 0) {
      lines.push(
        `Atoms: ${diagnosis.atoms.map((a) => `${a.box_type} (${bytes(a.size)}${a.truncated ? ', truncated' : ''})`).join(', ')}`,
      );
    }
    return lines.join('\n');
  }

  async function copySummary(text: string): Promise<void> {
    if (copyTimer) {
      clearTimeout(copyTimer);
      copyTimer = null;
    }
    try {
      if (!navigator.clipboard?.writeText) {
        throw new Error('Clipboard API unavailable');
      }
      await navigator.clipboard.writeText(text);
      copyState = 'copied';
      copyTimer = setTimeout(() => {
        copyState = 'idle';
        copyTimer = null;
      }, 2000);
    } catch {
      copyState = 'error';
    }
  }
</script>

{#if repairView.result}
  {@const result = repairView.result}
  <div class="rep-head">
    <div class="rep-title-row">
      <h3 class="rep-title">Recovery Succeeded ({result.strategy_used})</h3>
      {#if result.partial_recovery}
        <span class="rep-pill rep-pill-warn">Partial recovery</span>
      {:else if result.verified_decoded}
        <span class="rep-pill rep-pill-ok">Verified decoded</span>
      {/if}
    </div>
    <button
      type="button"
      class="btn btn-secondary btn-sm"
      onclick={() => void copySummary(buildResultSummary(result))}
    >
      {copyState === 'copied' ? 'Copied summary' : 'Copy summary'}
    </button>
  </div>
  {#if copyState === 'error'}
    <div role="alert" class="rep-copy-err">Could not copy diagnostic summary to clipboard.</div>
  {/if}
  <div class="rep-meta-line">
    Output: <span class="mono rep-path">{result.output_path}</span>
    <span class="tabular-nums muted">({bytes(result.output_bytes)} · {duration(result.duration_secs)})</span>
  </div>
  <div class="rep-stats-row">
    <span class="rep-stat">Verified decoded: <strong>{result.verified_decoded}</strong></span>
    <span class="rep-stat">Partial recovery: <strong>{result.partial_recovery}</strong></span>
  </div>
  <pre class="mono rep-logs">{result.logs.join('\n')}</pre>
{:else if repairView.diagnosis}
  {@const diagnosis = repairView.diagnosis}
  <div class="rep-head">
    <div class="rep-title-row">
      <h3 class="rep-title">Diagnosis: {diagnosis.container_integrity}</h3>
      {#if diagnosis.missing_moov_atom || diagnosis.truncated_mdat || !diagnosis.ffprobe_readable}
        <span class="rep-pill rep-pill-err">Container issue</span>
      {:else if diagnosis.decoder_errors > 0}
        <span class="rep-pill rep-pill-warn tabular-nums">{diagnosis.decoder_errors} decoder {diagnosis.decoder_errors === 1 ? 'error' : 'errors'}</span>
      {/if}
    </div>
    <button
      type="button"
      class="btn btn-secondary btn-sm"
      onclick={() => void copySummary(buildDiagnosisSummary(diagnosis))}
    >
      {copyState === 'copied' ? 'Copied summary' : 'Copy summary'}
    </button>
  </div>
  {#if copyState === 'error'}
    <div role="alert" class="rep-copy-err">Could not copy diagnostic summary to clipboard.</div>
  {/if}
  <p class="rep-summary">{diagnosis.summary}</p>
  <div class="rep-stats-row">
    <span class="rep-stat" class:rep-stat-err={!diagnosis.ffprobe_readable}>FFprobe readable: <strong>{diagnosis.ffprobe_readable}</strong></span>
    <span class="rep-stat" class:rep-stat-err={diagnosis.missing_moov_atom}>Missing moov: <strong>{diagnosis.missing_moov_atom}</strong></span>
    <span class="rep-stat" class:rep-stat-err={diagnosis.truncated_mdat}>Truncated mdat: <strong>{diagnosis.truncated_mdat}</strong></span>
    <span class="rep-stat tabular-nums" class:rep-stat-warn={diagnosis.decoder_errors > 0}>Decoder errors: <strong>{diagnosis.decoder_errors}</strong></span>
  </div>
  <div class="rep-atoms">
    {#each diagnosis.atoms as atom, index (`${atom.box_type}-${index}`)}
      <span class="atom-pill tabular-nums" class:bad={atom.truncated}>{atom.box_type} ({bytes(atom.size)})</span>
    {/each}
  </div>
{:else}
  <p class="muted">Choose a damaged video (or right-click a file in Catalog Library → Send to Repair) to inspect MP4 atoms (<code>ftyp</code>/<code>moov</code>/<code>mdat</code>), FFprobe readability, and recovery options.</p>
{/if}

<style>
  .rep-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-wrap: wrap;
    margin-bottom: 8px;
  }

  .rep-title-row {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    min-width: 0;
  }

  .rep-title {
    margin: 0;
    font-size: 14px;
    font-weight: 600;
  }

  .rep-pill {
    display: inline-flex;
    align-items: center;
    height: 20px;
    padding: 0 8px;
    border-radius: 999px;
    font-size: 11px;
    font-weight: 600;
    border: 1px solid transparent;
  }

  .rep-pill-ok {
    background: var(--ok-bg);
    color: var(--ok);
  }

  .rep-pill-warn {
    background: var(--warn-bg);
    color: var(--warn);
  }

  .rep-pill-err {
    background: var(--err-bg);
    color: var(--err);
  }

  .rep-copy-err {
    color: var(--err);
    font-size: 11.5px;
    margin-bottom: 6px;
  }

  .rep-summary {
    margin: 0 0 8px;
    line-height: var(--ui-prose-leading, 1.65);
  }

  .rep-meta-line {
    margin-bottom: 6px;
    overflow-wrap: anywhere;
  }

  .rep-path {
    word-break: break-all;
  }

  .rep-stats-row {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 14px;
    font-size: 12.5px;
  }

  .rep-stat-err {
    color: var(--err);
  }

  .rep-stat-warn {
    color: var(--warn);
  }

  .rep-atoms {
    margin-top: 8px;
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }

  .rep-logs {
    white-space: pre-wrap;
    margin: 10px 0 0;
    padding: 10px 12px;
    border-radius: 8px;
    background: var(--surface-2);
    max-height: 260px;
    overflow-y: auto;
    font-size: 11.5px;
    line-height: 1.5;
  }
</style>
