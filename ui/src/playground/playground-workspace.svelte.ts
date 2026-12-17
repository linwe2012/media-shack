import type { EncodeRecipe, JobRecord, NamedPreset, Profile, QueueTab } from "../app-domain";
import { previewCacheStreamUrl } from "../controllers/helpers";

export type PlaygroundRunMode = "presets" | "matrix";

export type PlaygroundAxisKind =
  | "codec"
  | "crf"
  | "effort"
  | "ten_bit"
  | "film_grain"
  | "hevc_denoise"
  | "hevc_aq"
  | "hevc_tune"
  | "grain_denoise"
  | "denoise_filter"
  | "max_height"
  | "container";

export interface PlaygroundAxis {
  kind: PlaygroundAxisKind;
  values: string[];
}

export interface PlaygroundPresetItem {
  id: string;
  label: string;
  recipe: EncodeRecipe;
}

export interface PlaygroundFixedSetting {
  kind: PlaygroundAxisKind;
  value: string;
}

export interface PlaygroundCodecMatrix {
  base_recipe: EncodeRecipe;
  fixed: PlaygroundFixedSetting[];
  axes: PlaygroundAxis[];
}

export interface PlaygroundRunRequest {
  source_path: string;
  start_secs: number | null;
  duration_secs: number | null;
  mode: PlaygroundRunMode;
  base_recipe: EncodeRecipe;
  presets: PlaygroundPresetItem[];
  axis_a: PlaygroundAxis | null;
  axis_b: PlaygroundAxis | null;
  extra_axes: PlaygroundAxis[];
  codec_matrices?: PlaygroundCodecMatrix[];
  batch_source_paths: string[];
}

export type PlaygroundVariantStatus =
  | "queued"
  | "encoding"
  | "ready"
  | "failed"
  | "canceled";

export interface PlaygroundVariant {
  id: string;
  index: number;
  label: string;
  axis_a_label: string | null;
  axis_b_label: string | null;
  recipe: EncodeRecipe;
  status: PlaygroundVariantStatus;
  progress_pct?: number | null;
  output_path: string | null;
  output_rel_path: string | null;
  playback_rel_path: string | null;
  measured_bytes: number | null;
  elapsed_secs: number | null;
  projected_bytes: number | null;
  projected_secs: number | null;
  bitrate_kbps: number | null;
  size_ratio_pct: number | null;
  error: string | null;
}

export interface PlaygroundSession {
  session_id: string;
  source_path: string;
  source_name: string;
  source_bytes: number;
  source_duration_secs: number | null;
  source_width: number | null;
  source_height: number | null;
  source_codec: string | null;
  start_secs: number;
  duration_secs: number;
  mode: PlaygroundRunMode;
  axis_a_kind: PlaygroundAxisKind | null;
  axis_b_kind: PlaygroundAxisKind | null;
  original_sample_path: string | null;
  original_sample_rel_path: string | null;
  original_sample_bytes: number | null;
  running: boolean;
  canceled: boolean;
  completed_count: number;
  total_count: number;
  status_message: string;
  error: string | null;
  variants: PlaygroundVariant[];
}

export interface PlaygroundSourceInfo {
  path: string;
  name: string;
  size_bytes: number;
  duration_secs: number | null;
  width: number | null;
  height: number | null;
  codec: string | null;
}

export interface PlaygroundSavedSettingDraft {
  parameterized: boolean;
  fixed: string;
  values: string[];
}

export interface PlaygroundSavedConfig {
  saved: boolean;
  run_mode: PlaygroundRunMode;
  base_id: string | null;
  start_secs: number | null;
  duration_secs: number | null;
  selected_preset_ids: string[];
  fixed_codec: EncodeRecipe["codec"] | null;
  codec_parameterized: boolean;
  sweep_codecs: EncodeRecipe["codec"][];
  matrix_drafts: Record<string, Record<string, PlaygroundSavedSettingDraft>>;
}

export interface PlaygroundWorkspaceHooks {
  invoke: <T = unknown>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
  pickVideoFile: () => Promise<string | null>;
  applyRecipeToQueue: (recipe: EncodeRecipe, label: string) => Promise<void>;
  getJobPosterUrl?: (jobId: string) => string;
  refreshSnapshot?: () => Promise<void>;
}

