import type { JobDecision } from "../app-domain";

export type ExploreFilter = "all" | "unreviewed" | "compress" | "protected" | "repair";
export type ExploreSort = "largest" | "bitrate";
export type ExploreDisplay = "list" | "gallery" | "stats";
export type ExploreMetricBar = "size" | "bitrate" | "duration" | "off";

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
  buildSlice: (start: number, end: number) => ExploreRow[];
  select: (id: string) => void;
  tag: (id: string, decision: JobDecision) => Promise<void>;
  detach: (id: string) => Promise<void>;
  changeDisplay: (view: ExploreDisplay) => void;
  changeFilter: (filter: ExploreFilter) => void;
  changeSort: (sort: ExploreSort) => void;
  togglePreview: () => void;
  changeMetricBar: (metric: ExploreMetricBar) => void;
  renderStats: (root: HTMLElement) => void;
  rescan: () => Promise<void>;
  rescanning: boolean;
}

export interface ForwardReadyView {
  compress: number;
  repair: number;
  compressBytes: number;
  forwardCompress: () => void;
  forwardRepair: () => void;
}
