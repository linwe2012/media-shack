<script lang="ts">
  import { formatBytes, formatDuration } from "../format-media";
  import type { MergeTimelineSummary } from "./timeline-helpers";

  interface Props {
    summary: MergeTimelineSummary;
    selectedJobId: string | null;
    showChapterBoundaries: boolean;
    onselect: (jobId: string) => void;
  }

  let {
    summary,
    selectedJobId,
    showChapterBoundaries,
    onselect,
  }: Props = $props();

  let activeId = $state<string | null>(null);

  const inspectedSeg = $derived(
    summary.segments.find((s) => s.id === activeId) ??
      summary.segments.find((s) => s.id === selectedJobId) ??
      null,
  );
</script>

{#if summary.segments.length > 0}
  <div class="mt-wrap" role="region" aria-label="Merge clip duration timeline">
    <div class="mt-head">
      <div class="mt-title-row">
        <span class="mt-kicker">Sequence Timeline</span>
        {#if showChapterBoundaries && summary.segments.length > 1}
          <span class="mt-note tabular-nums">
            · {summary.segments.length} chapter markers at joins
          </span>
        {/if}
        {#if !summary.hasProportionalWidths}
          <span class="mt-note">· Equal widths until durations are probed</span>
        {:else if !summary.allDurationsKnown}
          <span class="mt-note tabular-nums">
            · {summary.knownDurationCount}/{summary.segments.length} durations known
          </span>
        {/if}
      </div>
      <div class="mt-total tabular-nums">
        {#if summary.totalDurationSecs > 0}
          <strong>{summary.allDurationsKnown ? "" : "≥"}{formatDuration(summary.totalDurationSecs)}</strong>
        {/if}
        {#if summary.totalBytes > 0}
          <span class="muted">{summary.totalDurationSecs > 0 ? " · " : ""}{formatBytes(summary.totalBytes)}</span>
        {/if}
      </div>
    </div>

    <div class="mt-bar" role="group" aria-label="Proportional clip sequence">
      {#each summary.segments as seg, i (seg.id)}
        {@const isSel = seg.id === selectedJobId}
        {@const isAct = seg.id === activeId}
        <button
          type="button"
          class="mt-seg"
          class:is-alt={i % 2 === 1}
          class:is-selected={isSel}
          class:is-active={isAct}
          class:is-ready={seg.status === "ready"}
          class:is-mismatch={seg.status === "mismatch"}
          class:is-error={seg.status === "error"}
          style:flex-grow={Math.max(0.01, seg.widthPct)}
          aria-pressed={isSel}
          aria-label={`Clip ${seg.index + 1}: ${seg.fileName}${seg.durationSecs != null ? `, ${formatDuration(seg.durationSecs)}` : ""}${seg.status === "mismatch" ? ", compatibility warning" : seg.status === "error" ? ", error" : ""}`}
          onmouseenter={() => { activeId = seg.id; }}
          onmouseleave={() => { if (activeId === seg.id) activeId = null; }}
          onfocus={() => { activeId = seg.id; }}
          onblur={() => { if (activeId === seg.id) activeId = null; }}
          onclick={() => onselect(seg.id)}
        >
          {#if showChapterBoundaries && i > 0}
            <span class="mt-join-tick" aria-hidden="true"></span>
          {/if}
          <span class="mt-seg-label tabular-nums">
            <span class="mt-seg-num">{seg.index + 1}</span>
            {#if seg.widthPct >= 14 && seg.durationSecs != null}
              <span class="mt-seg-dur">{formatDuration(seg.durationSecs)}</span>
            {/if}
          </span>
        </button>
      {/each}
    </div>

    <div class="mt-readout tabular-nums" aria-live="polite">
      {#if inspectedSeg}
        <span class="mt-readout-name truncate">
          <strong>#{inspectedSeg.index + 1}</strong> {inspectedSeg.fileName}
        </span>
        <span class="mt-readout-meta muted">
          {#if inspectedSeg.startSecs != null && inspectedSeg.endSecs != null}
            {formatDuration(inspectedSeg.startSecs)} → {formatDuration(inspectedSeg.endSecs)}
            ({formatDuration(inspectedSeg.durationSecs ?? 0)})
          {:else if inspectedSeg.durationSecs != null}
            {formatDuration(inspectedSeg.durationSecs)}
          {:else}
            Duration unknown
          {/if}
          {#if inspectedSeg.codecLabel} · {inspectedSeg.codecLabel}{/if}
          {#if inspectedSeg.sizeBytes > 0} · {formatBytes(inspectedSeg.sizeBytes)}{/if}
        </span>
        {#if inspectedSeg.status === "mismatch"}
          <span class="mt-status is-warn">{inspectedSeg.detailText}</span>
        {:else if inspectedSeg.status === "error"}
          <span class="mt-status is-err">{inspectedSeg.detailText}</span>
        {/if}
      {:else}
        <span class="muted">Hover or select a clip segment to inspect its offset and stream status.</span>
      {/if}
    </div>
  </div>
{/if}

<style>
  .mt-wrap {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 8px 10px;
    border-radius: 9px;
    background: var(--surface-2);
  }

  .mt-head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
  }

  .mt-title-row {
    display: flex;
    align-items: baseline;
    gap: 6px;
    flex-wrap: wrap;
    min-width: 0;
  }

  .mt-kicker {
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.03em;
    text-transform: uppercase;
    color: var(--muted);
  }

  .mt-note {
    font-size: 11px;
    color: var(--muted);
  }

  .mt-total {
    font-size: 11.5px;
    white-space: nowrap;
  }

  .mt-bar {
    display: flex;
    align-items: stretch;
    width: 100%;
    height: 30px;
    border-radius: 7px;
    overflow: hidden;
    background: color-mix(in srgb, var(--text) 5%, transparent);
    gap: 1px;
  }

  .mt-seg {
    position: relative;
    flex-basis: 0;
    min-width: 10px;
    padding: 0 5px;
    border: 0;
    background: color-mix(in srgb, var(--text) 7%, var(--surface));
    color: var(--text);
    cursor: pointer;
    display: flex;
    align-items: center;
    justify-content: center;
    overflow: hidden;
    box-shadow: inset 0 -2px 0 transparent;
  }

  .mt-seg.is-alt {
    background: color-mix(in srgb, var(--text) 12%, var(--surface));
  }

  .mt-seg.is-ready {
    box-shadow: inset 0 -2px 0 color-mix(in srgb, var(--ok) 65%, transparent);
  }

  .mt-seg.is-mismatch {
    box-shadow: inset 0 -2.5px 0 var(--warn);
    background: color-mix(in srgb, var(--warn) 14%, var(--surface));
  }

  .mt-seg.is-error {
    box-shadow: inset 0 -2.5px 0 var(--err);
    background: color-mix(in srgb, var(--err) 16%, var(--surface));
  }

  .mt-seg:hover,
  .mt-seg.is-active {
    background: color-mix(in srgb, var(--text) 15%, var(--surface));
  }

  .mt-seg.is-selected {
    background: var(--accent-soft, color-mix(in srgb, var(--accent) 16%, var(--surface)));
    box-shadow: inset 0 0 0 1.5px var(--accent-solid, var(--accent));
    z-index: 1;
  }

  .mt-seg:focus-visible {
    outline: 2px solid var(--accent-solid, var(--accent));
    outline-offset: -2px;
    z-index: 2;
  }

  .mt-join-tick {
    position: absolute;
    left: 0;
    top: 3px;
    width: 2px;
    height: 6px;
    border-radius: 0 0 1px 1px;
    background: color-mix(in srgb, var(--text) 45%, transparent);
    pointer-events: none;
  }

  .mt-seg-label {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    min-width: 0;
    font-size: 10.5px;
    line-height: 1;
    white-space: nowrap;
    overflow: hidden;
  }

  .mt-seg-num {
    font-weight: 600;
  }

  .mt-seg-dur {
    color: var(--muted);
    font-size: 10px;
  }

  .mt-readout {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 4px 10px;
    font-size: 11px;
    min-height: 16px;
  }

  .mt-readout-name {
    max-width: 100%;
    min-width: 0;
  }

  .mt-readout-meta {
    white-space: nowrap;
  }

  .mt-status {
    font-weight: 600;
  }

  .mt-status.is-warn {
    color: var(--warn);
  }

  .mt-status.is-err {
    color: var(--err);
  }

  @media (prefers-reduced-motion: no-preference) {
    .mt-seg {
      transition: background-color 120ms var(--motion-ease, cubic-bezier(0.22, 1, 0.36, 1));
    }
  }
</style>
