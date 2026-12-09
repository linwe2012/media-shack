<script lang="ts">
  import type { SavePresetModalState } from "../chrome.svelte";

  let { state: model }: { state: SavePresetModalState } = $props();

  const trimmedName = $derived(model.name.trim());
  const matchedPreset = $derived(
    model.existingPresets.find((p) => p.name === trimmedName) ?? null
  );

  function focusInput(input: HTMLInputElement) {
    input.focus();
    input.select();
  }

  function pickPreset(name: string) {
    model.name = name;
  }
</script>

<div class="sidebar-panel-stack" style="gap:12px;">
  <form onsubmit={(event) => { event.preventDefault(); void model.submit(); }}>
    <div class="field">
      <div class="setup-row-between" style="margin-bottom:4px;">
        <label for="prm-save-preset-name" style="margin:0;">Preset name</label>
        <span class="muted mono" style="font-size:11px;">{model.currentRecipeSummary}</span>
      </div>
      <input
        type="text"
        id="prm-save-preset-name"
        class="full-input"
        placeholder={model.existingPresets.length > 0 ? "Type a new name or select an existing preset below…" : "e.g. Anime 10-bit HEVC"}
        bind:value={model.name}
        use:focusInput
      />
    </div>
    <button type="submit" class="hidden">Save</button>
  </form>

  {#if matchedPreset}
    <div class="banner-card warn" role="status" style="margin:0;padding:8px 10px;font-size:12px;">
      <span>
        Will overwrite existing preset <strong>{matchedPreset.name}</strong>
        <span class="muted">({matchedPreset.summary})</span>.
      </span>
    </div>
  {/if}

  {#if model.existingPresets.length > 0}
    <div class="field-block" style="gap:6px;">
      <span class="field-label">Or select an existing preset to overwrite</span>
      <div
        role="listbox"
        aria-label="Existing saved presets"
        style="max-height:200px;overflow-y:auto;display:flex;flex-direction:column;gap:5px;padding:2px;"
      >
        {#each model.existingPresets as preset (preset.id)}
          {@const selected = preset.name === trimmedName}
          <button
            type="button"
            role="option"
            aria-selected={selected}
            class="fwd-tab-card"
            class:active={selected}
            style="padding:8px 10px;gap:2px;"
            onclick={() => pickPreset(preset.name)}
          >
            <div class="fwd-tab-card-top" style="font-size:12px;">
              <strong class="truncate">{preset.name}</strong>
              <span class="fwd-tab-check" aria-hidden="true">{selected ? "✓ Overwrite" : ""}</span>
            </div>
            <div class="fwd-tab-card-meta">
              <span class="mono truncate">{preset.summary}</span>
            </div>
          </button>
        {/each}
      </div>
    </div>
  {/if}
</div>
