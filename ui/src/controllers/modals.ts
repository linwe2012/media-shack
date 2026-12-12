import type {
  JobRecord,
  OutputConfig,
  PreflightReport,
  QueueTab,
} from "../app-domain";
import { chromeState, showToast, type ModalBody, type ModalButton } from "../chrome/chrome.svelte";
import { emitAppEvent } from "../chrome/events";
import type {
  BatchResolveResult,
  CleanupCandidate,
  FileBatchProgress,
  ReviewResult,
  StagedOutputInfo,
  StartQueueResponse,
  TrashPreviewPlan,
} from "../file-commands";
import { formatBytes as fmtBytes } from "../format-media";
import { settingsView, updateSettingsView, type ResourceCatalogStatus } from "../settings-view.svelte";
import type { AppContext } from "./context";
import {
  defaultOutputConfig,
  deletableOutputBytes,
  fmtRatio,
  getReplaceInFlightState,
  isJobOutputLargerThanOriginal,
  jobFileName,
  jobHasDeletableOutput,
  knownJobOutputBytes,
} from "./helpers";

export interface ModalsController {
  openModalEl: (title: string, bodyEl: ModalBody, buttons: readonly ModalButton[], opts?: { wide?: boolean }) => void;
  closeModal: () => void;
  openPromptModal: (title: string, label: string, defaultValue: string, onConfirm: (value: string) => unknown) => void;
  openToolsModal: () => void;
  renderToolsModal: (toolsError?: string) => void;
  openProfilesModal: () => void;
  openReviewOriginalsModal: (queueId: string) => Promise<void>;
  renderPreflightBox: (report: PreflightReport | null, q: QueueTab | null) => void;
  schedulePreflightPreview: (q: QueueTab | null, overrideCfg?: OutputConfig | null) => void;
  openPreflightPreviewModal: (q: QueueTab | null) => Promise<void>;
  openResolveStagedModal: (jobId: string) => Promise<void>;
  openBatchResolveModal: (jobIds: string[]) => void;
  openTrashReviewModal: (plan: TrashPreviewPlan, onConfirm: () => Promise<void>) => void;
  requeueJobsWithCurrentSetup: (q: QueueTab, jobIds: string[]) => Promise<void>;
  releaseActiveVideoHandles: () => Promise<void>;
  confirmAndDeleteJobOutputs: (jobs: JobRecord[], heading?: string) => void;
  openRenameSourceVideoModal: (job: JobRecord) => void;
  confirmAndDeleteJobSources: (jobs: JobRecord[]) => void;
  confirmAndDequeueJobs: (jobs: JobRecord[], onAfter?: (removedCount: number) => void) => Promise<void>;
  replaceOriginalWithCompletedJob: (job: JobRecord) => Promise<void>;
}

