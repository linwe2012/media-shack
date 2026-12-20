<script lang="ts">
  import type { CompatOverrides, EncodeRecipe, LiveJobPreview } from '../app-domain';
  import { mergeCompatOverrides, normalizeCompatOverrides } from './recipe';
  import { chromeState, showToast } from '../chrome/chrome.svelte';
  import { emitAppEvent } from '../chrome/events';
  import { settingsView } from '../settings-view.svelte';
  import { formatBytes, formatDuration } from '../format-media';
  import { assessTolerantDecodeFromLogs } from '../tolerant-decode-advice';
  import { runLivePreviewCommand } from '../preview/live-session';
  import type { FrameComparison, JobComparisonAvailability, LiveComparison } from '../preview/preview-types';
  import PreviewLoopToggle from '../components/PreviewLoopToggle.svelte';
  import { previewLoopState } from '../components/previewLoop.svelte';
  import RecipeControls from './RecipeControls.svelte';

  const detail = $derived(chromeState.jobDetails);
  const job = $derived(detail?.job);
  const showPreview = $derived(settingsView.showInlinePreview);
  const previewMuted = $derived(settingsView.previewMuted);
  const liveModalOpen = $derived(
    Boolean(chromeState.modal && !(chromeState.modal.body instanceof HTMLElement) && chromeState.modal.body.kind === 'live')
  );
  const editable = ['listed', 'queued', 'ready', 'needs_attention', 'interrupted', 'failed', 'canceled'];

  let videoEl = $state<HTMLVideoElement | null>(null);
  let mediaError = $state(false);
  let videoReady = $state(false);
  let posterUrl = $state<string | null>(null);
  let posterLoading = $state(false);
  let posterError = $state<string | null>(null);
  let lastPosterSource = "";
  let lastPreviewKey = $state<string | null>(null);
  let editJobOpen = $state(false);
  let editJobId = $state<string | null>(null);
  let editRecipe = $state<EncodeRecipe | null>(null);
  let editOverrides = $state<CompatOverrides | null>(null);
  let editDestPath = $state('');
  let editInitialSnapshot = $state<string | null>(null);
  let editSaving = $state(false);
  let quickFixBusy = $state(false);

  const setupPresets = $derived(chromeState.queueSetup?.presets ?? []);
  let quickEnqueueExpanded = $state(
    typeof localStorage !== 'undefined' && localStorage.getItem('ms_quick_enqueue_expanded') === 'true',
  );
  let quickEnqueueBusy = $state(false);
  function toggleQuickEnqueueExpanded() {
    quickEnqueueExpanded = !quickEnqueueExpanded;
    try {
      localStorage.setItem('ms_quick_enqueue_expanded', String(quickEnqueueExpanded));
    } catch {
      // Ignore storage failures
    }
  }
  async function quickEnqueueWithPreset(preset: { id: string; name: string; recipe: EncodeRecipe }) {
    if (!job || quickEnqueueBusy) return;
    quickEnqueueBusy = true;
    try {
      const ov = normalizeCompatOverrides(preset.recipe.compat_overrides);
      const nextRecipe: EncodeRecipe = {
        ...JSON.parse(JSON.stringify(preset.recipe)),
        preset_name: preset.name,
        compat_overrides: ov,
      };
      const isListed = job.status === 'listed';
      await window.__TAURI__.core.invoke('requeue_job_with_recipe', {
        jobId: job.id,
        recipe: nextRecipe,
        compatOverrides: ov,
        destinationPath: null,
      });
      showToast(
        isListed
          ? `Queued with preset "${preset.name}".`
          : `Queued another copy with preset "${preset.name}".`,
        'success',
      );
      await detail?.refreshSnapshot?.();
    } catch (error) {
      showToast(String(error), 'warn');
    } finally {
      quickEnqueueBusy = false;
    }
  }
  const editDirty = $derived(Boolean(
    editJobOpen && editInitialSnapshot && (
      JSON.stringify({ r: editRecipe, ov: editOverrides, dest: editDestPath.trim() }) !== editInitialSnapshot
    )
  ));

  // Inline Original / Encoded / Delta preview state
  let previewTabMode = $state<'delta' | 'video'>('video');
  let userPinnedMode = $state<string | null>(null);
  let cmpAvail = $state<JobComparisonAvailability | null>(null);
  let cmpLoading = $state(false);
  let cmpError = $state('');
  let cmpFrames = $state<FrameComparison | null>(null);
  let cmpGain = $state(4);
  let cmpTs = $state(0);
  let cmpMaxDur = $state(0);
  let cmpReqVersion = 0;

  const isDeltaRelevant = $derived(
    Boolean(
      detail &&
        job &&
        !detail.isMock &&
        !detail.isImage &&
        !detail.origReplaced &&
        (detail.inQueueView ||
          job.status === 'encoding' ||
          job.status === 'completed' ||
          Boolean(job.staged_path))
    )
  );
  const origVideoStream = $derived(
    job?.original_probe?.streams?.find((s) => s.codec_type === 'video') ?? null
  );
  const tolerantAdvice = $derived(
    job && job.status === 'failed' && !detail?.recoverable && !job.recipe?.tolerant_decode
      ? assessTolerantDecodeFromLogs(
          job.error_message,
          job.diagnostics,
          job.plan?.printable_command,
          job.probe?.format?.duration_secs ?? null,
        )
      : null
  );
  const canOpenLiveDelta = $derived(Boolean(cmpAvail?.can_compare));
  const showDeltaView = $derived(showPreview && isDeltaRelevant && previewTabMode === 'delta');

  function closeJobEditor(force = false) {
    if (!force && editDirty) {
      chromeState.modal = {
        title: 'Discard Unsaved Changes?',
        body: {
          kind: 'message',
          paragraphs: [{ segments: [{ text: 'Discard unsaved changes to this job?' }] }],
        },
        buttons: [
          { label: 'Keep Editing', cls: 'btn btn-secondary', onClick: () => { chromeState.modal = null; } },
          {
            label: 'Discard Changes',
            cls: 'btn btn-danger',
            onClick: () => {
              chromeState.modal = null;
              closeJobEditor(true);
            },
          },
        ],
        wide: false,
        close: () => { chromeState.modal = null; },
      };
      return;
    }
    editJobOpen = false;
    editJobId = null;
    editRecipe = null;
    editOverrides = null;
    editInitialSnapshot = null;
  }

  function openJobEditor(targetJob: Record<string, any>) {
    if (editJobOpen) {
      closeJobEditor();
      return;
    }
    const baseRecipe = (targetJob.status === 'listed' && chromeState.queueSetup?.queue?.recipe)
      ? chromeState.queueSetup.queue.recipe
      : (targetJob.recipe || {});
    const cloned: EncodeRecipe = JSON.parse(JSON.stringify(baseRecipe));
    const effOv = mergeCompatOverrides(cloned.compat_overrides, targetJob.compat_overrides);
    cloned.compat_overrides = { ...effOv };
    editJobId = String(targetJob.id || '');
    editRecipe = cloned;
    editOverrides = { ...effOv };
    editDestPath = String(targetJob.destination_path || '');
    editInitialSnapshot = JSON.stringify({ r: cloned, ov: effOv, dest: editDestPath.trim() });
    editJobOpen = true;
  }

  function updateEditRecipe(mutate: (r: EncodeRecipe) => void) {
    if (!editRecipe) return;
    const next: EncodeRecipe = JSON.parse(JSON.stringify(editRecipe));
    mutate(next);
    editRecipe = next;
  }

  function updateEditOverrides(mutate: (ov: CompatOverrides) => void) {
    const next = normalizeCompatOverrides(editOverrides ?? editRecipe?.compat_overrides);
    mutate(next);
    editOverrides = next;
    if (editRecipe) {
      editRecipe = { ...editRecipe, compat_overrides: { ...next } };
    }
  }

  function applyEditPreset(presetId: string) {
    const preset = setupPresets.find((p) => p.id === presetId);
    if (!preset) return;
    const cloned: EncodeRecipe = JSON.parse(JSON.stringify(preset.recipe));
    const ov = normalizeCompatOverrides(cloned.compat_overrides);
    cloned.compat_overrides = { ...ov };
    cloned.preset_name = preset.name;
    editRecipe = cloned;
    editOverrides = { ...ov };
  }

  $effect(() => {
    const currentId = job?.id ? String(job.id) : null;
    const isStillEditable = Boolean(job && editable.includes(job.status));
    if (editJobOpen && editJobId && (currentId !== editJobId || !isStillEditable)) {
      const hadUnsaved = editDirty;
      const switchedJob = currentId !== editJobId;
      editJobOpen = false;
      editJobId = null;
      editRecipe = null;
      editOverrides = null;
      editInitialSnapshot = null;
      if (hadUnsaved) {
        showToast(
          switchedJob
            ? 'Switched jobs — unsaved job edits were discarded.'
            : 'Job started processing — editor closed.',
          'info',
        );
      }
    }
  });

  async function saveJobEditor(targetJob: Record<string, any>) {
    if (!detail || !editRecipe) return;
    editSaving = true;
    try {
      const nextOverrides = normalizeCompatOverrides(editOverrides ?? editRecipe.compat_overrides);
      const crfMax = editRecipe.codec === 'av1' ? 63 : 51;
      const nextRecipe: EncodeRecipe = {
        ...JSON.parse(JSON.stringify(editRecipe)),
        crf: Math.min(crfMax, Math.max(0, Number(editRecipe.crf) || 0)),
        compat_overrides: { ...nextOverrides },
      };
      const trimmedDest = editDestPath.trim();
      const patch: { recipe: Record<string, any>; compat_overrides?: Record<string, any>; destination_path?: string } = {
        recipe: nextRecipe,
        compat_overrides: nextOverrides,
      };
      if (trimmedDest && trimmedDest !== targetJob.destination_path) {
        patch.destination_path = trimmedDest;
      }
      await detail.updatePendingJob(patch);
      editJobOpen = false;
      editJobId = null;
      editRecipe = null;
      editOverrides = null;
      editInitialSnapshot = null;
    } catch (error) {
      showToast(String(error), 'warn');
    } finally {
      editSaving = false;
    }
  }

  async function applyCompatQuickFix(
    patch: { recipe?: Record<string, any>; compat_overrides?: Record<string, any> },
    feedback: string,
  ) {
    if (!detail || quickFixBusy) return;
    quickFixBusy = true;
    try {
      const updated = await detail.updatePendingJob(patch);
      if (updated.plan?.is_ready && updated.status !== 'needs_attention') {
        showToast(feedback, 'ok');
      } else {
        const reason = updated.error_message || updated.plan?.issues?.[0]?.summary || 'Check the stream plan before encoding.';
        showToast(feedback + ' ' + reason, 'warn');
      }
    } catch (error) {
      showToast(String(error), 'warn');
    } finally {
      quickFixBusy = false;
    }
  }

  const approvedOverrideLabels = $derived.by(() => {
    if (!job) return [] as string[];
    const recipeCompat = job.status === 'listed'
      ? (chromeState.queueSetup?.queue?.recipe?.compat_overrides ?? job.recipe?.compat_overrides)
      : job.recipe?.compat_overrides;
    const ov = mergeCompatOverrides(recipeCompat, job.compat_overrides);
    const labels: string[] = [];
    if (ov.force_override_gates) labels.push('Compatibility fallbacks');
    if (ov.tonemap_hdr_to_sdr) labels.push('HDR → SDR');
    if (ov.allow_hdr_encode) labels.push('Allow HDR');
    if (ov.allow_pix_fmt_convert) labels.push('4:2:0 Convert');
    if (ov.allow_deinterlace) labels.push('Deinterlace');
    if (ov.allow_mp4_audio_aac_fallback) labels.push('Audio → AAC');
    if (ov.allow_mp4_sub_mov_text_fallback) labels.push('Subs → mov_text');
    if (ov.omit_incompatible_tracks) labels.push('Omit Incompatible');
    return labels;
  });

  function togglePreviewVisibility() {
    emitAppEvent('ms-settings-show-inline-preview', { enabled: !showPreview });
  }

  function togglePreviewMute() {
    emitAppEvent('ms-settings-preview-muted', { enabled: !previewMuted });
  }

  async function copyText(text: string | undefined | null, label: string) {
    const trimmed = text?.trim();
    if (!trimmed) return;
    try {
      await navigator.clipboard.writeText(trimmed);
      showToast(`Copied ${label} to clipboard.`, 'ok');
    } catch (error) {
      showToast(`Could not copy ${label}: ${String(error)}`, 'warn');
    }
  }

  let livePreview = $state<LiveJobPreview | null>(null);
  let liveCmdReqVersion = 0;

  $effect(() => {
    const jid = job?.id;
    const qid = job?.queue_id;
    const status = job?.status;
    const recipeKey = detail?.queueRecipeKey ?? '';
    if (!jid || !qid || status !== 'listed') {
      livePreview = null;
      return;
    }
    void recipeKey;
    const reqVer = ++liveCmdReqVersion;
    window.__TAURI__.core
      .invoke<LiveJobPreview>('preview_listed_job', { queueId: qid, jobId: jid })
      .then((preview) => {
        if (reqVer === liveCmdReqVersion) livePreview = preview;
      })
      .catch(() => {
        if (reqVer === liveCmdReqVersion) livePreview = null;
      });
  });

  const effectiveDestPath = $derived(
    job?.status === 'listed'
      ? (livePreview?.destination_path ?? job.destination_path)
      : (job?.destination_path ?? '')
  );
  const effectivePlan = $derived(
    job?.status === 'listed'
      ? (livePreview?.plan ?? job.plan)
      : (job?.plan ?? null)
  );
  const effectiveCommand = $derived(
    job?.status === 'listed'
      ? (livePreview?.command ?? job.plan?.printable_command ?? '')
      : (job?.plan?.printable_command ?? '')
  );

  async function copyCommand() {
    const cmd = effectiveCommand.trim();
    if (!cmd) return;
    try {
      await navigator.clipboard.writeText(cmd);
      showToast('Copied FFmpeg command to clipboard.', 'ok');
    } catch (error) {
      showToast(`Could not copy FFmpeg command: ${String(error)}`, 'warn');
    }
  }

  async function fetchFinishedInlineDelta(avail: JobComparisonAvailability, ts: number, reqVer: number) {
    if (!avail.encoded_path || !avail.original_available) return;
    cmpLoading = true;
    cmpError = '';
    try {
      const next = await window.__TAURI__.core.invoke<FrameComparison>('get_sample_comparison_pair', {
        sourcePath: avail.source_path,
        encodedPath: avail.encoded_path,
        origTs: ts,
        encTs: ts,
        fullResolution: false,
        includeDelta: true,
        deltaGain: cmpGain,
      });
      if (reqVer !== cmpReqVersion) return;
      cmpFrames = next;
      cmpError = '';
    } catch (err) {
      if (reqVer !== cmpReqVersion) return;
      cmpError = String(err);
    } finally {
      if (reqVer === cmpReqVersion) cmpLoading = false;
    }
  }

  function setInlinePreviewMode(next: 'delta' | 'video') {
    previewTabMode = next;
    if (job?.id) userPinnedMode = `${job.id}:${next}`;
  }

  $effect(() => {
    if (videoEl) {
      videoEl.muted = previewMuted;
      videoEl.loop = previewLoopState.enabled;
    }
  });

  async function retryPoster() {
    const current = detail;
    if (!current || posterLoading) return;
    posterLoading = true;
    try {
      const res = await current.getPoster(true);
      if (job?.id === current.job.id) {
        posterUrl = res.url;
        posterError = null;
      }
    } catch (err) {
      if (job?.id === current.job.id) posterError = String(err);
    } finally {
      if (job?.id === current.job.id) posterLoading = false;
    }
  }

  // Reset and load poster / comparison availability when selected job or queue context changes
  $effect(() => {
    const jid = job?.id ?? null;
    const jStatus = job?.status ?? '';
    const inQ = Boolean(detail?.inQueueView);
    const sourceKey = JSON.stringify([job?.source_path, job?.input_bytes, job?.cleanup_outcome === 'trashed']);
    const key = jid ? `${jid}:${jStatus}:${inQ ? 'q' : 'l'}:${showPreview ? '1' : '0'}` : null;
    const identityChanged = sourceKey !== lastPosterSource;
    lastPosterSource = sourceKey;
    if (key === lastPreviewKey && !identityChanged) return;
    const prevJobId = lastPreviewKey ? lastPreviewKey.split(':')[0] : null;
    const sameJob = Boolean(!identityChanged && jid && prevJobId === jid && showPreview);
    lastPreviewKey = key;

    if (!sameJob) {
      mediaError = false;
      videoReady = false;
      posterUrl = null;
      posterLoading = false;
      posterError = null;
      cmpAvail = null;
      cmpFrames = null;
      cmpError = '';
      cmpLoading = false;
    }
    const reqVer = ++cmpReqVersion;

    if (!showPreview || !detail || !job || detail.isMock || detail.isImage) {
      previewTabMode = 'video';
      return;
    }

    const reqJobId = job.id;
    const pinned = userPinnedMode?.startsWith(`${reqJobId}:`)
      ? (userPinnedMode.slice(reqJobId.length + 1) as 'delta' | 'video')
      : null;

    // Never auto-open live .ffq-part or comparison frame extraction on row selection;
    // keep the lightweight video/poster view until the user explicitly opens Original · Encoded · Delta.
    previewTabMode = pinned ?? 'video';

    if (!sameJob || (!posterUrl && !posterError && !posterLoading)) {
      const fetchPoster = (attempt: number) => {
        posterLoading = true;
        posterError = null;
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
            if (msg.includes('__POSTER_PREEMPTED__') && attempt < 2) {
              setTimeout(() => {
                if (job?.id === reqJobId && settingsView.showInlinePreview && !posterUrl) {
                  fetchPoster(attempt + 1);
                }
              }, 180);
              return;
            }
            posterLoading = false;
            if (!msg.includes('__POSTER_PREEMPTED__')) {
              posterError = msg;
            }
          });
      };
      fetchPoster(0);
    }

    if (inQ || jStatus === 'encoding' || jStatus === 'completed' || Boolean(job.staged_path)) {
      window.__TAURI__.core
        .invoke<JobComparisonAvailability>('get_job_comparison_availability', { jobId: reqJobId })
        .then((avail) => {
          if (reqVer !== cmpReqVersion || job?.id !== reqJobId) return;
          cmpAvail = avail;
          const dur = avail.duration_secs || detail.duration || 0;
          cmpMaxDur = dur;
          const initialTs = dur > 4 ? Math.min(2, dur * 0.25) : 0;
          cmpTs = initialTs;
          if (previewTabMode === 'delta' && !avail.is_encoding && avail.can_compare && avail.encoded_path) {
            void fetchFinishedInlineDelta(avail, initialTs, reqVer);
          } else if (!avail.can_compare && !inQ && !pinned) {
            // Outside Queue view, if original is gone, fall back cleanly to video player
            previewTabMode = 'video';
          }
        })
        .catch((err) => {
          if (reqVer !== cmpReqVersion) return;
          cmpError = String(err);
        });
    }
  });

  // Live polling for actively encoding job in inline Preview tab (pauses while Live Delta modal is open)
  $effect(() => {
    const avail = cmpAvail;
    if (!showDeltaView || !avail?.is_encoding || !avail.can_compare || liveModalOpen) return;
    const targetJobId = avail.job_id;
    const gainSnapshot = cmpGain;
    let cancelled = false;
    let timer: ReturnType<typeof setInterval> | undefined;
    let started = false;
    let polling = false;

    const pollOnce = async () => {
      if (cancelled || polling) return;
      polling = true;
      try {
        const next = await window.__TAURI__.core.invoke<LiveComparison>('get_live_comparison_bundle', {
          includeDelta: true,
          deltaGain: gainSnapshot,
        });
        if (!cancelled && next) {
          cmpFrames = next;
          if (next.matched_ts_secs != null) cmpTs = next.matched_ts_secs;
          cmpError = '';
        }
      } catch {
        // Retry on next tick
      } finally {
        polling = false;
      }
    };

    void runLivePreviewCommand('start_live_preview', { jobId: targetJobId }).then(
      () => {
        if (cancelled) {
          void runLivePreviewCommand('stop_live_preview').catch(() => {});
          return;
        }
        started = true;
        void pollOnce();
        timer = setInterval(pollOnce, 900);
      },
      (err) => {
        if (!cancelled) cmpError = String(err);
      },
    );

    return () => {
      cancelled = true;
      if (timer !== undefined) clearInterval(timer);
      if (started) {
        started = false;
        void runLivePreviewCommand('stop_live_preview').catch(() => {});
      }
    };
  });
