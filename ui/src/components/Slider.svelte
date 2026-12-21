<script lang="ts">
  import type { Snippet } from 'svelte';

  export type SliderScale = 'linear' | 'piecewise';

  export interface SliderPreset {
    label: string;
    value: number;
    title?: string;
  }

  let {
    id = undefined,
    value = $bindable(),
    min,
    max,
    step = 1,
    scale = 'linear',
    label = undefined,
    tierLabel = undefined,
    valueDisplay = undefined,
    ariaLabel = undefined,
    presets = [],
    endLabel = undefined,
    hints = undefined,
    disabled = false,
    className = '',
    headerLeft = undefined,
    headerRight = undefined,
    oninput = undefined,
    onchange = undefined,
    onpointerdown = undefined,
    onpointerup = undefined,
    onblur = undefined,
  }: {
    id?: string;
    value: number;
    min: number;
    max: number;
    step?: number;
    scale?: SliderScale;
    label?: string;
    tierLabel?: string;
    valueDisplay?: string;
    ariaLabel?: string;
    presets?: SliderPreset[];
    endLabel?: string;
    hints?: [string, string];
    disabled?: boolean;
    className?: string;
    headerLeft?: Snippet;
    headerRight?: Snippet;
    oninput?: (value: number) => void;
    onchange?: (value: number) => void;
    onpointerdown?: () => void;
    onpointerup?: () => void;
    onblur?: () => void;
  } = $props();

  const clamp = (v: number, lo: number, hi: number): number => Math.min(hi, Math.max(lo, v));

  const stops = $derived.by(() => {
    const raw = [min, ...presets.map((p) => clamp(p.value, min, max)), max];
    raw.sort((a, b) => a - b);
    const dedup: number[] = [];
    for (const v of raw) {
      if (dedup.length === 0 || Math.abs(v - dedup[dedup.length - 1]) > 1e-6) {
        dedup.push(v);
      }
    }
    return dedup;
  });

  function valueToPct(v: number): number {
    const clamped = clamp(v, min, max);
    if (scale === 'piecewise' && stops.length >= 2) {
      const segCount = stops.length - 1;
      for (let i = 0; i < segCount; i += 1) {
        const a = stops[i];
        const b = stops[i + 1];
        if (clamped <= b || i === segCount - 1) {
          const span = b - a;
          const t = span > 1e-6 ? clamp((clamped - a) / span, 0, 1) : 0;
          return ((i + t) / segCount) * 100;
        }
      }
    }
    const span = max - min;
    if (span <= 0) return 0;
    return clamp(((clamped - min) / span) * 100, 0, 100);
  }

  function pctToValue(p: number): number {
    const ratio = clamp(p / 100, 0, 1);
    let raw: number;
    if (scale === 'piecewise' && stops.length >= 2) {
      const segCount = stops.length - 1;
      const scaled = ratio * segCount;
      const idx = Math.min(Math.floor(scaled), segCount - 1);
      const t = scaled - idx;
      raw = stops[idx] + t * (stops[idx + 1] - stops[idx]);
    } else {
      raw = min + ratio * (max - min);
    }
    const snapped = step > 0 ? min + Math.round((raw - min) / step) * step : raw;
    // Normalize tiny floating-point noise for fractional steps.
    const rounded = Number(snapped.toFixed(6));
    return clamp(rounded, min, max);
  }

  const pct = $derived(valueToPct(value));
  const showEndLabel = $derived(
    Boolean(endLabel) && !presets.some((p) => Math.abs(p.value - max) < 1e-6),
  );
  const showHeader = $derived(
    Boolean(headerLeft || headerRight || label || tierLabel || valueDisplay),
  );

  function applyValue(next: number, commit: boolean): void {
    const clamped = clamp(next, min, max);
    value = clamped;
    oninput?.(clamped);
    if (commit) onchange?.(clamped);
  }

  function handleRangeInput(e: Event): void {
    const raw = Number((e.currentTarget as HTMLInputElement).value);
    const next = scale === 'piecewise' ? pctToValue(raw / 10) : raw;
    applyValue(next, false);
  }

  function handleRangeChange(e: Event): void {
    const raw = Number((e.currentTarget as HTMLInputElement).value);
    const next = scale === 'piecewise' ? pctToValue(raw / 10) : raw;
    applyValue(next, true);
  }
