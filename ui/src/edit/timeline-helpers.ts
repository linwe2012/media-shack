import {
  formatChapterTimestamp,
  parseChapterTimestamp,
  type MergeClipInspection,
  type EditClip,
} from "./edit-workspace.svelte";

export interface ChapterRowLike {
  uid: number;
  timeText: string;
  title: string;
}

export interface MergeTimelineSegment {
  id: string;
  path: string;
  fileName: string;
  index: number;
  durationSecs: number | null;
  startSecs: number | null;
  endSecs: number | null;
  widthPct: number;
  sizeBytes: number;
  status: "pending" | "ready" | "mismatch" | "error";
  detailText: string;
  codecLabel: string;
}

export interface MergeTimelineSummary {
  segments: MergeTimelineSegment[];
  totalDurationSecs: number;
  knownDurationCount: number;
  allDurationsKnown: boolean;
  totalBytes: number;
  hasProportionalWidths: boolean;
}

function fileNameOf(path: string): string {
  return path.split(/[\\/]/).pop() || path;
}

export function buildMergeTimeline(
  clips: EditClip[],
  preflightClips: MergeClipInspection[] | null | undefined,
): MergeTimelineSummary {
  const byPath = new Map<string, MergeClipInspection>();
  if (preflightClips) {
    for (const c of preflightClips) byPath.set(c.path, c);
  }

  let knownDurationCount = 0;
  let knownDurationSum = 0;
  let totalBytes = 0;

  const raw = clips.map((clip, index) => {
    const insp = byPath.get(clip.source_path);
    const vid = clip.probe?.streams.find(
      (s) => s.codec_type === "video" && s.disposition.attached_pic === 0,
    );
    const dur =
      insp?.duration_secs != null && Number.isFinite(insp.duration_secs) && insp.duration_secs > 0
        ? insp.duration_secs
        : clip.probe?.format.duration_secs != null &&
            Number.isFinite(clip.probe.format.duration_secs) &&
            clip.probe.format.duration_secs > 0
          ? clip.probe.format.duration_secs
          : null;
    if (dur !== null) {
      knownDurationCount += 1;
      knownDurationSum += dur;
    }
    const sizeBytes = insp?.size_bytes ?? clip.input_bytes ?? clip.probe?.format.size_bytes ?? 0;
    totalBytes += sizeBytes;

    let status: MergeTimelineSegment["status"] = "pending";
    let detailText = "Awaiting preflight check";
    if (insp) {
      if (insp.error) {
        status = "error";
        detailText = insp.error;
      } else if (!insp.compatible) {
        status = "mismatch";
        detailText = insp.warnings.join(" · ") || "Stream parameters differ";
      } else {
        status = "ready";
        detailText = "Compatible for lossless copy";
      }
    }

    const codecParts: string[] = [];
    const codec = insp?.video_codec ?? vid?.codec_name ?? null;
    const width = insp?.width ?? vid?.width ?? null;
    const height = insp?.height ?? vid?.height ?? null;
    if (codec) codecParts.push(codec.toUpperCase());
    if (width && height) codecParts.push(`${width}×${height}`);

    return {
      clip,
      index,
      dur,
      sizeBytes,
      status,
      detailText,
      codecLabel: codecParts.join(" "),
    };
  });

  const allDurationsKnown = clips.length > 0 && knownDurationCount === clips.length;
  const hasProportionalWidths = clips.length > 0 && knownDurationCount > 0 && knownDurationSum > 0;
  const avgFallbackDur =
    knownDurationCount > 0 ? knownDurationSum / knownDurationCount : 1;

  const weightSum = hasProportionalWidths
    ? raw.reduce((acc, r) => acc + (r.dur ?? avgFallbackDur), 0)
    : clips.length;

  let cursor = 0;
  const segments: MergeTimelineSegment[] = raw.map((r) => {
    const startSecs = allDurationsKnown ? cursor : null;
    const endSecs = allDurationsKnown && r.dur !== null ? cursor + r.dur : null;
    if (r.dur !== null) cursor += r.dur;

    const widthPct =
      clips.length === 0
        ? 0
        : hasProportionalWidths
          ? ((r.dur ?? avgFallbackDur) / weightSum) * 100
          : 100 / clips.length;

    return {
      id: r.clip.id,
      path: r.clip.source_path,
      fileName: fileNameOf(r.clip.source_path),
      index: r.index,
      durationSecs: r.dur,
      startSecs,
      endSecs,
      widthPct,
      sizeBytes: r.sizeBytes,
      status: r.status,
      detailText: r.detailText,
      codecLabel: r.codecLabel,
    };
  });

  return {
    segments,
    totalDurationSecs: knownDurationSum,
    knownDurationCount,
    allDurationsKnown,
    totalBytes,
    hasProportionalWidths,
  };
}

