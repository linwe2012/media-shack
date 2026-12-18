import type {
  JobDecision,
  JobProgressEvent,
  JobRecord,
  OutputConfig,
  QueueTab,
} from "../app-domain";
import { isWorkspaceMode, type WorkspaceMode } from "../chrome/modes";
import { encodingProgressPct, formatBytes as fmtBytes, formatDuration as fmtDuration } from "../format-media";

export function defaultOutputConfig(): OutputConfig {
  return {
    mode: "template_folder",
    replace_behavior: "auto_delete_original",
    path_template: null,
    regex_find: null,
    regex_replace: null,
    early_abort_enabled: false,
    early_abort_check_pct: 10,
    early_abort_min_savings_pct: 10,
  };
}

export function isPublishRecoverableJob(j: JobRecord | null | undefined): boolean {
  if (!j || j.status === "canceled") return false;
  return Boolean(j.staged_path || j.error_stage === "publishing" || j.error_stage === "confirm_replace");
}

export function knownJobOutputBytes(j: JobRecord | null | undefined): number {
  return Number(j?.output_bytes || j?.staged_bytes || 0);
}

export function errorGroupKey(j: JobRecord | null | undefined): string {
  if (!j) return "";
  return `${j.error_stage || j.status || ""}::${(j.error_message || "").trim()}`;
}

export function isJobDecision(value: string | null): value is JobDecision {
  return (
    value === "unreviewed" ||
    value === "protected" ||
    value === "compress_balanced" ||
    value === "compress_compact" ||
    value === "repair"
  );
}