</script>

<div class="ui-slider-field {className}">
  {#if showHeader}
    <div class="ui-slider-head">
      <div class="ui-slider-head-left">
        {#if headerLeft}
          {@render headerLeft()}
        {:else if label}
          <label class="ui-slider-label" for={id}>{label}</label>
        {/if}
      </div>
      <div class="ui-slider-head-right">
        {#if headerRight}
          {@render headerRight()}
        {:else}
          {#if tierLabel}
            <span class="ui-slider-tier">{tierLabel}</span>
          {/if}
          {#if valueDisplay !== undefined}
            <span class="ui-slider-val-pill">{valueDisplay}</span>
          {/if}
        {/if}
      </div>
    </div>
  {/if}

  <div class="ui-slider-track-wrap" class:is-disabled={disabled}>
    <div class="ui-slider-track" aria-hidden="true">
      <div class="ui-slider-fill" style="width: {pct}%"></div>
      {#each presets as preset (preset.value)}
        {@const dotPct = valueToPct(preset.value)}
        <span
          class="ui-slider-dot"
          class:is-filled={preset.value <= value + 1e-6}
          style="left: calc(7.5px + (100% - 15px) * {dotPct / 100})"
        ></span>
      {/each}
    </div>

    {#if scale === 'piecewise'}
      <input
        {id}
        class="ui-slider"
        type="range"
        min={0}
        max={1000}
        step={1}
        value={Math.round(pct * 10)}
        {disabled}
        aria-label={ariaLabel ?? label}
        aria-valuemin={min}
        aria-valuemax={max}
        aria-valuenow={value}
        aria-valuetext={valueDisplay ?? String(value)}
        oninput={handleRangeInput}
        onchange={handleRangeChange}
        {onpointerdown}
        {onpointerup}
        {onblur}
      />
    {:else}
      <input
        {id}
        class="ui-slider"
        type="range"
        {min}
        {max}
        {step}
        {value}
        {disabled}
        aria-label={ariaLabel ?? label}
        aria-valuetext={valueDisplay ?? String(value)}
        oninput={handleRangeInput}
        onchange={handleRangeChange}
        {onpointerdown}
        {onpointerup}
        {onblur}
      />
    {/if}
  </div>

  {#if presets.length > 0 || showEndLabel}
    <div class="ui-slider-markers" role="group" aria-label="{label ?? ariaLabel ?? 'Slider'} quick values">
      {#each presets as preset (preset.value)}
        {@const mPct = valueToPct(preset.value)}
        {@const isStart = mPct <= 1}
        {@const isEnd = mPct >= 99}
        <button
          type="button"
          class="ui-slider-marker"
          class:is-start={isStart}
          class:is-end={isEnd}
          class:active={Math.abs(value - preset.value) < 1e-6}
          style={isStart || isEnd ? undefined : `left: calc(7.5px + (100% - 15px) * ${mPct / 100})`}
          title={preset.title}
          {disabled}
          onclick={() => applyValue(preset.value, true)}
        >
          {preset.label}
        </button>
      {/each}
      {#if showEndLabel && endLabel}
        <button
          type="button"
          class="ui-slider-end-label"
          class:active={Math.abs(value - max) < 1e-6}
          title="Set to maximum ({endLabel})"
          {disabled}
          onclick={() => applyValue(max, true)}
        >
          {endLabel}
        </button>
      {/if}
    </div>
  {/if}

  {#if hints}
    <div class="crf-hints">
      <span>{hints[0]}</span>
      <span>{hints[1]}</span>
    </div>
  {/if}
</div>
