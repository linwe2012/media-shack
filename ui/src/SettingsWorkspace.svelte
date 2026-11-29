<script lang="ts">
  import { onMount } from 'svelte';
  import { settingsView } from './settings-view.svelte';

  const swatches = ['#3B82F6', '#8B5CF6', '#EC4899', '#14B8A6'];
  let updateMenuOpen = $state(false);
  let update = $derived(settingsView.updateCheck);
  let progress = $derived(settingsView.updateProgress);
  let percent = $derived(progress?.percent == null ? null : Math.max(0, Math.min(100, progress.percent)));
  let canDownload = $derived(Boolean(update?.update_available && update.asset_url && update.asset_name));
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

<div class="card-panel">
  <div class="inline-row" style="justify-content:space-between;margin-bottom:8px;">
    <div>
      <h3 style="margin:0;">Appearance &amp; Theme</h3>
      <div class="muted" style="font-size:12px;">Choose light or dark mode and workspace accent palette.</div>
    </div>
    <button class="btn btn-sm btn-secondary" type="button" onclick={() => emit('ms-settings-back')}>Back to Resource Tabs</button>
  </div>
  <div class="settings-appearance-row">
    <div class="field-block settings-field">
      <span class="field-label">Theme Mode</span>
      <div class="mode-switcher settings-seg" role="group" aria-label="Theme Mode">
        <button type="button" class="tab-mode-btn" class:active={settingsView.theme === 'auto'} aria-pressed={settingsView.theme === 'auto'} onclick={() => emit('ms-settings-theme', { theme: 'auto' })}>◐ Auto</button>
        <button type="button" class="tab-mode-btn" class:active={settingsView.theme === 'dark'} aria-pressed={settingsView.theme === 'dark'} onclick={() => emit('ms-settings-theme', { theme: 'dark' })}>☾ Dark</button>
        <button type="button" class="tab-mode-btn" class:active={settingsView.theme === 'light'} aria-pressed={settingsView.theme === 'light'} onclick={() => emit('ms-settings-theme', { theme: 'light' })}>☀ Light</button>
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
</div>

