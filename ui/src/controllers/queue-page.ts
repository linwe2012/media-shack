import { setTablePreference } from "../table-views";
import { dequeueWithProgress } from "./output-removal";
import { reportEnqueue, withQueueLaunch } from "./enqueue-result";
import type {
  CompatOverrides,
  EncodeRecipe,
  JobProgressEvent,
  JobRecord,
  QueueTab,
  SpeedSample,
} from "../app-domain";
import { chromeState, showToast, type JobRecipeModalState, type ModalButton } from "../chrome/chrome.svelte";
import { recipesMatchExactly } from "../setup/recipe";
import type { StagedOutputInfo, StartQueueResponse } from "../file-commands";
import { encodingProgressPct, formatBytes as fmtBytes, formatDuration as fmtDuration } from "../format-media";
import { assessTolerantDecodeFromLogs } from "../tolerant-decode-advice";
import { queuePageState } from "../encode/queue-page-state.svelte";
import type {
  QueuePageGroupSummary,
  QueuePageRow,
  QueuePageViewState,
} from "../queue-page-types";
import type { AppContext } from "./context";
import {
  activeMode,
  buildProgressSummary,
  computeDuplicateContentCounts,
  deletableOutputBytes,
  errorGroupKey,
  escapeHtml,
  fmtEncodeTime,
  fmtRatio,
  getReplaceInFlightState,
  isJobOutputLargerThanOriginal,
  isPublishRecoverableJob,
  isQueuedJob,
  jobFileName,
  jobHasDeletableOutput,
  jobVideoInfo,
  knownJobOutputBytes,
  reusedEncodeSource,
  statusBadgeClass,
  statusLabel,
} from "./helpers";

export const QUEUE_COL_DEFAULTS: Record<string, number> = {
  chk: 32,
  rank: 42,
  video: 190,
  recipe: 150,
  source: 76,
  compression: 156,
  bitrate: 136,
  status: 92,
  actions: 204,
};

function fmtQueueBitrateVal(mbps: number): string {
  if (mbps >= 10) return `${mbps.toFixed(1)} Mbps`;
  if (mbps >= 1) return `${mbps.toFixed(2)} Mbps`;
  return `${Math.round(mbps * 1000)} kbps`;
}

function queueJobInputBitrateMbps(job: JobRecord): number | null {
  const dur = job.probe?.format?.duration_secs;
  const isReplaced =
    job.cleanup_outcome === "trashed" ||
    job.output_mode === "replace_original" ||
    (Boolean(job.destination_path) && job.destination_path === job.source_path);
  const probeSize = job.probe?.format?.size_bytes ?? 0;
  const probeSizeMismatch =
    probeSize > 0 &&
    job.input_bytes > 0 &&
    Math.abs(probeSize - job.input_bytes) > Math.max(1024, job.input_bytes / 100);
  if ((isReplaced || probeSizeMismatch) && dur && dur > 0 && job.input_bytes > 0) {
    return (job.input_bytes * 8) / (dur * 1_000_000);
  }
  const br = job.probe?.format?.bit_rate;
  if (br && br > 0) return br / 1_000_000;
  if (dur && dur > 0 && job.input_bytes > 0) return (job.input_bytes * 8) / (dur * 1_000_000);
  return null;
}

export interface QueuePageController {
  getJobLiveProgress: (jobId: string, fallbackProg?: JobProgressEvent | null) => JobProgressEvent | null;
  getOrderedActiveQueueJobs: (queueId: string, jobsOverride?: JobRecord[]) => JobRecord[];
  buildQueueCompressionView: (job: JobRecord, prog: JobProgressEvent | null) => QueuePageRow["compression"];
  buildQueueBitrateDiffView: (job: JobRecord, prog: JobProgressEvent | null) => QueuePageRow["bitrateDiff"];
  syncQueueTelemetry: (job: JobRecord | null, prog: JobProgressEvent | null, history: SpeedSample[]) => void;
  updateQueueTelemetryDom: (prog: JobProgressEvent | null) => void;
  updateEncodeProgressDom: (progress: JobProgressEvent | null) => void;
  updateQueuePageProgressDom: (progress: JobProgressEvent | null) => void;
  openEnqueueConsentModal: (q: QueueTab, resp: StartQueueResponse, jobIds: string[], startNow: boolean) => void;
  openResumeQueueConsentModal: (queueId: string, resp: StartQueueResponse) => void;
  renderTabQueueView: (q: QueueTab | null, tabJobs: JobRecord[]) => void;
}

