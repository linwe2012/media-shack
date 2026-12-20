<script lang="ts">
  import { formatChapterTimestamp } from "./edit-workspace.svelte";
  import { roundTimelineSecs, type ChapterSpan, type ChapterValidationReport } from "./timeline-helpers";

  interface Props {
    report: ChapterValidationReport;
    focusedUid: number | null;
    onfocusrow: (uid: number) => void;
    onbegindrag: () => void;
    onscrubtime: (uid: number, timeText: string) => void;
  }

  let {
    report,
    focusedUid,
    onfocusrow,
    onbegindrag,
    onscrubtime,
  }: Props = $props();

  let trackEl = $state<HTMLDivElement | null>(null);
  let hoveredUid = $state<number | null>(null);
  let draggingUid = $state<number | null>(null);
  let dragMoved = false;

  const activeSpan = $derived(
    report.spans.find((s) => s.uid === (draggingUid ?? hoveredUid ?? focusedUid)) ?? null,
  );

  function secsFromClientX(clientX: number): number | null {
    if (!trackEl || report.timelineTotalSecs <= 0) return null;
    const rect = trackEl.getBoundingClientRect();
    if (rect.width <= 0) return null;
    const ratio = Math.max(0, Math.min(1, (clientX - rect.left) / rect.width));
    return ratio * report.timelineTotalSecs;
  }

  function startHandleDrag(e: PointerEvent, span: ChapterSpan): void {
    if (!e.isPrimary || e.button !== 0 || span.orderIndex === 0) return;
    e.preventDefault();
    e.stopPropagation();
    const target = e.currentTarget as HTMLElement;
    target.setPointerCapture(e.pointerId);
    draggingUid = span.uid;
    dragMoved = false;
    onfocusrow(span.uid);
  }

  function moveHandleDrag(e: PointerEvent, span: ChapterSpan): void {
    if (draggingUid !== span.uid) return;
    const raw = secsFromClientX(e.clientX);
    if (raw === null) return;
    if (!dragMoved) {
      dragMoved = true;
      onbegindrag();
    }
    const clamped = Math.max(span.minAllowedSecs, Math.min(span.maxAllowedSecs, raw));
    const rounded = Math.max(
      span.minAllowedSecs,
      Math.min(span.maxAllowedSecs, roundTimelineSecs(clamped, report.timelineTotalSecs)),
    );
    onscrubtime(span.uid, formatChapterTimestamp(rounded));
  }

  function endHandleDrag(e: PointerEvent, span: ChapterSpan): void {
    if (draggingUid !== span.uid) return;
    draggingUid = null;
    try {
      (e.currentTarget as HTMLElement).releasePointerCapture(e.pointerId);
    } catch {}
  }

  function onHandleKeyDown(e: KeyboardEvent, span: ChapterSpan): void {
    if (span.orderIndex === 0) return;
    const step = e.shiftKey ? 10 : 1;
    let next: number | null = null;
    if (e.key === "ArrowLeft") next = span.startSecs - step;
    else if (e.key === "ArrowRight") next = span.startSecs + step;
    else if (e.key === "Home") next = span.minAllowedSecs;
    else if (e.key === "End") next = span.maxAllowedSecs;
    if (next === null) return;
    e.preventDefault();
    const clamped = Math.max(span.minAllowedSecs, Math.min(span.maxAllowedSecs, next));
    onbegindrag();
    onscrubtime(span.uid, formatChapterTimestamp(clamped));
  }
</script>

