<script lang="ts">
  import { onMount } from 'svelte';
  import type { JobProgressEvent } from '../app-domain';
  import { formatBytes, formatDuration } from '../format-media';
  import ComparisonPane from './ComparisonPane.svelte';
  import { runLivePreviewCommand } from './live-session';
  import type { ComparisonPane as Pane, LiveComparison, LivePreviewInfo } from './preview-types';

  let { jobId, duration, progress }: {
    jobId: string;
    duration: number;
    progress: JobProgressEvent | null;
  } = $props();

  let bundle = $state<LiveComparison | null>(null);
  let initialInfo = $state<LivePreviewInfo | null>(null);
  let showOriginal = $state(true);
  let showDelta = $state(false);
  let gain = $state(4);
  let solo = $state<Pane | null>(null);
  let pinned = $state<number | null>(null);
  let scrubbing = $state(false);
  let error = $state('');
  let ready = false;
  let destroyed = false;
  let polling = false;
  let version = 0;
  let seekPending = false;

  const info = $derived(bundle?.info ?? initialInfo);
  const totalDuration = $derived(progress?.duration_secs || duration);
  const matched = $derived(bundle?.matched_ts_secs ?? info?.media_time_secs);
  const encoded = $derived(Math.max(info?.encoded_secs ?? 0, info?.media_time_secs ?? 0, progress?.out_time_secs ?? 0));
  const maxTime = $derived(totalDuration || Math.max(10, encoded));
  const position = $derived(scrubbing ? (pinned ?? encoded) : (bundle ? (matched ?? pinned ?? encoded) : (pinned ?? encoded)));
  const live = $derived(pinned === null && !scrubbing);
  const metadata = $derived.by(() => {
    const items: string[] = [];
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
    if (showDelta && bundle?.mae_pct != null) {
      items.push(`MAE ${bundle.mae_pct.toFixed(2)}% · PSNR ${bundle.psnr_db?.toFixed(1) ?? '—'} dB`);
    }

    return items.join(' · ');
  });

  function percent(seconds: number) {
    return Math.min(100, Math.max(0, seconds / maxTime * 100));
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
    void poll();
  }

  async function poll() {
    if (!ready || polling || seekPending || destroyed) return;
    polling = true;
    const request = version;
    try {
      const next = await window.__TAURI__.core.invoke<LiveComparison>('get_live_comparison_bundle', {
        includeDelta: showDelta,
        deltaGain: gain,
      });
      if (!destroyed && request === version && next) {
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
    if (!ready) return;
    pinned = timestamp;
    scrubbing = false;
    bundle = null;
    error = '';
    seekPending = true;
    const request = ++version;
    try {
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
    let interval: ReturnType<typeof setInterval> | undefined;
    void runLivePreviewCommand<LivePreviewInfo>('start_live_preview', { jobId }).then((info) => {
      if (destroyed) return;
      initialInfo = info;
      ready = true;
      void poll();
      interval = setInterval(poll, 550);
    }, (reason) => {
      if (!destroyed) error = String(reason);
    });

    return () => {
      destroyed = true;
      if (interval !== undefined) clearInterval(interval);
      void runLivePreviewCommand('stop_live_preview').catch(() => {});
    };
  });
</script>

<div class="inline-row" style="justify-content:space-between;gap:8px;margin-bottom:8px;flex-wrap:wrap;">
  <div id="lp-meta" class="tabular-nums" style:font-size="12px">{metadata}</div>
  <div class="inline-row" style="gap:10px;flex-wrap:wrap;">
    <label class="inline-row" style="gap:4px;font-size:12px;cursor:pointer;">
      <input type="checkbox" id="lp-sbs-chk" checked={showOriginal} onchange={(e) => setOriginal(e.currentTarget.checked)} /> Ref | Test side-by-side
    </label>
    <label class="inline-row" style="gap:4px;font-size:12px;cursor:pointer;">
      <input type="checkbox" id="lp-delta-chk" checked={showDelta} onchange={(e) => setDelta(e.currentTarget.checked)} /> Show Delta
    </label>
    <select id="lp-delta-gain" class:hidden={!showDelta} style="width:74px;font-size:11px;" aria-label="Delta amplification" value={gain} onchange={(event) => {
      gain = Number(event.currentTarget.value);
      ++version;
      void poll();
    }}>
      <option value={4}>4× diff</option><option value={8}>8× diff</option><option value={16}>16× diff</option>
    </select>
  </div>
</div>
<div id="lp-player-bar" class="lp-player-bar">
  <button type="button" id="lp-follow-btn" class="btn btn-sm lp-follow-btn" class:is-live={live} title="Follow latest encoded frame" onclick={() => seek(null)}>
    {live ? '● Live' : '↺ Resume Live'}
  </button>
  <span id="lp-time-cur" class="mono tabular-nums lp-time-lbl">{formatDuration(position)}</span>
  <div class="lp-track-wrap" title="Drag to inspect any already-encoded timestamp">
    <div class="lp-track-bg"></div>
    <div id="lp-track-encoded" class="lp-track-encoded" style:width={`${percent(encoded)}%`}></div>
    <div id="lp-track-playhead" class="lp-track-playhead" style:width={`${percent(position)}%`}></div>
    <input
      id="lp-scrub" class="lp-scrub-input" type="range" min="0" max={maxTime} step="0.2"
      value={Math.min(maxTime, Math.max(0, position))}
      disabled={Boolean(info?.limitation || error)}
      aria-label="Seek within already encoded video"
      oninput={(e) => {
        scrubbing = true;
        pinned = Math.min(e.currentTarget.valueAsNumber, encoded);
        e.currentTarget.valueAsNumber = pinned;
      }}
      onchange={(e) => seek(Math.min(e.currentTarget.valueAsNumber, encoded))}
    />
  </div>
  <span id="lp-time-end" class="mono tabular-nums lp-time-lbl muted">
    {formatDuration(encoded)} encoded{totalDuration > 0 ? ` / ${formatDuration(totalDuration)} (${percent(encoded).toFixed(0)}%)` : ''}
  </span>
</div>

<div id="lp-grid" class="compare-grid" class:cols-1={!showOriginal && !showDelta} class:cols-3={showOriginal && showDelta} class:has-solo={Boolean(solo)}>
  <ComparisonPane id="lp-pane-orig" title="Reference (Original)" hidden={!showOriginal} solo={solo === 'orig'} toggleSolo={() => toggleSolo('orig')}>
    {#if bundle?.orig_data_url}<img id="lp-img-orig" src={bundle.orig_data_url} alt="Reference frame" />{/if}
  </ComparisonPane>
  <ComparisonPane id="lp-pane-enc" title="Test (Encoded Live)" solo={solo === 'enc'} toggleSolo={() => toggleSolo('enc')}>
    {#if bundle?.enc_data_url}<img id="lp-img-enc" src={bundle.enc_data_url} alt="Live encoded frame" />{/if}
  </ComparisonPane>
  <ComparisonPane id="lp-pane-delta" title={`Delta (Amplified ${gain}× Diff)`} hidden={!showDelta} solo={solo === 'delta'} toggleSolo={() => toggleSolo('delta')}>
    {#if bundle?.delta_data_url}<img id="lp-img-delta" src={bundle.delta_data_url} alt="Delta difference frame" />{/if}
  </ComparisonPane>
</div>
