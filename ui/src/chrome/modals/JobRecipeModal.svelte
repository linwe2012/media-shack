<script lang="ts">
  import type { JobRecipeModalState } from "../chrome.svelte";
  import RecipeControls from "../../setup/RecipeControls.svelte";

  interface Props {
    state: JobRecipeModalState;
  }

  let { state: modal }: Props = $props();
</script>

<div class="job-recipe-modal">
  <div class="job-recipe-meta">
    <div class="job-recipe-file" title={modal.fileName}>
      <strong>{modal.fileName}</strong>
    </div>
    <span class="badge">{modal.statusLabel}</span>
  </div>

  {#if !modal.isEditable}
    <div class="banner-card info" style="margin-bottom:10px;font-size:12px;line-height:1.45;">
      <span>
        {#if modal.canRequeue}
          Editing here won't change the existing job — changes apply only when you click <strong>Re-queue with Recipe</strong>.
        {:else}
          {modal.requeueBlockedReason || "Original source is unavailable; viewing recipe details only."}
        {/if}
      </span>
    </div>
  {:else if !modal.canRequeue && modal.requeueBlockedReason}
    <div class="banner-card warn" style="margin-bottom:10px;font-size:12px;line-height:1.45;">
      <span>{modal.requeueBlockedReason}</span>
    </div>
  {/if}

  <div class="job-recipe-scroll">
    <div class="sidebar-panel-stack" style="gap:10px;">
      <RecipeControls
        recipe={modal.recipe}
        compatOverrides={modal.compatOverrides}
        presets={modal.presets}
        idPrefix="jrm-"
        onUpdateRecipe={modal.onUpdateRecipe}
        onUpdateCompat={modal.onUpdateCompat}
        onChoosePreset={modal.onChoosePreset}
      />

      <div class="field-block">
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
  </div>
</div>

<style>
  .job-recipe-modal {
    display: flex;
    flex-direction: column;
    gap: 8px;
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
  .job-recipe-scroll {
    max-height: 58vh;
    overflow-y: auto;
    padding-right: 4px;
  }
</style>