<div class="card-panel">
  <div class="inline-row" style="justify-content:space-between;gap:10px;flex-wrap:wrap;margin-bottom:8px;">
    <div>
      <h3 style="margin:0;">Software Updates</h3>
      <div class="muted" style="font-size:12px;">Installed: <span class="mono">v{currentVersion}</span> · {update?.platform_label ?? 'Desktop Release'}</div>
    </div>
    <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
      <label class="toggle-inline" style="font-size:12px;">
        <input type="checkbox" checked={settingsView.autoUpdateCheck} onchange={(event) => emit('ms-settings-auto-update', { enabled: event.currentTarget.checked })} />
        <span>Check on launch</span>
      </label>
      {#if canDownload}
        <button class="btn btn-primary btn-sm" type="button" disabled={settingsView.updateDownloading} onclick={() => emit('ms-settings-download-update', { autoInstall: true })}>
          {#if settingsView.updateDownloading}
            {progress?.status === 'installing' ? 'Restarting…' : progress?.status === 'preparing' ? 'Preparing…' : percent != null ? `Updating ${Math.round(percent)}%` : 'Updating…'}
          {:else}Update &amp; Restart{/if}
        </button>
      {/if}
      <div class="update-more-wrap">
        <button class="btn btn-secondary btn-sm" type="button" aria-expanded={updateMenuOpen} onclick={(event) => { event.stopPropagation(); updateMenuOpen = !updateMenuOpen; }}>More ▾</button>
        {#if updateMenuOpen}
          <div class="update-more-menu" role="menu" tabindex="-1">
            <button class="update-more-item" type="button" role="menuitem" disabled={settingsView.updateChecking} onclick={() => { updateMenuOpen = false; emit('ms-settings-check-updates'); }}>{settingsView.updateChecking ? 'Checking…' : 'Check Now'}</button>
            {#if canDownload && !settingsView.updateDownloading}<button class="update-more-item" type="button" role="menuitem" onclick={() => { updateMenuOpen = false; emit('ms-settings-download-update', { autoInstall: false }); }}>Open Installer</button>{/if}
            {#if settingsView.updateDownloadedPath}<button class="update-more-item" type="button" role="menuitem" onclick={() => { updateMenuOpen = false; emit('ms-settings-reveal-update'); }}>Reveal Installer</button>{/if}
            <button class="update-more-item" type="button" role="menuitem" onclick={() => { updateMenuOpen = false; emit('ms-settings-open-releases'); }}>GitHub Releases ↗</button>
          </div>
        {/if}
      </div>
    </div>
  </div>
  <div>
    {#if settingsView.updateChecking}<span>Checking GitHub Releases…</span>
    {:else if settingsView.updateError}<span style="color:var(--err);">{settingsView.updateError}</span>
    {:else if settingsView.updateStatusMessage}<span style="color:var(--ok);font-weight:600;">{settingsView.updateStatusMessage}</span>
    {:else if update?.update_available}<span style="color:var(--ok);font-weight:600;">Update available: {update.tag_name}{#if update.asset_size}<span class="muted"> ({formatBytes(update.asset_size)} · {update.platform_label})</span>{/if}</span>
    {:else if update}<span style="color:var(--ok);">You are up to date (v{currentVersion}).</span>
    {:else}<span class="muted">Checking GitHub Releases…</span>{/if}
  </div>
  {#if settingsView.updateDownloading && progress}
    <div style="margin-top:8px;">
      <div class="muted" style="font-size:12px;">
        {#if progress.status === 'preparing'}Preparing bundle &amp; stripping quarantine attributes for {update?.asset_name ?? ''}…
        {:else if progress.status === 'installing'}Applying update and restarting Media Shack…
        {:else}Downloading {update?.asset_name ?? ''}: {formatBytes(progress.downloaded_bytes)}{#if progress.total_bytes} / {formatBytes(progress.total_bytes)}{/if}{#if percent != null} ({percent.toFixed(0)}%){/if}{/if}
      </div>
      <div class="update-progress-track"><div class="update-progress-fill" style={`width:${percent?.toFixed(1) ?? 35}%;`}></div></div>
    </div>
  {/if}
  {#if settingsView.updateDownloadedPath && !settingsView.updateDownloading}<div class="muted" style="font-size:12px;margin-top:6px;">Saved to <span class="mono">{settingsView.updateDownloadedPath}</span></div>{/if}
  {#if update?.update_available && update.release_notes}<div class="update-release-notes">{update.release_notes}</div>{/if}
</div>

<div class="card-panel">
  <h3>Media Tools &amp; Catalog Database</h3>
  <div class="inline-row" style="gap:8px;flex-wrap:wrap;margin-bottom:8px;">
    <button class="btn btn-secondary btn-sm" type="button" onclick={() => emit('ms-settings-open-tools')}>Configure FFmpeg &amp; ffprobe…</button>
    <button class="btn btn-secondary btn-sm" type="button" onclick={() => emit('ms-settings-backup-catalog')}>Backup SQLite Catalog…</button>
  </div>
  <div>ExifTool: <span class="mono">{settingsView.tools.exiftool_path ?? 'Not found (optional)'}</span></div>
  <div>PAR2: <span class="mono">{settingsView.tools.par2_path ?? 'Not found (optional)'}</span></div>
  <div>ML Worker (PaddleOCR/ONNX): <span class="mono">{settingsView.tools.ml_worker_path ?? 'Built-in Rust engine'}</span></div>
</div>

<div class="card-panel">
  <h3>Privacy &amp; Optional Intelligence</h3>
  <div class="sidebar-panel-stack" style="gap:10px;">
    <label class="check-row-card" style="cursor:pointer;">
      <span>Enable opt-in local anonymous Face Grouping (People tab)</span>
      <input type="checkbox" class="switch-chk" checked={settingsView.facesEnabled} onchange={(event) => emit('ms-settings-faces-enabled', { enabled: event.currentTarget.checked })} />
    </label>
    <div class="compact-filter-row" style="gap:10px;">
      <label class="check-row" style="gap:8px;"><input type="checkbox" class="switch-chk" checked={settingsView.llm.enabled} oninput={(event) => settingsView.llm.enabled = event.currentTarget.checked} /><span>Enable Local LLM</span></label>
      <select bind:value={settingsView.llm.provider} aria-label="LLM provider"><option value="ollama">Ollama</option><option value="lm_studio">LM Studio</option><option value="openai_compat">OpenAI-Compat</option></select>
      <input type="text" bind:value={settingsView.llm.endpoint_url} aria-label="LLM endpoint URL" style="width:190px" />
      <input type="text" bind:value={settingsView.llm.model_name} aria-label="LLM model name" style="width:120px" />
      <input type="password" bind:value={settingsView.llm.api_key} placeholder="Optional API key" aria-label="LLM API key" style="width:120px" />
      <button class="btn btn-primary btn-sm" type="button" onclick={() => emit('ms-settings-save-llm', { config: { ...settingsView.llm } })}>Save LLM Config</button>
    </div>
  </div>
</div>

<div class="card-panel">
  <div class="inline-row" style="justify-content:space-between;margin-bottom:8px">
    <h3 style="margin:0">OCR &amp; Watermark Review Queue ({settingsView.ocr.length} pending)</h3>
    {#if settingsView.ocr.length}<button class="btn btn-secondary btn-sm" type="button" onclick={() => emit('ms-settings-ocr-approve-all')}>Batch Approve All Creator Tags</button>{/if}
  </div>
  <div class="inline-row" style="margin-bottom:8px">
    <input id="settings-alias-from" type="text" placeholder="OCR alias e.g. @user_old" />
    <input id="settings-alias-to" type="text" placeholder="Canonical creator e.g. UserName" />
    <button class="btn btn-secondary btn-sm" type="button" onclick={() => {
      const from = document.getElementById('settings-alias-from');
      const to = document.getElementById('settings-alias-to');
      if (from instanceof HTMLInputElement && to instanceof HTMLInputElement) emit('ms-settings-add-alias', { alias: from.value, canonical: to.value });
    }}>Save Creator Alias</button>
    <span class="muted">{settingsView.aliasCount} aliases</span>
  </div>
  <table class="table-simple">
    <thead><tr><th>Text (Normalized)</th><th>Class</th><th>Conf / Freq</th><th>Suggested Tag</th><th>Review</th></tr></thead>
    <tbody>
      {#each settingsView.ocr as detection (detection.id)}
        <tr>
          <td>{detection.normalized_text}</td><td>{detection.classification}</td><td>{(detection.confidence * 100).toFixed(0)}% · {detection.frequency}×</td><td>{detection.suggested_creator_tag ?? '—'}</td>
          <td><button class="btn btn-primary btn-sm" type="button" onclick={() => emit('ms-settings-ocr-review', { id: detection.id, approve: true })}>Approve</button> <button class="btn btn-ghost btn-sm" type="button" onclick={() => emit('ms-settings-ocr-review', { id: detection.id, approve: false })}>Reject</button></td>
        </tr>
      {/each}
    </tbody>
  </table>
</div>
