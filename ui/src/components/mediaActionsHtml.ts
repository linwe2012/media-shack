/**
 * Shared HTML markup helper for imperative DOM renderers (e.g. `app.ts` Organize empty state)
 * so they match `EmptyMediaActions.svelte` pixel-for-pixel instead of drifting with ad-hoc buttons.
 */
export function renderEmptyMediaActionsHtml(
  folderId = 'org-empty-folder',
  filesId = 'org-empty-files',
): string {
  return `
    <div class="empty-actions">
      <button type="button" id="${folderId}" class="btn btn-primary">
        <svg width="13.5" height="13.5" fill="none" stroke="currentColor" stroke-width="1.9" viewBox="0 0 24 24" aria-hidden="true">
          <path stroke-linecap="round" stroke-linejoin="round" d="M2.25 12.75V12A2.25 2.25 0 0 1 4.5 9.75h15A2.25 2.25 0 0 1 21.75 12v.75m-8.69-6.44-2.12-2.12a1.5 1.5 0 0 0-1.061-.44H4.5A2.25 2.25 0 0 0 2.25 6v12a2.25 2.25 0 0 0 2.25 2.25h15A2.25 2.25 0 0 0 21.75 18V9a2.25 2.25 0 0 0-2.25-2.25h-5.379a1.5 1.5 0 0 1-1.06-.44Z"/>
        </svg>
        <span>Browse Folder…</span>
      </button>
      <button type="button" id="${filesId}" class="btn btn-secondary">
        <svg width="13.5" height="13.5" fill="none" stroke="currentColor" stroke-width="2" viewBox="0 0 24 24" aria-hidden="true">
          <path stroke-linecap="round" stroke-linejoin="round" d="M12 4.5v15m7.5-7.5h-15"/>
        </svg>
        <span>Add Files…</span>
      </button>
    </div>
  `;
}
