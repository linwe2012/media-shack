import { setTablePreference } from "../table-views";
import type { JobProgressEvent, JobRecord, QueueTab, TabJobsPage } from "../app-domain";
import { chromeState, showToast } from "../chrome/chrome.svelte";
import { encodeState, type ColFilterPopoverView } from "../encode/encode-state.svelte";
import type { EncodeQueueRow, EncodeQueueSurfaceState } from "../encode-queue-types";
import {
  classifyCodecTone,
  estimateCodecSavingsRange,
  type ExploreCodecBucket,
  type ExploreSavingsRange,
  type ExploreSmartChip,
  type ExploreSmartFilter,
} from "../explore/explore-types";
import { encodingProgressPct, formatBytes as fmtBytes, formatDuration as fmtDuration } from "../format-media";
import type {
  AppContext,
  BgTabBuffer,
  EncodeColumn,
  EncodeFilters,
  PagedJobsCache,
  TextFilterRule,
} from "./context";
import {
  activeMode,
  buildProgressSummary,
  canonicalCodecLabel,
  errorGroupKey,
  fmtEncodeTime,
  fmtRatio,
  fmtSizeChange,
  formatBitrateFilterLabel,
  formatDurFilterLabel,
  formatMinSizeLabel,
  formatResFilterLabel,
  getReplaceInFlightState,
  isEncodeSelectableJob,
  isJobOutputLargerThanOriginal,
  isModernCodec,
  isOneOf,
  isPublishRecoverableJob,
  isQueuedJob,
  isRecord,
  jobFileName,
  jobVideoInfo,
  knownJobOutputBytes,
  opSym,
  statusBadgeClass,
  statusLabel,
} from "./helpers";

export const ENCODE_COL_DEFAULTS: Record<string, number> = {
  chk: 32,
  rowNum: 38,
  preview: 84,
  file: 280,
  codec: 86,
  res: 106,
  duration: 104,
  size: 74,
  bitrate: 86,
  status: 140,
  actions: 300,
};

const ENCODE_VIRTUAL_ROW_H = 52;
const ENCODE_VIRTUAL_HEADER_H = 34;
const ENCODE_VIRTUAL_MAX_H = 12_000_000;
const ENCODE_VIRTUAL_OVERSCAN = 6;
const ENCODE_VIRTUAL_CHUNK = 4;

interface CompiledSearchMatcher {
  active: boolean;
  valid: boolean;
  error: string | null;
  ruleErrors: Map<string, string>;
  hasTextRules: boolean;
  test: (j: JobRecord) => boolean;
  testTextRules: (j: JobRecord) => boolean;
}

export { buildProgressSummary, canonicalCodecLabel };