export interface PlaygroundAxisOption {
  kind: PlaygroundAxisKind;
  label: string;
  defaultValues: string[];
  quickValues: string[];
  hint: string;
}

function playgroundCrfProfile(
  label: string,
  min: number,
  max: number,
  stripStart: number,
  ranges: readonly [number, number, number][],
) {
  const labels = ["Archival", "Normal video", "Max saving"] as const;
  const stripValues = Array.from({ length: 20 }, (_, i) => stripStart + i);
  const bands = ranges.map(([low, high, value], index) => ({
    label: labels[index],
    low,
    high,
    value,
    colStart: low - stripStart + 1,
    colSpan: high - low + 1,
  }));
  return {
    label,
    min,
    max,
    stripStart,
    stripValues,
    baseline: bands[1].value,
    suggested: bands.map(({ value }) => String(value)),
    bands,
  };
}
export const PLAYGROUND_CRF = {
  hevc: playgroundCrfProfile("HEVC (x265)", 0, 51, 14, [[16, 18, 18], [19, 22, 20], [23, 28, 24]]),
  av1: playgroundCrfProfile("AV1 (SVT-AV1)", 1, 63, 18, [[20, 24, 24], [25, 29, 27], [30, 36, 32]]),
};

export const PLAYGROUND_AXES: PlaygroundAxisOption[] = [
  {
    kind: "crf",
    label: "CRF",
    defaultValues: [],
    quickValues: [],
    hint: "Lower = higher quality & larger file",
  },
  {
    kind: "effort",
    label: "Effort / Preset",
    defaultValues: ["fast", "medium", "slow"],
    quickValues: ["fast", "medium", "slow", "slower", "veryslow"],
    hint: "Use the selected encoder’s presets",
  },
  {
    kind: "codec",
    label: "Codec",
    defaultValues: ["hevc", "av1"],
    quickValues: ["hevc", "av1"],
    hint: "Compare HEVC (x265) vs AV1 (SVT-AV1)",
  },
  {
    kind: "ten_bit",
    label: "Bit Depth",
    defaultValues: ["8-bit", "10-bit"],
    quickValues: ["8-bit", "10-bit"],
    hint: "8-bit vs 10-bit color precision",
  },
  {
    kind: "denoise_filter",
    label: "Denoise Filter",
    defaultValues: ["off", "temporal", "general"],
    quickValues: ["off", "temporal", "chroma_speckles", "general"],
    hint: "FFmpeg pre-encode denoise filter",
  },
  {
    kind: "film_grain",
    label: "AV1 Film Grain",
    defaultValues: ["0", "8", "16"],
    quickValues: ["0", "4", "8", "12", "16", "24"],
    hint: "SVT-AV1 grain synthesis (0–50)",
  },
  {
    kind: "hevc_denoise",
    label: "HEVC Denoise",
    defaultValues: ["0", "150", "400"],
    quickValues: ["0", "100", "150", "250", "400", "700"],
    hint: "x265 nr-inter / nr-intra (0–2000)",
  },
  {
    kind: "hevc_aq",
    label: "HEVC AQ mode",
    defaultValues: ["1", "2", "3"],
    quickValues: ["0", "1", "2", "3", "4"],
    hint: "x265 adaptive quantization (0–4)",
  },
  {
    kind: "hevc_tune",
    label: "HEVC Tune",
    defaultValues: ["off", "grain"],
    quickValues: ["off", "grain", "animation", "psnr", "ssim", "fastdecode", "zerolatency"],
    hint: "x265 tuning",
  },
  {
    kind: "grain_denoise",
    label: "AV1 Grain Denoise",
    defaultValues: ["off", "on"],
    quickValues: ["off", "on"],
    hint: "Requires AV1 film grain above zero and Denoise Filter off",
  },
  {
    kind: "max_height",
    label: "Max Height",
    defaultValues: ["orig", "1080p", "720p"],
    quickValues: ["orig", "2160p", "1440p", "1080p", "720p", "480p"],
    hint: "Downscale ceiling (never upscales)",
  },
  {
    kind: "container",
    label: "Container",
    defaultValues: ["mp4", "mkv"],
    quickValues: ["mp4", "mkv"],
    hint: "MP4 vs MKV muxing overhead",
  },
];

