type Point = { x: number; y: number };

export type ContextMenuPoint = Point & { invoker: HTMLElement };

export function contextMenuKey(event: KeyboardEvent): boolean {
  return event.key === 'ContextMenu' || (event.shiftKey && event.key === 'F10');
}

export function contextMenuPoint(event: MouseEvent | KeyboardEvent): ContextMenuPoint | null {
  if (!(event.currentTarget instanceof HTMLElement)) return null;
  const row = event.currentTarget;
  const focused = document.activeElement;
  const invoker = focused instanceof HTMLElement && row.contains(focused) ? focused : row;
  const keyboard = !(event instanceof MouseEvent) || (event.clientX === 0 && event.clientY === 0);
  const bounds = invoker.getBoundingClientRect();
  return { x: keyboard ? bounds.left + 8 : event.clientX, y: keyboard ? bounds.bottom : event.clientY, invoker };
}

export function restoreMenuFocus(invoker: HTMLElement | null | undefined): void {
  if (invoker?.isConnected) invoker.focus({ preventScroll: true });
}

function place(node: HTMLElement, point: Point, above: Point, pad: number): void {
  // offsetWidth/Height measure the laid-out, capped menu, not its opening animation.
  const { offsetWidth: width, offsetHeight: height } = node;
  const maxLeft = Math.max(pad, window.innerWidth - width - pad);
  const maxTop = Math.max(pad, window.innerHeight - height - pad);
  const x = point.x > maxLeft && above.x >= pad ? above.x : point.x;
  const y = point.y > maxTop && above.y >= pad ? above.y : point.y;
  node.style.left = `${Math.round(Math.min(maxLeft, Math.max(pad, x)))}px`;
  node.style.top = `${Math.round(Math.min(maxTop, Math.max(pad, y)))}px`;
}

export function positionElementAtPoint(node: HTMLElement, pt: Point, pad = 8): void {
  place(node, pt, { x: pt.x - node.offsetWidth, y: pt.y - node.offsetHeight }, pad);
}

export function positionElementBelowTrigger(node: HTMLElement, trigger: HTMLElement | null, pad = 8): void {
  if (!trigger) return;
  const rect = trigger.getBoundingClientRect();
  const x = rect.right - node.offsetWidth;
  place(node, { x, y: rect.bottom + 4 }, { x, y: rect.top - node.offsetHeight - 4 }, pad);
  if (document.activeElement === trigger) focusMenuItem(node, enabledItems(node)[0]);
}

function enabledItems(menu: HTMLElement): HTMLButtonElement[] {
  return Array.from(menu.querySelectorAll('button[role="menuitem"]:not(:disabled)'));
}

function focusMenuItem(menu: HTMLElement, item: HTMLButtonElement | undefined): void {
  if (!item) return;
  item.focus({ preventScroll: true });
  const viewport = menu.getBoundingClientRect(), bounds = item.getBoundingClientRect();
  if (bounds.top < viewport.top + menu.clientTop) {
    menu.scrollTop += bounds.top - viewport.top - menu.clientTop;
  } else if (bounds.bottom > viewport.top + menu.clientTop + menu.clientHeight) {
    menu.scrollTop += bounds.bottom - viewport.top - menu.clientTop - menu.clientHeight;
  }
}

export function navigateRowMenu(event: KeyboardEvent): void {
  if (!(event.target instanceof HTMLButtonElement)) return;
  const menu = event.target.closest<HTMLElement>('.qp-row-menu');
  if (!menu) return;
  const strip = event.target.closest('.ms-context-quick');
  const horizontal = event.key === 'ArrowLeft' || event.key === 'ArrowRight';
  if ((horizontal && !strip) || (!horizontal && !['ArrowUp', 'ArrowDown', 'Home', 'End'].includes(event.key))) return;
  const items = enabledItems(horizontal && strip instanceof HTMLElement ? strip : menu);
  if (!items.length) return;
  const step = event.key === 'ArrowUp' || event.key === 'ArrowLeft' ? -1 : 1;
  const next = event.key === 'Home' ? 0 : event.key === 'End' ? items.length - 1
    : (items.indexOf(event.target) + items.length + step) % items.length;
  event.preventDefault();
  event.stopPropagation();
  focusMenuItem(menu, items[next]);
}

type PopupParams = { point: ContextMenuPoint; dismiss: (restore: boolean) => void };

/** Mount above scroll/transform ancestors; only the popup itself scrolls. */
export function viewportContextMenu(node: HTMLElement, params: PopupParams) {
  document.body.append(node);
  let active = true;
  function position() { positionElementAtPoint(node, params.point); }
  function activate() {
    if (!active || !node.isConnected) return;
    position();
    node.scrollTop = 0;
    focusMenuItem(node, enabledItems(node)[0]);
  }
  const outside = (event: Event) => {
    if (event.target instanceof Node && !node.contains(event.target)) params.dismiss(false);
  };
  const keyboard = (event: KeyboardEvent) => {
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      params.dismiss(true);
    } else if (event.key === 'Tab') {
      // Return to the invoker before the browser advances to its next/previous
      // control, rather than tabbing through a detached overlay at body end.
      params.dismiss(true);
    } else {
      navigateRowMenu(event);
    }
  };
  // Size can change while a live queue row transitions (e.g. Running → Completed).
  const observer = new ResizeObserver(position);
  observer.observe(node);
  // A table switch/collapse may hide its anchor with no pointer event, and
  // portaling intentionally removes the popup from that hidden ancestor.
  const anchorVisibility = new IntersectionObserver(([entry]) => {
    if (entry?.target === params.point.invoker && !entry.isIntersecting) params.dismiss(false);
  });
  anchorVisibility.observe(params.point.invoker);
  position();
  queueMicrotask(activate);
  node.addEventListener('keydown', keyboard);
  window.addEventListener('pointerdown', outside, true);
  window.addEventListener('scroll', outside, true);
  window.addEventListener('resize', position);
  return {
    update(next: PopupParams) {
      const changed = next.point !== params.point;
      if (next.point.invoker !== params.point.invoker) {
        anchorVisibility.disconnect();
        anchorVisibility.observe(next.point.invoker);
      }
      params = next;
      if (changed) queueMicrotask(activate);
    },
    destroy() {
      active = false;
      observer.disconnect();
      anchorVisibility.disconnect();
      node.removeEventListener('keydown', keyboard);
      window.removeEventListener('pointerdown', outside, true);
      window.removeEventListener('scroll', outside, true);
      window.removeEventListener('resize', position);
      node.remove();
    },
  };
}
