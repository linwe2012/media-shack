<script lang="ts">
  import CommandPalette from './CommandPalette.svelte';
  import Profiles from './Profiles.svelte';
  import TrashPlan from './TrashPlan.svelte';
  import ScanProgress from './ScanProgress.svelte';
  import LivePreview from '../preview/LivePreview.svelte';
  import SamplePreview from '../preview/SamplePreview.svelte';
  import { chromeState, dismissToast } from './chrome.svelte';

  const modal = $derived(chromeState.modal);
  let modalBoxEl: HTMLDivElement | null = $state(null);
  let previousFocus: HTMLElement | null = null;

  const FOCUSABLE_SELECTOR = [
    'a[href]',
    'button:not([disabled])',
    'input:not([disabled]):not([type="hidden"])',
    'select:not([disabled])',
    'textarea:not([disabled])',
    '[tabindex]:not([tabindex="-1"])',
  ].join(', ');

  function getFocusableElements(container: HTMLElement | null): HTMLElement[] {
    if (!container) return [];
    return Array.from(container.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR)).filter(
      (el) => !el.classList.contains('hidden') && el.offsetParent !== null,
    );
  }

  $effect(() => {
    const activeModal = modal;
    if (activeModal) {
      const current = document.activeElement;
      if (current instanceof HTMLElement && (!modalBoxEl || !modalBoxEl.contains(current))) {
        previousFocus = current;
      }
      queueMicrotask(() => {
        if (!modalBoxEl) return;
        const alreadyInside = document.activeElement instanceof HTMLElement && modalBoxEl.contains(document.activeElement);
        if (!alreadyInside) {
          const autoEl = modalBoxEl.querySelector<HTMLElement>('[autofocus]');
          const focusables = getFocusableElements(modalBoxEl);
          (autoEl ?? focusables[0] ?? modalBoxEl).focus();
        }
      });
    } else if (previousFocus) {
      const target = previousFocus;
      previousFocus = null;
      if (target.isConnected) {
        queueMicrotask(() => target.focus());
      }
    }
  });

  function handleModalKeydown(event: KeyboardEvent): void {
    const activeModal = modal;
    if (!activeModal) return;
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      activeModal.close();
      return;
    }
    if (event.key === 'Tab' && modalBoxEl) {
      const focusables = getFocusableElements(modalBoxEl);
      if (focusables.length === 0) {
        event.preventDefault();
        modalBoxEl.focus();
        return;
      }
      const first = focusables[0];
      const last = focusables[focusables.length - 1];
      const active = document.activeElement;
      if (event.shiftKey) {
        if (active === first || active === modalBoxEl || !(active instanceof Node) || !modalBoxEl.contains(active)) {
          event.preventDefault();
          last.focus();
        }
      } else if (active === last || !(active instanceof Node) || !modalBoxEl.contains(active)) {
        event.preventDefault();
        first.focus();
      }
    }
  }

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

<div id="toast-container" class="toast-container" aria-live="polite" aria-relevant="additions text">
  {#each chromeState.toasts as toast (toast.id)}
    {@const action = toast.action}
    <div class={`toast-item ${toast.tone}`} role="status" aria-atomic="true">
      <span>{toast.message}</span>
      {#if action}
        <button
          type="button"
          class="btn btn-sm toast-action-btn"
          onclick={() => {
            action.onClick();
            dismissToast(toast.id);
          }}
        >{action.label}</button>
      {/if}
    </div>
  {/each}
</div>

<div
  id="modal-root"
  class="modal-backdrop"
  class:hidden={!chromeState.modal}
  role="dialog"
  aria-modal="true"
  aria-labelledby="modal-title"
  tabindex="-1"
  onkeydown={handleModalKeydown}
>
  <div
    id="modal-box"
    bind:this={modalBoxEl}
    tabindex="-1"
    class="modal-box"
    class:modal-preview={modal?.wide}
    class:modal-expanded={chromeState.modalExpanded}
  >
    {#if modal}
      <div class="modal-head">
        <h2 id="modal-title">{modal.title}</h2>
        <div class="modal-head-actions">
          {#if modal.wide}
            <button type="button" class="btn btn-ghost btn-sm" title="Toggle larger / fullscreen preview" onclick={() => chromeState.modalExpanded = !chromeState.modalExpanded}>
              {#if chromeState.modalExpanded}
                <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="4 14 10 14 10 20"/><polyline points="20 10 14 10 14 4"/><line x1="14" y1="10" x2="21" y2="3"/><line x1="3" y1="21" x2="10" y2="14"/></svg>
                <span>Restore</span>
              {:else}
                <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="15 3 21 3 21 9"/><polyline points="9 21 3 21 3 15"/><line x1="21" y1="3" x2="14" y2="10"/><line x1="3" y1="21" x2="10" y2="14"/></svg>
                <span>Expand</span>
              {/if}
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
              <LivePreview jobId={modal.body.jobId} duration={modal.body.duration} progress={modal.body.progress} jobStatus={modal.body.jobStatus} />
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
            {/if}
          </div>
        {/if}
      {/key}
      <div class="modal-foot">
        {#key modal}
          {#each modal.buttons as button (button.label)}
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

<CommandPalette />
