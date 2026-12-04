<script lang="ts">
  import { chromeState, showToast } from '../chrome/chrome.svelte';
  import { settingsView } from '../settings-view.svelte';
  import { formatBytes, formatDuration } from '../format-media';

  const detail = $derived(chromeState.jobDetails);
  const job = $derived(detail?.job);
  const showPreview = $derived(settingsView.showInlinePreview);
  const previewMuted = $derived(settingsView.previewMuted);
  const editable = ['queued', 'ready', 'needs_attention', 'interrupted', 'failed', 'canceled'];

  let videoEl = $state<HTMLVideoElement | null>(null);
  let mediaError = $state(false);
  let videoReady = $state(false);
  let posterUrl = $state<string | null>(null);
  let posterLoading = $state(false);
  let posterError = $state<string | null>(null);
  let lastPreviewKey = $state<string | null>(null);
  let editJobOpen = $state(false);
  let editCodec = $state('hevc');
  let editContainer = $state('mkv');
  let editFamily = $state('archive');
  let editCrf = $state(20);
  let editDestPath = $state('');
  let editSaving = $state(false);

  function openJobEditor(targetJob: Record<string, any>) {
    if (editJobOpen) {
      editJobOpen = false;
      return;
    }
    const r = targetJob.recipe || {};
    editCodec = String(r.codec || 'hevc');
    editContainer = String(r.container || 'mkv');
    editFamily = String(r.family || 'archive');
    editCrf = Number(r.crf ?? 20);
    editDestPath = String(targetJob.destination_path || '');
    editJobOpen = true;
  }

  async function saveJobEditor(targetJob: Record<string, any>) {
    if (!detail) return;
    editSaving = true;
    try {
      const nextRecipe = {
        ...(targetJob.recipe || {}),
        codec: editCodec,
        container: editContainer,
        family: editFamily,
        crf: Number(editCrf),
      };
      const trimmedDest = editDestPath.trim();
      const patch: { recipe: Record<string, any>; destination_path?: string } = {
        recipe: nextRecipe,
      };
      if (trimmedDest && trimmedDest !== targetJob.destination_path) {
        patch.destination_path = trimmedDest;
      }
      await detail.updatePendingJob(patch);
      editJobOpen = false;
      showToast('Updated pending job settings.', 'ok');
    } catch (error) {
      showToast(String(error), 'warn');
    } finally {
      editSaving = false;
    }
  }

  function togglePreviewVisibility() {
    window.dispatchEvent(new CustomEvent('ms-settings-show-inline-preview', { detail: { enabled: !showPreview } }));
  }

  function togglePreviewMute() {
    window.dispatchEvent(new CustomEvent('ms-settings-preview-muted', { detail: { enabled: !previewMuted } }));
  }

  $effect(() => {
    if (videoEl) {
      videoEl.muted = previewMuted;
    }
  });

  $effect(() => {
    const jid = job?.id ?? null;
    const key = jid ? `${jid}:${showPreview ? '1' : '0'}` : null;
    if (key !== lastPreviewKey) {
      lastPreviewKey = key;
      mediaError = false;
      videoReady = false;
      posterUrl = null;
      posterLoading = false;
      posterError = null;
      if (showPreview && detail && job && !detail.isMock && !detail.isImage) {
        const reqJobId = job.id;
        posterLoading = true;
        detail
          .getPoster()
          .then((res) => {
            if (job?.id !== reqJobId || !settingsView.showInlinePreview) return;
            posterLoading = false;
            posterUrl = res.url;
          })
          .catch((err) => {
            if (job?.id !== reqJobId) return;
            const msg = String(err);
            posterLoading = false;
            if (!msg.includes('__POSTER_PREEMPTED__')) {
              posterError = msg;
            }
          });
      }
    }
  });
</script>

