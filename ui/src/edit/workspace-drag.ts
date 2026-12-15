// Drag only opaque IDs within the app. Never export a local media path.
export type WorkspaceDrag = { kind: "jobs"; queueId: string; ids: string[] }
  | { kind: "clip"; queueId: string; path: string };
const mime = "application/x-media-shack-workspace";
let active: { token: string; data: WorkspaceDrag } | null = null;
export function beginDrag(e: DragEvent, data: WorkspaceDrag) {
  if (!e.dataTransfer) return;
  const token = crypto.randomUUID();
  e.dataTransfer.setData(mime, token);
  e.dataTransfer.effectAllowed = data.kind === "jobs" ? "copy" : "move";
  active = { token, data };
}
export function inspectDrag(e: DragEvent) {
  return e.dataTransfer?.types.includes(mime) ? active?.data ?? null : null;
}
export function endDrag() { active = null; }
export function takeDrag(e: DragEvent) {
  const drag = active;
  endDrag();
  return drag && e.dataTransfer?.getData(mime) === drag.token ? drag.data : null;
}
