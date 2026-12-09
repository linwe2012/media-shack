<script lang="ts">
  import { chromeState } from "../chrome/chrome.svelte";
  import { emitAppEvent } from "../chrome/events";
  import { settingsView } from "../settings-view.svelte";

  let dismissed = $state(false);

  const toolsMissing = $derived(chromeState.footer.toolsTone === "err");
  const isDownloading = $derived(
    settingsView.resourceDownloadingId === "ffmpeg" ||
      settingsView.resourceDownloadingId === "all_missing",
  );
  const dlErr = $derived(!isDownloading ? settingsView.resourceDownloadError : null);

  function fmtBytes(bytes: number): string {
    if (bytes >= 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024 * 1024)).toFixed(1)} GB`;
    if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
    if (bytes >= 1024) return `${(bytes / 1024).toFixed(0)} KB`;
    return `${bytes} B`;
  }

  const progressText = $derived.by(() => {
    const p = settingsView.resourceDownloadProgress;
    if (!p || !p.active || p.kind !== "ffmpeg") return "Downloading FFmpeg & ffprobe…";
    const pct = p.percent != null ? `${p.percent.toFixed(0)}%` : "…";
    const size =
      p.total_bytes != null
        ? `${fmtBytes(p.downloaded_bytes)} / ${fmtBytes(p.total_bytes)}`
        : fmtBytes(p.downloaded_bytes);
    return `Downloading FFmpeg & ffprobe (${pct}) · ${size}`;
  });
</script>

{#if toolsMissing && !dismissed}
  <div
    id="missing-ffmpeg-banner"
    class="drive-offline-banner"
    style={dlErr ? "border-color:rgba(239,68,68,0.45);background:rgba(239,68,68,0.10);" : ""}
    role="alert"
  >
    <div class="drive-offline-copy">
      <div class="drive-offline-title" style={dlErr ? "color:var(--err,#ef4444);" : ""}>
        {#if isDownloading}
          {progressText}
        {:else if dlErr}
          FFmpeg download failed
        {:else}
          FFmpeg &amp; ffprobe not found
        {/if}
      </div>
      <div class="drive-offline-sub">
        {#if dlErr}
          {dlErr}
        {:else}
          Download once (~75–205 MB) to enable previews, probing, encoding, and repair.
        {/if}
      </div>
    </div>
    <div class="inline-row" style="gap:6px;flex-shrink:0;">
      <button
        type="button"
        id="btn-banner-download-ffmpeg"
        class="btn btn-sm btn-primary"
        disabled={isDownloading}
        onclick={() => emitAppEvent("ms-settings-resource-download", { id: "ffmpeg", force: false })}
      >
        {#if isDownloading}
          Downloading…
        {:else if dlErr}
          Retry Download
        {:else}
          Download FFmpeg (~75 MB)
        {/if}
      </button>
      <button
        type="button"
        id="btn-banner-locate-ffmpeg"
        class="btn btn-sm btn-secondary"
        onclick={() => emitAppEvent("ms-open-tools-modal")}
      >
        Locate Manually…
      </button>
      <button
        type="button"
        id="btn-banner-dismiss-ffmpeg"
        class="btn btn-sm btn-ghost"
        title="Dismiss notice"
        aria-label="Dismiss FFmpeg missing notice"
        onclick={() => {
          dismissed = true;
        }}
      >
        ✕
      </button>
    </div>
  </div>
{/if}