export function createEncodeController(ctx: AppContext) {
  let stripStopBusy = false;
  let appliedFilterTabId: string | null = null;
  const dismissedWaitingBannerByTab = new Map<string, string>();
  let pendingFilterWrite: Promise<unknown> = Promise.resolve();
  let saveTabFiltersTimer: ReturnType<typeof setTimeout> | null = null;
  const lastSavedFilterSigByTab = new Map<string, string>();
  const encodeSearchRequestSeq = new Map<string, number>();
  const encodeSearchTimers = new Map<string, ReturnType<typeof setTimeout>>();
  let nextTextRuleSeq = 1;
  const frRuleDraft: { action: "include" | "exclude"; target: "any" | "name" | "path"; mode: "text" | "regex"; value: string } = {
    action: "include",
    target: "any",
    mode: "text",
    value: "",
  };
  const pendingDrafts = new Map<string, typeof frRuleDraft>();
  let encodeRowsQueueId: string | null = null;
  let encodeRowsCompact = false;
  let encodeRowsViewMode: "list" | "gallery" = "list";
  let encodeRowsShowPreview = true;
  let encodeRowsColsSig = "";
  let encodeRowsIsVirtual = false;
  let encodeRowsMountSeq = 0;

  function computeMetricBar(
    bytes: number,
    br: number,
    mbps: number,
    dur: number,
    maxBytes: number,
    maxBr: number,
    maxDur: number,
  ): { percent: number; label: string } {
    const metricBarMode = ctx.getMetricBarMode();
    if (metricBarMode === "off") return { percent: 0, label: "" };
    if (metricBarMode === "bitrate") {
      if (br <= 0 || maxBr <= 0) return { percent: 0, label: "Bitrate: —" };
      const pct = Math.max(4, Math.min(100, Math.round((100 * br) / maxBr)));
      return { percent: pct, label: `${mbps} Mbps (${pct}% of highest)` };
    }
    if (metricBarMode === "duration") {
      if (dur <= 0 || maxDur <= 0) return { percent: 0, label: "Duration: —" };
      const pct = Math.max(4, Math.min(100, Math.round((100 * dur) / maxDur)));
      return { percent: pct, label: `${fmtDuration(dur)} (${pct}% of longest)` };
    }
    if (bytes <= 0 || maxBytes <= 0) return { percent: 0, label: "Size: —" };
    const pct = Math.max(4, Math.min(100, Math.round((100 * bytes) / maxBytes)));
    return { percent: pct, label: `${pct}% of largest` };
  }

  const exploreCodecByQueue = new Map<string, string>();
  const exploreSmartByQueue = new Map<string, ExploreSmartFilter>();

  const ONE_GIB = 1024 * 1024 * 1024;
  const HIGH_BITRATE_MBPS = 15;

  function isExploreJobUnprobed(job: JobRecord, info: ReturnType<typeof jobVideoInfo>): boolean {
    return info.isPendingStats || !job.probe || !info.codec || info.codec === "VIDEO" || info.codec === "STATS…";
  }

  function exploreCodecBucketKey(job: JobRecord, info: ReturnType<typeof jobVideoInfo>): { id: string; label: string; unprobed: boolean } {
    if (isExploreJobUnprobed(job, info)) return { id: "unprobed", label: "Unprobed", unprobed: true };
    const canonical = canonicalCodecLabel(job) || info.codec || "Other";
    return { id: canonical.toLowerCase(), label: canonical, unprobed: false };
  }

  function matchesExploreSmartFilter(
    filter: ExploreSmartFilter,
    job: JobRecord,
    info: ReturnType<typeof jobVideoInfo>,
    unprobed: boolean,
  ): boolean {
    if (filter === "none") return true;
    if (filter === "unprobed") return unprobed;
    if (filter === "legacy") return !unprobed && !isModernCodec(info.codec);
    if (filter === "uhd") return !unprobed && (info.width >= 3840 || info.height >= 2160);
    if (filter === "high_bitrate") return !unprobed && info.mbps >= HIGH_BITRATE_MBPS;
    if (filter === "large") return (job.input_bytes || 0) >= ONE_GIB;
    return true;
  }

  let exploreDataCache: {
    queueId: string;
    jobsRef: JobRecord[];
    jobsLen: number;
    filterMode: string;
    codecBucketId: string | null;
    smartFilter: ExploreSmartFilter;
    sortMode: string;
    decisionsRef: unknown;
    protectedRef: unknown;
    counts: { all: number; unreviewed: number; compress: number; protected: number; repair: number };
    compress: JobRecord[];
    repair: JobRecord[];
    compressEstLowBytes: number;
    compressEstHighBytes: number;
    compressUnprobedCount: number;
    totalLibraryBytes: number;
    filteredBytes: number;
    codecBuckets: ExploreCodecBucket[];
    smartChips: ExploreSmartChip[];
    filteredSavings: ExploreSavingsRange;
    sorted: { job: JobRecord; info: ReturnType<typeof jobVideoInfo> }[];
    maxBytes: number;
    maxBr: number;
    maxDur: number;
  } | null = null;

  function renderExploreView(q: QueueTab, rawJobs: JobRecord[]): void {
    if (ctx.activeQueue()?.id !== q.id) return;
    const snapshot = ctx.getSnapshot();
    const bgBuf = snapshot?.jobs_paged && q.id === snapshot.active_queue_id ? ctx.bgBuffersByQueue.get(q.id) : null;
    const jobs = bgBuf && bgBuf.jobsLoadedCount > rawJobs.length ? ctx.getLoadedJobsFromBuffer(bgBuf) : rawJobs;
    const exploreFilterMode = ctx.getExploreFilterMode();
    const exploreViewMode = ctx.getExploreViewMode();
    const sortMode = ctx.getSortMode();
    let activeCodecBucketId = exploreCodecByQueue.get(q.id) ?? null;
    const activeSmartFilter = exploreSmartByQueue.get(q.id) ?? "none";

    let counts: { all: number; unreviewed: number; compress: number; protected: number; repair: number };
    let compress: JobRecord[];
    let repair: JobRecord[];
    let compressEstLowBytes: number;
    let compressEstHighBytes: number;
    let compressUnprobedCount: number;
    let totalLibraryBytes: number;
    let filteredBytes: number;
    let codecBuckets: ExploreCodecBucket[];
    let smartChips: ExploreSmartChip[];
    let filteredSavings: ExploreSavingsRange;
    let sorted: { job: JobRecord; info: ReturnType<typeof jobVideoInfo> }[];
    let maxBytes: number;
    let maxBr: number;
    let maxDur: number;

    if (
      exploreDataCache
      && exploreDataCache.queueId === q.id
      && exploreDataCache.jobsRef === jobs
      && exploreDataCache.jobsLen === jobs.length
      && exploreDataCache.filterMode === exploreFilterMode
      && exploreDataCache.codecBucketId === activeCodecBucketId
      && exploreDataCache.smartFilter === activeSmartFilter
      && exploreDataCache.sortMode === sortMode
      && exploreDataCache.decisionsRef === snapshot?.job_decisions
      && exploreDataCache.protectedRef === snapshot?.protected_sources
    ) {
      ({
        counts,
        compress,
        repair,
        compressEstLowBytes,
        compressEstHighBytes,
        compressUnprobedCount,
        totalLibraryBytes,
        filteredBytes,
        codecBuckets,
        smartChips,
        filteredSavings,
        sorted,
        maxBytes,
        maxBr,
        maxDur,
      } = exploreDataCache);
    } else {
      counts = { all: jobs.length, unreviewed: 0, compress: 0, protected: 0, repair: 0 };
      compress = [];
      repair = [];
      compressEstLowBytes = 0;
      compressEstHighBytes = 0;
      compressUnprobedCount = 0;
      totalLibraryBytes = 0;
      maxBytes = 1;
      maxBr = 1;
      maxDur = 1;

      const enriched: {
        job: JobRecord;
        info: ReturnType<typeof jobVideoInfo>;
        category: "unreviewed" | "compress" | "protected" | "repair";
        unprobed: boolean;
        bucket: { id: string; label: string; unprobed: boolean };
      }[] = [];

      const rawBuckets = new Map<string, { id: string; label: string; count: number; bytes: number; unprobed: boolean; rawCodec: string }>();
      let legacyCount = 0;
      let legacyBytes = 0;
      let uhdCount = 0;
      let uhdBytes = 0;
      let highBrCount = 0;
      let highBrBytes = 0;
      let largeCount = 0;
      let largeBytes = 0;
      let unprobedCount = 0;
      let unprobedBytes = 0;

      for (const job of jobs) {
        const bytes = job.input_bytes || 0;
        totalLibraryBytes += bytes;
        const decision = ctx.jobDecision(job);
        const category = decision === "compress_balanced" || decision === "compress_compact" ? "compress" : decision;
        counts[category]++;
        maxBytes = Math.max(maxBytes, bytes);
        const vi = jobVideoInfo(job);
        maxBr = Math.max(maxBr, vi.br || 0);
        maxDur = Math.max(maxDur, vi.dur || 0);
        const unprobed = isExploreJobUnprobed(job, vi);
        const bucket = exploreCodecBucketKey(job, vi);

        const prevBucket = rawBuckets.get(bucket.id);
        if (prevBucket) {
          prevBucket.count++;
          prevBucket.bytes += bytes;
        } else {
          rawBuckets.set(bucket.id, { id: bucket.id, label: bucket.label, count: 1, bytes, unprobed, rawCodec: vi.codec });
        }

        if (unprobed) {
          unprobedCount++;
          unprobedBytes += bytes;
        } else {
          if (!isModernCodec(vi.codec)) {
            legacyCount++;
            legacyBytes += bytes;
          }
          if (vi.width >= 3840 || vi.height >= 2160) {
            uhdCount++;
            uhdBytes += bytes;
          }
          if (vi.mbps >= HIGH_BITRATE_MBPS) {
            highBrCount++;
            highBrBytes += bytes;
          }
        }
        if (bytes >= ONE_GIB) {
          largeCount++;
          largeBytes += bytes;
        }

        if (category === "compress") {
          compress.push(job);
          const est = estimateCodecSavingsRange(
            vi.codec,
            bytes,
            decision === "compress_compact" ? "compact" : "balanced",
            unprobed,
          );
          if (est) {
            compressEstLowBytes += est[0];
            compressEstHighBytes += est[1];
          } else if (bytes > 0) {
            compressUnprobedCount++;
          }
        } else if (category === "repair") {
          repair.push(job);
        }

        enriched.push({ job, info: vi, category, unprobed, bucket });
      }

      const probedRaw = [...rawBuckets.values()]
        .filter((b) => !b.unprobed)
        .sort((a, b) => b.bytes - a.bytes || b.count - a.count);
      const pendingRaw = rawBuckets.get("unprobed");
      const maxDirectProbed = pendingRaw ? 4 : 5;
      codecBuckets = [];
      const shareOf = (b: number) => (totalLibraryBytes > 0 ? Math.round((b / totalLibraryBytes) * 100) : 0);
      if (probedRaw.length > maxDirectProbed) {
        const top = probedRaw.slice(0, maxDirectProbed - 1);
        const rest = probedRaw.slice(maxDirectProbed - 1);
        for (const item of top) {
          codecBuckets.push({
            id: item.id,
            label: item.label,
            count: item.count,
            bytes: item.bytes,
            sharePct: shareOf(item.bytes),
            tone: classifyCodecTone(item.rawCodec, false),
            codecKeys: [item.id],
          });
        }
        const restBytes = rest.reduce((s, r) => s + r.bytes, 0);
        const restCount = rest.reduce((s, r) => s + r.count, 0);
        codecBuckets.push({
          id: "__other__",
          label: "Other",
          count: restCount,
          bytes: restBytes,
          sharePct: shareOf(restBytes),
          tone: "other",
          codecKeys: rest.map((r) => r.id),
        });
      } else {
        for (const item of probedRaw) {
          codecBuckets.push({
            id: item.id,
            label: item.label,
            count: item.count,
            bytes: item.bytes,
            sharePct: shareOf(item.bytes),
            tone: classifyCodecTone(item.rawCodec, false),
            codecKeys: [item.id],
          });
        }
      }
      if (pendingRaw) {
        codecBuckets.push({
          id: "unprobed",
          label: "Unprobed",
          count: pendingRaw.count,
          bytes: pendingRaw.bytes,
          sharePct: shareOf(pendingRaw.bytes),
          tone: "pending",
          codecKeys: ["unprobed"],
        });
      }

      const activeBucket = activeCodecBucketId ? codecBuckets.find((b) => b.id === activeCodecBucketId) ?? null : null;
      if (activeCodecBucketId && !activeBucket) {
        activeCodecBucketId = null;
        exploreCodecByQueue.delete(q.id);
      }
      const allowedCodecKeys = activeBucket ? new Set(activeBucket.codecKeys) : null;

      smartChips = [];
      if (legacyCount > 0) smartChips.push({ id: "legacy", label: "Legacy codecs", count: legacyCount, bytes: legacyBytes, title: "Filter to non-HEVC/AV1 probed videos (best compression candidates)" });
      if (uhdCount > 0) smartChips.push({ id: "uhd", label: "4K+", count: uhdCount, bytes: uhdBytes, title: "Filter to videos 3840px wide or 2160p tall and above" });
      if (highBrCount > 0) smartChips.push({ id: "high_bitrate", label: `≥ ${HIGH_BITRATE_MBPS} Mbps`, count: highBrCount, bytes: highBrBytes, title: `Filter to high-bitrate videos (${HIGH_BITRATE_MBPS} Mbps or higher)` });
      if (largeCount > 0) smartChips.push({ id: "large", label: "≥ 1 GB", count: largeCount, bytes: largeBytes, title: "Filter to files 1 GiB or larger" });
      if (unprobedCount > 0) smartChips.push({ id: "unprobed", label: "Unprobed", count: unprobedCount, bytes: unprobedBytes, title: "Filter to files still missing ffprobe metadata" });

      sorted = [];
      filteredBytes = 0;
      filteredSavings = { lowBytes: 0, highBytes: 0, probedBytes: 0, probedCount: 0, unprobedCount: 0 };
      for (const item of enriched) {
        if (exploreFilterMode !== "all" && item.category !== exploreFilterMode) continue;
        if (allowedCodecKeys && !allowedCodecKeys.has(item.bucket.id)) continue;
        if (!matchesExploreSmartFilter(activeSmartFilter, item.job, item.info, item.unprobed)) continue;
        sorted.push({ job: item.job, info: item.info });
        const bytes = item.job.input_bytes || 0;
        filteredBytes += bytes;
        const est = estimateCodecSavingsRange(item.info.codec, bytes, "balanced", item.unprobed);
        if (est) {
          filteredSavings.lowBytes += est[0];
          filteredSavings.highBytes += est[1];
          filteredSavings.probedBytes += bytes;
          filteredSavings.probedCount++;
        } else if (bytes > 0) {
          filteredSavings.unprobedCount++;
        }
      }

      sorted.sort(sortMode === "bitrate"
        ? (a, b) => b.info.br - a.info.br
        : (a, b) => b.job.input_bytes - a.job.input_bytes);
      exploreDataCache = {
        queueId: q.id,
        jobsRef: jobs,
        jobsLen: jobs.length,
        filterMode: exploreFilterMode,
        codecBucketId: activeCodecBucketId,
        smartFilter: activeSmartFilter,
        sortMode,
        decisionsRef: snapshot?.job_decisions,
        protectedRef: snapshot?.protected_sources,
        counts,
        compress,
        repair,
        compressEstLowBytes,
        compressEstHighBytes,
        compressUnprobedCount,
        totalLibraryBytes,
        filteredBytes,
        codecBuckets,
        smartChips,
        filteredSavings,
        sorted,
        maxBytes,
        maxBr,
        maxDur,
      };
    }

    const buildSlice = (start: number, end: number) => {
      if (ctx.getExploreViewMode() === "stats") return [];
      const lo = Math.max(0, Math.min(sorted.length, start));
      const hi = Math.max(lo, Math.min(sorted.length, end));
      const out = [];
      const selectedJobId = ctx.getSelectedJobId();
      for (let i = lo; i < hi; i++) {
        const { job, info } = sorted[i];
        const m = computeMetricBar(job.input_bytes || 0, info.br || 0, info.mbps || 0, info.dur || 0, maxBytes, maxBr, maxDur);
        out.push({
          id: job.id,
          name: jobFileName(job),
          source: job.source_rel_path,
          posterUrl: ctx.jobPosterUrl(job.id),
          decision: ctx.jobDecision(job),
          codec: info.codec,
          resolution: info.res,
          bitrate: info.mbps,
          duration: info.dur,
          bytes: job.input_bytes,
          percent: Math.max(4, Math.round(100 * job.input_bytes / maxBytes)),
          metricPercent: m.percent,
          metricLabel: m.label,
          selected: selectedJobId === job.id,
        });
      }
      return out;
    };

    chromeState.explore = {
      display: exploreViewMode,
      filter: exploreFilterMode,
      sort: sortMode === "bitrate" ? "bitrate" : "largest",
      showPreview: ctx.getShowEncodePreviewCol(),
      metricBar: ctx.getMetricBarMode(),
      counts,
      totalCount: sorted.length,
      selectedId: ctx.getSelectedJobId(),
      totalLibraryBytes,
      filteredBytes,
      codecBuckets,
      activeCodecBucketId,
      smartChips,
      activeSmartFilter,
      filteredSavings,
      changeCodecBucket: (bucketId) => {
        if (ctx.activeQueue()?.id !== q.id) return;
        const cur = exploreCodecByQueue.get(q.id) ?? null;
        if (!bucketId || cur === bucketId) exploreCodecByQueue.delete(q.id);
        else exploreCodecByQueue.set(q.id, bucketId);
        renderExploreView(q, jobs);
      },
      changeSmartFilter: (filter) => {
        if (ctx.activeQueue()?.id !== q.id) return;
        const cur = exploreSmartByQueue.get(q.id) ?? "none";
        if (filter === "none" || cur === filter) exploreSmartByQueue.delete(q.id);
        else exploreSmartByQueue.set(q.id, filter);
        renderExploreView(q, jobs);
      },
      clearSmartFilters: () => {
        if (ctx.activeQueue()?.id !== q.id) return;
        exploreCodecByQueue.delete(q.id);
        exploreSmartByQueue.delete(q.id);
        if (ctx.getExploreFilterMode() !== "all") {
          ctx.setExploreFilterMode("all");
          persistActiveTabFiltersIfChanged(q);
        }
        renderExploreView(q, jobs);
      },
      buildSlice,
      select: (id) => {
        if (ctx.activeQueue()?.id !== q.id) return;
        ctx.setSelectedJobId(id);
        ctx.setSidebarMode("job");
        ctx.setSidebarOpen(true);
        ctx.renderAll();
      },
      tag: async (id, decision) => {
        ctx.setSelectedJobId(id);
        await ctx.setJobDecision({ jobId: id, decision });
      },
      detach: (id) => ctx.removePendingJobs({ jobIds: [id] }),
      changeDisplay: (display) => {
        if (ctx.activeQueue()?.id !== q.id) return;
        ctx.saveCurrentSubtabScroll();
        ctx.setExploreViewMode(display);
        if (display === "list" || display === "gallery") {
          setTablePreference(q.id, "ms_explore_view_mode", display);
        }
        renderExploreView(q, jobs);
        ctx.restoreSubtabScrollIfChanged(q);
      },
      changeFilter: (filter) => {
        if (ctx.activeQueue()?.id !== q.id) return;
        ctx.setExploreFilterMode(filter);
        persistActiveTabFiltersIfChanged(q);
        renderExploreView(q, jobs);
      },
      changeSort: (sort) => {
        if (ctx.activeQueue()?.id !== q.id) return;
        ctx.setSortMode(sort);
        persistActiveTabFiltersIfChanged(q);
        renderExploreView(q, jobs);
      },
      togglePreview: () => {
        if (ctx.activeQueue()?.id !== q.id) return;
        const next = !ctx.getShowEncodePreviewCol();
        ctx.setShowEncodePreviewCol(next);
        setTablePreference(q.id, "ms_encode_preview_col", next ? "1" : "0");
        ctx.triggerBackgroundPosterWarm(q, jobs);
        renderExploreView(q, jobs);
      },
      changeMetricBar: (metric) => {
        if (ctx.activeQueue()?.id !== q.id) return;
        ctx.setMetricBarMode(metric);
        setTablePreference(q.id, "ms_metric_bar_mode", metric);
        renderExploreView(q, jobs);
      },
      rescanning: ctx.rescanningQueues.has(q.id),
      rescan: () => ctx.rescanTabFolders(q),
    };
    if (exploreViewMode === "stats") {
      ctx.renderStatsGraphView(q, sorted.map(({ job }) => job), { mode: "explore", totalUnfiltered: jobs.length });
    } else {
      encodeState.exploreStatsView = null;
    }
    chromeState.forwardReady = exploreViewMode !== "stats" && (compress.length || repair.length) ? {
      compress: compress.length,
      repair: repair.length,
      compressBytes: compress.reduce((sum, job) => sum + job.input_bytes, 0),
      compressEstLowBytes,
      compressEstHighBytes,
      compressUnprobedCount,
      forwardCompress: () => ctx.openForwardModal(compress.map((job) => job.id), "encode", "clips tagged for compression", false),
      forwardRepair: () => ctx.openForwardModal(repair.map((job) => job.id), "repair", "damaged clips for repair", false),
    } : null;
  }

  function computeDualProgressMetrics(q: QueueTab | null, jobs: JobRecord[], prog: JobProgressEvent | null) {
    const batchJobs = (jobs || []).filter(isQueuedJob);
    if (batchJobs.length === 0) return null;

    const doneJobs = batchJobs.filter((j) => ["completed", "below_savings_target"].includes(j.status));
    const completedJobs = batchJobs.filter((j) => j.status === "completed");
    const waitingJobs = batchJobs.filter((j) => ["queued", "ready", "probing"].includes(j.status));
    const failedJobs = batchJobs.filter((j) => j.status === "failed");
    const warnJobs = batchJobs.filter((j) => ["interrupted", "needs_attention", "canceled"].includes(j.status));
    const issueCount = failedJobs.length + warnJobs.length;
    const runningJobs = ctx.getOrderedActiveQueueJobs(q?.id || "", batchJobs);
    const activeJob = runningJobs[0] || null;
    const liveProg = activeJob ? ctx.getJobLiveProgress(activeJob.id, prog) : null;

    let curPct = 0;
    let curTitle = "";
    let curStat = "";
    if (activeJob) {
      if (["verifying", "publishing"].includes(activeJob.status)) {
        curPct = 99;
        curTitle = `${jobFileName(activeJob)} (${statusLabel(activeJob.status)})`;
        curStat = "99%";
      } else {
        const dur = liveProg?.duration_secs || activeJob.probe?.format?.duration_secs || 0;
        const outTime = liveProg?.out_time_secs || 0;
        curPct = encodingProgressPct(outTime, dur);
        const parts = [`${curPct.toFixed(1)}%`];
        if (liveProg?.speed) parts.push(`${liveProg.speed.toFixed(2)}x`);
        if (liveProg?.eta_secs) parts.push(`ETA ${fmtDuration(liveProg.eta_secs)}`);
        curTitle = jobFileName(activeJob);
        curStat = parts.join(" · ");
      }
    } else if (waitingJobs.length > 0) {
      curPct = 0;
      curTitle = `${q?.is_paused ? "Paused · Next" : "Next"}: ${jobFileName(waitingJobs[0])}`;
      curStat = "Waiting";
    } else {
      curPct = 0;
      if (failedJobs.length > 0) {
        curTitle = warnJobs.length > 0
          ? `Finished (${failedJobs.length} failed, ${warnJobs.length} need review)`
          : `Finished (${failedJobs.length} failed)`;
        curStat = "Failed";
      } else if (warnJobs.length > 0) {
        curTitle = `Finished (${warnJobs.length} need review)`;
        curStat = "Review";
      } else {
        curTitle = "All queued videos finished";
        curStat = "Done";
      }
    }

    const totalBytes = batchJobs.reduce((s, j) => s + (j.input_bytes || 0), 0);
    const doneBytes = doneJobs.reduce((s, j) => s + (j.input_bytes || 0), 0);
    const errBytes = failedJobs.reduce((s, j) => s + (j.input_bytes || 0), 0);
    const barWarnJobs = warnJobs.filter((j) => j.status !== "canceled");
    const warnBytes = barWarnJobs.reduce((s, j) => s + (j.input_bytes || 0), 0);
    const activeFracBytes = runningJobs.reduce((sum, rj) => {
      if (["verifying", "publishing"].includes(rj.status)) return sum + (rj.input_bytes || 0) * 0.99;
      const rp = ctx.getJobLiveProgress(rj.id, prog);
      const rDur = rp?.duration_secs || rj.probe?.format?.duration_secs || 0;
      const rPct = rp ? encodingProgressPct(rp.out_time_secs, rDur) : 0;
      return sum + (rj.input_bytes || 0) * (rPct / 100);
    }, 0);
    const totOkPct = totalBytes > 0
      ? Math.min(100, (doneBytes / totalBytes) * 100)
      : (batchJobs.length > 0 ? (doneJobs.length / batchJobs.length) * 100 : 0);
    const totActivePct = totalBytes > 0
      ? Math.min(Math.max(0, 100 - totOkPct), (activeFracBytes / totalBytes) * 100)
      : 0;
    const totPct = Math.min(100, totOkPct + totActivePct);
    const totErrPct = totalBytes > 0
      ? Math.min(Math.max(0, 100 - totOkPct - totActivePct), (errBytes / totalBytes) * 100)
      : (batchJobs.length > 0 ? Math.min(Math.max(0, 100 - totOkPct), (failedJobs.length / batchJobs.length) * 100) : 0);
    const totWarnPct = totPct <= 0
      ? 0
      : totalBytes > 0
        ? Math.min(Math.max(0, 100 - totOkPct - totActivePct - totErrPct), (warnBytes / totalBytes) * 100)
        : (batchJobs.length > 0 ? Math.min(Math.max(0, 100 - totOkPct - totErrPct), (barWarnJobs.length / batchJobs.length) * 100) : 0);
    const totTitle = `${doneJobs.length} / ${batchJobs.length} videos · ${fmtBytes(doneBytes + activeFracBytes)} / ${fmtBytes(totalBytes)}`;
    const totStat = `${totPct.toFixed(1)}%`;

    let summaryText = "";
    if (completedJobs.length > 0) {
      const sumIn = completedJobs.reduce((s, j) => s + (j.input_bytes || 0), 0);
      const sumOut = completedJobs.reduce((s, j) => s + (j.output_bytes || 0), 0);
      if (sumIn > 0 && sumOut > 0) {
        const delta = sumIn - sumOut;
        const pctSaved = Math.round((delta / sumIn) * 100);
        const deltaLabel = delta >= 0
          ? `${pctSaved}% smaller · ${fmtBytes(delta)} saved`
          : `+${Math.abs(pctSaved)}% larger · +${fmtBytes(Math.abs(delta))}`;
        const keptCount = completedJobs.filter((j) => j.cleanup_outcome !== "trashed").length;
        summaryText = `${fmtBytes(sumIn)} → ${fmtBytes(sumOut)} (${deltaLabel}) · ${keptCount} kept`;
      }
    }

    const allCleanDone = !activeJob && waitingJobs.length === 0 && issueCount === 0;
    const curTone = activeJob ? "" : (failedJobs.length > 0 ? "err" : warnJobs.length > 0 ? "warn" : allCleanDone ? "ok" : "");
    return {
      activeJob,
      waitingCount: waitingJobs.length,
      doneCount: doneJobs.length,
      failedCount: failedJobs.length,
      warnCount: warnJobs.length,
      totalCount: batchJobs.length,
      curPct,
      curTone,
      curTitle,
      curStat,
      totPct,
      totOkPct,
      totActivePct,
      totErrPct,
      totWarnPct,
      totTitle,
      totStat,
      summaryText,
    };
  }

  function updateDualProgressBarsDom(q: QueueTab, jobs: JobRecord[], prog: JobProgressEvent | null): void {
    const m = computeDualProgressMetrics(q, jobs, prog);
    if (!m) return;
    encodeState.stripFailedCount = m.failedCount;
    encodeState.stripWarnCount = m.warnCount;
    if (chromeState.encodeStrip) {
      const es = chromeState.encodeStrip;
      es.curPct = m.curPct;
      es.curTone = m.curTone;
      es.curStat = m.activeJob
        ? (["verifying", "publishing"].includes(m.activeJob.status) ? "99%" : `${m.curPct.toFixed(1)}%`)
        : m.curStat;
      es.totOkPct = m.totOkPct;
      es.totActivePct = m.totActivePct;
      es.totErrPct = m.totErrPct;
      es.totWarnPct = m.totWarnPct;
      es.totStat = m.totStat;
    }
  }

  function renderEncodeStrip(q: QueueTab | null, jobs: JobRecord[]): void {
    const snapshot = ctx.getSnapshot();
    if (!q || !snapshot || activeMode(q) !== "encode" || (jobs.length === 0 && !jobs.some(isQueuedJob))) {
      chromeState.encodeStrip = null;
      encodeState.stripFailedCount = 0;
      encodeState.stripWarnCount = 0;
      return;
    }
    const subView = ctx.activeEncodeSubView(q);
    const summary = snapshot.tab_job_summaries?.[q.id];
    const isPaged = Boolean(snapshot.jobs_paged && q.id === snapshot.active_queue_id && summary);
    const videosCount = isPaged && summary ? summary.total_count : jobs.length;
    const allQueued = jobs.filter(isQueuedJob);
    const activeList = allQueued.filter((j) =>
      ["ready", "queued", "probing", "encoding", "verifying", "publishing"].includes(j.status)
    );
    const isEncodingNow = allQueued.find((j) => ["encoding", "verifying", "publishing"].includes(j.status));
    const hasPausedWaiting = Boolean(q.is_paused) && allQueued.some((j) =>
      ["ready", "queued", "interrupted"].includes(j.status)
    );
    const activeProg = snapshot.active_progress && snapshot.active_progress.queue_id === q.id
      ? snapshot.active_progress
      : null;
    const m = computeDualProgressMetrics(q, jobs, activeProg);
    encodeState.stripFailedCount = m?.failedCount ?? 0;
    encodeState.stripWarnCount = m?.warnCount ?? 0;
    const doneCount = allQueued.filter((j) =>
      j.status === "completed" || j.status === "below_savings_target"
    ).length;
    const completedJobs = allQueued.filter((j) => j.status === "completed");
    const reviewCount = completedJobs.filter((j) => j.cleanup_outcome !== "trashed").length;
    let savedLabel = "";
    if (completedJobs.length > 0) {
      const sumIn = completedJobs.reduce((s, j) => s + (j.input_bytes || 0), 0);
      const sumOut = completedJobs.reduce((s, j) => s + (j.output_bytes || 0), 0);
      if (sumIn > 0 && sumOut > 0) {
        const delta = sumIn - sumOut;
        savedLabel = delta >= 0 ? `${fmtBytes(delta)} saved` : `+${fmtBytes(Math.abs(delta))} larger`;
      }
    }
    chromeState.encodeStrip = {
      videosCount,
      queueCount: allQueued.length,
      doneCount,
      activeCount: activeList.length,
      subView,
      isRunning: Boolean(isEncodingNow),
      pauseScheduled: Boolean(q.pause_after_current),
      hasPausedWaiting,
      canStartStoppedQueue: subView === "queue" && !q.is_running && !q.is_paused &&
        allQueued.some(j => j.status === "ready" || j.status === "queued"),
      curPct: m?.curPct ?? 0,
      curTitle: m?.curTitle ?? "",
      curStat: m?.activeJob
        ? (["verifying", "publishing"].includes(m.activeJob.status) ? "99%" : `${m.curPct.toFixed(1)}%`)
        : (m?.curStat ?? "0%"),
      curTone: m?.curTone ?? "",
      totPct: m?.totPct ?? 0,
      totOkPct: m?.totOkPct ?? 0,
      totActivePct: m?.totActivePct ?? 0,
      totErrPct: m?.totErrPct ?? 0,
      totWarnPct: m?.totWarnPct ?? 0,
      totStat: m?.totStat ?? "0.0%",
      savedLabel,
      reviewCount,
      selectVideos: () => {
        if (ctx.activeEncodeSubView(q) === "list") return;
        ctx.setActiveEncodeSubView(q, "list");
        ctx.renderWorkspace();
        ctx.renderActionBar();
        ctx.renderLineageBar();
      },
      selectQueue: () => {
        if (ctx.activeEncodeSubView(q) === "queue") return;
        ctx.setActiveEncodeSubView(q, "queue");
        ctx.renderWorkspace();
        ctx.renderActionBar();
        ctx.renderLineageBar();
      },
      pauseAfter: () => {
        if (isEncodingNow) void ctx.invoke("pause_after_current", { queueId: isEncodingNow.queue_id }).catch((e) => showToast(String(e), "warn"));
      },
      stopAll: () => {
        if (stripStopBusy) return;
        stripStopBusy = true;
        void (async () => {
          try {
            const stopped = await ctx.invoke<number>("stop_all_queue_jobs", { queueId: q.id });
            await ctx.refreshSnapshot();
            showToast(stopped > 0 ? `Stopped ${stopped} queued/active job${stopped === 1 ? "" : "s"}.` : "No active jobs to stop.", "info");
          } catch (e) {
            showToast(String(e), "warn");
          } finally {
            stripStopBusy = false;
          }
        })();
      },
      resumeQueue: () => {
        void ctx.resumeQueueWithConsent(q);
      },
      openReview: () => {
        void ctx.openReviewOriginalsModal(q.id);
      },
    };
  }

  function renderBanners(q: QueueTab, _jobs?: JobRecord[]): void {
    const snapshot = ctx.getSnapshot();
    if (!snapshot) {
      encodeState.waitingBanner = null;
      return;
    }
    const otherRunning = snapshot.queues.find((oq) =>
      oq.id !== q.id && oq.is_running && !oq.is_paused && snapshot.jobs.some((j) => j.queue_id === oq.id && ["encoding", "verifying"].includes(j.status))
    );
    if (q.waiting_reason || (otherRunning && q.is_running && !q.is_paused)) {
      const txt = q.waiting_reason || `Waiting: "${otherRunning?.name ?? ""}" is using the single-encoder engine.`;
      if (dismissedWaitingBannerByTab.get(q.id) === txt) {
        encodeState.waitingBanner = null;
        return;
      }
      encodeState.waitingBanner = {
        text: txt,
        otherQueueName: otherRunning ? otherRunning.name : null,
        jumpToOther: otherRunning ? () => { void ctx.activateQueueTab(otherRunning.id, true); } : null,
        dismiss: () => {
          dismissedWaitingBannerByTab.set(q.id, txt);
          encodeState.waitingBanner = null;
        },
      };
    } else {
      dismissedWaitingBannerByTab.delete(q.id);
      encodeState.waitingBanner = null;
    }
  }

  function closeColFilterPopover(): void {
    encodeState.colFilterPopover = null;
  }

  function serializeActiveTabFilters(): Record<string, unknown> {
    const ef = ctx.encodeFilters;
    const encodeSort = ctx.getEncodeSort();
    return {
      filters: {
        search: ef.search || "",
        searchMode: ef.searchMode || "name",
        searchInvert: Boolean(ef.searchInvert),
        textRules: ef.textRules.map(({ action, target, mode, value }) => ({ action, target, mode, value })),
        textIncludeMatch: ef.textIncludeMatch || "all",
        codec: ef.codec || "all",
        selectedCodecs: Array.from(ef.selectedCodecs || []),
        resOp: ef.resOp || "ge",
        resHeight: Number(ef.resHeight) || 0,
        durOp: ef.durOp || "ge",
        durSecs: Number(ef.durSecs) || 0,
        durUnit: ef.durUnit || "m",
        sizeOp: ef.sizeOp || "ge",
        minMb: Number(ef.minMb) || 0,
        sizeUnit: ef.sizeUnit || "GB",
        bitrateOp: ef.bitrateOp || "ge",
        minMbps: Number(ef.minMbps) || 0,
        target: ef.target || "all",
        status: ef.status || "all",
      },
      sort: { col: encodeSort.col || null, dir: encodeSort.dir || "desc" },
      queuePageFilter: ctx.getQueuePageFilter() || "all",
      queuePageActionableSubFilter: ctx.getQueuePageActionableSubFilter() || "undecided",
      queuePageGroupBySource: ctx.getQueuePageGroupBySource(),
      exploreFilterMode: ctx.getExploreFilterMode() || "all",
      sortMode: ctx.getSortMode() || "manual",
    };
  }

  function resetAllEncodeFilters(): void {
    const ef = ctx.encodeFilters;
    ef.search = "";
    ef.searchMode = "name";
    ef.searchInvert = false;
    ef.textRules = [];
    ef.textIncludeMatch = "all";
    frRuleDraft.value = "";
    ef.codec = "all";
    ef.selectedCodecs.clear();
    ef.resOp = "ge";
    ef.resHeight = 0;
    ef.durOp = "ge";
    ef.durSecs = 0;
    ef.sizeOp = "ge";
    ef.minMb = 0;
    ef.bitrateOp = "ge";
    ef.minMbps = 0;
    ef.target = "all";
    ef.status = "all";
    const inp = ctx.$<HTMLInputElement>("enc-search-input");
    if (inp) inp.value = "";
  }

  function applySavedTabFilters(queueId: string): void {
    if (!queueId || appliedFilterTabId === queueId) return;
    if (appliedFilterTabId) pendingDrafts.set(appliedFilterTabId, { ...frRuleDraft });
    appliedFilterTabId = queueId;
    const persistedTabFilters = ctx.getPersistedTabFilters();
    const saved = persistedTabFilters[queueId] || null;
    resetAllEncodeFilters();
    Object.assign(frRuleDraft, pendingDrafts.get(queueId) ?? { action: "include", target: "any", mode: "text", value: "" });
    ctx.encodeFilters.durUnit = "m";
    ctx.encodeFilters.sizeUnit = "GB";
    ctx.setEncodeSort({ col: null, dir: "desc" });
    ctx.setQueuePageFilter("all");
    ctx.setQueuePageActionableSubFilter("undecided");
    ctx.setQueuePageGroupBySource(false);
    ctx.setExploreFilterMode("all");
    ctx.setSortMode("manual");
    const ef = ctx.encodeFilters;
    if (isRecord(saved)) {
      const f = isRecord(saved.filters) ? saved.filters : {};
      ef.search = typeof f.search === "string" ? f.search : "";
      ef.searchMode = isOneOf(f.searchMode, ["name", "path", "regex"]) ? f.searchMode : "name";
      ef.searchInvert = f.searchInvert === true;
      ef.textRules = Array.isArray(f.textRules)
        ? f.textRules
            .filter((item): item is Record<string, unknown> => isRecord(item) && typeof item.value === "string" && item.value.trim().length > 0)
            .map((item) => ({
              id: `tr_${nextTextRuleSeq++}`,
              action: isOneOf(item.action, ["include", "exclude"]) ? item.action : "include",
              target: isOneOf(item.target, ["any", "name", "path"]) ? item.target : "any",
              mode: isOneOf(item.mode, ["text", "regex"]) ? item.mode : "text",
              value: String(item.value).trim(),
            }))
        : [];
      ef.textIncludeMatch = isOneOf(f.textIncludeMatch, ["all", "any"]) ? f.textIncludeMatch : "all";
      ef.codec = typeof f.codec === "string" ? f.codec : "all";
      ef.selectedCodecs = new Set(Array.isArray(f.selectedCodecs) ? f.selectedCodecs.filter((codec): codec is string => typeof codec === "string") : []);
      ef.resOp = isOneOf(f.resOp, ["ge", "lt"]) ? f.resOp : "ge";
      ef.resHeight = Number.isFinite(Number(f.resHeight)) ? Number(f.resHeight) : 0;
      ef.durOp = isOneOf(f.durOp, ["ge", "lt"]) ? f.durOp : "ge";
      ef.durSecs = Number.isFinite(Number(f.durSecs)) ? Number(f.durSecs) : 0;
      ef.durUnit = isOneOf(f.durUnit, ["s", "m", "h"]) ? f.durUnit : "m";
      ef.sizeOp = isOneOf(f.sizeOp, ["ge", "lt"]) ? f.sizeOp : "ge";
      ef.minMb = Number.isFinite(Number(f.minMb)) ? Number(f.minMb) : 0;
      ef.sizeUnit = typeof f.sizeUnit === "string" ? f.sizeUnit : "GB";
      ef.bitrateOp = isOneOf(f.bitrateOp, ["ge", "lt"]) ? f.bitrateOp : "ge";
      ef.minMbps = Number.isFinite(Number(f.minMbps)) ? Number(f.minMbps) : 0;
      ef.target = typeof f.target === "string" ? f.target : "all";
      ef.status = typeof f.status === "string" ? f.status : "all";
      if (isRecord(saved.sort)) {
        ctx.setEncodeSort({
          col: isOneOf(saved.sort.col, ["file", "codec", "res", "duration", "size", "bitrate", "target", "status"]) ? saved.sort.col : null,
          dir: saved.sort.dir === "asc" ? "asc" : "desc",
        });
      }
      if (saved.queuePageFilter === "undecided" || saved.queuePageFilter === "multi_codec") {
        ctx.setQueuePageFilter("actionable");
        ctx.setQueuePageActionableSubFilter(saved.queuePageFilter);
      } else {
        ctx.setQueuePageFilter(isOneOf(saved.queuePageFilter, ["all", "active", "completed", "actionable", "failed"]) ? saved.queuePageFilter : "all");
      }
      if (isOneOf(saved.queuePageActionableSubFilter, ["undecided", "multi_codec"])) {
        ctx.setQueuePageActionableSubFilter(saved.queuePageActionableSubFilter);
      }
      ctx.setQueuePageGroupBySource(saved.queuePageGroupBySource === true);
      ctx.setExploreFilterMode(isOneOf(saved.exploreFilterMode, ["all", "unreviewed", "compress", "protected", "repair"]) ? saved.exploreFilterMode : "all");
      ctx.setSortMode(isOneOf(saved.sortMode, ["manual", "largest", "bitrate"]) ? saved.sortMode : "manual");
    }
    lastSavedFilterSigByTab.set(queueId, JSON.stringify(serializeActiveTabFilters()));
    const inp = ctx.$<HTMLInputElement>("enc-search-input");
    if (inp) inp.value = ef.search;
  }

  function persistActiveTabFiltersIfChanged(q: QueueTab | null): void {
    if (!q || appliedFilterTabId !== q.id) return;
    const cur = serializeActiveTabFilters();
    const sig = JSON.stringify(cur);
    if (lastSavedFilterSigByTab.get(q.id) === sig) return;
    lastSavedFilterSigByTab.set(q.id, sig);
    const persistedTabFilters = ctx.getPersistedTabFilters();
    persistedTabFilters[q.id] = cur;
    scheduleFilterWrite();
  }

  function forgetTabFilters(id: string) {
    if (appliedFilterTabId === id) appliedFilterTabId = null;
    lastSavedFilterSigByTab.delete(id);
    pendingDrafts.delete(id);
    exploreCodecByQueue.delete(id);
    exploreSmartByQueue.delete(id);
    clearTimeout(encodeSearchTimers.get(id));
    encodeSearchTimers.delete(id);
    encodeSearchRequestSeq.delete(id);
    delete ctx.getPersistedTabFilters()[id];
    scheduleFilterWrite();
  }

  function scheduleFilterWrite() {
    if (saveTabFiltersTimer) clearTimeout(saveTabFiltersTimer);
    saveTabFiltersTimer = setTimeout(() => {
      saveTabFiltersTimer = null;
      // The IPC section is a map of all tabs, not a patch. Serialize it at
      // dispatch, not when the first edit queued a timer or an earlier write.
      pendingFilterWrite = pendingFilterWrite
        .then(() => ctx.invoke("save_ui_filters", {
          section: "tabs", value: structuredClone(ctx.getPersistedTabFilters()),
        }))
        .catch((error) => showToast("Could not save table filters: " + String(error), "warn"));
    }, 180);
  }

  function compileSingleTextRule(rule: TextFilterRule) {
    const raw = rule.value.trim();
    const getHaystack = (j: JobRecord) => {
      if (rule.target === "name") return jobFileName(j);
      if (rule.target === "path") return `${j.source_path || ""} ${j.source_rel_path || ""}`;
      return `${j.source_path || ""} ${j.source_rel_path || ""} ${jobFileName(j)}`;
    };
    if (rule.mode === "regex") {
      try {
        const re = new RegExp(raw, "i");
        return { rule, valid: true, error: null as string | null, test: (j: JobRecord) => re.test(getHaystack(j)) };
      } catch (err) {
        return { rule, valid: false, error: err instanceof Error ? err.message : "Invalid regex", test: (_j: JobRecord) => false };
      }
    }
    const qLower = raw.toLowerCase();
    return { rule, valid: true, error: null as string | null, test: (j: JobRecord) => getHaystack(j).toLowerCase().includes(qLower) };
  }

  function compileEncodeSearchMatcher(): CompiledSearchMatcher {
    const ef = ctx.encodeFilters;
    const compiledRules = ef.textRules.map(compileSingleTextRule);
    const ruleErrors = new Map<string, string>();
    for (const cr of compiledRules) {
      if (!cr.valid && cr.error) ruleErrors.set(cr.rule.id, cr.error);
    }
    const includeRules = compiledRules.filter((cr) => cr.valid && cr.rule.action === "include");
    const excludeRules = compiledRules.filter((cr) => cr.valid && cr.rule.action === "exclude");
    const includeAny = ef.textIncludeMatch === "any";
    const testTextRules = (j: JobRecord) => {
      for (const cr of excludeRules) {
        if (cr.test(j)) return false;
      }
      if (includeRules.length > 0) {
        return includeAny
          ? includeRules.some((cr) => cr.test(j))
          : includeRules.every((cr) => cr.test(j));
      }
      return true;
    };

    const raw = ef.search.trim();
    if (!raw) {
      return { active: false, valid: true, error: null, ruleErrors, hasTextRules: compiledRules.length > 0, test: () => true, testTextRules };
    }
    const mode = ef.searchMode || "name";
    const inv = !!ef.searchInvert;
    if (mode === "regex") {
      try {
        const re = new RegExp(raw, "i");
        return {
          active: true,
          valid: true,
          error: null,
          ruleErrors,
          hasTextRules: compiledRules.length > 0,
          test: (j: JobRecord) => {
            const hay = `${j.source_path || ""} ${j.source_rel_path || ""} ${jobFileName(j)}`;
            const matched = re.test(hay);
            return inv ? !matched : matched;
          },
          testTextRules,
        };
      } catch (err) {
        return { active: true, valid: false, error: err instanceof Error ? err.message : "Invalid regex", ruleErrors, hasTextRules: compiledRules.length > 0, test: () => false, testTextRules };
      }
    }
    const qLower = raw.toLowerCase();
    return {
      active: true,
      valid: true,
      error: null,
      ruleErrors,
      hasTextRules: compiledRules.length > 0,
      test: (j: JobRecord) => {
        const hay = mode === "path"
          ? `${j.source_path || ""} ${j.source_rel_path || ""}`.toLowerCase()
          : jobFileName(j).toLowerCase();
        const matched = hay.includes(qLower);
        return inv ? !matched : matched;
      },
      testTextRules,
    };
  }

  function encodeFilterColumnMatch(j: JobRecord, searchMatcher: CompiledSearchMatcher | null = null): boolean {
    const ef = ctx.encodeFilters;
    const info = jobVideoInfo(j);
    const sm = searchMatcher || compileEncodeSearchMatcher();
    if (sm.active && !sm.test(j)) return false;
    if (sm.hasTextRules && !sm.testTextRules(j)) return false;
    const codec = (info.codec || "").toUpperCase();
    if (ef.selectedCodecs.size > 0) {
      const canon = canonicalCodecLabel(j);
      if (!canon || !ef.selectedCodecs.has(canon)) return false;
    } else {
      if (ef.codec === "non_modern" && (!j.probe || isModernCodec(codec))) return false;
      if (ef.codec === "only_h264" && !["H264", "AVC", "AVC1"].includes(codec)) return false;
      if (ef.codec === "only_legacy" && (isModernCodec(codec) || ["H264", "AVC", "AVC1", "VIDEO", "STATS…"].includes(codec))) return false;
      if (ef.codec === "modern_only" && !isModernCodec(codec)) return false;
    }

    const h = info.v?.height || 0;
    const w = info.v?.width || 0;
    if (ef.resHeight > 0) {
      if (h === 0 && w === 0) return false;
      const effH = Math.max(Math.min(w, h), Math.round(Math.max(w, h) * 9 / 16));
      if (ef.resOp === "lt") {
        if (effH >= ef.resHeight) return false;
      } else if (effH < ef.resHeight) {
        return false;
      }
    }

    const dur = info.dur || 0;
    if (ef.durSecs > 0) {
      if (dur <= 0) return false;
      if (ef.durOp === "lt") {
        if (dur >= ef.durSecs) return false;
      } else if (dur < ef.durSecs) {
        return false;
      }
    }

    if (ef.minMb > 0) {
      const threshBytes = ef.minMb * 1024 * 1024;
      const sz = j.input_bytes || 0;
      if (ef.sizeOp === "lt") {
        if (sz >= threshBytes) return false;
      } else if (sz < threshBytes) {
        return false;
      }
    }

    if (ef.minMbps > 0) {
      const mbpsVal = info.mbps || 0;
      if (mbpsVal <= 0) return false;
      if (ef.bitrateOp === "lt") {
        if (mbpsVal >= ef.minMbps) return false;
      } else if (mbpsVal < ef.minMbps) {
        return false;
      }
    }

    if (ef.status === "listed" && !(!isQueuedJob(j) && j.status === "listed")) return false;
    if (ef.status === "selected" && !(isEncodeSelectableJob(j) && ctx.checkedJobIds.has(j.id))) return false;
    if (ef.status === "ready" && !["queued", "ready"].includes(j.status)) return false;
    if (ef.status === "completed" && j.status !== "completed") return false;
    if (ef.status === "needs_attention" && j.status !== "needs_attention") return false;
    if (ef.status === "failed" && !["failed", "interrupted"].includes(j.status)) return false;

    return true;
  }

  function filterEncodeJobs(jobs: JobRecord[]): JobRecord[] {
    const sm = compileEncodeSearchMatcher();
    return jobs.filter((job) => encodeFilterColumnMatch(job, sm));
  }

  function pruneFilteredOutCheckedJobs(
    q: QueueTab | null,
    allJobs: JobRecord[],
    visibleJobs?: JobRecord[],
  ): boolean {
    if (!q || ctx.checkedJobIds.size === 0 || allJobs.length === 0) return false;
    const visible = visibleJobs ?? filterEncodeJobs(allJobs);
    const visibleSelectableIds = new Set<string>();
    for (const j of visible) {
      if (isEncodeSelectableJob(j)) visibleSelectableIds.add(j.id);
    }
    const snapshot = ctx.getSnapshot();
    const summary = snapshot?.tab_job_summaries?.[q.id] ?? null;
    const isComplete = !summary || allJobs.length >= summary.total_count;
    const loadedIds = isComplete ? null : new Set(allJobs.map((j) => j.id));
    let pruned = false;
    for (const id of Array.from(ctx.checkedJobIds)) {
      if (!visibleSelectableIds.has(id) && (isComplete || loadedIds!.has(id))) {
        ctx.checkedJobIds.delete(id);
        pruned = true;
      }
    }
    if (pruned) {
      const lastChecked = ctx.getLastCheckedJobId();
      if (lastChecked && !ctx.checkedJobIds.has(lastChecked)) {
        ctx.setLastCheckedJobId(null);
      }
      ctx.persistCheckedJobsForQueue(q.id);
    }
    return pruned;
  }

  function sortEncodeJobs(list: JobRecord[]): JobRecord[] {
    const encodeSort = ctx.getEncodeSort();
    if (!encodeSort.col) return list;
    const mul = encodeSort.dir === "asc" ? 1 : -1;
    const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });
    const cmpText = (a: string, b: string) => collator.compare(a, b) * mul;
    const cmpNum = (a: number, b: number) => (a - b) * mul;
    return list.sort((a, b) => {
      const ia = jobVideoInfo(a);
      const ib = jobVideoInfo(b);
      switch (encodeSort.col) {
        case "file":
          return cmpText(jobFileName(a), jobFileName(b));
        case "codec":
          return cmpText(ia.codec || "", ib.codec || "");
        case "res": {
          const pxA = (ia.v?.width || 0) * (ia.v?.height || 0);
          const pxB = (ib.v?.width || 0) * (ib.v?.height || 0);
          return cmpNum(pxA, pxB);
        }
        case "duration":
          return cmpNum(ia.dur || 0, ib.dur || 0);
        case "size":
          return cmpNum(a.input_bytes || 0, b.input_bytes || 0);
        case "bitrate":
          return cmpNum(ia.br || 0, ib.br || 0);
        case "target": {
          const ta = a.recipe.family === "remux" ? `remux ${a.recipe.container}` : `${a.recipe.codec} ${a.recipe.crf}`;
          const tb = b.recipe.family === "remux" ? `remux ${b.recipe.container}` : `${b.recipe.codec} ${b.recipe.crf}`;
          return cmpText(ta, tb);
        }
        case "status":
          return cmpText(a.status || "", b.status || "");
        default:
          return 0;
      }
    });
  }

  function syncEncodeFilterControls(searchMatcher: CompiledSearchMatcher | null = null): void {
    const ef = ctx.encodeFilters;
    const sm = searchMatcher || compileEncodeSearchMatcher();
    const inp = ctx.$<HTMLInputElement>("enc-search-input");
    if (inp) {
      if (document.activeElement !== inp) inp.value = ef.search;
      const ph: Record<string, string> = {
        name: "Search file name…",
        path: "Search full file path…",
        regex: "Regex pattern (e.g. s01e\\d+.*1080p)…",
      };
      inp.placeholder = ph[ef.searchMode] || ph.name;
      inp.classList.toggle("has-error", !sm.valid);
      inp.title = sm.error ? `Invalid regex: ${sm.error}` : "";
    }
    ctx.$("enc-search-mode-seg")?.querySelectorAll("[data-search-mode]").forEach((b) => {
      const selected = b.getAttribute("data-search-mode") === ef.searchMode;
      b.classList.toggle("active", selected);
      b.setAttribute("aria-pressed", String(selected));
    });

    const chips: { key: string; col: string; label: string; tone?: "exclude" | "error" }[] = [];
    if (ef.search.trim()) {
      const modeLbl = ef.searchMode === "path" ? "Path" : ef.searchMode === "regex" ? "Regex" : "Name";
      const opLbl = ef.searchInvert ? " ≠ " : ": ";
      const errTag = !sm.valid ? " (invalid regex)" : "";
      chips.push({ key: "search", col: "file", label: `${modeLbl}${opLbl}"${ef.search.trim()}"${errTag}` });
    }
    for (const r of ef.textRules) {
      const scopeLbl = r.target === "path" ? "Path" : r.target === "name" ? "Name" : "Text";
      const prefix = r.action === "exclude" ? "Exclude" : "Include";
      const valTxt = r.mode === "regex" ? `/${r.value}/` : `"${r.value}"`;
      const hasErr = sm.ruleErrors?.has(r.id);
      chips.push({
        key: `textRule:${r.id}`,
        col: "textRule",
        label: `${prefix} ${scopeLbl}: ${valTxt}${hasErr ? " (invalid regex)" : ""}`,
        tone: hasErr ? "error" : r.action === "exclude" ? "exclude" : undefined,
      });
    }
    if (ef.selectedCodecs.size > 0) {
      chips.push({ key: "selectedCodecs", col: "codec", label: `Codec: ${Array.from(ef.selectedCodecs).join(", ")}` });
    } else if (ef.codec !== "all") {
      const m: Record<string, string> = { non_modern: "Exclude HEVC & AV1", only_h264: "Only H.264", only_legacy: "Only Legacy", modern_only: "HEVC / AV1 only" };
      chips.push({ key: "codec", col: "codec", label: `Codec: ${m[ef.codec] || ef.codec}` });
    }
    if (ef.resHeight > 0) {
      chips.push({ key: "resHeight", col: "res", label: `Res: ${formatResFilterLabel(ef.resOp, ef.resHeight)}` });
    }
    if (ef.durSecs > 0) {
      chips.push({ key: "durSecs", col: "duration", label: `Duration: ${formatDurFilterLabel(ef.durOp, ef.durSecs)}` });
    }
    if (ef.minMb > 0) {
      chips.push({ key: "minMb", col: "size", label: `Size: ${formatMinSizeLabel(ef.minMb, ef.sizeOp)}` });
    }
    if (ef.minMbps > 0) {
      chips.push({ key: "minMbps", col: "bitrate", label: `Bitrate: ${formatBitrateFilterLabel(ef.bitrateOp, ef.minMbps)}` });
    }
    if (ef.status !== "all") {
      const m: Record<string, string> = { listed: "Not Yet Queued", selected: "Checked", ready: "In Queue", completed: "Completed", needs_attention: "Needs Attention", failed: "Failed / Interrupted" };
      chips.push({ key: "status", col: "status", label: `Status: ${m[ef.status] || ef.status}` });
    }

    encodeState.activeChips = chips;
    encodeState.onEditChip = (col, anchor) => {
      if (col === "textRule") {
        closeColFilterPopover();
        if (!ctx.getFilterDrawerOpen()) {
          ctx.setFilterDrawerOpen(true);
          syncEncodeFilterControls();
          renderFilterRulesDrawer();
        }
        requestAnimationFrame(() => ctx.$("fr-rule-val")?.focus());
        return;
      }
      if (encodeState.colFilterPopover?.sourceTag === `chip:${col}`) {
        closeColFilterPopover();
        return;
      }
      openColFilterPopover(col, anchor, `chip:${col}`);
    };
    encodeState.onClearChip = (k) => {
      closeColFilterPopover();
      if (k === "search") {
        ef.search = "";
        ef.searchInvert = false;
      } else if (k.startsWith("textRule:")) {
        const rid = k.slice("textRule:".length);
        ef.textRules = ef.textRules.filter((r) => r.id !== rid);
      } else if (k === "selectedCodecs") {
        ef.selectedCodecs.clear();
      } else if (k === "resHeight") {
        ef.resHeight = 0;
      } else if (k === "durSecs") {
        ef.durSecs = 0;
      } else if (k === "minMb") {
        ef.minMb = 0;
      } else if (k === "minMbps") {
        ef.minMbps = 0;
      } else if (k === "codec") {
        ef.codec = "all";
      } else if (k === "target") {
        ef.target = "all";
      } else if (k === "status") {
        ef.status = "all";
      }
      renderQueueList(ctx.activeQueue(), ctx.activeQueueJobs());
      ctx.renderActionBar();
    };
    encodeState.onClearAllChips = () => {
      closeColFilterPopover();
      resetAllEncodeFilters();
      renderQueueList(ctx.activeQueue(), ctx.activeQueueJobs());
      ctx.renderActionBar();
    };

    const moreBtn = ctx.$("btn-more-filters");
    if (moreBtn) {
      const nonSearchCount = chips.filter((c) => c.key !== "search").length;
      const lbl = ctx.$("lbl-more-filters");
      if (lbl) lbl.textContent = nonSearchCount > 0 ? `Filters (${nonSearchCount})` : "Filters";
      else moreBtn.textContent = nonSearchCount > 0 ? `Filters (${nonSearchCount})` : "Filters";
      moreBtn.classList.toggle("active", ctx.getFilterDrawerOpen() || nonSearchCount > 0);
    }
    const resetSortBtn = ctx.$("btn-reset-col-sort");
    if (resetSortBtn) resetSortBtn.classList.toggle("hidden", !ctx.getEncodeSort().col);
    const encodeViewMode = ctx.getEncodeViewMode();
    const listBtn = ctx.$("btn-enc-view-list");
    const galBtn = ctx.$("btn-enc-view-gallery");
    if (listBtn && galBtn) {
      listBtn.classList.toggle("active", encodeViewMode === "list");
      listBtn.setAttribute("aria-pressed", String(encodeViewMode === "list"));
      galBtn.classList.toggle("active", encodeViewMode === "gallery");
      galBtn.setAttribute("aria-pressed", String(encodeViewMode === "gallery"));
    }

    const barWrap = ctx.$("lbl-enc-metric-bar");
    if (barWrap) {
      const metricBarMode = ctx.getMetricBarMode();
      barWrap.classList.toggle("hidden", encodeViewMode !== "gallery");
      const barLabels: Record<string, string> = { size: "Size", bitrate: "Bitrate", duration: "Duration", off: "Off" };
      const barTrigger = ctx.$("btn-enc-metric-bar");
      if (barTrigger) barTrigger.title = `Progress bar: ${barLabels[metricBarMode] ?? "Size"}`;
      barWrap.querySelectorAll<SVGElement>("[data-bar-icon]").forEach((svg) => {
        svg.classList.toggle("hidden", svg.getAttribute("data-bar-icon") !== metricBarMode);
      });
      barWrap.querySelectorAll<HTMLButtonElement>("[data-enc-metric-bar]").forEach((btn) => {
        const on = btn.getAttribute("data-enc-metric-bar") === metricBarMode;
        btn.classList.toggle("active", on);
        btn.setAttribute("aria-checked", String(on));
      });
    }
  }

  function renderFilterRulesDrawer(allJobs: JobRecord[] = ctx.activeQueueJobs(), matchedJobs: JobRecord[] | null = null): void {
    if (!ctx.getFilterDrawerOpen()) {
      encodeState.filterDrawer = null;
      return;
    }

    const ef = ctx.encodeFilters;
    const sm = compileEncodeSearchMatcher();
    const matched = matchedJobs || allJobs.filter((j) => encodeFilterColumnMatch(j, sm));
    const selectableMatches = matched.filter(isEncodeSelectableJob);
    const matchBytes = selectableMatches.reduce((a, b) => a + (b.input_bytes || 0), 0);

    const codecCounts = new Map<string, number>([["H.264", 0], ["AV1", 0], ["HEVC", 0], ["ProRes", 0]]);
    for (const j of allJobs) {
      const c = canonicalCodecLabel(j);
      if (!c) continue;
      codecCounts.set(c, (codecCounts.get(c) || 0) + 1);
    }
    const codecEntries = Array.from(codecCounts.entries())
      .filter(([name, cnt]) => cnt > 0 || ["H.264", "AV1", "HEVC", "ProRes"].includes(name))
      .map(([name, count]) => ({ name, count, active: ef.selectedCodecs.has(name) }));

    const bestSavingsActive = ef.codec === "non_modern" && ef.selectedCodecs.size === 0 && ef.sizeOp === "ge" && ef.minMb === 1024;
    const exclModernActive = ef.codec === "non_modern" && ef.selectedCodecs.size === 0;
    const bitrate20Active = ef.bitrateOp === "ge" && ef.minMbps === 20;
    const modernOnlyActive = ef.codec === "modern_only" && ef.selectedCodecs.size === 0;

    const includeCount = ef.textRules.filter((r) => r.action === "include").length;
    const ruleTargetLabel = frRuleDraft.target === "path" ? "Path" : frRuleDraft.target === "name" ? "File Name" : "Path & Name";
    const rulePlaceholder = frRuleDraft.mode === "regex"
      ? `${frRuleDraft.action === "exclude" ? "Exclude" : "Include"} regex pattern (e.g. sample|trailer)…`
      : frRuleDraft.target === "path"
        ? `${frRuleDraft.action === "exclude" ? "Exclude" : "Include"} folder or path text (e.g. /Archive/)…`
        : frRuleDraft.target === "name"
          ? `${frRuleDraft.action === "exclude" ? "Exclude" : "Include"} text in file name (e.g. 1080p, sample)…`
          : `${frRuleDraft.action === "exclude" ? "Exclude" : "Include"} path or text in video (Enter to add)…`;

    const sizeUnit: "GB" | "MB" = ef.sizeUnit === "MB" ? "MB" : "GB";
    const sizeValStr = ef.minMb > 0
      ? String(+(ef.minMb / (sizeUnit === "GB" ? 1024 : 1)).toFixed(2))
      : "";
    const mbpsValStr = ef.minMbps > 0 ? String(+Number(ef.minMbps).toFixed(1)) : "";
    const resValStr = ef.resHeight > 0 ? String(ef.resHeight) : "";
    const durUnit: "s" | "m" | "h" = ["s", "m", "h"].includes(ef.durUnit) ? ef.durUnit : "m";
    const durMult = durUnit === "h" ? 3600 : durUnit === "s" ? 1 : 60;
    const durValStr = ef.durSecs > 0 ? String(+(ef.durSecs / durMult).toFixed(2)) : "";

    const statusEntries = ([
      ["all", "All", allJobs.length],
      ["listed", "Ready", allJobs.filter((j) => !isQueuedJob(j) && j.status === "listed").length],
      ["selected", "Selected", allJobs.filter((j) => isEncodeSelectableJob(j) && ctx.checkedJobIds.has(j.id)).length],
      ["ready", "In Queue", allJobs.filter((j) => ["queued", "ready"].includes(j.status)).length],
      ["completed", "Completed", allJobs.filter((j) => j.status === "completed").length],
      ["needs_attention", "Needs Attention", allJobs.filter((j) => j.status === "needs_attention").length],
      ["failed", "Failed / Interrupted", allJobs.filter((j) => ["failed", "interrupted"].includes(j.status)).length],
    ] as [string, string, number][])
      .filter(([val, , cnt]) => val === "all" || cnt > 0 || ef.status === val)
      .map(([value, label, count]) => ({ value, label, count, active: ef.status === value }));

    const refreshAll = () => {
      const q = ctx.activeQueue();
      const jobs = ctx.activeQueueJobs();
      renderQueueList(q, jobs);
      ctx.renderActionBar();
    };

    encodeState.filterDrawer = {
      open: true,
      bestSavingsActive,
      exclModernActive,
      bitrate20Active,
      modernOnlyActive,
      includeCount,
      textIncludeMatch: ef.textIncludeMatch,
      draftAction: frRuleDraft.action,
      draftTarget: frRuleDraft.target,
      draftMode: frRuleDraft.mode,
      draftValue: frRuleDraft.value,
      ruleTargetLabel,
      rulePlaceholder,
      textRules: ef.textRules.map((r) => ({
        id: r.id,
        action: r.action,
        scopeText: r.target === "path" ? "Path" : r.target === "name" ? "Name" : "Path & Name",
        valueText: r.mode === "regex" ? `/${r.value}/` : `"${r.value}"`,
        error: sm.ruleErrors?.get(r.id) ?? null,
      })),
      codecAnyActive: ef.selectedCodecs.size === 0 && ef.codec === "all",
      codecEntries,
      statusEntries,
      sizeOp: ef.sizeOp,
      sizeValStr,
      sizeUnit,
      minMb: ef.minMb,
      bitrateOp: ef.bitrateOp,
      mbpsValStr,
      minMbps: ef.minMbps,
      resOp: ef.resOp,
      resValStr,
      resHeight: ef.resHeight,
      durOp: ef.durOp,
      durValStr,
      durUnit,
      durSecs: ef.durSecs,
      selectableMatchCount: selectableMatches.length,
      totalMatchCount: matched.length,
      matchBytesLabel: fmtBytes(matchBytes),
      onClose: () => {
        ctx.setFilterDrawerOpen(false);
        encodeState.filterDrawer = null;
        syncEncodeFilterControls();
      },
      onClearAll: () => {
        resetAllEncodeFilters();
        refreshAll();
      },
      onSmartPreset: (k) => {
        ef.selectedCodecs.clear();
        if (k === "best_savings") {
          if (bestSavingsActive) {
            ef.codec = "all";
            ef.minMb = 0;
          } else {
            ef.codec = "non_modern";
            ef.sizeOp = "ge";
            ef.minMb = 1024;
          }
        } else if (k === "non_modern") {
          ef.codec = exclModernActive ? "all" : "non_modern";
        } else if (k === "bitrate_20") {
          ef.minMbps = bitrate20Active ? 0 : 20;
          ef.bitrateOp = "ge";
        } else if (k === "modern_only") {
          ef.codec = modernOnlyActive ? "all" : "modern_only";
        }
        refreshAll();
      },
      onToggleDraftAction: () => {
        frRuleDraft.action = frRuleDraft.action === "include" ? "exclude" : "include";
        renderFilterRulesDrawer();
      },
      onCycleDraftTarget: () => {
        const order: ("any" | "path" | "name")[] = ["any", "path", "name"];
        frRuleDraft.target = order[(order.indexOf(frRuleDraft.target) + 1) % order.length];
        renderFilterRulesDrawer();
      },
      onToggleDraftRegex: () => {
        frRuleDraft.mode = frRuleDraft.mode === "regex" ? "text" : "regex";
        renderFilterRulesDrawer();
      },
      onDraftValueInput: (value) => {
        frRuleDraft.value = value;
        if (encodeState.filterDrawer) encodeState.filterDrawer.draftValue = value;
      },
      onAddTextRule: () => {
        const val = frRuleDraft.value.trim();
        if (!val) return;
        const dup = ef.textRules.some((r) =>
          r.action === frRuleDraft.action && r.target === frRuleDraft.target && r.mode === frRuleDraft.mode && r.value.toLowerCase() === val.toLowerCase()
        );
        if (!dup) {
          ef.textRules.push({
            id: `tr_${nextTextRuleSeq++}`,
            action: frRuleDraft.action,
            target: frRuleDraft.target,
            mode: frRuleDraft.mode,
            value: val,
          });
        }
        frRuleDraft.value = "";
        refreshAll();
      },
      onSetIncludeMatch: (m) => {
        ef.textIncludeMatch = m;
        refreshAll();
      },
      onFlipTextRule: (rid) => {
        const rule = ef.textRules.find((r) => r.id === rid);
        if (rule) {
          rule.action = rule.action === "include" ? "exclude" : "include";
          refreshAll();
        }
      },
      onDeleteTextRule: (rid) => {
        ef.textRules = ef.textRules.filter((r) => r.id !== rid);
        refreshAll();
      },
      onCodecQuick: (mode) => {
        ef.selectedCodecs.clear();
        ef.codec = mode === "non_modern" ? "non_modern" : "all";
        refreshAll();
      },
      onToggleCodec: (c) => {
        ef.codec = "all";
        if (ef.selectedCodecs.has(c)) ef.selectedCodecs.delete(c);
        else ef.selectedCodecs.add(c);
        refreshAll();
      },
      onSelectStatus: (st) => {
        ef.status = ef.status === st && st !== "all" ? "all" : st;
        refreshAll();
      },
      onToggleSizeOp: () => {
        ef.sizeOp = ef.sizeOp === "lt" ? "ge" : "lt";
        refreshAll();
      },
      onToggleSizeUnit: (currentInput) => {
        ef.sizeUnit = ef.sizeUnit === "GB" ? "MB" : "GB";
        const val = parseFloat(currentInput || "");
        if (Number.isFinite(val) && val > 0) {
          ef.minMb = val * (ef.sizeUnit === "GB" ? 1024 : 1);
        }
        refreshAll();
      },
      onSizeInput: (raw) => {
        const val = parseFloat(raw);
        ef.minMb = Number.isFinite(val) && val > 0 ? val * (ef.sizeUnit === "GB" ? 1024 : 1) : 0;
        refreshAll();
      },
      onSizePreset: (v) => {
        ef.minMb = v;
        if (v >= 1024) ef.sizeUnit = "GB";
        else if (v > 0) ef.sizeUnit = "MB";
        refreshAll();
      },
      onToggleBitrateOp: () => {
        ef.bitrateOp = ef.bitrateOp === "lt" ? "ge" : "lt";
        refreshAll();
      },
      onBitrateInput: (raw) => {
        const val = parseFloat(raw);
        ef.minMbps = Number.isFinite(val) && val > 0 ? val : 0;
        refreshAll();
      },
      onBitratePreset: (v) => {
        ef.minMbps = v;
        refreshAll();
      },
      onToggleResOp: () => {
        ef.resOp = ef.resOp === "lt" ? "ge" : "lt";
        refreshAll();
      },
      onResInput: (raw) => {
        const val = parseFloat(raw);
        ef.resHeight = Number.isFinite(val) && val > 0 ? Math.round(val) : 0;
        refreshAll();
      },
      onResPreset: (v) => {
        ef.resHeight = v;
        refreshAll();
      },
      onToggleDurOp: () => {
        ef.durOp = ef.durOp === "lt" ? "ge" : "lt";
        refreshAll();
      },
      onToggleDurUnit: (currentInput) => {
        const order: EncodeFilters["durUnit"][] = ["m", "h", "s"];
        ef.durUnit = order[(order.indexOf(ef.durUnit) + 1) % order.length];
        const mult = ef.durUnit === "h" ? 3600 : ef.durUnit === "s" ? 1 : 60;
        const val = parseFloat(currentInput || "");
        if (Number.isFinite(val) && val > 0) {
          ef.durSecs = val * mult;
        }
        refreshAll();
      },
      onDurInput: (raw) => {
        const val = parseFloat(raw);
        const mult = ef.durUnit === "h" ? 3600 : ef.durUnit === "s" ? 1 : 60;
        ef.durSecs = Number.isFinite(val) && val > 0 ? val * mult : 0;
        refreshAll();
      },
      onDurPreset: (v) => {
        ef.durSecs = v;
        if (v >= 3600) ef.durUnit = "h";
        else if (v > 0) ef.durUnit = "m";
        refreshAll();
      },
      onDeselectMatches: () => {
        selectableMatches.forEach((j) => ctx.checkedJobIds.delete(j.id));
        refreshAll();
        ctx.renderSidebar();
      },
      onAddMatches: () => {
        selectableMatches.forEach((j) => ctx.checkedJobIds.add(j.id));
        refreshAll();
        ctx.renderSidebar();
      },
      onSelectMatches: () => {
        ctx.checkedJobIds.clear();
        selectableMatches.forEach((j) => ctx.checkedJobIds.add(j.id));
        refreshAll();
        ctx.renderSidebar();
      },
    };
  }

  function openColFilterPopover(colKey: string, anchorEl: HTMLElement, sourceTag = `col:${colKey}`): void {
    const ef = ctx.encodeFilters;
    const rect = anchorEl.getBoundingClientRect();
    const anchorLeft = rect.left;
    const anchorBottom = rect.bottom;
    const refreshList = () => {
      renderQueueList(ctx.activeQueue(), ctx.activeQueueJobs());
      ctx.renderActionBar();
    };

    if (colKey === "file") {
      const buildSearch = (): ColFilterPopoverView => {
        const sm = compileEncodeSearchMatcher();
        return {
          kind: "search",
          colKey,
          sourceTag,
          title: "Filter by Name",
          anchorLeft,
          anchorBottom,
          search: ef.search,
          searchMode: ef.searchMode,
          searchInvert: ef.searchInvert,
          valid: sm.valid,
          error: sm.error,
          onSearchInput: (val) => {
            ef.search = val;
            encodeState.colFilterPopover = buildSearch();
            renderQueueList(ctx.activeQueue(), ctx.activeQueueJobs());
          },
          onSearchMode: (mode) => {
            ef.searchMode = mode;
            encodeState.colFilterPopover = buildSearch();
            renderQueueList(ctx.activeQueue(), ctx.activeQueueJobs());
          },
          onSearchInvert: (checked) => {
            ef.searchInvert = checked;
            encodeState.colFilterPopover = buildSearch();
            renderQueueList(ctx.activeQueue(), ctx.activeQueueJobs());
          },
          onClose: closeColFilterPopover,
        };
      };
      encodeState.colFilterPopover = buildSearch();
      return;
    }

    if (colKey === "res") {
      const buildRes = (): ColFilterPopoverView => ({
        kind: "res_slider",
        colKey,
        sourceTag,
        title: "Filter Resolution",
        anchorLeft,
        anchorBottom,
        resOp: ef.resOp,
        resHeight: ef.resHeight,
        readout: formatResFilterLabel(ef.resOp, ef.resHeight),
        onOp: (op) => {
          ef.resOp = op;
          encodeState.colFilterPopover = buildRes();
          refreshList();
        },
        onHeight: (h) => {
          ef.resHeight = h;
          encodeState.colFilterPopover = buildRes();
          refreshList();
        },
        onClose: closeColFilterPopover,
      });
      encodeState.colFilterPopover = buildRes();
      return;
    }

    if (colKey === "duration" || colKey === "size" || colKey === "bitrate") {
      const numericSpecs = {
        duration: {
          title: "Filter Duration",
          opField: "durOp" as const,
          valField: "durSecs" as const,
          options: [[0, "Any Duration"], [60, "1 min"], [300, "5 min"], [900, "15 min"], [3600, "1 hour"]] as Array<[number, string]>,
          units: [["s", "sec", 1], ["m", "min", 60], ["h", "hr", 3600]] as Array<[string, string, number]>,
          placeholder: "e.g. 12",
        },
        size: {
          title: "Filter File Size",
          opField: "sizeOp" as const,
          valField: "minMb" as const,
          options: [[0, "Any Size"], [100, "100 MB"], [500, "500 MB"], [1024, "1 GB"], [2048, "2 GB"], [5120, "5 GB"]] as Array<[number, string]>,
          units: [["MB", "MB", 1], ["GB", "GB", 1024]] as Array<[string, string, number]>,
          placeholder: "e.g. 250",
        },
        bitrate: {
          title: "Filter Bitrate",
          opField: "bitrateOp" as const,
          valField: "minMbps" as const,
          options: [[0, "Any Bitrate"], [5, "5 Mbps"], [10, "10 Mbps"], [20, "20 Mbps"], [50, "50 Mbps"]] as Array<[number, string]>,
          units: [["Mbps", "Mbps", 1]] as Array<[string, string, number]>,
          placeholder: "e.g. 8.5",
        },
      };
      const cfg = numericSpecs[colKey];
      const curRaw = ef[cfg.valField] || 0;
      let picked = cfg.units[0];
      if (curRaw > 0) {
        for (let i = cfg.units.length - 1; i >= 0; i--) {
          if (curRaw >= cfg.units[i][2]) { picked = cfg.units[i]; break; }
        }
      }
      const initialInput = curRaw > 0 ? String(+(curRaw / picked[2]).toFixed(2)) : "";
      const initialUnit = picked[0];

      const buildNumeric = (): ColFilterPopoverView => ({
        kind: "numeric_custom",
        colKey,
        sourceTag,
        title: cfg.title,
        anchorLeft,
        anchorBottom,
        op: ef[cfg.opField] || "ge",
        currentVal: ef[cfg.valField] || 0,
        options: cfg.options,
        units: cfg.units,
        placeholder: cfg.placeholder,
        initialInput,
        initialUnit,
        onOp: (op) => {
          ef[cfg.opField] = op;
          encodeState.colFilterPopover = buildNumeric();
          if (ef[cfg.valField] > 0) refreshList();
        },
        onSelectOption: (val) => {
          ef[cfg.valField] = val;
          closeColFilterPopover();
          refreshList();
        },
        onApplyCustom: (num, mult) => {
          ef[cfg.valField] = Number.isFinite(num) && num > 0 ? num * mult : 0;
          closeColFilterPopover();
          refreshList();
        },
        onClose: closeColFilterPopover,
      });
      encodeState.colFilterPopover = buildNumeric();
      return;
    }

    if (colKey === "codec") {
      const buildCodec = (): ColFilterPopoverView => {
        const codecCounts = new Map<string, number>([["H.264", 0], ["AV1", 0], ["HEVC", 0], ["ProRes", 0]]);
        for (const j of ctx.activeQueueJobs()) {
          const c = canonicalCodecLabel(j);
          if (!c) continue;
          codecCounts.set(c, (codecCounts.get(c) || 0) + 1);
        }
        const entries = Array.from(codecCounts.entries())
          .filter(([name, cnt]) => cnt > 0 || ef.selectedCodecs.has(name))
          .sort((a, b) => b[1] - a[1])
          .map(([name, count]) => ({ name, count, checked: ef.selectedCodecs.has(name) }));
        const presets: Array<[string, string]> = [
          ["all", "All Codecs"],
          ["non_modern", "Exclude HEVC & AV1"],
          ["modern_only", "HEVC / AV1 only"],
        ];
        return {
          kind: "codec_multi",
          colKey,
          sourceTag,
          title: "Filter Codec",
          anchorLeft,
          anchorBottom,
          presets: presets.map(([value, label]) => ({
            value,
            label,
            active: ef.selectedCodecs.size === 0 && ef.codec === value,
          })),
          entries,
          onPreset: (val) => {
            ef.selectedCodecs.clear();
            ef.codec = val;
            closeColFilterPopover();
            refreshList();
          },
          onToggleCodec: (name) => {
            ef.codec = "all";
            if (ef.selectedCodecs.has(name)) ef.selectedCodecs.delete(name);
            else ef.selectedCodecs.add(name);
            refreshList();
            encodeState.colFilterPopover = buildCodec();
          },
          onClose: closeColFilterPopover,
        };
      };
      encodeState.colFilterPopover = buildCodec();
      return;
    }

    if (colKey === "target" || colKey === "status") {
      const listSpecs = {
        target: {
          title: "Filter Target Recipe",
          field: "target" as const,
          options: [["all", "All Recipes"], ["hevc", "HEVC"], ["av1", "AV1"], ["remux", "Remux"]] as Array<[string, string]>,
        },
        status: {
          title: "Filter Status",
          field: "status" as const,
          options: [
            ["all", "All Statuses"],
            ["listed", "Not Yet Queued"],
            ["selected", "Checked"],
            ["ready", "In Queue"],
            ["completed", "Completed"],
            ["needs_attention", "Needs Attention"],
            ["failed", "Failed / Interrupted"],
          ] as Array<[string, string]>,
        },
      };
      const cfg = listSpecs[colKey];
      const curVal = ef[cfg.field];
      encodeState.colFilterPopover = {
        kind: "list",
        colKey,
        sourceTag,
        title: cfg.title,
        anchorLeft,
        anchorBottom,
        options: cfg.options.map(([value, label]) => ({ value, label, active: curVal === value })),
        onSelect: (val) => {
          ef[cfg.field] = val;
          closeColFilterPopover();
          refreshList();
        },
        onClose: closeColFilterPopover,
      };
    }
  }

  function renderEncodeLoadMoreBar(
    q: QueueTab | null,
    cache: PagedJobsCache | null,
    bgInfo?: { buf: BgTabBuffer; limitKey: string; shown: number } | null,
  ): void {
    const shownCount = bgInfo ? bgInfo.shown : (cache ? cache.items.length : 0);
    const totalCount = bgInfo ? bgInfo.buf.totalCount : (cache ? cache.totalCount : 0);
    const totalBytes = bgInfo ? bgInfo.buf.totalBytes : (cache ? cache.totalBytes : 0);
    if (!q || (!bgInfo && !cache) || shownCount >= totalCount) {
      encodeState.loadMore = null;
      return;
    }
    const remaining = Math.max(0, totalCount - shownCount);
    const step = Math.min(200, remaining);
    const isLoading = Boolean(cache?.loading);
    const bgMetaText = bgInfo
      ? (bgInfo.buf.jobsDone
          ? `All ${bgInfo.buf.jobs.length.toLocaleString()} cached in memory`
          : `Loading in background: ${bgInfo.buf.jobs.length.toLocaleString()} / ${bgInfo.buf.totalCount.toLocaleString()}`)
      : "from SQLite cache";
    const loadNext = async () => {
      if (bgInfo) {
        const { buf, limitKey } = bgInfo;
        if (shownCount >= buf.totalCount) return;
        if (shownCount < buf.jobs.length) {
          ctx.bumpDisplayLimit(limitKey, 200, 200, buf.totalCount);
          ctx.setEncodeRowsCache(null);
          const aq = ctx.activeQueue();
          if (aq && aq.id === q.id && activeMode(aq) === "encode" && ctx.activeEncodeSubView(aq) === "list") {
            renderQueueList(aq, ctx.activeQueueJobs());
          }
          return;
        }
        if (buf.jobsDone) return;
        if (encodeState.loadMore) encodeState.loadMore.loading = true;
        try {
          const page = await ctx.invoke<TabJobsPage>("get_tab_jobs_page", {
            queueId: q.id,
            sortBy: "position",
            sortDesc: false,
            search: null,
            offset: buf.jobs.length,
            limit: 200,
          });
          for (const it of page.items) {
            if (!buf.jobsById.has(it.id)) {
              buf.jobs.push(it);
              buf.jobsById.set(it.id, it);
              buf.largestSorted = null;
            }
          }
          buf.totalCount = page.total_count;
          buf.totalBytes = page.total_bytes;
          if (page.items.length === 0 || buf.jobs.length >= page.total_count) {
            buf.jobsDone = true;
          }
          ctx.bumpDisplayLimit(limitKey, 200, 200, buf.totalCount);
          ctx.setEncodeRowsCache(null);
          ctx.updateBgLoadingIndicator();
        } catch (err) {
          showToast(String(err), "warn");
        } finally {
          const aq = ctx.activeQueue();
          if (aq && aq.id === q.id && activeMode(aq) === "encode" && ctx.activeEncodeSubView(aq) === "list") {
            renderQueueList(aq, ctx.activeQueueJobs());
          }
        }
        return;
      }
      if (!cache || cache.loading || cache.exhausted || cache.items.length >= cache.totalCount) return;
      cache.loading = true;
      renderEncodeLoadMoreBar(q, cache);
      try {
        const page = await ctx.invoke<TabJobsPage>("get_tab_jobs_page", {
          queueId: q.id,
          sortBy: cache.sortBy,
          sortDesc: cache.sortDesc,
          search: cache.search || null,
          offset: cache.items.length,
          limit: 200,
        });
        const seen = new Set(cache.items.map((j) => j.id));
        for (const it of page.items) {
          if (!seen.has(it.id)) {
            cache.items.push(it);
            seen.add(it.id);
          }
        }
        cache.totalCount = page.total_count;
        cache.totalBytes = page.total_bytes;
        if (page.items.length === 0 || cache.items.length >= page.total_count) {
          cache.exhausted = true;
        }
        ctx.setEncodeRowsCache(null);
      } catch (err) {
        showToast(String(err), "warn");
      } finally {
        cache.loading = false;
        const aq = ctx.activeQueue();
        if (aq && aq.id === q.id && activeMode(aq) === "encode" && ctx.activeEncodeSubView(aq) === "list") {
          renderQueueList(aq, ctx.activeQueueJobs());
        }
      }
    };
    encodeState.loadMore = {
      shownCount,
      totalCount,
      totalBytesLabel: fmtBytes(totalBytes),
      bgMetaText,
      step,
      loading: isLoading,
      onLoadMore: () => { void loadNext(); },
    };
  }

  function hasActiveEncodeFilterOrSort(): boolean {
    const ef = ctx.encodeFilters;
    return Boolean(
      ctx.getEncodeSort().col
      || ef.search.trim()
      || ef.textRules.length > 0
      || ef.codec !== "all"
      || ef.selectedCodecs.size > 0
      || ef.resHeight > 0
      || ef.durSecs > 0
      || ef.minMb > 0
      || ef.minMbps > 0
      || ef.target !== "all"
      || ef.status !== "all"
    );
  }

  function canUsePagedLiteralSearch(): boolean {
    const ef = ctx.encodeFilters;
    return Boolean(
      ef.search.trim()
      && ef.searchMode !== "regex"
      && !ef.searchInvert
      && ef.textRules.length === 0,
    );
  }

  function needsPagedBackendQuery(): boolean {
    return canUsePagedLiteralSearch() || Boolean(ctx.getEncodeSort().col);
  }

  function ensurePagedQuery(q: QueueTab, search: string): PagedJobsCache {
    const key = `encode:${q.id}`;
    const sort = ctx.getEncodeSort();
    const sortBy = sort.col || "position";
    const sortDesc = sort.dir === "desc";
    const current = ctx.pagedJobsByKey.get(key);
    if (current && current.search === search && current.sortBy === sortBy && current.sortDesc === sortDesc) return current;
    const cache: PagedJobsCache = {
      queueId: q.id,
      sortBy,
      sortDesc,
      search,
      items: [],
      totalCount: 0,
      totalBytes: 0,
      loading: true,
      exhausted: false,
    };
    ctx.pagedJobsByKey.set(key, cache);
    const seq = (encodeSearchRequestSeq.get(q.id) || 0) + 1;
    encodeSearchRequestSeq.set(q.id, seq);
    const oldTimer = encodeSearchTimers.get(q.id);
    if (oldTimer) clearTimeout(oldTimer);
    const timer = setTimeout(() => {
      encodeSearchTimers.delete(q.id);
      void ctx.invoke<TabJobsPage>("get_tab_jobs_page", {
        queueId: q.id,
        sortBy,
        sortDesc,
        search: search || null,
        offset: 0,
        limit: 200,
      }).then((page) => {
        if (encodeSearchRequestSeq.get(q.id) !== seq || ctx.pagedJobsByKey.get(key) !== cache) return;
        cache.items = page.items;
        cache.totalCount = page.total_count;
        cache.totalBytes = page.total_bytes;
        cache.exhausted = page.items.length === 0 || page.items.length >= page.total_count;
        cache.loading = false;
        ctx.setEncodeRowsCache(null);
      }).catch((err) => {
        if (encodeSearchRequestSeq.get(q.id) !== seq || ctx.pagedJobsByKey.get(key) !== cache) return;
        cache.loading = false;
        cache.exhausted = true;
        showToast(String(err), "warn");
      }).finally(() => {
        if (encodeSearchRequestSeq.get(q.id) !== seq || ctx.pagedJobsByKey.get(key) !== cache) return;
        const active = ctx.activeQueue();
        if (active?.id === q.id && activeMode(active) === "encode" && ctx.activeEncodeSubView(active) === "list") {
          renderQueueList(active, ctx.activeQueueJobs());
        }
      });
    }, 70);
    encodeSearchTimers.set(q.id, timer);
    return cache;
  }

  function makeEncodePlaceholderRow(idx: number): EncodeQueueRow {
    return {
      id: `__placeholder_${idx}`,
      placeholder: true,
      slotIndex: idx,
      name: `#${(idx + 1).toLocaleString()}`,
      sourcePath: "",
      relativePath: "Loading from cache…",
      posterUrl: "",
      metricPercent: 0,
      metricLabel: "",
      shared: "",
      codec: "",
      modernCodec: false,
      iconKind: "waiting",
      resolution: "",
      duration: "",
      size: "",
      bitrate: "",
      recipe: "",
      visible: true,
      checked: false,
      selectable: false,
      selected: false,
      expanded: false,
      progress: null,
      status: "",
      statusClass: "",
      selectionBadge: false,
      actions: [],
      overflowActions: [],
      error: null,
      details: null,
    };
  }

  function renderEncodeVirtualWindow(q: QueueTab, buf: BgTabBuffer, force = false): void {
    const rowsEl = ctx.$("queue-rows");
    if (!rowsEl) return;
    ctx.bindWorkspaceScrollTracker();
    const total = buf.totalCount;
    const viewportH = rowsEl.clientHeight || document.querySelector<HTMLElement>(".ws-main")?.clientHeight || 720;
    const encodeViewMode = ctx.getEncodeViewMode();
    const isGallery = encodeViewMode === "gallery";
    let start = 0;
    let end = 0;
    let rawTotalPx = 0;
    let virtualTotalPx = 0;
    let virtualTopPx = 0;
    let virtualBottomPx = 0;
    let galleryCols = 0;

    if (isGallery) {
      const gap = 12;
      const gridW = Math.max(236, (rowsEl.clientWidth || 960) - 24);
      galleryCols = Math.max(1, Math.floor((gridW + gap) / (236 + gap)));
      const cardW = (gridW - (galleryCols - 1) * gap) / galleryCols;
      const measuredCard = rowsEl.querySelector<HTMLElement>(".tc-gallery-card:not(.tc-gallery-skeleton)");
      const cardH = measuredCard && measuredCard.offsetHeight > 120
        ? measuredCard.offsetHeight
        : Math.round((cardW * 9) / 16) + 102;
      const rowH = cardH + gap;
      const headerH = 38;
      const totalGridRows = Math.ceil(total / galleryCols);
      rawTotalPx = totalGridRows * rowH + headerH;
      virtualTotalPx = Math.min(ENCODE_VIRTUAL_MAX_H, rawTotalPx);
      const maxScrollTop = Math.max(0, virtualTotalPx - viewportH);
      const rawScrollTop = Math.max(0, Math.min(maxScrollTop, rowsEl.scrollTop || 0));
      const rawMaxScroll = Math.max(1, rawTotalPx - viewportH);
      const virtualScrollTop = rawTotalPx > ENCODE_VIRTUAL_MAX_H && maxScrollTop > 0
        ? (rawScrollTop / maxScrollTop) * rawMaxScroll
        : rawScrollTop;
      const firstRow = Math.floor(Math.max(0, virtualScrollTop - headerH) / rowH);
      const visibleRows = Math.ceil(viewportH / rowH) + 2;
      const overscanRows = 3;
      const maxStartRow = Math.max(0, totalGridRows - visibleRows - overscanRows);
      const startRow = Math.max(0, Math.min(maxStartRow, firstRow - overscanRows));
      const endRow = Math.min(totalGridRows, startRow + visibleRows + overscanRows * 2);
      start = startRow * galleryCols;
      end = Math.min(total, endRow * galleryCols);
      const windowPx = Math.max(0, (endRow - startRow) * rowH);
      virtualTopPx = rawTotalPx > ENCODE_VIRTUAL_MAX_H
        ? Math.max(0, Math.round(rawScrollTop - (virtualScrollTop - startRow * rowH)))
        : startRow * rowH;
      virtualBottomPx = Math.max(0, virtualTotalPx - headerH - virtualTopPx - windowPx);
    } else {
      const bodyViewportH = Math.max(120, viewportH - ENCODE_VIRTUAL_HEADER_H);
      rawTotalPx = total * ENCODE_VIRTUAL_ROW_H + ENCODE_VIRTUAL_HEADER_H;
      virtualTotalPx = Math.min(ENCODE_VIRTUAL_MAX_H, rawTotalPx);
      const maxScrollTop = Math.max(0, virtualTotalPx - viewportH);
      const rawScrollTop = Math.max(0, Math.min(maxScrollTop, rowsEl.scrollTop || 0));
      const rawMaxScroll = Math.max(1, rawTotalPx - viewportH);
      const virtualScrollTop = rawTotalPx > ENCODE_VIRTUAL_MAX_H && maxScrollTop > 0
        ? (rawScrollTop / maxScrollTop) * rawMaxScroll
        : rawScrollTop;
      const firstVisible = Math.floor(virtualScrollTop / ENCODE_VIRTUAL_ROW_H);
      const visibleCount = Math.ceil(bodyViewportH / ENCODE_VIRTUAL_ROW_H) + 2;
      const maxStart = Math.max(0, total - visibleCount - ENCODE_VIRTUAL_OVERSCAN);
      const chunkedFirst = Math.floor(firstVisible / ENCODE_VIRTUAL_CHUNK) * ENCODE_VIRTUAL_CHUNK;
      start = Math.max(0, Math.min(maxStart, chunkedFirst - ENCODE_VIRTUAL_OVERSCAN));
      end = Math.min(total, start + visibleCount + ENCODE_VIRTUAL_OVERSCAN * 2);
      const windowPx = (end - start) * ENCODE_VIRTUAL_ROW_H;
      virtualTopPx = rawTotalPx > ENCODE_VIRTUAL_MAX_H
        ? Math.max(0, Math.round(rawScrollTop - (virtualScrollTop - start * ENCODE_VIRTUAL_ROW_H)))
        : start * ENCODE_VIRTUAL_ROW_H;
      virtualBottomPx = Math.max(0, virtualTotalPx - ENCODE_VIRTUAL_HEADER_H - virtualTopPx - windowPx);
    }
    const lastRange = ctx.getLastEncodeVirtualRange();
    if (
      !force &&
      lastRange &&
      lastRange.queueId === q.id &&
      lastRange.mode === encodeViewMode &&
      lastRange.cols === galleryCols &&
      lastRange.start === start &&
      lastRange.end === end &&
      lastRange.total === total &&
      (rawTotalPx <= ENCODE_VIRTUAL_MAX_H || Math.abs(lastRange.topPx - virtualTopPx) < 4)
    ) {
      return;
    }
    ctx.setLastEncodeVirtualRange({ queueId: q.id, start, end, total, topPx: virtualTopPx, mode: encodeViewMode, cols: galleryCols });

    const loadedSlice: JobRecord[] = [];
    let hasMissing = false;
    for (let i = start; i < end; i++) {
      const job = buf.jobsSlots[i];
      if (job) loadedSlice.push(job);
      else hasMissing = true;
    }
    const visibleSlice = dedupeVideoListJobs(loadedSlice);
    const visibleIds = new Set(visibleSlice.map((j) => j.id));
    const builtRows = buildEncodeQueueRows(q, loadedSlice, visibleSlice, visibleIds, false);
    const builtById = new Map<string, EncodeQueueRow>(builtRows.map((r) => [r.id, r]));
    const windowRows: EncodeQueueRow[] = [];
    const seenSliceSources = new Set<string>();
    for (let i = start; i < end; i++) {
      const job = buf.jobsSlots[i];
      if (job) {
        const src = (job.source_path || "").trim();
        if (src) {
          if (seenSliceSources.has(src)) continue;
          seenSliceSources.add(src);
        }
        const rep = visibleSlice.find((v) => (src ? (v.source_path || "").trim() === src : v.id === job.id));
        const r = rep ? builtById.get(rep.id) : builtById.get(job.id);
        if (r) windowRows.push(r);
      } else {
        windowRows.push(makeEncodePlaceholderRow(i));
      }
    }
    renderEncodeRowsSurfaceVirtual(q, loadedSlice, windowRows, virtualTotalPx, virtualTopPx, virtualBottomPx, galleryCols);
    if (hasMissing) {
      void ctx.ensureEncodeWindowLoaded(buf, start, end);
    }
  }

  function updateActiveVirtualWindow(force = false): void {
    const snapshot = ctx.getSnapshot();
    const q = ctx.activeQueue();
    if (!q || q.id !== snapshot?.active_queue_id) return;
    const buf = ctx.bgBuffersByQueue.get(q.id);
    if (!buf || buf.totalCount === 0) return;
    const mode = activeMode(q);
    if (mode === "encode" && ctx.activeEncodeSubView(q) === "list" && !hasActiveEncodeFilterOrSort()) {
      renderEncodeVirtualWindow(q, buf, force);
    } else if (mode === "organize" && ctx.getOrganizeSideTab() === "largest") {
      ctx.renderOrgLargestVirtualWindow(q, buf, force);
    }
  }

  function renderBulkCommands(jobs: JobRecord[], incomplete: boolean) {
    // Commands operate on the entire tab, not the rendered window or a partial query.
    const modern = jobs.filter((j) => !isQueuedJob(j) && j.status === "listed" && isModernCodec(jobVideoInfo(j).codec));
    const skip = ctx.$("btn-triage-skip-hevc");
    if (skip) {
      skip.classList.toggle("hidden", !incomplete && !modern.length);
      skip.textContent = incomplete ? "Remove HEVC/AV1" : `Remove ${modern.length} HEVC/AV1`;
    }
    const retryable = jobs.some((j) => ["failed", "interrupted", "needs_attention"].includes(j.status) && j.status_reason !== "Not selected");
    const finished = jobs.some((j) => ["completed", "below_savings_target", "canceled"].includes(j.status) && j.status_reason !== "Not selected");
    ctx.$("btn-retry-failed")?.classList.toggle("hidden", !incomplete && !retryable);
    ctx.$("btn-clear-completed")?.classList.toggle("hidden", !incomplete && !finished);
  }

  function videoListStatusRank(job: JobRecord): [number, number, number, number, string] {
    let bucket = 5;
    if (["encoding", "verifying", "publishing", "probing"].includes(job.status)) bucket = 0;
    else if (["ready", "queued"].includes(job.status)) bucket = 1;
    else if (["needs_attention", "failed", "interrupted", "below_savings_target"].includes(job.status)) bucket = 2;
    else if (job.status === "completed") bucket = 3;
    else if (job.status === "canceled") bucket = 4;
    const notReplaced = job.cleanup_outcome === "trashed" ? 0 : 1;
    return [bucket, notReplaced, job.position || 0, job.created_at || 0, job.id];
  }

  function compareRepRank(a: [number, number, number, number, string], b: [number, number, number, number, string]): number {
    if (a[0] !== b[0]) return a[0] - b[0];
    if (a[1] !== b[1]) return a[1] - b[1];
    if (a[2] !== b[2]) return a[2] - b[2];
    if (a[3] !== b[3]) return a[3] - b[3];
    return a[4].localeCompare(b[4]);
  }

  function dedupeVideoListJobs(jobs: JobRecord[]): JobRecord[] {
    const idxBySource = new Map<string, number>();
    const out: JobRecord[] = [];
    for (const job of jobs) {
      const src = (job.source_path || "").trim();
      if (!src) {
        out.push(job);
        continue;
      }
      const existingIdx = idxBySource.get(src);
      if (existingIdx === undefined) {
        idxBySource.set(src, out.length);
        out.push(job);
      } else if (compareRepRank(videoListStatusRank(job), videoListStatusRank(out[existingIdx])) < 0) {
        out[existingIdx] = job;
      }
    }
    return out;
  }

  function renderQueueList(q: QueueTab | null, allJobs: JobRecord[]): void {
    if (!q || ctx.activeQueue()?.id !== q.id) return;
    persistActiveTabFiltersIfChanged(q);
    const snapshot = ctx.getSnapshot();
    const summary = snapshot?.tab_job_summaries?.[q.id] ?? null;
    const isPaged = Boolean(q.id === snapshot?.active_queue_id && (snapshot?.jobs_paged || (summary && summary.total_count > 500)));
    let bgBuf = isPaged ? (ctx.bgBuffersByQueue.get(q.id) ?? null) : null;
    if (isPaged && !bgBuf && summary && summary.total_count > 0) {
      const jobsCopy = allJobs.slice();
      const jobsSlots = new Array<JobRecord | undefined>(summary.total_count);
      const prefix = Math.min(jobsCopy.length, summary.total_count, 200);
      for (let i = 0; i < prefix; i++) {
        jobsSlots[i] = jobsCopy[i];
      }
      bgBuf = {
        queueId: q.id,
        totalCount: summary.total_count,
        totalBytes: summary.total_bytes,
        jobs: jobsCopy,
        jobsSlots,
        jobsLoadedCount: prefix,
        jobsInFlightOffsets: new Set<number>(),
        jobsById: new Map<string, JobRecord>(jobsCopy.map((j) => [j.id, j])),
        largestSorted: null,
        largestSlots: new Array<JobRecord | undefined>(summary.total_count),
        largestLoadedCount: 0,
        largestInFlightOffsets: new Set<number>(),
        dedupeGroups: [],
        dedupeById: new Set<string>(),
        totalDedupeGroups: 0,
        dedupeRecommendedCount: 0,
        dedupeRecommendedBytes: 0,
        jobsDone: prefix >= summary.total_count,
        dedupeDone: true,
        running: false,
        cancelled: false,
      };
      ctx.bgBuffersByQueue.set(q.id, bgBuf);
    }
    const pagedQuery = isPaged && needsPagedBackendQuery()
      ? ensurePagedQuery(q, canUsePagedLiteralSearch() ? ctx.encodeFilters.search.trim() : "")
      : null;
    const useVirtualEncode = Boolean(isPaged && bgBuf && bgBuf.totalCount > 0 && !hasActiveEncodeFilterOrSort());

    if (useVirtualEncode && bgBuf) {
      const loadedJobs = ctx.getLoadedJobsFromBuffer(bgBuf);
      const searchMatcher = compileEncodeSearchMatcher();
      const checkedJobs = loadedJobs.filter((j) => ctx.checkedJobIds.has(j.id) && isEncodeSelectableJob(j));
      const checkedBytes = checkedJobs.reduce((a, b) => a + (b.input_bytes || 0), 0);
      const checkedCount = ctx.checkedJobIds.size;
      const filterLbl = ctx.$("lbl-queue-filter-bar");
      if (filterLbl) filterLbl.classList.add("hidden");
      const selPill = ctx.$("lbl-encode-sel-pill");
      if (selPill) {
        selPill.textContent = checkedCount > checkedJobs.length
          ? `${checkedCount.toLocaleString()} selected`
          : `${checkedCount} selected (${fmtBytes(checkedBytes)})`;
        selPill.classList.toggle("hidden", checkedCount === 0);
      }
      const deselBtn = ctx.$("btn-desel-all");
      if (deselBtn) {
        deselBtn.classList.toggle("hidden", checkedCount === 0);
      }
      syncEncodeFilterControls(searchMatcher);
      renderFilterRulesDrawer(loadedJobs, loadedJobs);

      renderBulkCommands(loadedJobs, !bgBuf.jobsDone);

      renderEncodeLoadMoreBar(q, null, null);
      renderEncodeVirtualWindow(q, bgBuf, true);
      return;
    }

    ctx.setLastEncodeVirtualRange(null);
    let encodeCache: PagedJobsCache | null = null;
    const encodeBgInfo: { buf: BgTabBuffer; limitKey: string; shown: number } | null = null;
    if (isPaged) {
      const key = `encode:${q.id}`;
      if (pagedQuery) {
        encodeCache = pagedQuery;
      } else {
        encodeCache = ctx.pagedJobsByKey.get(key) || null;
        if (!encodeCache || encodeCache.search !== "") {
          const loaded = bgBuf && bgBuf.jobsLoadedCount > 0
            ? ctx.getLoadedJobsFromBuffer(bgBuf)
            : allJobs.slice();
          encodeCache = {
            queueId: q.id,
            sortBy: "position",
            sortDesc: false,
            search: "",
            items: loaded,
            totalCount: summary ? summary.total_count : loaded.length,
            totalBytes: summary ? summary.total_bytes : loaded.reduce((a, b) => a + (b.input_bytes || 0), 0),
            loading: false,
            exhausted: summary ? loaded.length >= summary.total_count : true,
          };
          ctx.pagedJobsByKey.set(key, encodeCache);
        }
      }
      allJobs = encodeCache.items;
    }
    allJobs = dedupeVideoListJobs(allJobs);
    const searchMatcher = compileEncodeSearchMatcher();
    const useCompactList = allJobs.length >= 2500;
    const matchingJobs = allJobs.filter((job) => encodeFilterColumnMatch(job, searchMatcher));
    const jobs = useCompactList ? matchingJobs : sortEncodeJobs(matchingJobs);
    const prunedSelection = pruneFilteredOutCheckedJobs(q, allJobs, jobs);

    const visibleBytes = jobs.reduce((a, b) => a + (b.input_bytes || 0), 0);
    const checkedJobs = jobs.filter((j) => ctx.checkedJobIds.has(j.id) && isEncodeSelectableJob(j));
    const checkedBytes = checkedJobs.reduce((a, b) => a + (b.input_bytes || 0), 0);
    const checkedCount = ctx.checkedJobIds.size;
    const filterLbl = ctx.$("lbl-queue-filter-bar");
    if (filterLbl) {
      const isFiltered = jobs.length !== allJobs.length;
      filterLbl.classList.toggle("hidden", !isFiltered);
      if (isFiltered) {
        filterLbl.textContent = `${jobs.length} of ${allJobs.length} matching (${fmtBytes(visibleBytes)})`;
      }
    }
    const selPill = ctx.$("lbl-encode-sel-pill");
    if (selPill) {
      selPill.textContent = checkedCount > checkedJobs.length
        ? `${checkedCount.toLocaleString()} selected`
        : `${checkedCount} selected (${fmtBytes(checkedBytes)})`;
      selPill.classList.toggle("hidden", checkedCount === 0);
    }
    const deselBtn = ctx.$("btn-desel-all");
    if (deselBtn) {
      deselBtn.classList.toggle("hidden", checkedCount === 0);
    }
    syncEncodeFilterControls(searchMatcher);
    renderFilterRulesDrawer(allJobs, jobs);

    renderBulkCommands(allJobs, isPaged && allJobs.length < (summary?.total_count ?? Infinity));

    if (useCompactList) {
      renderCompactEncodeList(q, allJobs, jobs);
      renderEncodeLoadMoreBar(q, encodeCache, encodeBgInfo);
      if (prunedSelection) ctx.renderActionBar();
      return;
    }

    const searchMessage = pagedQuery && allJobs.length === 0
      ? (pagedQuery.loading
          ? (pagedQuery.search ? "Searching files…" : "Loading sorted files…")
          : (pagedQuery.search ? `No files match “${ctx.encodeFilters.search.trim()}”.` : "No files match the current filters."))
      : null;
    renderEncodeRowsSurface(q, allJobs, jobs, false, searchMessage);
    renderEncodeLoadMoreBar(q, encodeCache, encodeBgInfo);
    if (prunedSelection) ctx.renderActionBar();
  }

  function renderCompactEncodeList(q: QueueTab, allJobs: JobRecord[], visibleJobs: JobRecord[]): void {
    renderEncodeRowsSurface(q, allJobs, visibleJobs, true);
  }

  function findActiveJobProgress(jobId: string): JobProgressEvent | null {
    const snapshot = ctx.getSnapshot();
    const fromList = snapshot?.active_progresses?.find((p) => p.job_id === jobId);
    if (fromList) return fromList;
    return snapshot?.active_progress?.job_id === jobId ? snapshot.active_progress : null;
  }

  function buildEncodeQueueRows(
    q: QueueTab,
    allJobs: JobRecord[],
    orderedJobs: JobRecord[],
    visibleIds: Set<string>,
    compact: boolean,
  ): EncodeQueueRow[] {
    let maxBytes = 1;
    let maxBr = 1;
    let maxDur = 1;
    const variantsBySource = new Map<string, JobRecord[]>();
    const pendingBySource = new Map<string, number>();
    const globalQueueOrder = allJobs
      .filter(isQueuedJob)
      .slice()
      .sort((a, b) => (a.position || 0) - (b.position || 0) || (a.created_at || 0) - (b.created_at || 0) || a.id.localeCompare(b.id));
    const runOrderByJobId = new Map(globalQueueOrder.map((candidate, index) => [candidate.id, index + 1] as const));
    for (const j of allJobs) {
      maxBytes = Math.max(maxBytes, j.input_bytes || 0);
      const vi = jobVideoInfo(j);
      maxBr = Math.max(maxBr, vi.br || 0);
      maxDur = Math.max(maxDur, vi.dur || 0);
      if (j.source_path && isQueuedJob(j)) {
        const variants = variantsBySource.get(j.source_path) || [];
        variants.push(j);
        variantsBySource.set(j.source_path, variants);
      }
      if (j.source_path && ["queued", "ready", "probing", "encoding", "verifying", "publishing"].includes(j.status)) {
        pendingBySource.set(j.source_path, (pendingBySource.get(j.source_path) || 0) + 1);
      }
    }
    for (const variants of variantsBySource.values()) {
      variants.sort((a, b) => (a.position || 0) - (b.position || 0) || (a.created_at || 0) - (b.created_at || 0) || a.id.localeCompare(b.id));
    }
    const selectedJobId = ctx.getSelectedJobId();
    return orderedJobs.map((job) => {
      const videoVariants = variantsBySource.get(job.source_path) || [];
      const variantIndex = videoVariants.findIndex((candidate) => candidate.id === job.id);
      const variantLabel = videoVariants.length > 1 && variantIndex >= 0
        ? `#${runOrderByJobId.get(job.id) ?? "—"} · Variant ${variantIndex + 1}/${videoVariants.length}`
        : "";
      const info = jobVideoInfo(job);
      const knownOut = knownJobOutputBytes(job);
      const isReplaced = job.cleanup_outcome === "trashed";
      const displayBytes = isReplaced && knownOut > 0 ? knownOut : (job.input_bytes || 0);
      const metric = computeMetricBar(displayBytes, info.br || 0, info.mbps || 0, info.dur || 0, maxBytes, maxBr, maxDur);
      const progressEvent = findActiveJobProgress(job.id);
      const percent = progressEvent ? encodingProgressPct(progressEvent.out_time_secs, progressEvent.duration_secs) : 0;
      const ratio = progressEvent?.est_final_ratio && progressEvent.est_final_ratio > 0 ? progressEvent.est_final_ratio : null;
      const savedPct = ratio ? Math.round((1 - 1 / ratio) * 100) : 0;
      const progressParts = progressEvent ? [`${percent.toFixed(1)}%`] : [];
      if (progressEvent?.speed) progressParts.push(`${progressEvent.speed.toFixed(2)}x`);
      if (progressEvent) progressParts.push(progressEvent.bytes_written > 0 ? fmtBytes(progressEvent.bytes_written) : "0 B");
      if (ratio) progressParts.push(`${ratio.toFixed(2)}:1 (${savedPct >= 0 ? `-${savedPct}%` : `+${Math.abs(savedPct)}%`})`);
      if (progressEvent) progressParts.push(`ETA ${progressEvent.eta_secs ? fmtDuration(progressEvent.eta_secs) : "—"}`);

      const isChecked = ctx.checkedJobIds.has(job.id);
      const isSelectable = isEncodeSelectableJob(job);
      const isSelectedStatus = job.status === "listed" || (job.status === "canceled" && job.status_reason === "Not selected");
      let status = statusLabel(job.status);
      let statusSummary: string | undefined;
      let statusDetail = variantLabel;
      let statusClass = "";
      if (progressEvent) status = "Encoding";
      else if (isReplaced) {
        status = "Replaced";
        statusClass = "ok";
      } else if (job.status === "completed" && knownOut > 0) {
        const timeStr = fmtEncodeTime(job);
        status = `Done ${fmtRatio(job.input_bytes, knownOut)} · ${fmtBytes(knownOut)}${timeStr ? ` · ${timeStr}` : ""}`;
        statusSummary = job.input_bytes ? `Done ${fmtSizeChange(job.input_bytes, knownOut)}` : "Done";
        statusDetail ||= fmtBytes(knownOut) + (timeStr ? ` · ${timeStr}` : "");
        statusClass = "ok";
      } else if (["ready", "queued"].includes(job.status)) {
        status = "In Queue";
        statusClass = "neutral";
      } else if (["probing", "verifying", "publishing"].includes(job.status)) {
        statusClass = "active";
      } else if (info.isPendingStats) status = "Computing stats…";
      else if (isSelectedStatus) {
        status = isChecked ? "Selected" : "Ready";
        statusClass = isChecked ? "active" : "";
      } else if (knownOut > 0 && (job.status === "completed" || job.status === "below_savings_target")) {
        statusSummary = job.status === "below_savings_target" ? "Low Savings" : status;
        status = `${status} · ${fmtRatio(job.input_bytes, knownOut)} · ${fmtBytes(knownOut)}`;
      } else {
        const cls = statusBadgeClass(job.status);
        statusClass = cls.includes("ok") ? "ok" : cls.includes("warn") ? "warn" : cls.includes("err") ? "err" : cls.includes("active") ? "active" : "";
      }

      const actions: EncodeQueueRow["actions"] = [];
      const overflowActions: EncodeQueueRow["overflowActions"] = [];
      const canOpenDelta = !String(job.source_path || "").startsWith("mock://") && (
        job.status === "encoding" ||
        (job.status === "completed" && job.cleanup_outcome !== "trashed" && Boolean(job.destination_path) && job.destination_path !== job.source_path) ||
        Boolean(job.staged_path)
      );
      if (job.status === "encoding" || (job.status === "completed" && canOpenDelta) || (["canceled", "interrupted", "failed"].includes(job.status) && canOpenDelta)) {
        actions.push({ id: "live", label: "Delta", title: "Open Delta Window (Original, Encoded & Delta)", className: "btn btn-sm btn-row-ghost" });
      }
      if (job.status === "completed") {
        if (job.destination_path) {
          actions.push({ id: "show", label: "Show", title: isReplaced && job.destination_path === job.source_path ? "Show replaced file in file manager" : "Show output in file manager", className: "btn btn-sm btn-row-soft" });
        }
        const canReplaceOrig = job.cleanup_outcome !== "trashed" && Boolean(job.destination_path) && job.destination_path !== job.source_path;
        if (canReplaceOrig) {
          const largerThanOrig = isJobOutputLargerThanOriginal(job);
          const pendingSiblingCount = pendingBySource.get(job.source_path) || 0;
          const { selfReplacing, siblingReplacing, anyReplacing } = getReplaceInFlightState(
            job,
            chromeState.replacingOriginalJobIds,
            chromeState.replacingOriginalSourcePaths,
          );
          actions.push({
            id: "replace-orig",
            label: selfReplacing
              ? "Replacing…"
              : siblingReplacing
                ? "Replacing variant…"
                : pendingSiblingCount > 0
                  ? "Replace after variants finish"
                  : "Replace",
            shortLabel: anyReplacing ? "Replacing…" : "Replace",
            title: selfReplacing
              ? "Replacing original with the completed output…"
              : siblingReplacing
                ? "Another variant of this source video is currently replacing the original."
                : pendingSiblingCount > 0
                  ? `Finish or stop the other ${pendingSiblingCount} queued variant${pendingSiblingCount === 1 ? "" : "s"} before replacing the original; the source is still in use.`
                  : largerThanOrig
                    ? "Output is larger than the original file — replace original with this output (moves original to Trash)"
                    : "Replace original file with this output (moves original to Trash)",
            className: anyReplacing
              ? "btn btn-sm btn-secondary"
              : largerThanOrig
                ? "btn btn-sm btn-replace-warn"
                : "btn btn-sm btn-replace-active",
            disabled: pendingSiblingCount > 0 || anyReplacing,
          });
        } else if (!isReplaced || job.destination_path !== job.source_path) {
          const isReplacedOrig = job.output_mode === "replace_original" || job.destination_path === job.source_path;
          actions.push({ id: "replace-orig", label: "Replaced", title: isReplacedOrig ? "Original file has already been replaced" : "Original file already moved to Trash", className: "btn btn-sm btn-replace-done", disabled: true });
        }
      }
      if (["failed", "interrupted", "needs_attention"].includes(job.status) || (job.status === "canceled" && job.status_reason !== "Not selected")) {
        if (isPublishRecoverableJob(job)) actions.push({ id: "resolve", label: "Resolve…", title: "Resolve staged output", className: "btn btn-sm btn-row-soft" });
        else actions.push({ id: "retry", label: "Retry", title: "Retry", className: "btn btn-sm btn-row-soft" });
      }
      if (job.status !== "listed") {
        overflowActions.push({ id: "requeue", label: "Add to Queue with current setup", title: "Add another queue job for this file using current Queue Setup", className: "btn btn-sm btn-secondary" });
      }
      if (job.source_path && !job.source_path.startsWith("mock://")) {
        // Show and Reveal Original open different targets except after an in-place replacement.
        if (!isReplaced && (job.status !== "completed" || job.destination_path !== job.source_path)) {
          actions.push({ id: "reveal-source", label: "Reveal Original", title: "Reveal original source file in file manager", className: "btn btn-ghost btn-sm row-finder-btn" });
        }
        if (!["probing", "encoding", "verifying", "publishing"].includes(job.status)) {
          overflowActions.push({ id: "reload-probe", label: "Reload ffprobe data", title: "Clear cached probe metadata and re-run ffprobe for this file", className: "btn btn-sm btn-secondary" });
          overflowActions.push({ id: "rename-source", label: "Rename Video on Disk…", title: "Rename the source video file on disk (F2)", className: "btn btn-sm btn-secondary" });
          overflowActions.push({ id: "delete-source", label: "Delete Source Video…", title: "Move source video to Trash or permanently delete from disk", className: "btn btn-sm btn-danger-outline" });
        }
      }
      if (!["probing", "encoding", "verifying", "publishing"].includes(job.status)) {
        actions.push({ id: "remove", label: "×", title: "Remove from file list (keeps file on disk)", className: "btn btn-stop-quiet btn-sm row-remove-x" });
      }

      const error: EncodeQueueRow["error"] = null;

      let details: EncodeQueueRow["details"] = null;
      if (ctx.expandedJobIds.has(job.id)) {
        const format = job.probe?.format;
        const summary = format
          ? `Container: ${format.format_long_name || format.format_name || "—"} · Size: ${fmtBytes(job.input_bytes)} · Duration: ${fmtDuration(format.duration_secs)} · Bitrate: ${format.bit_rate ? Math.round(format.bit_rate / 1000) + " kbps" : "—"}`
          : "No ffprobe stream details cached yet.";
        const tracks = (job.probe?.streams || []).map((stream) => {
          let specs: string;
          if (stream.codec_type === "video") {
            const parts = [
              `${stream.width || "?"}×${stream.height || "?"}`,
              `${stream.r_frame_rate || stream.avg_frame_rate || "—"} fps`,
              stream.pix_fmt || "—",
            ];
            if (stream.field_order && stream.field_order !== "progressive" && stream.field_order !== "unknown") {
              parts.push(`field_order=${stream.field_order}`);
            }
            if (stream.color_transfer && stream.color_transfer !== "unknown") {
              parts.push(`trc=${stream.color_transfer}`);
            }
            if (stream.color_primaries && stream.color_primaries !== "unknown") {
              parts.push(`primaries=${stream.color_primaries}`);
            }
            specs = parts.join(" · ");
          } else if (stream.codec_type === "audio") {
            specs = `${stream.channel_layout || (stream.channels ? stream.channels + " ch" : "—")} · ${stream.sample_rate ? stream.sample_rate + " Hz" : "—"}`;
          } else {
            specs = stream.title || "—";
          }
          return {
            index: String(stream.index),
            type: stream.codec_type,
            codec: stream.codec_name,
            language: stream.language || "—",
            specs,
          };
        });
        details = { summary, tracks };
      }

      return {
        id: job.id,
        name: jobFileName(job),
        sourcePath: job.source_path,
        relativePath: job.source_rel_path || job.source_path,
        posterUrl: ctx.jobPosterUrl(job.id),
        posterError: ctx.posterErrorByJob.get(job.id) ?? null,
        metricPercent: metric.percent,
        metricLabel: metric.label,
        shared: ctx.sharedQueueName(job) || "",
        codec: info.codec,
        modernCodec: isModernCodec(info.codec),
        resolution: info.res,
        iconKind: ["encoding", "verifying", "publishing"].includes(job.status)
          ? "running"
          : job.status === "completed"
            ? "done"
            : ["failed", "needs_attention"].includes(job.status)
              ? "failed"
              : ["interrupted", "canceled"].includes(job.status)
                ? "paused"
                : "waiting",
        duration: info.dur > 0 ? fmtDuration(info.dur) : "—",
        size: fmtBytes(displayBytes),
        bitrate: info.mbps > 0 ? `${info.mbps} Mbps` : "—",
        recipe: (() => {
          const rec = job.recipe || q?.recipe;
          if (!rec) return "—";
          return rec.family === "remux"
            ? `Remux · ${(rec.container || "mp4").toUpperCase()}`
            : `${(rec.codec || "hevc").toUpperCase()} CRF ${rec.crf ?? 24}${rec.max_height ? ` · ≤${rec.max_height}p` : ""} · ${(rec.container || "mp4").toUpperCase()}`;
        })(),
        checked: isChecked,
        selectable: isSelectable,
        selected: job.id === selectedJobId,
        expanded: ctx.expandedJobIds.has(job.id),
        visible: visibleIds.has(job.id),
        progress: progressEvent ? { percent, summary: progressParts.join(" · ") } : null,
        status: variantLabel ? `${variantLabel} · ${status}` : status,
        statusSummary: statusSummary ?? status,
        statusDetail,
        statusClass,
        selectionBadge: isSelectedStatus && !isReplaced && !info.isPendingStats,
        actions,
        overflowActions,
        error,
        details,
      };
    });
  }

  function renderEncodeRowsSurface(q: QueueTab, allJobs: JobRecord[], visibleJobs: JobRecord[], compact: boolean, emptyMessage: string | null = null): void {
    const rowsEl = ctx.$("queue-rows");
    if (!rowsEl) return;
    const ef = ctx.encodeFilters;
    const encodeSort = ctx.getEncodeSort();
    const encodeViewMode = ctx.getEncodeViewMode();
    const showEncodePreviewCol = ctx.getShowEncodePreviewCol();
    const metricBarMode = ctx.getMetricBarMode();
    const snapshot = ctx.getSnapshot();
    const visibleIds = new Set(visibleJobs.map((job) => job.id));
    ctx.setRenderedEncodeAllJobs(allJobs);
    ctx.setRenderedEncodeJobs(visibleJobs);

    const selectableVisible = visibleJobs.filter(isEncodeSelectableJob);
    const checkedVisible = selectableVisible.filter((job) => ctx.checkedJobIds.has(job.id)).length;
    const activeFilters = {
      file: Boolean(ef.search.trim()),
      codec: ef.codec !== "all" || ef.selectedCodecs.size > 0,
      res: ef.resHeight > 0,
      duration: ef.durSecs > 0,
      size: ef.minMb > 0,
      bitrate: ef.minMbps > 0,
      target: ef.target !== "all",
      status: ef.status !== "all",
    };

    const sortKey = `${encodeSort.col || ""}:${encodeSort.dir}:${allJobs.length}:${encodeViewMode}:${showEncodePreviewCol}:${metricBarMode}:${ctx.getPosterRev()}`;
    const encodeRowsCache = ctx.getEncodeRowsCache();
    const cacheMatches = Boolean(
      encodeRowsCache &&
      encodeRowsCache.snapshotJobs === snapshot?.jobs &&
      encodeRowsCache.queueId === q.id &&
      encodeRowsCache.compact === compact &&
      encodeRowsCache.sortKey === sortKey
    );
    let rows: EncodeQueueRow[];
    if (cacheMatches && encodeRowsCache) {
      rows = encodeRowsCache.rows;
    } else {
      const orderedJobs = sortEncodeJobs([...allJobs]);
      rows = buildEncodeQueueRows(q, allJobs, orderedJobs, visibleIds, compact);
      ctx.setEncodeRowsCache({ snapshotJobs: snapshot?.jobs || null, queueId: q.id, compact, sortKey, rows });
      ctx.setEncodeJobsById(new Map(allJobs.map((job) => [job.id, job])));
    }
    const surfaceState: EncodeQueueSurfaceState = {
      rows,
      emptyMessage,
      compact,
      viewMode: encodeViewMode,
      showPreviewCol: showEncodePreviewCol,
      visibleCols: { ...ctx.getEncodeTableCols(), preview: showEncodePreviewCol },
      metricBarMode,
      sortColumn: encodeSort.col,
      sortDirection: encodeSort.dir,
      activeFilters,
      allChecked: selectableVisible.length > 0 && checkedVisible === selectableVisible.length,
      someChecked: checkedVisible > 0 && checkedVisible < selectableVisible.length,
      virtualTotalPx: 0,
      virtualTopPx: 0,
      virtualBottomPx: 0,
      virtualOffsetPx: 0,
    };
    const encCols = ctx.getVisibleEncodeColKeys();
    const colsSig = encCols.join(",");
    const needsRemount =
      !encodeState.rowsSurface ||
      encodeRowsQueueId !== q.id ||
      encodeRowsCompact !== compact ||
      encodeRowsViewMode !== encodeViewMode ||
      encodeRowsShowPreview !== showEncodePreviewCol ||
      encodeRowsColsSig !== colsSig;
    if (needsRemount) {
      encodeRowsQueueId = q.id;
      encodeRowsCompact = compact;
      encodeRowsViewMode = encodeViewMode;
      encodeRowsShowPreview = showEncodePreviewCol;
      encodeRowsColsSig = colsSig;
      encodeRowsIsVirtual = false;
      const currentViewMode = encodeViewMode;
      encodeState.rowsSurface = {
        mountKey: `${q.id}:${compact}:${currentViewMode}:${showEncodePreviewCol}:${colsSig}:${++encodeRowsMountSeq}`,
        initialState: surfaceState,
        onRetryPoster: (id) => {
          if (ctx.activeQueue()?.id !== q.id) return;
          ctx.posterErrorByJob.delete(id);
          void ctx.getJobPosterForJob(id).then(() => ctx.bumpJobPoster(id)).catch(() => {});
        },
        onClearFilters: () => {
          if (ctx.activeQueue()?.id !== q.id) return;
          resetAllEncodeFilters();
          const aq = ctx.activeQueue();
          if (aq) {
            persistActiveTabFiltersIfChanged(aq);
            renderQueueList(aq, ctx.activeQueueJobs());
          }
        },
        getCheckedIds: () => [...ctx.checkedJobIds],
        onToggleSelection: async (id, checked, shiftKey) => {
          if (ctx.activeQueue()?.id !== q.id) return;
          if (shiftKey) {
            const anchor = ctx.getLastCheckedJobId() ?? ctx.getSelectedJobId();
            let selectable = ctx.getRenderedEncodeJobs().filter(isEncodeSelectableJob);
            if (anchor && !selectable.some((job) => job.id === anchor)) {
              const all = await ctx.resolveActionJobs(q);
              if (!all || ctx.activeQueue()?.id !== q.id) {
                if (ctx.activeQueue()?.id === q.id) syncEncodeSelectionUi();
                return;
              }
              selectable = sortEncodeJobs(filterEncodeJobs(all)).filter(isEncodeSelectableJob);
            }
            const aIdx = anchor ? selectable.findIndex((j) => j.id === anchor) : -1;
            const tIdx = selectable.findIndex((j) => j.id === id);
            if (aIdx >= 0 && tIdx >= 0) {
              const targetChecked = anchor && ctx.checkedJobIds.has(anchor) ? true : checked;
              const lo = Math.min(aIdx, tIdx);
              const hi = Math.max(aIdx, tIdx);
              for (let i = lo; i <= hi; i++) {
                const jid = selectable[i].id;
                if (targetChecked) ctx.checkedJobIds.add(jid);
                else ctx.checkedJobIds.delete(jid);
              }
              ctx.setLastCheckedJobId(id);
              syncEncodeSelectionUi();
              ctx.renderActionBar();
              ctx.renderSidebar();
              return;
            }
          }
          if (checked) ctx.checkedJobIds.add(id);
          else ctx.checkedJobIds.delete(id);
          ctx.setLastCheckedJobId(id);
          encodeState.rowsController?.updateSelection(id, checked);
          syncEncodeSelectionUi(id);
          ctx.renderActionBar();
          ctx.renderSidebar();
        },
        onToggleAll: (checked) => {
          if (ctx.activeQueue()?.id !== q.id) return;
          ctx.getRenderedEncodeJobs().filter(isEncodeSelectableJob).forEach((job) => {
            if (checked) ctx.checkedJobIds.add(job.id);
            else ctx.checkedJobIds.delete(job.id);
            encodeState.rowsController?.updateSelection(job.id, checked);
          });
          if (!checked) ctx.setLastCheckedJobId(null);
          syncEncodeSelectionUi();
          ctx.renderActionBar();
          ctx.renderSidebar();
        },
        onSelect: (id) => {
          if (ctx.activeQueue()?.id !== q.id) return;
          ctx.setSelectedJobId(id);
          ctx.setSidebarMode("job");
          ctx.setSidebarOpen(true);
          encodeState.rowsController?.updateSelected(id);
          ctx.renderSidebar();
          void ctx.ensureFullJobDetailLoaded(id);
        },
        onSort: (col) => {
          if (ctx.activeQueue()?.id !== q.id) return;
          if (Date.now() < ctx.getSuppressSortClickUntil()) return;
          const numFirst = ["res", "duration", "size", "bitrate"].includes(col);
          const sortCol = col as EncodeColumn;
          const curSort = ctx.getEncodeSort();
          if (curSort.col !== sortCol) ctx.setEncodeSort({ col: sortCol, dir: numFirst ? "desc" : "asc" });
          else if (curSort.dir === (numFirst ? "desc" : "asc")) ctx.setEncodeSort({ col: sortCol, dir: numFirst ? "asc" : "desc" });
          else ctx.setEncodeSort({ col: null, dir: "desc" });
          renderQueueList(ctx.activeQueue(), ctx.activeQueueJobs());
        },
        onFilter: (col, button) => {
          if (ctx.activeQueue()?.id !== q.id) return;
          if (encodeState.colFilterPopover?.sourceTag === `col:${col}`) closeColFilterPopover();
          else openColFilterPopover(col, button, `col:${col}`);
        },
        onBatchAction: async (ids, action) => {
          if (ctx.activeQueue()?.id !== q.id) return;
          if (!ids.length) return;
          const aq = ctx.activeQueue();
          if (!aq) return;
          if (action === "batch-clear-selection") {
            for (const id of ids) {
              ctx.checkedJobIds.delete(id);
              encodeState.rowsController?.updateSelection(id, false);
            }
            syncEncodeSelectionUi();
            ctx.renderActionBar();
            ctx.renderSidebar();
            return;
          }
          if (action === "batch-reload-probe") {
            await ctx.reloadFfprobeData({ jobIds: ids, label: `${ids.length} selected videos` });
            return;
          }
          if (action === "batch-forward") {
            ctx.openForwardModal(ids);
            return;
          }
          if (action === "batch-send-playground") {
            ctx.sendJobsToPlayground(ids);
            return;
          }
          if (action === "batch-start") {
            await ctx.requeueJobsWithCurrentSetup(aq, ids).catch((error) => showToast(String(error), "err"));
            return;
          }
          if (action === "batch-delete-sources") {
            await ctx.requestDeleteSources(aq, ids);
            return;
          }
          if (action === "batch-remove") {
            try {
              if (!await ctx.resolveActionJobs(aq, ids)) return;
              await ctx.removePendingJobs({ jobIds: ids });
              if (ctx.activeQueue()?.id !== q.id) return;
              for (const id of ids) ctx.checkedJobIds.delete(id);
              syncEncodeSelectionUi();
              ctx.renderActionBar();
              ctx.renderSidebar();
            } catch (error) {
              showToast(String(error), "err");
            }
            return;
          }
        },
        onAction: (id, action) => {
          if (ctx.activeQueue()?.id !== q.id) return;
          const job = ctx.getEncodeJobsById().get(id);
          if (!job) return;
          if (action === "rename-source") {
            ctx.openRenameSourceVideoModal(job);
            return;
          }
          if (action === "delete-source") {
            ctx.confirmAndDeleteJobSources([job]);
            return;
          }
          if (action === "enqueue-single") {
            const aq = ctx.activeQueue();
            if (aq) {
              void ctx.requeueJobsWithCurrentSetup(aq, [id])
                .catch((error) => showToast(String(error), "err"));
            }
            return;
          }
          if (action === "forward-single") {
            ctx.openForwardModal([id]);
            return;
          }
          if (action === "send-playground") {
            ctx.sendJobsToPlayground([id]);
            return;
          }
          if (action === "details") {
            if (ctx.expandedJobIds.has(id)) ctx.expandedJobIds.delete(id);
            else ctx.expandedJobIds.add(id);
            ctx.setEncodeRowsCache(null);
            renderQueueList(ctx.activeQueue(), ctx.activeQueueJobs());
            if (ctx.expandedJobIds.has(id)) void ctx.ensureFullJobDetailLoaded(id);
            return;
          }
          if (action === "live") { ctx.openLivePreviewModal(id); return; }
          if (action === "show") { void ctx.invoke("reveal_output", { path: job.destination_path }).catch((error) => showToast(String(error), "warn")); return; }
          if (action === "reveal-source") { void ctx.invoke("reveal_output", { path: job.source_path }).catch((error) => showToast(String(error), "warn")); return; }
          if (action === "reload-probe") { void ctx.reloadFfprobeData({ jobIds: [id], label: jobFileName(job) }); return; }
          if (action === "requeue") { void ctx.requeueJobsWithCurrentSetup(q, [id]); return; }
          if (action === "replace-orig") { void ctx.replaceOriginalWithCompletedJob(job); return; }
          if (action === "retry") { void ctx.invoke("retry_jobs", { jobIds: [id] }).catch((error) => showToast(String(error), "warn")); return; }
          if (action === "retry-tolerant") {
            void ctx.invoke("retry_jobs_tolerant", { jobIds: [id] })
              .then(() => showToast("Retrying with tolerant decode (ignoring corrupt input frames)", "ok"))
              .catch((error) => showToast(String(error), "warn"));
            return;
          }
          if (action === "resolve") { void ctx.openResolveStagedModal(id); return; }
          if (action === "repair") { ctx.openForwardModal([id], "repair", "file needing repair", false); return; }
          if (action === "fix-mkv") { void ctx.invoke("update_pending_job", { jobId: id, patch: { recipe: { ...job.recipe, container: "mkv" } } }).then(() => void ctx.refreshSnapshot()).catch((e) => showToast(String(e), "warn")); return; }
          if (action === "fix-remux") { void ctx.invoke("update_pending_job", { jobId: id, patch: { recipe: { ...job.recipe, family: "remux" } } }).then(() => { if (ctx.activeQueue()?.id === q.id) ctx.checkedJobIds.add(id); void ctx.refreshSnapshot(); }).catch((e) => showToast(String(e), "warn")); return; }
          if (action === "fix-deinterlace") { void ctx.invoke("update_pending_job", { jobId: id, patch: { compat_overrides: { ...job.compat_overrides, allow_deinterlace: true } } }).then(() => { if (ctx.activeQueue()?.id === q.id) ctx.checkedJobIds.add(id); void ctx.refreshSnapshot(); }).catch((e) => showToast(String(e), "warn")); return; }
          if (action === "fix-pix-fmt") { void ctx.invoke("update_pending_job", { jobId: id, patch: { compat_overrides: { ...job.compat_overrides, allow_pix_fmt_convert: true } } }).then(() => { if (ctx.activeQueue()?.id === q.id) ctx.checkedJobIds.add(id); void ctx.refreshSnapshot(); }).catch((e) => showToast(String(e), "warn")); return; }
          if (action === "fix-hdr-sdr") { void ctx.invoke("update_pending_job", { jobId: id, patch: { compat_overrides: { ...job.compat_overrides, tonemap_hdr_to_sdr: true, allow_hdr_encode: false } } }).then(() => { if (ctx.activeQueue()?.id === q.id) ctx.checkedJobIds.add(id); void ctx.refreshSnapshot(); }).catch((e) => showToast(String(e), "warn")); return; }
          if (action === "fix-hdr") { void ctx.invoke("update_pending_job", { jobId: id, patch: { compat_overrides: { ...job.compat_overrides, allow_hdr_encode: true, tonemap_hdr_to_sdr: false } } }).then(() => { if (ctx.activeQueue()?.id === q.id) ctx.checkedJobIds.add(id); void ctx.refreshSnapshot(); }).catch((e) => showToast(String(e), "warn")); return; }
          if (action === "fix-force-override") { void ctx.invoke("update_pending_job", { jobId: id, patch: { compat_overrides: { ...job.compat_overrides, force_override_gates: true } } }).then(() => { if (ctx.activeQueue()?.id === q.id) ctx.checkedJobIds.add(id); void ctx.refreshSnapshot(); }).catch((e) => showToast(String(e), "warn")); return; }
          if (action === "open-staged") { void ctx.invoke("reveal_staged_file", { jobId: id }).catch((error) => showToast(String(error), "warn")); return; }
          if (action === "resolve-same") {
            const ids = ctx.getRenderedEncodeAllJobs().filter((candidate) => isPublishRecoverableJob(candidate) && errorGroupKey(candidate) === errorGroupKey(job)).map((candidate) => candidate.id);
            ctx.openBatchResolveModal(ids);
            return;
          }
          if (action === "remove") {
            ctx.checkedJobIds.delete(id);
            void ctx.removePendingJobs({ jobIds: [id] }).catch((error) => showToast(String(error), "warn"));
          }
        },
        onMounted: (ctrl) => {
          if (ctx.activeQueue()?.id !== q.id) return;
          const table = ctrl.getTable();
          if (table && !compact && currentViewMode === "list") {
            ctx.initResizableTable(
              table,
              encCols,
              ctx.getEncodeColWidths(),
              ENCODE_COL_DEFAULTS,
              "ms_encode_col_widths_v8",
              (next) => { ctx.setEncodeColWidths(next); },
              true,
            );
          }
        },
      };
    } else if (encodeState.rowsController) {
      if (cacheMatches && !encodeRowsIsVirtual) encodeState.rowsController.updateVisibility(visibleIds, surfaceState);
      else encodeState.rowsController.update(surfaceState);
      encodeRowsIsVirtual = false;
    }
  }

  function renderEncodeRowsSurfaceVirtual(
    q: QueueTab,
    loadedJobs: JobRecord[],
    windowRows: EncodeQueueRow[],
    virtualTotalPx: number,
    virtualTopPx: number,
    virtualBottomPx: number,
    galleryCols = 0,
  ): void {
    const rowsEl = ctx.$("queue-rows");
    if (!rowsEl) return;
    ctx.setRenderedEncodeAllJobs(loadedJobs);
    ctx.setRenderedEncodeJobs(loadedJobs);
    const byId = ctx.getEncodeJobsById();
    for (const j of loadedJobs) byId.set(j.id, j);

    const selectableVisible = loadedJobs.filter(isEncodeSelectableJob);
    const checkedVisible = selectableVisible.filter((job) => ctx.checkedJobIds.has(job.id)).length;
    const activeFilters = {
      file: false, codec: false, res: false, duration: false,
      size: false, bitrate: false, target: false, status: false,
    };
    const encodeViewMode = ctx.getEncodeViewMode();
    const showEncodePreviewCol = ctx.getShowEncodePreviewCol();
    const encodeSort = ctx.getEncodeSort();
    const surfaceState: EncodeQueueSurfaceState = {
      rows: windowRows,
      emptyMessage: null,
      compact: false,
      viewMode: encodeViewMode,
      showPreviewCol: showEncodePreviewCol,
      visibleCols: { ...ctx.getEncodeTableCols(), preview: showEncodePreviewCol },
      metricBarMode: ctx.getMetricBarMode(),
      sortColumn: encodeSort.col,
      sortDirection: encodeSort.dir,
      activeFilters,
      allChecked: selectableVisible.length > 0 && checkedVisible === selectableVisible.length,
      someChecked: checkedVisible > 0 && checkedVisible < selectableVisible.length,
      virtualTotalPx,
      virtualTopPx,
      virtualBottomPx,
      galleryCols,
    };
    const virtualColsSig = ctx.getVisibleEncodeColKeys().join(",");
    if (
      !encodeState.rowsSurface ||
      encodeRowsQueueId !== q.id ||
      encodeRowsCompact !== false ||
      encodeRowsViewMode !== encodeViewMode ||
      encodeRowsShowPreview !== showEncodePreviewCol ||
      encodeRowsColsSig !== virtualColsSig
    ) {
      renderEncodeRowsSurface(q, loadedJobs, loadedJobs, false);
    }
    ctx.setEncodeRowsCache(null);
    encodeRowsIsVirtual = true;
    encodeState.rowsController?.update(surfaceState);
  }

  function syncEncodeSelectionUi(changedId?: string): void {
    let checkedVisibleCount = 0;
    let checkedBytes = 0;
    let selectableVisible = 0;
    let checkedVisible = 0;
    for (const job of ctx.getRenderedEncodeJobs()) {
      if (!isEncodeSelectableJob(job)) continue;
      selectableVisible++;
      const checked = ctx.checkedJobIds.has(job.id);
      if (checked) {
        checkedVisible++;
        checkedVisibleCount++;
        checkedBytes += job.input_bytes || 0;
      }
      if (!changedId || job.id === changedId) encodeState.rowsController?.updateSelection(job.id, checked);
    }
    const checkedCount = ctx.checkedJobIds.size;
    const pill = ctx.$("lbl-encode-sel-pill");
    if (pill) {
      pill.textContent = checkedCount > checkedVisibleCount
        ? `${checkedCount.toLocaleString()} selected`
        : `${checkedCount} selected (${fmtBytes(checkedBytes)})`;
      pill.classList.toggle("hidden", checkedCount === 0);
    }
    ctx.$("btn-desel-all")?.classList.toggle("hidden", checkedCount === 0);
    encodeState.rowsController?.updateMasterSelection(
      selectableVisible > 0 && checkedVisible === selectableVisible,
      checkedVisible > 0 && checkedVisible < selectableVisible,
    );
  }

  function updateEncodeProgressRow(id: string, prog: JobProgressEvent, detailed: boolean): void {
    encodeState.rowsController?.updateProgress(id, buildProgressSummary(prog, detailed));
  }

  return {
    computeMetricBar,
    renderExploreView,
    computeDualProgressMetrics,
    updateDualProgressBarsDom,
    renderEncodeStrip,
    renderBanners,
    closeColFilterPopover,
    serializeActiveTabFilters,
    applySavedTabFilters,
    forgetTabFilters,
    persistActiveTabFiltersIfChanged,
    resetAllEncodeFilters,
    compileEncodeSearchMatcher,
    encodeFilterColumnMatch,
    filterEncodeJobs,
    pruneFilteredOutCheckedJobs,
    sortEncodeJobs,
    syncEncodeFilterControls,
    renderFilterRulesDrawer,
    openColFilterPopover,
    renderEncodeLoadMoreBar,
    hasActiveEncodeFilterOrSort,
    makeEncodePlaceholderRow,
    renderEncodeVirtualWindow,
    updateActiveVirtualWindow,
    renderQueueList,
    renderCompactEncodeList,
    findActiveJobProgress,
    buildEncodeQueueRows,
    renderEncodeRowsSurface,
    renderEncodeRowsSurfaceVirtual,
    syncEncodeSelectionUi,
    updateEncodeProgressRow,
  };
}
