<script lang="ts">
  import { createLatestFrameRequest } from './latest-frame';
  import { colorDifference, readDifference, type DifferenceFrame } from './compare-difference';
  import type { JobProgressEvent } from '../app-domain';
  import SegmentedControl from '../components/SegmentedControl.svelte';
  import { formatBytes, formatDuration } from '../format-media';
  import ComparisonPane from './ComparisonPane.svelte';
  import DirectVideoCompare from './DirectVideoCompare.svelte';
  import { runLivePreviewCommand } from './live-session';
  import { createDecoderLease } from './decoder-lease';
  import type {
    ComparisonPane as Pane,
    FrameComparison,
    JobComparisonAvailability,
    LiveComparison,
    LivePreviewInfo,
  } from './preview-types';

  type CompareLayout = 'split' | 'sbs' | 'wipe';
  type DeltaMode = 'off' | 'rgb' | 'heatmap';

  import { computeWipePercentFromPointer } from './compare-helpers';

  let { jobId, duration, progress, jobStatus }: {
    jobId: string;
    duration: number;
    progress: JobProgressEvent | null;
    jobStatus?: string;
  } = $props();

  let availability = $state<JobComparisonAvailability | null>(null);
  let mode = $state<'checking' | 'direct' | 'live' | 'finished' | 'unavailable'>('checking');
  let directAvailability = $state<JobComparisonAvailability | null>(null);
  let bundle = $state<LiveComparison | null>(null);
  let staticPair = $state<FrameComparison | null>(null);
  let initialInfo = $state<LivePreviewInfo | null>(null);
  let layout = $state<CompareLayout>('split');
  let deltaMode = $state<DeltaMode>('rgb');
  let zoom = $state(false);
  let gain = $state(4);
  let solo = $state<Pane | null>(null);
  let wipePct = $state(50);
  let wipeDragging = $state(false);
  let wipeStageEl = $state<HTMLDivElement | null>(null);
  let heatmapCanvas = $state<HTMLCanvasElement | null>(null);
  let originalImage = $state<HTMLImageElement>();
  let encodedImage = $state<HTMLImageElement>();
  let heatmapError = $state('');
  let heatmap: { orig: string; enc: string; zoom: boolean; frame: DifferenceFrame } | undefined;
  const stillReads = createLatestFrameRequest<FrameComparison>();
  const liveReads = createLatestFrameRequest<LiveComparison>();
  let displayed: { timestamp: number; zoom: boolean; gain: number | null } | undefined;
  let session = 0;
  let pinned = $state<number | null>(null);
  let staticTs = $state(0);
  let scrubbing = $state(false);
  let loadingStatic = $state(false);
  let error = $state('');
  let ready = false;
  let destroyed = false;
  let polling = false;
  let version = 0;
  let seekPending = false;
  let pollInterval: ReturnType<typeof setInterval> | undefined;
  let liveSessionStarted = false;
  let persistentDecoder = false;
  let snapshotOnly = false;
  let decoderLease: ReturnType<typeof createDecoderLease> | null = null;

  const showOriginal = $derived(layout !== 'wipe');
  const showDelta = $derived(layout === 'split' && deltaMode !== 'off');

  const info = $derived(bundle?.info ?? initialInfo);
  const totalDuration = $derived(progress?.duration_secs || availability?.duration_secs || duration || 0);
  const matched = $derived(bundle?.matched_ts_secs ?? info?.media_time_secs);
  const encoded = $derived(
    mode === 'finished'
      ? Math.max(totalDuration, 1)
      : Math.max(info?.encoded_secs ?? 0, info?.media_time_secs ?? 0, progress?.out_time_secs ?? 0)
  );
  const maxTime = $derived(totalDuration || Math.max(10, encoded));
  const position = $derived(
    mode === 'finished'
      ? staticTs
      : (scrubbing ? (pinned ?? encoded) : (bundle ? (matched ?? pinned ?? encoded) : (pinned ?? encoded)))
  );
  const live = $derived(mode === 'live' && pinned === null && !scrubbing);

  const origUrl = $derived(mode === 'finished' ? (staticPair?.orig_data_url ?? null) : (bundle?.orig_data_url ?? null));
  const encUrl = $derived(mode === 'finished' ? (staticPair?.enc_data_url ?? null) : (bundle?.enc_data_url ?? null));
  const deltaUrl = $derived(mode === 'finished' ? (staticPair?.delta_data_url ?? null) : (bundle?.delta_data_url ?? null));
  const maePct = $derived(mode === 'finished' ? staticPair?.mae_pct : bundle?.mae_pct);
  const psnrDb = $derived(mode === 'finished' ? staticPair?.psnr_db : bundle?.psnr_db);

  const metadata = $derived.by(() => {
    const items: string[] = [];
    if (mode === 'checking') {
      return 'Checking original & encoded media…';
    }
    if (mode === 'unavailable') {
      return error || availability?.reason || 'Comparison unavailable.';
    }
    if (mode === 'finished') {
      if (error) items.push(error);
      else if (loadingStatic) items.push('Decoding Original, Encoded & Delta frames…');
      else items.push(`Finished Output · ${formatDuration(position)}${totalDuration > 0 ? ` / ${formatDuration(totalDuration)}` : ''}`);
      if (deltaMode !== 'off' && maePct != null) {
        items.push(`MAE ${maePct.toFixed(2)}% · PSNR ${psnrDb?.toFixed(1) ?? '—'} dB`);
      }
      return items.join(' · ');
    }

    const limitation = error || info?.limitation;
    if (limitation) items.push(limitation);
    else if (info && !info.waiting_first_frame) {
      items.push(`${live ? 'Live' : 'Scrubbed'} ${formatDuration(position)} · Frame #${info.frame_seq} · ${info.mode}`);
    } else items.push('Waiting for first decodable frame…');

    if (progress?.bytes_written) items.push(`Output ${formatBytes(progress.bytes_written)}`);
    if (progress?.est_final_ratio && progress.est_final_ratio > 0) {
      items.push(`Est. Size ${(100 / progress.est_final_ratio).toFixed(0)}% of orig`);
    }
    if (progress?.speed) items.push(`${progress.speed.toFixed(2)}x${progress.fps ? ` (${progress.fps.toFixed(1)} fps)` : ''}`);
    if (deltaMode !== 'off' && maePct != null) {
      items.push(`MAE ${maePct.toFixed(2)}% · PSNR ${psnrDb?.toFixed(1) ?? '—'} dB`);
    }

    return items.join(' · ');
  });

  function percent(seconds: number) {
    return Math.min(100, Math.max(0, (seconds / Math.max(0.1, maxTime)) * 100));
  }

  function toggleSolo(pane: Pane) {
    solo = solo === pane ? null : pane;
  }

  function setLayout(next: CompareLayout) {
    layout = next;
    solo = null;
    if (next === 'split' && deltaMode === 'off') {
      setDeltaMode('rgb');
    }
  }

  function setDeltaMode(next: DeltaMode) {
    deltaMode = next;
    if (next === 'off' && solo === 'delta') solo = null;
    if (next !== 'off' && layout !== 'split') layout = 'split';
    refreshVisualization();
  }

  function refreshVisualization() {
    if (mode === 'finished') {
      // A gain only changes local heatmap colors, not MAE/PSNR. Server RGB
      // images, in contrast, are gain-specific. Never use them for another gain.
      if (staticPair && displayed && !loadingStatic && !error && displayed.zoom === zoom
        && displayed.timestamp === staticTs && (deltaMode === 'off'
          || (deltaMode === 'heatmap' && displayed.gain !== null)
          || (deltaMode === 'rgb' && displayed.gain === gain && staticPair.delta_data_url))) return;
      void loadFinishedFrame();
    } else if (mode === 'live' && ready) {
      if (deltaMode === 'heatmap' && !seekPending && bundle?.mae_pct != null) return;
      if (snapshotOnly || pinned !== null || seekPending) void seek(pinned);
      else {
        ++version;
        void poll();
      }
    }
  }

  function updateWipeFromPointer(clientX: number) {
    const next = computeWipePercentFromPointer(wipeStageEl, clientX);
    if (next !== null) wipePct = next;
  }

  $effect(() => {
    const target = heatmapCanvas, ref = originalImage, out = encodedImage;
    const orig = origUrl, enc = encUrl, full = zoom, amplification = gain;
    heatmapError = '';
    if (deltaMode !== 'heatmap' || !showDelta || (solo && solo !== 'delta')
      || !target || !ref || !out || !orig || !enc) {
      heatmap = undefined;
      return;
    }
    let cancelled = false;
    const paint = async () => {
      const cached = heatmap && heatmap.orig === orig && heatmap.enc === enc && heatmap.zoom === full
        ? heatmap.frame : undefined;
      if (!cached) {
        // Decode the actual pane elements, not two more data-URL copies.
        await Promise.all([ref.decode(), out.decode()]);
        if (cancelled) return;
      }
      const w = Math.min(out.naturalWidth || ref.naturalWidth || 640, full ? 1920 : 640);
      const h = Math.max(1, Math.round((out.naturalHeight || ref.naturalHeight || 360) * w /
        Math.max(1, out.naturalWidth || ref.naturalWidth || 640)));
      if (target.width !== w || target.height !== h) {
        target.width = w;
        target.height = h;
      }
      const ctx = target.getContext('2d', { willReadFrequently: true });
      if (!ctx) throw new Error('Canvas is unavailable.');
      const frame = cached ?? readDifference(ctx, ref, out, w, h);
      heatmap = { orig, enc, zoom: full, frame };
      ctx.putImageData(colorDifference(frame, true, amplification), 0, 0);
    };
    void paint().catch((reason) => {
      if (cancelled) return;
      heatmap = undefined;
      target.getContext('2d')?.clearRect(0, 0, target.width, target.height);
      heatmapError = 'Heatmap unavailable: ' + String(reason);
    });
    return () => { cancelled = true; };
  });

  async function loadFinishedFrame(tsOverride?: number) {
    const avail = availability;
    if (!avail?.encoded_path || !avail.original_available || destroyed) return;
    const ts = Math.max(0, Math.min(maxTime, tsOverride ?? staticTs));
    staticTs = ts;
    loadingStatic = true;
    const request = ++version;
    try {
      const args = {
        sourcePath: avail.source_path, encodedPath: avail.encoded_path, origTs: ts, encTs: ts,
        fullResolution: zoom, includeDelta: deltaMode !== 'off', deltaGain: gain,
      };
      const next = await stillReads.request(JSON.stringify(args),
        () => window.__TAURI__.core.invoke<FrameComparison>('get_sample_comparison_pair', args));
      if (!destroyed && request === version && next) {
        displayed = { timestamp: ts, zoom: args.fullResolution, gain: args.includeDelta ? args.deltaGain : null };
        staticPair = next;
        error = '';
      }
    } catch (reason) {
      if (!destroyed && request === version) {
        error = String(reason);
      }
    } finally {
      if (request === version) loadingStatic = false;
    }
  }

  let switchingToFinished = false;
  let consecutivePollErrors = 0;

  async function switchToFinishedIfAvailable() {
    if (switchingToFinished || destroyed) return;
    switchingToFinished = true;
    const owner = session, request = version;
    try {
      const avail = await window.__TAURI__.core.invoke<JobComparisonAvailability>('get_job_comparison_availability', { jobId });
      if (destroyed || session !== owner || request !== version) return;
      availability = avail;
      if (!avail.is_encoding && avail.can_compare && avail.encoded_path) {
        if (pollInterval !== undefined) {
          clearInterval(pollInterval);
          pollInterval = undefined;
        }
        if (liveSessionStarted) {
          liveSessionStarted = false;
          void runLivePreviewCommand('stop_live_preview').catch(() => {});
        }
        mode = 'finished';
        const dur = avail.duration_secs || duration || 0;
        const initialTs = position > 0 ? Math.min(position, Math.max(0, dur - 0.5)) : (dur > 4 ? Math.min(2, dur * 0.25) : 0);
        staticTs = initialTs;
        void loadFinishedFrame(initialTs);
      }
    } catch {
      // Ignore transient check failure
    } finally {
      if (session === owner) switchingToFinished = false;
    }
  }

  async function startLegacyDecoder(avail: JobComparisonAvailability) {
    if (destroyed || !avail) return;
    directAvailability = null;
    decoderLease?.close();
    const lease = createDecoderLease((command) => window.__TAURI__.core.invoke(command));
    decoderLease = lease;
    const current = () => !destroyed && decoderLease === lease;
    if (avail.is_encoding || (jobStatus === 'encoding' && avail.original_available)) {
      mode = 'live';
      try {
        if (!await lease.acquire() || !current()) return;
        const initial = await window.__TAURI__.core.invoke<LiveComparison>('get_persistent_live_comparison_bundle', {
          jobId,
          timestampSecs: null,
          deltaGain: deltaMode !== 'off' ? gain : null,
        });
        if (!current()) return;
        persistentDecoder = true;
        bundle = initial;
        ready = true;
        if (pollInterval !== undefined) clearInterval(pollInterval);
        pollInterval = setInterval(() => void poll(), 550);
        return;
      } catch {
        // No frame timer fallback: a missing native decoder must not spawn FFmpeg per tick.
        lease.close();
        if (!current()) return;
      }
      try {
        const snapshot = await window.__TAURI__.core.invoke<LiveComparison>('get_live_comparison_snapshot', {
          jobId,
          timestampSecs: null,
          deltaGain: deltaMode !== 'off' ? gain : null,
        });
        if (!current()) return;
        snapshotOnly = true;
        bundle = snapshot;
        ready = true;
        error = snapshot.info?.limitation || 'Still frame inspection; live playback requires a native decoder.';
      } catch (reason) {
        if (current()) error = String(reason);
      }
    } else if (avail.can_compare && avail.encoded_path) {
      mode = 'finished';
      try {
        if (!await lease.acquire() || !current()) return;
      } catch {
        // The one-shot stopped-frame path remains available without libmpv.
      }
      if (!current()) return;
      const dur = avail.duration_secs || duration || 0;
      staticTs = dur > 4 ? Math.min(2, dur * 0.25) : 0;
      void loadFinishedFrame(staticTs);
    } else {
      mode = 'unavailable';
      error = avail.reason || 'Original or encoded video is unavailable.';
    }
  }

  async function poll() {
    if (mode !== 'live' || !ready || polling || seekPending || destroyed || snapshotOnly
      || scrubbing || (persistentDecoder && pinned !== null)) return;
    polling = true;
    const owner = session;
    const request = version;
    try {
      if (persistentDecoder) {
        const next = await window.__TAURI__.core.invoke<LiveComparison>('get_persistent_live_comparison_bundle', {
          jobId,
          timestampSecs: null,
          deltaGain: deltaMode !== 'off' ? gain : null,
        });
        if (!destroyed && request === version && next) {
          if (!next.info?.active) { await switchToFinishedIfAvailable(); return; }
          consecutivePollErrors = 0;
          bundle = next;
          error = '';
        }
        return;
      }
      const next = await window.__TAURI__.core.invoke<LiveComparison>('get_live_comparison_bundle', {
        includeDelta: deltaMode !== 'off',
        deltaGain: gain,
      });
      if (!destroyed && request === version && next) {
        if (!next.info || !next.info.active) {
          await switchToFinishedIfAvailable();
          return;
        }
        consecutivePollErrors = 0;
        bundle = next;
        error = '';
      }
    } catch (reason) {
      if (destroyed || request !== version) return;
      consecutivePollErrors += 1;
      if (!destroyed && consecutivePollErrors >= 2) {
        error = `Live preview interrupted: ${String(reason)}`;
      }
    } finally {
      if (session === owner) polling = false;
    }
  }

  async function seek(timestamp: number | null) {
    if (mode === 'finished') {
      scrubbing = false;
      await loadFinishedFrame(timestamp ?? staticTs);
      return;
    }
    if (!ready) return;
    pinned = timestamp;
    scrubbing = false;
    error = '';
    seekPending = true;
    const request = ++version;
    const command = snapshotOnly ? 'get_live_comparison_snapshot'
      : persistentDecoder ? 'get_persistent_live_comparison_bundle' : 'seek_live_preview';
    const args = {
      jobId, timestampSecs: timestamp,
      ...(command === 'seek_live_preview'
        ? { includeDelta: deltaMode !== 'off', deltaGain: gain }
        : { deltaGain: deltaMode !== 'off' ? gain : null }),
    };
    try {
      const next = await liveReads.request(JSON.stringify([command, args]), () =>
        command === 'seek_live_preview' ? runLivePreviewCommand<LiveComparison>(command, args)
          : window.__TAURI__.core.invoke<LiveComparison>(command, args));
      if (!destroyed && request === version && next) {
        bundle = next;
        if (next.info && !next.info.active) await switchToFinishedIfAvailable();
      }
    } catch (reason) {
      if (!destroyed && request === version) error = String(reason);
    } finally {
      if (request === version) seekPending = false;
    }
  }

  $effect(() => {
    const activeJobId = jobId;
    session += 1;
    mode = 'checking';
    initialInfo = null;
    staticPair = null;
    displayed = undefined;
    pinned = null;
    scrubbing = false;
    loadingStatic = false;
    polling = false;
    seekPending = false;
    let cancelled = false;
    destroyed = false;
    ready = false;
    persistentDecoder = false;
    snapshotOnly = false;
    consecutivePollErrors = 0;
    switchingToFinished = false;
    directAvailability = null;
    availability = null;
    bundle = null;
    error = '';
    version += 1;

    void window.__TAURI__.core
      .invoke<JobComparisonAvailability>('get_job_comparison_availability', { jobId: activeJobId })
      .then((avail) => {
        if (cancelled || destroyed) return;
        availability = avail;
        if (avail.can_compare && avail.original_available) {
          directAvailability = avail;
          mode = 'direct';
          return;
        }
        if (avail.is_encoding || (jobStatus === 'encoding' && avail.original_available)) {
          mode = 'live';
          liveSessionStarted = true;
          void runLivePreviewCommand<LivePreviewInfo>('start_live_preview', { jobId: activeJobId }).then(
            (infoRes) => {
              // The effect cleanup already queued a stop after this start.
              // A late callback must not stop the replacement session.
              if (cancelled || destroyed) return;
              initialInfo = infoRes;
              ready = true;
              void poll();
              if (pollInterval !== undefined) clearInterval(pollInterval);
              pollInterval = setInterval(poll, 550);
            },
            (reason) => {
              if (!cancelled && !destroyed) error = String(reason);
            },
          );
        } else if (avail.can_compare && avail.encoded_path) {
          mode = 'finished';
          const dur = avail.duration_secs || duration || 0;
          staticTs = dur > 4 ? Math.min(2, dur * 0.25) : 0;
          void loadFinishedFrame(staticTs);
        } else {
          mode = 'unavailable';
          error = avail.reason || 'Original or encoded video is unavailable.';
        }
      })
      .catch((reason) => {
        if (!cancelled && !destroyed) {
          mode = 'unavailable';
          error = String(reason);
        }
      });

    return () => {
      cancelled = true;
      destroyed = true;
      stillReads.reset();
      liveReads.reset();
      if (pollInterval !== undefined) {
        clearInterval(pollInterval);
        pollInterval = undefined;
      }
      if (liveSessionStarted) {
        liveSessionStarted = false;
        void runLivePreviewCommand('stop_live_preview').catch(() => {});
      }
      decoderLease?.close();
      decoderLease = null;
    };
  });
