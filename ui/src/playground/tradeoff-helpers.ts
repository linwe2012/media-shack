import type { PlaygroundVariant } from "./playground-workspace.svelte";

export type TradeoffYAxis = "encode_time" | "psnr" | "crf";

export interface TradeoffDeltaStat {
  maePct: number;
  psnrDb: number | null;
}

export interface TradeoffPoint {
  variant: PlaygroundVariant;
  x: number;
  y: number;
  codec: "hevc" | "av1";
  frontierKey: string;
  isPareto: boolean;
}

export interface TradeoffFrontier {
  key: string;
  label: string;
  points: TradeoffPoint[];
}

export interface TradeoffModel {
  axis: TradeoffYAxis;
  points: TradeoffPoint[];
  frontiers: TradeoffFrontier[];
  paretoPoints: TradeoffPoint[];
  mixedCodecs: boolean;
  xMin: number;
  xMax: number;
  yMin: number;
  yMax: number;
  xTicks: number[];
  yTicks: number[];
  invertY: boolean;
  sweetSpotCorner: "bottom-left" | "top-left";
  availablePsnrCount: number;
}

function niceStep(rawStep: number): number {
  if (!Number.isFinite(rawStep) || rawStep <= 0) return 1;
  const pow = Math.pow(10, Math.floor(Math.log10(rawStep)));
  const norm = rawStep / pow;
  if (norm <= 1) return 1 * pow;
  if (norm <= 2) return 2 * pow;
  if (norm <= 2.5) return 2.5 * pow;
  if (norm <= 5) return 5 * pow;
  return 10 * pow;
}

function buildDomainAndTicks(
  values: number[],
  options: { targetTicks?: number; integerOnly?: boolean; clampMinZero?: boolean } = {},
): { min: number; max: number; ticks: number[] } {
  const targetTicks = options.targetTicks ?? 4;
  if (values.length === 0) return { min: 0, max: 100, ticks: [0, 50, 100] };

  let rawMin = Math.min(...values);
  let rawMax = Math.max(...values);

  if (Math.abs(rawMax - rawMin) < 1e-9) {
    const pad = options.integerOnly
      ? 2
      : Math.max(Math.abs(rawMin) * 0.15, 1);
    rawMin -= pad;
    rawMax += pad;
    if (options.clampMinZero && rawMin < 0) rawMin = 0;
  } else {
    const span = rawMax - rawMin;
    rawMin -= span * 0.08;
    rawMax += span * 0.08;
    if (options.clampMinZero && rawMin < 0) rawMin = 0;
  }

  let step = niceStep((rawMax - rawMin) / Math.max(2, targetTicks));
  if (options.integerOnly && step < 1) step = 1;

  const min = Math.floor(rawMin / step) * step;
  const max = Math.ceil(rawMax / step) * step;
  const finalMin = options.clampMinZero && min < 0 ? 0 : min;
  const finalMax = max <= finalMin ? finalMin + step : max;

  const ticks: number[] = [];
  const guard = 12;
  for (let i = 0; i <= guard; i++) {
    const val = finalMin + i * step;
    if (val > finalMax + step * 0.001) break;
    ticks.push(Number(val.toFixed(6)));
  }

  return { min: finalMin, max: finalMax, ticks };
}

function computeParetoFlags(
  pts: TradeoffPoint[],
  maximizeY: boolean,
): void {
  for (let i = 0; i < pts.length; i++) {
    const p = pts[i];
    let dominated = false;
    for (let j = 0; j < pts.length; j++) {
      if (i === j) continue;
      const q = pts[j];
      const xBetterOrEq = q.x <= p.x;
      const yBetterOrEq = maximizeY ? q.y >= p.y : q.y <= p.y;
      const xStrict = q.x < p.x;
      const yStrict = maximizeY ? q.y > p.y : q.y < p.y;
      if (xBetterOrEq && yBetterOrEq && (xStrict || yStrict)) {
        dominated = true;
        break;
      }
    }
    p.isPareto = !dominated;
  }
}

