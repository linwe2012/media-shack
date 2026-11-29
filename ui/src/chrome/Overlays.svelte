<script lang="ts">
  import Profiles from './Profiles.svelte';
  import TrashPlan from './TrashPlan.svelte';
  import ScanProgress from './ScanProgress.svelte';
  import IconShowcase from './IconShowcase.svelte';
  import LivePreview from '../preview/LivePreview.svelte';
  import SamplePreview from '../preview/SamplePreview.svelte';
  import { chromeState, dismissToast } from './chrome.svelte';

  const modal = $derived(chromeState.modal);

  function focusPrompt(input: HTMLInputElement) {
    input.focus();
    input.select();
  }

  // Existing modal bodies can keep their own listeners while they are moved into the Svelte dialog.
  function attachBody(target: HTMLElement, body: HTMLElement) {
    target.append(body);
    return {
      update(next: HTMLElement) {
        target.replaceChildren(next);
      },
    };
  }
</script>

<div id="toast-container" class="toast-container" aria-live="polite">
  {#each chromeState.toasts as toast (toast.id)}
    {@const action = toast.action}
    <div class={`toast-item ${toast.tone}`}>
      <span>{toast.message}</span>
      {#if action}
        <button
          type="button"
          class="btn btn-sm"
          style:background="rgba(255,255,255,0.18)"
          style:color="#fff"
          onclick={() => {
            action.onClick();
            dismissToast(toast.id);
          }}
        >{action.label}</button>
      {/if}
    </div>
  {/each}
</div>

<div id="modal-root" class="modal-backdrop" class:hidden={!chromeState.modal} role="dialog" aria-modal="true" aria-labelledby="modal-title">
  <div id="modal-box" class="modal-box" class:modal-preview={modal?.wide} class:modal-expanded={chromeState.modalExpanded}>
    {#if modal}
      <div class="modal-head">
        <h2 id="modal-title">{modal.title}</h2>
        <div class="modal-head-actions">
          {#if modal.wide}
            <button type="button" class="btn btn-ghost btn-sm" title="Toggle larger / fullscreen preview" onclick={() => chromeState.modalExpanded = !chromeState.modalExpanded}>
              {chromeState.modalExpanded ? '⤡ Restore' : '⤢ Expand'}
            </button>
          {/if}
          <button type="button" class="btn btn-ghost btn-sm" aria-label="Close dialog" onclick={modal.close}>×</button>
        </div>
      </div>
      {#key modal}
        {#if modal.body instanceof HTMLElement}
          <div class="modal-body" use:attachBody={modal.body}></div>
        {:else}
          <div class="modal-body">
            {#if modal.body.kind === "sample"}
              <SamplePreview jobId={modal.body.jobId} sourcePath={modal.body.sourcePath} duration={modal.body.duration} initialSample={modal.body.initialSample} />
            {:else if modal.body.kind === "live"}
              <LivePreview jobId={modal.body.jobId} duration={modal.body.duration} progress={modal.body.progress} />
            {:else if modal.body.kind === "trashPlan"}
              <TrashPlan plan={modal.body.plan} />
            {:else if modal.body.kind === "scan"}
              <ScanProgress queueName={modal.body.queueName} progress={modal.body.progress} />
            {:else if modal.body.kind === "profiles"}
              <Profiles profiles={modal.body.profiles} save={modal.body.save} remove={modal.body.remove} />
            {:else if modal.body.kind === "prompt"}
              {@const field = modal.body}
              <form onsubmit={(event) => { event.preventDefault(); void field.submit(); }}>
                <div class="field">
                  <label for="prm-input">{field.label}</label>
                  <input type="text" id="prm-input" class="full-input" bind:value={field.value} use:focusPrompt />
                </div>
                <button type="submit" class="hidden">Save</button>
              </form>
            {:else}
              <IconShowcase />
            {/if}
          </div>
        {/if}
      {/key}
      <div class="modal-foot">
        {#key modal}
          {#each modal.buttons as button}
            <!-- svelte-ignore a11y_autofocus (existing explicit action for dialogs) -->
            <button type="button" class={button.cls || 'btn'} disabled={button.disabled} autofocus={button.autofocus} onclick={button.onClick}>
              {button.label}
            </button>
          {/each}
        {/key}
      </div>
    {/if}
  </div>
</div>
