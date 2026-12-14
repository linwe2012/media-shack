<script lang="ts">
  import { untrack } from 'svelte';
  import type { JobDecision } from '../app-domain';
  import { chromeState, showToast } from '../chrome/chrome.svelte';
  import EncodeStatsView from '../encode/EncodeStatsView.svelte';
  import { encodeState } from '../encode/encode-state.svelte';
  import { formatBytes, formatDuration } from '../format-media';
  import type { ExploreFilter } from './explore-types';

  const view = $derived(chromeState.explore);
  let galleryWrap = $state<HTMLElement>();
  let listWrap = $state<HTMLElement>();
  let expMetricMenuOpen = $state(false);
  let galleryScrollTop = $state(0);
  let galleryViewportH = $state(720);
  let galleryWidth = $state(960);
  let galleryMeasuredCardH = $state(0);
  let listScrollTop = $state(0);
  let listViewportH = $state(720);
  let listMeasuredRowH = $state(0);
  const EXP_VIRTUAL_MAX_H = 12_000_000;
  const EXP_GALLERY_GAP = 12;
  const EXP_GALLERY_MIN_CARD_W = 236;
  const EXP_GALLERY_OVERSCAN_ROWS = 3;
  const EXP_LIST_GAP = 9;
  const EXP_LIST_OVERSCAN_ROWS = 6;
  const metricBarLabels: Record<string, string> = { size: 'Size', bitrate: 'Bitrate', duration: 'Duration', off: 'Off' };
  const filters: { id: ExploreFilter; label: string }[] = [
    { id: 'all', label: 'All' },
    { id: 'unreviewed', label: 'Unreviewed' },
    { id: 'compress', label: 'To Compress' },
    { id: 'protected', label: 'Protected ★' },
    { id: 'repair', label: 'Repair' },
  ];
  const decisions: Record<JobDecision, { label: string; badge: string; row: string }> = {
    unreviewed: { label: 'Unreviewed', badge: '', row: '' },
    protected: { label: '★ Protected · Keep Original', badge: 'badge-warn', row: 'dec-protected' },
    compress_balanced: { label: 'Compress · Balanced HEVC', badge: 'badge-ok', row: 'dec-compress' },
    compress_compact: { label: 'Compress · Compact AV1', badge: 'badge-ok', row: 'dec-compress' },
    repair: { label: 'Needs Repair', badge: 'badge-err', row: 'dec-repair' },
  };
  const tags: { id: JobDecision; label: string; active: string }[] = [
    { id: 'protected', label: '★ Keep', active: 'active-protect' },
    { id: 'compress_balanced', label: 'Balanced', active: 'active-balanced' },
    { id: 'compress_compact', label: 'Compact', active: 'active-compact' },
    { id: 'repair', label: 'Repair', active: 'active-repair' },
  ];

  // Stats view is rendered declaratively via EncodeStatsView.

  $effect(() => {
    const wrap = galleryWrap;
    if (!wrap || view?.display !== 'gallery') return;
    const scroller = (wrap.closest('.ws-main') as HTMLElement | null) ?? wrap.parentElement;
    let rafId: number | null = null;
    const syncMetrics = () => {
      const nextW = Math.max(EXP_GALLERY_MIN_CARD_W, wrap.clientWidth || 960);
      const nextH = scroller?.clientHeight || window.innerHeight || 720;
      const wrapOffset = scroller ? Math.max(0, wrap.offsetTop - scroller.offsetTop) : 0;
      const nextScrollTop = Math.max(0, (scroller?.scrollTop || 0) - wrapOffset);
      galleryWidth = nextW;
      galleryViewportH = nextH;
      galleryScrollTop = nextScrollTop;
      const card = wrap.querySelector<HTMLElement>('.exp-gallery-card');
      if (card && card.offsetHeight > 120 && Math.abs(card.offsetHeight - galleryMeasuredCardH) > 2) {
        galleryMeasuredCardH = card.offsetHeight;
      }
    };
    const onScroll = () => {
      if (rafId !== null) return;
      rafId = requestAnimationFrame(() => {
        rafId = null;
        syncMetrics();
      });
    };
    // Measurement writes its own cache. It is not an effect dependency.
    untrack(syncMetrics);
    scroller?.addEventListener('scroll', onScroll, { passive: true });
    const ro = new ResizeObserver(() => onScroll());
    ro.observe(wrap);
    if (scroller && scroller !== wrap) ro.observe(scroller);
    return () => {
      if (rafId !== null) cancelAnimationFrame(rafId);
      scroller?.removeEventListener('scroll', onScroll);
      ro.disconnect();
    };
  });

  const galleryWindow = $derived.by(() => {
    const current = view;
    if (!current || current.display !== 'gallery' || current.totalCount === 0) {
      return { cols: 1, topPx: 0, bottomPx: 0, rows: [] };
    }
    const total = current.totalCount;
    const cols = Math.max(1, Math.floor((galleryWidth + EXP_GALLERY_GAP) / (EXP_GALLERY_MIN_CARD_W + EXP_GALLERY_GAP)));
    const cardW = (galleryWidth - (cols - 1) * EXP_GALLERY_GAP) / cols;
    const cardH = galleryMeasuredCardH > 120 ? galleryMeasuredCardH : Math.round((cardW * 9) / 16) + 126;
    const rowH = cardH + EXP_GALLERY_GAP;
    const totalGridRows = Math.ceil(total / cols);
    const rawTotalPx = totalGridRows * rowH;
    const virtualTotalPx = Math.min(EXP_VIRTUAL_MAX_H, rawTotalPx);
    const maxScrollTop = Math.max(0, virtualTotalPx - galleryViewportH);
    const rawScrollTop = Math.max(0, Math.min(maxScrollTop, galleryScrollTop));
    const rawMaxScroll = Math.max(1, rawTotalPx - galleryViewportH);
    const virtualScrollTop = rawTotalPx > EXP_VIRTUAL_MAX_H && maxScrollTop > 0
      ? (rawScrollTop / maxScrollTop) * rawMaxScroll
      : rawScrollTop;
    const firstRow = Math.floor(Math.max(0, virtualScrollTop) / rowH);
    const visibleRows = Math.ceil(galleryViewportH / rowH) + 2;
    const maxStartRow = Math.max(0, totalGridRows - visibleRows - EXP_GALLERY_OVERSCAN_ROWS);
    const startRow = Math.max(0, Math.min(maxStartRow, firstRow - EXP_GALLERY_OVERSCAN_ROWS));
    const endRow = Math.min(totalGridRows, startRow + visibleRows + EXP_GALLERY_OVERSCAN_ROWS * 2);
    const start = startRow * cols;
    const end = Math.min(total, endRow * cols);
    const windowPx = Math.max(0, (endRow - startRow) * rowH);
    const topPx = rawTotalPx > EXP_VIRTUAL_MAX_H
      ? Math.max(0, Math.round(rawScrollTop - (virtualScrollTop - startRow * rowH)))
      : startRow * rowH;
    const bottomPx = Math.max(0, virtualTotalPx - topPx - windowPx);
    return { cols, topPx, bottomPx, rows: current.buildSlice(start, end) };
  });

  $effect(() => {
    const wrap = listWrap;
    const showPreview = view?.showPreview;
    if (!wrap || view?.display !== 'list') return;
    void showPreview;
    listMeasuredRowH = 0;
    const scroller = (wrap.closest('.ws-main') as HTMLElement | null) ?? wrap.parentElement;
    let rafId: number | null = null;
    const syncMetrics = () => {
      const nextH = scroller?.clientHeight || window.innerHeight || 720;
      const wrapOffset = scroller ? Math.max(0, wrap.offsetTop - scroller.offsetTop) : 0;
      const nextScrollTop = Math.max(0, (scroller?.scrollTop || 0) - wrapOffset);
      listViewportH = nextH;
      listScrollTop = nextScrollTop;
      const rowEl = wrap.querySelector<HTMLElement>('.explore-row');
      if (rowEl && rowEl.offsetHeight > 32 && Math.abs(rowEl.offsetHeight - listMeasuredRowH) > 2) {
        listMeasuredRowH = rowEl.offsetHeight;
      }
    };
    const onScroll = () => {
      if (rafId !== null) return;
      rafId = requestAnimationFrame(() => {
        rafId = null;
        syncMetrics();
      });
    };
    // Measurement writes its own cache. It is not an effect dependency.
    untrack(syncMetrics);
    scroller?.addEventListener('scroll', onScroll, { passive: true });
    const ro = new ResizeObserver(() => onScroll());
    ro.observe(wrap);
    if (scroller && scroller !== wrap) ro.observe(scroller);
    return () => {
      if (rafId !== null) cancelAnimationFrame(rafId);
      scroller?.removeEventListener('scroll', onScroll);
      ro.disconnect();
    };
  });

  const listWindow = $derived.by(() => {
    const current = view;
    if (!current || current.display !== 'list' || current.totalCount === 0) {
      return { topPx: 0, bottomPx: 0, start: 0, end: 0, rows: [] };
    }
    const total = current.totalCount;
    const baseRowH = listMeasuredRowH > 32 ? listMeasuredRowH : (current.showPreview ? 74 : 64);
    const rowH = baseRowH + EXP_LIST_GAP;
    const rawTotalPx = total * rowH;
    const virtualTotalPx = Math.min(EXP_VIRTUAL_MAX_H, rawTotalPx);
    const maxScrollTop = Math.max(0, virtualTotalPx - listViewportH);
    const rawScrollTop = Math.max(0, Math.min(maxScrollTop, listScrollTop));
    const rawMaxScroll = Math.max(1, rawTotalPx - listViewportH);
    const virtualScrollTop = rawTotalPx > EXP_VIRTUAL_MAX_H && maxScrollTop > 0
      ? (rawScrollTop / maxScrollTop) * rawMaxScroll
      : rawScrollTop;
    const firstRow = Math.floor(Math.max(0, virtualScrollTop) / rowH);
    const visibleRows = Math.ceil(listViewportH / rowH) + 2;
    const maxStartRow = Math.max(0, total - visibleRows - EXP_LIST_OVERSCAN_ROWS);
    const start = Math.max(0, Math.min(maxStartRow, firstRow - EXP_LIST_OVERSCAN_ROWS));
    const end = Math.min(total, start + visibleRows + EXP_LIST_OVERSCAN_ROWS * 2);
    const windowPx = Math.max(0, (end - start) * rowH);
    const topPx = rawTotalPx > EXP_VIRTUAL_MAX_H
      ? Math.max(0, Math.round(rawScrollTop - (virtualScrollTop - start * rowH)))
      : start * rowH;
    const bottomPx = Math.max(0, virtualTotalPx - topPx - windowPx);
    return { topPx, bottomPx, start, end, rows: current.buildSlice(start, end) };
  });

  function selectOutsideControls(event: MouseEvent | KeyboardEvent, id: string) {
    if (event.target instanceof Element && event.target.closest('button')) return;
    view?.select(id);
  }

  async function handle(action: () => unknown) {
    try {
      await action();
    } catch (error) {
      showToast(String(error), 'warn');
    }
  }

  function onThumbError(event: Event) {
    const img = event.currentTarget as HTMLImageElement;
    img.classList.add('is-empty');
  }

  function onThumbLoad(event: Event) {
    const img = event.currentTarget as HTMLImageElement;
    img.classList.remove('is-empty');
  }
