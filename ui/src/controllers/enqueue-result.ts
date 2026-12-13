import type { StartQueueResponse } from "../file-commands";
import type { AppContext } from "./context";
import { chromeState, showToast } from "../chrome/chrome.svelte";

export function reportEnqueue(ctx: AppContext, result: StartQueueResponse) {
  for (const id of result.accepted_input_ids) {
    ctx.checkedJobIds.delete(id);
    ctx.queueCheckedIds.delete(id);
  }
  const count = result.accepted_input_ids.length;
  const skipped = result.skipped_input_ids.length;
  if (skipped) {
    showToast("Queued " + count + ", skipped " + skipped + ". " + result.skipped_errors[0], "warn");
  } else if (result.started && count) {
    showToast("Queued " + count + (count === 1 ? " video." : " videos."), "success");
  } else {
    showToast("No new jobs were queued.", "warn");
  }
}

// The scheduler serializes these file-sensitive mutations. Reject re-entry
// while preparing rather than queue a second click behind the first one.
export async function withQueueLaunch(label: string, run: () => Promise<void>) {
  if (chromeState.queueLaunch) return;
  chromeState.queueLaunch = label;
  try {
    await run();
  } catch (error) {
    showToast(String(error), "warn");
  } finally {
    chromeState.queueLaunch = null;
  }
}
