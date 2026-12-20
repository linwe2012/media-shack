<script lang="ts">
  import { onMount } from 'svelte';
  import { createLatestFrameRequest } from './latest-frame';
  import { formatBytes, formatDuration } from '../format-media';
  import ComparisonPane from './ComparisonPane.svelte';
  import type { ComparisonPane as Pane, FrameComparison, SamplePreviewState } from './preview-types';

  let { jobId, sourcePath, duration, initialSample }: {
    jobId: string;
    sourcePath: string;
    duration: number;
    initialSample: SamplePreviewState | null;
  } = $props();

  const { core: { invoke }, event } = window.__TAURI__;
  const maxStart = $derived(Math.max(0, duration - 1));
  let startInput = $state(0);
  let sample = $state<SamplePreviewState | null>(null);
  let seek = $state(0);
  let zoom = $state(false);
  let showDelta = $state(false);
  let gain = $state(4);
  let solo = $state<Pane | null>(null);
  let frames = $state<FrameComparison | null>(null);
  let frameMode = $state(false);
  let submitting = $state(false);
  let error = $state('');
  let original = $state<HTMLVideoElement>();
  let encoded = $state<HTMLVideoElement>();
  const reads = createLatestFrameRequest<FrameComparison>();
  let requestVersion = 0;
  let loading = $state(false);
  let sampleVersion = 0;

  const proto = navigator.userAgent.includes('Windows') ? 'http://preview.localhost' : 'preview://localhost';
  const ready = $derived(sample?.status === 'ready' ? sample : null);
  const deltaVisible = $derived(Boolean(showDelta && frames?.delta_data_url));

  function acceptSample(next: SamplePreviewState | null) {
    ++sampleVersion;
    ++requestVersion;
    reads.reset();
    loading = false;
    sample = next;
    seek = 0;
    frames = null;
    frameMode = false;
    error = '';
  }

  onMount(() => {
    startInput = duration > 15 ? Math.min(duration * 0.25, duration - 15) : 0;
    acceptSample(initialSample);
    let destroyed = false;
    const unlisten = event.listen<SamplePreviewState>('sample_preview_updated', ({ payload }) => {
      if (!destroyed && payload?.job_id === jobId) acceptSample(payload);
    });
    return () => {
      destroyed = true;
      reads.reset();
      ++requestVersion;
      ++sampleVersion;
      void unlisten.then((stop) => stop(), () => {});
    };
  });

  async function encodeSample() {
    submitting = true;
    error = '';
    const version = sampleVersion;
    try {
      const next = await invoke<SamplePreviewState>('request_sample_preview', {
        jobId,
        startSecs: Math.min(maxStart, Math.max(0, startInput ?? 0)),
      });
      if (next && version === sampleVersion) acceptSample(next);
    } catch (reason) {
      error = String(reason);
    } finally {
      submitting = false;
    }
  }

  async function loadFrames() {
    if (!ready?.encoded_sample_path) return;
    original?.pause();
    encoded?.pause();
    const version = ++requestVersion;
    const args = {
      sourcePath, encodedPath: ready.encoded_sample_path,
      origTs: ready.start_secs + seek, encTs: seek,
      fullResolution: zoom, includeDelta: showDelta, deltaGain: gain,
    };
    loading = true;
    try {
      const next = await reads.request(JSON.stringify(args),
        () => invoke<FrameComparison>('get_sample_comparison_pair', args));
      if (version !== requestVersion || !next) return;
      frames = next;
      frameMode = true;
      error = '';
      if (solo === 'delta' && !next.delta_data_url) solo = null;
    } catch (reason) {
      if (version === requestVersion) error = String(reason);
    } finally {
      if (version === requestVersion) loading = false;
    }
  }

  function togglePlay() {
    if (!original || !encoded) return;
    if (original.paused) {
      void original.play().catch(() => {});
      void encoded.play().catch(() => {});
    } else {
      original.pause();
      encoded.pause();
    }
  }

  function updateSeek(value: number) {
    seek = value;
    if (frameMode || showDelta || loading) {
      void loadFrames();
    } else {
      if (original?.readyState) original.currentTime = value;
      if (encoded?.readyState) encoded.currentTime = value;
    }
  }

  function toggleDelta(enabled: boolean) {
    showDelta = enabled;
    if (showDelta) void loadFrames();
    else {
      if (solo === 'delta') solo = null;
      // Hiding the delta does not invalidate the selected reference/output.
      // Let an exact or fallback read finish rather than leave an older pair.
      if (frameMode || zoom || original?.error || encoded?.error) return;
      ++requestVersion;
      reads.reset();
      loading = false;
      updateSeek(seek);
    }
  }

  function toggleZoom() {
    zoom = !zoom;
    // Fit must not switch back to video elements that cannot decode the clip.
    if (zoom || showDelta || original?.error || encoded?.error) void loadFrames();
    else {
      ++requestVersion;
      reads.reset();
      loading = false;
      frameMode = false;
      updateSeek(seek);
    }
  }

  function toggleSolo(pane: Pane) {
    solo = solo === pane ? null : pane;
  }
