import type { EncodeQueueRow } from '../encode-queue-types';
import type { QueuePageAction } from '../queue-page-types';

// Priority controls what stays next to a file, not the visual order. An
// unfamiliar future command remains available in the row's More menu.
const widths: Record<string, number> = {
  stop: 44, 'suspend-encode': 56, 'resume-encode': 56,
  'jump-replaced': 100, 'replace-orig': 80, resolve: 76, retry: 48, requeue: 76,
  live: 48, show: 48, 'reveal-source': 28, remove: 68,
};
const priority = Object.keys(widths);
const gap = 4;
const icon = 28;

function fitActions<T extends { id: string }>(actions: T[], columnWidth: number, pinRemove: boolean) {
  const remove = pinRemove ? actions.find(a => a.id === 'remove') : undefined;
  // Allow 8px at each edge and reserve More before admitting whole buttons.
  let room = Math.floor(columnWidth) - 16 - icon - (remove ? icon + gap : 0);
  const keep = new Map<T, number>();
  for (const id of priority) {
    const cost = widths[id] + gap;
    if (room < cost) continue;
    const a = actions.find(a => a.id === id || (id === 'jump-replaced' && a.id.startsWith('jump-replaced:')));
    if (!a || a === remove) continue;
    room -= cost;
    keep.set(a, widths[id]);
  }
  const inline: { action: T; width: number }[] = [];
  const overflow: T[] = [];
  for (const action of actions) {
    if (action === remove) continue;
    const width = keep.get(action);
    if (width) inline.push({ action, width });
    else overflow.push(action);
  }
  return { inline, overflow, remove };
}

export function planVideoActions(row: Pick<EncodeQueueRow, 'actions' | 'overflowActions'>, columnWidth: number) {
  const plan = fitActions(row.actions, columnWidth, true);
  plan.overflow.push(...(row.overflowActions ?? []));
  return plan;
}

// QueueRowActionMenu already exposes every action, including the ones that
// do not fit alongside the menu trigger.
export function queueInlineActions(actions: QueuePageAction[], columnWidth: number) {
  return fitActions(actions, columnWidth, false).inline;
}
