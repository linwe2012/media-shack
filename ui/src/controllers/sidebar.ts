import type {
  AppSnapshot,
  EncodeRecipe,
  JobProgressEvent,
  JobRecord,
  QueueTab,
} from "../app-domain";
import { chromeState, showToast } from "../chrome/chrome.svelte";
import { emitAppEvent } from "../chrome/events";
import type { WorkspaceMode } from "../chrome/modes";
import { encodingProgressPct, formatBytes as fmtBytes, formatDuration as fmtDuration } from "../format-media";
import { settingsView } from "../settings-view.svelte";
import { isCustomRecipe } from "../setup/recipe";
import type { QueueSettingsPatch } from "../setup/setup-types";
import { sidebarState } from "../sidebar/sidebar-state.svelte";
import type { AppContext } from "./context";
import {
  activeMode,
  defaultOutputConfig,
  fmtRatio,
  formatExtractEta,
  formatExtractSpeed,
  isImagePath,
  isPublishRecoverableJob,
  jobFileName,
  jobMediaStreamUrl,
  jobVideoInfo,
  knownJobOutputBytes,
} from "./helpers";

export const DEFAULT_DEDUPE_PERCEPTUAL_PCT = 88;

export interface SidebarController {
  renderSidebar: () => void;
  renderQueueSetupPanel: (q: QueueTab, jobs: JobRecord[]) => void;
  renderEncodeJobDetailsPanel: (jobs: JobRecord[]) => void;
  renderModeConfigPanel: (q: QueueTab, mode: WorkspaceMode, jobs: JobRecord[]) => void;
  renderModeInspectPanel: (q: QueueTab, mode: WorkspaceMode, jobs: JobRecord[]) => void;
  patchActiveQueueSettings: (mutator: (patch: QueueSettingsPatch) => void, queueId?: string) => Promise<void>;
  reconcilePendingQueueSettings: (snap: AppSnapshot, startedSeq: number) => void;
  waitForQueueSettings: (queueId: string) => Promise<void>;
  syncRunningEncodes: () => void;
  syncFooterTasks: () => void;
  renderFooter: () => void;
}

interface PendingQueueSettings {
  queue: QueueTab;
  version: number;
  inFlight: number;
  minSnapshotSeq: number;
}

