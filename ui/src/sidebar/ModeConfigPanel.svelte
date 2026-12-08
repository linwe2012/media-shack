<script lang="ts">
  import { formatBytes } from "../format-media";
  import { settingsView, type SettingsModelDownloadProgress } from "../settings-view.svelte";
  import { sidebarState } from "./sidebar-state.svelte";

  const cfg = $derived(sidebarState.modeConfig);
  let clearingCache = $state(false);

  function formatDownloadMeta(p: SettingsModelDownloadProgress | null): string {
    if (!p) return "";
    if (p.total_bytes && p.total_bytes > 0) {
      const pct = Math.min(100, Math.round((p.downloaded_bytes / p.total_bytes) * 100));
      return `${pct}% · ${formatBytes(p.downloaded_bytes)} / ${formatBytes(p.total_bytes)}`;
    }
    return p.downloaded_bytes > 0 ? formatBytes(p.downloaded_bytes) : "";
  }

  function downloadPct(p: SettingsModelDownloadProgress | null): number {
    if (!p || !p.total_bytes || p.total_bytes <= 0) return 0;
    return Math.min(100, Math.round((p.downloaded_bytes / p.total_bytes) * 100));
  }
</script>

{#if cfg}
  {#if cfg.mode === "explore"}
    <div class="setup-card">
      <span class="setup-kicker">Resource Bundle Summary</span>
      <div class="mono muted" style="font-size:11px;word-break:break-all;background:var(--surface);padding:7px;border-radius:7px;border:1px solid var(--border);">
        {cfg.resourceSource}
      </div>
      <div class="seg-pair-grid tabular-nums">
        <div style="padding:7px;border-radius:8px;background:var(--surface);border:1px solid var(--border);">
          <div class="muted" style="font-size:10px;">Total Scanned</div>
          <div style="font-size:12.5px;font-weight:700;">{cfg.totalBytesLabel}</div>
        </div>
        <div style="padding:7px;border-radius:8px;background:var(--surface);border:1px solid var(--border);">
          <div style="font-size:10px;color:var(--warn);">Protected ★</div>
          <div style="font-size:12.5px;font-weight:700;">{cfg.protectedBytesLabel}</div>
        </div>
      </div>
      <div style="padding:8px;border-radius:8px;background:rgba(16,185,129,0.1);border:1px solid rgba(16,185,129,0.28);">
        <div style="font-size:10px;color:var(--ok);">Tagged for Compression</div>
        <div style="font-size:12px;font-weight:600;">{cfg.compressBytesLabel} selected</div>
      </div>
    </div>
    <div class="setup-card">
      <span class="setup-kicker">Pipeline Tip</span>
      <p class="muted" style="font-size:11.5px;line-height:1.45;margin:0;">
        Click any video to load real extracted storyboard frames in <strong>Inspect &amp; Decide</strong>. Mark key masters <strong>★ Keep</strong>, tag the rest <strong>Balanced</strong> or <strong>Compact</strong>, then click <strong>Forward →</strong> to send them straight to a Transcode tab.
      </p>
    </div>

  {:else if cfg.mode === "organize"}
    {@const ocrEng = settingsView.ocrEngine}
    {@const ocrAiActive = Boolean(ocrEng && ocrEng.active_engine === "rust_ai")}
    {@const visionEng = settingsView.visionEngine}
    {@const visionAiActive = Boolean(visionEng && visionEng.active_engine === "rust_ai")}
    {@const faceEng = settingsView.faceEngine}

    {#if cfg.sideTab === "duplicates" || cfg.sideTab === "catalog_dups"}
      {@const pctRange = Math.max(0, Math.min(100, Math.round(((cfg.dedupePerceptualPct - 60) / (99 - 60)) * 100)))}
      <div class="setup-card">
        <span class="setup-kicker">Duplicate &amp; Similar Scan Rules</span>
        <label class="check-row-card" style="cursor:pointer;">
          <span class="check-title">Exact BLAKE3 + SHA-256 hash</span>
          <input
            type="checkbox"
            id="cfg-ded-sha"
            class="switch-chk"
            checked={cfg.dedupeAlsoSha256}
            onchange={(e) => cfg.onToggleSha256((e.currentTarget as HTMLInputElement).checked)}
          />
        </label>
        <label class="check-row-card" style="cursor:pointer;">
          <span class="check-title">Perceptual match</span>
          <input
            type="checkbox"
            id="cfg-ded-perc"
            class="switch-chk"
            checked={cfg.dedupePerceptual}
            onchange={(e) => cfg.onTogglePerceptual((e.currentTarget as HTMLInputElement).checked)}
          />
        </label>
        <div class="field-block" style="margin-top:6px;{cfg.dedupePerceptual ? '' : 'opacity:0.5;pointer-events:none;'}">
          <div class="setup-row-between">
            <span class="field-label">Perceptual Match Threshold</span>
            <div class="inline-row" style="gap:6px;">
              <span id="cfg-ded-perc-val" class="mono" style="font-size:11.5px;font-weight:600;">≥{cfg.dedupePerceptualPct}%</span>
              {#if cfg.dedupePerceptualPct !== cfg.defaultPerceptualPct}
                <button type="button" id="cfg-ded-perc-reset" class="btn-link" style="font-size:10.5px;" onclick={() => cfg.onPerceptualPctReset()}>
                  Reset {cfg.defaultPerceptualPct}%
                </button>
              {/if}
            </div>
          </div>
          <input
            type="range"
            id="cfg-ded-perc-pct"
            min="60"
            max="99"
            step="1"
            value={cfg.dedupePerceptualPct}
            class="crf-range-full"
            style={`--range-pct:${pctRange}%`}
            aria-label="Perceptual match similarity percentage"
            disabled={!cfg.dedupePerceptual}
            oninput={(e) => cfg.onPerceptualPctInput(Number((e.currentTarget as HTMLInputElement).value))}
          />
          <div class="setup-row-between muted" style="font-size:10px;">
            <span>60% (Broader)</span>
            <span>Default {cfg.defaultPerceptualPct}%</span>
            <span>99% (Strict)</span>
          </div>
        </div>
        {#if cfg.sideTab === "duplicates"}
          <button
            type="button"
            id="cfg-ded-run"
            class="btn btn-sm btn-secondary"
            style="margin-top:8px;"
            disabled={cfg.dedupeBusy || cfg.jobsCount < 2}
            title={cfg.jobsCount < 2 ? "Attach at least 2 files to scan for duplicates" : ""}
            onclick={() => cfg.onRunDedupe()}
          >
            Run Duplicate Scan
          </button>
        {/if}
      </div>
      <div class="setup-card">
        <span class="setup-kicker">SQLite Hash Cache</span>
        <div class="muted tabular-nums" style="font-size:11.5px;">
          {cfg.cacheEntryCount} cached files · {cfg.cacheTotalBytesLabel} indexed ({cfg.cacheEstimateLabel})
        </div>
        <button
          type="button"
          id="cfg-clear-cache"
          class="btn btn-sm btn-secondary"
          disabled={clearingCache || cfg.cacheEntryCount === 0}
          title={cfg.cacheEntryCount === 0 ? "Hash cache is already empty" : ""}
          onclick={() => {
            if (clearingCache) return;
            clearingCache = true;
            void cfg.onClearHashCache().finally(() => { clearingCache = false; });
          }}
        >
          {clearingCache ? "Deleting…" : "Delete Hash Cache"}
        </button>
      </div>

    {:else if cfg.sideTab === "largest"}
      <div class="setup-card">
        <span class="setup-kicker">Storage Summary</span>
        <div class="muted tabular-nums" style="font-size:11.5px;">
          {cfg.totalCount.toLocaleString()} item{cfg.totalCount === 1 ? "" : "s"} · {cfg.totalBytesLabel} total{cfg.orgSelectedCount > 0 ? ` · ${cfg.orgSelectedCount} selected` : ""}
        </div>
      </div>
      <div class="setup-card">
        <span class="setup-kicker">Media Tools (Global)</span>
        <div class="sidebar-panel-stack" style="gap:6px;margin-top:6px;font-size:11.5px;">
          <div class="setup-row-between">
            <span>ExifTool</span>
            <span class="badge" class:badge-ok={Boolean(settingsView.tools.exiftool_path)} title={settingsView.tools.exiftool_path || "ExifTool not detected"}>
              {settingsView.tools.exiftool_path ? "Installed" : "Not installed"}
            </span>
          </div>
          <div class="setup-row-between">
            <span>PAR2 Parity</span>
            <span class="badge" class:badge-ok={Boolean(settingsView.tools.par2_path)} title={settingsView.tools.par2_path || "PAR2 not detected"}>
              {settingsView.tools.par2_path ? "Installed" : "Not installed"}
            </span>
          </div>
        </div>
        <div class="inline-row" style="gap:6px;margin-top:10px;flex-wrap:wrap;">
          <button type="button" id="side-set-ffmpeg" class="btn btn-sm btn-secondary" onclick={() => window.dispatchEvent(new CustomEvent("ms-open-tools-modal"))}>
            Configure FFmpeg…
          </button>
        </div>
      </div>

    {:else if cfg.sideTab === "watermarks"}
      {@const ocrIsAi = !ocrEng || ocrEng.mode !== "heuristic_only"}
      {@const visionIsAi = !visionEng || visionEng.mode !== "fast_rust"}
      <div class="setup-card">
        <div class="setup-row-between">
          <span class="setup-kicker" style="margin:0;">OCR Engine (Global)</span>
          {#if ocrEng}
            <span class="badge" class:badge-ok={ocrAiActive} title={ocrEng.active_engine_label}>{ocrEng.active_engine_label}</span>
          {:else}
            <span class="badge">Checking…</span>
          {/if}
        </div>
        <div class="muted" style="font-size:11.5px;margin-top:4px;">Native Rust AI OCR (PP-OCRv6, 50+ languages) or fast classical corner-overlay heuristics.</div>
        <div class="mode-switcher settings-seg" style="margin-top:8px;" role="group" aria-label="OCR Engine Method">
          <button type="button" class="tab-mode-btn" class:active={ocrIsAi} onclick={() => window.dispatchEvent(new CustomEvent("ms-settings-ocr-mode", { detail: { mode: "rust_ai" } }))}>AI (PP-OCRv6)</button>
          <button type="button" class="tab-mode-btn" class:active={!ocrIsAi} onclick={() => window.dispatchEvent(new CustomEvent("ms-settings-ocr-mode", { detail: { mode: "heuristic_only" } }))}>Classical</button>
        </div>
        {#if ocrIsAi}
          <div style="margin-top:8px;">
            {#if ocrEng && !ocrEng.rust_models_ready}
              {@const prog = settingsView.ocrDownloadProgress}
              {@const pct = downloadPct(prog)}
              {@const meta = formatDownloadMeta(prog)}
              <button
                type="button"
                id="side-set-ocr-dl"
                class="btn btn-sm btn-secondary model-dl-btn"
                class:is-downloading={settingsView.ocrDownloading}
                disabled={settingsView.ocrDownloading}
                onclick={() => window.dispatchEvent(new CustomEvent("ms-settings-ocr-download"))}
              >
                {#if settingsView.ocrDownloading}
                  <span class="model-dl-fill" style:width={`${pct}%`}></span>
                {/if}
                <span class="model-dl-label">
                  {settingsView.ocrDownloading ? (meta ? `Downloading PP-OCRv6… ${meta}` : "Downloading PP-OCRv6…") : "Download AI OCR Models"}
                </span>
              </button>
            {:else if ocrEng?.rust_models_ready}
              <span class="muted mono" style="font-size:11px;">PP-OCRv6 ready ({formatBytes(ocrEng.rust_models_bytes)})</span>
            {/if}
          </div>
        {/if}
        {#if settingsView.ocrDownloadError}
          <div style="color:var(--err);font-size:11px;margin-top:6px;">{settingsView.ocrDownloadError}</div>
        {/if}
      </div>

      <div class="setup-card">
        <div class="setup-row-between">
          <span class="setup-kicker" style="margin:0;">Visual Tagging Engine (Global)</span>
          {#if visionEng}
            <span class="badge" class:badge-ok={visionAiActive} title={visionEng.active_engine_label}>{visionEng.active_engine_label}</span>
          {:else}
            <span class="badge">Checking…</span>
          {/if}
        </div>
        <div class="muted" style="font-size:11.5px;margin-top:4px;">On-device SigLIP2 zero-shot scene &amp; subject tagging, or fast Rust color/motion tags.</div>
        <div class="mode-switcher settings-seg" style="margin-top:8px;" role="group" aria-label="Visual Tagging Method">
          <button type="button" class="tab-mode-btn" class:active={visionIsAi} onclick={() => window.dispatchEvent(new CustomEvent("ms-settings-vision-mode", { detail: { mode: "rust_ai" } }))}>AI (SigLIP2)</button>
          <button type="button" class="tab-mode-btn" class:active={!visionIsAi} onclick={() => window.dispatchEvent(new CustomEvent("ms-settings-vision-mode", { detail: { mode: "fast_rust" } }))}>Fast Rust</button>
        </div>
        {#if visionIsAi}
          <div style="margin-top:8px;">
            {#if visionEng && !visionEng.rust_models_ready}
              {@const prog = settingsView.visionDownloadProgress}
              {@const pct = downloadPct(prog)}
              {@const meta = formatDownloadMeta(prog)}
              <button
                type="button"
                id="side-set-vision-dl"
                class="btn btn-sm btn-secondary model-dl-btn"
                class:is-downloading={settingsView.visionDownloading}
                disabled={settingsView.visionDownloading}
                onclick={() => window.dispatchEvent(new CustomEvent("ms-settings-vision-download"))}
              >
                {#if settingsView.visionDownloading}
                  <span class="model-dl-fill" style:width={`${pct}%`}></span>
                {/if}
                <span class="model-dl-label">
                  {settingsView.visionDownloading ? (meta ? `Downloading SigLIP2… ${meta}` : "Downloading SigLIP2…") : "Download SigLIP2 Model"}
                </span>
              </button>
            {:else if visionEng?.rust_models_ready}
              <span class="muted mono" style="font-size:11px;">SigLIP2 ready ({formatBytes(visionEng.rust_models_bytes)})</span>
            {/if}
          </div>
        {/if}
        {#if settingsView.visionDownloadError}
          <div style="color:var(--err);font-size:11px;margin-top:6px;">{settingsView.visionDownloadError}</div>
        {/if}
      </div>

    {:else if cfg.sideTab === "faces" || cfg.sideTab === "catalog_people"}
      {@const faceIsAi = !faceEng || faceEng.mode !== "classical"}
      {@const faceIsQuality = faceEng?.mode === "ai_quality"}
      {@const faceSelectedReady = faceIsQuality ? Boolean(faceEng?.quality_models_ready) : Boolean(faceEng?.fast_models_ready)}
      {@const faceSelectedBytes = faceIsQuality ? (faceEng?.quality_models_bytes ?? 0) : (faceEng?.fast_models_bytes ?? 0)}
      {@const faceAiActive = faceEng?.active_engine === "ai_fast" || faceEng?.active_engine === "ai_quality"}
      <div class="setup-card">
        <div class="setup-row-between">
          <span class="setup-kicker" style="margin:0;">People &amp; Face Grouping (Global)</span>
          {#if faceEng}
            <span class="badge" class:badge-ok={faceAiActive} title={faceEng.active_engine_label}>{faceEng.active_engine_label}</span>
          {:else}
            <span class="badge">Checking…</span>
          {/if}
        </div>
        <label class="check-row-card" style="cursor:pointer;margin-top:6px;">
          <div class="min-w-0">
            <div class="check-title" style="font-size:12px;">Anonymous Face Grouping</div>
            <div class="check-sub" style="font-size:11px;">Enable opt-in local face clustering across all tabs</div>
          </div>
          <input
            type="checkbox"
            id="side-set-faces-enabled"
            class="switch-chk"
            checked={settingsView.facesEnabled}
            onchange={(e) => window.dispatchEvent(new CustomEvent("ms-settings-faces-enabled", { detail: { enabled: (e.currentTarget as HTMLInputElement).checked } }))}
          />
        </label>
        <div class="mode-switcher settings-seg" style="margin-top:8px;" role="group" aria-label="Face Grouping Method">
          <button type="button" class="tab-mode-btn" class:active={faceIsAi} onclick={() => window.dispatchEvent(new CustomEvent("ms-settings-face-mode", { detail: { mode: faceIsQuality ? "ai_quality" : "ai_fast" } }))}>AI</button>
          <button type="button" class="tab-mode-btn" class:active={!faceIsAi} onclick={() => window.dispatchEvent(new CustomEvent("ms-settings-face-mode", { detail: { mode: "classical" } }))}>Classical</button>
        </div>
        {#if faceIsAi}
          <div class="mode-switcher settings-seg" style="margin-top:6px;" role="group" aria-label="Face AI Model Tier">
            <button type="button" class="tab-mode-btn" class:active={!faceIsQuality} onclick={() => window.dispatchEvent(new CustomEvent("ms-settings-face-mode", { detail: { mode: "ai_fast" } }))}>Fast (MobileFaceNet)</button>
            <button type="button" class="tab-mode-btn" class:active={faceIsQuality} onclick={() => window.dispatchEvent(new CustomEvent("ms-settings-face-mode", { detail: { mode: "ai_quality" } }))}>Best (ArcFace)</button>
          </div>
          <div style="margin-top:8px;">
            {#if faceEng && !faceSelectedReady}
              {@const prog = settingsView.faceDownloadProgress}
              {@const pct = downloadPct(prog)}
              {@const meta = formatDownloadMeta(prog)}
              {@const idleLbl = faceIsQuality ? "Download ArcFace Models" : "Download Fast Face Models"}
              {@const busyLbl = faceIsQuality ? "Downloading ArcFace…" : "Downloading Face Models…"}
              <button
                type="button"
                id="side-set-face-dl"
                class="btn btn-sm btn-secondary model-dl-btn"
                class:is-downloading={settingsView.faceDownloading}
                disabled={settingsView.faceDownloading}
                onclick={() => window.dispatchEvent(new CustomEvent("ms-settings-face-download", { detail: { profile: settingsView.faceEngine?.mode } }))}
              >
                {#if settingsView.faceDownloading}
                  <span class="model-dl-fill" style:width={`${pct}%`}></span>
                {/if}
                <span class="model-dl-label">
                  {settingsView.faceDownloading ? (meta ? `${busyLbl} ${meta}` : busyLbl) : idleLbl}
                </span>
              </button>
            {:else if faceEng && faceSelectedReady}
              <span class="muted mono" style="font-size:11px;">{faceIsQuality ? "YuNet + ArcFace" : "YuNet + MobileFaceNet"} ready ({formatBytes(faceSelectedBytes)})</span>
            {/if}
          </div>
        {/if}
        {#if settingsView.faceDownloadError}
          <div style="color:var(--err);font-size:11px;margin-top:6px;">{settingsView.faceDownloadError}</div>
        {/if}
        <div class="muted" style="font-size:11px;margin-top:6px;">Face embeddings stay strictly on your device. You can purge biometric data anytime from Settings → Privacy &amp; Biometrics.</div>
      </div>

    {:else if cfg.sideTab === "folder" || cfg.sideTab === "batch" || cfg.sideTab === "library"}
      <div class="setup-card">
        <span class="setup-kicker">Metadata &amp; Local AI (Global)</span>
        <div class="sidebar-panel-stack" style="gap:6px;margin-top:6px;font-size:11.5px;">
          <div class="setup-row-between"><span>ExifTool Metadata</span><span class="badge" class:badge-ok={Boolean(settingsView.tools.exiftool_path)} title={settingsView.tools.exiftool_path || "ExifTool not detected"}>{settingsView.tools.exiftool_path ? "Installed" : "Not installed"}</span></div>
          <div class="setup-row-between"><span>Local LLM Assistant</span><span class="badge" class:badge-ok={settingsView.llm.enabled} title={settingsView.llm.enabled ? (settingsView.llm.model_name || settingsView.llm.provider) : "Local LLM disabled"}>{settingsView.llm.enabled ? (settingsView.llm.model_name || settingsView.llm.provider) : "Disabled"}</span></div>
          <div class="setup-row-between"><span>AI OCR Engine</span><span class="badge" class:badge-ok={ocrAiActive} title={ocrEng?.active_engine_label || "Checking…"}>{ocrEng?.active_engine_label || "Checking…"}</span></div>
          <div class="setup-row-between"><span>Visual Tagging</span><span class="badge" class:badge-ok={visionAiActive} title={visionEng?.active_engine_label || "Checking…"}>{visionEng?.active_engine_label || "Checking…"}</span></div>
        </div>
      </div>
      {#if cfg.sideTab === "folder"}
        <div class="setup-card">
          <span class="setup-kicker">Tags in This Tab ({cfg.tags.length})</span>
          <div class="inline-row" style="gap:4px;flex-wrap:wrap;">
            {#if cfg.tags.length > 0}
              {#each cfg.tags as tag (tag)}
                <span class="tag-chip">{tag}</span>
              {/each}
            {:else}
              <span class="muted" style="font-size:11px;">No tags yet.</span>
            {/if}
          </div>
        </div>
      {/if}

    {:else}
      <div class="setup-card">
        <span class="setup-kicker">Archival Tools (Global)</span>
        <div class="sidebar-panel-stack" style="gap:6px;margin-top:6px;font-size:11.5px;">
          <div class="setup-row-between"><span>ExifTool</span><span class="badge" class:badge-ok={Boolean(settingsView.tools.exiftool_path)} title={settingsView.tools.exiftool_path || "ExifTool not detected"}>{settingsView.tools.exiftool_path ? "Installed" : "Not installed"}</span></div>
          <div class="setup-row-between"><span>PAR2 Parity</span><span class="badge" class:badge-ok={Boolean(settingsView.tools.par2_path)} title={settingsView.tools.par2_path || "PAR2 not detected"}>{settingsView.tools.par2_path ? "Installed" : "Not installed"}</span></div>
        </div>
        <div class="inline-row" style="gap:6px;margin-top:10px;flex-wrap:wrap;">
          <button type="button" id="side-set-ffmpeg" class="btn btn-sm btn-secondary" onclick={() => window.dispatchEvent(new CustomEvent("ms-open-tools-modal"))}>Configure FFmpeg…</button>
          <button type="button" id="side-set-backup" class="btn btn-sm btn-ghost" onclick={() => window.dispatchEvent(new CustomEvent("ms-settings-backup-catalog"))}>Backup Catalog…</button>
        </div>
      </div>
    {/if}

    <div class="setup-card">
      <button
        type="button"
        id="side-set-open-all"
        class="btn btn-sm btn-secondary"
        style="width:100%;"
        onclick={() => {
          window.dispatchEvent(new CustomEvent("ms-open-settings-tab"));
          window.dispatchEvent(new CustomEvent("ms-request-switch-view", { detail: { view: "settings" } }));
        }}
      >
        Open All Global Settings…
      </button>
    </div>

  {:else if cfg.mode === "repair"}
    <div class="setup-card">
      <span class="setup-kicker">Repair Policy &amp; References</span>
      <div class="field-block">
        <div class="setup-row-between">
          <span class="field-label">Reference Videos ({cfg.repairRefs.length})</span>
          <button type="button" id="rp-add-ref" class="btn-link" onclick={() => cfg.onAddRef()}>+ Add ref…</button>
        </div>
        <div id="rp-refs-list" class="sidebar-panel-stack" style="gap:4px;">
          {#if cfg.repairRefs.length === 0}
            <span class="muted" style="font-size:11px;">None (recommended if moov is missing)</span>
          {:else}
            {#each cfg.repairRefs as ref, idx (ref.path)}
              <div class="inline-row" style="justify-content:space-between;padding:4px 7px;border-radius:6px;background:var(--surface);border:1px solid var(--border);font-size:11px;">
                <span class="truncate mono">{ref.name}</span>
                <button type="button" class="btn-link" onclick={() => cfg.onRemoveRef(idx)}>×</button>
              </div>
            {/each}
          {/if}
        </div>
      </div>
      <label class="check-row-card" style="cursor:pointer;">
        <span class="check-title">Deep bitstream &amp; candidate scan</span>
        <input
          type="checkbox"
          id="rp-deep"
          class="switch-chk"
          checked={cfg.deepScan}
          onchange={(e) => cfg.onSavePolicy({ deepScan: (e.currentTarget as HTMLInputElement).checked, videoOnly: cfg.videoOnly, timeoutSecs: cfg.timeoutSecs })}
        />
      </label>
      <label class="check-row-card" style="cursor:pointer;">
        <span class="check-title">Prioritize video-only (omit corrupt audio)</span>
        <input
          type="checkbox"
          id="rp-vonly"
          class="switch-chk"
          checked={cfg.videoOnly}
          onchange={(e) => cfg.onSavePolicy({ deepScan: cfg.deepScan, videoOnly: (e.currentTarget as HTMLInputElement).checked, timeoutSecs: cfg.timeoutSecs })}
        />
      </label>
      <div class="field-block">
        <span class="field-label">Timeout per file (seconds)</span>
        <input
          type="number"
          id="rp-timeout"
          class="full-input"
          value={cfg.timeoutSecs}
          min="30"
          max="3600"
          onchange={(e) => cfg.onSavePolicy({ deepScan: cfg.deepScan, videoOnly: cfg.videoOnly, timeoutSecs: Number((e.currentTarget as HTMLInputElement).value) || 300 })}
        />
      </div>
    </div>
  {/if}
{/if}
