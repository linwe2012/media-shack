import type { DuplicateGroup } from './library-view.svelte';

export interface DuplicateViewState {
  refreshing: boolean;
  groups: DuplicateGroup[];
  selectedGroupId: string | null;
  comparisonFrames: Record<string, string>;
  loadError: string | null;
}

export const duplicateView = $state<DuplicateViewState>({
  refreshing: false,
  groups: [],
  selectedGroupId: null,
  comparisonFrames: {},
  loadError: null,
});

export function setDuplicateGroups(groups: DuplicateGroup[], selectedGroupId: string | null): void {
  duplicateView.groups = groups;
  duplicateView.selectedGroupId = selectedGroupId;
  duplicateView.loadError = null;
}

export function setDuplicateLoadError(message: string): void {
  duplicateView.loadError = message;
}

export function setDuplicateFrame(fileKey: string, url: string): void {
  duplicateView.comparisonFrames[fileKey] = url;
}

export function clearDuplicateFrames(): void {
  duplicateView.comparisonFrames = {};
}
