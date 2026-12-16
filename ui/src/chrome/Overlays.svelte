<script lang="ts">
  import FileVerification from './FileVerification.svelte';
  import CommandPalette from './CommandPalette.svelte';
  import Profiles from './Profiles.svelte';
  import TrashPlan from './TrashPlan.svelte';
  import ScanProgress from './ScanProgress.svelte';
  import LivePreview from '../preview/LivePreview.svelte';
  import SamplePreview from '../preview/SamplePreview.svelte';
  import ForwardModal from './modals/ForwardModal.svelte';
  import ReviewOriginalsModal from './modals/ReviewOriginalsModal.svelte';
  import StagedCompareModal from './modals/StagedCompareModal.svelte';
  import ResolveStagedModal from './modals/ResolveStagedModal.svelte';
  import BatchResolveModal from './modals/BatchResolveModal.svelte';
  import SavePresetModal from './modals/SavePresetModal.svelte';
  import JobRecipeModal from './modals/JobRecipeModal.svelte';
  import { chromeState, dismissToast, setToastInteraction } from './chrome.svelte';

  const modal = $derived(chromeState.modal);
  let modalBoxEl: HTMLDivElement | null = $state(null);
  let previousFocus: HTMLElement | null = null;
  let copiedToastId = $state<number | null>(null);

  async function copyToastMessage(id: number, message: string) {
    try {
      await navigator.clipboard.writeText(message);
      copiedToastId = id;
      setTimeout(() => {
        if (copiedToastId === id) copiedToastId = null;
      }, 1500);
    } catch {
      // Ignore clipboard failures
    }
  }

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
    const activeModalKey = modal ? (modal.sessionId ?? modal) : null;
    if (activeModalKey !== null) {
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
      if (!activeModal.removalProgress) activeModal.close();
      return;
    }
    // Paging must work from the fixed header and footer as well as inside the body.
    // Leave native text editing, range/select navigation and shortcuts alone.
    if (modalBoxEl?.matches('.modal-recipe, .modal-review') &&
        !event.defaultPrevented && !event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey &&
        ['PageUp', 'PageDown', 'Home', 'End'].includes(event.key) &&
        !(event.target instanceof Element && event.target.closest('input, textarea, select, [contenteditable]'))) {
      const body = modalBoxEl.querySelector<HTMLElement>('.modal-body');
      if (body) {
        event.preventDefault();
        event.stopPropagation();
        const page = Math.max(1, body.clientHeight - 24);
        if (event.key === 'Home') body.scrollTop = 0;
        else if (event.key === 'End') body.scrollTop = body.scrollHeight;
        else body.scrollTop += event.key === 'PageUp' ? -page : page;
        return;
      }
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
</script>

<div id="toast-container" class="toast-container" aria-live="polite" aria-relevant="additions text">
  {#each Object.entries(chromeState.fileVerifications) as [id, entry] (id)}
    <div class="toast-item info">
      <div class="toast-msg" style="width:100%;min-width:0;">
        <strong>{entry.label}</strong>
        <FileVerification p={entry.progress} />
      </div>
    </div>
  {/each}
  {#if chromeState.queueLaunch}
    <div class="toast-item info" role="status" aria-busy="true">
      <span class="toast-msg">{chromeState.queueLaunch}</span>
    </div>
  {/if}
  {#each chromeState.toasts as toast (toast.id)}
    {@const action = toast.action}
    <div class={`toast-item ${toast.tone}`} data-notice-id={toast.id}
      role="group" aria-label="Notification" class:is-expiring={toast.fading}
      onpointerenter={() => setToastInteraction(toast.id, 'hover', true)}
      onpointerleave={() => setToastInteraction(toast.id, 'hover', false)}
      onfocusin={() => setToastInteraction(toast.id, 'focus', true)}
      onfocusout={(event) => {
        if (!(event.relatedTarget instanceof Node) || !event.currentTarget.contains(event.relatedTarget)) {
          setToastInteraction(toast.id, 'focus', false);
        }
      }}>
      <span class="toast-msg">{toast.message}</span>
      <div class="toast-actions">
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
        <button
          type="button"
          class="toast-copy-btn"
          title="Copy message"
          onclick={() => void copyToastMessage(toast.id, toast.message)}
        >{copiedToastId === toast.id ? 'Copied' : 'Copy'}</button>
        <button
          type="button"
          class="toast-close-btn"
          title="Dismiss"
          aria-label="Dismiss message"
          onclick={() => dismissToast(toast.id)}
        >×</button>
      </div>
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
    class:modal-recipe={modal?.body.kind === "jobRecipe"}
    class:modal-review={modal?.body.kind === "reviewOriginals" || modal?.body.kind === "resolveStaged" || modal?.body.kind === "batchResolve"}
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
          <button type="button" class="btn btn-ghost btn-sm" aria-label="Close dialog" disabled={Boolean(modal.removalProgress)} onclick={modal.close}>×</button>
        </div>
      </div>
      {#key modal.sessionId ?? modal}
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
          {:else if modal.body.kind === "savePreset"}
            <SavePresetModal state={modal.body.state} />
          {:else if modal.body.kind === "message"}
            {#each modal.body.paragraphs as p, idx (idx)}
              <p
                class:muted={p.muted}
                style={p.compact ? "margin:0 0 8px;font-size:12.5px;line-height:1.5;" : (p.muted ? "margin:0;font-size:11.5px;line-height:1.45;" : undefined)}
              >
                {#each p.segments as seg, sIdx (sIdx)}
                  {#if seg.bold}
                    <strong>{seg.text}</strong>
                  {:else}
                    {seg.text}
                  {/if}
                {/each}
              </p>
            {/each}
          {:else if modal.body.kind === "replaceLarger"}
            {@const rl = modal.body.state}
            {@const isReviewMode = Boolean(rl.reviewToken)}
            {@const effectivePerm = rl.permanentDelete}
            <div class="replace-warn-summary">
              {#if isReviewMode}
                <p style="margin:0;">
                  Replace original <strong>{rl.srcName}</strong> with the current output <strong>{rl.destName}</strong>?
                </p>
                {#if rl.reviewReason}
                  <div class="replace-warn-callout">
                    <span>{rl.reviewReason}</span>
                  </div>
                {/if}
              {:else if rl.isLarger}
                <p style="margin:0;">
                  The encoded output <strong>{rl.destName}</strong> is larger than the original file <strong>{rl.srcName}</strong>.
                </p>
                <div class="replace-warn-callout">
                  <span class="tabular-nums">{rl.inputBytesLabel} → {rl.outputBytesLabel}</span>
                  <span class="replace-warn-delta">+{rl.pctLarger}% larger (+{rl.diffBytesLabel})</span>
                </div>
              {:else}
                <p style="margin:0;">
                  Replace original <strong>{rl.srcName}</strong> with the current output <strong>{rl.destName}</strong>?
                </p>
                {#if rl.hasSizes}
                  <div class="replace-warn-callout" style="border-color:var(--border-subtle);background:var(--surface-2);">
                    <span class="tabular-nums">{rl.inputBytesLabel} → {rl.outputBytesLabel}</span>
                    {#if rl.savedPct > 0}
                      <span class="tabular-nums" style="color:var(--ok);font-weight:600;">−{rl.savedPct}% (−{rl.savedBytesLabel})</span>
                    {/if}
                  </div>
                {/if}
              {/if}
              <p class="muted" style="margin:0;font-size:12px;">
                {#if rl.keepBackup || (!rl.trashSupported && !effectivePerm)}
                  If you continue, a backup of the original file will be kept and this output will replace it in the original folder.
                {:else if effectivePerm}
                  If you continue, the original file will be <strong>permanently deleted</strong> and replaced by this output in the original folder.
                {:else}
                  If you continue, the original file will be moved to OS Trash and replaced by this output in the original folder.
                {/if}
              </p>
              {#if effectivePerm && !isReviewMode}
                <p class="muted">Replace checks samples of the original, not every byte.</p>
              {/if}
              {#if !isReviewMode}
                <div class="replace-warn-pref" style="display:flex;flex-direction:column;gap:8px;">
                  <label
                    class="inline-row"
                    style="gap:8px;font-size:12px;cursor:pointer;"
                    title={rl.lockedPermanentDelete ? "OS Trash is unavailable on this share" : rl.trashSupported ? "When unchecked, moves the original file to OS Trash instead of deleting it permanently" : "When unchecked, keeps a backup of the original instead of deleting it"}
                  >
                    <input
                      type="checkbox"
                      checked={effectivePerm}
                      disabled={rl.lockedPermanentDelete}
                      onchange={(e) => {
                        rl.permanentDelete = e.currentTarget.checked;
                        if (rl.permanentDelete) rl.dontAskAgain = false;
                      }}
                    />
                    <span>Permanently delete original</span>
                  </label>
                  {#if !rl.trashSupported && (!rl.lockedPermanentDelete || rl.trashNote)}
                    <span class="muted" style="font-size:11px;margin-left:22px;">
                      {rl.trashNote || "OS Trash is unavailable. Keep a backup of the original."}
                    </span>
                  {/if}
                  <label class="inline-row" style="gap:8px;font-size:12px;">
                    <input type="checkbox" bind:checked={rl.dontAskAgain}
                      disabled={rl.lockedPermanentDelete ? !rl.backupScopeKey : effectivePerm || !rl.trashSupported} />
                    <span>{!rl.trashSupported
                      ? "Don't ask again for permanent replacement"
                      : (rl.isLarger ? "Don't ask again when replacing with a larger output" : "Don't ask again when replacing originals")}</span>
                  </label>
                  {#if !rl.trashSupported && !rl.backupScopeKey}
                    <small class="muted">This share or the file sizes couldn't be verified. Replace will still ask.</small>
                  {/if}
                  {#if rl.dontAskAgain && ((rl.trashSupported && !effectivePerm) || rl.lockedPermanentDelete)}
                    <div class="replace-warn-scope-row">
                      <div class="mode-switcher mode-switcher-sm" role="group" aria-label="Don't ask again duration">
                        <button
                          type="button"
                          class="tab-mode-btn"
                          class:active={rl.scope === "session"}
                          aria-pressed={rl.scope === "session"}
                          onclick={() => { rl.scope = "session"; }}
                        >This session</button>
                        <button
                          type="button"
                          class="tab-mode-btn"
                          class:active={rl.scope === "forever"}
                          aria-pressed={rl.scope === "forever"}
                          onclick={() => { rl.scope = "forever"; }}
                        >{rl.lockedPermanentDelete ? "Permanently" : "Forever"}</button>
                        {#if rl.lockedPermanentDelete}
                          <button
                            type="button"
                            class="tab-mode-btn"
                            class:active={rl.scope === "share"}
                            aria-pressed={rl.scope === "share"}
                            onclick={() => { rl.scope = "share"; }}
                          >On this share</button>
                        {/if}
                      </div>
                      <span class="muted" style="font-size:11px;">You can turn this back on in Settings.</span>
                    </div>
                  {/if}
                </div>
              {/if}
            </div>
          {:else if modal.body.kind === "jobRecipe"}
            <JobRecipeModal state={modal.body.state} />
          {:else if modal.body.kind === "retryPreset"}
            {@const rp = modal.body.state}
            <p class="muted" style="margin-bottom:10px;">
              Choose a saved preset to retry <strong>{rp.fileName}</strong>:
            </p>
            <div class="col-list" style="display:flex;flex-direction:column;gap:6px;">
              {#each rp.presets as p (`${p.kind}:${p.id}`)}
                <button
                  type="button"
                  class="btn btn-secondary"
                  style="justify-content:space-between;"
                  onclick={() => rp.onPick(p.kind, p.id)}
                >
                  <strong>{p.name}</strong>
                  <span class="muted mono">{p.summary}</span>
                </button>
              {/each}
            </div>
          {:else if modal.body.kind === "tools"}
            {@const t = modal.body.state}
            {#if t.caps}
              <p><strong>ffmpeg:</strong> <span class="mono">{t.caps.ffmpegPath}</span><br /><span class="muted">{t.caps.ffmpegVersion}</span></p>
              <p><strong>ffprobe:</strong> <span class="mono">{t.caps.ffprobePath}</span><br /><span class="muted">{t.caps.ffprobeVersion}</span></p>
              <p><strong>Available encoders:</strong> {t.caps.codecsLabel}</p>
            {:else}
              <p><strong>Status:</strong> {t.statusError}</p>
              {#if t.repairHint}
                <p>{t.repairHint}</p>
              {/if}
            {/if}
            {#if t.toolsError}
              <p style="margin-top:8px;color:var(--err);"><strong>Configuration error:</strong> {t.toolsError}</p>
            {:else if t.downloadingLabel}
              <p id="tools-modal-dl-status" style="margin-top:8px;color:var(--accent-text);"><strong>Downloading:</strong> {t.downloadingLabel}</p>
            {:else if t.downloadError}
              <p role="alert" style="margin-top:8px;color:var(--err);"><strong>Download error:</strong> {t.downloadError}</p>
            {/if}
          {:else if modal.body.kind === "forward"}
            <ForwardModal state={modal.body.state} />
          {:else if modal.body.kind === "reviewOriginals"}
            <ReviewOriginalsModal state={modal.body.state} />
          {:else if modal.body.kind === "preflight"}
            {@const pf = modal.body.state}
            {#if pf.blockingErrors.length > 0}
              <div class="banner-card warn" style="border-color:rgba(239,68,68,0.45);background:rgba(239,68,68,0.08);margin-bottom:10px;">
                <div style="flex:1;min-width:0;">
                  <strong>Blocking Preflight Issues:</strong>
                  <ul style="margin:4px 0 0 18px;padding:0;font-size:12px;">
                    {#each pf.blockingErrors as err, idx (idx)}
                      <li>{err}</li>
                    {/each}
                  </ul>
                </div>
                <button type="button" class="btn btn-sm btn-secondary" style="flex-shrink:0;" onclick={pf.onReloadFfprobe}>Reload ffprobe data</button>
              </div>
            {/if}
            {#if pf.warnings.length > 0}
              <div class="banner-card warn" style="margin-bottom:10px;">
                <div>
                  <strong>Filesystem &amp; Safety Advisories:</strong>
                  <ul style="margin:4px 0 0 18px;padding:0;font-size:12px;">
                    {#each pf.warnings as w, idx (idx)}
                      <li>{w}</li>
                    {/each}
                  </ul>
                </div>
              </div>
            {/if}
            {#if pf.previews.length > 0}
              <div style="max-height:52vh;overflow:auto;">
                <table class="transcode-table">
                  <thead>
                    <tr><th>Source</th><th>Resolved Output Path</th><th>FS</th><th>Check</th></tr>
                  </thead>
                  <tbody>
                    {#each pf.previews as p, idx (`${p.sourcePath}-${idx}`)}
                      <tr>
                        <td class="mono" style="font-size:11px;word-break:break-all;">{p.sourcePath}</td>
                        <td class="mono" style="font-size:11px;word-break:break-all;{p.error ? 'color:var(--danger,#ef4444);' : ''}">{p.destinationPath}</td>
                        <td style="font-size:11px;white-space:nowrap;">{p.fsLabel}</td>
                        <td style="font-size:11px;">
                          {#if p.error}
                            <span class="badge badge-err">{p.error}</span>
                          {:else if p.targetExists}
                            <span class="badge badge-warn">{p.isReplace ? "Replace" : "Exists"}</span>
                          {:else}
                            <span class="badge badge-ok">Ready</span>
                          {/if}
                        </td>
                      </tr>
                    {/each}
                  </tbody>
                </table>
              </div>
            {:else}
              <p class="muted">No pending files in this tab yet.</p>
            {/if}
          {:else if modal.body.kind === "stagedCompare"}
            <StagedCompareModal state={modal.body.state} />
          {:else if modal.body.kind === "resolveStaged"}
            <ResolveStagedModal state={modal.body.state} />
          {:else if modal.body.kind === "batchResolve"}
            <BatchResolveModal state={modal.body.state} />
          {/if}
        </div>
      {/key}
      {#if modal.removalProgress}
        <div style="padding:4px 18px 12px;"><FileVerification p={modal.removalProgress} /></div>
      {/if}
      <div class="modal-foot">
        {#key modal.sessionId ?? modal}
          {#each modal.buttons as button, idx (idx)}
            <!-- svelte-ignore a11y_autofocus (existing explicit action for dialogs) -->
            <button
              type="button"
              class={button.getCls?.() ?? button.cls ?? 'btn'}
              disabled={Boolean(modal.removalProgress) || (button.getDisabled?.() ?? button.disabled)}
              autofocus={button.autofocus}
              onclick={button.onClick}
            >
              {button.getLabel?.() ?? button.label}
            </button>
          {/each}
        {/key}
      </div>
    {/if}
  </div>
</div>

<CommandPalette />
