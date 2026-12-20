<script lang="ts">
  import { onDestroy, tick, untrack } from "svelte";
  import type { DenoiseFilter, EncodeRecipe, NamedPreset } from "../app-domain";
  import { showToast } from "../chrome/chrome.svelte";
  import ProgressBar from "../components/ProgressBar.svelte";
  import SegmentedControl from "../components/SegmentedControl.svelte";
  import PlaygroundTradeoffChart from "./PlaygroundTradeoffChart.svelte";
  import { formatBytes } from "../format-media";
  import {
    buildCodecMatrices, matrixSetting, matrixSettingOptions, matrixSize, matrixQualityError, isSharedMatrixSetting,
    type MatrixCodec, type MatrixSettingDraft, type MatrixSettingKind, type MatrixSettingsDraft,
  } from "./matrix-settings";
  import {
    BUILTIN_PLAYGROUND_PRESETS,
    setPlaygroundResultRetention,
    beginPlaygroundRequest,
    finishPlaygroundRequest,
    hydratePlaygroundSessions,
    addPlaygroundSources,
    makeDefaultRecipe,
    PLAYGROUND_CRF,
    parseAxisValues,
    playgroundWorkspaceState,
    previewUrlForRelPath,
    removePlaygroundSource,
    setActivePlaygroundSource,
    type PlaygroundPresetItem,
    type PlaygroundRunMode,
    type PlaygroundRunRequest,
    type PlaygroundSavedConfig,
    type PlaygroundSavedSettingDraft,
    type PlaygroundSession,
    type PlaygroundSourceInfo,
  } from "./playground-workspace.svelte";
  import {
    computeWipePercentFromPointer,
    sampleHeatmapColor,
  } from "../preview/compare-helpers";


  // Setup state (multi-file source queue synced via playgroundWorkspaceState)
  const sourcePaths = $derived(playgroundWorkspaceState.sourcePaths);
  const selectedSourcePath = $derived(playgroundWorkspaceState.activeSourcePath);
  const sessionsBySource = $derived(playgroundWorkspaceState.sessionsBySource);
  let sourceInfo = $state<PlaygroundSourceInfo | null>(null);
  let startSecs = $state<number>(0);
  let durationSecs = $state<number>(8);
  let runMode = $state<PlaygroundRunMode>("presets");
  let runAllQueue = $state.raw<PlaygroundRunRequest[]>([]);
  let activeRunId = $state("");
  let activeRunOwner = "";
  let runFocus = "";
  let stopRequested = $state(false);
  let sourceError = $state("");
  const latest = $derived(playgroundWorkspaceState.latestSession);
  const running = $derived(Boolean(latest?.running || activeRunId));

  // Video Picker modal state
  let pickerOpen = $state<boolean>(false);
  let pickerQuery = $state<string>("");
  let pickerSelected = $state<string[]>([]);

  // In-Playground Preset Designer modal state
  let presetModalOpen = $state<boolean>(false);
  let presetEditId = $state<string | null>(null);
  let presetName = $state<string>("");
  let presetCodec = $state<"hevc" | "av1">("hevc");
  let presetContainer = $state<"mp4" | "mkv">("mp4");
  let presetCrf = $state<number>(20);
  let presetEffort = $state<string>("slow");
  let presetTenBit = $state<boolean>(true);
  let presetMaxHeight = $state<string>("orig");
  let presetDenoiseFilter = $state<DenoiseFilter>("off");
  let presetFilmGrain = $state<number>(0);
  let presetHevcDenoise = $state<number>(0);
  let presetCustomFlags = $state<string>("");
  let presetPlaygroundOnly = $state<boolean>(false);
  let presetSaving = $state<boolean>(false);
  let presetError = $state<string | null>(null);

  // Presets mode selection
  let selectedPresetIds = $state<string[]>([
    "builtin-hevc-best",
    "builtin-hevc-balanced",
    "builtin-av1-balanced",
  ]);

  let base = $state<EncodeRecipe>(makeDefaultRecipe());
  let baseId = $state("default");
  let fixedCodec = $state<MatrixCodec>("hevc");
  let sweepCodecs = $state<MatrixCodec[]>(["hevc", "av1"]);
  let codecParameterized = $state(false);
  let settingDrafts = $state<MatrixSettingsDraft>({});

  // Gallery playback, seekbar & delta state
  type GalleryViewMode = "outputs" | "delta_rgb" | "delta_heatmap";
  let galleryViewMode = $state<GalleryViewMode>("outputs");
  let deltaGain = $state<number>(8);
  let isPlayingAll = $state<boolean>(false);
  let loopEnabled = $state<boolean>(true);
  let currentTime = $state<number>(0);
  let scrubDuration = $state<number>(8);
  let isScrubbing = $state<boolean>(false);
  let scrubTrackEl = $state<HTMLDivElement | null>(null);

  // 2-Video Compare state ("orig" or variant.id)
  type CompareViewMode = "side_by_side" | "wipe";
  let pinA = $state<string | null>(null);
  let pinB = $state<string | null>(null);
  let compareViewMode = $state<CompareViewMode>("side_by_side");
  let wipePct = $state<number>(50);
  let wipeStageEl = $state<HTMLDivElement | null>(null);
  let isDraggingWipe = $state<boolean>(false);

  // Busy flags
  let startingRun = $state<boolean>(false);
  let clearingCache = $state<boolean>(false);
  const busy = $derived(startingRun || running || clearingCache);

  // DOM registries for synchronized video & delta canvas rendering
  const videoEls = new Map<string, HTMLVideoElement>();
  const deltaCanvasEls = new Map<string, HTMLCanvasElement>();
  let compareVideoA = $state<HTMLVideoElement | null>(null);
  let compareVideoB = $state<HTMLVideoElement | null>(null);
  let compareDeltaCanvas = $state<HTMLCanvasElement | null>(null);
  let compareDeltaStats = $state<{ maePct: number; psnrDb: number | null } | null>(null);
  let variantDeltaStats = $state<Record<string, { maePct: number; psnrDb: number | null }>>({});

  // Offscreen scratch canvases for fast pixel diffing
  let scratchA: HTMLCanvasElement | null = null;
  let scratchB: HTMLCanvasElement | null = null;
  let rafId: number | null = null;
  let lastDeltaRenderMs = 0;

  // Derived data from shared workspace state
  const session = $derived(playgroundWorkspaceState.session);
  const pageSize = 24;
  let resultPage = $state(0);
  const pageCount = $derived(Math.max(1, Math.ceil((session?.variants.length ?? 0) / pageSize)));
  const visiblePage = $derived(Math.min(resultPage, pageCount - 1));
  const visibleVariants = $derived((session?.variants ?? []).slice(visiblePage * pageSize, (visiblePage + 1) * pageSize));
  $effect(() => { void session?.session_id; resultPage = 0; });

  let dismissedErrorKey = $state<string | null>(null);
  const errorBannerKey = $derived(
    session?.error ? `${session.session_id}:${session.error}` : null,
  );
  const hooks = $derived(playgroundWorkspaceState.hooks);
  const tabClips = $derived.by(() => {
    const seen = new Set<string>();
    return playgroundWorkspaceState.jobs.filter((job) => {
      const path = job.source_path;
      if (!path?.trim() || path.startsWith("mock://") || seen.has(path)) return false;
      seen.add(path);
      return true;
    });
  });

  function clipVideoStream(clip: (typeof tabClips)[number]) {
    return clip.probe?.streams.find((s) => s.codec_type === "video") ?? null;
  }

  const filteredPickerClips = $derived.by(() => {
    const q = pickerQuery.trim().toLowerCase();
    if (!q) return tabClips;
    return tabClips.filter((clip) => {
      const name = (clip.source_path.split(/[\\/]/).pop() ?? clip.source_path).toLowerCase();
      const codec = (clipVideoStream(clip)?.codec_name ?? "").toLowerCase();
      return name.includes(q) || codec.includes(q);
    });
  });

  const allAvailablePresets = $derived.by((): PlaygroundPresetItem[] => {
    const items: PlaygroundPresetItem[] = [...BUILTIN_PLAYGROUND_PRESETS];
    for (const np of playgroundWorkspaceState.namedPresets) {
      items.push({
        id: `named-${np.id}`,
        label: `Preset: ${np.name}`,
        recipe: np.recipe,
      });
    }
    for (const prof of playgroundWorkspaceState.profiles) {
      items.push({
        id: `profile-${prof.id}`,
        label: `Profile: ${prof.name}`,
        recipe: prof.recipe,
      });
    }
    return items;
  });

  const selectedPresets = $derived(allAvailablePresets.filter((p) => selectedPresetIds.includes(p.id)));
  const bases = $derived(allAvailablePresets.filter((preset) => preset.recipe.family !== "remux"));
  const enabledCodecs = $derived<MatrixCodec[]>(codecParameterized ? sweepCodecs : [fixedCodec]);
  const codecMatrices = $derived(buildCodecMatrices(base, enabledCodecs, settingDrafts));
  const estimatedCount = $derived(runMode === "presets" ? selectedPresets.length : matrixSize(codecMatrices));
  const batchCount = $derived(estimatedCount * sourcePaths.length);
  const perClipError = $derived.by(() => {
    if (runMode === "presets" && selectedPresets.length !== selectedPresetIds.length) return "A preset is no longer available. Select presets again.";
    if (runMode === "presets") return estimatedCount ? "" : "Select a preset.";
    if (!enabledCodecs.length) return "Select at least one encoder.";
    const qualityError = matrixQualityError(codecMatrices);
    if (qualityError) return qualityError;
    if (codecMatrices.some((group) => group.axes.some((axis) => !axis.values.length))) return "Enter values for every parameterized setting.";
    if (!Number.isSafeInteger(estimatedCount)) return "The variant count cannot be represented.";
    if (baseId !== "default" && !bases.some((b) => b.id === baseId)) return "Choose an available base preset.";
    return "";
  });
  const batchError = $derived(!Number.isSafeInteger(batchCount) ? "The total output count cannot be represented." : "");

  function chooseBase(id: string): void {
    const preset = bases.find((item) => item.id === id);
    if (!preset && id !== "default") return;
    baseId = id;
    base = preset ? structuredClone($state.snapshot(preset.recipe)) : makeDefaultRecipe();
    fixedCodec = base.codec;
    // A newly chosen preset explicitly starts a new recipe draft.
    settingDrafts = {};
  }

  function editMatrixSetting(codec: MatrixCodec, kind: MatrixSettingKind, changes: Partial<MatrixSettingDraft>) {
    const scope = isSharedMatrixSetting(kind) ? "hevc" : codec;
    settingDrafts = {
      ...settingDrafts,
      [scope]: { ...settingDrafts[scope], [kind]: { ...matrixSetting(base, codec, kind, settingDrafts), ...changes } },
    };
  }

  function toggleSweepCodec(codec: MatrixCodec) {
    sweepCodecs = sweepCodecs.includes(codec) ? sweepCodecs.filter((item) => item !== codec) : [...sweepCodecs, codec];
  }

  const origSampleUrl = $derived(previewUrlForRelPath(session?.original_sample_rel_path));
  const readyVariants = $derived(
    visibleVariants.filter((v) => v.status === "ready" && Boolean(v.playback_rel_path))
  );

  // Hydrate saved Playground configuration and encrypted scratchpad sessions on mount
  let configHydrated = $state(false);
  let hydrateStarted = false;
  $effect(() => {
    const h = hooks;
    if (!h || hydrateStarted) return;
    hydrateStarted = true;
    void (async () => {
      try {
        const [cfg, cachedSessions] = await Promise.all([
          h.invoke<PlaygroundSavedConfig>("playground_get_config").catch(() => null),
          h.invoke<PlaygroundSession[]>("playground_list_sessions").catch(() => []),
        ]);
        if (cfg?.saved) {
          runMode = cfg.run_mode === "matrix" ? "matrix" : "presets";
          if (typeof cfg.start_secs === "number" && Number.isFinite(cfg.start_secs)) {
            startSecs = Math.max(0, cfg.start_secs);
          }
          if (typeof cfg.duration_secs === "number" && Number.isFinite(cfg.duration_secs)) {
            durationSecs = Math.max(3, Math.min(30, cfg.duration_secs));
          }
          if (Array.isArray(cfg.selected_preset_ids) && cfg.selected_preset_ids.length > 0) {
            selectedPresetIds = [...cfg.selected_preset_ids];
          }
          if (cfg.base_id) {
            const matched = bases.find((b) => b.id === cfg.base_id);
            baseId = matched ? matched.id : "default";
            base = matched ? structuredClone($state.snapshot(matched.recipe)) : makeDefaultRecipe();
          }
          if (cfg.fixed_codec === "hevc" || cfg.fixed_codec === "av1") {
            fixedCodec = cfg.fixed_codec;
          }
          codecParameterized = Boolean(cfg.codec_parameterized);
          if (Array.isArray(cfg.sweep_codecs) && cfg.sweep_codecs.length > 0) {
            sweepCodecs = cfg.sweep_codecs.filter((c): c is MatrixCodec => c === "hevc" || c === "av1");
          }
          if (cfg.matrix_drafts && typeof cfg.matrix_drafts === "object") {
            const nextDrafts: MatrixSettingsDraft = {};
            for (const [scope, kindMap] of Object.entries(cfg.matrix_drafts)) {
              if (scope !== "hevc" && scope !== "av1") continue;
              const scoped: Partial<Record<MatrixSettingKind, MatrixSettingDraft>> = {};
              for (const [kind, item] of Object.entries(kindMap ?? {})) {
                scoped[kind as MatrixSettingKind] = {
                  parameterized: Boolean(item.parameterized),
                  fixed: String(item.fixed ?? ""),
                  values: Array.isArray(item.values) ? item.values.join(", ") : "",
                };
              }
              nextDrafts[scope] = scoped;
            }
            settingDrafts = nextDrafts;
          }
        }
        if (Array.isArray(cachedSessions) && cachedSessions.length > 0) {
          hydratePlaygroundSessions(cachedSessions);
        }
      } finally {
        configHydrated = true;
      }
    })();
  });

  // Auto-save Playground configuration changes (debounced)
  let saveConfigTimer: ReturnType<typeof setTimeout> | null = null;
  $effect(() => {
    const h = hooks;
    if (!h || !configHydrated) return;
    const matrixDraftsPayload: Record<string, Record<string, PlaygroundSavedSettingDraft>> = {};
    for (const scope of ["hevc", "av1"] as const) {
      const scoped = settingDrafts[scope];
      if (!scoped) continue;
      const out: Record<string, PlaygroundSavedSettingDraft> = {};
      for (const [kind, d] of Object.entries(scoped)) {
        if (!d) continue;
        out[kind] = {
          parameterized: Boolean(d.parameterized),
          fixed: d.fixed,
          values: parseAxisValues(d.values),
        };
      }
      if (Object.keys(out).length > 0) matrixDraftsPayload[scope] = out;
    }
    const payload: PlaygroundSavedConfig = {
      saved: true,
      run_mode: runMode,
      base_id: baseId,
      start_secs: Number.isFinite(startSecs) ? startSecs : 0,
      duration_secs: Number.isFinite(durationSecs) ? durationSecs : 8,
      selected_preset_ids: [...selectedPresetIds],
      fixed_codec: fixedCodec,
      codec_parameterized: codecParameterized,
      sweep_codecs: [...sweepCodecs],
      matrix_drafts: matrixDraftsPayload,
    };
    if (saveConfigTimer) clearTimeout(saveConfigTimer);
    saveConfigTimer = setTimeout(() => {
      void h.invoke("playground_save_config", { config: payload }).catch(() => {});
    }, 280);
  });

  function toggleCrfValue(codec: MatrixCodec, crfNum: number): void {
    const draft = matrixSetting(base, codec, "crf", settingDrafts);
    const val = String(crfNum);
    if (draft.parameterized) {
      const parts = draft.values.split(/[,;\n]+/).map((p) => p.trim()).filter(Boolean);
      const exists = parts.includes(val);
      const next = exists ? parts.filter((p) => p !== val) : [...parts, val];
      editMatrixSetting(codec, "crf", { parameterized: true, values: next.join(", ") });
    } else {
      editMatrixSetting(codec, "crf", { parameterized: false, fixed: val });
    }
  }

  // Sync default source from active tab or existing session
  $effect(() => {
    if (sourcePaths.length === 0) {
      if (tabClips.length > 0) {
        addPlaygroundSources([tabClips[0].source_path], true);
      }
    } else if (!selectedSourcePath) {
      setActivePlaygroundSource(sourcePaths[0]);
    }
  });

  // Probe whenever the active source clip changes
  let lastProbedPath = "";
  $effect(() => {
    const p = selectedSourcePath;
    if (p && p !== lastProbedPath) {
      lastProbedPath = p;
      void probeSelectedSource(p);
    } else if (!p) {
      lastProbedPath = "";
      ++probeRequestSeq;
      sourceError = "";
      sourceInfo = null;
    }
  });

  // A viewed comparison is not necessarily the worker that owns this batch.
  $effect(() => {
    if (!activeRunId || startingRun || !latest || latest.session_id !== activeRunId || latest.running) return;
    const terminal = latest;
    untrack(() => {
      activeRunId = "";
      if (terminal.canceled || stopRequested || terminal.error || terminal.variants.some((v) => v.status === "failed")) {
        if (runAllQueue.length && !terminal.canceled && !stopRequested) {
          showToast(terminal.source_name + " failed. Remaining clips were not started.", "warn");
        }
        runAllQueue = [];
        stopRequested = false;
        return;
      }
      const next = runAllQueue.pop();
      if (next) void launchClip(next);
    });
  });

  // Keep scrubDuration synced with session
  $effect(() => {
    if (session?.duration_secs && session.duration_secs > 0) {
      scrubDuration = session.duration_secs;
    }
  });

  // Reset pins if a new session starts
  let lastSessionId = "";
  $effect(() => {
    const sid = session?.session_id ?? "";
    if (sid && sid !== lastSessionId) {
      lastSessionId = sid;
      isPlayingAll = false;
      currentTime = 0;
      pinA = null;
      pinB = null;
      variantDeltaStats = {};
      compareDeltaStats = null;
    }
  });

  let probeRequestSeq = 0;

  async function probeSelectedSource(path: string): Promise<void> {
    if (!path || !hooks) return;
    const reqSeq = ++probeRequestSeq;
    sourceInfo = null;
    sourceError = "";
    try {
      const info = await hooks.invoke<PlaygroundSourceInfo>("playground_probe_source", {
        sourcePath: path,
      });
      if (reqSeq !== probeRequestSeq || selectedSourcePath !== path) return;
      sourceInfo = info;
      if (info.duration_secs && info.duration_secs > 0) {
        const d = Math.min(durationSecs, info.duration_secs);
        startSecs = info.duration_secs > d ? Math.round(info.duration_secs * 0.2 * 10) / 10 : 0;
      }
    } catch (err) {
      if (reqSeq !== probeRequestSeq || selectedSourcePath !== path) return;
      sourceInfo = null;
      sourceError = String(err);
    }
  }

  async function browseSourceFile(): Promise<void> {
    if (!hooks) return;
    const owner = playgroundWorkspaceState.ownerId;
    const picked = await hooks.pickVideoFile();
    if (!picked || owner !== playgroundWorkspaceState.ownerId) return;
    addPlaygroundSources([picked], true);
  }

  let pickerButton = $state<HTMLButtonElement>();
  let pickerSearch = $state<HTMLInputElement>();
  let pickerOwner = "";
  let pickerGrid = $state<HTMLDivElement>();
  const selectedPickerPaths = $derived(new Set(pickerSelected));

  // The preview: poster protocol is cache-only. Do not send even those
  // lookups for off-screen clips or make card geometry depend on the image.
  let pickerPosters: IntersectionObserver | undefined;
  function observePickerPoster(node: HTMLImageElement, url: string) {
    const grid = node.closest(".pg-picker-grid");
    if (!grid || typeof IntersectionObserver === "undefined") return;
    const observer = pickerPosters ??= new IntersectionObserver((entries) => {
      for (const entry of entries) {
        const img = entry.target as HTMLImageElement;
        if (!entry.isIntersecting || !grid.contains(img) || !img.dataset.poster) continue;
        observer.unobserve(img);
        img.src = img.dataset.poster;
      }
    }, { root: grid });
    const update = (next: string) => {
      node.style.visibility = "hidden";
      node.removeAttribute("src");
      node.dataset.poster = next;
      observer.observe(node);
    };
    const show = () => { node.style.visibility = "visible"; };
    node.addEventListener("load", show);
    update(url);
    return {
      update,
      destroy: () => {
        observer.unobserve(node);
        node.removeEventListener("load", show);
      }
    };
  }
  $effect(() => {
    if (!pickerOpen) return;
    return () => {
      pickerPosters?.disconnect();
      pickerPosters = undefined;
    };
  });
  function openVideoPicker(): void {
    pickerOwner = playgroundWorkspaceState.ownerId;
    void tick().then(() => pickerSearch?.focus());
    pickerQuery = "";
    pickerSelected = [];
    pickerOpen = true;
  }

  function closeVideoPicker(): void {
    pickerOpen = false;
    pickerButton?.focus();
  }
  $effect(() => {
    if (pickerOpen && playgroundWorkspaceState.ownerId !== pickerOwner) pickerOpen = false;
  });

  function togglePickerPath(path: string): void {
    if (pickerSelected.includes(path)) {
      pickerSelected = pickerSelected.filter((p) => p !== path);
    } else {
      pickerSelected = [...pickerSelected, path];
    }
  }

  function selectAllVisiblePicker(): void {
    const next = new Set(pickerSelected);
    for (const clip of filteredPickerClips) {
      next.add(clip.source_path);
    }
    pickerSelected = [...next];
  }

  function clearPickerSelection(): void {
    pickerSelected = [];
  }

  function confirmVideoPicker(): void {
    if (pickerSelected.length === 0) return;
    const available = new Set(tabClips.map((clip) => clip.source_path));
    if (pickerOwner !== playgroundWorkspaceState.ownerId ||
        pickerSelected.some((path) => !available.has(path))) {
      showToast("The video list changed. Pick videos again.", "warn");
      closeVideoPicker();
      return;
    }
    addPlaygroundSources(pickerSelected, true);
    closeVideoPicker();
    pickerSelected = [];
  }

  function onWindowKeyDown(e: KeyboardEvent): void {
    if (presetModalOpen && e.key === "Escape") {
      e.preventDefault();
      closePresetModal();
      return;
    }
    if (pickerOpen && e.key === "Tab") {
      const controls = pickerSearch?.closest(".pg-picker-modal")?.querySelectorAll<HTMLElement>(
        "button:not(:disabled),input:not(:disabled)");
      if (controls?.length) {
        const first = controls[0];
        const last = controls[controls.length - 1];
        if (e.shiftKey ? document.activeElement === first : document.activeElement === last) {
          e.preventDefault();
          (e.shiftKey ? last : first).focus();
        }
      }
      return;
    }
    if (pickerOpen && e.key === "Escape") {
      e.preventDefault();
      closeVideoPicker();
    }
  }

  function recipeBrief(r: EncodeRecipe): string {
    const parts = [
      r.codec.toUpperCase(),
      `CRF ${r.crf}`,
      r.effort,
      r.ten_bit ? "10b" : "8b",
    ];
    if (r.max_height) parts.push(`${r.max_height}p`);
    if (r.denoise_filter && r.denoise_filter !== "off") parts.push(`dn:${r.denoise_filter}`);
    return parts.join(" · ");
  }

  function populateDesignerFromRecipe(r: EncodeRecipe): void {
    presetCodec = r.codec;
    presetContainer = r.container;
    presetCrf = r.crf;
    presetEffort = r.effort;
    presetTenBit = r.ten_bit;
    presetMaxHeight = r.max_height ? String(r.max_height) : "orig";
    presetDenoiseFilter = r.denoise_filter ?? "off";
    presetFilmGrain = r.film_grain ?? 0;
    presetHevcDenoise = r.hevc_denoise ?? 0;
    presetCustomFlags = r.custom_flags ?? "";
  }

  function openNewPresetModal(): void {
    presetEditId = null;
    presetName = "";
    populateDesignerFromRecipe(makeDefaultRecipe());
    presetPlaygroundOnly = false;
    presetError = null;
    presetModalOpen = true;
  }

  function openEditPresetModal(np: NamedPreset): void {
    presetEditId = np.id;
    presetName = np.name;
    populateDesignerFromRecipe(np.recipe);
    presetPlaygroundOnly = Boolean(np.playground_only);
    presetError = null;
    presetModalOpen = true;
  }

  function openSaveVariantAsPresetModal(recipe: EncodeRecipe, suggestedName: string): void {
    presetEditId = null;
    presetName = uniqueCopyName(suggestedName, false);
    populateDesignerFromRecipe(recipe);
    presetPlaygroundOnly = false;
    presetError = null;
    presetModalOpen = true;
  }

  function closePresetModal(): void {
    if (presetSaving) return;
    presetModalOpen = false;
    presetError = null;
  }

  function onDesignerCodecChange(nextCodec: "hevc" | "av1"): void {
    if (presetCodec === nextCodec) return;
    presetCodec = nextCodec;
    if (nextCodec === "hevc") {
      if (["4", "5", "6", "7", "8"].includes(presetEffort.trim())) presetEffort = "slow";
      if (presetCrf >= 25) presetCrf = 20;
    } else {
      if (["fast", "medium", "slow", "slower"].includes(presetEffort.trim().toLowerCase())) {
        presetEffort = "5";
      }
      if (presetCrf <= 22) presetCrf = 27;
    }
  }

  function uniqueCopyName(base: string, appendCopy = true): string {
    const clean = base.replace(/^Preset:\s*/i, "").replace(/^Profile:\s*/i, "").trim() || "Preset";
    const existing = new Set(playgroundWorkspaceState.namedPresets.map((p) => p.name.toLowerCase()));
    const first = appendCopy ? `${clean} Copy` : clean;
    if (!existing.has(first.toLowerCase())) return first;
    for (let i = 2; i < 100; i++) {
      const cand = appendCopy ? `${clean} Copy ${i}` : `${clean} (${i})`;
      if (!existing.has(cand.toLowerCase())) return cand;
    }
    return `${clean} ${Date.now()}`;
  }

  function autoSelectNamedPreset(id: string): void {
    const key = `named-${id}`;
    if (!selectedPresetIds.includes(key)) {
      selectedPresetIds = [...selectedPresetIds, key];
    }
  }

  async function submitPresetModal(): Promise<void> {
    if (!hooks || presetSaving) return;
    const trimmed = presetName.trim();
    if (!trimmed) {
      presetError = "Preset name cannot be empty.";
      return;
    }
    const parsedMaxH = presetMaxHeight === "orig" ? null : Number(presetMaxHeight);
    const flags = presetCustomFlags.trim();
    const recipe = makeDefaultRecipe({
      codec: presetCodec,
      container: presetContainer,
      crf: Math.max(0, Math.min(63, Math.round(Number(presetCrf) || 20))),
      effort: presetEffort.trim() || (presetCodec === "av1" ? "5" : "slow"),
      ten_bit: presetTenBit,
      aq_mode: presetCodec === "hevc" ? 2 : null,
      max_height: parsedMaxH && Number.isFinite(parsedMaxH) && parsedMaxH > 0 ? parsedMaxH : null,
      denoise_filter: presetDenoiseFilter,
      film_grain: presetCodec === "av1" && presetFilmGrain > 0 ? Math.round(presetFilmGrain) : null,
      hevc_denoise: presetCodec === "hevc" && presetHevcDenoise > 0 ? Math.round(presetHevcDenoise) : null,
      custom_flags: flags.length > 0 ? flags : null,
      is_custom: true,
      preset_name: trimmed,
    });

    presetSaving = true;
    presetError = null;
    try {
      const saved = await hooks.invoke<NamedPreset>("save_named_preset", {
        id: presetEditId,
        name: trimmed,
        recipe,
        playgroundOnly: presetPlaygroundOnly,
      });
      await hooks.refreshSnapshot?.();
      autoSelectNamedPreset(saved.id);
      presetModalOpen = false;
    } catch (err) {
      presetError = String(err);
    } finally {
      presetSaving = false;
    }
  }

  async function duplicatePreset(
    baseName: string,
    recipe: EncodeRecipe,
    playgroundOnly = false
  ): Promise<void> {
    if (!hooks) return;
    const copyName = uniqueCopyName(baseName, true);
    try {
      const saved = await hooks.invoke<NamedPreset>("save_named_preset", {
        id: null,
        name: copyName,
        recipe: { ...recipe, is_custom: true, preset_name: copyName },
        playgroundOnly,
      });
      await hooks.refreshSnapshot?.();
      autoSelectNamedPreset(saved.id);
    } catch (err) {
      showToast(String(err), "warn");
    }
  }

  async function togglePresetPlaygroundOnly(np: NamedPreset): Promise<void> {
    if (!hooks) return;
    const next = !np.playground_only;
    try {
      await hooks.invoke<NamedPreset>("set_named_preset_playground_only", {
        id: np.id,
        playgroundOnly: next,
      });
      await hooks.refreshSnapshot?.();
    } catch (err) {
      showToast(String(err), "warn");
    }
  }

  async function deleteSavedPreset(np: NamedPreset): Promise<void> {
    if (!hooks) return;
    try {
      await hooks.invoke("delete_named_preset", { id: np.id });
      selectedPresetIds = selectedPresetIds.filter((id) => id !== `named-${np.id}`);
      await hooks.refreshSnapshot?.();
    } catch (err) {
      showToast(String(err), "warn");
    }
  }

  function clipStatusFor(path: string): "running" | "ready" | "failed" | "idle" {
    const s = sessionsBySource[path];
    if (!s) return "idle";
    if (s.running) return "running";
    if (s.error || s.variants.some((v) => v.status === "failed")) return "failed";
    if (s.variants.some((v) => v.status === "ready")) return "ready";
    return "idle";
  }

  function togglePresetId(id: string): void {
    if (selectedPresetIds.includes(id)) {
      selectedPresetIds = selectedPresetIds.filter((x) => x !== id);
    } else {
      selectedPresetIds = [...selectedPresetIds, id];
    }
  }

  async function startPlaygroundRun(all = false): Promise<void> {
    if (!hooks || busy || perClipError || (all && batchError) || !selectedSourcePath || sourceError) return;
    const paths = all ? [...sourcePaths] : [selectedSourcePath];
    setPlaygroundResultRetention(paths.length);
    // Snapshot every nested recipe field, all values, and the ordered source
    // set once. Editing controls during a run only changes the next experiment.
    const template: PlaygroundRunRequest = {
      source_path: paths[0],
      start_secs: Number.isFinite(startSecs) ? Math.max(0, startSecs) : 0,
      duration_secs: Number.isFinite(durationSecs) ? Math.max(3, Math.min(30, durationSecs)) : 8,
      mode: runMode,
      base_recipe: base,
      presets: runMode === "presets" ? selectedPresets : [],
      axis_a: null, axis_b: null, extra_axes: [],
      codec_matrices: runMode === "matrix" ? codecMatrices : [],
      batch_source_paths: paths,
    };
    const frozen = $state.snapshot(template);
    activeRunOwner = playgroundWorkspaceState.ownerId;
    runFocus = selectedSourcePath;
    stopRequested = false;
    runAllQueue = paths.slice(1).reverse().map((source_path) => ({ ...frozen, source_path }));
    await launchClip(frozen);
  }

  async function launchClip(request: PlaygroundRunRequest): Promise<void> {
    if (!hooks) return;
    if (activeRunOwner === playgroundWorkspaceState.ownerId && selectedSourcePath === runFocus
        && sourcePaths.includes(request.source_path)) {
      setActivePlaygroundSource(request.source_path);
      runFocus = request.source_path;
    }
    startingRun = true;
    beginPlaygroundRequest(request.source_path);
    try {
      const started = await hooks.invoke<PlaygroundSession>("playground_start_run", { req: request });
      if (!started?.session_id || started.source_path !== request.source_path) {
        throw new Error("Playground did not acknowledge the selected clip.");
      }
      finishPlaygroundRequest(started);
      activeRunId = started.session_id;
      if (stopRequested && started.running) await hooks.invoke("playground_cancel_run");
    } catch (err) {
      finishPlaygroundRequest();
      runAllQueue = [];
      stopRequested = false;
      showToast(String(err), "warn");
    } finally {
      startingRun = false;
    }
  }

  async function stopPlaygroundRun(): Promise<void> {
    if (!hooks || stopRequested) return;
    runAllQueue = [];
    stopRequested = true;
    if (startingRun) return;
    try {
      await hooks.invoke("playground_cancel_run");
    } catch (err) {
      stopRequested = false;
      showToast(String(err), "warn");
    }
  }

  async function clearPlaygroundCache(): Promise<void> {
    if (!hooks || busy) return;
    clearingCache = true;
    runAllQueue = [];
    pauseAllVideos();
    try {
      const freed = await hooks.invoke<number>("playground_clear_cache");
      playgroundWorkspaceState.session = null;
      playgroundWorkspaceState.latestSession = null;
      playgroundWorkspaceState.sessionsBySource = {};
      pinA = null;
      pinB = null;
      variantDeltaStats = {};
      compareDeltaStats = null;
      showToast(
        freed > 0
          ? `Cleared Playground cache (${formatBytes(freed)} freed).`
          : "Playground cache cleared.",
        "info"
      );
    } catch (err) {
      showToast(String(err), "warn");
    } finally {
      clearingCache = false;
    }
  }

  function registerVideo(node: HTMLVideoElement, key: string) {
    videoEls.set(key, node);
    return {
      update(nextKey: string) {
        if (nextKey !== key) {
          videoEls.delete(key);
          key = nextKey;
          videoEls.set(key, node);
        }
      },
      destroy() {
        videoEls.delete(key);
      },
    };
  }

  function registerDeltaCanvas(node: HTMLCanvasElement, key: string) {
    deltaCanvasEls.set(key, node);
    return {
      update(nextKey: string) {
        if (nextKey !== key) {
          deltaCanvasEls.delete(key);
          key = nextKey;
          deltaCanvasEls.set(key, node);
        }
      },
      destroy() {
        deltaCanvasEls.delete(key);
      },
    };
  }

  function allActiveVideos(): HTMLVideoElement[] {
    const list: HTMLVideoElement[] = [];
    for (const v of videoEls.values()) list.push(v);
    if (compareVideoA) list.push(compareVideoA);
    if (compareVideoB) list.push(compareVideoB);
    return list;
  }

  function playAllVideos(): void {
    const videos = allActiveVideos();
    if (videos.length === 0) return;
    const t = Math.max(0, Math.min(scrubDuration, currentTime));
    for (const v of videos) {
      if (Math.abs((v.currentTime || 0) - t) > 0.08) {
        try { v.currentTime = t; } catch {}
      }
      v.loop = loopEnabled;
      void v.play().catch(() => {});
    }
    isPlayingAll = true;
    ensureRafLoop();
  }

  function pauseAllVideos(): void {
    for (const v of allActiveVideos()) {
      try { v.pause(); } catch {}
    }
    isPlayingAll = false;
    renderAllDeltasOnce();
  }

  function togglePlayAll(): void {
    if (isPlayingAll) pauseAllVideos();
    else playAllVideos();
  }

  function seekAllTo(targetSecs: number): void {
    const clamped = Math.max(0, Math.min(scrubDuration, targetSecs));
    currentTime = clamped;
    for (const v of allActiveVideos()) {
      try {
        v.currentTime = clamped;
      } catch {}
    }
    // Redraw deltas once seeked frames decode
    requestAnimationFrame(() => renderAllDeltasOnce());
    setTimeout(() => renderAllDeltasOnce(), 120);
  }

  function stepSeek(delta: number): void {
    seekAllTo(currentTime + delta);
  }

  function timeFromScrubEvent(clientX: number): number {
    if (!scrubTrackEl) return currentTime;
    const rect = scrubTrackEl.getBoundingClientRect();
    if (rect.width <= 0) return currentTime;
    const ratio = Math.max(0, Math.min(1, (clientX - rect.left) / rect.width));
    return ratio * scrubDuration;
  }

  function onScrubPointerDown(e: PointerEvent): void {
    if (!scrubTrackEl) return;
    isScrubbing = true;
    scrubTrackEl.setPointerCapture(e.pointerId);
    seekAllTo(timeFromScrubEvent(e.clientX));
  }

  function onScrubPointerMove(e: PointerEvent): void {
    if (!isScrubbing) return;
    seekAllTo(timeFromScrubEvent(e.clientX));
  }

  function onScrubPointerUp(e: PointerEvent): void {
    if (!isScrubbing) return;
    isScrubbing = false;
    try { scrubTrackEl?.releasePointerCapture(e.pointerId); } catch {}
  }

  function onScrubKeyDown(e: KeyboardEvent): void {
    if (e.key === "ArrowLeft") {
      e.preventDefault();
      stepSeek(-0.25);
    } else if (e.key === "ArrowRight") {
      e.preventDefault();
      stepSeek(0.25);
    } else if (e.key === "Home") {
      e.preventDefault();
      seekAllTo(0);
    } else if (e.key === "End") {
      e.preventDefault();
      seekAllTo(scrubDuration);
    } else if (e.key === " ") {
      e.preventDefault();
      togglePlayAll();
    }
  }

  function drawDeltaBetweenVideos(
    vidA: HTMLVideoElement | null | undefined,
    vidB: HTMLVideoElement | null | undefined,
    canvas: HTMLCanvasElement | null | undefined,
    mode: "delta_rgb" | "delta_heatmap",
    gain: number
  ): { maePct: number; psnrDb: number | null } | null {
    if (!vidA || !vidB || !canvas) return null;
    if (vidA.readyState < 2 || vidB.readyState < 2) return null;
    const w = 320;
    const aspect = vidA.videoWidth > 0 && vidA.videoHeight > 0 ? vidA.videoHeight / vidA.videoWidth : 9 / 16;
    const h = Math.max(90, Math.min(240, Math.round(w * aspect)));
    if (canvas.width !== w || canvas.height !== h) {
      canvas.width = w;
      canvas.height = h;
    }
    if (!scratchA) scratchA = document.createElement("canvas");
    if (!scratchB) scratchB = document.createElement("canvas");
    if (scratchA.width !== w || scratchA.height !== h) {
      scratchA.width = w;
      scratchA.height = h;
    }
    if (scratchB.width !== w || scratchB.height !== h) {
      scratchB.width = w;
      scratchB.height = h;
    }
    const ctxA = scratchA.getContext("2d", { willReadFrequently: true });
    const ctxB = scratchB.getContext("2d", { willReadFrequently: true });
    const outCtx = canvas.getContext("2d");
    if (!ctxA || !ctxB || !outCtx) return null;

    ctxA.drawImage(vidA, 0, 0, w, h);
    ctxB.drawImage(vidB, 0, 0, w, h);
    const dataA = ctxA.getImageData(0, 0, w, h).data;
    const dataB = ctxB.getImageData(0, 0, w, h).data;
    const outImg = outCtx.createImageData(w, h);
    const out = outImg.data;

    let sumAbs = 0;
    let sumSq = 0;
    const pxCount = w * h;

    for (let i = 0; i < dataA.length; i += 4) {
      const dr = Math.abs(dataA[i] - dataB[i]);
      const dg = Math.abs(dataA[i + 1] - dataB[i + 1]);
      const db = Math.abs(dataA[i + 2] - dataB[i + 2]);
      sumAbs += dr + dg + db;
      sumSq += dr * dr + dg * dg + db * db;
      if (mode === "delta_rgb") {
        out[i] = Math.min(255, dr * gain);
        out[i + 1] = Math.min(255, dg * gain);
        out[i + 2] = Math.min(255, db * gain);
        out[i + 3] = 255;
      } else {
        const lumaDiff = (0.299 * dr + 0.587 * dg + 0.114 * db) * gain / 255;
        const [hr, hg, hb] = sampleHeatmapColor(lumaDiff);
        out[i] = hr;
        out[i + 1] = hg;
        out[i + 2] = hb;
        out[i + 3] = 255;
      }
    }
    outCtx.putImageData(outImg, 0, 0);

    const channels = pxCount * 3;
    const maePct = channels > 0 ? (sumAbs / (channels * 255)) * 100 : 0;
    const mse = channels > 0 ? sumSq / channels : 0;
    const psnrDb = mse > 1e-6 ? 10 * Math.log10((255 * 255) / mse) : null;
    return { maePct, psnrDb };
  }

  function renderAllDeltasOnce(): void {
    const origVid = videoEls.get("orig");
    if (galleryViewMode !== "outputs" && origVid) {
      const nextStats: Record<string, { maePct: number; psnrDb: number | null }> = {};
      for (const [key, canvas] of deltaCanvasEls.entries()) {
        const varVid = videoEls.get(key);
        const st = drawDeltaBetweenVideos(origVid, varVid, canvas, galleryViewMode, deltaGain);
        if (st) nextStats[key] = st;
      }
      variantDeltaStats = nextStats;
    }
    if (pinA && pinB && compareVideoA && compareVideoB && compareDeltaCanvas) {
      const mode = galleryViewMode === "delta_rgb" ? "delta_rgb" : "delta_heatmap";
      compareDeltaStats = drawDeltaBetweenVideos(compareVideoA, compareVideoB, compareDeltaCanvas, mode, deltaGain);
    }
  }

  function tickPlayback(now: number): void {
    const master = videoEls.get("orig") ?? allActiveVideos()[0];
    if (master && !isScrubbing) {
      const t = master.currentTime || 0;
      if (Number.isFinite(master.duration) && master.duration > 0.2) {
        scrubDuration = master.duration;
      }
      currentTime = Math.min(scrubDuration, t);

      // Drift correction for secondary videos
      if (isPlayingAll) {
        for (const v of allActiveVideos()) {
          if (v === master) continue;
          if (v.readyState >= 2 && Math.abs((v.currentTime || 0) - t) > 0.14) {
            try { v.currentTime = t; } catch {}
          }
        }
        if (!loopEnabled && master.ended) {
          isPlayingAll = false;
        }
      }
    }

    if (
      (galleryViewMode !== "outputs" || Boolean(pinA && pinB)) &&
      now - lastDeltaRenderMs >= 33
    ) {
      lastDeltaRenderMs = now;
      renderAllDeltasOnce();
    }

    if (isPlayingAll || galleryViewMode !== "outputs" || Boolean(pinA && pinB)) {
      rafId = requestAnimationFrame(tickPlayback);
    } else {
      rafId = null;
    }
  }

  function ensureRafLoop(): void {
    if (rafId === null) {
      rafId = requestAnimationFrame(tickPlayback);
    }
  }

  $effect(() => {
    const needsLoop =
      isPlayingAll ||
      galleryViewMode !== "outputs" ||
      Boolean(pinA && pinB);
    if (needsLoop) {
      ensureRafLoop();
    }
  });

  // Re-render deltas immediately when gain, pins, or view mode changes while paused
  $effect(() => {
    void galleryViewMode;
    void deltaGain;
    void compareViewMode;
    void pinA;
    void pinB;
    if (!isPlayingAll) {
      requestAnimationFrame(() => renderAllDeltasOnce());
    }
  });

  onDestroy(() => {
    if (saveConfigTimer) clearTimeout(saveConfigTimer);
    if (rafId !== null) cancelAnimationFrame(rafId);
    pauseAllVideos();
  });

  function formatTimecode(secs: number): string {
    const s = Math.max(0, Number.isFinite(secs) ? secs : 0);
    const mins = Math.floor(s / 60);
    const rem = s - mins * 60;
    return `${String(mins).padStart(2, "0")}:${rem.toFixed(1).padStart(4, "0")}`;
  }

  function resolvePinMedia(pinKey: string | null): { label: string; url: string | null; meta: string } | null {
    if (!pinKey || !session) return null;
    if (pinKey === "orig") {
      return {
        label: "Original Reference",
        url: origSampleUrl,
        meta: session.original_sample_bytes ? formatBytes(session.original_sample_bytes) : "Source sample",
      };
    }
    const index = Number(pinKey.startsWith("v-") ? pinKey.slice(2) : NaN);
    const v = Number.isSafeInteger(index) && session.variants[index]?.id === pinKey ? session.variants[index] : null;
    if (!v) return null;
    const parts: string[] = [];
    if (v.measured_bytes) parts.push(formatBytes(v.measured_bytes));
    if (v.size_ratio_pct != null) parts.push(`${v.size_ratio_pct.toFixed(0)}% of orig`);
    if (v.bitrate_kbps != null) parts.push(`${Math.round(v.bitrate_kbps)} kbps`);
    return {
      label: v.label,
      url: previewUrlForRelPath(v.playback_rel_path),
      meta: parts.join(" · "),
    };
  }

  const resolvedA = $derived(resolvePinMedia(pinA));
  const resolvedB = $derived(resolvePinMedia(pinB));

  function pinVideo(slot: "A" | "B", key: string): void {
    if (slot === "A") {
      pinA = pinA === key ? null : key;
    } else {
      pinB = pinB === key ? null : key;
    }
    requestAnimationFrame(() => {
      if (compareVideoA) try { compareVideoA.currentTime = currentTime; } catch {}
      if (compareVideoB) try { compareVideoB.currentTime = currentTime; } catch {}
      if (isPlayingAll) {
        void compareVideoA?.play().catch(() => {});
        void compareVideoB?.play().catch(() => {});
      }
      renderAllDeltasOnce();
    });
  }

  function swapPins(): void {
    const prevA = pinA;
    pinA = pinB;
    pinB = prevA;
  }

  function onWipePointerDown(e: PointerEvent): void {
    if (!wipeStageEl || !e.isPrimary || e.button !== 0) return;
    e.preventDefault();
    wipeStageEl.focus({ preventScroll: true });
    isDraggingWipe = true;
    wipeStageEl.setPointerCapture(e.pointerId);
    const next = computeWipePercentFromPointer(wipeStageEl, e.clientX);
    if (next !== null) wipePct = next;
  }

  function onWipePointerMove(e: PointerEvent): void {
    if (!isDraggingWipe || !wipeStageEl) return;
    const next = computeWipePercentFromPointer(wipeStageEl, e.clientX);
    if (next !== null) wipePct = next;
  }

  function onWipePointerUp(e: PointerEvent): void {
    if (!isDraggingWipe) return;
    isDraggingWipe = false;
    try { wipeStageEl?.releasePointerCapture(e.pointerId); } catch {}
  }

  async function applyWinnerToQueue(recipe: EncodeRecipe, label: string): Promise<void> {
    if (!hooks) return;
    await hooks.applyRecipeToQueue(recipe, label);
  }

  const scrubPct = $derived(
    scrubDuration > 0 ? Math.max(0, Math.min(100, (currentTime / scrubDuration) * 100)) : 0
  );
  const activeEncodingVariant = $derived(
    latest?.variants.find((v) => v.status === "encoding") ?? null
  );
  const runProgressPct = $derived.by(() => {
    if (!latest || latest.total_count <= 0) return 0;
    const partial = activeEncodingVariant?.progress_pct != null
      ? Math.max(0, Math.min(100, activeEncodingVariant.progress_pct)) / 100
      : 0;
    return Math.min(100, Math.round(((latest.completed_count + partial) / latest.total_count) * 100));
  });
  const remainingVariants = $derived(
    latest ? Math.max(0, latest.total_count - latest.completed_count) : 0
  );
  const sizeChartStats = $derived.by(() => {
    if (!session) return null;
    const ready = session.variants.filter(
      (v) => v.status === "ready" && v.size_ratio_pct != null && Number.isFinite(v.size_ratio_pct)
    );
    if (ready.length === 0) return null;
    let minVariant = ready[0];
    for (const v of ready) {
      if ((v.size_ratio_pct ?? Infinity) < (minVariant.size_ratio_pct ?? Infinity)) {
        minVariant = v;
      }
    }
    const currentVariant =
      ready.find((v) => v.id === pinB) ??
      ready.find((v) => v.id === pinA) ??
      ready[0];
    const minRatioPct = Math.max(0, minVariant.size_ratio_pct ?? 0);
    const minBarPct = Math.max(2, Math.min(100, minRatioPct));
    const maxSavedPct = 100 - minRatioPct;
    const currentRatioPct = Math.max(0, currentVariant.size_ratio_pct ?? 0);
    const currentBarPct = Math.max(2, Math.min(100, currentRatioPct));
    const currentSavedPct = 100 - currentRatioPct;
    return {
      ready,
      minVariant,
      minRatioPct,
      minBarPct,
      maxSavedPct,
      currentVariant,
      currentRatioPct,
      currentBarPct,
      currentSavedPct,
    };
  });

  $effect(() => {
    if (latest?.running || runAllQueue.length > 0) {
      playgroundWorkspaceState.runningTask = {
        sourceName: latest?.source_name || "Playground",
        variantLabel: activeEncodingVariant?.label || latest?.status_message || "Encoding…",
        completedCount: latest?.completed_count ?? 0,
        totalCount: latest?.total_count ?? 0,
        remainingCount: remainingVariants,
        queuedClipsCount: runAllQueue.length,
        pct: runProgressPct,
      };
    } else {
      playgroundWorkspaceState.runningTask = null;
    }
  });
