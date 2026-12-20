<script lang="ts">
  import { formatDuration as fmtDuration } from "../../format-media";
  import type { StagedCompareModalState } from "../chrome.svelte";
  import { showToast } from "../chrome.svelte";

  let { state: model }: { state: StagedCompareModalState } = $props();

  let seekOffset = $state(0);
  let zoom100 = $state(false);
  let showDelta = $state(true);
  let gain = $state(4);
  let soloPane = $state<"orig" | "enc" | "delta" | null>(null);
  let origSrc = $state("");
  let encSrc = $state("");
  let deltaSrc = $state("");
  let statsText = $state("");
  let hasDelta = $state(false);
  let initialized = false;

  async function loadPair() {
    try {
      const pair = await model.loadPair(seekOffset, zoom100, showDelta, gain);
      origSrc = pair.orig_data_url ?? "";
      encSrc = pair.enc_data_url ?? "";
      if (showDelta && pair.delta_data_url) {
        deltaSrc = pair.delta_data_url;
        hasDelta = true;
        statsText = `Diff MAE ${pair.mae_pct?.toFixed(2) ?? "—"}% · PSNR ${pair.psnr_db?.toFixed(1) ?? "—"} dB`;
      } else {
        deltaSrc = "";
        hasDelta = false;
        statsText = "";
        if (soloPane === "delta") soloPane = null;
      }
    } catch (err) {
      showToast(String(err), "warn");
    }
  }

  $effect(() => {
    if (!initialized) {
      initialized = true;
      seekOffset = model.initialSeek;
      void loadPair();
    }
  });

  function toggleSolo(pane: "orig" | "enc" | "delta") {
    soloPane = soloPane === pane ? null : pane;
  }
</script>

<div>
  <div class="inline-row" style="gap:8px;margin-bottom:8px;flex-wrap:wrap;">
    <span class="muted tabular-nums" style="font-size:12px;">Position:</span>
    <input
      type="range"
      min="0"
      max={Math.max(1, model.duration - 0.5).toFixed(1)}
      step="0.5"
      value={seekOffset.toFixed(1)}
      style="flex:1;min-width:140px;"
      oninput={(e) => { seekOffset = Number((e.currentTarget as HTMLInputElement).value); }}
      onchange={(e) => { seekOffset = Number((e.currentTarget as HTMLInputElement).value); void loadPair(); }}
    />
    <span class="mono tabular-nums" style="font-size:12px;">{fmtDuration(seekOffset)} / {fmtDuration(model.duration)}</span>
    <button
      class="btn btn-sm"
      type="button"
      onclick={() => { zoom100 = !zoom100; void loadPair(); }}
    >{zoom100 ? "Fit" : "100%"}</button>
    <label class="inline-row" style="gap:4px;font-size:12px;cursor: default;">
      <input
        type="checkbox"
        bind:checked={showDelta}
        onchange={() => { void loadPair(); }}
      />
      Show Delta
    </label>
    {#if showDelta}
      <select
        style="width:74px;font-size:11px;"
        bind:value={gain}
        onchange={() => { void loadPair(); }}
      >
        <option value={4}>4× diff</option>
        <option value={8}>8× diff</option>
        <option value={16}>16× diff</option>
      </select>
    {/if}
    <span class="muted tabular-nums" style="font-size:11px;">{statsText}</span>
  </div>

  <div class="compare-grid" class:cols-3={hasDelta} class:has-solo={Boolean(soloPane)}>
    <div class="compare-pane" class:pane-solo={soloPane === "orig"} class:zoom-100={zoom100}>
      <div class="compare-label">
        <span>Original ({model.sourceName})</span>
        <button type="button" class="compare-pane-expand-btn" onclick={() => toggleSolo("orig")}>
          {soloPane === "orig" ? "Split View" : "Expand"}
        </button>
      </div>
      <img src={origSrc} alt="Original frame" />
    </div>
    <div class="compare-pane" class:pane-solo={soloPane === "enc"} class:zoom-100={zoom100}>
      <div class="compare-label">
        <span>Encoded ({model.encodedBytesLabel})</span>
        <button type="button" class="compare-pane-expand-btn" onclick={() => toggleSolo("enc")}>
          {soloPane === "enc" ? "Split View" : "Expand"}
        </button>
      </div>
      <img src={encSrc} alt="Encoded frame" />
    </div>
    {#if hasDelta}
      <div class="compare-pane" class:pane-solo={soloPane === "delta"} class:zoom-100={zoom100}>
        <div class="compare-label">
          <span>Delta Diff</span>
          <button type="button" class="compare-pane-expand-btn" onclick={() => toggleSolo("delta")}>
            {soloPane === "delta" ? "Split View" : "Expand"}
          </button>
        </div>
        <img src={deltaSrc} alt="Delta diff" />
      </div>
    {/if}
  </div>
</div>
