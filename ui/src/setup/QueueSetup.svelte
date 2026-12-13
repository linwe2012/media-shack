<script lang="ts">
  import { untrack } from 'svelte';
  import type { OutputConfig } from '../app-domain';
  import type { QueueSettingsPatch } from './setup-types';
  import { applyCodecDefaults, defaultCompatOverrides, normalizeCompatOverrides } from './recipe';
  import { chromeState, showToast } from '../chrome/chrome.svelte';
  import { formatBytes } from '../format-media';
  import SwitchRow from '../components/SwitchRow.svelte';
  import SegmentedControl from '../components/SegmentedControl.svelte';
  import ProgressBar from '../components/ProgressBar.svelte';
  import RecipeControls from './RecipeControls.svelte';

  const setup = $derived(chromeState.queueSetup);
  const queue = $derived(setup?.queue);
  const recipe = $derived(queue?.recipe);
  const output = $derived(queue?.output_config);
  const replacing = $derived(output?.mode === 'replace_original');
  const space = $derived(setup?.volume);
  const rawPreflight = $derived((chromeState as { preflight?: { queueId?: string; tone?: string; badgeText?: string; sampleTitle?: string; sampleText?: string } | null }).preflight ?? null);
  const preflight = $derived(rawPreflight?.queueId === queue?.id ? rawPreflight : null);
  const diskPercent = $derived(space?.total_bytes ? Math.min(100, Math.max(4, Math.round(100 * (space.total_bytes - space.free_bytes) / space.total_bytes))) : 0);
  let applying = $state(false);
  const queueId = $derived(queue?.id);
  type Edit = (patch: QueueSettingsPatch) => void;
  const buffered = new Map<string, { timer: ReturnType<typeof setTimeout>; save: () => void }>();

  // Bind delayed edits to the original queue. New snapshot objects for the
  // same queue must not cancel typing or redirect it to another tab.
  function debouncedCommit(key: string, change: Edit, immediate = false) {
    const target = setup;
    if (!target) return;
    const previous = buffered.get(key);
    if (previous) clearTimeout(previous.timer);
    const save = () => {
      buffered.delete(key);
      void run(() => target.update(change));
    };
    if (immediate) save();
    else buffered.set(key, { timer: setTimeout(save, 280), save });
  }

  function flushDrafts() {
    for (const { timer, save } of buffered.values()) {
      clearTimeout(timer);
      save();
    }
  }

  $effect(() => {
    void queueId;
    return flushDrafts;
  });
  let advanced = $state(false);
  let commandOpen = $state(false);
  let regexOpen = $state(false);
  let previewCommand = $state('');
  let previewCommandLoading = $state(false);
  let previewCmdReqVersion = 0;
  let help = $state<Record<string, boolean>>({});

  const TMPL_SUBFOLDER = '$sourceFolder/encoded/$sourceFileName';
  const TMPL_SIBLING = '$sourceFilePath/../${sourceFileNameStem}.encoded.${ext}';
  const TOKEN_CHIPS = [
    { token: '${stem}', label: 'stem' },
    { token: '${tag}', label: 'tag' },
    { token: '${codec}', label: 'codec' },
    { token: '${crf}', label: 'crf' },
    { token: '${ext}', label: 'ext' },
  ] as const;

  const layoutPresetValue = $derived(
    !output?.path_template
      ? 'alongside'
      : output.path_template === TMPL_SUBFOLDER
        ? 'subfolder'
        : output.path_template === TMPL_SIBLING
          ? 'sibling'
          : 'custom',
  );
  const layoutPresetHint = $derived(
    layoutPresetValue === 'alongside'
      ? 'Same folder as source'
      : layoutPresetValue === 'subfolder'
        ? 'Subfolder inside source'
        : layoutPresetValue === 'sibling'
          ? 'Mirror folder next to source'
          : 'Custom template',
  );
  const previewSourceName = $derived(setup?.selectedJobName || 'video.mp4');
  const liveOutPreview = $derived.by(() => {
    const rawName = previewSourceName;
    const dotIdx = rawName.lastIndexOf('.');
    const rawStem = dotIdx > 0 ? rawName.slice(0, dotIdx) : rawName;
    const sourceExt = dotIdx > 0 ? rawName.slice(dotIdx + 1) : 'mp4';
    let stem = rawStem;
    let regexError: string | null = null;
    const findStr = output?.regex_find?.trim() ?? '';
    if (findStr) {
      try {
        stem = rawStem.replace(new RegExp(findStr, 'g'), output?.regex_replace ?? '');
      } catch {
        regexError = 'Invalid regex pattern';
      }
    }
    const tag = recipe?.family === 'remux' ? 'remux' : (recipe?.codec === 'av1' ? 'av1' : 'hevc');
    const codec = recipe?.codec === 'av1' ? 'av1' : 'hevc';
    const crf = `crf${recipe?.crf ?? 24}`;
    const ext = recipe?.container === 'mp4' ? 'mp4' : 'mkv';
    const cleanRoot = queue?.destination_root ? queue.destination_root.replace(/[\\/]+$/, '') : '';
    const baseDir = cleanRoot ? `${cleanRoot}/` : '$sourceFolder/';
    if (replacing) {
      return { dir: baseDir, file: `${stem}.${ext}`, regexError };
    }
    const tmpl = output?.path_template?.trim() ?? '';
    if (!tmpl) {
      return { dir: baseDir, file: `${stem}.${tag}.${ext}`, regexError };
    }
    const resolved = tmpl
      .replaceAll('${sourceFolder}', cleanRoot || '$sourceFolder')
      .replaceAll('$sourceFolder', cleanRoot || '$sourceFolder')
      .replaceAll('${destRoot}', cleanRoot || '$destRoot')
      .replaceAll('$destRoot', cleanRoot || '$destRoot')
      .replaceAll('${sourceFilePath}', `${baseDir}${rawName}`)
      .replaceAll('$sourceFilePath', `${baseDir}${rawName}`)
      .replaceAll('${sourceFileNameStem}', stem)
      .replaceAll('$sourceFileNameStem', stem)
      .replaceAll('${sourceFileName}', `${stem}.${ext}`)
      .replaceAll('$sourceFileName', `${stem}.${ext}`)
      .replaceAll('${sourceExt}', sourceExt)
      .replaceAll('$sourceExt', sourceExt)
      .replaceAll('${stem}', stem)
      .replaceAll('$stem', stem)
      .replaceAll('${tag}', tag)
      .replaceAll('$tag', tag)
      .replaceAll('${codec}', codec)
      .replaceAll('$codec', codec)
      .replaceAll('${crf}', crf)
      .replaceAll('$crf', crf)
      .replaceAll('${ext}', ext)
      .replaceAll('$ext', ext);
    const normalized = resolved.replace(/\/[^/]+\/\.\.\//g, '/');
    const slashIdx = Math.max(normalized.lastIndexOf('/'), normalized.lastIndexOf('\\'));
    if (slashIdx >= 0) {
      return { dir: normalized.slice(0, slashIdx + 1), file: normalized.slice(slashIdx + 1), regexError };
    }
    return { dir: baseDir, file: normalized, regexError };
  });

  function setSubfolderLayout(preset: string) {
    if (preset === 'alongside') void setOutput('path_template', null);
    else if (preset === 'subfolder') void setOutput('path_template', TMPL_SUBFOLDER);
    else if (preset === 'sibling') void setOutput('path_template', TMPL_SIBLING);
  }

  function insertTemplateToken(token: string) {
    const current = output?.path_template?.trim() ?? '';
    const base = current || '${stem}.${tag}.${ext}';
    const next = base.endsWith('.') || base.endsWith('/') ? `${base}${token}` : `${base}.${token}`;
    void setOutput('path_template', next);
  }
  const advancedSummary = $derived(queue
    ? `${queue.priority} · ${queue.keep_awake ? 'Keep awake' : 'Allow sleep'} · ${queue.error_policy === 'continue' ? 'Continue on error' : 'Pause on error'}`
    : 'Background · Keep awake · Continue on error');
  const cleanupPolicyHint = $derived(
    queue?.cleanup_policy === 'trash_after_each_file'
      ? 'Auto-moves verified originals to OS Trash after each encode'
      : queue?.cleanup_policy === 'review_after_completion'
        ? 'Keeps source files and prompts you to compare & clean up later'
        : 'Keeps source files untouched on disk',
  );

  const recipeKey = $derived(JSON.stringify(recipe ?? null));
  const previewJobId = $derived(setup?.selectedJobId ?? null);

  $effect(() => {
    const open = commandOpen;
    const qid = queueId;
    const jid = previewJobId;
    void recipeKey;
    const reqVer = ++previewCmdReqVersion;
    const target = untrack(() => setup);
    if (!open || !qid || !target) return;
    previewCommandLoading = true;
    target.waitForSettings()
      .then(() => reqVer === previewCmdReqVersion
        ? window.__TAURI__.core.invoke<string>('preview_ffmpeg_command', { queueId: qid, jobId: jid })
        : '')
      .then((cmd) => {
        if (reqVer === previewCmdReqVersion) {
          previewCommand = cmd;
          previewCommandLoading = false;
        }
      })
      .catch((err) => {
        if (reqVer === previewCmdReqVersion) {
          previewCommand = `Could not build command: ${String(err)}`;
          previewCommandLoading = false;
        }
      });
  });

  async function copyPreviewCommand() {
    const cmd = previewCommand.trim();
    if (!cmd) return;
    try {
      await navigator.clipboard.writeText(cmd);
      showToast('Copied FFmpeg command to clipboard.', 'ok');
    } catch (error) {
      showToast(`Could not copy FFmpeg command: ${String(error)}`, 'warn');
    }
  }

  async function run(action: () => unknown) {
    try {
      await action();
    } catch (error) {
      showToast(String(error), 'warn');
    }
  }

  function update(change: (patch: QueueSettingsPatch) => void) {
    return run(() => setup?.update(change));
  }

  function setOutput<K extends keyof OutputConfig>(key: K, value: OutputConfig[K]) {
    return update(({ output_config }) => { output_config[key] = value; });
  }

  function resetRecipe() {
    return update(({ recipe }) => {
      recipe.tune = null;
      recipe.aq_mode = null;
      recipe.film_grain = null;
      recipe.film_grain_denoise = true;
      recipe.hevc_denoise = null;
      recipe.denoise_filter = 'off';
      recipe.video_transform = 'none';
      recipe.max_height = null;
      recipe.custom_flags = null;
      recipe.preset_name = null;
      recipe.tolerant_decode = false;
      recipe.compat_overrides = defaultCompatOverrides();
      applyCodecDefaults(recipe);
    });
  }

  async function animePreset() {
    try {
      await setup?.update(({ recipe }) => {
        recipe.codec = 'hevc';
        recipe.tune = 'animation';
        recipe.ten_bit = true;
        recipe.aq_mode = 3;
        if (recipe.crf > 21) recipe.crf = 19;
      });
      showToast('Applied Anime 10-bit HEVC tuning.', 'success');
    } catch (error) {
      showToast(String(error), 'warn');
    }
  }

  async function applyWaiting() {
    if (applying || !setup?.canApplyWaiting) return;
    flushDrafts();
    applying = true;
    try {
      await run(setup.applyWaiting);
    } finally {
      applying = false;
    }
  }

  function useSavingsPreset(mb: number) {
    return update((patch) => {
      patch.min_savings_enabled = true;
      patch.min_savings_pct = 5;
      patch.min_savings_mb = mb;
    });
  }
</script>

<div id="panel-queue-setup" class="sidebar-panel-stack">
  <!-- Keep the shell (including its hidden state) and same-queue focus stable.
       A different queue must never inherit unsaved native input values, even
       when both queues have identical persisted defaults. -->
  {#key queueId}
  <div class="setup-card">
    <div class="setup-card-head">
      <span class="setup-kicker">Workflow Profile</span>
      <button id="btn-profile-menu" class="btn-link" onclick={() => setup?.manageProfiles()} type="button">Save / Manage</button>
    </div>
    <select id="sel-profile" class="full-input" value={queue?.profile_id ?? ''} aria-label="Workflow Profile" onchange={(event) => { const id = event.currentTarget.value; void run(() => setup?.selectProfile(id)); }}>
      <option value="">Custom / Queue Settings</option>
      {#each setup?.profiles ?? [] as profile (profile.id)}
        <option value={profile.id}>{profile.name}</option>
      {/each}
    </select>
    <div class="setup-row-between" style="flex-wrap:wrap;gap:6px;">
      <span id="lbl-apply-waiting-hint" class="muted" style="font-size:11px;">{setup?.waitingLabel && !setup.canApplyWaiting ? "Select a waiting job or clear your selection." : "Recipe edits apply to new jobs only."}</span>
      <button id="btn-apply-waiting" class="accent-pill-btn" class:hidden={!setup?.waitingLabel} disabled={applying || !setup?.canApplyWaiting} type="button" onclick={applyWaiting}>{applying ? "Applying…" : setup?.waitingLabel}</button>
    </div>
  </div>

  <div class="setup-card">
    <div class="setup-card-head">
      <span class="setup-kicker">Encoding Recipe</span>
      <span class="inline-row">
        <span id="badge-custom" class="badge badge-warn" class:hidden={!recipe?.is_custom}>Custom</span>
        <button id="btn-reset-preset" class="btn-link" onclick={resetRecipe} class:hidden={!recipe?.is_custom} type="button">Reset</button>
      </span>
    </div>

    {#if recipe}
      <RecipeControls
        recipe={recipe}
        compatOverrides={recipe.compat_overrides}
        presets={setup?.presets ?? []}
        includeHiddenSelects={true}
        onUpdateRecipe={(fn) => void update(({ recipe }) => fn(recipe))}
        onUpdateCompat={(fn) => void update(({ recipe }) => {
          const ov = normalizeCompatOverrides(recipe.compat_overrides);
          fn(ov);
          recipe.compat_overrides = ov;
        })}
        onChoosePreset={(id) => setup?.choosePreset(id)}
        onSavePreset={() => setup?.savePreset()}
        onDeletePreset={(id) => void run(() => setup?.deletePreset(id))}
        onAnimePreset={() => void animePreset()}
      />
    {/if}
  </div>

  <div class="setup-card" style="padding:0;overflow:hidden;">
    <button id="btn-toggle-setup-command" class="accordion-btn" type="button" aria-expanded={commandOpen} onclick={() => commandOpen = !commandOpen}>
      <div class="min-w-0" style="flex:1;text-align:left;">
        <div class="check-title">FFmpeg Command</div>
        <div class="check-sub truncate">{setup?.selectedJobName ? `Live preview · ${setup.selectedJobName}` : 'Live preview · Sample 1080p input'}</div>
      </div>
      <svg class="acc-chev" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2" viewBox="0 0 24 24"><path stroke-linecap="round" stroke-linejoin="round" d="m19.5 8.25-7.5 7.5-7.5-7.5"/></svg>
    </button>
    <div id="setup-command-drawer" class="accordion-body" class:hidden={!commandOpen}>
      <div class="setup-row-between" style="gap:6px;">
        <span class="muted truncate" style="font-size:10.5px;">{setup?.selectedJobName ? `Target: ${setup.selectedJobName}` : 'Target: Sample 1080p SDR H.264 + AAC'}</span>
        <button type="button" id="btn-copy-setup-command" class="btn-link" style="font-size:11px;white-space:nowrap;" disabled={!previewCommand || previewCommandLoading} onclick={copyPreviewCommand}>Copy Command</button>
      </div>
      <pre id="setup-command-pre" class="mono muted" style="font-size:10px;white-space:pre-wrap;word-break:break-all;margin:0;padding:8px;border-radius:7px;background:var(--surface);border:1px solid var(--border);max-height:180px;overflow:auto;">{previewCommandLoading && !previewCommand ? 'Building FFmpeg command…' : (previewCommand || 'Will be planned before encode')}</pre>
    </div>
  </div>

  <div class="setup-card out-storage-card">
    <div class="setup-card-head">
      <span class="out-card-title">
        <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m6 14 1.5-2.9A2 2 0 0 1 9.24 10H20a2 2 0 0 1 1.94 2.5l-1.54 6a2 2 0 0 1-1.95 1.5H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h3.9a2 2 0 0 1 1.69.9l.81 1.2a2 2 0 0 0 1.67.9H18a2 2 0 0 1 2 2v2"/></svg>
        <span class="setup-kicker">Output &amp; Storage</span>
      </span>
      <span class="out-mode-pill" class:is-warn={replacing}>
        {replacing ? 'In-place swap' : 'Non-destructive'}
      </span>
    </div>

    <SegmentedControl
      id="seg-output-mode"
      variant="grid"
      columns={2}
      ariaLabel="Output Mode"
      options={[
        { value: 'template_folder', label: 'Save to Folder' },
        { value: 'replace_original', label: 'Replace Original' },
      ]}
      value={replacing ? 'replace_original' : 'template_folder'}
      onchange={(v) => setOutput('mode', v)}
    />

    <div id="wrap-out-folder" class="sidebar-panel-stack" class:hidden={replacing}>
      <div class="out-location-card">
        <div class="out-location-row">
          <div class="min-w-0" style="flex:1;">
            <div class="out-micro-label">Base Folder</div>
            <div id="lbl-dest-root" class="out-dest-path truncate" title={queue?.destination_root || 'Same folder as source'}>{queue?.destination_root || 'Same folder as source'}</div>
          </div>
          <div class="inline-row" style="gap:5px;flex-shrink:0;">
            <button id="btn-reset-dest-root" onclick={() => update((patch) => { patch.destination_root = null; })} class="btn-link" class:hidden={!queue?.destination_root} type="button" style="font-size:11px;">Reset</button>
            <button id="btn-choose-dest" onclick={() => run(() => setup?.chooseDestination())} class="btn btn-secondary btn-sm out-change-btn" type="button">Change</button>
          </div>
        </div>

        <div class="out-location-row is-stack">
          <div class="setup-row-between">
            <span class="field-label">Subfolder Layout</span>
            <span class="muted" style="font-size:10.5px;">{layoutPresetHint}</span>
          </div>
          <SegmentedControl
            id="seg-subfolder-layout"
            variant="grid"
            columns={3}
            ariaLabel="Subfolder Layout"
            options={[
              { value: 'alongside', label: 'Alongside', title: 'Same folder as source' },
              { value: 'subfolder', label: '/encoded', title: 'Put outputs in $sourceFolder/encoded' },
              { value: 'sibling', label: 'Sibling', title: 'Adjacent .encoded file' },
            ]}
            value={layoutPresetValue}
            onchange={(v) => setSubfolderLayout(v)}
          />
        </div>
      </div>
    </div>

    <div id="wrap-out-replace" class="sidebar-panel-stack" class:hidden={!replacing}>
      <div class="out-replace-callout">
        <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3"/><path d="M12 9v4"/><path d="M12 17h.01"/></svg>
        <span>Encodes to a temporary file first, verifies streams, then safely swaps the original file.</span>
      </div>
      <div class="field-block">
        <label class="field-label" for="sel-replace-behavior">Original File Handling</label>
        <select id="sel-replace-behavior" onchange={(event) => { const value = event.currentTarget.value; if (value === "auto_delete_original" || value === "keep_for_comparison") void setOutput("replace_behavior", value); }} class="full-input" value={output?.replace_behavior ?? "auto_delete_original"}>
          <option value="keep_for_comparison">Compare before deleting original (safest)</option>
          <option value="auto_delete_original">Replace &amp; remove original after verify</option>
        </select>
      </div>
    </div>

    <div class="out-live-preview">
      <div class="setup-row-between" style="gap:6px;">
        <span class="out-live-kicker">Live Output Preview</span>
        <span class="muted truncate" style="font-size:10.5px;max-width:160px;" title={previewSourceName}>for <strong style="color:var(--text);font-weight:500;">{previewSourceName}</strong></span>
      </div>
      <div id="lbl-out-preview-sample" class="out-live-path mono" title={preflight?.sampleTitle || `${liveOutPreview.dir}${liveOutPreview.file}`}>
        <span class="out-live-dir">{liveOutPreview.dir}</span><span class="out-live-file">{liveOutPreview.file}</span>
      </div>
      {#if liveOutPreview.regexError}
        <div class="out-live-err">{liveOutPreview.regexError}</div>
      {/if}
    </div>

    {#if !replacing}
      <div class="field-block">
        <div class="setup-row-between">
          <span class="field-label" style="display:inline-flex;align-items:center;">
            <label for="inp-out-template" style="cursor:pointer;">Filename Pattern</label>
            <button type="button" class="help-q-btn" data-help-toggle="help-tmpl-box" aria-expanded={Boolean(help["help-tmpl-box"])} class:active={help["help-tmpl-box"]} onclick={() => help["help-tmpl-box"] = !help["help-tmpl-box"]} title="Available template variables">?</button>
          </span>
          {#if output?.path_template}
            <button type="button" class="btn-link" style="font-size:10.5px;" onclick={() => void setOutput('path_template', null)}>Reset default</button>
          {/if}
        </div>
        <input id="inp-out-template" oninput={(event) => { const val = event.currentTarget.value.trim() || null; debouncedCommit('path_template', (patch) => { patch.output_config.path_template = val; }); }} onchange={(event) => { const val = event.currentTarget.value.trim() || null; debouncedCommit('path_template', (patch) => { patch.output_config.path_template = val; }, true); }} type="text" value={output?.path_template ?? ""} class="full-input mono" style="font-size:11px;" placeholder="&#36;&#123;stem&#125;.&#36;&#123;tag&#125;.&#36;&#123;ext&#125;" />
        <div class="out-token-row">
          <span class="muted" style="font-size:10.5px;">Insert:</span>
          {#each TOKEN_CHIPS as item (item.token)}
            <button type="button" class="out-token-chip mono" onclick={() => insertTemplateToken(item.token)} title={`Insert ${item.token}`}>+{item.label}</button>
          {/each}
        </div>
        <div id="help-tmpl-box" class="help-tip-box" class:hidden={!help["help-tmpl-box"]}>
          <strong>Default:</strong> <code>$sourceFolder/&#36;&#123;stem&#125;.&#36;&#123;tag&#125;.&#36;&#123;ext&#125;</code> (or <code>$destRoot/$relDir/…</code> when Base Folder is set).<br>
          <strong>Variables (<code>$var</code> or <code>&#36;&#123;var&#125;</code>):</strong><br>
          <code>$sourceFolder</code> · <code>$sourceFilePath</code> · <code>$sourceFileName</code><br>
          <code>$sourceFileNameStem</code> · <code>$sourceExt</code> · <code>$ext</code> · <code>$tag</code> · <code>$codec</code> · <code>$crf</code> · <code>$destRoot</code> · <code>$relDir</code>
        </div>
      </div>

      <div class="out-regex-accordion">
        <button type="button" class="out-regex-toggle" aria-expanded={regexOpen || Boolean(output?.regex_find)} onclick={() => regexOpen = !regexOpen}>
          <span class="inline-row" style="gap:5px;">
            <svg class="out-regex-chev" class:open={regexOpen || Boolean(output?.regex_find)} width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m9 18 6-6-6-6"/></svg>
            <span>Regex Rename</span>
            <span class="muted" style="font-weight:400;">(optional)</span>
          </span>
          {#if output?.regex_find}
            <span class="out-regex-active-badge">Active</span>
          {/if}
        </button>
        {#if regexOpen || Boolean(output?.regex_find)}
          <div class="out-regex-fields">
            <div class="field-block" style="gap:4px;">
              <label class="field-label" for="inp-out-regex-find">Find on filename stem (regex)</label>
              <input id="inp-out-regex-find" oninput={(event) => { const value = event.currentTarget.value; debouncedCommit('regex_find', (patch) => { patch.output_config.regex_find = value.trim() ? value : null; }); }} onchange={(event) => { const value = event.currentTarget.value; debouncedCommit('regex_find', (patch) => { patch.output_config.regex_find = value.trim() ? value : null; }, true); }} type="text" value={output?.regex_find ?? ""} class="full-input mono" style="font-size:11px;" placeholder="e.g. _RAW$ or \s+" />
            </div>
            <div class="field-block" style="gap:4px;">
              <label class="field-label" for="inp-out-regex-replace">Replace with</label>
              <input id="inp-out-regex-replace" oninput={(event) => { const val = event.currentTarget.value || null; debouncedCommit('regex_replace', (patch) => { patch.output_config.regex_replace = val; }); }} onchange={(event) => { const val = event.currentTarget.value || null; debouncedCommit('regex_replace', (patch) => { patch.output_config.regex_replace = val; }, true); }} type="text" value={output?.regex_replace ?? ""} class="full-input mono" style="font-size:11px;" placeholder="Leave blank to remove match" />
            </div>
          </div>
        {/if}
      </div>
    {/if}

    <div id="out-preflight-box" class="out-preflight-box" class:has-err={preflight?.tone === 'err'} class:has-warn={preflight?.tone === 'warn'}>
      <div class="setup-row-between" style="gap:6px;">
        <span id="lbl-preflight-status" class="badge" class:badge-err={preflight?.tone === 'err'} class:badge-warn={preflight?.tone === 'warn'} class:badge-ok={preflight?.tone === 'ok'} style="font-size:10px;">{preflight?.badgeText ?? 'Preflight ready'}</span>
        <button id="btn-preflight-preview" onclick={() => run(() => setup?.previewPaths())} class="btn btn-secondary btn-sm out-preflight-btn" type="button">Preview Paths…</button>
      </div>
      {#if preflight?.sampleText && preflight.sampleText !== '—' && (preflight.tone === 'err' || preflight.tone === 'warn')}
        <div class="mono muted truncate" style="font-size:10.5px;margin-top:5px;" title={preflight.sampleTitle}>{preflight.sampleText}</div>
      {/if}
    </div>

    <div class="out-drive-section">
      <div class="setup-row-between" style="font-size:11px;">
        <span class="out-drive-label">
          <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><line x1="22" x2="2" y1="12" y2="12"/><path d="M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z"/><line x1="6" x2="6.01" y1="16" y2="16"/><line x1="10" x2="10.01" y1="16" y2="16"/></svg>
          <span>Drive Space</span>
          {#if space?.mount_point}
            <span class="muted" style="font-weight:400;">({space.mount_point})</span>
          {/if}
        </span>
        <button id="btn-volume-reserve" onclick={() => setup?.configureReserve()} class="btn-link out-drive-free" type="button"><span id="lbl-dest-space">{space ? `${formatBytes(space.free_bytes)} free` : 'Auto'}</span></button>
      </div>
      <ProgressBar pct={diskPercent} height={6} ariaLabel="Destination volume usage" className="disk-bar-track" />
      {#if space?.total_bytes}
        <div class="setup-row-between muted" style="font-size:10.5px;font-variant-numeric:tabular-nums;">
          <span>{formatBytes(Math.max(0, space.total_bytes - space.free_bytes))} used</span>
          <span>{formatBytes(space.total_bytes)} volume</span>
        </div>
      {/if}
    </div>
  </div>

  <div class="setup-card">
    <div class="setup-card-head">
      <span class="setup-kicker">Originals &amp; Verification</span>
    </div>

    <div id="wrap-cleanup-policy" class="field-block" class:hidden={replacing}>
      <label class="field-label" for="sel-cleanup-policy">After Encoding Policy</label>
      <select id="sel-cleanup-policy" onchange={(event) => {
        const value = event.currentTarget.value;
        if (value === "keep_originals" || value === "review_after_completion" || value === "trash_after_each_file") {
          void update((patch) => { patch.cleanup_policy = value; });
        }
      }} class="full-input" value={queue?.cleanup_policy ?? "keep_originals"}>
        <option value="keep_originals">Keep originals (default)</option>
        <option value="review_after_completion">Keep &amp; prompt to review later</option>
        <option value="trash_after_each_file">Auto-delete / Trash after verify</option>
      </select>
      <div id="lbl-keep-original-sub" class="check-sub">{cleanupPolicyHint}</div>
    </div>

    <div class="sidebar-panel-stack" style="gap:6px;">
      <SwitchRow
        variant="card"
        id="chk-min-savings"
        title="Minimum savings guardrail"
        interactiveContent={true}
        checked={Boolean(queue?.min_savings_enabled)}
        onchange={(value) => { void update((patch) => { patch.min_savings_enabled = value; }); }}
      >
        {#snippet subtitleContent()}
          Keep original if &lt; <input id="inp-min-savings-pct" oninput={(event) => { const value = Math.max(0, Math.min(95, Number(event.currentTarget.value) || 0)); debouncedCommit('min_savings_pct', (patch) => { patch.min_savings_pct = value; }); }} onchange={(event) => { const value = Math.max(0, Math.min(95, Number(event.currentTarget.value) || 0)); debouncedCommit('min_savings_pct', (patch) => { patch.min_savings_pct = value; }, true); }} type="number" min="0" max="95" step="1" value={queue?.min_savings_pct ?? 5} class="pct-inline-inp" />% or &lt; <input id="inp-min-savings-mb" oninput={(event) => { const value = Math.max(0, Number(event.currentTarget.value) || 0); debouncedCommit('min_savings_mb', (patch) => { patch.min_savings_mb = value; }); }} onchange={(event) => { const value = Math.max(0, Number(event.currentTarget.value) || 0); debouncedCommit('min_savings_mb', (patch) => { patch.min_savings_mb = value; }, true); }} type="number" min="0" max="50000" step="1" value={queue?.min_savings_mb ?? 0} class="pct-inline-inp" style="width:48px;" /> MB
        {/snippet}
      </SwitchRow>
      <div class="out-preset-chips">
        <button type="button" class="out-chip-btn" data-savings-preset="5:50" onclick={() => useSavingsPreset(50)} class:active={queue?.min_savings_enabled && queue.min_savings_pct === 5 && queue.min_savings_mb === 50} title="Require at least 5% AND 50 MB saved">Preset: 5% &amp; 50 MB</button>
        <button type="button" class="out-chip-btn" data-savings-preset="5:5" onclick={() => useSavingsPreset(5)} class:active={queue?.min_savings_enabled && queue.min_savings_pct === 5 && queue.min_savings_mb === 5} title="Require at least 5% AND 5 MB saved">Preset: 5% &amp; 5 MB</button>
      </div>
      <SwitchRow
        variant="card"
        id="chk-early-abort"
        title="Early abort low-savings encode"
        style="margin-top:4px;"
        interactiveContent={true}
        checked={Boolean(output?.early_abort_enabled)}
        onchange={(value) => { void setOutput("early_abort_enabled", value); }}
      >
        {#snippet subtitleContent()}
          At <input id="inp-early-abort-check" oninput={(event) => { const v = Math.max(1, Math.min(90, Math.round(Number(event.currentTarget.value) || 10))); debouncedCommit('early_abort_check', (patch) => { patch.output_config.early_abort_check_pct = v; }); }} onchange={(event) => { const v = Math.max(1, Math.min(90, Math.round(Number(event.currentTarget.value) || 10))); debouncedCommit('early_abort_check', (patch) => { patch.output_config.early_abort_check_pct = v; }, true); }} type="number" min="1" max="90" step="1" value={output?.early_abort_check_pct ?? 10} class="pct-inline-inp" />% done, cancel &amp; skip if est. &lt; <input id="inp-early-abort-min" oninput={(event) => { const v = Math.max(0, Math.min(95, Math.round(Number(event.currentTarget.value) || 0))); debouncedCommit('early_abort_min', (patch) => { patch.output_config.early_abort_min_savings_pct = v; }); }} onchange={(event) => { const v = Math.max(0, Math.min(95, Math.round(Number(event.currentTarget.value) || 0))); debouncedCommit('early_abort_min', (patch) => { patch.output_config.early_abort_min_savings_pct = v; }, true); }} type="number" min="0" max="95" step="1" value={output?.early_abort_min_savings_pct ?? 10} class="pct-inline-inp" />% smaller
        {/snippet}
      </SwitchRow>
    </div>

    <div class="inline-row" style="gap:6px;flex-wrap:wrap;margin-top:2px;">
      <button type="button" id="btn-side-review-originals" onclick={() => run(() => setup?.reviewOriginals())} class="btn btn-sm btn-secondary" style="flex:1;" disabled={!setup?.completedCount} title={!setup?.completedCount ? 'Complete at least one encode to manage original and encoded output files' : 'Manage original files and encoded outputs'}>{`Manage Files (${setup?.keptCompletedCount || setup?.completedCount || 0})…`}</button>
      <button type="button" id="btn-side-resolve-staged" onclick={() => setup?.compareStaged()} class="btn btn-sm btn-secondary" class:hidden={!setup?.stagedCount} style="flex:1;">{`Compare Staged (${setup?.stagedCount ?? 0})…`}</button>
    </div>
  </div>

  <div class="setup-card" style="padding:0;overflow:hidden;">
    <button id="btn-toggle-advanced" class="accordion-btn" type="button" aria-expanded={advanced} onclick={() => advanced = !advanced}>
      <div>
        <div class="check-title">Overnight &amp; System Rules</div>
        <div id="lbl-advanced-summary" class="check-sub">{advancedSummary}</div>
      </div>
      <svg class="acc-chev" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2" viewBox="0 0 24 24"><path stroke-linecap="round" stroke-linejoin="round" d="m19.5 8.25-7.5 7.5-7.5-7.5"/></svg>
    </button>
    <div id="advanced-drawer" class="accordion-body" class:hidden={!advanced}>
      <div class="field-block">
        <label class="field-label" for="sel-parallel-encode-limit">Parallel Queue Items</label>
        <select id="sel-parallel-encode-limit" onchange={(event) => { const n = Math.max(1, Math.min(8, Number(event.currentTarget.value) || 1)); void run(() => setup?.setParallelLimit(n)); }} class="full-input" value={String(setup?.parallelEncodeLimit ?? 1)}>
          {#each [1, 2, 3, 4, 5, 6, 7, 8] as count (count)}
            <option value={String(count)}>{count === 1 ? "1 (Sequential, default)" : `${count} parallel encodes`}</option>
          {/each}
        </select>
      </div>
      <div class="field-block">
        <span class="field-label">CPU Priority (applies live &amp; next files)</span>
        <select id="sel-priority" onchange={(event) => { const value = event.currentTarget.value; if (value === "background" || value === "below_normal" || value === "normal") void update((patch) => { patch.priority = value; }); }} class="full-input" value={queue?.priority ?? "background"}>
          <option value="background">Background (Low, default)</option>
          <option value="below_normal">Quiet / Below Normal</option>
          <option value="normal">Normal (Full Speed)</option>
        </select>
      </div>
      <div class="field-block">
        <label class="field-label" for="sel-error-policy">Error Policy</label>
        <select id="sel-error-policy" onchange={(event) => { const value = event.currentTarget.value; if (value === "continue" || value === "pause_on_first") void update((patch) => { patch.error_policy = value; }); }} class="full-input" value={queue?.error_policy ?? "continue"}>
          <option value="continue">Continue on individual errors</option>
          <option value="pause_on_first">Pause on first error</option>
        </select>
      </div>
      <SwitchRow variant="card" id="chk-recursive" title="Include nested subfolders" style="cursor:pointer;" checked={queue?.recursive_import ?? true} onchange={(value) => { void update((patch) => { patch.recursive_import = value; }); }} />
      <SwitchRow variant="card" id="chk-keep-awake" title="Keep computer awake" style="cursor:pointer;" checked={queue?.keep_awake ?? true} onchange={(value) => { void update((patch) => { patch.keep_awake = value; }); }} />
      <SwitchRow variant="card" id="chk-full-decode" title="Full A/V decode verify" style="cursor:pointer;" checked={Boolean(queue?.full_decode_verify)} onchange={(value) => { void update((patch) => { patch.full_decode_verify = value; }); }} />
    </div>
  </div>
  {/key}
</div>
