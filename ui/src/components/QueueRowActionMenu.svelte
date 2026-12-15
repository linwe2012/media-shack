<script lang="ts">
  import ContextQuickActions, { type QuickAction } from './ContextQuickActions.svelte';
  import { showToast } from '../chrome/chrome.svelte';
  import type { QueuePageAction, QueuePageRow } from '../queue-page-types';

  type Props = {
    row: QueuePageRow;
    showHeader?: boolean;
    compactQuickActions?: boolean;
    onAction: (id: string, action: string) => void;
    onClose: () => void;
  };

  let { row, showHeader = true, compactQuickActions = false, onAction, onClose }: Props = $props();

  const DESTRUCTIVE_IDS = new Set([
    'delete-output',
    'delete-output-perm-remove',
    'delete-source',
    'remove',
  ]);

  function isDestructive(action: QueuePageAction): boolean {
    return Boolean(action.danger) || DESTRUCTIVE_IDS.has(action.id);
  }

  let primaryActions = $derived.by(() => {
    const seen = new Set<string>();
    const out: QueuePageAction[] = [];
    for (const a of row.actions) {
      if (isDestructive(a) || seen.has(a.id)) continue;
      seen.add(a.id);
      out.push(a);
    }
    return out;
  });

  let overflowRegular = $derived.by(() => {
    const seen = new Set(primaryActions.map((a) => a.id));
    const out: QueuePageAction[] = [];
    for (const a of row.overflowActions || []) {
      if (isDestructive(a) || seen.has(a.id)) continue;
      seen.add(a.id);
      out.push(a);
    }
    return out;
  });

  let destructiveActions = $derived.by(() => {
    const seen = new Set<string>();
    const out: QueuePageAction[] = [];
    for (const a of row.overflowActions || []) {
      if (!isDestructive(a) || seen.has(a.id)) continue;
      seen.add(a.id);
      out.push(a);
    }
    for (const a of row.actions) {
      if (!isDestructive(a) || seen.has(a.id)) continue;
      seen.add(a.id);
      out.push(a.id === 'remove' ? { ...a, label: 'Remove from Queue' } : a);
    }
    return out;
  });

  const quickActions = $derived.by((): QuickAction[] => {
    if (!compactQuickActions) return [];
    const regular = [...primaryActions, ...overflowRegular];
    const reveal = ['show', 'reveal-source'].flatMap((id) => regular.filter((a) => a.id === id && !a.disabled))[0];
    const entries: QuickAction[] = [];
    if (reveal) entries.push({ id: reveal.id, label: reveal.title || reveal.label,
      caption: reveal.id === 'show' ? 'Show' : 'Reveal', icon: 'reveal', run: () => runAction(reveal) });
    entries.push({ id: 'copy-name', label: 'Copy File Name', caption: 'Name', icon: 'copy-name',
      run: () => copyText(row.name, 'Copied file name', 'Failed to copy file name') });
    if (row.sourcePath && !row.sourcePath.startsWith('mock://')) entries.push({
      id: 'copy-source', label: 'Copy Source Path', caption: 'Path', icon: 'copy-path',
      run: () => copyText(row.sourcePath, 'Copied source path', 'Failed to copy path'),
    });
    return entries;
  });
  const quickIds = $derived(new Set(quickActions.map((a) => a.id)));
  const remainingPrimary = $derived(primaryActions.filter((a) => !quickIds.has(a.id)));
  const remainingOverflow = $derived(overflowRegular.filter((a) => !quickIds.has(a.id)));

  function runAction(action: QueuePageAction): void {
    if (action.disabled) return;
    const id = row.id;
    onClose();
    onAction(id, action.id);
  }

  function copyText(text: string, okMsg: string, failMsg: string): void {
    onClose();
    navigator.clipboard?.writeText(text).then(
      () => showToast(okMsg, 'ok'),
      () => showToast(failMsg, 'warn'),
    );
  }
</script>

{#if showHeader}
  <div
    class="muted truncate"
    style="font-size:10.5px;padding:4px 10px 6px;border-bottom:1px solid var(--border);margin-bottom:3px;max-width:260px;"
    title={row.name}
  >
    {row.name}
  </div>
{/if}

<ContextQuickActions actions={quickActions} />

{#each remainingPrimary as action (action.id)}
  <button
    type="button"
    role="menuitem"
    class="qp-row-menu-item"
    disabled={Boolean(action.disabled)}
    title={action.title}
    onclick={(event) => { event.stopPropagation(); runAction(action); }}
  >
    {action.label}
  </button>
{/each}

{#if remainingPrimary.length > 0 && remainingOverflow.length > 0}
  <div class="enc-actions-menu-sep" role="separator"></div>
{/if}

{#each remainingOverflow as action (action.id)}
  <button
    type="button"
    role="menuitem"
    class="qp-row-menu-item"
    disabled={Boolean(action.disabled)}
    title={action.title}
    onclick={(event) => { event.stopPropagation(); runAction(action); }}
  >
    {action.label}
  </button>
{/each}

{#if remainingPrimary.length > 0 || remainingOverflow.length > 0}
  <div class="enc-actions-menu-sep" role="separator"></div>
{/if}

{#if !compactQuickActions}
<button
  type="button"
  role="menuitem"
  class="qp-row-menu-item"
  onclick={(event) => { event.stopPropagation(); copyText(row.name, 'Copied file name', 'Failed to copy file name'); }}
>
  Copy File Name
</button>
{#if row.sourcePath && !row.sourcePath.startsWith('mock://')}
  <button
    type="button"
    role="menuitem"
    class="qp-row-menu-item"
    onclick={(event) => { event.stopPropagation(); copyText(row.sourcePath, 'Copied source path', 'Failed to copy path'); }}
  >
    Copy Source Path
  </button>
{/if}
{/if}
{#if row.destinationPath}
  <button
    type="button"
    role="menuitem"
    class="qp-row-menu-item"
    onclick={(event) => { event.stopPropagation(); copyText(row.destinationPath, 'Copied output path', 'Failed to copy path'); }}
  >
    Copy Output Path
  </button>
{/if}

{#if destructiveActions.length > 0}
  <div class="enc-actions-menu-sep" role="separator"></div>
  {#each destructiveActions as action (action.id)}
    <button
      type="button"
      role="menuitem"
      class="qp-row-menu-item is-danger"
      disabled={Boolean(action.disabled)}
      title={action.title}
      onclick={(event) => { event.stopPropagation(); runAction(action); }}
    >
      {action.label}
    </button>
  {/each}
{/if}