export interface ChapterSpan {
  uid: number;
  draftIndex: number;
  orderIndex: number;
  title: string;
  startSecs: number;
  endSecs: number;
  durationSecs: number;
  leftPct: number;
  widthPct: number;
  isDuplicate: boolean;
  isLeadingGap?: boolean;
  minAllowedSecs: number;
  maxAllowedSecs: number;
}

export interface ChapterRowIssue {
  kind: "invalid" | "duplicate" | "out_of_range";
  message: string;
}

export interface ChapterValidationReport {
  spans: ChapterSpan[];
  spanDurationByUid: Record<number, number>;
  rowIssuesByUid: Record<number, ChapterRowIssue>;
  invalidCount: number;
  duplicateUids: number[];
  duplicateTimestamps: string[];
  outOfRangeUids: number[];
  outOfOrder: boolean;
  leadingGapSecs: number;
  timelineTotalSecs: number;
  hasKnownDuration: boolean;
}

export function analyzeChapters(
  rows: ChapterRowLike[],
  videoDurationSecs: number | null | undefined,
): ChapterValidationReport {
  const hasKnownDuration =
    videoDurationSecs != null && Number.isFinite(videoDurationSecs) && videoDurationSecs > 0;
  const knownDur = hasKnownDuration ? (videoDurationSecs as number) : 0;

  const rowIssuesByUid: Record<number, ChapterRowIssue> = {};
  const parsed: Array<{ row: ChapterRowLike; draftIndex: number; secs: number; ms: number }> = [];
  let invalidCount = 0;

  for (let i = 0; i < rows.length; i++) {
    const row = rows[i];
    const secs = parseChapterTimestamp(row.timeText);
    if (secs === null) {
      invalidCount += 1;
      rowIssuesByUid[row.uid] = {
        kind: "invalid",
        message: "Use MM:SS or HH:MM:SS",
      };
    } else {
      parsed.push({ row, draftIndex: i, secs, ms: Math.round(secs * 1000) });
    }
  }

  let outOfOrder = false;
  for (let i = 1; i < parsed.length; i++) {
    if (parsed[i].ms < parsed[i - 1].ms) {
      outOfOrder = true;
      break;
    }
  }

  const countByMs = new Map<number, number>();
  for (const item of parsed) {
    countByMs.set(item.ms, (countByMs.get(item.ms) ?? 0) + 1);
  }

  const duplicateUids: number[] = [];
  const dupSet = new Set<string>();
  const outOfRangeUids: number[] = [];

  for (const item of parsed) {
    if ((countByMs.get(item.ms) ?? 0) > 1) {
      duplicateUids.push(item.row.uid);
      dupSet.add(formatChapterTimestamp(item.secs));
      rowIssuesByUid[item.row.uid] = {
        kind: "duplicate",
        message: `Overlaps at ${formatChapterTimestamp(item.secs)}`,
      };
    } else if (hasKnownDuration && item.secs >= knownDur) {
      outOfRangeUids.push(item.row.uid);
      rowIssuesByUid[item.row.uid] = {
        kind: "out_of_range",
        message: `Past video end (${formatChapterTimestamp(knownDur)})`,
      };
    }
  }

  const sortedValid = [...parsed].sort((a, b) => a.ms - b.ms || a.draftIndex - b.draftIndex);
  const inRangeUnique: typeof sortedValid = [];
  const seenMs = new Set<number>();
  for (const item of sortedValid) {
    if (hasKnownDuration && item.secs >= knownDur) continue;
    if (seenMs.has(item.ms)) continue;
    seenMs.add(item.ms);
    inRangeUnique.push(item);
  }

  const maxParsedSecs =
    inRangeUnique.length > 0 ? inRangeUnique[inRangeUnique.length - 1].secs : 0;
  const timelineTotalSecs = hasKnownDuration
    ? knownDur
    : maxParsedSecs > 0
      ? maxParsedSecs * 1.15
      : 0;

  const spanDurationByUid: Record<number, number> = {};
  const spans: ChapterSpan[] = [];

  if (timelineTotalSecs > 0 && inRangeUnique.length > 0) {
    const minGap = timelineTotalSecs < 10 ? 0.1 : 0.5;
    for (let i = 0; i < inRangeUnique.length; i++) {
      const curr = inRangeUnique[i];
      const next = inRangeUnique[i + 1];
      const endSecs = next ? Math.max(curr.secs, next.secs) : timelineTotalSecs;
      const durationSecs = Math.max(0, endSecs - curr.secs);
      spanDurationByUid[curr.row.uid] = durationSecs;

      const prevSecs = i > 0 ? inRangeUnique[i - 1].secs : 0;
      const minAllowedSecs = i > 0 ? prevSecs + minGap : 0;
      const maxAllowedSecs = next
        ? Math.max(minAllowedSecs, next.secs - minGap)
        : Math.max(minAllowedSecs, timelineTotalSecs - minGap);

      const isDuplicate = (countByMs.get(curr.ms) ?? 0) > 1;
      spans.push({
        uid: curr.row.uid,
        draftIndex: curr.draftIndex,
        orderIndex: i,
        title: curr.row.title.trim() || `Chapter ${i + 1}`,
        startSecs: curr.secs,
        endSecs,
        durationSecs,
        leftPct: (curr.secs / timelineTotalSecs) * 100,
        widthPct: ((endSecs - curr.secs) / timelineTotalSecs) * 100,
        isDuplicate,
        minAllowedSecs,
        maxAllowedSecs,
      });
    }
  }

  const leadingGapSecs =
    inRangeUnique.length > 0 && inRangeUnique[0].secs > 0.05 ? inRangeUnique[0].secs : 0;

  return {
    spans,
    spanDurationByUid,
    rowIssuesByUid,
    invalidCount,
    duplicateUids,
    duplicateTimestamps: [...dupSet],
    outOfRangeUids,
    outOfOrder,
    leadingGapSecs,
    timelineTotalSecs,
    hasKnownDuration,
  };
}

