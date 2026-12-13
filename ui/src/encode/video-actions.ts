import type { EncodeQueueRow } from '../encode-queue-types';

type VideoAction = EncodeQueueRow['actions'][number];

// Reserve the two trailing controls and gaps before admitting whole buttons.
// Priority controls which ones stay next to the file, not their visual order.
// An unrecognised future action is still reachable in More.
const widths: Record<string, number> = {
  'replace-orig': 80, resolve: 76, retry: 48, live: 48, show: 48, 'reveal-source': 28,
};
const priority = Object.keys(widths);
const gap = 4;
const icon = 28;

export function planVideoActions(row: Pick<EncodeQueueRow, 'actions' | 'overflowActions'>, columnWidth: number) {
  const remove = row.actions.find(a => a.id === 'remove');
  let room = Math.floor(columnWidth) - 16 - icon - (remove ? icon + gap : 0);
  const keep = new Set<string>();
  for (const id of priority) {
    const cost = widths[id] + gap;
    if (room >= cost && row.actions.some(action => action.id === id)) {
      room -= cost;
      keep.add(id);
    }
  }
  const inline: { action: VideoAction; width: number }[] = [];
  const overflow: VideoAction[] = [];
  for (const action of row.actions) {
    if (action.id === 'remove') continue;
    if (keep.has(action.id)) inline.push({ action, width: widths[action.id] });
    else overflow.push(action);
  }
  return { inline, overflow: overflow.concat(row.overflowActions ?? []), remove };
}