export function escapeHtml(s: unknown): string {
  return String(s ?? "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

export function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

export function toByteArray(value: unknown): Uint8Array<ArrayBuffer> {
  if (value instanceof Uint8Array) {
    return Uint8Array.from(value);
  }
  if (Array.isArray(value)) {
    return Uint8Array.from(value.map((item) => Number(item) || 0));
  }
  return new Uint8Array(0);
}

export function fmtSizeChange(inp: number, out: number): string {
  if (!inp || !out) return "—";
  const pct = (1 - out / inp) * 100;
  return `${pct >= 0 ? "-" : "+"}${Math.abs(pct).toFixed(0)}%`;
}

export function fmtRatio(inp: number, out: number): string {
  if (!inp || !out) return "—";
  return `${(inp / out).toFixed(2)}:1 (${fmtSizeChange(inp, out)})`;
}

export function fmtEncodeTime(job: JobRecord): string {
    const secs = job.encode_elapsed_secs;
    if (secs === null || secs === undefined || !Number.isFinite(secs) || secs < 0) return "";
    return secs < 60 ? `${secs.toFixed(1)}s` : fmtDuration(secs);
}

export function jobFileName(j: JobRecord): string {
  const parts = (j.source_path || "").split(/[\\/]/);
  return parts[parts.length - 1] || j.source_path;
}

export function jobVideoInfo(j: JobRecord) {
  const isPendingStats = !j.probe && !j.error_message && !j.source_path?.startsWith("mock://") && (
    j.status_reason === "Computing media stats…" ||
    ["listed", "ready", "queued", "probing"].includes(j.status)
  );
  const v = j.probe?.streams?.find((s) => s.codec_type === "video" && !s.disposition?.attached_pic);
  const dur = j.probe?.format?.duration_secs || 0;
  const br = j.probe?.format?.bit_rate || v?.bit_rate || (dur > 0 ? Math.round((j.input_bytes * 8) / dur) : 0);
  const mbps = br > 0 ? +(br / 1_000_000).toFixed(1) : 0;
  const codec = v?.codec_name ? v.codec_name.toUpperCase() : (isPendingStats ? "STATS…" : "VIDEO");
  const res = v?.width && v?.height ? `${v.width}×${v.height}` : (isPendingStats ? "Computing stats…" : "—");
  return {
    v,
    codec,
    res,
    width: v?.width || 0,
    height: v?.height || 0,
    dur,
    br,
    mbps,
    isPendingStats,
  };
}

export function isImagePath(p: string): boolean {
  return /\.(jpe?g|png|webp|gif|bmp|tiff?|heic|heif|avif)$/i.test(p || "");
}

export function activeMode(q: QueueTab | null | undefined): WorkspaceMode {
  const raw = (q?.tab_type || "encode").toLowerCase();
  if (raw === "dedupe") return "organize";
  if (raw === "transcode") return "encode";
  return isWorkspaceMode(raw) ? raw : "encode";
}

export function isModernCodec(codecUpper: string): boolean {
  return ["HEVC", "H265", "AV1"].includes((codecUpper || "").toUpperCase());
}

export function isQueuedJob(j: JobRecord | null | undefined): boolean {
  if (!j) return false;
  if (["queued", "probing", "ready", "encoding", "verifying", "publishing", "completed", "below_savings_target", "failed", "interrupted"].includes(j.status)) {
    return true;
  }
  if (j.status === "canceled" && j.status_reason !== "Not selected") return true;
  if (j.status === "needs_attention" && (["encoding", "verifying", "publishing", "confirm_replace"].includes(j.error_stage || "") || Boolean(j.staged_path))) {
    return true;
  }
  return false;
}

export function isEncodeSelectableJob(j: JobRecord | null | undefined): boolean {
  return Boolean(j);
}

export function canonicalCodecLabel(j: JobRecord): string {
  const raw = String(jobVideoInfo(j).codec || "").toUpperCase();
  if (!raw || raw === "?" || raw === "VIDEO" || raw === "STATS…" || raw === "—") return "";
  if (raw === "H264" || raw === "AVC" || raw === "AVC1") return "H.264";
  if (raw === "HEVC" || raw === "H265" || raw === "HVC1" || raw === "HEV1") return "HEVC";
  if (raw === "AV1" || raw === "AV01") return "AV1";
  if (["PRORES", "APCH", "APCN", "APCS", "APCO", "AP4H", "AP4X"].includes(raw)) return "ProRes";
  if (raw === "VP9" || raw === "VP8") return raw;
  return raw;
}

export function opSym(op: string): string {
  return op === "lt" ? "<" : "≥";
}

export function formatResFilterLabel(op: string, h: number): string {
  if (!h || h <= 0) return "Any";
  const names: Record<number, string> = { 2160: "4K (2160p)", 1440: "1440p", 1080: "1080p", 720: "720p", 480: "480p" };
  return `${opSym(op)} ${names[h] || `${h}p`}`;
}

export function formatDurFilterLabel(op: string, secs: number): string {
  if (!secs || secs <= 0) return "Any";
  let txt: string;
  if (secs >= 3600 && secs % 60 === 0) txt = `${+(secs / 3600).toFixed(2)}h`;
  else if (secs >= 60) txt = `${+(secs / 60).toFixed(1)}m`;
  else txt = `${+Number(secs).toFixed(1)}s`;
  return `${opSym(op)} ${txt}`;
}

export function formatMinSizeLabel(minMb: number, op = "ge"): string {
  if (!minMb || minMb <= 0) return "Any Size";
  if (minMb >= 1024) {
    const gb = +(minMb / 1024).toFixed(2);
    return `${opSym(op)} ${gb} GB`;
  }
  const mb = +Number(minMb).toFixed(1);
  return `${opSym(op)} ${mb} MB`;
}

export function formatBitrateFilterLabel(op: string, mbps: number): string {
  if (!mbps || mbps <= 0) return "Any";
  return `${opSym(op)} ${+Number(mbps).toFixed(1)} Mbps`;
}

export function fmtBitrateVal(mbps: number): string {
  if (!Number.isFinite(mbps) || mbps <= 0) return "—";
  if (mbps >= 100) return `${mbps.toFixed(0)} Mbps`;
  if (mbps >= 10) return `${mbps.toFixed(1)} Mbps`;
  return `${mbps.toFixed(2)} Mbps`;
}

export function jobInputBitrateMbps(job: JobRecord): number | null {
  const v = job.probe?.streams?.find((s) => s.codec_type === "video");
  const br = job.probe?.format?.bit_rate || v?.bit_rate || 0;
  if (br > 0) return br / 1_000_000;
  const dur = job.probe?.format?.duration_secs || 0;
  if (dur > 0 && job.input_bytes > 0) return (job.input_bytes * 8) / dur / 1_000_000;
  return null;
}

export function imageMimeFromPath(p: string | null | undefined): string {
  const ext = (p || "").split(".").pop()?.toLowerCase() || "";
  if (ext === "png") return "image/png";
  if (ext === "webp") return "image/webp";
  if (ext === "gif") return "image/gif";
  if (ext === "bmp") return "image/bmp";
  return "image/jpeg";
}

export function previewProtoBase(): string {
  return navigator.userAgent.includes("Windows") ? "http://preview.localhost" : "preview://localhost";
}

export function jobMediaStreamUrl(jobId: string): string {
  return `${previewProtoBase()}/job/${encodeURIComponent(jobId)}`;
}

export function previewCacheStreamUrl(relPath: string): string {
  const encoded = relPath.split("/").map((seg) => encodeURIComponent(seg)).join("/");
  return `${previewProtoBase()}/${encoded}`;
}

export function statusLabel(st: string): string {
  return ({
    listed: "Ready",
    queued: "In Queue",
    probing: "Probing",
    ready: "In Queue",
    needs_attention: "Needs Review",
    encoding: "Encoding",
    verifying: "Verifying",
    publishing: "Publishing",
    completed: "Done",
    below_savings_target: "Kept Original",
    failed: "Failed",
    canceled: "Canceled",
    interrupted: "Interrupted",
  } as Record<string, string>)[st] || st;
}

export function statusBadgeClass(st: string): string {
  if (st === "completed") return "badge-ok";
  if (["queued", "ready"].includes(st)) return "badge-neutral";
  if (["probing", "encoding", "verifying", "publishing"].includes(st)) return "badge-active";
  if (st === "failed") return "badge-err";
  if (["needs_attention", "interrupted", "below_savings_target"].includes(st)) return "badge-warn";
  return "";
}

export function formatExtractSpeed(rate: number): string {
  if (!Number.isFinite(rate) || rate <= 0) return "";
  if (rate >= 10) return `${rate.toFixed(0)}/s`;
  return `${rate.toFixed(1)}/s`;
}

export function formatExtractEta(secs: number): string {
  if (!Number.isFinite(secs) || secs <= 0) return "";
  const rounded = Math.max(1, Math.round(secs));
  if (rounded < 60) return `ETA ${rounded}s`;
  const mins = Math.floor(rounded / 60);
  const rem = rounded % 60;
  if (mins < 60) return `ETA ${mins}m ${rem}s`;
  const hrs = Math.floor(mins / 60);
  return `ETA ${hrs}h ${mins % 60}m`;
}

export function isOneOf<const T extends readonly string[]>(value: unknown, choices: T): value is T[number] {
  return typeof value === "string" && (choices as readonly string[]).includes(value);
}

export function buildProgressSummary(prog: JobProgressEvent, forQueueTable: boolean): { percent: number; summary: string } {
  const pct = encodingProgressPct(prog.out_time_secs, prog.duration_secs);
  const parts = [`${pct.toFixed(1)}%`];
  if (prog.speed) parts.push(`${prog.speed.toFixed(2)}x`);
  if (!forQueueTable) {
    const ratio = prog.est_final_ratio && prog.est_final_ratio > 0 ? prog.est_final_ratio : null;
    const savedPct = ratio ? Math.round((1 - 1 / ratio) * 100) : 0;
    parts.push(prog.bytes_written > 0 ? fmtBytes(prog.bytes_written) : "0 B");
    if (ratio) parts.push(`${ratio.toFixed(2)}:1 (${savedPct >= 0 ? `-${savedPct}%` : `+${Math.abs(savedPct)}%`})`);
  }
  parts.push(`ETA ${prog.eta_secs ? fmtDuration(prog.eta_secs) : "—"}`);
  return { percent: pct, summary: parts.join(" · ") };
}

export function isJobOutputLargerThanOriginal(job: JobRecord | null | undefined): boolean {
  if (!job) return false;
  const outBytes = knownJobOutputBytes(job);
  return outBytes > 0 && job.input_bytes > 0 && outBytes > job.input_bytes;
}

export function getReplaceInFlightState(
  job: Pick<JobRecord, "id" | "source_path">,
  replacingJobIds: readonly string[],
  replacingSourcePaths: readonly string[],
): { selfReplacing: boolean; siblingReplacing: boolean; anyReplacing: boolean } {
  const srcKey = (job.source_path || "").trim();
  const selfReplacing = replacingJobIds.includes(job.id);
  const siblingReplacing = Boolean(srcKey && replacingSourcePaths.includes(srcKey) && !selfReplacing);
  return {
    selfReplacing,
    siblingReplacing,
    anyReplacing: selfReplacing || siblingReplacing,
  };
}

export function jobHasDeletableOutput(job: JobRecord | null | undefined): boolean {
  if (!job) return false;
  const hasSeparateCompleted = job.status === "completed"
    && job.cleanup_outcome !== "trashed"
    && Boolean(job.destination_path)
    && job.destination_path !== job.source_path;
  const hasPreservedPartial = Boolean(job.staged_path && job.staged_path.trim().length > 0);
  return hasSeparateCompleted || hasPreservedPartial;
}

export function deletableOutputBytes(job: JobRecord | null | undefined): number {
  if (!job) return 0;
  if (job.staged_path && job.staged_path.trim().length > 0) return Number(job.staged_bytes || 0);
  return knownJobOutputBytes(job);
}

export function jobContentDuplicateKey(job: JobRecord | null | undefined): string | null {
  const fp = job?.source_fingerprint;
  if (!fp) return null;
  const full = fp.full_blake3?.trim();
  if (full) return `b3:${full}`;
  const head = fp.head_hash?.trim();
  if (fp.size_bytes > 0 && head) return `hd:${fp.size_bytes}:${head}`;
  return null;
}

export function computeDuplicateContentCounts(jobs: JobRecord[]): Map<string, number> {
  const pathsByKey = new Map<string, Set<string>>();
  for (const job of jobs) {
    const key = jobContentDuplicateKey(job);
    const sp = (job.source_path || "").trim().toLowerCase();
    if (!key || !sp) continue;
    let paths = pathsByKey.get(key);
    if (!paths) {
      paths = new Set<string>();
      pathsByKey.set(key, paths);
    }
    paths.add(sp);
  }
  const counts = new Map<string, number>();
  for (const job of jobs) {
    const key = jobContentDuplicateKey(job);
    if (!key) continue;
    const distinctPaths = pathsByKey.get(key)?.size ?? 0;
    if (distinctPaths >= 2) {
      counts.set(job.id, distinctPaths);
    }
  }
  return counts;
}

export function reusedEncodeSource(job: JobRecord | null | undefined): string | null {
  const reason = job?.status_reason?.trim();
  if (!reason) return null;
  const prefix = "Reused encode from ";
  if (reason.startsWith(prefix)) {
    const src = reason.slice(prefix.length).trim();
    return src || "duplicate";
  }
  return null;
}
