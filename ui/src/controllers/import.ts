import type { JobRecord, QueueTab } from "../app-domain";
import { chromeState, showToast } from "../chrome/chrome.svelte";
import { MODES as MODE_META, type WorkspaceMode } from "../chrome/modes";
import { encodeState } from "../encode/encode-state.svelte";
import { importProgressView, type ImportScanResult, type ImportSession } from "../file-commands";
import { formatBytes as fmtBytes } from "../format-media";
import { settingsView } from "../settings-view.svelte";
import type { AppContext, TabDriveStatus } from "./context";
import { activeMode, jobFileName } from "./helpers";
import { hasRepairOutput } from "./repair";

export interface ImportController {
  renderImportScanBanner: (q: QueueTab | null) => void;
  removeTabSource: (q: QueueTab, sourcePath: string, kind: "folder" | "file") => Promise<void>;
  rescanTabFolders: (q: QueueTab, rootPath?: string) => Promise<void>;
  renderLineageBar: () => void;
  renderDriveOfflineBanner: (queueId: string) => void;
  refreshTabDriveStatus: (queueId: string, force?: boolean) => Promise<void>;
  reloadFfprobeData: (opts: { queueId?: string | null; jobIds?: string[]; label?: string }) => Promise<void>;
  getDefaultForwardPlan: (q: QueueTab, jobs: JobRecord[]) => { jobIds: string[]; targetMode: WorkspaceMode; label: string; useOutputFile: boolean };
  openForwardModal: (
    customJobIds?: string[] | null,
    targetMode?: WorkspaceMode | null,
    customLabel?: string | null,
    useOutputFile?: boolean | null,
  ) => void;
  startImportFlow: (paths: string[]) => Promise<void>;
}