</script>

<svelte:window onkeydown={onWindowKeyDown} />

<div class="pg-root">
  <!-- Setup Card -->
  {#snippet matrixField(codec: MatrixCodec, option: ReturnType<typeof matrixSettingOptions>[number])}
    {#if option}
      {@const draft = matrixSetting(base, codec, option.kind, settingDrafts)}
      {@const name = isSharedMatrixSetting(option.kind) || option.label.startsWith(codec.toUpperCase() + " ") ? option.label : codec.toUpperCase() + " " + option.label}
      {@const paramValues = parseAxisValues(draft.values)}
      <div class="pg-axis-box">
        <span class="pg-label pg-axis-name">{option.label}</span>
        <div class="pg-mode-seg" role="group" aria-label={name + " mode"}>
          <button
            type="button"
            class="pg-mode-toggle"
            class:active={!draft.parameterized}
            aria-pressed={!draft.parameterized}
            onclick={() => editMatrixSetting(codec, option.kind, { parameterized: false })}
          >
            Fixed
          </button>
          <button
            type="button"
            class="pg-mode-toggle"
            class:active={draft.parameterized}
            aria-pressed={draft.parameterized}
            onclick={() => editMatrixSetting(codec, option.kind, { parameterized: true })}
          >
            Parameterized
          </button>
        </div>
        <div class="pg-axis-values">
          <div class="pg-mode-control">
            {#if draft.parameterized}
              <input
                type="text"
                class="pg-input"
                value={draft.values}
                placeholder="Comma-separated values"
                aria-label={name + " values"}
                oninput={(e) => editMatrixSetting(codec, option.kind, { values: e.currentTarget.value })}
              />
              <span class="pg-axis-value-count muted tabular-nums" aria-label={name + " value count"}>
                {paramValues.length} {paramValues.length === 1 ? "value" : "values"}
              </span>
            {:else}
              <input
                type={option.kind === "crf" ? "number" : "text"}
                class="pg-input"
                min={option.kind === "crf" ? PLAYGROUND_CRF[codec].min : undefined}
                max={option.kind === "crf" ? PLAYGROUND_CRF[codec].max : undefined}
                step={option.kind === "crf" ? 1 : undefined}
                value={draft.fixed}
                aria-label={name + " fixed value"}
                oninput={(e) => editMatrixSetting(codec, option.kind, { fixed: e.currentTarget.value })}
              />
            {/if}
          </div>
          <small class="muted pg-axis-hint">{option.hint}</small>
          {#if option.kind === "crf"}
            {@const crfProfile = PLAYGROUND_CRF[codec]}
            {@const selectedCrfs = new Set(draft.parameterized ? paramValues : [draft.fixed.trim()])}
            <div class="pg-crf-picker" role="group" aria-label={name + " quick CRF selector"}>
              <div class="pg-crf-strip">
                {#each crfProfile.stripValues as crfNum (crfNum)}
                  {@const active = selectedCrfs.has(String(crfNum))}
                  <button
                    type="button"
                    class="pg-crf-cell tabular-nums"
                    class:active
                    aria-pressed={active}
                    title={draft.parameterized ? `Toggle CRF ${crfNum}` : `Set fixed CRF ${crfNum}`}
                    onclick={() => toggleCrfValue(codec, crfNum)}
                  >
                    {crfNum}
                  </button>
                {/each}
              </div>
              <div class="pg-crf-markers" role="group" aria-label={name + " recommended bands"}>
                {#each crfProfile.bands as band, index (band.label)}
                  {@const selected = selectedCrfs.has(String(band.value))}
                  <button
                    type="button"
                    class="pg-crf-marker is-band-{index}"
                    class:active={selected}
                    aria-pressed={selected}
                    style:grid-column={`${band.colStart} / span ${band.colSpan}`}
                    title={`${band.label} (${band.low}–${band.high}) · click to ${draft.parameterized ? "toggle" : "use"} CRF ${band.value}`}
                    onclick={() => toggleCrfValue(codec, band.value)}
                  >
                    <span class="pg-crf-marker-bar" aria-hidden="true"></span>
                    <span class="pg-crf-marker-text">
                      <span>{band.label}</span>
                      <span class="muted tabular-nums">{band.low}–{band.high}</span>
                    </span>
                  </button>
                {/each}
              </div>
            </div>
          {/if}
        </div>
      </div>
    {/if}
  {/snippet}

  <section class="pg-setup-card" aria-label="Playground Configuration">
    <div class="pg-setup-top">
      <!-- Multi-File Source Clips Strip -->
      <div class="pg-clips-strip">
        <div class="pg-clips-strip-head">
          <span class="pg-label">Source Videos ({sourcePaths.length})</span>
          <div class="pg-clips-strip-actions">
            {#if tabClips.length > 0}
              <button type="button" class="btn btn-sm btn-secondary" bind:this={pickerButton} onclick={openVideoPicker}>
                + Pick from Video List…
              </button>
            {/if}
            <button type="button" class="btn btn-sm btn-secondary" onclick={browseSourceFile}>
              Browse…
            </button>
          </div>
        </div>
        {#if sourcePaths.length > 0}
          <div class="pg-clips-chips" role="tablist" aria-label="Playground source videos">
            {#each sourcePaths as clipPath (clipPath)}
              {@const active = clipPath === selectedSourcePath}
              {@const clipStatus = clipStatusFor(clipPath)}
              {@const clipName = clipPath.split(/[\\/]/).pop() ?? clipPath}
              <div class="pg-clip-pill" class:active>
                <button
                  type="button"
                  class="pg-clip-pill-btn"
                  role="tab"
                  aria-selected={active}
                  title={clipPath}
                  onclick={() => setActivePlaygroundSource(clipPath)}
                >
                  <span class="pg-clip-dot is-{clipStatus}" aria-hidden="true"></span>
                  <span class="pg-clip-name">{clipName}</span>
                </button>
                <button
                  type="button"
                  class="pg-clip-remove"
                  title="Remove from Playground"
                  aria-label={`Remove ${clipName} from Playground`}
                  disabled={busy}
                onclick={() => removePlaygroundSource(clipPath)}
                >
                  ×
                </button>
              </div>
            {/each}
          </div>
        {:else}
          <div class="pg-clips-empty muted">
            No videos added yet. Click <strong>+ Pick from Video List…</strong> or <strong>Browse…</strong> to add one or more clips.
          </div>
        {/if}
      </div>

      <div class="pg-source-row">
        <label class="pg-field pg-num-field">
          <span class="pg-label">Start (s)</span>
          <input
            type="number"
            class="pg-input tabular-nums"
            min="0"
            step="0.5"
            bind:value={startSecs}
          />
        </label>

        <label class="pg-field pg-num-field">
          <span class="pg-label">Clip (s)</span>
          <input
            type="number"
            class="pg-input tabular-nums"
            min="3"
            max="30"
            step="1"
            bind:value={durationSecs}
          />
        </label>

        <div class="pg-field">
          <span class="pg-label">Experiment Mode</span>
          <SegmentedControl
            size="sm"
            ariaLabel="Playground Experiment Mode"
            options={[
              { value: "presets", label: "Presets" },
              { value: "matrix", label: "Parameterize" },
            ]}
            value={runMode}
            onchange={(v) => { runMode = v; }}
          />
        </div>

        <div class="pg-cta-group">
          {#if sourcePaths.length > 1}
            <button type="button" class="btn btn-sm btn-secondary"
              disabled={busy || running || startingRun || Boolean(batchError || perClipError || sourceError)}
              onclick={() => void startPlaygroundRun(true)}
              title="Run this Playground experiment sequentially across all added clips">
              Run All Clips ({sourcePaths.length})
            </button>
          {/if}
          <button type="button" class="btn btn-sm btn-primary"
            disabled={busy || running || startingRun || !selectedSourcePath || Boolean(perClipError || sourceError)}
            onclick={() => void startPlaygroundRun()}>
            Run Playground ({estimatedCount})
          </button>
          <button type="button" class="btn btn-sm btn-danger"
            disabled={!(running || startingRun) || stopRequested} onclick={stopPlaygroundRun}>
            Stop Run
          </button>
            <button
              type="button"
              class="btn btn-sm btn-ghost"
              disabled={busy || !session}
              onclick={clearPlaygroundCache}
              title="Delete temporary Playground clips"
            >
              Clear Cache
            </button>
        </div>
      </div>

      <div class="pg-experiment-count muted tabular-nums" aria-live="polite">
        {#if sourcePaths.length > 1}
          {estimatedCount} variants × {sourcePaths.length} clips = {batchCount} outputs
        {:else}
          {estimatedCount} {estimatedCount === 1 ? "variant" : "variants"} per clip
        {/if}
        {#if perClipError || batchError}
          <span class="pg-warning">{perClipError || batchError}</span>
        {/if}
        {#if sourceError}<span role="alert" class="pg-warning">{sourceError}</span>{/if}
      </div>

      {#if sourceInfo}
        <div class="pg-source-meta muted tabular-nums">
          <span>{sourceInfo.name}</span>
          {#if sourceInfo.width && sourceInfo.height}
            <span>· {sourceInfo.width}×{sourceInfo.height}</span>
          {/if}
          {#if sourceInfo.codec}
            <span>· {sourceInfo.codec.toUpperCase()}</span>
          {/if}
          <span>· {formatBytes(sourceInfo.size_bytes)}</span>
          {#if sourceInfo.duration_secs}
            <span>· {formatTimecode(sourceInfo.duration_secs)}</span>
          {/if}
        </div>
      {/if}
    </div>

    <!-- Mode-specific controls (Hide irrelevant controls while preserving state) -->
    {#if runMode === "presets"}
      <div class="pg-presets-panel">
        <div class="pg-presets-head">
          <span class="pg-label">
            Presets to Compare ({selectedPresetIds.length} selected)
          </span>
          <button type="button" class="btn btn-sm btn-secondary" onclick={openNewPresetModal}>
            + New Preset
          </button>
        </div>

        {#if playgroundWorkspaceState.namedPresets.length > 0}
          <div class="pg-preset-group">
            <span class="pg-preset-group-label">Saved Presets</span>
            <div class="pg-preset-cards">
              {#each playgroundWorkspaceState.namedPresets as np (np.id)}
                {@const key = `named-${np.id}`}
                {@const active = selectedPresetIds.includes(key)}
                <div class="pg-preset-pill" class:active>
                  <button
                    type="button"
                    class="pg-preset-pill-main"
                    aria-pressed={active}
                    title={recipeBrief(np.recipe)}
                    onclick={() => togglePresetId(key)}
                  >
                    <span class="pg-preset-pill-name">{np.name}</span>
                    <span class="pg-preset-pill-spec">{recipeBrief(np.recipe)}</span>
                    {#if np.playground_only}
                      <span class="pg-only-badge" title="Hidden from Transcode & Queue">PG Only</span>
                    {/if}
                  </button>
                  <div class="pg-preset-pill-actions">
                    <button
                      type="button"
                      class="pg-preset-act"
                      title="Edit preset"
                      aria-label={`Edit ${np.name}`}
                      onclick={() => openEditPresetModal(np)}
                    >
                      <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M17 3a2.85 2.83 0 1 1 4 4L7.5 20.5 2 22l1.5-5.5Z"/><path d="m15 5 4 4"/></svg>
                    </button>
                    <button
                      type="button"
                      class="pg-preset-act"
                      title="Duplicate preset"
                      aria-label={`Duplicate ${np.name}`}
                      onclick={() => void duplicatePreset(np.name, np.recipe, Boolean(np.playground_only))}
                    >
                      <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect width="14" height="14" x="8" y="8" rx="2" ry="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/></svg>
                    </button>
                    <button
                      type="button"
                      class="pg-preset-act"
                      class:is-pg-only={np.playground_only}
                      title={np.playground_only ? "Hidden from Transcode (click to show in app)" : "Visible in Transcode (click to hide as Playground-only)"}
                      aria-label={np.playground_only ? `Show ${np.name} in Transcode` : `Hide ${np.name} from Transcode`}
                      onclick={() => void togglePresetPlaygroundOnly(np)}
                    >
                      {#if np.playground_only}
                        <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9.88 9.88a3 3 0 1 0 4.24 4.24"/><path d="M10.73 5.08A10.43 10.43 0 0 1 12 5c7 0 10 7 10 7a13.16 13.16 0 0 1-1.67 2.68"/><path d="M6.61 6.61A13.526 13.526 0 0 0 2 12s3 7 10 7a9.74 9.74 0 0 0 5.39-1.61"/><line x1="2" x2="22" y1="2" y2="22"/></svg>
                      {:else}
                        <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M2 12s3-7 10-7 10 7 10 7-3 7-10 7-10-7-10-7Z"/><circle cx="12" cy="12" r="3"/></svg>
                      {/if}
                    </button>
                    <button
                      type="button"
                      class="pg-preset-act is-del"
                      title="Delete preset"
                      aria-label={`Delete ${np.name}`}
                      onclick={() => void deleteSavedPreset(np)}
                    >
                      <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M18 6 6 18"/><path d="m6 6 12 12"/></svg>
                    </button>
                  </div>
                </div>
              {/each}
            </div>
          </div>
        {/if}

        <div class="pg-preset-group">
          <span class="pg-preset-group-label">Built-in Presets</span>
          <div class="pg-preset-chips">
            {#each BUILTIN_PLAYGROUND_PRESETS as preset (preset.id)}
              {@const active = selectedPresetIds.includes(preset.id)}
              <div class="pg-preset-pill pg-preset-pill-compact" class:active>
                <button
                  type="button"
                  class="pg-preset-pill-main"
                  aria-pressed={active}
                  onclick={() => togglePresetId(preset.id)}
                >
                  <span>{preset.label}</span>
                </button>
                <button
                  type="button"
                  class="pg-preset-act"
                  title="Duplicate as editable saved preset"
                  aria-label={`Duplicate ${preset.label}`}
                  onclick={() => void duplicatePreset(preset.label, preset.recipe, false)}
                >
                  <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect width="14" height="14" x="8" y="8" rx="2" ry="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/></svg>
                </button>
              </div>
            {/each}
            {#each playgroundWorkspaceState.profiles as prof (prof.id)}
              {@const key = `profile-${prof.id}`}
              {@const active = selectedPresetIds.includes(key)}
              <div class="pg-preset-pill pg-preset-pill-compact" class:active>
                <button
                  type="button"
                  class="pg-preset-pill-main"
                  aria-pressed={active}
                  onclick={() => togglePresetId(key)}
                >
                  <span>Profile: {prof.name}</span>
                </button>
                <button
                  type="button"
                  class="pg-preset-act"
                  title="Duplicate profile as editable saved preset"
                  aria-label={`Duplicate ${prof.name}`}
                  onclick={() => void duplicatePreset(prof.name, prof.recipe, false)}
                >
                  <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect width="14" height="14" x="8" y="8" rx="2" ry="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/></svg>
                </button>
              </div>
            {/each}
          </div>
        </div>
      </div>
    {:else}
      <div class="pg-matrix-panel">
        <div class="pg-matrix-base-row">
          <label class="pg-field pg-base-select">
            <span class="pg-label">Base preset</span>
            <select class="pg-select" data-playground-select aria-label="Base preset"
              value={baseId} onchange={(e) => chooseBase(e.currentTarget.value)}>
              <option value="default">Custom starting settings</option>
              {#each bases as preset (preset.id)}
                <option value={preset.id}>{preset.label}</option>
              {/each}
            </select>
          </label>
        </div>
        <div class="pg-axis-box">
          <span class="pg-label pg-axis-name">Codec</span>
          <div class="pg-mode-seg" role="group" aria-label="Codec mode">
            <button
              type="button"
              class="pg-mode-toggle"
              class:active={!codecParameterized}
              aria-pressed={!codecParameterized}
              onclick={() => { codecParameterized = false; }}
            >
              Fixed
            </button>
            <button
              type="button"
              class="pg-mode-toggle"
              class:active={codecParameterized}
              aria-pressed={codecParameterized}
              onclick={() => { codecParameterized = true; }}
            >
              Parameterized
            </button>
          </div>
          <div class="pg-axis-values">
            <div class="pg-mode-control" role="group" aria-label={codecParameterized ? "Encoders to compare" : "Fixed encoder"}>
              <div class="pg-codec-pills">
                {#each (["hevc", "av1"] as const) as codec (codec)}
                  {@const active = codecParameterized ? sweepCodecs.includes(codec) : fixedCodec === codec}
                  <button
                    type="button"
                    class="pg-mode-toggle"
                    class:active
                    aria-pressed={active}
                    onclick={() => {
                      if (codecParameterized) {
                        toggleSweepCodec(codec);
                      } else {
                        fixedCodec = codec;
                      }
                    }}
                  >
                    {codec.toUpperCase()}
                  </button>
                {/each}
              </div>
              {#if codecParameterized}
                <span class="pg-axis-value-count muted tabular-nums" aria-label="Codec value count">
                  {sweepCodecs.length} {sweepCodecs.length === 1 ? "encoder" : "encoders"}
                </span>
              {/if}
            </div>
          </div>
        </div>
        <div class="pg-matrix-setting-group">
          <h4>Shared settings</h4>
          <div class="pg-axes-grid">
            {#each matrixSettingOptions("hevc").filter(({kind}) => isSharedMatrixSetting(kind)) as option (option.kind)}
              {@render matrixField("hevc", option)}
            {/each}
          </div>
        </div>
        {#each enabledCodecs as codec (codec)}
          <div class="pg-matrix-setting-group">
            <h4>{codec.toUpperCase()} settings</h4>
            <div class="pg-axes-grid">
              {#each matrixSettingOptions(codec).filter(({kind}) => !isSharedMatrixSetting(kind)) as option (option.kind)}
                {@render matrixField(codec, option)}
              {/each}
            </div>
          </div>
        {/each}
      </div>
    {/if}
  </section>

  <!-- Active Run Progress Banner -->
  {#if latest?.running || runAllQueue.length > 0}
    <div class="pg-progress-banner">
      <div class="pg-progress-head">
        <span>{latest?.source_name || "Playground"} · {latest?.status_message || "Encoding…"}</span>
        <span class="tabular-nums muted">
          {latest?.completed_count ?? 0}/{latest?.total_count ?? 0} done · {remainingVariants} left{#if runAllQueue.length > 0} · +{runAllQueue.length} {runAllQueue.length === 1 ? "clip" : "clips"} queued{/if} ({runProgressPct}%)
        </span>
      </div>
      <ProgressBar pct={Math.max(3, runProgressPct)} height={6} ariaLabel="Playground encode progress" />
    </div>
  {:else if session?.error && dismissedErrorKey !== errorBannerKey}
    <div class="pg-error-banner">
      <span>{session.error}</span>
      <button
        type="button"
        class="btn btn-sm btn-ghost"
        aria-label="Dismiss error"
        title="Dismiss"
        onclick={() => {
          dismissedErrorKey = errorBannerKey;
        }}
      >
        ×
      </button>
    </div>
  {/if}

  <!-- Master Synchronized Transport Bar + Drag-to-Seek Progress Bar -->
  {#if session && (origSampleUrl || readyVariants.length > 0)}
    <section class="pg-transport-bar" aria-label="Synchronized Playback and Seek Controls">
      <div class="pg-transport-row">
        <div class="pg-transport-left">
          <button
            type="button"
            class="btn btn-sm btn-primary pg-play-btn"
            onclick={togglePlayAll}
            title={isPlayingAll ? "Pause all gallery videos & deltas" : "Play all gallery videos & deltas simultaneously"}
          >
            {#if isPlayingAll}
              <svg width="13" height="13" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><rect x="6" y="4" width="4" height="16" rx="1"/><rect x="14" y="4" width="4" height="16" rx="1"/></svg>
              <span>{pageCount > 1 ? "Pause Visible" : galleryViewMode === "outputs" ? "Pause All" : "Pause All Deltas"}</span>
            {:else}
              <svg width="13" height="13" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M8 5v14l11-7z"/></svg>
              <span>{pageCount > 1 ? "Play Visible" : galleryViewMode === "outputs" ? "Play All" : "Play All Deltas"}</span>
            {/if}
          </button>

          <button type="button" class="btn btn-sm btn-ghost" onclick={() => stepSeek(-0.5)} title="Seek backward 0.5s">
            −0.5s
          </button>
          <button type="button" class="btn btn-sm btn-ghost" onclick={() => stepSeek(0.5)} title="Seek forward 0.5s">
            +0.5s
          </button>

          <button
            type="button"
            class="btn btn-sm btn-secondary"
            class:active={loopEnabled}
            aria-pressed={loopEnabled}
            onclick={() => {
              loopEnabled = !loopEnabled;
              for (const v of allActiveVideos()) v.loop = loopEnabled;
            }}
            title="Loop synchronized playback"
          >
            Loop
          </button>
        </div>

        <div class="pg-transport-right">
          <SegmentedControl
            size="sm"
            ariaLabel="Gallery View Mode"
            options={[
              { value: "outputs", label: "Outputs" },
              { value: "delta_rgb", label: "Delta RGB" },
              { value: "delta_heatmap", label: "Delta Heatmap" },
            ]}
            value={galleryViewMode}
            onchange={(v) => { galleryViewMode = v; }}
          />
          {#if galleryViewMode !== "outputs" || (pinA && pinB)}
            <SegmentedControl
              size="sm"
              ariaLabel="Delta Amplification Gain"
              options={[
                { value: "4", label: "4×" },
                { value: "8", label: "8×" },
                { value: "16", label: "16×" },
              ]}
              value={String(deltaGain)}
              onchange={(v) => { deltaGain = Number(v); }}
            />
          {/if}
        </div>
      </div>

      <!-- Interactive Drag-to-Seek Progress Bar -->
      <div class="pg-scrub-row">
        <span class="pg-timecode tabular-nums">{formatTimecode(currentTime)}</span>
        <div
          bind:this={scrubTrackEl}
          class="pg-scrub-track"
          role="slider"
          tabindex="0"
          aria-label="Seek all Playground videos"
          aria-valuemin={0}
          aria-valuemax={Number(scrubDuration.toFixed(2))}
          aria-valuenow={Number(currentTime.toFixed(2))}
          onpointerdown={onScrubPointerDown}
          onpointermove={onScrubPointerMove}
          onpointerup={onScrubPointerUp}
          onpointercancel={onScrubPointerUp}
          onkeydown={onScrubKeyDown}
        >
          <div class="pg-scrub-rail">
            <div class="pg-scrub-fill" style:width={`${scrubPct}%`}></div>
            <div class="pg-scrub-thumb" style:left={`${scrubPct}%`}></div>
          </div>
        </div>
        <span class="pg-timecode tabular-nums muted">{formatTimecode(scrubDuration)}</span>
      </div>
    </section>
  {/if}

  <!-- 2-Video Difference Compare Panel (when Pin A & Pin B are selected) -->
  {#if resolvedA && resolvedB}
    <section class="pg-compare-panel" aria-label="2-Video Difference Comparison">
      <div class="pg-compare-head">
        <div class="pg-compare-titles">
          <span class="pg-pin-tag is-a">A</span>
          <strong>{resolvedA.label}</strong>
          <span class="muted">vs</span>
          <span class="pg-pin-tag is-b">B</span>
          <strong>{resolvedB.label}</strong>
          {#if compareDeltaStats}
            <span class="badge tabular-nums">
              MAE {compareDeltaStats.maePct.toFixed(2)}%
              {#if compareDeltaStats.psnrDb !== null}
                · PSNR {compareDeltaStats.psnrDb.toFixed(1)} dB
              {/if}
            </span>
          {/if}
        </div>
        <div class="pg-compare-actions">
          <SegmentedControl
            size="sm"
            ariaLabel="2-Video Compare Mode"
            options={[
              { value: "side_by_side", label: "Side-by-Side + Delta" },
              { value: "wipe", label: "Wipe + Delta" },
            ]}
            value={compareViewMode}
            onchange={(v) => { compareViewMode = v; }}
          />
          <button type="button" class="btn btn-sm btn-secondary" onclick={swapPins}>Swap A ↔ B</button>
          <button type="button" class="btn btn-sm btn-ghost" onclick={() => { pinA = null; pinB = null; }}>Close</button>
        </div>
      </div>

      <!-- Synced compare videos paired with live Delta heatmap -->
      {#if compareViewMode === "side_by_side"}
        <div class="pg-compare-sbs">
          <div class="pg-compare-slot">
            <div class="pg-compare-slot-lbl"><span class="pg-pin-tag is-a">A</span> {resolvedA.label} <span class="muted">· {resolvedA.meta}</span></div>
            {#if resolvedA.url}
              <video bind:this={compareVideoA} src={resolvedA.url} muted playsinline loop={loopEnabled} preload="auto" class="pg-video"></video>
            {/if}
          </div>
          <div class="pg-compare-slot">
            <div class="pg-compare-slot-lbl"><span class="pg-pin-tag is-b">B</span> {resolvedB.label} <span class="muted">· {resolvedB.meta}</span></div>
            {#if resolvedB.url}
              <video bind:this={compareVideoB} src={resolvedB.url} muted playsinline loop={loopEnabled} preload="auto" class="pg-video"></video>
            {/if}
          </div>
          <div class="pg-compare-slot">
            <div class="pg-compare-slot-lbl">
              <span class="pg-pin-tag is-delta">Δ</span>
              <span>Delta ({deltaGain}×)</span>
              {#if compareDeltaStats}
                <span class="muted tabular-nums">· MAE {compareDeltaStats.maePct.toFixed(2)}%</span>
              {/if}
            </div>
            <div class="pg-compare-delta-wrap">
              <canvas bind:this={compareDeltaCanvas} class="pg-compare-delta-canvas"></canvas>
            </div>
          </div>
        </div>
      {:else}
        <div class="pg-compare-wipe-delta">
          <div class="pg-compare-slot">
            <div class="pg-compare-slot-lbl">
              <span class="pg-pin-tag is-a">A</span>
              <span class="pg-pin-tag is-b">B</span>
              <span>Wipe ({Math.round(wipePct)}%)</span>
              <span class="muted">· drag divider to inspect</span>
            </div>
            <div
              bind:this={wipeStageEl}
              class="pg-wipe-stage"
              role="slider"
              tabindex="0"
              aria-label="Drag to wipe between Video A and Video B"
              aria-valuemin={0}
              aria-valuemax={100}
              aria-valuenow={wipePct}
              onpointerdown={onWipePointerDown}
              onpointermove={onWipePointerMove}
              onpointerup={onWipePointerUp}
              onpointercancel={onWipePointerUp}
            >
              {#if resolvedB.url}
                <video bind:this={compareVideoB} src={resolvedB.url} muted playsinline loop={loopEnabled} preload="auto" class="pg-wipe-video"></video>
              {/if}
              {#if resolvedA.url}
                <video
                  bind:this={compareVideoA}
                  src={resolvedA.url}
                  muted
                  playsinline
                  loop={loopEnabled}
                  preload="auto"
                  class="pg-wipe-video pg-wipe-overlay"
                  style:clip-path={`inset(0 ${100 - wipePct}% 0 0)`}
                ></video>
              {/if}
              <div class="pg-wipe-divider" style:left={`${wipePct}%`}>
                <div class="pg-wipe-handle">↔</div>
              </div>
              <span class="pg-wipe-badge is-left">A: {resolvedA.label}</span>
              <span class="pg-wipe-badge is-right">B: {resolvedB.label}</span>
            </div>
          </div>
          <div class="pg-compare-slot">
            <div class="pg-compare-slot-lbl">
              <span class="pg-pin-tag is-delta">Δ</span>
              <span>Live Delta ({deltaGain}×)</span>
              {#if compareDeltaStats}
                <span class="muted tabular-nums">· MAE {compareDeltaStats.maePct.toFixed(2)}%{compareDeltaStats.psnrDb !== null ? ` · ${compareDeltaStats.psnrDb.toFixed(1)} dB` : ""}</span>
              {/if}
            </div>
            <div class="pg-compare-delta-wrap is-wipe-paired">
              <canvas bind:this={compareDeltaCanvas} class="pg-compare-delta-canvas"></canvas>
              <div class="pg-delta-wipe-guide" style:left={`${wipePct}%`} aria-hidden="true"></div>
            </div>
          </div>
        </div>
      {/if}
    </section>
  {/if}

  <!-- Gallery Grid -->
  {#if pageCount > 1}
    <nav class="inline-row" aria-label="Playground result pages">
      <button type="button" class="btn btn-sm" disabled={visiblePage === 0} onclick={() => { resultPage = visiblePage - 1; }}>Previous</button>
      <span aria-live="polite">Results page {visiblePage + 1} of {pageCount}</span>
      <button type="button" class="btn btn-sm" disabled={visiblePage + 1 >= pageCount} onclick={() => { resultPage = visiblePage + 1; }}>Next</button>
    </nav>
  {/if}

  {#if session}
    {#if sizeChartStats}
      {@const sc = sizeChartStats}
      <section class="pg-savings-card" aria-label="Space Saved and File Size Comparison">
        <div class="pg-savings-head">
          <div class="pg-savings-title">
            <strong>Space Saved &amp; File Size</strong>
            <span class="muted tabular-nums">
              Max saving: <strong>{sc.maxSavedPct >= 0 ? `${sc.maxSavedPct.toFixed(1)}% saved` : `+${Math.abs(sc.maxSavedPct).toFixed(1)}% larger`}</strong> ({sc.minVariant.label})
            </span>
          </div>
          <div class="pg-savings-legend tabular-nums">
            <span class="pg-legend-pill is-min">
              <span class="pg-legend-dot"></span>
              Min file size / Max saving: {sc.minRatioPct.toFixed(0)}% ({sc.minVariant.measured_bytes != null ? formatBytes(sc.minVariant.measured_bytes) : "—"})
            </span>
            <span class="pg-legend-pill is-cur">
              <span class="pg-legend-dot"></span>
              Current file size: {sc.currentRatioPct.toFixed(0)}% ({sc.currentSavedPct >= 0 ? `${sc.currentSavedPct.toFixed(0)}% saved` : `+${Math.abs(sc.currentSavedPct).toFixed(0)}%`})
            </span>
          </div>
        </div>

        <!-- Hero background progress bar with Min File Size / Max Saving & Current markers -->
        <div class="pg-savings-hero">
          <div class="pg-savings-track" title={`Current: ${sc.currentVariant.label} (${sc.currentRatioPct.toFixed(1)}% of original) · Min file size / Max saving: ${sc.minVariant.label} (${sc.minRatioPct.toFixed(1)}% of original)`}>
            <div
              class="pg-savings-bg-fill"
              class:is-larger={sc.currentRatioPct >= 100}
              style:width={`${sc.currentBarPct}%`}
            ></div>
            <div class="pg-savings-marker is-min" style:left={`${sc.minBarPct}%`}>
              <span class="pg-marker-tag">Min size · Max saving ({sc.minRatioPct.toFixed(0)}%)</span>
            </div>
            {#if Math.abs(sc.currentBarPct - sc.minBarPct) >= 4}
              <div class="pg-savings-marker is-cur" style:left={`${sc.currentBarPct}%`}>
                <span class="pg-marker-tag">Current ({sc.currentRatioPct.toFixed(0)}%)</span>
              </div>
            {/if}
            <div class="pg-savings-track-labels tabular-nums">
              <span><strong>{sc.currentVariant.label}</strong> · {sc.currentVariant.measured_bytes != null ? formatBytes(sc.currentVariant.measured_bytes) : "—"}</span>
              <span>{sc.currentSavedPct >= 0 ? `${sc.currentSavedPct.toFixed(1)}% space saved vs original` : `+${Math.abs(sc.currentSavedPct).toFixed(1)}% larger than original`}</span>
            </div>
          </div>
        </div>

        <!-- Tradeoff Scatter & Pareto Frontier (all completed variants) -->
        <PlaygroundTradeoffChart
          variants={sc.ready}
          deltaStats={variantDeltaStats}
          {pinA}
          {pinB}
          {galleryViewMode}
          isPaginated={pageCount > 1}
          onpin={(slot, id) => pinVideo(slot, id)}
          onMeasureDelta={() => { galleryViewMode = "delta_heatmap"; }}
        />

        <!-- Per-variant comparison bar chart -->
        <div class="pg-savings-chart">
          <div class="pg-chart-row is-orig">
            <span class="pg-chart-label truncate">Original</span>
            <div class="pg-chart-bar-wrap">
              <div class="pg-chart-bar is-orig" style:width="100%"></div>
              <div class="pg-chart-min-guide" style:left={`${sc.minBarPct}%`} aria-hidden="true"></div>
            </div>
            <span class="pg-chart-val tabular-nums muted">100% · {formatBytes(session.source_bytes)}</span>
          </div>
          {#each sc.ready as rv (rv.id)}
            {@const ratio = Math.max(0, rv.size_ratio_pct ?? 0)}
            {@const barW = Math.max(2, Math.min(100, ratio))}
            {@const saved = 100 - ratio}
            {@const isMin = rv.id === sc.minVariant.id}
            {@const isCur = rv.id === sc.currentVariant.id}
            <button
              type="button"
              class="pg-chart-row"
              class:is-min={isMin}
              class:is-cur={isCur}
              onclick={() => pinVideo("B", rv.id)}
              title={`Click to inspect ${rv.label} as Pin B`}
            >
              <span class="pg-chart-label truncate">
                {rv.label}
                {#if isMin}<span class="pg-mini-tag is-min">Max saving</span>{/if}
                {#if isCur}<span class="pg-mini-tag is-cur">Current</span>{/if}
              </span>
              <div class="pg-chart-bar-wrap">
                <div
                  class="pg-chart-bar"
                  class:is-min={isMin}
                  class:is-cur={isCur && !isMin}
                  class:is-larger={ratio >= 100}
                  style:width={`${barW}%`}
                ></div>
                <div class="pg-chart-min-guide" style:left={`${sc.minBarPct}%`} aria-hidden="true"></div>
              </div>
              <span class="pg-chart-val tabular-nums">
                {rv.measured_bytes != null ? formatBytes(rv.measured_bytes) : "—"} · {ratio.toFixed(0)}%
                <strong class:pg-ratio-good={saved > 0} class:pg-ratio-warn={saved <= 0}>
                  {saved >= 0 ? `(-${saved.toFixed(0)}%)` : `(+${Math.abs(saved).toFixed(0)}%)`}
                </strong>
              </span>
            </button>
          {/each}
        </div>
      </section>
    {/if}

    <section class="pg-gallery-grid" aria-label="Playground Comparison Gallery">
      <!-- Reference Original Tile -->
      {#if origSampleUrl}
        <article class="pg-tile pg-tile-orig" class:is-pin-a={pinA === "orig"} class:is-pin-b={pinB === "orig"}>
          <header class="pg-tile-head">
            <div class="pg-tile-title-row">
              <strong class="truncate">Original Reference</strong>
              <span class="badge">Source</span>
            </div>
            <div class="pg-tile-pins">
              <button type="button" class="pg-pin-btn" class:active-a={pinA === "orig"} onclick={() => pinVideo("A", "orig")}>Pin A</button>
              <button type="button" class="pg-pin-btn" class:active-b={pinB === "orig"} onclick={() => pinVideo("B", "orig")}>Pin B</button>
            </div>
          </header>
          <div class="pg-tile-media">
            <video
              use:registerVideo={"orig"}
              src={origSampleUrl}
              muted
              playsinline
              loop={loopEnabled}
              preload="auto"
              class="pg-video"
            ></video>
          </div>
          <footer class="pg-tile-meta tabular-nums">
            <span>{session.source_width && session.source_height ? `${session.source_width}×${session.source_height}` : "Reference"}</span>
            <span>{session.source_codec ? session.source_codec.toUpperCase() : ""}</span>
            <span>{formatBytes(session.source_bytes)} full</span>
          </footer>
        </article>
      {/if}

      <!-- Variant Output Tiles -->
      {#each visibleVariants as variant (variant.id)}
        {@const mediaUrl = previewUrlForRelPath(variant.playback_rel_path)}
        {@const dStats = variantDeltaStats[variant.id]}
        {@const encPct = variant.progress_pct != null ? Math.max(0, Math.min(100, Math.round(variant.progress_pct))) : null}
        {@const sizeRatio = variant.status === "ready" && variant.size_ratio_pct != null ? Math.max(0, variant.size_ratio_pct) : null}
        {@const sizeBarW = sizeRatio != null ? Math.max(2, Math.min(100, sizeRatio)) : null}
        {@const savedPct = sizeRatio != null ? 100 - sizeRatio : null}
        {@const isMinSize = sizeChartStats?.minVariant.id === variant.id}
        <article
          class="pg-tile"
          class:is-encoding={variant.status === "encoding"}
          class:is-pin-a={pinA === variant.id}
          class:is-pin-b={pinB === variant.id}
        >
          {#if variant.status === "encoding"}
            <div
              class="pg-tile-progress-bg"
              style:width={`${Math.max(4, encPct ?? 4)}%`}
              aria-hidden="true"
            ></div>
          {:else if sizeBarW !== null}
            <div
              class="pg-tile-size-bg"
              class:is-min={isMinSize}
              class:is-larger={(sizeRatio ?? 0) >= 100}
              style:width={`${sizeBarW}%`}
              aria-hidden="true"
            ></div>
            {#if sizeChartStats}
              <div
                class="pg-tile-min-marker"
                style:left={`${sizeChartStats.minBarPct}%`}
                title={`Min file size / Max saving: ${sizeChartStats.minVariant.label} (${sizeChartStats.minRatioPct.toFixed(0)}%)`}
                aria-hidden="true"
              ></div>
            {/if}
          {/if}
          <header class="pg-tile-head">
            <div class="pg-tile-title-row">
              <strong class="truncate" title={variant.label}>{variant.label}</strong>
              <span
                class="badge tabular-nums"
                class:badge-ok={variant.status === "ready"}
                class:badge-active={variant.status === "encoding"}
                class:badge-err={variant.status === "failed"}
              >
                {variant.status === "ready" ? "Ready" : variant.status === "encoding" ? (encPct !== null ? `Encoding ${encPct}%` : "Encoding…") : variant.status === "failed" ? "Failed" : variant.status === "canceled" ? "Stopped" : "Queued"}
              </span>
            </div>
            {#if variant.status === "ready"}
              <div class="pg-tile-pins">
                <button type="button" class="pg-pin-btn" class:active-a={pinA === variant.id} onclick={() => pinVideo("A", variant.id)}>Pin A</button>
                <button type="button" class="pg-pin-btn" class:active-b={pinB === variant.id} onclick={() => pinVideo("B", variant.id)}>Pin B</button>
              </div>
            {/if}
          </header>

          <div class="pg-tile-media">
            {#if mediaUrl && variant.status === "ready"}
              <video
                use:registerVideo={variant.id}
                src={mediaUrl}
                muted
                playsinline
                loop={loopEnabled}
                preload="auto"
                class="pg-video"
                class:pg-hidden-video={galleryViewMode !== "outputs"}
              ></video>
              {#if galleryViewMode !== "outputs"}
                <canvas
                  use:registerDeltaCanvas={variant.id}
                  class="pg-delta-canvas"
                ></canvas>
              {/if}
            {:else if variant.status === "failed"}
              <div class="pg-tile-placeholder is-err">{variant.error || "Encode failed"}</div>
            {:else if variant.status === "encoding"}
              <div class="pg-tile-placeholder tabular-nums">{encPct !== null ? `Encoding sample… ${encPct}%` : "Encoding sample…"}</div>
            {:else}
              <div class="pg-tile-placeholder muted">{variant.status === "canceled" ? "Stopped" : "Waiting in queue…"}</div>
            {/if}
          </div>

          <footer class="pg-tile-foot">
            <div class="pg-tile-meta tabular-nums">
              {#if variant.measured_bytes != null}
                <span>{formatBytes(variant.measured_bytes)}</span>
              {/if}
              {#if variant.size_ratio_pct != null}
                <span class:pg-ratio-good={variant.size_ratio_pct < 85} class:pg-ratio-warn={variant.size_ratio_pct >= 100}>
                  {variant.size_ratio_pct.toFixed(0)}% orig
                </span>
              {/if}
              {#if savedPct !== null}
                <span class:pg-ratio-good={savedPct > 0} class:pg-ratio-warn={savedPct <= 0}>
                  {savedPct >= 0 ? `-${savedPct.toFixed(0)}% saved` : `+${Math.abs(savedPct).toFixed(0)}%`}
                </span>
              {/if}
              {#if isMinSize}
                <span class="pg-mini-tag is-min">Max saving</span>
              {/if}
              {#if variant.bitrate_kbps != null}
                <span>{Math.round(variant.bitrate_kbps)} kbps</span>
              {/if}
              {#if variant.elapsed_secs != null}
                <span>{variant.elapsed_secs.toFixed(1)}s</span>
              {/if}
              {#if galleryViewMode !== "outputs" && dStats}
                <span class="pg-delta-metric">
                  MAE {dStats.maePct.toFixed(2)}%{dStats.psnrDb !== null ? ` · ${dStats.psnrDb.toFixed(1)} dB` : ""}
                </span>
              {/if}
            </div>
            {#if variant.status === "ready"}
              <div class="pg-tile-actions">
                <button
                  type="button"
                  class="btn btn-sm btn-ghost pg-apply-btn"
                  onclick={() => openSaveVariantAsPresetModal(variant.recipe, variant.label)}
                  title="Save this variant's recipe as a reusable preset"
                >
                  Save Preset
                </button>
                <button
                  type="button"
                  class="btn btn-sm btn-secondary pg-apply-btn"
                  onclick={() => void applyWinnerToQueue(variant.recipe, variant.label)}
                  title="Apply this recipe to the active Transcode queue"
                >
                  Apply to Queue
                </button>
              </div>
            {/if}
          </footer>
        </article>
      {/each}
    </section>
  {:else}
    <div class="pg-empty-hint">
      <h3>Transcode Playground</h3>
      <p class="muted">
        Pick one or more video clips, choose multiple <strong>Presets</strong> or choose <strong>Fixed</strong> values or <strong>Parameterized</strong> settings for each encoder, and run a fast sample shootout. Play all outputs or live deltas simultaneously, drag the shared timeline to scrub every tile together, or pin any two videos for Side-by-Side, Wipe, and A-vs-B diff inspection.
      </p>
    </div>
  {/if}

  <!-- Preset Designer Modal (Create / Edit / Save from Variant) -->
  {#if presetModalOpen}
    <div
      class="pg-picker-backdrop"
      role="presentation"
      onclick={(e) => {
        if (e.target === e.currentTarget) closePresetModal();
      }}
    >
      <div
        class="pg-preset-modal"
        role="dialog"
        aria-modal="true"
        aria-label={presetEditId ? "Edit Preset" : "Create Preset"}
      >
        <header class="pg-picker-head">
          <div>
            <h3>{presetEditId ? "Edit Preset" : "New Preset"}</h3>
            <p class="muted">Design an encode preset directly in Playground. Hide it from Transcode if it's only for testing.</p>
          </div>
          <button type="button" class="btn btn-sm btn-ghost" aria-label="Close preset designer" onclick={closePresetModal}>
            ×
          </button>
        </header>

        {#if presetError}
          <div class="pg-error-banner">
            <span>{presetError}</span>
          </div>
        {/if}

        <div class="pg-designer-body">
          <label class="pg-field">
            <span class="pg-label">Preset Name</span>
            <input
              type="text"
              class="pg-input"
              placeholder="e.g. HEVC Anime Sharp CRF 19"
              bind:value={presetName}
              onkeydown={(e) => {
                if (e.key === "Enter") {
                  e.preventDefault();
                  void submitPresetModal();
                }
              }}
            />
          </label>

          <div class="pg-designer-row">
            <div class="pg-field">
              <span class="pg-label">Codec</span>
              <SegmentedControl
                size="sm"
                ariaLabel="Preset Codec"
                options={[
                  { value: "hevc", label: "HEVC (x265)" },
                  { value: "av1", label: "AV1 (SVT-AV1)" },
                ]}
                value={presetCodec}
                onchange={onDesignerCodecChange}
              />
            </div>
            <div class="pg-field">
              <span class="pg-label">Container</span>
              <SegmentedControl
                size="sm"
                ariaLabel="Preset Container"
                options={[
                  { value: "mp4", label: "MP4" },
                  { value: "mkv", label: "MKV" },
                ]}
                value={presetContainer}
                onchange={(v) => { presetContainer = v; }}
              />
            </div>
            <div class="pg-field">
              <span class="pg-label">Bit Depth</span>
              <SegmentedControl
                size="sm"
                ariaLabel="Preset Bit Depth"
                options={[
                  { value: "10", label: "10-bit" },
                  { value: "8", label: "8-bit" },
                ]}
                value={presetTenBit ? "10" : "8"}
                onchange={(v) => { presetTenBit = v === "10"; }}
              />
            </div>
          </div>

          <div class="pg-designer-row">
            <label class="pg-field pg-num-field">
              <span class="pg-label">CRF (0–63)</span>
              <input type="number" class="pg-input tabular-nums" min="0" max="63" bind:value={presetCrf} />
            </label>
            <label class="pg-field" style="flex:1;min-width:130px;">
              <span class="pg-label">Effort / Preset</span>
              <input type="text" class="pg-input" bind:value={presetEffort} />
            </label>
            <label class="pg-field" style="min-width:120px;">
              <span class="pg-label">Max Height</span>
              <select class="pg-select" bind:value={presetMaxHeight}>
                <option value="orig">Original</option>
                <option value="2160">2160p (4K)</option>
                <option value="1440">1440p</option>
                <option value="1080">1080p</option>
                <option value="720">720p</option>
                <option value="480">480p</option>
              </select>
            </label>
          </div>

          <div class="pg-quick-chips">
            {#each (presetCodec === "hevc" ? ["fast", "medium", "slow", "slower"] : ["8", "6", "5", "4"]) as ef (ef)}
              <button
                type="button"
                class="pg-chip pg-chip-sm"
                class:active={presetEffort.toLowerCase() === ef}
                onclick={() => { presetEffort = ef; }}
              >
                Effort: {ef}
              </button>
            {/each}
          </div>

          <div class="pg-designer-row">
            <label class="pg-field" style="flex:1;min-width:160px;">
              <span class="pg-label">Pre-Encode Denoise Filter</span>
              <select class="pg-select" bind:value={presetDenoiseFilter}>
                <option value="off">Off</option>
                <option value="temporal">Temporal</option>
                <option value="chroma_speckles">Chroma Speckles</option>
                <option value="general">General</option>
              </select>
            </label>
            {#if presetCodec === "av1"}
              <label class="pg-field pg-num-field" style="width:120px;">
                <span class="pg-label">AV1 Film Grain</span>
                <input type="number" class="pg-input tabular-nums" min="0" max="50" bind:value={presetFilmGrain} />
              </label>
            {:else}
              <label class="pg-field pg-num-field" style="width:130px;">
                <span class="pg-label">HEVC Denoise</span>
                <input type="number" class="pg-input tabular-nums" min="0" max="2000" step="50" bind:value={presetHevcDenoise} />
              </label>
            {/if}
          </div>

          <label class="pg-field">
            <span class="pg-label">Custom FFmpeg / Encoder Flags (Optional)</span>
            <input
              type="text"
              class="pg-input"
              placeholder="e.g. -x265-params strong-intra-smoothing=0"
              bind:value={presetCustomFlags}
            />
          </label>

          <label class="pg-toggle-row">
            <input type="checkbox" bind:checked={presetPlaygroundOnly} />
            <div>
              <strong>Playground-only (hide from Transcode & Queue)</strong>
              <div class="muted" style="font-size:11.5px;">
                When enabled, this preset stays available in Playground without cluttering your Transcode preset list.
              </div>
            </div>
          </label>
        </div>

        <footer class="pg-picker-foot">
          <span class="muted" style="font-size:11.5px;">
            {presetEditId ? "Edits update this saved preset in place." : "New presets are auto-selected for comparison."}
          </span>
          <div class="pg-picker-foot-actions">
            <button type="button" class="btn btn-sm btn-ghost" disabled={presetSaving} onclick={closePresetModal}>
              Cancel
            </button>
            <button
              type="button"
              class="btn btn-sm btn-primary"
              disabled={presetSaving || !presetName.trim()}
              onclick={() => void submitPresetModal()}
            >
              {presetSaving ? "Saving…" : presetEditId ? "Save Changes" : "Create Preset"}
            </button>
          </div>
        </footer>
      </div>
    </div>
  {/if}

  <!-- Video Picker Modal -->
  {#if pickerOpen}
    <div
      class="pg-picker-backdrop"
      role="presentation"
      onclick={(e) => {
        if (e.target === e.currentTarget) closeVideoPicker();
      }}
    >
      <div
        class="pg-picker-modal"
        role="dialog"
        aria-modal="true"
        aria-label="Pick Videos from Video List"
      >
        <header class="pg-picker-head">
          <div>
            <h3>Pick Videos for Playground</h3>
            <p class="muted">Select one or more clips from the active tab to compare in Playground.</p>
          </div>
          <button type="button" class="btn btn-sm btn-ghost" aria-label="Close picker" onclick={closeVideoPicker}>
            ×
          </button>
        </header>

        <div class="pg-picker-toolbar">
          <input
            type="search"
            class="pg-input"
            placeholder="Filter by filename or codec…"
            bind:this={pickerSearch}
            aria-label="Filter videos by filename or codec"
            bind:value={pickerQuery}
            oninput={() => pickerGrid?.scrollTo(0, 0)}
          />
          <button type="button" class="btn btn-sm btn-secondary" onclick={selectAllVisiblePicker}>
            Select All ({filteredPickerClips.length})
          </button>
          <button
            type="button"
            class="btn btn-sm btn-ghost"
            disabled={pickerSelected.length === 0}
            onclick={clearPickerSelection}
          >
            Clear
          </button>
        </div>

        <div class="pg-picker-grid" bind:this={pickerGrid}>
          {#each filteredPickerClips as clip (clip.id)}
            {@const selected = selectedPickerPaths.has(clip.source_path)}
            {@const alreadyIn = sourcePaths.includes(clip.source_path)}
            {@const clipName = clip.source_path.split(/[\\/]/).pop() ?? clip.source_path}
            {@const posterUrl = hooks?.getJobPosterUrl?.(clip.id) ?? ""}
            {@const vStream = clipVideoStream(clip)}
            {@const durSecs = clip.probe?.format.duration_secs ?? null}
            {@const sizeBytes = clip.input_bytes || clip.probe?.format.size_bytes || 0}
            <button
              type="button"
              class="pg-picker-card"
              class:selected
              aria-pressed={selected}
              onclick={() => togglePickerPath(clip.source_path)}
            >
              <div class="pg-picker-thumb">
                {#if posterUrl}
                  <img use:observePickerPoster={posterUrl} alt="" decoding="async" />
                {/if}
                <span class="pg-picker-check" class:checked={selected} aria-hidden="true">
                  {selected ? "✓" : ""}
                </span>
                {#if alreadyIn}
                  <span class="pg-picker-in-badge">In Playground</span>
                {/if}
              </div>
              <div class="pg-picker-card-body">
                <div class="pg-picker-card-title" title={clipName}>{clipName}</div>
                <div class="pg-picker-card-meta tabular-nums muted">
                  {#if vStream?.codec_name}
                    <span>{vStream.codec_name.toUpperCase()}</span>
                  {/if}
                  {#if vStream?.width && vStream?.height}
                    <span>{vStream.width}×{vStream.height}</span>
                  {/if}
                  {#if durSecs}
                    <span>{formatTimecode(durSecs)}</span>
                  {/if}
                  {#if sizeBytes}
                    <span>{formatBytes(sizeBytes)}</span>
                  {/if}
                </div>
              </div>
            </button>
          {:else}
            <div class="pg-picker-empty muted">No matching videos in the active tab.</div>
          {/each}
        </div>

        <footer class="pg-picker-foot">
          <span class="muted tabular-nums">
            {pickerSelected.length} selected · {sourcePaths.length} already in Playground
          </span>
          <div class="pg-picker-foot-actions">
            <button type="button" class="btn btn-sm btn-ghost" onclick={closeVideoPicker}>Cancel</button>
            <button
              type="button"
              class="btn btn-sm btn-primary"
              disabled={pickerSelected.length === 0}
              onclick={confirmVideoPicker}
            >
              Add to Playground ({pickerSelected.length})
            </button>
          </div>
        </footer>
      </div>
    </div>
  {/if}
</div>

<style>
  .pg-cta-group .btn:disabled {
    color: var(--muted);
    background: var(--surface);
    border-color: var(--border);
  }
  .pg-root {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 12px 14px 24px;
    min-height: 0;
  }

  .pg-setup-card {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 12px 14px;
    border-radius: 10px;
    background: var(--surface);
    border: 1px solid var(--border);
  }

  .pg-setup-top {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .pg-source-row {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    gap: 10px;
  }

  .pg-field {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .pg-clips-strip {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding-bottom: 8px;
    border-bottom: 1px solid var(--border);
  }

  .pg-clips-strip-head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .pg-clips-strip-actions {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .pg-clips-chips {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .pg-clip-pill {
    display: inline-flex;
    align-items: center;
    border-radius: 7px;
    border: 1px solid var(--border);
    background: var(--bg);
    max-width: 260px;
    overflow: hidden;
  }

  .pg-clip-pill.active {
    border-color: var(--accent-solid, #3b82f6);
    background: var(--accent-soft, rgba(59, 130, 246, 0.14));
  }

  .pg-clip-pill-btn {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 26px;
    padding: 0 8px;
    border: 0;
    background: transparent;
    color: var(--text);
    font-size: 11.5px;
    cursor: default;
    min-width: 0;
  }

  .pg-clip-pill.active .pg-clip-pill-btn {
    font-weight: 600;
  }

  .pg-clip-name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .pg-clip-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    flex-shrink: 0;
    background: var(--muted);
    opacity: 0.5;
  }

  .pg-clip-dot.is-ready {
    background: var(--ok, #10b981);
    opacity: 1;
  }

  .pg-clip-dot.is-running {
    background: var(--accent-solid, #3b82f6);
    opacity: 1;
  }

  .pg-clip-dot.is-failed {
    background: var(--err, #ef4444);
    opacity: 1;
  }

  .pg-clip-remove {
    height: 26px;
    padding: 0 7px;
    border: 0;
    border-left: 1px solid var(--border);
    background: transparent;
    color: var(--muted);
    font-size: 13px;
    cursor: default;
  }

  .pg-clip-remove:hover {
    color: var(--text);
    background: rgba(148, 163, 184, 0.14);
  }

  .pg-clips-empty {
    font-size: 12px;
    padding: 4px 0;
  }

  .pg-num-field {
    width: 82px;
  }

  .pg-label {
    font-size: 11px;
    font-weight: 600;
    color: var(--muted);
  }

  .pg-input,
  .pg-select {
    height: 30px;
    padding: 0 8px;
    border-radius: 6px;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--text);
    font-size: 12px;
    min-width: 0;
    flex: 1;
  }

  .pg-select-sm {
    height: 26px;
    font-size: 11.5px;
    max-width: 210px;
  }

  .pg-cta-group {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    margin-left: auto;
  }

  .pg-source-meta {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    font-size: 11.5px;
  }

  .pg-presets-panel {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding-top: 8px;
    border-top: 1px solid var(--border);
  }

  .pg-presets-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .pg-preset-group {
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .pg-preset-group-label {
    font-size: 10.5px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--muted);
  }

  .pg-preset-cards {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .pg-preset-pill {
    display: inline-flex;
    align-items: stretch;
    border-radius: 8px;
    border: 1px solid var(--border);
    background: var(--bg);
    overflow: hidden;
    transition: border-color 0.12s ease, background 0.12s ease;
  }

  .pg-preset-pill.active {
    border-color: var(--seg-active-border, var(--accent-border, var(--border-strong)));
    background: var(--seg-active-bg, var(--accent-soft, rgba(59, 130, 246, 0.14)));
  }

  .pg-preset-pill-main {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 4px 9px;
    border: 0;
    background: transparent;
    color: var(--text);
    font-size: 12px;
    cursor: default;
  }

  .pg-preset-pill.active .pg-preset-pill-name,
  .pg-preset-pill-compact.active .pg-preset-pill-main {
    font-weight: 500;
  }

  .pg-preset-pill-spec {
    font-size: 10.5px;
    color: var(--muted);
  }

  .pg-only-badge {
    padding: 1px 5px;
    border-radius: 4px;
    font-size: 9.5px;
    font-weight: 700;
    background: rgba(245, 158, 11, 0.16);
    color: var(--warn, #f59e0b);
    border: 1px solid rgba(245, 158, 11, 0.35);
  }

  .pg-preset-pill-actions {
    display: inline-flex;
    align-items: stretch;
    border-left: 1px solid var(--border);
  }

  .pg-preset-act {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 26px;
    padding: 0;
    border: 0;
    border-left: 1px solid var(--border);
    background: transparent;
    color: var(--muted);
    cursor: default;
  }

  .pg-preset-pill-actions .pg-preset-act:first-child {
    border-left: 0;
  }

  .pg-preset-act:hover {
    background: rgba(148, 163, 184, 0.14);
    color: var(--text);
  }

  .pg-preset-act.is-pg-only {
    color: var(--warn, #f59e0b);
  }

  .pg-preset-act.is-del:hover {
    color: var(--err, #ef4444);
  }

  .pg-tile-actions {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    flex-shrink: 0;
  }

  .pg-preset-modal {
    width: min(580px, 94vw);
    max-height: 86vh;
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 16px 18px;
    border-radius: 12px;
    background: var(--surface);
    border: 1px solid var(--border);
    box-shadow: 0 20px 50px rgba(0, 0, 0, 0.45);
  }

  .pg-designer-body {
    display: flex;
    flex-direction: column;
    gap: 10px;
    overflow-y: auto;
    padding: 2px 0;
  }

  .pg-designer-row {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    gap: 10px;
  }

  .pg-toggle-row {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    padding: 9px 10px;
    border-radius: 8px;
    border: 1px solid var(--border);
    background: var(--bg);
    font-size: 12px;
    cursor: default;
  }

  .pg-toggle-row input {
    margin-top: 2px;
  }

  .pg-preset-chips,
  .pg-quick-chips {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .pg-chip {
    height: 28px;
    padding: 0 10px;
    border-radius: 999px;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--text);
    font-size: 12px;
    cursor: default;
    transition: border-color 0.12s ease, background 0.12s ease;
  }

  .pg-chip-sm {
    height: 23px;
    padding: 0 8px;
    font-size: 11px;
  }

  .pg-chip.active {
    background: var(--accent-soft, rgba(59, 130, 246, 0.16));
    border-color: var(--accent-solid, #3b82f6);
    color: var(--text);
    font-weight: 600;
  }

  .pg-matrix-panel {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding-top: 8px;
    border-top: 1px solid var(--border);
  }

  .pg-matrix-base-row {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    gap: 10px;
  }

  .pg-experiment-count {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 12px;
    font-size: 12px;
    overflow-wrap: anywhere;
  }

  .pg-warning { color: var(--err); }
  .pg-base-select { min-width: min(180px, 100%); max-width: 100%; flex: 1 1 200px; }
  .pg-axes-grid { display: flex; flex-direction: column; gap: 6px; }
  .pg-axis-box {
    display: grid;
    grid-template-columns: minmax(7.5rem, 9rem) 168px minmax(0, 1fr);
    align-items: start;
    gap: 8px 10px;
    min-width: 0;
    padding: 5px 0;
    border-bottom: 1px solid color-mix(in srgb, var(--border) 55%, transparent);
  }
  .pg-axis-box:last-child { border-bottom: none; }
  .pg-axis-name { align-self: start; padding-top: 6px; }
  .pg-mode-seg {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 4px;
    align-items: center;
  }
  .pg-axis-values { display: flex; flex-direction: column; gap: 4px; min-width: 0; }
  .pg-mode-toggle {
    height: 28px;
    padding: 0 9px;
    border-radius: 6px;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--muted);
    font-size: 11.5px;
    font-weight: 500;
    text-align: center;
    white-space: nowrap;
    cursor: default;
    transition: border-color 0.12s ease, background 0.12s ease, color 0.12s ease;
  }
  .pg-mode-toggle.active {
    border-color: var(--seg-active-border, var(--accent-border, var(--border-strong)));
    background: var(--seg-active-bg, var(--accent-soft, rgba(59, 130, 246, 0.15)));
    color: var(--text);
    font-weight: 500;
  }
  .pg-mode-control { display: flex; align-items: center; gap: 8px; min-width: 0; }
  .pg-mode-control .pg-input { flex: 1; min-width: 0; }
  .pg-codec-pills { display: flex; align-items: center; gap: 6px; }
  .pg-axis-hint { font-size: 11px; }
  .pg-axis-value-count { font-size: 10.5px; white-space: nowrap; flex-shrink: 0; }
  .pg-crf-picker { display: flex; flex-direction: column; gap: 4px; margin-top: 2px; }
  .pg-crf-strip {
    display: grid;
    grid-template-columns: repeat(20, minmax(0, 1fr));
    gap: 2px;
  }
  .pg-crf-cell {
    height: 24px;
    padding: 0;
    border-radius: 4px;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--muted);
    font-size: 11px;
    font-weight: 500;
    cursor: default;
    transition: border-color 0.1s ease, background 0.1s ease, color 0.1s ease;
  }
  .pg-crf-cell:hover { border-color: var(--accent-solid, #3b82f6); color: var(--text); }
  .pg-crf-cell.active {
    border-color: var(--accent-solid, #3b82f6);
    background: var(--accent-solid, #3b82f6);
    color: var(--accent-solid-text, var(--accent-fg, #fff));
    font-weight: 700;
  }
  .pg-crf-markers {
    display: grid;
    grid-template-columns: repeat(20, minmax(0, 1fr));
    gap: 2px;
    align-items: start;
  }
  .pg-crf-marker {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 2px;
    padding: 2px 3px 3px;
    border: 0;
    border-radius: 4px;
    background: transparent;
    color: var(--muted);
    cursor: default;
    font-size: 10px;
    min-width: 0;
  }
  .pg-crf-marker:hover { background: rgba(148, 163, 184, 0.1); color: var(--text); }
  .pg-crf-marker.active { color: var(--text); font-weight: 600; }
  .pg-crf-marker-bar { width: 100%; height: 3px; border-radius: 999px; opacity: 0.78; }
  .pg-crf-marker.is-band-0 .pg-crf-marker-bar { background: #10b981; }
  .pg-crf-marker.is-band-1 .pg-crf-marker-bar { background: #3b82f6; }
  .pg-crf-marker.is-band-2 .pg-crf-marker-bar { background: #f59e0b; }
  .pg-crf-marker-text { display: flex; flex-wrap: wrap; justify-content: center; gap: 3px; line-height: 1.15; }
  .pg-progress-banner {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 10px 12px;
    border-radius: 8px;
    background: var(--surface);
    border: 1px solid var(--border);
  }

  .pg-progress-head {
    display: flex;
    justify-content: space-between;
    font-size: 12px;
    font-weight: 600;
  }

  .pg-error-banner {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 9px 12px;
    border-radius: 8px;
    border: 1px solid var(--err, #ef4444);
    background: rgba(239, 68, 68, 0.1);
    color: var(--err, #ef4444);
    font-size: 12px;
  }

  .pg-transport-bar {
    position: sticky;
    top: 0;
    z-index: 6;
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 10px 12px;
    border-radius: 10px;
    background: var(--surface);
    border: 1px solid var(--border);
    box-shadow: 0 4px 16px rgba(0, 0, 0, 0.14);
  }

  .pg-transport-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .pg-transport-left,
  .pg-transport-right {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
  }

  .pg-play-btn {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }

  .pg-scrub-row {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .pg-timecode {
    font-size: 11.5px;
    font-family: var(--mono, monospace);
    min-width: 48px;
  }

  .pg-scrub-track {
    position: relative;
    flex: 1;
    height: 22px;
    display: flex;
    align-items: center;
    cursor: default;
    touch-action: none;
    user-select: none;
  }

  .pg-scrub-rail {
    position: relative;
    width: 100%;
    height: 6px;
    border-radius: 999px;
    background: var(--surface-2, rgba(148, 163, 184, 0.25));
  }

  .pg-scrub-fill {
    height: 100%;
    border-radius: 999px;
    background: var(--accent-solid, #3b82f6);
  }

  .pg-scrub-thumb {
    position: absolute;
    top: 50%;
    width: 14px;
    height: 14px;
    border-radius: 50%;
    background: var(--accent-solid, #3b82f6);
    border: 2px solid var(--surface);
    box-shadow: 0 1px 4px rgba(0, 0, 0, 0.35);
    transform: translate(-50%, -50%);
  }

  .pg-compare-panel {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 12px;
    border-radius: 10px;
    background: var(--surface);
    border: 1px solid var(--accent-solid, #3b82f6);
  }

  .pg-compare-head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .pg-compare-titles,
  .pg-compare-actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    font-size: 12.5px;
  }

  .pg-pin-tag {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 19px;
    height: 19px;
    border-radius: 5px;
    font-size: 11px;
    font-weight: 600;
    color: var(--media-overlay-fg);
  }

  .pg-pin-tag.is-a {
    background: var(--compare-a);
    color: var(--compare-a-fg);
  }

  .pg-pin-tag.is-b {
    background: var(--compare-b);
    color: var(--compare-b-fg);
  }

  .pg-pin-tag.is-delta {
    background: #9333ea;
  }

  .pg-compare-sbs {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 10px;
  }

  .pg-compare-wipe-delta {
    display: grid;
    grid-template-columns: minmax(0, 1.1fr) minmax(0, 1fr);
    gap: 10px;
    align-items: start;
  }

  @media (max-width: 960px) {
    .pg-compare-sbs,
    .pg-compare-wipe-delta {
      grid-template-columns: 1fr;
    }
  }

  .pg-compare-slot {
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .pg-compare-slot-lbl {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 11.5px;
  }

  .pg-wipe-stage {
    position: relative;
    width: 100%;
    max-height: 420px;
    aspect-ratio: 16 / 9;
    background: var(--media-stage);
    border-radius: 8px;
    overflow: hidden;
    cursor: ew-resize;
    touch-action: none;
    user-select: none;
  }

  .pg-wipe-video {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: contain;
    pointer-events: none;
  }

  .pg-wipe-divider {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 2px;
    background: var(--media-overlay-fg);
    box-shadow: 0 0 8px rgba(0, 0, 0, 0.7);
    transform: translateX(-50%);
    pointer-events: none;
  }

  .pg-wipe-handle {
    position: absolute;
    top: 50%;
    left: 50%;
    transform: translate(-50%, -50%);
    width: 28px;
    height: 28px;
    border-radius: 50%;
    background: rgba(15, 23, 42, 0.85);
    color: var(--media-overlay-fg);
    border: 1.5px solid var(--media-overlay-fg);
    display: flex;
    align-items: center;
    justify-content: center;
    font-size: 12px;
    font-weight: 600;
  }

  .pg-wipe-badge {
    position: absolute;
    top: 8px;
    padding: 3px 8px;
    border-radius: 6px;
    background: rgba(0, 0, 0, 0.68);
    color: var(--media-overlay-fg);
    font-size: 11px;
    font-weight: 600;
    pointer-events: none;
  }

  .pg-wipe-badge.is-left { left: 8px; }
  .pg-wipe-badge.is-right { right: 8px; }

  .pg-compare-delta-wrap {
    position: relative;
    display: flex;
    justify-content: center;
    background: var(--media-stage);
    border-radius: 8px;
    overflow: hidden;
  }

  .pg-compare-delta-wrap.is-wipe-paired {
    width: 100%;
    max-height: 420px;
    aspect-ratio: 16 / 9;
  }

  .pg-compare-delta-canvas {
    width: 100%;
    aspect-ratio: 16 / 9;
    object-fit: contain;
    display: block;
  }

  .pg-delta-wipe-guide {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 1.5px;
    background: rgba(255, 255, 255, 0.72);
    box-shadow: 0 0 6px rgba(0, 0, 0, 0.85);
    transform: translateX(-50%);
    pointer-events: none;
  }

  /* Space-Saved & File Size Chart Card */
  .pg-savings-card {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 12px 14px;
    border-radius: 10px;
    background: var(--surface);
    border: 1px solid var(--border);
  }

  .pg-savings-head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .pg-savings-title {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 12.5px;
  }

  .pg-savings-legend {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px;
    font-size: 11px;
  }

  .pg-legend-pill {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    color: var(--muted);
  }

  .pg-legend-dot {
    width: 8px;
    height: 8px;
    border-radius: 999px;
    display: inline-block;
  }

  .pg-legend-pill.is-min .pg-legend-dot { background: #10b981; }
  .pg-legend-pill.is-cur .pg-legend-dot { background: #3b82f6; }

  .pg-savings-hero {
    padding-top: 20px;
  }

  .pg-savings-track {
    position: relative;
    height: 30px;
    border-radius: 8px;
    background: var(--surface-2, rgba(148, 163, 184, 0.12));
    border: 1px solid var(--border);
    display: flex;
    align-items: center;
  }

  .pg-savings-bg-fill {
    position: absolute;
    inset: 0 auto 0 0;
    border-radius: 7px 0 0 7px;
    background: color-mix(in srgb, #3b82f6 22%, transparent);
    border-right: 2px solid #3b82f6;
    pointer-events: none;
    transition: width 180ms ease;
  }

  .pg-savings-bg-fill.is-larger {
    background: color-mix(in srgb, #ef4444 20%, transparent);
    border-right-color: #ef4444;
  }

  .pg-savings-marker {
    position: absolute;
    top: -4px;
    bottom: -4px;
    width: 2px;
    transform: translateX(-50%);
    pointer-events: none;
    z-index: 2;
  }

  .pg-savings-marker.is-min {
    background: #10b981;
  }

  .pg-savings-marker.is-cur {
    background: #3b82f6;
  }

  .pg-marker-tag {
    position: absolute;
    bottom: calc(100% + 2px);
    left: 50%;
    transform: translateX(-50%);
    white-space: nowrap;
    padding: 1px 6px;
    border-radius: 4px;
    font-size: 10px;
    font-weight: 600;
    color: #fff;
  }

  .pg-savings-marker.is-min .pg-marker-tag {
    background: #059669;
  }

  .pg-savings-marker.is-cur .pg-marker-tag {
    background: var(--compare-a);
    color: var(--compare-a-fg);
  }

  .pg-savings-track-labels {
    position: relative;
    z-index: 1;
    width: 100%;
    padding: 0 10px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    font-size: 11.5px;
  }

  .pg-savings-chart {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .pg-chart-row {
    display: grid;
    grid-template-columns: minmax(110px, 190px) minmax(0, 1fr) minmax(130px, 185px);
    align-items: center;
    gap: 8px;
    padding: 3px 6px;
    border-radius: 6px;
    border: 1px solid transparent;
    background: transparent;
    color: var(--text);
    text-align: left;
    font-size: 11.5px;
    cursor: default;
  }

  .pg-chart-row.is-orig {
    cursor: default;
  }

  .pg-chart-row:not(.is-orig):hover {
    background: var(--surface-2, rgba(148, 163, 184, 0.1));
  }

  .pg-chart-row.is-cur {
    border-color: color-mix(in srgb, var(--compare-a) 45%, transparent);
    background: color-mix(in srgb, var(--compare-a) 8%, transparent);
  }

  .pg-chart-label {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    min-width: 0;
  }

  .pg-chart-bar-wrap {
    position: relative;
    height: 14px;
    border-radius: 4px;
    background: var(--surface-2, rgba(148, 163, 184, 0.12));
    overflow: hidden;
  }

  .pg-chart-bar {
    height: 100%;
    border-radius: 4px;
    background: color-mix(in srgb, #10b981 36%, transparent);
    border-right: 2px solid #10b981;
    transition: width 160ms ease;
  }

  .pg-chart-bar.is-orig {
    background: rgba(148, 163, 184, 0.25);
    border-right: 1px solid rgba(148, 163, 184, 0.5);
  }

  .pg-chart-bar.is-min {
    background: color-mix(in srgb, #10b981 48%, transparent);
    border-right: 2px solid #059669;
  }

  .pg-chart-bar.is-cur {
    background: color-mix(in srgb, var(--compare-a) 38%, transparent);
    border-right: 2px solid var(--compare-a);
  }

  .pg-chart-bar.is-larger {
    background: color-mix(in srgb, var(--danger) 32%, transparent);
    border-right: 2px solid var(--danger);
  }

  .pg-chart-min-guide {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 0;
    border-left: 1.5px dashed #10b981;
    pointer-events: none;
  }

  .pg-chart-val {
    text-align: right;
    white-space: nowrap;
    font-size: 11px;
  }

  .pg-mini-tag {
    display: inline-flex;
    align-items: center;
    padding: 0 5px;
    border-radius: 4px;
    font-size: 9.5px;
    font-weight: 600;
    line-height: 1.5;
  }

  .pg-mini-tag.is-min {
    background: color-mix(in srgb, var(--ok) 18%, transparent);
    color: var(--ok);
  }

  .pg-mini-tag.is-cur {
    background: color-mix(in srgb, var(--compare-a) 18%, transparent);
    color: var(--compare-a);
  }

  .pg-gallery-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(295px, 1fr));
    gap: 12px;
  }

  .pg-tile {
    position: relative;
    overflow: hidden;
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 10px;
    border-radius: 10px;
    background: var(--surface);
    border: 1px solid var(--border);
  }

  .pg-tile > :not(.pg-tile-progress-bg):not(.pg-tile-size-bg):not(.pg-tile-min-marker) {
    position: relative;
    z-index: 1;
  }

  .pg-tile-progress-bg {
    position: absolute;
    inset: 0 auto 0 0;
    background: color-mix(in srgb, var(--accent-solid, #3b82f6) 15%, transparent);
    border-right: 2px solid color-mix(in srgb, var(--accent-solid, #3b82f6) 45%, transparent);
    pointer-events: none;
    transition: width 160ms linear;
    z-index: 0;
  }

  .pg-tile-size-bg {
    position: absolute;
    inset: 0 auto 0 0;
    background: color-mix(in srgb, #10b981 11%, transparent);
    border-right: 2px solid color-mix(in srgb, #10b981 42%, transparent);
    pointer-events: none;
    transition: width 180ms ease;
    z-index: 0;
  }

  .pg-tile-size-bg.is-min {
    background: color-mix(in srgb, #10b981 16%, transparent);
    border-right-color: #059669;
  }

  .pg-tile-size-bg.is-larger {
    background: color-mix(in srgb, #ef4444 10%, transparent);
    border-right-color: color-mix(in srgb, #ef4444 45%, transparent);
  }

  .pg-tile-min-marker {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 0;
    border-left: 1.5px dashed color-mix(in srgb, #10b981 70%, transparent);
    pointer-events: none;
    z-index: 0;
  }

  .pg-tile.is-pin-a {
    border-color: var(--compare-a);
  }

  .pg-tile.is-pin-b {
    border-color: var(--compare-b);
  }

  .pg-tile-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }

  .pg-tile-title-row {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    font-size: 12.5px;
  }

  .pg-tile-pins {
    display: flex;
    gap: 4px;
    flex-shrink: 0;
  }

  .pg-pin-btn {
    height: 22px;
    padding: 0 7px;
    border-radius: 5px;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--text);
    font-size: 10.5px;
    font-weight: 600;
    cursor: default;
  }

  .pg-pin-btn.active-a {
    background: var(--compare-a);
    border-color: var(--compare-a);
    color: var(--compare-a-fg);
  }

  .pg-pin-btn.active-b {
    background: var(--compare-b);
    border-color: var(--compare-b);
    color: var(--compare-b-fg);
  }

  .pg-tile-media {
    position: relative;
    width: 100%;
    aspect-ratio: 16 / 9;
    border-radius: 7px;
    overflow: hidden;
    background: var(--media-stage);
    display: flex;
    align-items: center;
    justify-content: center;
  }

  .pg-video,
  .pg-delta-canvas {
    width: 100%;
    height: 100%;
    object-fit: contain;
    display: block;
  }

  .pg-hidden-video {
    position: absolute;
    width: 1px;
    height: 1px;
    opacity: 0;
    pointer-events: none;
  }

  .pg-tile-placeholder {
    padding: 12px;
    text-align: center;
    font-size: 12px;
    color: var(--muted);
  }

  .pg-tile-placeholder.is-err {
    color: var(--err, #ef4444);
  }

  .pg-tile-foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .pg-tile-meta {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    font-size: 11px;
    color: var(--muted);
  }

  .pg-ratio-good {
    color: var(--ok, #10b981);
    font-weight: 600;
  }

  .pg-ratio-warn {
    color: var(--warn, #f59e0b);
    font-weight: 600;
  }

  .pg-delta-metric {
    color: var(--accent-solid, #3b82f6);
    font-weight: 600;
  }

  .pg-apply-btn {
    flex-shrink: 0;
    height: 24px;
    padding: 0 8px;
    font-size: 11px;
  }

  .pg-empty-hint {
    padding: 28px 20px;
    border-radius: 10px;
    border: 1px dashed var(--border);
    background: var(--surface);
    text-align: center;
    max-width: 680px;
    margin: 12px auto;
  }

  .pg-empty-hint h3 {
    margin: 0 0 8px;
    font-size: 15px;
  }

  .pg-empty-hint p {
    margin: 0;
    font-size: 12.5px;
    line-height: 1.5;
  }

  .pg-picker-backdrop {
    position: fixed;
    inset: 0;
    z-index: 1000;
    background: rgba(0, 0, 0, 0.58);
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 20px;
  }

  .pg-picker-modal {
    width: min(860px, 94vw);
    max-height: min(82vh, calc(100dvh - 40px));
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 14px 16px;
    border-radius: 12px;
    background: var(--surface);
    border: 1px solid var(--border);
    box-shadow: 0 20px 50px rgba(0, 0, 0, 0.45);
  }

  .pg-picker-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 10px;
  }

  .pg-picker-head h3 {
    margin: 0;
    font-size: 14.5px;
  }

  .pg-picker-head p {
    margin: 2px 0 0;
    font-size: 12px;
  }

  .pg-picker-toolbar input {
    min-width: 0;
  }

  .pg-picker-head, .pg-picker-toolbar, .pg-picker-foot {
    flex: none;
  }

  .pg-picker-toolbar {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .pg-picker-grid {
    /* Without a minimum row track, the clipped button's auto minimum
       is just its borders. A large library then collapses every card. */
    flex: 1 1 auto;
    min-height: 0;
    overflow-y: auto;
    overscroll-behavior: contain;
    display: grid;
    align-content: start;
    grid-auto-rows: max-content;
    grid-template-columns: repeat(auto-fill, minmax(min(195px, 100%), 1fr));
    gap: 10px;
    padding: 2px;
  }

  .pg-picker-card {
    min-width: 0;
    display: flex;
    flex-direction: column;
    text-align: left;
    padding: 0;
    border-radius: 9px;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--text);
    overflow: hidden;
    cursor: default;
    transition: border-color 0.12s ease, box-shadow 0.12s ease;
  }

  .pg-picker-card.selected {
    border-color: var(--accent-solid, #3b82f6);
    box-shadow: 0 0 0 1px var(--accent-solid, #3b82f6);
  }

  .pg-picker-thumb {
    flex: none;
    position: relative;
    width: 100%;
    aspect-ratio: 16 / 9;
    background: #0b0f19;
    overflow: hidden;
  }

  .pg-picker-thumb img {
    visibility: hidden;
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }

  .pg-picker-check {
    position: absolute;
    top: 6px;
    left: 6px;
    width: 20px;
    height: 20px;
    border-radius: 5px;
    border: 1.5px solid rgba(255, 255, 255, 0.85);
    background: rgba(15, 23, 42, 0.65);
    color: var(--media-overlay-fg);
    font-size: 12px;
    font-weight: 600;
    display: flex;
    align-items: center;
    justify-content: center;
  }

  .pg-picker-check.checked {
    background: var(--accent-solid, #3b82f6);
    border-color: var(--accent-solid, #3b82f6);
    color: var(--accent-solid-text, var(--accent-fg, #fff));
  }

  .pg-picker-in-badge {
    position: absolute;
    top: 6px;
    right: 6px;
    padding: 2px 6px;
    border-radius: 4px;
    background: rgba(16, 185, 129, 0.88);
    color: var(--media-overlay-fg);
    font-size: 10px;
    font-weight: 600;
  }

  .pg-picker-card-body {
    min-width: 0;
    flex: none;
    padding: 7px 8px;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .pg-picker-card-title {
    font-size: 11.5px;
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .pg-picker-card-meta {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
    font-size: 10.5px;
  }

  .pg-picker-empty {
    grid-column: 1 / -1;
    text-align: center;
    padding: 28px;
    font-size: 12px;
  }

  .pg-picker-foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding-top: 8px;
    border-top: 1px solid var(--border);
    font-size: 12px;
  }

  .pg-picker-foot-actions {
    display: flex;
    align-items: center;
    gap: 8px;
  }
</style>
