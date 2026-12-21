<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { interfaceFonts, settingsView, type SettingsCachePreferences } from './settings-view.svelte';
  import { isLiveTask, previewConversion, previewInterrupted, previewStatus, tasksView } from './tasks-view.svelte';
  import ReviewPages from './components/ReviewPages.svelte';
  import SwitchRow from './components/SwitchRow.svelte';
  import SegmentedControl from './components/SegmentedControl.svelte';
  import Slider from './components/Slider.svelte';
  import ProgressBar from './components/ProgressBar.svelte';
  import DropdownMenu from './components/DropdownMenu.svelte';
  import { emitAppEvent as emit } from './chrome/events';

  const creatorCount = $derived(settingsView.ocr.filter(item => item.suggested_creator_tag).length);
  const swatches = ['#3B82F6', '#8B5CF6', '#EC4899', '#14B8A6'];
  let updateMenuOpen = $state(false);
  let toolsAdvancedOpen = $state(false);
  let update = $derived(settingsView.updateCheck);
  let progress = $derived(settingsView.updateProgress);
  let percent = $derived(progress?.percent == null ? null : Math.max(0, Math.min(100, progress.percent)));
  let canDownload = $derived(Boolean(update?.update_available && update.asset_url && update.asset_name));
  let hasExtraUpdateActions = $derived(Boolean((canDownload && !settingsView.updateDownloading) || settingsView.updateDownloadedPath));
  let currentVersion = $derived(update?.current_version ?? '—');
  let aliasFrom = $state('');
  let aliasTo = $state('');

  type SettingsSectionId =
    | 'sandbox'
    | 'appearance'
    | 'status-bar'
    | 'updates'
    | 'tools'
    | 'cache'
    | 'privacy'
    | 'ocr';

  interface SettingsSearchEntry {
    label: string;
    keywords: string;
    advanced?: boolean;
  }

  interface SettingsSectionMeta {
    id: SettingsSectionId;
    shortLabel: string;
    title: string;
    description: string;
    entries: SettingsSearchEntry[];
  }

  let searchQuery = $state('');
  let searchInputEl = $state<HTMLInputElement | null>(null);
  let rootAnchorEl = $state<HTMLDivElement | null>(null);
  let activeSectionId = $state<SettingsSectionId>('appearance');
  let toolsSearchCollapsedQuery = $state<string | null>(null);
  const sectionEls: Partial<Record<SettingsSectionId, HTMLElement>> = {};

  function bindSection(id: SettingsSectionId) {
    return (node: HTMLElement) => {
      sectionEls[id] = node;
      return () => {
        if (sectionEls[id] === node) delete sectionEls[id];
      };
    };
  }

  const baseSections = $derived.by<SettingsSectionMeta[]>(() => {
    const list: SettingsSectionMeta[] = [];
    if (settingsView.isDevBuild) {
      list.push({
        id: 'sandbox',
        shortLabel: 'Sandbox',
        title: 'Sandbox Mode',
        description: 'Isolated dev DB and local file access guard',
        entries: [
          {
            label: 'Sandbox Mode',
            keywords: 'dev only isolated database db local file folder access block external',
          },
        ],
      });
    }
    list.push(
      {
        id: 'appearance',
        shortLabel: 'Appearance',
        title: 'Appearance & Theme',
        description: 'Theme, accent palette, font, window material, and queue behavior',
        entries: [
          { label: 'Theme Mode', keywords: 'auto dark light high contrast color scheme night day accessibility' },
          { label: 'Accent Color', keywords: 'neutral amber sage custom hex swatch color palette picker' },
          { label: 'Interface Font', keywords: 'inter system arial verdana typography font family' },
          { label: 'Window Material', keywords: 'opaque classic blur acrylic mica liquid glass regular clear macos windows backdrop' },
          { label: 'Title Bar Transparency', keywords: 'titlebar transparency opacity slider backdrop' },
          { label: 'Background Transparency', keywords: 'background bg transparency opacity slider backdrop' },
          { label: 'Show inline preview', keywords: 'embedded side panel preview thumbnail warming' },
          { label: 'Auto-retry interrupted queue items', keywords: 'restart recovery ready interrupted retry' },
          { label: 'Auto-resume queue on launch', keywords: 'startup launch continue running waiting resume' },
          { label: 'Confirm before replacing original', keywords: 'replace original completed output confirm prompt muted' },
          { label: 'Confirm replace when output is larger', keywords: 'larger encoded output confirm prompt replace' },
          { label: 'Permanently delete original on replace', keywords: 'trash os trash share permanent delete original' },
          { label: 'Exit app when closing window (when idle)', keywords: 'quit exit close window idle dock button' },
          { label: 'Reset permanent replacement confirmations', keywords: 'reset permanent replace confirmation dialog' },
          { label: 'Table Font Size', keywords: '10px 11px 12px 13px 14px queue explore library text size table' },
        ],
      },
      {
        id: 'status-bar',
        shortLabel: 'Status Bar',
        title: 'Bottom Status Bar',
        description: 'Footer visibility and live telemetry readouts',
        entries: [
          { label: 'Show bottom status bar', keywords: 'footer visibility power background progress scheduler ffmpeg status' },
          { label: 'Show live CPU usage', keywords: 'telemetry cpu utilization percent whole-system' },
        ],
      },
      {
        id: 'updates',
        shortLabel: 'Updates',
        title: 'Software Updates',
        description: 'Release checks, downloads, and installer actions',
        entries: [
          { label: 'Software Updates', keywords: 'version release notes github update restart open reveal installer download' },
          { label: 'Check for updates on launch', keywords: 'auto update startup launch check now' },
        ],
      },
      {
        id: 'tools',
        shortLabel: 'Tools & AI',
        title: 'Resource Downloader & Local Intelligence',
        description: 'FFmpeg/ffprobe, optional CLI helpers, and local ONNX engines',
        entries: [
          { label: 'FFmpeg & ffprobe Source', keywords: 'system auto app-managed custom path binaries configure ffmpeg ffprobe download' },
          { label: 'Backup Catalog', keywords: 'sqlite database export backup save' },
          { label: 'Advanced Tools, Reinstall & Optional CLI', keywords: 'exiftool par2 optional cli helper reinstall metadata parity', advanced: true },
          { label: 'OCR & Watermark Engine', keywords: 'pp-ocrv6 rust ai classical heuristic languages download model ocr watermark' },
          { label: 'Visual Tagging & Similarity Engine', keywords: 'siglip 2 onnx rust ai classical color edge vectors download model vision' },
          { label: 'Face Grouping Engine', keywords: 'yunet mobilefacenet arcface resnet-50 512-dim ai fast quality classical download model face' },
        ],
      },
      {
        id: 'cache',
        shortLabel: 'Cache',
        title: 'Cache Management',
        description: 'Disk caches, database entries, and preview encryption',
        entries: [
          { label: 'Cache Management', keywords: 'disk database clear all refresh delete empty size' },
          { label: 'Encrypt preview cache', keywords: 'thumbnails storyboards analysis frames 480p preview clips encryption protect' },
        ],
      },
      {
        id: 'privacy',
        shortLabel: 'Privacy',
        title: 'Privacy & Optional Intelligence',
        description: 'Local-only processing, face clustering, and LLM endpoint',
        entries: [
          { label: 'Encrypt preview cache', keywords: 'encryption privacy thumbnails storyboards preview clips' },
          { label: 'Anonymous Face Grouping', keywords: 'opt-in local face clustering organize people privacy' },
          { label: 'Local LLM Assistant', keywords: 'ollama lm studio openai-compat endpoint url model api key remote server assistant' },
        ],
      },
      {
        id: 'ocr',
        shortLabel: 'OCR Queue',
        title: 'OCR & Watermark Review Queue',
        description: 'Creator alias mapping and detected watermark review',
        entries: [
          { label: 'OCR & Watermark Review Queue', keywords: 'pending approve reject creator tag watermark detection review' },
          { label: 'OCR Alias Mapping', keywords: 'alias canonical creator watermark map save' },
        ],
      },
    );
    return list;
  });

  const normalizedQuery = $derived(searchQuery.trim().toLowerCase());
  const queryTokens = $derived(normalizedQuery ? normalizedQuery.split(/\s+/).filter(Boolean) : []);

  interface SectionMatchInfo {
    matched: boolean;
    hint: string | null;
    matchedAdvancedTools: boolean;
  }

  const sectionMatches = $derived.by<Record<SettingsSectionId, SectionMatchInfo>>(() => {
    const out = {} as Record<SettingsSectionId, SectionMatchInfo>;
    const tokens = queryTokens;
    for (const sec of baseSections) {
      if (tokens.length === 0) {
        out[sec.id] = { matched: true, hint: null, matchedAdvancedTools: false };
        continue;
      }

      const dynamicEntries: SettingsSearchEntry[] = [];
      if (sec.id === 'tools' && settingsView.resourceCatalog) {
        for (const item of settingsView.resourceCatalog.items) {
          dynamicEntries.push({
            label: item.name,
            keywords: `${item.description} ${item.source_label} ${item.id}`,
            advanced: !item.required,
          });
        }
      } else if (sec.id === 'cache' && settingsView.cacheOverview) {
        for (const cat of settingsView.cacheOverview.categories) {
          dynamicEntries.push({
            label: cat.label,
            keywords: `${cat.description} ${cat.id}`,
          });
        }
      } else if (sec.id === 'ocr' && settingsView.ocr.length > 0) {
        for (const det of settingsView.ocr) {
          dynamicEntries.push({
            label: det.normalized_text,
            keywords: `${det.classification} ${det.suggested_creator_tag ?? ''}`,
          });
        }
      }

      const allEntries = [...sec.entries, ...dynamicEntries];
      const sectionHay = `${sec.title} ${sec.shortLabel} ${sec.description}`.toLowerCase();
      const titleDirectMatch = tokens.every((t) => sectionHay.includes(t));

      const matchedEntries = allEntries.filter((entry) => {
        const hay = `${entry.label} ${entry.keywords}`.toLowerCase();
        return tokens.every((t) => hay.includes(t));
      });

      const combinedHay = `${sectionHay} ${allEntries.map((e) => `${e.label} ${e.keywords}`).join(' ').toLowerCase()}`;
      const matched = titleDirectMatch || matchedEntries.length > 0 || tokens.every((t) => combinedHay.includes(t));
      const matchedAdvancedTools =
        sec.id === 'tools' &&
        matchedEntries.some((e) => e.advanced === true) &&
        !matchedEntries.some((e) => !e.advanced) &&
        !titleDirectMatch;

      const hint = !titleDirectMatch && matchedEntries.length > 0
        ? matchedEntries
            .map((e) => e.label)
            .filter((lbl, idx, arr) => lbl !== sec.title && arr.indexOf(lbl) === idx)
            .slice(0, 2)
            .join(', ') || null
        : null;

      out[sec.id] = { matched, hint, matchedAdvancedTools };
    }
    return out;
  });

  const matchedSectionIds = $derived(
    baseSections.filter((s) => sectionMatches[s.id]?.matched).map((s) => s.id),
  );
  const visibleCount = $derived(matchedSectionIds.length);
  const totalSectionCount = $derived(baseSections.length);
  const effectiveToolsAdvancedOpen = $derived(
    toolsAdvancedOpen ||
      (Boolean(normalizedQuery) &&
        Boolean(sectionMatches.tools?.matchedAdvancedTools) &&
        toolsSearchCollapsedQuery !== normalizedQuery),
  );

  function isSectionVisible(id: SettingsSectionId): boolean {
    if (!normalizedQuery) return true;
    return Boolean(sectionMatches[id]?.matched);
  }

  function clearSearch(): void {
    searchQuery = '';
    toolsSearchCollapsedQuery = null;
    searchInputEl?.focus();
  }

  function prefersReducedMotion(): boolean {
    return typeof window !== 'undefined' && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  }

  let pinnedSectionId: SettingsSectionId | null = null;
  let pinUnlockTimer: ReturnType<typeof setTimeout> | null = null;

  function getScrollRoot(): HTMLElement | null {
    return rootAnchorEl?.closest<HTMLElement>('.settings-scroll-body') ?? null;
  }

  function stickyTopOffset(): number {
    return (rootAnchorEl?.offsetHeight ?? 46) + 12;
  }

  function clearSectionPin(): void {
    pinnedSectionId = null;
    if (pinUnlockTimer) {
      clearTimeout(pinUnlockTimer);
      pinUnlockTimer = null;
    }
  }

  function pinSectionDuringScroll(id: SettingsSectionId): void {
    clearSectionPin();
    pinnedSectionId = id;
    pinUnlockTimer = setTimeout(() => {
      pinnedSectionId = null;
      pinUnlockTimer = null;
    }, 750);
  }

  function syncActiveSectionFromScroll(): void {
    if (pinnedSectionId !== null) return;
    const scrollRoot = getScrollRoot();
    if (!scrollRoot) return;
    const anchorY = scrollRoot.getBoundingClientRect().top + stickyTopOffset() + 8;
    let firstVisible: SettingsSectionId | null = null;
    let current: SettingsSectionId | null = null;
    for (const sec of baseSections) {
      if (!isSectionVisible(sec.id)) continue;
      const el = sectionEls[sec.id];
      if (!el || el.hidden) continue;
      if (firstVisible === null) firstVisible = sec.id;
      if (el.getBoundingClientRect().top <= anchorY) {
        current = sec.id;
      }
    }
    const next = current ?? firstVisible;
    if (next) activeSectionId = next;
  }

  async function jumpToSection(id: SettingsSectionId): Promise<void> {
    if (normalizedQuery && !sectionMatches[id]?.matched) {
      searchQuery = '';
      toolsSearchCollapsedQuery = null;
      await tick();
    }
    activeSectionId = id;
    const node = sectionEls[id];
    if (!node) return;
    const scrollRoot = getScrollRoot();
    const smooth = !prefersReducedMotion();
    if (scrollRoot) {
      const targetTop = Math.max(
        0,
        scrollRoot.scrollTop +
          node.getBoundingClientRect().top -
          scrollRoot.getBoundingClientRect().top -
          stickyTopOffset(),
      );
      if (smooth) pinSectionDuringScroll(id);
      else clearSectionPin();
      scrollRoot.scrollTo({
        top: targetTop,
        behavior: smooth ? 'smooth' : 'auto',
      });
    } else {
      if (smooth) pinSectionDuringScroll(id);
      node.scrollIntoView({
        behavior: smooth ? 'smooth' : 'auto',
        block: 'start',
      });
    }
  }

  function onSearchKeydown(event: KeyboardEvent): void {
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      if (searchQuery) {
        searchQuery = '';
        toolsSearchCollapsedQuery = null;
      } else {
        searchInputEl?.blur();
      }
    } else if (event.key === 'Enter' && matchedSectionIds.length > 0) {
      event.preventDefault();
      void jumpToSection(matchedSectionIds[0]);
    }
  }

  function toggleToolsAdvanced(): void {
    if (!toolsAdvancedOpen && Boolean(normalizedQuery) && sectionMatches.tools?.matchedAdvancedTools && toolsSearchCollapsedQuery !== normalizedQuery) {
      toolsSearchCollapsedQuery = normalizedQuery;
      return;
    }
    toolsSearchCollapsedQuery = null;
    toolsAdvancedOpen = !toolsAdvancedOpen;
  }

  function closeUpdateMenu(): void { updateMenuOpen = false; }

  onMount(() => {
    document.addEventListener('click', closeUpdateMenu);

    const onSettingsShortcut = (event: KeyboardEvent) => {
      if (event.key !== '/' || event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) return;
      if (!rootAnchorEl || rootAnchorEl.offsetParent === null) return;
      const target = event.target as HTMLElement | null;
      if (target && (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.tagName === 'SELECT' || target.isContentEditable)) {
        return;
      }
      event.preventDefault();
      searchInputEl?.focus();
      searchInputEl?.select();
    };
    window.addEventListener('keydown', onSettingsShortcut);

    const scrollRoot = getScrollRoot();
    let scrollRaf = 0;
    const onScroll = () => {
      if (scrollRaf) return;
      scrollRaf = requestAnimationFrame(() => {
        scrollRaf = 0;
        syncActiveSectionFromScroll();
      });
    };
    const onUserScrollIntent = () => clearSectionPin();
    if (scrollRoot) {
      scrollRoot.addEventListener('scroll', onScroll, { passive: true });
      scrollRoot.addEventListener('wheel', onUserScrollIntent, { passive: true });
      scrollRoot.addEventListener('touchstart', onUserScrollIntent, { passive: true });
      scrollRoot.addEventListener('pointerdown', onUserScrollIntent, { passive: true });
      scrollRoot.addEventListener('keydown', onUserScrollIntent);
    }

    return () => {
      document.removeEventListener('click', closeUpdateMenu);
      window.removeEventListener('keydown', onSettingsShortcut);
      if (scrollRaf) cancelAnimationFrame(scrollRaf);
      clearSectionPin();
      if (scrollRoot) {
        scrollRoot.removeEventListener('scroll', onScroll);
        scrollRoot.removeEventListener('wheel', onUserScrollIntent);
        scrollRoot.removeEventListener('touchstart', onUserScrollIntent);
        scrollRoot.removeEventListener('pointerdown', onUserScrollIntent);
        scrollRoot.removeEventListener('keydown', onUserScrollIntent);
      }
    };
  });

  import { formatBytesBinary as formatBytes } from './format-media';

  const accentOptions = [
    { key: 'neutral', label: 'Neutral' },
    { key: 'amber', label: 'Amber' },
    { key: 'sage', label: 'Sage' },
  ] as const;

  const windowMaterialOptions = $derived.by(() => {
    const opts: Array<{ value: 'opaque' | 'blur' | 'mica' | 'liquid_glass'; label: string; title?: string }> = [
      { value: 'opaque', label: 'Opaque' },
    ];
    if (settingsView.windowMaterialPlatform === 'windows') {
      opts.push({
        value: 'blur',
        label: 'Acrylic',
        title: 'Windows translucent Acrylic frosted glass backdrop (falls back to Blur on older builds)',
      });
      if (settingsView.supportsMica) {
        opts.push({
          value: 'mica',
          label: 'Mica',
          title: 'Windows 11 Mica wallpaper-tinted translucent material',
        });
      }
    } else {
      opts.push({
        value: 'blur',
        label: 'Classic Blur',
        title: 'Classic macOS NSVisualEffectView frosted blur',
      });
      if (settingsView.supportsLiquidGlass) {
        opts.push({
          value: 'liquid_glass',
          label: 'Liquid Glass',
          title: 'macOS 26+ NSGlassEffectView Liquid Glass',
        });
      }
    }
    return opts;
  });
  // These two entry points share one scrolling page. Keep a single live
  // region and retry action beside the switch the user actually operated.
  let encryptionOrigin = $state("cache");
  const conversion = $derived(previewConversion());
  const conversionBusy = $derived(Boolean(conversion && isLiveTask(conversion)));
  const savingEncryption = $derived(settingsView.cacheBusyId === 'encrypt_image_caches');
  const cacheLocked = $derived(settingsView.cacheBusyId !== null || conversionBusy);
  const encryptionLocked = $derived(cacheLocked || !tasksView.loaded || Boolean(tasksView.refreshError));
