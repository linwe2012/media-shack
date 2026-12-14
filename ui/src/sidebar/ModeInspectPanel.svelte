<script lang="ts">
  import { untrack } from "svelte";
  import { settingsView } from "../settings-view.svelte";
  import { emitAppEvent } from "../chrome/events";
  import { sidebarState } from "./sidebar-state.svelte";
  import PreviewLoopToggle from "../components/PreviewLoopToggle.svelte";
  import { previewLoopState } from "../components/previewLoop.svelte";

  const v = $derived(sidebarState.modeInspect);

  let tagDraft = $state("");
  let videoEl: HTMLVideoElement | undefined = $state(undefined);
  let videoLoading = $state(true);
  let videoFailed = $state(false);
  let posterUrl = $state<string | null>(null);
  let posterErr = $state<string | null>(null);

  // The controller refreshes the surrounding object on every progress event.
  // Derive a stable selection so refreshes cannot restart the player/decoder.
  const selected = $derived(v && (v.mode === "organize" || v.mode === "edit")
    ? JSON.stringify([v.mode, v.jobId, v.sourcePath, v.bytesLabel]) : null);
  $effect(() => {
    if (!selected) return;
    const current = untrack(() => v);
    if (!current || (current.mode !== "organize" && current.mode !== "edit")) return;
    tagDraft = "";
    videoLoading = true;
    videoFailed = false;
    posterUrl = null;
    posterErr = null;
    if (current.isImage || current.isMock || !settingsView.showInlinePreview) return;
    const reqJobId = current.jobId;
    let cancelled = false;
    void current
      .loadPoster(reqJobId)
      .then((res) => {
        if (cancelled) return;
        posterUrl = res.url;
        videoLoading = false;
      })
      .catch((err) => {
        if (cancelled) return;
        const msg = String(err);
        if (msg.includes("__POSTER_PREEMPTED__")) return;
        videoLoading = false;
        posterErr = msg;
      });
    return () => {
      cancelled = true;
    };
  });

  $effect(() => {
    if (videoEl) {
      videoEl.muted = settingsView.previewMuted;
      videoEl.loop = previewLoopState.enabled;
    }
  });
</script>