export function buildTradeoffModel(
  variants: PlaygroundVariant[],
  deltaStats: Record<string, TradeoffDeltaStat>,
  axis: TradeoffYAxis,
): TradeoffModel {
  const ready = variants.filter(
    (v) =>
      v.status === "ready" &&
      v.size_ratio_pct != null &&
      Number.isFinite(v.size_ratio_pct),
  );

  let availablePsnrCount = 0;
  for (const v of ready) {
    const psnr = deltaStats[v.id]?.psnrDb;
    if (psnr != null && Number.isFinite(psnr)) availablePsnrCount += 1;
  }

  const codecSet = new Set<"hevc" | "av1">();
  const points: TradeoffPoint[] = [];

  for (const v of ready) {
    const x = v.size_ratio_pct as number;
    let y: number | null = null;
    if (axis === "encode_time") {
      if (v.elapsed_secs != null && Number.isFinite(v.elapsed_secs)) y = v.elapsed_secs;
    } else if (axis === "psnr") {
      const psnr = deltaStats[v.id]?.psnrDb;
      if (psnr != null && Number.isFinite(psnr)) y = psnr;
    } else {
      if (Number.isFinite(v.recipe.crf)) y = v.recipe.crf;
    }
    if (y === null) continue;
    const codec: "hevc" | "av1" = v.recipe.codec === "av1" ? "av1" : "hevc";
    codecSet.add(codec);
    points.push({
      variant: v,
      x,
      y,
      codec,
      frontierKey: "all",
      isPareto: false,
    });
  }

  const mixedCodecs = codecSet.size > 1;
  const splitByCodec = axis === "crf" && mixedCodecs;
  const maximizeY = axis === "psnr";
  const invertY = axis === "crf";
  const sweetSpotCorner =
    axis === "encode_time" ? "bottom-left" : "top-left";

  const frontiers: TradeoffFrontier[] = [];

  if (splitByCodec) {
    for (const codec of ["hevc", "av1"] as const) {
      const group = points.filter((p) => p.codec === codec);
      if (group.length === 0) continue;
      for (const p of group) p.frontierKey = codec;
      computeParetoFlags(group, maximizeY);
      const frontierPts = group
        .filter((p) => p.isPareto)
        .sort((a, b) => a.x - b.x || (maximizeY ? b.y - a.y : a.y - b.y));
      frontiers.push({
        key: codec,
        label: codec.toUpperCase(),
        points: frontierPts,
      });
    }
  } else if (points.length > 0) {
    computeParetoFlags(points, maximizeY);
    const frontierPts = points
      .filter((p) => p.isPareto)
      .sort((a, b) => a.x - b.x || (maximizeY ? b.y - a.y : a.y - b.y));
    frontiers.push({
      key: "all",
      label: "Pareto frontier",
      points: frontierPts,
    });
  }

  const paretoPoints = points
    .filter((p) => p.isPareto)
    .sort((a, b) => a.x - b.x || (maximizeY ? b.y - a.y : a.y - b.y));

  const xDomain = buildDomainAndTicks(
    points.map((p) => p.x),
    { targetTicks: 5, clampMinZero: true },
  );
  const yDomain = buildDomainAndTicks(
    points.map((p) => p.y),
    {
      targetTicks: 4,
      integerOnly: axis === "crf",
      clampMinZero: axis !== "psnr",
    },
  );

  return {
    axis,
    points,
    frontiers,
    paretoPoints,
    mixedCodecs,
    xMin: xDomain.min,
    xMax: xDomain.max,
    yMin: yDomain.min,
    yMax: yDomain.max,
    xTicks: xDomain.ticks,
    yTicks: yDomain.ticks,
    invertY,
    sweetSpotCorner,
    availablePsnrCount,
  };
}

export function formatYAxisValue(axis: TradeoffYAxis, value: number): string {
  if (axis === "encode_time") return `${value.toFixed(1)}s`;
  if (axis === "psnr") return `${value.toFixed(1)} dB`;
  return String(Math.round(value));
}

export function formatTickValue(axis: TradeoffYAxis, value: number): string {
  if (axis === "encode_time") {
    return Number.isInteger(value) ? `${value}s` : `${value.toFixed(1)}s`;
  }
  if (axis === "psnr") {
    return Number.isInteger(value) ? `${value}` : value.toFixed(1);
  }
  return String(Math.round(value));
}
