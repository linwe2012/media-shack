import type { JobDecision } from "../app-domain";

export type ExploreFilter = "all" | "unreviewed" | "compress" | "protected" | "repair";
export type ExploreSort = "largest" | "bitrate";
export type ExploreDisplay = "list" | "gallery" | "stats";
export type ExploreMetricBar = "size" | "bitrate" | "duration" | "off";
export type ExploreSmartFilter = "none" | "legacy" | "uhd" | "high_bitrate" | "large" | "unprobed";
export type ExploreCodecTone = "modern" | "reencode" | "mezzanine" | "pending" | "other";

export interface ExploreCodecBucket {
  id: string;
  label: string;
  count: number;
  bytes: number;
  sharePct: number;
  tone: ExploreCodecTone;
  codecKeys: string[];
}

export interface ExploreSmartChip {
  id: Exclude<ExploreSmartFilter, "none">;
  label: string;
  count: number;
  bytes: number;
  title: string;
}

export interface ExploreSavingsRange {
  lowBytes: number;
  highBytes: number;
  probedBytes: number;
  probedCount: number;
  unprobedCount: number;
}

const MEZZANINE_CODECS = new Set([
  "PRORES", "DNXHD", "DNXHR", "APCH", "APCN", "APCS", "APCO", "AP4H", "AP4X",
  "RAWVIDEO", "FFV1", "HUFFYUV", "UTVIDEO", "CINEFORM", "CFHD",
]);
const LEGACY_CODECS = new Set([
  "MPEG2VIDEO", "MPEG2", "MPEG1VIDEO", "MPEG1", "MPEG4", "MSMPEG4V3",
  "WMV1", "WMV2", "WMV3", "VC1", "XVID", "DIVX", "MJPEG", "DVVIDEO",
  "FLV1", "THEORA", "RV40", "INDEO", "IV50", "CINEPAK", "SVQ3", "SORENSON",
]);
const MODERN_CODECS = new Set(["HEVC", "H265", "HVC1", "HEV1", "AV1", "AV01"]);
const H264_CODECS = new Set(["H.264", "H264", "AVC", "AVC1"]);

export function classifyCodecTone(codecUpper: string, unprobed: boolean): ExploreCodecTone {
  if (unprobed) return "pending";
  const c = (codecUpper || "").toUpperCase();
  if (MODERN_CODECS.has(c)) return "modern";
  if (MEZZANINE_CODECS.has(c)) return "mezzanine";
  return "reencode";
}

/**
 * Conservative codec-based savings estimate range [lowBytes, highBytes].
 * Returns null for zero-byte or unprobed inputs so the UI never fabricates numbers.
 */
export function estimateCodecSavingsRange(
  codecUpper: string,
  bytes: number,
  target: "balanced" | "compact" = "balanced",
  unprobed = false,
): [number, number] | null {
  if (!Number.isFinite(bytes) || bytes <= 0 || unprobed) return null;
  const c = (codecUpper || "").trim().toUpperCase();
  if (!c || c === "?" || c === "VIDEO" || c === "STATS…" || c === "—") return null;
  const isCompact = target === "compact";
  let lo: number;
  let hi: number;
  if (MEZZANINE_CODECS.has(c)) {
    lo = isCompact ? 0.65 : 0.55;
    hi = isCompact ? 0.82 : 0.75;
  } else if (LEGACY_CODECS.has(c)) {
    lo = isCompact ? 0.50 : 0.40;
    hi = isCompact ? 0.75 : 0.65;
  } else if (H264_CODECS.has(c)) {
    lo = isCompact ? 0.35 : 0.25;
    hi = isCompact ? 0.58 : 0.45;
  } else if (c === "VP8" || c === "VP9") {
    lo = isCompact ? 0.18 : 0.10;
    hi = isCompact ? 0.35 : 0.25;
  } else if (MODERN_CODECS.has(c)) {
    lo = isCompact ? 0.05 : 0.0;
    hi = isCompact ? 0.20 : 0.12;
  } else {
    lo = isCompact ? 0.20 : 0.10;
    hi = isCompact ? 0.40 : 0.30;
  }
  return [bytes * lo, bytes * hi];
}

export function formatSavingsRange(
  lowBytes: number,
  highBytes: number,
  formatBytesFn: (bytes: number) => string,
): string {
  if (!Number.isFinite(highBytes) || highBytes <= 0) return "";
  const lo = Math.max(0, lowBytes);
  const hi = Math.max(lo, highBytes);
  if (hi - lo < 1024 * 1024 && formatBytesFn(lo) === formatBytesFn(hi)) {
    return `~${formatBytesFn(hi)}`;
  }
  const loStr = formatBytesFn(lo);
  const hiStr = formatBytesFn(hi);
  if (loStr === hiStr) return `~${hiStr}`;
  const loParts = loStr.split(" ");
  const hiParts = hiStr.split(" ");
  if (loParts.length === 2 && hiParts.length === 2 && loParts[1] === hiParts[1]) {
    return `${loParts[0]}–${hiParts[0]} ${hiParts[1]}`;
  }
  return `${loStr}–${hiStr}`;
}

export interface ExploreRow {
  id: string;
  name: string;
  source: string;
  posterUrl: string;
  decision: JobDecision;
  codec: string;
  resolution: string;
  bitrate: number;
  duration: number;
  bytes: number;
  percent: number;
  metricPercent: number;
  metricLabel: string;
  selected: boolean;
}

export interface ExploreView {
  display: ExploreDisplay;
  filter: ExploreFilter;
  sort: ExploreSort;
  showPreview: boolean;
  metricBar: ExploreMetricBar;
  counts: Record<ExploreFilter, number>;
  totalCount: number;
  selectedId: string | null;
  totalLibraryBytes?: number;
  filteredBytes?: number;
  codecBuckets?: ExploreCodecBucket[];
  activeCodecBucketId?: string | null;
  smartChips?: ExploreSmartChip[];
  activeSmartFilter?: ExploreSmartFilter;
  filteredSavings?: ExploreSavingsRange | null;
  changeCodecBucket?: (bucketId: string | null) => void;
  changeSmartFilter?: (filter: ExploreSmartFilter) => void;
  clearSmartFilters?: () => void;
  buildSlice: (start: number, end: number) => ExploreRow[];
  select: (id: string) => void;
  tag: (id: string, decision: JobDecision) => Promise<void>;
  detach: (id: string) => Promise<void>;
  changeDisplay: (view: ExploreDisplay) => void;
  changeFilter: (filter: ExploreFilter) => void;
  changeSort: (sort: ExploreSort) => void;
  togglePreview: () => void;
  changeMetricBar: (metric: ExploreMetricBar) => void;
  rescan: () => Promise<void>;
  rescanning: boolean;
}

export interface ForwardReadyView {
  compress: number;
  repair: number;
  compressBytes: number;
  compressEstLowBytes?: number;
  compressEstHighBytes?: number;
  compressUnprobedCount?: number;
  forwardCompress: () => void;
  forwardRepair: () => void;
}