</script>

{#if mode === 'unavailable'}
  <div class="inline-row" style="justify-content:space-between;gap:8px;margin-bottom:8px;flex-wrap:wrap;">
    <div id="lp-meta" class="tabular-nums" style:font-size="12px">{metadata}</div>
  </div>
  <div class="setup-card" style="text-align:center;padding:28px;">
    <div style="font-size:13px;font-weight:600;margin-bottom:6px;">Live Delta Unavailable</div>
    <div class="muted" style="font-size:12px;">{error || availability?.reason || 'Original video is not available on disk.'}</div>
  </div>
{:else if mode === 'direct' && directAvailability}
  <DirectVideoCompare
    {jobId}
    duration={directAvailability.duration_secs || duration}
    live={directAvailability.is_encoding}
    onFallback={(reason) => {
      error = reason;
      void startLegacyDecoder(directAvailability!);
    }}
  />
{:else}
  <div class="inline-row" style="justify-content:space-between;gap:8px;margin-bottom:8px;flex-wrap:wrap;">
    <div id="lp-meta" class="tabular-nums" style:font-size="12px">{metadata}</div>
    <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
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
        <select id="lp-delta-gain" style="width:74px;font-size:11px;" aria-label="Delta amplification" value={gain} onchange={(event) => {
          gain = Number(event.currentTarget.value);
          refreshVisualization();
        }}>
          <option value={4}>4× diff</option><option value={8}>8× diff</option><option value={16}>16× diff</option>
        </select>
      {/if}
      {#if mode === 'finished'}
        <button type="button" class="btn btn-sm btn-secondary" onclick={() => { zoom = !zoom; void loadFinishedFrame(); }}>
          {zoom ? 'Fit' : '100%'}
        </button>
      {/if}
    </div>
  </div>

  <div id="lp-player-bar" class="lp-player-bar">
    {#if mode === 'live'}
      <button type="button" id="lp-follow-btn" class="btn btn-sm lp-follow-btn" class:is-live={live} title="Follow latest encoded frame" onclick={() => seek(null)}>
        {live ? '● Live' : '↺ Resume Live'}
      </button>
    {:else}
      <span class="badge badge-ok" style="flex-shrink:0;">Finished</span>
    {/if}
    <span id="lp-time-cur" class="mono tabular-nums lp-time-lbl">{formatDuration(position)}</span>
    <div class="lp-track-wrap" title={mode === 'finished' ? 'Drag to compare any timestamp' : 'Drag to inspect any already-encoded timestamp'}>
      <div class="lp-track-bg"></div>
      <div id="lp-track-encoded" class="lp-track-encoded" style:width={`${percent(encoded)}%`}></div>
      <div id="lp-track-playhead" class="lp-track-playhead" style:width={`${percent(position)}%`}></div>
      <input
        id="lp-scrub" class="lp-scrub-input" type="range" min="0" max={maxTime} step="0.2"
        value={Math.min(maxTime, Math.max(0, position))}
        disabled={Boolean(mode === 'checking' || info?.limitation)}
        aria-label="Seek video comparison timestamp"
        oninput={(e) => {
          scrubbing = true;
          const nextVal = mode === 'finished'
            ? Math.min(e.currentTarget.valueAsNumber, maxTime)
            : Math.min(e.currentTarget.valueAsNumber, encoded);
          if (mode === 'finished') staticTs = nextVal;
          else pinned = nextVal;
          e.currentTarget.valueAsNumber = nextVal;
        }}
        onchange={(e) => {
          const nextVal = mode === 'finished'
            ? Math.min(e.currentTarget.valueAsNumber, maxTime)
            : Math.min(e.currentTarget.valueAsNumber, encoded);
          void seek(nextVal);
        }}
      />
    </div>
    <span id="lp-time-end" class="mono tabular-nums lp-time-lbl muted">
      {#if mode === 'finished'}
        {formatDuration(totalDuration)}
      {:else}
        {formatDuration(encoded)} encoded{totalDuration > 0 ? ` / ${formatDuration(totalDuration)} (${percent(encoded).toFixed(0)}%)` : ''}
      {/if}
    </span>
  </div>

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
        {#if origUrl}
          <img
            src={origUrl}
            alt="Reference frame"
            draggable="false"
            style="width:100%;max-height:420px;object-fit:contain;display:block;pointer-events:none;"
          />
        {/if}
        {#if encUrl}
          <img
            src={encUrl}
            alt="Encoded frame"
            draggable="false"
            style={`position:absolute;inset:0;width:100%;height:100%;object-fit:contain;display:block;pointer-events:none;clip-path:inset(0 0 0 ${wipePct}%);`}
          />
        {/if}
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
    <div id="lp-grid" class="compare-grid" class:cols-1={!showOriginal && !showDelta} class:cols-3={showOriginal && showDelta} class:has-solo={Boolean(solo)}>
      <ComparisonPane id="lp-pane-orig" title="Reference (Original)" {zoom} hidden={!showOriginal} solo={solo === 'orig'} toggleSolo={() => toggleSolo('orig')}>
        {#if origUrl}<img id="lp-img-orig" bind:this={originalImage} src={origUrl} alt="Reference frame" />{/if}
      </ComparisonPane>
      <ComparisonPane id="lp-pane-enc" title={mode === 'finished' ? 'Encoded Output' : 'Test (Encoded Live)'} {zoom} solo={solo === 'enc'} toggleSolo={() => toggleSolo('enc')}>
        {#if encUrl}<img id="lp-img-enc" bind:this={encodedImage} src={encUrl} alt="Encoded frame" />{/if}
      </ComparisonPane>
      <ComparisonPane id="lp-pane-delta" title={`${deltaMode === 'heatmap' ? 'Heatmap' : 'Delta'} (Amplified ${gain}× Diff)`} {zoom} hidden={!showDelta} solo={solo === 'delta'} toggleSolo={() => toggleSolo('delta')}>
        {#if deltaMode === 'heatmap'}
          {#if heatmapError}<span class="muted" role="status">{heatmapError}</span>{/if}
          <canvas bind:this={heatmapCanvas} aria-label="Perceptual heatmap pixel difference" style={zoom ? 'width:auto;max-height:none;' : ''}></canvas>
        {:else if deltaUrl}
          <img id="lp-img-delta" src={deltaUrl} alt="Delta difference frame" />
        {/if}
      </ComparisonPane>
    </div>
  {/if}
{/if}
