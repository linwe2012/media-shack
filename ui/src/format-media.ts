export function formatBytes(bytes: number | null | undefined) {
  if (bytes == null) return "—";
  if (bytes === 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = bytes;
  let unit = 0;
  while (value >= 1000 && unit < units.length - 1) {
    value /= 1000;
    unit++;
  }
  const decimals = value >= 100 ? 0 : value >= 10 ? 1 : 2;
  return `${value.toFixed(decimals)} ${units[unit]}`;
}

export function formatBytesBinary(bytes: number | null | undefined): string {
  if (bytes == null) return "—";
  if (bytes === 0) return "0 B";
  const units = ["B", "KiB", "MiB", "GiB", "TiB"];
  let amount = bytes;
  let unit = 0;
  while (amount >= 1024 && unit < units.length - 1) {
    amount /= 1024;
    unit += 1;
  }
  return `${amount.toFixed(unit === 0 ? 0 : amount >= 100 ? 1 : 2)} ${units[unit]}`;
}

export function formatDuration(seconds: number | null | undefined) {
  if (!seconds || !Number.isFinite(seconds)) return "0:00";
  const hours = Math.floor(seconds / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  const remainder = Math.floor(seconds % 60);
  const pad = (value: number) => String(value).padStart(2, "0");
  return hours > 0 ? `${hours}:${pad(minutes)}:${pad(remainder)}` : `${minutes}:${pad(remainder)}`;
}

export function formatDurationOrDash(seconds: number | null | undefined): string {
  if (seconds == null || !Number.isFinite(seconds) || seconds === 0) return "—";
  return formatDuration(seconds);
}

/**
 * Compute active-encoding progress percentage clamped to `[0, 99]`.
 * Never returns 100% while encoding is still running (muxing, flushing,
 * verification, or container duration drift can cause `out_time_secs >= duration_secs`
 * before the file is actually finished).
 */
export function encodingProgressPct(
  outTimeSecs: number | null | undefined,
  durationSecs: number | null | undefined,
): number {
  if (
    durationSecs == null ||
    !Number.isFinite(durationSecs) ||
    durationSecs <= 0 ||
    outTimeSecs == null ||
    !Number.isFinite(outTimeSecs) ||
    outTimeSecs <= 0
  ) {
    return 0;
  }
  return Math.min(99, Math.max(0, (outTimeSecs / durationSecs) * 100));
}