</script>

<svelte:window
  onclick={() => { if (expMetricMenuOpen) expMetricMenuOpen = false; }}
  onkeydown={(e) => { if (e.key === 'Escape' && expMetricMenuOpen) expMetricMenuOpen = false; }}
/>

<section id="mode-view-explore" class="mode-view hidden" aria-label="Explore Resources">
  {#if view}
    <div class="explore-filter-bar">
      <div class="inline-row" style:flex-wrap="wrap">
        {#each filters as filter (filter.id)}
          <button type="button" data-exp-flt={filter.id} class="pill-filter-btn" class:active={view.filter === filter.id} onclick={() => view?.changeFilter(filter.id)}>
            {filter.label} ({view.counts[filter.id]})
          </button>
        {/each}
      </div>
      <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
        <button type="button" id="btn-explore-rescan" class="btn btn-sm btn-secondary" disabled={view.rescanning} title="Delta-rescan attached folders for new, changed, or deleted files" onclick={() => handle(() => view?.rescan())}>
          {#if view.rescanning}
            <svg class="ms-spinner" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" aria-hidden="true"><path d="M21 12a9 9 0 1 1-6.219-8.56" stroke-linecap="round" /></svg>
            <span>Rescanning…</span>
          {:else}
            <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M21 12a9 9 0 0 0-9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/><path d="M3 12a9 9 0 0 0 9 9 9.75 9.75 0 0 0 6.74-2.74L21 16"/><path d="M16 16h5v5"/></svg>
            <span>Rescan</span>
          {/if}
        </button>
        <div class="mode-switcher mode-switcher-sm" role="group" aria-label="Explore display mode">
          <button type="button" data-exp-view="list" class="tab-mode-btn enc-icon-btn" class:active={view.display === 'list'} aria-pressed={view.display === 'list'} title="List view" aria-label="List view" onclick={() => view?.changeDisplay('list')}>
            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><line x1="8" y1="6" x2="21" y2="6"/><line x1="8" y1="12" x2="21" y2="12"/><line x1="8" y1="18" x2="21" y2="18"/><line x1="3" y1="6" x2="3.01" y2="6"/><line x1="3" y1="12" x2="3.01" y2="12"/><line x1="3" y1="18" x2="3.01" y2="18"/></svg>
          </button>
          <button type="button" data-exp-view="gallery" class="tab-mode-btn enc-icon-btn" class:active={view.display === 'gallery'} aria-pressed={view.display === 'gallery'} title="Gallery view" aria-label="Gallery view" onclick={() => view?.changeDisplay('gallery')}>
            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="3" width="7" height="7" rx="1"/><rect x="14" y="3" width="7" height="7" rx="1"/><rect x="3" y="14" width="7" height="7" rx="1"/><rect x="14" y="14" width="7" height="7" rx="1"/></svg>
          </button>
          <button type="button" data-exp-view="stats" class="tab-mode-btn" class:active={view.display === 'stats'} aria-pressed={view.display === 'stats'} onclick={() => view?.changeDisplay('stats')}>Stats &amp; Graphs</button>
        </div>
        {#if view.display === 'list'}
          <button type="button" id="btn-exp-toggle-preview" class="btn btn-sm btn-secondary enc-icon-btn" class:active={view.showPreview} aria-pressed={view.showPreview} title="Toggle preview thumbnails in list view" aria-label="Toggle preview thumbnails" onclick={() => view?.togglePreview()}>
            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="3" width="18" height="18" rx="2"/><circle cx="9" cy="9" r="2"/><path d="m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21"/></svg>
          </button>
        {/if}
        {#if view.display === 'gallery'}
          <div class="qp-row-menu-wrap metric-bar-menu-wrap">
            <button
              id="btn-exp-metric-bar"
              type="button"
              class="btn btn-sm btn-secondary metric-bar-trigger"
              aria-haspopup="menu"
              aria-expanded={expMetricMenuOpen}
              aria-label="Progress bar target"
              title={`Progress bar: ${metricBarLabels[view.metricBar] ?? 'Size'}`}
              onclick={(e) => { e.stopPropagation(); expMetricMenuOpen = !expMetricMenuOpen; }}
            >
              <span class="metric-bar-icon-slot" aria-hidden="true">
                {#if view.metricBar === 'bitrate'}
                  <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M22 12h-4l-3 9L9 3l-3 9H2"/></svg>
                {:else if view.metricBar === 'duration'}
                  <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><polyline points="12 6 12 12 16 14"/></svg>
                {:else if view.metricBar === 'off'}
                  <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><line x1="4.93" y1="4.93" x2="19.07" y2="19.07"/></svg>
                {:else}
                  <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><ellipse cx="12" cy="5" rx="9" ry="3"/><path d="M3 5v14a9 3 0 0 0 18 0V5"/><path d="M3 12a9 3 0 0 0 18 0"/></svg>
                {/if}
              </span>
              <svg width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="6 9 12 15 18 9"/></svg>
            </button>
            {#if expMetricMenuOpen}
              <div class="qp-row-menu metric-bar-menu" role="menu" tabindex="-1" onkeydown={(e) => { if (e.key === 'Escape') expMetricMenuOpen = false; }}>
                <button type="button" role="menuitemradio" aria-checked={view.metricBar === 'size'} class="qp-row-menu-item metric-bar-opt" class:active={view.metricBar === 'size'} onclick={() => { expMetricMenuOpen = false; view?.changeMetricBar('size'); }}>
                  <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><ellipse cx="12" cy="5" rx="9" ry="3"/><path d="M3 5v14a9 3 0 0 0 18 0V5"/><path d="M3 12a9 3 0 0 0 18 0"/></svg>
                  <span>Size</span>
                  <span class="metric-bar-chk" aria-hidden="true">✓</span>
                </button>
                <button type="button" role="menuitemradio" aria-checked={view.metricBar === 'bitrate'} class="qp-row-menu-item metric-bar-opt" class:active={view.metricBar === 'bitrate'} onclick={() => { expMetricMenuOpen = false; view?.changeMetricBar('bitrate'); }}>
                  <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M22 12h-4l-3 9L9 3l-3 9H2"/></svg>
                  <span>Bitrate</span>
                  <span class="metric-bar-chk" aria-hidden="true">✓</span>
                </button>
                <button type="button" role="menuitemradio" aria-checked={view.metricBar === 'duration'} class="qp-row-menu-item metric-bar-opt" class:active={view.metricBar === 'duration'} onclick={() => { expMetricMenuOpen = false; view?.changeMetricBar('duration'); }}>
                  <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="10"/><polyline points="12 6 12 12 16 14"/></svg>
                  <span>Duration</span>
                  <span class="metric-bar-chk" aria-hidden="true">✓</span>
                </button>
                <button type="button" role="menuitemradio" aria-checked={view.metricBar === 'off'} class="qp-row-menu-item metric-bar-opt" class:active={view.metricBar === 'off'} onclick={() => { expMetricMenuOpen = false; view?.changeMetricBar('off'); }}>
                  <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="10"/><line x1="4.93" y1="4.93" x2="19.07" y2="19.07"/></svg>
                  <span>Off</span>
                  <span class="metric-bar-chk" aria-hidden="true">✓</span>
                </button>
              </div>
            {/if}
          </div>
        {/if}
        <label class="inline-row muted" style:font-size="12px">
          <span>Sort:</span>
          <select id="sel-explore-sort" class="compact-sel" value={view.sort} onchange={(event) => {
            view?.changeSort(event.currentTarget.value === 'bitrate' ? 'bitrate' : 'largest');
          }}>
            <option value="largest">Largest First (Reclaim Max GB)</option>
            <option value="bitrate">Highest Bitrate First</option>
          </select>
        </label>
      </div>
    </div>

    {#if view.display === 'stats'}
      <div id="explore-rows-list" class="sidebar-panel-stack">
        <EncodeStatsView stats={encodeState.exploreStatsView} />
      </div>
    {:else if view.display === 'gallery'}
      <div id="explore-rows-list" class="exp-gallery-virtual-wrap" bind:this={galleryWrap}>
        {#if galleryWindow.topPx > 0}
          <div class="exp-gallery-spacer" aria-hidden="true" style:height={`${galleryWindow.topPx}px`}></div>
        {/if}
        <div class="exp-gallery-grid" style:grid-template-columns={`repeat(${galleryWindow.cols}, minmax(0, 1fr))`}>
          {#each galleryWindow.rows as row (row.id)}
            {@const decision = decisions[row.decision]}
            <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
            <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
            <article tabindex="0" data-job-id={row.id} class={`exp-gallery-card ${decision.row}`} class:selected={row.selected} onclick={(event) => selectOutsideControls(event, row.id)}
              onkeydown={(event) => { if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); selectOutsideControls(event, row.id); } }}>
              <div class="tc-gallery-thumb">
                <div class="tc-thumb-placeholder" aria-hidden="true">
                  <svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6"><rect x="2" y="4" width="20" height="16" rx="2"/><polygon points="10 9 15 12 10 15 10 9" fill="currentColor" stroke="none"/></svg>
                </div>
                {#if row.posterUrl}
                  <img src={row.posterUrl} alt="" loading="lazy" decoding="async" onload={onThumbLoad} onerror={onThumbError} />
                {/if}
                <button type="button" class="tc-card-rm-btn" data-rm={row.id} title="Remove from tab" onclick={() => handle(() => view?.detach(row.id))}>×</button>
                <div class="tc-gallery-thumb-meta">
                  <span class="tc-thumb-pill">{row.codec}</span>
                  {#if row.resolution && row.resolution !== '—'}<span class="tc-thumb-pill">{row.resolution}</span>{/if}
                  {#if row.duration > 0}<span class="tc-thumb-pill tc-thumb-pill-right">{formatDuration(row.duration)}</span>{/if}
                </div>
              </div>
              <div class="tc-gallery-body">
                {#if view.metricBar !== 'off' && row.metricPercent > 0}
                  <div class="tc-gallery-metric-bg" class:is-bitrate={view.metricBar === 'bitrate'} class:is-duration={view.metricBar === 'duration'} style:width={`${row.metricPercent}%`} aria-hidden="true"></div>
                {/if}
                <div class="tc-gallery-title truncate" title={row.source}>{row.name}</div>
                <div class="tc-gallery-sub tabular-nums">
                  <strong>{formatBytes(row.bytes)}</strong>
                  <span>·</span>
                  <span>{row.bitrate > 0 ? `${row.bitrate} Mbps` : '—'}</span>
                  {#if row.decision !== 'unreviewed'}
                    <span class={`badge ${decision.badge}`} style="margin-left:auto;">{decision.label}</span>
                  {/if}
                </div>
                <div class="triage-group exp-gallery-triage">
                  {#each tags as tag (tag.id)}
                    <button type="button" class={`triage-btn ${row.decision === tag.id ? tag.active : ''}`} data-tag={`${row.id}:${tag.id}`} aria-pressed={row.decision === tag.id}
                      onclick={() => handle(() => view?.tag(row.id, row.decision === tag.id ? 'unreviewed' : tag.id))}>{tag.label}</button>
                  {/each}
                </div>
              </div>
            </article>
          {/each}
        </div>
        {#if galleryWindow.bottomPx > 0}
          <div class="exp-gallery-spacer" aria-hidden="true" style:height={`${galleryWindow.bottomPx}px`}></div>
        {/if}
      </div>
    {:else}
      <div id="explore-rows-list" class="exp-list-virtual-wrap" bind:this={listWrap}>
        {#if listWindow.topPx > 0}
          <div class="exp-gallery-spacer" aria-hidden="true" style:height={`${listWindow.topPx}px`}></div>
        {/if}
        <div class="sidebar-panel-stack">
          {#each listWindow.rows as row (row.id)}
            {@const decision = decisions[row.decision]}
            <!-- svelte-ignore a11y_no_noninteractive_element_interactions (the card selects a row; the tag actions keep native button semantics) -->
            <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
            <article tabindex="0" data-job-id={row.id} class={`explore-row ${decision.row}`} class:selected={row.selected} onclick={(event) => selectOutsideControls(event, row.id)}
              onkeydown={(event) => { if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); selectOutsideControls(event, row.id); } }}>
              <div class="explore-row-inner">
                {#if view.showPreview}
                  <div class="exp-thumb">
                    <div class="tc-thumb-placeholder" aria-hidden="true">
                      <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><rect x="2" y="4" width="20" height="16" rx="2"/><polygon points="10 9 15 12 10 15 10 9" fill="currentColor" stroke="none"/></svg>
                    </div>
                    {#if row.posterUrl}
                      <img src={row.posterUrl} alt="" loading="lazy" decoding="async" onload={onThumbLoad} onerror={onThumbError} />
                    {/if}
                  </div>
                {/if}
                <div class="min-w-0" style:flex="1">
                  <div class="inline-row" style="flex-wrap:wrap;gap:6px;">
                    <strong style:font-size="13px">{row.name}</strong>
                    <span class={`badge ${decision.badge}`}>{decision.label}</span>
                  </div>
                  <div class="muted tabular-nums" style="font-size:11.5px;margin-top:3px;">
                    {row.codec} · {row.resolution} · {row.bitrate > 0 ? `${row.bitrate} Mbps` : '—'} · {formatDuration(row.duration)} · <span class="mono">{row.source}</span>
                  </div>
                </div>
                <div class="inline-row" style:gap="10px">
                  <div style:text-align="right" class="tabular-nums">
                    <div style="font-size:13px;font-weight:700;">{formatBytes(row.bytes)}</div>
                  </div>
                  <div class="triage-group">
                    {#each tags as tag (tag.id)}
                      <button type="button" class={`triage-btn ${row.decision === tag.id ? tag.active : ''}`} data-tag={`${row.id}:${tag.id}`} aria-pressed={row.decision === tag.id}
                        onclick={() => handle(() => view?.tag(row.id, row.decision === tag.id ? 'unreviewed' : tag.id))}>{tag.label}</button>
                    {/each}
                  </div>
                  <button type="button" class="btn btn-ghost btn-sm" data-rm={row.id} title="Remove from tab" onclick={() => handle(() => view?.detach(row.id))}>×</button>
                </div>
              </div>
            </article>
          {/each}
        </div>
        {#if listWindow.bottomPx > 0}
          <div class="exp-gallery-spacer" aria-hidden="true" style:height={`${listWindow.bottomPx}px`}></div>
        {/if}
      </div>
    {/if}
  {/if}
</section>
