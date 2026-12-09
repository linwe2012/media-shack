<script lang="ts">
  import { previewLoopState, togglePreviewLoop } from './previewLoop.svelte';

  interface Props {
    id?: string;
  }

  let { id }: Props = $props();
</script>

<button
  type="button"
  {id}
  class="btn-link"
  aria-pressed={previewLoopState.enabled}
  onclick={togglePreviewLoop}
  title={previewLoopState.enabled ? 'Disable looping for inline video previews' : 'Loop inline video previews'}
>{previewLoopState.enabled ? 'Loop: On' : 'Loop'}</button>