</script>

<div class="inline-row" style="gap:8px;margin-bottom:10px;flex-wrap:wrap;">
  <label for="smp-start">Start (s):</label>
  <input id="smp-start" type="number" min="0" max={maxStart} step="1" bind:value={startInput} style:width="75px" />
  <input id="smp-scrub" type="range" min="0" max={maxStart} step="0.5" bind:value={startInput} aria-label="Sample start time" style:flex="1" />
  <button id="smp-run" class="btn btn-primary btn-sm" type="button" disabled={submitting} onclick={encodeSample}>Encode 15s sample</button>
</div>

{#if error}<div class="banner-card warn" role="status">{error}</div>{/if}
{#if sample?.status === 'queued' || sample?.status === 'encoding'}
  <p role="status">{sample.waiting_reason || 'Encoding 15-second sample…'}</p>
{:else if sample?.status === 'failed'}
  <div class="banner-card warn" role="status">{sample.error || 'Sample failed'}</div>
{:else if ready}
  <p><strong role="status">{loading ? 'Decoding frames…' : 'Sample ready:'}</strong> {formatBytes(ready.measured_bytes)}{ready.elapsed_secs != null ? ` in ${ready.elapsed_secs.toFixed(1)}s` : ''}{ready.projected_bytes ? ` · Projected full file: ${formatBytes(ready.projected_bytes)} (~${formatDuration(ready.projected_secs)})` : ''}</p>
  {#key ready}
    <div class="inline-row" style="gap:8px;margin-bottom:8px;flex-wrap:wrap;">
      <button id="cmp-play" class="btn btn-sm" type="button" disabled={frameMode || loading} onclick={togglePlay}>Play / Pause</button>
      <input id="cmp-seek" type="range" min="0" max={ready.duration_secs} step="0.2" value={seek} aria-label="Compare at timestamp" oninput={(e) => updateSeek(e.currentTarget.valueAsNumber)} style="flex:1;min-width:120px;" />
      <button id="cmp-zoom" class="btn btn-sm" type="button" onclick={toggleZoom}>{zoom ? 'Fit' : '100%'}</button>
      <button id="cmp-frames" class="btn btn-sm" type="button" onclick={loadFrames}>Exact frames</button>
      <label class="inline-row" style="gap:4px;font-size:12px;cursor: default;">
        <input type="checkbox" id="cmp-delta-chk" checked={showDelta} onchange={(e) => toggleDelta(e.currentTarget.checked)} /> Show Delta
      </label>
      <select id="cmp-delta-gain" class:hidden={!showDelta} style="width:74px;font-size:11px;" aria-label="Delta amplification" value={gain} onchange={(event) => {
        gain = Number(event.currentTarget.value);
        void loadFrames();
      }}>
        <option value={4}>4× diff</option><option value={8}>8× diff</option><option value={16}>16× diff</option>
      </select>
      {#if deltaVisible}
        <span id="cmp-delta-stats" class="muted tabular-nums" style:font-size="11px">Diff MAE {frames?.mae_pct?.toFixed(2) ?? '—'}% · PSNR {frames?.psnr_db?.toFixed(1) ?? '—'} dB</span>
      {/if}
    </div>
    <div id="cmp-grid" aria-busy={loading} class="compare-grid" class:cols-3={deltaVisible} class:has-solo={Boolean(solo)}>
      <ComparisonPane id="pane-cmp-orig" title="Reference (Original)" {zoom} solo={solo === 'orig'} toggleSolo={() => toggleSolo('orig')}>
        <video id="vid-orig" class:hidden={frameMode} src={`${proto}/${encodeURIComponent(`${jobId}/original_sample.mp4`)}`} bind:this={original} controls muted playsinline onerror={loadFrames}></video>
        {#if frames?.orig_data_url && frameMode}<img id="img-orig" src={frames.orig_data_url} alt="Original comparison frame" />{/if}
      </ComparisonPane>
      <ComparisonPane id="pane-cmp-enc" title={`Test (Encoded · ${ready.recipe_snapshot.codec.toUpperCase()} CRF ${ready.recipe_snapshot.crf})`} {zoom} solo={solo === 'enc'} toggleSolo={() => toggleSolo('enc')}>
        <video id="vid-enc" class:hidden={frameMode} src={`${proto}/${encodeURIComponent(`${jobId}/encoded_sample.${ready.recipe_snapshot.container}`)}`} bind:this={encoded} controls muted playsinline onerror={loadFrames}></video>
        {#if frames?.enc_data_url && frameMode}<img id="img-enc" src={frames.enc_data_url} alt="Encoded comparison frame" />{/if}
      </ComparisonPane>
      <ComparisonPane id="pane-cmp-delta" title="Delta (Amplified Diff)" {zoom} hidden={!deltaVisible} solo={solo === 'delta'} toggleSolo={() => toggleSolo('delta')}>
        {#if frames?.delta_data_url}<img id="img-cmp-delta" src={frames.delta_data_url} alt="Amplified difference" />{/if}
      </ComparisonPane>
    </div>
  {/key}
{/if}
