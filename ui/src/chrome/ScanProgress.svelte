<script lang="ts">
  import type { ImportProgress } from '../file-commands';

  let { queueName, progress }: { queueName: string; progress: ImportProgress | null } = $props();
  const title = $derived.by(() => {
    if (!progress) return `Discovering media for "${queueName}"…`;
    const { phase, discovered, probed, total } = progress;
    if (phase === 'discovering') return `Discovering files… Found ${discovered} item${discovered === 1 ? '' : 's'}`;
    if (phase === 'loading') return `Loading ${probed} / ${total} discovered files (stats run asynchronously)…`;
    return `Probing stats ${probed} / ${total} (${discovered} discovered)…`;
  });
  const percent = $derived.by(() => {
    if (!progress) return 12;
    if (progress.phase === 'discovering') return Math.min(45, 10 + progress.discovered);
    return progress.total > 0 ? Math.min(100, Math.round(100 * progress.probed / progress.total)) : 28;
  });
</script>

<div id="import-scan-progress-box" class="sidebar-panel-stack" role="status">
  <div id="scan-prog-title" style="font-size:13px;font-weight:600;">{title}</div>
  <div class="progress-track"><div id="scan-prog-fill" class="progress-fill" style:width={`${percent}%`}></div></div>
  <div id="scan-prog-sub" class="mono muted truncate" style="font-size:11px;">{progress?.current_file || 'Scanning directories…'}</div>
</div>
