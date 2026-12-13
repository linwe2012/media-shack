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
