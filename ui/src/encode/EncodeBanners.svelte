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
    </div>
  {/if}
</div>
