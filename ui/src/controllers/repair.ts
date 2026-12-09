import type { JobRecord, QueueTab } from "../app-domain";
import { formatBytes as fmtBytes } from "../format-media";
import { repairWorkspaceState } from "../repair/repair-workspace.svelte";
import type { AppContext } from "./context";
import { jobFileName } from "./helpers";

export interface RepairController {
  renderRepairView: (q: QueueTab, jobs: JobRecord[]) => void;
}

export function createRepairController(ctx: AppContext): RepairController {
  function renderRepairView(q: QueueTab, jobs: JobRecord[]) {
    const snapshot = ctx.getSnapshot();
    const repairedJobs = jobs.filter((j) => {
      const r = snapshot?.tab_repair_items?.[j.id];
      return r && ["recovered", "partial_recovery"].includes(r.status) && r.output_path;
    });
    const statusTextMap: Record<string, string> = {
      idle: "Ready to Diagnose / Repair",
      diagnosing: "Diagnosing container…",
      diagnosed: "Diagnosed",
      recovering: "Recovering streams…",
      recovered: "Repaired & Verified",
      partial_recovery: "Partial Recovery",
      failed: "Recovery Failed",
      unrecoverable: "Unrecoverable",
    };
    repairWorkspaceState.view = {
      repairedCount: repairedJobs.length,
      items: jobs.map((j) => {
        const rState = snapshot?.tab_repair_items?.[j.id];
        const st = rState?.status || "idle";
        const isDone = ["recovered", "partial_recovery"].includes(st);
        const isBusy = st === "diagnosing" || st === "recovering";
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
      onForwardAllRepaired: () => ctx.openForwardModal(repairedJobs.map((j) => j.id), "encode", "verified repaired outputs", true),
      onSelect: (id) => {
        ctx.setSelectedJobId(id);
        ctx.setSidebarMode("job");
        ctx.setSidebarOpen(true);
        ctx.renderAll();
      },
      onDiagnose: (id) => {
        ctx.setSelectedJobId(id);
        ctx.setSidebarMode("job");
        void ctx.invoke("run_tab_repair_diagnosis", { queueId: q.id, jobId: id });
      },
      onRunRepair: (id) => {
        ctx.setSelectedJobId(id);
        ctx.setSidebarMode("job");
        void ctx.invoke("run_tab_repair_execute", { queueId: q.id, jobIds: [id] });
      },
      onShowOutput: (id) => {
        const outPath = ctx.getSnapshot()?.tab_repair_items?.[id]?.output_path;
        if (outPath) void ctx.invoke("reveal_output", { path: outPath });
      },
      onForwardItem: (id) => ctx.openForwardModal([id], "encode", "repaired output", true),
      onRemove: (id) => { void ctx.removePendingJobs({ jobIds: [id] }); },
    };
  }

  return { renderRepairView };
}
