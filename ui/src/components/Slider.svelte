<script lang="ts" module>
  export interface SliderPreset {
    label: string;
    value: number;
  }
</script>

<script lang="ts">
  interface Props {
    id?: string;
    value: number;
    min: number;
    max: number;
    step?: number;
    label?: string;
    valueDisplay?: string;
    ariaLabel?: string;
    presets?: SliderPreset[];
    disabled?: boolean;
    className?: string;
    oninput?: (value: number) => void;
    onchange?: (value: number) => void;
  }

  let {
    id,
    value = $bindable(),
    min,
    max,
    step = 1,
    label,
    valueDisplay,
    ariaLabel,
    presets = [],
    disabled = false,
    className = '',
    oninput,
    onchange,
  }: Props = $props();

  let pct = $derived(
    max > min ? Math.max(0, Math.min(100, ((value - min) / (max - min)) * 100)) : 0
  );

  function applyValue(next: number, commit = false) {
    value = next;
    oninput?.(next);
    if (commit) onchange?.(next);
  }
</script>

<div class="ui-slider-field {className}">
  {#if label || valueDisplay}
    <div class="ui-slider-head">
      {#if label}<span class="ui-slider-label">{label}</span>{/if}
      {#if valueDisplay}<span class="ui-slider-val">{valueDisplay}</span>{/if}
    </div>
  {/if}
  <input
    {id}
    type="range"
    class="ui-slider"
    {min}
    {max}
    {step}
    {value}
    {disabled}
    aria-label={ariaLabel ?? label}
    style="--range-pct: {pct}%"
    oninput={(e) => applyValue(Number(e.currentTarget.value), false)}
    onchange={(e) => onchange?.(Number(e.currentTarget.value))}
  />
  {#if presets.length > 0}
    <div class="ui-slider-presets">
      {#each presets as preset (preset.value)}
        <button
          type="button"
          class="ui-slider-preset"
          class:active={Math.abs(value - preset.value) < 1e-6}
          {disabled}
          onclick={() => applyValue(preset.value, true)}
        >
          {preset.label}
        </button>
      {/each}
    </div>
  {/if}
</div>
