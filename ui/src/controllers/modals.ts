import { dequeueWithProgress, newFileRequestId, withFileVerification } from "./output-removal";
import { reportEnqueue, withQueueLaunch } from "./enqueue-result";
import type {
  JobRecord,
  OutputConfig,
  PreflightReport,
  QueueTab,
} from "../app-domain";
import { chromeState, showToast, type ModalBody, type ModalButton, type ModalMessageParagraph } from "../chrome/chrome.svelte";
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
import { resourceReport, settingsView, updateSettingsView, type ResourceCatalogStatus, type ResourceDownloadOutcome } from "../settings-view.svelte";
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
  requeueJobsWithCurrentSetup: (q: QueueTab, jobIds: string[], startNow?: boolean) => Promise<void>;
  releaseActiveVideoHandles: () => Promise<void>;
  confirmAndDeleteJobOutputs: (jobs: JobRecord[], heading?: string) => void;
  openRenameSourceVideoModal: (job: JobRecord) => void;
  confirmAndDeleteJobSources: (jobs: JobRecord[]) => void;
  confirmAndDequeueJobs: (jobs: JobRecord[], onAfter?: (removedCount: number) => void) => Promise<void>;
  replaceOriginalWithCompletedJob: (job: JobRecord) => Promise<void>;
}