</script>

{#snippet cacheEncryption(place: string)}
  {#if settingsView.cacheOverview}
    {@const enabled = settingsView.cacheOverview.preferences.encrypt_image_caches}
    {@const retry = conversion && previewInterrupted(conversion, enabled)}
    <div class="settings-toggle-stack">
      <SwitchRow
        id={'st-' + place + '-encrypt-images'}
        variant="row"
        title="Encrypt preview cache"
        subtitle={place === 'cache' ? 'Protect saved thumbnails, storyboards, analysis frames and 480p preview clips on this device.' : undefined}
        checked={enabled}
        disabled={encryptionLocked}
        deferChange
        onchange={(enabled) => {
          encryptionOrigin = place;
          emit('ms-settings-cache-toggle', { id: 'encrypt_image_caches', enabled });
        }}
      />
      {#if place === encryptionOrigin}
        {#if savingEncryption}
          <div role="status" class="check-sub">Saving preview setting…</div>
        {:else if tasksView.refreshError || !tasksView.loaded}
          <div role="status" class="check-sub">{tasksView.refreshError || 'Checking preview cache…'}</div>
        {:else if conversionBusy && conversion}
          <div role="status" class="check-sub tabular-nums">{previewStatus(conversion)}</div>
        {:else if settingsView.encryptionError || retry}
          <div role="alert" class="check-sub" style="color:var(--err);overflow-wrap:anywhere">
            {settingsView.encryptionError || (conversion ? previewStatus(conversion) : '')}
            {#if retry}
              <button type="button" class="btn btn-ghost btn-sm" disabled={encryptionLocked}
                onclick={() => emit('ms-settings-cache-toggle', { id: 'encrypt_image_caches', enabled, retry: true })}>Retry</button>
            {/if}
          </div>
        {/if}
      {/if}
    </div>
  {:else if place === 'privacy'}
    <div class="settings-empty-inline">{settingsView.cacheLoading ? 'Loading preview settings…' : 'Preview settings unavailable. Refresh Cache Management to try again.'}</div>
  {/if}
{/snippet}

<div class="settings-nav-sticky" bind:this={rootAnchorEl} role="region" aria-label="Settings navigation and search">
  <nav class="settings-jump-strip" aria-label="Settings sections">
    {#each baseSections as sec (sec.id)}
      {@const matched = isSectionVisible(sec.id)}
      {@const isCurrent = matched && activeSectionId === sec.id}
      <button
        type="button"
        class="settings-jump-pill"
        class:active={isCurrent}
        class:dimmed={Boolean(normalizedQuery) && !matched}
        aria-current={isCurrent ? 'location' : undefined}
        title={Boolean(normalizedQuery) && !matched ? `Clear search and jump to ${sec.title}` : `Jump to ${sec.title}`}
        onclick={() => void jumpToSection(sec.id)}
      >
        <span>{sec.shortLabel}</span>
        {#if sec.id === 'updates' && update?.update_available}
          <span class="settings-jump-dot" aria-label="Update available"></span>
        {:else if sec.id === 'ocr' && settingsView.ocr.length > 0}
          <span class="settings-jump-badge tabular-nums">{settingsView.ocr.length}</span>
        {/if}
      </button>
    {/each}
  </nav>
  <div class="settings-topbar-right">
    <div class="settings-search-wrap">
      <svg class="settings-search-icon" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
        <circle cx="11" cy="11" r="8" />
        <line x1="21" y1="21" x2="16.65" y2="16.65" />
      </svg>
      <input
        bind:this={searchInputEl}
        bind:value={searchQuery}
        id="settings-search-input"
        type="search"
        class="settings-search-input"
        placeholder="Search settings…"
        aria-label="Search settings"
        autocomplete="off"
        spellcheck="false"
        onkeydown={onSearchKeydown}
      />
      {#if normalizedQuery}
        <span class="settings-search-count tabular-nums" aria-live="polite">
          {visibleCount}/{totalSectionCount}
        </span>
        <button
          type="button"
          class="btn btn-ghost btn-sm settings-search-clear"
          onclick={clearSearch}
        >Clear</button>
      {:else}
        <kbd class="settings-search-kbd" aria-hidden="true">/</kbd>
      {/if}
    </div>
    <button
      type="button"
      class="btn btn-sm btn-secondary settings-back-btn"
      title="Back to Resource Tabs"
      onclick={() => emit('ms-settings-back')}
    >← Back</button>
  </div>
</div>

{#if normalizedQuery && visibleCount === 0}
  <div class="card-panel settings-card settings-no-matches" role="status">
    <div class="settings-no-matches-title">No settings matching &ldquo;{searchQuery.trim()}&rdquo;</div>
    <div class="muted settings-card-sub">Try terms like theme, transparency, trash, updates, FFmpeg, ArcFace, cache, Ollama, or OCR.</div>
    <button type="button" class="btn btn-secondary btn-sm" style="margin-top:10px;" onclick={clearSearch}>Clear search</button>
  </div>
{/if}

{#if settingsView.isDevBuild}
  <div
    class="card-panel settings-card settings-sandbox-card settings-section-anchor"
    class:sandbox-on={settingsView.devSandboxEnabled}
    class:sandbox-off={!settingsView.devSandboxEnabled}
    data-settings-section="sandbox"
    hidden={!isSectionVisible('sandbox')}
    {@attach bindSection('sandbox')}
  >
    <SwitchRow
      variant="row"
      id="st-dev-sandbox-mode"
      subtitle="When enabled, blocks external local file & folder access in this dev build (isolated dev DB). Turn off to load real local media into the dev DB."
      checked={settingsView.devSandboxEnabled}
      onchange={(enabled) => emit('ms-settings-dev-sandbox', { enabled })}
    >
      {#snippet titleContent()}
        <div class="inline-row" style="gap:6px;">
          <label for="st-dev-sandbox-mode" class="settings-card-title" style="cursor: default;">Sandbox Mode</label>
          <span class="badge" class:badge-active={settingsView.devSandboxEnabled} class:badge-warn={!settingsView.devSandboxEnabled}>Dev Only</span>
        </div>
      {/snippet}
    </SwitchRow>
  </div>
{/if}

<div
  class="card-panel settings-card settings-section-anchor"
  data-settings-section="appearance"
  hidden={!isSectionVisible('appearance')}
  {@attach bindSection('appearance')}
>
  <div class="settings-card-intro">
    <div class="settings-card-title-row">
      <h2 class="settings-card-title">Appearance &amp; Theme</h2>
      {#if normalizedQuery && sectionMatches.appearance?.hint}
        <span class="settings-match-hint">Matched: {sectionMatches.appearance.hint}</span>
      {/if}
    </div>
    <div class="muted settings-card-sub">Choose light, dark, or high contrast mode, accent palette, and window transparency.</div>
  </div>
  <div class="settings-appearance-row">
    <div class="field-block settings-field">
      <span class="field-label">Theme Mode</span>
      <SegmentedControl
        className="settings-seg"
        ariaLabel="Theme Mode"
        value={settingsView.theme}
        options={[
          { value: 'auto', label: 'Auto' },
          { value: 'dark', label: 'Dark' },
          { value: 'light', label: 'Light' },
          { value: 'high-contrast', label: 'High Contrast' },
        ]}
        onchange={(theme) => emit('ms-settings-theme', { theme })}
      >
        {#snippet content(opt)}
          {#if opt.value === 'auto'}
            <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="9"/><path d="M12 3v18"/><path d="M12 3a9 9 0 0 0 0 18Z" fill="currentColor" stroke="none" opacity="0.28"/></svg>
          {:else if opt.value === 'dark'}
            <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9Z"/></svg>
          {:else if opt.value === 'light'}
            <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M6.34 17.66l-1.41 1.41M19.07 4.93l-1.41 1.41"/></svg>
          {:else}
            <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="9"/><path d="M12 3v18"/><path d="M12 3a9 9 0 0 1 0 18Z" fill="currentColor"/></svg>
          {/if}
          <span>{opt.label}</span>
        {/snippet}
      </SegmentedControl>
    </div>
    <div class="field-block settings-field">
      <span class="field-label">Accent Color</span>
      <div class="inline-row" style="gap:8px;flex-wrap:wrap;align-items:center;">
        <SegmentedControl
          className="settings-seg"
          ariaLabel="Accent Palette"
          value={settingsView.accent}
          options={accentOptions.map((option) => ({ value: option.key, label: option.label }))}
          onchange={(accent) => emit('ms-settings-accent', { accent })}
        >
          {#snippet content(opt)}
            <span class="accent-dot" data-accent-pick={opt.value}></span><span>{opt.label}</span>
          {/snippet}
        </SegmentedControl>
        <div class="mode-switcher settings-seg" role="group" aria-label="Custom Accent Swatches">
          {#each swatches as hex (hex)}
            <button type="button" class="settings-swatch-btn" class:active={settingsView.accent === 'custom' && settingsView.customHex === hex} aria-pressed={settingsView.accent === 'custom' && settingsView.customHex === hex} aria-label={`Use ${hex} accent`} title={`Use ${hex}`} onclick={() => emit('ms-settings-accent', { accent: 'custom', hex })}>
              <span class="settings-swatch-fill" style={`background:${hex};`}></span>
            </button>
          {/each}
          <label class="settings-color-picker-pill" class:active={settingsView.accent === 'custom'} title="Pick any custom accent color">
            <input type="color" value={settingsView.customHex} aria-label="Custom accent color" oninput={(event) => emit('ms-settings-accent', { accent: 'custom', hex: event.currentTarget.value })} />
            <span class="mono">{settingsView.effectiveAccentHex}</span>
          </label>
        </div>
      </div>
    </div>
  </div>

  <div class="field-block settings-field">
    <span class="field-label">Interface Font</span>
    <div class="inline-row" style="flex-wrap:wrap;gap:12px;align-items:center;">
      <SegmentedControl
        className="settings-seg"
        ariaLabel="Interface Font"
        options={interfaceFonts}
        value={settingsView.interfaceFont}
        onchange={(font) => emit('ms-settings-interface-font', { font })}
      />
      {#if interfaceFonts.length > 2}
        <span class="muted">Missing fonts use Inter.</span>
      {/if}
    </div>
  </div>

  {#if settingsView.supportsBlur || settingsView.supportsLiquidGlass || settingsView.supportsMica}
    <div class="settings-backdrop-section">
      <div class="settings-appearance-row" style="margin-top:0;">
        <div class="field-block settings-field">
          <span class="field-label">Window Material ({settingsView.windowMaterialPlatform === 'windows' ? 'Windows' : 'macOS'})</span>
          <SegmentedControl
            className="settings-seg"
            ariaLabel="Window Material"
            options={windowMaterialOptions}
            value={settingsView.windowMaterial}
            onchange={(mode) => emit('ms-settings-window-material', { mode })}
          />
        </div>

        {#if settingsView.windowMaterial === 'liquid_glass'}
          <div class="field-block settings-field">
            <span class="field-label">Glass Style</span>
            <SegmentedControl
              className="settings-seg"
              ariaLabel="Liquid Glass Style"
              options={[
                { value: 'regular', label: 'Regular' },
                { value: 'clear', label: 'Clear' },
              ]}
              value={settingsView.windowGlassStyle}
              onchange={(style) => emit('ms-settings-glass-style', { style })}
            />
          </div>
        {/if}
      </div>

      {#if settingsView.windowMaterial !== 'opaque'}
        <div class="settings-sliders-grid">
          <Slider
            className="settings-slider-field"
            label="Title Bar Transparency"
            valueDisplay={`${settingsView.titlebarTransparency}%`}
            ariaLabel="Title bar transparency percentage"
            scale="linear"
            min={0}
            max={100}
            step={1}
            value={settingsView.titlebarTransparency}
            presets={[{ label: '40%', value: 40 }, { label: '60%', value: 60 }, { label: '80%', value: 80 }, { label: '100%', value: 100 }]}
            oninput={(val) => emit('ms-settings-transparency', { titlebarTransparency: val })}
          />
          <Slider
            className="settings-slider-field"
            label="Background Transparency"
            valueDisplay={`${settingsView.bgTransparency}%`}
            ariaLabel="Background transparency percentage"
            scale="linear"
            min={0}
            max={100}
            step={1}
            value={settingsView.bgTransparency}
            presets={[{ label: '40%', value: 40 }, { label: '60%', value: 60 }, { label: '80%', value: 80 }, { label: '100%', value: 100 }]}
            oninput={(val) => emit('ms-settings-transparency', { bgTransparency: val })}
          />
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
    <SwitchRow
      title="Show inline preview"
      subtitle="Embedded side-panel preview and background thumbnail warming"
      checked={settingsView.showInlinePreview}
      onchange={(enabled) => emit('ms-settings-show-inline-preview', { enabled })}
    />
    <SwitchRow
      id="st-auto-retry-interrupted"
      title="Auto-retry interrupted queue items"
      subtitle={!settingsView.recoveryLoaded ? 'Waiting for saved recovery settings' : settingsView.recoverySaving ? 'Saving queue recovery settings…' : 'Move interrupted tasks back to Ready after app restart'}
      disabled={!settingsView.recoveryLoaded}
      checked={settingsView.autoRetryInterrupted}
      onchange={(enabled) => emit('ms-settings-queue-recovery', { autoRetryInterrupted: enabled, autoResumeQueue: settingsView.autoResumeQueue })}
    />
    <SwitchRow
      id="st-auto-resume-queue"
      title="Auto-resume queue on launch"
      subtitle={settingsView.recoveryLoaded ? 'Automatically continue running/waiting queues on startup' : 'Waiting for saved recovery settings'}
      disabled={!settingsView.recoveryLoaded}
      checked={settingsView.autoResumeQueue}
      onchange={(enabled) => emit('ms-settings-queue-recovery', { autoRetryInterrupted: settingsView.autoRetryInterrupted, autoResumeQueue: enabled })}
    />
    {#if settingsView.recoveryError}
      <div role="alert" class="check-sub" style="color:var(--err)">{settingsView.recoveryError}</div>
    {/if}
    <SwitchRow
      id="st-confirm-replace-original"
      title="Confirm before replacing original"
      subtitle={settingsView.confirmReplaceOriginal && settingsView.confirmReplaceOriginalSessionMuted
        ? 'Muted for this session — toggle on to re-enable immediately'
        : 'Ask before replacing an original video with a completed output'}
      checked={settingsView.confirmReplaceOriginal && !settingsView.confirmReplaceOriginalSessionMuted}
      onchange={(enabled) => emit('ms-settings-confirm-replace-original', { enabled, sessionMuted: false })}
    />
    <SwitchRow
      id="st-confirm-replace-larger"
      title="Confirm replace when output is larger"
      subtitle={settingsView.confirmReplaceLarger && settingsView.confirmReplaceLargerSessionMuted
        ? 'Muted for this session — toggle on to re-enable immediately'
        : 'Ask before replacing an original video with a larger encoded output'}
      checked={settingsView.confirmReplaceLarger && !settingsView.confirmReplaceLargerSessionMuted}
      onchange={(enabled) => emit('ms-settings-confirm-replace-larger', { enabled, sessionMuted: false })}
    />
    <SwitchRow
      id="st-replace-permanent-delete"
      title="Permanently delete original on replace"
      subtitle="When off, moves originals to OS Trash on supported volumes. On a verified share without Trash, a separate setting controls whether Replace asks again."
      checked={settingsView.replaceOriginalPermanentDelete}
      onchange={(enabled) => emit('ms-settings-replace-permanent-delete', { enabled })}
    />
    <SwitchRow
      id="st-quit-on-close-when-idle"
      title="Exit app when closing window (when idle)"
      subtitle="Quit Media Shack when clicking the window close button if no job is actively running. When off, closing the window keeps the app in the Dock."
      checked={settingsView.quitOnCloseWhenIdle}
      onchange={(enabled) => emit('ms-settings-quit-on-close-when-idle', { enabled })}
    />
    <button type="button" class="btn btn-sm btn-secondary"
      onclick={() => emit("ms-settings-reset-permanent-replace", {})}>
      Reset permanent replacement confirmations
    </button>
  </div>
  <div class="hairline-h settings-divider"></div>
  <div class="inline-row" style="justify-content:space-between;gap:12px;flex-wrap:wrap;align-items:center;">
    <div class="min-w-0">
      <div class="check-title">Table Font Size</div>
      <div class="check-sub">Adjust text size for queue, explore, and library tables (default 11px)</div>
    </div>
    <SegmentedControl
      variant="grid"
      className="seg-group"
      ariaLabel="Table Font Size"
      options={[10, 11, 12, 13, 14].map((sz) => ({ value: String(sz), label: `${sz}px` }))}
      value={String(settingsView.tableFontSize)}
      onchange={(v) => emit('ms-settings-table-font-size', { size: Number(v) })}
    />
  </div>
</div>

<div
  class="card-panel settings-card settings-section-anchor"
  data-settings-section="status-bar"
  hidden={!isSectionVisible('status-bar')}
  {@attach bindSection('status-bar')}
>
  <div class="settings-card-intro">
    <div class="settings-card-title-row">
      <h2 class="settings-card-title">Bottom Status Bar</h2>
      {#if normalizedQuery && sectionMatches['status-bar']?.hint}
        <span class="settings-match-hint">Matched: {sectionMatches['status-bar'].hint}</span>
      {/if}
    </div>
    <div class="muted settings-card-sub">Configure footer visibility and live telemetry readouts.</div>
  </div>
  <div class="settings-toggles-grid">
    <SwitchRow
      title="Show bottom status bar"
      subtitle="Power, background progress, scheduler, and FFmpeg status"
      checked={settingsView.showStatusBar}
      onchange={(enabled) => emit('ms-settings-show-status-bar', { enabled })}
    />
    <SwitchRow
      title="Show live CPU usage"
      subtitle="Display whole-system CPU utilization (%) in the bottom status bar"
      checked={settingsView.showCpuUsage}
      onchange={(enabled) => emit('ms-settings-show-cpu-usage', { enabled })}
    />
  </div>
</div>

<div
  class="card-panel settings-card settings-section-anchor"
  data-settings-section="updates"
  hidden={!isSectionVisible('updates')}
  {@attach bindSection('updates')}
>
  <div class="inline-row" style="justify-content:space-between;gap:12px;flex-wrap:wrap;align-items:flex-start;">
    <div style="min-width:0;">
      <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
        <h2 class="settings-card-title">Software Updates</h2>
        {#if normalizedQuery && sectionMatches.updates?.hint}
          <span class="settings-match-hint">Matched: {sectionMatches.updates.hint}</span>
        {/if}
        {#if !settingsView.updateChecking && !settingsView.updateError}
          {#if settingsView.updateStatusMessage}
            <span class="badge badge-ok">{settingsView.updateStatusMessage}</span>
          {:else if update?.update_available}
            <span class="badge badge-ok">{update.tag_name} available</span>
          {:else if update}
            <span class="badge badge-ok">Up to date</span>
          {/if}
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
        <button class="btn btn-primary btn-sm" type="button" disabled={settingsView.updateDownloading || settingsView.updateChecking} onclick={() => emit('ms-settings-download-update', { autoInstall: true })}>
          {#if settingsView.updateDownloading}
            {progress?.status === 'waiting_for_queue' ? 'Waiting for jobs…' : progress?.status === 'installing' ? 'Restarting…' : progress?.status === 'preparing' ? 'Preparing…' : percent != null ? `Updating ${Math.round(percent)}%` : 'Updating…'}
          {:else}Update &amp; Restart{/if}
        </button>
      {/if}
      <button
        class="btn btn-secondary btn-sm"
        type="button"
        disabled={settingsView.updateChecking || settingsView.updateDownloading}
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
          <DropdownMenu open={updateMenuOpen} align="right" ariaLabel="More update options" className="update-more-menu">
            {#if canDownload && !settingsView.updateDownloading}<button class="update-more-item" type="button" role="menuitem" onclick={() => { updateMenuOpen = false; emit('ms-settings-download-update', { autoInstall: false }); }}>Open Installer</button>{/if}
            {#if settingsView.updateDownloadedPath}<button class="update-more-item" type="button" role="menuitem" onclick={() => { updateMenuOpen = false; emit('ms-settings-reveal-update'); }}>Reveal Installer</button>{/if}
          </DropdownMenu>
        </div>
      {/if}
    </div>
  </div>

  {#if settingsView.updateError}
    <div role="alert" style="color:var(--err);font-size:12px;margin-top:8px;">{settingsView.updateError}</div>
  {/if}
  {#if settingsView.updateDownloading && progress}
    <div style="margin-top:10px;">
      <div class="muted" style="font-size:12px;">
        {#if progress.status === 'waiting_for_queue'}Running jobs will finish. Waiting jobs will continue after Media Shack restarts.
        {:else if progress.status === 'preparing'}Preparing update package for {update?.asset_name ?? ''}…
        {:else if progress.status === 'installing'}Applying update and restarting Media Shack…
        {:else}Downloading {update?.asset_name ?? ''}: {formatBytes(progress.downloaded_bytes)}{#if progress.total_bytes} / {formatBytes(progress.total_bytes)}{/if}{#if percent != null} ({percent.toFixed(0)}%){/if}{/if}
      </div>
      {#if progress.status === 'waiting_for_queue'}
        <button type="button" class="btn btn-secondary btn-sm" onclick={() => emit('ms-settings-cancel-update')}>Cancel Update</button>
      {/if}
      <ProgressBar
        pct={percent ?? 35}
        indeterminate={percent == null}
        height={6}
        ariaLabel="Software update download progress"
        className="update-progress-track"
      />
    </div>
  {/if}
  {#if settingsView.updateDownloadedPath && !settingsView.updateDownloading}
    <div class="muted" style="font-size:12px;margin-top:8px;">Saved to <span class="mono">{settingsView.updateDownloadedPath}</span></div>
  {/if}
  {#if update?.update_available && ((update.update_notes?.length ?? 0) > 0 || update.release_notes)}
    <div class="update-release-notes">
      <div class="update-notes-heading">What&apos;s Changed</div>
      {#if update.update_notes && update.update_notes.length > 0}
        <ul class="update-notes-list">
          {#each update.update_notes as note}
            <li>{note}</li>
          {/each}
        </ul>
      {:else}
        <div class="update-notes-fallback">{update.release_notes}</div>
      {/if}
    </div>
  {/if}

  <div class="hairline-h settings-divider"></div>
  <SwitchRow
    variant="row"
    title="Check for updates on launch"
    subtitle="Automatically check for new releases when Media Shack starts"
    checked={settingsView.autoUpdateCheck}
    onchange={(enabled) => emit('ms-settings-auto-update', { enabled })}
  />
</div>

<div
  class="card-panel settings-card settings-section-anchor"
  data-settings-section="tools"
  hidden={!isSectionVisible('tools')}
  {@attach bindSection('tools')}
>
  <div class="settings-card-head">
    <div class="min-w-0">
      <div class="settings-card-title-row">
        <h2 class="settings-card-title">Resource Downloader &amp; Local Intelligence</h2>
        {#if normalizedQuery && sectionMatches.tools?.hint}
          <span class="settings-match-hint">Matched: {sectionMatches.tools.hint}</span>
        {/if}
      </div>
      <div class="muted settings-card-sub">Download required FFmpeg/ffprobe binaries, optional CLI helpers (ExifTool, PAR2), and local AI ONNX models.</div>
    </div>
    <div class="inline-row" style="gap:6px;flex-wrap:wrap;">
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
  {#if settingsView.resourceDownloadError}
    <div role="alert" style="color:var(--err);font-size:12px;margin-bottom:8px;">{settingsView.resourceDownloadError}</div>
  {:else if settingsView.resourceDownloadMessage}
    <div role="status" class="muted" style="font-size:12px;margin-bottom:8px;color:var(--ok);">{settingsView.resourceDownloadMessage}</div>
  {/if}

  {#if settingsView.resourceCatalog}
    {@const ffmpegItem = settingsView.resourceCatalog.items.find((it) => it.required)}
    {@const otherItems = settingsView.resourceCatalog.items.filter((it) => !it.required)}
    <div class="inline-row" style="justify-content:space-between;gap:10px;flex-wrap:wrap;margin-bottom:10px;">
      <div class="min-w-0">
        <div class="inline-row" style="gap:6px;flex-wrap:wrap;align-items:center;">
          <span class="check-title">FFmpeg &amp; ffprobe Source</span>
          {#if ffmpegItem}
            <span class="badge" class:badge-ok={ffmpegItem.installed} style={!ffmpegItem.installed ? 'color:var(--err);border-color:var(--err);' : ''}>
              {ffmpegItem.installed ? 'Available' : 'Missing'}
            </span>
          {/if}
        </div>
        {#if ffmpegItem?.install_path}
          <div class="muted mono" style="font-size:11px;margin-top:2px;word-break:break-all;">{ffmpegItem.install_path}</div>
        {/if}
      </div>
      <div class="inline-row" style="gap:8px;flex-wrap:wrap;align-items:center;">
        <SegmentedControl
          className="settings-seg"
          ariaLabel="FFmpeg Source Mode"
          options={[
            { value: 'auto', label: 'System / Auto' },
            { value: 'managed', label: 'App-Managed' },
            { value: 'custom', label: 'Custom Path' },
          ]}
          value={settingsView.ffmpegSourceMode}
          onchange={(mode) => emit('ms-settings-ffmpeg-source', { mode: mode as 'auto' | 'managed' | 'custom' })}
        />
        {#if ffmpegItem && !ffmpegItem.installed && ffmpegItem.supported_on_platform}
          <button
            class="btn btn-primary btn-sm"
            type="button"
            disabled={settingsView.resourceDownloadingId !== null}
            onclick={() => emit('ms-settings-resource-download', { id: ffmpegItem.id, force: false })}
          >{settingsView.resourceDownloadingId === 'ffmpeg' ? 'Downloading…' : 'Download FFmpeg'}</button>
        {/if}
      </div>
    </div>

    <div style="margin-bottom:14px;">
      <button
        type="button"
        class="btn btn-secondary btn-sm"
        style="width:100%;justify-content:space-between;"
        aria-expanded={effectiveToolsAdvancedOpen}
        onclick={toggleToolsAdvanced}
      >
        <span>Advanced Tools, Reinstall &amp; Optional CLI ({otherItems.filter((i) => i.installed).length}/{otherItems.length} optional ready)</span>
        <span>{effectiveToolsAdvancedOpen ? '▴' : '▾'}</span>
      </button>

      {#if effectiveToolsAdvancedOpen}
        <div class="settings-status-list" style="margin-top:8px;">
          {#each settingsView.resourceCatalog.items as item (item.id)}
            {@const itemBusy = settingsView.resourceDownloadingId === item.id || (settingsView.resourceDownloadingId === 'all_missing' && !item.installed)}
            {@const itemProg = itemBusy && settingsView.resourceDownloadProgress?.kind === item.id ? settingsView.resourceDownloadProgress : (itemBusy && settingsView.resourceDownloadingId === 'all_missing' && settingsView.resourceDownloadProgress?.active ? settingsView.resourceDownloadProgress : null)}
            <div class="settings-status-row" style="align-items:flex-start;">
              <div class="min-w-0">
                <div class="inline-row" style="gap:6px;flex-wrap:wrap;align-items:center;">
                  <span class="check-title">{item.name}</span>
                  <span class="badge" class:badge-ok={item.installed}>
                    {item.installed ? 'Available' : item.required ? 'Missing' : 'Optional'}
                  </span>
                  <span class="muted mono" style="font-size:11px;">{item.size_hint} · {item.source_label}</span>
                </div>
                <div class="check-sub">{item.description}</div>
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
                {:else}
                  <button
                    class="btn btn-secondary btn-sm"
                    type="button"
                    disabled={settingsView.resourceDownloadingId !== null}
                    onclick={() => emit('ms-settings-resource-download', { id: item.id, force: item.installed })}
                  >{item.installed ? 'Reinstall' : 'Download'}</button>
                {/if}
              </div>
            </div>
          {/each}
        </div>
      {/if}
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
            <SegmentedControl
              className="settings-seg"
              ariaLabel="OCR Engine Method"
              options={[
                { value: 'rust_ai', label: 'AI (PP-OCRv6)' },
                { value: 'heuristic_only', label: 'Classical' },
              ]}
              value={ocrIsAi ? 'rust_ai' : 'heuristic_only'}
              onchange={(mode) => emit('ms-settings-ocr-mode', { mode })}
            />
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
            class:badge-ok={settingsView.ocrEngine.active_engine === 'rust_ai'}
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
            <SegmentedControl
              className="settings-seg"
              ariaLabel="Visual Tagging Method"
              options={[
                { value: 'rust_ai', label: 'AI (SigLIP 2)' },
                { value: 'fast_rust', label: 'Classical' },
              ]}
              value={visionIsAi ? 'rust_ai' : 'fast_rust'}
              onchange={(mode) => emit('ms-settings-vision-mode', { mode })}
            />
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
            <SegmentedControl
              className="settings-seg"
              ariaLabel="Face Grouping Method"
              options={[
                { value: 'ai', label: 'AI' },
                { value: 'classical', label: 'Classical' },
              ]}
              value={faceIsAi ? 'ai' : 'classical'}
              onchange={(v) => emit('ms-settings-face-mode', { mode: v === 'classical' ? 'classical' : (faceIsQuality ? 'ai_quality' : 'ai_fast') })}
            />
            {#if faceIsAi}
              <SegmentedControl
                className="settings-seg"
                ariaLabel="Face AI Model Tier"
                options={[
                  { value: 'ai_fast', label: 'Fast (YuNet + MobileFaceNet)', title: 'YuNet detector + MobileFaceNet 512-dim recognizer (~14 MB)' },
                  { value: 'ai_quality', label: 'Best Quality (YuNet + ArcFace)', title: 'YuNet detector + ArcFace ResNet-50 512-dim recognizer (~175 MB)' },
                ]}
                value={faceIsQuality ? 'ai_quality' : 'ai_fast'}
                onchange={(mode) => emit('ms-settings-face-mode', { mode })}
              />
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

<div
  class="card-panel settings-card settings-section-anchor"
  data-settings-section="cache"
  hidden={!isSectionVisible('cache')}
  {@attach bindSection('cache')}
>
  <div class="settings-card-head">
    <div class="min-w-0">
      <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
        <h2 class="settings-card-title">Cache Management</h2>
        {#if normalizedQuery && sectionMatches.cache?.hint}
          <span class="settings-match-hint">Matched: {sectionMatches.cache.hint}</span>
        {/if}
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
        disabled={cacheLocked || !settingsView.cacheOverview || (settingsView.cacheOverview.total_bytes === 0 && settingsView.cacheOverview.total_items === 0)}
        title={cacheLocked ? 'Wait for current cache operation to finish' : (!settingsView.cacheOverview || (settingsView.cacheOverview.total_bytes === 0 && settingsView.cacheOverview.total_items === 0)) ? 'All caches are already empty' : 'Clear all disk and database caches'}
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
              <label class="inline-row" style="gap:6px;cursor: default;" title={`Enable or disable caching for ${cat.label}`}>
                <span class="muted" style="font-size:11px;">{cat.enabled ? 'Cache' : 'Off'}</span>
                <input
                  type="checkbox"
                  class="switch-chk"
                  checked={cat.enabled}
                  disabled={cacheLocked}
                  onchange={(event) => emit('ms-settings-cache-toggle', { id: cat.id as keyof SettingsCachePreferences, enabled: event.currentTarget.checked })}
                />
              </label>
            {/if}
            <button
              class="btn btn-ghost btn-sm settings-cache-del-btn"
              type="button"
              disabled={isEmpty || cacheLocked}
              title={isBusy ? 'Clearing cache…' : cacheLocked ? 'Wait for the preview cache to finish' : isEmpty ? `${cat.label} is already empty` : `Clear ${cat.label}`}
              onclick={() => emit('ms-settings-cache-clear', { id: cat.id, label: cat.label })}
            >{isBusy ? 'Clearing…' : isEmpty ? 'Empty' : 'Delete'}</button>
          </div>
        </div>
      {/each}
    </div>
    <div class="hairline-h settings-divider"></div>
    {@render cacheEncryption("cache")}
  {:else}
    <div class="settings-empty-inline">{settingsView.cacheLoading ? 'Loading cache statistics…' : 'Cache statistics unavailable. Refresh to retry.'}</div>
  {/if}
</div>

<div
  class="card-panel settings-card settings-section-anchor"
  data-settings-section="privacy"
  hidden={!isSectionVisible('privacy')}
  {@attach bindSection('privacy')}
>
  <div class="settings-card-intro">
    <div class="settings-card-title-row">
      <h2 class="settings-card-title">Privacy &amp; Optional Intelligence</h2>
      {#if normalizedQuery && sectionMatches.privacy?.hint}
        <span class="settings-match-hint">Matched: {sectionMatches.privacy.hint}</span>
      {/if}
    </div>
    <div class="muted settings-card-sub">All processing stays on your device unless you configure a remote API endpoint.</div>
  </div>

  {@render cacheEncryption("privacy")}
  <div class="settings-toggle-stack">
    <div class="settings-toggles-grid">
      <SwitchRow
        title="Anonymous Face Grouping"
        subtitle="Opt-in local face clustering in Organize → People"
        checked={settingsView.facesEnabled}
        onchange={(enabled) => emit('ms-settings-faces-enabled', { enabled })}
      />

      <SwitchRow
        title="Local LLM Assistant"
        subtitle={!settingsView.llmLoaded ? 'Waiting for saved assistant settings' : 'Connect Ollama, LM Studio, or OpenAI-compat server'}
        checked={settingsView.llm.enabled}
        disabled={!settingsView.llmLoaded}
        onchange={(enabled) => emit('ms-settings-toggle-llm', { enabled })}
      />
    </div>

    {#if settingsView.llmError}
      <div role="alert" class="check-sub" style="color:var(--err);overflow-wrap:anywhere">{settingsView.llmError}</div>
    {:else if settingsView.llmSaving && !settingsView.llm.enabled}
      <div role="status" class="check-sub">Turning off the assistant…</div>
    {/if}
    {#if settingsView.llm.enabled}
      <div class="settings-subpanel">
        <div class="settings-llm-grid">
          <div class="field-block">
            <span class="field-label">Provider</span>
            <SegmentedControl
              className="settings-seg"
              ariaLabel="LLM provider"
              options={[
                { value: 'ollama', label: 'Ollama' },
                { value: 'lm_studio', label: 'LM Studio' },
                { value: 'openai_compat', label: 'OpenAI-Compat' },
              ]}
              value={settingsView.llm.provider}
              onchange={(provider) => {
                settingsView.llm.provider = provider;
                if (provider === 'ollama') settingsView.llm.endpoint_url = 'http://localhost:11434';
                else if (provider === 'lm_studio') settingsView.llm.endpoint_url = 'http://localhost:1234/v1';
                else if (provider === 'openai_compat') settingsView.llm.endpoint_url = 'https://api.openai.com/v1';
              }}
            />
          </div>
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

<div
  class="card-panel settings-card settings-section-anchor"
  data-settings-section="ocr"
  hidden={!isSectionVisible('ocr')}
  {@attach bindSection('ocr')}
>
  <div class="settings-card-head">
    <div class="min-w-0">
      <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
        <h2 class="settings-card-title">OCR &amp; Watermark Review Queue</h2>
        <span class="badge" class:badge-active={settingsView.ocr.length > 0}>{settingsView.ocr.length} pending</span>
        {#if normalizedQuery && sectionMatches.ocr?.hint}
          <span class="settings-match-hint">Matched: {sectionMatches.ocr.hint}</span>
        {/if}
      </div>
      <div class="muted settings-card-sub">Map watermark aliases to canonical creators and approve detected tags.</div>
    </div>
    <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
      <span class="badge">{settingsView.aliasCount} {settingsView.aliasCount === 1 ? 'alias' : 'aliases'}</span>
      <span class="muted tabular-nums" aria-live="polite">{settingsView.ocrReviewProgress || `${creatorCount} suggested`}</span>
      <button class="btn btn-primary btn-sm" type="button" disabled={settingsView.ocrReviewBusy || creatorCount === 0}
        title={settingsView.ocrReviewBusy ? 'Updating OCR review…' : creatorCount ? `Approve ${creatorCount} creator suggestions across all pages` : 'No pending creator suggestions'}
        onclick={() => emit('ms-settings-ocr-approve-all')}>Approve All Creator Tags</button>
      {#if settingsView.ocrReviewStoppable}
        <button class="btn btn-ghost btn-sm" type="button" title="Stop after the current batch"
          onclick={() => emit('ms-settings-ocr-stop')}>Stop</button>
      {:else}
        <button class="btn btn-ghost btn-sm" type="button" disabled={settingsView.ocrReviewBusy}
          onclick={() => emit('ms-settings-ocr-refresh')}>{settingsView.ocrReviewError ? 'Retry OCR review' : 'Refresh OCR review'}</button>
      {/if}
    </div>
  </div>

  <div class="settings-alias-bar">
    <input id="settings-alias-from" aria-label="OCR alias" class="full-input" type="text" placeholder="OCR alias (e.g. @user_old)" bind:value={aliasFrom} />
    <span class="settings-alias-arrow" aria-hidden="true">→</span>
    <input id="settings-alias-to" aria-label="Canonical creator" class="full-input" type="text" placeholder="Canonical creator (e.g. UserName)" bind:value={aliasTo} />
    <button class="btn btn-secondary btn-sm" type="button" disabled={settingsView.aliasSaving} title={settingsView.aliasSaving ? 'Saving alias…' : 'Save OCR creator alias'} onclick={() => {
      const alias = aliasFrom.trim();
      const canonical = aliasTo.trim();
      emit('ms-settings-add-alias', { alias, canonical, saved: () => {
        // Do not clear a new draft typed while the previous save was pending.
        if (aliasFrom.trim() === alias && aliasTo.trim() === canonical) {
          aliasFrom = '';
          aliasTo = '';
        }
      } });
    }}>{settingsView.aliasSaving ? 'Saving…' : 'Save Alias'}</button>
  </div>

  {#if settingsView.ocrReviewError}
    <div class="settings-empty-inline" role="alert">{settingsView.ocrReviewError}</div>
  {/if}
  {#if settingsView.ocr.length === 0}
    <div class="settings-empty-inline">
      {settingsView.ocrReviewError ? '' : 'No pending OCR or watermark detections to review.'}
    </div>
  {:else}
    <ReviewPages label="OCR detections" items={settingsView.ocr}>
      {#snippet children(rows)}
        <div class="settings-table-wrap">
          <table class="table-simple">
            <thead><tr><th>Text (Normalized)</th><th>Class</th><th>Conf / Freq</th><th>Suggested Tag</th><th style="text-align:right;">Review</th></tr></thead>
            <tbody>
              {#each rows as detection (detection.id)}
                <tr>
                  <td class="mono" title={detection.path}>{detection.normalized_text}
                    <div class="muted" style="font-size:11px;overflow-wrap:anywhere">{detection.path.split(/[\\/]/).pop()}</div>
                  </td>
                  <td><span class="badge">{detection.classification}</span></td>
                  <td class="tabular-nums">{(detection.confidence * 100).toFixed(0)}% · {detection.frequency}×</td>
                  <td>{detection.suggested_creator_tag ?? '—'}</td>
                  <td style="text-align:right;white-space:nowrap;">
                    <button class="btn btn-secondary btn-sm" type="button" disabled={settingsView.ocrReviewBusy} title={detection.suggested_creator_tag ? `Apply ${detection.suggested_creator_tag}` : 'Approve detected text'} onclick={() => emit('ms-settings-ocr-review', { id: detection.id, approve: true })}>{detection.suggested_creator_tag ? 'Approve' : 'Approve Text'}</button>
                    <button class="btn btn-ghost btn-sm" type="button" disabled={settingsView.ocrReviewBusy} onclick={() => emit('ms-settings-ocr-review', { id: detection.id, approve: false })}>Reject</button>
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/snippet}
    </ReviewPages>
  {/if}
</div>

<style>
  .settings-nav-sticky {
    position: sticky;
    top: 0;
    z-index: 8;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 8px 16px;
    margin: 0 0 2px;
    min-height: 46px;
    width: 100%;
    border-radius: 0;
    border-bottom: 1px solid var(--border);
    background: color-mix(in srgb, var(--surface) 94%, transparent);
    backdrop-filter: blur(12px);
    -webkit-backdrop-filter: blur(12px);
  }

  .settings-nav-sticky .settings-jump-strip {
    flex: 1;
    min-width: 0;
    flex-wrap: nowrap;
    overflow-x: auto;
    scrollbar-width: none;
  }

  .settings-topbar-right {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-shrink: 0;
  }

  .settings-back-btn {
    white-space: nowrap;
    height: 30px;
    flex-shrink: 0;
  }

  :global(:root[data-theme="high-contrast"]) .settings-nav-sticky {
    background: var(--surface);
    border-color: var(--border-strong);
    backdrop-filter: none;
    -webkit-backdrop-filter: none;
  }

  .settings-search-wrap {
    width: 220px;
    max-width: 30vw;
    min-width: 140px;
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 0 9px;
    height: 30px;
    border-radius: 8px;
    border: 1px solid var(--border);
    background: var(--surface-2);
    transition: border-color var(--motion-press, 150ms) var(--motion-ease, cubic-bezier(0.22, 1, 0.36, 1));
  }

  .settings-search-wrap:focus-within {
    border-color: var(--accent-solid, var(--accent));
    box-shadow: 0 0 0 2px color-mix(in srgb, var(--accent-solid, var(--accent)) 18%, transparent);
  }

  .settings-search-icon {
    color: var(--muted, var(--text-muted));
    flex-shrink: 0;
  }

  .settings-search-input {
    flex: 1;
    min-width: 0;
    height: 100%;
    padding: 0;
    border: none;
    background: transparent;
    color: var(--text);
    font-size: 13px;
    box-shadow: none;
    outline: none;
  }

  .settings-search-input:focus,
  .settings-search-input:focus-visible {
    border: none;
    box-shadow: none;
    outline: none;
  }

  .settings-search-input::placeholder {
    color: var(--muted, var(--text-muted));
  }

  .settings-search-input::-webkit-search-cancel-button {
    display: none;
  }

  .settings-search-count {
    font-size: 11px;
    font-weight: 500;
    color: var(--muted, var(--text-muted));
    white-space: nowrap;
    flex-shrink: 0;
  }

  .settings-search-clear {
    height: 22px;
    padding: 0 7px;
    font-size: 11px;
    flex-shrink: 0;
  }

  .settings-search-kbd {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 18px;
    height: 18px;
    padding: 0 5px;
    border-radius: 4px;
    border: 1px solid var(--border);
    background: var(--surface);
    color: var(--muted, var(--text-muted));
    font-family: var(--mono);
    font-size: 10px;
    line-height: 1;
    flex-shrink: 0;
  }

  .settings-jump-strip {
    display: flex;
    align-items: center;
    gap: 4px;
    flex-wrap: wrap;
  }

  .settings-jump-pill {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 24px;
    padding: 0 9px;
    border-radius: 999px;
    border: 1px solid transparent;
    background: transparent;
    color: var(--muted, var(--text-muted));
    font-size: 11.5px;
    font-weight: 500;
    cursor: default;
    transition:
      background-color var(--motion-press, 150ms) var(--motion-ease, cubic-bezier(0.22, 1, 0.36, 1)),
      color var(--motion-press, 150ms) var(--motion-ease, cubic-bezier(0.22, 1, 0.36, 1)),
      border-color var(--motion-press, 150ms) var(--motion-ease, cubic-bezier(0.22, 1, 0.36, 1)),
      opacity var(--motion-press, 150ms) var(--motion-ease, cubic-bezier(0.22, 1, 0.36, 1));
  }

  .settings-jump-pill:hover {
    color: var(--text);
    background: color-mix(in srgb, var(--text) 8%, transparent);
  }

  .settings-jump-pill.active {
    color: var(--text);
    background: color-mix(in srgb, var(--text) 10%, transparent);
    border-color: var(--border);
    font-weight: 600;
  }

  :global(:root[data-theme="high-contrast"]) .settings-jump-pill.active {
    background: var(--accent-solid, var(--accent));
    color: var(--accent-solid-text, var(--accent-fg));
    border-color: var(--accent-solid, var(--accent));
  }

  .settings-jump-pill.dimmed {
    opacity: 0.42;
  }

  .settings-jump-pill.dimmed:hover {
    opacity: 0.9;
  }

  .settings-jump-dot {
    width: 6px;
    height: 6px;
    border-radius: 999px;
    background: var(--ok);
    flex-shrink: 0;
  }

  .settings-jump-badge {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 16px;
    height: 15px;
    padding: 0 4px;
    border-radius: 999px;
    background: color-mix(in srgb, var(--text) 12%, transparent);
    color: var(--text);
    font-size: 10px;
    font-weight: 600;
    line-height: 1;
  }

  .settings-section-anchor {
    scroll-margin-top: 58px;
  }

  .settings-section-anchor[hidden] {
    display: none !important;
  }

  .settings-card-title-row {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }

  .settings-match-hint {
    display: inline-flex;
    align-items: center;
    padding: 1px 7px;
    border-radius: 999px;
    background: color-mix(in srgb, var(--accent-solid, var(--accent)) 11%, transparent);
    color: var(--muted, var(--text-muted));
    font-size: 11px;
    font-weight: 500;
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .settings-no-matches {
    display: flex;
    flex-direction: column;
    align-items: center;
    text-align: center;
    padding: 28px 16px;
  }

  .settings-no-matches-title {
    font-size: 13.5px;
    font-weight: 600;
    color: var(--text);
  }

  @media (prefers-reduced-motion: reduce) {
    .settings-search-wrap,
    .settings-jump-pill {
      transition: none;
    }
  }
</style>
