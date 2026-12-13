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
