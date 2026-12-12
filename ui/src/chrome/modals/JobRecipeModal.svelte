<script lang="ts">
  import type { JobRecipeModalState } from "../chrome.svelte";
  import RecipeControls from "../../setup/RecipeControls.svelte";

  interface Props {
    state: JobRecipeModalState;
  }

  let { state: modal }: Props = $props();

  let collapsed = $state<Record<string, boolean>>({});
  let scrollEl: HTMLDivElement | null = $state(null);

  const hasPresets = $derived(modal.presets.length > 0);
  const isEncode = $derived(modal.recipe.family !== "remux");

  const jumpSections = $derived.by(() => {
    const items: Array<{ key: string; label: string; id: string }> = [];
    if (hasPresets) {
      items.push({ key: "presets", label: "Presets", id: "jrm-sec-presets" });
    }
    items.push({ key: "format", label: "Format & Quality", id: "jrm-sec-format" });
    if (isEncode) {
      items.push({ key: "processing", label: "Video Processing", id: "jrm-sec-processing" });
    }
    items.push({ key: "advanced", label: "Advanced & Compat", id: "jrm-sec-advanced" });
    items.push({ key: "destination", label: "Destination", id: "jrm-sec-destination" });
    return items;
  });

  const destSummary = $derived.by(() => {
    const p = (modal.destinationPath ?? "").trim();
    if (!p) return "Auto-generate";
    const parts = p.split(/[\\/]/);
    return parts[parts.length - 1] || p;
  });

  function toggleSection(key: string) {
    collapsed[key] = !collapsed[key];
  }

  function jumpToSection(key: string, elementId: string) {
    if (collapsed[key]) {
      collapsed[key] = false;
    }
    requestAnimationFrame(() => {
      const target = document.getElementById(elementId);
      if (target) {
        target.scrollIntoView({ behavior: "smooth", block: "start" });
      }
    });
  }
</script>

