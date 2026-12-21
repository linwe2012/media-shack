import type { JobProgressEvent, JobRecord, QueueTab } from "../app-domain";
import { showToast } from "../chrome/chrome.svelte";
import { encodeState } from "../encode/encode-state.svelte";
import type { StagedOutputInfo } from "../file-commands";
import { formatBytes as fmtBytes } from "../format-media";
import type { FrameComparison } from "../preview/preview-types";
import { settingsView } from "../settings-view.svelte";
import { tasksView } from "../tasks-view.svelte";
import type { AppContext } from "./context";
import {
  activeMode,
  imageMimeFromPath,
  jobFileName,
  previewCacheStreamUrl,
  previewProtoBase,
  toByteArray,
} from "./helpers";

export interface PreviewController {
  jobPosterUrl: (jobId: string) => string;
  bumpJobPoster: (jobId: string) => void;
  loadLocalImageUrl: (mediaPath: string) => Promise<string>;
  recordJobPosterError: (jobId: string, errMsg: string) => void;
  getJobPosterForJob: (jobId: string, retry?: boolean) => Promise<{ url: string; sizeBytes: number; cached: boolean }>;
  prepareInlinePreviewForJob: (jobId: string) => Promise<{ url: string; sizeBytes: number; cached: boolean }>;
  triggerBackgroundPosterWarm: (q: QueueTab | null, jobs: JobRecord[], showEncodePreviewCol?: boolean) => void;
  loadRealStoryboardFrames: (job: JobRecord, durSecs: number, stamps: number[], cacheKey: string) => Promise<void>;
  openSamplePreviewModal: (job: JobRecord) => void;
  openStagedCompareModal: (info: StagedOutputInfo) => Promise<void>;
  openLivePreviewModal: (jobId: string, findActiveJobProgress?: (id: string) => JobProgressEvent | null) => void;
}

