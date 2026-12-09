const STORAGE_KEY = 'ms_preview_loop';

function readInitialLoop(): boolean {
  try {
    return localStorage.getItem(STORAGE_KEY) === 'true';
  } catch {
    return false;
  }
}

export const previewLoopState = $state({
  enabled: readInitialLoop(),
});

export function togglePreviewLoop(): void {
  const next = !previewLoopState.enabled;
  previewLoopState.enabled = next;
  try {
    localStorage.setItem(STORAGE_KEY, next ? 'true' : 'false');
  } catch {
    // Ignore storage errors in restricted environments
  }
}