<div class="job-recipe-modal">
  <div class="job-recipe-meta">
    <div class="job-recipe-file" title={modal.fileName}>
      <strong>{modal.fileName}</strong>
    </div>
    <span class="badge">{modal.statusLabel}</span>
  </div>

  {#if !modal.isEditable}
    <div class="banner-card info" style="font-size:12px;line-height:1.45;">
      <span>
        {#if modal.canRequeue}
          Editing here won't change the existing job — changes apply only when you click <strong>Re-queue with Recipe</strong>.
        {:else}
          {modal.requeueBlockedReason || "Original source is unavailable; viewing recipe details only."}
        {/if}
      </span>
    </div>
  {:else if !modal.canRequeue && modal.requeueBlockedReason}
    <div class="banner-card warn" style="font-size:12px;line-height:1.45;">
      <span>{modal.requeueBlockedReason}</span>
    </div>
  {/if}

  <nav class="jrm-jump-bar" aria-label="Jump to recipe section">
    <span class="jrm-jump-label">Jump to</span>
    <div class="jrm-jump-pills">
      {#each jumpSections as sec (sec.key)}
        <button
          type="button"
          class="jrm-jump-pill"
          class:is-folded={Boolean(collapsed[sec.key])}
          onclick={() => jumpToSection(sec.key, sec.id)}
          title={`Jump to ${sec.label}`}
        >
          {sec.label}
        </button>
      {/each}
    </div>
  </nav>

  <div class="job-recipe-scroll" bind:this={scrollEl}>
    <div class="jrm-scroll-stack">
      <RecipeControls
        layout="settings-cards"
        collapsedSections={collapsed}
        onToggleSection={toggleSection}
        recipe={modal.recipe}
        compatOverrides={modal.compatOverrides}
        presets={modal.presets}
        idPrefix="jrm-"
        onUpdateRecipe={modal.onUpdateRecipe}
        onUpdateCompat={modal.onUpdateCompat}
        onChoosePreset={modal.onChoosePreset}
      />

      <section id="jrm-sec-destination" class="jrm-dest-card">
        <button
          type="button"
          class="jrm-dest-head"
          aria-expanded={!collapsed["destination"]}
          onclick={() => toggleSection("destination")}
        >
          <span class="jrm-dest-head-left">
            <svg
              class="jrm-chevron"
              class:collapsed={Boolean(collapsed["destination"])}
              width="14"
              height="14"
              viewBox="0 0 24 24"
              fill="none"
              stroke="currentColor"
              stroke-width="2"
              stroke-linecap="round"
              stroke-linejoin="round"
              aria-hidden="true"
            ><polyline points="6 9 12 15 18 9"/></svg>
            <span class="jrm-dest-title">Destination</span>
          </span>
          <span class="jrm-dest-summary mono" title={modal.destinationPath}>{destSummary}</span>
        </button>
        {#if !collapsed["destination"]}
          <div class="jrm-dest-body">
            <div class="field-block" style="gap:5px;">
              <label class="field-label" for="jrm-destination-path">
                {modal.isEditable ? "Destination Path" : "Destination Path (optional for re-queue)"}
              </label>
              <input
                id="jrm-destination-path"
                type="text"
                class="full-input mono"
                style="font-size:11.5px;"
                bind:value={modal.destinationPath}
                placeholder="Leave unchanged to auto-generate a non-colliding output path"
              />
              {#if !modal.isEditable}
                <span class="muted" style="font-size:11px;">
                  Leave unchanged to automatically pick a new non-colliding filename for the re-queued copy.
                </span>
              {/if}
            </div>
          </div>
        {/if}
      </section>
    </div>
  </div>
</div>

<style>
  .job-recipe-modal {
    display: flex;
    flex-direction: column;
    gap: 9px;
  }
  .job-recipe-meta {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding-bottom: 6px;
    border-bottom: 1px solid var(--border-subtle);
  }
  .job-recipe-file {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 13px;
  }
  .jrm-jump-bar {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 5px 8px;
    border-radius: 8px;
    border: 1px solid var(--border-subtle);
    background: var(--surface-2);
    flex-wrap: wrap;
  }
  .jrm-jump-label {
    font-size: 10.5px;
    font-weight: 600;
    color: var(--muted);
    white-space: nowrap;
  }
  .jrm-jump-pills {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 4px;
  }
  .jrm-jump-pill {
    padding: 2px 8px;
    border-radius: 999px;
    border: 1px solid var(--border);
    background: var(--surface);
    color: var(--text);
    font-size: 11px;
    font-weight: 500;
    cursor: pointer;
    line-height: 1.45;
    transition: background 120ms ease, border-color 120ms ease, color 120ms ease;
  }
  .jrm-jump-pill:hover {
    border-color: var(--accent-border);
    background: var(--accent-soft);
    color: var(--accent-text);
  }
  .jrm-jump-pill.is-folded {
    color: var(--muted);
    border-style: dashed;
  }
  .job-recipe-scroll {
    max-height: 60vh;
    overflow-y: auto;
    padding-right: 4px;
    scroll-behavior: smooth;
  }
  .jrm-scroll-stack {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .jrm-dest-card {
    border: 1px solid var(--border);
    border-radius: 10px;
    background: var(--surface-2);
    overflow: hidden;
  }
  .jrm-dest-head {
    width: 100%;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 9px 13px;
    border: none;
    background: transparent;
    color: var(--text);
    cursor: pointer;
    text-align: left;
    transition: background 120ms ease;
  }
  .jrm-dest-head:hover {
    background: color-mix(in srgb, var(--text) 4%, transparent);
  }
  .jrm-dest-head-left {
    display: inline-flex;
    align-items: center;
    gap: 7px;
  }
  .jrm-chevron {
    flex-shrink: 0;
    color: var(--muted);
    transition: transform 140ms ease;
  }
  .jrm-chevron.collapsed {
    transform: rotate(-90deg);
  }
  .jrm-dest-title {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--text);
  }
  .jrm-dest-summary {
    font-size: 11px;
    color: var(--muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    max-width: 60%;
  }
  .jrm-dest-body {
    border-top: 1px solid var(--border-subtle);
    padding: 10px 13px 12px;
  }
</style>