export function roundTimelineSecs(secs: number, totalDurationSecs: number): number {
  const clamped = Math.max(0, secs);
  if (totalDurationSecs < 15) return Math.round(clamped * 10) / 10;
  if (totalDurationSecs < 60) return Math.round(clamped * 2) / 2;
  return Math.round(clamped);
}

export function generateEvenlySpacedChapters(
  totalDurationSecs: number,
  count: number,
): Array<{ timeText: string; title: string }> {
  const safeCount = Math.max(2, Math.min(24, Math.round(count)));
  if (!Number.isFinite(totalDurationSecs) || totalDurationSecs <= 0) return [];
  const step = totalDurationSecs / safeCount;
  const result: Array<{ timeText: string; title: string }> = [];
  let lastMs = -1;
  for (let i = 0; i < safeCount; i++) {
    let start = i === 0 ? 0 : i * step;
    if (totalDurationSecs >= 30 && step >= 2) {
      start = Math.round(start);
    } else {
      start = Math.round(start * 10) / 10;
    }
    const ms = Math.round(start * 1000);
    if (ms <= lastMs || start >= totalDurationSecs) continue;
    lastMs = ms;
    result.push({
      timeText: formatChapterTimestamp(start),
      title: `Chapter ${result.length + 1}`,
    });
  }
  return result;
}

export function generateChaptersFromClips(
  clips: Array<{ path: string; durationSecs: number }>,
): Array<{ timeText: string; title: string }> {
  let cursor = 0;
  const result: Array<{ timeText: string; title: string }> = [];
  let lastMs = -1;
  for (let i = 0; i < clips.length; i++) {
    const clip = clips[i];
    if (!Number.isFinite(clip.durationSecs) || clip.durationSecs <= 0) continue;
    const ms = Math.round(cursor * 1000);
    if (ms > lastMs) {
      lastMs = ms;
      const baseName = fileNameOf(clip.path).replace(/\.[^.\\/]+$/, "").trim();
      result.push({
        timeText: formatChapterTimestamp(cursor),
        title: baseName || `Clip ${result.length + 1}`,
      });
    }
    cursor += clip.durationSecs;
  }
  return result;
}
