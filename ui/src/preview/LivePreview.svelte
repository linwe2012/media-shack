<script lang="ts">
  import { onMount } from 'svelte';
  import type { JobProgressEvent } from '../app-domain';
  import { formatBytes, formatDuration } from '../format-media';
  import ComparisonPane from './ComparisonPane.svelte';
  import DirectVideoCompare from './DirectVideoCompare.svelte';
  import { runLivePreviewCommand } from './live-session';
  import type {
    ComparisonPane as Pane,
    FrameComparison,
    JobComparisonAvailability,
    LiveComparison,
    LivePreviewInfo,
  } from './preview-types';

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
  let showOriginal = $state(true);
  let showDelta = $state(true);
  let zoom = $state(false);
  let gain = $state(4);
  let solo = $state<Pane | null>(null);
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
  let decoderLease = false;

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
      else if (loadingStatic && !staticPair) items.push('Decoding Original, Encoded & Delta frames…');
      else items.push(`Finished Output · ${formatDuration(position)}${totalDuration > 0 ? ` / ${formatDuration(totalDuration)}` : ''}`);
      if (showDelta && maePct != null) {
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
    if (showDelta && maePct != null) {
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

  function setOriginal(value: boolean) {
    showOriginal = value;
    if (!value && solo === 'orig') solo = null;
  }

  function setDelta(value: boolean) {
    showDelta = value;
    if (!value && solo === 'delta') solo = null;
    ++version;
    if (mode === 'finished') void loadFinishedFrame();
    else if (snapshotOnly) void seek(pinned);
    else void poll();
  }

  async function loadFinishedFrame(tsOverride?: number) {
    const avail = availability;
    if (!avail?.encoded_path || !avail.original_available || destroyed) return;
    const ts = Math.max(0, Math.min(maxTime, tsOverride ?? staticTs));
    staticTs = ts;
    loadingStatic = true;
    const request = ++version;
    try {
      const next = await window.__TAURI__.core.invoke<FrameComparison>('get_sample_comparison_pair', {
        sourcePath: avail.source_path,
        encodedPath: avail.encoded_path,
        origTs: ts,
        encTs: ts,
        fullResolution: zoom,
        includeDelta: showDelta,
        deltaGain: gain,
      });
      if (!destroyed && request === version) {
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

  async function switchToFinishedIfAvailable() {
    try {
      const avail = await window.__TAURI__.core.invoke<JobComparisonAvailability>('get_job_comparison_availability', { jobId });
      if (destroyed) return;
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
    }
  }

  async function startLegacyDecoder(avail: JobComparisonAvailability) {
    directAvailability = null;
    if (avail.is_encoding || (jobStatus === 'encoding' && avail.original_available)) {
      mode = 'live';
      try {
        await window.__TAURI__.core.invoke('acquire_persistent_comparison_decoder');
        decoderLease = true;
        const initial = await window.__TAURI__.core.invoke<LiveComparison>('get_persistent_live_comparison_bundle', {
          jobId,
          timestampSecs: null,
          deltaGain: showDelta ? gain : null,
        });
        if (destroyed) return;
        persistentDecoder = true;
        bundle = initial;
        ready = true;
        pollInterval = setInterval(() => void poll(), 550);
        return;
      } catch {
        // No frame timer fallback: a missing native decoder must not spawn FFmpeg per tick.
        if (decoderLease) {
          decoderLease = false;
          void window.__TAURI__.core.invoke('release_persistent_comparison_decoder').catch(() => {});
        }
      }
      try {
        const snapshot = await window.__TAURI__.core.invoke<LiveComparison>('get_live_comparison_snapshot', {
          jobId,
          timestampSecs: null,
          deltaGain: showDelta ? gain : null,
        });
        if (destroyed) return;
        snapshotOnly = true;
        bundle = snapshot;
        ready = true;
        error = snapshot.info?.limitation || 'Still frame inspection; live playback requires a native decoder.';
      } catch (reason) {
        if (!destroyed) error = String(reason);
      }
    } else if (avail.can_compare && avail.encoded_path) {
      mode = 'finished';
      try {
        await window.__TAURI__.core.invoke('acquire_persistent_comparison_decoder');
        decoderLease = true;
      } catch {
        // The one-shot stopped-frame path remains available without libmpv.
      }
      const dur = avail.duration_secs || duration || 0;
      staticTs = dur > 4 ? Math.min(2, dur * 0.25) : 0;
      void loadFinishedFrame(staticTs);
    } else {
      mode = 'unavailable';
      error = avail.reason || 'Original or encoded video is unavailable.';
    }
  }

  async function poll() {
    if (mode !== 'live' || !ready || polling || seekPending || destroyed || snapshotOnly) return;
    polling = true;
    const request = version;
    try {
      if (persistentDecoder) {
        const next = await window.__TAURI__.core.invoke<LiveComparison>('get_persistent_live_comparison_bundle', {
          jobId,
          timestampSecs: null,
          deltaGain: showDelta ? gain : null,
        });
        if (!destroyed && request === version && next) {
          if (!next.info?.active) { await switchToFinishedIfAvailable(); return; }
          bundle = next;
          error = '';
        }
        return;
      }
      const next = await window.__TAURI__.core.invoke<LiveComparison>('get_live_comparison_bundle', {
        includeDelta: showDelta,
        deltaGain: gain,
      });
      if (!destroyed && request === version && next) {
        if (!next.info || !next.info.active) {
          await switchToFinishedIfAvailable();
          return;
        }
        bundle = next;
        error = '';
      }
    } catch {
      // The next polling interval can recover from a frame read that failed.
    } finally {
      polling = false;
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
    bundle = null;
    error = '';
    seekPending = true;
    const request = ++version;
    try {
      if (snapshotOnly) {
        const next = await window.__TAURI__.core.invoke<LiveComparison>('get_live_comparison_snapshot', {
          jobId,
          timestampSecs: timestamp,
          deltaGain: showDelta ? gain : null,
        });
        if (!destroyed && request === version && next) {
          bundle = next;
          if (next.info && !next.info.active) await switchToFinishedIfAvailable();
        }
        return;
      }
      if (persistentDecoder) {
        const next = await window.__TAURI__.core.invoke<LiveComparison>('get_persistent_live_comparison_bundle', {
          jobId,
          timestampSecs: timestamp,
          deltaGain: showDelta ? gain : null,
        });
        if (!destroyed && request === version && next) bundle = next;
        return;
      }
      const next = await runLivePreviewCommand<LiveComparison>('seek_live_preview', {
        jobId,
        timestampSecs: timestamp,
        includeDelta: showDelta,
        deltaGain: gain,
      });
      if (!destroyed && request === version && next) bundle = next;
    } catch (reason) {
      if (!destroyed && request === version) error = String(reason);
    } finally {
      seekPending = false;
    }
  }

  onMount(() => {
    void window.__TAURI__.core
      .invoke<JobComparisonAvailability>('get_job_comparison_availability', { jobId })
      .then((avail) => {
        if (destroyed) return;
        availability = avail;
        if (avail.can_compare && avail.original_available) {
          directAvailability = avail;
          mode = 'direct';
          return;
        }
        if (avail.is_encoding || (jobStatus === 'encoding' && avail.original_available)) {
          mode = 'live';
          liveSessionStarted = true;
          void runLivePreviewCommand<LivePreviewInfo>('start_live_preview', { jobId }).then(
            (infoRes) => {
              if (destroyed) return;
              initialInfo = infoRes;
              ready = true;
              void poll();
              pollInterval = setInterval(poll, 550);
            },
            (reason) => {
              if (!destroyed) error = String(reason);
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
        if (!destroyed) {
          mode = 'unavailable';
          error = String(reason);
        }
      });

    return () => {
      destroyed = true;
      if (pollInterval !== undefined) clearInterval(pollInterval);
      if (liveSessionStarted) {
        liveSessionStarted = false;
        void runLivePreviewCommand('stop_live_preview').catch(() => {});
      }
      if (decoderLease) {
        decoderLease = false;
        void window.__TAURI__.core.invoke('release_persistent_comparison_decoder').catch(() => {});
      }
    };
  });
</script>

<div class="inline-row" style="justify-content:space-between;gap:8px;margin-bottom:8px;flex-wrap:wrap;">
  <div id="lp-meta" class="tabular-nums" style:font-size="12px">{metadata}</div>
  <div class="inline-row" style="gap:10px;flex-wrap:wrap;">
    {#if mode === 'finished'}
      <button type="button" class="btn btn-sm btn-secondary" onclick={() => { zoom = !zoom; void loadFinishedFrame(); }}>
        {zoom ? 'Fit' : '100%'}
      </button>
    {/if}
    <label class="inline-row" style="gap:4px;font-size:12px;cursor:pointer;">
      <input type="checkbox" id="lp-sbs-chk" checked={showOriginal} onchange={(e) => setOriginal(e.currentTarget.checked)} /> Ref | Test side-by-side
    </label>
    <label class="inline-row" style="gap:4px;font-size:12px;cursor:pointer;">
      <input type="checkbox" id="lp-delta-chk" checked={showDelta} onchange={(e) => setDelta(e.currentTarget.checked)} /> Show Delta
    </label>
    <select id="lp-delta-gain" class:hidden={!showDelta} style="width:74px;font-size:11px;" aria-label="Delta amplification" value={gain} onchange={(event) => {
      gain = Number(event.currentTarget.value);
      ++version;
      if (mode === 'finished') void loadFinishedFrame();
      else if (snapshotOnly) void seek(pinned);
      else void poll();
    }}>
      <option value={4}>4× diff</option><option value={8}>8× diff</option><option value={16}>16× diff</option>
    </select>
  </div>
</div>

{#if mode === 'unavailable'}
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

  <div id="lp-grid" class="compare-grid" class:cols-1={!showOriginal && !showDelta} class:cols-3={showOriginal && showDelta} class:has-solo={Boolean(solo)}>
    <ComparisonPane id="lp-pane-orig" title="Reference (Original)" {zoom} hidden={!showOriginal} solo={solo === 'orig'} toggleSolo={() => toggleSolo('orig')}>
      {#if origUrl}<img id="lp-img-orig" src={origUrl} alt="Reference frame" />{/if}
    </ComparisonPane>
    <ComparisonPane id="lp-pane-enc" title={mode === 'finished' ? 'Encoded Output' : 'Test (Encoded Live)'} {zoom} solo={solo === 'enc'} toggleSolo={() => toggleSolo('enc')}>
      {#if encUrl}<img id="lp-img-enc" src={encUrl} alt="Encoded frame" />{/if}
    </ComparisonPane>
    <ComparisonPane id="lp-pane-delta" title={`Delta (Amplified ${gain}× Diff)`} {zoom} hidden={!showDelta} solo={solo === 'delta'} toggleSolo={() => toggleSolo('delta')}>
      {#if deltaUrl}<img id="lp-img-delta" src={deltaUrl} alt="Delta difference frame" />{/if}
    </ComparisonPane>
  </div>
{/if}
