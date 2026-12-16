export type TolerantDecodeSafety = "likely_safe" | "caution" | "unlikely_to_help";

export interface TolerantDecodeAdvice {
  safety: TolerantDecodeSafety;
  headline: string;
  reason: string;
}

function parseLastTimestampSecs(text: string): number | null {
  let last: number | null = null;
  const re = /time=(\d{2}):(\d{2}):(\d{2}(?:\.\d+)?)/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(text)) !== null) {
    const h = Number(m[1]);
    const min = Number(m[2]);
    const sec = Number(m[3]);
    if (Number.isFinite(h) && Number.isFinite(min) && Number.isFinite(sec)) {
      last = h * 3600 + min * 60 + sec;
    }
  }
  return last;
}

function isDecodeErrorLine(lineLower: string): boolean {
  return (
    lineLower.includes("invalid nal unit") ||
    lineLower.includes("error splitting the input into nal units") ||
    lineLower.includes("missing picture in access unit") ||
    lineLower.includes("invalid data found when processing input") ||
    lineLower.includes("error while decoding stream") ||
    lineLower.includes("error submitting packet to decoder") ||
    lineLower.includes("error processing packet in decoder") ||
    lineLower.includes("corrupt decoded frame") ||
    lineLower.includes("packet corrupt") ||
    lineLower.includes("decode_slice_header error") ||
    lineLower.includes("concealing ") ||
    lineLower.includes("cabac decode")
  );
}

/**
 * Inspects FFmpeg error/diagnostic logs to estimate whether retrying with
 * tolerant decoding (omitting `-xerror`, adding `-err_detect ignore_err
 * -fflags +discardcorrupt+genpts`) is likely safe, risky, or unlikely to help.
 */
