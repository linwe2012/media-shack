<script lang="ts">
  import { encodeState } from "./encode-state.svelte";
</script>

{#if encodeState.driveOffline}
  {@const banner = encodeState.driveOffline}
  <div id="drive-offline-banner" class="drive-offline-banner" role="alert">
    <div class="drive-offline-copy">
      <div class="drive-offline-title">
        Drive dismounted: {banner.mounts} ({banner.offlineCount.toLocaleString()}/{banner.totalChecked.toLocaleString()} files offline)
      </div>
      <div class="drive-offline-sub">
        Most operations (encoding, previews, scans, moving, deleting) are unavailable until reconnected. Cached metadata remains viewable.
      </div>
    </div>
    <button
      type="button"
      id="btn-recheck-drive"
      class="btn btn-sm btn-warn-outline"
      disabled={banner.checking}
      onclick={() => banner.recheck()}
    >
      {banner.checking ? "Checking…" : "Recheck Drive"}
    </button>
  </div>
{/if}
