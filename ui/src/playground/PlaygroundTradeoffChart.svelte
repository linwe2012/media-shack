<script lang="ts">
  import SegmentedControl from "../components/SegmentedControl.svelte";
  import { formatBytes } from "../format-media";
  import type { PlaygroundVariant } from "./playground-workspace.svelte";
  import {
    buildTradeoffModel,
    formatTickValue,
    formatYAxisValue,
    type TradeoffDeltaStat,
    type TradeoffPoint,
    type TradeoffYAxis,
  } from "./tradeoff-helpers";

  interface Props {
    variants: PlaygroundVariant[];
    deltaStats: Record<string, TradeoffDeltaStat>;
    pinA: string | null;
    pinB: string | null;
    galleryViewMode: "outputs" | "delta_rgb" | "delta_heatmap";
    isPaginated: boolean;
    onpin: (slot: "A" | "B", variantId: string) => void;
    onMeasureDelta: () => void;
  }

  let {
    variants,
    deltaStats,
    pinA,
    pinB,
    galleryViewMode,
    isPaginated,
    onpin,
    onMeasureDelta,
  }: Props = $props();

  const TRADEOFF_OPEN_KEY = "ms_pg_tradeoff_open";
  let open = $state<boolean>((() => {
    try {
      const saved = localStorage.getItem(TRADEOFF_OPEN_KEY);
      return saved === null ? true : saved !== "0";
    } catch {
      return true;
    }
  })());
  let yAxis = $state<TradeoffYAxis>("encode_time");
  let hoveredId = $state<string | null>(null);

  function toggleOpen(): void {
    open = !open;
    if (!open) hoveredId = null;
    try {
      localStorage.setItem(TRADEOFF_OPEN_KEY, open ? "1" : "0");
    } catch {
      // ignore storage errors
    }
  }

  const model = $derived(buildTradeoffModel(variants, deltaStats, yAxis));

  // SVG plot geometry (responsive via viewBox)
  const SVG_W = 640;
  const SVG_H = 196;
  const PAD_L = 52;
  const PAD_R = 18;
  const PAD_T = 16;
  const PAD_B = 34;
  const PLOT_W = SVG_W - PAD_L - PAD_R;
  const PLOT_H = SVG_H - PAD_T - PAD_B;

  function xToSvg(val: number): number {
    const span = model.xMax - model.xMin;
    if (span <= 0) return PAD_L + PLOT_W / 2;
    return PAD_L + ((val - model.xMin) / span) * PLOT_W;
  }

  function yToSvg(val: number): number {
    const span = model.yMax - model.yMin;
    if (span <= 0) return PAD_T + PLOT_H / 2;
    const norm = (val - model.yMin) / span;
    return model.invertY ? PAD_T + norm * PLOT_H : PAD_T + (1 - norm) * PLOT_H;
  }

  function frontierPath(points: TradeoffPoint[]): string {
    return points
      .map((p, i) => `${i === 0 ? "M" : "L"}${xToSvg(p.x).toFixed(1)},${yToSvg(p.y).toFixed(1)}`)
      .join(" ");
  }

  function diamondPoints(cx: number, cy: number, r: number): string {
    return `${cx},${cy - r} ${cx + r},${cy} ${cx},${cy + r} ${cx - r},${cy}`;
  }

  const activePoint = $derived(
    model.points.find((p) => p.variant.id === hoveredId) ?? null,
  );

  const tooltipStyle = $derived.by(() => {
    if (!activePoint) return "";
    const px = xToSvg(activePoint.x);
    const py = yToSvg(activePoint.y);
    const xPct = (px / SVG_W) * 100;
    const yPct = (py / SVG_H) * 100;
    const flipX = xPct > 62;
    const flipY = yPct < 42;
    return [
      flipX ? `right:${Math.max(2, 100 - xPct + 2.5).toFixed(1)}%` : `left:${Math.max(2, xPct + 2.5).toFixed(1)}%`,
      flipY ? `top:${Math.min(72, yPct + 5).toFixed(1)}%` : `bottom:${Math.max(16, 100 - yPct + 5).toFixed(1)}%`,
    ].join(";");
  });

  const yAxisTitle = $derived(
    yAxis === "encode_time"
      ? "Encode time (s)"
      : yAxis === "psnr"
        ? "Frame PSNR (dB)"
        : "CRF (lower = higher quality)",
  );

  const sweetCue = $derived(
    yAxis === "encode_time"
      ? "↙ Smaller & faster"
      : yAxis === "psnr"
        ? "↖ Smaller & higher PSNR"
        : "↖ Smaller & lower CRF",
  );

  function handleSelect(e: MouseEvent | KeyboardEvent, variantId: string): void {
    onpin(e.shiftKey ? "A" : "B", variantId);
  }
