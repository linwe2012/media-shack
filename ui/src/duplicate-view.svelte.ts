import type { DuplicateGroup } from './library-view.svelte';

export interface DuplicateViewState {
  refreshing: boolean;
  groups: DuplicateGroup[];
  selectedGroupId: string | null;
  loadError: string | null;
}

export const duplicateView = $state<DuplicateViewState>({
  refreshing: false,
  groups: [],
  selectedGroupId: null,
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