export function createModalsController(ctx: AppContext): ModalsController {
  let wantedPreflight = "";
  let checkingPreflight = "";
  let queuedPreflight: (() => void) | null = null;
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

  let nextModalSessionId = 1;

  function openModalEl(title: string, bodyEl: ModalBody, buttons: readonly ModalButton[], opts: { wide?: boolean; onClose?: () => void; preserveSession?: boolean } = {}) {
    const wide = Boolean(opts.wide);
    const sessionId = opts.preserveSession && chromeState.modal ? chromeState.modal.sessionId : nextModalSessionId++;
    chromeState.modalExpanded = Boolean(wide && chromeState.modal?.wide && chromeState.modalExpanded);
    chromeState.modal = { sessionId, title, body: bodyEl, buttons, wide, close: () => { opts.onClose?.(); closeModal(); } };
  }

  function closeModal() {
    if (chromeState.modal?.removalProgress) return;
    const body = chromeState.modal?.body;
    if (body?.kind === "forward" && body.state.submitting) {
      body.state.onStop();
      return;
    }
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

  function renderToolsModal(toolsError?: string, downloadError?: string | null) {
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
      downloadError: !toolsError && !isDownloadingFfmpeg ? (downloadError || null) : null,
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
        const outcome = await ctx.invoke<ResourceDownloadOutcome>("download_resource", {
          resourceId: "ffmpeg",
          force,
        });
        updateSettingsView(resourceReport(outcome, force));
      } catch (err) {
        updateSettingsView({
          resourceDownloadingId: null,
          resourceDownloadProgress: null,
          resourceDownloadError: String(err),
        });
      }
      // A background completion must not reopen Tools over another dialog.
      const failure = settingsView.resourceDownloadError;
      if (chromeState.modal?.body.kind === "tools") renderToolsModal(undefined, failure);
      else if (failure) showToast(failure, "warn");
      if (!failure) {
        try {
          await ctx.refreshSnapshot();
          if (chromeState.modal?.body.kind === "tools") renderToolsModal();
        } catch (err) {
          const reason = `Could not refresh installed tools: ${String(err)}`;
          if (chromeState.modal?.body.kind === "tools") renderToolsModal(reason);
          else showToast(reason, "warn");
        }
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
    ], { preserveSession: chromeState.modal?.body.kind === "tools" });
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
    let reviewSessionId: number | undefined;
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

      const runWithProgress = async (titlePrefix: string, fn: (requestId: string) => Promise<void>) => {
        if (isRunning) return;
        isRunning = true;
        progressState = { title: titlePrefix, pct: 0, detail: "Preparing…" };
        draw();
        const requestId = newFileRequestId();
        const session = chromeState.modal;
        let unlisten: (() => void) | null = null;
        let active = true;
        try {
          unlisten = await ctx.event.listen<[string, FileBatchProgress]>("review_originals_progress", (ev) => {
            if (!active || chromeState.modal !== session || ev.payload[0] !== requestId) return;
            const p = ev.payload[1];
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
          if (chromeState.modal !== session) return;
          await fn(requestId);
        } catch (err) {
          isRunning = false;
          progressState = null;
          showToast(String(err), "warn");
          draw();
        } finally {
          active = false;
          try { unlisten?.(); } catch { /* already detached */ }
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
                    await runWithProgress("Switching back to original", async (requestId) => {
                      const targetIds = selectedRevertable.map((c) => c.job_id);
                      const fileMap = new Map(selectedRevertable.map((c) => [c.job_id, c.source_path.split(/[\\/]/).pop() || c.source_path]));
                      const res = await withFileVerification(ctx, targetIds, progressRequestId =>
                        ctx.invoke<ReviewResult[]>("revert_jobs_to_original", { jobIds: targetIds, progressRequestId }),
                        { requestId, modal: chromeState.modal });
                      await handleBatchReviewOutcome(res, {
                        actionLabel: "Delete outputs anyway",
                        consequenceText: "Delete encoded output(s) and keep original source file(s).",
                        danger: true,
                        fileNameForId: (id) => fileMap.get(id) || id,
                        invokeBatch: (jobIds, reviewTokens) =>
                          withFileVerification(ctx, jobIds, progressRequestId =>
                            ctx.invoke<ReviewResult[]>("revert_jobs_to_original", { jobIds, reviewTokens, progressRequestId }),
                            { label: "Reverting to original" }),
                        onComplete: async (okIds, failCount) => {
                          await ctx.refreshSnapshot();
                          if (failCount === 0 && okIds.length > 0) {
                            showToast(`Kept original & removed ${okIds.length} encoded output(s).`, "success");
                          }
                        },
                        onReopen: () => openReviewOriginalsModal(queueId),
                      });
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
                await runWithProgress("Deleting originals", async (progressRequestId) => {
                  const targetIds = selectedDeletable.map((c) => c.job_id);
                  const allowPerm = nonTrashCount > 0;
                  const fileMap = new Map(selectedDeletable.map((c) => [c.job_id, c.source_path.split(/[\\/]/).pop() || c.source_path]));
                  const res = await ctx.invoke<ReviewResult[]>("trash_selected_originals", {
                    jobIds: targetIds,
                    progressRequestId,
                    allowPermanentDelete: allowPerm,
                  });
                  await handleBatchReviewOutcome(res, {
                    actionLabel: allowPerm ? "Delete originals anyway" : "Move originals to Trash anyway",
                    consequenceText: allowPerm
                      ? "Move originals to OS Trash (or permanently delete on volumes without Trash)."
                      : "Move selected original source file(s) to OS Trash.",
                    danger: allowPerm,
                    fileNameForId: (id) => fileMap.get(id) || id,
                    invokeBatch: (jobIds, reviewTokens) =>
                      ctx.invoke<ReviewResult[]>("trash_selected_originals", {
                        jobIds,
                        allowPermanentDelete: allowPerm,
                        ...(reviewTokens ? { reviewTokens } : {}),
                      }),
                    onComplete: async (okIds, failCount) => {
                      await ctx.refreshSnapshot();
                      if (failCount === 0 && okIds.length > 0) {
                        showToast(`Deleted ${okIds.length} verified original(s).`, "success");
                      }
                    },
                    onReopen: () => openReviewOriginalsModal(queueId),
                  });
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
        {
          wide: true,
          // Updating a row or rule is not a new dialog. Preserve the same keyed
          // list (scroll + focus), but never inherit another review or progress run.
          preserveSession: !isRunning && reviewSessionId !== undefined &&
            chromeState.modal?.sessionId === reviewSessionId &&
            chromeState.modal.body.kind === "reviewOriginals",
        }
      );
      reviewSessionId = chromeState.modal?.sessionId;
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
        sampleText: "Checking output paths…",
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
    const timer = ctx.getPreflightTimer();
    if (!q || q.tab_type !== "encode") {
      if (timer !== null) clearTimeout(timer);
      ctx.setPreflightTimer(null);
      wantedPreflight = "";
      queuedPreflight = null;
      chromeState.preflight = null;
      return;
    }
    const snapshot = ctx.getSnapshot();
    const cfg = overrideCfg || q.output_config || defaultOutputConfig();
    let jobsCount = 0;
    for (const j of snapshot?.jobs || []) {
      if (j.queue_id === q.id && j.status !== "completed" && j.status !== "below_savings_target") jobsCount++;
    }
    const key = JSON.stringify([q.id, q.destination_root || "", q.recipe?.container, q.recipe?.codec, q.recipe?.crf, q.cleanup_policy, cfg, jobsCount, snapshot?.jobs_revision ?? 0]);
    // Snapshot renders must neither postpone an unchanged debounce forever nor
    // fan out multiple full filesystem scans. One running + only the latest.
    if (key === wantedPreflight && (timer !== null || checkingPreflight === key || queuedPreflight)) return;
    wantedPreflight = key;
    queuedPreflight = null;
    if (timer !== null) clearTimeout(timer);
    ctx.setPreflightTimer(null);
    const lastReport = ctx.getLastPreflightReport();
    if (key === ctx.getLastPreflightKey() && lastReport) {
      renderPreflightBox(lastReport, q);
      return;
    }
    renderPreflightBox(null, q);
    if (checkingPreflight === key) return;
    const targetQueueId = q.id;
    const isCurrent = () => wantedPreflight === key && ctx.activeQueue()?.id === targetQueueId;
    const run = async () => {
      if (!isCurrent()) return;
      checkingPreflight = key;
      try {
        const rep = await ctx.invoke<PreflightReport>("check_queue_preflight", {
          queueId: targetQueueId,
          outputConfigOverride: cfg,
          destinationRootOverride: q.destination_root || null,
        });
        if (!isCurrent()) return;
        ctx.setLastPreflightKey(key);
        ctx.setLastPreflightReport(rep);
        renderPreflightBox(rep, q);
      } catch (err) {
        if (!isCurrent()) return;
        // Never pair this failure with a different key's prior success.
        renderPreflightBox({ ok: false, regex_error: String(err), blocking_errors: [String(err)], warnings: [], previews: [] }, q);
      } finally {
        checkingPreflight = "";
        const next = queuedPreflight;
        queuedPreflight = null;
        next?.();
      }
    };
    ctx.setPreflightTimer(setTimeout(() => {
      ctx.setPreflightTimer(null);
      if (!isCurrent()) return;
      if (checkingPreflight) queuedPreflight = run;
      else void run();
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

  async function openResolveStagedModal(jobId: string, preparedCopyReview?: import("../chrome/chrome.svelte").CopyReview) {
    let info: StagedOutputInfo;
    try {
      info = await ctx.invoke<StagedOutputInfo>("get_staged_output_info", { jobId });
    } catch (err) {
      showToast(String(err), "warn");
      return;
    }

    let copyReview: import("../chrome/chrome.svelte").CopyReview | null = preparedCopyReview ?? null;
    let copyReviewError: string | undefined;
    if (!copyReview && info.error_stage === "exact_copy_review") {
      try {
        copyReview = await ctx.invoke<import("../chrome/chrome.svelte").CopyReview | null>(
          "prepare_staged_copy_review", { jobId }
        );
        if (!copyReview) copyReviewError = "Matching copies could not be reviewed.";
      } catch (err) {
        copyReviewError = String(err);
      }
    }

    const isConfirmSideBySide = info.error_stage === "confirm_replace" && !info.staged_exists
      && info.target_exists && info.destination_path !== info.source_path;
    const capTxt = info.capabilities
      ? `${info.capabilities.fs_type.toUpperCase()} · ${info.capabilities.mount_point}${info.capabilities.supports_atomic_no_replace ? " · Atomic move" : " · Fault-tolerant fallback"}${info.capabilities.supports_trash ? " · Trash OK" : " · No OS Trash"}`
      : "Unknown destination filesystem";

    openModalEl(
      preparedCopyReview ? "Review Matching Copies" : "Resolve Encoded Output",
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
          videoReview: info.error_stage === "video_gap_review",
          copyReview,
          copyReviewError,
          onApplyCopies: (review, choices) => ctx.invoke("apply_staged_copy_review", {
            jobId, token: review.token, choices,
          }),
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
              const result = await ctx.invoke<JobRecord>("resolve_staged_publish", {
                jobId,
                action,
                targetPath,
                keepOriginalBackup: keepBackup,
              });
              closeModal();
              // The returned reason distinguishes kept originals, manual
              // publication and discarded staged output. Never infer deletion.
              if (result.status_reason) showToast(result.status_reason, "success");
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

    const review = jobs.find((job) => job.error_stage === "video_gap_review");
    if (review) {
      if (jobs.length > 1) showToast("Review recovered video individually. No batch changes were made.", "info");
      void openResolveStagedModal(review.id);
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
        ], { preserveSession: chromeState.modal?.body.kind === "batchResolve" });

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
          ], { preserveSession: chromeState.modal?.body.kind === "batchResolve" });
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

  async function requeueJobsWithCurrentSetup(q: QueueTab, jobIds: string[], startNow = true) {
    if (!jobIds.length) return;
    const ids = [...jobIds];
    await withQueueLaunch("Checking " + ids.length + " selected video(s) and output paths…", async () => {
      await ctx.waitForQueueSettings(q.id);
      const resp = await ctx.invoke<StartQueueResponse>("enqueue_jobs", {
        queueId: q.id, jobIds: ids, startNow, consentConfirmed: null,
      });
      if (resp?.requires_cleanup_consent) {
        if (chromeState.modal) throw new Error("Cleanup approval needed. Return to the queue to review it.");
        ctx.openEnqueueConsentModal(q, resp, ids, startNow);
      } else {
        reportEnqueue(ctx, resp);
      }
    });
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
      const targetIds = targets.map((j) => j.id);
      const fileMap = new Map(targets.map((j) => [j.id, jobFileName(j)]));
      try {
        const invokeDelete = (jobIds: string[], reviewTokens?: Record<string, string>) =>
          withFileVerification(ctx, jobIds, async progressRequestId => {
            await releaseActiveVideoHandles();
            return ctx.invoke<ReviewResult[]>("delete_job_outputs", {
              jobIds, moveToTrash, reviewTokens, progressRequestId,
            });
          }, { label: "Deleting encoded output" });
        const res = await invokeDelete(targetIds);
        await handleBatchReviewOutcome(res, {
          actionLabel: moveToTrash ? "Move outputs to Trash anyway" : "Delete outputs permanently anyway",
          consequenceText: moveToTrash
            ? "Move selected encoded output(s) to OS Trash."
            : "Permanently delete selected encoded output(s).",
          danger: !moveToTrash,
          fileNameForId: (id) => fileMap.get(id) || id,
          invokeBatch: invokeDelete,
          onComplete: async (okIds, failCount) => {
            if (failCount === 0 && okIds.length > 0) {
              showToast(
                moveToTrash
                  ? `Moved ${okIds.length} encoded output${okIds.length === 1 ? "" : "s"} to Trash.`
                  : `Permanently deleted ${okIds.length} encoded output${okIds.length === 1 ? "" : "s"}.`,
                "success",
              );
            }
          },
        });
      } catch (err) {
        showToast(sanitizeReplaceError(err), "warn", {
          label: "Retry",
          onClick: () => { void runDelete(moveToTrash); },
        });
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
    const queueId = ctx.activeQueue()?.id;
    if (!queueId || jobs.some((job) => job.queue_id !== queueId)) {
      showToast("That selection belongs to a different tab.", "warn");
      return;
    }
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
            ...(seen.size > targets.length ? [{ text: `${seen.size - targets.length} active or unavailable videos excluded. ` }] : []),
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
      if (ctx.activeQueue()?.id !== queueId) {
        closeModal();
        showToast("That selection belongs to a different tab.", "warn");
        return;
      }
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
        const acknowledged = new Set<string>();
        for (const [jid, outcome] of res || []) {
          if (!deleteSet.has(jid) || acknowledged.has(jid)) continue;
          acknowledged.add(jid);
          if ("Ok" in outcome) okIds.add(jid);
          else errs.push(outcome.Err);
        }
        if (acknowledged.size !== targets.length) errs.push("Some results are missing. Refresh before trying again.");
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
        const removed = await dequeueWithProgress(ctx, ids, deleteOutputs, withOutputs.length > 0);
        if (removed === null) return;
        if (removed === ids.length) {
          ids.forEach((id) => ctx.queueCheckedIds.delete(id));
          const result = deleteOutputs === null ? "Files kept on disk." : "Original videos kept.";
          showToast("Removed " + removed + " item(s) from Queue. " + result, "info");
        } else {
          showToast("Removed " + removed + " of " + ids.length + " items. Check the remaining jobs.", "warn");
        }
        onAfter?.(removed);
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
      { label: "Keep Files (Queue Only)", cls: "btn btn-secondary", onClick: () => { void runDequeue(null); } },
      { label: "Delete Permanently", cls: "btn btn-danger", onClick: () => { void runDequeue(false); } },
      { label: "Move Outputs to Trash", cls: "btn btn-primary", onClick: () => { void runDequeue(true); } },
    ]);
  }

  function sanitizeReplaceError(err: unknown): string {
    const text = String(err ?? "").trim();
    const prefix = "REPLACE_REVIEW:";
    if (text.startsWith(prefix)) {
      const rest = text.slice(prefix.length);
      const sepIdx = rest.indexOf(":");
      if (sepIdx > 0) {
        const reason = rest.slice(sepIdx + 1).trim();
        if (reason) return reason;
      }
      return "File review required before completing this operation.";
    }
    return text;
  }

  interface BatchReviewConfig {
    actionLabel: string;
    consequenceText: string;
    danger: boolean;
    fileNameForId: (jobId: string) => string;
    invokeBatch: (jobIds: string[], reviewTokens?: Record<string, string>) => Promise<ReviewResult[]>;
    onComplete: (okIds: string[], failCount: number) => Promise<void> | void;
    onReopen?: () => Promise<void> | void;
  }

  async function handleBatchReviewOutcome(
    res: ReviewResult[],
    cfg: BatchReviewConfig,
    prevOkIds: string[] = [],
  ): Promise<void> {
    const okIds = [...prevOkIds];
    const reviewItems: Array<{ jobId: string; token: string; reason: string }> = [];
    const otherErrs: Array<{ jobId: string; message: string }> = [];

    for (const [jid, outcome] of res || []) {
      if ("Ok" in outcome) {
        okIds.push(jid);
      } else {
        const parsed = parseReplaceReviewError(outcome.Err);
        if (parsed) {
          reviewItems.push({ jobId: jid, token: parsed.token, reason: parsed.reason });
        } else {
          otherErrs.push({ jobId: jid, message: sanitizeReplaceError(outcome.Err) });
        }
      }
    }

    const showRetryToast = (message: string, retryIds: string[], retryTokens?: Record<string, string>) => {
      showToast(message, "warn", {
        label: "Retry",
        onClick: () => {
          void cfg.invokeBatch(retryIds, retryTokens).then((nextRes) =>
            handleBatchReviewOutcome(nextRes, cfg, okIds),
          ).catch((e) => showToast(sanitizeReplaceError(e), "warn"));
        },
      });
    };

    if (reviewItems.length > 0) {
      const reviewIds = reviewItems.map((r) => r.jobId);
      const reviewTokens: Record<string, string> = {};
      for (const r of reviewItems) reviewTokens[r.jobId] = r.token;

      const paragraphs: ModalMessageParagraph[] = [
        {
          compact: true,
          segments: [
            { text: `${reviewItems.length} item${reviewItems.length === 1 ? "" : "s"} need review before proceeding. ` },
            { text: cfg.consequenceText, bold: true },
          ],
        },
        ...reviewItems.map((r) => ({
          compact: true,
          segments: [
            { text: `${cfg.fileNameForId(r.jobId)}: `, bold: true },
            { text: r.reason },
          ],
        })),
      ];
      if (okIds.length > 0 || otherErrs.length > 0) {
        const notes: string[] = [];
        if (okIds.length > 0) notes.push(`${okIds.length} already completed (will not be retried).`);
        if (otherErrs.length > 0) notes.push(`${otherErrs.length} failed: ${otherErrs[0].message}`);
        paragraphs.push({ muted: true, segments: [{ text: notes.join(" ") }] });
      }

      let submitting = false;
      const onSkip = () => {
        closeModal();
        void cfg.onComplete(okIds, reviewItems.length + otherErrs.length);
        if (otherErrs.length > 0) {
          showRetryToast(
            `${okIds.length > 0 ? `Completed ${okIds.length}. ` : ""}Skipped ${reviewItems.length}; ${otherErrs.length} failed: ${otherErrs[0].message}`,
            otherErrs.map((e) => e.jobId),
          );
        } else if (okIds.length > 0) {
          showToast(`Completed ${okIds.length}; skipped ${reviewItems.length} item${reviewItems.length === 1 ? "" : "s"}.`, "info");
        }
        void cfg.onReopen?.();
      };

      const reopenReviewModal = (retryError?: string) => {
        const displayParagraphs = retryError
          ? [{ segments: [{ text: `Retry failed: ${retryError}`, strong: true }] }, ...paragraphs]
          : paragraphs;
        openModalEl(
          `Review ${reviewItems.length} Item${reviewItems.length === 1 ? "" : "s"} Before Continuing`,
          { kind: "message", paragraphs: displayParagraphs },
          [
            { label: "Skip", cls: "btn btn-secondary", onClick: onSkip },
            {
              label: retryError ? `Retry ${cfg.actionLabel}` : cfg.actionLabel,
              cls: cfg.danger ? "btn btn-danger" : "btn btn-warn",
              onClick: async () => {
                if (submitting) return;
                submitting = true;
                try {
                  const nextRes = await cfg.invokeBatch(reviewIds, reviewTokens);
                  closeModal();
                  await handleBatchReviewOutcome(nextRes, cfg, okIds);
                } catch (e) {
                  submitting = false;
                  const errMsg = sanitizeReplaceError(e);
                  showRetryToast(errMsg, reviewIds, reviewTokens);
                  reopenReviewModal(errMsg);
                }
              },
            },
          ],
          { onClose: onSkip },
        );
      };
      reopenReviewModal();
      return;
    }

    await cfg.onComplete(okIds, otherErrs.length);
    if (otherErrs.length > 0) {
      showRetryToast(
        `Completed ${okIds.length}/${okIds.length + otherErrs.length}: ${otherErrs[0].message}`,
        otherErrs.map((e) => e.jobId),
      );
    }
    void cfg.onReopen?.();
  }

  function parseReplaceReviewError(err: unknown): { token: string; reason: string } | null {
    const text = String(err ?? "").trim();
    const prefix = "REPLACE_REVIEW:";
    if (!text.startsWith(prefix)) return null;
    const rest = text.slice(prefix.length);
    const sepIdx = rest.indexOf(":");
    if (sepIdx <= 0) return null;
    const token = rest.slice(0, sepIdx).trim();
    const reason = rest.slice(sepIdx + 1).trim();
    if (!/^[0-9a-fA-F]+$/.test(token) || !reason) return null;
    return { token, reason };
  }

  async function executeReplaceOriginalWithCompletedJob(
    job: JobRecord,
    srcName: string,
    destName: string,
    permanentDelete: boolean,
    keepBackup = false,
    reviewToken: string | null = null,
    backupScope: { key: string; larger: boolean; remember: boolean; permanent_confirmation?: "once" | "session" | "permanently" | "share" } | null = null,
  ): Promise<boolean> {
    try {
      await withFileVerification(ctx, [job.id], async progressRequestId => {
        await releaseActiveVideoHandles();
        return ctx.invoke("replace_original_with_completed_output", {
          jobId: job.id, permanentDelete, keepBackup, reviewToken, progressRequestId, backupScope,
        });
      }, { label: "Replacing " + srcName });
      ctx.bumpJobPoster(job.id);
      ctx.setEncodeRowsCache(null);
      ctx.bgBuffersByQueue.delete(job.queue_id);
      await ctx.refreshSnapshot();
      showToast(
        keepBackup
          ? `Replaced original "${srcName}" with "${destName}" (backup kept).`
          : permanentDelete
            ? `Replaced original "${srcName}" with "${destName}" (original permanently deleted).`
            : `Replaced original "${srcName}" with "${destName}" (original moved to Trash).`,
        "success",
      );
      return false;
    } catch (err) {
      const changedShare = String(err).startsWith("REPLACE_SHARE_REVIEW:");
      if (changedShare) {
        setReplaceJobInFlight(job, false);
        void replaceOriginalWithCompletedJob(job, true);
        return true;
      }
      const review = parseReplaceReviewError(err);
      if (review && review.token !== reviewToken) {
        let submitting = false;
        let handedOff = false;
        const outBytes = knownJobOutputBytes(job);
        const rlState = {
          isLarger: false,
          hasSizes: job.input_bytes > 0 && outBytes > 0,
          srcName,
          destName,
          inputBytesLabel: fmtBytes(job.input_bytes),
          outputBytesLabel: fmtBytes(outBytes),
          pctLarger: 0,
          diffBytesLabel: fmtBytes(0),
          savedPct: 0,
          savedBytesLabel: fmtBytes(0),
          permanentDelete,
          trashSupported: !permanentDelete,
          trashNote: null,
          dontAskAgain: false,
          scope: "session" as "session" | "forever" | "share",
          keepBackup,
          reviewToken: review.token,
          reviewReason: review.reason,
        };
        openModalEl(
          "Review before replacing original?",
          { kind: "replaceLarger", state: rlState },
          [
            {
              label: "Cancel",
              cls: "btn btn-secondary",
              onClick: () => {
                if (!handedOff) setReplaceJobInFlight(job, false);
                closeModal();
              },
            },
            ...(permanentDelete && !keepBackup ? [{
              label: "Keep Backup Instead",
              cls: "btn btn-secondary",
              onClick: async () => {
                if (submitting) return;
                submitting = true;
                handedOff = true;
                closeModal();
                const reopened = await executeReplaceOriginalWithCompletedJob(job, srcName, destName, false, true);
                if (!reopened) setReplaceJobInFlight(job, false);
              },
            }] : []),
            {
              label: keepBackup ? "Replace & Keep Backup" : "Replace anyway",
              cls: permanentDelete && !keepBackup ? "btn btn-danger" : "btn btn-warn",
              onClick: async () => {
                if (submitting) return;
                submitting = true;
                handedOff = true;
                try {
                  closeModal();
                  const reopened = await executeReplaceOriginalWithCompletedJob(job, srcName, destName, permanentDelete, keepBackup, review.token, backupScope);
                  if (!reopened) setReplaceJobInFlight(job, false);
                } catch (e) {
                  setReplaceJobInFlight(job, false);
                  showToast(sanitizeReplaceError(e), "warn");
                }
              },
            },
          ],
          { onClose: () => { if (!handedOff) setReplaceJobInFlight(job, false); } },
        );
        return true;
      }
      showToast(sanitizeReplaceError(err), "warn", {
        label: "Retry",
        onClick: () => {
          void executeReplaceOriginalWithCompletedJob(job, srcName, destName, permanentDelete, keepBackup, reviewToken, backupScope);
        },
      });
      return false;
    }
  }

  async function replaceOriginalWithCompletedJob(job: JobRecord, forceBackupReview = false) {
    if (getReplaceInFlightState(job, Array.from(replacingJobIds), Array.from(replacingSourcePaths)).anyReplacing) return;
    setReplaceJobInFlight(job, true);
    let waitingForConfirmation = false;
    try {
    const srcName = job.source_path.split(/[\\/]/).pop() || jobFileName(job);
    const destName = job.destination_path.split(/[\\/]/).pop() || job.destination_path;
    const isLarger = isJobOutputLargerThanOriginal(job);

    if (!forceBackupReview) {
      const copyReview = await ctx.invoke<import("../chrome/chrome.svelte").CopyReview | null>(
        "prepare_staged_copy_review", { jobId: job.id }
      );
      if (copyReview) {
        await openResolveStagedModal(job.id, copyReview);
        return;
      }
    }
    let trashSupported = false;
    let trashNote: string | null = null;
    let backupScopeKey: string | null = null;
    let savedPermanent: "session" | "permanently" | "share" | null = null;
    try {
      const caps = await ctx.invoke<{ supports_trash: boolean; replace_backup?: {
        key: string; permanent_confirmation?: "session" | "permanently" | "share" | null;
      } | null }>("get_replace_original_capabilities", { jobId: job.id });
      trashSupported = Boolean(caps?.supports_trash);
      if (!trashSupported) {
        backupScopeKey = caps?.replace_backup?.key || null;
        trashNote = backupScopeKey ? null : "OS Trash is unavailable or could not be verified. Keep a backup.";
        savedPermanent = caps?.replace_backup?.permanent_confirmation || null;
      }
    } catch {
      trashSupported = false;
      trashNote = "OS Trash support couldn't be verified. Keep a backup of the original.";
    }

    if (forceBackupReview) {
      savedPermanent = null;
      trashNote = "The share, file size, or saved choice changed. Review this replacement before proceeding.";
    }
    const lockedPermanentDelete = !trashSupported && Boolean(backupScopeKey);
    const defaultPerm = lockedPermanentDelete || (trashSupported && settingsView.replaceOriginalPermanentDelete);
    const skipConfirmByPreference = isLarger
      ? (!settingsView.confirmReplaceLarger || settingsView.confirmReplaceLargerSessionMuted)
      : (!settingsView.confirmReplaceOriginal || settingsView.confirmReplaceOriginalSessionMuted);
    if (savedPermanent && backupScopeKey && job.input_bytes > 0 && knownJobOutputBytes(job) > 0) {
      waitingForConfirmation = await executeReplaceOriginalWithCompletedJob(job, srcName, destName, true, false, null,
        { key: backupScopeKey, larger: isLarger, remember: false, permanent_confirmation: savedPermanent });
      return;
    }
    const skipConfirm = trashSupported && !defaultPerm && skipConfirmByPreference;

    if (skipConfirm) {
      waitingForConfirmation = await executeReplaceOriginalWithCompletedJob(job, srcName, destName, defaultPerm);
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
    let handedOff = false;
    let confirmationSession: number | undefined;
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
      backupScopeKey: hasSizes ? backupScopeKey : null,
      lockedPermanentDelete,
      dontAskAgain: false,
      scope: "session" as "session" | "forever" | "share",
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
              ? b.state.permanentDelete
              : defaultPerm;
            if (!trashSupported && !perm) return isLarger ? "Replace Anyway & Keep Backup" : "Replace & Keep Backup";
            if (isLarger) {
              return perm ? "Replace Anyway & Delete Permanently" : "Replace Anyway & Move to Trash";
            }
            return perm ? "Replace & Delete Permanently" : "Replace & Move to Trash";
          },
          getCls: () => {
            const b = chromeState.modal?.body;
            const perm = b && "kind" in b && b.kind === "replaceLarger"
              ? b.state.permanentDelete
              : defaultPerm;
            if (perm) return "btn btn-danger";
            return isLarger ? "btn btn-warn" : "btn btn-primary";
          },
          cls: isLarger ? "btn btn-warn" : "btn btn-primary",
          onClick: async () => {
            const body = chromeState.modal?.body;
            if (submitting || !body || body.kind !== "replaceLarger" || chromeState.modal?.sessionId !== confirmationSession) return;
            // Read the live Svelte proxy; the original object handed to openModalEl never receives bindings.
            const current = body.state;
            submitting = true;
            try {
              const effectivePerm = current.permanentDelete;
              const keepBackup = !current.trashSupported && !effectivePerm;
              const scope = effectivePerm && current.lockedPermanentDelete && current.backupScopeKey
                ? { key: current.backupScopeKey, larger: isLarger, remember: current.dontAskAgain,
                    permanent_confirmation: current.dontAskAgain
                      ? (current.scope === "forever" ? "permanently" as const : current.scope)
                      : "once" as const }
                : null;
              if (current.trashSupported && current.permanentDelete !== settingsView.replaceOriginalPermanentDelete) {
                emitAppEvent("ms-settings-replace-permanent-delete", { enabled: current.permanentDelete });
              }
              if (current.trashSupported && current.dontAskAgain && !effectivePerm) {
                const evName = isLarger
                  ? "ms-settings-confirm-replace-larger"
                  : "ms-settings-confirm-replace-original";
                if (current.scope === "forever") {
                  emitAppEvent(evName, { enabled: false, sessionMuted: false });
                } else {
                  emitAppEvent(evName, { sessionMuted: true });
                }
              }
              handedOff = true;
              closeModal();
              const openedReview = await executeReplaceOriginalWithCompletedJob(job, srcName, destName, effectivePerm, keepBackup, null, scope);
              if (openedReview) return;
              setReplaceJobInFlight(job, false);
            } catch (err) {
              setReplaceJobInFlight(job, false);
              showToast(sanitizeReplaceError(err), "warn");
            }
          },
        },
      ],
      { onClose: () => { if (!handedOff) setReplaceJobInFlight(job, false); } },
    );
    confirmationSession = chromeState.modal?.sessionId;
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
