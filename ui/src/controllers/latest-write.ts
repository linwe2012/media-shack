// Serialize persistence per target without delaying optimistic UI. Only the
// newest request may publish an error or confirm the visible selection.
export function createLatestWrite() {
  const writes = new Map<string, Promise<unknown>>();
  return async (key: string, operation: () => Promise<unknown>) => {
    const prior = writes.get(key) ?? Promise.resolve();
    const current = prior.catch(() => {}).then(operation);
    writes.set(key, current);
    try {
      await current;
      return writes.get(key) === current;
    } catch (error) {
      if (writes.get(key) !== current) return false;
      throw error;
    } finally {
      if (writes.get(key) === current) writes.delete(key);
    }
  };
}

// A response begun before the final selection write cannot prove that even
// a matching tab is current (A→B→A). A removed tab needs a real fallback.
export function queueSnapshotDisposition(
  queueId: string,
  minSeq: number,
  startedSeq: number,
  snapshot: { active_queue_id: string; queues: { id: string }[] },
): "ready" | "defer" | "removed" {
  if (startedSeq < minSeq) return "defer";
  if (!snapshot.queues.some(q => q.id === queueId)) return "removed";
  return snapshot.active_queue_id === queueId ? "ready" : "defer";
}
