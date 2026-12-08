<script lang="ts">
  import { onMount } from 'svelte';
  import ComparisonPane from './ComparisonPane.svelte';
  import { formatDuration } from '../format-media';

  let { jobId, duration, live, onFallback }: {
    jobId: string;
    duration: number;
    live: boolean;
    onFallback: (reason: string) => void;
  } = $props();

  const proto = navigator.userAgent.includes('Windows') ? 'http://preview.localhost' : 'preview://localhost';
  let original = $state<HTMLVideoElement>();
  let encoded = $state<HTMLVideoElement>();
  let canvas = $state<HTMLCanvasElement>();
  let playing = $state(false);
  let gain = $state(4);
  let timestamp = $state(0);
  let maxTime = $state(1);
  let error = $state('');
  let raf = 0;
  let lastPaint = 0;
  let failed = false;

  const sourceUrl = $derived(`${proto}/job/${encodeURIComponent(jobId)}`);
  const outputUrl = $derived(`${proto}/output/${encodeURIComponent(jobId)}`);

  function fallback(reason: string) {
    if (failed) return;
    failed = true;
    error = reason;
    onFallback(reason);
  }

  function syncTime() {
    if (!original || !encoded || !Number.isFinite(encoded.currentTime)) return;
    const t = encoded.currentTime;
    if (Math.abs(original.currentTime - t) > 0.12) original.currentTime = t;
    timestamp = t;
    const actualMax = live ? Math.max(duration, t + 0.25) : (encoded.duration || duration);
    maxTime = Math.max(1, actualMax);
  }

  function paint(now: number) {
    raf = requestAnimationFrame(paint);
    if (!canvas || !original || !encoded || original.readyState < 2 || encoded.readyState < 2 || now - lastPaint < 80) return;
    lastPaint = now;
    try {
      const sourceWidth = encoded.videoWidth;
      const sourceHeight = encoded.videoHeight;
      if (!sourceWidth || !sourceHeight) return;
      const w = Math.min(sourceWidth, 640);
      const h = Math.max(1, Math.round(sourceHeight * w / sourceWidth));
      if (canvas.width !== w || canvas.height !== h) {
        canvas.width = w;
        canvas.height = h;
      }
      const ctx = canvas.getContext('2d', { willReadFrequently: true });
      if (!ctx) return;
      ctx.drawImage(original, 0, 0, w, h);
      const a = ctx.getImageData(0, 0, w, h);
      ctx.drawImage(encoded, 0, 0, w, h);
      const b = ctx.getImageData(0, 0, w, h);
      for (let i = 0; i < b.data.length; i += 4) {
        b.data[i] = Math.min(255, Math.abs(a.data[i] - b.data[i]) * gain);
        b.data[i + 1] = Math.min(255, Math.abs(a.data[i + 1] - b.data[i + 1]) * gain);
        b.data[i + 2] = Math.min(255, Math.abs(a.data[i + 2] - b.data[i + 2]) * gain);
        b.data[i + 3] = 255;
      }
      ctx.putImageData(b, 0, 0);
    } catch (e) {
      fallback(`Native video comparison is unavailable: ${String(e)}`);
    }
  }

  function seek(t: number) {
    if (!original || !encoded) return;
    const next = Math.max(0, Math.min(maxTime, t));
    timestamp = next;
    original.currentTime = next;
    encoded.currentTime = next;
  }

  async function togglePlay() {
    if (!original || !encoded) return;
    if (playing) {
      original.pause(); encoded.pause(); playing = false;
    } else {
      try {
        original.currentTime = encoded.currentTime;
        await Promise.all([original.play(), encoded.play()]);
        playing = true;
      } catch (e) {
        fallback(`This format cannot be played by the native video decoder: ${String(e)}`);
      }
    }
  }

  onMount(() => {
    maxTime = Math.max(1, duration);
    raf = requestAnimationFrame(paint);
    return () => cancelAnimationFrame(raf);
  });
</script>

<div class="inline-row" style="justify-content:space-between;gap:8px;margin-bottom:8px;flex-wrap:wrap;">
  <span id="lp-meta" class="muted tabular-nums" style="font-size:12px">{live ? 'Live output · direct native decode' : 'Finished output · direct native decode'}</span>
  <div class="inline-row" style="gap:8px;">
    <button type="button" class="btn btn-sm btn-secondary" onclick={togglePlay}>{playing ? 'Pause' : 'Play'}</button>
    <label class="inline-row" style="gap:4px;font-size:12px;">Delta <select aria-label="Delta amplification" bind:value={gain}><option value={4}>4×</option><option value={8}>8×</option><option value={16}>16×</option></select></label>
  </div>
</div>
<div class="inline-row" style="gap:8px;margin-bottom:8px;">
  <span class="mono tabular-nums">{formatDuration(timestamp)}</span>
  <input aria-label="Seek video comparison timestamp" type="range" min="0" max={maxTime} step="0.1" value={timestamp} oninput={(e) => seek(e.currentTarget.valueAsNumber)} style="flex:1" />
  <span class="mono tabular-nums muted">{formatDuration(maxTime)}</span>
</div>
{#if error}<div class="banner-card warn" role="status">{error}</div>{/if}
<div id="lp-grid" class="compare-grid cols-3">
  <ComparisonPane id="lp-pane-orig" title="Reference (Original)" zoom={false} hidden={false} solo={false} toggleSolo={() => {}}>
    <video bind:this={original} src={sourceUrl} muted playsinline preload="auto" ontimeupdate={syncTime} onerror={() => fallback('The native decoder cannot open the original video format.')}></video>
  </ComparisonPane>
  <ComparisonPane id="lp-pane-enc" title={live ? 'Test (Encoded Live)' : 'Test (Encoded Output)'} zoom={false} hidden={false} solo={false} toggleSolo={() => {}}>
    <video bind:this={encoded} src={outputUrl} muted playsinline preload="auto" ontimeupdate={syncTime} onerror={() => fallback('The native decoder cannot open this output format.')}></video>
  </ComparisonPane>
  <ComparisonPane id="lp-pane-delta" title={`Delta (${gain}×)`} zoom={false} hidden={false} solo={false} toggleSolo={() => {}}>
    <canvas bind:this={canvas} aria-label="Live amplified pixel difference"></canvas>
  </ComparisonPane>
</div>
