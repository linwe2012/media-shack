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

export interface PlaygroundRunRequest {
  source_path: string;
  start_secs: number | null;
  duration_secs: number | null;
  mode: PlaygroundRunMode;
  base_recipe: EncodeRecipe;
  presets: PlaygroundPresetItem[];
  axis_a: PlaygroundAxis | null;
  axis_b: PlaygroundAxis | null;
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

export const PLAYGROUND_AXES: PlaygroundAxisOption[] = [
  {
    kind: "crf",
    label: "CRF (Quality)",
    defaultValues: ["18", "22", "26"],
    quickValues: ["16", "18", "20", "22", "24", "26", "28", "32"],
    hint: "Lower = higher quality & larger file",
  },
  {
    kind: "effort",
    label: "Effort / Preset",
    defaultValues: ["fast", "medium", "slow"],
    quickValues: ["fast", "medium", "slow", "slower", "4", "5", "6", "8"],
    hint: "HEVC: fast/medium/slow · AV1: 4–8",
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

export const playgroundWorkspaceState: {
  queue: QueueTab | null;
  jobs: JobRecord[];
  profiles: Profile[];
  namedPresets: NamedPreset[];
  sourcePaths: string[];
  activeSourcePath: string;
  sessionsBySource: Record<string, PlaygroundSession>;
  session: PlaygroundSession | null;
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
  hooks: null,
});

export function addPlaygroundSources(paths: string[], activateFirst = true): number {
  const valid: string[] = [];
  const seen = new Set<string>();
  for (const raw of paths) {
    const p = raw.trim();
    if (!p || p.startsWith("mock://") || seen.has(p)) continue;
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

export function recordPlaygroundSession(sess: PlaygroundSession): void {
  if (!sess?.source_path) return;
  if (!playgroundWorkspaceState.sourcePaths.includes(sess.source_path)) {
    playgroundWorkspaceState.sourcePaths = [...playgroundWorkspaceState.sourcePaths, sess.source_path];
  }
  playgroundWorkspaceState.sessionsBySource = {
    ...playgroundWorkspaceState.sessionsBySource,
    [sess.source_path]: sess,
  };
  if (
    !playgroundWorkspaceState.activeSourcePath ||
    playgroundWorkspaceState.activeSourcePath === sess.source_path ||
    sess.running
  ) {
    playgroundWorkspaceState.activeSourcePath = sess.source_path;
    playgroundWorkspaceState.session = sess;
  }
}
