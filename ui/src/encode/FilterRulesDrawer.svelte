<script lang="ts">
  import { encodeState } from "./encode-state.svelte";

  let ruleInputEl: HTMLInputElement | undefined = $state(undefined);
  let sizeInputEl: HTMLInputElement | undefined = $state(undefined);
  let durInputEl: HTMLInputElement | undefined = $state(undefined);

  function opSym(op: "ge" | "lt"): string {
    return op === "lt" ? "<" : "≥";
  }

  const sizePresets: Array<[number, string]> = [
    [0, "Any"],
    [500, "500 MB"],
    [1024, "1 GB"],
    [2560, "2.5 GB"],
    [5120, "5 GB"],
  ];

  const bitratePresets: Array<[number, string]> = [
    [0, "Any"],
    [10, "10M"],
    [20, "20M"],
    [40, "40M"],
  ];

  const resPresets: Array<[number, string]> = [
    [0, "Any"],
    [720, "720p"],
    [1080, "1080p"],
    [2160, "4K"],
  ];

  const durPresets: Array<[number, string]> = [
    [0, "Any"],
    [60, "1m"],
    [300, "5m"],
    [900, "15m"],
    [3600, "1h"],
  ];
</script>

{#if encodeState.filterDrawer?.open}
  {@const d = encodeState.filterDrawer}
  <div id="encode-more-filter-drawer" class="enc-rules-panel">
    <div class="fr-head">
      <span class="fr-title">Filter &amp; Smart Selection Rules</span>
      <div class="fr-head-actions">
        <button type="button" id="fr-clear-all" class="fr-link-btn" onclick={() => d.onClearAll()}>Clear all</button>
        <button type="button" id="fr-close" class="fr-close-btn" title="Close filter rules" onclick={() => d.onClose()}>×</button>
      </div>
    </div>

    <div class="fr-smart-row">
      <button type="button" class="fr-smart-pill" class:active={d.bestSavingsActive} onclick={() => d.onSmartPreset("best_savings")}>Best Savings (≥1 GB)</button>
      <button type="button" class="fr-smart-pill" class:active={d.exclModernActive} onclick={() => d.onSmartPreset("non_modern")}>Exclude HEVC &amp; AV1</button>
      <button type="button" class="fr-smart-pill" class:active={d.bitrate20Active} onclick={() => d.onSmartPreset("bitrate_20")}>Bitrate ≥20 Mbps</button>
      <button type="button" class="fr-smart-pill is-amber" class:active={d.modernOnlyActive} onclick={() => d.onSmartPreset("modern_only")}>HEVC / AV1 Only</button>
    </div>

    <div class="fr-divider"></div>

    <div>
      <div class="fr-sec-head">
        <span class="fr-sec-label">
          <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/><circle cx="11.5" cy="12.5" r="2.5"/><path d="m13.3 14.3 1.7 1.7"/></svg>
          Path &amp; Text Rules
        </span>
        {#if d.includeCount > 1}
          <div class="fr-quick-links">
            <span>Include match:</span>
            <button type="button" class="fr-qlink" class:active={d.textIncludeMatch === "all"} onclick={() => d.onSetIncludeMatch("all")}>All</button>
            <span>·</span>
            <button type="button" class="fr-qlink" class:active={d.textIncludeMatch === "any"} onclick={() => d.onSetIncludeMatch("any")}>Any</button>
          </div>
        {:else}
          <span class="muted" style="font-size:11px;">Stack multiple include &amp; exclude rules</span>
        {/if}
      </div>
      <div class="fr-rule-builder">
        <div class="fr-compound-input fr-rule-input-bar">
          <button
            type="button"
            id="fr-rule-action"
            class="fr-op-toggle fr-rule-action-btn"
            class:is-exclude={d.draftAction === "exclude"}
            class:is-include={d.draftAction !== "exclude"}
            title="Click to toggle Include / Exclude"
            onclick={() => { d.onToggleDraftAction(); ruleInputEl?.focus(); }}
          >
            {d.draftAction === "exclude" ? "− Exclude" : "+ Include"}
          </button>
          <button
            type="button"
            id="fr-rule-target"
            class="fr-unit-toggle fr-rule-target-btn"
            title="Click to switch Path &amp; Name / Path / File Name"
            onclick={() => { d.onCycleDraftTarget(); ruleInputEl?.focus(); }}
          >
            {d.ruleTargetLabel}
          </button>
          <input
            bind:this={ruleInputEl}
            id="fr-rule-val"
            class="fr-num-input"
            type="text"
            autocomplete="off"
            placeholder={d.rulePlaceholder}
            value={d.draftValue}
            oninput={(e) => d.onDraftValueInput((e.currentTarget as HTMLInputElement).value)}
            onkeydown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                d.onAddTextRule();
                ruleInputEl?.focus();
              }
            }}
          />
          <button
            type="button"
            id="fr-rule-regex"
            class="fr-unit-toggle fr-rule-regex-btn"
            class:active={d.draftMode === "regex"}
            title="Toggle Regular Expression mode"
            onclick={() => { d.onToggleDraftRegex(); ruleInputEl?.focus(); }}
          >
            .*
          </button>
        </div>
        <button
          type="button"
          id="fr-rule-add"
          class="btn btn-sm btn-secondary fr-rule-add-btn"
          onclick={() => { d.onAddTextRule(); ruleInputEl?.focus(); }}
        >
          Add Rule
        </button>
      </div>
      {#if d.textRules.length > 0}
        <div class="fr-rule-list">
          {#each d.textRules as rule (rule.id)}
            <span
              class="fr-rule-pill"
              class:is-exclude={rule.action === "exclude"}
              class:is-include={rule.action !== "exclude"}
              class:is-error={Boolean(rule.error)}
              title={rule.error ? `Invalid regex: ${rule.error}` : undefined}
            >
              <button
                type="button"
                class="fr-rule-pill-flip"
                title="Click to switch Include / Exclude"
                onclick={() => d.onFlipTextRule(rule.id)}
              >
                {rule.action === "exclude" ? "− Exclude" : "+ Include"}
              </button>
              <span class="fr-rule-pill-scope">{rule.scopeText}</span>
              <span class="fr-rule-pill-val">{rule.valueText}{rule.error ? " (invalid)" : ""}</span>
              <button
                type="button"
                class="fr-rule-pill-del"
                title="Remove rule"
                onclick={() => d.onDeleteTextRule(rule.id)}
              >
                ×
              </button>
            </span>
          {/each}
        </div>
      {/if}
    </div>

    <div class="fr-divider"></div>

    <div>
      <div class="fr-sec-head">
        <span class="fr-sec-label">
          <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect width="18" height="18" x="3" y="3" rx="2"/><path d="M7 3v18M17 3v18M3 7.5h4M3 12h18M3 16.5h4M17 7.5h4M17 16.5h4"/></svg>
          Encodings in Queue
        </span>
        <div class="fr-quick-links">
          <button type="button" class="fr-qlink" class:active={d.codecAnyActive} onclick={() => d.onCodecQuick("all")}>Any</button>
          <span>·</span>
          <button type="button" class="fr-qlink" class:active={d.exclModernActive} onclick={() => d.onCodecQuick("non_modern")}>Non-HEVC/AV1</button>
        </div>
      </div>
      <div class="fr-codec-grid">
        {#each d.codecEntries as entry (entry.name)}
          <button
            type="button"
            class="fr-codec-chip"
            class:active={entry.active}
            class:is-empty={entry.count === 0 && !entry.active}
            onclick={() => d.onToggleCodec(entry.name)}
          >
            <span class="fr-chk-box" aria-hidden="true">{entry.active ? "✓" : ""}</span>
            <span>{entry.name}</span>
            <span class="fr-codec-cnt">({entry.count})</span>
          </button>
        {/each}
      </div>
    </div>

    <div class="fr-divider"></div>

    <div>
      <div class="fr-sec-head">
        <span class="fr-sec-label">
          <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M22 12h-2.48a2 2 0 0 0-1.93 1.46l-2.35 8.36a.25.25 0 0 1-.48 0L9.24 2.18a.25.25 0 0 0-.48 0l-2.35 8.36A2 2 0 0 1 4.49 12H2"/></svg>
          Job Status
        </span>
      </div>
      <div class="fr-preset-row">
        {#each d.statusEntries as st (st.value)}
          <button
            type="button"
            class="fr-preset-btn"
            class:is-any={st.value === "all"}
            class:active={st.active}
            onclick={() => d.onSelectStatus(st.value)}
          >
            {st.label} <span class="fr-codec-cnt">({st.count})</span>
          </button>
        {/each}
      </div>
    </div>

    <div class="fr-divider"></div>

    <div class="fr-thresh-grid">
      <div class="fr-thresh-block">
        <span class="fr-sec-label">
          <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><line x1="22" x2="2" y1="12" y2="12"/><path d="M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z"/><line x1="6" x2="6.01" y1="16" y2="16"/><line x1="10" x2="10.01" y1="16" y2="16"/></svg>
          File Size
        </span>
        <div class="fr-compound-input">
          <button type="button" id="fr-size-op" class="fr-op-toggle" title="Click to toggle ≥ / <" onclick={() => d.onToggleSizeOp()}>{opSym(d.sizeOp)}</button>
          <input
            bind:this={sizeInputEl}
            id="fr-size-val"
            class="fr-num-input"
            type="number"
            min="0"
            step="any"
            placeholder="Any"
            value={d.sizeValStr}
            oninput={(e) => d.onSizeInput((e.currentTarget as HTMLInputElement).value)}
          />
          <button type="button" id="fr-size-unit" class="fr-unit-toggle" title="Click to switch GB / MB" onclick={() => d.onToggleSizeUnit(sizeInputEl?.value ?? "")}>{d.sizeUnit}</button>
        </div>
        <div class="fr-preset-row">
          {#each sizePresets as [v, lbl] (v)}
            <button type="button" class="fr-preset-btn" class:is-any={v === 0} class:active={d.minMb === v} onclick={() => d.onSizePreset(v)}>{lbl}</button>
          {/each}
        </div>
      </div>

      <div class="fr-thresh-block">
        <span class="fr-sec-label">
          <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m12 14 4-4"/><path d="M3.34 19a10 10 0 1 1 17.32 0"/></svg>
          Bitrate
        </span>
        <div class="fr-compound-input">
          <button type="button" id="fr-mbps-op" class="fr-op-toggle" title="Click to toggle ≥ / <" onclick={() => d.onToggleBitrateOp()}>{opSym(d.bitrateOp)}</button>
          <input
            id="fr-mbps-val"
            class="fr-num-input"
            type="number"
            min="0"
            step="any"
            placeholder="Any"
            value={d.mbpsValStr}
            oninput={(e) => d.onBitrateInput((e.currentTarget as HTMLInputElement).value)}
          />
          <span class="fr-unit-toggle fr-unit-static">Mbps</span>
        </div>
        <div class="fr-preset-row">
          {#each bitratePresets as [v, lbl] (v)}
            <button type="button" class="fr-preset-btn" class:is-any={v === 0} class:active={d.minMbps === v} onclick={() => d.onBitratePreset(v)}>{lbl}</button>
          {/each}
        </div>
      </div>

      <div class="fr-thresh-block">
        <span class="fr-sec-label">
          <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect width="20" height="14" x="2" y="3" rx="2"/><line x1="8" x2="16" y1="21" y2="21"/><line x1="12" x2="12" y1="17" y2="21"/></svg>
          Resolution
        </span>
        <div class="fr-compound-input">
          <button type="button" id="fr-res-op" class="fr-op-toggle" title="Click to toggle ≥ / <" onclick={() => d.onToggleResOp()}>{opSym(d.resOp)}</button>
          <input
            id="fr-res-val"
            class="fr-num-input"
            type="number"
            min="0"
            step="60"
            placeholder="Any"
            value={d.resValStr}
            oninput={(e) => d.onResInput((e.currentTarget as HTMLInputElement).value)}
          />
          <span class="fr-unit-toggle fr-unit-static">p</span>
        </div>
        <div class="fr-preset-row">
          {#each resPresets as [v, lbl] (v)}
            <button type="button" class="fr-preset-btn" class:is-any={v === 0} class:active={d.resHeight === v} onclick={() => d.onResPreset(v)}>{lbl}</button>
          {/each}
        </div>
      </div>

      <div class="fr-thresh-block">
        <span class="fr-sec-label">
          <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="10"/><polyline points="12 6 12 12 16 14"/></svg>
          Duration
        </span>
        <div class="fr-compound-input">
          <button type="button" id="fr-dur-op" class="fr-op-toggle" title="Click to toggle ≥ / <" onclick={() => d.onToggleDurOp()}>{opSym(d.durOp)}</button>
          <input
            bind:this={durInputEl}
            id="fr-dur-val"
            class="fr-num-input"
            type="number"
            min="0"
            step="any"
            placeholder="Any"
            value={d.durValStr}
            oninput={(e) => d.onDurInput((e.currentTarget as HTMLInputElement).value)}
          />
          <button type="button" id="fr-dur-unit" class="fr-unit-toggle" title="Click to switch min / sec / hr" onclick={() => d.onToggleDurUnit(durInputEl?.value ?? "")}>
            {d.durUnit === "h" ? "hr" : d.durUnit === "s" ? "sec" : "min"}
          </button>
        </div>
        <div class="fr-preset-row">
          {#each durPresets as [v, lbl] (v)}
            <button type="button" class="fr-preset-btn" class:is-any={v === 0} class:active={d.durSecs === v} onclick={() => d.onDurPreset(v)}>{lbl}</button>
          {/each}
        </div>
      </div>
    </div>

    <div class="fr-divider"></div>

    <div class="fr-footer">
      <div id="fr-match-stat" class="fr-match-stat">
        <span class="fr-match-dot"></span>
        <span><strong>{d.selectableMatchCount}</strong> match{d.selectableMatchCount === 1 ? "" : "es"} ({d.matchBytesLabel})</span>
        {#if d.totalMatchCount !== d.selectableMatchCount}
          <span class="muted">· {d.totalMatchCount} total</span>
        {/if}
      </div>
      <div class="fr-footer-actions">
        <button type="button" id="fr-act-deselect" class="btn btn-sm btn-secondary" disabled={d.selectableMatchCount === 0} onclick={() => d.onDeselectMatches()}>− Deselect</button>
        <button type="button" id="fr-act-add" class="btn btn-sm btn-secondary" disabled={d.selectableMatchCount === 0} onclick={() => d.onAddMatches()}>+ Add</button>
        <button type="button" id="fr-act-select" class="btn btn-sm fr-cta-select" disabled={d.selectableMatchCount === 0} onclick={() => d.onSelectMatches()}>Select {d.selectableMatchCount}</button>
      </div>
    </div>
  </div>
{/if}
