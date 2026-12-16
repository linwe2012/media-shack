<script lang="ts">
  import ReviewPages from "../../components/ReviewPages.svelte";
  import { MODES, type WorkspaceMode } from "../modes";
  import type { ForwardModalState } from "../chrome.svelte";

  let { state: model }: { state: ForwardModalState } = $props();

  let nameInputEl: HTMLInputElement | null = $state(null);
  let userEditedName = $state(false);

  function selectTarget(id: string) {
    model.selectedTargetId = id;
    if (id === "__new__") {
      queueMicrotask(() => nameInputEl?.focus());
    }
  }

  function selectMode(mode: WorkspaceMode) {
    model.selectedNewMode = mode;
    if (!userEditedName) {
      model.newTabName = model.defaultNameForMode(mode);
    }
  }
</script>

<div class="sidebar-panel-stack">
  <div class="inline-row" style="justify-content:space-between;font-size:12px;">
    <span class="muted">
      Forwarding <strong style="color:var(--text);">{model.count}</strong> {model.label} from "{model.sourceTabName}"
    </span>
    <span class="muted tabular-nums">{model.totalBytesLabel}</span>
  </div>
  {#if model.onToggleOriginals}
    <div class="inline-row">
      <button type="button" class="btn btn-ghost btn-sm" onclick={model.onToggleOriginals} disabled={model.submitting}>
        {model.usingOutput ? "Use originals instead" : "Use outputs instead"}
      </button>
    </div>
  {/if}
  <ReviewPages label="forwarding files" items={model.items} size={100}>
    {#snippet children(items)}
      <div style="max-height:140px;overflow-y:auto;padding:8px 10px;border-radius:10px;background:var(--surface-2);border:1px solid var(--border);display:flex;flex-direction:column;gap:5px;">
        {#each items as item, idx (`${item.name}-${idx}`)}
          <div class="inline-row" style="justify-content:space-between;font-size:11.5px;gap:10px;">
            <span class="truncate" title={item.name} style="font-weight:500;">{item.name}</span>
            <span class="muted tabular-nums" style="flex-shrink:0;">{item.bytesLabel}</span>
          </div>
        {/each}
      </div>
    {/snippet}
  </ReviewPages>
  <div class="field-block">
    <span class="field-label">Destination Tab</span>
    <div class="fwd-tab-grid" role="radiogroup" aria-label="Destination Tab">
      {#each model.otherTabs as ot (ot.id)}
        {@const isSel = model.selectedTargetId === ot.id}
        <button
          type="button"
          disabled={model.submitting}
          class="fwd-tab-card"
          class:active={isSel}
          role="radio"
          aria-checked={isSel}
          onclick={() => selectTarget(ot.id)}
          ondblclick={() => {
            model.selectedTargetId = ot.id;
            void model.onSubmit();
          }}
        >
          <div class="fwd-tab-card-top">
            <span class="inline-row min-w-0" style="gap:6px;">
              <svg width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.9" viewBox="0 0 24 24" style="flex-shrink:0;">
                <path stroke-linecap="round" stroke-linejoin="round" d={ot.iconPath} />
              </svg>
              <strong class="truncate">{ot.name}</strong>
            </span>
            <span class="fwd-tab-check" aria-hidden="true">{isSel ? "✓" : ""}</span>
          </div>
          <div class="fwd-tab-card-meta">
            <span>{ot.modeLabel}</span>
            <span class="tabular-nums">{ot.count} item{ot.count === 1 ? "" : "s"}</span>
          </div>
        </button>
      {/each}
      <button
        type="button"
        disabled={model.submitting}
        class="fwd-tab-card is-new"
        class:active={model.selectedTargetId === "__new__"}
        role="radio"
        aria-checked={model.selectedTargetId === "__new__"}
        onclick={() => selectTarget("__new__")}
      >
        <div class="fwd-tab-card-top">
          <span class="inline-row min-w-0" style="gap:6px;">
            <svg width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" viewBox="0 0 24 24" style="flex-shrink:0;">
              <path stroke-linecap="round" stroke-linejoin="round" d="M12 5v14m7-7H5" />
            </svg>
            <strong>New Tab</strong>
          </span>
          <span class="fwd-tab-check" aria-hidden="true">{model.selectedTargetId === "__new__" ? "✓" : ""}</span>
        </div>
        <div class="fwd-tab-card-meta">
          <span>Create fresh workspace tab</span>
        </div>
      </button>
    </div>
  </div>
  {#if model.selectedTargetId === "__new__"}
    <div id="fwd-new-row" class="sidebar-panel-stack" style="gap:10px;padding-top:2px;">
      <div class="field-block">
        <label class="field-label" for="fwd-new-name">New Tab Name</label>
        <input
          disabled={model.submitting}
          id="fwd-new-name"
          bind:this={nameInputEl}
          class="full-input"
          type="text"
          bind:value={model.newTabName}
          oninput={() => { userEditedName = true; }}
        />
      </div>
      <div class="field-block">
        <span class="field-label">Action Mode</span>
        <div class="mode-switcher" style="width:100%;display:grid;grid-template-columns:repeat(5,1fr);">
          {#each (["explore", "encode", "edit", "organize", "repair"] as const) as m (m)}
            <button
              type="button"
              disabled={model.submitting}
              class="tab-mode-btn"
              class:active={model.selectedNewMode === m}
              style="justify-content:center;"
              onclick={() => selectMode(m)}
            >{MODES[m].label}</button>
          {/each}
        </div>
      </div>
    </div>
  {/if}
</div>
