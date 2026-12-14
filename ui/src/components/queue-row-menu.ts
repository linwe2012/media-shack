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
  if (document.activeElement === trigger) {
    node.querySelector<HTMLButtonElement>('button:not(:disabled)')?.focus({ preventScroll: true });
  }
}

export function navigateRowMenu(event: KeyboardEvent): void {
  if (!(event.target instanceof HTMLButtonElement)) return;
  const menu = event.target.closest('.qp-row-menu');
  if (!menu || !['ArrowUp', 'ArrowDown', 'Home', 'End'].includes(event.key)) return;
  const items = Array.from(menu.querySelectorAll<HTMLButtonElement>('button:not(:disabled)'));
  const step = event.key === 'ArrowUp' ? -1 : 1;
  const next = event.key === 'Home' ? 0 : event.key === 'End' ? items.length - 1
    : (items.indexOf(event.target) + items.length + step) % items.length;
  event.preventDefault();
  items[next]?.focus();
}
