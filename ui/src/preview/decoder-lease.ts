// Per-component ownership, including cleanup *before* asynchronous acquisition.
export function createDecoderLease(invoke: (command: string) => Promise<unknown>) {
  let closed = false;
  let held = false;
  function release() {
    if (!held) return;
    held = false;
    void invoke('release_persistent_comparison_decoder').catch(() => {});
  }
  return {
    async acquire() {
      if (closed) return false;
      await invoke('acquire_persistent_comparison_decoder');
      held = true;
      if (closed) release();
      return !closed;
    },
    close() {
      closed = true;
      release();
    },
  };
}