</script>

<div class="pt-wrap" role="region" aria-label="Measured runs tradeoff scatter and Pareto frontier">
  <div class="pt-head">
    <button
      type="button"
      class="pt-toggle"
      aria-expanded={open}
      onclick={toggleOpen}
      title={open ? "Collapse Tradeoff Frontier chart" : "Expand Tradeoff Frontier chart"}
    >
      <svg
        class="pt-chevron"
        class:is-open={open}
        width="12"
        height="12"
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        stroke-width="2.4"
        stroke-linecap="round"
        stroke-linejoin="round"
        aria-hidden="true"
      ><polyline points="9 18 15 12 9 6" /></svg>
      <strong class="pt-title">Tradeoff Frontier</strong>
      <span class="pt-cue muted tabular-nums">
        {sweetCue}
        {#if model.points.length > 0}
          · {model.paretoPoints.length} of {model.points.length} optimal
        {/if}
      </span>
    </button>
    {#if open}
      <SegmentedControl
        size="sm"
        ariaLabel="Tradeoff Y-Axis Metric"
        options={[
          { value: "encode_time", label: "Encode time" },
          { value: "psnr", label: "Frame PSNR" },
          { value: "crf", label: "CRF" },
        ]}
        value={yAxis}
        onchange={(v) => {
          yAxis = v;
          hoveredId = null;
        }}
      />
    {/if}
  </div>

  {#if open}
  {#if yAxis === "crf" && model.mixedCodecs}
    <div class="pt-note">
      HEVC (x265) and AV1 (SVT-AV1) use different CRF scales — Pareto frontiers are computed separately per codec.
    </div>
  {:else if yAxis === "psnr" && isPaginated && model.availablePsnrCount > 0}
    <div class="pt-note">
      Live RGB frame PSNR reflects variants currently visible on this gallery page ({model.availablePsnrCount} measured).
    </div>
  {/if}

  {#if yAxis === "psnr" && model.availablePsnrCount === 0}
    <div class="pt-empty">
      <div class="muted">
        {#if galleryViewMode === "outputs"}
          No live frame PSNR measurements yet. Switch to Delta Heatmap to compute per-frame PSNR against the original sample.
        {:else}
          Waiting for video frames to decode so live frame PSNR can be computed…
        {/if}
      </div>
      {#if galleryViewMode === "outputs"}
        <button type="button" class="btn btn-sm btn-secondary" onclick={onMeasureDelta}>
          Measure in Delta Heatmap
        </button>
      {/if}
    </div>
  {:else if model.points.length > 0}
    <div class="pt-stage">
      <svg
        viewBox={`0 0 ${SVG_W} ${SVG_H}`}
        class="pt-svg"
        role="img"
        aria-label={`Scatter plot of output size percent versus ${yAxisTitle} across ${model.points.length} completed variants`}
      >
        <!-- Horizontal gridlines & Y ticks -->
        {#each model.yTicks as tick (tick)}
          {@const y = yToSvg(tick)}
          <line x1={PAD_L} y1={y} x2={SVG_W - PAD_R} y2={y} class="pt-grid-line" />
          <text x={PAD_L - 7} y={y + 3.5} text-anchor="end" class="pt-tick-text">
            {formatTickValue(yAxis, tick)}
          </text>
        {/each}

        <!-- Vertical gridlines & X ticks -->
        {#each model.xTicks as tick (tick)}
          {@const x = xToSvg(tick)}
          <line x1={x} y1={PAD_T} x2={x} y2={SVG_H - PAD_B} class="pt-grid-line" />
          <text x={x} y={SVG_H - PAD_B + 14} text-anchor="middle" class="pt-tick-text">
            {Math.round(tick)}%
          </text>
        {/each}

        <!-- Axes baselines -->
        <line x1={PAD_L} y1={SVG_H - PAD_B} x2={SVG_W - PAD_R} y2={SVG_H - PAD_B} class="pt-axis-line" />
        <line x1={PAD_L} y1={PAD_T} x2={PAD_L} y2={SVG_H - PAD_B} class="pt-axis-line" />

        <!-- Sweet spot corner hint -->
        <text
          x={PAD_L + 6}
          y={model.sweetSpotCorner === "top-left" ? PAD_T + 11 : SVG_H - PAD_B - 6}
          class="pt-sweet-label"
        >
          Sweet spot
        </text>

        <!-- Axis titles -->
        <text x={PAD_L + PLOT_W / 2} y={SVG_H - 5} text-anchor="middle" class="pt-axis-title">
          Output size (% of original)
        </text>
        <text
          x={13}
          y={PAD_T + PLOT_H / 2}
          text-anchor="middle"
          transform={`rotate(-90 13 ${PAD_T + PLOT_H / 2})`}
          class="pt-axis-title"
        >
          {yAxisTitle}
        </text>

        <!-- Pareto frontier curves -->
        {#each model.frontiers as frontier (frontier.key)}
          {#if frontier.points.length >= 2}
            <path
              d={frontierPath(frontier.points)}
              fill="none"
              class="pt-frontier-line"
              class:is-av1={frontier.key === "av1"}
            />
          {/if}
        {/each}

        <!-- Data points (dominated first so Pareto & pinned sit on top) -->
        {#each [...model.points].sort((a, b) => Number(a.isPareto) - Number(b.isPareto)) as pt (pt.variant.id)}
          {@const cx = xToSvg(pt.x)}
          {@const cy = yToSvg(pt.y)}
          {@const isPinA = pinA === pt.variant.id}
          {@const isPinB = pinB === pt.variant.id}
          {@const isHovered = hoveredId === pt.variant.id}
          {@const r = pt.isPareto ? 5.2 : 4.2}
          <g
            class="pt-point"
            class:is-pareto={pt.isPareto}
            class:is-hovered={isHovered}
            role="button"
            tabindex="0"
            aria-label={`${pt.variant.label}: ${pt.x.toFixed(0)}% of original, ${formatYAxisValue(yAxis, pt.y)}${pt.isPareto ? ", Pareto optimal" : ""}${isPinA ? ", pinned A" : ""}${isPinB ? ", pinned B" : ""}. Press Enter to pin B, Shift+Enter to pin A.`}
            onmouseenter={() => { hoveredId = pt.variant.id; }}
            onmouseleave={() => { if (hoveredId === pt.variant.id) hoveredId = null; }}
            onfocus={() => { hoveredId = pt.variant.id; }}
            onblur={() => { if (hoveredId === pt.variant.id) hoveredId = null; }}
            onclick={(e) => handleSelect(e, pt.variant.id)}
            onkeydown={(e) => {
              if (e.key === "Enter" || e.key === " ") {
                e.preventDefault();
                handleSelect(e, pt.variant.id);
              }
            }}
          >
            <!-- Generous hit area -->
            <circle {cx} {cy} r="12" fill="transparent" />

            <!-- Pin A / B indicator rings -->
            {#if isPinA}
              <circle {cx} {cy} r={r + 4} class="pt-pin-ring is-a" />
            {:else if isPinB}
              <circle {cx} {cy} r={r + 4} class="pt-pin-ring is-b" />
            {:else if isHovered}
              <circle {cx} {cy} r={r + 3.5} class="pt-hover-ring" />
            {/if}

            <!-- Shape by codec: Circle = HEVC, Diamond = AV1 -->
            {#if pt.codec === "av1"}
              <polygon
                points={diamondPoints(cx, cy, r + 1)}
                class="pt-marker"
                class:is-pareto={pt.isPareto}
                class:is-av1-frontier={pt.isPareto && yAxis === "crf" && model.mixedCodecs}
              />
            {:else}
              <circle
                {cx}
                {cy}
                {r}
                class="pt-marker"
                class:is-pareto={pt.isPareto}
              />
            {/if}

            {#if isPinA || isPinB}
              <text x={cx} y={cy - r - 6} text-anchor="middle" class="pt-pin-text" class:is-a={isPinA} class:is-b={isPinB && !isPinA}>
                {isPinA ? "A" : "B"}
              </text>
            {/if}
          </g>
        {/each}
      </svg>

      {#if activePoint}
        {@const av = activePoint.variant}
        {@const saved = 100 - activePoint.x}
        {@const ds = deltaStats[av.id]}
        <div class="pt-tooltip" style={tooltipStyle} role="tooltip">
          <div class="pt-tt-head">
            <strong class="truncate">{av.label}</strong>
            {#if activePoint.isPareto}
              <span class="pt-tt-badge">Optimal</span>
            {/if}
          </div>
          <div class="pt-tt-spec muted">
            {activePoint.codec.toUpperCase()} · CRF {av.recipe.crf} · {av.recipe.effort} · {av.recipe.ten_bit ? "10-bit" : "8-bit"}
            {#if av.recipe.max_height} · {av.recipe.max_height}p{/if}
          </div>
          <div class="pt-tt-metrics tabular-nums">
            <span>
              <strong>{activePoint.x.toFixed(0)}%</strong> orig
              ({saved >= 0 ? `-${saved.toFixed(0)}%` : `+${Math.abs(saved).toFixed(0)}%`})
            </span>
            {#if av.measured_bytes != null}
              <span>{formatBytes(av.measured_bytes)}</span>
            {/if}
            {#if av.elapsed_secs != null}
              <span>{av.elapsed_secs.toFixed(1)}s</span>
            {/if}
            {#if av.bitrate_kbps != null}
              <span>{Math.round(av.bitrate_kbps)} kbps</span>
            {/if}
            {#if ds?.psnrDb != null}
              <span>PSNR {ds.psnrDb.toFixed(1)} dB</span>
            {/if}
          </div>
          <div class="pt-tt-hint muted">Click to Pin B · Shift+Click to Pin A</div>
        </div>
      {/if}
    </div>

    <div class="pt-legend muted">
      <span class="pt-legend-item">
        <span class="pt-swatch is-circle is-pareto" aria-hidden="true"></span>
        <span>HEVC{yAxis === "crf" && model.mixedCodecs ? " frontier" : ""}</span>
      </span>
      <span class="pt-legend-item">
        <span
          class="pt-swatch is-diamond is-pareto"
          class:is-av1-split={yAxis === "crf" && model.mixedCodecs}
          aria-hidden="true"
        ></span>
        <span>AV1{yAxis === "crf" && model.mixedCodecs ? " frontier" : ""}</span>
      </span>
      {#if !(yAxis === "crf" && model.mixedCodecs)}
        <span class="pt-legend-item">
          <span class="pt-swatch is-circle is-pareto" aria-hidden="true"></span>
          <span>Pareto optimal</span>
        </span>
      {/if}
      <span class="pt-legend-item">
        <span class="pt-swatch is-circle is-dom" aria-hidden="true"></span>
        <span>Dominated</span>
      </span>
      <span class="pt-legend-hint">Click to Pin B · Shift+Click to Pin A</span>
    </div>

    {#if model.paretoPoints.length > 0 && model.points.length >= 2}
      <div class="pt-chips" aria-label="Pareto-optimal candidate shortcuts">
        {#each model.paretoPoints.slice(0, 6) as pt (pt.variant.id)}
          {@const isPinA = pinA === pt.variant.id}
          {@const isPinB = pinB === pt.variant.id}
          <button
            type="button"
            class="pt-chip tabular-nums"
            class:is-pin-a={isPinA}
            class:is-pin-b={isPinB}
            onmouseenter={() => { hoveredId = pt.variant.id; }}
            onmouseleave={() => { if (hoveredId === pt.variant.id) hoveredId = null; }}
            onclick={(e) => handleSelect(e, pt.variant.id)}
            title={`Pin ${pt.variant.label} (Click = Pin B, Shift+Click = Pin A)`}
          >
            <span class="pt-chip-dot" aria-hidden="true"></span>
            <span class="truncate">{pt.variant.label}</span>
            <span class="muted">{pt.x.toFixed(0)}% · {formatYAxisValue(yAxis, pt.y)}</span>
            {#if isPinA}<span class="pt-chip-pin is-a">A</span>{/if}
            {#if isPinB}<span class="pt-chip-pin is-b">B</span>{/if}
          </button>
        {/each}
      </div>
    {:else if model.points.length === 1}
      <div class="pt-note">Run at least 2 completed variants to trace the Pareto frontier.</div>
    {/if}
  {/if}
  {/if}
</div>

<style>
  .pt-wrap {
    display: flex;
    flex-direction: column;
    gap: 7px;
    padding-top: 10px;
    border-top: 1px solid var(--border);
  }

  .pt-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
  }

  .pt-toggle {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
    border: none;
    background: transparent;
    color: var(--text);
    padding: 2px 4px;
    margin: -2px -4px;
    border-radius: 6px;
    cursor: pointer;
    text-align: left;
  }

  .pt-toggle:hover {
    background: color-mix(in srgb, var(--text) 6%, transparent);
  }

  .pt-chevron {
    color: var(--muted);
    flex-shrink: 0;
    transition: transform 140ms ease;
  }

  .pt-chevron.is-open {
    transform: rotate(90deg);
  }

  .pt-title {
    font-size: 12px;
  }

  .pt-cue {
    font-size: 11px;
  }

  .pt-note {
    font-size: 11px;
    color: var(--muted);
    line-height: 1.35;
  }

  .pt-empty {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 8px;
    padding: 12px 10px;
    border-radius: 8px;
    background: var(--surface-2);
    font-size: 11.5px;
  }

  .pt-stage {
    position: relative;
    width: 100%;
    background: var(--surface-2);
    border-radius: 8px;
    padding: 4px 4px 2px;
  }

  .pt-svg {
    display: block;
    width: 100%;
    height: auto;
    max-height: 220px;
    overflow: visible;
  }

  .pt-grid-line {
    stroke: color-mix(in srgb, var(--text) 9%, transparent);
    stroke-width: 1;
  }

  .pt-axis-line {
    stroke: color-mix(in srgb, var(--text) 22%, transparent);
    stroke-width: 1;
  }

  .pt-tick-text {
    fill: var(--muted);
    font-size: 10px;
    font-variant-numeric: tabular-nums;
  }

  .pt-axis-title {
    fill: var(--muted);
    font-size: 10px;
    font-weight: 500;
  }

  .pt-sweet-label {
    fill: color-mix(in srgb, var(--ok) 82%, var(--muted));
    font-size: 9.5px;
    font-weight: 600;
    letter-spacing: 0.02em;
    pointer-events: none;
  }

  .pt-frontier-line {
    stroke: var(--ok);
    stroke-width: 1.6;
    stroke-dasharray: 4 3;
    opacity: 0.78;
    pointer-events: none;
  }

  .pt-frontier-line.is-av1 {
    stroke: var(--accent-text, var(--accent));
    stroke-dasharray: 2 3;
  }

  .pt-point {
    cursor: pointer;
    outline: none;
  }

  .pt-marker {
    fill: var(--surface);
    stroke: color-mix(in srgb, var(--text) 48%, transparent);
    stroke-width: 1.6;
  }

  .pt-marker.is-pareto {
    fill: var(--ok);
    stroke: var(--surface);
    stroke-width: 1.5;
  }

  .pt-marker.is-av1-frontier {
    fill: var(--accent-solid, var(--accent));
    stroke: var(--surface);
  }

  .pt-hover-ring {
    fill: none;
    stroke: color-mix(in srgb, var(--text) 45%, transparent);
    stroke-width: 1.5;
  }

  .pt-pin-ring {
    fill: none;
    stroke-width: 2;
  }

  .pt-pin-ring.is-a {
    stroke: var(--compare-a);
  }

  .pt-pin-ring.is-b {
    stroke: var(--compare-b);
  }

  .pt-pin-text {
    font-size: 9px;
    font-weight: 600;
    pointer-events: none;
  }

  .pt-pin-text.is-a {
    fill: var(--compare-a);
  }

  .pt-pin-text.is-b {
    fill: var(--compare-b);
  }

  .pt-tooltip {
    position: absolute;
    z-index: 8;
    pointer-events: none;
    min-width: 185px;
    max-width: 260px;
    padding: 7px 9px;
    border-radius: 8px;
    background: var(--surface);
    border: 1px solid var(--border-strong, var(--border));
    box-shadow: var(--shadow, 0 8px 20px rgba(0, 0, 0, 0.16));
    display: flex;
    flex-direction: column;
    gap: 3px;
    font-size: 11px;
  }

  .pt-tt-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }

  .pt-tt-badge {
    flex-shrink: 0;
    padding: 0 5px;
    border-radius: 999px;
    font-size: 9.5px;
    font-weight: 600;
    background: color-mix(in srgb, var(--ok) 18%, transparent);
    color: var(--ok);
  }

  .pt-tt-spec {
    font-size: 10.5px;
  }

  .pt-tt-metrics {
    display: flex;
    flex-wrap: wrap;
    gap: 3px 8px;
    font-size: 10.5px;
  }

  .pt-tt-hint {
    font-size: 9.5px;
  }

  .pt-legend {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px 12px;
    font-size: 10.5px;
  }

  .pt-legend-item {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }

  .pt-legend-hint {
    margin-left: auto;
    font-size: 10px;
  }

  .pt-swatch {
    display: inline-block;
    width: 8px;
    height: 8px;
    box-sizing: border-box;
  }

  .pt-swatch.is-circle {
    border-radius: 50%;
  }

  .pt-swatch.is-diamond {
    transform: rotate(45deg);
    width: 7px;
    height: 7px;
    border-radius: 1px;
  }

  .pt-swatch.is-pareto {
    background: var(--ok);
  }

  .pt-swatch.is-av1-split {
    background: var(--accent-solid, var(--accent));
  }

  .pt-swatch.is-dom {
    background: var(--surface);
    border: 1.5px solid color-mix(in srgb, var(--text) 48%, transparent);
  }

  .pt-chips {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
  }

  .pt-chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    max-width: 100%;
    padding: 3px 8px;
    border-radius: 999px;
    border: 1px solid var(--border);
    background: var(--surface-2);
    color: var(--text);
    font-size: 10.5px;
    cursor: pointer;
  }

  .pt-chip:hover {
    background: color-mix(in srgb, var(--text) 10%, var(--surface-2));
  }

  .pt-chip.is-pin-a {
    border-color: var(--compare-a);
  }

  .pt-chip.is-pin-b {
    border-color: var(--compare-b);
  }

  .pt-chip-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--ok);
    flex-shrink: 0;
  }

  .pt-point:focus-visible .pt-hover-ring {
    stroke: var(--accent-solid, var(--accent));
    stroke-width: 2;
  }

  .pt-chip-pin {
    font-size: 9.5px;
    font-weight: 600;
    padding: 0 4px;
    border-radius: 4px;
    color: var(--media-overlay-fg);
  }

  .pt-chip-pin.is-a {
    background: var(--compare-a);
    color: var(--compare-a-fg);
  }

  .pt-chip-pin.is-b {
    background: var(--compare-b);
    color: var(--compare-b-fg);
  }

  @media (prefers-reduced-motion: no-preference) {
    .pt-marker,
    .pt-chip {
      transition: background-color 120ms var(--motion-ease, cubic-bezier(0.22, 1, 0.36, 1)),
                  opacity 120ms var(--motion-ease, cubic-bezier(0.22, 1, 0.36, 1));
    }
  }
</style>
