// Media Shack has one live preview worker. Close the old session before opening a new one.
let pending: Promise<void> = Promise.resolve();

export function runLivePreviewCommand<T>(command: string, args?: Record<string, unknown>) {
  const run = pending.then(() => window.__TAURI__.core.invoke<T>(command, args));
  pending = run.then(() => {}, () => {});
  return run;
}
