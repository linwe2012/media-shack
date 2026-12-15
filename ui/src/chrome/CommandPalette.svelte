<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { emitAppEvent as emit, onAppEvent } from './events';

  interface CommandItem {
    id: string;
    label: string;
    category: string;
    keywords?: string;
    shortcut?: string;
    run: () => void | Promise<void>;
  }

  let open = $state(false);
  let query = $state('');
  let activeIndex = $state(0);
  let inputEl = $state<HTMLInputElement | null>(null);
  let listEl = $state<HTMLDivElement | null>(null);

  const isMac = typeof navigator !== 'undefined' && /Mac|iPhone|iPad|iPod/i.test(navigator.platform || navigator.userAgent);

  function invokeToggleDevtools(): void {
    void window.__TAURI__?.core.invoke('toggle_devtools').catch((err) => {
      console.warn('toggle_devtools failed:', err);
    });
  }

  function clickEl(selector: string): void {
    const el = document.querySelector<HTMLElement>(selector);
    if (el && !el.classList.contains('hidden')) {
      el.click();
    }
  }

  const commands: CommandItem[] = [
    {
      id: 'toggle-devtools',
      label: 'Toggle Developer Tools',
      category: 'Developer',
      keywords: 'devtools inspect console webview debug',
      shortcut: isMac ? '⌥⌘I / F12' : 'Ctrl+Shift+I / F12',
      run: () => invokeToggleDevtools(),
    },
    {
      id: 'reload-window',
      label: 'Reload Window',
      category: 'Developer',
      keywords: 'refresh restart ui',
      run: () => window.location.reload(),
    },
    ...(import.meta.env.DEV
      ? [
          {
            id: 'create-mock-organize-50k',
            label: 'Create Mock Organize Tab (50,000 Videos)',
            category: 'Developer',
            keywords: 'stress test mock 50k dedupe duplicates organize benchmark fake filesystem',
            run: () => emit('ms-dev-create-mock-organize-50k', { count: 50000 }),
          },
        ]
      : []),
    {
      id: 'theme-high-contrast',
      label: 'Theme: High Contrast',
      category: 'Appearance',
      keywords: 'color scheme accessibility dark black white',
      run: () => emit('ms-settings-theme', { theme: 'high-contrast' }),
    },
    {
      id: 'theme-dark',
      label: 'Theme: Dark',
      category: 'Appearance',
      keywords: 'color scheme night mode',
      run: () => emit('ms-settings-theme', { theme: 'dark' }),
    },
    {
      id: 'theme-light',
      label: 'Theme: Light',
      category: 'Appearance',
      keywords: 'color scheme day mode',
      run: () => emit('ms-settings-theme', { theme: 'light' }),
    },
    {
      id: 'theme-auto',
      label: 'Theme: Auto (System)',
      category: 'Appearance',
      keywords: 'color scheme os default',
      run: () => emit('ms-settings-theme', { theme: 'auto' }),
    },
    {
      id: 'new-tab',
      label: 'New Resource Tab',
      category: 'Workspace',
      keywords: 'queue tab create add',
      run: () => clickEl('#btn-new-queue'),
    },
    {
      id: 'message-center',
      label: 'Open Message Center',
      category: 'Workspace',
      keywords: 'messages notifications history alerts',
      run: () => emit('ms-open-message-center'),
    },
    {
      id: 'open-settings',
      label: 'Open Settings',
      category: 'Workspace',
      keywords: 'preferences theme updates ffmpeg privacy',
      run: () => {
        emit('ms-open-settings-tab');
        emit('ms-request-switch-view', { view: 'settings' });
      },
    },
    {
      id: 'mode-explore',
      label: 'Switch to Explore Mode',
      category: 'Workspace',
      keywords: 'triage browse inspect videos',
      run: () => {
        emit('ms-request-switch-view', { view: 'transcode' });
        clickEl('[data-tab-mode="explore"]');
      },
    },
    {
      id: 'mode-encode',
      label: 'Switch to Transcode Mode',
      category: 'Workspace',
      keywords: 'encode compress ffmpeg queue',
      run: () => {
        emit('ms-request-switch-view', { view: 'transcode' });
        clickEl('[data-tab-mode="encode"]');
      },
    },
    {
      id: 'mode-playground',
      label: 'Switch to Transcode Playground',
      category: 'Workspace',
      keywords: 'playground preset matrix sweep compare delta gallery shootout',
      run: () => {
        emit('ms-request-switch-view', { view: 'transcode' });
        clickEl('[data-tab-mode="playground"]');
      },
    },
    {
      id: 'mode-edit',
      label: 'Switch to Edit Mode',
      category: 'Workspace',
      keywords: 'edit merge concat m2ts ts rotate flip lossless video',
      run: () => {
        emit('ms-request-switch-view', { view: 'transcode' });
        clickEl('[data-tab-mode="edit"]');
      },
    },
    {
      id: 'mode-organize',
      label: 'Switch to Organize Mode',
      category: 'Workspace',
      keywords: 'duplicates library tags rename move people',
      run: () => {
        emit('ms-request-switch-view', { view: 'transcode' });
        clickEl('[data-tab-mode="organize"]');
      },
    },
    {
      id: 'mode-repair',
      label: 'Switch to Repair Mode',
      category: 'Workspace',
      keywords: 'recover damaged corrupt mp4 fix',
      run: () => {
        emit('ms-request-switch-view', { view: 'transcode' });
        clickEl('[data-tab-mode="repair"]');
      },
    },
    {
      id: 'add-files',
      label: 'Add Files…',
      category: 'Media',
      keywords: 'import open videos',
      run: () => {
        emit('ms-request-switch-view', { view: 'transcode' });
        clickEl('#btn-add-files');
      },
    },
    {
      id: 'add-folder',
      label: 'Add Folder…',
      category: 'Media',
      keywords: 'import directory scan',
      run: () => {
        emit('ms-request-switch-view', { view: 'transcode' });
        clickEl('#btn-add-folder');
      },
    },
    {
      id: 'toggle-filters',
      label: 'Toggle Filters & Smart Selection Rules',
      category: 'View',
      keywords: 'filter search include exclude regex codec',
      run: () => clickEl('#btn-more-filters'),
    },
    {
      id: 'toggle-inspector',
      label: 'Toggle Side Panel',
      category: 'View',
      keywords: 'sidebar inspector queue setup job details',
      run: () => clickEl('#btn-toggle-inspector'),
    },
    {
      id: 'toggle-stats',
      label: 'Toggle Stats & Graphs',
      category: 'View',
      keywords: 'charts analytics codecs bitrate',
      run: () => clickEl('#btn-view-encode-stats'),
    },
    {
      id: 'toggle-queue',
      label: 'Toggle Encode Queue View',
      category: 'View',
      keywords: 'running jobs progress',
      run: () => clickEl('#btn-view-encode-queue'),
    },
    {
      id: 'clear-selection',
      label: 'Clear Checked Rows Selection',
      category: 'View',
      keywords: 'deselect clear checked rows selection',
      run: () => clickEl('#btn-desel-all'),
    },
    {
      id: 'configure-ffmpeg',
      label: 'Configure FFmpeg & Tools…',
      category: 'Tools',
      keywords: 'ffprobe binaries path',
      run: () => emit('ms-settings-open-tools'),
    },
    {
      id: 'reload-ffprobe-tab',
      label: 'Reload ffprobe Data (Current Tab)',
      category: 'Tools',
      keywords: 'ffprobe probe reload refresh preflight blocking stats metadata',
      run: () => emit('ms-reload-ffprobe', { scope: 'tab' }),
    },
    {
      id: 'backup-catalog',
      label: 'Backup SQLite Catalog…',
      category: 'Tools',
      keywords: 'database export save',
      run: () => emit('ms-settings-backup-catalog'),
    },
    {
      id: 'check-updates',
      label: 'Check for Updates',
      category: 'Tools',
      keywords: 'release version github download',
      run: () => {
        emit('ms-open-settings-tab');
        emit('ms-request-switch-view', { view: 'settings' });
        emit('ms-settings-check-updates');
      },
    },
  ];

  let filtered = $derived.by(() => {
    const q = query.trim().toLowerCase();
    if (!q) return commands;
    const tokens = q.split(/\s+/).filter(Boolean);
    const scored: Array<{ item: CommandItem; score: number }> = [];
    for (const item of commands) {
      const hay = `${item.label} ${item.category} ${item.keywords ?? ''}`.toLowerCase();
      if (!tokens.every((t) => hay.includes(t))) continue;
      const lowerLabel = item.label.toLowerCase();
      let score = 0;
      if (lowerLabel.startsWith(q)) score += 100;
      else if (lowerLabel.includes(q)) score += 60;
      else score += 20;
      scored.push({ item, score });
    }
    scored.sort((a, b) => b.score - a.score);
    return scored.map((s) => s.item);
  });

  $effect(() => {
    if (activeIndex >= filtered.length) {
      activeIndex = Math.max(0, filtered.length - 1);
    }
  });

  async function openPalette(): Promise<void> {
    open = true;
    query = '';
    activeIndex = 0;
    await tick();
    inputEl?.focus();
  }

  function closePalette(): void {
    open = false;
    query = '';
  }

  function runItem(item: CommandItem | undefined): void {
    if (!item) return;
    closePalette();
    void item.run();
  }

  function scrollActiveIntoView(): void {
    if (!listEl) return;
    const row = listEl.querySelector<HTMLElement>(`[data-cmdk-idx="${activeIndex}"]`);
    row?.scrollIntoView({ block: 'nearest' });
  }

  function onInputKeydown(event: KeyboardEvent): void {
    if (event.key === 'Escape') {
      event.preventDefault();
      closePalette();
    } else if (event.key === 'ArrowDown') {
      event.preventDefault();
      if (filtered.length > 0) {
        activeIndex = (activeIndex + 1) % filtered.length;
        scrollActiveIntoView();
      }
    } else if (event.key === 'ArrowUp') {
      event.preventDefault();
      if (filtered.length > 0) {
        activeIndex = (activeIndex - 1 + filtered.length) % filtered.length;
        scrollActiveIntoView();
      }
    } else if (event.key === 'Enter') {
      event.preventDefault();
      runItem(filtered[activeIndex]);
    }
  }

  onMount(() => {
    const onGlobalKeydown = (event: KeyboardEvent) => {
      const key = event.key.toLowerCase();
      // Cmd/Ctrl+P -> toggle Command Palette
      if ((event.metaKey || event.ctrlKey) && !event.altKey && !event.shiftKey && key === 'p') {
        event.preventDefault();
        if (open) closePalette();
        else void openPalette();
        return;
      }
      // Direct DevTools shortcuts: F12, Cmd+Option+I (macOS), Ctrl+Shift+I (Windows/Linux)
      if (
        event.key === 'F12' ||
        (event.metaKey && event.altKey && !event.ctrlKey && key === 'i') ||
        (event.ctrlKey && event.shiftKey && !event.metaKey && !event.altKey && key === 'i')
      ) {
        event.preventDefault();
        invokeToggleDevtools();
        return;
      }
      if (open && event.key === 'Escape') {
        event.preventDefault();
        closePalette();
      }
    };

    const onCustomOpen = () => {
      if (open) closePalette();
      else void openPalette();
    };

    window.addEventListener('keydown', onGlobalKeydown, true);
    const offCustomOpen = onAppEvent('ms-open-command-palette', onCustomOpen);

    let unlistenTauri: (() => void) | undefined;
    void window.__TAURI__?.event
      .listen('ms-open-command-palette', () => {
        if (open) closePalette();
        else void openPalette();
      })
      .then((unlisten) => {
        unlistenTauri = unlisten;
      });

    return () => {
      window.removeEventListener('keydown', onGlobalKeydown, true);
      offCustomOpen();
      unlistenTauri?.();
    };
  });
