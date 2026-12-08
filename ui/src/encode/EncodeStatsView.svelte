<script lang="ts">
  import { encodeState, type StatsGraphView } from "./encode-state.svelte";

  let { stats = null }: { stats?: StatsGraphView | null } = $props();
  const view = $derived(stats ?? encodeState.statsView);
</script>

{#if view}
  <div
    class="stats-graph-wrap"
    role="region"
    aria-label="Collection distribution and media statistics"
    onmouseenter={() => view.onHoverChange(true)}
    onmouseleave={() => view.onHoverChange(false)}
  >
    <div class="summary-hero-card">
      <div>
        <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
          <strong style="font-size:14px;">Collection Distribution &amp; Media Statistics · {view.queueName}</strong>
          {#if view.isFiltered}
            <span class="badge badge-active">Filtered · {view.totalFiles} of {view.unfilteredCount} files</span>
          {/if}
        </div>
        <div class="muted" style="font-size:12px;margin-top:3px;">
          {view.probedCount} / {view.totalFiles} probed · Click any encoding format bar to filter &amp; inspect those files in Video List.
        </div>
      </div>
      <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
        {#if view.isFiltered && view.isEncodeMode}
          <button type="button" id="st-clear-filters" class="btn btn-sm btn-secondary" onclick={() => view.onClearFilters()}>Clear Filters</button>
        {/if}
        {#if view.reencodeCount > 0}
          <button type="button" id="st-sel-nonmodern" class="btn btn-sm btn-primary" onclick={() => view.onFilterNonModern()}>
            Filter Non-HEVC/AV1 ({view.reencodeCount})
          </button>
        {/if}
        <button type="button" id="st-back-list" class="btn btn-sm btn-secondary" onclick={() => view.onBackToList()}>Back to List</button>
      </div>
    </div>

    <div class="stats-kpi-grid">
      <div class="stats-kpi-card">
        <span class="stats-kpi-label">{view.isFiltered ? "Filtered Selection" : "Total Collection"}</span>
        <span class="stats-kpi-val">{view.totalBytesLabel}</span>
        <span class="stats-kpi-sub">{view.totalFiles} file(s) · {view.totalDurationLabel}{view.medianBytesLabel ? ` · Med ${view.medianBytesLabel}` : ""}</span>
      </div>
      <div class="stats-kpi-card">
        <span class="stats-kpi-label">Re-encodable (H.264 / Legacy)</span>
        <span class="stats-kpi-val" style="color:var(--accent-text);">{view.reencodeBytesLabel}</span>
        <span class="stats-kpi-sub">{view.reencodeCount} file(s) · {view.reencodeSharePct}% of size</span>
      </div>
      <div class="stats-kpi-card">
        <span class="stats-kpi-label">Already HEVC / AV1</span>
        <span class="stats-kpi-val" style="color:var(--ok);">{view.modernBytesLabel}</span>
        <span class="stats-kpi-sub">{view.modernCount} file(s) · {view.modernSharePct}% of size</span>
      </div>
      <div class="stats-kpi-card">
        <span class="stats-kpi-label">Weighted Avg Bitrate</span>
        <span class="stats-kpi-val">{view.avgBrMbps > 0 ? `${view.avgBrMbps} Mbps` : "—"}</span>
        <span class="stats-kpi-sub">{view.peakBrMbps > 0 ? `Peak ${view.peakBrMbps} Mbps · ` : ""}{view.probedCount}/{view.totalFiles} probed</span>
      </div>
    </div>

    <div class="stats-chart-grid">
      <section class="stats-chart-card">
        <div class="inline-row" style="justify-content:space-between;">
          <strong>Encoding Format Distribution</strong>
          <span class="muted" style="font-size:11px;">By total size · Click to filter</span>
        </div>
        <div class="stats-bar-list">
          {#each view.codecBuckets as b (b.label)}
            {#if !b.pending}
              <button
                type="button"
                class="stats-bar-row is-clickable"
                style="text-align:left;background:none;border:none;padding:0;width:100%;font:inherit;color:inherit;"
                onclick={() => view.onSelectCodec(b.label)}
              >
                <div class="stats-bar-head">
                  <span><strong>{b.label}</strong> <span class="muted">({b.count} file{b.count === 1 ? "" : "s"})</span></span>
                  <span class="tabular-nums"><strong>{b.bytesLabel}</strong> <span class="muted">({b.sharePct}%)</span></span>
                </div>
                <div class="stats-bar-track"><div class="stats-bar-fill" class:is-ok={b.isModern} style:width={`${b.widthPct}%`}></div></div>
              </button>
            {:else}
              <div class="stats-bar-row">
                <div class="stats-bar-head">
                  <span><strong>{b.label}</strong> <span class="muted">({b.count} file{b.count === 1 ? "" : "s"})</span></span>
                  <span class="tabular-nums"><strong>{b.bytesLabel}</strong> <span class="muted">({b.sharePct}%)</span></span>
                </div>
                <div class="stats-bar-track"><div class="stats-bar-fill is-warn" style:width={`${b.widthPct}%`}></div></div>
              </div>
            {/if}
          {/each}
        </div>
      </section>

      <section class="stats-chart-card">
        <div class="inline-row" style="justify-content:space-between;">
          <strong>File Size Distribution</strong>
          <span class="muted" style="font-size:11px;">Count &amp; storage per bucket</span>
        </div>
        <div class="stats-bar-list">
          {#each view.sizeBuckets as b (b.label)}
            <div class="stats-bar-row">
              <div class="stats-bar-head">
                <span><strong>{b.label}</strong> <span class="muted">({b.count} file{b.count === 1 ? "" : "s"})</span></span>
                <span class="tabular-nums"><strong>{b.bytesLabel}</strong> <span class="muted">({b.sharePct}%)</span></span>
              </div>
              <div class="stats-bar-track"><div class="stats-bar-fill" style:width={`${b.widthPct}%`}></div></div>
            </div>
          {/each}
        </div>
      </section>

      <section class="stats-chart-card">
        <div class="inline-row" style="justify-content:space-between;">
          <strong>Resolution Tiers</strong>
          <span class="muted" style="font-size:11px;">Storage by height</span>
        </div>
        <div class="stats-bar-list">
          {#each view.resBuckets as b (b.label)}
            <div class="stats-bar-row">
              <div class="stats-bar-head">
                <span><strong>{b.label}</strong> <span class="muted">({b.count})</span></span>
                <span class="tabular-nums">{b.bytesLabel}</span>
              </div>
              <div class="stats-bar-track"><div class="stats-bar-fill" style:width={`${b.widthPct}%`}></div></div>
            </div>
          {/each}
        </div>
      </section>

      <section class="stats-chart-card">
        <div class="inline-row" style="justify-content:space-between;">
          <strong>Bitrate Distribution</strong>
          <span class="muted" style="font-size:11px;">Best targets for savings are &gt;10 Mbps</span>
        </div>
        <div class="stats-bar-list">
          {#each view.brBuckets as b (b.label)}
            <div class="stats-bar-row">
              <div class="stats-bar-head">
                <span><strong>{b.label}</strong> <span class="muted">({b.count})</span></span>
                <span class="tabular-nums">{b.bytesLabel}</span>
              </div>
              <div class="stats-bar-track"><div class="stats-bar-fill" style:width={`${b.widthPct}%`}></div></div>
            </div>
          {/each}
        </div>
      </section>

      <section class="stats-chart-card">
        <div class="inline-row" style="justify-content:space-between;">
          <strong>Duration Distribution</strong>
          <span class="muted" style="font-size:11px;">Clip length &amp; storage</span>
        </div>
        <div class="stats-bar-list">
          {#if view.durBuckets.length > 0}
            {#each view.durBuckets as b (b.label)}
              <div class="stats-bar-row">
                <div class="stats-bar-head">
                  <span><strong>{b.label}</strong> <span class="muted">({b.count})</span></span>
                  <span class="tabular-nums"><strong>{b.bytesLabel}</strong> <span class="muted">({b.sharePct}%)</span></span>
                </div>
                <div class="stats-bar-track"><div class="stats-bar-fill" style:width={`${b.widthPct}%`}></div></div>
              </div>
            {/each}
          {:else}
            <div class="muted" style="font-size:12px;">No duration data available.</div>
          {/if}
        </div>
      </section>

      <section class="stats-chart-card">
        <div class="inline-row" style="justify-content:space-between;">
          <strong>Containers &amp; Technical Mix</strong>
          <span class="muted" style="font-size:11px;">Format &amp; stream traits</span>
        </div>
        <div class="stats-bar-list">
          {#each view.extBuckets as b (b.label)}
            <div class="stats-bar-row">
              <div class="stats-bar-head">
                <span><strong>.{b.label}</strong> <span class="muted">({b.count})</span></span>
                <span class="tabular-nums">{b.bytesLabel}</span>
              </div>
              <div class="stats-bar-track"><div class="stats-bar-fill" style:width={`${b.widthPct}%`}></div></div>
            </div>
          {/each}
        </div>
        <div class="inline-row" style="gap:5px;flex-wrap:wrap;margin-top:auto;padding-top:4px;border-top:1px solid var(--border);">
          <span class="badge">10-bit: {view.tenBitCount}</span>
          {#if view.hdrCount > 0}<span class="badge badge-active">HDR: {view.hdrCount}</span>{/if}
          {#if view.highFpsCount > 0}<span class="badge">50fps+: {view.highFpsCount}</span>{/if}
          {#if view.vfrCount > 0}<span class="badge badge-warn">VFR: {view.vfrCount}</span>{/if}
          {#each view.topAudio as [ac, cnt] (ac)}
            <span class="badge">{ac}: {cnt}</span>
          {/each}
        </div>
      </section>
    </div>

    <section class="stats-chart-card">
      <div class="inline-row" style="justify-content:space-between;flex-wrap:wrap;gap:8px;">
        <div class="inline-row" style="gap:8px;">
          <strong>Top {view.topItems.length} {view.topMode === "bitrate" ? "Highest-Bitrate" : "Largest"} Files</strong>
          <div class="qp-metric-seg" role="group" aria-label="Top files ranking">
            <button type="button" class="qp-metric-btn" class:active={view.topMode === "largest"} onclick={() => view.onChangeTopMode("largest")}>By Size</button>
            <button type="button" class="qp-metric-btn" class:active={view.topMode === "bitrate"} onclick={() => view.onChangeTopMode("bitrate")}>By Bitrate</button>
          </div>
        </div>
        <span class="muted" style="font-size:11px;">Click a row to inspect in sidebar</span>
      </div>
      <div class="stats-bar-list">
        {#each view.topItems as item, idx (item.id)}
          <button
            type="button"
            class="stats-bar-row is-clickable"
            style="text-align:left;background:none;border:none;padding:0;width:100%;font:inherit;color:inherit;"
            onclick={() => view.onSelectJob(item.id)}
          >
            <div class="stats-bar-head">
              <span class="truncate" style="min-width:0;flex:1;">
                #{idx + 1} <strong>{item.fileName}</strong>
                <span class="badge">{item.codec}</span>
                <span class="muted">{item.res}{item.mbps > 0 ? ` · ${item.mbps} Mbps` : ""}</span>
              </span>
              <span class="tabular-nums" style="flex-shrink:0;">
                <strong>{view.topMode === "bitrate" ? `${item.mbps} Mbps` : item.bytesLabel}</strong>
                {#if view.topMode === "bitrate"}
                  <span class="muted"> ({item.bytesLabel})</span>
                {/if}
              </span>
            </div>
            <div class="stats-bar-track"><div class="stats-bar-fill" class:is-ok={item.isModern} style:width={`${item.widthPct}%`}></div></div>
          </button>
        {/each}
      </div>
    </section>
  </div>
{/if}
