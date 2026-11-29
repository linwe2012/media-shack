<script lang="ts">
  import type { QueueProgressView } from './queue-progress';

  type QueueProgressViewState = {
    percent: number;
    summary: string;
    detailed: boolean;
  };

  let view = $state<QueueProgressViewState>({ percent: 0, summary: '', detailed: true });

  export function update(next: QueueProgressViewState): void {
    view = next;
  }
</script>

<div data-svelte-progress-root class="tabular-nums" style:min-width={view.detailed ? '210px' : '185px'}>
  <div style="font-size:11px;font-weight:600;color:var(--accent-text);">{view.summary}</div>
  <div class="progress-track" style="height:5px;margin-top:3px;">
    <div class="progress-fill" style:width={`${view.percent}%`}></div>
  </div>
</div>
