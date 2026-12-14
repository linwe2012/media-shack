import type { JobDecision } from "../app-domain";

export type ModeConfigView =
  | {
      mode: "explore";
      resourceSource: string;
      totalBytesLabel: string;
      protectedBytesLabel: string;
      compressBytesLabel: string;
    }
  | {
      mode: "edit";
      clipCount: number;
      tsClipCount: number;
      totalBytesLabel: string;
    }
  | {
      mode: "playground";
      clipCount: number;
    }
  | {
      mode: "organize";
      sideTab: string;
      dedupeAlsoSha256: boolean;
      dedupePerceptual: boolean;
      dedupePerceptualPct: number;
      defaultPerceptualPct: number;
      dedupeBusy: boolean;
      jobsCount: number;
      cacheEntryCount: number;
      cacheTotalBytesLabel: string;
      cacheEstimateLabel: string;
      totalCount: number;
      totalBytesLabel: string;
      orgSelectedCount: number;
      tags: string[];
      onToggleSha256: (checked: boolean) => void;
      onTogglePerceptual: (checked: boolean) => void;
      onPerceptualPctInput: (val: number) => void;
      onPerceptualPctReset: () => void;
      onRunDedupe: () => void;
      onClearHashCache: () => Promise<void>;
    }
  | {
      mode: "repair";
      repairRefs: Array<{ path: string; name: string }>;
      deepScan: boolean;
      videoOnly: boolean;
      timeoutSecs: number;
      onAddRef: () => void;
      onRemoveRef: (idx: number) => void;
      onSavePolicy: (patch: { deepScan: boolean; videoOnly: boolean; timeoutSecs: number }) => void;
    };

export type ModeInspectView =
  | {
      mode: "empty";
      message: string;
    }
  | {
      mode: "edit";
      jobId: string;
      fileName: string;
      sourcePath: string;
      bytesLabel: string;
      isImage: boolean;
      isMock: boolean;
      mediaUrl: string;
      metaSummary: string;
      loadPoster: (jobId: string, retry?: boolean) => Promise<{ url: string; sizeBytes: number; cached: boolean }>;
      onOpenExternal: () => void;
    }
  | {
      mode: "organize";
      jobId: string;
      fileName: string;
      sourcePath: string;
      bytesLabel: string;
      isImage: boolean;
      isMock: boolean;
      mediaUrl: string;
      metaSummary: string;
      tags: string[];
      loadPoster: (jobId: string, retry?: boolean) => Promise<{ url: string; sizeBytes: number; cached: boolean }>;
      onOpenExternal: () => void;
      onUntag: (tag: string) => void;
      onAddTag: (tag: string) => void;
    }
  | {
      mode: "repair";
      jobId: string;
      fileName: string;
      diagnosis: {
        fileSizeLabel: string;
        sha256Short: string;
        anomalies: string[];
        atomsSummary: string;
      } | null;
      previewSheetUrl: string | null;
      report: {
        selectedStrategy: string;
        frames: string;
        durationLabel: string;
        integrityLabel: string;
      } | null;
      onExportJson: () => void;
      onExportTxt: () => void;
    }
  | {
      mode: "explore";
      jobId: string;
      fileName: string;
      metaLine: string;
      decision: JobDecision;
      stamps: number[];
      cachedUrls: string[] | null;
      storyboardError: string | null;
      onRetryStoryboard: () => void;
      onPreview15s: () => void;
      onSetDecision: (next: JobDecision) => void;
      onForwardOne: () => void;
    };

export const sidebarState: {
  modeConfig: ModeConfigView | null;
  modeInspect: ModeInspectView | null;
} = $state({
  modeConfig: null,
  modeInspect: null,
});
