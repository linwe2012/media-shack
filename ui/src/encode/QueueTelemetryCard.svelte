<script lang="ts">
  import { queuePageState } from "./queue-page-state.svelte";

  const t = $derived(queuePageState.telemetry);
</script>

{#if t}
  <div id="qp-telemetry-wrap">
    <div
      class="qp-telemetry-card"
      class:is-expanded={t.detailsExpanded}
      class:is-compact={!t.detailsExpanded}
      data-tel-job-id={t.jobId}
      data-tel-running-count={t.runningCount}
    >
      <div
        class="qp-tel-oneliner"
        role="button"
        tabindex="0"
        aria-expanded={t.detailsExpanded}
        title={t.detailsExpanded ? "Collapse encoding details" : "Expand encoding details and live chart"}
        onclick={() => t.onToggleDetails()}
        onkeydown={(e) => {
          if (e.key === "Enter" || e.key === " ") {
            e.preventDefault();
            t.onToggleDetails();
          }
        }}
      >
        <div class="qp-tel-oneliner-left">
          <span class="badge badge-active" data-tel-status>{t.statusLabel}</span>
          <strong class="truncate qp-tel-name" title={t.sourcePath}>{t.fileName}</strong>
          <span class="qp-tel-inline-stats tabular-nums truncate" data-tel-oneliner-stats>{t.oneLineStats}</span>
          {#if t.extraCount > 0}
            <span class="qp-tel-more-badge tabular-nums" title={`${t.runningCount} concurrent encodes running`}>+{t.extraCount}</span>
          {/if}
        </div>
        <div class="qp-tel-oneliner-right">
          <span class="muted tabular-nums qp-tel-elapsed-inline" data-tel-elapsed>{t.elapsedText}</span>
          <button
            type="button"
            class="btn btn-sm btn-ghost qp-chart-toggle"
            aria-expanded={t.detailsExpanded}
            onclick={(e) => { e.stopPropagation(); t.onToggleDetails(); }}
          >
            {t.detailsExpanded ? "Hide ▴" : "Details ▾"}
          </button>
        </div>
      </div>

      {#if t.detailsExpanded}
        <div class="qp-tel-details-body" data-tel-details-body>
          {#if t.runningItems.length > 1}
            <div class="qp-tel-running-list" data-tel-running-list>
              {#each t.runningItems as item (item.id)}
                <button
                  type="button"
                  class="qp-tel-running-item"
                  class:is-active={item.active}
                  title={`Inspect ${item.fileName}`}
                  onclick={() => t.onPickJob(item.id)}
                >
                  <span class="qp-tel-running-name truncate">{item.fileName}</span>
                  <span class="qp-tel-running-bar">
                    <span class="qp-tel-running-fill" style:width={`${Math.max(3, Math.min(100, item.pct)).toFixed(1)}%`}></span>
                  </span>
                  <span class="qp-tel-running-meta tabular-nums">{item.meta}</span>
                </button>
              {/each}
            </div>
          {/if}

          <div class="qp-tel-grid">
            <button
              type="button"
              class="qp-tel-kpi qp-tel-kpi-btn"
              class:is-active={t.chartExpanded && t.chartMetric === "ratio"}
              title="Click to inspect Est. Output Size (%) chart & file distribution (original = 100%)"
              onclick={() => t.onSelectMetric("ratio", true)}
            >
              <div class="qp-tel-label">Est. Output Size</div>
              <div class="qp-tel-value" class:is-warn={t.ratioIsLarger}>{t.ratioMain}</div>
              <div class="qp-tel-sub" class:is-warn={t.ratioIsLarger} title={t.ratioSub}>{t.ratioSub}</div>
            </button>
            <div class="qp-tel-kpi">
              <div class="qp-tel-label">Current Output Size</div>
              <div class="qp-tel-value">{t.outMain}</div>
              <div class="qp-tel-sub" title={t.outSub}>{t.outSub}</div>
            </div>
            <button
              type="button"
              class="qp-tel-kpi qp-tel-kpi-btn"
              class:is-active={t.chartExpanded && t.chartMetric === "speed"}
              title="Click to inspect Encode Speed chart"
              onclick={() => t.onSelectMetric("speed", true)}
            >
              <div class="qp-tel-label">Encode Speed</div>
              <div class="qp-tel-value">{t.speedMain}</div>
              <div class="qp-tel-sub">{t.speedSub}</div>
            </button>
            <div class="qp-tel-kpi">
              <div class="qp-tel-label">Progress &amp; ETA</div>
              <div class="qp-tel-value">{t.progMain}</div>
              <div class="qp-tel-sub">{t.progSub}</div>
            </div>
          </div>

          <div class="qp-tel-chart-bar">
            <button
              type="button"
              class="btn btn-sm btn-ghost qp-chart-toggle"
              aria-expanded={t.chartExpanded}
              onclick={() => t.onToggleChart()}
            >
              {t.chartExpanded ? "Hide Chart ▴" : "Live Chart ▾"}
            </button>
          </div>

          {#if t.chartExpanded}
            <div class="qp-chart-box" data-tel-chart-box>
              <div class="qp-chart-head">
                <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
                  <strong>{t.chartTitle}</strong>
                  <div class="qp-metric-seg" role="group" aria-label="Telemetry chart metric">
                    <button type="button" class="qp-metric-btn" class:active={t.chartMetric === "speed"} onclick={() => t.onSelectMetric("speed", false)}>Speed</button>
                    <button type="button" class="qp-metric-btn" class:active={t.chartMetric === "ratio"} onclick={() => t.onSelectMetric("ratio", false)}>Est. Size % + Files</button>
                    <button type="button" class="qp-metric-btn" class:active={t.chartMetric === "compare"} onclick={() => t.onSelectMetric("compare", false)}>Speed vs Size %</button>
                  </div>
                </div>
                <span class="muted tabular-nums">{@html t.chartLegendHtml}</span>
              </div>
              <div>{@html t.chartBodyHtml}</div>
            </div>
          {/if}
        </div>
      {/if}
    </div>
  </div>
{:else}
  <div id="qp-telemetry-wrap" class="hidden"></div>
{/if}
