import type {
  JobRecord,
  QueueTab,
} from "../app-domain";
import { chromeState } from "../chrome/chrome.svelte";
import type { WorkspaceMode } from "../chrome/modes";
import { encodeState } from "../encode/encode-state.svelte";
import { formatBytes as fmtBytes, formatDuration as fmtDuration } from "../format-media";
import type { AppContext } from "./context";
import {
  activeMode,
  buildProgressSummary,
  canonicalCodecLabel,
  fmtEncodeTime,
  fmtRatio,
  isEncodeSelectableJob,
  isModernCodec,
  isQueuedJob,
  jobFileName,
  jobVideoInfo,
  knownJobOutputBytes,
  statusBadgeClass,
  statusLabel,
} from "./helpers";

export interface StatsController {
  runStatsViewRedrawNow: () => void;
  flushDeferredStatsRedraw: () => void;
  scheduleStatsViewRedraw: () => void;
  initResizableTable: (
    tbl: HTMLElement,
    colKeys: string[],
    widthsMap: Record<string, number>,
    defaultsMap: Record<string, number>,
    storageKey: string,
    onUpdate: (next: Record<string, number>) => void,
    freeScroll?: boolean
  ) => void;
  patchSingleEncodeRowStats: (updatedJob: JobRecord) => void;
  renderStatsGraphView: (q: QueueTab, rawJobs: JobRecord[], opts?: { mode?: WorkspaceMode; totalUnfiltered?: number }) => void;
}

