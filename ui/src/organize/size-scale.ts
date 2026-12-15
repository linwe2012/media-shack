export type OrganizeSizeScale = "relative_to_largest" | "share_of_total";
export const ORGANIZE_SIZE_SCALE_KEY = "ms_org_size_scale";

export function readOrganizeSizeScale(value: string | null): OrganizeSizeScale {
  return value === "share_of_total" ? value : "relative_to_largest";
}

export function organizeSizeBar(
  bytes: number, largest: number, total: number, scale: OrganizeSizeScale,
): { pct: number; share: string | null } {
  const size = Number.isFinite(bytes) ? Math.max(0, bytes) : 0;
  if (scale === "relative_to_largest") {
    const max = Number.isFinite(largest) ? Math.max(1, largest) : 1;
    return { pct: Math.max(3, Math.min(100, Math.round(size / max * 100))), share: null };
  }
  if (!Number.isFinite(total) || size <= 0 || size > total) return { pct: 0, share: null };
  const pct = size / total * 100;
  return { pct, share: pct < 0.1 ? "<0.1%" : pct.toFixed(1) + "%" };
}
