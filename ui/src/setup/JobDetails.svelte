<script lang="ts">
  import { chromeState, showToast } from '../chrome/chrome.svelte';
  import { formatBytes, formatDuration } from '../format-media';

  const detail = $derived(chromeState.jobDetails);
  const job = $derived(detail?.job);
  const editable = ['queued', 'ready', 'needs_attention', 'interrupted', 'failed', 'canceled'];
</script>

<div id="side-panel-content" class="sidebar-panel-stack hidden">
  {#if detail && job}
    <div class="setup-card">
      <span class="setup-kicker">Selected Job</span>
      <div style="font-size:12.5px;font-weight:600;word-break:break-all;">{detail.name}</div>
      <div class="muted tabular-nums" style:font-size="11px">
        {formatBytes(job.input_bytes)} · {formatDuration(detail.duration)} · {detail.codec}{detail.bitrateMbps > 0 ? ` ${detail.bitrateMbps} Mbps` : ''}
      </div>
      {#if detail.outputBytes > 0}
        <div class="tabular-nums" style="font-size:11.5px;font-weight:600;" style:color={job.status === 'completed' ? 'var(--ok)' : 'var(--warn)'}>
          {job.staged_path && job.status !== 'completed' ? 'Staged output' : 'Output'}: {formatBytes(detail.outputBytes)} · {detail.ratio}
        </div>
      {/if}
      <div class="inline-row" style:gap="6px">
        <button type="button" id="jd-preview" class="accent-pill-btn" style:flex="1" onclick={detail.preview}>Preview 15s</button>
        {#if job.status === 'encoding'}
          <button type="button" id="jd-live" class="btn btn-sm btn-secondary" style:flex="1" onclick={detail.watchLive}>Live View</button>
        {:else}
          <button type="button" id="jd-fwd" class="btn btn-sm btn-secondary" style:flex="1" onclick={detail.forward}>Forward →</button>
        {/if}
      </div>
    </div>

    {#if detail.recoverable}
      <div class="setup-card" style="border-color:rgba(245,158,11,0.45);background:rgba(245,158,11,0.07);">
        <span class="setup-kicker">{job.error_stage === 'confirm_replace' ? 'Ready to Compare & Finalize' : 'Staged Output Preserved'}</span>
        <div style="font-size:11.5px;line-height:1.4;margin-bottom:6px;">{job.error_message || 'Encoded output is saved and waiting for your decision.'}</div>
        {#if job.staged_path}
          <div class="mono muted" style="font-size:10px;word-break:break-all;margin-bottom:6px;">{job.staged_path}{job.staged_bytes ? ` (${formatBytes(job.staged_bytes)})` : ''}</div>
        {/if}
        <div class="inline-row" style="gap:6px;flex-wrap:wrap;">
          <button type="button" id="jd-resolve-staged" class="btn btn-sm btn-primary" style:flex="1" onclick={detail.resolve}>Resolve / Save…</button>
          <button type="button" id="jd-reveal-staged" class="btn btn-sm btn-secondary" onclick={detail.reveal}>Show File</button>
        </div>
      </div>
    {/if}

    <div class="setup-card">
      <div class="setup-card-head">
        <span class="setup-kicker">Planned Output Path</span>
        {#if editable.includes(job.status)}
          <button type="button" id="jd-dest" class="btn-link" onclick={() => detail?.chooseOutput().catch((error) => showToast(String(error), 'warn'))}>Change</button>
        {/if}
      </div>
      <div class="mono muted" style="font-size:11px;word-break:break-all;">{job.destination_path}</div>
    </div>

    {#if job.plan}
      <div class="setup-card">
        <span class="setup-kicker">Explicit Stream Plan ({job.plan.tracks.length} tracks)</span>
        <div class="sidebar-panel-stack" style:gap="5px">
          {#each job.plan.tracks as track (track.stream_index)}
            <div style="font-size:11px;padding:6px 8px;border-radius:7px;background:var(--surface);border:1px solid var(--border);">
              <span class="mono">#{track.stream_index}</span> <strong>{track.codec_type}</strong> ({track.codec_name}) → {track.action}
            </div>
          {/each}
        </div>
      </div>
    {/if}

    <div class="setup-card">
      <span class="setup-kicker">FFmpeg Command</span>
      <pre class="mono muted" style="font-size:10px;white-space:pre-wrap;word-break:break-all;margin:0;">{job.plan?.printable_command || 'Will be planned before encode'}</pre>
    </div>

    {#if job.error_message || job.diagnostics}
      <div class="setup-card">
        <span class="setup-kicker">Error &amp; FFmpeg Log</span>
        {#if job.error_message}<div style="font-size:11.5px;color:var(--err);word-break:break-word;margin-bottom:6px;">{job.error_message}</div>{/if}
        {#if job.diagnostics}
          {#key job.id}
            <details>
              <summary class="btn-link" style="font-size:11px;cursor:pointer;">Show full FFmpeg output</summary>
              <pre class="mono muted" style="font-size:10px;white-space:pre-wrap;word-break:break-all;margin:6px 0 0;max-height:220px;overflow:auto;">{job.diagnostics.split('\n').slice(-80).join('\n')}</pre>
            </details>
          {/key}
        {/if}
      </div>
    {/if}
  {:else}
    <div class="setup-card" style="text-align:center;padding:24px;"><span class="muted" style:font-size="12px">Select a file to inspect its stream plan, output path, and FFmpeg command.</span></div>
  {/if}
</div>