</script>

{#if open}
  <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
  <div
    class="cmdk-backdrop"
    role="dialog"
    aria-modal="true"
    aria-label="Command Palette"
    tabindex="-1"
    onmousedown={(event) => {
      if (event.target === event.currentTarget) closePalette();
    }}
  >
    <div class="cmdk-box">
      <div class="cmdk-input-wrap">
        <svg class="cmdk-search-icon" width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <circle cx="11" cy="11" r="8" />
          <line x1="21" y1="21" x2="16.65" y2="16.65" />
        </svg>
        <input
          bind:this={inputEl}
          bind:value={query}
          class="cmdk-input"
          type="text"
          placeholder="Type a command… (e.g. Developer Tools, High Contrast, Settings)"
          autocomplete="off"
          spellcheck="false"
          onkeydown={onInputKeydown}
        />
        <kbd class="cmdk-kbd">Esc</kbd>
      </div>

      <div bind:this={listEl} class="cmdk-list" role="listbox">
        {#if filtered.length === 0}
          <div class="cmdk-empty">No matching commands</div>
        {:else}
          {#each filtered as item, idx (item.id)}
            <button
              type="button"
              role="option"
              aria-selected={idx === activeIndex}
              data-cmdk-idx={idx}
              class="cmdk-item"
              class:active={idx === activeIndex}
              onmouseenter={() => { activeIndex = idx; }}
              onclick={(event) => {
                // This command opens a separate popover. Its initiating click
                // must not immediately reach that popover's outside-click handler.
                if (item.id === 'message-center') event.stopPropagation();
                runItem(item);
              }}
            >
              <span class="cmdk-item-main">
                <span class="cmdk-item-cat">{item.category}</span>
                <span class="cmdk-item-label">{item.label}</span>
              </span>
              {#if item.shortcut}
                <kbd class="cmdk-kbd">{item.shortcut}</kbd>
              {/if}
            </button>
          {/each}
        {/if}
      </div>

      <div class="cmdk-foot">
        <span><kbd class="cmdk-kbd">↑</kbd> <kbd class="cmdk-kbd">↓</kbd> navigate · <kbd class="cmdk-kbd">↵</kbd> run</span>
        <span><kbd class="cmdk-kbd">{isMac ? '⌘P' : 'Ctrl+P'}</kbd> toggle palette</span>
      </div>
    </div>
  </div>
{/if}
