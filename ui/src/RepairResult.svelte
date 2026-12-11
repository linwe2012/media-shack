<script lang="ts">
  import { repairView } from './repair-view.svelte';

  import { formatBytesBinary as bytes, formatDurationOrDash as duration } from './format-media';
</script>

{#if repairView.result}
  {@const result = repairView.result}
  <h3>Recovery Succeeded ({result.strategy_used})</h3>
  <div>Output: <span class="mono">{result.output_path}</span> ({bytes(result.output_bytes)} · {duration(result.duration_secs)})</div>
  <div>Verified decoded: <strong>{result.verified_decoded}</strong> · Partial recovery: <strong>{result.partial_recovery}</strong></div>
  <pre class="mono" style="white-space:pre-wrap;margin-top:8px">{result.logs.join('\n')}</pre>
{:else if repairView.diagnosis}
  {@const diagnosis = repairView.diagnosis}
  <h3>Diagnosis: {diagnosis.container_integrity}</h3>
  <p>{diagnosis.summary}</p>
  <div>FFprobe readable: <strong>{diagnosis.ffprobe_readable}</strong> · Missing moov: <strong>{diagnosis.missing_moov_atom}</strong> · Truncated mdat: <strong>{diagnosis.truncated_mdat}</strong> · Decoder errors: <strong>{diagnosis.decoder_errors}</strong></div>
  <div style="margin-top:8px">
    {#each diagnosis.atoms as atom, index (`${atom.box_type}-${index}`)}<span class="atom-pill" class:bad={atom.truncated}>{atom.box_type} ({bytes(atom.size)})</span>{/each}
  </div>
{:else}
  <p class="muted">Choose a damaged video (or right-click a file in Catalog Library → Send to Repair) to inspect MP4 atoms (<code>ftyp</code>/<code>moov</code>/<code>mdat</code>), FFprobe readability, and recovery options.</p>
{/if}
