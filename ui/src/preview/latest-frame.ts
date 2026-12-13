interface FrameWork<T> {
  key: string | undefined;
  load: () => Promise<T>;
  promise: Promise<T | undefined>;
  resolve: (value: T | undefined) => void;
  reject: (reason: unknown) => void;
}

/**
 * The decoder cannot safely abort an in-flight read. Run at most one, keep
 * only the newest distinct request, and discard queued work on session reset.
 * Callers retain their generation check for work already sent to the backend.
 */
export function createLatestFrameRequest<T>() {
  let current: FrameWork<T> | undefined;
  let queued: FrameWork<T> | undefined;
  let scheduled = false;

  const drain = async () => {
    scheduled = false;
    if (current || !queued) return;
    current = queued;
    queued = undefined;
    try {
      current.resolve(await current.load());
    } catch (reason) {
      current.reject(reason);
    } finally {
      current = undefined;
      if (queued) void drain();
    }
  };

  return {
    request(key: string, load: () => Promise<T>): Promise<T | undefined> {
      if (queued?.key === key) return queued.promise;
      queued?.resolve(undefined);
      queued = undefined;
      if (current?.key === key) return current.promise;
      let resolve: FrameWork<T>["resolve"];
      let reject: FrameWork<T>["reject"];
      const promise = new Promise<T | undefined>((ok, fail) => { resolve = ok; reject = fail; });
      queued = { key, load, promise, resolve: resolve!, reject: reject! };
      if (!current && !scheduled) {
        scheduled = true;
        queueMicrotask(drain);
      }
      return promise;
    },
    reset() {
      queued?.resolve(undefined);
      queued = undefined;
      if (current) {
        current.resolve(undefined);
        // Never adopt the previous session's response for an identical seek.
        current.key = undefined;
      }
    },
  };
}
