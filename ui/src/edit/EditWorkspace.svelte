<script lang="ts">
  import type { ContainerFormat, VideoTransform } from "../app-domain";
  import { beginDrag } from "./workspace-drag";
  import { showToast } from "../chrome/chrome.svelte";
  import { formatBytes, formatDuration } from "../format-media";
  import ProgressBar from "../components/ProgressBar.svelte";
  import SegmentedControl from "../components/SegmentedControl.svelte";
  import SwitchRow from "../components/SwitchRow.svelte";
  import ChapterTimelineBar from "./ChapterTimelineBar.svelte";
  import MergeTimelineBar from "./MergeTimelineBar.svelte";
  import {
    analyzeChapters,
    buildMergeTimeline,
    generateChaptersFromClips,
    generateEvenlySpacedChapters,
  } from "./timeline-helpers";
  import {
    editWorkspaceState,
    formatChapterLines,
    formatChapterTimestamp,
    isMpegTsPath,
    naturalCompareStrings,
    parseChapterLines,
    parseChapterTimestamp,
    type ChapterMarker,
    type EditClip,
    type EditWorkspaceHooks,
    type EditSubTool,
    type HlsInspection,
    type MergeMode,
    type MergePreflightReport,
    type RotateMode,
    type VideoChaptersInspection,
    type VideoOpResult,
  } from "./edit-workspace.svelte";

  interface ChapterDraftRow {
    uid: number;
    timeText: string;
    title: string;
  }

  const queue = $derived(editWorkspaceState.queue);
  const jobs = $derived(editWorkspaceState.jobs);
  const hooks = $derived(editWorkspaceState.hooks);
  const liveProgress = $derived(
    editWorkspaceState.progress && queue && editWorkspaceState.progress.queue_id === queue.id
      ? editWorkspaceState.progress
      : null,
  );

  // Merge state (preserved across tool switches)
  let lastQueueId = $state<string | null>(null);
  let orderedIds = $state<string[]>([]);
  let includedIds = $state<Set<string>>(new Set());
  let mergeMode = $state<MergeMode>("auto");
  let mergeContainer = $state<ContainerFormat>("mkv");
  let addChapters = $state(true);
  let mergeOutputPath = $state("");
  let preflight = $state<MergePreflightReport | null>(null);
  let analyzing = $state(false);
  let analyzeError = $state<string | null>(null);
  let lastAnalyzedSig = $state("");

  // Rotate / Flip state (preserved across tool switches)
  let rotateJobId = $state<string | null>(null);
  let rotateTransform = $state<VideoTransform>("rotate_90_cw");
  let rotateMode = $state<RotateMode>("lossless_metadata");
  let rotateContainer = $state<ContainerFormat>("mkv");
  let rotateOutputPath = $state("");

  // Chapters & Markers state (preserved across tool switches)
  let chaptersJobId = $state<string | null>(null);
  let chaptersInspection = $state<VideoChaptersInspection | null>(null);
  let chaptersLoading = $state(false);
  let chaptersInspectError = $state<string | null>(null);
  let lastInspectedChaptersPath = $state("");
  let chaptersDraft = $state<ChapterDraftRow[]>([]);
  let nextChapterUid = 1;
  let newChapterTime = $state("00:00");
  let newChapterTitle = $state("");
  let chapterFormError = $state<string | null>(null);
  let chaptersImportOpen = $state(false);
  let chaptersImportText = $state("");
  let chaptersUndoDraft = $state<ChapterDraftRow[] | null>(null);
  let autoSplitOpen = $state(false);
  let autoSplitCount = $state(4);
  let focusedChapterUid = $state<number | null>(null);
  const chapterTitleEls = new Map<number, HTMLInputElement>();
  let chaptersContainer = $state<ContainerFormat>("mkv");
  let chaptersOutputPath = $state("");

  // M3U8 / HLS ephemeral scratch state (preserved across sub-tool switches, never persisted)
  let hlsInputPath = $state("");
  let hlsSelectedPlaylist = $state<string | null>(null);
  let hlsInspection = $state<HlsInspection | null>(null);
  let hlsLoading = $state(false);
  let hlsInspectError = $state<string | null>(null);
  let hlsContainer = $state<ContainerFormat>("mp4");
  let hlsOutputPath = $state("");
  let lastHlsDropNonce = $state(0);
  let hlsInspectSeq = 0;

  // Shared execution state
  let runningKind = $state<EditSubTool | null>(null);
  let canceling = $state(false);
  let lastResult = $state<VideoOpResult | null>(null);
  let lastError = $state<string | null>(null);

  const jobById = $derived.by(() => {
    const map = new Map<string, EditClip>();
    for (const j of jobs) map.set(j.id, j);
    return map;
  });

  $effect(() => {
    const qid = queue?.id ?? null;
    const currentIds = jobs.map((j) => j.id);
    const currentSet = new Set(currentIds);

    if (qid !== lastQueueId) {
      lastQueueId = qid;
      worksetError = null;
      moveTarget = "";
      const naturallySorted = [...jobs]
        .sort((a, b) => naturalCompareStrings(a.source_path, b.source_path))
        .map((j) => j.id);
      orderedIds = naturallySorted;
      includedIds = new Set(naturallySorted);
      preflight = null;
      analyzeError = null;
      lastAnalyzedSig = "";
      mergeOutputPath = "";
      rotateOutputPath = "";
      chaptersInspection = null;
      chaptersInspectError = null;
      lastInspectedChaptersPath = "";
      chaptersDraft = [];
      chaptersUndoDraft = null;
      autoSplitOpen = false;
      focusedChapterUid = null;
      chaptersOutputPath = "";
      chapterFormError = null;
      lastResult = null;
      lastError = null;
      const defaultJobId = editWorkspaceState.selectedJobId && currentSet.has(editWorkspaceState.selectedJobId)
        ? editWorkspaceState.selectedJobId
        : (naturallySorted[0] ?? null);
      rotateJobId = defaultJobId;
      chaptersJobId = defaultJobId;
      return;
    }

    const kept = orderedIds.filter((id) => currentSet.has(id));
    const keptSet = new Set(kept);
    const added = jobs
      .filter((j) => !keptSet.has(j.id))
      .sort((a, b) => naturalCompareStrings(a.source_path, b.source_path))
      .map((j) => j.id);

    if (added.length > 0 || kept.length !== orderedIds.length) {
      orderedIds = [...kept, ...added];
      const nextInc = new Set(Array.from(includedIds).filter((id) => currentSet.has(id)));
      for (const id of added) nextInc.add(id);
      includedIds = nextInc;
    }

    if (!rotateJobId || !currentSet.has(rotateJobId)) {
      rotateJobId =
        editWorkspaceState.selectedJobId && currentSet.has(editWorkspaceState.selectedJobId)
          ? editWorkspaceState.selectedJobId
          : (orderedIds[0] ?? null);
    }

    if (!chaptersJobId || !currentSet.has(chaptersJobId)) {
      chaptersJobId =
        editWorkspaceState.selectedJobId && currentSet.has(editWorkspaceState.selectedJobId)
          ? editWorkspaceState.selectedJobId
          : (orderedIds[0] ?? null);
    }
  });

  $effect(() => {
    const extSel = editWorkspaceState.selectedJobId;
    if (extSel && jobById.has(extSel)) {
      rotateJobId = extSel;
      chaptersJobId = extSel;
    }
  });

  const orderedClips = $derived(
    orderedIds.map((id) => jobById.get(id)).filter((j): j is EditClip => Boolean(j)),
  );

  const selectedMergeClips = $derived(
    orderedClips.filter((j) => includedIds.has(j.id)),
  );

  const selectedMergePaths = $derived(selectedMergeClips.map((j) => j.source_path));
  const mergePathsSig = $derived(selectedMergePaths.join("\n"));
  const allSelectedAreTs = $derived(
    selectedMergeClips.length > 0 && selectedMergeClips.every((c) => isMpegTsPath(c.source_path)),
  );

  const rotateJob = $derived(rotateJobId ? (jobById.get(rotateJobId) ?? null) : null);
  const rotateIsTs = $derived(rotateJob ? isMpegTsPath(rotateJob.source_path) : false);
  const rotateIsFlip = $derived(
    rotateTransform === "flip_horizontal" || rotateTransform === "flip_vertical",
  );
  const rotateSourceRotation = $derived.by(() => {
    const vStream = rotateJob?.probe?.streams.find(
      (s) => s.codec_type === "video" && s.disposition.attached_pic === 0,
    );
    return vStream?.rotation ?? null;
  });

  const chaptersJob = $derived(chaptersJobId ? (jobById.get(chaptersJobId) ?? null) : null);
  const chaptersIsTs = $derived(chaptersJob ? isMpegTsPath(chaptersJob.source_path) : false);
  const mergeTimeline = $derived(buildMergeTimeline(selectedMergeClips, preflight?.clips));
  const chapterDurationSecs = $derived(
    chaptersInspection?.duration_secs ?? chaptersJob?.probe?.format.duration_secs ?? null,
  );
  const chapterValidation = $derived(analyzeChapters(chaptersDraft, chapterDurationSecs));
  const mergeClipsForChapters = $derived.by(() => {
    if (selectedMergeClips.length < 2) return [];
    const items: Array<{ path: string; durationSecs: number }> = [];
    for (const seg of mergeTimeline.segments) {
      if (seg.durationSecs == null || seg.durationSecs <= 0) return [];
      items.push({ path: seg.path, durationSecs: seg.durationSecs });
    }
    return items;
  });

  $effect(() => {
    if (editWorkspaceState.activeTool !== "merge") return;
    const paths = selectedMergePaths;
    const sig = mergePathsSig;
    if (paths.length < 2) {
      preflight = null;
      analyzeError = null;
      lastAnalyzedSig = "";
      return;
    }
    if (sig === lastAnalyzedSig || !hooks) return;
    const timer = setTimeout(() => {
      void runPreflightCheck(paths, sig);
    }, 220);
    return () => clearTimeout(timer);
  });

  $effect(() => {
    if (editWorkspaceState.activeTool !== "chapters") return;
    const job = chaptersJob;
    if (!job || !hooks) return;
    if (job.source_path === lastInspectedChaptersPath) return;
    void inspectChaptersForPath(job.source_path);
  });

  $effect(() => {
    const nonce = editWorkspaceState.hlsDropNonce;
    const dropped = editWorkspaceState.hlsDroppedPath;
    if (nonce !== lastHlsDropNonce && dropped) {
      lastHlsDropNonce = nonce;
      void inspectHlsSource(dropped, null);
    }
  });

  async function runPreflightCheck(paths: string[], sig: string): Promise<void> {
    if (!hooks || paths.length < 2) return;
    analyzing = true;
    analyzeError = null;
    try {
      const report = await hooks.invoke<MergePreflightReport>("edit_analyze_merge", {
        inputPaths: paths,
      });
      if (mergePathsSig !== sig) return;
      preflight = report;
      lastAnalyzedSig = sig;
      if (!mergeOutputPath.trim() && report.suggested_output_path) {
        mergeContainer = report.recommended_container;
      }
    } catch (err) {
      if (mergePathsSig === sig) {
        analyzeError = String(err);
      }
    } finally {
      if (mergePathsSig === sig) {
        analyzing = false;
      }
    }
  }

  async function inspectChaptersForPath(path: string): Promise<void> {
    if (!hooks) return;
    chaptersLoading = true;
    chaptersInspectError = null;
    chapterFormError = null;
    try {
      const insp = await hooks.invoke<VideoChaptersInspection>("edit_inspect_chapters", {
        inputPath: path,
      });
      if (chaptersJob?.source_path !== path) return;
      chaptersInspection = insp;
      lastInspectedChaptersPath = path;
      chaptersContainer = insp.recommended_container;
      chaptersDraft = insp.chapters.map((c) => ({
        uid: nextChapterUid++,
        timeText: formatChapterTimestamp(c.start_secs),
        title: c.title,
      }));
      chaptersUndoDraft = null;
      focusedChapterUid = null;
      chaptersImportText = formatChapterLines(insp.chapters);
    } catch (err) {
      if (chaptersJob?.source_path === path) {
        chaptersInspectError = String(err);
      }
    } finally {
      if (chaptersJob?.source_path === path) {
        chaptersLoading = false;
      }
    }
  }

  function fileNameOf(path: string): string {
    return path.split(/[\\/]/).pop() || path;
  }

  function toggleClip(id: string): void {
    const next = new Set(includedIds);
    if (next.has(id)) next.delete(id);
    else next.add(id);
    includedIds = next;
  }

  function selectAllClips(): void {
    includedIds = new Set(orderedIds);
  }

  function clearClipSelection(): void {
    includedIds = new Set();
  }

  function sortNaturally(): void {
    orderedIds = [...orderedClips]
      .sort((a, b) => naturalCompareStrings(a.source_path, b.source_path))
      .map((j) => j.id);
  }

  function moveClip(index: number, delta: -1 | 1): void {
    const target = index + delta;
    if (target < 0 || target >= orderedIds.length) return;
    const next = [...orderedIds];
    const [moved] = next.splice(index, 1);
    next.splice(target, 0, moved);
    orderedIds = next;
  }

  function addChapterRow(): void {
    chapterFormError = null;
    const secs = parseChapterTimestamp(newChapterTime);
    if (secs === null) {
      chapterFormError = `Invalid timestamp "${newChapterTime}". Use MM:SS or HH:MM:SS.`;
      return;
    }
    const title = newChapterTitle.trim() || `Chapter ${chaptersDraft.length + 1}`;
    const next = [
      ...chaptersDraft,
      { uid: nextChapterUid++, timeText: formatChapterTimestamp(secs), title },
    ];
    next.sort((a, b) => (parseChapterTimestamp(a.timeText) ?? 0) - (parseChapterTimestamp(b.timeText) ?? 0));
    chaptersDraft = next;
    newChapterTitle = "";
    newChapterTime = formatChapterTimestamp(secs + 60);
  }

  function removeChapterRow(uid: number): void {
    chaptersDraft = chaptersDraft.filter((r) => r.uid !== uid);
    chapterFormError = null;
  }

  function sortChaptersByTime(): void {
    chapterFormError = null;
    const sorted = [...chaptersDraft].sort((a, b) => {
      const ta = parseChapterTimestamp(a.timeText) ?? Number.MAX_SAFE_INTEGER;
      const tb = parseChapterTimestamp(b.timeText) ?? Number.MAX_SAFE_INTEGER;
      return ta - tb;
    });
    chaptersDraft = sorted;
  }

  function clearAllChapters(): void {
    if (chaptersDraft.length > 0) snapshotChaptersForUndo();
    chaptersDraft = [];
    focusedChapterUid = null;
    chapterFormError = null;
  }

  function snapshotChaptersForUndo(): void {
    chaptersUndoDraft = chaptersDraft.map((r) => ({ ...r }));
  }

  function undoChaptersChange(): void {
    if (!chaptersUndoDraft) return;
    chaptersDraft = chaptersUndoDraft;
    chaptersUndoDraft = null;
    focusedChapterUid = null;
    chapterFormError = null;
  }

  function registerChapterTitleInput(node: HTMLInputElement, uid: number) {
    chapterTitleEls.set(uid, node);
    return {
      update(nextUid: number) {
        if (nextUid !== uid) {
          chapterTitleEls.delete(uid);
          uid = nextUid;
          chapterTitleEls.set(uid, node);
        }
      },
      destroy() {
        chapterTitleEls.delete(uid);
      },
    };
  }

  function focusChapterRow(uid: number): void {
    focusedChapterUid = uid;
    const input = chapterTitleEls.get(uid);
    if (input) {
      input.scrollIntoView({ block: "nearest" });
      input.focus({ preventScroll: true });
    }
  }

  function scrubChapterTime(uid: number, timeText: string): void {
    chaptersDraft = chaptersDraft.map((row) =>
      row.uid === uid ? { ...row, timeText } : row,
    );
    chapterFormError = null;
  }

  const safeAutoSplitCount = $derived(
    Math.max(2, Math.min(24, Math.round(Number(autoSplitCount) || 4))),
  );

  function applyEvenlySpacedChapters(): void {
    if (chapterDurationSecs == null || chapterDurationSecs <= 0) return;
    const generated = generateEvenlySpacedChapters(chapterDurationSecs, safeAutoSplitCount);
    if (generated.length === 0) return;
    snapshotChaptersForUndo();
    chaptersDraft = generated.map((g) => ({
      uid: nextChapterUid++,
      timeText: g.timeText,
      title: g.title,
    }));
    autoSplitOpen = false;
    chapterFormError = null;
  }

  function applyChaptersFromMergeClips(): void {
    if (mergeClipsForChapters.length < 2) return;
    const generated = generateChaptersFromClips(mergeClipsForChapters);
    if (generated.length === 0) return;
    snapshotChaptersForUndo();
    chaptersDraft = generated.map((g) => ({
      uid: nextChapterUid++,
      timeText: g.timeText,
      title: g.title,
    }));
    autoSplitOpen = false;
    chapterFormError = null;
  }

  function removeOutOfRangeChapters(): void {
    if (chapterValidation.outOfRangeUids.length === 0) return;
    const drop = new Set(chapterValidation.outOfRangeUids);
    snapshotChaptersForUndo();
    chaptersDraft = chaptersDraft.filter((row) => !drop.has(row.uid));
    chapterFormError = null;
  }

  function addOpeningChapter(): void {
    snapshotChaptersForUndo();
    chaptersDraft = [
      { uid: nextChapterUid++, timeText: "00:00", title: "Intro" },
      ...chaptersDraft,
    ];
    chapterFormError = null;
  }

  function collectValidChapters(): { markers: ChapterMarker[]; error: string | null } {
    const markers: ChapterMarker[] = [];
    for (let i = 0; i < chaptersDraft.length; i++) {
      const row = chaptersDraft[i];
      const secs = parseChapterTimestamp(row.timeText);
      if (secs === null) {
        return {
          markers: [],
          error: `Chapter #${i + 1} has an invalid timestamp "${row.timeText}". Use MM:SS or HH:MM:SS.`,
        };
      }
      markers.push({
        start_secs: secs,
        end_secs: null,
        title: row.title.trim() || `Chapter ${i + 1}`,
      });
    }
    markers.sort((a, b) => a.start_secs - b.start_secs);
    for (let i = 1; i < markers.length; i++) {
      if (Math.round(markers[i].start_secs * 1000) <= Math.round(markers[i - 1].start_secs * 1000)) {
        return {
          markers: [],
          error: `Duplicate chapter timestamp at ${formatChapterTimestamp(markers[i].start_secs)}.`,
        };
      }
    }
    return { markers, error: null };
  }

  function applyImportedChapters(): void {
    chapterFormError = null;
    const parsed = parseChapterLines(chaptersImportText);
    if (parsed.error) {
      chapterFormError = parsed.error;
      return;
    }
    if (chaptersDraft.length > 0) snapshotChaptersForUndo();
    chaptersDraft = parsed.chapters.map((c) => ({
      uid: nextChapterUid++,
      timeText: formatChapterTimestamp(c.start_secs),
      title: c.title,
    }));
    chaptersImportOpen = false;
    showToast(`Imported ${parsed.chapters.length} chapter marker${parsed.chapters.length === 1 ? "" : "s"}.`, "info");
  }

  function syncDraftToImportText(): void {
    const { markers, error } = collectValidChapters();
    if (error) {
      chapterFormError = error;
      return;
    }
    chaptersImportText = formatChapterLines(markers);
  }

  async function browseMergeOutput(): Promise<void> {
    if (!hooks) return;
    const def = mergeOutputPath.trim() || preflight?.suggested_output_path || `merged.${mergeContainer}`;
    const picked = await hooks.saveDialog(def);
    if (picked) mergeOutputPath = picked;
  }

  async function browseRotateOutput(): Promise<void> {
    if (!hooks || !rotateJob) return;
    const base = rotateJob.source_path.replace(/\.[^.\\/]+$/, "");
    const def = rotateOutputPath.trim() || `${base}.rotated.${rotateContainer}`;
    const picked = await hooks.saveDialog(def);
    if (picked) rotateOutputPath = picked;
  }

  async function browseChaptersOutput(): Promise<void> {
    if (!hooks || !chaptersJob) return;
    const base = chaptersJob.source_path.replace(/\.[^.\\/]+$/, "");
    const def = chaptersOutputPath.trim() || chaptersInspection?.suggested_output_path || `${base}.chapters.${chaptersContainer}`;
    const picked = await hooks.saveDialog(def);
    if (picked) chaptersOutputPath = picked;
  }

  async function startMerge(): Promise<void> {
    if (!hooks || !queue || runningKind || selectedMergePaths.length < 2 || queueActive || queueWaiting) return;
    runningKind = "merge";
    canceling = false;
    lastResult = null;
    lastError = null;
    editWorkspaceState.progress = {
      op_id: "",
      queue_id: queue.id,
      kind: "merge",
      stage: "Preparing merge…",
      percent: 0,
      out_time_secs: 0,
      total_duration_secs: preflight?.total_duration_secs ?? null,
      bytes_written: 0,
    };
    try {
      const res = await hooks.invoke<VideoOpResult>("edit_run_merge", {
        req: {
          queue_id: queue.id,
          input_paths: selectedMergePaths,
          output_path: mergeOutputPath.trim() ? mergeOutputPath.trim() : null,
          container: mergeContainer,
          mode: mergeMode,
          add_chapters: addChapters,
        },
      });
      lastResult = res;
      showToast(`Merged ${selectedMergePaths.length} clips into ${fileNameOf(res.output_path)}`, "success");
    } catch (err) {
      const msg = String(err);
      lastError = msg;
      showToast(msg, msg.toLowerCase().includes("cancel") ? "info" : "warn");
    } finally {
      runningKind = null;
      canceling = false;
      editWorkspaceState.progress = null;
    }
  }

  let submitting = $state(false);
  let moveTarget = $state("");
  let worksetError = $state<string | null>(null);
  const queueActive = $derived(editWorkspaceState.steps.some(s => s.status === "running"));
  const queueWaiting = $derived(editWorkspaceState.steps.some(s => s.status === "waiting"));
  const canRetry = $derived(!queueActive && !editWorkspaceState.steps.some(s => s.status === "interrupted")
    && editWorkspaceState.steps.some(s => s.status === "stopped" || s.status === "failed" || s.status === "waiting"));
  const targets = $derived(hooks?.targets() ?? []);
  const queueProgress = $derived(editWorkspaceState.steps.some(s => s.status === "running" && s.id === liveProgress?.op_id) ? liveProgress : null);

  async function editAction(action: (h: EditWorkspaceHooks, tab: string) => Promise<unknown>) {
    if (!queue || !hooks || submitting) return;
    const {id} = queue;
    const h = hooks;
    submitting = true;
    worksetError = null;
    try {
      await action(h,id);
      if (queue?.id === id) await h.refresh();
    } catch (error) {
      if (queue?.id === id) worksetError = String(error);
    } finally { submitting = false; }
  }

  function addClips() {
    void editAction(async (h,id) => {
      const paths = await h.pickFiles();
      if (paths.length && queue?.id === id) await h.invoke("edit_add_local_clips", {queueId:id, paths});
    });
  }

  function moveSelected() {
    const path = editWorkspaceState.selectedJobId, targetQueueId = moveTarget;
    if (path && targetQueueId) void editAction((h,id) => h.invoke("edit_move_clip", { queueId:id,targetQueueId,path }));
  }

  function startRotate() {
    if (!rotateJob || runningKind || rotateTransform === "none") return;
    const req = {
      input_path: rotateJob.source_path, output_path: rotateOutputPath.trim() || null,
      transform: rotateTransform, mode: rotateIsFlip ? "bake_pixels" : rotateMode, container: rotateContainer,
    };
    void editAction((h,id) => h.invoke("edit_queue_add", { req:{ ...req, queue_id:id } }));
  }

  const transformLabels: Record<string,string> = {
    rotate_90_cw:"90° clockwise", rotate_90_ccw:"90° counterclockwise", rotate_180:"180° rotation",
    flip_horizontal:"Horizontal flip", flip_vertical:"Vertical flip",
  };

  async function startWriteChapters(): Promise<void> {
    if (!hooks || !queue || !chaptersJob || runningKind || queueActive || queueWaiting) return;
    chapterFormError = null;
    const { markers, error } = collectValidChapters();
    if (error) {
      chapterFormError = error;
      return;
    }
    runningKind = "chapters";
    canceling = false;
    lastResult = null;
    lastError = null;
    editWorkspaceState.progress = {
      op_id: "",
      queue_id: queue.id,
      kind: "chapters",
      stage: markers.length === 0 ? "Clearing chapter markers…" : "Writing chapter markers…",
      percent: 0,
      out_time_secs: 0,
      total_duration_secs: chaptersInspection?.duration_secs ?? chaptersJob.probe?.format.duration_secs ?? null,
      bytes_written: 0,
    };
    try {
      const res = await hooks.invoke<VideoOpResult>("edit_write_chapters", {
        req: {
          queue_id: queue.id,
          input_path: chaptersJob.source_path,
          output_path: chaptersOutputPath.trim() ? chaptersOutputPath.trim() : null,
          container: chaptersContainer,
          chapters: markers,
        },
      });
      lastResult = res;
      showToast(
        markers.length === 0
          ? `Cleared chapters in ${fileNameOf(res.output_path)}`
          : `Saved ${markers.length} chapter${markers.length === 1 ? "" : "s"} to ${fileNameOf(res.output_path)}`,
        "success",
      );
    } catch (err) {
      const msg = String(err);
      lastError = msg;
      showToast(msg, msg.toLowerCase().includes("cancel") ? "info" : "warn");
    } finally {
      runningKind = null;
      canceling = false;
      editWorkspaceState.progress = null;
    }
  }

  async function cancelActiveOp(): Promise<void> {
    if (!hooks || !runningKind || canceling) return;
    canceling = true;
    try {
      const opId = liveProgress?.op_id || null;
      await hooks.invoke<boolean>("edit_cancel_op", { opId });
    } catch (err) {
      showToast(String(err), "warn");
    }
  }

  async function inspectHlsSource(inputPath: string, selectedPlaylist: string | null): Promise<void> {
    if (!hooks) return;
    const seq = ++hlsInspectSeq;
    hlsInputPath = inputPath;
    hlsSelectedPlaylist = selectedPlaylist;
    hlsLoading = true;
    hlsInspectError = null;
    hlsOutputPath = "";
    try {
      const insp = await hooks.invoke<HlsInspection>("edit_inspect_hls", {
        inputPath,
        selectedPlaylist,
      });
      if (seq !== hlsInspectSeq) return;
      hlsInspection = insp;
      hlsSelectedPlaylist = insp.selected_playlist || null;
    } catch (err) {
      if (seq === hlsInspectSeq) {
        hlsInspection = null;
        hlsInspectError = String(err);
      }
    } finally {
      if (seq === hlsInspectSeq) {
        hlsLoading = false;
      }
    }
  }

  async function pickHlsFolder(): Promise<void> {
    if (!hooks) return;
    const picked = await hooks.pickFolder();
    if (picked) void inspectHlsSource(picked, null);
  }

  async function pickHlsFile(): Promise<void> {
    if (!hooks) return;
    const picked = await hooks.pickM3u8File();
    if (picked) void inspectHlsSource(picked, null);
  }

  function clearHlsScratch(): void {
    hlsInspectSeq++;
    hlsInputPath = "";
    hlsSelectedPlaylist = null;
    hlsInspection = null;
    hlsLoading = false;
    hlsInspectError = null;
    hlsOutputPath = "";
  }

  async function browseHlsOutput(): Promise<void> {
    if (!hooks) return;
    const def = hlsOutputPath.trim() || hlsInspection?.suggested_output_path || `hls_merged.${hlsContainer}`;
    const picked = await hooks.saveDialog(def);
    if (picked) hlsOutputPath = picked;
  }

  async function startHlsMerge(): Promise<void> {
    if (!hooks || !queue || !hlsInspection || runningKind || hlsLoading || hlsInspection.blocking_errors.length > 0 || queueActive || queueWaiting) return;
    runningKind = "hls";
    canceling = false;
    lastResult = null;
    lastError = null;
    editWorkspaceState.progress = {
      op_id: "",
      queue_id: queue.id,
      kind: "hls",
      stage: "Preparing M3U8 merge…",
      percent: 0,
      out_time_secs: 0,
      total_duration_secs: hlsInspection.present_duration_secs > 0 ? hlsInspection.present_duration_secs : null,
      bytes_written: 0,
    };
    try {
      const res = await hooks.invoke<VideoOpResult>("edit_run_hls_merge", {
        req: {
          queue_id: queue.id,
          input_path: hlsInspection.input_path,
          playlist_path: hlsInspection.selected_playlist || null,
          output_path: hlsOutputPath.trim() ? hlsOutputPath.trim() : null,
          container: hlsContainer,
        },
      });
      lastResult = res;
      showToast(`Merged HLS stream into ${fileNameOf(res.output_path)}`, "success");
    } catch (err) {
      const msg = String(err);
      lastError = msg;
      showToast(msg, msg.toLowerCase().includes("cancel") ? "info" : "warn");
    } finally {
      runningKind = null;
      canceling = false;
      editWorkspaceState.progress = null;
    }
  }

  function revealFile(path: string): void {
    void hooks?.invoke("reveal_output", { path }).catch((err) => showToast(String(err), "warn"));
  }

  function openInPlayer(path: string): void {
    void hooks?.invoke("open_output_player", { path }).catch((err) => showToast(String(err), "warn"));
  }
