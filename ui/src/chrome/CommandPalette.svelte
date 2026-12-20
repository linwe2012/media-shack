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

  const RECENTS_KEY = 'ms.cmdk.recents.v1';
  const MAX_STORED_RECENTS = 6;
  const MAX_SHOWN_RECENTS = 4;
  const CATEGORY_ORDER = ['Workspace', 'View', 'Media', 'Tools', 'Appearance', 'Developer'] as const;

  let open = $state(false);
  let query = $state('');
  let activeIndex = $state(0);
  let recentIds = $state<string[]>(loadRecents());
  let inputEl = $state<HTMLInputElement | null>(null);
  let listEl = $state<HTMLDivElement | null>(null);

  const isMac = typeof navigator !== 'undefined' && /Mac|iPhone|iPad|iPod/i.test(navigator.platform || navigator.userAgent);

  function loadRecents(): string[] {
    if (typeof window === 'undefined') return [];
    try {
      const raw = window.localStorage.getItem(RECENTS_KEY);
      if (!raw) return [];
      const parsed: unknown = JSON.parse(raw);
      if (!Array.isArray(parsed)) return [];
      return parsed.filter((id): id is string => typeof id === 'string').slice(0, MAX_STORED_RECENTS);
    } catch {
      return [];
    }
  }

  function persistRecents(next: string[]): void {
    recentIds = next;
    if (typeof window === 'undefined') return;
    try {
      if (next.length === 0) window.localStorage.removeItem(RECENTS_KEY);
      else window.localStorage.setItem(RECENTS_KEY, JSON.stringify(next));
    } catch {
      // Ignore storage quota or privacy-mode errors.
    }
  }

  function recordRecent(id: string): void {
    const next = [id, ...recentIds.filter((existing) => existing !== id)].slice(0, MAX_STORED_RECENTS);
    persistRecents(next);
  }

  function clearRecents(event: MouseEvent): void {
    event.stopPropagation();
    persistRecents([]);
    activeIndex = 0;
    inputEl?.focus();
  }

  interface TextPart {
    text: string;
    hit: boolean;
  }

  function highlightParts(text: string, tokens: string[]): TextPart[] {
    if (tokens.length === 0 || !text) return [{ text, hit: false }];
    const lower = text.toLowerCase();
    const ranges: Array<[number, number]> = [];
    for (const token of tokens) {
      if (!token) continue;
      let start = 0;
      while (start < lower.length) {
        const idx = lower.indexOf(token, start);
        if (idx === -1) break;
        ranges.push([idx, idx + token.length]);
        start = idx + Math.max(1, token.length);
      }
    }
    if (ranges.length === 0) return [{ text, hit: false }];
    ranges.sort((a, b) => a[0] - b[0] || b[1] - a[1]);
    const merged: Array<[number, number]> = [];
    for (const [s, e] of ranges) {
      const prev = merged[merged.length - 1];
      if (prev && s <= prev[1]) {
        if (e > prev[1]) prev[1] = e;
      } else {
        merged.push([s, e]);
      }
    }
    const parts: TextPart[] = [];
    let cursor = 0;
    for (const [s, e] of merged) {
      if (s > cursor) parts.push({ text: text.slice(cursor, s), hit: false });
      parts.push({ text: text.slice(s, e), hit: true });
      cursor = e;
    }
    if (cursor < text.length) parts.push({ text: text.slice(cursor), hit: false });
    return parts;
  }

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

  const trimmedQuery = $derived(query.trim().toLowerCase());
  const queryTokens = $derived(trimmedQuery ? trimmedQuery.split(/\s+/).filter(Boolean) : []);

  interface DisplayEntry {
    item: CommandItem;
    flatIndex: number;
    isRecent: boolean;
  }

  interface DisplayGroup {
    id: string;
    title: string;
    isRecentGroup: boolean;
    entries: DisplayEntry[];
  }

  const displayData = $derived.by<{ groups: DisplayGroup[]; flat: CommandItem[] }>(() => {
    const q = trimmedQuery;
    if (q) {
      const tokens = queryTokens;
      const scored: Array<{ item: CommandItem; score: number; order: number }> = [];
      commands.forEach((item, order) => {
        const hay = `${item.label} ${item.category} ${item.keywords ?? ''}`.toLowerCase();
        if (!tokens.every((t) => hay.includes(t))) return;
        const lowerLabel = item.label.toLowerCase();
        let score = 0;
        if (lowerLabel.startsWith(q)) score += 120;
        else if (lowerLabel.includes(` ${q}`)) score += 90;
        else if (lowerLabel.includes(q)) score += 65;
        else score += 25;
        const recencyPos = recentIds.indexOf(item.id);
        if (recencyPos !== -1) {
          score += Math.max(3, 18 - recencyPos * 3);
        }
        scored.push({ item, score, order });
      });
      scored.sort((a, b) => b.score - a.score || a.order - b.order);
      const flat = scored.map((s) => s.item);
      const entries: DisplayEntry[] = flat.map((item, flatIndex) => ({
        item,
        flatIndex,
        isRecent: recentIds.includes(item.id),
      }));
      return {
        groups: entries.length > 0 ? [{ id: 'results', title: 'Results', isRecentGroup: false, entries }] : [],
        flat,
      };
    }

    const byId = new Map(commands.map((cmd) => [cmd.id, cmd]));
    const recentItems: CommandItem[] = [];
    for (const id of recentIds) {
      const found = byId.get(id);
      if (found) recentItems.push(found);
      if (recentItems.length >= MAX_SHOWN_RECENTS) break;
    }
    const recentSet = new Set(recentItems.map((i) => i.id));
    const groups: DisplayGroup[] = [];
    const flat: CommandItem[] = [];

    if (recentItems.length > 0) {
      groups.push({
        id: 'recent',
        title: 'Recent',
        isRecentGroup: true,
        entries: recentItems.map((item) => {
          const flatIndex = flat.length;
          flat.push(item);
          return { item, flatIndex, isRecent: true };
        }),
      });
    }

    const categoryRank = new Map<string, number>(CATEGORY_ORDER.map((cat, idx) => [cat, idx]));
    const buckets = new Map<string, CommandItem[]>();
    for (const item of commands) {
      if (recentSet.has(item.id)) continue;
      let bucket = buckets.get(item.category);
      if (!bucket) {
        bucket = [];
        buckets.set(item.category, bucket);
      }
      bucket.push(item);
    }

    const sortedCategories = Array.from(buckets.keys()).sort(
      (a, b) => (categoryRank.get(a) ?? 99) - (categoryRank.get(b) ?? 99),
    );
    for (const cat of sortedCategories) {
      const items = buckets.get(cat) ?? [];
      groups.push({
        id: `cat-${cat.toLowerCase()}`,
        title: cat,
        isRecentGroup: false,
        entries: items.map((item) => {
          const flatIndex = flat.length;
          flat.push(item);
          return { item, flatIndex, isRecent: false };
        }),
      });
    }

    return { groups, flat };
  });

  const filtered = $derived(displayData.flat);

  $effect(() => {
    if (activeIndex >= filtered.length) {
      activeIndex = Math.max(0, filtered.length - 1);
    }
  });

  $effect(() => {
    // Reset selection to top when query changes so Enter always runs the best match.
    void trimmedQuery;
    activeIndex = 0;
  });

  async function openPalette(): Promise<void> {
    recentIds = loadRecents();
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
    recordRecent(item.id);
    closePalette();
    void item.run();
  }

  async function scrollActiveIntoView(): Promise<void> {
    await tick();
    if (!listEl) return;
    if (activeIndex === 0) {
      listEl.scrollTop = 0;
      return;
    }
    const row = listEl.querySelector<HTMLElement>(`[data-cmdk-idx="${activeIndex}"]`);
    row?.scrollIntoView({ block: 'nearest' });
  }

  function onInputKeydown(event: KeyboardEvent): void {
    if (event.key === 'Escape') {
      event.preventDefault();
      if (query) query = '';
      else closePalette();
    } else if (event.key === 'ArrowDown') {
      event.preventDefault();
      if (filtered.length > 0) {
        activeIndex = (activeIndex + 1) % filtered.length;
        void scrollActiveIntoView();
      }
    } else if (event.key === 'ArrowUp') {
      event.preventDefault();
      if (filtered.length > 0) {
        activeIndex = (activeIndex - 1 + filtered.length) % filtered.length;
        void scrollActiveIntoView();
      }
    } else if (event.key === 'Home') {
      if (filtered.length > 0 && !event.shiftKey) {
        event.preventDefault();
        activeIndex = 0;
        void scrollActiveIntoView();
      }
    } else if (event.key === 'End') {
      if (filtered.length > 0 && !event.shiftKey) {
        event.preventDefault();
        activeIndex = filtered.length - 1;
        void scrollActiveIntoView();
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
        event.stopPropagation();
        if (query) {
          query = '';
          inputEl?.focus();
        } else {
          closePalette();
        }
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
          role="combobox"
          aria-expanded="true"
          aria-controls="cmdk-listbox"
          aria-activedescendant={filtered.length > 0 ? `cmdk-opt-${activeIndex}` : undefined}
          placeholder="Type a command… (e.g. Developer Tools, High Contrast, Settings)"
          autocomplete="off"
          spellcheck="false"
          onkeydown={onInputKeydown}
        />
        {#if trimmedQuery}
          <span class="cmdk-result-count tabular-nums" aria-live="polite">
            {filtered.length} {filtered.length === 1 ? 'result' : 'results'}
          </span>
          <button
            type="button"
            class="cmdk-clear-btn"
            aria-label="Clear command search"
            onmousedown={(e) => e.preventDefault()}
            onclick={() => { query = ''; inputEl?.focus(); }}
          >Clear</button>
        {/if}
        <kbd class="cmdk-kbd">Esc</kbd>
      </div>

      <div bind:this={listEl} id="cmdk-listbox" class="cmdk-list" role="listbox" aria-label="Commands">
        {#if filtered.length === 0}
          <div class="cmdk-empty">No commands matching &ldquo;{query.trim()}&rdquo;</div>
        {:else}
          {#each displayData.groups as group (group.id)}
            <div class="cmdk-group" role="group" aria-labelledby={`cmdk-grp-${group.id}`}>
              <div class="cmdk-group-head">
                <span id={`cmdk-grp-${group.id}`} class="cmdk-group-title">{group.title}</span>
                {#if group.isRecentGroup}
                  <button
                    type="button"
                    class="cmdk-clear-recents"
                    title="Clear recent commands"
                    onmousedown={(e) => e.preventDefault()}
                    onclick={clearRecents}
                  >Clear</button>
                {:else if trimmedQuery}
                  <span class="cmdk-group-meta tabular-nums">{group.entries.length}</span>
                {/if}
              </div>
              {#each group.entries as entry (entry.item.id)}
                {@const item = entry.item}
                {@const idx = entry.flatIndex}
                <button
                  id={`cmdk-opt-${idx}`}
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
                    {#if group.isRecentGroup}
                      <svg class="cmdk-recent-icon" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                        <circle cx="12" cy="12" r="9" />
                        <polyline points="12 7 12 12 15.5 14" />
                      </svg>
                    {/if}
                    <span class="cmdk-item-label">
                      {#each highlightParts(item.label, queryTokens) as part, pi (pi)}{#if part.hit}<mark class="cmdk-hl">{part.text}</mark>{:else}{part.text}{/if}{/each}
                    </span>
                  </span>
                  <span class="cmdk-item-right">
                    {#if trimmedQuery || group.isRecentGroup}
                      <span class="cmdk-item-cat-quiet">{item.category}</span>
                    {/if}
                    {#if item.shortcut}
                      <kbd class="cmdk-kbd">{item.shortcut}</kbd>
                    {/if}
                  </span>
                </button>
              {/each}
            </div>
          {/each}
        {/if}
      </div>

      <div class="cmdk-foot">
        <span class="cmdk-foot-hints">
          <span><kbd class="cmdk-kbd">↑</kbd><kbd class="cmdk-kbd">↓</kbd> navigate</span>
          <span aria-hidden="true">·</span>
          <span><kbd class="cmdk-kbd">↵</kbd> run</span>
          <span aria-hidden="true">·</span>
          <span><kbd class="cmdk-kbd">esc</kbd> close</span>
        </span>
        <span><kbd class="cmdk-kbd">{isMac ? '⌘P' : 'Ctrl+P'}</kbd> toggle palette</span>
      </div>
    </div>
  </div>
{/if}

<style>
  .cmdk-result-count {
    font-size: 11px;
    color: var(--muted, var(--text-muted));
    white-space: nowrap;
    flex-shrink: 0;
  }

  .cmdk-clear-btn,
  .cmdk-clear-recents {
    border: none;
    background: transparent;
    color: var(--muted, var(--text-muted));
    font-size: 11px;
    font-weight: 500;
    padding: 2px 6px;
    border-radius: 5px;
    cursor: default;
    flex-shrink: 0;
    transition:
      background-color var(--motion-press, 150ms) var(--motion-ease, cubic-bezier(0.22, 1, 0.36, 1)),
      color var(--motion-press, 150ms) var(--motion-ease, cubic-bezier(0.22, 1, 0.36, 1));
  }

  .cmdk-clear-btn:hover,
  .cmdk-clear-recents:hover {
    color: var(--text);
    background: color-mix(in srgb, var(--text) 10%, transparent);
  }

  .cmdk-group + .cmdk-group {
    margin-top: 6px;
    padding-top: 6px;
    border-top: 1px solid color-mix(in srgb, var(--border) 65%, transparent);
  }

  .cmdk-group-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 3px 10px 4px;
  }

  .cmdk-group-title {
    font-size: 10.5px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--muted, var(--text-muted));
  }

  .cmdk-group-meta {
    font-size: 10.5px;
    color: var(--muted, var(--text-muted));
  }

  .cmdk-recent-icon {
    color: var(--muted, var(--text-muted));
    flex-shrink: 0;
    opacity: 0.85;
  }

  .cmdk-item-right {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    flex-shrink: 0;
  }

  .cmdk-item-cat-quiet {
    font-size: 11px;
    color: var(--muted, var(--text-muted));
    white-space: nowrap;
  }

  .cmdk-hl {
    background: color-mix(in srgb, var(--accent-solid, var(--accent)) 18%, transparent);
    color: inherit;
    font-weight: 600;
    border-radius: 3px;
    padding: 0 1px;
  }

  :global(:root[data-theme="high-contrast"]) .cmdk-item.active .cmdk-recent-icon,
  :global(:root[data-theme="high-contrast"]) .cmdk-item.active .cmdk-item-cat-quiet {
    color: var(--accent-solid-text, var(--accent-fg));
    opacity: 0.9;
  }

  :global(:root[data-theme="high-contrast"]) .cmdk-item.active .cmdk-hl {
    background: transparent;
    text-decoration: underline;
    text-underline-offset: 2px;
  }

  .cmdk-foot-hints {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }

  .cmdk-foot-hints > span {
    display: inline-flex;
    align-items: center;
    gap: 3px;
  }

  @media (prefers-reduced-motion: no-preference) {
    .cmdk-backdrop {
      animation: cmdk-fade var(--motion-menu, 110ms) var(--motion-ease, cubic-bezier(0.22, 1, 0.36, 1));
    }

    .cmdk-box {
      animation: cmdk-rise var(--motion-notice, 180ms) var(--motion-ease, cubic-bezier(0.22, 1, 0.36, 1));
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .cmdk-clear-btn,
    .cmdk-clear-recents {
      transition: none;
    }
  }

  @keyframes cmdk-fade {
    from { opacity: 0; }
  }

  @keyframes cmdk-rise {
    from { opacity: 0.86; transform: translateY(-4px); }
  }
</style>
