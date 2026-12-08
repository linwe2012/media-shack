<script lang="ts">
  import type { ReviewOriginalsModalState } from "../chrome.svelte";

  let { state: model }: { state: ReviewOriginalsModalState } = $props();
</script>

<div>
  <div class="inline-row" style="justify-content:space-between;align-items:center;margin-bottom:8px;gap:8px;flex-wrap:wrap;">
    <p style="font-size:12px;margin:0;">
      Choose which completed files keep the new encode (delete original) or switch back to the original (remove encoded file).
    </p>
    <div class="inline-row" style="gap:6px;">
      <button type="button" class="btn btn-sm btn-secondary" disabled={model.isRunning || model.selectableCount === 0} onclick={model.onSelectAll}>
        All ({model.selectableCount})
      </button>
      <button type="button" class="btn btn-sm btn-ghost" disabled={model.isRunning || model.selectedCount === 0} onclick={model.onClearAll}>
        Clear
      </button>
    </div>
  </div>

  <div class="resolve-card" style="margin-bottom:8px;">
    <div class="inline-row" style="justify-content:space-between;gap:8px;flex-wrap:wrap;margin-bottom:6px;">
      <div class="inline-row" style="gap:6px;flex-wrap:wrap;font-size:12px;">
        <strong>Batch Selection Rule:</strong>
        <span>Keep new if saved ≥</span>
        <input
          type="number"
          min="0"
          max="95"
          step="1"
          value={model.ruleMinPct}
          class="pct-inline-inp"
          disabled={model.isRunning}
          onchange={(e) => model.onRulePctChange(Number((e.currentTarget as HTMLInputElement).value) || 0)}
        />%
        <span>AND ≥</span>
        <input
          type="number"
          min="0"
          max="50000"
          step="1"
          value={model.ruleMinMb}
          class="pct-inline-inp"
          style="width:56px;"
          disabled={model.isRunning}
          onchange={(e) => model.onRuleMbChange(Number((e.currentTarget as HTMLInputElement).value) || 0)}
        /> MB
      </div>
      <div class="out-preset-chips">
        <button type="button" class="out-chip-btn" class:active={model.ruleMinPct === 5 && model.ruleMinMb === 50} disabled={model.isRunning} onclick={() => model.onApplyPreset(5, 50)}>5% &amp; 50 MB</button>
        <button type="button" class="out-chip-btn" class:active={model.ruleMinPct === 5 && model.ruleMinMb === 5} disabled={model.isRunning} onclick={() => model.onApplyPreset(5, 5)}>5% &amp; 5 MB</button>
        <button type="button" class="out-chip-btn" class:active={model.ruleMinPct === 0 && model.ruleMinMb === 0} disabled={model.isRunning} onclick={() => model.onApplyPreset(0, 0)}>Larger only (&gt; 0%)</button>
      </div>
    </div>
    <div class="inline-row" style="justify-content:space-between;gap:8px;flex-wrap:wrap;font-size:11.5px;">
      <span class="muted">{model.winnerCount} pass (keep new) · {model.underCount} underperform or grew larger (revert to original)</span>
      <div class="inline-row" style="gap:6px;">
        <button type="button" class="btn btn-sm btn-secondary" disabled={model.isRunning || model.winnerCount === 0} onclick={model.onSelectWinners}>Select Winners ({model.winnerCount})</button>
        <button type="button" class="btn btn-sm btn-secondary" disabled={model.isRunning || model.underCount === 0} onclick={model.onSelectUnder}>Select Underperformers ({model.underCount})</button>
      </div>
    </div>
  </div>

  {#if model.progress}
    <div class="resolve-card" style="margin-bottom:8px;">
      <div class="inline-row" style="justify-content:space-between;font-size:12px;">
        <strong>{model.progress.title}</strong>
        <span class="muted tabular-nums">{model.progress.pct}%</span>
      </div>
      <div style="height:6px;border-radius:999px;background:var(--surface-2);overflow:hidden;margin:6px 0;">
        <div style="height:100%;width:{model.progress.pct}%;background:var(--accent);transition:width .15s ease;"></div>
      </div>
      <div class="muted truncate" style="font-size:11px;">{model.progress.detail}</div>
    </div>
  {/if}

  <table class="table-simple">
    <thead>
      <tr>
        <th>Pick</th>
        <th>Source</th>
        <th>Original → Output</th>
        <th>Savings &amp; Rule</th>
        <th>Status</th>
      </tr>
    </thead>
    <tbody>
      {#each model.rows as row (row.jobId)}
        <tr>
          <td>
            <input
              type="checkbox"
              checked={row.selected}
              disabled={!row.canSelect || model.isRunning}
              onchange={(e) => model.onToggleRow(row.jobId, (e.currentTarget as HTMLInputElement).checked)}
            />
          </td>
          <td class="mono truncate" style="max-width:220px;" title={row.sourcePath}>{row.sourcePath}</td>
          <td class="tabular-nums">{row.sizesLabel}</td>
          <td class="tabular-nums">
            {#if row.savingsKind === "larger"}
              <span style="color:var(--err);font-weight:600;">{row.savingsText}</span> · <span class="badge badge-warn">Revert</span>
            {:else if row.savingsKind === "pass"}
              <span style="color:var(--ok);font-weight:600;">{row.savingsText}</span> · <span class="badge badge-ok">Keep New</span>
            {:else}
              <span style="color:var(--warn);font-weight:600;">{row.savingsText}</span> · <span class="badge badge-warn">&lt; Rule</span>
            {/if}
          </td>
          <td>
            {row.statusPrefix}
            {#if row.statusWarn}
              <span style="color:var(--warn);">{row.statusWarn}</span>
            {/if}
          </td>
        </tr>
      {/each}
    </tbody>
  </table>
</div>