</script>

<div id="side-panel-content" class="sidebar-panel-stack hidden">
  {#if detail && job}
    <div class="setup-card">
      <div class="setup-card-head preview-card-head">
        <span class="setup-kicker">Preview</span>
        <div class="inline-row preview-head-actions" style:gap="8px">
          {#if canOpenLiveDelta}
            <button
              type="button"
              id="jd-open-live-delta"
              class="btn-link preview-delta-link"
              onclick={detail.openLiveDelta}
              title="Open full Live Delta Window (Original, Encoded & Delta)"
            >Live Delta Window ↗</button>
          {/if}
          {#if showPreview && !showDeltaView && !detail.isImage && !detail.isMock}
            <PreviewLoopToggle id="jd-toggle-loop" />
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

      {#if showPreview && isDeltaRelevant}
        <div class="inline-delta-mode-bar">
          <div class="inline-delta-mode-seg" role="group" aria-label="Preview display mode">
            <button
              type="button"
              class="inline-delta-mode-btn"
              class:active={previewTabMode === 'delta'}
              title="Compare Original, Encoded & Delta"
              onclick={() => setInlinePreviewMode('delta')}
            >Compare</button>
            <button
              type="button"
              class="inline-delta-mode-btn"
              class:active={previewTabMode === 'video'}
              title="Inline video player"
              onclick={() => setInlinePreviewMode('video')}
            >Video</button>
          </div>
        </div>
      {/if}

      {#if showPreview}
        {#if showDeltaView}
          {#if cmpAvail?.can_compare}
            <div class="inline-delta-stack">
              <div class="inline-delta-bar">
                <span class="muted tabular-nums" style:font-size="11px">
                  {#if cmpAvail.is_encoding}
                    Live · {formatDuration(cmpTs)}
                  {:else}
                    {formatDuration(cmpTs)}{cmpMaxDur > 0 ? ` / ${formatDuration(cmpMaxDur)}` : ''}
                  {/if}
                  {#if cmpFrames?.mae_pct != null}
                    · MAE {cmpFrames.mae_pct.toFixed(2)}% · PSNR {cmpFrames.psnr_db?.toFixed(1) ?? '—'} dB
                  {/if}
                </span>
                <select
                  class="compact-sel"
                  style="height:22px;font-size:10.5px;padding:0 6px;"
                  aria-label="Delta amplification"
                  value={cmpGain}
                  onchange={(e) => {
                    cmpGain = Number(e.currentTarget.value);
                    if (cmpAvail && !cmpAvail.is_encoding) {
                      const v = ++cmpReqVersion;
                      void fetchFinishedInlineDelta(cmpAvail, cmpTs, v);
                    }
                  }}
                >
                  <option value={4}>4×</option>
                  <option value={8}>8×</option>
                  <option value={16}>16×</option>
                </select>
              </div>

              {#if !cmpAvail.is_encoding && cmpMaxDur > 0}
                <div class="inline-delta-scrub-row">
                  <input
                    type="range"
                    min="0"
                    max={Math.max(1, cmpMaxDur)}
                    step="0.5"
                    value={Math.min(cmpMaxDur, Math.max(0, cmpTs))}
                    aria-label="Scrub comparison timestamp"
                    oninput={(e) => { cmpTs = e.currentTarget.valueAsNumber; }}
                    onchange={(e) => {
                      cmpTs = e.currentTarget.valueAsNumber;
                      if (cmpAvail) {
                        const v = ++cmpReqVersion;
                        void fetchFinishedInlineDelta(cmpAvail, cmpTs, v);
                      }
                    }}
                  />
                </div>
              {/if}

              {#if cmpError}
                <div class="inline-player-notice" role="status">{cmpError}</div>
              {/if}

              <div class="inline-delta-pane" role="button" tabindex="0" title="Click to open Live Delta Window" onclick={detail.openLiveDelta} onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') detail.openLiveDelta(); }}>
                <div class="inline-delta-pane-head"><span>Original</span></div>
                <div class="inline-delta-pane-img">
                  {#if cmpFrames?.orig_data_url}
                    <img src={cmpFrames.orig_data_url} alt="Original frame" />
                  {:else}
                    <span class="muted" style:font-size="11px">{cmpLoading ? 'Decoding frame…' : 'Waiting for frame…'}</span>
                  {/if}
                </div>
              </div>

              <div class="inline-delta-pane" role="button" tabindex="0" title="Click to open Live Delta Window" onclick={detail.openLiveDelta} onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') detail.openLiveDelta(); }}>
                <div class="inline-delta-pane-head"><span>{cmpAvail.is_encoding ? 'Encoded (Live)' : 'Encoded'}</span></div>
                <div class="inline-delta-pane-img">
                  {#if cmpFrames?.enc_data_url}
                    <img src={cmpFrames.enc_data_url} alt="Encoded frame" />
                  {:else}
                    <span class="muted" style:font-size="11px">{cmpLoading ? 'Decoding frame…' : 'Waiting for frame…'}</span>
                  {/if}
                </div>
              </div>

              <div class="inline-delta-pane" role="button" tabindex="0" title="Click to open Live Delta Window" onclick={detail.openLiveDelta} onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') detail.openLiveDelta(); }}>
                <div class="inline-delta-pane-head"><span>Delta ({cmpGain}× Diff)</span></div>
                <div class="inline-delta-pane-img">
                  {#if cmpFrames?.delta_data_url}
                    <img src={cmpFrames.delta_data_url} alt="Amplified delta difference" />
                  {:else}
                    <span class="muted" style:font-size="11px">{cmpLoading ? 'Computing delta…' : 'Waiting for delta…'}</span>
                  {/if}
                </div>
              </div>

              <button type="button" class="btn btn-sm btn-secondary" onclick={detail.openLiveDelta}>
                Open Live Delta Window ↗
              </button>
            </div>
          {:else}
            <div class="inline-delta-stack">
              <div class="inline-delta-pane">
                <div class="inline-delta-pane-head"><span>Original</span></div>
                <div class="inline-player-stage" style="border-radius:0;border:none;">
                  {#if mediaError}
                    {#if posterUrl}
                      <img src={posterUrl} alt={detail.name} />
                    {:else if posterLoading}
                      <div class="inline-player-fallback">
                        <div class="inline-player-spinner" aria-hidden="true"></div>
                        <span>Loading preview…</span>
                      </div>
                    {:else}
                      <div class="inline-player-fallback">
                        <span>{posterError ? `Preview unavailable: ${posterError}` : "Format isn't natively playable in the embedded player."}</span>
              {#if posterError}<button type="button" class="btn btn-sm" disabled={posterLoading} onclick={retryPoster}>Retry preview</button>{/if}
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
                        loop={previewLoopState.enabled}
                        preload="metadata"
                        poster={posterUrl ?? undefined}
                        src={detail.mediaUrl}
                        onloadedmetadata={() => { videoReady = true; if (videoEl) videoEl.muted = previewMuted; }}
                        onloadeddata={() => { videoReady = true; if (videoEl) videoEl.muted = previewMuted; }}
                        onerror={() => { mediaError = true; }}
                      ></video>
                    {/key}
                  {/if}
                </div>
              </div>
              <div class="inline-player-notice" role="status">
                <span>{cmpAvail?.reason || 'Encoded & Delta comparison will appear once encoding starts or finishes (if the original video is available).'}</span>
              </div>
            </div>
          {/if}
        {:else}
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
              {#if posterError}<button type="button" class="btn btn-sm" disabled={posterLoading} onclick={retryPoster}>Retry preview</button>{/if}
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
                  loop={previewLoopState.enabled}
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
          {:else if !mediaError && posterError && !posterUrl}
            <div class="inline-player-notice" role="status" title={posterError}>
              <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3Z"/><path d="M12 9v4"/><path d="M12 17h.01"/></svg>
              <span>Poster preview unavailable: {posterError}</span>
              {#if posterError}<button type="button" class="btn btn-sm" disabled={posterLoading} onclick={retryPoster}>Retry preview</button>{/if}
            </div>
          {/if}
        {/if}
      {/if}

      <div class="jd-path-row">
        <div style="min-width:0;flex:1;font-size:12.5px;font-weight:600;word-break:break-all;">{detail.name}</div>
        <button type="button" class="jd-inline-copy-btn" title="Copy file name" aria-label="Copy file name" onclick={() => copyText(detail.name, 'file name')}>
          <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="8" y="8" width="13" height="13" rx="2"/><path d="M16 8V5a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v9a2 2 0 0 0 2 2h3"/></svg>
        </button>
      </div>
      {#if !detail.isMock && job.source_path}
        <div class="jd-path-row">
          <div class="mono muted truncate" style="min-width:0;flex:1;font-size:10.5px;" title={job.source_path}>{job.source_rel_path && job.source_rel_path !== detail.name ? job.source_rel_path : job.source_path}</div>
          <button type="button" class="jd-inline-copy-btn" title="Copy source path" aria-label="Copy source path" onclick={() => copyText(job.source_path, 'source path')}>
            <svg width="11.5" height="11.5" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="8" y="8" width="13" height="13" rx="2"/><path d="M16 8V5a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v9a2 2 0 0 0 2 2h3"/></svg>
          </button>
        </div>
      {/if}
      <div class="muted tabular-nums" style:font-size="11px">
        {formatBytes(detail.origReplaced && detail.outputBytes > 0 ? detail.outputBytes : job.input_bytes)} · {formatDuration(detail.duration)} · {detail.codec}{detail.bitrateMbps > 0 ? ` ${detail.bitrateMbps} Mbps` : ''}{#if detail.origReplaced}<span class="badge ok" style="font-size:9.5px;padding:1px 6px;margin-left:4px;">Replaced</span>{/if}
      </div>
      {#if detail.outputBytes > 0}
        <div class="tabular-nums" style="font-size:11.5px;font-weight:600;" style:color={job.status === 'completed' ? 'var(--ok)' : 'var(--warn)'}>
          {#if detail.origReplaced}
            {job.input_bytes > detail.outputBytes ? `Saved ${formatBytes(job.input_bytes - detail.outputBytes)}` : `Replaced output: ${formatBytes(detail.outputBytes)}`} · {detail.ratio}{job.encode_elapsed_secs && job.encode_elapsed_secs > 0 ? ` · ${job.encode_elapsed_secs.toFixed(1)}s` : ''}
          {:else}
            {job.staged_path && job.status !== 'completed' ? 'Staged output' : (job.status === 'canceled' || job.status === 'below_savings_target') ? 'Previous / Est. output' : 'Output'}: {formatBytes(detail.outputBytes)} · {detail.ratio}{job.encode_elapsed_secs && job.encode_elapsed_secs > 0 ? ` · ${job.encode_elapsed_secs.toFixed(1)}s` : ''}
          {/if}
        </div>
      {/if}
      <div class="inline-row" style:gap="6px">
        <button type="button" id="jd-fwd" class="btn btn-sm btn-secondary" style:flex="1" onclick={detail.forward}>Forward →</button>
      </div>
    </div>

    {#if !detail.isMock}
      <div class="setup-card">
        <div class="setup-card-head">
          <span class="setup-kicker">Job Actions &amp; Verification</span>
          {#if job.encode_elapsed_secs && job.encode_elapsed_secs > 0}
            <span class="muted tabular-nums" style:font-size="11px">Encoded in {job.encode_elapsed_secs.toFixed(1)}s</span>
          {/if}
        </div>
        <div class="jd-action-groups">
          <div class="jd-quick-enqueue-box">
            <button
              type="button"
              id="jd-quick-enqueue-toggle"
              class="jd-quick-enqueue-toggle"
              aria-expanded={quickEnqueueExpanded}
              onclick={toggleQuickEnqueueExpanded}
            >
              <span class="inline-row" style="gap:6px;">
                <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                  {#if quickEnqueueExpanded}
                    <polyline points="6 9 12 15 18 9"/>
                  {:else}
                    <polyline points="9 18 15 12 9 6"/>
                  {/if}
                </svg>
                <span>Quick Enqueue with Recipe</span>
              </span>
              <span class="muted" style="font-size:10.5px;">
                {setupPresets.length === 0 ? 'No presets' : `${setupPresets.length} preset${setupPresets.length === 1 ? '' : 's'}`}
              </span>
            </button>
            {#if quickEnqueueExpanded}
              <div class="jd-quick-enqueue-body">
                {#if setupPresets.length === 0}
                  <span class="muted" style="font-size:11px;">No saved presets yet — save presets in Queue Setup.</span>
                {:else}
                  {#each setupPresets as preset (preset.id)}
                    <button
                      type="button"
                      class="btn btn-sm btn-secondary"
                      disabled={quickEnqueueBusy}
                      onclick={() => void quickEnqueueWithPreset(preset)}
                    >{preset.name}</button>
                  {/each}
                {/if}
              </div>
            {/if}
          </div>
          {#if detail.origReplaced}
            <div class="jd-action-group">
              <span class="jd-action-group-label">Files</span>
              <div class="inline-row" style="gap:6px;flex-wrap:wrap;">
                <button type="button" id="jd-reveal-output" class="btn btn-sm btn-secondary" title="Reveal replaced video file in file manager" onclick={detail.revealOutput}>
                  <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z"/></svg>
                  Reveal Video
                </button>
                <button type="button" id="jd-open-default-player" class="btn btn-sm btn-secondary" title="Open replaced video in default player" onclick={detail.openExternal}>
                  <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/><polyline points="15 3 21 3 21 9"/><line x1="10" y1="14" x2="21" y2="3"/></svg>
                  Open in Default Player
                </button>
              </div>
            </div>
          {:else if detail.canRevealOriginal || detail.canRevealOutput}
            <div class="jd-action-group">
              <span class="jd-action-group-label">Files</span>
              <div class="inline-row" style="gap:6px;flex-wrap:wrap;">
                {#if detail.canRevealOriginal}
                  <button type="button" id="jd-reveal-original" class="btn btn-sm btn-secondary" title="Reveal original source file in file manager" onclick={detail.revealOriginal}>
                    <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z"/></svg>
                    Reveal Original
                  </button>
                {/if}
                {#if detail.canRevealOutput}
                  <button type="button" id="jd-reveal-output" class="btn btn-sm btn-secondary" title="Reveal encoded output file in file manager" onclick={detail.revealOutput}>
                    <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/><polyline points="15 3 21 3 21 9"/><line x1="10" y1="14" x2="21" y2="3"/></svg>
                    Reveal Output
                  </button>
                {/if}
              </div>
            </div>
          {/if}
          <div class="jd-action-group">
            <span class="jd-action-group-label">Inspect</span>
            <div class="inline-row" style="gap:6px;flex-wrap:wrap;">
              <button type="button" id="jd-reload-probe" class="btn btn-sm btn-secondary" title="Reload ffprobe metadata for this video" onclick={detail.reloadProbe}>Reload Probe</button>
            </div>
          </div>
          {#if detail.canManageSource}
            <div class="jd-action-group">
              <span class="jd-action-group-label">Source</span>
              <div class="inline-row" style="gap:6px;flex-wrap:wrap;">
                <button type="button" id="jd-rename-video" class="btn btn-sm btn-secondary" title="Rename source video file on disk (F2)" onclick={detail.renameSource}>
                  <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M17 3a2.85 2.83 0 1 1 4 4L7.5 20.5 2 22l1.5-5.5Z"/></svg>
                  Rename Video…
                </button>
                <button type="button" id="jd-delete-video" class="btn btn-sm btn-danger-outline" title="Move source video to Trash or permanently delete from disk" onclick={detail.deleteSource}>
                  <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 6h18"/><path d="M19 6v14c0 1-1 2-2 2H7c-1 0-2-1-2-2V6"/><path d="M8 6V4c0-1 1-2 2-2h4c1 0 2 1 2 2v2"/></svg>
                  Delete Video…
                </button>
              </div>
            </div>
          {/if}
        </div>
      </div>
    {/if}

    {#if detail.origReplaced && (job.original_probe || job.original_source_path || job.input_bytes > 0)}
      <div class="setup-card">
        <div class="setup-card-head">
          <span class="setup-kicker">Original Video (Replaced)</span>
          <span class="badge" style="font-size:9.5px;padding:1px 6px;">Removed</span>
        </div>
        {#if job.original_source_path}
          <div class="mono muted truncate" style="font-size:10.5px;margin-bottom:4px;" title={job.original_source_path}>{job.original_source_path}</div>
        {/if}
        <div class="muted tabular-nums" style="font-size:11px;">
          {formatBytes(job.input_bytes)}{#if origVideoStream?.codec_name} · {origVideoStream.codec_name.toUpperCase()}{/if}{#if origVideoStream?.width && origVideoStream?.height} · {origVideoStream.width}×{origVideoStream.height}{/if}{#if job.original_probe?.format?.duration_secs} · {formatDuration(job.original_probe.format.duration_secs)}{/if}{#if job.original_probe?.format?.bit_rate} · {(job.original_probe.format.bit_rate / 1_000_000).toFixed(1)} Mbps{/if}
        </div>
      </div>
    {/if}

    {#if detail.recoverable}
      <div class="setup-card" style="border-color:rgba(245,158,11,0.45);background:rgba(245,158,11,0.07);">
        <span class="setup-kicker">{job.error_stage === 'confirm_replace' ? 'Ready to Compare & Finalize' : job.error_stage === 'verification_override' ? 'Problematic Output — Keep Anyway?' : 'Staged Output Preserved'}</span>
        <div style="font-size:11.5px;line-height:1.4;margin-bottom:6px;">{job.error_message || 'Encoded output is saved and waiting for your decision.'}</div>
        {#if job.staged_path}
          <div class="mono muted" style="font-size:10px;word-break:break-all;margin-bottom:6px;">{job.staged_path}{job.staged_bytes ? ` (${formatBytes(job.staged_bytes)})` : ''}</div>
        {/if}
        <div class="inline-row" style="gap:6px;flex-wrap:wrap;">
          <button type="button" id="jd-resolve-staged" class="btn btn-sm btn-primary" style:flex="1" onclick={detail.resolve}>{job.error_stage === 'verification_override' ? 'Keep / Save Output…' : 'Resolve / Save…'}</button>
          <button type="button" id="jd-reveal-staged" class="btn btn-sm btn-secondary" onclick={detail.reveal}>Reveal Staged</button>
        </div>
      </div>
    {/if}

    <div class="setup-card">
      <div class="setup-card-head">
        <span class="setup-kicker">{detail.origReplaced ? 'Current Video Path' : 'Planned Output & Pending Job Overrides'}</span>
        {#if editable.includes(job.status)}
          <div class="inline-row" style="gap:8px;">
            <button type="button" id="jd-edit-job" class="btn-link" onclick={() => openJobEditor(job)}>
              {editJobOpen ? 'Close Editor' : 'Edit Job…'}
            </button>
            <button type="button" id="jd-dest" class="btn-link" onclick={() => detail?.chooseOutput().catch((error) => showToast(String(error), 'warn'))}>Change Path</button>
          </div>
        {/if}
      </div>
      <div class="jd-path-row">
        <div class="mono muted" style="min-width:0;flex:1;font-size:11px;word-break:break-all;">{effectiveDestPath}</div>
        {#if effectiveDestPath}
          <button type="button" class="jd-inline-copy-btn" title="Copy output path" aria-label="Copy output path" onclick={() => copyText(effectiveDestPath, 'output path')}>
            <svg width="11.5" height="11.5" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="8" y="8" width="13" height="13" rx="2"/><path d="M16 8V5a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v9a2 2 0 0 0 2 2h3"/></svg>
          </button>
        {/if}
      </div>
      {#if editJobOpen && editRecipe && editOverrides && editable.includes(job.status)}
        <div class="sidebar-panel-stack" style="margin-top:8px;padding-top:8px;border-top:1px solid var(--border);gap:8px;">
          <RecipeControls
            recipe={editRecipe}
            compatOverrides={editOverrides}
            presets={setupPresets}
            idPrefix="jd-edit-"
            onUpdateRecipe={(fn) => updateEditRecipe(fn)}
            onUpdateCompat={(fn) => updateEditOverrides(fn)}
            onChoosePreset={(id) => applyEditPreset(id)}
          />

          <label style="font-size:11px;">
            <span class="muted">Destination Path</span>
            <input class="input mono" type="text" bind:value={editDestPath} />
          </label>
          <div class="inline-row" style="gap:6px;justify-content:flex-end;">
            <button type="button" class="btn btn-sm btn-secondary" onclick={() => closeJobEditor()}>Cancel</button>
            <button type="button" id="jd-edit-save" class="btn btn-sm btn-primary" disabled={editSaving} onclick={() => saveJobEditor(job)}>
              {editSaving ? 'Saving…' : 'Apply Job Changes'}
            </button>
          </div>
        </div>
      {/if}
    </div>

    {#if effectivePlan && Array.isArray(effectivePlan.issues) && effectivePlan.issues.length > 0}
      <div class="setup-card" style="border-color:rgba(245,158,11,0.45);background:rgba(245,158,11,0.07);">
        <span class="setup-kicker">Compatibility Issues ({effectivePlan.issues.length})</span>
        <div class="sidebar-panel-stack" style:gap="8px">
          {#each effectivePlan.issues as iss, i (i)}
            {@const baseRecipe = job.status === 'listed' ? (chromeState.queueSetup?.queue?.recipe ?? job.recipe) : job.recipe}
            {@const baseCompat = baseRecipe?.compat_overrides}
            {@const ov = mergeCompatOverrides(baseCompat, job.compat_overrides)}
            <div style="font-size:11.5px;line-height:1.4;display:flex;flex-direction:column;gap:6px;">
              <div><strong>{iss.summary}</strong> — {iss.details}</div>
              {#if editable.includes(job.status)}
                <div class="inline-row" style="gap:6px;flex-wrap:wrap;">
                  {#if iss.kind === 'unsupported_video_feature' && iss.summary.includes('HDR') && !ov.allow_hdr_encode && !ov.tonemap_hdr_to_sdr}
                    <button
                      type="button"
                      class="btn btn-sm btn-secondary"
                      disabled={quickFixBusy}
                      onclick={() => applyCompatQuickFix(
                        { compat_overrides: { ...job.compat_overrides, tonemap_hdr_to_sdr: true, allow_hdr_encode: false } },
                        'Enabled HDR → SDR (Rec.709) tonemapping.'
                      )}
                    >Convert HDR → SDR</button>
                    <button
                      type="button"
                      class="btn btn-sm btn-secondary"
                      disabled={quickFixBusy}
                      onclick={() => applyCompatQuickFix(
                        { compat_overrides: { ...job.compat_overrides, allow_hdr_encode: true, tonemap_hdr_to_sdr: false } },
                        'Enabled HDR/wide-gamut output.'
                      )}
                    >Allow HDR Output</button>
                  {/if}
                  {#if iss.kind === 'unsupported_video_feature' && (iss.details.includes('pixel format') || iss.details.includes('Unknown pixel format')) && !ov.allow_pix_fmt_convert}
                    <button
                      type="button"
                      class="btn btn-sm btn-secondary"
                      disabled={quickFixBusy}
                      onclick={() => applyCompatQuickFix(
                        { compat_overrides: { ...job.compat_overrides, allow_pix_fmt_convert: true } },
                        'Enabled 4:2:0 pixel-format conversion.'
                      )}
                    >Convert to 4:2:0</button>
                  {/if}
                  {#if iss.kind === 'unsupported_video_feature' && iss.details.includes('Interlaced') && !ov.allow_deinterlace}
                    <button
                      type="button"
                      class="btn btn-sm btn-secondary"
                      disabled={quickFixBusy}
                      onclick={() => applyCompatQuickFix(
                        { compat_overrides: { ...job.compat_overrides, allow_deinterlace: true } },
                        'Enabled deinterlacing (bwdif).'
                      )}
                    >Allow Deinterlace</button>
                  {/if}
                  {#if iss.can_use_mkv && baseRecipe?.container !== 'mkv'}
                    <button
                      type="button"
                      class="btn btn-sm btn-secondary"
                      disabled={quickFixBusy}
                      onclick={() => applyCompatQuickFix(
                        { recipe: { ...baseRecipe, container: 'mkv' } },
                        'Switched job container to MKV.'
                      )}
                    >Switch to MKV</button>
                  {/if}
                  {#if iss.can_remux && baseRecipe?.family !== 'remux'}
                    <button
                      type="button"
                      class="btn btn-sm btn-secondary"
                      disabled={quickFixBusy}
                      onclick={() => applyCompatQuickFix(
                        { recipe: { ...baseRecipe, family: 'remux' } },
                        'Switched job to Remux mode.'
                      )}
                    >Switch to Remux</button>
                  {/if}
                  {#if iss.kind === 'mp4_incompatible_audio' && iss.can_opt_in_fallback && !ov.allow_mp4_audio_aac_fallback}
                    <button
                      type="button"
                      class="btn btn-sm btn-secondary"
                      disabled={quickFixBusy}
                      onclick={() => applyCompatQuickFix(
                        { compat_overrides: { ...job.compat_overrides, allow_mp4_audio_aac_fallback: true } },
                        'Enabled AAC audio fallback for MP4.'
                      )}
                    >Convert Audio to AAC</button>
                  {/if}
                  {#if iss.kind === 'mp4_incompatible_subtitle' && iss.can_opt_in_fallback && !ov.allow_mp4_sub_mov_text_fallback}
                    <button
                      type="button"
                      class="btn btn-sm btn-secondary"
                      disabled={quickFixBusy}
                      onclick={() => applyCompatQuickFix(
                        { compat_overrides: { ...job.compat_overrides, allow_mp4_sub_mov_text_fallback: true } },
                        'Enabled mov_text subtitle conversion for MP4.'
                      )}
                    >Convert to mov_text</button>
                  {/if}
                  {#if iss.kind.startsWith('mp4_incompatible_') && !ov.omit_incompatible_tracks}
                    <button
                      type="button"
                      class="btn btn-sm btn-secondary"
                      disabled={quickFixBusy}
                      onclick={() => applyCompatQuickFix(
                        { compat_overrides: { ...job.compat_overrides, omit_incompatible_tracks: true } },
                        'Enabled omitting incompatible MP4 tracks.'
                      )}
                    >Omit Incompatible</button>
                  {/if}
                  {#if !ov.force_override_gates && !['no_video_stream', 'unreadable_input', 'multiple_moving_video_streams'].includes(iss.kind)}
                    <button
                      type="button"
                      class="btn btn-sm btn-secondary"
                      title="May convert or omit incompatible tracks. Does not enqueue this job."
                      disabled={quickFixBusy}
                      onclick={() => applyCompatQuickFix(
                        { compat_overrides: { ...job.compat_overrides, force_override_gates: true } },
                        'Compatibility fallbacks applied.'
                      )}
                    >Allow compatibility fallbacks</button>
                  {/if}
                </div>
              {/if}
            </div>
          {/each}
        </div>
      </div>
    {/if}

    {#if effectivePlan && Array.isArray(effectivePlan.tracks)}
      <div class="setup-card">
        <span class="setup-kicker">Explicit Stream Plan ({effectivePlan.tracks.length} tracks)</span>
        <div class="sidebar-panel-stack" style:gap="5px">
          {#each effectivePlan.tracks as track (track.stream_index)}
            <div style="font-size:11px;padding:6px 8px;border-radius:7px;background:var(--surface);border:1px solid var(--border);">
              <span class="mono">#{track.stream_index}</span> <strong>{track.codec_type}</strong> ({track.codec_name}) → {track.action}
              {#if editable.includes(job.status) && track.codec_type === 'video' && !track.is_attached_pic && track.action === 'omit'}
                <button
                  type="button"
                  class="btn btn-sm btn-secondary"
                  disabled={quickFixBusy}
                  title="Keep this video stream and omit other angles"
                  onclick={() => applyCompatQuickFix(
                    { compat_overrides: { ...job.compat_overrides, selected_video_stream: track.stream_index } },
                    'Video stream selected.'
                  )}
                >Use video #{track.stream_index}</button>
              {/if}
            </div>
          {/each}
        </div>
        {#if approvedOverrideLabels.length > 0}
          <div class="muted" style="font-size:10.5px;margin-top:6px;">Approved overrides: {approvedOverrideLabels.join(' · ')}</div>
        {/if}
      </div>
    {/if}

    <div class="setup-card">
      <div class="setup-card-head">
        <span class="inline-row" style="gap:6px;">
          <span class="setup-kicker">FFmpeg Command</span>
          {#if job.status === 'listed'}
            <span class="badge" style="font-size:9.5px;padding:1px 6px;">Live from Queue Setup</span>
          {:else if detail.origReplaced}
            <span class="badge" style="font-size:9.5px;padding:1px 6px;">Past encode</span>
          {/if}
        </span>
        {#if effectiveCommand}
          <button
            type="button"
            id="jd-copy-command"
            class="btn-link"
            title="Copy exact FFmpeg CLI command"
            onclick={copyCommand}
          >Copy Command</button>
        {/if}
      </div>
      <pre class="mono muted" style="font-size:10px;white-space:pre-wrap;word-break:break-all;margin:0;">{effectiveCommand || 'Will be planned before encode'}</pre>
    </div>

    {#if job.error_message || job.status_reason || job.diagnostics}
      <div class="setup-card">
        <div class="setup-card-head">
          <span class="setup-kicker">{job.status === 'failed' || job.status === 'needs_attention' ? 'Error & FFmpeg Log' : 'Status Reason & FFmpeg Log'}</span>
          {#if job.diagnostics}
            <button
              type="button"
              class="btn-link"
              onclick={() => {
                const text = [job.error_message || job.status_reason, effectiveCommand ? `Command:\n${effectiveCommand}` : '', job.diagnostics ? `FFmpeg Log:\n${job.diagnostics}` : ''].filter(Boolean).join('\n\n');
                navigator.clipboard?.writeText(text).then(
                  () => showToast('Copied FFmpeg log to clipboard', 'ok'),
                  () => showToast('Failed to copy log', 'warn'),
                );
              }}
            >Copy Log</button>
          {/if}
        </div>
        {#if job.error_message}<div class="tc-error-msg" style="font-size:11.5px;color:var(--danger, var(--err));margin-bottom:6px;">{job.error_message}</div>
        {:else if job.status_reason}<div class="tc-error-msg" style="font-size:11.5px;color:var(--warn);margin-bottom:6px;">{job.status_reason}</div>{/if}
        {#if tolerantAdvice}
          <div class="tc-tolerant-advice" class:likely-safe={tolerantAdvice.safety === 'likely_safe'} class:caution={tolerantAdvice.safety === 'caution'} class:unlikely={tolerantAdvice.safety === 'unlikely_to_help'} style="margin-bottom:6px;">
            <span class="tc-tolerant-advice-badge">{tolerantAdvice.headline}:</span>
            <span class="muted">{tolerantAdvice.reason}</span>
          </div>
        {/if}
        {#if job.diagnostics}
          {#key job.id}
            <details open={job.status === 'failed'}>
              <summary class="btn-link" style="font-size:11px;cursor: default;">Show full FFmpeg output</summary>
              <pre class="mono muted tc-error-msg" style="font-size:10px;white-space:pre-wrap;word-break:break-all;margin:6px 0 0;max-height:220px;overflow:auto;">{job.diagnostics.split('\n').slice(-80).join('\n')}</pre>
            </details>
          {/key}
        {/if}
      </div>
    {/if}
  {:else}
    <div class="setup-card" style="text-align:center;padding:24px;"><span class="muted" style:font-size="12px">Select a video to play it inline and inspect its stream plan, output path, and FFmpeg command.</span></div>
  {/if}
</div>

<style>
  .jd-path-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    min-width: 0;
  }
  .jd-inline-copy-btn {
    flex-shrink: 0;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 22px;
    height: 22px;
    padding: 0;
    border: none;
    border-radius: 5px;
    background: transparent;
    color: var(--muted);
    cursor: default;
    transition: background 120ms ease, color 120ms ease;
  }
  .jd-inline-copy-btn:hover {
    background: var(--hover-bg, rgba(255, 255, 255, 0.08));
    color: var(--text);
  }
  .jd-action-groups {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .jd-action-group {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .jd-action-group-label {
    font-size: 10px;
    font-weight: 600;
    color: var(--muted);
    letter-spacing: 0.02em;
  }
  .jd-quick-enqueue-box {
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--canvas, var(--surface));
    overflow: hidden;
  }
  .jd-quick-enqueue-toggle {
    width: 100%;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    padding: 6px 9px;
    border: none;
    background: transparent;
    color: var(--text);
    font-size: 11.5px;
    font-weight: 600;
    cursor: default;
  }
  .jd-quick-enqueue-toggle:hover {
    background: var(--hover-bg, rgba(255, 255, 255, 0.06));
  }
  .jd-quick-enqueue-body {
    padding: 8px 9px;
    border-top: 1px solid var(--border);
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
  }
</style>
