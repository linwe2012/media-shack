<script lang="ts">
  import { repairView } from './repair-view.svelte';
</script>

<h3>Archival Integrity History</h3>
{#if repairView.history.length === 0}
  <div class="muted" style="font-size:12px;padding:8px 0;">No integrity checks recorded yet. Diagnose or repair a video above to populate history.</div>
{:else}
  <table class="table-simple">
    <thead><tr><th>Checked</th><th>Path</th><th>Check</th><th>Status</th><th>Copies</th><th>Details</th></tr></thead>
    <tbody>
      {#each repairView.history as record, index (`${record.checked_at}-${record.path}-${index}`)}
        <tr>
          <td>{new Date(record.checked_at * 1000).toLocaleString()}</td>
          <td class="mono">{record.path}</td>
          <td>{record.check_type}</td>
          <td><strong>{record.status}</strong></td>
          <td>{record.backup_copy_count}{record.backup_warning ? ' ⚠' : ''}</td>
          <td>{record.details ?? ''}</td>
        </tr>
      {/each}
    </tbody>
  </table>
{/if}
