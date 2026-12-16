<script lang="ts">
  import ReviewPages from "../components/ReviewPages.svelte";
  import type { TrashPreviewPlan } from '../file-commands';
  import { formatBytes } from '../format-media';

  let { plan }: { plan: TrashPreviewPlan } = $props();
</script>

{#if !plan.trash_supported && plan.trash_support_error}
  <div class="setup-card" style="border-color:var(--danger,#e5484d);margin-bottom:10px;">
    <strong style="color:var(--danger,#e5484d);">Recoverable OS Trash Unavailable</strong>
    <div class="muted" style="font-size:12px;margin-top:4px;">{plan.trash_support_error}</div>
  </div>
{/if}
<p style="margin:0 0 8px;">
  <strong>Scope:</strong> {plan.queue_name || 'Library Duplicate Selection'} ·
  <strong>{plan.eligible_count}</strong> file{plan.eligible_count === 1 ? '' : 's'} ({formatBytes(plan.total_bytes)}) will move to recoverable OS Trash
  {#if plan.blocked_count > 0} · <strong>{plan.blocked_count}</strong> protected or blocked{/if}.
</p>
<ReviewPages label="Trash review files" items={plan.items} size={100}>
  {#snippet children(items)}
    <div style="max-height:260px;overflow:auto;border:1px solid var(--border);border-radius:8px;">
      <table class="table-simple" style:margin="0">
        <thead><tr><th>Filename</th><th>Folder</th><th>Size</th><th>Status</th></tr></thead>
        <tbody>
          {#each items as item (item.item_id)}
            <tr>
              <td><strong>{item.filename}</strong></td>
              <td class="mono muted" style="max-width:240px;word-break:break-all;">{item.parent_dir}</td>
              <td class="tabular-nums">{formatBytes(item.size_bytes)}</td>
              <td>
                {#if item.eligible}<span class="badge badge-ok">Ready</span>
                {:else}<span class="badge badge-warn">{item.reason || 'Blocked'}</span>{/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/snippet}
</ReviewPages>