<div id="side-panel-content" class="sidebar-panel-stack hidden">
  {#if detail && job}
    <div class="setup-card">
      <div class="setup-card-head">
        <span class="setup-kicker">Preview</span>
        <div class="inline-row" style:gap="8px">
          {#if showPreview && !detail.isImage && !detail.isMock}
            <button
              type="button"
              class="btn-link"
              aria-pressed={previewMuted}
              onclick={togglePreviewMute}
              title={previewMuted ? 'Unmute all preview videos' : 'Mute all preview videos'}
            >{previewMuted ? 'Muted (All)' : 'Mute All'}</button>
          {/if}
          <button
            type="button"
            class="btn-link"
            onclick={togglePreviewVisibility}
            title={showPreview ? 'Hide inline media preview' : 'Show inline media preview'}
          >{showPreview ? 'Hide Preview' : 'Show Preview'}</button>
        </div>
      </div>

      {#if showPreview}
        <div class="inline-player-stage">
          {#if detail.isMock}
            <div class="inline-player-fallback">
              <span>Synthetic mock video (virtual filesystem — no disk media to play).</span>
            </div>
          {:else if detail.isImage}
            {#key job.id}
              <img src={detail.mediaUrl} alt={detail.name} onerror={() => { mediaError = true; }} />
            {/key}
          {:else if mediaError}
            {#if posterUrl}
              <img src={posterUrl} alt={detail.name} />
            {:else if posterLoading}
              <div class="inline-player-fallback">
                <div class="inline-player-spinner" aria-hidden="true"></div>
                <span>Loading preview image…</span>
              </div>
            {:else}
              <div class="inline-player-fallback">
                <span>{posterError ? `Preview unavailable: ${posterError}` : "This container/codec isn't natively playable in the embedded player."}</span>
                <button type="button" class="btn btn-sm btn-secondary" onclick={detail.openExternal}>Open in Default Player</button>
              </div>
            {/if}
          {:else}
            {#key job.id}
              <!-- svelte-ignore a11y_media_has_caption -->
              <video
                bind:this={videoEl}
                controls
                playsinline
                muted={previewMuted}
                preload="metadata"
                poster={posterUrl ?? undefined}
                src={detail.mediaUrl}
                onloadedmetadata={() => { videoReady = true; if (videoEl) videoEl.muted = previewMuted; }}
                onloadeddata={() => { videoReady = true; if (videoEl) videoEl.muted = previewMuted; }}
                onerror={() => { mediaError = true; }}
              ></video>
              {#if !videoReady && !posterUrl && posterLoading}
                <div class="inline-player-loading-overlay">
                  <div class="inline-player-spinner" aria-hidden="true"></div>
                  <span>Loading preview…</span>
                </div>
              {/if}
            {/key}
          {/if}
        </div>

        {#if mediaError && posterUrl}
          <div class="inline-player-notice inline-player-notice-col" role="status">
            <div class="inline-player-notice-head">
              <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3Z"/><path d="M12 9v4"/><path d="M12 17h.01"/></svg>
              <span>Cached preview image — original format isn't natively playable in the embedded player.</span>
            </div>
            <button type="button" class="btn btn-sm btn-secondary" style:align-self="flex-start" onclick={detail.openExternal}>Open in Default Player</button>
          </div>
        {/if}
      {/if}

      <div style="font-size:12.5px;font-weight:600;word-break:break-all;">{detail.name}</div>
      <div class="muted tabular-nums" style:font-size="11px">
        {formatBytes(job.input_bytes)} · {formatDuration(detail.duration)} · {detail.codec}{detail.bitrateMbps > 0 ? ` ${detail.bitrateMbps} Mbps` : ''}
      </div>
      {#if detail.outputBytes > 0}
        <div class="tabular-nums" style="font-size:11.5px;font-weight:600;" style:color={job.status === 'completed' ? 'var(--ok)' : 'var(--warn)'}>
          {job.staged_path && job.status !== 'completed' ? 'Staged output' : 'Output'}: {formatBytes(detail.outputBytes)} · {detail.ratio}
        </div>
      {/if}
      <div class="inline-row" style:gap="6px">
        <button type="button" id="jd-fwd" class="btn btn-sm btn-secondary" style:flex="1" onclick={detail.forward}>Forward →</button>
      </div>
    </div>

    {#if detail.recoverable}
      <div class="setup-card" style="border-color:rgba(245,158,11,0.45);background:rgba(245,158,11,0.07);">
        <span class="setup-kicker">{job.error_stage === 'confirm_replace' ? 'Ready to Compare & Finalize' : 'Staged Output Preserved'}</span>
        <div style="font-size:11.5px;line-height:1.4;margin-bottom:6px;">{job.error_message || 'Encoded output is saved and waiting for your decision.'}</div>
        {#if job.staged_path}
          <div class="mono muted" style="font-size:10px;word-break:break-all;margin-bottom:6px;">{job.staged_path}{job.staged_bytes ? ` (${formatBytes(job.staged_bytes)})` : ''}</div>
        {/if}
        <div class="inline-row" style="gap:6px;flex-wrap:wrap;">
          <button type="button" id="jd-resolve-staged" class="btn btn-sm btn-primary" style:flex="1" onclick={detail.resolve}>Resolve / Save…</button>
          <button type="button" id="jd-reveal-staged" class="btn btn-sm btn-secondary" onclick={detail.reveal}>Show File</button>
        </div>
      </div>
    {/if}

    <div class="setup-card">
      <div class="setup-card-head">
        <span class="setup-kicker">Planned Output &amp; Pending Job Overrides</span>
        {#if editable.includes(job.status)}
          <div class="inline-row" style="gap:8px;">
            <button type="button" id="jd-edit-job" class="btn-link" onclick={() => openJobEditor(job)}>
              {editJobOpen ? 'Close Editor' : 'Edit Job…'}
            </button>
            <button type="button" id="jd-dest" class="btn-link" onclick={() => detail?.chooseOutput().catch((error) => showToast(String(error), 'warn'))}>Change Path</button>
          </div>
        {/if}
      </div>
      <div class="mono muted" style="font-size:11px;word-break:break-all;">{job.destination_path}</div>
      {#if editJobOpen && editable.includes(job.status)}
        <div class="sidebar-panel-stack" style="margin-top:8px;padding-top:8px;border-top:1px solid var(--border);gap:6px;">
          <div class="inline-row" style="gap:6px;">
            <label style="flex:1;font-size:11px;">
              <span class="muted">Codec</span>
              <select class="input" bind:value={editCodec}>
                <option value="hevc">HEVC (H.265)</option>
                <option value="av1">AV1</option>
              </select>
            </label>
            <label style="flex:1;font-size:11px;">
              <span class="muted">Container</span>
              <select class="input" bind:value={editContainer}>
                <option value="mkv">MKV</option>
                <option value="mp4">MP4</option>
              </select>
            </label>
          </div>
          <div class="inline-row" style="gap:6px;">
            <label style="flex:1;font-size:11px;">
              <span class="muted">Mode</span>
              <select class="input" bind:value={editFamily}>
                <option value="archive">Archive (Re-encode)</option>
                <option value="remux">Remux (Copy video)</option>
              </select>
            </label>
            <label style="width:84px;font-size:11px;">
              <span class="muted">CRF</span>
              <input class="input" type="number" min="0" max="63" bind:value={editCrf} />
            </label>
          </div>
          <label style="font-size:11px;">
            <span class="muted">Destination Path</span>
            <input class="input mono" type="text" bind:value={editDestPath} />
          </label>
          <div class="inline-row" style="gap:6px;justify-content:flex-end;">
            <button type="button" class="btn btn-sm btn-secondary" onclick={() => { editJobOpen = false; }}>Cancel</button>
            <button type="button" id="jd-edit-save" class="btn btn-sm btn-primary" disabled={editSaving} onclick={() => saveJobEditor(job)}>
              {editSaving ? 'Saving…' : 'Apply Job Changes'}
            </button>
          </div>
        </div>
      {/if}
    </div>

    {#if job.plan && Array.isArray(job.plan.tracks)}
      <div class="setup-card">
        <span class="setup-kicker">Explicit Stream Plan ({job.plan.tracks.length} tracks)</span>
        <div class="sidebar-panel-stack" style:gap="5px">
          {#each job.plan.tracks as track (track.stream_index)}
            <div style="font-size:11px;padding:6px 8px;border-radius:7px;background:var(--surface);border:1px solid var(--border);">
              <span class="mono">#{track.stream_index}</span> <strong>{track.codec_type}</strong> ({track.codec_name}) → {track.action}
            </div>
          {/each}
        </div>
      </div>
    {/if}

    <div class="setup-card">
      <span class="setup-kicker">FFmpeg Command</span>
      <pre class="mono muted" style="font-size:10px;white-space:pre-wrap;word-break:break-all;margin:0;">{job.plan?.printable_command || 'Will be planned before encode'}</pre>
    </div>

    {#if job.error_message || job.diagnostics}
      <div class="setup-card">
        <div class="setup-card-head">
          <span class="setup-kicker">Error &amp; FFmpeg Log</span>
          {#if job.diagnostics}
            <button
              type="button"
              class="btn-link"
              onclick={() => {
                const text = [job.error_message, job.plan?.printable_command ? `Command:\n${job.plan.printable_command}` : '', job.diagnostics ? `FFmpeg Log:\n${job.diagnostics}` : ''].filter(Boolean).join('\n\n');
                navigator.clipboard?.writeText(text).then(
                  () => showToast('Copied FFmpeg log to clipboard', 'ok'),
                  () => showToast('Failed to copy log', 'warn'),
                );
              }}
            >Copy Log</button>
          {/if}
        </div>
        {#if job.error_message}<div style="font-size:11.5px;color:var(--danger, var(--err));word-break:break-word;margin-bottom:6px;">{job.error_message}</div>{/if}
        {#if job.diagnostics}
          {#key job.id}
            <details open={job.status === 'failed'}>
              <summary class="btn-link" style="font-size:11px;cursor:pointer;">Show full FFmpeg output</summary>
              <pre class="mono muted" style="font-size:10px;white-space:pre-wrap;word-break:break-all;margin:6px 0 0;max-height:220px;overflow:auto;">{job.diagnostics.split('\n').slice(-80).join('\n')}</pre>
            </details>
          {/key}
        {/if}
      </div>
    {/if}
  {:else}
    <div class="setup-card" style="text-align:center;padding:24px;"><span class="muted" style:font-size="12px">Select a video to play it inline and inspect its stream plan, output path, and FFmpeg command.</span></div>
  {/if}
</div>
