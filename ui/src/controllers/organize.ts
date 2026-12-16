import { organizeSizeBar, readOrganizeSizeScale, ORGANIZE_SIZE_SCALE_KEY } from "../organize/size-scale";
import type {
  JobRecord,
  QueueTab,
  TabDedupeGroup,
  TabDedupePage,
  TabJobsPage,
} from "../app-domain";
import { showToast } from "../chrome/chrome.svelte";
import { emitAppEvent } from "../chrome/events";
import type {
  MoveByTagResult,
  TrashBatchResult,
  TrashPreviewPlan,
} from "../file-commands";
import { formatBytes as fmtBytes, formatDuration as fmtDuration } from "../format-media";
import {
  organizeState,
  type OrganizeLargestEntry,
  type OrganizePagerView,
  type OrganizeSentinelView,
  type OrganizeSideTabId,
  type OrganizeTagExtractProgress,
} from "../organize/organize-state.svelte";
import { settingsView, type TagSuggestionRecord } from "../settings-view.svelte";
import type { AppContext, BgTabBuffer, OrganizeSideTab, TabTagExtractProgress } from "./context";
import {
  activeMode,
  formatExtractEta,
  formatExtractSpeed,
  isImagePath,
  jobFileName,
  jobVideoInfo,
} from "./helpers";

export const ORG_LARGEST_ROW_H = 52;
export const ORG_LARGEST_OVERSCAN = 14;

export const EMBEDDED_ORG_PANELS: Partial<Record<OrganizeSideTab, string>> = {
  library: "view-library",
  catalog_dups: "view-duplicates",
  batch: "view-organize",
  catalog_people: "view-people",
  integrity: "view-repair",
  tasks: "view-tasks",
};

export interface OrganizeController {
  buildOrgLargestRow: (
    j: JobRecord,
    rank: number,
    maxBytes: number,
    totalBytes: number,
    orgSel: Set<string>,
    jobTags: Record<string, string[]>
  ) => OrganizeLargestEntry;
  applyOrgSelectionToggle: (
    q: QueueTab,
    jid: string,
    checked: boolean,
    shiftKey: boolean,
    orderedIds: string[],
    lookupBytes: (id: string) => number
  ) => void;
  renderOrgLargestVirtualWindow: (q: QueueTab, buf: BgTabBuffer, force?: boolean) => void;
  buildTagExtractProgressView: (p: TabTagExtractProgress | null) => OrganizeTagExtractProgress | null;
  renderOrganizeView: (q: QueueTab, jobs: JobRecord[]) => void;
  trashOrgSelected: (q: QueueTab) => Promise<void>;
  triggerTabWatermarkScan: (q: QueueTab | null) => Promise<void>;
  triggerTabTagSuggestions: (q: QueueTab | null) => Promise<void>;
  triggerTabFaceScan: (q: QueueTab | null) => Promise<void>;
  runMoveByTag: (q: QueueTab, dryRun: boolean) => Promise<void>;
  triggerTabDedupeScan: (q: QueueTab | null) => Promise<void>;
}

export function catalogDuplicateBadge(scan: ReturnType<AppContext["getCatalogDupStatus"]>) {
  if (scan.status === "running") return { text: `Running ${Math.round(scan.pct || 0)}%`, cls: "is-running" };
  if (scan.status === "canceled") return { text: "Stopped", cls: "is-idle" };
  if (scan.status === "failed") return { text: "Failed", cls: "is-err" };
  return scan.scanned ? { text: `${scan.count ?? 0} grp`, cls: "is-done" }
    : { text: "Not started", cls: "is-idle" };
}

