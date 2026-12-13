/** CSS caps the panel to the same gutter and scrolls its contents. */
export function fitFilterPopover(
  anchor: { anchorLeft: number; anchorBottom: number },
  width: number, height: number, viewportWidth: number, viewportHeight: number,
) {
  const pad = 8;
  return {
    left: Math.max(pad, Math.min(viewportWidth - width - pad, anchor.anchorLeft - pad)),
    top: Math.max(pad, Math.min(viewportHeight - height - pad, anchor.anchorBottom + 6)),
  };
}
