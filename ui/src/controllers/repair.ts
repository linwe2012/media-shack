import type { JobRecord, QueueTab, TabRepairItemState } from "../app-domain";
import { showToast } from "../chrome/chrome.svelte";
import { formatBytes as fmtBytes } from "../format-media";
import { repairWorkspaceState } from "../repair/repair-workspace.svelte";
import type { AppContext } from "./context";
import { activeMode, jobFileName } from "./helpers";

export function hasRepairOutput(item?: TabRepairItemState | null) {
  return Boolean(item?.output_path && ["recovered", "partial", "partial_recovery"].includes(item.status));
}

export interface RepairRun {
  current: string;
  done: number;
  total: number;
  stopping: boolean;
  diagnosing: boolean;
}

export interface RepairController {
  runRepair: (q: QueueTab, ids: string[], diagnosing?: boolean) => Promise<void>;
  renderRepairView: (q: QueueTab, jobs: JobRecord[]) => void;
}

export function createRepairController(ctx: AppContext): RepairController {
  function update(q: QueueTab) {
    const current = ctx.activeQueue();
    if (current?.id === q.id && activeMode(current) === "repair") {
      renderRepairView(current, ctx.activeQueueJobs());
      ctx.renderActionBar();
    }
    ctx.syncFooterTasks();
  }

  // Keep one recovery in flight per tab. Stop never interrupts the current
  // file's verification or cleanup, and never starts the next file.
  async function runRepair(q: QueueTab, ids: string[], diagnosing = false) {
    if (!ids.length || ctx.repairRuns.has(q.id) || ctx.activeQueue()?.id !== q.id) return;
    const run: RepairRun = { current: ids[0], done: 0, total: ids.length, stopping: false, diagnosing };
    ctx.repairRuns.set(q.id, run);
    ctx.renderTabs();
    let recovered = 0;
    try {
      for (const jobId of ids) {
        if (run.stopping) break;
        run.current = jobId;
        update(q);
        if (diagnosing) {
          const item = await ctx.invoke<TabRepairItemState>("run_tab_repair_diagnosis", { queueId: q.id, jobId });
          if (item?.error) throw new Error(item.error);
        } else {
          const count = await ctx.invoke<number>("run_tab_repair_execute", { queueId: q.id, jobIds: [jobId] });
          if (count !== 0 && count !== 1) throw new Error("No repair result returned. Refresh before retrying.");
          recovered += count;
        }
        ctx.repairLiveProgress.delete(jobId);
        run.done++;
      }
      if (run.done < ids.length) {
        showToast(`Stopped after ${run.done} of ${ids.length} clips. ${recovered} recovered.`, "info");
      } else if (!diagnosing && recovered < run.done) {
        showToast(`${recovered} of ${run.done} clips recovered. Check the failed clips for details.`, "warn");
      }
    } catch (error) {
      showToast(`${diagnosing ? "Diagnosis" : "Repair"} failed after ${run.done} of ${ids.length}: ${String(error)}`, "warn");
    } finally {
      ctx.repairLiveProgress.delete(run.current);
      ctx.repairRuns.delete(q.id);
      ctx.renderTabs();
      update(q);
      await ctx.refreshSnapshot().catch(error => showToast(String(error), "warn"));
    }
  }

  function renderRepairView(q: QueueTab, jobs: JobRecord[]) {
    const snapshot = ctx.getSnapshot();
    const run = ctx.repairRuns.get(q.id);
    // Repair records cover the tab even while the queue snapshot contains only its first page.
    const repairedIds = Object.entries(snapshot?.tab_repair_items ?? {})
      .filter(([id, item]) => hasRepairOutput(item) &&
        (item.queue_id ? item.queue_id === q.id : jobs.some(j => j.id === id)))
      .map(([id]) => id);
    const statusTextMap: Record<string, string> = {
      idle: "Ready to Diagnose / Repair",
      diagnosing: "Diagnosing container…",
      diagnosed: "Diagnosed",
      recovering: "Recovering streams…",
      recovered: "Repaired & Verified",
      partial: "Partial Recovery",
      partial_recovery: "Partial Recovery",
      interrupted: "Interrupted · retry",
      failed: "Recovery Failed",
      unrecoverable: "Unrecoverable",
    };
    repairWorkspaceState.view = {
      queueId: q.id,
      busy: Boolean(run),
      stopping: Boolean(run?.stopping),
      stopAfterFile: run && run.total > 1 ? () => { run.stopping = true; update(q); } : null,
      runLabel: run ? run.diagnosing ? "Diagnosing…" : `Repairing ${run.done + 1} of ${run.total}` : "",
      repairedCount: repairedIds.length,
      items: jobs.map((j) => {
        const rState = snapshot?.tab_repair_items?.[j.id];
        const stored = rState?.status || "idle";
        const isBusy = run?.current === j.id;
        const st = isBusy ? run.diagnosing ? "diagnosing" : "recovering"
          : ["diagnosing", "recovering", "repairing"].includes(stored) ? "interrupted" : stored;
        const isDone = hasRepairOutput(rState);
        const lp = ctx.repairLiveProgress.get(j.id);
        const progressPct = lp && lp.total_bytes > 0 ? Math.min(100, Math.round((lp.bytes_scanned / lp.total_bytes) * 100)) : 0;
        const badgeClass = isDone ? "badge-ok" : isBusy ? "badge-active" : st === "failed" || st === "unrecoverable" ? "badge-err" : "badge-warn";
        const diagSummary = rState?.diagnosis
          ? `${rState.diagnosis.anomalies[0] || rState.diagnosis.summary_lines[0] || "Container analyzed"} · Size: ${fmtBytes(rState.diagnosis.file_size)}`
          : (j.error_message || "Click Diagnose or Run Repair to analyze MP4/MOV atoms and streams");
        return {
          id: j.id,
          fileName: jobFileName(j),
          selected: j.id === ctx.getSelectedJobId(),
          badgeClass,
          statusText: statusTextMap[st] || st,
          diagSummary,
          outputPath: rState?.output_path || null,
          outputBytesLabel: fmtBytes(rState?.output_bytes || 0),
          error: rState?.error || null,
          isDone,
          isBusy,
          progressStage: isBusy && lp ? (lp.stage || "Working…") : null,
          progressPct,
        };
      }),
      onForwardAllRepaired: async () => {
        if (ctx.activeQueue()?.id !== q.id) return;
        const all = await ctx.resolveActionJobs(q);
        if (!all) return;
        const current = ctx.getSnapshot()?.tab_repair_items;
        const ids = all.filter(j => hasRepairOutput(current?.[j.id])).map(j => j.id);
        if (!ids.length) {
          showToast("No repaired outputs remain in this tab.", "warn");
          return;
        }
        ctx.openForwardModal(ids, "encode", "repaired outputs", true);
      },
      onSelect: (id) => {
        ctx.setSelectedJobId(id);
        ctx.setSidebarMode("job");
        ctx.setSidebarOpen(true);
        ctx.renderAll();
      },
      onDiagnose: (id) => {
        ctx.setSelectedJobId(id);
        ctx.setSidebarMode("job");
        void runRepair(q, [id], true);
      },
      onRunRepair: (id) => {
        ctx.setSelectedJobId(id);
        ctx.setSidebarMode("job");
        void runRepair(q, [id]);
      },
      onShowOutput: (id) => {
        const outPath = ctx.getSnapshot()?.tab_repair_items?.[id]?.output_path;
        if (outPath) void ctx.invoke("reveal_output", { path: outPath }).catch(error => showToast(String(error), "warn"));
      },
      onForwardItem: (id) => ctx.openForwardModal([id], "encode", "repaired output", true),
      onRemove: (id) => { void ctx.removePendingJobs({ jobIds: [id] }).catch(error => showToast(String(error), "warn")); },
    };
  }

  return { renderRepairView, runRepair };
}