export function createPreviewController(ctx: AppContext): PreviewController {
  let explorePosterRefreshTimer: ReturnType<typeof setTimeout> | null = null;
  const MAX_PRELOADED_POSTER_IMAGES = 256;
  const POSTER_PRELOAD_CONCURRENCY = 2;
  const POSTER_PRELOAD_PACING_MS = 35;
  const preloadedPosterImages = new Map<string, HTMLImageElement>();
  let posterPreloadGen = 0;
  let posterPreloadQueue: string[] = [];
  const posterPreloadQueuedUrls = new Set<string>();
  let posterPreloadInFlight = 0;
  let posterPreloadTimer: ReturnType<typeof setTimeout> | null = null;

  function touchPreloadedPoster(url: string, img: HTMLImageElement): void {
    if (preloadedPosterImages.has(url)) {
      preloadedPosterImages.delete(url);
    }
    preloadedPosterImages.set(url, img);
    while (preloadedPosterImages.size > MAX_PRELOADED_POSTER_IMAGES) {
      const oldestKey = preloadedPosterImages.keys().next().value;
      if (oldestKey === undefined) break;
      preloadedPosterImages.delete(oldestKey);
    }
  }

  function resetPosterPreloadQueue(): void {
    posterPreloadGen += 1;
    posterPreloadQueue = [];
    posterPreloadQueuedUrls.clear();
    if (posterPreloadTimer !== null) {
      clearTimeout(posterPreloadTimer);
      posterPreloadTimer = null;
    }
  }

  function schedulePosterPreloadPump(gen: number): void {
    if (gen !== posterPreloadGen || posterPreloadTimer !== null) return;
    posterPreloadTimer = setTimeout(() => {
      posterPreloadTimer = null;
      pumpPosterPreload(gen);
    }, POSTER_PRELOAD_PACING_MS);
  }

  function pumpPosterPreload(gen: number): void {
    if (typeof Image === "undefined") return;
    if (gen !== posterPreloadGen) return;
    if (!tasksView.policy.previews_enabled || tasksView.policy.previews_paused) {
      resetPosterPreloadQueue();
      return;
    }
    while (posterPreloadInFlight < POSTER_PRELOAD_CONCURRENCY && posterPreloadQueue.length > 0) {
      const url = posterPreloadQueue.shift()!;
      posterPreloadQueuedUrls.delete(url);
      if (preloadedPosterImages.has(url)) continue;
      posterPreloadInFlight += 1;
      const img = new Image();
      img.decoding = "async";
      let settled = false;
      const finish = (ok: boolean) => {
        if (settled) return;
        settled = true;
        posterPreloadInFlight = Math.max(0, posterPreloadInFlight - 1);
        if (ok && gen === posterPreloadGen) {
          touchPreloadedPoster(url, img);
        }
        if (gen === posterPreloadGen && posterPreloadQueue.length > 0) {
          schedulePosterPreloadPump(gen);
        }
      };
      img.onload = () => {
        if (typeof img.decode === "function") {
          img.decode().then(() => finish(true), () => finish(true));
        } else {
          finish(true);
        }
      };
      img.onerror = () => finish(false);
      img.src = url;
    }
  }

  function enqueuePosterPreload(jobId: string, prioritize = false): void {
    if (!jobId || typeof Image === "undefined") return;
    if (!tasksView.policy.previews_enabled || tasksView.policy.previews_paused) return;
    const url = jobPosterUrl(jobId);
    if (preloadedPosterImages.has(url) || posterPreloadQueuedUrls.has(url)) return;
    if (posterPreloadQueue.length >= MAX_PRELOADED_POSTER_IMAGES) {
      if (!prioritize) return;
      const dropped = posterPreloadQueue.pop();
      if (dropped) posterPreloadQueuedUrls.delete(dropped);
    }
    posterPreloadQueuedUrls.add(url);
    if (prioritize) {
      posterPreloadQueue.unshift(url);
    } else {
      posterPreloadQueue.push(url);
    }
    pumpPosterPreload(posterPreloadGen);
  }

  function jobPosterUrl(jobId: string): string {
    const rev = ctx.posterRevByJob.get(jobId) ?? ctx.getPosterRev();
    return `${previewProtoBase()}/poster/${encodeURIComponent(jobId)}?v=${rev}`;
  }

  function bumpJobPoster(jobId: string): void {
    if (!jobId) return;
    ctx.posterErrorByJob.delete(jobId);
    const nextRev = Math.max(ctx.getPosterRev(), ctx.posterRevByJob.get(jobId) ?? 0) + 1;
    ctx.posterRevByJob.set(jobId, nextRev);
    ctx.setEncodeRowsCache(null);
    const nextUrl = jobPosterUrl(jobId);
    encodeState.rowsController?.updateRow(jobId, { posterUrl: nextUrl, posterError: null });
    enqueuePosterPreload(jobId, true);
    const q = ctx.activeQueue();
    if (q && activeMode(q) === "explore" && ctx.getExploreViewMode() !== "stats") {
      if (!explorePosterRefreshTimer) {
        explorePosterRefreshTimer = setTimeout(() => {
          explorePosterRefreshTimer = null;
          const aq = ctx.activeQueue();
          if (aq && activeMode(aq) === "explore" && ctx.getExploreViewMode() !== "stats") {
            ctx.renderExploreView(aq, ctx.activeQueueJobs());
          }
        }, 140);
      }
    }
  }

  async function loadLocalImageUrl(mediaPath: string): Promise<string> {
    const bytes = await ctx.invoke<unknown>("read_local_media_preview", { mediaPath });
    return URL.createObjectURL(new Blob([toByteArray(bytes)], { type: imageMimeFromPath(mediaPath) }));
  }

  type Poster = { url: string; sizeBytes: number; cached: boolean };
  const requests = new Map<string, Promise<Poster>>();
  const failures = new Map<string, string>();

  function identity(jobId: string): string {
    const job = ctx.findJobById(jobId);
    return JSON.stringify([jobId, job?.source_path, job?.input_bytes, job?.source_fingerprint]);
  }

  function recordJobPosterError(jobId: string, errMsg: string): void {
    if (!jobId || !errMsg || errMsg.includes("__POSTER_PREEMPTED__")) return;
    failures.set(jobId, identity(jobId));
    ctx.posterErrorByJob.set(jobId, errMsg);
    ctx.setEncodeRowsCache(null);
    encodeState.rowsController?.updateRow(jobId, { posterError: errMsg });
  }

  // Sidebar rerenders, background completion events and remounts must not
  // re-launch FFmpeg for a failed file. A Retry or a changed source may.
  async function getJobPosterForJob(jobId: string, retry = false): Promise<Poster> {
    const key = identity(jobId);
    const error = ctx.posterErrorByJob.get(jobId);
    if (!retry && error && failures.get(jobId) === key) throw new Error(error);
    const pending = requests.get(key);
    if (pending) return pending;
    const request = ctx.invoke<{ rel_path: string; size_bytes: number; cached: boolean }>("get_job_poster_preview", { jobId })
      .then((res) => {
        if (identity(jobId) === key) {
          if (!res.cached || error) bumpJobPoster(jobId);
          failures.delete(jobId);
          ctx.posterErrorByJob.delete(jobId);
        }
        return { url: previewCacheStreamUrl(res.rel_path), sizeBytes: res.size_bytes, cached: res.cached };
      })
      .catch((err) => {
        if (identity(jobId) === key) recordJobPosterError(jobId, String(err));
        throw err;
      })
      .finally(() => requests.delete(key));
    requests.set(key, request);
    return request;
  }

  async function prepareInlinePreviewForJob(jobId: string): Promise<{ url: string; sizeBytes: number; cached: boolean }> {
    const res = await ctx.invoke<{ rel_path: string; size_bytes: number; cached: boolean }>("prepare_inline_video_preview", { jobId });
    return {
      url: previewCacheStreamUrl(res.rel_path),
      sizeBytes: res.size_bytes,
      cached: res.cached,
    };
  }

  function triggerBackgroundPosterWarm(q: QueueTab | null, jobs: JobRecord[], showEncodePreviewCol = ctx.getShowEncodePreviewCol()): void {
    const needsPosters = settingsView.showInlinePreview
      || showEncodePreviewCol
      || ctx.getEncodeViewMode() === "gallery"
      || ctx.getExploreViewMode() === "gallery"
      || (q != null && activeMode(q) === "explore");
    if (!needsPosters || !tasksView.policy.previews_enabled || tasksView.policy.previews_paused) {
      ctx.setLastWarmedPosterTabSig("");
      resetPosterPreloadQueue();
      return;
    }
    if (!q || jobs.length === 0) return;
    const sig = `${q.id}:${jobs.length}`;
    if (sig === ctx.getLastWarmedPosterTabSig()) return;
    ctx.setLastWarmedPosterTabSig(sig);
    resetPosterPreloadQueue();
    let enqueued = 0;
    for (const job of jobs) {
      if (!job.source_path || job.source_path.startsWith("mock://")) continue;
      if (ctx.posterErrorByJob.has(job.id)) continue;
      enqueuePosterPreload(job.id, false);
      enqueued += 1;
      if (enqueued >= MAX_PRELOADED_POSTER_IMAGES) break;
    }
    void ctx.invoke("warm_tab_posters", { queueId: q.id }).catch(() => {});
  }

  async function loadRealStoryboardFrames(job: JobRecord, durSecs: number, stamps: number[], cacheKey: string): Promise<void> {
    ctx.storyboardInflight.add(cacheKey);
    const dur = Math.max(2, durSecs || 12);
    const urls: string[] = [];
    let firstErr: string | null = null;
    try {
      for (let i = 0; i < stamps.length; i++) {
        const frac = stamps[i];
        try {
          const ts = Math.min(dur - 0.2, Math.max(0.1, dur * frac));
          const bytes = await ctx.invoke<unknown>("get_comparison_frame", {
            mediaPath: job.source_path,
            timestampSecs: ts,
            fullResolution: false,
            jobId: job.id,
          });
          urls.push(URL.createObjectURL(new Blob([toByteArray(bytes)], { type: "image/jpeg" })));
        } catch (err) {
          if (!firstErr) firstErr = String(err || "Unable to decode frame");
          if (i === 0) {
            break;
          }
          urls.push("");
        }
      }
      const latestJob = ctx.findJobById(job.id);
      if (latestJob && ctx.getCurrentStoryboardInspectionKey() === cacheKey && ctx.storyboardCacheKey(latestJob) === cacheKey) {
        if (urls.some(Boolean)) {
          ctx.storyboardCache.set(cacheKey, urls);
          if (firstErr) ctx.storyboardErrorByJob.set(cacheKey, firstErr);
          else ctx.storyboardErrorByJob.delete(cacheKey);
        } else if (firstErr) {
          ctx.storyboardErrorByJob.set(cacheKey, firstErr);
        }
      }
      if (
        ctx.getSelectedJobId() === job.id &&
        ctx.getCurrentStoryboardInspectionKey() === cacheKey &&
        latestJob &&
        ctx.storyboardCacheKey(latestJob) === cacheKey
      ) {
        ctx.renderSidebar();
      }
    } finally {
      ctx.storyboardInflight.delete(cacheKey);
    }
  }

  function openSamplePreviewModal(job: JobRecord): void {
    const sample = ctx.getSnapshot()?.sample_preview;
    ctx.openModalEl(`15-Second Sample — ${jobFileName(job)}`, {
      kind: "sample",
      jobId: job.id,
      sourcePath: job.source_path,
      duration: job.probe?.format?.duration_secs || 60,
      initialSample: sample?.job_id === job.id ? sample : null,
    }, [{ label: "Done", cls: "btn btn-primary", onClick: ctx.closeModal }], { wide: true });
  }

  async function openStagedCompareModal(info: StagedOutputInfo): Promise<void> {
    const compPath = info.staged_exists && info.staged_path ? info.staged_path : info.destination_path;
    if (!compPath) {
      showToast("No encoded file path available to compare.", "warn");
      return;
    }
    const jobRec = (ctx.getSnapshot()?.jobs || []).find((x) => x.id === info.job_id);
    const dur = Math.max(2, Number(jobRec?.probe?.format?.duration_secs || 60));
    const initialSeek = Math.min(dur * 0.25, Math.max(0, dur - 2));

    ctx.openModalEl(
      "Compare Original vs Encoded Output",
      {
        kind: "stagedCompare",
        state: {
          sourceName: (info.source_path || "").split(/[/\\]/).pop() || "",
          encodedBytesLabel: fmtBytes(info.staged_bytes || jobRec?.output_bytes || 0),
          duration: dur,
          initialSeek,
          loadPair: (seek, fullRes, includeDelta, gain) =>
            ctx.invoke<FrameComparison>("get_sample_comparison_pair", {
              sourcePath: info.source_path,
              encodedPath: compPath,
              origTs: seek,
              encTs: seek,
              fullResolution: fullRes,
              includeDelta,
              deltaGain: gain,
            }),
        },
      },
      [
        { label: "Resolve Output…", cls: "btn btn-primary", onClick: () => { void ctx.openResolveStagedModal(info.job_id); } },
        { label: "Close", cls: "btn", onClick: ctx.closeModal },
      ],
      { wide: true },
    );
  }

  function openLivePreviewModal(jobId: string, findActiveJobProgress: (id: string) => JobProgressEvent | null = ctx.findActiveJobProgress): void {
    const snap = ctx.getSnapshot();
    const job = ctx.findJobById(jobId, ctx.activeQueue(), ctx.activeQueueJobs()) || snap?.jobs.find((item) => item.id === jobId);
    const progress = findActiveJobProgress(jobId) || (snap?.active_progress?.job_id === jobId ? snap.active_progress : null);
    const title = job?.status === "encoding"
      ? "Live Delta Window"
      : "Live Delta Window (Finished Output)";
    ctx.openModalEl(title, {
      kind: "live",
      jobId,
      duration: job?.probe?.format?.duration_secs ?? 0,
      progress,
      jobStatus: job?.status,
    }, [{ label: "Close", cls: "btn btn-primary", onClick: ctx.closeModal }], { wide: true });
  }

  return {
    jobPosterUrl,
    bumpJobPoster,
    loadLocalImageUrl,
    recordJobPosterError,
    getJobPosterForJob,
    prepareInlinePreviewForJob,
    triggerBackgroundPosterWarm,
    loadRealStoryboardFrames,
    openSamplePreviewModal,
    openStagedCompareModal,
    openLivePreviewModal,
  };
}