export function createStatsController(ctx: AppContext): StatsController {
  let deferredStatsRedraw = false;
  let statsRedrawTimer: ReturnType<typeof setTimeout> | null = null;
  let exploreStatsRefreshTimer: ReturnType<typeof setTimeout> | null = null;
  let statsTopMode: "largest" | "bitrate" = "largest";

  function runStatsViewRedrawNow() {
    if (ctx.isUiInteractionBusy()) {
      deferredStatsRedraw = true;
      return;
    }
    deferredStatsRedraw = false;
    const q = ctx.activeQueue();
    if (!q) return;
    const jobs = ctx.activeQueueJobs();
    if (activeMode(q) === "encode" && ctx.activeEncodeSubView(q) === "stats") {
      renderStatsGraphView(q, jobs, { mode: "encode" });
    } else if (activeMode(q) === "explore" && ctx.getExploreViewMode() === "stats") {
      renderStatsGraphView(q, jobs, { mode: "explore" });
    }
  }

  function flushDeferredStatsRedraw() {
    if (!deferredStatsRedraw || ctx.isUiInteractionBusy()) return;
    runStatsViewRedrawNow();
  }

  function scheduleStatsViewRedraw() {
    if (statsRedrawTimer) return;
    statsRedrawTimer = setTimeout(() => {
      statsRedrawTimer = null;
      runStatsViewRedrawNow();
    }, 650);
  }

  function initResizableTable(
    tbl: HTMLElement,
    colKeys: string[],
    widthsMap: Record<string, number>,
    defaultsMap: Record<string, number>,
    storageKey: string,
    onUpdate: (next: Record<string, number>) => void,
    freeScroll = true
  ) {
    if (!tbl) return;
    const owner = ctx.activeQueue()?.id;
    const isCurrent = () => tbl.isConnected && owner === ctx.activeQueue()?.id;
    const tableEl = tbl as HTMLTableElement & { __msResizeObserver?: ResizeObserver };
    tableEl.querySelectorAll(":scope > colgroup").forEach((existing) => existing.remove());
    const colgroup = document.createElement("colgroup");
    colKeys.forEach((key) => {
      const col = document.createElement("col");
      col.dataset.colKey = key;
      colgroup.appendChild(col);
    });
    tableEl.insertBefore(colgroup, tableEl.firstChild);

    const MIN_COL_WIDTHS: Record<string, number> = {
      chk: 28,
      rowNum: 32,
      preview: 76,
      rank: 40,
      file: 140,
      video: 140,
      recipe: 100,
      codec: 64,
      res: 80,
      duration: 64,
      size: 68,
      source: 64,
      bitrate: 72,
      compression: 120,
      status: 0,
      actions: 116,
    };

    const expandKey = colKeys.includes("video") ? "video" : colKeys.includes("file") ? "file" : null;
    const renderedWidths: Record<string, number> = {};
    let hasManualResize = false;

    const readBaseWidth = (key: string): number => {
      const fallback = defaultsMap[key] ?? 110;
      const raw = Number(widthsMap[key] ?? fallback);
      return Math.max(MIN_COL_WIDTHS[key] ?? 48, Math.round(raw));
    };

    function syncColElements() {
      let total = 0;
      colKeys.forEach((k) => {
        const w = renderedWidths[k] ?? readBaseWidth(k);
        renderedWidths[k] = w;
        total += w;
        const col = ctx.queryHtml(colgroup, `col[data-col-key="${k}"]`);
        if (col) col.style.width = `${w}px`;
        if (k === "status") ctx.queryHtml(tableEl, 'thead th[data-column="status"]')?.classList.toggle("qp-status-collapsed", w === 0);
      });
      tableEl.style.width = `${total}px`;
      tableEl.style.minWidth = `${total}px`;
    }

    function applyInitialOrAutoFit() {
      const wrap = tableEl.parentElement;
      const avail = wrap ? Math.floor(wrap.clientWidth) : 0;
      let totalRaw = 0;
      for (const k of colKeys) {
        renderedWidths[k] = readBaseWidth(k);
        totalRaw += renderedWidths[k];
      }
      if (freeScroll && avail > totalRaw && expandKey) {
        renderedWidths[expandKey] += avail - totalRaw;
      }
      syncColElements();
    }

    applyInitialOrAutoFit();
    const prevRo = tableEl.__msResizeObserver;
    if (prevRo) prevRo.disconnect();
    if (typeof ResizeObserver !== "undefined" && tableEl.parentElement) {
      const ro = new ResizeObserver(() => {
        if (!tableEl.isConnected) { ro.disconnect(); return; }
        if (!ctx.getIsColResizing() && !hasManualResize) applyInitialOrAutoFit();
      });
      ro.observe(tableEl.parentElement);
      tableEl.__msResizeObserver = ro;
    }

    const thead = tableEl.tHead;
    if (thead && !thead.dataset.resizeHoverBound) {
      thead.dataset.resizeHoverBound = "1";
      thead.addEventListener("mouseenter", () => { ctx.setIsTableHeaderInteracting(true); });
      thead.addEventListener("mouseleave", () => {
        if (!ctx.getIsColResizing()) {
          ctx.setIsTableHeaderInteracting(false);
          ctx.flushDeferredRender();
        }
      });
    }

    ctx.queryHtmlAll(tableEl, ".col-resize-handle[data-resize-col]").forEach((handle) => {
      handle.ondblclick = (ev) => {
        if (!isCurrent()) return;
        ev.preventDefault();
        ev.stopPropagation();
        hasManualResize = false;
        const next = { ...defaultsMap };
        Object.assign(widthsMap, next);
        onUpdate(next);
        ctx.saveColWidths(storageKey, next);
        applyInitialOrAutoFit();
      };

      handle.onmousedown = (ev) => {
        if (!isCurrent()) return;
        if (ev.button !== 0) return;
        ev.preventDefault();
        ev.stopPropagation();
        const key = handle.getAttribute("data-resize-col");
        const col = ctx.queryHtml(colgroup, `col[data-col-key="${key}"]`);
        const th = handle.closest("th");
        if (!col || !th || !key) return;
        const startX = ev.clientX;
        const startWidth = renderedWidths[key] || Math.round(th.getBoundingClientRect().width) || readBaseWidth(key);
        const minColW = MIN_COL_WIDTHS[key] ?? 48;
        hasManualResize = true;
        ctx.setIsColResizing(true);
        ctx.setIsTableHeaderInteracting(true);
        handle.classList.add("active");
        document.body.style.cursor = "col-resize";

        const onMove = (mv: MouseEvent) => {
          if (!isCurrent()) return;
          const nextW = Math.max(minColW, Math.min(820, Math.round(startWidth + (mv.clientX - startX))));
          widthsMap[key] = nextW;
          renderedWidths[key] = nextW;
          syncColElements();
        };
        const onUp = () => {
          window.removeEventListener("mousemove", onMove);
          window.removeEventListener("mouseup", onUp);
          ctx.setIsColResizing(false);
          ctx.setSuppressSortClickUntil(Date.now() + 240);
          handle.classList.remove("active");
          document.body.style.cursor = "";
          if (!isCurrent()) {
            ctx.setIsTableHeaderInteracting(false);
            ctx.flushDeferredRender();
            return;
          }
          const next = { ...widthsMap };
          onUpdate(next);
          ctx.saveColWidths(storageKey, next);
          if (!tableEl.tHead?.matches(":hover")) {
            ctx.setIsTableHeaderInteracting(false);
            ctx.flushDeferredRender();
          }
        };
        window.addEventListener("mousemove", onMove);
        window.addEventListener("mouseup", onUp);
      };
    });
  }

  function patchSingleEncodeRowStats(updatedJob: JobRecord) {
    const snapshot = ctx.getSnapshot();
    if (!updatedJob || !snapshot) return;
    const idx = (snapshot.jobs || []).findIndex((j) => j.id === updatedJob.id);
    if (idx >= 0) snapshot.jobs[idx] = updatedJob;
    else if (!snapshot.jobs_paged || updatedJob.queue_id !== snapshot.active_queue_id) snapshot.jobs.push(updatedJob);
    const buf = ctx.bgBuffersByQueue.get(updatedJob.queue_id);
    if (buf) {
      const existingBufJob = buf.jobsById.get(updatedJob.id) as (JobRecord & { _lightweight?: boolean }) | undefined;
      if (existingBufJob) {
        Object.assign(existingBufJob, updatedJob);
        delete existingBufJob._lightweight;
      } else {
        buf.jobsById.set(updatedJob.id, updatedJob);
      }
      for (let i = 0; i < buf.jobsSlots.length; i++) {
        if (buf.jobsSlots[i]?.id === updatedJob.id) { buf.jobsSlots[i] = updatedJob; break; }
      }
      for (let i = 0; i < buf.largestSlots.length; i++) {
        if (buf.largestSlots[i]?.id === updatedJob.id) { buf.largestSlots[i] = updatedJob; break; }
      }
    }
    ctx.setEncodeRowsCache(null);
    const encodeJobsById = ctx.getEncodeJobsById();
    if (encodeJobsById.has(updatedJob.id)) encodeJobsById.set(updatedJob.id, updatedJob);
    const renderedAll = ctx.getRenderedEncodeAllJobs();
    const aIdx = renderedAll.findIndex((j) => j.id === updatedJob.id);
    if (aIdx >= 0) renderedAll[aIdx] = updatedJob;
    const renderedVis = ctx.getRenderedEncodeJobs();
    const rIdx = renderedVis.findIndex((j) => j.id === updatedJob.id);
    if (rIdx >= 0) renderedVis[rIdx] = updatedJob;

    const q = ctx.activeQueue();
    if (!q || q.id !== updatedJob.queue_id) return;
    const qJobs = ctx.activeQueueJobs();
    ctx.renderStatsProgressBanner(q, qJobs);
    scheduleStatsViewRedraw();

    const info = jobVideoInfo(updatedJob);
    const activeProg = snapshot.active_progress;
    const progress = activeProg?.job_id === updatedJob.id
      ? buildProgressSummary(activeProg, false)
      : null;
    const knownOut = knownJobOutputBytes(updatedJob);
    const selectedStatus = updatedJob.status === "listed" || (updatedJob.status === "canceled" && updatedJob.status_reason === "Not selected");
    let rowStatus = statusLabel(updatedJob.status);
    let statusClass = "";
    if (progress) rowStatus = "Encoding";
    else if (updatedJob.status === "completed" && knownOut > 0) {
      const timeStr = fmtEncodeTime(updatedJob);
      rowStatus = `Done ${fmtRatio(updatedJob.input_bytes, knownOut)} · ${fmtBytes(knownOut)}${timeStr ? ` · ${timeStr}` : ""}`;
      statusClass = "ok";
    }
    else if (["ready", "queued"].includes(updatedJob.status)) { rowStatus = "In Queue"; statusClass = "neutral"; }
    else if (["verifying", "publishing"].includes(updatedJob.status)) statusClass = "active";
    else if (info.isPendingStats) rowStatus = "Computing stats…";
    else if (selectedStatus) { rowStatus = ctx.checkedJobIds.has(updatedJob.id) ? "Selected" : "Ready"; statusClass = ctx.checkedJobIds.has(updatedJob.id) ? "active" : ""; }
    else if (knownOut > 0) rowStatus = `${rowStatus} · ${fmtRatio(updatedJob.input_bytes, knownOut)} · ${fmtBytes(knownOut)}`;
    else {
      const badgeClass = statusBadgeClass(updatedJob.status);
      statusClass = badgeClass.includes("ok") ? "ok" : badgeClass.includes("warn") ? "warn" : badgeClass.includes("err") ? "err" : badgeClass.includes("active") ? "active" : "";
    }
    encodeState.rowsController?.updateRow(updatedJob.id, {
      codec: info.codec,
      modernCodec: isModernCodec(info.codec),
      resolution: info.res,
      duration: info.dur > 0 ? fmtDuration(info.dur) : "—",
      bitrate: info.mbps > 0 ? `${info.mbps} Mbps` : "—",
      iconKind: ["encoding", "verifying", "publishing"].includes(updatedJob.status) ? "running" : updatedJob.status === "completed" ? "done" : ["failed", "needs_attention"].includes(updatedJob.status) ? "failed" : ["interrupted", "canceled"].includes(updatedJob.status) ? "paused" : "waiting",
      selectable: isEncodeSelectableJob(updatedJob),
      status: rowStatus,
      statusClass,
      selectionBadge: selectedStatus && !info.isPendingStats,
    });

    if (ctx.getSelectedJobId() === updatedJob.id) {
      ctx.renderSidebar();
    }

    const alreadyHevc = qJobs.filter((j) => !isQueuedJob(j) && j.status === "listed" && isModernCodec(jobVideoInfo(j).codec));
    const skipBtn = ctx.$("btn-triage-skip-hevc");
    if (skipBtn) {
      skipBtn.classList.toggle("hidden", alreadyHevc.length === 0);
      if (alreadyHevc.length > 0) skipBtn.textContent = `Remove ${alreadyHevc.length} HEVC/AV1`;
    }
    if (activeMode(q) === "encode" && ctx.activeEncodeSubView(q) === "list") {
      Object.assign(chromeState.actions, ctx.updateEncodeStartControl(q, qJobs));
    } else if (activeMode(q) === "explore") {
      if (!exploreStatsRefreshTimer) {
        exploreStatsRefreshTimer = setTimeout(() => {
          exploreStatsRefreshTimer = null;
          const aq = ctx.activeQueue();
          if (aq && activeMode(aq) === "explore") {
            ctx.renderExploreView(aq, ctx.activeQueueJobs());
          }
        }, 160);
      }
    }
  }

  function renderStatsGraphView(q: QueueTab, rawJobs: JobRecord[], opts: { mode?: WorkspaceMode; totalUnfiltered?: number } = {}) {
    const isEncodeMode = opts.mode !== "explore";
    const jobs = isEncodeMode ? ctx.filterEncodeJobs(rawJobs) : rawJobs;
    const unfilteredCount = opts.totalUnfiltered ?? rawJobs.length;
    const isFiltered = jobs.length < unfilteredCount;

    const totalFiles = jobs.length;
    const totalBytes = jobs.reduce((a, b) => a + (b.input_bytes || 0), 0);
    const probedJobs = jobs.filter((j) => Boolean(j.probe));
    const infos = jobs.map((j) => ({ job: j, info: jobVideoInfo(j), canon: canonicalCodecLabel(j) || "PENDING" }));
    const totalDur = infos.reduce((a, x) => a + (x.info.dur || 0), 0);
    const avgBrMbps = totalDur > 0 ? +(((totalBytes * 8) / totalDur) / 1_000_000).toFixed(1) : 0;
    const peakBrMbps = infos.reduce((m, x) => Math.max(m, x.info.mbps || 0), 0);
    const sortedBytes = jobs.map((j) => j.input_bytes || 0).sort((a, b) => a - b);
    const medianBytes = sortedBytes.length > 0 ? sortedBytes[Math.floor(sortedBytes.length / 2)] : 0;

    const modernItems = infos.filter((x) => x.job.probe && isModernCodec(x.info.codec));
    const modernBytes = modernItems.reduce((a, x) => a + (x.job.input_bytes || 0), 0);
    const reencodeItems = infos.filter((x) => x.job.probe && !isModernCodec(x.info.codec));
    const reencodeBytes = reencodeItems.reduce((a, x) => a + (x.job.input_bytes || 0), 0);

    const codecMap = new Map<string, { label: string; count: number; bytes: number; isModern: boolean; pending: boolean }>();
    for (const x of infos) {
      const key = x.job.probe ? (x.canon || x.info.codec || "OTHER") : "Computing stats…";
      const cur = codecMap.get(key) || { label: key, count: 0, bytes: 0, isModern: Boolean(x.job.probe && isModernCodec(x.info.codec)), pending: !x.job.probe };
      cur.count += 1;
      cur.bytes += x.job.input_bytes || 0;
      codecMap.set(key, cur);
    }
    const rawCodecBuckets = Array.from(codecMap.values()).sort((a, b) => b.bytes - a.bytes);
    const maxCodecBytes = Math.max(1, ...rawCodecBuckets.map((b) => b.bytes));

    const MB = 1024 * 1024;
    const GB = 1024 * MB;
    const sizeDefs = [
      { label: "< 100 MB", min: 0, max: 100 * MB },
      { label: "100 – 500 MB", min: 100 * MB, max: 500 * MB },
      { label: "500 MB – 1 GB", min: 500 * MB, max: 1 * GB },
      { label: "1 – 2 GB", min: 1 * GB, max: 2 * GB },
      { label: "2 – 5 GB", min: 2 * GB, max: 5 * GB },
      { label: "5+ GB", min: 5 * GB, max: Infinity },
    ];
    const rawSizeBuckets = sizeDefs.map((d) => {
      const items = jobs.filter((j) => (j.input_bytes || 0) >= d.min && (j.input_bytes || 0) < d.max);
      return { label: d.label, count: items.length, bytes: items.reduce((a, j) => a + (j.input_bytes || 0), 0) };
    });
    const maxSizeBytes = Math.max(1, ...rawSizeBuckets.map((b) => b.bytes));

    const resMap = new Map([
      ["4K (2160p+)", { label: "4K (2160p+)", count: 0, bytes: 0 }],
      ["1440p", { label: "1440p", count: 0, bytes: 0 }],
      ["1080p", { label: "1080p", count: 0, bytes: 0 }],
      ["720p", { label: "720p", count: 0, bytes: 0 }],
      ["SD (< 720p)", { label: "SD (< 720p)", count: 0, bytes: 0 }],
      ["Unknown / Pending", { label: "Unknown / Pending", count: 0, bytes: 0 }],
    ]);
    for (const x of infos) {
      const h = x.info.v?.height || 0;
      const w = x.info.v?.width || 0;
      const effH = (h || w) ? Math.max(Math.min(w, h), Math.round(Math.max(w, h) * 9 / 16)) : 0;
      const key = effH >= 2000 ? "4K (2160p+)" : effH >= 1350 ? "1440p" : effH >= 1000 ? "1080p" : effH >= 680 ? "720p" : effH > 0 ? "SD (< 720p)" : "Unknown / Pending";
      const cur = resMap.get(key)!;
      cur.count += 1;
      cur.bytes += x.job.input_bytes || 0;
    }
    const rawResBuckets = Array.from(resMap.values()).filter((b) => b.count > 0);
    const maxResBytes = Math.max(1, ...rawResBuckets.map((b) => b.bytes));

    const brDefs = [
      { label: "> 20 Mbps (Very High)", match: (m: number) => m > 20 },
      { label: "10 – 20 Mbps (High)", match: (m: number) => m >= 10 && m <= 20 },
      { label: "4 – 10 Mbps (Medium)", match: (m: number) => m >= 4 && m < 10 },
      { label: "< 4 Mbps (Compact)", match: (m: number) => m > 0 && m < 4 },
      { label: "Unknown / Pending", match: (m: number) => !m || m <= 0 },
    ];
    const rawBrBuckets = brDefs.map((d) => {
      const items = infos.filter((x) => d.match(x.info.mbps));
      return { label: d.label, count: items.length, bytes: items.reduce((a, x) => a + (x.job.input_bytes || 0), 0) };
    }).filter((b) => b.count > 0);
    const maxBrBytes = Math.max(1, ...rawBrBuckets.map((b) => b.bytes));

    const durDefs = [
      { label: "< 1 min", min: 0.01, max: 60 },
      { label: "1 – 5 min", min: 60, max: 300 },
      { label: "5 – 15 min", min: 300, max: 900 },
      { label: "15 – 60 min", min: 900, max: 3600 },
      { label: "1h+", min: 3600, max: Infinity },
    ];
    const rawDurBuckets = durDefs.map((d) => {
      const items = infos.filter((x) => (x.info.dur || 0) >= d.min && (x.info.dur || 0) < d.max);
      return { label: d.label, count: items.length, bytes: items.reduce((a, x) => a + (x.job.input_bytes || 0), 0) };
    }).filter((b) => b.count > 0);
    const maxDurBytes = Math.max(1, ...rawDurBuckets.map((b) => b.bytes));

    const extMap = new Map<string, { label: string; count: number; bytes: number }>();
    const audioMap = new Map<string, number>();
    let tenBitCount = 0;
    let hdrCount = 0;
    let highFpsCount = 0;
    let vfrCount = 0;
    const parseFps = (raw?: string | null): number => {
      if (!raw) return 0;
      const parts = raw.split("/");
      if (parts.length === 2) {
        const num = Number(parts[0]);
        const den = Number(parts[1]);
        return den > 0 ? num / den : 0;
      }
      return Number(raw) || 0;
    };
    for (const x of infos) {
      const extMatch = (x.job.source_path || "").match(/\.([a-z0-9]+)$/i);
      const ext = extMatch ? extMatch[1].toUpperCase() : "OTHER";
      const cur = extMap.get(ext) || { label: ext, count: 0, bytes: 0 };
      cur.count += 1;
      cur.bytes += x.job.input_bytes || 0;
      extMap.set(ext, cur);

      const v = x.info.v;
      if (v) {
        if ((v.bit_depth && v.bit_depth >= 10) || /10(le|be)?$/i.test(v.pix_fmt || "")) tenBitCount += 1;
        if (/smpte2084|arib-std-b67|bt2020/i.test(`${v.color_transfer || ""} ${v.color_primaries || ""}`)) hdrCount += 1;
        const fps = parseFps(v.avg_frame_rate) || parseFps(v.r_frame_rate);
        if (fps >= 50) highFpsCount += 1;
        if (v.is_vfr) vfrCount += 1;
      }
      const aud = x.job.probe?.streams?.find((s) => s.codec_type === "audio");
      if (aud?.codec_name) {
        const ac = aud.codec_name.toUpperCase();
        audioMap.set(ac, (audioMap.get(ac) || 0) + 1);
      }
    }
    const rawExtBuckets = Array.from(extMap.values()).sort((a, b) => b.bytes - a.bytes).slice(0, 5);
    const maxExtBytes = Math.max(1, ...rawExtBuckets.map((b) => b.bytes));
    const topAudio = Array.from(audioMap.entries()).sort((a, b) => b[1] - a[1]).slice(0, 3);

    const rawTopItems = statsTopMode === "bitrate"
      ? [...infos].filter((x) => x.info.mbps > 0).sort((a, b) => (b.info.mbps || 0) - (a.info.mbps || 0)).slice(0, 8)
      : [...infos].sort((a, b) => (b.job.input_bytes || 0) - (a.job.input_bytes || 0)).slice(0, 8);
    const maxTopVal = statsTopMode === "bitrate"
      ? Math.max(1, rawTopItems[0]?.info?.mbps || 1)
      : Math.max(1, rawTopItems[0]?.job?.input_bytes || 1);

    const pctShare = (bytes: number) => (totalBytes > 0 ? ((bytes / totalBytes) * 100).toFixed(1) : "0.0");
    const view = {
      queueName: q.name,
      isEncodeMode,
      isFiltered,
      totalFiles,
      unfilteredCount,
      probedCount: probedJobs.length,
      totalBytesLabel: fmtBytes(totalBytes),
      totalDurationLabel: fmtDuration(totalDur),
      medianBytesLabel: medianBytes > 0 ? fmtBytes(medianBytes) : "",
      reencodeBytesLabel: fmtBytes(reencodeBytes),
      reencodeCount: reencodeItems.length,
      reencodeSharePct: totalBytes > 0 ? Math.round((reencodeBytes / totalBytes) * 100) : 0,
      modernBytesLabel: fmtBytes(modernBytes),
      modernCount: modernItems.length,
      modernSharePct: totalBytes > 0 ? Math.round((modernBytes / totalBytes) * 100) : 0,
      avgBrMbps,
      peakBrMbps,
      codecBuckets: rawCodecBuckets.map((b) => ({
        label: b.label,
        count: b.count,
        bytesLabel: fmtBytes(b.bytes),
        sharePct: pctShare(b.bytes),
        widthPct: Math.max(2, Math.round((b.bytes / maxCodecBytes) * 100)),
        isModern: b.isModern,
        pending: b.pending,
      })),
      sizeBuckets: rawSizeBuckets.map((b) => ({
        label: b.label,
        count: b.count,
        bytesLabel: fmtBytes(b.bytes),
        sharePct: pctShare(b.bytes),
        widthPct: b.bytes > 0 ? Math.max(2, Math.round((b.bytes / maxSizeBytes) * 100)) : 0,
      })),
      resBuckets: rawResBuckets.map((b) => ({
        label: b.label,
        count: b.count,
        bytesLabel: fmtBytes(b.bytes),
        sharePct: pctShare(b.bytes),
        widthPct: Math.max(2, Math.round((b.bytes / maxResBytes) * 100)),
      })),
      brBuckets: rawBrBuckets.map((b) => ({
        label: b.label,
        count: b.count,
        bytesLabel: fmtBytes(b.bytes),
        sharePct: pctShare(b.bytes),
        widthPct: Math.max(2, Math.round((b.bytes / maxBrBytes) * 100)),
      })),
      durBuckets: rawDurBuckets.map((b) => ({
        label: b.label,
        count: b.count,
        bytesLabel: fmtBytes(b.bytes),
        sharePct: pctShare(b.bytes),
        widthPct: Math.max(2, Math.round((b.bytes / maxDurBytes) * 100)),
      })),
      extBuckets: rawExtBuckets.map((b) => ({
        label: b.label,
        count: b.count,
        bytesLabel: fmtBytes(b.bytes),
        sharePct: pctShare(b.bytes),
        widthPct: Math.max(2, Math.round((b.bytes / maxExtBytes) * 100)),
      })),
      tenBitCount,
      hdrCount,
      highFpsCount,
      vfrCount,
      topAudio,
      topMode: statsTopMode,
      topItems: rawTopItems.map((x) => {
        const val = statsTopMode === "bitrate" ? (x.info.mbps || 0) : (x.job.input_bytes || 0);
        return {
          id: x.job.id,
          fileName: jobFileName(x.job),
          codec: x.info.codec,
          res: x.info.res,
          mbps: x.info.mbps,
          bytesLabel: fmtBytes(x.job.input_bytes),
          isModern: isModernCodec(x.info.codec),
          widthPct: Math.max(2, Math.round((val / maxTopVal) * 100)),
        };
      }),
      onHoverChange: (hovering: boolean) => {
        ctx.setIsChartInteracting(hovering);
        if (!hovering) {
          ctx.flushDeferredRender();
          flushDeferredStatsRedraw();
        }
      },
      onClearFilters: () => {
        ctx.setIsChartInteracting(false);
        ctx.resetAllEncodeFilters();
        renderStatsGraphView(q, rawJobs, opts);
        ctx.renderActionBar();
      },
      onFilterNonModern: () => {
        ctx.setIsChartInteracting(false);
        void (async () => {
          if (activeMode(q) !== "encode") {
            await ctx.invoke("set_queue_tab_type", { queueId: q.id, tabType: "encode" });
          }
          ctx.resetAllEncodeFilters();
          ctx.encodeFilters.codec = "non_modern";
          ctx.setActiveEncodeSubView(q, "list");
          ctx.renderWorkspace();
          ctx.renderActionBar();
        })();
      },
      onBackToList: () => {
        ctx.setIsChartInteracting(false);
        if (opts.mode === "explore") {
          ctx.setExploreViewMode("list");
          ctx.renderExploreView(q, rawJobs);
        } else {
          ctx.setActiveEncodeSubView(q, "list");
          ctx.renderWorkspace();
          ctx.renderActionBar();
        }
      },
      onChangeTopMode: (nextMode: "largest" | "bitrate") => {
        statsTopMode = nextMode;
        renderStatsGraphView(q, rawJobs, opts);
      },
      onSelectCodec: (codecName: string) => {
        ctx.setIsChartInteracting(false);
        void (async () => {
          if (activeMode(q) !== "encode") {
            await ctx.invoke("set_queue_tab_type", { queueId: q.id, tabType: "encode" });
          }
          ctx.resetAllEncodeFilters();
          ctx.encodeFilters.selectedCodecs.add(codecName);
          ctx.setActiveEncodeSubView(q, "list");
          ctx.renderWorkspace();
          ctx.renderActionBar();
        })();
      },
      onSelectJob: (jobId: string) => {
        ctx.setSelectedJobId(jobId);
        ctx.setSidebarMode("job");
        ctx.setSidebarOpen(true);
        ctx.renderSidebar();
      },
    };
    if (opts.mode === "explore") {
      encodeState.exploreStatsView = view;
    } else {
      encodeState.statsView = view;
    }
  }

  return {
    runStatsViewRedrawNow,
    flushDeferredStatsRedraw,
    scheduleStatsViewRedraw,
    initResizableTable,
    patchSingleEncodeRowStats,
    renderStatsGraphView,
  };
}