export function createSidebarController(ctx: AppContext): SidebarController {
  const settingsWrites = new Map<string, Promise<void>>();
  const pendingQueueSettings = new Map<string, PendingQueueSettings>();
  let nextEncodeRunSeq = 1;

  // Any operation that reads the saved queue (Apply, enqueue, command preview)
  // must see edits made while the previous write was still outstanding.
  async function waitForQueueSettings(id: string) {
    for (;;) {
      const write = settingsWrites.get(id);
      if (!write) return;
      try {
        await write;
      } catch (error) {
        const latest = settingsWrites.get(id);
        if (!latest || latest === write) throw error;
      }
      if (settingsWrites.get(id) === write) return;
    }
  }

  function renderSidebar() {
    const sp = ctx.$("side-panel");
    const sidebarOpen = ctx.getSidebarOpen();
    sp?.classList.toggle("collapsed", !sidebarOpen);
    ctx.$("btn-toggle-inspector")?.setAttribute("aria-expanded", String(sidebarOpen));
    const curSbKey = ctx.getCurrentStoryboardInspectionKey();
    if (!sidebarOpen) {
      if (curSbKey) ctx.clearStoryboardUiCache(curSbKey);
      ctx.setCurrentStoryboardInspectionKey(null);
      return;
    }

    const q = ctx.activeQueue();
    if (!q) {
      if (curSbKey) ctx.clearStoryboardUiCache(curSbKey);
      ctx.setCurrentStoryboardInspectionKey(null);
      return;
    }
    const mode = activeMode(q);
    const jobs = ctx.activeQueueJobs();
    const sidebarMode = ctx.getSidebarMode();
    if (sidebarMode !== "job" || mode !== "explore" || !ctx.getSelectedJobId()) {
      if (curSbKey) ctx.clearStoryboardUiCache(curSbKey);
      ctx.setCurrentStoryboardInspectionKey(null);
    }

    const labels = ({
      encode: ["Queue Setup", "Preview"],
      playground: ["Playground", "Preview"],
      edit: ["Edit Guide", "Preview"],
      explore: ["Tab Resources", "Inspect & Decide"],
      organize: ["Rules", "Preview"],
      repair: ["Repair Policy", "Diagnosis"],
    } as Record<WorkspaceMode, [string, string]>)[mode] || ["Setup", "Preview"];

    const tabSetup = ctx.$("sidebar-tab-setup");
    const tabJob = ctx.$("sidebar-tab-job");
    if (tabSetup) {
      tabSetup.textContent = labels[0];
      tabSetup.classList.toggle("active", sidebarMode === "setup");
    }
    if (tabJob) {
      tabJob.textContent = labels[1];
      tabJob.classList.toggle("active", sidebarMode === "job");
    }

    // Do not hide and then redisplay the focused panel on every snapshot.
    ctx.$("panel-queue-setup")?.classList.toggle("hidden", sidebarMode !== "setup" || mode !== "encode");
    ctx.$("side-panel-content")?.classList.toggle("hidden", sidebarMode === "setup" || mode !== "encode");
    ctx.$("panel-mode-config")?.classList.toggle("hidden", sidebarMode !== "setup" || mode === "encode");
    ctx.$("panel-mode-inspect")?.classList.toggle("hidden", sidebarMode === "setup" || mode === "encode");

    if (sidebarMode === "setup") {
      if (mode === "encode") {
        renderQueueSetupPanel(q, jobs);
      } else {
        renderModeConfigPanel(q, mode, jobs);
      }
    } else {
      if (mode === "encode") {
        renderEncodeJobDetailsPanel(jobs);
      } else {
        renderModeInspectPanel(q, mode, jobs);
      }
    }
  }

  function renderQueueSetupPanel(q: QueueTab, jobs: JobRecord[]) {
    const snapshot = ctx.getSnapshot();
    if (!snapshot) return;
    const editable = ["queued", "ready", "needs_attention", "interrupted", "failed", "canceled"];
    const waiting = ctx.activeEncodeSubView(q) === "queue" ? jobs.filter((job) => editable.includes(job.status)) : [];
    const hasSelection = ctx.queueCheckedIds.size > 0;
    const targetIds = waiting.filter((job) => !hasSelection || ctx.queueCheckedIds.has(job.id)).map((job) => job.id);
    const completed = jobs.filter((job) => job.status === "completed");
    const presets = snapshot.named_presets.filter((p) => !p.playground_only);
    const selectedJob = ctx.findJobById(ctx.getSelectedJobId(), q, jobs);
    chromeState.queueSetup = {
      queue: q,
      profiles: snapshot.profiles,
      presets,
      waitingLabel: !waiting.length ? null : hasSelection
        ? (targetIds.length ? 'Apply to selected (' + targetIds.length + ')' : 'No editable selection')
        : 'Apply to waiting (' + targetIds.length + ')',
      canApplyWaiting: targetIds.length > 0,
      waitForSettings: () => waitForQueueSettings(q.id),
      completedCount: completed.length,
      keptCompletedCount: completed.filter((job) => job.cleanup_outcome !== "trashed").length,
      stagedCount: jobs.filter(isPublishRecoverableJob).length,
      parallelEncodeLimit: snapshot.parallel_encode_limit ?? 1,
      volume: ctx.findQueueVolumeInfo(q) || null,
      selectedJobId: selectedJob?.id ?? null,
      selectedJobName: selectedJob ? jobFileName(selectedJob) : null,
      update: (mutator) => patchQueueSettings(q.id, mutator),
      setParallelLimit: async (limit) => {
        await ctx.invoke("set_parallel_encode_limit", { limit });
        await ctx.refreshSnapshot();
      },
      selectProfile: (profileId) => selectProfileForQueue(q.id, profileId || null),
      manageProfiles: ctx.openProfilesModal,
      applyWaiting: async () => {
        if (!targetIds.length) return;
        await waitForQueueSettings(q.id);
        if (ctx.activeQueue()?.id !== q.id || ctx.activeEncodeSubView(q) !== "queue") return;
        const updated = await ctx.invoke<number>("apply_queue_settings_to_waiting", { queueId: q.id, jobIds: targetIds });
        showToast(`Updated target recipe on ${updated} queued item${updated === 1 ? "" : "s"}.`, "success");
        renderSidebar();
      },
      chooseDestination: async () => {
        const directory = await ctx.dialog.open({ directory: true });
        if (directory) {
          const pickedDir = Array.isArray(directory) ? directory[0] : directory;
          if (pickedDir) await patchActiveQueueSettings((patch) => { patch.destination_root = pickedDir; }, q.id);
        }
      },
      configureReserve: () => {
        const vol = ctx.findQueueVolumeInfo(q);
        if (!vol) {
          showToast("Choose a destination folder first.", "info");
          return;
        }
        ctx.openPromptModal("Configure Volume Reserve", `Reserve (GiB) for ${vol.mount_point}:`, (vol.reserve_bytes / (1024 ** 3)).toFixed(1), (value) => {
          return ctx.invoke("set_volume_reserve", { volumeId: vol.volume_id, mountHint: vol.mount_point, reserveBytes: Math.round((Number(value) || 0) * 1024 ** 3) });
        });
      },
      previewPaths: () => ctx.openPreflightPreviewModal(q),
      reviewOriginals: () => ctx.openReviewOriginalsModal(q.id),
      compareStaged: () => {
        if (ctx.activeQueue()?.id !== q.id) return;
        const ids = ctx.activeQueueJobs().filter(isPublishRecoverableJob).map((job) => job.id);
        if (ids.length) ctx.openBatchResolveModal(ids);
      },
      savePreset: () => {
        const formatRecipeSummary = (recipe: EncodeRecipe): string => {
          if (recipe.family === "remux") return `Remux · ${recipe.container.toUpperCase()}`;
          const parts = [
            recipe.codec.toUpperCase(),
            recipe.container.toUpperCase(),
            `CRF ${recipe.crf}`,
            recipe.effort,
          ];
          if (recipe.ten_bit) parts.push("10-bit");
          if ((recipe.max_height ?? 0) > 0) parts.push(`≤${recipe.max_height}p`);
          return parts.join(" · ");
        };
        const existingPresets = presets.map((entry) => ({
          id: entry.id,
          name: entry.name,
          summary: formatRecipeSummary(entry.recipe),
        }));
        const existingNames = new Set(presets.map((entry) => entry.name));
        const getCurrentName = (): string => {
          const body = chromeState.modal?.body;
          return body && body.kind === "savePreset" ? body.state.name.trim() : "";
        };
        const submit = async () => {
          const body = chromeState.modal?.body;
          if (!body || body.kind !== "savePreset" || body.state.submit !== submit) return;
          const trimmed = body.state.name.trim();
          if (!trimmed) return;
          const isOverwrite = existingNames.has(trimmed);
          ctx.closeModal();
          try {
            await ctx.invoke("save_named_preset", { name: trimmed, recipe: q.recipe });
            showToast(
              isOverwrite ? `Overwrote preset "${trimmed}".` : `Saved preset "${trimmed}".`,
              "success",
            );
          } catch (error) {
            showToast(String(error), "warn");
          }
        };
        ctx.openModalEl(
          "Save Encode Preset",
          {
            kind: "savePreset",
            state: {
              name: "",
              currentRecipeSummary: formatRecipeSummary(q.recipe),
              existingPresets,
              submit,
            },
          },
          [
            { label: "Cancel", cls: "btn", onClick: ctx.closeModal },
            {
              label: "Save Preset",
              cls: "btn btn-primary",
              getLabel: () => (existingNames.has(getCurrentName()) ? "Overwrite Preset" : "Save Preset"),
              getCls: () => (existingNames.has(getCurrentName()) ? "btn btn-warn" : "btn btn-primary"),
              getDisabled: () => getCurrentName().length === 0,
              onClick: submit,
            },
          ],
        );
      },
      choosePreset: (id) => {
        const preset = presets.find((entry) => entry.id === id);
        if (preset) void patchActiveQueueSettings((patch) => { patch.recipe = { ...preset.recipe, preset_name: preset.name }; }, q.id).catch((error) => showToast(String(error), "warn"));
      },
      deletePreset: async (id) => {
        const target = presets.find((entry) => entry.id === id);
        if (!target) return;
        ctx.openModalEl(
          "Delete Saved Preset",
          {
            kind: "message",
            paragraphs: [
              {
                segments: [
                  { text: "Delete saved preset " },
                  { text: target.name, bold: true },
                  { text: "? This cannot be undone." },
                ],
              },
            ],
          },
          [
            { label: "Cancel", cls: "btn btn-secondary", onClick: ctx.closeModal },
            {
              label: "Delete Preset",
              cls: "btn btn-danger",
              onClick: async () => {
                ctx.closeModal();
                try {
                  await ctx.invoke("delete_named_preset", { id });
                  showToast(`Deleted preset "${target.name}".`, "info");
                } catch (error) {
                  showToast(String(error), "warn");
                }
              },
            },
          ],
        );
      },
    };
    ctx.schedulePreflightPreview(q, { ...defaultOutputConfig(), ...q.output_config });
  }

  function renderEncodeJobDetailsPanel(jobs: JobRecord[]) {
    const job = ctx.findJobById(ctx.getSelectedJobId(), ctx.activeQueue(), jobs);
    if (!job) {
      chromeState.jobDetails = null;
      return;
    }
    const info = jobVideoInfo(job);
    const outputBytes = knownJobOutputBytes(job);
    const isMock = String(job.source_path || "").startsWith("mock://");
    const origReplaced = job.status === "completed" && (
      job.cleanup_outcome === "trashed" || job.destination_path === job.source_path
    );
    const canRevealOriginal = !isMock && Boolean(job.source_path) && !origReplaced;
    const canRevealOutput = !isMock && Boolean((job.status === "completed" && job.destination_path) || job.staged_path);
    chromeState.jobDetails = {
      job,
      name: jobFileName(job),
      duration: info.dur,
      codec: info.codec,
      bitrateMbps: info.mbps,
      recoverable: isPublishRecoverableJob(job),
      outputBytes,
      ratio: fmtRatio(job.input_bytes, outputBytes),
      isImage: isImagePath(job.source_path),
      isMock,
      mediaUrl: jobMediaStreamUrl(job.id),
      inQueueView: ctx.activeEncodeSubView(ctx.activeQueue()) === "queue",
      queueRecipeKey: JSON.stringify({
        recipe: ctx.activeQueue()?.recipe ?? null,
        output_config: ctx.activeQueue()?.output_config ?? null,
        destination_root: ctx.activeQueue()?.destination_root ?? null,
      }),
      openLiveDelta: () => ctx.openLivePreviewModal(job.id),
      getPoster: () => ctx.getJobPosterForJob(job.id),
      preparePreview: () => ctx.prepareInlinePreviewForJob(job.id),
      openExternal: () => { void ctx.invoke("open_output_player", { path: job.source_path }).catch((error) => showToast(String(error), "warn")); },
      reloadProbe: () => { void ctx.reloadFfprobeData({ jobIds: [job.id], label: jobFileName(job) }); },
      forward: () => ctx.openForwardModal([job.id], job.status === "needs_attention" ? "repair" : "explore", "selected file", job.status === "completed"),
      resolve: () => { void ctx.openResolveStagedModal(job.id); },
      reveal: () => { void ctx.invoke("reveal_staged_file", { jobId: job.id }).catch((error) => showToast(String(error), "warn")); },
      canRevealOriginal,
      canRevealOutput,
      revealOriginal: () => {
        if (job.source_path) {
          void ctx.invoke("reveal_output", { path: job.source_path }).catch((error) => showToast(String(error), "warn"));
        }
      },
      revealOutput: () => {
        if (job.status === "completed" && job.destination_path) {
          void ctx.invoke("reveal_output", { path: job.destination_path }).catch((error) => showToast(String(error), "warn"));
        } else if (job.staged_path) {
          void ctx.invoke("reveal_staged_file", { jobId: job.id }).catch((error) => showToast(String(error), "warn"));
        }
      },
      canManageSource:
        canRevealOriginal &&
        !["probing", "encoding", "verifying", "publishing"].includes(job.status),
      renameSource: () => ctx.openRenameSourceVideoModal(job),
      deleteSource: () => ctx.confirmAndDeleteJobSources([job]),
      chooseOutput: async () => {
        const picked = await ctx.dialog.save({ defaultPath: job.destination_path });
        if (picked) {
          await ctx.invoke("update_pending_job", { jobId: job.id, patch: { destination_path: picked } });
          await ctx.refreshSnapshot();
        }
      },
      updatePendingJob: async (patch) => {
        await ctx.invoke("update_pending_job", { jobId: job.id, patch });
        await ctx.refreshSnapshot();
      },
    };
  }

  function renderModeConfigPanel(q: QueueTab, mode: WorkspaceMode, jobs: JobRecord[]) {
    const meta = ctx.activeTabMeta(q);
    const snapshot = ctx.getSnapshot();
    if (mode === "explore") {
      const totalB = jobs.reduce((a, b) => a + (b.input_bytes || 0), 0);
      const protB = jobs.filter((j) => ctx.jobDecision(j) === "protected").reduce((a, b) => a + (b.input_bytes || 0), 0);
      const compB = jobs.filter((j) => ["compress_balanced", "compress_compact"].includes(ctx.jobDecision(j))).reduce((a, b) => a + (b.input_bytes || 0), 0);
      sidebarState.modeConfig = {
        mode: "explore",
        resourceSource: meta.resource_source || `${jobs.length} files attached`,
        totalBytesLabel: fmtBytes(totalB),
        protectedBytesLabel: fmtBytes(protB),
        compressBytesLabel: fmtBytes(compB),
      };
    } else if (mode === "playground") {
      sidebarState.modeConfig = {
        mode: "playground",
        clipCount: jobs.length,
      };
    } else if (mode === "edit") {
      const totalB = jobs.reduce((a, b) => a + (b.input_bytes || 0), 0);
      const tsCount = jobs.filter((j) => /\.(m2ts|mts|ts|m2t)$/i.test(j.source_path)).length;
      sidebarState.modeConfig = {
        mode: "edit",
        clipCount: jobs.length,
        tsClipCount: tsCount,
        totalBytesLabel: fmtBytes(totalB),
      };
    } else if (mode === "organize") {
      const sideTab = ctx.getOrganizeSideTab();
      const existingOv = ctx.getOrganizeOverview();
      const ov = existingOv && ctx.getOrganizeOverviewQueueId() === q.id ? existingOv : null;
      const cacheStats = ov?.hash_cache || snapshot?.hash_cache_stats || { entry_count: 0, total_hashed_bytes: 0, cache_bytes_estimate: 0 };
      const tags = ov?.available_tags || [];
      const summary = snapshot?.tab_job_summaries?.[q.id];
      const totalCount = summary ? summary.total_count : jobs.length;
      const totalBytes = summary ? summary.total_bytes : jobs.reduce((a, b) => a + (b.input_bytes || 0), 0);
      const catSha = document.getElementById("chk-dup-sha256") as HTMLInputElement | null;
      const catPerc = document.getElementById("chk-dup-perceptual") as HTMLInputElement | null;
      sidebarState.modeConfig = {
        mode: "organize",
        sideTab,
        dedupeAlsoSha256: sideTab === "catalog_dups" && catSha ? catSha.checked : ctx.getDedupeAlsoSha256(),
        dedupePerceptual: sideTab === "catalog_dups" && catPerc ? catPerc.checked : ctx.getDedupePerceptual(),
        dedupePerceptualPct: ctx.getDedupePerceptualPct(),
        defaultPerceptualPct: DEFAULT_DEDUPE_PERCEPTUAL_PCT,
        dedupeBusy: ctx.dedupeScanningQueues.has(q.id),
        jobsCount: jobs.length,
        cacheEntryCount: cacheStats.entry_count || 0,
        cacheTotalBytesLabel: fmtBytes(cacheStats.total_hashed_bytes || 0),
        cacheEstimateLabel: fmtBytes(cacheStats.cache_bytes_estimate || 0),
        totalCount,
        totalBytesLabel: fmtBytes(totalBytes),
        orgSelectedCount: ctx.getOrgSelectedSet(q.id).size,
        tags,
        onToggleSha256: (checked) => {
          ctx.setDedupeAlsoSha256(checked);
          if (catSha) catSha.checked = checked;
          renderModeConfigPanel(q, mode, jobs);
        },
        onTogglePerceptual: (checked) => {
          ctx.setDedupePerceptual(checked);
          if (catPerc) catPerc.checked = checked;
          renderSidebar();
        },
        onPerceptualPctInput: (raw) => {
          const val = Math.max(60, Math.min(99, Math.round(raw || DEFAULT_DEDUPE_PERCEPTUAL_PCT)));
          ctx.setDedupePerceptualPct(val);
          localStorage.setItem("ms_dedupe_perceptual_pct", String(val));
          if (sidebarState.modeConfig?.mode === "organize") {
            sidebarState.modeConfig.dedupePerceptualPct = val;
          }
        },
        onPerceptualPctReset: () => {
          ctx.setDedupePerceptualPct(DEFAULT_DEDUPE_PERCEPTUAL_PCT);
          localStorage.setItem("ms_dedupe_perceptual_pct", String(DEFAULT_DEDUPE_PERCEPTUAL_PCT));
          renderSidebar();
        },
        onRunDedupe: () => { void ctx.triggerTabDedupeScan(q); },
        onClearHashCache: async () => {
          try {
            const removed = await ctx.invoke<number>("clear_hash_cache");
            showToast(`Deleted ${removed} cached SQLite file hash entr${removed === 1 ? "y" : "ies"}.`, "info");
            await ctx.loadOrganizeOverview(q.id, true);
          } catch (err) {
            showToast(String(err), "warn");
          }
        },
      };
    } else {
      sidebarState.modeConfig = {
        mode: "repair",
        repairRefs: meta.repair_refs.map((p) => ({ path: p, name: p.split(/[\\/]/).pop() || p })),
        deepScan: Boolean(meta.repair_deep_scan),
        videoOnly: Boolean(meta.repair_video_only),
        timeoutSecs: meta.repair_timeout_secs || 300,
        onAddRef: () => {
          void (async () => {
            const res = await ctx.dialog.open({ multiple: true, title: "Select Healthy Reference MP4/MOV Video(s)" });
            if (!res) return;
            const nextRefs = [...meta.repair_refs, ...(Array.isArray(res) ? res : [res])];
            await ctx.invoke("set_tab_workspace_meta", { queueId: q.id, meta: { ...meta, repair_refs: Array.from(new Set(nextRefs)) } });
          })();
        },
        onRemoveRef: (idx) => {
          const nextRefs = meta.repair_refs.filter((_, i) => i !== idx);
          void ctx.invoke("set_tab_workspace_meta", { queueId: q.id, meta: { ...meta, repair_refs: nextRefs } });
        },
        onSavePolicy: ({ deepScan, videoOnly, timeoutSecs }) => {
          void ctx.invoke("set_tab_workspace_meta", {
            queueId: q.id,
            meta: {
              ...meta,
              repair_deep_scan: deepScan,
              repair_video_only: videoOnly,
              repair_timeout_secs: timeoutSecs || 300,
            },
          });
        },
      };
    }
  }

  function renderModeInspectPanel(q: QueueTab, mode: WorkspaceMode, jobs: JobRecord[]) {
    const j = ctx.findJobById(ctx.getSelectedJobId(), q, jobs);
    const snapshot = ctx.getSnapshot();

    if (mode === "playground") {
      sidebarState.modeInspect = { mode: "empty", message: "Use the Playground gallery, drag-to-seek bar, and 2-Video Compare panel to inspect outputs and live diffs." };
      return;
    }

    if (mode === "edit") {
      if (!j) {
        sidebarState.modeInspect = { mode: "empty", message: "Select a clip in Edit to preview it inline." };
        return;
      }
      const isImg = isImagePath(j.source_path);
      const isMock = String(j.source_path || "").startsWith("mock://");
      const info = jobVideoInfo(j);
      sidebarState.modeInspect = {
        mode: "edit",
        jobId: j.id,
        fileName: jobFileName(j),
        sourcePath: j.source_path,
        bytesLabel: fmtBytes(j.input_bytes),
        isImage: isImg,
        isMock,
        mediaUrl: jobMediaStreamUrl(j.id),
        metaSummary: isImg ? "Image" : `${info.res} · ${info.codec} · ${fmtDuration(info.dur)}`,
        loadPoster: (jobId) => ctx.getJobPosterForJob(jobId),
        onOpenExternal: () => {
          void ctx.invoke("open_output_player", { path: j.source_path }).catch((err) => showToast(String(err), "warn"));
        },
      };
      return;
    }

    if (mode === "organize") {
      if (!j) {
        sidebarState.modeInspect = { mode: "empty", message: "Select a file in Organize to play it inline or edit tags." };
        return;
      }
      const existingOv = ctx.getOrganizeOverview();
      const tags = (existingOv && ctx.getOrganizeOverviewQueueId() === q.id ? existingOv.job_tags?.[j.id] : []) || [];
      const isImg = isImagePath(j.source_path);
      const isMock = String(j.source_path || "").startsWith("mock://");
      const info = jobVideoInfo(j);
      sidebarState.modeInspect = {
        mode: "organize",
        jobId: j.id,
        fileName: jobFileName(j),
        sourcePath: j.source_path,
        bytesLabel: fmtBytes(j.input_bytes),
        isImage: isImg,
        isMock,
        mediaUrl: jobMediaStreamUrl(j.id),
        metaSummary: isImg ? "Image" : `${info.res} · ${fmtDuration(info.dur)}`,
        tags,
        loadPoster: (jobId) => ctx.getJobPosterForJob(jobId),
        onOpenExternal: () => {
          void ctx.invoke("open_output_player", { path: j.source_path }).catch((err) => showToast(String(err), "warn"));
        },
        onUntag: (tagName) => {
          void (async () => {
            await ctx.invoke("tab_untag_resource", { jobId: j.id, tagName });
            await ctx.loadOrganizeOverview(q.id, true);
          })();
        },
        onAddTag: (tagName) => {
          void (async () => {
            await ctx.invoke("tab_tag_resources", { jobIds: [j.id], tagNames: [tagName] });
            await ctx.loadOrganizeOverview(q.id, true);
          })();
        },
      };
      return;
    }

    if (!j) {
      sidebarState.modeInspect = { mode: "empty", message: "Select an item on the left to inspect it." };
      return;
    }

    if (mode === "repair") {
      const rState = snapshot?.tab_repair_items?.[j.id];
      const diag = rState?.diagnosis;
      const rep = rState?.report;
      const protoBase = navigator.userAgent.includes("Windows") ? "http://preview.localhost" : "preview://localhost";
      const winner = rep?.candidates.find((candidate) => candidate.strategy_name === rep.selected_strategy);
      sidebarState.modeInspect = {
        mode: "repair",
        jobId: j.id,
        fileName: jobFileName(j),
        diagnosis: diag ? {
          fileSizeLabel: fmtBytes(diag.file_size),
          sha256Short: diag.sha256.slice(0, 14),
          anomalies: diag.anomalies,
          atomsSummary: diag.atoms.slice(0, 8).map((a) => `${a.tag}(${fmtBytes(a.declared_size)})`).join(" → "),
        } : null,
        previewSheetUrl: rState?.preview_sheet_filename ? `${protoBase}/${encodeURIComponent(rState.preview_sheet_filename)}` : null,
        report: rep ? {
          selectedStrategy: rep.selected_strategy || "—",
          frames: String(winner?.decoded_video_frames ?? "—"),
          durationLabel: fmtDuration(winner?.recovered_duration_secs || 0),
          integrityLabel: rep.input_untouched_verified ? "Verified ✓" : "Checked",
        } : null,
        onExportJson: () => {
          void (async () => {
            const dest = await ctx.dialog.save({ defaultPath: `${jobFileName(j)}.recovery.json` });
            if (dest) void ctx.invoke("export_tab_repair_report", { jobId: j.id, destPath: dest, format: "json" });
          })();
        },
        onExportTxt: () => {
          void (async () => {
            const dest = await ctx.dialog.save({ defaultPath: `${jobFileName(j)}.recovery.txt` });
            if (dest) void ctx.invoke("export_tab_repair_report", { jobId: j.id, destPath: dest, format: "txt" });
          })();
        },
      };
      return;
    }

    const dec = ctx.jobDecision(j);
    const info = jobVideoInfo(j);
    const stamps = [0.10, 0.25, 0.40, 0.60, 0.75, 0.90];
    const storyboardKey = ctx.storyboardCacheKey(j);
    const curSbKey = ctx.getCurrentStoryboardInspectionKey();
    if (curSbKey !== storyboardKey) {
      if (curSbKey) ctx.clearStoryboardUiCache(curSbKey);
      ctx.clearStoryboardUiCache(storyboardKey);
      ctx.setCurrentStoryboardInspectionKey(storyboardKey);
    }
    const cachedUrls = ctx.storyboardCache.get(storyboardKey) ?? null;
    const sbErr = ctx.storyboardErrorByJob.get(storyboardKey) ?? null;

    sidebarState.modeInspect = {
      mode: "explore",
      jobId: j.id,
      fileName: jobFileName(j),
      metaLine: `${fmtBytes(j.input_bytes)} · ${fmtDuration(info.dur)} · ${info.codec}${info.mbps > 0 ? " " + info.mbps + " Mbps" : ""}`,
      decision: dec,
      stamps,
      cachedUrls,
      storyboardError: sbErr,
      onRetryStoryboard: () => {
        ctx.clearStoryboardUiCache(storyboardKey);
        renderSidebar();
      },
      onPreview15s: () => ctx.openSamplePreviewModal(j),
      onSetDecision: (next) => {
        void ctx.setJobDecision({ jobId: j.id, decision: next });
      },
      onForwardOne: () => ctx.openForwardModal([j.id], dec === "repair" ? "repair" : "encode", "selected file", false),
    };

    if (!cachedUrls && !sbErr && !ctx.storyboardInflight.has(storyboardKey)) {
      void ctx.loadRealStoryboardFrames(j, info.dur || 0, stamps, storyboardKey);
    }
  }

  function buildOptimisticQueue(base: QueueTab, patch: QueueSettingsPatch): QueueTab {
    const nextRecipe: EncodeRecipe = {
      ...patch.recipe,
      compat_overrides: patch.recipe.compat_overrides ? { ...patch.recipe.compat_overrides } : undefined,
    };
    const nextOutput = { ...defaultOutputConfig(), ...patch.output_config };
    const changed =
      JSON.stringify(base.recipe) !== JSON.stringify(nextRecipe) ||
      base.priority !== patch.priority ||
      base.recursive_import !== patch.recursive_import ||
      base.destination_root !== patch.destination_root ||
      JSON.stringify(base.output_config) !== JSON.stringify(nextOutput) ||
      base.keep_awake !== patch.keep_awake ||
      base.error_policy !== patch.error_policy ||
      base.min_savings_enabled !== patch.min_savings_enabled ||
      Math.abs((base.min_savings_pct ?? 0) - patch.min_savings_pct) > Number.EPSILON ||
      Math.abs((base.min_savings_mb ?? 0) - patch.min_savings_mb) > Number.EPSILON ||
      base.cleanup_policy !== patch.cleanup_policy ||
      base.full_decode_verify !== patch.full_decode_verify;
    return {
      ...base,
      recipe: nextRecipe,
      priority: patch.priority,
      recursive_import: patch.recursive_import,
      destination_root: patch.destination_root,
      output_config: nextOutput,
      keep_awake: patch.keep_awake,
      error_policy: patch.error_policy,
      min_savings_enabled: patch.min_savings_enabled,
      min_savings_pct: patch.min_savings_pct,
      min_savings_mb: patch.min_savings_mb,
      cleanup_policy: patch.cleanup_policy,
      full_decode_verify: patch.full_decode_verify,
      profile_id: changed ? null : base.profile_id,
      profile_name: changed ? null : base.profile_name,
    };
  }

  function mergeQueueSettings(live: QueueTab, draft: QueueTab): QueueTab {
    // Keep server-owned metadata (title, running/paused, mode, tab order).
    return {
      ...live,
      recipe: draft.recipe,
      priority: draft.priority,
      recursive_import: draft.recursive_import,
      destination_root: draft.destination_root,
      output_config: draft.output_config,
      keep_awake: draft.keep_awake,
      error_policy: draft.error_policy,
      min_savings_enabled: draft.min_savings_enabled,
      min_savings_pct: draft.min_savings_pct,
      min_savings_mb: draft.min_savings_mb,
      cleanup_policy: draft.cleanup_policy,
      full_decode_verify: draft.full_decode_verify,
      profile_id: draft.profile_id,
      profile_name: draft.profile_name,
    };
  }

  function applyQueueToSnapshot(id: string, nextQueue: QueueTab): void {
    const latestSnap = ctx.getSnapshot();
    if (!latestSnap) return;
    const index = latestSnap.queues.findIndex((entry) => entry.id === id);
    if (index < 0) return;
    latestSnap.queues[index] = mergeQueueSettings(latestSnap.queues[index], nextQueue);
    if (ctx.activeQueue()?.id === id) renderSidebar();
  }

  function reconcilePendingQueueSettings(snap: AppSnapshot, startedSeq: number): void {
    if (pendingQueueSettings.size === 0) return;
    for (const [qid, entry] of Array.from(pendingQueueSettings.entries())) {
      const index = snap.queues.findIndex((q) => q.id === qid);
      if (index < 0) {
        pendingQueueSettings.delete(qid);
        continue;
      }
      if (entry.inFlight > 0 || startedSeq < entry.minSnapshotSeq) {
        snap.queues[index] = mergeQueueSettings(snap.queues[index], entry.queue);
      } else {
        pendingQueueSettings.delete(qid);
      }
    }
  }

  function selectProfileForQueue(id: string, profileId: string | null): Promise<void> {
    const snapshot = ctx.getSnapshot();
    const baseQueue = pendingQueueSettings.get(id)?.queue ?? snapshot?.queues.find((entry) => entry.id === id);
    if (!baseQueue) return Promise.resolve();
    const prevPending = pendingQueueSettings.get(id);
    const myVersion = (prevPending?.version ?? 0) + 1;
    const profile = profileId ? snapshot?.profiles.find((p) => p.id === profileId) ?? null : null;
    if (profileId && !profile) return Promise.reject(new Error("Workflow profile no longer exists."));
    // Mirror AppService::apply_profile_to_queue, not just the label. Otherwise a
    // quick edit queued behind this request writes the previous recipe back.
    const optimistic: QueueTab = {
      ...(profile ? buildOptimisticQueue(baseQueue, profile) : baseQueue),
      profile_id: profileId,
      profile_name: profile?.name ?? null,
    };
    pendingQueueSettings.set(id, {
      queue: optimistic,
      version: myVersion,
      inFlight: (prevPending?.inFlight ?? 0) + 1,
      minSnapshotSeq: Number.MAX_SAFE_INTEGER,
    });
    applyQueueToSnapshot(id, optimistic);

    const previous = settingsWrites.get(id) ?? Promise.resolve();
    const write = previous.catch(() => {}).then(async () => {
      try {
        const updated = await ctx.invoke<QueueTab>("select_profile_for_queue", { queueId: id, profileId });
        const cur = pendingQueueSettings.get(id);
        if (cur) {
          cur.inFlight = Math.max(0, cur.inFlight - 1);
          if (cur.version === myVersion && updated?.id === id) {
            cur.queue = updated;
            cur.minSnapshotSeq = ctx.getSnapshotSeq() + 1;
            applyQueueToSnapshot(id, updated);
          }
        } else if (updated?.id === id) {
          applyQueueToSnapshot(id, updated);
        }
      } catch (err) {
        const cur = pendingQueueSettings.get(id);
        if (cur) {
          cur.inFlight = Math.max(0, cur.inFlight - 1);
          if (cur.version === myVersion) {
            pendingQueueSettings.delete(id);
            void ctx.refreshSnapshot();
          }
        }
        throw err;
      }
    });
    settingsWrites.set(id, write);
    return write.finally(() => {
      if (settingsWrites.get(id) === write) settingsWrites.delete(id);
    });
  }

  function patchActiveQueueSettings(mutator: (patch: QueueSettingsPatch) => void, queueId?: string): Promise<void> {
    const active = ctx.activeQueue();
    if (!active || (queueId && active.id !== queueId)) return Promise.resolve();
    return patchQueueSettings(active.id, mutator);
  }

  function patchQueueSettings(id: string, mutator: (patch: QueueSettingsPatch) => void): Promise<void> {
    const snapshot = ctx.getSnapshot();
    const baseQueue = pendingQueueSettings.get(id)?.queue ?? snapshot?.queues.find((entry) => entry.id === id);
    if (!baseQueue) return Promise.resolve();

    const patch: QueueSettingsPatch = {
      recipe: {
        ...baseQueue.recipe,
        compat_overrides: baseQueue.recipe.compat_overrides ? { ...baseQueue.recipe.compat_overrides } : undefined,
      },
      priority: baseQueue.priority,
      recursive_import: baseQueue.recursive_import,
      destination_root: baseQueue.destination_root,
      output_config: { ...defaultOutputConfig(), ...baseQueue.output_config },
      keep_awake: baseQueue.keep_awake,
      error_policy: baseQueue.error_policy,
      min_savings_enabled: baseQueue.min_savings_enabled,
      min_savings_pct: baseQueue.min_savings_pct,
      min_savings_mb: baseQueue.min_savings_mb || 0,
      cleanup_policy: baseQueue.cleanup_policy,
      full_decode_verify: baseQueue.full_decode_verify,
    };
    mutator(patch);
    patch.recipe.is_custom = isCustomRecipe(patch.recipe);

    const optimistic = buildOptimisticQueue(baseQueue, patch);
    // A change event after a completed debounced write is a no-op.
    if (JSON.stringify(optimistic) === JSON.stringify(baseQueue)) {
      return settingsWrites.get(id) ?? Promise.resolve();
    }
    const prevPending = pendingQueueSettings.get(id);
    const myVersion = (prevPending?.version ?? 0) + 1;
    pendingQueueSettings.set(id, {
      queue: optimistic,
      version: myVersion,
      inFlight: (prevPending?.inFlight ?? 0) + 1,
      minSnapshotSeq: Number.MAX_SAFE_INTEGER,
    });
    applyQueueToSnapshot(id, optimistic);

    const previous = settingsWrites.get(id) ?? Promise.resolve();
    const write = previous.catch(() => {}).then(async () => {
      try {
        const updated = await ctx.invoke<QueueTab>("update_queue_settings", { queueId: id, patch });
        const cur = pendingQueueSettings.get(id);
        if (cur) {
          cur.inFlight = Math.max(0, cur.inFlight - 1);
          if (cur.version === myVersion && updated?.id === id) {
            const changed = JSON.stringify(cur.queue) !== JSON.stringify(updated);
            cur.queue = updated;
            cur.minSnapshotSeq = ctx.getSnapshotSeq() + 1;
            if (changed) {
              applyQueueToSnapshot(id, updated);
            }
          }
        } else if (updated?.id === id) {
          applyQueueToSnapshot(id, updated);
        }
      } catch (err) {
        const cur = pendingQueueSettings.get(id);
        if (cur) {
          cur.inFlight = Math.max(0, cur.inFlight - 1);
          if (cur.version === myVersion) {
            pendingQueueSettings.delete(id);
            void ctx.refreshSnapshot();
          }
        }
        throw err;
      }
    });
    settingsWrites.set(id, write);
    return write.finally(() => {
      if (settingsWrites.get(id) === write) settingsWrites.delete(id);
    });
  }

  function syncRunningEncodes() {
    const snapshot = ctx.getSnapshot();
    if (!snapshot) {
      ctx.encodeRunOrder.clear();
      chromeState.runningEncodes = [];
      return;
    }
    const activeStatuses = new Set(["encoding", "verifying", "publishing"]);
    const progByJob = new Map<string, JobProgressEvent>();
    if (Array.isArray(snapshot.active_progresses)) {
      for (const p of snapshot.active_progresses) progByJob.set(p.job_id, p);
    }
    if (snapshot.active_progress && !progByJob.has(snapshot.active_progress.job_id)) {
      progByJob.set(snapshot.active_progress.job_id, snapshot.active_progress);
    }
    const activeJobs = snapshot.jobs.filter((j) => activeStatuses.has(j.status));
    const activeIds = new Set(activeJobs.map((j) => j.id));
    for (const id of Array.from(ctx.encodeRunOrder.keys())) {
      if (!activeIds.has(id)) ctx.encodeRunOrder.delete(id);
    }
    const unseen = activeJobs.filter((j) => !ctx.encodeRunOrder.has(j.id));
    unseen.sort((a, b) => {
      const ea = progByJob.get(a.id)?.elapsed_secs ?? 0;
      const eb = progByJob.get(b.id)?.elapsed_secs ?? 0;
      if (Math.abs(eb - ea) > 0.001) return eb - ea;
      if (a.position !== b.position) return a.position - b.position;
      return a.id.localeCompare(b.id);
    });
    for (const j of unseen) {
      ctx.encodeRunOrder.set(j.id, nextEncodeRunSeq++);
    }
    activeJobs.sort((a, b) => (ctx.encodeRunOrder.get(a.id) ?? 0) - (ctx.encodeRunOrder.get(b.id) ?? 0));
    const queueNames = new Map(snapshot.queues.map((q) => [q.id, q.name]));
    chromeState.runningEncodes = activeJobs.map((job) => {
      const prog = progByJob.get(job.id);
      const pct = job.status === "verifying" || job.status === "publishing"
        ? 99
        : (prog && prog.duration_secs && prog.duration_secs > 0
          ? Math.round(encodingProgressPct(prog.out_time_secs, prog.duration_secs))
          : null);
      const speedLabel = prog?.speed && prog.speed > 0 ? `${prog.speed.toFixed(2)}×` : "";
      const etaLabel = prog?.eta_secs && prog.eta_secs > 0 ? `ETA ${fmtDuration(prog.eta_secs)}` : "";
      const qid = job.queue_id;
      const jid = job.id;
      return {
        jobId: jid,
        queueId: qid,
        queueName: queueNames.get(qid) || "Queue",
        fileName: jobFileName(job),
        percent: pct,
        speedLabel,
        etaLabel,
        status: job.status,
        select: () => {
          void (async () => {
            if (ctx.getCurrentPlatformView() !== "transcode") {
              emitAppEvent("ms-request-switch-view", { view: "transcode" });
            }
            const curSnap = ctx.getSnapshot();
            if (curSnap && curSnap.active_queue_id !== qid) {
              await ctx.invoke("set_active_queue", { queueId: qid }).catch((err) => showToast(String(err), "warn"));
              await ctx.refreshSnapshot();
            }
            const targetQ = ctx.getSnapshot()?.queues.find((x) => x.id === qid);
            if (targetQ) {
              if (activeMode(targetQ) !== "encode") {
                await ctx.invoke("set_queue_tab_type", { queueId: targetQ.id, tabType: "encode" }).catch((err) => showToast(String(err), "warn"));
                await ctx.refreshSnapshot();
              }
              ctx.setActiveEncodeSubView(targetQ, "queue");
            }
            ctx.setSelectedJobId(jid);
            ctx.setSidebarMode("job");
            ctx.renderWorkspace();
            ctx.renderActionBar();
            renderSidebar();
          })();
        },
      };
    });
  }

  function syncFooterTasks() {
    syncRunningEncodes();
    ctx.syncTaskbarProgress();
    const tasks: typeof chromeState.footerTasks = [];
    for (const [qid, st] of ctx.importScanByQueue.entries()) {
      const p = st.progress;
      const done = p ? (p.probed || p.discovered || 0) : 0;
      const total = p?.total ?? 0;
      const pct = total > 0 ? Math.min(100, Math.round((done / total) * 100)) : null;
      tasks.push({
        id: `import-${qid}`,
        label: total > 0 ? `Importing ${done.toLocaleString()}/${total.toLocaleString()}` : `Scanning ${st.queueName}…`,
        detail: p?.current_file || st.queueName,
        percent: pct,
        tone: "accent",
      });
    }
    for (const qid of ctx.rescanningQueues) {
      const rp = ctx.rescanProgressByKey.get(qid);
      const stageLabel = rp?.stage
        ? `Rescan: ${rp.stage}`
        : rp && rp.dirs_checked > 0
          ? `Rescanning (${rp.dirs_checked} dirs)`
          : "Rescanning folders…";
      tasks.push({
        id: `rescan-${qid}`,
        label: stageLabel,
        detail: rp?.detail || rp?.current_dir,
        percent: rp ? rp.percent : null,
        tone: "accent",
      });
    }
    for (const key of ctx.rescanningTargets) {
      const rp = ctx.rescanProgressByKey.get(key);
      const pathPart = key.split("::")[1] || "";
      const shortName = pathPart.split(/[/\\]/).filter(Boolean).pop() || "folder";
      const stageLabel = rp?.stage
        ? `${shortName}: ${rp.stage}`
        : rp && rp.dirs_checked > 0
          ? `Rescanning ${shortName} (${rp.dirs_checked} dirs)`
          : `Rescanning ${shortName}…`;
      tasks.push({
        id: `rescan-target-${key}`,
        label: stageLabel,
        detail: rp?.detail || rp?.current_dir || pathPart,
        percent: rp ? rp.percent : null,
        tone: "accent",
      });
    }
    if (ctx.removingSourceTargets.size > 0) {
      tasks.push({ id: "remove-source", label: "Removing source from tab…", percent: null, tone: "neutral" });
    }
    for (const qid of ctx.dedupeScanningQueues) {
      const dp = ctx.tabDedupeProgressByQueue.get(qid);
      const pct = dp && typeof dp.pct === "number" ? Math.round(dp.pct) : null;
      tasks.push({
        id: `dedupe-${qid}`,
        label: dp?.phase ? `Duplicates: ${dp.phase}` : "Scanning duplicates…",
        detail: dp?.current_file,
        percent: pct,
        tone: "neutral",
      });
    }
    if (ctx.ocrScanningQueues.size > 0) {
      const firstQid = Array.from(ctx.ocrScanningQueues)[0];
      const tp = ctx.tabTagExtractProgressByQueue.get(firstQid);
      const pct = tp?.total ? Math.max(0, Math.min(100, Math.round(tp.percent || 0))) : null;
      const spd = tp?.speed_per_sec ? formatExtractSpeed(tp.speed_per_sec) : "";
      const eta = tp?.eta_secs != null ? formatExtractEta(tp.eta_secs) : "";
      const extra = [spd, eta].filter(Boolean).join(" · ");
      tasks.push({
        id: "ocr-scan",
        label: extra ? `Extracting tags (${extra})…` : "Extracting tags…",
        detail: tp?.current_file,
        percent: pct,
        tone: "accent",
      });
    }
    if (ctx.faceScanningQueues.size > 0) {
      tasks.push({ id: "face-scan", label: "Detecting people…", percent: null, tone: "neutral" });
    }
    const snapshot = ctx.getSnapshot();
    const repairItems = snapshot?.tab_repair_items ? Object.values(snapshot.tab_repair_items) : [];
    const repairingCount = repairItems.filter((r) => r.status === "diagnosing" || r.status === "recovering").length;
    if (repairingCount > 0 || ctx.repairLiveProgress.size > 0) {
      const firstLive = Array.from(ctx.repairLiveProgress.values())[0];
      const pct = firstLive && firstLive.total_bytes > 0 ? Math.max(0, Math.min(100, Math.round((firstLive.bytes_scanned / firstLive.total_bytes) * 100))) : null;
      const count = Math.max(repairingCount, ctx.repairLiveProgress.size);
      tasks.push({
        id: "tab-repair",
        label: firstLive?.stage ? `Repairing: ${firstLive.stage}` : `Repairing ${count} clip${count === 1 ? "" : "s"}…`,
        percent: pct,
        tone: "accent",
      });
    }
    if (settingsView.ocrDownloading) {
      const pct = settingsView.ocrDownloadProgress?.percent ?? null;
      tasks.push({ id: "ocr-dl", label: "Downloading OCR models…", percent: pct, tone: "accent" });
    }
    if (settingsView.visionDownloading) {
      const pct = settingsView.visionDownloadProgress?.percent ?? null;
      tasks.push({ id: "vision-dl", label: "Downloading Vision model…", percent: pct, tone: "accent" });
    }
    if (settingsView.faceDownloading) {
      const pct = settingsView.faceDownloadProgress?.percent ?? null;
      tasks.push({ id: "face-dl", label: "Downloading Face AI models…", percent: pct, tone: "accent" });
    }
    if (settingsView.updateChecking) {
      tasks.push({ id: "update-chk", label: "Checking for updates…", percent: null, tone: "neutral" });
    }
    if (settingsView.updateDownloading) {
      const pct = settingsView.updateProgress?.percent ?? null;
      tasks.push({ id: "update-dl", label: "Downloading update…", percent: pct, tone: "accent" });
    }
    chromeState.footerTasks = tasks;
  }

  function renderFooter() {
    const snapshot = ctx.getSnapshot();
    if (!snapshot) return;
    const tools = snapshot.tools;
    const activeEncCount = snapshot.jobs.filter((job) => job.status === "encoding" || job.status === "verifying" || job.status === "publishing").length;
    const capabilities = tools.discovered ? tools.capabilities : null;
    const keepAwake = Boolean(snapshot.power_assertion_active || activeEncCount > 0);
    const tabCount = snapshot.queues.length;
    const powerTone = activeEncCount > 0 ? "active" : keepAwake ? "awake" : "idle";
    const powerStatus = activeEncCount > 0
      ? (activeEncCount > 1 ? `Encoding (${activeEncCount})` : "Encoding")
      : keepAwake ? "Awake assertion active" : "Idle";
    const workspaceSummary = `${tabCount} workspace tab${tabCount === 1 ? "" : "s"}`;

    const verMatch = capabilities?.ffmpeg_version?.match(/\b(\d+\.\d+(?:\.\d+)?)\b/);
    chromeState.footer = {
      toolsTone: capabilities ? "ok" : "err",
      toolsLabel: capabilities
        ? (verMatch ? `FFmpeg v${verMatch[1]}` : "FFmpeg ready")
        : "Install FFmpeg",
      keepAwake,
      powerTone,
      powerStatus,
      workspaceSummary,
      schedulerStatus: snapshot.scheduler_busy_reason || "",
      bgLoadingText: ctx.currentBgLoadingText(),
      cpuUsagePct: chromeState.footer.cpuUsagePct,
    };
    syncFooterTasks();
  }

  return {
    renderSidebar,
    renderQueueSetupPanel,
    renderEncodeJobDetailsPanel,
    renderModeConfigPanel,
    renderModeInspectPanel,
    patchActiveQueueSettings,
    reconcilePendingQueueSettings,
    waitForQueueSettings,
    syncRunningEncodes,
    syncFooterTasks,
    renderFooter,
  };
}
