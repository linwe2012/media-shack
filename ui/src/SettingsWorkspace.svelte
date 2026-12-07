<script lang="ts">
  import { onMount } from 'svelte';
  import { settingsView } from './settings-view.svelte';

  const swatches = ['#3B82F6', '#8B5CF6', '#EC4899', '#14B8A6'];
  let updateMenuOpen = $state(false);
  let update = $derived(settingsView.updateCheck);
  let progress = $derived(settingsView.updateProgress);
  let percent = $derived(progress?.percent == null ? null : Math.max(0, Math.min(100, progress.percent)));
  let canDownload = $derived(Boolean(update?.update_available && update.asset_url && update.asset_name));
  let hasExtraUpdateActions = $derived(Boolean((canDownload && !settingsView.updateDownloading) || settingsView.updateDownloadedPath));
  let currentVersion = $derived(update?.current_version ?? '0.3.25');

  function emit(name: string, detail?: Record<string, unknown>): void {
    window.dispatchEvent(new CustomEvent(name, { detail }));
  }

  function closeUpdateMenu(): void { updateMenuOpen = false; }

  onMount(() => {
    document.addEventListener('click', closeUpdateMenu);
    return () => document.removeEventListener('click', closeUpdateMenu);
  });

  function formatBytes(bytes: number | null | undefined): string {
    if (bytes == null) return '—';
    if (bytes === 0) return '0 B';
    const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB'];
    let amount = bytes;
    let unit = 0;
    while (amount >= 1024 && unit < units.length - 1) { amount /= 1024; unit += 1; }
    return `${amount.toFixed(unit === 0 ? 0 : amount >= 100 ? 1 : 2)} ${units[unit]}`;
  }

  const accentOptions = [
    { key: 'neutral', label: 'Neutral', color: '#71717A' },
    { key: 'amber', label: 'Amber', color: '#F59E0B' },
    { key: 'sage', label: 'Sage', color: '#5FA78E' },
  ] as const;
</script>

