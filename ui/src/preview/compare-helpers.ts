export const HEATMAP_STOPS: ReadonlyArray<[number, [number, number, number]]> = [
  [0.0, [10, 14, 34]],
  [0.2, [34, 78, 178]],
  [0.45, [18, 172, 168]],
  [0.7, [242, 198, 36]],
  [0.88, [238, 92, 34]],
  [1.0, [255, 255, 255]],
];

export function sampleHeatmapColor(t: number): [number, number, number] {
  const clamped = Math.max(0, Math.min(1, t));
  for (let i = 0; i < HEATMAP_STOPS.length - 1; i++) {
    const [t0, c0] = HEATMAP_STOPS[i];
    const [t1, c1] = HEATMAP_STOPS[i + 1];
    if (clamped <= t1) {
      const u = (clamped - t0) / Math.max(1e-6, t1 - t0);
      return [
        Math.round(c0[0] + (c1[0] - c0[0]) * u),
        Math.round(c0[1] + (c1[1] - c0[1]) * u),
        Math.round(c0[2] + (c1[2] - c0[2]) * u),
      ];
    }
  }
  return [255, 255, 255];
}

export function computeWipePercentFromPointer(
  stageEl: HTMLElement | null,
  clientX: number,
): number | null {
  if (!stageEl) return null;
  const rect = stageEl.getBoundingClientRect();
  if (rect.width <= 0) return null;
  const pct = ((clientX - rect.left) / rect.width) * 100;
  return Math.max(0, Math.min(100, Math.round(pct)));
}
