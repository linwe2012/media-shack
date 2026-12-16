<script lang="ts">
  import { onMount } from 'svelte';
  import { createComparisonPainter, watchComparisonFrames } from './compare-paint';
  import { colorDifference, readDifference, type DifferenceFrame } from './compare-difference';
  import SegmentedControl from '../components/SegmentedControl.svelte';
  import { formatDuration } from '../format-media';
  import ComparisonPane from './ComparisonPane.svelte';
  import type { ComparisonPane as Pane } from './preview-types';

  type CompareLayout = 'split' | 'sbs' | 'wipe';
  type DeltaMode = 'off' | 'rgb' | 'heatmap';

  import { computeWipePercentFromPointer } from './compare-helpers';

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
  let loopPlayback = $state(true);
  let layout = $state<CompareLayout>('split');
  let deltaMode = $state<DeltaMode>('rgb');
  let zoom = $state(false);
  let solo = $state<Pane | null>(null);
  let wipePct = $state(50);
  let wipeDragging = $state(false);
  let wipeStageEl = $state<HTMLDivElement | null>(null);
  let gain = $state(4);
  let timestamp = $state(0);
  let maxTime = $state(1);
  let error = $state('');
  const painter = createComparisonPainter(paint);
  let failed = false;
  let still: DifferenceFrame | undefined;

  function releaseVideo(el: HTMLVideoElement) {
    // Wipe replaces both elements. Removing a node alone can keep a source
    // and its decoder alive until collection, even after closing the preview.
    return { destroy() {
      still = undefined;
      el.pause();
      el.removeAttribute('src');
      el.load();
    } };
  }

  const sourceUrl = $derived(`${proto}/job/${encodeURIComponent(jobId)}`);
  const outputUrl = $derived(`${proto}/output/${encodeURIComponent(jobId)}`);
  const showDelta = $derived(layout === 'split' && deltaMode !== 'off');
  const deltaVisible = $derived(showDelta && (!solo || solo === 'delta'));

  function fallback(reason: string) {
    if (failed) return;
    failed = true;
    error = reason;
    onFallback(reason);
  }

  function toggleSolo(pane: Pane) {
    solo = solo === pane ? null : pane;
  }

  function setLayout(next: CompareLayout) {
    const prevWasWipe = layout === 'wipe';
    const nextIsWipe = next === 'wipe';
    layout = next;
    solo = null;
    if (next === 'split' && deltaMode === 'off') {
      deltaMode = 'rgb';
    }
    if (prevWasWipe !== nextIsWipe) {
      playing = false;
    }
  }

  function setDeltaMode(next: DeltaMode) {
    deltaMode = next;
    if (next === 'off' && solo === 'delta') solo = null;
    if (next !== 'off' && layout !== 'split') {
      setLayout('split');
    }
  }

  function updateWipeFromPointer(clientX: number) {
    const next = computeWipePercentFromPointer(wipeStageEl, clientX);
    if (next !== null) wipePct = next;
  }

  function syncTime() {
    if (!original || !encoded || !Number.isFinite(encoded.currentTime)) return;
    const t = encoded.currentTime;
    if (Math.abs(original.currentTime - t) > 0.12) original.currentTime = t;
    timestamp = t;
    const actualMax = live ? Math.max(duration, t + 0.25) : (encoded.duration || duration);
    maxTime = Math.max(1, actualMax);
  }

  function handleVideoEnded() {
    if (!original || !encoded) return;
    if (loopPlayback) {
      original.currentTime = 0;
      encoded.currentTime = 0;
      timestamp = 0;
      void Promise.all([original.play(), encoded.play()]).catch(() => {
        playing = false;
      });
    } else {
      playing = false;
    }
  }

  function syncInitialTimestamp(el: HTMLVideoElement | undefined) {
    if (el && timestamp > 0 && Math.abs(el.currentTime - timestamp) > 0.2) {
      el.currentTime = timestamp;
    }
  }

  function paint() {
    if (!deltaVisible || !canvas || !original || !encoded || original.seeking || encoded.seeking
      || original.readyState < 2 || encoded.readyState < 2) return;
    try {
      const sourceWidth = encoded.videoWidth;
      const sourceHeight = encoded.videoHeight;
      if (!sourceWidth || !sourceHeight) return;
      const w = Math.min(sourceWidth, zoom ? 1920 : 640);
      const h = Math.max(1, Math.round(sourceHeight * w / sourceWidth));
      if (canvas.width !== w || canvas.height !== h) {
        canvas.width = w;
        canvas.height = h;
      }
      const ctx = canvas.getContext('2d', { willReadFrequently: true });
      if (!ctx) return;
      const frame = !playing && still && still.output.width === w && still.output.height === h
        ? still : readDifference(ctx, original, encoded, w, h);
      still = playing ? undefined : frame;
      ctx.putImageData(colorDifference(frame, deltaMode === 'heatmap', gain), 0, 0);
    } catch (e) {
      fallback(`Native video comparison is unavailable: ${String(e)}`);
    }
  }

  function seek(t: number) {
    if (!original || !encoded) return;
    const next = Math.max(0, Math.min(maxTime, t));
    if (!live && original.readyState >= 2 && encoded.readyState >= 2
      && original.currentTime === next && encoded.currentTime === next) return;
    still = undefined;
    timestamp = next;
    original.currentTime = next;
    encoded.currentTime = next;
  }

  async function togglePlay() {
    if (!original || !encoded) return;
    if (playing) {
      original.pause(); encoded.pause(); playing = false;
    } else {
      const left = original, right = encoded;
      still = undefined;
      try {
        if (left.currentTime !== right.currentTime) left.currentTime = right.currentTime;
        await Promise.all([left.play(), right.play()]);
        if (left.isConnected && right.isConnected) playing = true;
      } catch (e) {
        if (!left.isConnected || !right.isConnected) return;
        fallback(`This format cannot be played by the native video decoder: ${String(e)}`);
      }
    }
  }

  onMount(() => {
    maxTime = Math.max(1, duration);
  });

  $effect(() => {
    if (!original || !encoded) return;
    void sourceUrl;
    void outputUrl;
    const videos = [original, encoded];
    const changed = () => {
      still = undefined;
      if (deltaVisible) painter.invalidate();
    };
    still = undefined;
    const events = ['loadeddata', 'seeked', 'resize'];
    for (const v of videos) for (const name of events) v.addEventListener(name, changed);
    return () => {
      for (const v of videos) for (const name of events) v.removeEventListener(name, changed);
      still = undefined;
    };
  });

  $effect(() => {
    if (!deltaVisible || !canvas || !original || !encoded) return;
    void deltaMode;
    void gain;
    void zoom;
    painter.start(false);
    const stop = playing ? watchComparisonFrames([original, encoded], painter.invalidate) : null;
    return () => {
      stop?.();
      painter.stop();
    };
  });
