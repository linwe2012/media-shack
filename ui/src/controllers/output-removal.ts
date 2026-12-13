import { chromeState, type ModalView } from "../chrome/chrome.svelte";
import type { AppContext } from "./context";

export interface OutputRemovalProgress {
  status: string;
  item: number;
  items: number;
  bytes_read: number;
  pass_read: number;
  pass_total: number | null;
}

export function removalPassPercent(p: OutputRemovalProgress): number | null {
  // This denominator belongs to the current hash pass, never the entire
  // operation. Sampling, source verification and output verification differ.
  return p.pass_total && p.pass_total > 0 && p.pass_read >= 0 && p.pass_read <= p.pass_total
    ? p.pass_read / p.pass_total * 100
    : null;
}

const pending = new Set<string>();
let nextRequest = 0;

export function newFileRequestId(): string {
  return Date.now() + "-" + (++nextRequest) + "-" + Math.random().toString(36).slice(2);
}

export async function withFileVerification<T>(
  ctx: Pick<AppContext, "event">,
  jobIds: string[],
  run: (requestId: string) => Promise<T>,
  { requestId = newFileRequestId(), modal = null, label = "Checking files" }:
    { requestId?: string; modal?: ModalView | null; label?: string } = {},
): Promise<T> {
  if (modal?.removalProgress || jobIds.some(id => pending.has(id))) {
    throw new Error("A file operation is already in progress for this selection.");
  }
  jobIds.forEach(id => pending.add(id));
  let active = true;
  let unlisten: (() => void) | undefined;
  const paint = (p: OutputRemovalProgress) => {
    if (modal) {
      if (chromeState.modal === modal) modal.removalProgress = p;
    } else {
      chromeState.fileVerifications[requestId] = { label, progress: p };
    }
  };
  try {
    paint({ status: "Preparing…", item: 0, items: jobIds.length, bytes_read: 0, pass_read: 0, pass_total: null });
    unlisten = await ctx.event.listen<[string, OutputRemovalProgress]>("output_removal_progress", ({ payload }) => {
      if (active && payload[0] === requestId) paint(payload[1]);
    });
    if (modal && chromeState.modal !== modal) throw new Error("That confirmation is no longer open.");
    return await run(requestId);
  } finally {
    active = false;
    jobIds.forEach(id => pending.delete(id));
    // Never let a detached listener turn a completed mutation into a retry.
    try { unlisten?.(); } catch { /* already detached */ }
    if (modal) modal.removalProgress = undefined;
    else delete chromeState.fileVerifications[requestId];
  }
}

export async function dequeueWithProgress(
  ctx: Pick<AppContext, "invoke" | "event" | "releaseActiveVideoHandles" | "closeModal">,
  jobIds: string[],
  deleteOutputs: boolean | null,
  hasConfirmation = true,
): Promise<number | null> {
  const modal = hasConfirmation ? chromeState.modal : null;
  if ((hasConfirmation && !modal) || modal?.removalProgress || jobIds.some(id => pending.has(id))) return null;
  const result = await withFileVerification(ctx, jobIds, async progressRequestId => {
    if (deleteOutputs !== null) await ctx.releaseActiveVideoHandles();
    if (modal && chromeState.modal !== modal) return null;
    const removed = await ctx.invoke<number>("dequeue_jobs", { jobIds, deleteOutputs, progressRequestId });
    if (!Number.isInteger(removed) || removed < 1) throw new Error("No jobs were removed. Refresh the queue and try again.");
    return removed;
  }, { modal, label: "Removing from queue" });
  if (result !== null && modal && chromeState.modal === modal) ctx.closeModal();
  return result;
}