export function createModalsController(ctx: AppContext): ModalsController {
  let preflightSeq = 0;
  const replacingJobIds = new Set<string>();
  const replacingSourcePaths = new Set<string>();
  const setReplaceJobInFlight = (job: JobRecord, active: boolean) => {
    const jobId = job.id;
    const srcKey = (job.source_path || "").trim();
    if (active) {
      replacingJobIds.add(jobId);
      if (!chromeState.replacingOriginalJobIds.includes(jobId)) {
        chromeState.replacingOriginalJobIds = [...chromeState.replacingOriginalJobIds, jobId];
      }
      if (srcKey) {
        replacingSourcePaths.add(srcKey);
        if (!chromeState.replacingOriginalSourcePaths.includes(srcKey)) {
          chromeState.replacingOriginalSourcePaths = [...chromeState.replacingOriginalSourcePaths, srcKey];
        }
      }
    } else {
      replacingJobIds.delete(jobId);
      chromeState.replacingOriginalJobIds = chromeState.replacingOriginalJobIds.filter((id) => id !== jobId);
      if (srcKey) {
        replacingSourcePaths.delete(srcKey);
        chromeState.replacingOriginalSourcePaths = chromeState.replacingOriginalSourcePaths.filter((p) => p !== srcKey);
      }
    }
    ctx.setEncodeRowsCache(null);
    ctx.renderAll();
  };

  function openModalEl(title: string, bodyEl: ModalBody, buttons: readonly ModalButton[], opts: { wide?: boolean; onClose?: () => void } = {}) {
    const wide = Boolean(opts.wide);
    chromeState.modalExpanded = Boolean(wide && chromeState.modal?.wide && chromeState.modalExpanded);
    chromeState.modal = { title, body: bodyEl, buttons, wide, close: () => { opts.onClose?.(); closeModal(); } };
  }

  function closeModal() {
    chromeState.modal = null;
    chromeState.modalExpanded = false;
  }

  function openPromptModal(title: string, label: string, defaultValue: string, onConfirm: (value: string) => unknown) {
    const submit = async () => {
      const body = chromeState.modal?.body;
      if (!body || !("kind" in body) || body.kind !== "prompt" || body.submit !== submit) return;
      const value = body.value.trim();
      if (!value) return;
      closeModal();
      try {
        await onConfirm(value);
      } catch (error) {
        showToast(String(error), "warn");
      }
    };
    openModalEl(title, { kind: "prompt", label, value: defaultValue, submit }, [
      { label: "Cancel", cls: "btn", onClick: closeModal },
      { label: "Save", cls: "btn btn-primary", onClick: submit },
    ]);
  }

  function openToolsModal() {
    renderToolsModal();
  }

  function renderToolsModal(toolsError?: string) {
    const snapshot = ctx.getSnapshot();
    if (!snapshot) return;
    const ts = snapshot.tools;
    const caps = ts.capabilities;
    const dlProg = settingsView.resourceDownloadProgress;
    const isDownloadingFfmpeg = settingsView.resourceDownloadingId === "ffmpeg" || settingsView.resourceDownloadingId === "required";
    const pctText = dlProg?.percent != null ? `${dlProg.percent.toFixed(0)}%` : "…";
    const fileText = dlProg?.file_label || "Preparing download…";
    const toolsModalState = {
      caps: caps
        ? {
            ffmpegPath: caps.ffmpeg_path,
            ffmpegVersion: caps.ffmpeg_version,
            ffprobePath: caps.ffprobe_path,
            ffprobeVersion: caps.ffprobe_version,
            codecsLabel: caps.available_codecs.map((c) => c.toUpperCase()).join(", ") || "None (Remux only)",
          }
        : null,
      statusError: ts.error || "Not found",
      repairHint: ts.repair_hint || "",
      toolsError: toolsError || null,
      downloadingLabel: !toolsError && isDownloadingFfmpeg ? `${fileText} (${pctText})` : null,
      downloadError: !toolsError && !isDownloadingFfmpeg ? (settingsView.resourceDownloadError || null) : null,
    };
    const startFfmpegDownload = async (force: boolean) => {
      if (settingsView.resourceDownloadingId !== null) return;
      updateSettingsView({
        resourceDownloadingId: "ffmpeg",
        resourceDownloadError: null,
        resourceDownloadMessage: null,
        resourceDownloadProgress: null,
      });
      renderToolsModal();
      try {
        const outcome = await ctx.invoke<{ catalog: ResourceCatalogStatus }>("download_resource", {
          resourceId: "ffmpeg",
          force,
        });
        updateSettingsView({
          resourceCatalog: outcome.catalog,
          resourceDownloadingId: null,
          resourceDownloadProgress: null,
          resourceDownloadError: null,
          resourceDownloadMessage: "Downloaded and verified FFmpeg & ffprobe.",
        });
        await ctx.refreshSnapshot();
        renderToolsModal();
      } catch (err) {
        updateSettingsView({
          resourceDownloadingId: null,
          resourceDownloadProgress: null,
          resourceDownloadError: String(err),
        });
        renderToolsModal();
      }
    };
    const applyToolLocation = async (payload: {
      ffmpegPath?: string;
      ffprobePath?: string;
      toolsDir?: string;
      resetToAuto?: boolean;
    }) => {
      try {
        await ctx.invoke("locate_ffmpeg_tools", payload);
        await ctx.refreshSnapshot();
        void ctx.invoke<ResourceCatalogStatus>("get_resource_catalog")
          .then((resourceCatalog) => updateSettingsView({ resourceCatalog }))
          .catch(() => undefined);
        renderToolsModal();
      } catch (err) {
        renderToolsModal(String(err));
      }
    };
    const pickExecutable = async (field: "ffmpegPath" | "ffprobePath") => {
      const picked = await ctx.dialog.open({ directory: false, multiple: false });
      const filePath = Array.isArray(picked) ? picked[0] : picked;
      if (filePath) {
        await applyToolLocation({ [field]: filePath });
      }
    };
    openModalEl("FFmpeg & ffprobe Tools", { kind: "tools", state: toolsModalState }, [
      {
        label: isDownloadingFfmpeg
          ? "Downloading…"
          : caps
            ? "Reinstall FFmpeg…"
            : "Download FFmpeg & ffprobe",
        cls: caps ? "btn" : "btn btn-primary",
        onClick: () => { void startFfmpegDownload(Boolean(caps)); },
      },
      { label: "Select ffmpeg…", cls: "btn", onClick: () => { void pickExecutable("ffmpegPath"); } },
      { label: "Select ffprobe…", cls: "btn", onClick: () => { void pickExecutable("ffprobePath"); } },
      {
        label: "Select tools folder…",
        cls: "btn",
        onClick: async () => {
          const picked = await ctx.dialog.open({ directory: true });
          const dir = Array.isArray(picked) ? picked[0] : picked;
          if (dir) {
            await applyToolLocation({ toolsDir: dir });
          }
        },
      },
      { label: "Use System / Auto", cls: "btn", onClick: () => { void applyToolLocation({ resetToAuto: true }); } },
      {
        label: "Recheck",
        cls: "btn",
        onClick: async () => {
          try {
            await ctx.invoke("recheck_tools");
            await ctx.refreshSnapshot();
            renderToolsModal();
          } catch (err) {
            renderToolsModal(String(err));
          }
        },
      },
      { label: "Done", cls: caps ? "btn btn-primary" : "btn", onClick: closeModal },
    ]);
  }

  function openProfilesModal() {
    const q = ctx.activeQueue();
    const snapshot = ctx.getSnapshot();
    if (!q || !snapshot) return;
    const body: Extract<ModalBody, { kind: "profiles" }> = {
      kind: "profiles",
      profiles: snapshot.profiles,
      save: async (profile) => {
        await ctx.invoke("save_profile_from_queue", { queueId: q.id, name: profile.name, existingProfileId: profile.id });
        await ctx.refreshSnapshot();
        refreshProfiles();
      },
      remove: async (profile) => {
        await ctx.invoke("delete_profile", { profileId: profile.id });
        await ctx.refreshSnapshot();
        refreshProfiles();
      },
    };
    function refreshProfiles() {
      const current = chromeState.modal?.body;
      const snap = ctx.getSnapshot();
      if (current && "kind" in current && current.kind === "profiles" && current.save === body.save && snap) {
        current.profiles = snap.profiles;
      }
    }

    openModalEl("Manage Workflow Profiles", body, [
      {
        label: "Save current as new profile…",
        cls: "btn btn-primary",
        onClick: () => openPromptModal("Save Workflow Profile", "Profile name:", "Overnight archive", async (name) => {
          await ctx.invoke("save_profile_from_queue", { queueId: q.id, name, existingProfileId: null });
          await ctx.refreshSnapshot();
          openProfilesModal();
        }),
      },
      { label: "Close", cls: "btn", onClick: closeModal },
    ]);
  }

  async function openReviewOriginalsModal(queueId: string) {
    let candidates: CleanupCandidate[];
    try {
      candidates = await ctx.invoke<CleanupCandidate[]>("get_cleanup_candidates", { queueId });
    } catch (err) {
      showToast(String(err), "warn");
      return;
    }
    const snapshot = ctx.getSnapshot();
    const qObj = (snapshot?.queues || []).find((x) => x.id === queueId);
    const selectedIds = new Set<string>();
    let isRunning = false;
    let ruleMinPct = qObj && qObj.min_savings_enabled ? Number(qObj.min_savings_pct ?? 5) : 5;
    let ruleMinMb = qObj && qObj.min_savings_enabled ? Number(qObj.min_savings_mb ?? 50) : 50;

    const isRowDeletable = (c: CleanupCandidate) => c.eligible && c.cleanup_outcome !== "trashed" && !ctx.isProtectedSource(c.source_path);
    const isRowRevertable = (c: CleanupCandidate) => c.cleanup_outcome !== "trashed" && c.source_path !== c.output_path;
    const isRowSelectable = (c: CleanupCandidate) => isRowDeletable(c) || isRowRevertable(c);
    const candStats = (c: CleanupCandidate) => {
      const savedBytes = Number(c.input_bytes || 0) - Number(c.output_bytes || 0);
      const savedPct = c.input_bytes > 0 ? (savedBytes / c.input_bytes) * 100 : 0;
      const savedMb = savedBytes / 1048576;
      const passes = savedBytes > 0 && savedPct >= ruleMinPct && savedMb >= ruleMinMb;
      return { savedBytes, savedPct, savedMb, passes };
    };

    let progressState: { title: string; pct: number; detail: string } | null = null;
    const draw = () => {
      const selectableIds = candidates.filter(isRowSelectable).map((c) => c.job_id);
      const winnerIds = candidates.filter((c) => isRowDeletable(c) && candStats(c).passes).map((c) => c.job_id);
      const underIds = candidates.filter((c) => isRowRevertable(c) && !candStats(c).passes).map((c) => c.job_id);

      const selectedCands = candidates.filter((c) => selectedIds.has(c.job_id));
      const selectedDeletable = selectedCands.filter(isRowDeletable);
      const selectedRevertable = selectedCands.filter(isRowRevertable);
      const totalDeleteOrigBytes = selectedDeletable.reduce((acc, c) => acc + c.input_bytes, 0);
      const totalRevertOutBytes = selectedRevertable.reduce((acc, c) => acc + c.output_bytes, 0);
      const nonTrashCount = selectedDeletable.filter((c) => !c.trash_supported).length;

      const actionLabel = nonTrashCount > 0
        ? `Delete ${selectedDeletable.length} Original(s) (${fmtBytes(totalDeleteOrigBytes)}; ${nonTrashCount} perm)`
        : `Trash ${selectedDeletable.length} Original(s) (${fmtBytes(totalDeleteOrigBytes)})`;

      const runWithProgress = async (titlePrefix: string, fn: () => Promise<void>) => {
        if (isRunning) return;
        isRunning = true;
        progressState = { title: titlePrefix, pct: 0, detail: "Preparing…" };
        draw();
        let unlisten: (() => void) | null = null;
        try {
          unlisten = await ctx.event.listen<FileBatchProgress>("review_originals_progress", (ev) => {
            const p = ev.payload;
            if (!p) return;
            const tot = Math.max(1, p.total || selectedIds.size);
            const done = Math.min(tot, p.done || 0);
            const pct = Math.round((done / tot) * 100);
            progressState = {
              title: `${titlePrefix} ${done} / ${tot}… (${p.succeeded || 0} done${p.failed ? `, ${p.failed} failed` : ""})`,
              pct,
              detail: p.current_file ? `Working on ${p.current_file}…` : "",
            };
            const modalBody = chromeState.modal?.body;
            if (modalBody && modalBody.kind === "reviewOriginals") {
              modalBody.state.progress = progressState;
            }
          });
          await fn();
        } catch (err) {
          isRunning = false;
          progressState = null;
          showToast(String(err), "warn");
          draw();
        } finally {
          if (unlisten) unlisten();
        }
      };

      const rows = candidates.map((c) => {
        const prot = ctx.isProtectedSource(c.source_path);
        const canSelect = isRowSelectable(c) && !isRunning;
        const st = candStats(c);
        let statusPrefix = "";
        let statusWarn: string | null = null;
        if (c.cleanup_outcome === "trashed") statusPrefix = "Original Deleted / Trashed";
        else if (prot) statusPrefix = "Protected ★ (revertable)";
        else if (!c.eligible) statusPrefix = c.ineligibility_reason || "Ineligible";
        else if (!c.trash_supported) {
          statusPrefix = `${c.codec_label} · `;
          statusWarn = "Direct delete (no OS Trash)";
        } else {
          statusPrefix = `${c.codec_label} · OS Trash`;
        }
        const savingsKind: "larger" | "pass" | "under" = st.savedBytes <= 0 ? "larger" : st.passes ? "pass" : "under";
        const savingsText = st.savedBytes <= 0
          ? `+${fmtBytes(Math.abs(st.savedBytes))} larger`
          : `-${fmtBytes(st.savedBytes)} (${st.savedPct.toFixed(1)}%)`;
        return {
          jobId: c.job_id,
          sourcePath: c.source_path,
          sizesLabel: `${fmtBytes(c.input_bytes)} → ${fmtBytes(c.output_bytes)}`,
          savingsKind,
          savingsText,
          statusPrefix,
          statusWarn,
          selected: selectedIds.has(c.job_id),
          canSelect,
        };
      });

      openModalEl(
        "Manage Files — Originals & Outputs",
        {
          kind: "reviewOriginals",
          state: {
            isRunning,
            selectableCount: selectableIds.length,
            selectedCount: selectedIds.size,
            winnerCount: winnerIds.length,
            underCount: underIds.length,
            ruleMinPct,
            ruleMinMb,
            progress: progressState,
            rows,
            onSelectAll: () => { selectableIds.forEach((id) => selectedIds.add(id)); draw(); },
            onClearAll: () => { selectedIds.clear(); draw(); },
            onRulePctChange: (val: number) => { ruleMinPct = Math.max(0, Math.min(95, val)); draw(); },
            onRuleMbChange: (val: number) => { ruleMinMb = Math.max(0, val); draw(); },
            onApplyPreset: (pVal: number, mVal: number) => { ruleMinPct = pVal; ruleMinMb = mVal; draw(); },
            onSelectWinners: () => { selectedIds.clear(); winnerIds.forEach((id) => selectedIds.add(id)); draw(); },
            onSelectUnder: () => { selectedIds.clear(); underIds.forEach((id) => selectedIds.add(id)); draw(); },
            onToggleRow: (jobId: string, checked: boolean) => {
              if (checked) selectedIds.add(jobId);
              else selectedIds.delete(jobId);
              draw();
            },
          },
        },
        [
          { label: "Keep remaining & Close", cls: "btn", disabled: isRunning, onClick: closeModal },
          {
            label: `Switch ${selectedRevertable.length} → Keep Original (${fmtBytes(totalRevertOutBytes)})`,
            cls: "btn btn-secondary",
            disabled: isRunning || selectedRevertable.length === 0,
            onClick: () => {
              const passingCount = selectedRevertable.filter((c) => candStats(c).passes).length;
              const paragraphs = [
                {
                  segments: [
                    { text: `Delete ` },
                    { text: `${selectedRevertable.length} encoded output file(s) (${fmtBytes(totalRevertOutBytes)})`, bold: true },
                    { text: ` and keep the original source files instead?` },
                  ],
                },
              ];
              if (passingCount > 0) {
                paragraphs.push({
                  segments: [{ text: `Note: ${passingCount} selected file(s) actually met your savings rule.` }],
                });
              }
              openModalEl("Keep Original & Delete Encoded Output?", { kind: "message", paragraphs }, [
                { label: "Cancel", cls: "btn btn-secondary", onClick: () => void openReviewOriginalsModal(queueId) },
                {
                  label: "Delete Encoded & Keep Original",
                  cls: "btn btn-danger",
                  onClick: async () => {
                    await runWithProgress("Switching back to original", async () => {
                      const res = await ctx.invoke<ReviewResult[]>("revert_jobs_to_original", { jobIds: selectedRevertable.map((c) => c.job_id) });
                      const errs = (res || []).flatMap(([, result]) => "Err" in result ? [result.Err] : []);
                      const okCnt = (res || []).length - errs.length;
                      await ctx.refreshSnapshot();
                      if (errs.length > 0) showToast(`Reverted ${okCnt}/${res.length}: ${errs[0]}`, "warn");
                      else showToast(`Kept original & removed ${okCnt} encoded output(s).`, "success");
                      void openReviewOriginalsModal(queueId);
                    });
                  },
                },
              ]);
            },
          },
          {
            label: actionLabel,
            cls: "btn btn-danger",
            disabled: isRunning || selectedDeletable.length === 0,
            onClick: async () => {
              const runDelete = async () => {
                await runWithProgress("Deleting originals", async () => {
                  const res = await ctx.invoke<ReviewResult[]>("trash_selected_originals", {
                    jobIds: selectedDeletable.map((c) => c.job_id),
                    allowPermanentDelete: nonTrashCount > 0,
                  });
                  const errs = (res || []).flatMap(([, result]) => "Err" in result ? [result.Err] : []);
                  const okCnt = (res || []).length - errs.length;
                  await ctx.refreshSnapshot();
                  if (errs.length > 0) showToast(`Deleted ${okCnt}/${res.length} original(s): ${errs[0]}`, "warn");
                  else showToast(`Deleted ${okCnt} verified original(s).`, "success");
                  void openReviewOriginalsModal(queueId);
                });
              };
              if (nonTrashCount > 0) {
                openModalEl(
                  "Permanently Delete Original(s)?",
                  {
                    kind: "message",
                    paragraphs: [
                      {
                        segments: [
                          { text: `${nonTrashCount} selected original(s) are on a network or non-Trash volume and will be ` },
                          { text: "PERMANENTLY deleted", bold: true },
                          { text: " after verifying the encoded outputs. Continue?" },
                        ],
                      },
                    ],
                  },
                  [
                    { label: "Cancel", cls: "btn btn-secondary", onClick: () => void openReviewOriginalsModal(queueId) },
                    { label: "Delete Permanently", cls: "btn btn-danger", onClick: runDelete },
                  ],
                );
                return;
              }
              await runDelete();
            },
          },
        ],
        { wide: true }
      );
    };
    draw();
  }

  function renderPreflightBox(report: PreflightReport | null, q: QueueTab | null) {
    if (!q) {
      chromeState.preflight = null;
      return;
    }
    if (!report) {
      chromeState.preflight = {
        queueId: q.id,
        tone: "pending",
        badgeText: "Preflight pending",
        sampleText: "Add files to preview resolved paths",
      };
      return;
    }
    if (!report.ok || (report.blocking_errors && report.blocking_errors.length > 0)) {
      const errMsg = report.regex_error || report.blocking_errors[0] || "Fix destination settings";
      chromeState.preflight = {
        queueId: q.id,
        tone: "err",
        badgeText: `${report.blocking_errors.length} preflight error(s)`,
        sampleText: errMsg,
        sampleTitle: errMsg,
      };
      return;
    }
    const first = report.previews && report.previews[0];
    const hasWarnings = Boolean(report.warnings && report.warnings.length > 0);
    const tone = hasWarnings ? "warn" : "ok";
    const badgeText = hasWarnings
      ? (first?.fs_type ? `Ready · ${first.fs_type.toUpperCase()} (safe fallback)` : "Preflight warnings")
      : (first?.fs_type ? `Ready · ${first.fs_type.toUpperCase()}` : "Preflight OK");
    const sampleText = first
      ? `→ ${first.destination_path}`
      : (q.output_config?.mode === "replace_original" ? "Will replace originals in source folder" : "No waiting files in tab");
    chromeState.preflight = {
      queueId: q.id,
      tone,
      badgeText,
      sampleText,
      sampleTitle: first ? first.destination_path : undefined,
    };
  }

  function schedulePreflightPreview(q: QueueTab | null, overrideCfg?: OutputConfig | null) {
    if (!q || q.tab_type !== "encode") {
      if (!q) chromeState.preflight = null;
      return;
    }
    const snapshot = ctx.getSnapshot();
    const cfg = overrideCfg || q.output_config || defaultOutputConfig();
    const jobsCount = (snapshot?.jobs || []).filter((j) => j.queue_id === q.id && !["completed", "below_savings_target"].includes(j.status)).length;
    const key = JSON.stringify([q.id, q.destination_root || "", q.recipe?.container, q.recipe?.codec, q.recipe?.crf, q.cleanup_policy, cfg, jobsCount, snapshot?.jobs_revision ?? 0]);
    const lastReport = ctx.getLastPreflightReport();
    if (key === ctx.getLastPreflightKey() && lastReport) {
      renderPreflightBox(lastReport, q);
      return;
    }
    const existingTimer = ctx.getPreflightTimer();
    if (existingTimer !== null) clearTimeout(existingTimer);
    const seq = ++preflightSeq;
    const targetQueueId = q.id;
    ctx.setPreflightTimer(setTimeout(async () => {
      if (seq !== preflightSeq || ctx.activeQueue()?.id !== targetQueueId) return;
      try {
        const rep = await ctx.invoke<PreflightReport>("check_queue_preflight", {
          queueId: targetQueueId,
          outputConfigOverride: cfg,
          destinationRootOverride: q.destination_root || null,
        });
        if (seq !== preflightSeq || ctx.activeQueue()?.id !== targetQueueId) return;
        ctx.setLastPreflightKey(key);
        ctx.setLastPreflightReport(rep);
        renderPreflightBox(rep, q);
      } catch (err) {
        if (seq !== preflightSeq || ctx.activeQueue()?.id !== targetQueueId) return;
        const errRep: PreflightReport = { ok: false, regex_error: String(err), blocking_errors: [String(err)], warnings: [], previews: [] };
        ctx.setLastPreflightReport(errRep);
        renderPreflightBox(errRep, q);
      }
    }, 180));
  }

  async function openPreflightPreviewModal(q: QueueTab | null) {
    if (!q) return;
    const rep = await ctx.invoke<PreflightReport>("check_queue_preflight", {
      queueId: q.id,
      outputConfigOverride: q.output_config || defaultOutputConfig(),
      destinationRootOverride: q.destination_root || null,
    });
    openModalEl(
      "Preflight & Output Path Preview",
      {
        kind: "preflight",
        state: {
          blockingErrors: rep.blocking_errors || [],
          warnings: rep.warnings || [],
          previews: (rep.previews || []).map((p) => ({
            sourcePath: p.source_path,
            destinationPath: p.destination_path,
            fsLabel: `${p.fs_type ? p.fs_type.toUpperCase() : "—"}${p.atomic_no_replace_supported === false ? " (safe fallback)" : ""}`,
            error: p.error || null,
            targetExists: Boolean(p.target_exists),
            isReplace: q.output_config?.mode === "replace_original",
          })),
          onReloadFfprobe: () => {
            closeModal();
            void ctx.reloadFfprobeData({ queueId: q.id });
          },
        },
      },
      [
        { label: "Reload ffprobe data", cls: "btn btn-secondary", onClick: () => { closeModal(); void ctx.reloadFfprobeData({ queueId: q.id }); } },
        { label: "Close", cls: "btn btn-primary", onClick: closeModal },
      ],
      { wide: true }
    );
  }

  async function openResolveStagedModal(jobId: string) {
    let info: StagedOutputInfo;
    try {
      info = await ctx.invoke<StagedOutputInfo>("get_staged_output_info", { jobId });
    } catch (err) {
      showToast(String(err), "warn");
      return;
    }

    const isConfirmSideBySide = info.error_stage === "confirm_replace" && !info.staged_exists && info.target_exists;
    const capTxt = info.capabilities
      ? `${info.capabilities.fs_type.toUpperCase()} · ${info.capabilities.mount_point}${info.capabilities.supports_atomic_no_replace ? " · Atomic move" : " · Fault-tolerant fallback"}${info.capabilities.supports_trash ? " · Trash OK" : " · No OS Trash"}`
      : "Unknown destination filesystem";

    openModalEl(
      "Resolve Encoded Output",
      {
        kind: "resolveStaged",
        state: {
          errorMessage: info.error_message || "Output waiting for your decision.",
          sourcePath: info.source_path,
          sourceExists: Boolean(info.source_exists),
          destinationPath: info.destination_path,
          targetExists: Boolean(info.target_exists),
          stagedPath: info.staged_path || null,
          stagedExists: Boolean(info.staged_exists),
          stagedBytesLabel: fmtBytes(info.staged_bytes),
          capTxt,
          isConfirmSideBySide,
          onCompare: () => { void ctx.openStagedCompareModal(info); },
          onOpenStaged: () => { void ctx.invoke("reveal_staged_file", { jobId }).catch((e) => showToast(String(e), "warn")); },
          onOpenDest: () => { void ctx.invoke("reveal_folder", { path: info.destination_path }).catch((e) => showToast(String(e), "warn")); },
          onOpenSrc: () => { void ctx.invoke("reveal_folder", { path: info.source_path }).catch((e) => showToast(String(e), "warn")); },
          onAction: async (action: string, keepBackup: boolean, pickSavePath: boolean) => {
            let targetPath: string | null = null;
            if (pickSavePath) {
              const picked = await ctx.dialog.save({ defaultPath: info.destination_path });
              if (!picked) return;
              targetPath = picked;
            }
            try {
              await ctx.invoke("resolve_staged_publish", {
                jobId,
                action,
                targetPath,
                keepOriginalBackup: keepBackup,
              });
              closeModal();
              showToast("Updated output resolution.", "success");
            } catch (err) {
              showToast(String(err), "warn");
            }
          },
        },
      },
      [{ label: "Close", cls: "btn", onClick: closeModal }]
    );
  }

  function openBatchResolveModal(jobIds: string[]) {
    const snapshot = ctx.getSnapshot();
    const all = snapshot?.jobs || [];
    const jobs = (jobIds || []).map((id) => all.find((j) => j.id === id)).filter((j): j is JobRecord => Boolean(j));
    if (!jobs.length) {
      showToast("No recoverable jobs selected.", "info");
      return;
    }

    const totalIn = jobs.reduce((a, b) => a + (b.input_bytes || 0), 0);
    const totalOut = jobs.reduce((a, b) => a + knownJobOutputBytes(b), 0);
    const withStagedCount = jobs.filter((j) => Boolean(j.staged_path)).length;
    const distinctErrs = Array.from(new Set(jobs.map((j) => (j.error_message || "").trim()).filter(Boolean)));
    const q = ctx.activeQueue();

    const batchState = {
      jobCount: jobs.length,
      summarySizesLabel: `${fmtBytes(totalIn)} input${totalOut > 0 ? ` → ${fmtBytes(totalOut)} encoded (${fmtRatio(totalIn, totalOut)})` : ""}`,
      withStagedCount,
      issueSummary: distinctErrs.length === 1
        ? distinctErrs[0]
        : (distinctErrs.length > 1 ? `${distinctErrs.length} different issues across selection.` : null),
      singleIssue: distinctErrs.length === 1,
      initialTemplate: q?.output_config?.path_template || "",
      initialRegexFind: q?.output_config?.regex_find || "",
      initialRegexReplace: q?.output_config?.regex_replace || "",
      running: false,
      progress: null as { title: string; pct: number; detail: string } | null,
      onPickDir: async () => {
        const dir = await ctx.dialog.open({ directory: true });
        return Array.isArray(dir) ? (dir[0] || null) : (dir || null);
      },
      onRunBatch: async (params: {
        action: string;
        targetDir: string | null;
        pathTemplate: string | null;
        regexFind: string | null;
        regexReplace: string | null;
        keepOriginalBackup: boolean;
      }) => {
        if (batchState.running) return;
        batchState.running = true;
        batchState.progress = { title: "Starting batch resolve…", pct: 0, detail: "Preparing…" };
        openModalEl(`Batch Resolve ${jobs.length} Files`, { kind: "batchResolve", state: batchState }, [
          { label: "Close", cls: "btn", disabled: true, onClick: closeModal },
        ]);

        let unlisten: (() => void) | null = null;
        try {
          unlisten = await ctx.event.listen<FileBatchProgress>("batch_resolve_progress", (ev) => {
            const p = ev.payload;
            if (!p) return;
            const tot = Math.max(1, p.total || jobs.length);
            const done = Math.min(tot, p.done || 0);
            const pct = Math.round((done / tot) * 100);
            const prog = {
              title: `Resolved ${done} / ${tot}… (${p.succeeded || 0} ok${p.failed ? `, ${p.failed} failed` : ""})`,
              pct,
              detail: p.current_file ? `${p.phase || "Working"}: ${p.current_file}` : "",
            };
            batchState.progress = prog;
            const mb = chromeState.modal?.body;
            if (mb && mb.kind === "batchResolve") mb.state.progress = prog;
          });

          const res = await ctx.invoke<BatchResolveResult>("batch_resolve_staged_publish", {
            jobIds: jobs.map((x) => x.id),
            action: params.action,
            targetDir: params.targetDir,
            pathTemplate: params.pathTemplate,
            regexFind: params.regexFind,
            regexReplace: params.regexReplace,
            keepOriginalBackup: params.keepOriginalBackup,
          });
          jobs.forEach((x) => ctx.queueCheckedIds.delete(x.id));
          closeModal();
          if (res.failed === 0) {
            showToast(`Batch resolved all ${res.succeeded} file(s).`, "success");
          } else {
            const firstErr = (res.results || []).find((r) => !r.ok)?.error || "Some items failed";
            showToast(`Resolved ${res.succeeded}/${res.total} file(s) (${res.failed} failed: ${firstErr}).`, "warn");
          }
        } catch (err) {
          showToast(String(err), "warn");
          batchState.running = false;
          batchState.progress = null;
          openModalEl(`Batch Resolve ${jobs.length} Files`, { kind: "batchResolve", state: batchState }, [
            { label: "Close", cls: "btn", onClick: closeModal },
          ]);
        } finally {
          if (unlisten) unlisten();
          batchState.running = false;
        }
      },
    };

    openModalEl(`Batch Resolve ${jobs.length} Files`, { kind: "batchResolve", state: batchState }, [
      { label: "Close", cls: "btn", onClick: closeModal },
    ]);
  }

  function openTrashReviewModal(plan: TrashPreviewPlan, onConfirm: () => Promise<void>) {
    const buttons: ModalButton[] = [{ label: "Cancel", cls: "btn", onClick: closeModal }];
    if (plan.eligible_count > 0) {
      buttons.push({
        label: `Move ${plan.eligible_count} (${fmtBytes(plan.total_bytes)}) to OS Trash`,
        cls: "btn btn-danger",
        onClick: async () => {
          const body = chromeState.modal?.body;
          if (!body || !("kind" in body) || body.kind !== "trashPlan" || body.plan.plan_id !== plan.plan_id) return;
          closeModal();
          await onConfirm();
        },
      });
    }
    openModalEl("Review Files Before Moving to OS Trash", { kind: "trashPlan", plan }, buttons);
  }

  async function requeueJobsWithCurrentSetup(q: QueueTab, jobIds: string[]) {
    if (!jobIds.length) return;
    try {
      const resp = await ctx.invoke<StartQueueResponse>("enqueue_jobs", {
        queueId: q.id,
        jobIds,
        startNow: true,
        consentConfirmed: null,
      });
      if (resp && resp.requires_cleanup_consent) {
        ctx.openEnqueueConsentModal(q, resp, jobIds);
      } else {
        jobIds.forEach((id) => {
          ctx.checkedJobIds.delete(id);
          ctx.queueCheckedIds.delete(id);
        });
        showToast(
          `Added ${jobIds.length} video${jobIds.length === 1 ? "" : "s"} to the Encode Queue with current setup.`,
          "success"
        );
      }
    } catch (err) {
      showToast(String(err), "warn");
    }
  }

  async function releaseActiveVideoHandles() {
    let releasedAny = false;
    document.querySelectorAll("video").forEach((v) => {
      if (v instanceof HTMLVideoElement) {
        try {
          v.pause();
          if (v.getAttribute("src") || v.src) {
            v.removeAttribute("src");
            v.load();
            releasedAny = true;
          }
        } catch {
          // ignore media element cleanup error
        }
      }
    });
    if (releasedAny) {
      await new Promise((r) => setTimeout(r, 40));
    }
  }

  function confirmAndDeleteJobOutputs(jobs: JobRecord[], heading = "Delete Encoded Output") {
    const targets = jobs.filter(jobHasDeletableOutput);
    if (!targets.length) {
      showToast("No separate encoded output files found to delete.", "info");
      return;
    }
    const totalBytes = targets.reduce((acc, j) => acc + deletableOutputBytes(j), 0);
    const body: ModalBody = {
      kind: "message",
      paragraphs: [
        {
          compact: true,
          segments: [
            { text: "Remove " },
            { text: String(targets.length), bold: true },
            { text: ` unused encoded output file${targets.length === 1 ? "" : "s"}${totalBytes > 0 ? ` (${fmtBytes(totalBytes)})` : ""} from disk? Your original or replaced video files will remain untouched.` },
          ],
        },
        {
          muted: true,
          segments: [
            { text: "Move to Trash", bold: true },
            { text: " is recoverable. " },
            { text: "Delete Permanently", bold: true },
            { text: " immediately frees disk space (and works on network/external volumes without Trash)." },
          ],
        },
      ],
    };
    const runDelete = async (moveToTrash: boolean) => {
      closeModal();
      try {
        await releaseActiveVideoHandles();
        const res = await ctx.invoke<ReviewResult[]>("delete_job_outputs", {
          jobIds: targets.map((j) => j.id),
          moveToTrash,
        });
        const errs = (res || []).flatMap(([, r]) => "Err" in r ? [r.Err] : []);
        const okCnt = (res || []).length - errs.length;
        if (errs.length > 0) {
          showToast(`Deleted ${okCnt}/${targets.length}: ${errs[0]}`, "warn");
        } else {
          showToast(
            moveToTrash
              ? `Moved ${okCnt} encoded output${okCnt === 1 ? "" : "s"} to Trash.`
              : `Permanently deleted ${okCnt} encoded output${okCnt === 1 ? "" : "s"}.`,
            "success"
          );
        }
      } catch (err) {
        showToast(String(err), "warn");
      }
    };
    openModalEl(heading, body, [
      { label: "Cancel", cls: "btn", onClick: closeModal },
      { label: "Delete Permanently", cls: "btn btn-danger", onClick: () => { void runDelete(false); } },
      { label: "Move to Trash", cls: "btn btn-primary", onClick: () => { void runDelete(true); } },
    ]);
  }

  function openRenameSourceVideoModal(job: JobRecord) {
    if (!job.source_path || job.source_path.startsWith("mock://")) {
      showToast("Cannot rename mock preview items.", "warn");
      return;
    }
    if (["probing", "encoding", "verifying", "publishing"].includes(job.status)) {
      showToast("Cannot rename a video while it is actively processing.", "warn");
      return;
    }
    const currentName = jobFileName(job);
    openPromptModal(
      "Rename Video on Disk",
      `New filename (current: ${currentName} — extension preserved if omitted):`,
      currentName,
      async (value: string) => {
        const trimmed = value.trim();
        if (!trimmed || trimmed === currentName) return;
        await releaseActiveVideoHandles();
        const updated = await ctx.invoke<JobRecord>("rename_job_source", {
          jobId: job.id,
          newFilename: trimmed,
        });
        showToast(`Renamed video to "${jobFileName(updated)}".`, "success");
        await ctx.refreshSnapshot();
      },
    );
  }

  function confirmAndDeleteJobSources(jobs: JobRecord[]) {
    const seen = new Set<string>();
    const targets: JobRecord[] = [];
    let skippedActive = 0;
    for (const j of jobs) {
      if (!j || seen.has(j.id)) continue;
      seen.add(j.id);
      if (!j.source_path || j.source_path.startsWith("mock://")) continue;
      if (["probing", "encoding", "verifying", "publishing"].includes(j.status)) {
        skippedActive++;
        continue;
      }
      targets.push(j);
    }
    if (!targets.length) {
      showToast(
        skippedActive > 0
          ? "Cannot delete a video while it is actively processing."
          : "No deletable source video selected.",
        "warn",
      );
      return;
    }
    const totalBytes = targets.reduce((acc, j) => acc + Number(j.input_bytes || 0), 0);
    const label =
      targets.length === 1
        ? `"${jobFileName(targets[0])}"`
        : `${targets.length} source videos`;
    const body: ModalBody = {
      kind: "message",
      paragraphs: [
        {
          compact: true,
          segments: [
            { text: "Delete " },
            { text: label, bold: true },
            { text: `${totalBytes > 0 ? ` (${fmtBytes(totalBytes)})` : ""} from disk?` },
          ],
        },
        {
          muted: true,
          segments: [
            { text: "Move to Trash", bold: true },
            { text: " is recoverable. " },
            { text: "Delete Permanently", bold: true },
            { text: " immediately frees disk space and cannot be undone. Protected files and active encodes are skipped." },
          ],
        },
      ],
    };
    let busy = false;
    const runDelete = async (permanent: boolean) => {
      if (busy) return;
      busy = true;
      closeModal();
      const deleteSet = new Set(targets.map((t) => t.id));
      const currentList = ctx.activeQueueJobs();
      const selectedJobId = ctx.getSelectedJobId();
      let nextSelectId: string | null = null;
      if (selectedJobId && deleteSet.has(selectedJobId)) {
        const anchorIdx = currentList.findIndex((j) => j.id === selectedJobId);
        if (anchorIdx >= 0) {
          for (let i = anchorIdx + 1; i < currentList.length; i++) {
            if (!deleteSet.has(currentList[i].id)) {
              nextSelectId = currentList[i].id;
              break;
            }
          }
          if (!nextSelectId) {
            for (let i = anchorIdx - 1; i >= 0; i--) {
              if (!deleteSet.has(currentList[i].id)) {
                nextSelectId = currentList[i].id;
                break;
              }
            }
          }
        }
      }
      try {
        await releaseActiveVideoHandles();
        const res = await ctx.invoke<ReviewResult[]>("delete_job_sources", {
          jobIds: targets.map((j) => j.id),
          permanent,
        });
        const okIds = new Set<string>();
        const errs: string[] = [];
        for (const [jid, outcome] of res || []) {
          if ("Ok" in outcome) okIds.add(jid);
          else errs.push(outcome.Err);
        }
        for (const id of okIds) {
          ctx.checkedJobIds.delete(id);
          ctx.queueCheckedIds.delete(id);
        }
        const curSel = ctx.getSelectedJobId();
        if (curSel && okIds.has(curSel)) {
          ctx.setSelectedJobId(nextSelectId);
        }
        if (errs.length > 0) {
          showToast(`Deleted ${okIds.size}/${targets.length}: ${errs[0]}`, "warn");
        } else {
          showToast(
            permanent
              ? `Permanently deleted ${okIds.size} video${okIds.size === 1 ? "" : "s"}.`
              : `Moved ${okIds.size} video${okIds.size === 1 ? "" : "s"} to Trash.`,
            "success",
          );
        }
        await ctx.refreshSnapshot();
      } catch (err) {
        showToast(String(err), "warn");
      }
    };
    openModalEl(
      targets.length === 1 ? "Delete Source Video?" : `Delete ${targets.length} Source Videos?`,
      body,
      [
        { label: "Cancel", cls: "btn", onClick: closeModal },
        { label: "Delete Permanently", cls: "btn btn-danger", onClick: () => { void runDelete(true); } },
        { label: "Move to Trash", cls: "btn btn-primary", onClick: () => { void runDelete(false); } },
      ],
    );
  }

  async function confirmAndDequeueJobs(jobs: JobRecord[], onAfter?: (removedCount: number) => void) {
    if (!jobs.length) return;
    const ids = jobs.map((j) => j.id);
    const withOutputs = jobs.filter(jobHasDeletableOutput);
    const runDequeue = async (deleteOutputs: boolean | null) => {
      try {
        if (deleteOutputs !== null) await releaseActiveVideoHandles();
        await ctx.invoke("dequeue_jobs", { jobIds: ids, deleteOutputs });
        ids.forEach((id) => ctx.queueCheckedIds.delete(id));
        if (deleteOutputs === true) {
          showToast(`Removed ${ids.length} item(s) from Queue and moved ${withOutputs.length} unused output(s) to Trash.`, "success");
        } else if (deleteOutputs === false) {
          showToast(`Removed ${ids.length} item(s) from Queue and permanently deleted ${withOutputs.length} unused output(s).`, "success");
        } else {
          showToast(`Removed ${ids.length} item(s) from Queue (files kept on disk).`, "info");
        }
        onAfter?.(ids.length);
      } catch (err) {
        showToast(String(err), "warn");
      }
    };
    if (!withOutputs.length) {
      await runDequeue(null);
      return;
    }
    const totalBytes = withOutputs.reduce((acc, j) => acc + deletableOutputBytes(j), 0);
    const body: ModalBody = {
      kind: "message",
      paragraphs: [
        {
          compact: true,
          segments: [
            { text: String(withOutputs.length), bold: true },
            { text: ` of the ${ids.length} item${ids.length === 1 ? "" : "s"} you are removing still ${withOutputs.length === 1 ? "has" : "have"} an unused encoded or partial output file on disk${totalBytes > 0 ? ` (${fmtBytes(totalBytes)})` : ""}.` },
          ],
        },
        {
          muted: true,
          segments: [{ text: "Choose whether to also clean up those output files or keep them on disk." }],
        },
      ],
    };
    openModalEl("Remove from Queue", body, [
      { label: "Cancel", cls: "btn", onClick: closeModal },
      { label: "Keep Files (Queue Only)", cls: "btn btn-secondary", onClick: () => { closeModal(); void runDequeue(null); } },
      { label: "Delete Permanently", cls: "btn btn-danger", onClick: () => { closeModal(); void runDequeue(false); } },
      { label: "Move Outputs to Trash", cls: "btn btn-primary", onClick: () => { closeModal(); void runDequeue(true); } },
    ]);
  }

  async function executeReplaceOriginalWithCompletedJob(
    job: JobRecord,
    srcName: string,
    destName: string,
    permanentDelete: boolean,
  ) {
    try {
      await releaseActiveVideoHandles();
      await ctx.invoke("replace_original_with_completed_output", {
        jobId: job.id,
        permanentDelete,
        keepBackup: false,
      });
      ctx.bumpJobPoster(job.id);
      ctx.setEncodeRowsCache(null);
      ctx.bgBuffersByQueue.delete(job.queue_id);
      await ctx.refreshSnapshot();
      showToast(
        permanentDelete
          ? `Replaced original "${srcName}" with "${destName}" (original permanently deleted).`
          : `Replaced original "${srcName}" with "${destName}" (original moved to Trash).`,
        "success",
      );
    } catch (err) {
      showToast(String(err), "warn");
    }
  }

  async function replaceOriginalWithCompletedJob(job: JobRecord) {
    if (getReplaceInFlightState(job, Array.from(replacingJobIds), Array.from(replacingSourcePaths)).anyReplacing) return;
    setReplaceJobInFlight(job, true);
    let waitingForConfirmation = false;
    try {
    const srcName = job.source_path.split(/[\\/]/).pop() || jobFileName(job);
    const destName = job.destination_path.split(/[\\/]/).pop() || job.destination_path;
    const isLarger = isJobOutputLargerThanOriginal(job);

    let trashSupported = true;
    let capabilitiesKnown = false;
    let trashNote: string | null = null;
    try {
      const caps = await ctx.invoke<{ supports_trash: boolean; trash_note?: string | null }>(
        "get_replace_original_capabilities",
        { jobId: job.id },
      );
      trashSupported = Boolean(caps?.supports_trash);
      capabilitiesKnown = true;
      if (!trashSupported) {
        const note = caps?.trash_note?.trim();
        trashNote = note || "OS Trash is unavailable on this volume — permanent delete is always on.";
      }
    } catch {
      trashSupported = false;
      trashNote = "Could not verify OS Trash support — confirm before replacing the original.";
    }

    const defaultPerm = !trashSupported || settingsView.replaceOriginalPermanentDelete;
    const skipConfirmByPreference = isLarger
      ? (!settingsView.confirmReplaceLarger || settingsView.confirmReplaceLargerSessionMuted)
      : (!settingsView.confirmReplaceOriginal || settingsView.confirmReplaceOriginalSessionMuted);
    const skipConfirm = capabilitiesKnown && trashSupported && !defaultPerm && skipConfirmByPreference;

    if (skipConfirm) {
      await executeReplaceOriginalWithCompletedJob(job, srcName, destName, defaultPerm);
      return;
    }

    const outBytes = knownJobOutputBytes(job);
    const hasSizes = job.input_bytes > 0 && outBytes > 0;
    const pctLarger = hasSizes && outBytes > job.input_bytes
      ? Math.round(((outBytes - job.input_bytes) / job.input_bytes) * 100)
      : 0;
    const diffBytes = Math.max(0, outBytes - job.input_bytes);
    const savedBytes = Math.max(0, job.input_bytes - outBytes);
    const savedPct = hasSizes && job.input_bytes > outBytes
      ? Math.round((savedBytes / job.input_bytes) * 100)
      : 0;

    let submitting = false;
    const rlState = {
      isLarger,
      hasSizes,
      srcName,
      destName,
      inputBytesLabel: fmtBytes(job.input_bytes),
      outputBytesLabel: fmtBytes(outBytes),
      pctLarger,
      diffBytesLabel: fmtBytes(diffBytes),
      savedPct,
      savedBytesLabel: fmtBytes(savedBytes),
      permanentDelete: defaultPerm,
      trashSupported,
      trashNote,
      dontAskAgain: false,
      scope: "session" as "session" | "forever",
    };

    openModalEl(
      isLarger ? "Replace with larger output?" : "Replace Original File?",
      { kind: "replaceLarger", state: rlState },
      [
        { label: "Cancel", cls: "btn btn-secondary", onClick: () => { setReplaceJobInFlight(job, false); closeModal(); } },
        {
          label: isLarger ? "Replace Anyway" : "Replace Original",
          getLabel: () => {
            const b = chromeState.modal?.body;
            const perm = b && "kind" in b && b.kind === "replaceLarger"
              ? (!b.state.trashSupported || b.state.permanentDelete)
              : defaultPerm;
            if (isLarger) {
              return perm ? "Replace Anyway & Delete Permanently" : "Replace Anyway & Move to Trash";
            }
            return perm ? "Replace & Delete Permanently" : "Replace & Move to Trash";
          },
          getCls: () => {
            const b = chromeState.modal?.body;
            const perm = b && "kind" in b && b.kind === "replaceLarger"
              ? (!b.state.trashSupported || b.state.permanentDelete)
              : defaultPerm;
            if (perm) return "btn btn-danger";
            return isLarger ? "btn btn-warn" : "btn btn-primary";
          },
          cls: isLarger ? "btn btn-warn" : "btn btn-primary",
          onClick: async () => {
            if (submitting) return;
            submitting = true;
            try {
              const effectivePerm = !rlState.trashSupported || rlState.permanentDelete;
              if (rlState.trashSupported && rlState.permanentDelete !== settingsView.replaceOriginalPermanentDelete) {
                emitAppEvent("ms-settings-replace-permanent-delete", { enabled: rlState.permanentDelete });
              }
              if (rlState.dontAskAgain) {
                const evName = isLarger
                  ? "ms-settings-confirm-replace-larger"
                  : "ms-settings-confirm-replace-original";
                if (rlState.scope === "forever") {
                  emitAppEvent(evName, { enabled: false, sessionMuted: false });
                } else {
                  emitAppEvent(evName, { sessionMuted: true });
                }
              }
              closeModal();
              await executeReplaceOriginalWithCompletedJob(job, srcName, destName, effectivePerm);
            } finally {
              setReplaceJobInFlight(job, false);
            }
          },
        },
      ],
      { onClose: () => setReplaceJobInFlight(job, false) },
    );
    waitingForConfirmation = true;
    } catch (err) {
      showToast(String(err), "warn");
    } finally {
      if (!waitingForConfirmation) setReplaceJobInFlight(job, false);
    }
  }

  return {
    openModalEl,
    closeModal,
    openPromptModal,
    openToolsModal,
    renderToolsModal,
    openProfilesModal,
    openReviewOriginalsModal,
    renderPreflightBox,
    schedulePreflightPreview,
    openPreflightPreviewModal,
    openResolveStagedModal,
    openBatchResolveModal,
    openTrashReviewModal,
    requeueJobsWithCurrentSetup,
    releaseActiveVideoHandles,
    confirmAndDeleteJobOutputs,
    openRenameSourceVideoModal,
    confirmAndDeleteJobSources,
    confirmAndDequeueJobs,
    replaceOriginalWithCompletedJob,
  };
}