const RECENT_SESSIONS = 8;
let sessionRetention = RECENT_SESSIONS;
export function setPlaygroundResultRetention(clipCount: number) {
  sessionRetention = Math.max(RECENT_SESSIONS, clipCount);
}

export function axisOptions(codec: EncodeRecipe["codec"], comparingCodecs: boolean): PlaygroundAxisOption[] {
  return PLAYGROUND_AXES.filter(({ kind }) => {
    if (kind.startsWith("hevc_")) return !comparingCodecs && codec === "hevc";
    if (kind === "film_grain" || kind === "grain_denoise") return !comparingCodecs && codec === "av1";
    return kind !== "effort" || !comparingCodecs;
  }).map((option) => {
    if (option.kind === "crf") {
      const quality = PLAYGROUND_CRF[codec];
      return {
        ...option,
        defaultValues: [...quality.suggested],
        quickValues: [...quality.suggested],
        hint: `${quality.min}–${quality.max}. Lower generally means higher quality and larger files. CRF scales differ by encoder.`,
      };
    }
    return option.kind === "effort" && codec === "av1"
      ? { ...option, quickValues: ["3", "4", "5", "6", "7", "8"], defaultValues: ["5", "6"] }
      : option;
  });
}

export function parseAxisValues(raw: string): string[] {
  return [...new Set(raw.split(/[,;\n]+/).map((s) => s.trim().toLowerCase()).filter(Boolean))];
}

export function makeDefaultRecipe(overrides: Partial<EncodeRecipe> = {}): EncodeRecipe {
  return {
    schema_version: 2,
    family: "archive",
    variant: "balanced",
    codec: "hevc",
    container: "mp4",
    crf: 20,
    effort: "slow",
    tune: null,
    ten_bit: true,
    aq_mode: 2,
    film_grain: null,
    film_grain_denoise: false,
    hevc_denoise: null,
    denoise_filter: "off",
    video_transform: "none",
    max_height: null,
    custom_flags: null,
    tolerant_decode: false,
    compat_overrides: {
      allow_mp4_audio_aac_fallback: false,
      allow_mp4_sub_mov_text_fallback: false,
      omit_incompatible_tracks: false,
      selected_video_stream: null,
      allow_deinterlace: false,
      allow_pix_fmt_convert: false,
      allow_hdr_encode: false,
      tonemap_hdr_to_sdr: false,
      force_override_gates: false,
    },
    is_custom: false,
    preset_name: null,
    ...overrides,
  };
}

export const BUILTIN_PLAYGROUND_PRESETS: PlaygroundPresetItem[] = [
  {
    id: "builtin-hevc-best",
    label: "HEVC Best (CRF 18)",
    recipe: makeDefaultRecipe({
      codec: "hevc",
      variant: "best",
      crf: 18,
      effort: "slow",
      ten_bit: true,
      container: "mp4",
    }),
  },
  {
    id: "builtin-hevc-balanced",
    label: "HEVC Balanced (CRF 20)",
    recipe: makeDefaultRecipe({
      codec: "hevc",
      variant: "balanced",
      crf: 20,
      effort: "medium",
      ten_bit: true,
      container: "mp4",
    }),
  },
  {
    id: "builtin-hevc-compact",
    label: "HEVC Compact (CRF 24)",
    recipe: makeDefaultRecipe({
      codec: "hevc",
      variant: "balanced",
      crf: 24,
      effort: "medium",
      ten_bit: true,
      container: "mp4",
      is_custom: true,
    }),
  },
  {
    id: "builtin-av1-best",
    label: "AV1 Best (CRF 24)",
    recipe: makeDefaultRecipe({
      codec: "av1",
      variant: "best",
      crf: 24,
      effort: "5",
      ten_bit: true,
      aq_mode: null,
      container: "mp4",
    }),
  },
  {
    id: "builtin-av1-balanced",
    label: "AV1 Balanced (CRF 28)",
    recipe: makeDefaultRecipe({
      codec: "av1",
      variant: "balanced",
      crf: 28,
      effort: "6",
      ten_bit: true,
      aq_mode: null,
      container: "mp4",
    }),
  },
  {
    id: "builtin-av1-compact",
    label: "AV1 Compact (CRF 33)",
    recipe: makeDefaultRecipe({
      codec: "av1",
      variant: "balanced",
      crf: 33,
      effort: "6",
      ten_bit: true,
      aq_mode: null,
      container: "mp4",
      is_custom: true,
    }),
  },
];