export function createOrganizeController(ctx: AppContext): OrganizeController {
  type SuggestionReport = {
    suggestions: TagSuggestionRecord[];
    skipped: string[];
    job_by_key: Record<string, string>;
  };
  const tagReports = new Map<string, Omit<SuggestionReport, "suggestions">>();
  let sizeScale = (() => {
    try { return readOrganizeSizeScale(localStorage.getItem(ORGANIZE_SIZE_SCALE_KEY)); }
    catch { return "relative_to_largest" as const; }
  })();
  function buildOrgLargestRow(
    j: JobRecord,
    rank: number,
    maxBytes: number,
    totalBytes: number,
    orgSel: Set<string>,
    jobTags: Record<string, string[]>
  ): OrganizeLargestEntry {
    const isImg = isImagePath(j.source_path);
    const info = jobVideoInfo(j);
    const subParts = isImg
      ? ["Photo / Image"]
      : [info.res && info.res !== "—" ? info.res : "", info.dur && info.dur > 0 ? fmtDuration(info.dur) : "", info.mbps > 0 ? `${info.mbps} Mbps` : ""].filter(Boolean);
    return {
      kind: "item",
      id: j.id,
      rank,
      name: jobFileName(j),
      sourcePath: j.source_path,
      sizeLabel: fmtBytes(j.input_bytes),
      inputBytes: j.input_bytes || 0,
      ...organizeSizeBar(j.input_bytes, maxBytes, totalBytes, sizeScale),
      formatBadge: isImg ? "Image" : (info.codec || "MEDIA"),
      subLine: subParts.join(" · "),
      protected: ctx.isProtectedSource(j.source_path),
      selected: ctx.getSelectedJobId() === j.id,
      checked: orgSel.has(j.id),
      tags: jobTags?.[j.id] || [],
    };
  }

  function applyOrgSelectionToggle(
    q: QueueTab,
    jid: string,
    checked: boolean,
    shiftKey: boolean,
    orderedIds: string[],
    lookupBytes: (id: string) => number
  ) {
    const s = ctx.getOrgSelectedSet(q.id);
    const itemBytesMap = ctx.getOrgItemBytesMap(q.id);
    const bytesFor = (id: string): number => {
      const kb = lookupBytes(id) || (itemBytesMap.get(id) || 0);
      if (kb > 0) itemBytesMap.set(id, kb);
      return kb;
    };
    const setOne = (id: string, next: boolean) => {
      const had = s.has(id);
      if (had === next) return;
      const kb = bytesFor(id);
      const curBulk = ctx.orgBulkBytesByQueue.get(q.id);
      if (next) {
        s.add(id);
        if (curBulk !== undefined && kb > 0) ctx.orgBulkBytesByQueue.set(q.id, curBulk + kb);
      } else {
        s.delete(id);
        if (curBulk !== undefined && kb > 0) ctx.orgBulkBytesByQueue.set(q.id, Math.max(0, curBulk - kb));
      }
    };
    const anchor = ctx.lastOrgCheckedIdByQueue.get(q.id) ?? ctx.getSelectedJobId();
    const aIdx = shiftKey && anchor ? orderedIds.indexOf(anchor) : -1;
    const tIdx = orderedIds.indexOf(jid);
    if (shiftKey && aIdx >= 0 && tIdx >= 0) {
      const targetChecked = anchor && s.has(anchor) ? true : checked;
      for (let i = Math.min(aIdx, tIdx); i <= Math.max(aIdx, tIdx); i++) {
        setOne(orderedIds[i], targetChecked);
      }
    } else {
      setOne(jid, checked);
    }
    ctx.lastOrgCheckedIdByQueue.set(q.id, jid);
    if (s.size === 0) ctx.orgBulkBytesByQueue.delete(q.id);
    renderOrganizeView(q, ctx.activeQueueJobs());
    ctx.renderActionBar();
  }

  function renderOrgLargestVirtualWindow(q: QueueTab, buf: BgTabBuffer, force = false): void {
    if (buf.cancelled || buf.queueId !== q.id || ctx.activeQueue()?.id !== q.id) return;
    const listEl = ctx.$("org-largest-virtual");
    const wsMain = document.querySelector<HTMLElement>(".ws-main");
    const listOffsetTop = listEl && wsMain
      ? Math.max(0, listEl.getBoundingClientRect().top - wsMain.getBoundingClientRect().top + wsMain.scrollTop)
      : 0;
    const relScrollTop = Math.max(0, (wsMain?.scrollTop || 0) - listOffsetTop);
    const viewportH = wsMain?.clientHeight || 720;
    const total = buf.totalCount;
    const start = Math.max(0, Math.floor(relScrollTop / ORG_LARGEST_ROW_H) - ORG_LARGEST_OVERSCAN);
    const end = Math.min(total, Math.ceil((relScrollTop + viewportH) / ORG_LARGEST_ROW_H) + ORG_LARGEST_OVERSCAN);
    const lastRange = ctx.getLastOrgLargestVirtualRange();
    if (!force && lastRange && lastRange.queueId === q.id && lastRange.start === start && lastRange.end === end && lastRange.total === total) {
      return;
    }
    ctx.setLastOrgLargestVirtualRange({ queueId: q.id, start, end, total });

    const orgSel = ctx.getOrgSelectedSet(q.id);
    const ov = ctx.getOrganizeOverview();
    const jobTags = (ov && ctx.getOrganizeOverviewQueueId() === q.id ? ov.job_tags : {}) || {};
    const maxBytes = buf.largestSlots[0]?.input_bytes || 1;
    let hasMissing = false;
    const rows: OrganizeLargestEntry[] = [];
    for (let i = start; i < end; i++) {
      const j = buf.largestSlots[i];
      if (j) {
        rows.push(buildOrgLargestRow(j, i + 1, maxBytes, buf.totalBytes, orgSel, jobTags));
      } else {
        hasMissing = true;
        rows.push({ kind: "placeholder", rank: i + 1 });
      }
    }
    if (organizeState.largest && organizeState.largest.virtual) {
      organizeState.largest.vTopPx = start * ORG_LARGEST_ROW_H;
      organizeState.largest.vBottomPx = Math.max(0, (total - end) * ORG_LARGEST_ROW_H);
      organizeState.largest.rows = rows;
    }

    if (hasMissing) {
      void ctx.ensureLargestWindowLoaded(buf, start, end);
    }
  }

  function buildTagExtractProgressView(p: TabTagExtractProgress | null): OrganizeTagExtractProgress | null {
    if (!p) return null;
    const pct = p.total ? Math.max(2, Math.min(100, p.percent || 0)) : 5;
    const countStr = p.total ? `${p.done.toLocaleString()}/${p.total.toLocaleString()}` : "";
    const spd = p.speed_per_sec ? formatExtractSpeed(p.speed_per_sec) : "";
    const eta = p.eta_secs != null ? formatExtractEta(p.eta_secs) : "";
    return {
      pct,
      metaText: [countStr, spd, eta].filter(Boolean).join(" · "),
      currentFile: p.current_file || "Preparing files…",
      feed: p.feed || [],
    };
  }

  function renderOrganizeView(q: QueueTab, jobs: JobRecord[]) {
    const embeddedHost = ctx.$("org-embedded-tools");
    if (!embeddedHost) return;

    const currentSnapshot = ctx.getSnapshot();
    if (!currentSnapshot) return;
    const existingOv = ctx.getOrganizeOverview();
    if (!existingOv || ctx.getOrganizeOverviewQueueId() !== q.id) {
      void ctx.loadOrganizeOverview(q.id, false);
    }

    const ov = existingOv && ctx.getOrganizeOverviewQueueId() === q.id
      ? existingOv
      : { job_tags: {} as Record<string, string[]>, available_tags: [] as string[], ocr_detections: [], face_groups: [], hash_cache: currentSnapshot.hash_cache_stats };
    const cacheStats = ov.hash_cache;
    const groups = currentSnapshot.tab_dedupe_groups[q.id] ?? [];
    const jobById = new Map<string, JobRecord>(jobs.map((j) => [j.id, j]));
    const tabSummary = currentSnapshot.tab_job_summaries?.[q.id];
    const isPaged = Boolean(currentSnapshot.jobs_paged && q.id === currentSnapshot.active_queue_id);
    const totalTabCount = isPaged && tabSummary ? tabSummary.total_count : jobs.length;
    const totalTabBytes = isPaged && tabSummary
      ? tabSummary.total_bytes
      : jobs.reduce((a, b) => a + (b.input_bytes || 0), 0);
    const totalDedupeGroups = isPaged
      ? (currentSnapshot.dedupe_group_count ?? groups.length)
      : groups.length;

    const qDedupeScanning = ctx.dedupeScanningQueues.has(q.id);
    const qOcrScanning = ctx.ocrScanningQueues.has(q.id);
    const qFaceScanning = ctx.faceScanningQueues.has(q.id);
    const dedupeProg = ctx.tabDedupeProgressByQueue.get(q.id);
    const dedupeStatus = qDedupeScanning
      ? { text: `Running ${Math.round(dedupeProg?.pct || 0)}%`, cls: "is-running" }
      : totalDedupeGroups > 0
        ? { text: `${totalDedupeGroups.toLocaleString()} grp`, cls: "is-done" }
        : ctx.tabDedupeCompletedQueues.has(q.id)
          ? { text: "Clean · 0", cls: "is-done" }
          : { text: "Not started", cls: "is-idle" };

    const ocrCount = (ov.ocr_detections || []).length;
    const ocrProg = ctx.tabTagExtractProgressByQueue.get(q.id);
    const ocrStatus = qOcrScanning
      ? { text: ocrProg?.total ? `Running ${Math.round(ocrProg.percent || 0)}%` : "Running…", cls: "is-running" }
      : ocrCount > 0
        ? { text: `${ocrCount} found`, cls: "is-done" }
        : ctx.tabOcrCompletedQueues.has(q.id)
          ? { text: "Clean · 0", cls: "is-done" }
          : { text: "Not started", cls: "is-idle" };

    const faceCount = (ov.face_groups || []).length;
    const faceStatus = qFaceScanning
      ? { text: "Running…", cls: "is-running" }
      : faceCount > 0
        ? { text: `${faceCount} ppl`, cls: "is-done" }
        : ctx.tabFacesCompletedQueues.has(q.id)
          ? { text: "Clean · 0", cls: "is-done" }
          : { text: "Not started", cls: "is-idle" };

    const tagCount = (ov.available_tags || []).length;
    const catDupBadge = catalogDuplicateBadge(ctx.getCatalogDupStatus());

    const organizeSideTab = ctx.getOrganizeSideTab();
    const latestTasksCount = ctx.getLatestTasksCount();

    organizeState.sideRail = {
      collapsed: ctx.getOrganizeSidebarCollapsed(),
      activeTab: organizeSideTab as OrganizeSideTabId,
      tabItems: [
        { id: "largest", label: "Largest", statusText: `${totalTabCount.toLocaleString()}`, statusCls: "is-idle" },
        { id: "duplicates", label: "Duplicates", statusText: dedupeStatus.text, statusCls: dedupeStatus.cls },
        { id: "watermarks", label: "Watermarks", statusText: ocrStatus.text, statusCls: ocrStatus.cls },
        { id: "faces", label: "People", statusText: faceStatus.text, statusCls: faceStatus.cls },
        { id: "folder", label: "Sort Folder", statusText: tagCount > 0 ? `${tagCount} tags` : "No tags", statusCls: tagCount > 0 ? "is-done" : "is-idle" },
      ],
      toolItems: [
        { id: "library", label: "Library", statusText: null, statusCls: "" },
        { id: "catalog_dups", label: "Catalog Duplicates", statusText: catDupBadge.text, statusCls: catDupBadge.cls },
        { id: "batch", label: "Batch Rename", statusText: null, statusCls: "" },
        ...(ctx.getCatalogFacesEnabled() ? [{ id: "catalog_people" as const, label: "People", statusText: null, statusCls: "" }] : []),
        { id: "integrity", label: "Integrity", statusText: null, statusCls: "" },
        { id: "tasks", label: "Tasks", statusText: latestTasksCount > 0 ? `Running ${latestTasksCount}` : "Idle", statusCls: latestTasksCount > 0 ? "is-running" : "is-idle" },
      ],
      onToggleCollapse: () => {
        const next = !ctx.getOrganizeSidebarCollapsed();
        ctx.setOrganizeSidebarCollapsed(next);
        try { localStorage.setItem("ms_org_sidebar_collapsed", next ? "1" : "0"); } catch {}
        renderOrganizeView(q, jobs);
      },
      onSelectTab: (nextTool) => {
        ctx.saveCurrentSubtabScroll();
        if (nextTool === ctx.getOrganizeSideTab() && EMBEDDED_ORG_PANELS[nextTool as OrganizeSideTab]) {
          ctx.setActiveEmbeddedTool(null);
        }
        ctx.setOrganizeSideTab(nextTool as OrganizeSideTab);
        ctx.setMovePreviewResult(null);
        renderOrganizeView(q, jobs);
        ctx.renderActionBar();
        ctx.renderSidebar();
      },
    };

    const embeddedPanelId = EMBEDDED_ORG_PANELS[organizeSideTab];
    if (embeddedPanelId) {
      organizeState.tabPaneHidden = true;
      organizeState.empty = null;
      organizeState.activeSubtab = null;
      embeddedHost.classList.remove("hidden");
      Object.values(EMBEDDED_ORG_PANELS).forEach((pid) => {
        if (!pid) return;
        const panel = ctx.$(pid);
        if (panel) panel.classList.toggle("hidden", pid !== embeddedPanelId);
      });
      const toolChanged = ctx.getActiveEmbeddedTool() !== organizeSideTab;
      ctx.setActiveEmbeddedTool(organizeSideTab);
      if (toolChanged) {
        emitAppEvent("ms-org-tool-activated", { tool: organizeSideTab });
      }
      ctx.restoreSubtabScrollIfChanged(q);
      return;
    }

    if (ctx.getActiveEmbeddedTool() !== null) {
      ctx.setActiveEmbeddedTool(null);
      emitAppEvent("ms-org-tool-deactivated");
    }

    embeddedHost.classList.add("hidden");
    organizeState.tabPaneHidden = false;
    organizeState.bgMetaText = null;

    if (jobs.length === 0) {
      organizeState.empty = {
        queueName: q.name,
        onAddFolder: () => ctx.$("btn-add-folder")?.click(),
        onAddFiles: () => ctx.$("btn-add-files")?.click(),
      };
      organizeState.activeSubtab = null;
      ctx.restoreSubtabScrollIfChanged(q);
      return;
    }
    organizeState.empty = null;

    const orgSel = ctx.getOrgSelectedSet(q.id);
    const buildOrgPager = (tabKey: string, totalItems: number, pageSize: number, unit: string): { start: number; end: number; pager: OrganizePagerView | null } => {
      const totalPages = Math.max(1, Math.ceil(totalItems / pageSize));
      const curPage = Math.max(0, Math.min(totalPages - 1, ctx.orgPageByTab[tabKey] || 0));
      ctx.orgPageByTab[tabKey] = curPage;
      const start = curPage * pageSize;
      const end = Math.min(totalItems, start + pageSize);
      const pager: OrganizePagerView | null = totalPages > 1 ? {
        tabKey,
        startLabel: (start + 1).toLocaleString(),
        endLabel: end.toLocaleString(),
        totalLabel: totalItems.toLocaleString(),
        unit,
        curPage,
        totalPages,
        onGoPage: (nextPage) => {
          if (ctx.activeQueue()?.id !== q.id) return;
          ctx.orgPageByTab[tabKey] = Math.max(0, Math.floor(nextPage));
          renderOrganizeView(q, jobs);
          const wsMain = document.querySelector<HTMLElement>(".ws-main");
          if (wsMain) wsMain.scrollTop = 0;
        },
      } : null;
      return { start, end, pager };
    };

    const bgBuf = isPaged ? (ctx.bgBuffersByQueue.get(q.id) ?? null) : null;
    const buildSentinel = (
      loaded: number,
      total: number,
      step: number,
      unit: string,
      loading: boolean,
      isDedupe: boolean,
      onLoadMore: () => Promise<void>
    ): OrganizeSentinelView | null => {
      if (loaded >= total) return null;
      const bgMetaText = bgBuf
        ? (isDedupe
            ? (bgBuf.dedupeDone
                ? `All ${bgBuf.dedupeGroups.length.toLocaleString()} cached in memory`
                : `Loading in background: ${bgBuf.dedupeGroups.length.toLocaleString()} / ${bgBuf.totalDedupeGroups.toLocaleString()}`)
            : (bgBuf.jobsDone
                ? `All ${bgBuf.jobs.length.toLocaleString()} cached in memory`
                : `Loading in background: ${bgBuf.jobs.length.toLocaleString()} / ${bgBuf.totalCount.toLocaleString()}`))
        : "from SQLite cache";
      return {
        loadedLabel: loaded.toLocaleString(),
        totalLabel: total.toLocaleString(),
        unit,
        bgMetaText,
        loading,
        nextStep: Math.min(step, total - loaded),
        onLoadMore,
      };
    };

    const onUntag = async (jobId: string, tag: string) => {
      try {
        await ctx.invoke("tab_untag_resource", { jobId, tagName: tag });
        await ctx.loadOrganizeOverview(q.id, true);
      } catch (err) {
        showToast(String(err), "warn");
      }
    };
    const onAddTag = (jobId: string) => {
      ctx.openPromptModal("Add Tag", "Tag name (e.g. creator, vacation, favorite):", "", async (tag: string) => {
        const val = tag.trim();
        if (!val) return;
        try {
          await ctx.invoke("tab_tag_resources", { jobIds: [jobId], tagNames: [val] });
          await ctx.loadOrganizeOverview(q.id, true);
        } catch (err) {
          showToast(String(err), "warn");
        }
      });
    };

    if (organizeSideTab === "largest") {
      organizeState.activeSubtab = "largest";
      const selectedTrashBytes = ctx.computeOrgSelectedBytes(q.id, orgSel, jobById);
      const useVirtual = Boolean(isPaged && bgBuf && bgBuf.totalCount > 0);
      let pager: OrganizePagerView | null = null;
      let rows: OrganizeLargestEntry[] = [];

      if (useVirtual && bgBuf) {
        if (bgBuf.jobsDone && bgBuf.largestLoadedCount < bgBuf.totalCount) {
          const sorted = ctx.getLoadedJobsFromBuffer(bgBuf).sort((a, b) => (b.input_bytes || 0) - (a.input_bytes || 0));
          bgBuf.largestSorted = sorted;
          bgBuf.largestSlots = sorted;
          bgBuf.largestLoadedCount = sorted.length;
        }
      } else {
        ctx.setLastOrgLargestVirtualRange(null);
        const sorted = [...jobs].sort((a, b) => (b.input_bytes || 0) - (a.input_bytes || 0));
        const maxBytes = sorted[0]?.input_bytes || 1;
        const page = sorted.length > 200 ? buildOrgPager("largest", sorted.length, 100, "files") : { start: 0, end: sorted.length, pager: null };
        pager = page.pager;
        rows = sorted.slice(page.start, page.end).map((j, idx) =>
          buildOrgLargestRow(j, page.start + idx + 1, maxBytes, totalTabBytes, orgSel, ov.job_tags || {})
        );
      }

      const lookupBytes = (id: string) =>
        jobById.get(id)?.input_bytes ?? bgBuf?.jobsById.get(id)?.input_bytes ?? 0;

      organizeState.largest = {
        sizeScale,
        onScale: (next) => {
          if (next === sizeScale || ctx.activeQueue()?.id !== q.id || ctx.getOrganizeSideTab() !== "largest") return;
          sizeScale = next;
          try { localStorage.setItem(ORGANIZE_SIZE_SCALE_KEY, next); } catch {}
          renderOrganizeView(q, ctx.activeQueueJobs());
        },
        selectedCount: orgSel.size,
        selectedBytesLabel: fmtBytes(selectedTrashBytes),
        pager,
        virtual: useVirtual,
        vTopPx: 0,
        vBottomPx: 0,
        rows,
        sentinel: null,
        onForwardSelected: () => {
          const selIds = Array.from(ctx.getOrgSelectedSet(q.id));
          const bufById = ctx.bgBuffersByQueue.get(q.id)?.jobsById;
          const selectedVideoIds = selIds.filter((id) => {
            const j = jobById.get(id) ?? bufById?.get(id);
            return !j || !isImagePath(j.source_path);
          });
          if (selectedVideoIds.length === 0) {
            showToast("Select at least one video to forward to Transcode.", "info");
            return;
          }
          ctx.openForwardModal(selectedVideoIds, "encode", "selected videos from Organize", false);
        },
        onTrashSelected: () => { void trashOrgSelected(q); },
        onToggleCheck: (jid, checked, shiftKey, orderedIds) => {
          applyOrgSelectionToggle(q, jid, checked, shiftKey, orderedIds, lookupBytes);
        },
        onSelectCard: (jid, shiftKey, orderedIds) => {
          if (shiftKey) {
            window.getSelection()?.removeAllRanges();
            const s = ctx.getOrgSelectedSet(q.id);
            applyOrgSelectionToggle(q, jid, !s.has(jid), true, orderedIds, lookupBytes);
          }
          ctx.setSelectedJobId(jid);
          if (useVirtual && bgBuf) {
            renderOrgLargestVirtualWindow(q, bgBuf, true);
          } else {
            renderOrganizeView(q, jobs);
          }
          ctx.renderSidebar();
          void ctx.ensureFullJobDetailLoaded(jid);
        },
        onUntag,
        onAddTag,
      };
      if (useVirtual && bgBuf) {
        renderOrgLargestVirtualWindow(q, bgBuf, true);
      }
    } else if (organizeSideTab === "duplicates") {
      organizeState.activeSubtab = "duplicates";
      let activeGroups = groups;
      let totalGroupsCount = groups.length;
      let recommendedCount = groups
        .filter((g) => String(g.match_type || "").startsWith("Exact"))
        .flatMap((g) => g.items)
        .filter((i) => i.role === "trash" && !i.trashed).length;
      let sentinel: OrganizeSentinelView | null = null;

      if (isPaged) {
        const key = `org_dedupe:${q.id}`;
        if (bgBuf && bgBuf.dedupeGroups.length > 0) {
          const limit = ctx.getDisplayLimit(key, 50);
          activeGroups = bgBuf.dedupeGroups.slice(0, limit);
          totalGroupsCount = bgBuf.totalDedupeGroups;
          recommendedCount = bgBuf.dedupeRecommendedCount;
          sentinel = buildSentinel(activeGroups.length, totalGroupsCount, 50, "duplicate groups", false, true, async () => {
            if (activeGroups.length < bgBuf.dedupeGroups.length) {
              ctx.bumpDisplayLimit(key, 50, 50, bgBuf.totalDedupeGroups);
              const aq = ctx.activeQueue();
              if (aq && aq.id === q.id && activeMode(aq) === "organize" && ctx.getOrganizeSideTab() === "duplicates") {
                renderOrganizeView(aq, ctx.activeQueueJobs());
              }
              return;
            }
            if (bgBuf.dedupeDone) return;
            try {
              const pageRes = await ctx.invoke<TabDedupePage>("get_tab_dedupe_page", {
                queueId: q.id,
                offset: bgBuf.dedupeGroups.length,
                limit: 50,
              });
              for (const g of pageRes.groups) {
                if (!bgBuf.dedupeById.has(g.id)) {
                  bgBuf.dedupeGroups.push(g);
                  bgBuf.dedupeById.add(g.id);
                }
              }
              bgBuf.totalDedupeGroups = pageRes.total_groups;
              bgBuf.dedupeRecommendedCount = pageRes.recommended_count;
              bgBuf.dedupeRecommendedBytes = pageRes.recommended_bytes;
              if (pageRes.groups.length === 0 || bgBuf.dedupeGroups.length >= pageRes.total_groups) {
                bgBuf.dedupeDone = true;
              }
              ctx.bumpDisplayLimit(key, 50, 50, bgBuf.totalDedupeGroups);
              ctx.updateBgLoadingIndicator();
            } catch (err) {
              showToast(String(err), "warn");
            } finally {
              const aq = ctx.activeQueue();
              if (aq && aq.id === q.id && activeMode(aq) === "organize" && ctx.getOrganizeSideTab() === "duplicates") {
                renderOrganizeView(aq, ctx.activeQueueJobs());
              }
            }
          });
        } else {
          let dCache = ctx.getPagedDedupeCache();
          if (!dCache || dCache.queueId !== q.id) {
            dCache = {
              queueId: q.id,
              groups: [...groups],
              totalGroups: currentSnapshot.dedupe_group_count ?? groups.length,
              recommendedCount: currentSnapshot.dedupe_recommended_count ?? recommendedCount,
              recommendedBytes: currentSnapshot.dedupe_recommended_bytes ?? 0,
              loading: false,
              exhausted: groups.length >= (currentSnapshot.dedupe_group_count ?? groups.length),
            };
            ctx.setPagedDedupeCache(dCache);
          }
          const cacheRef = dCache;
          activeGroups = cacheRef.groups;
          totalGroupsCount = cacheRef.totalGroups;
          recommendedCount = cacheRef.recommendedCount;
          sentinel = buildSentinel(cacheRef.groups.length, cacheRef.totalGroups, 50, "duplicate groups", cacheRef.loading, true, async () => {
            if (cacheRef.loading || cacheRef.exhausted) return;
            cacheRef.loading = true;
            renderOrganizeView(q, ctx.activeQueueJobs());
            try {
              const pageRes = await ctx.invoke<TabDedupePage>("get_tab_dedupe_page", {
                queueId: q.id,
                offset: cacheRef.groups.length,
                limit: 50,
              });
              const seen = new Set(cacheRef.groups.map((g) => g.id));
              for (const g of pageRes.groups) {
                if (!seen.has(g.id)) {
                  cacheRef.groups.push(g);
                  seen.add(g.id);
                }
              }
              cacheRef.totalGroups = pageRes.total_groups;
              cacheRef.recommendedCount = pageRes.recommended_count;
              cacheRef.recommendedBytes = pageRes.recommended_bytes;
              if (pageRes.groups.length === 0 || cacheRef.groups.length >= pageRes.total_groups) {
                cacheRef.exhausted = true;
              }
            } catch (err) {
              showToast(String(err), "warn");
            } finally {
              cacheRef.loading = false;
              const aq = ctx.activeQueue();
              if (aq && aq.id === q.id && activeMode(aq) === "organize" && ctx.getOrganizeSideTab() === "duplicates") {
                renderOrganizeView(aq, ctx.activeQueueJobs());
              }
            }
          });
        }
      }

      const dupPage = !isPaged && activeGroups.length > 100
        ? buildOrgPager("duplicates", activeGroups.length, 50, "groups")
        : { start: 0, end: activeGroups.length, pager: null };
      const visibleGroups = activeGroups.slice(dupPage.start, dupPage.end);
      const itemBytesByJobId = new Map<string, number>();
      for (const g of visibleGroups) {
        for (const it of g.items) itemBytesByJobId.set(it.job_id, it.input_bytes || 0);
      }

      organizeState.dedupeProgress = qDedupeScanning ? {
        title: `${dedupeProg?.phase || "Scanning files…"}${dedupeProg?.total ? ` (${dedupeProg.done || 0}/${dedupeProg.total})` : ""}`,
        pct: Math.round(dedupeProg?.pct || 0),
        currentFile: dedupeProg?.current_file || "Preparing…",
      } : null;

      const selectedBytes = ctx.computeOrgSelectedBytes(q.id, orgSel, jobById);
      organizeState.duplicates = {
        cacheEntryCount: cacheStats.entry_count || 0,
        cacheSummaryLabel: `${(cacheStats.entry_count || 0).toLocaleString()} files cached · ${fmtBytes(cacheStats.total_hashed_bytes || 0)} indexed · ${fmtBytes(cacheStats.cache_bytes_estimate || 0)} cache DB`,
        totalGroupsCount,
        totalTabCount,
        recommendedCount,
        selectedCount: orgSel.size,
        selectedBytesLabel: fmtBytes(selectedBytes),
        scanning: qDedupeScanning,
        scanPct: Math.round(dedupeProg?.pct || 0),
        pager: dupPage.pager,
        groups: visibleGroups.map((g) => {
          const isExact = String(g.match_type || "").startsWith("Exact");
          return {
            id: g.id,
            matchType: g.match_type,
            isExact,
            countLabel: isExact ? `${g.items.length} copies` : `${g.items.length} clips · Visual Review (check audio & ending)`,
            items: g.items.map((it) => {
              const j = jobById.get(it.job_id);
              const prot = j ? ctx.isProtectedSource(j.source_path) : false;
              return {
                jobId: it.job_id,
                name: it.name,
                relPath: it.rel_path,
                sizeLabel: fmtBytes(it.input_bytes),
                inputBytes: it.input_bytes || 0,
                resolution: it.resolution,
                bitrateMbps: it.bitrate_mbps,
                trashed: Boolean(it.trashed),
                protected: prot,
                checked: orgSel.has(it.job_id),
                roleLabel: it.trashed ? "In OS Trash" : it.role === "keep" ? "Master Copy" : isExact ? "Exact Duplicate" : "Visual Review",
                roleCls: it.trashed ? "" : it.role === "keep" ? "badge-ok" : isExact ? "badge-warn" : "",
              };
            }),
          };
        }),
        sentinel,
        onClearCache: async () => {
          try {
            const removed = await ctx.invoke<number>("clear_hash_cache");
            showToast(`Deleted ${removed} cached SQLite file hash entr${removed === 1 ? "y" : "ies"}.`, "info");
            await ctx.loadOrganizeOverview(q.id, true);
          } catch (err) {
            showToast(String(err), "warn");
          }
        },
        onScan: () => { void triggerTabDedupeScan(q); },
        onSelectRecommended: async () => {
          const s = ctx.getOrgSelectedSet(q.id);
          if (isPaged) {
            try {
              const [ids, totalBytes] = await ctx.invoke<[string[], number]>("get_tab_dedupe_recommended_ids", { queueId: q.id });
              s.clear();
              ids.forEach((id) => s.add(id));
              ctx.orgBulkBytesByQueue.set(q.id, totalBytes);
            } catch (err) {
              showToast(String(err), "warn");
              return;
            }
          } else {
            groups
              .filter((g) => String(g.match_type || "").startsWith("Exact"))
              .flatMap((g) => g.items)
              .filter((i) => i.role === "trash" && !i.trashed)
              .forEach((i) => {
                const j = jobById.get(i.job_id);
                if (j && !ctx.isProtectedSource(j.source_path)) s.add(i.job_id);
              });
          }
          renderOrganizeView(q, jobs);
          ctx.renderActionBar();
        },
        onTrashSelected: () => { void trashOrgSelected(q); },
        onToggleCheck: (jid, checked, shiftKey, orderedIds) => {
          applyOrgSelectionToggle(q, jid, checked, shiftKey, orderedIds, (id) =>
            jobById.get(id)?.input_bytes ?? itemBytesByJobId.get(id) ?? 0
          );
        },
      };
    } else if (organizeSideTab === "watermarks") {
      organizeState.activeSubtab = "watermarks";
      const hits = ov.ocr_detections || [];
      let wmSourceJobs = jobs;
      let sentinel: OrganizeSentinelView | null = null;
      if (isPaged) {
        const key = `org_watermarks:${q.id}`;
        if (bgBuf && bgBuf.jobs.length > 0) {
          const limit = ctx.getDisplayLimit(key, 100);
          wmSourceJobs = bgBuf.jobs.slice(0, limit);
          for (const it of wmSourceJobs) jobById.set(it.id, it);
          sentinel = buildSentinel(wmSourceJobs.length, bgBuf.totalCount, 100, "files", false, false, async () => {
            if (wmSourceJobs.length < bgBuf.jobs.length) {
              ctx.bumpDisplayLimit(key, 100, 100, bgBuf.totalCount);
              const aq = ctx.activeQueue();
              if (aq && aq.id === q.id && activeMode(aq) === "organize" && ctx.getOrganizeSideTab() === "watermarks") {
                renderOrganizeView(aq, ctx.activeQueueJobs());
              }
              return;
            }
            if (bgBuf.jobsDone) return;
            try {
              const pageRes = await ctx.invoke<TabJobsPage>("get_tab_jobs_page", {
                queueId: q.id,
                sortBy: "position",
                sortDesc: false,
                search: null,
                offset: bgBuf.jobs.length,
                limit: 100,
              });
              for (const it of pageRes.items) {
                if (!bgBuf.jobsById.has(it.id)) {
                  bgBuf.jobs.push(it);
                  bgBuf.jobsById.set(it.id, it);
                  bgBuf.largestSorted = null;
                }
              }
              bgBuf.totalCount = pageRes.total_count;
              if (pageRes.items.length === 0 || bgBuf.jobs.length >= pageRes.total_count) {
                bgBuf.jobsDone = true;
              }
              ctx.bumpDisplayLimit(key, 100, 100, bgBuf.totalCount);
              ctx.updateBgLoadingIndicator();
            } catch (err) {
              showToast(String(err), "warn");
            } finally {
              const aq = ctx.activeQueue();
              if (aq && aq.id === q.id && activeMode(aq) === "organize" && ctx.getOrganizeSideTab() === "watermarks") {
                renderOrganizeView(aq, ctx.activeQueueJobs());
              }
            }
          });
        } else {
          let wmCache = ctx.pagedJobsByKey.get(key);
          if (!wmCache) {
            wmCache = {
              queueId: q.id,
              sortBy: "position",
              sortDesc: false,
              search: "",
              items: [...jobs],
              totalCount: totalTabCount,
              totalBytes: totalTabBytes,
              loading: false,
              exhausted: jobs.length >= totalTabCount,
            };
            ctx.pagedJobsByKey.set(key, wmCache);
          }
          const cacheRef = wmCache;
          for (const it of cacheRef.items) jobById.set(it.id, it);
          wmSourceJobs = cacheRef.items;
          sentinel = buildSentinel(cacheRef.items.length, cacheRef.totalCount, 100, "files", cacheRef.loading, false, async () => {
            if (cacheRef.loading || cacheRef.exhausted) return;
            cacheRef.loading = true;
            renderOrganizeView(q, ctx.activeQueueJobs());
            try {
              const pageRes = await ctx.invoke<TabJobsPage>("get_tab_jobs_page", {
                queueId: q.id,
                sortBy: "position",
                sortDesc: false,
                search: null,
                offset: cacheRef.items.length,
                limit: 100,
              });
              const seen = new Set(cacheRef.items.map((j) => j.id));
              for (const it of pageRes.items) {
                if (!seen.has(it.id)) {
                  cacheRef.items.push(it);
                  seen.add(it.id);
                }
              }
              cacheRef.totalCount = pageRes.total_count;
              if (pageRes.items.length === 0 || cacheRef.items.length >= pageRes.total_count) {
                cacheRef.exhausted = true;
              }
            } catch (err) {
              showToast(String(err), "warn");
            } finally {
              cacheRef.loading = false;
              const aq = ctx.activeQueue();
              if (aq && aq.id === q.id && activeMode(aq) === "organize" && ctx.getOrganizeSideTab() === "watermarks") {
                renderOrganizeView(aq, ctx.activeQueueJobs());
              }
            }
          });
        }
      }
      const jobByPath = new Map<string, JobRecord>();
      for (const j of bgBuf?.jobsById.values() ?? wmSourceJobs) jobByPath.set(j.source_path, j);
      const report = tagReports.get(q.id);
      const run = ctx.tagSuggestingQueues.get(q.id);
      const ocrEng = settingsView.ocrEngine;
      const visionEng = settingsView.visionEngine;
      const tagSuggestions = ctx.tabTagSuggestionsByQueue.get(q.id) || [];
      const wmPage = !isPaged && wmSourceJobs.length > 200
        ? buildOrgPager("watermarks", wmSourceJobs.length, 100, "files")
        : { start: 0, end: wmSourceJobs.length, pager: null };
      const visibleWmJobs = wmSourceJobs.slice(wmPage.start, wmPage.end);

      organizeState.tagExtractProgress = qOcrScanning ? buildTagExtractProgressView(ctx.tabTagExtractProgressByQueue.get(q.id) || null) : null;
      organizeState.watermarks = {
        ocrEngineLabel: ocrEng?.active_engine_label || null,
        ocrAiActive: Boolean(ocrEng && (ocrEng.active_engine === "rust_ai" || ocrEng.active_engine === "python_rapidocr")),
        visionEngineLabel: visionEng?.active_engine_label || null,
        visionAiActive: Boolean(visionEng && visionEng.active_engine === "rust_ai"),
        showOcrDownload: Boolean(ocrEng && !ocrEng.rust_models_ready),
        ocrDownloading: settingsView.ocrDownloading,
        totalTabCount,
        scanning: qOcrScanning,
        tagSuggesting: Boolean(run),
        tagProgress: run?.label ?? "",
        tagStopping: Boolean(run?.stopping),
        tagSkipped: report?.skipped ?? [],
        tagSuggestions: tagSuggestions.map((s) => {
          const jobId = report?.job_by_key[s.file_key] ?? jobByPath.get(s.path)?.id;
          return {
            assetId: s.asset_id,
            jobId: jobId ?? null,
            tagName: s.tag_name,
            scorePct: Math.round((s.score || 0) * 100),
            filename: s.filename,
            reason: s.reason,
          };
        }),
        hits: hits.map((h) => {
          const matchedJob = jobByPath.get(h.path);
          return {
            jobId: matchedJob?.id ?? null,
            displayText: h.normalized_text || h.raw_text,
            confidencePct: Math.round((h.confidence || 0) * 100),
            classification: h.classification || "watermark",
            path: h.path,
            timestampLabel: fmtDuration(h.timestamp_secs || 0),
            suggestedTag: h.suggested_creator_tag || h.normalized_text || h.raw_text || "",
          };
        }),
        pager: wmPage.pager,
        files: visibleWmJobs.map((j) => ({
          id: j.id,
          name: jobFileName(j),
          inputBytes: j.input_bytes || 0,
          selected: ctx.getSelectedJobId() === j.id,
          checked: orgSel.has(j.id),
          tags: ov.job_tags?.[j.id] || [],
        })),
        sentinel,
        onOcrDownload: () => {
          emitAppEvent("ms-settings-ocr-download");
        },
        onSuggestTags: () => { void triggerTabTagSuggestions(q); },
        onStopSuggestions: async () => {
          if (!run || run.stopping || ctx.tagSuggestingQueues.get(q.id) !== run) return;
          run.stopping = true;
          ctx.renderAll();
          try {
            if (!await ctx.invoke<boolean>("cancel_tab_tag_suggestions", { queueId: q.id })) {
              run.stopping = false;
              ctx.renderAll();
            }
          } catch (error) {
            run.stopping = false;
            showToast(String(error), "warn");
            ctx.renderAll();
          }
        },
        onOcrScan: () => { void triggerTabWatermarkScan(q); },
        onAcceptSuggestion: async (jobId, assetId, tag) => {
          try {
            const added = await ctx.invoke<number>("tab_tag_resources", { jobIds: [jobId], tagNames: [tag] });
            if (!added) throw new Error("No tag was added. Check that the file is available and try again.");
            const cur = ctx.tabTagSuggestionsByQueue.get(q.id) || [];
            ctx.tabTagSuggestionsByQueue.set(q.id, cur.filter((x) => !(x.asset_id === assetId && x.tag_name === tag)));
            await ctx.loadOrganizeOverview(q.id, true);
          } catch (err) {
            showToast(String(err), "warn");
          }
        },
        onDismissSuggestion: async (assetId, tag) => {
          try {
            await ctx.invoke("tags_dismiss_suggestion", { assetId, tagName: tag });
            const cur = ctx.tabTagSuggestionsByQueue.get(q.id) || [];
            ctx.tabTagSuggestionsByQueue.set(q.id, cur.filter((x) => !(x.asset_id === assetId && x.tag_name === tag)));
            renderOrganizeView(q, jobs);
          } catch (err) {
            showToast(String(err), "warn");
          }
        },
        onApplyWatermarkTag: async (jobId, tag) => {
          try {
            await ctx.invoke("tab_tag_resources", { jobIds: [jobId], tagNames: [tag] });
            await ctx.loadOrganizeOverview(q.id, true);
          } catch (err) {
            showToast(String(err), "warn");
          }
        },
        onBatchTag: async (val) => {
          if (!val) {
            showToast("Enter a tag name first.", "warn");
            return;
          }
          const s = ctx.getOrgSelectedSet(q.id);
          const targets = s.size > 0 ? Array.from(s) : jobs.map((j) => j.id);
          try {
            const count = await ctx.invoke<number>("tab_tag_resources", { jobIds: targets, tagNames: [val] });
            showToast(`Tagged ${count} item(s) with "${val}".`, "success");
            await ctx.loadOrganizeOverview(q.id, true);
          } catch (err) {
            showToast(String(err), "warn");
          }
        },
        onToggleCheck: (jid, checked, shiftKey, orderedIds) => {
          applyOrgSelectionToggle(q, jid, checked, shiftKey, orderedIds, (id) => jobById.get(id)?.input_bytes ?? 0);
        },
        onSelectCard: (jid) => {
          ctx.setSelectedJobId(jid);
          renderOrganizeView(q, jobs);
          ctx.renderSidebar();
          void ctx.ensureFullJobDetailLoaded(jid);
        },
        onUntag,
        onAddTag,
      };
    } else if (organizeSideTab === "faces") {
      organizeState.activeSubtab = "faces";
      const clusters = ov.face_groups || [];
      organizeState.faces = {
        facesEnabled: settingsView.facesEnabled,
        scanning: qFaceScanning,
        hasJobs: jobs.length > 0,
        clusters: clusters.map((grp) => ({
          groupId: grp.group_id,
          label: grp.label || "",
          cropPath: grp.sample_crop_path || "",
          observationCount: grp.observation_count,
          matchedCount: grp.matched_job_ids.length,
          sampleJobs: grp.matched_job_ids
            .slice(0, 5)
            .map((jid) => jobById.get(jid))
            .filter((mj): mj is JobRecord => Boolean(mj))
            .map((mj) => ({ id: mj.id, name: jobFileName(mj) })),
        })),
        loadCropUrl: (cp) => ctx.loadLocalImageUrl(cp),
        onScan: () => { void triggerTabFaceScan(q); },
        onLabelFace: async (gid, label) => {
          if (!label) {
            showToast("Enter a person name first.", "warn");
            return;
          }
          try {
            const tagged = await ctx.invoke<number>("tab_label_face_and_tag", { queueId: q.id, groupId: gid, label });
            showToast(`Named "${label}" and tagged ${tagged} matching file(s).`, "success");
            await ctx.loadOrganizeOverview(q.id, true);
          } catch (err) {
            showToast(String(err), "warn");
          }
        },
        onPreviewJob: (jid) => {
          ctx.setSelectedJobId(jid);
          ctx.renderSidebar();
          void ctx.ensureFullJobDetailLoaded(jid);
        },
      };
    } else if (organizeSideTab === "folder") {
      organizeState.activeSubtab = "folder";
      const availTags = ov.available_tags || [];
      if (!ctx.getMoveFolderTargetDir() && q.destination_root) {
        ctx.setMoveFolderTargetDir(q.destination_root);
      }
      const curPreview = ctx.getMovePreviewResult();
      const prevRes = curPreview && curPreview._queueId === q.id ? curPreview : null;
      const validMoveCount = prevRes?.items?.filter((x) => x.valid).length || 0;
      organizeState.folder = {
        availTags,
        selectedTag: ctx.getMoveSelectedTag() || "",
        targetDir: ctx.getMoveFolderTargetDir() || "",
        preserveSubfolders: ctx.getMovePreserveSubfolders(),
        collisionPolicy: ctx.getMoveCollisionPolicy(),
        copyOnly: ctx.getMoveCopyOnly(),
        running: ctx.getMoveByTagRunning(),
        preview: prevRes ? {
          tag: prevRes.tag,
          planId: prevRes.plan_id ?? null,
          validCount: validMoveCount,
          items: prevRes.items.map((it) => ({
            filename: it.filename,
            crossVolume: Boolean(it.cross_volume),
            newPath: it.new_path,
            sizeLabel: fmtBytes(it.size_bytes),
            copiedOriginalRetained: Boolean(it.copied_original_retained),
            valid: Boolean(it.valid),
            error: it.error || null,
          })),
        } : null,
        onPickTag: (tag) => {
          ctx.setMoveSelectedTag(tag);
          ctx.setMovePreviewResult(null);
          renderOrganizeView(q, jobs);
        },
        onTagInput: (val) => {
          ctx.setMoveSelectedTag(val);
          ctx.setMovePreviewResult(null);
          if (organizeState.folder) {
            organizeState.folder.selectedTag = val;
            organizeState.folder.preview = null;
          }
        },
        onDestInput: (val) => {
          ctx.setMoveFolderTargetDir(val);
          ctx.setMovePreviewResult(null);
          if (organizeState.folder) {
            organizeState.folder.targetDir = val;
            organizeState.folder.preview = null;
          }
        },
        onBrowse: async () => {
          const dir = await ctx.dialog.open({ directory: true, defaultPath: ctx.getMoveFolderTargetDir() || q.destination_root || undefined });
          if (dir) {
            ctx.setMoveFolderTargetDir(Array.isArray(dir) ? dir[0] : dir);
            ctx.setMovePreviewResult(null);
            renderOrganizeView(q, jobs);
          }
        },
        onToggleSubfolders: (checked) => {
          ctx.setMovePreserveSubfolders(checked);
          ctx.setMovePreviewResult(null);
          renderOrganizeView(q, jobs);
        },
        onCollisionChange: (policy) => {
          ctx.setMoveCollisionPolicy(policy);
          ctx.setMovePreviewResult(null);
          renderOrganizeView(q, jobs);
        },
        onToggleCopy: (checked) => {
          ctx.setMoveCopyOnly(checked);
          ctx.setMovePreviewResult(null);
          renderOrganizeView(q, jobs);
        },
        onPreview: () => { void runMoveByTag(q, true); },
        onExecute: () => { void runMoveByTag(q, false); },
      };
    }

    ctx.restoreSubtabScrollIfChanged(q);
  }

  async function trashOrgSelected(q: QueueTab) {
    const selSet = ctx.getOrgSelectedSet(q.id);
    const ids = Array.from(selSet);
    if (ids.length === 0) return;
    try {
      const reason = ctx.getOrganizeSideTab() === "duplicates" ? "queue_duplicate_group" : "queue_specific_items";
      const plan = await ctx.invoke<TrashPreviewPlan>("preview_tab_trash", {
        queueId: q.id,
        itemIds: ids,
        removalReason: reason,
      });
      ctx.openTrashReviewModal(plan, async () => {
        try {
          const res = await ctx.invoke<TrashBatchResult>("execute_tab_trash_plan", { planId: plan.plan_id });
          for (const o of res.outcomes || []) {
            if (o.moved) {
              selSet.delete(o.item_id);
              ctx.orgItemBytesByQueue.get(q.id)?.delete(o.item_id);
            }
          }
          ctx.orgBulkBytesByQueue.delete(q.id);
          const firstErr = (res.outcomes || []).find((o) => !o.moved && o.error)?.error;
          if (res.moved_count > 0) {
            showToast(
              `Moved ${res.moved_count} file${res.moved_count === 1 ? "" : "s"} to recoverable OS Trash${res.failed_count > 0 ? ` (${res.failed_count} kept: ${firstErr || "blocked"})` : ""}.`,
              res.failed_count > 0 ? "warn" : "success"
            );
          } else {
            showToast(firstErr || "No files were moved to Trash.", "warn");
          }
          await ctx.refreshSnapshot();
        } catch (err) {
          showToast(String(err), "warn");
        }
      });
    } catch (err) {
      showToast(String(err), "warn");
    }
  }

  async function triggerTabWatermarkScan(q: QueueTab | null) {
    if (!q || ctx.ocrScanningQueues.has(q.id)) return;
    ctx.ocrScanningQueues.add(q.id);
    ctx.renderAll();
    try {
      const count = await ctx.invoke<number>("tab_extract_watermarks", { queueId: q.id });
      ctx.tabOcrCompletedQueues.add(q.id);
      showToast(`Extracted ${count} watermark / text hit${count === 1 ? "" : "s"}.`, count > 0 ? "success" : "info");
      await ctx.loadOrganizeOverview(q.id, true);
    } catch (err) {
      showToast(String(err), "warn");
    } finally {
      ctx.ocrScanningQueues.delete(q.id);
      ctx.renderAll();
    }
  }

  async function triggerTabTagSuggestions(q: QueueTab | null) {
    if (!q || ctx.tagSuggestingQueues.has(q.id)) return;
    const run = { label: "Preparing files", stopping: false, percent: null };
    ctx.tagSuggestingQueues.set(q.id, run);
    ctx.renderAll();
    try {
      const { suggestions, skipped, job_by_key } = await ctx.invoke<SuggestionReport>("tab_suggest_tags", {
        queueId: q.id,
        autoIndexVisual: true,
      });
      tagReports.set(q.id, { skipped, job_by_key });
      ctx.tabTagSuggestionsByQueue.set(q.id, suggestions);
      if (!skipped.length && !suggestions.length) {
        showToast("No new suggestions. Tag more examples and try again.", "info");
      }
      await ctx.loadOrganizeOverview(q.id, true);
    } catch (err) {
      if (!run.stopping || !String(err).includes("Tag suggestions stopped.")) showToast(String(err), "warn");
    } finally {
      ctx.tagSuggestingQueues.delete(q.id);
      ctx.renderAll();
    }
  }

  async function triggerTabFaceScan(q: QueueTab | null) {
    if (!q || ctx.faceScanningQueues.has(q.id)) return;
    ctx.faceScanningQueues.add(q.id);
    ctx.renderAll();
    try {
      const count = await ctx.invoke<number>("tab_run_face_grouping", { queueId: q.id });
      ctx.tabFacesCompletedQueues.add(q.id);
      showToast(`Detected ${count} face observation${count === 1 ? "" : "s"}.`, count > 0 ? "success" : "info");
      await ctx.loadOrganizeOverview(q.id, true);
    } catch (err) {
      showToast(String(err), "warn");
    } finally {
      ctx.faceScanningQueues.delete(q.id);
      ctx.renderAll();
    }
  }

  async function runMoveByTag(q: QueueTab, dryRun: boolean) {
    if (ctx.getMoveByTagRunning()) return;
    const tagName = ctx.getMoveSelectedTag().trim();
    const destDir = ctx.getMoveFolderTargetDir().trim();
    if (!tagName || !destDir) {
      showToast("Pick both a tag and a destination folder.", "warn");
      return;
    }
    const planId = dryRun ? null : ctx.getMovePreviewResult()?.plan_id || null;
    if (!dryRun && !planId) {
      showToast("Click Preview Matching Files first to review the exact destinations.", "warn");
      return;
    }
    ctx.setMoveByTagRunning(true);
    renderOrganizeView(q, ctx.activeQueueJobs());
    try {
      const copyOnly = ctx.getMoveCopyOnly();
      const res = await ctx.invoke<MoveByTagResult>("tab_move_by_tag", {
        queueId: q.id,
        tagName,
        destDir,
        copyOnly,
        dryRun,
        preserveSubfolders: ctx.getMovePreserveSubfolders(),
        collisionPolicy: ctx.getMoveCollisionPolicy(),
        planId,
      });
      ctx.setMovePreviewResult({ ...res, _queueId: q.id });
      if (!dryRun) {
        const retNote = res.retained_count > 0 ? ` · ${res.retained_count} copied; original retained` : "";
        showToast(
          `${copyOnly ? "Copied" : "Moved"} ${res.moved_count} file(s) tagged "${tagName}"${retNote}.`,
          res.moved_count > 0 && res.errors.length === 0 ? "success" : "warn"
        );
        await ctx.refreshSnapshot();
      }
    } catch (err) {
      showToast(String(err), "warn");
    } finally {
      ctx.setMoveByTagRunning(false);
      renderOrganizeView(q, ctx.activeQueueJobs());
    }
  }

  async function triggerTabDedupeScan(q: QueueTab | null) {
    if (!q || ctx.dedupeScanningQueues.has(q.id)) return;
    ctx.dedupeScanningQueues.add(q.id);
    ctx.tabDedupeProgressByQueue.set(q.id, { phase: "Starting", done: 0, total: 0, pct: 0, current_file: "", queue_id: q.id });
    ctx.renderAll();
    try {
      const res = await ctx.invoke<TabDedupeGroup[]>("run_tab_dedupe_scan", {
        queueId: q.id,
        alsoSha256: ctx.getDedupeAlsoSha256(),
        includePerceptual: ctx.getDedupePerceptual(),
        minSimilarityPct: ctx.getDedupePerceptualPct(),
      });
      ctx.tabDedupeCompletedQueues.add(q.id);
      showToast(
        `Scan finished: ${res.length} exact / similar group${res.length === 1 ? "" : "s"} found.`,
        res.length > 0 ? "success" : "info"
      );
      await ctx.loadOrganizeOverview(q.id, true);
    } catch (err) {
      showToast(String(err), "warn");
    } finally {
      ctx.dedupeScanningQueues.delete(q.id);
      await ctx.refreshSnapshot();
    }
  }

  return {
    buildOrgLargestRow,
    applyOrgSelectionToggle,
    renderOrgLargestVirtualWindow,
    buildTagExtractProgressView,
    renderOrganizeView,
    trashOrgSelected,
    triggerTabWatermarkScan,
    triggerTabTagSuggestions,
    triggerTabFaceScan,
    runMoveByTag,
    triggerTabDedupeScan,
  };
}