{#if report.spans.length > 0 && report.timelineTotalSecs > 0}
  <div class="ct-wrap" role="region" aria-label="Chapter span timeline">
    <div class="ct-head">
      <span class="ct-kicker">Chapter Timeline</span>
      <span class="ct-range tabular-nums muted">
        00:00 → {formatChapterTimestamp(report.timelineTotalSecs)}{report.hasKnownDuration ? "" : " (estimated)"}
      </span>
    </div>

    <div class="ct-track" bind:this={trackEl} role="group" aria-label="Proportional chapter spans">
      {#if report.leadingGapSecs > 0}
        <div
          class="ct-gap"
          style:left="0%"
          style:width={`${(report.leadingGapSecs / report.timelineTotalSecs) * 100}%`}
          title={`Unmarked opening (${formatChapterTimestamp(report.leadingGapSecs)})`}
        ></div>
      {/if}

      {#each report.spans as span, idx (span.uid)}
        {@const isActive = span.uid === hoveredUid || span.uid === focusedUid || span.uid === draggingUid}
        <button
          type="button"
          class="ct-span"
          class:is-alt={idx % 2 === 1}
          class:is-active={isActive}
          class:is-at-start={span.leftPct <= 0.1}
          class:is-at-end={idx === report.spans.length - 1}
          style:left={`${span.leftPct}%`}
          style:width={`${Math.max(0.5, span.widthPct)}%`}
          aria-label={`Chapter ${idx + 1}: ${span.title}, ${formatChapterTimestamp(span.startSecs)} to ${formatChapterTimestamp(span.endSecs)}`}
          onmouseenter={() => { hoveredUid = span.uid; }}
          onmouseleave={() => { if (hoveredUid === span.uid) hoveredUid = null; }}
          onfocus={() => { hoveredUid = span.uid; }}
          onblur={() => { if (hoveredUid === span.uid) hoveredUid = null; }}
          onclick={() => onfocusrow(span.uid)}
        >
          {#if span.widthPct >= 11}
            <span class="ct-span-title truncate">{idx + 1}. {span.title}</span>
          {:else if span.widthPct >= 4}
            <span class="ct-span-num tabular-nums">{idx + 1}</span>
          {/if}
        </button>

        {#if idx > 0}
          <div
            class="ct-handle"
            class:is-dragging={draggingUid === span.uid}
            style:left={`${span.leftPct}%`}
            role="slider"
            tabindex="0"
            aria-label={`Adjust start time for chapter ${idx + 1}: ${span.title}`}
            aria-valuemin={Number(span.minAllowedSecs.toFixed(1))}
            aria-valuemax={Number(span.maxAllowedSecs.toFixed(1))}
            aria-valuenow={Number(span.startSecs.toFixed(1))}
            aria-valuetext={formatChapterTimestamp(span.startSecs)}
            title="Drag or use arrow keys to adjust start time"
            onpointerdown={(e) => startHandleDrag(e, span)}
            onpointermove={(e) => moveHandleDrag(e, span)}
            onpointerup={(e) => endHandleDrag(e, span)}
            onpointercancel={(e) => endHandleDrag(e, span)}
            onkeydown={(e) => onHandleKeyDown(e, span)}
            onmouseenter={() => { hoveredUid = span.uid; }}
            onmouseleave={() => { if (hoveredUid === span.uid && draggingUid !== span.uid) hoveredUid = null; }}
          >
            <span class="ct-handle-grip" aria-hidden="true"></span>
          </div>
        {/if}
      {/each}
    </div>

    <div class="ct-readout tabular-nums" aria-live="polite">
      {#if activeSpan}
        <span class="truncate">
          <strong>#{activeSpan.orderIndex + 1}</strong> {activeSpan.title}
        </span>
        <span class="muted ct-readout-time">
          {formatChapterTimestamp(activeSpan.startSecs)} → {formatChapterTimestamp(activeSpan.endSecs)}
          ({formatChapterTimestamp(activeSpan.durationSecs)} · {Math.round((activeSpan.durationSecs / report.timelineTotalSecs) * 100)}%)
        </span>
      {:else}
        <span class="muted">Click a span to edit it, or drag a divider to adjust its timestamp.</span>
      {/if}
    </div>
  </div>
{/if}

<style>
  .ct-wrap {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 8px 10px;
    border-radius: 9px;
    background: var(--surface-2);
  }

  .ct-head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 8px;
  }

  .ct-kicker {
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.03em;
    text-transform: uppercase;
    color: var(--muted);
  }

  .ct-range {
    font-size: 11px;
    white-space: nowrap;
  }

  .ct-track {
    position: relative;
    width: 100%;
    height: 30px;
    border-radius: 7px;
    background: color-mix(in srgb, var(--text) 5%, transparent);
    overflow: visible;
  }

  .ct-gap {
    position: absolute;
    top: 0;
    bottom: 0;
    border-radius: 7px 0 0 7px;
    background: repeating-linear-gradient(
      -45deg,
      transparent,
      transparent 4px,
      color-mix(in srgb, var(--text) 6%, transparent) 4px,
      color-mix(in srgb, var(--text) 6%, transparent) 8px
    );
    pointer-events: none;
  }

  .ct-span {
    position: absolute;
    top: 0;
    bottom: 0;
    padding: 0 6px;
    border: 0;
    background: color-mix(in srgb, var(--text) 8%, var(--surface));
    color: var(--text);
    box-shadow: inset -1px 0 0 color-mix(in srgb, var(--border-strong, var(--border)) 90%, transparent);
    cursor: default;
    display: flex;
    align-items: center;
    justify-content: center;
    overflow: hidden;
    font-size: 10.5px;
    box-sizing: border-box;
  }

  .ct-span.is-at-start {
    border-top-left-radius: 7px;
    border-bottom-left-radius: 7px;
  }

  .ct-span.is-at-end {
    border-top-right-radius: 7px;
    border-bottom-right-radius: 7px;
    box-shadow: none;
  }

  .ct-span.is-alt {
    background: color-mix(in srgb, var(--text) 13%, var(--surface));
  }

  .ct-span:hover,
  .ct-span.is-active {
    background: var(--accent-soft, color-mix(in srgb, var(--accent) 16%, var(--surface)));
    box-shadow: inset 0 0 0 1.5px var(--accent-solid, var(--accent));
    z-index: 2;
  }

  .ct-span:focus-visible {
    outline: 2px solid var(--accent-solid, var(--accent));
    outline-offset: -2px;
    z-index: 3;
  }

  .ct-span-title {
    max-width: 100%;
    font-weight: 500;
  }

  .ct-span-num {
    font-weight: 600;
    color: var(--muted);
  }

  .ct-handle {
    position: absolute;
    top: -3px;
    bottom: -3px;
    width: 12px;
    transform: translateX(-50%);
    cursor: ew-resize;
    display: flex;
    align-items: center;
    justify-content: center;
    z-index: 4;
    touch-action: none;
    border-radius: 4px;
  }

  .ct-handle-grip {
    width: 2.5px;
    height: 100%;
    border-radius: 999px;
    background: color-mix(in srgb, var(--text) 32%, transparent);
  }

  .ct-handle:hover .ct-handle-grip,
  .ct-handle.is-dragging .ct-handle-grip,
  .ct-handle:focus-visible .ct-handle-grip {
    width: 3.5px;
    background: var(--accent-solid, var(--accent));
  }

  .ct-handle:focus-visible {
    outline: 2px solid var(--accent-solid, var(--accent));
    outline-offset: 0;
  }

  .ct-readout {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 4px 10px;
    font-size: 11px;
    min-height: 16px;
  }

  .ct-readout-time {
    white-space: nowrap;
  }

  @media (prefers-reduced-motion: no-preference) {
    .ct-span {
      transition: background-color 120ms var(--motion-ease, cubic-bezier(0.22, 1, 0.36, 1));
    }
    .ct-handle-grip {
      transition: background-color 120ms var(--motion-ease, cubic-bezier(0.22, 1, 0.36, 1));
    }
  }
</style>
