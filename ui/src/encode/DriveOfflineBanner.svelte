<script lang="ts">
  import { encodeState } from "./encode-state.svelte";

  let dismissedKey = $state<string | null>(null);
  const bannerKey = $derived(
    encodeState.driveOffline
      ? `${encodeState.driveOffline.mounts}:${encodeState.driveOffline.offlineCount}`
      : null,
  );
</script>

{#if encodeState.driveOffline && dismissedKey !== bannerKey}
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
    <div class="drive-offline-actions" style="display:flex;align-items:center;gap:6px;flex-shrink:0;">
      <button
        type="button"
        id="btn-recheck-drive"
        class="btn btn-sm btn-warn-outline"
        disabled={banner.checking}
        onclick={() => banner.recheck()}
      >
        {banner.checking ? "Checking…" : "Recheck Drive"}
      </button>
      <button
        type="button"
        id="btn-dismiss-drive-offline"
        class="btn btn-sm btn-ghost"
        aria-label="Dismiss drive dismounted notice"
        title="Dismiss"
        onclick={() => {
          dismissedKey = bannerKey;
        }}
      >
        ×
      </button>
    </div>
  </div>
{/if}