{#if v}
  {#if v.mode === "empty"}
    <div class="setup-card" style="text-align:center;padding:24px;">
      <span class="muted" style="font-size:12px;">{v.message}</span>
    </div>

  {:else if v.mode === "edit" || v.mode === "organize"}
    <div class="setup-card">
      <div class="setup-card-head">
        <span class="setup-kicker">Preview</span>
        <div class="inline-row" style="gap:8px;">
          {#if settingsView.showInlinePreview && !v.isImage && !v.isMock}
            <PreviewLoopToggle id="org-ins-toggle-loop" />
            <button
              type="button"
              id="org-ins-toggle-mute"
              class="btn-link"
              aria-pressed={settingsView.previewMuted}
              title={settingsView.previewMuted ? "Unmute all preview videos" : "Mute all preview videos"}
              onclick={() => {
                emitAppEvent("ms-settings-preview-muted", { enabled: !settingsView.previewMuted });
              }}
            >
              {settingsView.previewMuted ? "Muted (All)" : "Mute All"}
            </button>
          {/if}
          <button
            type="button"
            id="org-ins-toggle-preview"
            class="btn-link"
            title={settingsView.showInlinePreview ? "Hide inline media preview" : "Show inline media preview"}
            onclick={() => {
              emitAppEvent("ms-settings-show-inline-preview", { enabled: !settingsView.showInlinePreview });
            }}
          >
            {settingsView.showInlinePreview ? "Hide Preview" : "Show Preview"}
          </button>
        </div>
      </div>

      {#if settingsView.showInlinePreview}
        <div id="org-inline-stage" class="inline-player-stage">
          {#if v.isMock}
            <div class="inline-player-fallback"><span>Synthetic mock video (virtual filesystem — no disk media to play).</span></div>
          {:else if v.isImage}
            <img id="org-inline-img" src={v.mediaUrl} alt={v.fileName} />
          {:else if videoFailed && posterUrl}
            <img id="org-inline-img" src={posterUrl} alt={v.fileName} />
          {:else if videoFailed && posterErr}
            <div class="inline-player-fallback">
              <span>Preview unavailable: {posterErr}</span>
              <button type="button" class="btn btn-sm" onclick={() => {
                const current = v;
                if (!current || (current.mode !== "organize" && current.mode !== "edit")) return;
                const key = selected;
                posterErr = null;
                void current.loadPoster(current.jobId, true)
                  .then((result) => { if (key === selected) posterUrl = result.url; })
                  .catch((err) => { if (key === selected) posterErr = String(err); });
              }}>Retry preview</button>
              <button type="button" id="org-inline-ext" class="btn btn-sm btn-secondary" onclick={() => v.onOpenExternal()}>Open in Default Player</button>
            </div>
          {:else if videoFailed}
            <div class="inline-player-fallback">
              <div class="inline-player-spinner" aria-hidden="true"></div>
              <span>Loading preview image…</span>
            </div>
          {:else}
            {#key v.jobId}
              <video
                bind:this={videoEl}
                id="org-inline-video"
                controls
                playsinline
                muted={settingsView.previewMuted}
                loop={previewLoopState.enabled}
                preload="metadata"
                src={v.mediaUrl}
                poster={posterUrl ?? undefined}
                onloadedmetadata={() => { videoLoading = false; }}
                onloadeddata={() => { videoLoading = false; }}
                onerror={() => { videoFailed = true; }}
              ></video>
            {/key}
            {#if videoLoading}
              <div id="org-inline-loading" class="inline-player-loading-overlay">
                <div class="inline-player-spinner" aria-hidden="true"></div>
                <span>Loading preview…</span>
              </div>
            {/if}
          {/if}
        </div>
        {#if videoFailed && posterUrl}
          <div id="org-inline-notice" class="inline-player-notice inline-player-notice-col" role="status">
            <div class="inline-player-notice-head">
              <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3Z"/><path d="M12 9v4"/><path d="M12 17h.01"/></svg>
              <span>Cached preview image — original format isn't natively playable in the embedded player.</span>
            </div>
            <button type="button" id="org-inline-ext" class="btn btn-sm btn-secondary" style="align-self:flex-start;" onclick={() => v.onOpenExternal()}>Open in Default Player</button>
          </div>
        {/if}
      {/if}

      <div style="font-size:13px;font-weight:700;word-break:break-all;">{v.fileName}</div>
      <div class="mono muted" style="font-size:11px;word-break:break-all;">{v.sourcePath}</div>
      <div class="muted tabular-nums" style="font-size:11.5px;">{v.bytesLabel} · {v.metaSummary}</div>
    </div>

    {#if v.mode === "organize"}
    <div class="setup-card">
      <span class="setup-kicker">Tags ({v.tags.length})</span>
      <div class="inline-row" style="gap:4px;flex-wrap:wrap;">
        {#if v.tags.length > 0}
          {#each v.tags as tag (tag)}
            <span class="tag-chip">
              {tag}
              <button type="button" class="tag-chip-x" onclick={() => v.onUntag(tag)}>×</button>
            </span>
          {/each}
        {:else}
          <span class="muted" style="font-size:11px;">No tags yet.</span>
        {/if}
      </div>
      <div class="inline-row" style="gap:6px;margin-top:4px;">
        <input
          type="text"
          id="org-ins-tag-inp"
          class="full-input"
          placeholder="Add tag…"
          bind:value={tagDraft}
          onkeydown={(e) => {
            if (e.key === "Enter" && tagDraft.trim()) {
              e.preventDefault();
              v.onAddTag(tagDraft.trim());
              tagDraft = "";
            }
          }}
        />
        <button
          type="button"
          id="org-ins-tag-add"
          class="btn btn-sm btn-secondary"
          onclick={() => {
            const val = tagDraft.trim();
            if (!val) return;
            v.onAddTag(val);
            tagDraft = "";
          }}
        >
          Add
        </button>
      </div>
    </div>
    {/if}

  {:else if v.mode === "repair"}
    <div class="setup-card">
      <span class="setup-kicker">Repair Diagnosis</span>
      <div style="font-size:12.5px;font-weight:600;word-break:break-all;">{v.fileName}</div>
      {#if v.diagnosis}
        <div class="muted tabular-nums" style="font-size:11px;">
          Size: {v.diagnosis.fileSizeLabel} · SHA-256: <span class="mono">{v.diagnosis.sha256Short}…</span>
        </div>
        {#if v.diagnosis.anomalies.length > 0}
          <ul style="margin:4px 0 0 16px;padding:0;font-size:11px;color:var(--warn);">
            {#each v.diagnosis.anomalies as anomaly}
              <li>{anomaly}</li>
            {/each}
          </ul>
        {/if}
        {#if v.diagnosis.atomsSummary}
          <div class="muted mono" style="font-size:10.5px;margin-top:4px;">Atoms: {v.diagnosis.atomsSummary}</div>
        {/if}
      {:else}
        <p class="muted" style="font-size:11.5px;margin:0;">Click <strong>Diagnose</strong> or <strong>Run Repair</strong> to inspect MP4 atoms and recover streams.</p>
      {/if}
    </div>

    {#if v.previewSheetUrl}
      <div class="setup-card">
        <span class="setup-kicker">Recovered Contact Sheet</span>
        <img src={v.previewSheetUrl} style="width:100%;border-radius:8px;border:1px solid var(--border);" alt="Recovered contact sheet" />
      </div>
    {/if}

    {#if v.report}
      <div class="setup-card">
        <span class="setup-kicker">Recovery Report</span>
        <div style="font-size:11.5px;">Strategy: <strong>{v.report.selectedStrategy}</strong></div>
        <div class="muted tabular-nums" style="font-size:11px;">
          Frames: {v.report.frames} · Duration: {v.report.durationLabel} · Integrity: {v.report.integrityLabel}
        </div>
        <div class="inline-row" style="gap:6px;margin-top:6px;">
          <button type="button" id="rep-exp-json" class="btn btn-sm btn-secondary" onclick={() => v.onExportJson()}>Export JSON</button>
          <button type="button" id="rep-exp-txt" class="btn btn-sm btn-ghost" onclick={() => v.onExportTxt()}>Export TXT</button>
        </div>
      </div>
    {/if}

  {:else if v.mode === "explore"}
    <div class="setup-card">
      <div class="setup-card-head">
        <span class="setup-kicker">6-Frame Scene Preview</span>
        <div class="inline-row" style="gap:8px;">
          {#if v.storyboardError}
            <button type="button" id="ins-sb-retry" class="btn-link" onclick={() => v.onRetryStoryboard()}>Retry Frames</button>
          {/if}
          <button type="button" id="ins-preview-15" class="btn-link" onclick={() => v.onPreview15s()}>15s Compare</button>
        </div>
      </div>
      <div class="storyboard-grid">
        {#each v.stamps as pct, i (pct)}
          <div class="storyboard-cell">
            {#if v.cachedUrls && v.cachedUrls[i]}
              <img src={v.cachedUrls[i]} alt={`Frame ${Math.round(pct * 100)}%`} />
            {:else}
              <div style="width:100%;height:100%;display:flex;align-items:center;justify-content:center;color:#71717A;font-size:10px;">
                {v.storyboardError || v.cachedUrls ? "Unavailable" : "Loading…"}
              </div>
            {/if}
            <span class="storyboard-ts">{Math.round(pct * 100)}%</span>
          </div>
        {/each}
      </div>
      {#if v.storyboardError}
        <div class="muted" style="font-size:10.5px;">Preview frame skipped: {v.storyboardError}</div>
      {/if}
      <div>
        <div style="font-size:12px;font-weight:600;word-break:break-all;">{v.fileName}</div>
        <div class="muted tabular-nums" style="font-size:11px;margin-top:2px;">{v.metaLine}</div>
      </div>
    </div>

    <div class="setup-card">
      <span class="setup-kicker">Decision for This Video</span>
      <button type="button" class="decision-btn" class:active={v.decision === "protected"} onclick={() => v.onSetDecision(v.decision === "protected" ? "unreviewed" : "protected")}>
        <span>★ Protect &amp; Keep Original</span><span class="muted" style="font-size:10px;">Lock file</span>
      </button>
      <button type="button" class="decision-btn" class:active={v.decision === "compress_balanced"} onclick={() => v.onSetDecision(v.decision === "compress_balanced" ? "unreviewed" : "compress_balanced")}>
        <span>Compress · Balanced</span><span class="muted" style="font-size:10px;">HEVC CRF 20</span>
      </button>
      <button type="button" class="decision-btn" class:active={v.decision === "compress_compact"} onclick={() => v.onSetDecision(v.decision === "compress_compact" ? "unreviewed" : "compress_compact")}>
        <span>Compress · Compact (Max GB)</span><span class="muted" style="font-size:10px;">AV1 CRF 28</span>
      </button>
      <button type="button" class="decision-btn" class:active={v.decision === "repair"} onclick={() => v.onSetDecision(v.decision === "repair" ? "unreviewed" : "repair")}>
        <span>Needs Repair</span><span class="muted" style="font-size:10px;">Fix header</span>
      </button>
      <button type="button" id="ins-fwd-one" class="btn btn-sm btn-primary" style="width:100%;margin-top:4px;" onclick={() => v.onForwardOne()}>
        Forward This File to Another Tab →
      </button>
    </div>
  {/if}
{/if}