export function createQueuePageController(ctx: AppContext): QueuePageController {
  let queuePageHighlightedJobId: string | null = null;
  let queuePageHighlightTimer: ReturnType<typeof setTimeout> | null = null;
  let queuePageRowsQueueId: string | null = null;
  let queuePageRowsColsSig: string | null = null;
  let queuePageRowsMountSeq = 0;
  let queuePageVisibleIds = new Set<string>();
  let queuePagePageIds = new Set<string>();
  const queuePageSize = 500;
  let queuePageAllJobs: JobRecord[] = [];
  let queueJobsById = new Map<string, JobRecord>();
  let qpBatchBusy = false;

  function renderActiveQueuePage(): void {
    const q = ctx.activeQueue();
    if (!q) return;
    const buf = ctx.bgBuffersByQueue.get(q.id);
    const jobs = buf ? buf.jobsSlots.filter((job): job is JobRecord => Boolean(job)) : ctx.activeQueueJobs();
    renderTabQueueView(q, jobs);
    ctx.renderActionBar();
  }

  function buildQueueCompressionView(job: JobRecord, prog: JobProgressEvent | null): QueuePageRow["compression"] {
    const knownOut = knownJobOutputBytes(job);
    if (job.status === "completed" && knownOut > 0) {
      const ratio = job.input_bytes > 0 ? job.input_bytes / knownOut : null;
      const saved = ratio ? Math.round((1 - 1 / ratio) * 100) : null;
      const timeStr = fmtEncodeTime(job);
      const dur = job.probe?.format?.duration_secs;
      const speedStr = (dur && dur > 0 && job.encode_elapsed_secs && job.encode_elapsed_secs > 0)
        ? ` (${(dur / job.encode_elapsed_secs).toFixed(2)}x)`
        : "";
      return {
        label: fmtRatio(job.input_bytes, knownOut),
        detail: `Out ${fmtBytes(knownOut)}${timeStr ? ` · ${timeStr}${speedStr}` : ""}`,
        kind: "done",
        warn: saved !== null && saved < 0,
      };
    }
    if (prog?.job_id === job.id) {
      const ratio = prog.est_final_ratio && prog.est_final_ratio > 0 ? prog.est_final_ratio : null;
      const saved = ratio ? Math.round((1 - 1 / ratio) * 100) : null;
      const estimate = ratio && job.input_bytes > 0 ? Math.round(job.input_bytes / ratio) : null;
      const suffix = estimate ? ` → ~${fmtBytes(estimate)}` : "";
      return {
        label: ratio && saved !== null ? `${ratio.toFixed(2)}:1 · ${saved >= 0 ? `${saved}% smaller` : `+${Math.abs(saved)}% larger`}` : "Estimating…",
        detail: `Now ${prog.bytes_written > 0 ? fmtBytes(prog.bytes_written) : "0 B"}${suffix}`,
        kind: "live",
        warn: saved !== null && saved < 0,
      };
    }
    if (knownOut > 0) {
      const ratio = job.input_bytes > 0 ? job.input_bytes / knownOut : null;
      const saved = ratio ? Math.round((1 - 1 / ratio) * 100) : null;
      const timeStr = fmtEncodeTime(job);
      const outKind = job.staged_path
        ? "Staged"
        : (job.status === "canceled" || job.status === "below_savings_target")
          ? "Est."
          : "Out";
      return {
        label: fmtRatio(job.input_bytes, knownOut),
        detail: `${outKind} ${fmtBytes(knownOut)}${timeStr ? ` · ${timeStr}` : ""}`,
        kind: "known",
        warn: saved !== null && saved < 0,
      };
    }
    if (["encoding", "verifying", "publishing"].includes(job.status)) return { label: "Starting…", detail: "", kind: "starting" };
    const stopTimeStr = fmtEncodeTime(job);
    if (stopTimeStr && ["canceled", "interrupted", "failed", "below_savings_target"].includes(job.status)) {
      return {
        label: job.status === "canceled" ? "Canceled" : statusLabel(job.status),
        detail: `Ran ${stopTimeStr}`,
        kind: "known",
      };
    }
    return { label: "—", detail: "", kind: "empty" };
  }

  function buildQueueBitrateDiffView(job: JobRecord, prog: JobProgressEvent | null): QueuePageRow["bitrateDiff"] {
    const inMbps = queueJobInputBitrateMbps(job);
    const dur = job.probe?.format?.duration_secs && job.probe.format.duration_secs > 0 ? job.probe.format.duration_secs : null;
    const knownOut = knownJobOutputBytes(job);
    const formatPair = (inB: number, outB: number, live: boolean) => {
      const diff = outB - inB;
      const isLarger = diff > 0.005;
      const sign = isLarger ? "+" : diff < -0.005 ? "−" : "";
      const prefix = live ? "~" : "";
      return {
        label: `${prefix}${sign}${fmtQueueBitrateVal(Math.abs(diff))}`,
        detail: `${fmtQueueBitrateVal(inB)} → ${fmtQueueBitrateVal(outB)}`,
        warn: isLarger,
      };
    };
    if (job.status === "completed" && knownOut > 0 && inMbps && dur) {
      const outMbps = (knownOut * 8) / (dur * 1_000_000);
      return { ...formatPair(inMbps, outMbps, false), kind: "done" };
    }
    if (prog?.job_id === job.id && inMbps) {
      const ratio = prog.est_final_ratio && prog.est_final_ratio > 0 ? prog.est_final_ratio : null;
      const estOutMbps = ratio
        ? inMbps / ratio
        : (prog.out_time_secs >= 2 && prog.bytes_written > 0 ? (prog.bytes_written * 8) / (prog.out_time_secs * 1_000_000) : null);
      if (estOutMbps && estOutMbps > 0) {
        return { ...formatPair(inMbps, estOutMbps, true), kind: "live" };
      }
      return { label: "Estimating…", detail: `In ${fmtQueueBitrateVal(inMbps)}`, kind: "live" };
    }
    if (knownOut > 0 && inMbps && dur) {
      const outMbps = (knownOut * 8) / (dur * 1_000_000);
      return { ...formatPair(inMbps, outMbps, false), kind: "known" };
    }
    return { label: "—", detail: inMbps ? `In ${fmtQueueBitrateVal(inMbps)}` : "", kind: "empty" };
  }

  function renderSingleMetricChartSvg(
    pts: SpeedSample[],
    opts: {
      getVal: (p: SpeedSample) => number | null | undefined;
      emptyText: string;
      fmtTick: (v: number) => string;
      fmtDotTitle: (v: number) => string;
      refValue?: number;
      refLabel?: string;
      gradId?: string;
      strokeColor?: string;
      stopColor?: string;
      minScaleFloor?: number;
    }
  ): string {
    const {
      getVal,
      emptyText,
      fmtTick,
      fmtDotTitle,
      refValue = 1.0,
      refLabel = "",
      gradId = "qpMetricGrad",
      strokeColor = "var(--accent-text, var(--accent, #3b82f6))",
      stopColor = "var(--accent, #3b82f6)",
      minScaleFloor = 0.25,
    } = opts;
    const valid = (pts || [])
      .map((p) => ({ t: p.elapsed_secs || 0, v: getVal(p) }))
      .filter((p): p is { t: number; v: number } => typeof p.v === "number" && Number.isFinite(p.v) && p.v > 0);
    if (valid.length < 2) {
      return `<div class="muted" style="font-size:11px;padding:18px 0;text-align:center;">${escapeHtml(emptyText)}</div>`;
    }
    const minT = valid[0].t;
    const maxT = Math.max(minT + 1, valid[valid.length - 1].t);
    const rawMax = Math.max(...valid.map((p) => p.v));
    const maxV = Math.max(minScaleFloor, rawMax * 1.15);

    const xPct = (t: number) => ((t - minT) / (maxT - minT)) * 100;
    const yPct = (v: number) => 100 - (Math.min(v, maxV) / maxV) * 100;

    const polyCoords = valid.map((p) => `${xPct(p.t).toFixed(2)},${yPct(p.v).toFixed(2)}`);
    const linePath = `M ${polyCoords.join(" L ")}`;
    const areaPath = `${linePath} L ${xPct(valid[valid.length - 1].t).toFixed(2)},100 L ${xPct(valid[0].t).toFixed(2)},100 Z`;

    const last = valid[valid.length - 1];
    const peak = valid.reduce((a, b) => (b.v > a.v ? b : a), valid[0]);

    const refY = yPct(refValue);
    const showRef = Boolean(refLabel) && maxV >= refValue;
    const refLine = showRef
      ? `<line x1="0" y1="${refY.toFixed(2)}" x2="100" y2="${refY.toFixed(2)}" stroke="currentColor" stroke-opacity="0.32" stroke-width="1" stroke-dasharray="4 3" vector-effect="non-scaling-stroke" />`
      : "";
    const refTag = showRef
      ? `<span class="qp-ref-tag" style="top:${refY.toFixed(2)}%;">${escapeHtml(refLabel)}</span>`
      : "";

    const midT = (minT + maxT) * 0.5;
    return `
      <div class="qp-chart-layout">
        <div class="qp-y-axis">
          <span>${escapeHtml(fmtTick(maxV))}</span>
          <span>${escapeHtml(fmtTick(maxV * 0.5))}</span>
          <span>${escapeHtml(fmtTick(0))}</span>
        </div>
        <div class="qp-plot-col">
          <div class="qp-plot-area">
            <svg class="qp-speed-svg" viewBox="0 0 100 100" preserveAspectRatio="none" style="color:var(--text);">
              <defs>
                <linearGradient id="${escapeHtml(gradId)}" x1="0" y1="0" x2="0" y2="1">
                  <stop offset="0%" stop-color="${stopColor}" stop-opacity="0.30" />
                  <stop offset="100%" stop-color="${stopColor}" stop-opacity="0.02" />
                </linearGradient>
              </defs>
              <line x1="0" y1="0.5" x2="100" y2="0.5" stroke="currentColor" stroke-opacity="0.12" stroke-width="1" stroke-dasharray="3 3" vector-effect="non-scaling-stroke" />
              <line x1="0" y1="50" x2="100" y2="50" stroke="currentColor" stroke-opacity="0.12" stroke-width="1" stroke-dasharray="3 3" vector-effect="non-scaling-stroke" />
              <line x1="0" y1="99.5" x2="100" y2="99.5" stroke="currentColor" stroke-opacity="0.14" stroke-width="1" stroke-dasharray="3 3" vector-effect="non-scaling-stroke" />
              ${refLine}
              <path d="${areaPath}" fill="url(#${escapeHtml(gradId)})" />
              <path d="${linePath}" fill="none" stroke="${strokeColor}" stroke-width="2" stroke-linejoin="round" stroke-linecap="round" vector-effect="non-scaling-stroke" />
            </svg>
            ${refTag}
            <span class="qp-dot-marker qp-dot-peak" style="left:${xPct(peak.t).toFixed(2)}%;top:${yPct(peak.v).toFixed(2)}%;" title="Peak ${escapeHtml(fmtDotTitle(peak.v))}"></span>
            <span class="qp-dot-marker qp-dot-cur" style="left:${xPct(last.t).toFixed(2)}%;top:${yPct(last.v).toFixed(2)}%;background:${strokeColor};" title="Current ${escapeHtml(fmtDotTitle(last.v))}"></span>
          </div>
          <div class="qp-x-axis">
            <span>${fmtDuration(minT)}</span>
            <span>${fmtDuration(midT)}</span>
            <span>${fmtDuration(maxT)}</span>
          </div>
        </div>
      </div>
    `;
  }

  function renderCompareSpeedRatioSvg(pts: SpeedSample[]): string {
    const valid = (pts || []).filter(
      (p): p is SpeedSample & { speed: number; est_final_ratio: number } =>
        Boolean(p && typeof p.speed === "number" && p.speed > 0 && typeof p.est_final_ratio === "number" && p.est_final_ratio > 0)
    );
    if (valid.length < 2) {
      return `<div class="muted" style="font-size:11px;padding:18px 0;text-align:center;">Collecting simultaneous Speed &amp; Est. Size samples… comparison renders once 2+ progress ticks arrive.</div>`;
    }
    const minT = valid[0].elapsed_secs || 0;
    const maxT = Math.max(minT + 1, valid[valid.length - 1].elapsed_secs || 0);
    const maxSp = Math.max(0.25, Math.max(...valid.map((p) => p.speed)) * 1.15);
    const sizePct = (p: { est_final_ratio: number }) => 100 / p.est_final_ratio;
    const maxPct = Math.max(110, Math.max(...valid.map(sizePct)) * 1.1);

    const xPct = (t: number) => ((t - minT) / (maxT - minT)) * 100;
    const ySp = (v: number) => 100 - (Math.min(v, maxSp) / maxSp) * 100;
    const ySz = (v: number) => 100 - (Math.min(v, maxPct) / maxPct) * 100;

    const spPath = `M ${valid.map((p) => `${xPct(p.elapsed_secs).toFixed(2)},${ySp(p.speed).toFixed(2)}`).join(" L ")}`;
    const szPath = `M ${valid.map((p) => `${xPct(p.elapsed_secs).toFixed(2)},${ySz(sizePct(p)).toFixed(2)}`).join(" L ")}`;
    const last = valid[valid.length - 1];
    const lastSz = sizePct(last);
    const midT = (minT + maxT) * 0.5;
    const fmtSp = (v: number) => `${v.toFixed(v >= 2 ? 1 : 2)}x`;
    const fmtSz = (v: number) => `${Math.round(v)}%`;
    const ref100Y = ySz(100);

    return `
      <div class="qp-chart-layout">
        <div class="qp-y-axis qp-y-speed">
          <span>${fmtSp(maxSp)}</span>
          <span>${fmtSp(maxSp * 0.5)}</span>
          <span>0x</span>
        </div>
        <div class="qp-plot-col">
          <div class="qp-plot-area">
            <svg class="qp-speed-svg" viewBox="0 0 100 100" preserveAspectRatio="none" style="color:var(--text);">
              <line x1="0" y1="0.5" x2="100" y2="0.5" stroke="currentColor" stroke-opacity="0.12" stroke-width="1" stroke-dasharray="3 3" vector-effect="non-scaling-stroke" />
              <line x1="0" y1="50" x2="100" y2="50" stroke="currentColor" stroke-opacity="0.12" stroke-width="1" stroke-dasharray="3 3" vector-effect="non-scaling-stroke" />
              <line x1="0" y1="99.5" x2="100" y2="99.5" stroke="currentColor" stroke-opacity="0.14" stroke-width="1" stroke-dasharray="3 3" vector-effect="non-scaling-stroke" />
              <line x1="0" y1="${ref100Y.toFixed(2)}" x2="100" y2="${ref100Y.toFixed(2)}" stroke="var(--ok, #10b981)" stroke-opacity="0.28" stroke-width="1" stroke-dasharray="4 3" vector-effect="non-scaling-stroke" />
              <path d="${spPath}" fill="none" stroke="var(--accent-text, #3b82f6)" stroke-width="2" stroke-linejoin="round" stroke-linecap="round" vector-effect="non-scaling-stroke" />
              <path d="${szPath}" fill="none" stroke="var(--ok, #10b981)" stroke-width="2" stroke-linejoin="round" stroke-linecap="round" stroke-dasharray="5 2.5" vector-effect="non-scaling-stroke" />
            </svg>
            <span class="qp-dot-marker qp-dot-cur" style="left:${xPct(last.elapsed_secs).toFixed(2)}%;top:${ySp(last.speed).toFixed(2)}%;background:var(--accent-text, #3b82f6);" title="Speed ${last.speed.toFixed(2)}x"></span>
            <span class="qp-dot-marker qp-dot-cur" style="left:${xPct(last.elapsed_secs).toFixed(2)}%;top:${ySz(lastSz).toFixed(2)}%;background:var(--ok, #10b981);" title="Est. Size ${lastSz.toFixed(1)}% of original"></span>
          </div>
          <div class="qp-x-axis">
            <span>${fmtDuration(minT)}</span>
            <span>${fmtDuration(midT)}</span>
            <span>${fmtDuration(maxT)}</span>
          </div>
        </div>
        <div class="qp-y-axis qp-y-ratio">
          <span>${fmtSz(maxPct)}</span>
          <span>${fmtSz(maxPct * 0.5)}</span>
          <span>0%</span>
        </div>
      </div>
    `;
  }

  function renderCompressionDistributionHtml(activeJob: JobRecord | null, liveRatio: number | null): string {
    const queueJobs = ctx.activeQueueJobs() || [];
    const buildEntries = (list: JobRecord[]) => {
      const items: Array<{ id: string; name: string; codec: string; bytesIn: number; bytesOut: number; sizePct: number; isLive: boolean }> = [];
      for (const j of list) {
        if (activeJob && j.id === activeJob.id && liveRatio && liveRatio > 0) {
          items.push({
            id: j.id,
            name: jobFileName(j),
            codec: (j.recipe?.codec || "").toUpperCase(),
            bytesIn: j.input_bytes || 0,
            bytesOut: j.input_bytes ? Math.round(j.input_bytes / liveRatio) : 0,
            sizePct: 100 / liveRatio,
            isLive: true,
          });
        } else if (j.status === "completed" && j.input_bytes > 0 && j.output_bytes && j.output_bytes > 0) {
          items.push({
            id: j.id,
            name: jobFileName(j),
            codec: (j.recipe?.codec || "").toUpperCase(),
            bytesIn: j.input_bytes,
            bytesOut: j.output_bytes,
            sizePct: (j.output_bytes / j.input_bytes) * 100,
            isLive: false,
          });
        }
      }
      return items;
    };

    let scopeLabel = "This Tab";
    let entries = buildEntries(queueJobs);
    const snapshot = ctx.getSnapshot();
    if (entries.length < 2) {
      const wsEntries = buildEntries(snapshot?.jobs || []);
      if (wsEntries.length > entries.length) {
        entries = wsEntries;
        scopeLabel = "Workspace Files";
      }
    }
    entries.sort((a, b) => a.sizePct - b.sizePct);

    if (entries.length === 0) {
      return `
        <div class="qp-dist-section">
          <div class="qp-dist-head">
            <strong>Output Size Distribution (% of Original)</strong>
            <span class="muted">No completed or estimated file sizes yet</span>
          </div>
        </div>`;
    }

    const avgPct = entries.reduce((s, e) => s + e.sizePct, 0) / entries.length;
    const minPct = entries[0].sizePct;
    const maxPct = entries[entries.length - 1].sizePct;
    const scaleMax = Math.max(100, maxPct * 1.05);

    const buckets = [
      { label: "< 25% of orig", count: entries.filter((e) => e.sizePct < 25).length },
      { label: "25 – 50%", count: entries.filter((e) => e.sizePct >= 25 && e.sizePct < 50).length },
      { label: "50 – 75%", count: entries.filter((e) => e.sizePct >= 50 && e.sizePct < 75).length },
      { label: "75%+", count: entries.filter((e) => e.sizePct >= 75).length },
    ];

    const bucketsHtml = buckets.map((b) => {
      const pct = (b.count / entries.length) * 100;
      return `
        <div class="qp-dist-bucket">
          <div class="qp-dist-bucket-top">
            <span>${b.label}</span>
            <strong class="tabular-nums">${b.count}</strong>
          </div>
          <div class="qp-dist-bucket-bar"><div class="qp-dist-bucket-fill" style="width:${pct.toFixed(1)}%"></div></div>
        </div>`;
    }).join("");

    const barsHtml = entries.map((e) => {
      const savedPct = Math.round(100 - e.sizePct);
      const wPct = Math.min(100, (e.sizePct / scaleMax) * 100);
      return `
        <div class="qp-dist-row ${e.isLive ? "is-live" : ""}" title="${escapeHtml(e.name)} · ${fmtBytes(e.bytesIn)} → ${fmtBytes(e.bytesOut)} (${e.sizePct.toFixed(1)}% of original)">
          <div class="qp-dist-name truncate">
            ${e.isLive ? `<span class="qp-live-tag">LIVE</span>` : ""}
            <span>${escapeHtml(e.name)}</span>
          </div>
          <div class="qp-dist-bar-track">
            <div class="qp-dist-bar-fill ${e.isLive ? "is-live" : ""}" style="width:${wPct.toFixed(1)}%"></div>
          </div>
          <div class="qp-dist-val tabular-nums">${e.sizePct.toFixed(0)}% <span class="muted">(${savedPct >= 0 ? `-${savedPct}%` : `+${Math.abs(savedPct)}%`})</span></div>
        </div>`;
    }).join("");

    return `
      <div class="qp-dist-section">
        <div class="qp-dist-head">
          <strong>Output Size Distribution (% of Original) · ${escapeHtml(scopeLabel)}</strong>
          <span class="muted tabular-nums">${entries.length} file${entries.length === 1 ? "" : "s"} · Avg ${avgPct.toFixed(0)}% · Range ${minPct.toFixed(0)}–${maxPct.toFixed(0)}%</span>
        </div>
        <div class="qp-dist-buckets">${bucketsHtml}</div>
        <div class="qp-dist-list">${barsHtml}</div>
      </div>
    `;
  }

  function computeQueueTelemetryState(job: JobRecord | null, prog: JobProgressEvent | null, history: SpeedSample[]) {
    if (!job) return null;
    const p = prog && prog.job_id === job.id ? prog : null;
    const dur = p?.duration_secs || jobVideoInfo(job).dur || 0;
    const outTime = p?.out_time_secs || 0;
    const pct = encodingProgressPct(outTime, dur);
    const bytesOut = p?.bytes_written || 0;
    const ratio = p?.est_final_ratio || null;
    const estFinalBytes = ratio && ratio > 0 ? Math.round(job.input_bytes / ratio) : null;
    const estSizePct = ratio && ratio > 0 ? 100 / ratio : null;
    const savedPct = estSizePct !== null ? Math.round(100 - estSizePct) : null;
    const outMbps = outTime > 1 && bytesOut > 0 ? ((bytesOut * 8) / outTime / 1_000_000).toFixed(2) : null;

    const pts = (history || []).filter((x): x is SpeedSample & { speed: number } => typeof x.speed === "number" && x.speed > 0);
    const curSpeed = p?.speed ?? (pts.length ? pts[pts.length - 1].speed : null);
    const avgSpeed = pts.length ? pts.reduce((s, x) => s + x.speed, 0) / pts.length : curSpeed;
    const peakSpeed = pts.length ? Math.max(...pts.map((x) => x.speed)) : curSpeed;

    const sizePctPts = pts
      .filter((x): x is SpeedSample & { speed: number; est_final_ratio: number } => typeof x.est_final_ratio === "number" && x.est_final_ratio > 0)
      .map((x) => 100 / x.est_final_ratio);
    const curRatio = ratio ?? (pts.length ? [...pts].reverse().find((x) => typeof x.est_final_ratio === "number" && x.est_final_ratio > 0)?.est_final_ratio ?? null : null);
    const curSizePct = estSizePct ?? (sizePctPts.length ? sizePctPts[sizePctPts.length - 1] : null);
    const avgSizePct = sizePctPts.length ? sizePctPts.reduce((s, v) => s + v, 0) / sizePctPts.length : curSizePct;
    const minSizePct = sizePctPts.length ? Math.min(...sizePctPts) : curSizePct;

    const ratioIsLarger = estSizePct !== null && estSizePct > 100;
    const ratioMain = estSizePct !== null ? `${estSizePct.toFixed(1)}%` : "Estimating…";
    const ratioDeltaText = savedPct !== null
      ? (savedPct >= 0 ? `${savedPct}% smaller` : `+${Math.abs(savedPct)}% larger`)
      : "";
    const ratioSub = estSizePct !== null
      ? `${ratioDeltaText} · Est. ${fmtBytes(estFinalBytes ?? 0)}${dur > 0 && outTime / dur < 0.10 ? " (early)" : ""}`
      : (outTime > 0 ? "Waiting for ≥2s output data" : `Original: 100% (${fmtBytes(job.input_bytes)})`);

    const outMain = bytesOut > 0 ? fmtBytes(bytesOut) : "0 B";
    const outSub = `of ${fmtBytes(job.input_bytes)}${outMbps ? ` · ~${outMbps} Mbps out` : ""}`;

    const speedMain = curSpeed ? `${curSpeed.toFixed(2)}x` : "—";
    const speedSubParts: string[] = [];
    if (p?.fps) speedSubParts.push(`${p.fps.toFixed(1)} fps`);
    if (avgSpeed) speedSubParts.push(`Avg ${avgSpeed.toFixed(2)}x`);
    if (peakSpeed) speedSubParts.push(`Peak ${peakSpeed.toFixed(2)}x`);
    const speedSub = speedSubParts.length ? speedSubParts.join(" · ") : "Measuring speed…";

    const progMain = `${pct.toFixed(1)}%`;
    const progSub = `${fmtDuration(outTime)} / ${dur > 0 ? fmtDuration(dur) : "—"} · ETA ${p?.eta_secs ? fmtDuration(p.eta_secs) : "—"}`;
    const elapsedText = `Elapsed ${p ? fmtDuration(p.elapsed_secs) : "—"}`;

    let chartTitle = "Encode Speed Over Time";
    let chartLegend = "";
    let chartBody = "";
    const metric = ctx.getTelemetryChartMetric();

    if (metric === "ratio") {
      chartTitle = "Est. Output Size (% of Original) Over Time";
      chartLegend = `Now ${curSizePct !== null ? curSizePct.toFixed(1) + "%" : "—"} · Avg ${avgSizePct !== null ? avgSizePct.toFixed(1) + "%" : "—"} · Min ${minSizePct !== null ? minSizePct.toFixed(1) + "%" : "—"}`;
      chartBody = renderSingleMetricChartSvg(pts, {
        getVal: (x) => (typeof x.est_final_ratio === "number" && x.est_final_ratio > 0 ? 100 / x.est_final_ratio : null),
        emptyText: "Collecting estimated output size samples… curve renders once 2+ progress ticks arrive.",
        fmtTick: (v) => `${Math.round(v)}%`,
        fmtDotTitle: (v) => `${v.toFixed(1)}% of original`,
        refValue: 100,
        refLabel: "100% original",
        gradId: "qpRatioGrad",
        strokeColor: "var(--ok, #10b981)",
        stopColor: "var(--ok, #10b981)",
        minScaleFloor: 110,
      }) + renderCompressionDistributionHtml(job, curRatio);
    } else if (metric === "compare") {
      chartTitle = "Speed vs. Est. Output Size (%)";
      chartLegend = `<span style="color:var(--accent-text, #3b82f6);">━ Speed ${curSpeed ? curSpeed.toFixed(2) + "x" : "—"}</span> · <span style="color:var(--ok, #10b981);">┅ Est. Size ${curSizePct !== null ? curSizePct.toFixed(1) + "%" : "—"}</span>`;
      chartBody = renderCompareSpeedRatioSvg(pts);
    } else {
      chartBody = renderSingleMetricChartSvg(pts, {
        getVal: (x) => x.speed,
        emptyText: "Collecting live speed samples… diagram renders once 2+ progress ticks arrive.",
        fmtTick: (v) => `${v.toFixed(v >= 2 ? 1 : 2)}x`,
        fmtDotTitle: (v) => `${v.toFixed(2)}x`,
        refValue: 1.0,
        refLabel: "1.0x realtime",
        gradId: "qpSpeedGrad",
        strokeColor: "var(--accent-text, var(--accent, #3b82f6))",
        stopColor: "var(--accent, #3b82f6)",
        minScaleFloor: 0.25,
      });
    }

    return {
      pct,
      elapsedText,
      ratioIsLarger,
      ratioMain,
      ratioSub,
      outMain,
      outSub,
      speedMain,
      speedSub,
      progMain,
      progSub,
      chartTitle,
      chartLegend,
      chartBody,
    };
  }

  function getJobLiveProgress(jobId: string, fallbackProg?: JobProgressEvent | null): JobProgressEvent | null {
    if (fallbackProg && fallbackProg.job_id === jobId) return fallbackProg;
    const snapshot = ctx.getSnapshot();
    if (Array.isArray(snapshot?.active_progresses)) {
      const found = snapshot.active_progresses.find((p) => p.job_id === jobId);
      if (found) return found;
    }
    if (snapshot?.active_progress?.job_id === jobId) return snapshot.active_progress;
    return null;
  }

  function getOrderedActiveQueueJobs(queueId: string, jobsOverride?: JobRecord[]): JobRecord[] {
    const snapshot = ctx.getSnapshot();
    const pool = jobsOverride || (snapshot?.jobs || []).filter((j) => j.queue_id === queueId);
    const active = pool.filter((j) => ["encoding", "verifying", "publishing"].includes(j.status));
    if (active.length <= 1) return active;
    return [...active].sort((a, b) => {
      const oa = ctx.encodeRunOrder.get(a.id);
      const ob = ctx.encodeRunOrder.get(b.id);
      if (oa !== undefined && ob !== undefined && oa !== ob) return oa - ob;
      if (oa !== undefined) return -1;
      if (ob !== undefined) return 1;
      const ea = getJobLiveProgress(a.id)?.elapsed_secs ?? 0;
      const eb = getJobLiveProgress(b.id)?.elapsed_secs ?? 0;
      if (Math.abs(eb - ea) > 0.001) return eb - ea;
      if (a.position !== b.position) return a.position - b.position;
      return a.id.localeCompare(b.id);
    });
  }

  function resolveTelemetryTargetJob(queueId: string, jobsOverride?: JobRecord[]): JobRecord | null {
    const running = getOrderedActiveQueueJobs(queueId, jobsOverride);
    if (running.length === 0) {
      ctx.setTelemetrySelectedJobId(null);
      return null;
    }
    const selId = ctx.getTelemetrySelectedJobId();
    if (selId) {
      const selected = running.find((j) => j.id === selId);
      if (selected) return selected;
    }
    ctx.setTelemetrySelectedJobId(running[0].id);
    return running[0];
  }

  function syncQueueTelemetry(job: JobRecord | null, prog: JobProgressEvent | null, history: SpeedSample[]) {
    if (!job) {
      queuePageState.telemetry = null;
      return;
    }
    const targetProg = getJobLiveProgress(job.id, prog);
    const s = computeQueueTelemetryState(job, targetProg, history);
    if (!s) {
      queuePageState.telemetry = null;
      return;
    }
    const runningJobs = getOrderedActiveQueueJobs(job.queue_id);
    const extraCount = Math.max(0, runningJobs.length - 1);
    const summaryParts = [s.progMain];
    if (s.speedMain && s.speedMain !== "—") summaryParts.push(s.speedMain);
    const etaMatch = s.progSub.match(/ETA\s+[^·]+/);
    if (etaMatch) summaryParts.push(etaMatch[0].trim());
    if (s.ratioMain && s.ratioMain !== "Estimating…") summaryParts.push(`Est. ${s.ratioMain}`);
    const runningItems = runningJobs.length > 1
      ? runningJobs.map((rj) => {
          const rp = getJobLiveProgress(rj.id);
          const dur = rp?.duration_secs || rj.probe?.format?.duration_secs || 0;
          const pct = ["verifying", "publishing"].includes(rj.status)
            ? 99
            : (rp ? encodingProgressPct(rp.out_time_secs, dur) : 0);
          const spd = rp?.speed && rp.speed > 0 ? `${rp.speed.toFixed(2)}x` : "";
          const eta = rp?.eta_secs && rp.eta_secs > 0 ? `ETA ${fmtDuration(rp.eta_secs)}` : "";
          const meta = [`${pct.toFixed(1)}%`, spd, eta].filter(Boolean).join(" · ");
          return { id: rj.id, fileName: jobFileName(rj), pct, meta, active: rj.id === job.id };
        })
      : [];
    const refreshTelemetry = () => {
      const aq = ctx.activeQueue();
      const aJob = aq ? resolveTelemetryTargetJob(aq.id) : null;
      syncQueueTelemetry(aJob, aJob ? getJobLiveProgress(aJob.id) : null, ctx.getLiveSpeedHistory());
    };
    const metricRaw = ctx.getTelemetryChartMetric();
    const chartMetric: "speed" | "ratio" | "compare" =
      metricRaw === "ratio" || metricRaw === "compare" ? metricRaw : "speed";
    queuePageState.telemetry = {
      jobId: job.id,
      statusLabel: statusLabel(job.status),
      fileName: jobFileName(job),
      sourcePath: job.source_path,
      oneLineStats: summaryParts.join(" · "),
      extraCount,
      runningCount: runningJobs.length,
      elapsedText: s.elapsedText,
      detailsExpanded: ctx.getTelemetryDetailsExpanded(),
      chartExpanded: ctx.getTelemetryChartExpanded(),
      chartMetric,
      runningItems,
      ratioIsLarger: s.ratioIsLarger,
      ratioMain: s.ratioMain,
      ratioSub: s.ratioSub,
      outMain: s.outMain,
      outSub: s.outSub,
      speedMain: s.speedMain,
      speedSub: s.speedSub,
      progMain: s.progMain,
      progSub: s.progSub,
      chartTitle: s.chartTitle,
      chartLegendHtml: s.chartLegend,
      chartBodyHtml: s.chartBody,
      onToggleDetails: () => {
        ctx.setTelemetryDetailsExpanded(!ctx.getTelemetryDetailsExpanded());
        refreshTelemetry();
      },
      onPickJob: (jid) => {
        ctx.setTelemetrySelectedJobId(jid);
        refreshTelemetry();
      },
      onToggleChart: () => {
        ctx.setTelemetryChartExpanded(!ctx.getTelemetryChartExpanded());
        refreshTelemetry();
      },
      onSelectMetric: (nextMetric, fromKpi) => {
        if (fromKpi && ctx.getTelemetryChartExpanded() && ctx.getTelemetryChartMetric() === nextMetric) {
          ctx.setTelemetryChartExpanded(false);
        } else {
          ctx.setTelemetryChartMetric(nextMetric);
          ctx.setTelemetryChartExpanded(true);
        }
        refreshTelemetry();
      },
    };
  }

  function updateQueueTelemetryDom(prog: JobProgressEvent | null) {
    const aq = ctx.activeQueue();
    if (!aq || !prog?.queue_id || prog.queue_id !== aq.id) return;
    const targetJob = resolveTelemetryTargetJob(aq.id);
    if (!targetJob) return;
    syncQueueTelemetry(targetJob, getJobLiveProgress(targetJob.id, prog), ctx.getLiveSpeedHistory());
  }

  function updateEncodeProgressDom(progress: JobProgressEvent | null) {
    if (!progress?.job_id) return;
    const aq = ctx.activeQueue();
    if (aq && progress.queue_id === aq.id) {
      ctx.updateDualProgressBarsDom(aq, ctx.activeQueueJobs(), progress);
    }
    const job = ctx.getEncodeJobsById().get(progress.job_id);
    if (!job || job.status !== "encoding") return;
    ctx.updateEncodeProgressRow(job.id, progress, false);
  }

  function updateQueuePageProgressDom(progress: JobProgressEvent | null) {
    const aq = ctx.activeQueue();
    if (aq && progress?.queue_id === aq.id) {
      ctx.updateDualProgressBarsDom(aq, ctx.activeQueueJobs(), progress);
    }
    updateQueueTelemetryDom(progress);
    if (!progress?.job_id) return;
    const job = queueJobsById.get(progress.job_id);
    if (!job || job.status !== "encoding") return;
    queuePageState.rowsController?.updateProgress(job.id, buildProgressSummary(progress, true), buildQueueCompressionView(job, progress), buildQueueBitrateDiffView(job, progress));
  }

  function normalizeCompatOverrides(...sources: Array<Partial<CompatOverrides> | null | undefined>): CompatOverrides {
    const out: CompatOverrides = {
      allow_mp4_audio_aac_fallback: false,
      allow_mp4_sub_mov_text_fallback: false,
      omit_incompatible_tracks: false,
      selected_video_stream: null,
      allow_deinterlace: false,
      allow_pix_fmt_convert: false,
      allow_hdr_encode: false,
      tonemap_hdr_to_sdr: false,
      force_override_gates: false,
    };
    for (const src of sources) {
      if (!src) continue;
      if (src.allow_mp4_audio_aac_fallback !== undefined) out.allow_mp4_audio_aac_fallback = src.allow_mp4_audio_aac_fallback;
      if (src.allow_mp4_sub_mov_text_fallback !== undefined) out.allow_mp4_sub_mov_text_fallback = src.allow_mp4_sub_mov_text_fallback;
      if (src.omit_incompatible_tracks !== undefined) out.omit_incompatible_tracks = src.omit_incompatible_tracks;
      if (src.selected_video_stream !== undefined) out.selected_video_stream = src.selected_video_stream;
      if (src.allow_deinterlace !== undefined) out.allow_deinterlace = src.allow_deinterlace;
      if (src.allow_pix_fmt_convert !== undefined) out.allow_pix_fmt_convert = src.allow_pix_fmt_convert;
      if (src.allow_hdr_encode !== undefined) out.allow_hdr_encode = src.allow_hdr_encode;
      if (src.tonemap_hdr_to_sdr !== undefined) out.tonemap_hdr_to_sdr = src.tonemap_hdr_to_sdr;
      if (src.force_override_gates !== undefined) out.force_override_gates = src.force_override_gates;
    }
    return out;
  }

  function openJobRecipeModal(job: JobRecord) {
    const isListed = job.status === "listed";
    const isEditable = [
      "ready",
      "queued",
      "needs_attention",
      "failed",
      "canceled",
      "interrupted",
    ].includes(job.status);
    const baseRecipe = isListed ? (ctx.activeQueue()?.recipe ?? job.recipe) : job.recipe;
    const draftRecipe: EncodeRecipe = structuredClone(baseRecipe);
    const draftCompat: CompatOverrides = normalizeCompatOverrides(
      baseRecipe.compat_overrides,
      job.compat_overrides,
    );
    draftRecipe.compat_overrides = { ...draftCompat };
    const isMock = String(job.source_path || "").startsWith("mock://");
    const canRequeue = !isMock;
    const requeueBlockedReason = isMock
      ? "Sample/mock items cannot be re-queued."
      : null;
    const origDest = job.destination_path || "";
    let trackedAutoDest = origDest;
    let destSeq = 0;
    const presets = (ctx.getSnapshot()?.named_presets || []).filter((p) => !p.playground_only);

    const getLiveModalState = (): JobRecipeModalState => {
      const body = chromeState.modal?.body;
      if (body && body.kind === "jobRecipe") return body.state;
      return modalState;
    };

    const refreshAutoDestination = (recipeForPath: EncodeRecipe) => {
      const live = getLiveModalState();
      const curDest = (live.destinationPath || "").trim();
      const isAuto = !curDest || curDest === trackedAutoDest || curDest === origDest;
      if (!isAuto) return;
      const seq = ++destSeq;
      void ctx
        .invoke<string>("preview_job_destination_path", {
          jobId: job.id,
          recipe: recipeForPath,
        })
        .then((nextDest) => {
          if (seq !== destSeq) return;
          const curLive = getLiveModalState();
          const nowDest = (curLive.destinationPath || "").trim();
          if (!nowDest || nowDest === trackedAutoDest || nowDest === origDest) {
            trackedAutoDest = nextDest;
            curLive.destinationPath = nextDest;
            modalState.destinationPath = nextDest;
          }
        })
        .catch(() => {});
    };

    const hasDuplicateQueuedRecipe = (candidate: EncodeRecipe): boolean => {
      const src = (job.source_path || "").trim();
      if (!src) return false;
      const jobsInQueue = ctx.activeQueueJobs();
      return jobsInQueue.some((other) => {
        if (other.status === "listed") return false;
        if ((other.source_path || "").trim() !== src) return false;
        const effOther: EncodeRecipe = {
          ...other.recipe,
          compat_overrides: normalizeCompatOverrides(other.recipe.compat_overrides, other.compat_overrides),
        };
        return recipesMatchExactly(effOther, candidate);
      });
    };

    const modalState: JobRecipeModalState = {
      fileName: jobFileName(job),
      statusLabel: statusLabel(job.status),
      isListed,
      isEditable,
      canRequeue,
      requeueBlockedReason,
      confirmDupRequeue: false,
      recipe: draftRecipe,
      compatOverrides: draftCompat,
      presets,
      destinationPath: origDest,
      originalDestinationPath: origDest,
      onUpdateRecipe: (mutate) => {
        const live = getLiveModalState();
        const prev = live.recipe;
        const nextRecipe: EncodeRecipe = {
          ...live.recipe,
          compat_overrides: { ...live.compatOverrides },
        };
        mutate(nextRecipe);
        const nextCompat: CompatOverrides = normalizeCompatOverrides(nextRecipe.compat_overrides);
        nextRecipe.compat_overrides = { ...nextCompat };
        live.confirmDupRequeue = false;
        live.recipe = nextRecipe;
        live.compatOverrides = nextCompat;
        modalState.confirmDupRequeue = false;
        modalState.recipe = nextRecipe;
        modalState.compatOverrides = nextCompat;
        if (
          prev.family !== nextRecipe.family ||
          prev.codec !== nextRecipe.codec ||
          prev.container !== nextRecipe.container ||
          prev.variant !== nextRecipe.variant ||
          prev.max_height !== nextRecipe.max_height
        ) {
          refreshAutoDestination(nextRecipe);
        }
      },
      onUpdateCompat: (mutate) => {
        const live = getLiveModalState();
        const nextCompat: CompatOverrides = normalizeCompatOverrides(live.compatOverrides);
        mutate(nextCompat);
        const nextRecipe: EncodeRecipe = {
          ...live.recipe,
          compat_overrides: { ...nextCompat },
        };
        live.confirmDupRequeue = false;
        live.compatOverrides = nextCompat;
        live.recipe = nextRecipe;
        modalState.confirmDupRequeue = false;
        modalState.compatOverrides = nextCompat;
        modalState.recipe = nextRecipe;
      },
      onChoosePreset: (presetId) => {
        const live = getLiveModalState();
        const found = live.presets.find((p) => p.id === presetId);
        if (!found) return;
        const nextRecipe: EncodeRecipe = structuredClone(found.recipe);
        nextRecipe.preset_name = found.name;
        const nextCompat: CompatOverrides = normalizeCompatOverrides(nextRecipe.compat_overrides);
        nextRecipe.compat_overrides = { ...nextCompat };
        live.confirmDupRequeue = false;
        live.recipe = nextRecipe;
        live.compatOverrides = nextCompat;
        modalState.confirmDupRequeue = false;
        modalState.recipe = nextRecipe;
        modalState.compatOverrides = nextCompat;
        refreshAutoDestination(nextRecipe);
      },
      onSavePreset: async (name, overwriteId) => {
        const live = getLiveModalState();
        const recipeToSave: EncodeRecipe = {
          ...live.recipe,
          compat_overrides: { ...live.compatOverrides },
          preset_name: name,
        };
        try {
          await ctx.invoke("save_named_preset", {
            name,
            recipe: recipeToSave,
            id: overwriteId,
            playgroundOnly: false,
          });
          await ctx.refreshSnapshot();
          const updatedPresets = (ctx.getSnapshot()?.named_presets || []).filter((p) => !p.playground_only);
          live.presets = updatedPresets;
          live.recipe = { ...live.recipe, preset_name: name };
          modalState.presets = updatedPresets;
          modalState.recipe = live.recipe;
          showToast(overwriteId ? `Updated preset "${name}".` : `Saved preset "${name}".`, "success");
        } catch (error) {
          showToast(String(error), "warn");
          throw error;
        }
      },
      onDeletePreset: async (presetId) => {
        const live = getLiveModalState();
        const target = live.presets.find((p) => p.id === presetId);
        try {
          await ctx.invoke("delete_named_preset", { id: presetId });
          await ctx.refreshSnapshot();
          const updatedPresets = (ctx.getSnapshot()?.named_presets || []).filter((p) => !p.playground_only);
          live.presets = updatedPresets;
          if (target && live.recipe.preset_name === target.name) {
            live.recipe = { ...live.recipe, preset_name: null };
          }
          modalState.presets = updatedPresets;
          modalState.recipe = live.recipe;
          showToast(target ? `Deleted preset "${target.name}".` : "Deleted preset.", "info");
        } catch (error) {
          showToast(String(error), "warn");
        }
      },
    };

    const actions: ModalButton[] = [
      {
        label: "Cancel",
        cls: "btn btn-ghost",
        onClick: () => {
          const live = getLiveModalState();
          if (live.confirmDupRequeue) {
            live.confirmDupRequeue = false;
            modalState.confirmDupRequeue = false;
            return;
          }
          ctx.closeModal();
        },
      },
    ];
    if (canRequeue) {
      const baseLabel = isListed || isEditable ? "Enqueue with Recipe" : "Re-queue with Recipe";
      const confirmLabel = isListed || isEditable ? "Confirm Enqueue" : "Confirm Re-queue";
      const baseCls = isEditable ? "btn btn-secondary" : "btn btn-primary";
      actions.push({
        label: baseLabel,
        cls: baseCls,
        getLabel: () => (getLiveModalState().confirmDupRequeue ? confirmLabel : baseLabel),
        getCls: () => (getLiveModalState().confirmDupRequeue ? "btn btn-warn" : baseCls),
        onClick: async () => {
          const live = getLiveModalState();
          const finalCompat = { ...live.compatOverrides };
          const finalRecipe: EncodeRecipe = {
            ...live.recipe,
            compat_overrides: finalCompat,
          };
          if (!live.confirmDupRequeue && hasDuplicateQueuedRecipe(finalRecipe)) {
            live.confirmDupRequeue = true;
            modalState.confirmDupRequeue = true;
            return;
          }
          const trimmedDest = live.destinationPath.trim();
          const destArg = trimmedDest && (isListed || trimmedDest !== origDest) ? trimmedDest : null;
          try {
            await ctx.invoke("requeue_job_with_recipe", {
              jobId: job.id,
              recipe: finalRecipe,
              compatOverrides: finalCompat,
              destinationPath: destArg,
            });
            ctx.closeModal();
            showToast(
              isListed || isEditable ? "Enqueued with updated recipe." : "Queued a new copy with updated recipe.",
              "success",
            );
            await ctx.refreshSnapshot();
          } catch (error) {
            showToast(String(error), "warn");
          }
        },
      });
    }
    if (isEditable) {
      actions.push({
        label: "Apply Job Changes",
        cls: "btn btn-primary",
        onClick: async () => {
          const live = getLiveModalState();
          const finalCompat = { ...live.compatOverrides };
          const finalRecipe: EncodeRecipe = {
            ...live.recipe,
            compat_overrides: finalCompat,
          };
          const trimmedDest = live.destinationPath.trim();
          try {
            await ctx.invoke("update_pending_job", {
              jobId: job.id,
              patch: {
                recipe: finalRecipe,
                compat_overrides: finalCompat,
                destination_path: trimmedDest || null,
              },
            });
            ctx.closeModal();
            await ctx.refreshSnapshot();
          } catch (error) {
            showToast(String(error), "warn");
          }
        },
      });
    }

    const title = isListed
      ? "Enqueue with Recipe"
      : isEditable
        ? "Edit Job Recipe & Destination"
        : "Job Recipe Details & Re-queue";
    ctx.openModalEl(title, { kind: "jobRecipe", state: modalState }, actions);
    if (isListed) {
      refreshAutoDestination(draftRecipe);
    }
  }

  function openEnqueueConsentModal(q: QueueTab, resp: StartQueueResponse, jobIds: string[], startNow: boolean) {
    ctx.openModalEl(
      "Confirm Batch Source Cleanup",
      {
        kind: "message",
        paragraphs: [
          {
            segments: [
              { text: `Automatic Trash is enabled for "${q.name}".`, bold: true },
              { text: ` Move ${resp.consent_jobs.length} verified originals (${fmtBytes(resp.consent_total_bytes)}) to OS Trash after full decode verification?` },
            ],
          },
        ],
      },
      [
        {
          label: "Cancel",
          cls: "btn btn-ghost",
          onClick: ctx.closeModal,
        },
        {
          label: "Keep originals (recommended)",
          cls: "btn btn-primary",
          onClick: () => withQueueLaunch("Applying Keep Originals and checking video paths…", async () => {
            if (ctx.activeQueue()?.id !== q.id) throw new Error("Queue changed. Re-open the confirmation.");
            await ctx.patchActiveQueueSettings((patch) => { patch.cleanup_policy = "keep_originals"; }, q.id);
            ctx.closeModal();
            const result = await ctx.invoke<StartQueueResponse>("enqueue_jobs", {
              queueId: q.id, jobIds, startNow, consentConfirmed: false,
            });
            if (result.requires_cleanup_consent) throw new Error("Queue changed. Review cleanup again.");
            reportEnqueue(ctx, result);
          }),
        },
        {
          label: `Trash ${resp.consent_jobs.length} verified originals`,
          cls: "btn btn-danger",
          onClick: () => withQueueLaunch("Rechecking selected videos and cleanup approval…", async () => {
            ctx.closeModal();
            const result = await ctx.invoke<StartQueueResponse>("enqueue_jobs", {
              queueId: q.id, jobIds, startNow, consentConfirmed: true,
              consentBatchId: resp.consent_batch_id,
            });
            if (result.requires_cleanup_consent) throw new Error("Queue changed. Review cleanup again.");
            reportEnqueue(ctx, result);
          }),
        },
      ]
    );
  }

  function openResumeQueueConsentModal(queueId: string, resp: StartQueueResponse) {
    ctx.openModalEl(
      "Confirm Automatic Cleanup",
      {
        kind: "message",
        paragraphs: [
          {
            segments: [
              { text: "Trash after verification is enabled", bold: true },
              { text: ` on ${resp.consent_jobs.length} queued file(s) (${fmtBytes(resp.consent_total_bytes)}).` },
            ],
          },
        ],
      },
      [
        {
          label: "Cancel",
          cls: "btn btn-ghost",
          onClick: ctx.closeModal,
        },
        {
          label: "Confirm & Resume Queue",
          cls: "btn btn-danger",
          onClick: () => withQueueLaunch("Rechecking this queue and cleanup approval…", async () => {
            ctx.closeModal();
            const result = await ctx.invoke<StartQueueResponse>("start_queue", {
              queueId, consentConfirmed: true, consentBatchId: resp.consent_batch_id,
            });
            if (!result.started) throw new Error("Queue changed. Review cleanup again.");
          }),
        },
      ]
    );
  }

  function buildQueuePageRows(q: QueueTab, allQueued: JobRecord[], visibleIds: Set<string>, progress: JobProgressEvent | null, activeSameVideoPath: string | null): QueuePageRow[] {
    const snapshot = ctx.getSnapshot();
    const waitIndex = new Map<string, { position: number; total: number }>();
    const waitingByQueue = new Map<string, JobRecord[]>();
    const sameSourceCounts = new Map<string, number>();
    const sameSourcePresets = new Map<string, Set<string>>();
    const duplicateContentCounts = computeDuplicateContentCounts(allQueued);
    const replacedBySource = new Map<string, { jobId: string; rank: number }>();
    const pendingBySource = new Map<string, number>();
    const recoverableErrorCounts = new Map<string, number>();
    for (let i = 0; i < allQueued.length; i++) {
      const job = allQueued[i];
      if (isPublishRecoverableJob(job)) {
        const errKey = errorGroupKey(job);
        recoverableErrorCounts.set(errKey, (recoverableErrorCounts.get(errKey) || 0) + 1);
      }
      const sp = (job.source_path || "").trim();
      if (sp) {
        if (["queued", "ready", "probing", "encoding", "verifying", "publishing"].includes(job.status)) {
          pendingBySource.set(sp, (pendingBySource.get(sp) || 0) + 1);
        }
        sameSourceCounts.set(sp, (sameSourceCounts.get(sp) || 0) + 1);
        const recipeKey = job.recipe.family === "remux"
          ? `remux:${job.recipe.container}`
          : `${job.recipe.codec}:${job.recipe.crf}:${job.recipe.container}:${job.recipe.preset_name || ""}`;
        let presets = sameSourcePresets.get(sp);
        if (!presets) {
          presets = new Set<string>();
          sameSourcePresets.set(sp, presets);
        }
        presets.add(recipeKey);
        if (
          job.status === "completed"
          && (job.cleanup_outcome === "trashed" || job.output_mode === "replace_original" || job.destination_path === job.source_path)
          && !replacedBySource.has(sp)
        ) {
          replacedBySource.set(sp, { jobId: job.id, rank: i + 1 });
        }
      }
      if (!["ready", "queued"].includes(job.status)) continue;
      const group = waitingByQueue.get(job.queue_id) || [];
      group.push(job);
      waitingByQueue.set(job.queue_id, group);
    }
    for (const [, jobs] of waitingByQueue) jobs.forEach((job, position) => waitIndex.set(job.id, { position, total: jobs.length }));

    return allQueued.map((job, index) => {
      const info = jobVideoInfo(job);
      const isBusy = ["probing", "encoding", "verifying", "publishing"].includes(job.status);
      const isWaiting = ["ready", "queued"].includes(job.status);
      const isStoppable = isBusy || isWaiting;
      const isSuspended = job.status === "encoding" && Boolean(snapshot?.suspended_job_ids?.includes(job.id));
      const active = ctx.findActiveJobProgress(job.id) || (progress?.job_id === job.id ? progress : null);
      const status = job.status === "completed"
        ? "Done"
        : isSuspended ? "Paused"
          : active ? "Encoding"
            : ["encoding", "verifying", "publishing", "probing"].includes(job.status) ? statusLabel(job.status)
              : isWaiting ? (q.is_paused ? "Paused" : "In Queue") : statusLabel(job.status);
      let statusClass = job.status === "completed" ? "ok" : isSuspended ? "warn" : isBusy ? "active" : isWaiting ? (q.is_paused ? "warn" : "neutral") : "";
      if (!statusClass) {
        const badgeClass = statusBadgeClass(job.status);
        statusClass = badgeClass.includes("warn") ? "warn" : badgeClass.includes("err") ? "err" : badgeClass.includes("ok") ? "ok" : "";
      }

      const actions: QueuePageRow["actions"] = [];
      const overflowActions: QueuePageRow["actions"] = [];
      const canOpenDelta = !String(job.source_path || "").startsWith("mock://") && (
        job.status === "encoding" ||
        (job.status === "completed" && job.cleanup_outcome !== "trashed" && Boolean(job.destination_path) && job.destination_path !== job.source_path) ||
        Boolean(job.staged_path)
      );
      const knownOutBytes = Number(job.output_bytes ?? job.staged_bytes ?? 0);
      const isNoticeablyLarger = job.status === "below_savings_target"
        || (knownOutBytes > 0 && job.input_bytes > 0 && knownOutBytes > job.input_bytes * 1.05)
        || Boolean(active?.est_final_ratio && active.est_final_ratio > 0 && active.est_final_ratio < 0.95);
      const isOutputOnly =
        job.status === "completed" &&
        job.cleanup_outcome === "trashed" &&
        Boolean(job.destination_path) &&
        job.destination_path !== job.source_path;
      const canRetryWithPreset = !String(job.source_path || "").startsWith("mock://");
      const savedPresetOptions = canRetryWithPreset
        ? [
            ...(snapshot?.named_presets || []).filter((p) => !p.playground_only && JSON.stringify(p.recipe) !== JSON.stringify(job.recipe)).map((p) => ({
              id: p.id, kind: "preset", name: p.name,
              summary: p.recipe.family === "remux" ? `Remux · ${p.recipe.container.toUpperCase()}` : `${p.recipe.codec.toUpperCase()} CRF ${p.recipe.crf} · ${p.recipe.container.toUpperCase()}`,
            })),
            ...(snapshot?.profiles || []).filter((p) => JSON.stringify(p.recipe) !== JSON.stringify(job.recipe)).map((p) => ({
              id: p.id, kind: "profile", name: p.name,
              summary: p.recipe.family === "remux" ? `Remux · ${p.recipe.container.toUpperCase()}` : `${p.recipe.codec.toUpperCase()} CRF ${p.recipe.crf} · ${p.recipe.container.toUpperCase()}`,
            })),
          ]
        : [];
      if (job.status === "encoding" || (job.status === "completed" && canOpenDelta) || (["canceled", "interrupted", "failed"].includes(job.status) && canOpenDelta)) {
        actions.push({ id: "live", label: "Delta", title: "Open Delta Window (Original, Encoded & Delta)", className: "btn btn-sm btn-row-ghost" });
      }
      if (job.status === "encoding") {
        actions.push({
          id: isSuspended ? "resume-encode" : "suspend-encode",
          label: isSuspended ? "Resume" : "Pause",
          title: isSuspended ? "Resume suspended FFmpeg transcode" : "Temporarily suspend FFmpeg transcode",
          className: isSuspended ? "btn btn-sm btn-replace-warn" : "btn btn-sm btn-row-soft",
        });
      }
      if (isStoppable) actions.push({ id: "stop", label: "Stop", title: isBusy ? "Stop this active job" : "Stop and cancel this queued job", className: "btn btn-sm btn-stop-quiet" });
      if (job.status !== "completed" && job.status !== "below_savings_target" && job.status !== "listed") {
        overflowActions.push({ id: "requeue", label: "Re-queue with current setup", title: "Add this file back to the Queue with current setup", className: "btn btn-sm btn-secondary" });
      }
      const srcKey = (job.source_path || "").trim();
      const replacedSibling = srcKey ? replacedBySource.get(srcKey) : undefined;
      if (job.status === "completed") {
        const canReplaceOrig = job.cleanup_outcome !== "trashed" && Boolean(job.destination_path) && job.destination_path !== job.source_path;
        const pendingSiblingCount = srcKey
          ? Math.max(0, (pendingBySource.get(srcKey) || 0) - (isStoppable ? 1 : 0))
          : 0;
        const replaceBlockedTitle = `Finish or stop the other ${pendingSiblingCount} queued variant${pendingSiblingCount === 1 ? "" : "s"} before replacing the original; the source is still in use.`;
        const { selfReplacing, siblingReplacing, anyReplacing } = getReplaceInFlightState(
          job,
          chromeState.replacingOriginalJobIds,
          chromeState.replacingOriginalSourcePaths,
        );
        if (canReplaceOrig && replacedSibling && replacedSibling.jobId !== job.id) {
          actions.push({
            id: `jump-replaced:${replacedSibling.jobId}`,
            label: `Replaced #${replacedSibling.rank} ↗`,
            shortLabel: `#${replacedSibling.rank} ↗`,
            title: `Original was already replaced by #${replacedSibling.rank} — click to jump to and highlight that row`,
            className: "btn btn-sm btn-replace-sibling",
          });
          overflowActions.push({
            id: "replace-orig",
            label: selfReplacing
              ? "Replacing…"
              : siblingReplacing
                ? "Replacing variant…"
                : "Replace original with this output…",
            title: selfReplacing
              ? "Replacing original with this output…"
              : siblingReplacing
                ? "Another variant of this source video is currently replacing the original."
                : pendingSiblingCount > 0
                  ? replaceBlockedTitle
                  : "Replace the original file with this output even though another encode already replaced it",
            className: "btn btn-sm btn-secondary",
            disabled: pendingSiblingCount > 0 || anyReplacing,
          });
        } else if (canReplaceOrig) {
          const largerThanOrig = isJobOutputLargerThanOriginal(job);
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
                  ? replaceBlockedTitle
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
        } else {
          const isReplacedOrig = job.output_mode === "replace_original" || job.destination_path === job.source_path;
          actions.push({ id: "replace-orig", label: "Replaced", title: isReplacedOrig ? "Original file has already been replaced" : "Original file already moved to Trash", className: "btn btn-sm btn-replace-done", disabled: true });
        }
        if (job.source_path && !job.source_path.startsWith("mock://") && job.cleanup_outcome !== "trashed" && job.destination_path !== job.source_path) {
          overflowActions.push({ id: "reveal-source", label: "Reveal Original", title: "Reveal original source file in file manager", className: "btn btn-sm btn-ghost" });
        }
        if (job.destination_path && !job.source_path?.startsWith("mock://")) {
          const isSelfReplaced = job.cleanup_outcome === "trashed" || job.output_mode === "replace_original" || job.destination_path === job.source_path;
          overflowActions.push({ id: "show", label: isSelfReplaced ? "Reveal Video" : "Reveal Output", title: isSelfReplaced ? "Reveal replaced video in file manager" : "Reveal encoded output file in file manager", className: "btn btn-sm btn-ghost" });
        }
        overflowActions.push({
          id: "requeue",
          label: isOutputOnly ? "Encode current output" : "Re-queue with current setup",
          title: isOutputOnly
            ? "Queue a new encode using the existing completed output file to a distinct destination"
            : "Re-queue with current setup to compare format/size/time",
          className: "btn btn-sm btn-secondary",
        });
        if (jobHasDeletableOutput(job)) {
          overflowActions.push({ id: "delete-output", label: "Delete Output…", title: "Move this encoded output to Trash or delete it permanently (keeps original/replaced file)", className: "btn btn-sm btn-danger-outline", danger: true });
          overflowActions.push({ id: "delete-output-perm-remove", label: "Delete Output Permanently & Remove…", title: "Permanently delete this encoded output from disk and remove this job from the queue", className: "btn btn-sm btn-danger-outline", danger: true });
        }
        overflowActions.push({ id: "remove", label: "Remove from Queue", title: "Remove from Queue (keeps file in Video List)", className: "btn btn-sm btn-ghost", danger: true });
      } else {
        if (job.status === "below_savings_target") {
          actions.push({ id: "requeue", label: "Re-queue", title: "Re-queue with current setup", className: "btn btn-sm btn-row-soft" });
        }
        if (isPublishRecoverableJob(job)) {
          if (job.staged_path || job.error_stage === "confirm_replace") overflowActions.push({ id: "compare", label: "Compare Staged", title: "Compare staged output", className: "btn btn-sm btn-secondary" });
          actions.push({ id: "resolve", label: "Resolve…", title: "Resolve staged output", className: "btn btn-sm btn-warn" });
        } else if (["failed", "interrupted", "canceled", "needs_attention"].includes(job.status)) {
          actions.push({ id: "retry", label: "Retry", title: "Re-run this job", className: "btn btn-sm btn-row-soft" });
        }
        if (!isBusy && jobHasDeletableOutput(job)) {
          overflowActions.push({ id: "delete-output", label: "Delete Partial Output…", title: "Move preserved partial/staged output to Trash or delete it permanently", className: "btn btn-sm btn-danger-outline", danger: true });
          overflowActions.push({ id: "delete-output-perm-remove", label: "Delete Partial Output Permanently & Remove…", title: "Permanently delete preserved partial/staged output from disk and remove this job from the queue", className: "btn btn-sm btn-danger-outline", danger: true });
        }
        if (!isBusy) {
          if (actions.length >= 2) {
            overflowActions.push({ id: "remove", label: "Remove from Queue", title: "Remove from Queue (keeps file in Video List)", className: "btn btn-sm btn-ghost", danger: true });
          } else {
            actions.push({ id: "remove", label: "Remove", title: "Remove from Queue (keeps file in Video List)", className: "btn btn-sm btn-stop-quiet" });
          }
        }
      }
      if (job.source_path && !job.source_path.startsWith("mock://") && !isBusy) {
        const isSelfReplaced = job.cleanup_outcome === "trashed" || job.output_mode === "replace_original" || (Boolean(job.destination_path) && job.destination_path === job.source_path);
        const isSourceReplaced = isSelfReplaced || Boolean(replacedSibling);
        if (!isSourceReplaced) {
          overflowActions.push({ id: "rename-source", label: "Rename Source Video…", title: "Rename the source video file on disk (F2)", className: "btn btn-sm btn-ghost" });
          overflowActions.push({
            id: "delete-source",
            label: "Delete Source Video…",
            title: "Move source video to Trash or permanently delete from disk",
            className: "btn btn-sm btn-danger-outline",
            danger: true,
          });
        }
      }

      const presetOverflowItems: QueuePageRow["actions"] = [];
      if (canRetryWithPreset) {
        presetOverflowItems.push({
          id: "retry-preset-pick",
          label: isNoticeablyLarger ? "Retry with Preset (Output Larger)…" : "Retry with Preset…",
          title: "Choose a saved preset or workflow profile to retry this job",
          className: "btn btn-sm btn-secondary",
        });
      }
      for (const opt of savedPresetOptions) {
        presetOverflowItems.push({
          id: `retry-preset:${opt.kind}:${opt.id}`,
          label: `Retry preset: ${opt.name} (${opt.summary})`,
          title: `Retry with saved ${opt.kind} "${opt.name}"`,
          className: "btn btn-sm btn-secondary",
        });
      }
      if (isNoticeablyLarger) overflowActions.unshift(...presetOverflowItems);
      else overflowActions.push(...presetOverflowItems);
      const waiting = waitIndex.get(job.id);
      const recoverable = isPublishRecoverableJob(job);
      const sameCount = recoverable ? (recoverableErrorCounts.get(errorGroupKey(job)) || 0) : 0;
      const sameSourceCount = srcKey ? (sameSourceCounts.get(srcKey) || 1) : 1;
      const sameSourcePresetCount = srcKey ? (sameSourcePresets.get(srcKey)?.size || 1) : 1;
      return {
        id: job.id, rank: index + 1, visible: visibleIds.has(job.id), checked: ctx.queueCheckedIds.has(job.id), selected: job.id === ctx.getSelectedJobId(),
        highlighted: queuePageHighlightedJobId === job.id,
        busy: isBusy, canMoveUp: Boolean(waiting && waiting.position > 0), canMoveDown: Boolean(waiting && waiting.position < waiting.total - 1),
        name: jobFileName(job), sourcePath: job.source_path, queueName: q.name,
        mediaSummary: `${info.codec} · ${info.res} · ${info.dur && info.dur > 0 ? fmtDuration(info.dur) : "—"}`,
        target: (job.recipe.family === "remux" ? `Remux · ${job.recipe.container.toUpperCase()}` : `${job.recipe.codec.toUpperCase()} CRF ${job.recipe.crf}${job.recipe.max_height ? ` · ≤${job.recipe.max_height}p` : ""} · ${job.recipe.container.toUpperCase()}`) + (job.recipe.tolerant_decode ? " · Tolerant" : ""),
        destinationPath: job.destination_path, destinationName: job.destination_path.split(/[/\\]/).pop() || "",
        sourceSize: fmtBytes(job.input_bytes),
        status: isSuspended ? "Suspended" : status,
        statusClass: isSuspended ? "status-pill status-paused" : statusClass,
        jobStatus: job.status,
        sameSourceCount,
        sameSourcePresetCount,
        sameSourceFilterActive: Boolean(activeSameVideoPath && srcKey && activeSameVideoPath === srcKey),
        duplicateContentCount: duplicateContentCounts.get(job.id) || 1,
        reusedFrom: reusedEncodeSource(job),
        progress: (active && !isSuspended) ? buildProgressSummary(active, true) : null,
        compression: buildQueueCompressionView(job, active), bitrateDiff: buildQueueBitrateDiffView(job, active), actions, overflowActions,
        error: ((
          ["failed", "needs_attention", "interrupted", "below_savings_target"].includes(job.status)
          || (job.status === "canceled" && job.status_reason !== "Not selected")
        ) && (job.error_message || job.status_reason || job.diagnostics)) ? {
          message: (() => {
            const isFailureOrAttention = ["failed", "needs_attention"].includes(job.status);
            const issueDetails = isFailureOrAttention ? job.plan?.issues?.[0]?.details : undefined;
            const baseMsg = (isFailureOrAttention ? job.error_message : (job.status_reason || job.error_message))
              || (job.status === "canceled" ? "Canceled" : job.status === "below_savings_target" ? "Skipped below savings target" : job.status === "interrupted" ? "Interrupted before completion" : "FFmpeg encode failed");
            return issueDetails && !baseMsg.includes(issueDetails)
              ? `${baseMsg} — ${issueDetails}`
              : baseMsg;
          })(),
          isFailed: job.status === "failed",
          recoverable,
          canRetryTolerant: job.status === "failed" && !recoverable && !job.recipe?.tolerant_decode,
          sameCount,
          diagnostics: job.diagnostics?.trim() ? job.diagnostics.trim().split("\n").slice(-80).join("\n") : null,
          command: job.plan?.printable_command || null,
          tolerantAdvice: (job.status === "failed" && !recoverable && !job.recipe?.tolerant_decode)
            ? assessTolerantDecodeFromLogs(
                job.error_message,
                job.diagnostics,
                job.plan?.printable_command,
                job.probe?.format?.duration_secs ?? null,
              )
            : null,
        } : null,
      };
    });
  }

  function renderTabQueueView(q: QueueTab | null, tabJobs: JobRecord[]) {
    const snapshot = ctx.getSnapshot();
    if (!q || !snapshot || ctx.activeQueue()?.id !== q.id) return;
    const rowsView = ctx.getQueueRowsView();
    // Async commands mutate the originating set, never the newly active tab.
    const checks = ctx.queueCheckedIds;
    const isCurrent = () => ctx.activeQueue()?.id === q.id && ctx.getQueueRowsView() === rowsView;
    const pageBuffer = ctx.bgBuffersByQueue.get(q.id);
    const allRowsLoaded = !snapshot.jobs_paged || q.id !== snapshot.active_queue_id || Boolean(pageBuffer?.jobsDone);
    ctx.persistActiveTabFiltersIfChanged(q);

    const allQueued = (tabJobs || [])
      .filter(isQueuedJob)
      .sort((a, b) => a.position - b.position || a.created_at - b.created_at || a.id.localeCompare(b.id));
    const runOrderByJobId = new Map(allQueued.map((job, index) => [job.id, index + 1] as const));

    let sameVideoPath = ctx.getQueuePageSameVideoPath();
    if (allRowsLoaded && sameVideoPath && !allQueued.some((j) => (j.source_path || "").trim() === sameVideoPath)) {
      sameVideoPath = null;
      ctx.setQueuePageSameVideoPath(null);
    }
    const scopedQueued = sameVideoPath
      ? allQueued.filter((j) => (j.source_path || "").trim() === sameVideoPath)
      : allQueued;
    const sameVideoName = sameVideoPath && scopedQueued.length > 0 ? jobFileName(scopedQueued[0]) : "";

    const activeList = scopedQueued.filter((j) =>
      ["ready", "queued", "probing", "encoding", "verifying", "publishing"].includes(j.status)
    );
    const completedList = scopedQueued.filter((j) => j.status === "completed");
    const pendingVariantsBySource = new Map<string, number>();
    for (const job of allQueued) {
      if (["queued", "ready", "probing", "encoding", "verifying", "publishing"].includes(job.status)) {
        const source = (job.source_path || "").trim();
        if (source) pendingVariantsBySource.set(source, (pendingVariantsBySource.get(source) || 0) + 1);
      }
    }
    const replacedSourcePaths = new Set<string>();
    for (const j of allQueued) {
      const sp = (j.source_path || "").trim();
      if (
        sp
        && j.status === "completed"
        && (j.cleanup_outcome === "trashed" || j.output_mode === "replace_original" || j.destination_path === j.source_path)
      ) {
        replacedSourcePaths.add(sp);
      }
    }
    const undecidedList = scopedQueued.filter((j) => {
      const sp = (j.source_path || "").trim();
      if (sp && replacedSourcePaths.has(sp)) return false;
      return (
        (j.status === "completed" && j.cleanup_outcome !== "trashed" && Boolean(j.destination_path) && j.destination_path !== j.source_path)
        || (j.status === "needs_attention" && j.error_stage === "confirm_replace")
      );
    });
    const failedList = scopedQueued.filter((j) =>
      ["failed", "interrupted", "below_savings_target", "needs_attention", "canceled"].includes(j.status)
    );

    const multiCodecGroupMap = new Map<string, JobRecord[]>();
    for (const j of scopedQueued) {
      const sp = (j.source_path || "").trim();
      if (!sp) continue;
      let arr = multiCodecGroupMap.get(sp);
      if (!arr) {
        arr = [];
        multiCodecGroupMap.set(sp, arr);
      }
      arr.push(j);
    }
    const allMultiCodecGroups = Array.from(multiCodecGroupMap.entries())
      .filter(([, jobs]) => jobs.length >= 2)
      .map(([sourcePath, jobs]) => ({
        sourcePath,
        jobs,
        decided: replacedSourcePaths.has(sourcePath),
      }));
    const multiCodecIncludeDecided = ctx.getMultiCodecIncludeDecided();
    const visibleMultiCodecGroups = multiCodecIncludeDecided
      ? allMultiCodecGroups
      : allMultiCodecGroups.filter((g) => !g.decided);
    const queuePageFilter = ctx.getQueuePageFilter();
    const isActionableView = queuePageFilter === "actionable";
    const isMultiCodecView = isActionableView && ctx.getQueuePageActionableSubFilter() === "multi_codec";

    const visible = queuePageFilter === "active"
      ? activeList
      : queuePageFilter === "completed"
        ? completedList
        : isActionableView
          ? (isMultiCodecView ? [] : undecidedList)
          : queuePageFilter === "failed"
            ? failedList
            : scopedQueued;

    const removableVisible = visible.filter((j) =>
      !["probing", "encoding", "verifying", "publishing"].includes(j.status)
    );
    const removableVisibleIds = new Set(removableVisible.map((j) => j.id));
    if (allRowsLoaded) {
      for (const id of checks) {
        if (!removableVisibleIds.has(id)) checks.delete(id);
      }
    }
    const checkedRemovable = removableVisible.filter((j) =>
      checks.has(j.id)
    );
    const checkedRetryable = checkedRemovable.filter((j) =>
      ["failed", "interrupted", "needs_attention"].includes(j.status) && !isPublishRecoverableJob(j)
    );
    const checkedRequeueable = checkedRemovable.filter((j) =>
      ["completed", "below_savings_target", "failed", "interrupted", "canceled", "needs_attention"].includes(j.status)
    );
    const allChecked = removableVisible.length > 0 && removableVisible.every((j) => checks.has(j.id));
    const someChecked = removableVisible.some((j) => checks.has(j.id)) && !allChecked;

    const retryableIds = allQueued.filter((j) => ["failed", "interrupted", "needs_attention"].includes(j.status) && !isPublishRecoverableJob(j)).map((j) => j.id);
    const allRecoverable = allQueued.filter(isPublishRecoverableJob);
    const checkedRecoverable = checkedRemovable.filter(isPublishRecoverableJob);
    const checkedErrKeys = new Set(checkedRemovable.filter((j) => j.error_message).map(errorGroupKey));
    const sameIssueExpandable = checkedErrKeys.size > 0
      ? removableVisible.filter((j) => j.error_message && checkedErrKeys.has(errorGroupKey(j)) && !checks.has(j.id))
      : [];
    const isReplacedDecidedJob = (j: JobRecord): boolean =>
      j.status === "completed"
      && (j.cleanup_outcome === "trashed" || j.output_mode === "replace_original" || j.destination_path === j.source_path);
    const queuedBySource = new Map<string, JobRecord[]>();
    for (const j of allQueued) {
      const sp = (j.source_path || "").trim();
      if (!sp) continue;
      let group = queuedBySource.get(sp);
      if (!group) {
        group = [];
        queuedBySource.set(sp, group);
      }
      group.push(j);
    }
    const fullyDecidedSources = new Set<string>();
    for (const [sp, group] of queuedBySource.entries()) {
      if (group.length > 0 && group.every(isReplacedDecidedJob)) {
        fullyDecidedSources.add(sp);
      }
    }
    const finishedIds = allQueued
      .filter((j) => {
        const sp = (j.source_path || "").trim();
        return sp ? fullyDecidedSources.has(sp) : isReplacedDecidedJob(j);
      })
      .map((j) => j.id);
    const activeProg = snapshot.active_progress && snapshot.active_progress.queue_id === q.id
      ? snapshot.active_progress
      : null;
    const curParallel = Math.max(1, Math.min(8, Number(snapshot.parallel_encode_limit ?? 1)));
    const parallelOpts = [1, 2, 3, 4, 6, 8];
    if (!parallelOpts.includes(curParallel)) {
      parallelOpts.push(curParallel);
      parallelOpts.sort((a, b) => a - b);
    }
    const curParallelLabel = `${curParallel} parallel`;
    const prioShortLabel = q.priority === "normal" ? "Normal CPU" : q.priority === "below_normal" ? "Quiet CPU" : "Low CPU";
    const decidedUnusedJobs = allMultiCodecGroups
      .filter((g) => g.decided)
      .flatMap((g) => g.jobs.filter(jobHasDeletableOutput));

    const telJob = resolveTelemetryTargetJob(q.id, allQueued);
    syncQueueTelemetry(telJob, telJob ? getJobLiveProgress(telJob.id, activeProg) : null, ctx.getLiveSpeedHistory());

    const multiCodecGroupsView = isMultiCodecView
      ? visibleMultiCodecGroups.map((group) => {
          const first = group.jobs[0];
          const info = jobVideoInfo(first);
          const srcMetaParts = [info.codec, info.res !== "—" ? info.res : "", fmtBytes(first.input_bytes)].filter(Boolean);
          const unusedInGroup = group.decided ? group.jobs.filter(jobHasDeletableOutput) : [];
          const unusedBytes = unusedInGroup.reduce((acc, j) => acc + deletableOutputBytes(j), 0);
          return {
            sourcePath: group.sourcePath,
            fileName: jobFileName(first),
            srcMeta: srcMetaParts.join(" · "),
            decided: group.decided,
            unusedCount: unusedInGroup.length,
            unusedBytesLabel: fmtBytes(unusedBytes),
            rows: group.jobs.map((job) => {
              const srcKey = (job.source_path || "").trim();
              const hasPendingSibling = (pendingVariantsBySource.get(srcKey) || 0) > 0;
              const rec = job.recipe || q.recipe;
              const recipeBase = rec.family === "remux"
                ? `Remux · ${(rec.container || "mp4").toUpperCase()}`
                : `${(rec.codec || "hevc").toUpperCase()} CRF ${rec.crf ?? 24} · ${rec.variant || "balanced"} · ${rec.effort || "default"}${rec.max_height ? ` · ≤${rec.max_height}p` : ""} · ${(rec.container || "mp4").toUpperCase()}`;
              const recipeLabel = rec.preset_name ? `${recipeBase} · ${rec.preset_name}` : recipeBase;
              const destName = (job.destination_path || "").split(/[\\/]/).pop() || "";
              const outBytes = knownJobOutputBytes(job);
              const isLarger = isJobOutputLargerThanOriginal(job);
              const timeStr = fmtEncodeTime(job);
              const isThisReplaced = job.status === "completed" && (job.cleanup_outcome === "trashed" || job.output_mode === "replace_original" || job.destination_path === job.source_path);
              const canReplace = job.status === "completed" && !isThisReplaced && Boolean(job.destination_path) && job.destination_path !== job.source_path;
              let replaceBtnKind: "none" | "done" | "pending_sibling" | "active" = "none";
              const { selfReplacing, siblingReplacing, anyReplacing } = getReplaceInFlightState(
                job,
                chromeState.replacingOriginalJobIds,
                chromeState.replacingOriginalSourcePaths,
              );
              if (job.status === "completed") {
                if (isThisReplaced) replaceBtnKind = "done";
                else if (canReplace && (hasPendingSibling || anyReplacing)) replaceBtnKind = "pending_sibling";
                else if (canReplace) replaceBtnKind = "active";
              }
              return {
                jobId: job.id,
                selected: job.id === ctx.getSelectedJobId(),
                orderLabel: String(runOrderByJobId.get(job.id) ?? "—"),
                recipeLabel,
                destName,
                completedWithOut: job.status === "completed" && outBytes > 0,
                isLarger,
                ratioLabel: fmtRatio(job.input_bytes, outBytes),
                outSubLabel: `Out ${fmtBytes(outBytes)}${timeStr ? ` · ${timeStr}` : ""}`,
                statusLabel: statusLabel(job.status),
                statusBadgeClass: statusBadgeClass(job.status),
                showOutputBtn: job.status === "completed" && Boolean(job.destination_path),
                replaceBtnKind,
                replaceBtnClass: anyReplacing ? "btn-secondary" : isLarger ? "btn-replace-warn" : group.decided ? "btn-secondary" : "btn-replace-active",
                replaceBtnLabel: selfReplacing
                  ? "Replacing…"
                  : siblingReplacing
                    ? "Replacing variant…"
                    : hasPendingSibling
                      ? "Replace after variants finish"
                      : group.decided
                        ? "Use This"
                        : "Replace",
                replaceBtnTitle: selfReplacing
                  ? "Replacing original with the completed output…"
                  : siblingReplacing
                    ? "Another variant of this source video is currently replacing the original."
                    : hasPendingSibling
                      ? "Finish or stop the other queued variants before replacing the original; the source is still in use."
                      : isLarger
                        ? "Output is larger than the original file — replace original with this output (moves original to Trash)"
                        : group.decided
                          ? "Replace with this version instead"
                          : "Replace original file with this output (moves original to Trash)",
              };
            }),
          };
        })
      : [];

    const jobById = new Map<string, JobRecord>(allQueued.map((j) => [j.id, j]));
    const queueTableCols = ctx.getQueueTableCols();
    queuePageState.view = {
      queueId: q.id,
      filter: queuePageFilter,
      counts: {
        all: scopedQueued.length,
        active: activeList.length,
        completed: completedList.length,
        actionable: undecidedList.length,
        failed: failedList.length,
      },
      sameVideoPath,
      sameVideoName,
      groupBySource: ctx.getQueuePageGroupBySource(),
      curParallel,
      parallelOpts,
      curParallelLabel,
      prioShortLabel,
      priority: (q.priority === "normal" || q.priority === "below_normal" ? q.priority : "background"),
      visibleCols: { ...queueTableCols },
      allRecoverableCount: allRecoverable.length,
      checkedRecoverableCount: checkedRecoverable.length,
      retryableCount: retryableIds.length,
      finishedCount: finishedIds.length,
      isActionableView,
      isMultiCodecView,
      undecidedCount: undecidedList.length,
      visibleMultiCodecCount: visibleMultiCodecGroups.length,
      allMultiCodecCount: allMultiCodecGroups.length,
      decidedUnusedCount: decidedUnusedJobs.length,
      multiCodecIncludeDecided,
      checkedRemovableCount: checkedRemovable.length,
      sameIssueExpandableCount: sameIssueExpandable.length,
      checkedRetryableCount: checkedRetryable.length,
      checkedRequeueableCount: checkedRequeueable.length,
      multiCodecGroups: multiCodecGroupsView,
      allQueuedCount: allQueued.length,
      visibleCount: visible.length,
      allRowsLoaded,
      isLoadingRows: !allRowsLoaded,
      loadingRowsLabel: allRowsLoaded || !pageBuffer
        ? null
        : `Loading queue details ${pageBuffer.jobsLoadedCount.toLocaleString()} / ${pageBuffer.totalCount.toLocaleString()}. Actions unlock when loading finishes.`,
      displayedRows: 0,
      totalDisplayedRows: visible.length,
      pageNumber: 1,
      pageCount: 1,
      onPreviousPage: () => {
        if (!isCurrent()) return;
        rowsView.index = Math.max(0, rowsView.index - 1);
        renderTabQueueView(q, tabJobs);
      },
      onNextPage: () => {
        if (!isCurrent()) return;
        rowsView.index += 1;
        renderTabQueueView(q, tabJobs);
      },
      onLastPage: () => {
        if (!isCurrent()) return;
        rowsView.index = Number.MAX_SAFE_INTEGER;
        renderTabQueueView(q, tabJobs);
      },
      onSelectFilter: (nextFilter) => {
        if (!isCurrent()) return;
        rowsView.index = 0;
        ctx.setQueuePageFilter(nextFilter);
        ctx.persistActiveTabFiltersIfChanged(q);
        renderTabQueueView(q, tabJobs);
      },
      onClearSameVideo: () => {
        if (!isCurrent()) return;
        rowsView.index = 0;
        ctx.setQueuePageSameVideoPath(null);
        renderTabQueueView(q, tabJobs);
      },
      onToggleGroupBySource: () => {
        if (!isCurrent()) return;
        rowsView.index = 0;
        ctx.setQueuePageGroupBySource(!ctx.getQueuePageGroupBySource());
        ctx.persistActiveTabFiltersIfChanged(q);
        renderTabQueueView(q, tabJobs);
      },
      onSelectParallel: (limit) => {
        if (!isCurrent()) return;
        if (!Number.isFinite(limit) || limit < 1 || limit > 8 || limit === curParallel) return;
        void (async () => {
          await ctx.invoke("set_parallel_encode_limit", { limit });
          await ctx.refreshSnapshot();
        })().catch((error) => showToast(String(error), "warn"));
      },
      onSelectPriority: (nextPrio) => {
        if (!isCurrent()) return;
        void (async () => {
          await ctx.patchActiveQueueSettings((p) => { p.priority = nextPrio; });
        })().catch((error) => showToast(String(error), "warn"));
      },
      onToggleCol: (key) => {
        if (!isCurrent()) return;
        const cur = ctx.getQueueTableCols();
        const next = { ...cur, [key]: !cur[key] };
        ctx.setQueueTableCols(next);
        setTablePreference(q.id, "ms_queue_table_cols", JSON.stringify(next));
        renderTabQueueView(q, tabJobs);
      },
      onResetColWidths: () => {
        if (!isCurrent()) return;
        const next = { ...QUEUE_COL_DEFAULTS };
        ctx.setQueueColWidths(next);
        ctx.saveColWidths("ms_queue_col_widths_v8", next);
        queuePageRowsColsSig = null;
        renderTabQueueView(q, tabJobs);
      },
      onResolveAll: () => { if (isCurrent() && allRowsLoaded) ctx.openBatchResolveModal(allRecoverable.map((x) => x.id)); },
      onRetryAll: () => {
        if (!isCurrent()) return;
        if (!allRowsLoaded) return;
        if (qpBatchBusy || retryableIds.length === 0) return;
        qpBatchBusy = true;
        void ctx.invoke("retry_jobs", { jobIds: retryableIds })
          .then(() => { retryableIds.forEach((id) => checks.delete(id)); })
          .catch((error) => showToast(String(error), "warn"))
          .finally(() => { qpBatchBusy = false; });
      },
      onClearFinished: () => {
        if (!isCurrent()) return;
        if (!allRowsLoaded) return;
        const finishedJobs = allQueued.filter((j) => finishedIds.includes(j.id));
        if (qpBatchBusy || !finishedJobs.length) return;
        qpBatchBusy = true;
        void ctx.confirmAndDequeueJobs(finishedJobs).finally(() => { qpBatchBusy = false; });
      },
      onRecoverLeakedOutputs: () => {
        if (!isCurrent()) return;
        if (qpBatchBusy) return;
        qpBatchBusy = true;
        void ctx.invoke<{ recovered_count: number; scanned_count: number; total_bytes: number }>(
          "reassociate_orphaned_outputs",
          { queueId: q.id },
        )
          .then(async (res) => {
            if (res.recovered_count > 0) {
              showToast(
                `Recovered ${res.recovered_count} leaked output${res.recovered_count === 1 ? "" : "s"} (${fmtBytes(res.total_bytes)}) back into the Queue.`,
                "success",
              );
              await ctx.refreshSnapshot();
            } else {
              showToast(
                `No leaked encoded outputs found (scanned ${res.scanned_count} listed item${res.scanned_count === 1 ? "" : "s"}).`,
                "info",
              );
            }
          })
          .catch((error) => showToast(String(error), "warn"))
          .finally(() => { qpBatchBusy = false; });
      },
      onCleanEmptyOutputFolders: () => {
        if (!isCurrent()) return;
        if (qpBatchBusy) return;
        qpBatchBusy = true;
        void ctx.invoke<{ removed_count: number; scanned_count: number }>(
          "clean_empty_output_folders",
          { queueId: q.id },
        )
          .then((res) => {
            if (res.removed_count > 0) {
              showToast(
                `Removed ${res.removed_count} empty output folder${res.removed_count === 1 ? "" : "s"}.`,
                "success",
              );
            } else {
              showToast("No empty output folders found for this tab.", "info");
            }
          })
          .catch((error) => showToast(String(error), "warn"))
          .finally(() => { qpBatchBusy = false; });
      },
      onSelectActionableSub: (nextSub) => {
        if (!isCurrent()) return;
        ctx.setQueuePageActionableSubFilter(nextSub);
        ctx.persistActiveTabFiltersIfChanged(q);
        renderTabQueueView(q, tabJobs);
      },
      onCleanAllUnused: () => {
        if (!isCurrent()) return;
        if (!allRowsLoaded) return;
        ctx.confirmAndDeleteJobOutputs(decidedUnusedJobs, "Clean Up All Unused Outputs");
      },
      onToggleIncludeDecided: (checked) => {
        if (!isCurrent()) return;
        ctx.setMultiCodecIncludeDecided(checked);
        renderTabQueueView(q, tabJobs);
      },
      onShowDecided: () => {
        if (!isCurrent()) return;
        ctx.setMultiCodecIncludeDecided(true);
        renderTabQueueView(q, tabJobs);
      },
      onCleanGroupUnused: (srcKey) => {
        if (!isCurrent()) return;
        const grp = allMultiCodecGroups.find((g) => g.sourcePath === srcKey);
        if (grp) ctx.confirmAndDeleteJobOutputs(grp.jobs.filter(jobHasDeletableOutput), "Clean Up Unused Outputs");
      },
      onMcShowOutput: (jid) => {
        if (!isCurrent()) return;
        const job = jobById.get(jid);
        if (job) void ctx.invoke("reveal_output", { path: job.destination_path });
      },
      onMcReplace: (jid) => {
        if (!isCurrent()) return;
        const job = jobById.get(jid);
        if (job) void ctx.replaceOriginalWithCompletedJob(job);
      },
      onMcSelectJob: (jid) => {
        if (!isCurrent()) return;
        ctx.setSelectedJobId(jid);
        ctx.setSidebarMode("job");
        ctx.setSidebarOpen(true);
        ctx.renderSidebar();
        renderTabQueueView(q, tabJobs);
      },
      onSelectSameError: () => {
        if (!isCurrent()) return;
        sameIssueExpandable.forEach((x) => checks.add(x.id));
        renderTabQueueView(q, tabJobs);
        ctx.renderSidebar();
      },
      onBatchResolve: () => ctx.openBatchResolveModal(checkedRecoverable.map((x) => x.id)),
      onRetryChecked: () => {
        if (!isCurrent()) return;
        if (!allRowsLoaded) return;
        const ids = checkedRetryable.map((j) => j.id);
        if (qpBatchBusy || !ids.length) return;
        qpBatchBusy = true;
        void ctx.invoke("retry_jobs", { jobIds: ids })
          .then(() => {
            ids.forEach((id) => checks.delete(id));
            showToast(`Retried ${ids.length} failed item(s).`, "success");
          })
          .catch((error) => showToast(String(error), "warn"))
          .finally(() => { qpBatchBusy = false; });
      },
      onRequeueChecked: () => {
        if (!isCurrent()) return;
        if (!allRowsLoaded) return;
        const ids = checkedRequeueable.map((j) => j.id);
        if (qpBatchBusy || !ids.length) return;
        qpBatchBusy = true;
        void ctx.requeueJobsWithCurrentSetup(q, ids)
          .catch((error) => showToast(String(error), "warn"))
          .finally(() => { qpBatchBusy = false; });
      },
      onRemoveChecked: () => {
        if (!isCurrent()) return;
        if (!allRowsLoaded) return;
        if (qpBatchBusy || !checkedRemovable.length) return;
        qpBatchBusy = true;
        void ctx.confirmAndDequeueJobs(checkedRemovable).finally(() => { qpBatchBusy = false; });
      },
      onClearChecked: () => {
        if (!isCurrent()) return;
        checks.clear();
        renderTabQueueView(q, tabJobs);
        ctx.renderSidebar();
      },
      onEmptyBack: () => {
        if (!isCurrent()) return;
        ctx.setActiveEncodeSubView(q, "list");
        ctx.renderWorkspace();
        ctx.renderActionBar();
      },
    };

    if (!allRowsLoaded) {
      queuePageState.rowsMount = null;
      queuePageRowsQueueId = null;
      queuePageRowsColsSig = null;
      return;
    }

    if (isMultiCodecView || visible.length === 0) {
      queuePageState.rowsMount = null;
      queuePageRowsQueueId = null;
      queuePageRowsColsSig = null;
      return;
    }

    queuePageVisibleIds = new Set(visible.map((job) => job.id));
    queuePageAllJobs = allQueued;
    queueJobsById = new Map(allQueued.map((job) => [job.id, job]));
    const queueRows = buildQueuePageRows(q, allQueued, queuePageVisibleIds, activeProg, sameVideoPath);
    if (ctx.getQueuePageGroupBySource()) {
      const groups = new Map<string, QueuePageRow[]>();
      for (const row of queueRows) {
        if (!row.visible) continue;
        const sourcePath = row.sourcePath.trim();
        const key = sourcePath || `\u0000${row.id}`;
        const group = groups.get(key) || [];
        group.push(row);
        groups.set(key, group);
      }
      const orderedGroups = Array.from(groups.entries())
        .map(([key, group]) => {
          group.sort((a, b) => a.rank - b.rank);
          return { key, rows: group, firstRank: group[0]?.rank ?? Number.POSITIVE_INFINITY };
        })
        .sort((a, b) => a.firstRank - b.firstRank || a.key.localeCompare(b.key));
      const visibleGroupedRows: QueuePageRow[] = [];
      for (const group of orderedGroups) {
        const first = group.rows[0];
        const path = first.sourcePath.trim();
        const label = path.split(/[\\/]/).pop() || first.name;
        if (group.rows.length >= 2) {
          let bestRow: QueuePageRow | null = null;
          let bestOutBytes = Number.POSITIVE_INFINITY;
          let bestInputBytes = 0;
          let completedCount = 0;
          const statusCounts = { done: 0, active: 0, queued: 0, stopped: 0, failed: 0 };
          const selectableIds: string[] = [];
          for (const row of group.rows) {
            const job = queueJobsById.get(row.id);
            if (!row.busy) selectableIds.push(row.id);
            if (row.jobStatus === "completed") {
              statusCounts.done += 1;
              if (job && job.destination_path && !job.source_path.startsWith("mock://")) {
                completedCount += 1;
              }
              const outB = job ? knownJobOutputBytes(job) : 0;
              const inB = job?.input_bytes || 0;
              if (outB > 0 && inB > 0 && outB < bestOutBytes) {
                bestOutBytes = outB;
                bestInputBytes = inB;
                bestRow = row;
              }
            } else if (["probing", "encoding", "verifying", "publishing"].includes(row.jobStatus)) {
              statusCounts.active += 1;
            } else if (["queued", "ready"].includes(row.jobStatus)) {
              statusCounts.queued += 1;
            } else if (row.jobStatus === "failed") {
              statusCounts.failed += 1;
            } else {
              statusCounts.stopped += 1;
            }
          }
          const checkedSelectableCount = selectableIds.filter((id) => checks.has(id)).length;
          let bestSummary: QueuePageGroupSummary["bestSummary"] = null;
          if (bestRow && bestOutBytes < Number.POSITIVE_INFINITY && bestInputBytes > 0) {
            const ratio = (bestInputBytes / bestOutBytes).toFixed(2);
            const pct = Math.round((1 - bestOutBytes / bestInputBytes) * 100);
            const pctText = pct >= 0 ? `−${pct}%` : `+${Math.abs(pct)}%`;
            bestSummary = {
              ratioLabel: `${ratio}:1 · ${pctText}`,
              outputSize: fmtBytes(bestOutBytes),
              recipeLabel: bestRow.target,
              bitrateLabel: bestRow.bitrateDiff.kind !== "empty" ? bestRow.bitrateDiff.label : undefined,
              bitrateDetail: bestRow.bitrateDiff.kind !== "empty" ? bestRow.bitrateDiff.detail : undefined,
              bitrateWarn: bestRow.bitrateDiff.warn,
              warn: bestOutBytes > bestInputBytes,
            };
          }
          const groupSummary: QueuePageGroupSummary = {
            key: group.key,
            label,
            sourcePath: path,
            size: group.rows.length,
            completedCount,
            selectableIds,
            allChecked: selectableIds.length > 0 && checkedSelectableCount === selectableIds.length,
            someChecked: checkedSelectableCount > 0 && checkedSelectableCount < selectableIds.length,
            bestJobId: bestRow?.id ?? null,
            bestSummary,
            statusCounts,
          };
          group.rows.forEach((row, idx) => {
            row.groupKey = group.key;
            row.groupIndex = idx;
            row.groupStart = idx === 0;
            row.groupLabel = label;
            row.groupPath = path;
            row.groupSize = group.rows.length;
            row.isBestInGroup = bestRow?.id === row.id;
            row.groupSummary = groupSummary;
          });
        }
        visibleGroupedRows.push(...group.rows);
      }
      queueRows.splice(0, queueRows.length, ...visibleGroupedRows, ...queueRows.filter((row) => !row.visible));
    }
    const pages: QueuePageRow[][] = [];
    let currentPage: QueuePageRow[] = [];
    const finishPage = () => {
      if (!currentPage.length) return;
      pages.push(currentPage);
      currentPage = [];
    };
    for (let i = 0; i < queueRows.length;) {
      const row = queueRows[i];
      if (!row.visible) { i++; continue; }
      if (row.groupKey && (row.groupSize ?? 1) >= 2) {
        const group: QueuePageRow[] = [row];
        let j = i + 1;
        while (j < queueRows.length && queueRows[j].visible && queueRows[j].groupKey === row.groupKey) group.push(queueRows[j++]);
        if (currentPage.length >= queuePageSize) finishPage();
        // Keep variant groups intact even when the page crosses its 500 row
        // target. The next page starts after the full group.
        currentPage.push(...group);
        i = j;
        if (currentPage.length >= queuePageSize) finishPage();
      } else {
        if (currentPage.length >= queuePageSize) finishPage();
        currentPage.push(row);
        i++;
        if (currentPage.length >= queuePageSize) finishPage();
      }
    }
    finishPage();
    const pageCount = Math.max(1, pages.length);
    rowsView.index = Math.min(rowsView.index, pageCount - 1);
    const pageRows = pages[rowsView.index] || [];
    if (queuePageState.view) {
      queuePageState.view.displayedRows = pageRows.length;
      queuePageState.view.pageNumber = rowsView.index + 1;
      queuePageState.view.pageCount = pageCount;
    }
    queuePagePageIds = new Set(pageRows.map((row) => row.id));
    const pageRemovable = pageRows.filter((row) => !row.busy);
    const pageChecked = pageRemovable.filter((row) => checks.has(row.id)).length;
    const pageAllChecked = pageRemovable.length > 0 && pageChecked === pageRemovable.length;
    const tableState: QueuePageViewState = {
      queueId: q.id,
      rowsView,
      rows: pageRows,
      allChecked: pageAllChecked,
      someChecked: pageChecked > 0 && !pageAllChecked,
      visibleCols: { ...queueTableCols },
    };
    const qpCols = ctx.getVisibleQueueColKeys();
    const qpColsSig = qpCols.join(",");
    const needsRemount = !queuePageState.rowsMount || queuePageRowsQueueId !== q.id;
    if (needsRemount) {
      queuePageRowsQueueId = q.id;
      queuePageRowsColsSig = qpColsSig;
      queuePageState.rowsMount = {
        mountKey: `${q.id}:${++queuePageRowsMountSeq}`,
        initialState: tableState,
        onToggle: (id: string, checked: boolean) => {
          if (!isCurrent()) return;
          if (checked) checks.add(id);
          else checks.delete(id);
          renderActiveQueuePage();
          ctx.renderSidebar();
        },
        onToggleAll: (checked: boolean) => {
          if (!isCurrent()) return;
          for (const id of queuePagePageIds) {
            const job = queueJobsById.get(id);
            if (!job || ["probing", "encoding", "verifying", "publishing"].includes(job.status)) continue;
            if (checked) checks.add(id);
            else checks.delete(id);
          }
          renderActiveQueuePage();
          ctx.renderSidebar();
        },
        onSelect: (id: string) => {
          if (!isCurrent()) return;
          ctx.setSelectedJobId(id);
          ctx.setSidebarMode("job");
          ctx.setSidebarOpen(true);
          queuePageState.rowsController?.updateSelected(id);
          ctx.renderSidebar();
          void ctx.ensureFullJobDetailLoaded(id);
        },
        onBatchAction: async (ids: string[], action: string) => {
          if (!isCurrent()) return;
          if (!ids.length) return;
          if (action === "batch-select") {
            for (const id of ids) checks.add(id);
            renderActiveQueuePage();
            ctx.renderSidebar();
            return;
          }
          if (action === "batch-deselect" || action === "batch-clear-selection") {
            for (const id of ids) checks.delete(id);
            renderActiveQueuePage();
            ctx.renderSidebar();
            return;
          }
          if (action === "batch-retry") {
            try {
              await ctx.invoke("retry_jobs", { jobIds: ids });
              for (const id of ids) checks.delete(id);
              showToast(`Retried ${ids.length} queued job${ids.length === 1 ? "" : "s"}.`, "ok");
              await ctx.refreshSnapshot();
            } catch (error) {
              showToast(String(error), "err");
            }
            return;
          }
          if (action === "batch-stop") {
            const results = await Promise.allSettled(ids.map((jid) => ctx.invoke("stop_job", { jobId: jid })));
            const failed = results.filter((r): r is PromiseRejectedResult => r.status === "rejected");
            if (failed.length > 0) {
              showToast(`Failed to stop ${failed.length} of ${ids.length} job${ids.length === 1 ? "" : "s"}: ${String(failed[0].reason)}`, "err");
            } else {
              showToast(`Stopped ${ids.length} queued job${ids.length === 1 ? "" : "s"}.`, "info");
            }
            await ctx.refreshSnapshot();
            return;
          }
          if (action === "batch-remove") {
            const targets = ids.map((jid) => queueJobsById.get(jid)).filter((j): j is JobRecord => Boolean(j));
            if (!targets.length) return;
            try {
              await ctx.confirmAndDequeueJobs(targets);
            } catch (error) {
              showToast(String(error), "err");
            }
            return;
          }
        },
        onAction: async (id: string, action: string) => {
          if (!isCurrent()) return;
          const currentQueue = ctx.activeQueue();
          if (!currentQueue || currentQueue.id !== q.id) return;
          const job = queueJobsById.get(id);
          if (!job) return;
          if (action === "inspect-recipe") {
            openJobRecipeModal(job);
            return;
          }
          if (action === "filter-same-video") {
            const sp = (job.source_path || "").trim();
            if (!sp) return;
            if (ctx.getQueuePageSameVideoPath() === sp) {
              ctx.setQueuePageSameVideoPath(null);
            } else {
              ctx.setQueuePageSameVideoPath(sp);
              ctx.setQueuePageFilter("all");
            }
            renderActiveQueuePage();
            return;
          }
          if (action === "compare-group") {
            const sp = (job.source_path || "").trim();
            if (!sp) return;
            ctx.setQueuePageSameVideoPath(sp);
            ctx.setMultiCodecIncludeDecided(true);
            ctx.setQueuePageFilter("actionable");
            ctx.setQueuePageActionableSubFilter("multi_codec");
            ctx.persistActiveTabFiltersIfChanged(currentQueue);
            renderActiveQueuePage();
            return;
          }
          if (action === "live") { ctx.openLivePreviewModal(id); return; }
          if (action === "suspend-encode") { await ctx.invoke("suspend_job_encode", { jobId: id }).catch((error) => showToast(String(error), "warn")); return; }
          if (action === "resume-encode") { await ctx.invoke("resume_job_encode", { jobId: id }).catch((error) => showToast(String(error), "warn")); return; }
          if (action === "stop") { await ctx.invoke("stop_job", { jobId: id }).catch((error) => showToast(String(error), "warn")); return; }
          if (action === "show") { await ctx.invoke("reveal_output", { path: job.destination_path }).catch((error) => showToast(String(error), "warn")); return; }
          if (action === "reveal-source") { await ctx.invoke("reveal_output", { path: job.source_path }).catch((error) => showToast(String(error), "warn")); return; }
          if (action === "requeue") { await ctx.requeueJobsWithCurrentSetup(currentQueue, [id]); return; }
          if (action.startsWith("jump-replaced:")) {
            const targetId = action.slice("jump-replaced:".length);
            if (!targetId) return;
            if (!queuePageVisibleIds.has(targetId)) {
              ctx.setQueuePageFilter("all");
            }
            ctx.setSelectedJobId(targetId);
            ctx.setSidebarMode("job");
            queuePageHighlightedJobId = targetId;
            if (queuePageHighlightTimer) clearTimeout(queuePageHighlightTimer);
            renderActiveQueuePage();
            ctx.renderSidebar();
            requestAnimationFrame(() => {
              if (isCurrent()) queuePageState.rowsController?.scrollToRow(targetId);
            });
            queuePageHighlightTimer = setTimeout(() => {
              queuePageHighlightTimer = null;
              if (queuePageHighlightedJobId === targetId) {
                queuePageHighlightedJobId = null;
                const aq = ctx.activeQueue();
                if (aq && activeMode(aq) === "encode" && ctx.activeEncodeSubView(aq) === "queue") {
                  renderActiveQueuePage();
                }
              }
            }, 2400);
            return;
          }
          if (action === "replace-orig") { await ctx.replaceOriginalWithCompletedJob(job); return; }
          if (action === "resolve") { void ctx.openResolveStagedModal(id); return; }
          if (action === "retry") {
            checks.delete(id);
            await ctx.invoke("retry_jobs", { jobIds: [id] }).catch((error) => showToast(String(error), "warn"));
            return;
          }
          if (action === "retry-tolerant") {
            checks.delete(id);
            await ctx.invoke("retry_jobs_tolerant", { jobIds: [id] })
              .then(() => showToast("Retrying with tolerant decode (ignoring corrupt input frames)", "ok"))
              .catch((error) => showToast(String(error), "warn"));
            return;
          }
          if (action.startsWith("retry-preset:")) {
            const [, presetKind, presetId] = action.split(":");
            if (presetId) {
              checks.delete(id);
              await ctx.invoke("retry_job_with_preset", { jobId: id, presetId, presetKind: presetKind || null })
                .catch((error) => showToast(String(error), "warn"));
            }
            return;
          }
          if (action === "retry-preset-pick") {
            const curSnap = ctx.getSnapshot();
            const allSaved = [
              ...(curSnap?.named_presets || []).filter((p) => !p.playground_only && JSON.stringify(p.recipe) !== JSON.stringify(job.recipe)).map((p) => ({
                id: p.id, kind: "preset", name: p.name,
                summary: p.recipe.family === "remux" ? `Remux · ${p.recipe.container.toUpperCase()}` : `${p.recipe.codec.toUpperCase()} CRF ${p.recipe.crf} · ${p.recipe.container.toUpperCase()}`,
              })),
              ...(curSnap?.profiles || []).filter((p) => JSON.stringify(p.recipe) !== JSON.stringify(job.recipe)).map((p) => ({
                id: p.id, kind: "profile", name: p.name,
                summary: p.recipe.family === "remux" ? `Remux · ${p.recipe.container.toUpperCase()}` : `${p.recipe.codec.toUpperCase()} CRF ${p.recipe.crf} · ${p.recipe.container.toUpperCase()}`,
              })),
            ];
            if (!allSaved.length) {
              ctx.openModalEl(
                "Retry with Saved Preset",
                {
                  kind: "message",
                  paragraphs: [
                    { segments: [{ text: "You don't have another saved preset yet." }] },
                    {
                      muted: true,
                      segments: [
                        { text: "Save your encode settings using " },
                        { text: "+ Save Preset", bold: true },
                        { text: " in Queue Setup first, then retry this job with it." },
                      ],
                    },
                  ],
                },
                [{ label: "OK", cls: "btn btn-primary", onClick: ctx.closeModal }],
              );
              return;
            }
            ctx.openModalEl(
              "Retry with Saved Preset",
              {
                kind: "retryPreset",
                state: {
                  fileName: jobFileName(job),
                  presets: allSaved,
                  onPick: async (kind, pid) => {
                    ctx.closeModal();
                    if (!pid) return;
                    checks.delete(id);
                    await ctx.invoke("retry_job_with_preset", { jobId: id, presetId: pid, presetKind: kind || null })
                      .catch((error) => showToast(String(error), "warn"));
                  },
                },
              },
              [{ label: "Cancel", cls: "btn", onClick: ctx.closeModal }],
            );
            return;
          }
          if (action === "rename-source") {
            ctx.openRenameSourceVideoModal(job);
            return;
          }
          if (action === "delete-source") {
            const sp = (job.source_path || "").trim();
            const alreadyReplaced =
              job.cleanup_outcome === "trashed" ||
              job.output_mode === "replace_original" ||
              (Boolean(job.destination_path) && job.destination_path === job.source_path) ||
              (Boolean(sp) && queuePageAllJobs.some((other) =>
                (other.source_path || "").trim() === sp &&
                other.status === "completed" &&
                (other.cleanup_outcome === "trashed" || other.output_mode === "replace_original" || other.destination_path === other.source_path)
              ));
            if (alreadyReplaced) {
              showToast("Source video was already replaced and cannot be deleted from here.", "info");
              return;
            }
            ctx.confirmAndDeleteJobSources([job]);
            return;
          }
          if (action === "delete-output") {
            ctx.confirmAndDeleteJobOutputs([job], job.staged_path ? "Delete Partial Output" : "Delete Encoded Output");
            return;
          }
          if (action === "delete-output-perm-remove") {
            const bytes = deletableOutputBytes(job);
            const sizeStr = bytes > 0 ? ` (${fmtBytes(bytes)})` : "";
            const targetLabel = job.staged_path ? "partial output" : "encoded output";
            ctx.openModalEl(
              "Delete Output Permanently & Remove?",
              {
                kind: "message",
                paragraphs: [
                  {
                    segments: [
                      { text: `Permanently delete the ${targetLabel} for ` },
                      { text: jobFileName(job), bold: true },
                      { text: `${sizeStr} and remove it from the Queue?` },
                    ],
                  },
                  {
                    muted: true,
                    segments: [
                      { text: "This permanently deletes the output file from disk (cannot be undone) and removes the job from the queue while keeping the original video in the Video List." },
                    ],
                  },
                ],
              },
              [
                { label: "Cancel", cls: "btn btn-ghost", onClick: ctx.closeModal },
                {
                  label: "Delete Permanently & Remove",
                  cls: "btn btn-danger",
                  onClick: async () => {
                    try {
                      const removed = await dequeueWithProgress(ctx, [job.id], false);
                      if (removed === null) return;
                      checks.delete(job.id);
                      showToast("Removed from Queue. Original video kept.", "info");
                      void ctx.refreshSnapshot().catch(() => showToast("Queue changed. Refresh to see the latest state.", "warn"));
                    } catch (error) {
                      showToast(String(error), "warn");
                    }
                  },
                },
              ],
            );
            return;
          }
          if (action === "remove") {
            await ctx.confirmAndDequeueJobs([job]);
            return;
          }
          if (action === "open-staged") {
            await ctx.invoke("reveal_staged_file", { jobId: id }).catch((error) => showToast(String(error), "warn"));
            return;
          }
          if (action === "resolve-same") {
            const ids = queuePageAllJobs.filter((candidate) => isPublishRecoverableJob(candidate) && errorGroupKey(candidate) === errorGroupKey(job)).map((candidate) => candidate.id);
            ctx.openBatchResolveModal(ids); return;
          }
          if (action === "compare") {
            try {
              const info = await ctx.invoke<StagedOutputInfo>("get_staged_output_info", { jobId: id, comparisonOnly: true });
              void ctx.openStagedCompareModal(info);
            } catch (error) { showToast(String(error), "warn"); }
            return;
          }
          if (action === "move-up" || action === "move-down") {
            const curSnap = ctx.getSnapshot();
            const ids = (curSnap?.jobs || []).filter((candidate) => candidate.queue_id === job.queue_id).map((candidate) => candidate.id);
            const waiting = (curSnap?.jobs || []).filter((candidate) => candidate.queue_id === job.queue_id && ["ready", "queued"].includes(candidate.status)).map((candidate) => candidate.id);
            const pos = waiting.indexOf(id);
            const neighbor = waiting[pos + (action === "move-up" ? -1 : 1)];
            const a = ids.indexOf(id);
            const b = ids.indexOf(neighbor);
            if (a >= 0 && b >= 0) {
              [ids[a], ids[b]] = [ids[b], ids[a]];
              await ctx.invoke("reorder_jobs", { queueId: job.queue_id, orderedJobIds: ids });
            }
          }
          if (action.startsWith("move-before:") || action.startsWith("move-after:")) {
            const placeBefore = action.startsWith("move-before:");
            const targetId = action.slice(placeBefore ? "move-before:".length : "move-after:".length);
            if (!targetId || targetId === id) return;
            const curSnap = ctx.getSnapshot();
            const ids = (curSnap?.jobs || []).filter((candidate) => candidate.queue_id === job.queue_id).map((candidate) => candidate.id);
            const waiting = (curSnap?.jobs || []).filter((candidate) => candidate.queue_id === job.queue_id && ["ready", "queued"].includes(candidate.status)).map((candidate) => candidate.id);
            const waitingSet = new Set(waiting);
            if (!waitingSet.has(id) || !waitingSet.has(targetId)) return;
            const nextWaiting = waiting.filter((wid) => wid !== id);
            const targetIdx = nextWaiting.indexOf(targetId);
            if (targetIdx < 0) return;
            nextWaiting.splice(placeBefore ? targetIdx : targetIdx + 1, 0, id);
            if (nextWaiting.every((wid, i) => wid === waiting[i])) return;
            let cursor = 0;
            const nextOrdered = ids.map((jid) => (waitingSet.has(jid) ? nextWaiting[cursor++] : jid));
            await ctx.invoke("reorder_jobs", { queueId: job.queue_id, orderedJobIds: nextOrdered }).catch((error) => showToast(String(error), "warn"));
          }
          if (action.startsWith("reorder-waiting:")) {
            let nextWaiting: unknown;
            try {
              nextWaiting = JSON.parse(action.slice("reorder-waiting:".length));
            } catch {
              return;
            }
            if (!Array.isArray(nextWaiting) || nextWaiting.length < 2) return;
            const curSnap = ctx.getSnapshot();
            const ids = (curSnap?.jobs || []).filter((candidate) => candidate.queue_id === job.queue_id).map((candidate) => candidate.id);
            const waiting = (curSnap?.jobs || []).filter((candidate) => candidate.queue_id === job.queue_id && ["ready", "queued"].includes(candidate.status)).map((candidate) => candidate.id);
            const waitingSet = new Set(waiting);
            const cleaned = nextWaiting.filter((wid): wid is string => typeof wid === "string" && waitingSet.has(wid));
            for (const wid of waiting) if (!cleaned.includes(wid)) cleaned.push(wid);
            if (cleaned.length !== waiting.length || cleaned.every((wid, i) => wid === waiting[i])) return;
            let cursor = 0;
            const nextOrdered = ids.map((jid) => (waitingSet.has(jid) ? cleaned[cursor++] : jid));
            await ctx.invoke("reorder_jobs", { queueId: job.queue_id, orderedJobIds: nextOrdered }).catch((error) => showToast(String(error), "warn"));
          }
        },
        onMounted: (ctrl) => {
          if (!isCurrent()) return;
          const table = ctrl.getTable();
          if (table) ctx.initResizableTable(table, qpCols, ctx.getQueueColWidths(), QUEUE_COL_DEFAULTS, "ms_queue_col_widths_v8", (next) => { ctx.setQueueColWidths(next); }, true);
        },
      };
    } else if (queuePageState.rowsController) {
      queuePageState.rowsController.update(tableState);
      if (queuePageRowsColsSig !== qpColsSig) {
        queuePageRowsColsSig = qpColsSig;
        const table = queuePageState.rowsController.getTable();
        if (table) ctx.initResizableTable(table, qpCols, ctx.getQueueColWidths(), QUEUE_COL_DEFAULTS, "ms_queue_col_widths_v8", (next) => { ctx.setQueueColWidths(next); }, true);
      }
    }
  }

  return {
    getJobLiveProgress,
    getOrderedActiveQueueJobs,
    buildQueueCompressionView,
    buildQueueBitrateDiffView,
    syncQueueTelemetry,
    updateQueueTelemetryDom,
    updateEncodeProgressDom,
    updateQueuePageProgressDom,
    openEnqueueConsentModal,
    openResumeQueueConsentModal,
    renderTabQueueView,
  };
}
