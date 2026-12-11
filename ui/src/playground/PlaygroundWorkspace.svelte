<script lang="ts">
  import { onDestroy } from "svelte";
  import type { DenoiseFilter, EncodeRecipe, NamedPreset } from "../app-domain";
  import { showToast } from "../chrome/chrome.svelte";
  import ProgressBar from "../components/ProgressBar.svelte";
  import SegmentedControl from "../components/SegmentedControl.svelte";
  import { formatBytes } from "../format-media";
  import {
    BUILTIN_PLAYGROUND_PRESETS,
    PLAYGROUND_AXES,
    addPlaygroundSources,
    makeDefaultRecipe,
    playgroundWorkspaceState,
    previewUrlForRelPath,
    recordPlaygroundSession,
    removePlaygroundSource,
    setActivePlaygroundSource,
    type PlaygroundAxisKind,
    type PlaygroundPresetItem,
    type PlaygroundRunMode,
    type PlaygroundRunRequest,
    type PlaygroundSession,
    type PlaygroundSourceInfo,
  } from "./playground-workspace.svelte";
  import {
    computeWipePercentFromPointer,
    sampleHeatmapColor,
  } from "../preview/compare-helpers";

  const MAX_VARIANTS = 16;

  // Setup state (multi-file source queue synced via playgroundWorkspaceState)
  const sourcePaths = $derived(playgroundWorkspaceState.sourcePaths);
  const selectedSourcePath = $derived(playgroundWorkspaceState.activeSourcePath);
  const sessionsBySource = $derived(playgroundWorkspaceState.sessionsBySource);
  let sourceInfo = $state<PlaygroundSourceInfo | null>(null);
  let startSecs = $state<number>(0);
  let durationSecs = $state<number>(8);
  let runMode = $state<PlaygroundRunMode>("presets");
  let runAllQueue = $state<string[]>([]);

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

  // Matrix (A × B) mode state
  let baseCodec = $state<"hevc" | "av1">("hevc");
  let baseCrf = $state<number>(20);
  let baseEffort = $state<string>("slow");
  let baseTenBit = $state<boolean>(true);
  let axisAKind = $state<PlaygroundAxisKind>("crf");
  let axisAInput = $state<string>("18, 22, 26");
  let axisBKind = $state<PlaygroundAxisKind | "none">("effort");
  let axisBInput = $state<string>("medium, slow");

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
  type CompareViewMode = "side_by_side" | "wipe" | "delta";
  let pinA = $state<string | null>(null);
  let pinB = $state<string | null>(null);
  let compareViewMode = $state<CompareViewMode>("side_by_side");
  let wipePct = $state<number>(50);
  let wipeStageEl = $state<HTMLDivElement | null>(null);
  let isDraggingWipe = $state<boolean>(false);

  // Busy flags
  let startingRun = $state<boolean>(false);
  let clearingCache = $state<boolean>(false);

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
  let dismissedErrorKey = $state<string | null>(null);
  const errorBannerKey = $derived(
    session?.error ? `${session.session_id}:${session.error}` : null,
  );
  const hooks = $derived(playgroundWorkspaceState.hooks);
  const tabClips = $derived(
    playgroundWorkspaceState.jobs.filter(
      (j) => j.source_path && !j.source_path.startsWith("mock://")
    )
  );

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

  const axisAMeta = $derived(
    PLAYGROUND_AXES.find((a) => a.kind === axisAKind) ?? PLAYGROUND_AXES[0]
  );
  const axisBMeta = $derived(
    axisBKind === "none" ? null : PLAYGROUND_AXES.find((a) => a.kind === axisBKind) ?? null
  );

  function parseCsvValues(raw: string): string[] {
    return raw
      .split(/[,;\n]+/)
      .map((s) => s.trim())
      .filter((s) => s.length > 0);
  }

  const parsedAxisA = $derived(parseCsvValues(axisAInput));
  const parsedAxisB = $derived(axisBKind === "none" ? [] : parseCsvValues(axisBInput));
  const estimatedCount = $derived.by(() => {
    if (runMode === "presets") return Math.min(MAX_VARIANTS, selectedPresetIds.length);
    const aLen = parsedAxisA.length;
    if (aLen === 0) return 0;
    const bLen = axisBKind !== "none" && axisBKind !== axisAKind && parsedAxisB.length > 0
      ? parsedAxisB.length
      : 1;
    return Math.min(MAX_VARIANTS, aLen * bLen);
  });

  const origSampleUrl = $derived(previewUrlForRelPath(session?.original_sample_rel_path));
  const readyVariants = $derived(
    (session?.variants ?? []).filter((v) => v.status === "ready" && Boolean(v.playback_rel_path))
  );

  // Sync default source from active tab or existing session
  $effect(() => {
    if (sourcePaths.length === 0) {
      if (session?.source_path) {
        addPlaygroundSources([session.source_path], true);
      } else if (tabClips.length > 0) {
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
      sourceInfo = null;
    }
  });

  // Advance sequential Run All Clips queue when the current clip finishes
  $effect(() => {
    if (runAllQueue.length === 0 || startingRun) return;
    if (!session || session.running) return;
    if (session.canceled) {
      runAllQueue = [];
      return;
    }
    const [nextPath, ...rest] = runAllQueue;
    runAllQueue = rest;
    setActivePlaygroundSource(nextPath);
    void startPlaygroundRun(nextPath);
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
    try {
      const info = await hooks.invoke<PlaygroundSourceInfo>("playground_probe_source", {
        sourcePath: path,
      });
      if (reqSeq !== probeRequestSeq) return;
      sourceInfo = info;
      if (info.duration_secs && info.duration_secs > 0) {
        const d = Math.min(durationSecs, info.duration_secs);
        startSecs = info.duration_secs > d ? Math.round(info.duration_secs * 0.2 * 10) / 10 : 0;
      }
    } catch {
      if (reqSeq !== probeRequestSeq) return;
      sourceInfo = null;
    }
  }

  async function browseSourceFile(): Promise<void> {
    if (!hooks) return;
    const picked = await hooks.pickVideoFile();
    if (!picked) return;
    addPlaygroundSources([picked], true);
    await probeSelectedSource(picked);
  }

  function openVideoPicker(): void {
    pickerQuery = "";
    pickerSelected = [];
    pickerOpen = true;
  }

  function closeVideoPicker(): void {
    pickerOpen = false;
  }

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
    addPlaygroundSources(pickerSelected, true);
    showToast(
      `Added ${pickerSelected.length} video${pickerSelected.length === 1 ? "" : "s"} to Playground.`,
      "info"
    );
    pickerOpen = false;
    pickerSelected = [];
  }

  function onWindowKeyDown(e: KeyboardEvent): void {
    if (presetModalOpen && e.key === "Escape") {
      e.preventDefault();
      closePresetModal();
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
    if (!selectedPresetIds.includes(key) && selectedPresetIds.length < MAX_VARIANTS) {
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
      showToast(
        presetEditId ? `Updated preset "${saved.name}".` : `Created preset "${saved.name}".`,
        "success"
      );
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
      showToast(`Duplicated preset as "${saved.name}".`, "info");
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
      showToast(
        next
          ? `"${np.name}" is now Playground-only (hidden from Transcode).`
          : `"${np.name}" is now visible in Transcode and Playground.`,
        "info"
      );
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
      showToast(`Deleted preset "${np.name}".`, "info");
    } catch (err) {
      showToast(String(err), "warn");
    }
  }

  function clipStatusFor(path: string): "running" | "ready" | "failed" | "idle" {
    const s = sessionsBySource[path];
    if (!s) return "idle";
    if (s.running) return "running";
    if (s.error) return "failed";
    if (s.variants.some((v) => v.status === "ready")) return "ready";
    if (s.variants.some((v) => v.status === "failed")) return "failed";
    return "idle";
  }

  function togglePresetId(id: string): void {
    if (selectedPresetIds.includes(id)) {
      selectedPresetIds = selectedPresetIds.filter((x) => x !== id);
    } else if (selectedPresetIds.length < MAX_VARIANTS) {
      selectedPresetIds = [...selectedPresetIds, id];
    } else {
      showToast(`Maximum ${MAX_VARIANTS} presets per Playground run.`, "info");
    }
  }

  function toggleAxisChip(which: "a" | "b", val: string): void {
    const current = which === "a" ? parseCsvValues(axisAInput) : parseCsvValues(axisBInput);
    const exists = current.some((x) => x.toLowerCase() === val.toLowerCase());
    const next = exists
      ? current.filter((x) => x.toLowerCase() !== val.toLowerCase())
      : [...current, val];
    if (which === "a") axisAInput = next.join(", ");
    else axisBInput = next.join(", ");
  }

  function onAxisAChange(nextKind: PlaygroundAxisKind): void {
    axisAKind = nextKind;
    const meta = PLAYGROUND_AXES.find((a) => a.kind === nextKind);
    if (meta) axisAInput = meta.defaultValues.join(", ");
    if (axisBKind === nextKind) axisBKind = "none";
  }

  function onAxisBChange(nextKind: PlaygroundAxisKind | "none"): void {
    axisBKind = nextKind;
    if (nextKind !== "none") {
      const meta = PLAYGROUND_AXES.find((a) => a.kind === nextKind);
      if (meta) axisBInput = meta.defaultValues.join(", ");
    }
  }

  function onBaseCodecChange(nextCodec: "hevc" | "av1"): void {
    baseCodec = nextCodec;
    if (nextCodec === "hevc") {
      baseCrf = 20;
      baseEffort = "slow";
    } else {
      baseCrf = 27;
      baseEffort = "5";
    }
  }

  async function startPlaygroundRun(overridePath?: string): Promise<void> {
    if (!hooks || startingRun) return;
    const targetPath = overridePath ?? selectedSourcePath;
    if (!targetPath) {
      showToast("Choose a source video first.", "warn");
      return;
    }
    const baseRecipe = makeDefaultRecipe({
      codec: baseCodec,
      crf: baseCrf,
      effort: baseEffort,
      ten_bit: baseTenBit,
      aq_mode: baseCodec === "hevc" ? 2 : null,
      container: "mp4",
    });

    const chosenPresets = allAvailablePresets.filter((p) => selectedPresetIds.includes(p.id));
    if (runMode === "presets" && chosenPresets.length === 0) {
      showToast("Select at least one preset to compare.", "warn");
      return;
    }
    if (runMode === "matrix" && parsedAxisA.length === 0) {
      showToast("Add at least one value for Axis A.", "warn");
      return;
    }

    const request: PlaygroundRunRequest = {
      source_path: targetPath,
      start_secs: Number.isFinite(startSecs) ? Math.max(0, startSecs) : 0,
      duration_secs: Number.isFinite(durationSecs) ? Math.max(3, Math.min(30, durationSecs)) : 8,
      mode: runMode,
      base_recipe: baseRecipe,
      presets: runMode === "presets" ? chosenPresets : [],
      axis_a: runMode === "matrix" ? { kind: axisAKind, values: parsedAxisA } : null,
      axis_b:
        runMode === "matrix" && axisBKind !== "none" && axisBKind !== axisAKind && parsedAxisB.length > 0
          ? { kind: axisBKind, values: parsedAxisB }
          : null,
    };

    startingRun = true;
    try {
      const started = await hooks.invoke<PlaygroundSession>("playground_start_run", { request });
      recordPlaygroundSession(started);
    } catch (err) {
      runAllQueue = [];
      showToast(String(err), "warn");
    } finally {
      startingRun = false;
    }
  }

  async function startRunAllClips(): Promise<void> {
    if (sourcePaths.length === 0 || startingRun || session?.running) return;
    const [first, ...rest] = sourcePaths;
    runAllQueue = rest;
    setActivePlaygroundSource(first);
    await startPlaygroundRun(first);
  }

  async function stopPlaygroundRun(): Promise<void> {
    if (!hooks) return;
    runAllQueue = [];
    try {
      await hooks.invoke("playground_cancel_run");
      showToast("Stopping Playground run…", "info");
    } catch (err) {
      showToast(String(err), "warn");
    }
  }

  async function clearPlaygroundCache(): Promise<void> {
    if (!hooks || clearingCache) return;
    clearingCache = true;
    runAllQueue = [];
    pauseAllVideos();
    try {
      const freed = await hooks.invoke<number>("playground_clear_cache");
      playgroundWorkspaceState.session = null;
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
    if (pinA && pinB && compareViewMode === "delta" && compareVideoA && compareVideoB && compareDeltaCanvas) {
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
      (galleryViewMode !== "outputs" || (pinA && pinB && compareViewMode === "delta")) &&
      now - lastDeltaRenderMs >= 33
    ) {
      lastDeltaRenderMs = now;
      renderAllDeltasOnce();
    }

    if (isPlayingAll || galleryViewMode !== "outputs" || (pinA && pinB && compareViewMode === "delta")) {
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
      (Boolean(pinA && pinB) && compareViewMode === "delta");
    if (needsLoop) {
      ensureRafLoop();
    }
  });

  // Re-render deltas immediately when gain or view mode changes while paused
  $effect(() => {
    void galleryViewMode;
    void deltaGain;
    void compareViewMode;
    if (!isPlayingAll) {
      requestAnimationFrame(() => renderAllDeltasOnce());
    }
  });

  onDestroy(() => {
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
    const v = session.variants.find((item) => item.id === pinKey);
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
    if (!wipeStageEl) return;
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
  const runProgressPct = $derived(
    session && session.total_count > 0
      ? Math.round((session.completed_count / session.total_count) * 100)
      : 0
  );
</script>

<svelte:window onkeydown={onWindowKeyDown} />

<div class="pg-root">
  <!-- Setup Card -->
  <section class="pg-setup-card" aria-label="Playground Configuration">
    <div class="pg-setup-top">
      <!-- Multi-File Source Clips Strip -->
      <div class="pg-clips-strip">
        <div class="pg-clips-strip-head">
          <span class="pg-label">Source Videos ({sourcePaths.length})</span>
          <div class="pg-clips-strip-actions">
            {#if tabClips.length > 0}
              <button type="button" class="btn btn-sm btn-secondary" onclick={openVideoPicker}>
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
              { value: "matrix", label: "Parameterize (A × B)" },
            ]}
            value={runMode}
            onchange={(v) => { runMode = v; }}
          />
        </div>

        <div class="pg-cta-group">
          {#if session?.running}
            <button type="button" class="btn btn-sm btn-danger" onclick={stopPlaygroundRun}>
              {runAllQueue.length > 0 ? `Stop Run (${runAllQueue.length} queued)` : "Stop Run"}
            </button>
          {:else}
            {#if sourcePaths.length > 1}
              <button
                type="button"
                class="btn btn-sm btn-secondary"
                disabled={startingRun || estimatedCount === 0}
                onclick={() => void startRunAllClips()}
                title="Run this Playground experiment sequentially across all added clips"
              >
                Run All Clips ({sourcePaths.length})
              </button>
            {/if}
            <button
              type="button"
              class="btn btn-sm btn-primary"
              disabled={startingRun || !selectedSourcePath || estimatedCount === 0}
              onclick={() => void startPlaygroundRun()}
            >
              {startingRun ? "Starting…" : `Run Playground (${estimatedCount})`}
            </button>
          {/if}
          {#if session}
            <button
              type="button"
              class="btn btn-sm btn-ghost"
              disabled={clearingCache}
              onclick={clearPlaygroundCache}
              title="Delete temporary Playground clips"
            >
              {clearingCache ? "Clearing…" : "Clear Cache"}
            </button>
          {/if}
        </div>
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
            Presets to Compare ({selectedPresetIds.length} / {MAX_VARIANTS} selected)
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
          <div class="pg-field">
            <span class="pg-label">Base Codec</span>
            <SegmentedControl
              size="sm"
              ariaLabel="Base Codec"
              options={[
                { value: "hevc", label: "HEVC" },
                { value: "av1", label: "AV1" },
              ]}
              value={baseCodec}
              onchange={onBaseCodecChange}
            />
          </div>
          <label class="pg-field pg-num-field">
            <span class="pg-label">Base CRF</span>
            <input type="number" class="pg-input tabular-nums" min="0" max="63" bind:value={baseCrf} />
          </label>
          <label class="pg-field" style="min-width:110px;">
            <span class="pg-label">Base Effort</span>
            <input type="text" class="pg-input" bind:value={baseEffort} />
          </label>
          <div class="pg-field">
            <span class="pg-label">Bit Depth</span>
            <SegmentedControl
              size="sm"
              ariaLabel="Base Bit Depth"
              options={[
                { value: "10", label: "10-bit" },
                { value: "8", label: "8-bit" },
              ]}
              value={baseTenBit ? "10" : "8"}
              onchange={(v) => { baseTenBit = v === "10"; }}
            />
          </div>
          <div class="pg-combo-badge tabular-nums">
            <strong>{estimatedCount}</strong> / {MAX_VARIANTS} outputs
          </div>
        </div>

        <div class="pg-axes-grid">
          <div class="pg-axis-box">
            <div class="pg-axis-head">
              <span class="pg-label">Axis A</span>
              <select
                class="pg-select pg-select-sm"
                value={axisAKind}
                onchange={(e) => onAxisAChange((e.currentTarget as HTMLSelectElement).value as PlaygroundAxisKind)}
              >
                {#each PLAYGROUND_AXES as ax (ax.kind)}
                  <option value={ax.kind}>{ax.label}</option>
                {/each}
              </select>
            </div>
            <input
              type="text"
              class="pg-input"
              bind:value={axisAInput}
              placeholder="Comma-separated values…"
              aria-label="Axis A values"
            />
            <div class="pg-quick-chips">
              {#each axisAMeta.quickValues as val (val)}
                {@const on = parsedAxisA.some((x) => x.toLowerCase() === val.toLowerCase())}
                <button
                  type="button"
                  class="pg-chip pg-chip-sm"
                  class:active={on}
                  onclick={() => toggleAxisChip("a", val)}
                >{val}</button>
              {/each}
            </div>
          </div>

          <div class="pg-axis-box">
            <div class="pg-axis-head">
              <span class="pg-label">Axis B (Optional × Combination)</span>
              <select
                class="pg-select pg-select-sm"
                value={axisBKind}
                onchange={(e) => onAxisBChange((e.currentTarget as HTMLSelectElement).value as PlaygroundAxisKind | "none")}
              >
                <option value="none">None (1D Sweep)</option>
                {#each PLAYGROUND_AXES as ax (ax.kind)}
                  <option value={ax.kind} disabled={ax.kind === axisAKind}>{ax.label}</option>
                {/each}
              </select>
            </div>
            {#if axisBMeta}
              <input
                type="text"
                class="pg-input"
                bind:value={axisBInput}
                placeholder="Comma-separated values…"
                aria-label="Axis B values"
              />
              <div class="pg-quick-chips">
                {#each axisBMeta.quickValues as val (val)}
                  {@const on = parsedAxisB.some((x) => x.toLowerCase() === val.toLowerCase())}
                  <button
                    type="button"
                    class="pg-chip pg-chip-sm"
                    class:active={on}
                    onclick={() => toggleAxisChip("b", val)}
                  >{val}</button>
                {/each}
              </div>
            {:else}
              <div class="muted" style="font-size:11.5px;padding-top:4px;">
                1D sweep on Axis A only. Pick a second axis to generate an A × B Cartesian grid.
              </div>
            {/if}
          </div>
        </div>
      </div>
    {/if}
  </section>

  <!-- Active Run Progress Banner -->
  {#if session?.running}
    <div class="pg-progress-banner">
      <div class="pg-progress-head">
        <span>{session.status_message}</span>
        <span class="tabular-nums muted">{session.completed_count}/{session.total_count} ({runProgressPct}%)</span>
      </div>
      <ProgressBar pct={Math.max(4, runProgressPct)} height={5} ariaLabel="Playground encode progress" />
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
              <span>{galleryViewMode === "outputs" ? "Pause All" : "Pause All Deltas"}</span>
            {:else}
              <svg width="13" height="13" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M8 5v14l11-7z"/></svg>
              <span>{galleryViewMode === "outputs" ? "Play All" : "Play All Deltas"}</span>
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
          {#if galleryViewMode !== "outputs"}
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
          {#if compareViewMode === "delta" && compareDeltaStats}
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
              { value: "side_by_side", label: "Side-by-Side" },
              { value: "wipe", label: "Wipe" },
              { value: "delta", label: "A vs B Delta" },
            ]}
            value={compareViewMode}
            onchange={(v) => { compareViewMode = v; }}
          />
          <button type="button" class="btn btn-sm btn-secondary" onclick={swapPins}>Swap A ↔ B</button>
          <button type="button" class="btn btn-sm btn-ghost" onclick={() => { pinA = null; pinB = null; }}>Close</button>
        </div>
      </div>

      <!-- Hidden/visible synced compare videos -->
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
        </div>
      {:else if compareViewMode === "wipe"}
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
      {:else}
        <div class="pg-compare-delta-wrap">
          {#if resolvedA.url}
            <video bind:this={compareVideoA} src={resolvedA.url} muted playsinline loop={loopEnabled} preload="auto" class="pg-hidden-video"></video>
          {/if}
          {#if resolvedB.url}
            <video bind:this={compareVideoB} src={resolvedB.url} muted playsinline loop={loopEnabled} preload="auto" class="pg-hidden-video"></video>
          {/if}
          <canvas bind:this={compareDeltaCanvas} class="pg-compare-delta-canvas"></canvas>
        </div>
      {/if}
    </section>
  {/if}

  <!-- Gallery Grid -->
  {#if session}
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
      {#each session.variants as variant (variant.id)}
        {@const mediaUrl = previewUrlForRelPath(variant.playback_rel_path)}
        {@const dStats = variantDeltaStats[variant.id]}
        <article
          class="pg-tile"
          class:is-pin-a={pinA === variant.id}
          class:is-pin-b={pinB === variant.id}
        >
          <header class="pg-tile-head">
            <div class="pg-tile-title-row">
              <strong class="truncate" title={variant.label}>{variant.label}</strong>
              <span
                class="badge"
                class:badge-ok={variant.status === "ready"}
                class:badge-active={variant.status === "encoding"}
                class:badge-err={variant.status === "failed"}
              >
                {variant.status === "ready" ? "Ready" : variant.status === "encoding" ? "Encoding…" : variant.status === "failed" ? "Failed" : variant.status === "canceled" ? "Stopped" : "Queued"}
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
              <div class="pg-tile-placeholder">Encoding sample…</div>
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
        Pick one or more video clips, choose multiple <strong>Presets</strong> or sweep <strong>Axis A × Axis B</strong> parameters, and run a fast sample shootout. Play all outputs or live deltas simultaneously, drag the shared timeline to scrub every tile together, or pin any two videos for Side-by-Side, Wipe, and A-vs-B diff inspection.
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
            bind:value={pickerQuery}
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

        <div class="pg-picker-grid">
          {#each filteredPickerClips as clip (clip.id)}
            {@const selected = pickerSelected.includes(clip.source_path)}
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
                  <img src={posterUrl} alt="" loading="lazy" />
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
    cursor: pointer;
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
    cursor: pointer;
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
    border-color: var(--accent-solid, #3b82f6);
    background: var(--accent-soft, rgba(59, 130, 246, 0.14));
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
    cursor: pointer;
  }

  .pg-preset-pill.active .pg-preset-pill-name,
  .pg-preset-pill-compact.active .pg-preset-pill-main {
    font-weight: 600;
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
    cursor: pointer;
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
    cursor: pointer;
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
    cursor: pointer;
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

  .pg-combo-badge {
    margin-left: auto;
    padding: 5px 10px;
    border-radius: 7px;
    background: var(--bg);
    border: 1px solid var(--border);
    font-size: 12px;
  }

  .pg-axes-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(260px, 1fr));
    gap: 10px;
  }

  .pg-axis-box {
    display: flex;
    flex-direction: column;
    gap: 7px;
    padding: 9px 10px;
    border-radius: 8px;
    background: var(--bg);
    border: 1px solid var(--border);
  }

  .pg-axis-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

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
    cursor: pointer;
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
    font-weight: 700;
    color: #fff;
  }

  .pg-pin-tag.is-a {
    background: #2563eb;
  }

  .pg-pin-tag.is-b {
    background: #d97706;
  }

  .pg-compare-sbs {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 10px;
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
    background: #000;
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
    background: #fff;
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
    color: #fff;
    border: 1.5px solid #fff;
    display: flex;
    align-items: center;
    justify-content: center;
    font-size: 12px;
    font-weight: 700;
  }

  .pg-wipe-badge {
    position: absolute;
    top: 8px;
    padding: 3px 8px;
    border-radius: 6px;
    background: rgba(0, 0, 0, 0.68);
    color: #fff;
    font-size: 11px;
    font-weight: 600;
    pointer-events: none;
  }

  .pg-wipe-badge.is-left { left: 8px; }
  .pg-wipe-badge.is-right { right: 8px; }

  .pg-compare-delta-wrap {
    display: flex;
    justify-content: center;
    background: #000;
    border-radius: 8px;
    overflow: hidden;
  }

  .pg-compare-delta-canvas {
    width: 100%;
    max-width: 720px;
    aspect-ratio: 16 / 9;
    object-fit: contain;
    display: block;
  }

  .pg-gallery-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(295px, 1fr));
    gap: 12px;
  }

  .pg-tile {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 10px;
    border-radius: 10px;
    background: var(--surface);
    border: 1px solid var(--border);
  }

  .pg-tile.is-pin-a {
    border-color: #2563eb;
  }

  .pg-tile.is-pin-b {
    border-color: #d97706;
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
    cursor: pointer;
  }

  .pg-pin-btn.active-a {
    background: #2563eb;
    border-color: #2563eb;
    color: #fff;
  }

  .pg-pin-btn.active-b {
    background: #d97706;
    border-color: #d97706;
    color: #fff;
  }

  .pg-tile-media {
    position: relative;
    width: 100%;
    aspect-ratio: 16 / 9;
    border-radius: 7px;
    overflow: hidden;
    background: #000;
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
    max-height: 82vh;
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

  .pg-picker-toolbar {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .pg-picker-grid {
    flex: 1;
    min-height: 180px;
    overflow-y: auto;
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(195px, 1fr));
    gap: 10px;
    padding: 2px;
  }

  .pg-picker-card {
    display: flex;
    flex-direction: column;
    text-align: left;
    padding: 0;
    border-radius: 9px;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--text);
    overflow: hidden;
    cursor: pointer;
    transition: border-color 0.12s ease, box-shadow 0.12s ease;
  }

  .pg-picker-card.selected {
    border-color: var(--accent-solid, #3b82f6);
    box-shadow: 0 0 0 1px var(--accent-solid, #3b82f6);
  }

  .pg-picker-thumb {
    position: relative;
    width: 100%;
    aspect-ratio: 16 / 9;
    background: #0b0f19;
    overflow: hidden;
  }

  .pg-picker-thumb img {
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
    color: #fff;
    font-size: 12px;
    font-weight: 700;
    display: flex;
    align-items: center;
    justify-content: center;
  }

  .pg-picker-check.checked {
    background: var(--accent-solid, #3b82f6);
    border-color: var(--accent-solid, #3b82f6);
  }

  .pg-picker-in-badge {
    position: absolute;
    top: 6px;
    right: 6px;
    padding: 2px 6px;
    border-radius: 4px;
    background: rgba(16, 185, 129, 0.88);
    color: #fff;
    font-size: 10px;
    font-weight: 600;
  }

  .pg-picker-card-body {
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
