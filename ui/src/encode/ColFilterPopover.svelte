<script lang="ts">
  import { fitFilterPopover } from "./popover-position";
  import { encodeState } from "./encode-state.svelte";

  let popEl: HTMLDivElement | undefined = $state(undefined);
  let searchInputEl: HTMLInputElement | undefined = $state(undefined);
  let numVal = $state("");
  let numUnit = $state("");
  let leftPx = $state(8);
  let topPx = $state(8);

  $effect(() => {
    const pop = encodeState.colFilterPopover;
    if (!pop) return;
    if (pop.kind === "numeric_custom") {
      numVal = pop.initialInput;
      numUnit = pop.initialUnit;
    }
  });

  $effect(() => {
    const pop = encodeState.colFilterPopover;
    const el = popEl;
    if (!pop || !el) return;
    const position = () => {
      const point = fitFilterPopover(pop, el.offsetWidth || 250, el.offsetHeight || 200, window.innerWidth, window.innerHeight);
      leftPx = point.left;
      topPx = point.top;
    };
    position();
    const observer = new ResizeObserver(position);
    observer.observe(el);
    window.addEventListener('resize', position);
    return () => {
      observer.disconnect();
      window.removeEventListener('resize', position);
    };
  });

  // The controller rebuilds the popover on each keystroke. Select just once
  // when the input is mounted, or the next key replaces the whole query.
  $effect(() => {
    searchInputEl?.focus();
    searchInputEl?.select();
  });

  import { opSym } from '../controllers/helpers';

  const resSnaps: Array<[number, string]> = [
    [0, "Any"],
    [480, "480p"],
    [720, "720p"],
    [1080, "1080p"],
    [1440, "1440p"],
    [2160, "4K"],
  ];

  const searchModes: Array<["name" | "path" | "regex", string]> = [
    ["name", "File name"],
    ["path", "Full path"],
    ["regex", "Regex"],
  ];
</script>

