<script lang="ts">
  import { encodeState } from "./encode-state.svelte";
</script>

<div id="banner-area" class="banner-area">
  {#if encodeState.waitingBanner}
    {@const banner = encodeState.waitingBanner}
    <div class="banner-card warn">
      <span style="font-size:12px;">{banner.text}</span>
      {#if banner.otherQueueName && banner.jumpToOther}
        <span class="inline-row" style="gap:8px;">
          <button type="button" id="bn-jump-active" class="btn-link" onclick={() => banner.jumpToOther?.()}>
            View {banner.otherQueueName} →
          </button>
        </span>
      {/if}
      {#if banner.dismiss}
        <button
          type="button"
          id="bn-dismiss-waiting"
          class="btn btn-ghost btn-sm"
          aria-label="Dismiss banner"
          title="Dismiss"
          style="margin-left:auto;"
          onclick={() => banner.dismiss?.()}
        >×</button>
      {/if}
    </div>
  {/if}
</div>