export function previewUrlForRelPath(relPath: string | null | undefined): string | null {
  if (!relPath) return null;
  return previewCacheStreamUrl(relPath);
}

export interface PlaygroundRunningTask {
  sourceName: string;
  variantLabel: string;
  completedCount: number;
  totalCount: number;
  remainingCount: number;
  queuedClipsCount: number;
  pct: number;
}

export const playgroundWorkspaceState: {
  queue: QueueTab | null;
  jobs: JobRecord[];
  profiles: Profile[];
  namedPresets: NamedPreset[];
  sourcePaths: string[];
  activeSourcePath: string;
  sessionsBySource: Record<string, PlaygroundSession>;
  session: PlaygroundSession | null;
  latestSession: PlaygroundSession | null;
  runningTask: PlaygroundRunningTask | null;
  ownerId: string;
  hooks: PlaygroundWorkspaceHooks | null;
} = $state({
  queue: null,
  jobs: [],
  profiles: [],
  namedPresets: [],
  sourcePaths: [],
  activeSourcePath: "",
  sessionsBySource: {},
  session: null,
  latestSession: null,
  runningTask: null,
  ownerId: "",
  hooks: null,
});

// The source strip belongs to the current queue. Decoded results remain a
// per-file cache: an event from a different queue cannot take over selection.
const parkedSources = new Map<string, { paths: string[]; active: string }>();
export function bindPlaygroundQueue(id: string, openIds?: string[]): void {
  const state = playgroundWorkspaceState;
  if (state.ownerId === id) return;
  if (state.ownerId) {
    parkedSources.set(state.ownerId, { paths: [...state.sourcePaths], active: state.activeSourcePath });
  }
  if (openIds) {
    for (const old of parkedSources.keys()) if (!openIds.includes(old)) parkedSources.delete(old);
  }
  const own = parkedSources.get(id);
  parkedSources.delete(id);
  state.ownerId = id;
  state.sourcePaths = own?.paths ?? [];
  setActivePlaygroundSource(own?.active ?? "");
}

export function activatePlaygroundJobs(queueId: string, jobs: JobRecord[], jobIds: string[]): boolean {
  const byId = new Map(jobs.filter((job) => job.queue_id === queueId).map((job) => [job.id, job]));
  const paths = new Set<string>();
  for (const id of jobIds) {
    const path = byId.get(id)?.source_path;
    if (!path?.trim() || path.startsWith("mock://")) return false;
    paths.add(path);
  }
  if (!paths.size) return false;
  bindPlaygroundQueue(queueId);
  // A lone suggestion follows the newest activation. Once a user has
  // assembled a comparison, activating a row must not discard those clips.
  if (playgroundWorkspaceState.sourcePaths.length < 2) playgroundWorkspaceState.sourcePaths = [];
  addPlaygroundSources([...paths], true);
  return true;
}

export function addPlaygroundSources(paths: string[], activateFirst = true): number {
  const valid: string[] = [];
  const seen = new Set<string>();
  for (const raw of paths) {
    const p = raw;
    if (!p.trim() || p.startsWith("mock://") || seen.has(p)) continue;
    seen.add(p);
    valid.push(p);
  }
  if (valid.length === 0) return 0;
  const existing = new Set(playgroundWorkspaceState.sourcePaths);
  let added = 0;
  const next = [...playgroundWorkspaceState.sourcePaths];
  for (const p of valid) {
    if (!existing.has(p)) {
      existing.add(p);
      next.push(p);
      added += 1;
    }
  }
  playgroundWorkspaceState.sourcePaths = next;
  if (activateFirst || !playgroundWorkspaceState.activeSourcePath) {
    setActivePlaygroundSource(valid[0]);
  }
  return added;
}