{#if encodeState.colFilterPopover}
  {@const pop = encodeState.colFilterPopover}
  <div
    bind:this={popEl}
    class="col-filter-popover"
    style="left:{leftPx}px;top:{topPx}px;min-width:min(calc(100vw - 16px), {pop.kind === 'search' || pop.kind === 'res_slider' ? '250px' : pop.kind === 'numeric_custom' ? '235px' : pop.kind === 'codec_multi' ? '225px' : '180px'});"
    onclick={(e) => e.stopPropagation()}
    onkeydown={(e) => { if (e.key === "Escape") pop.onClose(); }}
    role="dialog"
    tabindex="-1"
  >
    {#if pop.kind === "search"}
      <div class="col-filter-popover-title">{pop.title}</div>
      <input
        bind:this={searchInputEl}
        id="col-pop-search"
        class="full-input"
        class:has-error={!pop.valid}
        type="search"
        value={pop.search}
        placeholder="Pattern or substring…"
        style="height:28px;font-size:12px;"
        oninput={(e) => pop.onSearchInput((e.currentTarget as HTMLInputElement).value)}
      />
      {#if !pop.valid && pop.error}
        <div id="col-pop-regex-err" style="font-size:11px;color:var(--danger,#e5484d);">{pop.error}</div>
      {/if}
      <div class="col-filter-popover-title" style="margin-top:2px;">Match Scope</div>
      <div class="inline-row" style="gap:4px;">
        {#each searchModes as [m, lbl] (m)}
          <button
            type="button"
            class="pill-filter-btn"
            class:active={pop.searchMode === m}
            style="flex:1;justify-content:center;font-size:11px;padding:3px 6px;"
            onclick={() => pop.onSearchMode(m)}
          >
            {lbl}
          </button>
        {/each}
      </div>
      <label class="inline-row" style="gap:6px;font-size:11.5px;margin-top:2px;cursor: default;">
        <input
          id="col-pop-sinv"
          type="checkbox"
          class="switch-chk"
          checked={pop.searchInvert}
          onchange={(e) => pop.onSearchInvert((e.currentTarget as HTMLInputElement).checked)}
        />
        <span>Exclude matching files (invert)</span>
      </label>

    {:else if pop.kind === "res_slider"}
      <div class="col-filter-popover-title">{pop.title}</div>
      <div class="inline-row" style="gap:4px;">
        <button
          type="button"
          class="pill-filter-btn"
          class:active={pop.resOp === "ge"}
          style="flex:1;justify-content:center;font-size:11px;padding:4px 6px;"
          onclick={() => pop.onOp("ge")}
        >
          At least (≥)
        </button>
        <button
          type="button"
          class="pill-filter-btn"
          class:active={pop.resOp === "lt"}
          style="flex:1;justify-content:center;font-size:11px;padding:4px 6px;"
          onclick={() => pop.onOp("lt")}
        >
          Smaller than (&lt;)
        </button>
      </div>
      <div style="margin-top:4px;">
        <div class="setup-row-between" style="font-size:12px;margin-bottom:3px;">
          <span class="muted">Threshold</span>
          <strong id="col-pop-res-readout">{pop.readout}</strong>
        </div>
        <input
          id="col-pop-res-slider"
          type="range"
          min="0"
          max="2160"
          step="60"
          value={pop.resHeight}
          style="width:100%;accent-color:var(--accent-solid);"
          oninput={(e) => pop.onHeight(Number((e.currentTarget as HTMLInputElement).value || 0))}
        />
      </div>
      <div class="inline-row" style="gap:4px;flex-wrap:wrap;margin-top:2px;">
        {#each resSnaps as [rv, rlbl] (rv)}
          <button
            type="button"
            class="pill-filter-btn"
            class:active={pop.resHeight === rv}
            style="font-size:11px;padding:2px 7px;"
            onclick={() => pop.onHeight(rv)}
          >
            {rlbl}
          </button>
        {/each}
      </div>

    {:else if pop.kind === "numeric_custom"}
      {@const opSign = opSym(pop.op)}
      <div class="col-filter-popover-title">{pop.title}</div>
      <div class="inline-row" style="gap:4px;margin-bottom:2px;">
        <button
          type="button"
          class="pill-filter-btn"
          class:active={pop.op === "ge"}
          style="flex:1;justify-content:center;font-size:11px;padding:3px 6px;"
          onclick={() => pop.onOp("ge")}
        >
          At least (≥)
        </button>
        <button
          type="button"
          class="pill-filter-btn"
          class:active={pop.op === "lt"}
          style="flex:1;justify-content:center;font-size:11px;padding:3px 6px;"
          onclick={() => pop.onOp("lt")}
        >
          Smaller than (&lt;)
        </button>
      </div>
      {#each pop.options as [val, lbl] (val)}
        <button
          type="button"
          class="col-filter-opt"
          class:active={pop.currentVal === val}
          onclick={() => pop.onSelectOption(val)}
        >
          <span>{val === 0 ? lbl : `${opSign} ${lbl}`}</span>
          <span>{pop.currentVal === val ? "✓" : ""}</span>
        </button>
      {/each}
      <div style="border-top:1px solid var(--border);margin-top:4px;padding-top:6px;">
        <div class="col-filter-popover-title" style="margin-bottom:4px;">Custom Threshold ({opSign})</div>
        <div class="inline-row" style="gap:4px;">
          <input
            id="col-pop-num-val"
            class="full-input"
            type="number"
            min="0"
            step="any"
            placeholder={pop.placeholder}
            bind:value={numVal}
            style="width:74px;height:26px;font-size:12px;"
            onkeydown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                const mult = pop.units.find((u) => u[0] === numUnit)?.[2] ?? pop.units[0][2];
                pop.onApplyCustom(parseFloat(numVal), mult);
              }
            }}
          />
          {#if pop.units.length > 1}
            <select id="col-pop-num-unit" class="compact-sel" style="height:26px;" bind:value={numUnit}>
              {#each pop.units as [u, ul] (u)}
                <option value={u}>{ul}</option>
              {/each}
            </select>
          {:else}
            <span class="muted" style="font-size:11px;">{pop.units[0][1]}</span>
          {/if}
          <button
            id="col-pop-num-apply"
            class="btn btn-sm btn-primary"
            type="button"
            style="height:26px;padding:0 8px;"
            onclick={() => {
              const mult = pop.units.find((u) => u[0] === numUnit)?.[2] ?? pop.units[0][2];
              pop.onApplyCustom(parseFloat(numVal), mult);
            }}
          >
            Apply
          </button>
        </div>
      </div>

    {:else if pop.kind === "codec_multi"}
      <div class="col-filter-popover-title">Quick Presets</div>
      {#each pop.presets as preset (preset.value)}
        <button
          type="button"
          class="col-filter-opt"
          class:active={preset.active}
          onclick={() => pop.onPreset(preset.value)}
        >
          <span>{preset.label}</span>
          <span>{preset.active ? "✓" : ""}</span>
        </button>
      {/each}
      {#if pop.entries.length > 0}
        <div style="border-top:1px solid var(--border);margin:4px 0;padding-top:6px;">
          <div class="col-filter-popover-title" style="margin-bottom:4px;">Encodings in Queue (Multi-Select)</div>
          {#each pop.entries as entry (entry.name)}
            <button
              type="button"
              class="col-filter-opt"
              class:active={entry.checked}
              onclick={() => pop.onToggleCodec(entry.name)}
            >
              <span class="inline-row" style="gap:7px;">
                <span class="fr-chk-box" aria-hidden="true">{entry.checked ? "✓" : ""}</span>
                <span>{entry.name}</span>
              </span>
              <span class="muted tabular-nums" style="font-size:11px;">({entry.count})</span>
            </button>
          {/each}
        </div>
      {/if}

    {:else}
      <div class="col-filter-popover-title">{pop.title}</div>
      {#each pop.options as opt (opt.value)}
        <button
          type="button"
          class="col-filter-opt"
          class:active={opt.active}
          onclick={() => pop.onSelect(opt.value)}
        >
          <span>{opt.label}</span>
          <span>{opt.active ? "✓" : ""}</span>
        </button>
      {/each}
    {/if}
  </div>
{/if}
