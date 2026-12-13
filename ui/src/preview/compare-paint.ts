/** Bound CPU readback to 12.5 Hz during playback. A paused frame is
 * rendered once per invalidation, not once per animation tick. */
export function createComparisonPainter(
  draw: () => void,
  request: (fn: FrameRequestCallback) => number = fn => requestAnimationFrame(fn),
  cancel: (id: number) => void = id => cancelAnimationFrame(id),
) {
  let frame: number | null = null;
  let lastPaint = -Infinity;
  let playing = false;
  function invalidate() {
    if (frame === null) frame = request(tick);
  }
  function tick(now: number) {
    frame = null;
    if (now - lastPaint < 80) {
      invalidate();
      return;
    }
    lastPaint = now;
    draw();
    if (playing) invalidate();
  }
  return {
    invalidate,
    start(continuous: boolean) {
      playing = continuous;
      invalidate();
    },
    stop() {
      playing = false;
      if (frame !== null) cancel(frame);
      frame = null;
    },
  };
}

/** Observe presentation, not the monitor refresh rate. In older WebViews a
 * decoded-frame counter is preferable to a clock which advances on stalls. */
export function watchComparisonFrames(videos: HTMLVideoElement[], invalidate: () => void) {
  let active = true;
  if (videos.every(v => typeof v.requestVideoFrameCallback === "function"
    && typeof v.cancelVideoFrameCallback === "function")) {
    const tickets = videos.map((video, index) => {
      const next = () => {
        if (!active) return;
        tickets[index] = video.requestVideoFrameCallback(next);
        invalidate();
      };
      return video.requestVideoFrameCallback(next);
    });
    return () => {
      active = false;
      videos.forEach((video, i) => video.cancelVideoFrameCallback(tickets[i]));
    };
  }
  const mark = (v: HTMLVideoElement) =>
    v.getVideoPlaybackQuality?.().totalVideoFrames
      || (v as HTMLVideoElement & { webkitDecodedFrameCount?: number }).webkitDecodedFrameCount
      || v.currentTime;
  const previous = videos.map(mark);
  let last = -Infinity;
  const check = (now: number) => {
    if (!active) return;
    if (now - last >= 80) {
      last = now;
      let changed = false;
      for (let i = 0; i < videos.length; i++) {
        const current = mark(videos[i]);
        changed ||= previous[i] !== current;
        previous[i] = current;
      }
      if (changed) invalidate();
    }
    ticket = requestAnimationFrame(check);
  };
  let ticket = requestAnimationFrame(check);
  return () => {
    active = false;
    cancelAnimationFrame(ticket);
  };
}