</script>

<div class="edit-ws">
  <div class="edit-ws-header">
    <div>
      <h2 class="edit-ws-title">Edit Videos</h2>
      <p class="muted edit-ws-sub">
        Merge clips, queue rotations and flips, edit chapter markers, or merge local M3U8/HLS folders. Originals stay unchanged.
      </p>
    </div>
    <SegmentedControl
      ariaLabel="Edit Tool"
      options={[
        { value: "merge", label: "Merge Clips" },
        { value: "rotate", label: "Rotate / Flip" },
        { value: "chapters", label: "Chapters" },
        { value: "hls", label: "M3U8 Util" },
      ]}
      value={editWorkspaceState.activeTool}
      onchange={(v) => {
        editWorkspaceState.activeTool = v as EditSubTool;
      }}
    />
  </div>

  {#if editWorkspaceState.activeTool !== "hls"}
    <div class="edit-row-between edit-workset-actions">
      <button type="button" class="btn btn-sm btn-secondary" disabled={submitting} onclick={addClips}>Add Clips…</button>
      {#if targets.length && editWorkspaceState.selectedJobId}
        <div class="inline-row" style="gap:6px;">
          <select class="full-input" data-native-select aria-label="Move clip to Edit tab" bind:value={moveTarget}>
            <option value="">Move selected clip to…</option>
            {#each targets as target (target.id)}<option value={target.id}>{target.name}</option>{/each}
          </select>
          <button type="button" class="btn btn-sm btn-secondary" disabled={!moveTarget || submitting} onclick={moveSelected}>Move</button>
        </div>
      {/if}
    </div>

    {#if editWorkspaceState.loading}
      <p role="status">Loading Edit clips…</p>
    {:else if editWorkspaceState.error}
      <p role="alert">{editWorkspaceState.error}
        <button type="button" class="btn btn-sm" onclick={() => void hooks?.refresh()}>Retry</button>
      </p>
    {:else if !jobs.length}
      <p class="muted">Add clips here, or drag a video from Transcode onto an Edit tab.</p>
    {/if}
  {/if}
  {#if worksetError}<p role="alert" class="edit-error-card">{worksetError}</p>{/if}
  {#if editWorkspaceState.steps.length}
    <section class="edit-card" aria-label="Edit queue">
      <div class="edit-row-between">
        <strong>Edit queue</strong>
        <div class="inline-row" style="gap:6px;">
          {#if queueActive || queueWaiting}
            <button type="button" class="btn btn-sm" disabled={submitting} onclick={() => void editAction((h,id) => h.invoke("edit_queue_stop",{queueId:id}))}>Stop</button>
          {/if}
          {#if canRetry}
            <button type="button" class="btn btn-sm" disabled={submitting} onclick={() => void editAction((h,id) => h.invoke("edit_queue_retry",{queueId:id}))}>Retry</button>
          {/if}
          {#if !queueActive}
            <button type="button" class="btn btn-sm" disabled={submitting} onclick={() => void editAction((h,id) => h.invoke("edit_queue_clear",{queueId:id}))}>Clear queue</button>
          {/if}
        </div>
      </div>
      {#if queueProgress}<ProgressBar pct={queueProgress.percent} indeterminate={queueProgress.percent <= 0} ariaLabel="Edit queue progress" />{/if}
      <ol class="edit-step-list">
        {#each editWorkspaceState.steps as step (step.id)}
          <li>
            <strong>{transformLabels[step.request.transform] ?? "Transform"}</strong>
            <span class="muted"> · {fileNameOf(step.request.input_path)} · {step.status}</span>
            {#if step.error}<div role="status">{step.error}</div>{/if}
            {#if step.result}
              {@const output = step.result.output_path}
              <span class="muted"> · {fileNameOf(output)}</span>
              <button type="button" class="btn btn-sm btn-ghost" onclick={() => openInPlayer(output)}>Open output</button>
            {/if}
          </li>
        {/each}
      </ol>
    </section>
  {/if}

  {#if liveProgress && runningKind}
    <div class="edit-card edit-progress-card" role="status" aria-live="polite">
      <div class="edit-row-between">
        <div>
          <strong style="font-size:12.5px;">{liveProgress.stage}</strong>
          <span class="muted tabular-nums" style="font-size:11.5px;margin-left:8px;">
            {Math.round(liveProgress.percent)}%
            {#if liveProgress.out_time_secs > 0}
              · {formatDuration(liveProgress.out_time_secs)}{#if liveProgress.total_duration_secs} / {formatDuration(liveProgress.total_duration_secs)}{/if}
            {/if}
            {#if liveProgress.bytes_written > 0}
              · {formatBytes(liveProgress.bytes_written)}
            {/if}
          </span>
        </div>
        <button
          type="button"
          class="btn btn-sm btn-secondary"
          disabled={canceling}
          onclick={() => { void cancelActiveOp(); }}
        >
          {canceling ? "Canceling…" : "Cancel"}
        </button>
      </div>
      <ProgressBar
        pct={liveProgress.percent}
        indeterminate={liveProgress.percent <= 0}
        ariaLabel="Video edit progress"
      />
    </div>
  {/if}

  {#if lastResult}
    <div class="edit-card edit-result-card" role="status">
      <div class="edit-row-between" style="gap:10px;flex-wrap:wrap;">
        <div class="min-w-0">
          <div class="inline-row" style="gap:6px;">
            <span class="badge badge-ok">Completed</span>
            <strong class="truncate" style="font-size:12.5px;">{fileNameOf(lastResult.output_path)}</strong>
          </div>
          <div class="mono muted truncate" style="font-size:11px;margin-top:3px;" title={lastResult.output_path}>
            {lastResult.output_path}
          </div>
          <div class="muted tabular-nums" style="font-size:11px;margin-top:2px;">
            {formatBytes(lastResult.output_bytes)}
            {#if lastResult.duration_secs} · {formatDuration(lastResult.duration_secs)}{/if}
            · finished in {lastResult.elapsed_secs.toFixed(1)}s
          </div>
        </div>
        <div class="inline-row" style="gap:6px;flex-shrink:0;">
          <button type="button" class="btn btn-sm btn-secondary" onclick={() => revealFile(lastResult!.output_path)}>
            Reveal File
          </button>
          <button type="button" class="btn btn-sm btn-secondary" onclick={() => openInPlayer(lastResult!.output_path)}>
            Open in Player
          </button>
        </div>
      </div>
      {#if lastResult.warnings.length > 0}
        <ul class="edit-warning-list">
          {#each lastResult.warnings as w}
            <li>{w}</li>
          {/each}
        </ul>
      {/if}
    </div>
  {/if}

  {#if lastError}
    <div class="edit-card edit-error-card" role="alert">
      <strong style="font-size:12px;">Operation failed</strong>
      <div style="font-size:11.5px;margin-top:2px;">{lastError}</div>
    </div>
  {/if}

  {#if editWorkspaceState.activeTool === "hls"}
    <div class="edit-grid">
      <div class="edit-card edit-clips-card">
        <div class="edit-row-between" style="gap:8px;flex-wrap:wrap;">
          <span class="setup-kicker" style="margin:0;">M3U8 / HLS Scratch Source</span>
          <div class="inline-row" style="gap:6px;">
            <button type="button" class="btn btn-sm btn-secondary" disabled={hlsLoading || Boolean(runningKind)} onclick={() => { void pickHlsFolder(); }}>
              Pick Folder…
            </button>
            <button type="button" class="btn btn-sm btn-secondary" disabled={hlsLoading || Boolean(runningKind)} onclick={() => { void pickHlsFile(); }}>
              Pick .m3u8…
            </button>
            {#if hlsInputPath}
              <button type="button" class="btn btn-sm btn-ghost" disabled={Boolean(runningKind)} onclick={clearHlsScratch}>
                Clear
              </button>
            {/if}
          </div>
        </div>

        {#if !hlsInputPath}
          <div class="edit-empty-chapters muted">
            Drop a local <code>.m3u8</code> playlist or segment folder anywhere on this window, or use <strong>Pick Folder…</strong> / <strong>Pick .m3u8…</strong> above. Temporary scratch state only — nothing is added to your Edit clip list.
          </div>
        {:else}
          <div class="edit-target-pill">
            <div class="truncate" style="font-weight:600;font-size:12px;">{fileNameOf(hlsInputPath)}</div>
            <div class="mono muted truncate" style="font-size:11px;" title={hlsInputPath}>{hlsInputPath}</div>
          </div>
        {/if}

        {#if hlsLoading}
          <div class="muted" style="font-size:11.5px;" role="status">Inspecting offline HLS playlist and segments…</div>
        {:else if hlsInspectError}
          <div style="color:var(--err);font-size:11.5px;" role="alert">Inspection failed: {hlsInspectError}</div>
        {:else if hlsInspection}
          {#if hlsInspection.playlists.length > 1}
            <div class="field-block">
              <label class="field-label" for="edit-hls-playlist">Playlist ({hlsInspection.playlists.length} found)</label>
              <select
                id="edit-hls-playlist"
                class="full-input"
                data-native-select
                value={hlsSelectedPlaylist ?? hlsInspection.selected_playlist}
                onchange={(e) => {
                  const val = (e.currentTarget as HTMLSelectElement).value;
                  if (val && hlsInputPath) void inspectHlsSource(hlsInputPath, val);
                }}
              >
                {#each hlsInspection.playlists as cand (cand.path)}
                  <option value={cand.path}>
                    {cand.file_name} {cand.is_master ? "(master)" : `(${cand.segment_count} segments)`}
                  </option>
                {/each}
              </select>
            </div>
          {/if}

          <div class="edit-preflight-summary">
            <div class="inline-row" style="gap:8px;flex-wrap:wrap;font-size:11.5px;">
              <span
                class="badge"
                class:badge-ok={hlsInspection.blocking_errors.length === 0 && hlsInspection.missing_segments === 0}
                class:badge-warn={hlsInspection.blocking_errors.length === 0 && hlsInspection.missing_segments > 0}
                class:badge-err={hlsInspection.blocking_errors.length > 0}
              >
                {#if hlsInspection.blocking_errors.length > 0}
                  Blocked
                {:else if hlsInspection.missing_segments > 0}
                  {hlsInspection.present_segments} / {hlsInspection.total_segments} segments ({hlsInspection.missing_segments} missing)
                {:else}
                  {hlsInspection.present_segments} / {hlsInspection.total_segments} segments ready
                {/if}
              </span>
              <span class="muted tabular-nums">
                {#if hlsInspection.present_duration_secs > 0}
                  {formatDuration(hlsInspection.present_duration_secs)}
                  {#if hlsInspection.missing_duration_secs > 0}
                    (+{formatDuration(hlsInspection.missing_duration_secs)} missing)
                  {/if}
                {/if}
                {#if hlsInspection.video_codec} · {hlsInspection.video_codec.toUpperCase()}{/if}
                {#if hlsInspection.width && hlsInspection.height} {hlsInspection.width}×{hlsInspection.height}{/if}
                {#if hlsInspection.audio_codec} · {hlsInspection.audio_codec.toUpperCase()}{/if}
              </span>
            </div>
            {#if hlsInspection.encryption_method}
              <div class="muted" style="font-size:11px;">
                Encryption: <strong>{hlsInspection.encryption_method}</strong>
                {#if hlsInspection.key_path}
                  · Local key resolved ({fileNameOf(hlsInspection.key_path)})
                {:else if hlsInspection.key_resolved}
                  · Local key resolved
                {:else if hlsInspection.encryption_method !== "NONE"}
                  · Local key missing
                {/if}
              </div>
            {/if}
            {#if hlsInspection.blocking_errors.length > 0}
              <ul class="edit-warning-list is-err">
                {#each hlsInspection.blocking_errors as e}
                  <li>{e}</li>
                {/each}
              </ul>
            {/if}
            {#if hlsInspection.warnings.length > 0}
              <ul class="edit-warning-list">
                {#each hlsInspection.warnings as w}
                  <li>{w}</li>
                {/each}
              </ul>
            {/if}
          </div>
        {/if}
      </div>

      <div class="edit-card edit-options-card">
        <span class="setup-kicker" style="margin:0;">M3U8 Merge Settings</span>

        <div class="field-block">
          <span class="field-label">Output Container</span>
          <SegmentedControl
            variant="grid"
            columns={2}
            ariaLabel="M3U8 Output Container"
            options={[
              { value: "mp4", label: "MP4 (+faststart)" },
              { value: "mkv", label: "MKV" },
            ]}
            value={hlsContainer}
            onchange={(v) => { hlsContainer = v as ContainerFormat; }}
          />
          <span class="muted" style="font-size:11px;">
            Lossless stream copy (<code>-c copy</code>) strictly offline. Missing segments are skipped with discontinuity markers.
          </span>
        </div>

        <div class="field-block">
          <label class="field-label" for="edit-hls-out">Output File (optional)</label>
          <div class="inline-row" style="gap:6px;">
            <input
              id="edit-hls-out"
              type="text"
              class="full-input mono"
              placeholder={hlsInspection?.suggested_output_path || "Auto-named beside folder or playlist"}
              bind:value={hlsOutputPath}
            />
            <button type="button" class="btn btn-sm btn-secondary" disabled={!hlsInspection} onclick={() => { void browseHlsOutput(); }}>
              Browse…
            </button>
          </div>
        </div>

        <button
          type="button"
          class="btn btn-primary"
          style="width:100%;justify-content:center;margin-top:4px;"
          disabled={Boolean(runningKind) || !hlsInspection || hlsLoading || hlsInspection.blocking_errors.length > 0 || queueActive || queueWaiting}
          onclick={() => { void startHlsMerge(); }}
        >
          {#if runningKind === "hls"}
            Merging M3U8…
          {:else}
            Merge to {hlsContainer.toUpperCase()}
          {/if}
        </button>
      </div>
    </div>

  {:else if !jobs.length}
    <!-- Workset must be explicitly populated. -->
  {:else if editWorkspaceState.activeTool === "merge"}
    <div class="edit-grid">
      <div class="edit-card edit-clips-card">
        <div class="edit-row-between" style="gap:8px;flex-wrap:wrap;">
          <div class="inline-row" style="gap:8px;">
            <span class="setup-kicker" style="margin:0;">Clip Sequence ({selectedMergeClips.length} / {orderedClips.length})</span>
            {#if allSelectedAreTs}
              <span class="badge badge-ok">TS / M2TS Stream</span>
            {/if}
          </div>
          <div class="inline-row" style="gap:6px;">
            <button type="button" class="btn btn-sm btn-ghost" onclick={sortNaturally} title="Sort clips numerically (e.g. 00001.MTS → 00002.MTS)">
              Natural Sort
            </button>
            <button type="button" class="btn btn-sm btn-ghost" onclick={selectAllClips}>All</button>
            <button type="button" class="btn btn-sm btn-ghost" onclick={clearClipSelection}>Clear</button>
          </div>
        </div>

        {#if selectedMergeClips.length > 0}
          <MergeTimelineBar
            summary={mergeTimeline}
            selectedJobId={editWorkspaceState.selectedJobId}
            showChapterBoundaries={addChapters && mergeMode !== "seamless_ts"}
            onselect={(jobId) => hooks?.selectJob(jobId)}
          />
        {/if}

        <div class="edit-clip-list" role="list">
          {#each orderedClips as clip, idx (clip.id)}
            {@const checked = includedIds.has(clip.id)}
            {@const insp = preflight?.clips.find((c) => c.path === clip.source_path)}
            {@const vid = clip.probe?.streams.find((s) => s.codec_type === "video" && s.disposition.attached_pic === 0)}
            {@const isSel = editWorkspaceState.selectedJobId === clip.id}
            <div
              class="edit-clip-row"
              class:is-selected={isSel}
              class:is-unchecked={!checked}
              role="listitem"
            >
              <input
                type="checkbox"
                checked={checked}
                aria-label={`Include ${fileNameOf(clip.source_path)}`}
                onchange={() => toggleClip(clip.id)}
              />
              <span class="edit-clip-idx mono muted">{idx + 1}</span>
              <button
                type="button"
                class="edit-clip-main"
              draggable="true"
              ondragstart={e => { if (queue) beginDrag(e,{kind:"clip",queueId:queue.id,path:clip.source_path}); }}
                onclick={() => hooks?.selectJob(clip.id)}
              >
                <span class="truncate" style="font-weight:600;font-size:12.5px;">{fileNameOf(clip.source_path)}</span>
                <span class="muted tabular-nums" style="font-size:11px;">
                  {clip.input_bytes ? formatBytes(clip.input_bytes) : ""}
                  {#if clip.probe?.format.duration_secs} · {formatDuration(clip.probe.format.duration_secs)}{/if}
                  {#if vid?.codec_name} · {vid.codec_name.toUpperCase()}{/if}
                  {#if vid?.width && vid?.height} · {vid.width}×{vid.height}{/if}
                </span>
              </button>
              {#if insp}
                {#if insp.error}
                  <span class="badge badge-err" title={insp.error}>Error</span>
                {:else if !insp.compatible}
                  <span class="badge badge-warn" title={insp.warnings.join(" · ")}>Mismatch</span>
                {:else}
                  <span class="badge badge-ok">Ready</span>
                {/if}
              {/if}
              <div class="inline-row" style="gap:2px;flex-shrink:0;">
                <button
                  type="button"
                  class="btn btn-sm btn-ghost"
                  disabled={idx === 0}
                  title="Move up"
                  aria-label="Move clip up"
                  onclick={() => moveClip(idx, -1)}
                >↑</button>
                <button
                  type="button"
                  class="btn btn-sm btn-ghost"
                  disabled={idx === orderedClips.length - 1}
                  title="Move down"
                  aria-label="Move clip down"
                  onclick={() => moveClip(idx, 1)}
                >↓</button>
              </div>
            </div>
          {/each}
        </div>

        {#if analyzing}
          <div class="muted" style="font-size:11.5px;">Probing clip compatibility with ffprobe…</div>
        {:else if analyzeError}
          <div style="color:var(--err);font-size:11.5px;">Preflight check failed: {analyzeError}</div>
        {:else if preflight}
          <div class="edit-preflight-summary">
            <div class="inline-row" style="gap:8px;flex-wrap:wrap;font-size:11.5px;">
              <span class="badge" class:badge-ok={preflight.all_compatible} class:badge-warn={!preflight.all_compatible}>
                {preflight.all_compatible ? "Lossless copy ready" : "Compatibility warnings"}
              </span>
              <span class="muted tabular-nums">
                Total: {formatDuration(preflight.total_duration_secs)} · {formatBytes(preflight.total_bytes)}
              </span>
            </div>
            {#if preflight.blocking_errors.length > 0}
              <ul class="edit-warning-list is-err">
                {#each preflight.blocking_errors as e}
                  <li>{e}</li>
                {/each}
              </ul>
            {/if}
            {#if preflight.warnings.length > 0}
              <ul class="edit-warning-list">
                {#each preflight.warnings as w}
                  <li>{w}</li>
                {/each}
              </ul>
            {/if}
          </div>
        {/if}
      </div>

      <div class="edit-card edit-options-card">
        <span class="setup-kicker" style="margin:0;">Merge Settings</span>

        <div class="field-block">
          <span class="field-label">Concatenation Method</span>
          <SegmentedControl
            variant="grid"
            columns={3}
            ariaLabel="Concatenation Method"
            options={[
              { value: "auto", label: "Auto" },
              { value: "seamless_ts", label: "Seamless TS" },
              { value: "standard_concat", label: "Concat Demuxer" },
            ]}
            value={mergeMode}
            onchange={(v) => { mergeMode = v as MergeMode; }}
          />
          <span class="muted" style="font-size:11px;">
            {#if mergeMode === "seamless_ts" || (mergeMode === "auto" && allSelectedAreTs && !addChapters)}
              Joins MPEG-TS / M2TS packets directly without frame boundary glitches.
            {:else}
              Uses FFmpeg concat demuxer with stream copy and timestamp normalization.
            {/if}
          </span>
        </div>

        <div class="field-block">
          <span class="field-label">Output Container</span>
          <SegmentedControl
            variant="grid"
            columns={2}
            ariaLabel="Merge Output Container"
            options={[
              { value: "mkv", label: "MKV (Recommended)" },
              { value: "mp4", label: "MP4 (+faststart)" },
            ]}
            value={mergeContainer}
            onchange={(v) => { mergeContainer = v as ContainerFormat; }}
          />
        </div>

        <SwitchRow
          variant="card"
          title="Generate chapter markers"
          subtitle="Adds a chapter at each clip boundary (uses Concat Demuxer)"
          checked={addChapters}
          disabled={mergeMode === "seamless_ts"}
          onchange={(checked) => { addChapters = checked; }}
        />

        <div class="field-block">
          <label class="field-label" for="edit-merge-out">Output File (optional)</label>
          <div class="inline-row" style="gap:6px;">
            <input
              id="edit-merge-out"
              type="text"
              class="full-input mono"
              placeholder={preflight?.suggested_output_path || "Auto-named next to first clip"}
              bind:value={mergeOutputPath}
            />
            <button type="button" class="btn btn-sm btn-secondary" onclick={() => { void browseMergeOutput(); }}>
              Browse…
            </button>
          </div>
        </div>

        <button
          type="button"
          class="btn btn-primary"
          style="width:100%;justify-content:center;margin-top:4px;"
          disabled={Boolean(runningKind) || selectedMergePaths.length < 2 || Boolean(preflight && preflight.blocking_errors.length > 0)}
          onclick={() => { void startMerge(); }}
        >
          {runningKind === "merge"
            ? "Merging…"
            : `Merge ${selectedMergePaths.length} Clip${selectedMergePaths.length === 1 ? "" : "s"}`}
        </button>
      </div>
    </div>

  {:else if editWorkspaceState.activeTool === "rotate"}
    <div class="edit-grid">
      <div class="edit-card edit-clips-card">
        <span class="setup-kicker" style="margin:0;">Select Clip to Rotate / Flip ({orderedClips.length})</span>
        <div class="edit-clip-list" role="listbox" aria-label="Clips to rotate">
          {#each orderedClips as clip (clip.id)}
            {@const isSel = rotateJobId === clip.id}
            {@const vid = clip.probe?.streams.find((s) => s.codec_type === "video" && s.disposition.attached_pic === 0)}
            <button
              type="button"
              role="option"
              aria-selected={isSel}
              class="edit-clip-row edit-clip-pick"
              class:is-selected={isSel}
              draggable="true"
              ondragstart={e => { if (queue) beginDrag(e,{kind:"clip",queueId:queue.id,path:clip.source_path}); }}
              onclick={() => {
                rotateJobId = clip.id;
                rotateOutputPath = "";
                hooks?.selectJob(clip.id);
              }}
            >
              <span class="edit-clip-main">
                <span class="truncate" style="font-weight:600;font-size:12.5px;">{fileNameOf(clip.source_path)}</span>
                <span class="muted tabular-nums" style="font-size:11px;">
                  {clip.input_bytes ? formatBytes(clip.input_bytes) : ""}
                  {#if vid?.width && vid?.height} · {vid.width}×{vid.height}{/if}
                  {#if vid?.codec_name} · {vid.codec_name.toUpperCase()}{/if}
                  {#if vid?.rotation} · Current rot {vid.rotation}°{/if}
                </span>
              </span>
              {#if isMpegTsPath(clip.source_path)}
                <span class="badge">TS/M2TS</span>
              {/if}
            </button>
          {/each}
        </div>
      </div>

      <div class="edit-card edit-options-card">
        <span class="setup-kicker" style="margin:0;">Transform Settings</span>

        {#if rotateJob}
          <div class="edit-target-pill">
            <div class="truncate" style="font-weight:600;font-size:12px;">{fileNameOf(rotateJob.source_path)}</div>
            <div class="muted" style="font-size:11px;">
              Existing display rotation: <strong>{rotateSourceRotation ?? 0}°</strong>
            </div>
          </div>
        {/if}

        <div class="field-block">
          <span class="field-label">Rotation / Flip</span>
          <SegmentedControl
            variant="grid"
            columns={3}
            ariaLabel="Rotation or Flip Direction"
            options={[
              { value: "rotate_90_cw", label: "90° CW" },
              { value: "rotate_180", label: "180°" },
              { value: "rotate_90_ccw", label: "90° CCW" },
              { value: "flip_horizontal", label: "Flip H" },
              { value: "flip_vertical", label: "Flip V" },
            ]}
            value={rotateTransform}
            onchange={(v) => { rotateTransform = v as VideoTransform; }}
          />
        </div>

        <div class="field-block">
          <span class="field-label">Method</span>
          <SegmentedControl
            variant="grid"
            columns={2}
            ariaLabel="Rotation Method"
            options={[
              { value: "lossless_metadata", label: "Lossless Metadata", disabled: rotateIsFlip },
              { value: "bake_pixels", label: "Bake Pixels (HEVC)" },
            ]}
            value={rotateIsFlip ? "bake_pixels" : rotateMode}
            onchange={(v) => { rotateMode = v as RotateMode; }}
          />
          {#if rotateIsFlip}
            <div class="edit-info-notice">
              Horizontal and vertical flips cannot be stored as rotation metadata — Media Shack will bake the flipped pixels using HEVC.
            </div>
          {:else if rotateMode === "lossless_metadata" && rotateIsTs}
            <div class="edit-info-notice">
              MPEG-TS / M2TS cannot store display rotation metadata. Media Shack will losslessly remux streams into <strong>.{rotateContainer}</strong> with the rotation tag.
            </div>
          {/if}
        </div>

        <div class="field-block">
          <span class="field-label">Output Container</span>
          <SegmentedControl
            variant="grid"
            columns={2}
            ariaLabel="Rotate Output Container"
            options={[
              { value: "mkv", label: "MKV" },
              { value: "mp4", label: "MP4 (+faststart)" },
            ]}
            value={rotateContainer}
            onchange={(v) => { rotateContainer = v as ContainerFormat; }}
          />
        </div>

        <div class="field-block">
          <label class="field-label" for="edit-rotate-out">Output File (optional)</label>
          <div class="inline-row" style="gap:6px;">
            <input
              id="edit-rotate-out"
              type="text"
              class="full-input mono"
              placeholder="Auto-named next to source clip"
              bind:value={rotateOutputPath}
            />
            <button type="button" class="btn btn-sm btn-secondary" disabled={!rotateJob} onclick={() => { void browseRotateOutput(); }}>
              Browse…
            </button>
          </div>
        </div>

        <button
          type="button"
          class="btn btn-primary"
          style="width:100%;justify-content:center;margin-top:4px;"
          disabled={Boolean(runningKind) || !rotateJob || submitting}
          onclick={() => { void startRotate(); }}
        >
          {submitting ? "Adding…" : "Add to Edit Queue"}
        </button>
      </div>
    </div>

  {:else}
    <div class="edit-grid">
      <div class="edit-card edit-clips-card">
        <div class="edit-row-between">
          <span class="setup-kicker" style="margin:0;">Select Video ({orderedClips.length})</span>
          {#if chaptersJob}
            <button
              type="button"
              class="btn btn-sm btn-ghost"
              disabled={chaptersLoading}
              onclick={() => {
                if (chaptersJob) void inspectChaptersForPath(chaptersJob.source_path);
              }}
            >
              {chaptersLoading ? "Reading…" : "Reload Chapters"}
            </button>
          {/if}
        </div>
        <div class="edit-clip-list" role="listbox" aria-label="Clips for chapters">
          {#each orderedClips as clip (clip.id)}
            {@const isSel = chaptersJobId === clip.id}
            {@const vid = clip.probe?.streams.find((s) => s.codec_type === "video" && s.disposition.attached_pic === 0)}
            {@const chapCount = clip.probe?.chapters?.length ?? 0}
            <button
              type="button"
              role="option"
              aria-selected={isSel}
              class="edit-clip-row edit-clip-pick"
              class:is-selected={isSel}
              draggable="true"
              ondragstart={e => { if (queue) beginDrag(e,{kind:"clip",queueId:queue.id,path:clip.source_path}); }}
              onclick={() => {
                chaptersJobId = clip.id;
                chaptersOutputPath = "";
                chaptersUndoDraft = null;
                autoSplitOpen = false;
                focusedChapterUid = null;
                hooks?.selectJob(clip.id);
              }}
            >
              <span class="edit-clip-main">
                <span class="truncate" style="font-weight:600;font-size:12.5px;">{fileNameOf(clip.source_path)}</span>
                <span class="muted tabular-nums" style="font-size:11px;">
                  {clip.input_bytes ? formatBytes(clip.input_bytes) : ""}
                  {#if clip.probe?.format.duration_secs} · {formatDuration(clip.probe.format.duration_secs)}{/if}
                  {#if vid?.codec_name} · {vid.codec_name.toUpperCase()}{/if}
                </span>
              </span>
              {#if chapCount > 0}
                <span class="badge badge-ok">{chapCount} ch</span>
              {/if}
              {#if isMpegTsPath(clip.source_path)}
                <span class="badge">TS/M2TS</span>
              {/if}
            </button>
          {/each}
        </div>
      </div>

      <div class="edit-card edit-options-card">
        <div class="edit-row-between" style="gap:8px;flex-wrap:wrap;">
          <span class="setup-kicker" style="margin:0;">Chapter Markers ({chaptersDraft.length})</span>
          <div class="inline-row" style="gap:4px;flex-wrap:wrap;">
            {#if chaptersUndoDraft}
              <button type="button" class="btn btn-sm btn-ghost" onclick={undoChaptersChange} title="Restore previous chapter list">
                Undo
              </button>
            {/if}
            <button
              type="button"
              class="btn btn-sm btn-ghost"
              disabled={!chaptersJob || (chapterDurationSecs == null && mergeClipsForChapters.length < 2)}
              title={chapterDurationSecs != null || mergeClipsForChapters.length >= 2
                ? "Generate evenly spaced chapters or derive from merge clip durations"
                : "Video duration unavailable"}
              onclick={() => { autoSplitOpen = !autoSplitOpen; }}
            >
              {autoSplitOpen ? "Hide Auto-Split" : "Auto-Split…"}
            </button>
            <button
              type="button"
              class="btn btn-sm btn-ghost"
              onclick={() => {
                chaptersImportOpen = !chaptersImportOpen;
                if (chaptersImportOpen) syncDraftToImportText();
              }}
            >
              {chaptersImportOpen ? "Hide Text List" : "Import / Export List"}
            </button>
            {#if chaptersDraft.length > 1}
              <button type="button" class="btn btn-sm btn-ghost" onclick={sortChaptersByTime}>
                Sort
              </button>
            {/if}
            {#if chaptersDraft.length > 0}
              <button type="button" class="btn btn-sm btn-ghost" onclick={clearAllChapters}>
                Clear All
              </button>
            {/if}
          </div>
        </div>

        {#if chaptersJob}
          <div class="edit-target-pill">
            <div class="truncate" style="font-weight:600;font-size:12px;">{fileNameOf(chaptersJob.source_path)}</div>
            <div class="muted tabular-nums" style="font-size:11px;">
              {#if chaptersLoading}
                Reading embedded chapters…
              {:else if chaptersInspection}
                {chaptersInspection.chapters.length} embedded chapter{chaptersInspection.chapters.length === 1 ? "" : "s"}
                {#if chaptersInspection.duration_secs} · Duration {formatDuration(chaptersInspection.duration_secs)}{/if}
              {:else}
                Ready to add chapter markers
              {/if}
            </div>
          </div>
        {/if}

        {#if chaptersInspectError}
          <div style="color:var(--err);font-size:11.5px;">Failed reading chapters: {chaptersInspectError}</div>
        {/if}

        {#if chaptersIsTs}
          <div class="edit-info-notice">
            MPEG-TS / M2TS containers do not support embedded chapters. Saving will losslessly remux streams into <strong>.{chaptersContainer}</strong> with your chapter markers.
          </div>
        {/if}

        <div class="edit-chapter-add-row">
          <input
            type="text"
            class="full-input mono"
            style="width:96px;flex:0 0 96px;"
            placeholder="00:00"
            aria-label="New chapter timestamp"
            bind:value={newChapterTime}
            onkeydown={(e) => { if (e.key === "Enter") { e.preventDefault(); addChapterRow(); } }}
          />
          <input
            type="text"
            class="full-input"
            placeholder="Chapter title (e.g. Intro, Scene 2)"
            aria-label="New chapter title"
            bind:value={newChapterTitle}
            onkeydown={(e) => { if (e.key === "Enter") { e.preventDefault(); addChapterRow(); } }}
          />
          <button
            type="button"
            class="btn btn-sm btn-secondary"
            disabled={!chaptersJob}
            onclick={addChapterRow}
          >
            + Add
          </button>
        </div>

        {#if autoSplitOpen}
          <div class="edit-import-box edit-autosplit-box">
            <div class="edit-row-between" style="gap:8px;flex-wrap:wrap;">
              <label class="inline-row" style="gap:6px;font-size:11.5px;">
                <span class="field-label" style="margin:0;">Evenly spaced chapters</span>
                <input
                  type="number"
                  class="full-input mono tabular-nums"
                  style="width:62px;"
                  min="2"
                  max="24"
                  step="1"
                  aria-label="Number of evenly spaced chapters"
                  bind:value={autoSplitCount}
                />
              </label>
              <div class="inline-row" style="gap:6px;flex-wrap:wrap;">
                <button
                  type="button"
                  class="btn btn-sm btn-secondary"
                  disabled={chapterDurationSecs == null || chapterDurationSecs <= 0}
                  title={chapterDurationSecs != null && chapterDurationSecs > 0
                    ? `Split ${formatChapterTimestamp(chapterDurationSecs)} into ${safeAutoSplitCount} equal chapters`
                    : "Video duration is required to split evenly"}
                  onclick={applyEvenlySpacedChapters}
                >
                  Generate {safeAutoSplitCount}
                </button>
                {#if mergeClipsForChapters.length >= 2}
                  <button
                    type="button"
                    class="btn btn-sm btn-secondary"
                    title={`Create chapters from the ${mergeClipsForChapters.length} checked clips in Merge`}
                    onclick={applyChaptersFromMergeClips}
                  >
                    From merge clips ({mergeClipsForChapters.length})
                  </button>
                {/if}
              </div>
            </div>
            {#if chapterDurationSecs != null && chapterDurationSecs > 0}
              <div class="muted tabular-nums" style="font-size:11px;">
                Interval: ~{formatChapterTimestamp(chapterDurationSecs / safeAutoSplitCount)} across {formatChapterTimestamp(chapterDurationSecs)}. Replacing your draft can be undone.
              </div>
            {/if}
          </div>
        {/if}

        {#if chaptersImportOpen}
          <div class="edit-import-box">
            <label class="field-label" for="edit-chapters-bulk">YouTube-style Chapter List (one per line: MM:SS Title)</label>
            <textarea
              id="edit-chapters-bulk"
              class="full-input mono"
              rows="5"
              placeholder={"00:00 Intro\n01:25 Main Topic\n05:10 Summary"}
              bind:value={chaptersImportText}
            ></textarea>
            <div class="inline-row" style="gap:6px;justify-content:flex-end;">
              <button type="button" class="btn btn-sm btn-ghost" onclick={syncDraftToImportText}>
                Load Current
              </button>
              <button type="button" class="btn btn-sm btn-secondary" onclick={applyImportedChapters}>
                Apply List
              </button>
            </div>
          </div>
        {/if}

        {#if chapterFormError}
          <div style="color:var(--err);font-size:11.5px;">{chapterFormError}</div>
        {/if}

        {#if chaptersDraft.length > 0}
          <ChapterTimelineBar
            report={chapterValidation}
            focusedUid={focusedChapterUid}
            onfocusrow={focusChapterRow}
            onbegindrag={snapshotChaptersForUndo}
            onscrubtime={scrubChapterTime}
          />
        {/if}

        {#if chapterValidation.invalidCount > 0 || chapterValidation.duplicateUids.length > 0 || chapterValidation.outOfRangeUids.length > 0 || chapterValidation.outOfOrder || chapterValidation.leadingGapSecs > 0}
          <div
            class="edit-chap-validation"
            class:is-err={chapterValidation.invalidCount > 0 || chapterValidation.duplicateUids.length > 0 || chapterValidation.outOfRangeUids.length > 0}
            class:is-warn={chapterValidation.invalidCount === 0 && chapterValidation.duplicateUids.length === 0 && chapterValidation.outOfRangeUids.length === 0 && chapterValidation.outOfOrder}
            role="status"
            aria-live="polite"
          >
            <div class="edit-chap-val-msgs tabular-nums">
              {#if chapterValidation.invalidCount > 0}
                <span>{chapterValidation.invalidCount} invalid timestamp{chapterValidation.invalidCount === 1 ? "" : "s"}.</span>
              {/if}
              {#if chapterValidation.duplicateTimestamps.length > 0}
                <span>Duplicate / overlapping at {chapterValidation.duplicateTimestamps.join(", ")}.</span>
              {/if}
              {#if chapterValidation.outOfRangeUids.length > 0 && chapterDurationSecs != null}
                <span>{chapterValidation.outOfRangeUids.length} marker{chapterValidation.outOfRangeUids.length === 1 ? "" : "s"} past video end ({formatChapterTimestamp(chapterDurationSecs)}).</span>
              {/if}
              {#if chapterValidation.outOfOrder}
                <span>Chapters are out of chronological order.</span>
              {/if}
              {#if chapterValidation.invalidCount === 0 && chapterValidation.duplicateUids.length === 0 && chapterValidation.outOfRangeUids.length === 0 && !chapterValidation.outOfOrder && chapterValidation.leadingGapSecs > 0}
                <span class="muted">First chapter starts at {formatChapterTimestamp(chapterValidation.leadingGapSecs)}.</span>
              {/if}
            </div>
            <div class="inline-row" style="gap:4px;flex-shrink:0;">
              {#if chapterValidation.outOfOrder}
                <button type="button" class="btn btn-sm btn-ghost" onclick={sortChaptersByTime}>Sort</button>
              {/if}
              {#if chapterValidation.outOfRangeUids.length > 0}
                <button type="button" class="btn btn-sm btn-ghost" onclick={removeOutOfRangeChapters}>Remove past end</button>
              {/if}
              {#if chapterValidation.leadingGapSecs > 0}
                <button type="button" class="btn btn-sm btn-ghost" onclick={addOpeningChapter}>+ 00:00</button>
              {/if}
            </div>
          </div>
        {/if}

        <div class="edit-chapter-list" role="list">
          {#if chaptersDraft.length === 0}
            <div class="edit-empty-chapters muted">
              {#if chaptersInspection && chaptersInspection.chapters.length > 0}
                All chapters removed from draft. Save to write a clean copy with chapters stripped, or add new markers above.
              {:else}
                No chapter markers yet. Add a timestamp and title above, generate evenly spaced markers via <strong>Auto-Split…</strong>, or paste a list via <strong>Import / Export List</strong>.
              {/if}
            </div>
          {:else}
            {#each chaptersDraft as row, idx (row.uid)}
              {@const issue = chapterValidation.rowIssuesByUid[row.uid]}
              {@const spanDur = chapterValidation.spanDurationByUid[row.uid]}
              <div
                class="edit-chapter-row"
                class:is-focused={focusedChapterUid === row.uid}
                class:is-issue={Boolean(issue)}
                role="listitem"
              >
                <span class="edit-clip-idx mono muted">{idx + 1}</span>
                <input
                  type="text"
                  class="full-input mono edit-chapter-time"
                  aria-label={`Chapter ${idx + 1} timestamp`}
                  aria-invalid={issue ? true : undefined}
                  title={issue?.message}
                  bind:value={row.timeText}
                  onfocus={() => { focusedChapterUid = row.uid; }}
                />
                <input
                  type="text"
                  class="full-input edit-chapter-title"
                  aria-label={`Chapter ${idx + 1} title`}
                  use:registerChapterTitleInput={row.uid}
                  bind:value={row.title}
                  onfocus={() => { focusedChapterUid = row.uid; }}
                />
                {#if issue}
                  <span class="edit-chap-pill is-err" title={issue.message}>
                    {issue.kind === "invalid" ? "Invalid" : issue.kind === "duplicate" ? "Overlap" : "Past end"}
                  </span>
                {:else if spanDur != null}
                  <span class="edit-chap-dur muted tabular-nums" title="Chapter span duration">
                    {formatChapterTimestamp(spanDur)}
                  </span>
                {/if}
                <button
                  type="button"
                  class="btn btn-sm btn-ghost"
                  title="Remove chapter"
                  aria-label={`Remove chapter ${idx + 1}`}
                  onclick={() => removeChapterRow(row.uid)}
                >×</button>
              </div>
            {/each}
          {/if}
        </div>

        <div class="field-block">
          <span class="field-label">Output Container</span>
          <SegmentedControl
            variant="grid"
            columns={2}
            ariaLabel="Chapters Output Container"
            options={[
              { value: "mkv", label: "MKV (Recommended)" },
              { value: "mp4", label: "MP4 (+faststart)" },
            ]}
            value={chaptersContainer}
            onchange={(v) => { chaptersContainer = v as ContainerFormat; }}
          />
        </div>

        <div class="field-block">
          <label class="field-label" for="edit-chapters-out">Output File (optional)</label>
          <div class="inline-row" style="gap:6px;">
            <input
              id="edit-chapters-out"
              type="text"
              class="full-input mono"
              placeholder={chaptersInspection?.suggested_output_path || "Auto-named next to source clip"}
              bind:value={chaptersOutputPath}
            />
            <button type="button" class="btn btn-sm btn-secondary" disabled={!chaptersJob} onclick={() => { void browseChaptersOutput(); }}>
              Browse…
            </button>
          </div>
        </div>

        <button
          type="button"
          class="btn btn-primary"
          style="width:100%;justify-content:center;margin-top:4px;"
          disabled={Boolean(runningKind) || !chaptersJob || chaptersLoading}
          onclick={() => { void startWriteChapters(); }}
        >
          {#if runningKind === "chapters"}
            Saving Chapters…
          {:else if chaptersDraft.length === 0 && (chaptersInspection?.chapters.length ?? 0) > 0}
            Clear Chapters (Lossless)
          {:else}
            Save Chapters (Lossless)
          {/if}
        </button>
      </div>
    </div>
  {/if}
</div>

<style>
  .edit-workset-actions { flex-wrap: wrap; gap: 8px; }
  .edit-step-list { margin: 0; padding-inline-start: 1.5em; overflow-wrap:anywhere; }
  .edit-step-list li { margin-block: 4px; }
  .edit-ws {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 14px 16px 20px;
    height: 100%;
    overflow-y: auto;
    box-sizing: border-box;
  }

  .edit-ws-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
  }

  .edit-ws-title {
    margin: 0;
    font-size: 15px;
    font-weight: 600;
  }

  .edit-ws-sub {
    margin: 2px 0 0;
    font-size: 12px;
  }

  .edit-grid {
    display: grid;
    grid-template-columns: minmax(0, 1.35fr) minmax(290px, 1fr);
    gap: 12px;
    align-items: start;
  }

  @media (max-width: 900px) {
    .edit-grid {
      grid-template-columns: 1fr;
    }
  }

  .edit-card {
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: 12px;
    padding: 12px 14px;
    display: flex;
    flex-direction: column;
    gap: 10px;
    min-width: 0;
  }

  .edit-progress-card {
    border-color: var(--accent-border);
    background: var(--surface-2);
  }

  .edit-result-card {
    border-color: rgba(16, 185, 129, 0.45);
    background: rgba(16, 185, 129, 0.06);
  }

  .edit-error-card {
    border-color: rgba(239, 68, 68, 0.45);
    background: rgba(239, 68, 68, 0.08);
    color: var(--err);
  }

  .edit-row-between {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .edit-clip-list {
    display: flex;
    flex-direction: column;
    gap: 6px;
    max-height: 460px;
    overflow-y: auto;
  }

  .edit-clip-row {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 7px 9px;
    border-radius: 9px;
    border: 1px solid var(--border);
    background: var(--surface-2);
    transition: border-color 120ms ease, background 120ms ease;
  }

  .edit-clip-row.is-selected {
    border-color: var(--accent-border);
    background: var(--accent-soft);
  }

  .edit-clip-row.is-unchecked {
    opacity: 0.6;
  }

  .edit-clip-pick {
    width: 100%;
    text-align: left;
    cursor: default;
    color: inherit;
    font: inherit;
  }

  .edit-clip-idx {
    font-size: 11px;
    width: 18px;
    text-align: right;
    flex-shrink: 0;
  }

  .edit-clip-main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
    text-align: left;
    background: transparent;
    border: none;
    padding: 0;
    color: inherit;
    cursor: default;
  }

  .edit-preflight-summary {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding-top: 8px;
    border-top: 1px solid var(--border);
  }

  .edit-warning-list {
    margin: 4px 0 0 16px;
    padding: 0;
    font-size: 11.5px;
    color: var(--warn);
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .edit-warning-list.is-err {
    color: var(--err);
  }

  .edit-target-pill {
    padding: 8px 10px;
    border-radius: 8px;
    background: var(--surface-2);
    border: 1px solid var(--border);
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .edit-info-notice {
    margin-top: 6px;
    padding: 7px 9px;
    border-radius: 8px;
    background: rgba(167, 139, 250, 0.12);
    border: 1px solid rgba(167, 139, 250, 0.35);
    font-size: 11.5px;
    line-height: 1.4;
  }

  .edit-chapter-add-row {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .edit-import-box {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 8px 10px;
    border-radius: 8px;
    background: var(--surface-2);
    border: 1px solid var(--border);
  }

  .edit-chapter-list {
    display: flex;
    flex-direction: column;
    gap: 5px;
    max-height: 260px;
    overflow-y: auto;
  }

  .edit-chapter-row {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 2px 4px;
    border-radius: 7px;
  }

  .edit-chapter-row.is-focused {
    background: var(--accent-soft, color-mix(in srgb, var(--accent) 10%, transparent));
  }

  .edit-chapter-row.is-issue {
    background: color-mix(in srgb, var(--err) 8%, transparent);
  }

  .edit-chapter-row.is-issue .edit-chapter-time {
    border-color: var(--err);
  }

  .edit-chap-dur {
    font-size: 10.5px;
    white-space: nowrap;
    flex-shrink: 0;
    min-width: 38px;
    text-align: right;
  }

  .edit-chap-pill {
    font-size: 10px;
    font-weight: 600;
    padding: 1px 6px;
    border-radius: 999px;
    white-space: nowrap;
    flex-shrink: 0;
  }

  .edit-chap-pill.is-err {
    background: color-mix(in srgb, var(--err) 14%, transparent);
    color: var(--err);
  }

  .edit-chap-validation {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
    padding: 6px 9px;
    border-radius: 8px;
    background: var(--surface-2);
    font-size: 11px;
    line-height: 1.35;
  }

  .edit-chap-validation.is-err {
    background: color-mix(in srgb, var(--err) 10%, var(--surface-2));
    color: var(--err);
  }

  .edit-chap-validation.is-warn {
    background: color-mix(in srgb, var(--warn) 11%, var(--surface-2));
    color: var(--warn);
  }

  .edit-chap-val-msgs {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 8px;
    min-width: 0;
  }

  .edit-autosplit-box {
    gap: 5px;
  }

  .edit-chapter-time {
    width: 92px;
    flex: 0 0 92px;
    font-size: 12px;
  }

  .edit-chapter-title {
    flex: 1;
    min-width: 0;
    font-size: 12px;
  }

  .edit-empty-chapters {
    padding: 12px 10px;
    border-radius: 8px;
    border: 1px dashed var(--border);
    font-size: 11.5px;
    line-height: 1.45;
  }
</style>