{#if settingsView.isDevBuild}
  <div class="card-panel settings-card settings-sandbox-card" class:sandbox-on={settingsView.devSandboxEnabled} class:sandbox-off={!settingsView.devSandboxEnabled}>
    <label class="settings-toggle-row" for="st-dev-sandbox-mode" style="cursor:pointer;">
      <div class="settings-toggle-copy">
        <div class="inline-row" style="gap:6px;">
          <span class="settings-card-title">Sandbox Mode</span>
          <span class="badge" class:badge-active={settingsView.devSandboxEnabled} class:badge-warn={!settingsView.devSandboxEnabled}>Dev Only</span>
        </div>
        <div class="muted settings-card-sub">When enabled, blocks external local file &amp; folder access in this dev build (isolated dev DB). Turn off to load real local media into the dev DB.</div>
      </div>
      <input
        id="st-dev-sandbox-mode"
        type="checkbox"
        class="switch-chk"
        checked={settingsView.devSandboxEnabled}
        onchange={(event) => emit('ms-settings-dev-sandbox', { enabled: event.currentTarget.checked })}
      />
    </label>
  </div>
{/if}

<div class="card-panel settings-card">
  <div class="settings-card-intro">
    <h2 class="settings-card-title">Appearance &amp; Theme</h2>
    <div class="muted settings-card-sub">Choose light, dark, or high contrast mode, accent palette, and window transparency.</div>
  </div>
  <div class="settings-appearance-row">
    <div class="field-block settings-field">
      <span class="field-label">Theme Mode</span>
      <div class="mode-switcher settings-seg" role="group" aria-label="Theme Mode">
        <button type="button" class="tab-mode-btn" class:active={settingsView.theme === 'auto'} aria-pressed={settingsView.theme === 'auto'} onclick={() => emit('ms-settings-theme', { theme: 'auto' })}>
          <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="9"/><path d="M12 3v18"/><path d="M12 3a9 9 0 0 0 0 18Z" fill="currentColor" stroke="none" opacity="0.28"/></svg>
          <span>Auto</span>
        </button>
        <button type="button" class="tab-mode-btn" class:active={settingsView.theme === 'dark'} aria-pressed={settingsView.theme === 'dark'} onclick={() => emit('ms-settings-theme', { theme: 'dark' })}>
          <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9Z"/></svg>
          <span>Dark</span>
        </button>
        <button type="button" class="tab-mode-btn" class:active={settingsView.theme === 'light'} aria-pressed={settingsView.theme === 'light'} onclick={() => emit('ms-settings-theme', { theme: 'light' })}>
          <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M6.34 17.66l-1.41 1.41M19.07 4.93l-1.41 1.41"/></svg>
          <span>Light</span>
        </button>
        <button type="button" class="tab-mode-btn" class:active={settingsView.theme === 'high-contrast'} aria-pressed={settingsView.theme === 'high-contrast'} onclick={() => emit('ms-settings-theme', { theme: 'high-contrast' })}>
          <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="9"/><path d="M12 3v18"/><path d="M12 3a9 9 0 0 1 0 18Z" fill="currentColor"/></svg>
          <span>High Contrast</span>
        </button>
      </div>
    </div>
    <div class="field-block settings-field">
      <span class="field-label">Accent Color</span>
      <div class="inline-row" style="gap:8px;flex-wrap:wrap;align-items:center;">
        <div class="mode-switcher settings-seg" role="group" aria-label="Accent Palette">
          {#each accentOptions as option (option.key)}
            <button type="button" class="tab-mode-btn" class:active={settingsView.accent === option.key} aria-pressed={settingsView.accent === option.key} onclick={() => emit('ms-settings-accent', { accent: option.key })}>
              <span class="accent-dot" data-accent-pick={option.key}></span><span>{option.label}</span>
            </button>
          {/each}
        </div>
        <div class="mode-switcher settings-seg" role="group" aria-label="Custom Accent Swatches">
          {#each swatches as hex (hex)}
            <button type="button" class="settings-swatch-btn" class:active={settingsView.accent === 'custom' && settingsView.customHex === hex} aria-label={`Use ${hex} accent`} title={`Use ${hex}`} onclick={() => emit('ms-settings-accent', { accent: 'custom', hex })}>
              <span class="settings-swatch-fill" style={`background:${hex};`}></span>
            </button>
          {/each}
          <label class="settings-color-picker-pill" class:active={settingsView.accent === 'custom'} title="Pick any custom accent color">
            <input type="color" value={settingsView.customHex} aria-label="Custom accent color" oninput={(event) => emit('ms-settings-accent', { accent: 'custom', hex: event.currentTarget.value })} />
            <span class="mono">{settingsView.accent === 'custom' ? settingsView.customHex : accentOptions.find((option) => option.key === settingsView.accent)?.color ?? settingsView.customHex}</span>
          </label>
        </div>
      </div>
    </div>
  </div>

  {#if settingsView.supportsBlur || settingsView.supportsLiquidGlass || settingsView.supportsMica}
    <div class="settings-backdrop-section">
      <div class="settings-appearance-row" style="margin-top:0;">
        <div class="field-block settings-field">
          <span class="field-label">Window Material ({settingsView.windowMaterialPlatform === 'windows' ? 'Windows' : 'macOS'})</span>
          <div class="mode-switcher settings-seg" role="group" aria-label="Window Material">
            <button
              type="button"
              class="tab-mode-btn"
              class:active={settingsView.windowMaterial === 'opaque'}
              aria-pressed={settingsView.windowMaterial === 'opaque'}
              onclick={() => emit('ms-settings-window-material', { mode: 'opaque' })}
            >Opaque</button>
            {#if settingsView.windowMaterialPlatform === 'windows'}
              <button
                type="button"
                class="tab-mode-btn"
                class:active={settingsView.windowMaterial === 'blur'}
                aria-pressed={settingsView.windowMaterial === 'blur'}
                onclick={() => emit('ms-settings-window-material', { mode: 'blur' })}
                title="Windows translucent Acrylic frosted glass backdrop (falls back to Blur on older builds)"
              >Acrylic</button>
              {#if settingsView.supportsMica}
                <button
                  type="button"
                  class="tab-mode-btn"
                  class:active={settingsView.windowMaterial === 'mica'}
                  aria-pressed={settingsView.windowMaterial === 'mica'}
                  onclick={() => emit('ms-settings-window-material', { mode: 'mica' })}
                  title="Windows 11 Mica wallpaper-tinted translucent material"
                >Mica</button>
              {/if}
            {:else}
              <button
                type="button"
                class="tab-mode-btn"
                class:active={settingsView.windowMaterial === 'blur'}
                aria-pressed={settingsView.windowMaterial === 'blur'}
                onclick={() => emit('ms-settings-window-material', { mode: 'blur' })}
                title="Classic macOS NSVisualEffectView frosted blur"
              >Classic Blur</button>
              {#if settingsView.supportsLiquidGlass}
                <button
                  type="button"
                  class="tab-mode-btn"
                  class:active={settingsView.windowMaterial === 'liquid_glass'}
                  aria-pressed={settingsView.windowMaterial === 'liquid_glass'}
                  onclick={() => emit('ms-settings-window-material', { mode: 'liquid_glass' })}
                  title="macOS 26+ NSGlassEffectView Liquid Glass"
                >Liquid Glass</button>
              {/if}
            {/if}
          </div>
        </div>

        {#if settingsView.windowMaterial === 'liquid_glass'}
          <div class="field-block settings-field">
            <span class="field-label">Glass Style</span>
            <div class="mode-switcher settings-seg" role="group" aria-label="Liquid Glass Style">
              <button
                type="button"
                class="tab-mode-btn"
                class:active={settingsView.windowGlassStyle === 'regular'}
                aria-pressed={settingsView.windowGlassStyle === 'regular'}
                onclick={() => emit('ms-settings-glass-style', { style: 'regular' })}
              >Regular</button>
              <button
                type="button"
                class="tab-mode-btn"
                class:active={settingsView.windowGlassStyle === 'clear'}
                aria-pressed={settingsView.windowGlassStyle === 'clear'}
                onclick={() => emit('ms-settings-glass-style', { style: 'clear' })}
              >Clear</button>
            </div>
          </div>
        {/if}
      </div>

      {#if settingsView.windowMaterial !== 'opaque'}
        <div class="settings-sliders-grid">
          <label class="field-block settings-slider-field">
            <div class="setup-row-between">
              <span class="field-label">Title Bar Transparency</span>
              <span class="mono muted" style="font-size:11px;">{settingsView.titlebarTransparency}%</span>
            </div>
            <input
              type="range"
              min="0"
              max="100"
              step="1"
              class="crf-range-full"
              style={`--range-pct:${settingsView.titlebarTransparency}%`}
              value={settingsView.titlebarTransparency}
              aria-label="Title bar transparency percentage"
              oninput={(event) => emit('ms-settings-transparency', { titlebarTransparency: Number(event.currentTarget.value) })}
            />
          </label>
          <label class="field-block settings-slider-field">
            <div class="setup-row-between">
              <span class="field-label">Background Transparency</span>
              <span class="mono muted" style="font-size:11px;">{settingsView.bgTransparency}%</span>
            </div>
            <input
              type="range"
              min="0"
              max="100"
              step="1"
              class="crf-range-full"
              style={`--range-pct:${settingsView.bgTransparency}%`}
              value={settingsView.bgTransparency}
              aria-label="Background transparency percentage"
              oninput={(event) => emit('ms-settings-transparency', { bgTransparency: Number(event.currentTarget.value) })}
            />
          </label>
          {#if settingsView.titlebarTransparency !== 65 || settingsView.bgTransparency !== 25}
            <button
              type="button"
              class="btn btn-ghost btn-sm"
              style="align-self:flex-end;"
              onclick={() => emit('ms-settings-transparency', { titlebarTransparency: 65, bgTransparency: 25 })}
            >Reset</button>
          {/if}
        </div>
      {/if}
    </div>
  {/if}

  <div class="hairline-h settings-divider"></div>
  <div class="settings-toggles-grid">
    <label class="check-row-card settings-toggle-tile">
      <div class="min-w-0">
        <div class="check-title">Show bottom status bar</div>
        <div class="check-sub">Power, background progress, scheduler, and FFmpeg status</div>
      </div>
      <input type="checkbox" class="switch-chk" checked={settingsView.showStatusBar} onchange={(event) => emit('ms-settings-show-status-bar', { enabled: event.currentTarget.checked })} />
    </label>
    <label class="check-row-card settings-toggle-tile">
      <div class="min-w-0">
        <div class="check-title">Show inline preview</div>
        <div class="check-sub">Embedded side-panel preview and background thumbnail warming</div>
      </div>
      <input type="checkbox" class="switch-chk" checked={settingsView.showInlinePreview} onchange={(event) => emit('ms-settings-show-inline-preview', { enabled: event.currentTarget.checked })} />
    </label>
    <label class="check-row-card settings-toggle-tile">
      <div class="min-w-0">
        <div class="check-title">Auto-retry interrupted queue items</div>
        <div class="check-sub">Move interrupted tasks back to Ready after app restart</div>
      </div>
      <input id="st-auto-retry-interrupted" type="checkbox" class="switch-chk" checked={settingsView.autoRetryInterrupted} onchange={(event) => emit('ms-settings-queue-recovery', { autoRetryInterrupted: event.currentTarget.checked, autoResumeQueue: settingsView.autoResumeQueue })} />
    </label>
    <label class="check-row-card settings-toggle-tile">
      <div class="min-w-0">
        <div class="check-title">Auto-resume queue on launch</div>
        <div class="check-sub">Automatically continue running/waiting queues on startup</div>
      </div>
      <input id="st-auto-resume-queue" type="checkbox" class="switch-chk" checked={settingsView.autoResumeQueue} onchange={(event) => emit('ms-settings-queue-recovery', { autoRetryInterrupted: settingsView.autoRetryInterrupted, autoResumeQueue: event.currentTarget.checked })} />
    </label>
    <label class="check-row-card settings-toggle-tile">
      <div class="min-w-0">
        <div class="check-title">Confirm replace when output is larger</div>
        <div class="check-sub">
          {#if settingsView.confirmReplaceLarger && settingsView.confirmReplaceLargerSessionMuted}
            Muted for this session — toggle on to re-enable immediately
          {:else}
            Ask before replacing an original video with a larger encoded output
          {/if}
        </div>
      </div>
      <input
        id="st-confirm-replace-larger"
        type="checkbox"
        class="switch-chk"
        checked={settingsView.confirmReplaceLarger && !settingsView.confirmReplaceLargerSessionMuted}
        onchange={(event) => emit('ms-settings-confirm-replace-larger', { enabled: event.currentTarget.checked, sessionMuted: false })}
      />
    </label>
  </div>
  <div class="hairline-h settings-divider"></div>
  <div class="inline-row" style="justify-content:space-between;gap:12px;flex-wrap:wrap;align-items:center;">
    <div class="min-w-0">
      <div class="check-title">Table Font Size</div>
      <div class="check-sub">Adjust text size for queue, explore, and library tables (default 11px)</div>
    </div>
    <div class="seg-group" role="group" aria-label="Table Font Size">
      {#each [10, 11, 12, 13, 14] as sz (sz)}
        <button
          type="button"
          class="seg-btn"
          class:active={settingsView.tableFontSize === sz}
          aria-pressed={settingsView.tableFontSize === sz}
          onclick={() => emit('ms-settings-table-font-size', { size: sz })}
        >{sz}px</button>
      {/each}
    </div>
  </div>
</div>

<div class="card-panel settings-card">
  <div class="inline-row" style="justify-content:space-between;gap:12px;flex-wrap:wrap;align-items:flex-start;">
    <div style="min-width:0;">
      <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
        <h2 class="settings-card-title">Software Updates</h2>
        {#if settingsView.updateChecking}
          <span class="badge">Checking…</span>
        {:else if settingsView.updateError}
          <span class="badge badge-err">Check failed</span>
        {:else if settingsView.updateStatusMessage}
          <span class="badge badge-ok">{settingsView.updateStatusMessage}</span>
        {:else if update?.update_available}
          <span class="badge badge-ok">{update.tag_name} available</span>
        {:else if update}
          <span class="badge badge-ok">Up to date</span>
        {/if}
      </div>
      <div class="muted" style="font-size:12px;margin-top:3px;">
        Installed <span class="mono">v{currentVersion}</span> · {update?.platform_label ?? 'Desktop Release'}
        {#if update?.update_available && update.asset_size}
          · <span class="mono">{formatBytes(update.asset_size)}</span>
        {/if}
      </div>
    </div>

    <div class="inline-row" style="gap:6px;flex-wrap:wrap;">
      {#if canDownload}
        <button class="btn btn-primary btn-sm" type="button" disabled={settingsView.updateDownloading} onclick={() => emit('ms-settings-download-update', { autoInstall: true })}>
          {#if settingsView.updateDownloading}
            {progress?.status === 'installing' ? 'Restarting…' : progress?.status === 'preparing' ? 'Preparing…' : percent != null ? `Updating ${Math.round(percent)}%` : 'Updating…'}
          {:else}Update &amp; Restart{/if}
        </button>
      {/if}
      <button
        class="btn btn-secondary btn-sm"
        type="button"
        disabled={settingsView.updateChecking}
        onclick={() => emit('ms-settings-check-updates')}
      >
        <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M21 12a9 9 0 1 1-2.64-6.36" />
          <polyline points="21 3 21 9 15 9" />
        </svg>
        <span>{settingsView.updateChecking ? 'Checking…' : 'Check Now'}</span>
      </button>
      <button
        class="btn btn-secondary btn-sm icon-only-btn"
        type="button"
        title="View releases on GitHub"
        aria-label="View releases on GitHub"
        onclick={() => emit('ms-settings-open-releases')}
      >
        <svg width="14" height="14" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
          <path d="M12 .5C5.65.5.5 5.65.5 12c0 5.08 3.29 9.39 7.86 10.91.57.1.78-.25.78-.55 0-.27-.01-1.17-.02-2.12-3.2.7-3.88-1.36-3.88-1.36-.52-1.33-1.28-1.68-1.28-1.68-1.05-.72.08-.7.08-.7 1.16.08 1.77 1.19 1.77 1.19 1.03 1.77 2.71 1.26 3.37.96.1-.75.4-1.26.73-1.55-2.55-.29-5.24-1.28-5.24-5.69 0-1.26.45-2.29 1.19-3.09-.12-.29-.52-1.47.11-3.06 0 0 .97-.31 3.18 1.18a11.1 11.1 0 0 1 5.79 0c2.21-1.49 3.18-1.18 3.18-1.18.63 1.59.23 2.77.11 3.06.74.8 1.19 1.83 1.19 3.09 0 4.42-2.7 5.4-5.26 5.68.41.36.78 1.06.78 2.14 0 1.55-.01 2.8-.01 3.18 0 .31.21.66.79.55A11.51 11.51 0 0 0 23.5 12C23.5 5.65 18.35.5 12 .5Z" />
        </svg>
      </button>
      {#if hasExtraUpdateActions}
        <div class="update-more-wrap">
          <button class="btn btn-secondary btn-sm icon-only-btn" type="button" title="More update options" aria-label="More update options" aria-expanded={updateMenuOpen} onclick={(event) => { event.stopPropagation(); updateMenuOpen = !updateMenuOpen; }}>⋯</button>
          {#if updateMenuOpen}
            <div class="update-more-menu" role="menu" tabindex="-1">
              {#if canDownload && !settingsView.updateDownloading}<button class="update-more-item" type="button" role="menuitem" onclick={() => { updateMenuOpen = false; emit('ms-settings-download-update', { autoInstall: false }); }}>Open Installer</button>{/if}
              {#if settingsView.updateDownloadedPath}<button class="update-more-item" type="button" role="menuitem" onclick={() => { updateMenuOpen = false; emit('ms-settings-reveal-update'); }}>Reveal Installer</button>{/if}
            </div>
          {/if}
        </div>
      {/if}
    </div>
  </div>

  {#if settingsView.updateError}
    <div style="color:var(--err);font-size:12px;margin-top:8px;">{settingsView.updateError}</div>
  {/if}
  {#if settingsView.updateDownloading && progress}
    <div style="margin-top:10px;">
      <div class="muted" style="font-size:12px;">
        {#if progress.status === 'preparing'}Preparing update package for {update?.asset_name ?? ''}…
        {:else if progress.status === 'installing'}Applying update and restarting Media Shack…
        {:else}Downloading {update?.asset_name ?? ''}: {formatBytes(progress.downloaded_bytes)}{#if progress.total_bytes} / {formatBytes(progress.total_bytes)}{/if}{#if percent != null} ({percent.toFixed(0)}%){/if}{/if}
      </div>
      <div class="update-progress-track"><div class="update-progress-fill" style={`width:${percent?.toFixed(1) ?? 35}%;`}></div></div>
    </div>
  {/if}
  {#if settingsView.updateDownloadedPath && !settingsView.updateDownloading}
    <div class="muted" style="font-size:12px;margin-top:8px;">Saved to <span class="mono">{settingsView.updateDownloadedPath}</span></div>
  {/if}
  {#if update?.update_available && update.release_notes}
    <div class="update-release-notes">{update.release_notes}</div>
  {/if}

  <div class="hairline-h settings-divider"></div>
  <label class="check-row-card settings-toggle-row">
    <div class="min-w-0">
      <div class="check-title">Check for updates on launch</div>
      <div class="check-sub">Automatically check for new releases when Media Shack starts</div>
    </div>
    <input type="checkbox" class="switch-chk" checked={settingsView.autoUpdateCheck} onchange={(event) => emit('ms-settings-auto-update', { enabled: event.currentTarget.checked })} />
  </label>
</div>

<div class="card-panel settings-card">
  <div class="settings-card-head">
    <div class="min-w-0">
      <h2 class="settings-card-title">Resource Downloader &amp; Local Intelligence</h2>
      <div class="muted settings-card-sub">Download required FFmpeg/ffprobe binaries, optional CLI helpers (ExifTool, PAR2), and local AI ONNX models.</div>
    </div>
    <div class="inline-row" style="gap:6px;flex-wrap:wrap;">
      {#if settingsView.resourceCatalog}
        {@const missingTotal = settingsView.resourceCatalog.missing_required_count + settingsView.resourceCatalog.missing_optional_count}
        {#if missingTotal > 0}
          {#if settingsView.resourceDownloadingId === 'all_missing'}
            {@const dl = settingsView.resourceDownloadProgress}
            <button class="btn btn-sm btn-dl-progress" type="button" disabled>
              <span class="btn-dl-progress-fill" style={`width:${Math.max(3, Math.min(100, dl?.percent ?? 12)).toFixed(1)}%;`}></span>
              <span class="btn-dl-progress-label">Downloading Missing…</span>
              <span class="btn-dl-progress-pct mono">{dl?.percent != null ? `${dl.percent.toFixed(0)}%` : '…'}</span>
            </button>
          {:else}
            <button
              class="btn btn-primary btn-sm"
              type="button"
              disabled={settingsView.resourceDownloadingId !== null}
              title={settingsView.resourceDownloadingId !== null ? 'Wait for the current download to finish' : 'Download all missing required and optional resources'}
              onclick={() => emit('ms-settings-resource-download', { id: 'all_missing' })}
            >Download Missing ({missingTotal})</button>
          {/if}
        {/if}
      {/if}
      <button class="btn btn-secondary btn-sm" type="button" onclick={() => emit('ms-settings-open-tools')}>
        <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.77-3.77a6 6 0 0 1-7.94 7.94l-6.91 6.91a2.12 2.12 0 0 1-3-3l6.91-6.91a6 6 0 0 1 7.94-7.94l-3.76 3.76z" />
        </svg>
        <span>Configure FFmpeg…</span>
      </button>
      <button class="btn btn-secondary btn-sm" type="button" onclick={() => emit('ms-settings-backup-catalog')}>
        <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <ellipse cx="12" cy="5" rx="9" ry="3" />
          <path d="M3 5v14a9 3 0 0 0 18 0V5" />
          <path d="M3 12a9 3 0 0 0 18 0" />
        </svg>
        <span>Backup Catalog…</span>
      </button>
    </div>
  </div>

  <div class="hairline-h settings-divider"></div>

  {#if settingsView.resourceDownloadProgress && (settingsView.resourceDownloadingId === 'all_missing' || settingsView.resourceDownloadingId === 'required')}
    {@const dl = settingsView.resourceDownloadProgress}
    <div class="btn-dl-progress-meta" style="margin-bottom:8px;">
      {dl.file_label}{#if dl.file_count > 1} ({dl.file_index}/{dl.file_count}){/if} · {formatBytes(dl.downloaded_bytes)}{#if dl.total_bytes} / {formatBytes(dl.total_bytes)}{/if}
    </div>
  {/if}
  {#if settingsView.resourceDownloadMessage}
    <div class="muted" style="font-size:12px;margin-bottom:8px;color:var(--ok);">{settingsView.resourceDownloadMessage}</div>
  {/if}
  {#if settingsView.resourceDownloadError}
    <div style="color:var(--err);font-size:12px;margin-bottom:8px;">{settingsView.resourceDownloadError}</div>
  {/if}

  {#if settingsView.resourceCatalog}
    <div class="settings-section-kicker" style="margin-top:0;">
      Managed Resources
      <span class="muted mono" style="font-weight:400;margin-left:6px;">{settingsView.resourceCatalog.platform_label} → {settingsView.resourceCatalog.tools_bin_dir}</span>
    </div>
    <div class="settings-status-list" style="margin-bottom:14px;">
      {#each settingsView.resourceCatalog.items as item (item.id)}
        {@const itemBusy = settingsView.resourceDownloadingId === item.id || (settingsView.resourceDownloadingId === 'all_missing' && !item.installed)}
        {@const itemProg = itemBusy && settingsView.resourceDownloadProgress?.kind === item.id ? settingsView.resourceDownloadProgress : (itemBusy && settingsView.resourceDownloadingId === 'all_missing' && settingsView.resourceDownloadProgress?.active ? settingsView.resourceDownloadProgress : null)}
        <div class="settings-status-row" style="align-items:flex-start;">
          <div class="min-w-0">
            <div class="inline-row" style="gap:6px;flex-wrap:wrap;align-items:center;">
              <span class="check-title">{item.name}</span>
              {#if item.required}
                <span class="badge" class:badge-ok={item.installed} style={!item.installed ? 'color:var(--err);border-color:var(--err);' : ''}>
                  {item.installed ? 'Required · Ready' : 'Required · Missing'}
                </span>
              {:else}
                <span class="badge" class:badge-ok={item.installed}>
                  {item.installed ? 'Available' : 'Optional'}
                </span>
              {/if}
              <span class="muted mono" style="font-size:11px;">{item.size_hint} · {item.source_label}</span>
            </div>
            <div class="check-sub">{item.description}</div>
            {#if item.version_or_detail || item.install_path}
              <div class="muted mono" style="font-size:11px;margin-top:3px;word-break:break-all;">
                {#if item.version_or_detail}{item.version_or_detail}{/if}
                {#if item.version_or_detail && item.install_path} · {/if}
                {#if item.install_path}{item.install_path}{/if}
              </div>
            {/if}
            {#if itemProg}
              <div class="btn-dl-progress-meta" style="margin-top:4px;">
                {itemProg.file_label}{#if itemProg.file_count > 1} ({itemProg.file_index}/{itemProg.file_count}){/if} · {formatBytes(itemProg.downloaded_bytes)}{#if itemProg.total_bytes} / {formatBytes(itemProg.total_bytes)}{/if}
              </div>
            {/if}
          </div>
          <div class="settings-status-right">
            {#if !item.supported_on_platform}
              <span class="badge">Manual</span>
            {:else if itemBusy}
              <button class="btn btn-sm btn-dl-progress" type="button" disabled>
                <span class="btn-dl-progress-fill" style={`width:${Math.max(3, Math.min(100, itemProg?.percent ?? 12)).toFixed(1)}%;`}></span>
                <span class="btn-dl-progress-label">Downloading…</span>
                <span class="btn-dl-progress-pct mono">{itemProg?.percent != null ? `${itemProg.percent.toFixed(0)}%` : '…'}</span>
              </button>
            {:else if !item.installed}
              <button
                class="btn btn-sm"
                class:btn-primary={item.required}
                class:btn-secondary={!item.required}
                type="button"
                disabled={settingsView.resourceDownloadingId !== null}
                title={settingsView.resourceDownloadingId !== null ? 'Wait for the current download to finish' : `Download ${item.name}`}
                onclick={() => emit('ms-settings-resource-download', { id: item.id, force: false })}
              >Download</button>
            {:else}
              <button
                class="btn btn-secondary btn-sm"
                type="button"
                disabled={settingsView.resourceDownloadingId !== null}
                title={settingsView.resourceDownloadingId !== null ? 'Wait for the current download to finish' : 'Re-download and verify latest version'}
                onclick={() => emit('ms-settings-resource-download', { id: item.id, force: true })}
              >Reinstall</button>
            {/if}
          </div>
        </div>
      {/each}
    </div>
  {:else}
    <div class="settings-tools-grid">
      <div class="settings-tool-tile">
        <div class="min-w-0">
          <div class="check-title">ExifTool</div>
          <div class="check-sub">Extended EXIF &amp; container metadata</div>
        </div>
        <div class="settings-status-right">
          {#if settingsView.tools.exiftool_path}
            <span class="badge badge-ok" title={settingsView.tools.exiftool_path}>Available</span>
          {:else}
            <span class="badge">Optional</span>
          {/if}
        </div>
      </div>

      <div class="settings-tool-tile">
        <div class="min-w-0">
          <div class="check-title">PAR2</div>
          <div class="check-sub">Archival parity recovery volumes</div>
        </div>
        <div class="settings-status-right">
          {#if settingsView.tools.par2_path}
            <span class="badge badge-ok" title={settingsView.tools.par2_path}>Available</span>
          {:else}
            <span class="badge">Optional</span>
          {/if}
        </div>
      </div>
    </div>
  {/if}

  <div class="settings-section-kicker">Local Intelligence Engines</div>

  <div class="settings-status-list">

    <div class="settings-status-row" style="align-items:flex-start;">
      <div class="min-w-0">
        <div class="check-title">OCR &amp; Watermark Engine</div>
        <div class="check-sub">Choose native Rust AI OCR (PP-OCRv6, 50+ languages) or fast classical corner-overlay heuristics</div>
        {#if settingsView.ocrEngine}
          {@const ocrIsAi = settingsView.ocrEngine.mode !== 'heuristic_only'}
          <div class="inline-row" style="gap:8px;margin-top:6px;flex-wrap:wrap;align-items:center;">
            <div class="mode-switcher settings-seg" role="group" aria-label="OCR Engine Method">
              <button
                type="button"
                class="tab-mode-btn"
                class:active={ocrIsAi}
                aria-pressed={ocrIsAi}
                onclick={() => emit('ms-settings-ocr-mode', { mode: 'rust_ai' })}
              >AI (PP-OCRv6)</button>
              <button
                type="button"
                class="tab-mode-btn"
                class:active={!ocrIsAi}
                aria-pressed={!ocrIsAi}
                onclick={() => emit('ms-settings-ocr-mode', { mode: 'heuristic_only' })}
              >Classical</button>
            </div>
            {#if ocrIsAi}
              {#if !settingsView.ocrEngine.rust_models_ready}
                {#if settingsView.ocrDownloading}
                  {@const dl = settingsView.ocrDownloadProgress}
                  <button class="btn btn-sm btn-dl-progress" type="button" disabled>
                    <span class="btn-dl-progress-fill" style={`width:${Math.max(3, Math.min(100, dl?.percent ?? 12)).toFixed(1)}%;`}></span>
                    <span class="btn-dl-progress-label">Downloading PP-OCRv6…</span>
                    <span class="btn-dl-progress-pct mono">{dl?.percent != null ? `${dl.percent.toFixed(0)}%` : '…'}</span>
                  </button>
                {:else}
                  <button
                    class="btn btn-primary btn-sm"
                    type="button"
                    onclick={() => emit('ms-settings-ocr-download')}
                  >Download AI OCR Models</button>
                {/if}
              {:else}
                <span class="muted mono" style="font-size:11px;">PP-OCRv6 ready ({formatBytes(settingsView.ocrEngine.rust_models_bytes)})</span>
              {/if}
            {/if}
          </div>
          {#if settingsView.ocrDownloading && settingsView.ocrDownloadProgress}
            {@const dl = settingsView.ocrDownloadProgress}
            <div class="btn-dl-progress-meta">{dl.file_label}{#if dl.file_count > 1} ({dl.file_index}/{dl.file_count}){/if} · {formatBytes(dl.downloaded_bytes)}{#if dl.total_bytes} / {formatBytes(dl.total_bytes)}{/if}</div>
          {/if}
          {#if settingsView.ocrDownloadError}
            <div style="color:var(--err);font-size:11.5px;margin-top:4px;">{settingsView.ocrDownloadError}</div>
          {/if}
        {/if}
      </div>
      <div class="settings-status-right">
        {#if settingsView.ocrEngine}
          <span
            class="badge"
            class:badge-ok={settingsView.ocrEngine.active_engine === 'rust_ai' || settingsView.ocrEngine.active_engine === 'python_rapidocr'}
          >{settingsView.ocrEngine.active_engine_label}</span>
        {:else}
          <span class="badge">Checking…</span>
        {/if}
      </div>
    </div>

    <div class="settings-status-row" style="align-items:flex-start;">
      <div class="min-w-0">
        <div class="check-title">Visual Tagging &amp; Similarity Engine</div>
        <div class="check-sub">Choose native Rust neural embeddings (SigLIP 2 ONNX) or fast zero-download classical color/edge vectors</div>
        {#if settingsView.visionEngine}
          {@const visionIsAi = settingsView.visionEngine.mode !== 'fast_rust'}
          <div class="inline-row" style="gap:8px;margin-top:6px;flex-wrap:wrap;align-items:center;">
            <div class="mode-switcher settings-seg" role="group" aria-label="Visual Tagging Method">
              <button
                type="button"
                class="tab-mode-btn"
                class:active={visionIsAi}
                aria-pressed={visionIsAi}
                onclick={() => emit('ms-settings-vision-mode', { mode: 'rust_ai' })}
              >AI (SigLIP 2)</button>
              <button
                type="button"
                class="tab-mode-btn"
                class:active={!visionIsAi}
                aria-pressed={!visionIsAi}
                onclick={() => emit('ms-settings-vision-mode', { mode: 'fast_rust' })}
              >Classical</button>
            </div>
            {#if visionIsAi}
              {#if !settingsView.visionEngine.rust_model_ready}
                {#if settingsView.visionDownloading}
                  {@const dl = settingsView.visionDownloadProgress}
                  <button class="btn btn-sm btn-dl-progress" type="button" disabled>
                    <span class="btn-dl-progress-fill" style={`width:${Math.max(3, Math.min(100, dl?.percent ?? 12)).toFixed(1)}%;`}></span>
                    <span class="btn-dl-progress-label">Downloading SigLIP 2…</span>
                    <span class="btn-dl-progress-pct mono">{dl?.percent != null ? `${dl.percent.toFixed(0)}%` : '…'}</span>
                  </button>
                {:else}
                  <button
                    class="btn btn-primary btn-sm"
                    type="button"
                    onclick={() => emit('ms-settings-vision-download')}
                  >Download Vision Model</button>
                {/if}
              {:else}
                <span class="muted mono" style="font-size:11px;">SigLIP 2 ready ({formatBytes(settingsView.visionEngine.rust_model_bytes)})</span>
              {/if}
            {/if}
          </div>
          {#if settingsView.visionDownloading && settingsView.visionDownloadProgress}
            {@const dl = settingsView.visionDownloadProgress}
            <div class="btn-dl-progress-meta">{dl.file_label}{#if dl.file_count > 1} ({dl.file_index}/{dl.file_count}){/if} · {formatBytes(dl.downloaded_bytes)}{#if dl.total_bytes} / {formatBytes(dl.total_bytes)}{/if}</div>
          {/if}
          {#if settingsView.visionDownloadError}
            <div style="color:var(--err);font-size:11.5px;margin-top:4px;">{settingsView.visionDownloadError}</div>
          {/if}
        {/if}
      </div>
      <div class="settings-status-right">
        {#if settingsView.visionEngine}
          <span
            class="badge"
            class:badge-ok={settingsView.visionEngine.active_engine === 'rust_ai'}
          >{settingsView.visionEngine.active_engine_label}</span>
        {:else}
          <span class="badge">Checking…</span>
        {/if}
      </div>
    </div>

    <div class="settings-status-row" style="align-items:flex-start;">
      <div class="min-w-0">
        <div class="check-title">Face Grouping Engine</div>
        <div class="check-sub">Choose native Rust neural face networks (YuNet 5-point alignment + MobileFaceNet or ArcFace) or classical heuristics</div>
        {#if settingsView.faceEngine}
          {@const faceIsAi = settingsView.faceEngine.mode !== 'classical'}
          {@const faceIsQuality = settingsView.faceEngine.mode === 'ai_quality'}
          {@const selectedReady = faceIsQuality ? settingsView.faceEngine.quality_models_ready : settingsView.faceEngine.fast_models_ready}
          {@const selectedBytes = faceIsQuality ? settingsView.faceEngine.quality_models_bytes : settingsView.faceEngine.fast_models_bytes}
          <div class="inline-row" style="gap:8px;margin-top:6px;flex-wrap:wrap;align-items:center;">
            <div class="mode-switcher settings-seg" role="group" aria-label="Face Grouping Method">
              <button
                type="button"
                class="tab-mode-btn"
                class:active={faceIsAi}
                aria-pressed={faceIsAi}
                onclick={() => emit('ms-settings-face-mode', { mode: faceIsQuality ? 'ai_quality' : 'ai_fast' })}
              >AI</button>
              <button
                type="button"
                class="tab-mode-btn"
                class:active={!faceIsAi}
                aria-pressed={!faceIsAi}
                onclick={() => emit('ms-settings-face-mode', { mode: 'classical' })}
              >Classical</button>
            </div>
            {#if faceIsAi}
              <div class="mode-switcher settings-seg" role="group" aria-label="Face AI Model Tier">
                <button
                  type="button"
                  class="tab-mode-btn"
                  class:active={!faceIsQuality}
                  aria-pressed={!faceIsQuality}
                  title="YuNet detector + MobileFaceNet 512-dim recognizer (~14 MB)"
                  onclick={() => emit('ms-settings-face-mode', { mode: 'ai_fast' })}
                >Fast (YuNet + MobileFaceNet)</button>
                <button
                  type="button"
                  class="tab-mode-btn"
                  class:active={faceIsQuality}
                  aria-pressed={faceIsQuality}
                  title="YuNet detector + ArcFace ResNet-50 512-dim recognizer (~175 MB)"
                  onclick={() => emit('ms-settings-face-mode', { mode: 'ai_quality' })}
                >Best Quality (YuNet + ArcFace)</button>
              </div>
              {#if !selectedReady}
                {#if settingsView.faceDownloading}
                  {@const dl = settingsView.faceDownloadProgress}
                  <button class="btn btn-sm btn-dl-progress" type="button" disabled>
                    <span class="btn-dl-progress-fill" style={`width:${Math.max(3, Math.min(100, dl?.percent ?? 12)).toFixed(1)}%;`}></span>
                    <span class="btn-dl-progress-label">{faceIsQuality ? 'Downloading ArcFace…' : 'Downloading MobileFaceNet…'}</span>
                    <span class="btn-dl-progress-pct mono">{dl?.percent != null ? `${dl.percent.toFixed(0)}%` : '…'}</span>
                  </button>
                {:else}
                  <button
                    class="btn btn-primary btn-sm"
                    type="button"
                    onclick={() => emit('ms-settings-face-download', { profile: settingsView.faceEngine?.mode })}
                  >{faceIsQuality ? 'Download ArcFace Models' : 'Download Fast Face Models'}</button>
                {/if}
              {:else}
                <span class="muted mono" style="font-size:11px;">{faceIsQuality ? 'YuNet + ArcFace' : 'YuNet + MobileFaceNet'} ready ({formatBytes(selectedBytes)})</span>
              {/if}
            {/if}
          </div>
          {#if settingsView.faceDownloading && settingsView.faceDownloadProgress}
            {@const dl = settingsView.faceDownloadProgress}
            <div class="btn-dl-progress-meta">{dl.file_label}{#if dl.file_count > 1} ({dl.file_index}/{dl.file_count}){/if} · {formatBytes(dl.downloaded_bytes)}{#if dl.total_bytes} / {formatBytes(dl.total_bytes)}{/if}</div>
          {/if}
          {#if settingsView.faceDownloadError}
            <div style="color:var(--err);font-size:11.5px;margin-top:4px;">{settingsView.faceDownloadError}</div>
          {/if}
        {/if}
      </div>
      <div class="settings-status-right">
        {#if settingsView.faceEngine}
          <span
            class="badge"
            class:badge-ok={settingsView.faceEngine.active_engine === 'ai_fast' || settingsView.faceEngine.active_engine === 'ai_quality'}
          >{settingsView.faceEngine.active_engine_label}</span>
        {:else}
          <span class="badge">Checking…</span>
        {/if}
      </div>
    </div>
  </div>
</div>

<div class="card-panel settings-card">
  <div class="settings-card-head">
    <div class="min-w-0">
      <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
        <h2 class="settings-card-title">Cache Management</h2>
        {#if settingsView.cacheOverview}
          <span class="badge mono">{formatBytes(settingsView.cacheOverview.total_bytes)}</span>
        {:else if settingsView.cacheLoading}
          <span class="badge">Calculating…</span>
        {/if}
      </div>
      <div class="muted settings-card-sub">Choose which media caches Media Shack keeps on disk and delete cached data at any time.</div>
    </div>
    <div class="inline-row" style="gap:6px;flex-wrap:wrap;">
      <button
        class="btn btn-secondary btn-sm"
        type="button"
        disabled={settingsView.cacheLoading || settingsView.cacheBusyId !== null}
        onclick={() => emit('ms-settings-cache-refresh')}
      >
        <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M21 12a9 9 0 1 1-2.64-6.36" />
          <polyline points="21 3 21 9 15 9" />
        </svg>
        <span>{settingsView.cacheLoading ? 'Refreshing…' : 'Refresh'}</span>
      </button>
      <button
        class="btn btn-secondary btn-sm"
        type="button"
        disabled={settingsView.cacheBusyId !== null || !settingsView.cacheOverview || (settingsView.cacheOverview.total_bytes === 0 && settingsView.cacheOverview.total_items === 0)}
        title={settingsView.cacheBusyId !== null ? 'Wait for current cache operation to finish' : (!settingsView.cacheOverview || (settingsView.cacheOverview.total_bytes === 0 && settingsView.cacheOverview.total_items === 0)) ? 'All caches are already empty' : 'Clear all disk and database caches'}
        onclick={() => emit('ms-settings-cache-clear-all')}
      >
        <span>{settingsView.cacheBusyId === 'all' ? 'Clearing…' : 'Clear All Caches'}</span>
      </button>
    </div>
  </div>

  {#if settingsView.cacheMessage}
    <div class="muted" style="font-size:12px;margin-top:8px;">{settingsView.cacheMessage}</div>
  {/if}

  <div class="hairline-h settings-divider"></div>

  {#if settingsView.cacheOverview}
    <div class="settings-status-list">
      {#each settingsView.cacheOverview.categories as cat (cat.id)}
        {@const isEmpty = cat.bytes === 0 && cat.item_count === 0}
        {@const isBusy = settingsView.cacheBusyId === cat.id || settingsView.cacheBusyId === 'all'}
        <div class="settings-status-row settings-cache-row">
          <div class="min-w-0" style="flex:1;">
            <div class="check-title">{cat.label}</div>
            <div class="check-sub">{cat.description}</div>
          </div>
          <div class="settings-cache-stat-col">
            <span class="badge mono settings-cache-pill">
              {#if cat.item_unit === 'entries'}
                <span class="settings-cache-size"></span>
                <span class="settings-cache-sep" aria-hidden="true"></span>
                <span class="settings-cache-count">{cat.item_count} {cat.item_count === 1 ? 'entry' : 'entries'}</span>
              {:else}
                <span class="settings-cache-size">{formatBytes(cat.bytes)}</span>
                <span class="settings-cache-sep" aria-hidden="true">·</span>
                <span class="settings-cache-count">{cat.item_count} {cat.item_count === 1 ? 'file' : 'files'}</span>
              {/if}
            </span>
          </div>
          <div class="settings-status-right settings-cache-actions">
            {#if cat.enabled !== null}
              <label class="inline-row" style="gap:6px;cursor:pointer;" title={`Enable or disable caching for ${cat.label}`}>
                <span class="muted" style="font-size:11px;">{cat.enabled ? 'Cache' : 'Off'}</span>
                <input
                  type="checkbox"
                  class="switch-chk"
                  checked={cat.enabled}
                  disabled={settingsView.cacheBusyId !== null}
                  onchange={(event) => emit('ms-settings-cache-toggle', { id: cat.id, enabled: event.currentTarget.checked })}
                />
              </label>
            {/if}
            <button
              class="btn btn-ghost btn-sm settings-cache-del-btn"
              type="button"
              disabled={isEmpty || isBusy}
              title={isBusy ? 'Clearing cache…' : isEmpty ? `${cat.label} is already empty` : `Clear ${cat.label}`}
              onclick={() => emit('ms-settings-cache-clear', { id: cat.id, label: cat.label })}
            >{isBusy ? 'Clearing…' : isEmpty ? 'Empty' : 'Delete'}</button>
          </div>
        </div>
      {/each}
    </div>
  {:else}
    <div class="settings-empty-inline">Loading cache statistics…</div>
  {/if}
</div>

<div class="card-panel settings-card">
  <div class="settings-card-intro">
    <h2 class="settings-card-title">Privacy &amp; Optional Intelligence</h2>
    <div class="muted settings-card-sub">All processing stays on your device unless you configure a remote API endpoint.</div>
  </div>

  <div class="settings-toggle-stack">
    <div class="settings-toggles-grid">
      <label class="check-row-card settings-toggle-tile">
        <div class="min-w-0">
          <div class="check-title">Anonymous Face Grouping</div>
          <div class="check-sub">Opt-in local face clustering in Organize → People</div>
        </div>
        <input type="checkbox" class="switch-chk" checked={settingsView.facesEnabled} onchange={(event) => emit('ms-settings-faces-enabled', { enabled: event.currentTarget.checked })} />
      </label>

      <label class="check-row-card settings-toggle-tile">
        <div class="min-w-0">
          <div class="check-title">Local LLM Assistant</div>
          <div class="check-sub">Connect Ollama, LM Studio, or OpenAI-compat server</div>
        </div>
        <input type="checkbox" class="switch-chk" checked={settingsView.llm.enabled} onchange={(event) => {
          const enabled = event.currentTarget.checked;
          settingsView.llm.enabled = enabled;
          if (!enabled) emit('ms-settings-save-llm', { config: { ...settingsView.llm, enabled: false } });
        }} />
      </label>
    </div>

    {#if settingsView.llm.enabled}
      <div class="settings-subpanel">
        <div class="settings-llm-grid">
          <label class="field-block">
            <span class="field-label">Provider</span>
            <select class="full-input" bind:value={settingsView.llm.provider} aria-label="LLM provider">
              <option value="ollama">Ollama</option>
              <option value="lm_studio">LM Studio</option>
              <option value="openai_compat">OpenAI-Compat</option>
            </select>
          </label>
          <label class="field-block">
            <span class="field-label">Endpoint URL</span>
            <input class="full-input mono" type="text" bind:value={settingsView.llm.endpoint_url} placeholder="Local server URL" aria-label="LLM endpoint URL" />
          </label>
          <label class="field-block">
            <span class="field-label">Model</span>
            <input class="full-input mono" type="text" bind:value={settingsView.llm.model_name} placeholder="Model name" aria-label="LLM model name" />
          </label>
          <label class="field-block">
            <span class="field-label">API Key (optional)</span>
            <input class="full-input" type="password" bind:value={settingsView.llm.api_key} placeholder="Optional API key" aria-label="LLM API key" />
          </label>
        </div>
        <div class="settings-subpanel-foot">
          <span class="muted" style="font-size:11.5px;">Changes take effect after saving.</span>
          <button class="btn btn-primary btn-sm" type="button" disabled={settingsView.llmSaving} title={settingsView.llmSaving ? 'Saving LLM configuration…' : 'Save Local LLM settings'} onclick={() => emit('ms-settings-save-llm', { config: { ...settingsView.llm } })}>{settingsView.llmSaving ? 'Saving…' : 'Save LLM Config'}</button>
        </div>
      </div>
    {/if}
  </div>
</div>

<div class="card-panel settings-card">
  <div class="settings-card-head">
    <div class="min-w-0">
      <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
        <h2 class="settings-card-title">OCR &amp; Watermark Review Queue</h2>
        <span class="badge" class:badge-active={settingsView.ocr.length > 0}>{settingsView.ocr.length} pending</span>
      </div>
      <div class="muted settings-card-sub">Map watermark aliases to canonical creators and approve detected tags.</div>
    </div>
    <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
      <span class="badge">{settingsView.aliasCount} {settingsView.aliasCount === 1 ? 'alias' : 'aliases'}</span>
      {#if settingsView.ocr.length}
        <button class="btn btn-primary btn-sm" type="button" disabled={settingsView.ocrReviewBusy} title={settingsView.ocrReviewBusy ? 'Processing OCR review…' : 'Approve all pending creator tag suggestions'} onclick={() => emit('ms-settings-ocr-approve-all')}>{settingsView.ocrReviewBusy ? 'Approving…' : 'Approve All Creator Tags'}</button>
      {/if}
    </div>
  </div>

  <div class="settings-alias-bar">
    <input id="settings-alias-from" class="full-input" type="text" placeholder="OCR alias (e.g. @user_old)" />
    <span class="settings-alias-arrow" aria-hidden="true">→</span>
    <input id="settings-alias-to" class="full-input" type="text" placeholder="Canonical creator (e.g. UserName)" />
    <button class="btn btn-secondary btn-sm" type="button" disabled={settingsView.aliasSaving} title={settingsView.aliasSaving ? 'Saving alias…' : 'Save OCR creator alias'} onclick={() => {
      const from = document.getElementById('settings-alias-from');
      const to = document.getElementById('settings-alias-to');
      if (from instanceof HTMLInputElement && to instanceof HTMLInputElement) emit('ms-settings-add-alias', { alias: from.value, canonical: to.value });
    }}>{settingsView.aliasSaving ? 'Saving…' : 'Save Alias'}</button>
  </div>

  {#if settingsView.ocr.length === 0}
    <div class="settings-empty-inline">
      No pending OCR or watermark detections to review.
    </div>
  {:else}
    <div class="settings-table-wrap">
      <table class="table-simple">
        <thead><tr><th>Text (Normalized)</th><th>Class</th><th>Conf / Freq</th><th>Suggested Tag</th><th style="text-align:right;">Review</th></tr></thead>
        <tbody>
          {#each settingsView.ocr as detection (detection.id)}
            <tr>
              <td class="mono">{detection.normalized_text}</td>
              <td><span class="badge">{detection.classification}</span></td>
              <td class="tabular-nums">{(detection.confidence * 100).toFixed(0)}% · {detection.frequency}×</td>
              <td>{detection.suggested_creator_tag ?? '—'}</td>
              <td style="text-align:right;white-space:nowrap;">
                <button class="btn btn-secondary btn-sm" type="button" disabled={settingsView.ocrReviewBusy} onclick={() => emit('ms-settings-ocr-review', { id: detection.id, approve: true })}>Approve</button>
                <button class="btn btn-ghost btn-sm" type="button" disabled={settingsView.ocrReviewBusy} onclick={() => emit('ms-settings-ocr-review', { id: detection.id, approve: false })}>Reject</button>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</div>