export function assessTolerantDecodeFromLogs(
  errorMessage: string | null | undefined,
  diagnostics: string | null | undefined,
  command: string | null | undefined,
  durationSecs?: number | null,
): TolerantDecodeAdvice | null {
  const combined = [errorMessage || "", diagnostics || ""].join("\n").trim();
  if (!combined) return null;

  const lower = combined.toLowerCase();
  const cmdLower = (command || "").toLowerCase();
  const usedXerror = cmdLower.includes("-xerror") || lower.includes("terminating thread with return code");

  const hasLeadingNalOrPacketError =
    lower.includes("invalid nal unit") ||
    lower.includes("error splitting the input into nal units") ||
    lower.includes("missing picture in access unit");
  const hasAnyDecodeError =
    hasLeadingNalOrPacketError ||
    lower.includes("invalid data found when processing input") ||
    lower.includes("error while decoding stream") ||
    lower.includes("error submitting packet to decoder") ||
    lower.includes("error processing packet in decoder") ||
    lower.includes("corrupt decoded frame") ||
    lower.includes("packet corrupt") ||
    lower.includes("decode_slice_header error") ||
    lower.includes("concealing ");

  const hasNonDecodeHardError =
    lower.includes("no space left on device") ||
    lower.includes("permission denied") ||
    lower.includes("unknown encoder") ||
    lower.includes("invalid pixel format") ||
    lower.includes("unsupported pixel format") ||
    lower.includes("not divisible by 2") ||
    lower.includes("could not find tag for codec") ||
    lower.includes("muxer does not support") ||
    lower.includes("cannot allocate memory") ||
    lower.includes("out of memory") ||
    lower.includes("no such file or directory");

  if (hasNonDecodeHardError && !hasAnyDecodeError) {
    return {
      safety: "unlikely_to_help",
      headline: "Tolerant decode unlikely to help",
      reason: "Failure looks like an encoder, container, disk, or file-access error rather than a corrupt input packet.",
    };
  }

  // Case 1: Frame-0 abort before encoder opens due to corrupt leading NAL/packets while valid stream was probed.
  const frameZeroAbort =
    lower.includes("could not open encoder before eof") ||
    lower.includes("nothing was written into output file") ||
    /frame=\s*0\b/.test(lower);
  const probedValidVideo =
    (lower.includes("input #0") && lower.includes("stream #0:")) ||
    lower.includes("missing reference picture") ||
    lower.includes("duration:");

  if (frameZeroAbort && hasAnyDecodeError && probedValidVideo) {
    return {
      safety: "likely_safe",
      headline: "Likely safe to retry tolerant",
      reason: hasLeadingNalOrPacketError
        ? "Strict -xerror aborted at frame 0 on corrupt leading NAL packets before encoding started, while FFmpeg still probed valid video afterward. Tolerant decode skips the damaged start (typically <1–2s)."
        : "Strict -xerror aborted at frame 0 on a corrupt leading packet while FFmpeg still probed a valid stream afterward. Tolerant decode skips the damaged opening packets.",
    };
  }

  // Case 2: Non-strict container/timestamp quirks without widespread bitstream corruption.
  const hasTimestampQuirk =
    lower.includes("non-monotonous dts") ||
    lower.includes("dts out of order") ||
    lower.includes("invalid dts") ||
    lower.includes("invalid pts") ||
    lower.includes("moov atom");
  if (hasTimestampQuirk && !hasAnyDecodeError) {
    return {
      safety: "likely_safe",
      headline: "Likely safe to retry tolerant",
      reason: "Strict -xerror stopped on container/timestamp quirks rather than unreadable video frames. Tolerant decode ignores strict error flags and regenerates timestamps (+genpts).",
    };
  }

  // Case 3: Failure near EOF (truncated final GOP).
  const lastTs = parseLastTimestampSecs(combined);
  if (
    lastTs !== null &&
    typeof durationSecs === "number" &&
    durationSecs > 10 &&
    (durationSecs - lastTs <= 5 || lastTs / durationSecs >= 0.98) &&
    (hasAnyDecodeError || lower.includes("end of file") || lower.includes("truncated"))
  ) {
    return {
      safety: "likely_safe",
      headline: "Likely safe to retry tolerant",
      reason: "Strict -xerror failed near the very end of the file (likely a truncated final GOP at EOF). Tolerant decode preserves the video and only trims the damaged tail.",
    };
  }

  // Case 4: Count decode errors after encoding started ("Press [q] to stop").
  if (hasAnyDecodeError) {
    const startIdx = lower.indexOf("press [q] to stop");
    const encodePortion = startIdx >= 0 ? lower.slice(startIdx) : lower;
    const lines = encodePortion.split("\n");
    let decodeErrorCount = 0;
    let hasVideoDecErr = false;
    let hasAudioDecErr = false;
    for (const line of lines) {
      if (isDecodeErrorLine(line)) {
        decodeErrorCount += 1;
        if (/\[(h264|hevc|vp9|av1|mpeg2video|mpeg4|vc1|dec:h264|dec:hevc|vist#)/.test(line)) {
          hasVideoDecErr = true;
        }
        if (/\[(aac|mp3|ac3|eac3|opus|flac|vorbis|dts|aist#)/.test(line)) {
          hasAudioDecErr = true;
        }
      }
    }

    if (hasAudioDecErr && !hasVideoDecErr) {
      return {
        safety: "likely_safe",
        headline: "Likely safe to retry tolerant",
        reason: "Strict -xerror aborted on an isolated audio packet decode error. Tolerant decode skips the damaged audio frame(s); spot-check A/V sync after encoding.",
      };
    }

    if (decodeErrorCount <= 5) {
      return {
        safety: "likely_safe",
        headline: "Likely safe to retry tolerant",
        reason: usedXerror
          ? "Strict -xerror stopped immediately on an isolated corrupt packet. Tolerant decode skips damaged packet(s) and continues — spot-check duration and A/V sync before replacing."
          : "Only isolated packet decode errors were logged. Tolerant decode skips damaged packet(s) — spot-check duration and A/V sync before replacing.",
      };
    }

    return {
      safety: "caution",
      headline: "Tolerant decode may drop segments",
      reason: `Logged ${decodeErrorCount} packet decode errors during encoding. Tolerant decode may recover the file, but could skip noticeable segments or shift A/V sync — inspect the output before replacing.`,
    };
  }

  return null;
}