export function removePlaygroundSource(path: string): void {
  const next = playgroundWorkspaceState.sourcePaths.filter((p) => p !== path);
  playgroundWorkspaceState.sourcePaths = next;
  if (path in playgroundWorkspaceState.sessionsBySource) {
    const copy = { ...playgroundWorkspaceState.sessionsBySource };
    delete copy[path];
    playgroundWorkspaceState.sessionsBySource = copy;
  }
  if (playgroundWorkspaceState.activeSourcePath === path) {
    const fallback = next[0] ?? "";
    setActivePlaygroundSource(fallback);
  }
}

export function setActivePlaygroundSource(path: string): void {
  playgroundWorkspaceState.activeSourcePath = path;
  if (!path) {
    playgroundWorkspaceState.session = null;
    return;
  }
  const cached = playgroundWorkspaceState.sessionsBySource[path];
  if (cached) {
    playgroundWorkspaceState.session = cached;
  } else if (playgroundWorkspaceState.session?.source_path !== path) {
    playgroundWorkspaceState.session = null;
  }
}

// The startup invoke and the app event channel can arrive in either order.
// Only an acknowledged start can replace a known session; never regress an
// already-terminal result to the initial "running" response.
let pendingSource = "";
let pendingEvent: PlaygroundSession | null = null;

export function beginPlaygroundRequest(path: string): void {
  pendingSource = path;
  pendingEvent = null;
}

export function finishPlaygroundRequest(started?: PlaygroundSession): void {
  const event = pendingEvent;
  beginPlaygroundRequest("");
  if (started) {
    playgroundWorkspaceState.latestSession = null;
    recordPlaygroundSession(event?.session_id === started.session_id ? event : started);
  }
}

export function recordPlaygroundSession(sess: PlaygroundSession): void {
  if (!sess?.source_path || !sess.session_id) return;
  const state = playgroundWorkspaceState;
  const latest = state.latestSession;
  if (pendingSource && sess.source_path === pendingSource && sess.session_id !== latest?.session_id) {
    if (pendingEvent?.session_id !== sess.session_id || pendingEvent.running) pendingEvent = sess;
    return;
  }
  if (latest && (latest.session_id !== sess.session_id || (!latest.running && sess.running)
    || sess.completed_count < latest.completed_count)) return;
  state.latestSession = sess;
  const sessions = { ...state.sessionsBySource };
  delete sessions[sess.source_path];
  sessions[sess.source_path] = sess;
  const keys = Object.keys(sessions);
  for (const key of keys.slice(0, Math.max(0, keys.length - sessionRetention))) delete sessions[key];
  state.sessionsBySource = sessions;
  if (state.activeSourcePath === sess.source_path) state.session = sess;
}

export function hydratePlaygroundSessions(sessions: PlaygroundSession[]): void {
  if (!sessions?.length) return;
  const state = playgroundWorkspaceState;
  const nextMap: Record<string, PlaygroundSession> = { ...state.sessionsBySource };
  const restoredPaths: string[] = [];
  for (const sess of sessions) {
    if (!sess?.source_path || !sess.session_id) continue;
    if (!(sess.source_path in nextMap)) {
      nextMap[sess.source_path] = sess;
    }
    if (!restoredPaths.includes(sess.source_path)) {
      restoredPaths.push(sess.source_path);
    }
  }
  state.sessionsBySource = nextMap;
  if (state.sourcePaths.length === 0 && restoredPaths.length > 0) {
    state.sourcePaths = restoredPaths;
  }
  if (!state.activeSourcePath && restoredPaths.length > 0) {
    setActivePlaygroundSource(restoredPaths[0]);
  } else if (state.activeSourcePath && !state.session && nextMap[state.activeSourcePath]) {
    state.session = nextMap[state.activeSourcePath];
  }
}
