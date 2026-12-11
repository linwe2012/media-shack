export function positionElementAtPoint(
  node: HTMLElement,
  pt: { x: number; y: number },
  pad = 8,
): void {
  const menuRect = node.getBoundingClientRect();
  let left = pt.x;
  if (left + menuRect.width > window.innerWidth - pad) {
    left = Math.max(pad, window.innerWidth - menuRect.width - pad);
  }
  let top = pt.y;
  if (top + menuRect.height > window.innerHeight - pad) {
    top = Math.max(pad, window.innerHeight - menuRect.height - pad);
  }
  node.style.left = `${Math.round(left)}px`;
  node.style.top = `${Math.round(top)}px`;
}

export function positionElementBelowTrigger(
  node: HTMLElement,
  trigger: HTMLElement | null,
  pad = 8,
): void {
  if (!trigger) return;
  const rect = trigger.getBoundingClientRect();
  const menuRect = node.getBoundingClientRect();
  let left = rect.right - menuRect.width;
  if (left < pad) left = pad;
  if (left + menuRect.width > window.innerWidth - pad) {
    left = Math.max(pad, window.innerWidth - menuRect.width - pad);
  }
  let top = rect.bottom + 4;
  if (top + menuRect.height > window.innerHeight - pad && rect.top - menuRect.height - 4 >= pad) {
    top = rect.top - menuRect.height - 4;
  } else if (top + menuRect.height > window.innerHeight - pad) {
    top = Math.max(pad, window.innerHeight - menuRect.height - pad);
  }
  node.style.left = `${Math.round(left)}px`;
  node.style.top = `${Math.round(top)}px`;
}