</script>

<div class="inline-row" style="justify-content:space-between;gap:8px;margin-bottom:8px;flex-wrap:wrap;">
  <span id="lp-meta" class="muted tabular-nums" style="font-size:12px">{live ? 'Live output · direct native decode' : 'Finished output · direct native decode'}</span>
  <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
    <button type="button" class="btn btn-sm btn-secondary" onclick={togglePlay}>{playing ? 'Pause' : 'Play'}</button>
    <button
      type="button"
      class="btn btn-sm btn-secondary"
      aria-pressed={loopPlayback}
      onclick={() => { loopPlayback = !loopPlayback; }}
    >
      {loopPlayback ? 'Loop: On' : 'Loop: Off'}
    </button>
    <SegmentedControl
      size="sm"
      ariaLabel="Comparison layout"
      value={layout}
      options={[
        { value: 'split', label: '3-Up' },
        { value: 'sbs', label: 'Side-by-Side' },
        { value: 'wipe', label: 'Wipe' },
      ]}
      onchange={(next) => setLayout(next as CompareLayout)}
    />
    <SegmentedControl
      size="sm"
      ariaLabel="Delta visualization mode"
      value={deltaMode}
      options={[
        { value: 'off', label: 'Off' },
        { value: 'rgb', label: 'RGB Diff' },
        { value: 'heatmap', label: 'Heatmap' },
      ]}
      onchange={(next) => setDeltaMode(next as DeltaMode)}
    />
    {#if deltaMode !== 'off'}
      <label class="inline-row" style="gap:4px;font-size:12px;">
        <select aria-label="Delta amplification" bind:value={gain}>
          <option value={4}>4×</option><option value={8}>8×</option><option value={16}>16×</option>
        </select>
      </label>
    {/if}
    <button type="button" class="btn btn-sm btn-secondary" onclick={() => { zoom = !zoom; }}>
      {zoom ? 'Fit' : '100%'}
    </button>
  </div>
</div>
<div class="inline-row" style="gap:8px;margin-bottom:8px;">
  <span class="mono tabular-nums">{formatDuration(timestamp)}</span>
  <input aria-label="Seek video comparison timestamp" type="range" min="0" max={maxTime} step="0.1" value={timestamp} oninput={(e) => seek(e.currentTarget.valueAsNumber)} style="flex:1" />
  <span class="mono tabular-nums muted">{formatDuration(maxTime)}</span>
</div>
{#if error}<div class="banner-card warn" role="status">{error}</div>{/if}

{#if layout === 'wipe'}
  <div class="compare-pane" class:zoom-100={zoom} style="display:flex;flex-direction:column;gap:0;">
    <div class="compare-label">
      <span>Wipe Compare · Original (Left {wipePct}%) | Encoded (Right {100 - wipePct}%)</span>
      <span class="muted" style="font-size:11px;">Drag on image to wipe</span>
    </div>
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div
      bind:this={wipeStageEl}
      style="position:relative;width:100%;min-height:240px;max-height:420px;background:#000;overflow:hidden;cursor:ew-resize;touch-action:none;user-select:none;"
      onpointerdown={(e) => {
        if (!e.isPrimary || e.button !== 0) return;
        e.preventDefault();
        wipeDragging = true;
        e.currentTarget.setPointerCapture(e.pointerId);
        updateWipeFromPointer(e.clientX);
      }}
      onpointermove={(e) => {
        if (wipeDragging) updateWipeFromPointer(e.clientX);
      }}
      onpointerup={(e) => {
        wipeDragging = false;
        if (e.currentTarget.hasPointerCapture(e.pointerId)) {
          e.currentTarget.releasePointerCapture(e.pointerId);
        }
      }}
      onpointercancel={(e) => {
        wipeDragging = false;
        if (e.currentTarget.hasPointerCapture(e.pointerId)) {
          e.currentTarget.releasePointerCapture(e.pointerId);
        }
      }}
    >
      <video
        use:releaseVideo
        bind:this={original}
        src={sourceUrl}
        muted
        playsinline
        preload="auto"
        onloadedmetadata={() => syncInitialTimestamp(original)}
        ontimeupdate={syncTime}
        onerror={() => fallback('The native decoder cannot open the original video format.')}
        style="width:100%;max-height:420px;object-fit:contain;display:block;pointer-events:none;"
      ></video>
      <video
        use:releaseVideo
        bind:this={encoded}
        src={outputUrl}
        muted
        playsinline
        preload="auto"
        onloadedmetadata={() => syncInitialTimestamp(encoded)}
        ontimeupdate={syncTime}
        onended={handleVideoEnded}
        onerror={() => fallback('The native decoder cannot open this output format.')}
        style={`position:absolute;inset:0;width:100%;height:100%;object-fit:contain;display:block;pointer-events:none;clip-path:inset(0 0 0 ${wipePct}%);`}
      ></video>
      <div
        style={`position:absolute;top:0;bottom:0;left:${wipePct}%;width:2px;background:#fff;transform:translateX(-1px);pointer-events:none;box-shadow:0 0 8px rgba(0,0,0,0.7);`}
      >
        <div
          style="position:absolute;top:50%;left:50%;transform:translate(-50%,-50%);width:28px;height:28px;border-radius:50%;background:rgba(15,23,42,0.88);color:#fff;border:1.5px solid #fff;display:flex;align-items:center;justify-content:center;font-size:12px;font-weight:700;box-shadow:0 2px 6px rgba(0,0,0,0.45);"
        >↔</div>
      </div>
    </div>
  </div>
{:else}
  <div id="lp-grid" class="compare-grid" class:cols-3={showDelta} class:has-solo={Boolean(solo)}>
    <ComparisonPane id="lp-pane-orig" title="Reference (Original)" {zoom} hidden={false} solo={solo === 'orig'} toggleSolo={() => toggleSolo('orig')}>
      <video
        use:releaseVideo
        bind:this={original}
        src={sourceUrl}
        muted
        playsinline
        preload="auto"
        onloadedmetadata={() => syncInitialTimestamp(original)}
        ontimeupdate={syncTime}
        onerror={() => fallback('The native decoder cannot open the original video format.')}
        style={zoom ? 'width:auto;max-height:none;' : ''}
      ></video>
    </ComparisonPane>
    <ComparisonPane id="lp-pane-enc" title={live ? 'Test (Encoded Live)' : 'Test (Encoded Output)'} {zoom} hidden={false} solo={solo === 'enc'} toggleSolo={() => toggleSolo('enc')}>
      <video
        use:releaseVideo
        bind:this={encoded}
        src={outputUrl}
        muted
        playsinline
        preload="auto"
        onloadedmetadata={() => syncInitialTimestamp(encoded)}
        ontimeupdate={syncTime}
        onended={handleVideoEnded}
        onerror={() => fallback('The native decoder cannot open this output format.')}
        style={zoom ? 'width:auto;max-height:none;' : ''}
      ></video>
    </ComparisonPane>
    <ComparisonPane
      id="lp-pane-delta"
      title={`${deltaMode === 'heatmap' ? 'Heatmap' : 'Delta'} (${gain}×)`}
      {zoom}
      hidden={!showDelta}
      solo={solo === 'delta'}
      toggleSolo={() => toggleSolo('delta')}
    >
      <canvas
        bind:this={canvas}
        aria-label={deltaMode === 'heatmap' ? 'Live perceptual heatmap pixel difference' : 'Live amplified pixel difference'}
        style={zoom ? 'width:auto;max-height:none;' : ''}
      ></canvas>
    </ComparisonPane>
  </div>
{/if}
