<script lang="ts">
  import brandIcon from '../../icons/media-shack.svg?url&no-inline';
  import { showToast } from './chrome.svelte';
</script>

<div class="sidebar-panel-stack">
  <div class="seg-pair-grid">
    <div class="swatch dark">
      <img src={brandIcon} alt="Media Shack on dark background" width="96" height="96" />
      <span>In-app · dark</span>
    </div>
    <div class="swatch light">
      <img src={brandIcon} alt="Media Shack on light background" width="96" height="96" />
      <span>In-app · light</span>
    </div>
  </div>
  <div class="setup-row-between download">
    <span class="muted">Transparent Media Shack mark (SVG)</span>
    <a class="btn btn-sm btn-primary" href={brandIcon} download="media-shack-icon.svg" onclick={() => showToast("Saved media-shack-icon.svg", "success")}>Save SVG…</a>
  </div>
</div>

<style>
  .swatch {
    border: 1px solid;
    border-radius: 14px;
    padding: 20px;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
    font-size: 11px;
  }
  .dark {
    background: #121212;
    border-color: #ffffff1a;
    color: #a1a1aa;
  }
  .light {
    background: #f4f4f2;
    border-color: #e4e4e2;
    color: #52525b;
  }
  .download {
    padding: 10px;
    border-radius: 10px;
    background: var(--surface-2);
    border: 1px solid var(--border);
    font-size: 12px;
  }
</style>