export function createImportController(ctx: AppContext): ImportController {
  let lastDriveCheckSig = "";

  function renderImportScanBanner(q: QueueTab | null): void {
    if (!q) {
      chromeState.importScan = null;
      return;
    }
    const st = ctx.importScanByQueue.get(q.id);
    if (!st) {
      chromeState.importScan = null;
      return;
    }
    const p = st.progress;
    const { done, total, phase, percent } = importProgressView(p);
    chromeState.importScan = {
      queueName: st.queueName,
      stopping: st.stopping,
      label: st.stopping ? `Stopping import into "${st.queueName}"…`
        : st.committing
          ? (p?.phase === "saving"
            ? `Saving ${total.toLocaleString()} files into "${st.queueName}"…`
            : p?.phase === "fingerprinting" && total > 0
              ? `Quick hashing ${done.toLocaleString()}/${total.toLocaleString()} files for "${st.queueName}"`
              : total > 0
                ? `${phase} files for "${st.queueName}" (${done.toLocaleString()} / ${total.toLocaleString()})`
                : `Importing files into "${st.queueName}"…`)
        : total > 0
        ? `${phase} media for "${st.queueName}" (${done.toLocaleString()} / ${total.toLocaleString()})`
        : done > 0
          ? `Scanning media into "${st.queueName}" (${done.toLocaleString()} found)…`
          : `Scanning folder into "${st.queueName}"…`,
      file: p?.current_file ? `· ${p.current_file}` : "",
      percent,
      cancel: async () => {
        if (st.stopping || ctx.importScanByQueue.get(q.id) !== st) return;
        st.stopping = true;
        renderImportScanBanner(ctx.activeQueue());
        ctx.syncFooterTasks();
        try {
          // A click can beat registration on the blocking worker. Do not
          // cancel another tab or allow a stopped scan to enter commit.
          while (ctx.importScanByQueue.get(q.id) === st) {
            if (await ctx.invoke<boolean>("cancel_import_scan", { queueId: q.id })) break;
            await new Promise((resolve) => setTimeout(resolve, 120));
          }
        } catch (error) {
          if (ctx.importScanByQueue.get(q.id) !== st) return;
          st.stopping = false;
          renderImportScanBanner(ctx.activeQueue());
          ctx.syncFooterTasks();
          showToast(`Could not stop import: ${String(error)}`, "warn");
        }
      },
    };
  }

  async function removeTabSource(q: QueueTab, sourcePath: string, kind: "folder" | "file"): Promise<void> {
    const key = `${q.id}::${sourcePath}`;
    if (ctx.removingSourceTargets.has(key)) return;
    ctx.removingSourceTargets.add(key);
    renderLineageBar();
    ctx.syncFooterTasks();
    try {
      const removed = await ctx.invoke<number>("remove_tab_source", { queueId: q.id, sourcePath, kind });
      if (removed > 0) {
        ctx.bgBuffersByQueue.delete(q.id);
        showToast(`Removed ${removed.toLocaleString()} item${removed === 1 ? "" : "s"} from tab (files kept on disk).`, "info");
        await ctx.refreshSnapshot();
      } else {
        showToast("No removable items found for this source (active encodes are skipped).", "info");
      }
    } catch (err) {
      showToast(String(err), "warn");
    } finally {
      ctx.removingSourceTargets.delete(key);
      renderLineageBar();
      ctx.syncFooterTasks();
    }
  }

  async function rescanTabFolders(q: QueueTab, rootPath?: string): Promise<void> {
    const targetKey = rootPath ? `${q.id}::${rootPath}` : "";
    if (ctx.rescanningQueues.has(q.id) || (targetKey && ctx.rescanningTargets.has(targetKey))) return;
    if (targetKey) {
      ctx.rescanningTargets.add(targetKey);
    } else {
      ctx.rescanningQueues.add(q.id);
    }
    renderLineageBar();
    ctx.renderFooter();
    if (ctx.activeQueue()?.id === q.id && activeMode(q) === "explore") {
      ctx.renderExploreView(q, ctx.activeQueueJobs());
    }
    try {
      const rep = await ctx.invoke<{
        roots_scanned: number;
        dirs_checked: number;
        dirs_skipped_unchanged: number;
        added_count: number;
        updated_count: number;
        removed_count: number;
        unchanged_count: number;
        elapsed_ms: number;
        skipped_paths?: string[];
      }>("rescan_tab_folders", { queueId: q.id, rootPath: rootPath ?? null });
      const skippedPaths = Array.isArray(rep.skipped_paths) ? rep.skipped_paths : [];
      const skippedCount = skippedPaths.length;
      const firstSkipped = skippedCount > 0 ? skippedPaths[0] : "";
      const skippedExtra = skippedCount > 1 ? ` (+${skippedCount - 1} more)` : "";
      if (rep.roots_scanned === 0 && skippedCount > 0) {
        showToast(
          `Rescan unavailable: all folders unreachable (${skippedCount} skipped: ${firstSkipped}${skippedExtra}).`,
          "warn",
        );
      } else if (rep.roots_scanned === 0) {
        showToast("No local folders attached to this tab to rescan.", "info");
      } else {
        const parts: string[] = [];
        if (rep.added_count > 0) parts.push(`+${rep.added_count} new`);
        if (rep.updated_count > 0) parts.push(`${rep.updated_count} updated`);
        if (rep.removed_count > 0) parts.push(`${rep.removed_count} removed`);
        const summary = parts.length > 0 ? parts.join(", ") : "no changes";
        if (skippedCount > 0) {
          showToast(
            `Partial rescan (${rep.elapsed_ms} ms): ${summary} · ${skippedCount} unavailable (${firstSkipped}${skippedExtra})`,
            "warn",
          );
        } else {
          const skipped = rep.dirs_skipped_unchanged > 0 ? ` · ${rep.dirs_skipped_unchanged} unchanged folders skipped` : "";
          showToast(`Delta rescan (${rep.elapsed_ms} ms): ${summary}${skipped}`, "ok");
        }
        if (rep.added_count > 0 || rep.updated_count > 0) {
          ctx.invoke("resume_pending_probes").catch((err) => {
            showToast(`Rescan finished, but resuming media probes failed: ${String(err)}`, "warn");
          });
        }
        if (rep.added_count > 0 || rep.updated_count > 0 || rep.removed_count > 0) {
          ctx.bgBuffersByQueue.delete(q.id);
          await ctx.refreshSnapshot();
        }
      }
    } catch (err) {
      const message = String(err);
      showToast(/cancel(?:ed|led)/i.test(message) ? "Folder rescan canceled." : message, /cancel(?:ed|led)/i.test(message) ? "info" : "warn");
    } finally {
      if (targetKey) {
        ctx.rescanningTargets.delete(targetKey);
        ctx.rescanProgressByKey.delete(targetKey);
      } else {
        ctx.rescanningQueues.delete(q.id);
        ctx.rescanProgressByKey.delete(q.id);
      }
      renderLineageBar();
      ctx.renderFooter();
      const aq = ctx.activeQueue();
      if (aq && aq.id === q.id && activeMode(aq) === "explore") {
        ctx.renderExploreView(aq, ctx.activeQueueJobs());
      }
    }
  }

  function renderLineageBar(): void {
    const q = ctx.activeQueue();
    const jobs = ctx.activeQueueJobs();
    renderImportScanBanner(q);
    if (!q || jobs.length === 0) {
      chromeState.lineage = null;
      ctx.renderStatsProgressBanner(null, []);
      return;
    }
    if (!settingsView.showStatusBar && activeMode(q) === "encode" && ctx.activeEncodeSubView(q) === "queue") {
      chromeState.lineage = null;
      ctx.renderStatsProgressBanner(q, jobs);
      return;
    }
    const snapshot = ctx.getSnapshot();
    const meta = ctx.activeTabMeta(q);
    const summary = snapshot?.tab_job_summaries?.[q.id];
    const isPaged = Boolean(snapshot?.jobs_paged && q.id === snapshot.active_queue_id && summary);
    const totalCount = isPaged && summary ? summary.total_count : jobs.length;
    const totalBytes = isPaged && summary
      ? summary.total_bytes
      : jobs.reduce((sum, job) => sum + (job.input_bytes || 0), 0);

    const tabRescanning = ctx.rescanningQueues.has(q.id);
    const rawSources: { path: string; kind: "folder" | "file"; count: number; bytes: number }[] =
      summary?.sources && summary.sources.length > 0
        ? summary.sources.map((s) => ({
            path: s.path,
            kind: s.kind === "folder" ? "folder" : "file",
            count: s.count,
            bytes: s.bytes,
          }))
        : (() => {
            const grouped = new Map<string, { path: string; kind: "folder" | "file"; count: number; bytes: number }>();
            for (const job of jobs) {
              const sr = (job.source_root || "").trim();
              const isFolder = Boolean(sr);
              const key = isFolder ? sr : job.source_path;
              const existing = grouped.get(key);
              if (existing) {
                existing.count += 1;
                existing.bytes += job.input_bytes || 0;
              } else {
                grouped.set(key, {
                  path: key,
                  kind: isFolder ? "folder" : "file",
                  count: 1,
                  bytes: job.input_bytes || 0,
                });
              }
            }
            return Array.from(grouped.values()).sort((a, b) =>
              a.kind === b.kind ? b.bytes - a.bytes : a.kind === "folder" ? -1 : 1,
            );
          })();
    const tabRescanProg = ctx.rescanProgressByKey.get(q.id);
    const sources = rawSources.map((item) => {
      const itemKey = `${q.id}::${item.path}`;
      const itemProg = ctx.rescanProgressByKey.get(itemKey);
      const isItemRescanning = tabRescanning || ctx.rescanningTargets.has(itemKey);
      const effProg = itemProg || (tabRescanning ? tabRescanProg : undefined);
      return {
        path: item.path,
        label: item.path,
        kind: item.kind,
        count: item.count,
        bytes: item.bytes,
        bytesLabel: fmtBytes(item.bytes),
        rescanning: isItemRescanning,
        rescanPercent: effProg ? effProg.percent : null,
        rescanStage: effProg?.stage || null,
        rescanDetail: effProg?.detail || effProg?.current_dir || null,
        rescan: () => { void rescanTabFolders(q, item.path); },
        cancelRescan: () => {
          const target = ctx.rescanningTargets.has(itemKey) ? item.path : undefined;
          void ctx.invoke("cancel_tab_rescan", { queueId: q.id, rootPath: target ?? null })
            .catch((err) => showToast(String(err), "warn"));
        },
        removing: ctx.removingSourceTargets.has(itemKey),
        remove: () => { void removeTabSource(q, item.path, item.kind); },
      };
    });

    const activeSourceRescan = sources.find((s) => s.rescanning && (s.rescanStage || s.rescanDetail || s.rescanPercent !== null));
    const firstPath = rawSources[0]?.path || meta.resource_source || `${totalCount.toLocaleString()} attached resource${totalCount === 1 ? "" : "s"}`;
    const totalBytesLabel = fmtBytes(totalBytes);
    chromeState.lineage = {
      queueId: q.id,
      forwardedFrom: meta.forwarded_from,
      source: meta.resource_source || `${totalCount.toLocaleString()} attached resource${totalCount === 1 ? "" : "s"}`,
      firstPath,
      totalBytesLabel,
      summary: `${MODE_META[activeMode(q)].fullLabel} · ${totalCount.toLocaleString()} items · ${totalBytesLabel}`,
      rescanning: tabRescanning,
      rescanPercent: tabRescanProg ? tabRescanProg.percent : (activeSourceRescan ? activeSourceRescan.rescanPercent : null),
      rescanStage: tabRescanProg?.stage || activeSourceRescan?.rescanStage || null,
      rescanDetail: tabRescanProg?.detail || tabRescanProg?.current_dir || activeSourceRescan?.rescanDetail || null,
      rescan: () => { void rescanTabFolders(q); },
      cancelRescan: () => {
        void ctx.invoke("cancel_tab_rescan", { queueId: q.id, rootPath: null })
          .catch((err) => showToast(String(err), "warn"));
      },
      addFolder: () => { void ctx.pickFolder(); },
      addFiles: () => { void ctx.pickFiles(); },
      sources,
      expanded: ctx.lineageExpandedByQueue.has(q.id),
      toggleExpanded: () => {
        if (ctx.lineageExpandedByQueue.has(q.id)) {
          ctx.lineageExpandedByQueue.delete(q.id);
        } else {
          ctx.lineageExpandedByQueue.add(q.id);
        }
        renderLineageBar();
      },
    };
    ctx.renderStatsProgressBanner(q, jobs);
  }

  function renderDriveOfflineBanner(queueId: string): void {
    const st = ctx.tabDriveStatusByQueue.get(queueId);
    if (!st || !st.offline_mounts.length) {
      encodeState.driveOffline = null;
      return;
    }
    const mounts = st.offline_mounts.map((m) => m.mount_point).join(", ");
    encodeState.driveOffline = {
      mounts,
      offlineCount: st.offline_count,
      totalChecked: st.total_checked,
      checking: false,
      recheck: () => {
        if (encodeState.driveOffline) encodeState.driveOffline.checking = true;
        void refreshTabDriveStatus(queueId, true);
      },
    };
  }

  async function refreshTabDriveStatus(queueId: string, force = false): Promise<void> {
    const jobs = ctx.activeQueueJobs();
    const sig = `${queueId}:${jobs.length}`;
    if (!force && sig === lastDriveCheckSig && ctx.tabDriveStatusByQueue.has(queueId)) {
      renderDriveOfflineBanner(queueId);
      return;
    }
    lastDriveCheckSig = sig;
    try {
      const st = await ctx.invoke<TabDriveStatus>("check_tab_drive_status", { queueId });
      ctx.tabDriveStatusByQueue.set(queueId, st);
      if (st.offline_mounts.length === 0 && force) {
        await ctx.invoke("recheck_volumes").catch(() => {});
        await ctx.refreshSnapshot().catch(() => {});
      }
      if (ctx.activeQueue()?.id === queueId) {
        renderDriveOfflineBanner(queueId);
      }
    } catch (error) {
      if (force && ctx.activeQueue()?.id === queueId) {
        if (encodeState.driveOffline) encodeState.driveOffline.checking = false;
        showToast(`Could not check the drive. Try again: ${String(error)}`, "warn");
      }
    }
  }

  async function reloadFfprobeData(opts: { queueId?: string | null; jobIds?: string[]; label?: string }): Promise<void> {
    try {
      const count = await ctx.invoke<number>("reload_ffprobe_data", {
        queueId: opts.queueId ?? null,
        jobIds: opts.jobIds ?? null,
      });
      if (count > 0) {
        await ctx.refreshSnapshot();
      } else {
        showToast("No files available to reload ffprobe data.", "info");
      }
    } catch (err) {
      showToast(`Failed to reload ffprobe data: ${String(err)}`, "warn");
    }
  }

  function getDefaultForwardPlan(q: QueueTab, jobs: JobRecord[]): { jobIds: string[]; targetMode: WorkspaceMode; label: string; useOutputFile: boolean } {
    const snapshot = ctx.getSnapshot();
    const mode = activeMode(q);
    if (mode === "explore") {
      const comp = jobs.filter((j) => ["compress_balanced", "compress_compact"].includes(ctx.jobDecision(j)));
      if (comp.length > 0) return { jobIds: comp.map((j) => j.id), targetMode: "encode", label: "clips tagged for compression", useOutputFile: false };
      const rep = jobs.filter((j) => ctx.jobDecision(j) === "repair");
      if (rep.length > 0) return { jobIds: rep.map((j) => j.id), targetMode: "repair", label: "clips tagged for repair", useOutputFile: false };
      const sel = jobs.find((j) => j.id === ctx.getSelectedJobId());
      return { jobIds: sel ? [sel.id] : [], targetMode: "encode", label: "selected clip", useOutputFile: false };
    }
    if (mode === "repair") {
      const sel = jobs.find((j) => j.id === ctx.getSelectedJobId());
      const repDone = jobs.filter((j) => hasRepairOutput(snapshot?.tab_repair_items?.[j.id]));
      if (repDone.length > 0) return { jobIds: repDone.map((j) => j.id), targetMode: "encode", label: "repaired outputs", useOutputFile: true };
      return { jobIds: sel ? [sel.id] : [], targetMode: "encode", label: "selected clip", useOutputFile: false };
    }
    if (mode === "edit") {
      const sel = jobs.find((j) => j.id === ctx.getSelectedJobId());
      const picked = sel ? [sel] : jobs;
      return { jobIds: picked.map((j) => j.id), targetMode: "encode", label: sel ? "selected clip" : "clips in Edit tab", useOutputFile: false };
    }
    if (mode === "organize") {
      const s = ctx.getOrgSelectedSet(q.id);
      return { jobIds: [...s], targetMode: "encode", label: "selected items", useOutputFile: false };
    }
    const subView = ctx.activeEncodeSubView(q);
    const selSet = subView === "queue" ? ctx.queueCheckedIds : ctx.checkedJobIds;
    if (mode !== "encode" || subView === "stats" || !selSet.size) {
      return { jobIds: [], targetMode: "explore", label: "selected videos", useOutputFile: false };
    }
    const picked = jobs.filter((j) => selSet.has(j.id));
    const allCompleted = picked.length === selSet.size && picked.every((j) => j.status === "completed");
    const allReview = picked.length === selSet.size && picked.every((j) => ["needs_attention", "failed"].includes(j.status));
    return {
      jobIds: [...selSet],
      targetMode: allReview ? "repair" : "explore",
      label: allCompleted ? "selected completed outputs" : "selected videos",
      useOutputFile: allCompleted,
    };
  }

  async function openForwardModal(
    customJobIds: string[] | null = null,
    targetMode: WorkspaceMode | null = null,
    customLabel: string | null = null,
    useOutputFile: boolean | null = null,
  ): Promise<void> {
    const q = ctx.activeQueue();
    if (!q) return;
    const mode = activeMode(q);
    const ids = customJobIds ?? (mode === "encode" || mode === "organize"
      ? getDefaultForwardPlan(q, ctx.activeQueueJobs()).jobIds : undefined);
    const jobs = await ctx.resolveActionJobs(q, ids);
    const snapshot = ctx.getSnapshot();
    if (!snapshot || !jobs || ctx.activeQueue()?.id !== q.id) return;
    const def = getDefaultForwardPlan(q, jobs);
    const jobIds = [...new Set(ids ?? def.jobIds)];
    if (!jobIds.length) {
      showToast("Select, tag, or finish at least one file to forward it.", "warn");
      return;
    }
    const available = new Map(jobs.map((j) => [j.id, j]));
    const chosenJobs = jobIds.map((id) => available.get(id)).filter((j): j is JobRecord => j?.queue_id === q.id);
    if (chosenJobs.length !== jobIds.length) {
      showToast("This selection changed. Choose the videos again.", "warn");
      return;
    }
    const completed = mode === "encode" && chosenJobs.every((j) => j.status === "completed");
    const review = mode === "encode" && chosenJobs.every((j) => ["needs_attention", "failed"].includes(j.status));
    const destMode: WorkspaceMode = targetMode || (mode === "encode" ? (review ? "repair" : "explore") : def.targetMode);
    const label = customLabel || (mode === "encode" ? (completed ? "selected completed outputs" : "selected videos") : def.label);
    const useOut = useOutputFile ?? (mode === "encode" ? completed : def.useOutputFile);
    if (destMode === "playground" && !useOut) {
      ctx.sendJobsToPlayground(jobIds);
      return;
    }

    const describeFiles = (outputs: boolean) => {
      let total = 0;
      let missingSize = false;
      const items = chosenJobs.map(j => {
        const repaired = mode === "repair" ? snapshot.tab_repair_items?.[j.id] : null;
        const file = !outputs ? j.source_path : repaired ? repaired.output_path : j.destination_path;
        const size = !outputs ? j.input_bytes : repaired ? repaired.output_bytes : j.output_bytes;
        if (size == null) missingSize = true;
        else total += size;
        return {
          name: file?.split(/[\/]/).pop() || (outputs ? "Output unavailable" : jobFileName(j)),
          bytesLabel: size == null ? "—" : fmtBytes(size),
        };
      });
      return { items, totalBytesLabel: missingSize ? "—" : fmtBytes(total) };
    };
    const otherTabs = snapshot.queues.filter((oq) => oq.id !== q.id);
    const preferredExisting = otherTabs.find((oq) => activeMode(oq) === destMode);
    // Originals are already in this queue. Repaired/encoded outputs are new resources.
    const inPlace = !useOut && destMode === "encode" && chosenJobs.length === jobIds.length;
    const selectedTargetId = inPlace ? q.id : preferredExisting?.id ?? "__new__";
    if (inPlace) otherTabs.unshift(q);
    const liveForward = () => {
      const body = chromeState.modal?.body;
      return body?.kind === "forward" ? body.state : null;
    };
    const selectedNewMode = destMode;
    const defaultNewName = (m: string) =>
      m === "encode" ? `${q.name} · Compress` : m === "edit" ? `${q.name} · Edit` : m === "repair" ? `${q.name} · Repair` : m === "organize" ? `${q.name} · Organize` : `${q.name} · Explore`;
    const tabJobCounts = new Map<string, number>();
    if (snapshot.tab_job_summaries) {
      for (const [qid, sum] of Object.entries(snapshot.tab_job_summaries)) {
        tabJobCounts.set(qid, sum.total_count);
      }
    } else {
      for (const j of snapshot.jobs) tabJobCounts.set(j.queue_id, (tabJobCounts.get(j.queue_id) || 0) + 1);
    }

    const forwardState = {
      submitting: false,
      stopping: false,
      canStop: false,
      usingOutput: useOut,
      count: chosenJobs.length,
      label,
      sourceTabName: q.name,
      ...describeFiles(useOut),
      onToggleOriginals: !useOut ? null : () => {
        const state = liveForward();
        if (!state || state.submitting) return;
        state.usingOutput = !state.usingOutput;
        state.label = state.usingOutput ? label : "selected originals";
        Object.assign(state, describeFiles(state.usingOutput));
      },
      onStop: async () => {
        const state = liveForward();
        if (!state?.submitting || !state.canStop || state.stopping) return;
        state.stopping = true;
        try {
          // A click can beat worker registration. Only poll while this exact
          // modal and request still own the cancellation control.
          while (liveForward() === state && state.submitting && state.stopping) {
            if (chromeState.actionRead) {
              chromeState.actionRead.cancel();
              return;
            }
            if (await ctx.invoke<boolean>("cancel_tab_forward", { queueId: q.id })) return;
            await new Promise(resolve => setTimeout(resolve, 120));
          }
        } catch (error) {
          if (liveForward() === state && state.submitting) {
            state.stopping = false;
            showToast(`Could not stop Forward: ${String(error)}`, "warn");
          }
        }
      },
      otherTabs: otherTabs.map((ot) => {
        const m = ot.id === q.id ? "encode" : activeMode(ot);
        const meta = MODE_META[m] || MODE_META.encode;
        return {
          id: ot.id,
          name: ot.id === q.id ? "This tab" : ot.name,
          modeLabel: meta.label,
          iconPath: meta.iconPath,
          count: tabJobCounts.get(ot.id) || 0,
        };
      }),
      selectedTargetId,
      selectedNewMode,
      newTabName: defaultNewName(selectedNewMode),
      defaultNameForMode: (m: WorkspaceMode) => defaultNewName(m),
      onSubmit: async () => {
        const modal = chromeState.modal;
        if (modal?.body.kind !== "forward" || modal.body.state.submitting || modal.body.state.onSubmit !== forwardState.onSubmit) return;
        // Read the live Svelte proxy, not the initial raw object captured by the footer.
        const state = modal.body.state;
        const current = ctx.activeQueue();
        if (!current || current.id !== q.id || activeMode(current) !== mode) {
          showToast("That tab changed. Review your selection and try again.", "warn");
          return;
        }
        const isNew = state.selectedTargetId === "__new__";
        const destination = isNew ? state.selectedNewMode
          : snapshot.queues.find(tab => tab.id === state.selectedTargetId)?.tab_type;
        state.canStop = destination !== "edit";
        state.submitting = true;
        state.stopping = false;
        try {
          if (inPlace && state.selectedTargetId === q.id) {
            if (!await ctx.resolveActionJobs(current, jobIds) || chromeState.modal !== modal) return;
            state.canStop = false;
            if (state.stopping || !await ctx.switchQueueModeOptimistic(current, "encode")) return;
            if (chromeState.modal !== modal || ctx.activeQueue()?.id !== q.id) return;
            ctx.setActiveEncodeSubView(current, "list");
            ctx.checkedJobIds.clear();
            jobIds.forEach((id) => ctx.checkedJobIds.add(id));
            ctx.persistCheckedJobsForQueue(q.id);
            ctx.setSelectedJobId(jobIds[0]);
            ctx.setLastCheckedJobId(jobIds.at(-1) ?? null);
            // The optimistic mode switch may have mounted rows with the previous
            // selection. A visibility-only cache hit would keep their old flags.
            ctx.setEncodeRowsCache(null);
            ctx.setSidebarMode("setup");
            ctx.renderWorkspace();
            ctx.renderActionBar();
            ctx.renderSidebar();
          } else {
            const dest = await ctx.invoke<QueueTab>("forward_resources_to_tab", {
              fromQueueId: q.id,
              targetQueueId: isNew ? null : state.selectedTargetId,
              newTabName: isNew ? (state.newTabName.trim() || defaultNewName(state.selectedNewMode)) : null,
              newTabMode: isNew ? state.selectedNewMode : null,
              jobIds,
              useOutputFile: state.usingOutput,
            });
            if (dest?.tab_type === "edit" && ctx.activeQueue()?.id === q.id && chromeState.modal === modal) {
              await ctx.refreshSnapshot();
              if (ctx.activeQueue()?.id === q.id && chromeState.modal === modal) await ctx.activateQueueTab(dest.id);
            }
          }
          if (state.stopping) showToast("Forward finished before it could stop.", "info");
          state.submitting = false;
          if (chromeState.modal === modal) ctx.closeModal();
        } catch (err) {
          showToast(String(err), state.stopping && /Forward stopped/i.test(String(err)) ? "info" : "warn");
        } finally {
          state.submitting = false;
          state.stopping = false;
          state.canStop = false;
        }
      },
    };

    ctx.openModalEl("Forward Resources to Tab", { kind: "forward", state: forwardState }, [
      {
        label: "Cancel", cls: "btn", onClick: ctx.closeModal,
        getLabel: () => liveForward()?.stopping ? "Stopping…" : liveForward()?.submitting && liveForward()?.canStop ? "Stop" : "Cancel",
        getDisabled: () => Boolean(liveForward()?.submitting && (!liveForward()?.canStop || liveForward()?.stopping)),
      },
      ...(activeMode(q) === "encode" ? [{
        label: useOut ? "Open originals in Playground" : "Open in Playground",
        getDisabled: () => Boolean(liveForward()?.submitting),
        cls: "btn",
        onClick: () => {
          ctx.closeModal();
          if (ctx.activeQueue()?.id !== q.id) {
            showToast("That selection belongs to a different tab.", "warn");
            return;
          }
          ctx.sendJobsToPlayground(jobIds);
        },
      }] : []),
      {
        label: "Forward",
        getLabel: () => liveForward()?.submitting ? "Forwarding…" : "Forward",
        getDisabled: () => Boolean(liveForward()?.submitting),
        cls: "btn btn-primary",
        onClick: () => forwardState.onSubmit(),
      },
    ]);
  }

  async function startImportFlow(paths: string[]): Promise<void> {
    const q = ctx.activeQueue();
    if (!q || !paths || paths.length === 0) return;
    if (settingsView.isDevBuild && settingsView.devSandboxEnabled) {
      showToast("Sandbox Mode is enabled (Dev) — disable Sandbox Mode in Settings or the bottom status bar to load real local files.", "warn");
      return;
    }
    if (ctx.importScanByQueue.has(q.id)) {
      showToast(`"${q.name}" is already scanning.`, "info");
      return;
    }
    const targetQueueId = q.id;
    const targetQueueName = q.name;
    const mode = activeMode(q);
    const session: ImportSession = {
      queueId: targetQueueId, queueName: targetQueueName, progress: null, stopping: false, committing: false,
    };
    ctx.importScanByQueue.set(targetQueueId, session);
    renderImportScanBanner(ctx.activeQueue());
    ctx.syncFooterTasks();
    ctx.renderTabs();
    try {
      const scan = await ctx.invoke<ImportScanResult>("start_import_scan", {
        queueId: targetQueueId,
        paths,
        recursive: q.recursive_import,
        destinationRootOverride: q.destination_root,
        deferProbe: true,
      });
      if (scan.queue_id !== targetQueueId) throw new Error("The scan returned files for another tab.");
      if (scan.canceled || session.stopping) {
        showToast(`Canceled scan for "${targetQueueName}".`, "info");
        return;
      }

      if (mode === "repair") {
        scan.items.forEach((it) => { if (!it.duplicate_in_queue) it.include = true; });
      }
      const chosen = scan.items.filter((i) => i.include).map((i) => ({
        source_path: i.source_path,
        source_rel_path: i.source_rel_path,
        source_root: i.source_root,
        destination_path: i.destination_path,
        input_bytes: i.input_bytes,
        probe: i.probe,
        plan: i.plan,
        unreadable_error: i.unreadable_error,
      }));
      if (chosen.length > 0) {
        session.committing = true;
        session.progress = {
          queue_id: targetQueueId,
          phase: "fingerprinting",
          discovered: chosen.length,
          probed: 0,
          total: chosen.length,
          current_file: "",
        };
        renderImportScanBanner(ctx.activeQueue());
        ctx.syncFooterTasks();
        const added = await ctx.invoke<JobRecord[]>("commit_staged_import", {
          queueId: scan.queue_id,
          destinationRoot: scan.destination_root,
          recipe: scan.recipe,
          items: chosen,
        });
        if (added.length !== chosen.length) {
          showToast(`Imported ${added.length} of ${chosen.length} files into "${targetQueueName}".`, "warn");
        } else if (session.stopping) {
          showToast(`Import finished before it could stop: ${added.length} files in "${targetQueueName}".`, "info");
        }
        return;
      }
      showToast(`No new files found for "${targetQueueName}" (${scan.skipped_count} skipped).`, "info");
    } catch (err) {
      if (session.stopping && /cancel(?:ed|led)/i.test(String(err))) {
        showToast(`Stopped import into "${targetQueueName}".`, "info");
      } else {
        showToast(`Import error (${targetQueueName}): ${String(err)}`, "warn");
      }
    } finally {
      ctx.importScanByQueue.delete(targetQueueId);
      renderImportScanBanner(ctx.activeQueue());
      ctx.syncFooterTasks();
      ctx.renderTabs();
    }
  }

  return {
    renderImportScanBanner,
    removeTabSource,
    rescanTabFolders,
    renderLineageBar,
    renderDriveOfflineBanner,
    refreshTabDriveStatus,
    reloadFfprobeData,
    getDefaultForwardPlan,
    openForwardModal,
    startImportFlow,
  };
}
