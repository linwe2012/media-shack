<script lang="ts">
  import { onDestroy } from "svelte";
  import type { EncodeRecipe } from "../app-domain";
  import { showToast } from "../chrome/chrome.svelte";
  import ProgressBar from "../components/ProgressBar.svelte";
  import SegmentedControl from "../components/SegmentedControl.svelte";
  import { formatBytes } from "../format-media";
  import {
    BUILTIN_PLAYGROUND_PRESETS,
    PLAYGROUND_AXES,
    makeDefaultRecipe,
    playgroundWorkspaceState,
    previewUrlForRelPath,
    type PlaygroundAxisKind,
    type PlaygroundPresetItem,
    type PlaygroundRunMode,
    type PlaygroundRunRequest,
    type PlaygroundSession,
    type PlaygroundSourceInfo,
  } from "./playground-workspace.svelte";

  const MAX_VARIANTS = 16;

  const HEATMAP_STOPS: ReadonlyArray<[number, [number, number, number]]> = [
    [0.0, [10, 14, 34]],
    [0.2, [34, 78, 178]],
    [0.45, [18, 172, 168]],
    [0.7, [242, 198, 36]],
    [0.88, [238, 92, 34]],
    [1.0, [255, 255, 255]],
  ];

  function sampleHeatmapColor(t: number): [number, number, number] {
    const clamped = Math.max(0, Math.min(1, t));
    for (let i = 0; i < HEATMAP_STOPS.length - 1; i++) {
      const [t0, c0] = HEATMAP_STOPS[i];
      const [t1, c1] = HEATMAP_STOPS[i + 1];
      if (clamped <= t1) {
        const u = (clamped - t0) / Math.max(1e-6, t1 - t0);
        return [
          Math.round(c0[0] + (c1[0] - c0[0]) * u),
          Math.round(c0[1] + (c1[1] - c0[1]) * u),
          Math.round(c0[2] + (c1[2] - c0[2]) * u),
        ];
      }
    }
    return [255, 255, 255];
  }

  function computeWipePercentFromPointer(
    stageEl: HTMLElement | null,
    clientX: number,
  ): number | null {
    if (!stageEl) return null;
    const rect = stageEl.getBoundingClientRect();
    if (rect.width <= 0) return null;
    const pct = ((clientX - rect.left) / rect.width) * 100;
    return Math.max(0, Math.min(100, Math.round(pct)));
  }

  // Setup state
  let selectedSourcePath = $state<string>("");
  let sourceInfo = $state<PlaygroundSourceInfo | null>(null);
  let startSecs = $state<number>(0);
  let durationSecs = $state<number>(8);
  let runMode = $state<PlaygroundRunMode>("presets");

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
  const hooks = $derived(playgroundWorkspaceState.hooks);
  const tabClips = $derived(
    playgroundWorkspaceState.jobs.filter(
      (j) => j.source_path && !j.source_path.startsWith("mock://")
    )
  );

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
    if (!selectedSourcePath) {
      if (session?.source_path) {
        selectedSourcePath = session.source_path;
      } else if (tabClips.length > 0) {
        selectedSourcePath = tabClips[0].source_path;
        void probeSelectedSource(tabClips[0].source_path);
      }
    }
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

  async function probeSelectedSource(path: string): Promise<void> {
    if (!path || !hooks) return;
    try {
      const info = await hooks.invoke<PlaygroundSourceInfo>("playground_probe_source", {
        sourcePath: path,
      });
      sourceInfo = info;
      if (info.duration_secs && info.duration_secs > 0) {
        const d = Math.min(durationSecs, info.duration_secs);
        startSecs = info.duration_secs > d ? Math.round(info.duration_secs * 0.2 * 10) / 10 : 0;
      }
    } catch {
      sourceInfo = null;
    }
  }

  async function browseSourceFile(): Promise<void> {
    if (!hooks) return;
    const picked = await hooks.pickVideoFile();
    if (!picked) return;
    selectedSourcePath = picked;
    await probeSelectedSource(picked);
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

  async function startPlaygroundRun(): Promise<void> {
    if (!hooks || startingRun) return;
    if (!selectedSourcePath) {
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
      source_path: selectedSourcePath,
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
      playgroundWorkspaceState.session = started;
    } catch (err) {
      showToast(String(err), "warn");
    } finally {
      startingRun = false;
    }
  }

  async function stopPlaygroundRun(): Promise<void> {
    if (!hooks) return;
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
    pauseAllVideos();
    try {
      const freed = await hooks.invoke<number>("playground_clear_cache");
      playgroundWorkspaceState.session = null;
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

<div class="pg-root">
  <!-- Setup Card -->
  <section class="pg-setup-card" aria-label="Playground Configuration">
    <div class="pg-setup-top">
      <div class="pg-source-row">
        <label class="pg-field pg-source-field">
          <span class="pg-label">Source Video</span>
          <div class="pg-source-controls">
            {#if tabClips.length > 0}
              <select
                class="pg-select"
                value={selectedSourcePath}
                onchange={(e) => {
                  const val = (e.currentTarget as HTMLSelectElement).value;
                  selectedSourcePath = val;
                  void probeSelectedSource(val);
                }}
              >
                {#if selectedSourcePath && !tabClips.some((c) => c.source_path === selectedSourcePath)}
                  <option value={selectedSourcePath}>{selectedSourcePath.split(/[\\/]/).pop()}</option>
                {/if}
                {#each tabClips as clip (clip.id)}
                  <option value={clip.source_path}>{clip.source_path.split(/[\\/]/).pop()}</option>
                {/each}
              </select>
            {:else}
              <input
                type="text"
                class="pg-input"
                readonly
                value={selectedSourcePath ? selectedSourcePath.split(/[\\/]/).pop() : ""}
                placeholder="Choose a local video file…"
              />
            {/if}
            <button type="button" class="btn btn-sm btn-secondary" onclick={browseSourceFile}>
              Browse…
            </button>
          </div>
        </label>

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
              Stop Run
            </button>
          {:else}
            <button
              type="button"
              class="btn btn-sm btn-primary"
              disabled={startingRun || !selectedSourcePath || estimatedCount === 0}
              onclick={startPlaygroundRun}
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
        <div class="pg-preset-chips">
          {#each allAvailablePresets as preset (preset.id)}
            {@const active = selectedPresetIds.includes(preset.id)}
            <button
              type="button"
              class="pg-chip"
              class:active
              aria-pressed={active}
              onclick={() => togglePresetId(preset.id)}
            >
              <span>{preset.label}</span>
            </button>
          {/each}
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
  {:else if session?.error}
    <div class="pg-error-banner">{session.error}</div>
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
              <button
                type="button"
                class="btn btn-sm btn-secondary pg-apply-btn"
                onclick={() => void applyWinnerToQueue(variant.recipe, variant.label)}
                title="Apply this recipe to the active Transcode queue"
              >
                Apply to Queue
              </button>
            {/if}
          </footer>
        </article>
      {/each}
    </section>
  {:else}
    <div class="pg-empty-hint">
      <h3>Transcode Playground</h3>
      <p class="muted">
        Pick a video clip, choose multiple <strong>Presets</strong> or sweep <strong>Axis A × Axis B</strong> parameters, and run a fast sample shootout. Play all outputs or live deltas simultaneously, drag the shared timeline to scrub every tile together, or pin any two videos for Side-by-Side, Wipe, and A-vs-B diff inspection.
      </p>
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

  .pg-source-field {
    flex: 1 1 260px;
    min-width: 220px;
  }

  .pg-source-controls {
    display: flex;
    gap: 6px;
    align-items: center;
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
    padding-top: 6px;
    border-top: 1px solid var(--border);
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
</style>
