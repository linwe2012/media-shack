<script lang="ts">
  import QueuePageRows from "../QueuePageRows.svelte";
  import QueueTelemetryCard from "./QueueTelemetryCard.svelte";
  import { queuePageState, type QueuePageRowsControllerHandle } from "./queue-page-state.svelte";

  const v = $derived(queuePageState.view);
  let perfMenuOpen = $state(false);
  let colsMenuOpen = $state(false);
  let moreMenuOpen = $state(false);
  let rowsRef: QueuePageRowsControllerHandle | undefined = $state(undefined);

  $effect(() => {
    const mount = queuePageState.rowsMount;
    const ref = rowsRef ?? null;
    queuePageState.rowsController = ref;
    if (ref && mount) {
      mount.onMounted?.(ref);
    }
  });

  function closeMenus() {
    perfMenuOpen = false;
    colsMenuOpen = false;
    moreMenuOpen = false;
  }
</script>

<svelte:window
  onclick={closeMenus}
  onkeydown={(e) => {
    if (e.key === "Escape") closeMenus();
  }}
/>

{#if v}
  <div class="queue-page-header">
    <div class="queue-page-header-left">
      <div class="qp-filter-tabs" role="tablist" aria-label="Filter queued jobs">
        <button type="button" class="qp-filter-tab" class:active={v.filter === "all"} onclick={() => v.onSelectFilter("all")}>
          All <span class="qp-filter-cnt tabular-nums">{v.isLoadingRows ? '…' : v.counts.all}</span>
        </button>
        <button type="button" class="qp-filter-tab" class:active={v.filter === "active"} onclick={() => v.onSelectFilter("active")}>
          Active <span class="qp-filter-cnt tabular-nums">{v.isLoadingRows ? '…' : v.counts.active}</span>
        </button>
        <button type="button" class="qp-filter-tab" class:active={v.filter === "completed"} onclick={() => v.onSelectFilter("completed")}>
          Done <span class="qp-filter-cnt tabular-nums">{v.isLoadingRows ? '…' : v.counts.completed}</span>
        </button>
        <button
          type="button"
          class="qp-filter-tab"
          class:active={v.isActionableView}
          title="Items awaiting your keep/replace decision or multi-codec comparison"
          onclick={() => v.onSelectFilter("actionable")}
        >
          Actionable <span class="qp-filter-cnt tabular-nums">{v.isLoadingRows ? '…' : v.counts.actionable}</span>
        </button>
        <button type="button" class="qp-filter-tab" class:active={v.filter === "failed"} onclick={() => v.onSelectFilter("failed")}>
          Stopped <span class="qp-filter-cnt tabular-nums" class:is-warn={v.counts.failed > 0}>{v.isLoadingRows ? '…' : v.counts.failed}</span>
        </button>
      </div>
      {#if v.sameVideoPath}
        <button
          type="button"
          id="qp-clear-same-video"
          class="qp-same-video-chip"
          title={`Showing only encodes of ${v.sameVideoName} — click to show all`}
          onclick={() => v.onClearSameVideo()}
        >
          <svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polygon points="12 2 2 7 12 12 22 7 12 2"/><polyline points="2 17 12 22 22 17"/><polyline points="2 12 12 17 22 12"/></svg>
          <span class="truncate">{v.sameVideoName}</span>
          <span class="tabular-nums">({v.counts.all})</span>
          <span class="qp-same-video-chip-x" aria-hidden="true">×</span>
        </button>
      {/if}
    </div>

    <div class="queue-page-header-right">
      <button
        type="button"
        id="qp-group-source-btn"
        class="btn btn-sm btn-secondary"
        class:active={v.groupBySource}
        aria-pressed={v.groupBySource}
        title="Group queue rows by full source file path; ranks keep execution order"
        onclick={() => v.onToggleGroupBySource()}
      >
        Group by file
      </button>

      <div class="qp-row-menu-wrap">
        <button
          type="button"
          id="qp-perf-btn"
          class="btn btn-sm btn-secondary qp-perf-trigger"
          class:active={perfMenuOpen}
          aria-haspopup="menu"
          aria-expanded={perfMenuOpen}
          title="Parallel encodes and CPU priority"
          onclick={(e) => { e.stopPropagation(); const next = !perfMenuOpen; closeMenus(); perfMenuOpen = next; }}
        >
          <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><line x1="21" x2="14" y1="4" y2="4"/><line x1="10" x2="3" y1="4" y2="4"/><line x1="21" x2="12" y1="12" y2="12"/><line x1="8" x2="3" y1="12" y2="12"/><line x1="21" x2="16" y1="20" y2="20"/><line x1="12" x2="3" y1="20" y2="20"/><line x1="14" x2="14" y1="2" y2="6"/><line x1="8" x2="8" y1="10" y2="14"/><line x1="16" x2="16" y1="18" y2="22"/></svg>
          <span class="tabular-nums" style="font-weight:600;">{v.curParallelLabel}</span>
          <span class="qp-perf-dot" aria-hidden="true">·</span>
          <span class="muted">{v.prioShortLabel}</span>
          <svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="6 9 12 15 18 9"/></svg>
        </button>
        {#if perfMenuOpen}
          <div id="qp-perf-menu" class="qp-row-menu qp-perf-menu" role="menu" tabindex="-1" onclick={(e) => e.stopPropagation()} onkeydown={(e) => { if (e.key === "Escape") closeMenus(); }}>
            <div class="qp-perf-section-label">Parallel Encodes</div>
            <div class="qp-perf-section-hint">Each encode uses multiple CPU cores</div>
            {#each v.parallelOpts as count (count)}
              {@const active = v.curParallel === count}
              <button
                type="button"
                class="qp-row-menu-item qp-prio-opt"
                class:active
                role="menuitemradio"
                aria-checked={active}
                onclick={() => { closeMenus(); v.onSelectParallel(count); }}
              >
                <span>{count === 1 ? "1 parallel (Default)" : `${count} in parallel`}</span>
                <span class="qp-prio-chk">{active ? "✓" : ""}</span>
              </button>
            {/each}
            <div class="enc-actions-menu-sep" role="separator"></div>
            <div class="qp-perf-section-label">CPU Priority</div>
            <button type="button" class="qp-row-menu-item qp-prio-opt" class:active={v.priority === "background"} role="menuitemradio" aria-checked={v.priority === "background"} onclick={() => { closeMenus(); v.onSelectPriority("background"); }}>
              <span>Low CPU (Background)</span><span class="qp-prio-chk">{v.priority === "background" ? "✓" : ""}</span>
            </button>
            <button type="button" class="qp-row-menu-item qp-prio-opt" class:active={v.priority === "below_normal"} role="menuitemradio" aria-checked={v.priority === "below_normal"} onclick={() => { closeMenus(); v.onSelectPriority("below_normal"); }}>
              <span>Quiet CPU (Below Normal)</span><span class="qp-prio-chk">{v.priority === "below_normal" ? "✓" : ""}</span>
            </button>
            <button type="button" class="qp-row-menu-item qp-prio-opt" class:active={v.priority === "normal"} role="menuitemradio" aria-checked={v.priority === "normal"} onclick={() => { closeMenus(); v.onSelectPriority("normal"); }}>
              <span>Normal CPU (Full Speed)</span><span class="qp-prio-chk">{v.priority === "normal" ? "✓" : ""}</span>
            </button>
          </div>
        {/if}
      </div>

      <div class="qp-row-menu-wrap">
        <button
          type="button"
          id="qp-cols-btn"
          class="btn btn-sm btn-secondary metric-bar-trigger"
          class:active={colsMenuOpen}
          aria-haspopup="menu"
          aria-expanded={colsMenuOpen}
          aria-label="Configure visible queue table columns"
          title="Configure visible queue table columns"
          onclick={(e) => { e.stopPropagation(); const next = !colsMenuOpen; closeMenus(); colsMenuOpen = next; }}
        >
          <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="3" width="18" height="18" rx="2"/><line x1="12" y1="3" x2="12" y2="21"/></svg>
          <svg width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="6 9 12 15 18 9"/></svg>
        </button>
        {#if colsMenuOpen}
          <div id="qp-cols-menu" class="qp-row-menu" role="menu" tabindex="-1" onclick={(e) => e.stopPropagation()} onkeydown={(e) => { if (e.key === "Escape") closeMenus(); }}>
            <button type="button" class="qp-row-menu-item" class:active={v.visibleCols.rank} role="menuitemcheckbox" aria-checked={v.visibleCols.rank} onclick={() => v.onToggleCol("rank")}>{v.visibleCols.rank ? "✓ " : "   "}Row #</button>
            <button type="button" class="qp-row-menu-item" class:active={v.visibleCols.recipe} role="menuitemcheckbox" aria-checked={v.visibleCols.recipe} onclick={() => v.onToggleCol("recipe")}>{v.visibleCols.recipe ? "✓ " : "   "}Target Recipe</button>
            <button type="button" class="qp-row-menu-item" class:active={v.visibleCols.source} role="menuitemcheckbox" aria-checked={v.visibleCols.source} onclick={() => v.onToggleCol("source")}>{v.visibleCols.source ? "✓ " : "   "}Source</button>
            <button type="button" class="qp-row-menu-item" class:active={v.visibleCols.compression} role="menuitemcheckbox" aria-checked={v.visibleCols.compression} onclick={() => v.onToggleCol("compression")}>{v.visibleCols.compression ? "✓ " : "   "}Compression &amp; Output</button>
            <button type="button" class="qp-row-menu-item" class:active={v.visibleCols.bitrate} role="menuitemcheckbox" aria-checked={v.visibleCols.bitrate} onclick={() => v.onToggleCol("bitrate")}>{v.visibleCols.bitrate ? "✓ " : "   "}Bitrate Δ</button>
            <button type="button" class="qp-row-menu-item" class:active={v.visibleCols.status} role="menuitemcheckbox" aria-checked={v.visibleCols.status} onclick={() => v.onToggleCol("status")}>{v.visibleCols.status ? "✓ " : "   "}Status</button>
            <div class="enc-actions-menu-sep" role="separator"></div>
            <button type="button" id="qp-reset-col-widths" class="qp-row-menu-item" role="menuitem" onclick={() => { closeMenus(); v.onResetColWidths(); }}>Reset Column Widths</button>
          </div>
        {/if}
      </div>

      {#if v.checkedRecoverableCount === 0 && v.allRecoverableCount > 1}
        <button type="button" id="qp-resolve-all" class="btn btn-sm btn-primary" disabled={!v.allRowsLoaded} onclick={() => v.onResolveAll()}>
          Resolve All ({v.allRecoverableCount})…
        </button>
      {/if}
      {#if v.retryableCount > 0}
        <button
          type="button"
          id="qp-retry-all"
          disabled={!v.allRowsLoaded}
          class="btn btn-sm"
          class:btn-secondary={v.checkedRecoverableCount === 0 && v.allRecoverableCount > 1}
          class:btn-primary={!(v.checkedRecoverableCount === 0 && v.allRecoverableCount > 1)}
          onclick={() => v.onRetryAll()}
        >
          <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 12a9 9 0 1 0 3-6.7L3 8"/><path d="M3 3v5h5"/></svg>
          <span>Retry Failed ({v.retryableCount})</span>
        </button>
      {/if}

      <div class="qp-row-menu-wrap">
        <button
          type="button"
          id="qp-more-btn"
          class="btn btn-sm btn-secondary qp-hamburger-btn"
          class:active={moreMenuOpen}
          aria-haspopup="menu"
          aria-expanded={moreMenuOpen}
          aria-label="Queue actions"
          title="Queue actions"
          onclick={(e) => { e.stopPropagation(); const next = !moreMenuOpen; closeMenus(); moreMenuOpen = next; }}
        >
          <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><line x1="4" y1="7" x2="20" y2="7"/><line x1="4" y1="12" x2="20" y2="12"/><line x1="4" y1="17" x2="20" y2="17"/></svg>
        </button>
        {#if moreMenuOpen}
          <div id="qp-more-menu" class="qp-row-menu" role="menu" tabindex="-1" onclick={(e) => e.stopPropagation()} onkeydown={(e) => { if (e.key === "Escape") closeMenus(); }}>
            <button
              type="button"
              id="qp-clear-finished"
              class="qp-row-menu-item"
              role="menuitem"
              disabled={!v.allRowsLoaded || v.finishedCount === 0}
              title={v.finishedCount === 0 ? "No replaced & decided jobs to clear" : "Remove replaced and fully decided jobs from Queue"}
              onclick={() => { closeMenus(); v.onClearFinished(); }}
            >
              Clear Finished ({v.finishedCount})
            </button>
            <div class="enc-actions-menu-sep" role="separator"></div>
            <div class="qp-perf-section-label">Toolbox</div>
            <button
              type="button"
              id="qp-recover-leaked-outputs"
              class="qp-row-menu-item"
              role="menuitem"
              title="Scan stored and legacy output paths for cleared jobs and re-associate existing encoded files back into the Queue"
              onclick={() => { closeMenus(); v.onRecoverLeakedOutputs(); }}
            >
              Recover Leaked Outputs
            </button>
            <button
              type="button"
              id="qp-clean-empty-folders"
              class="qp-row-menu-item"
              role="menuitem"
              title="Remove empty output directories left behind by this tab or previous output layouts (never touches source folders)"
              onclick={() => { closeMenus(); v.onCleanEmptyOutputFolders(); }}
            >
              Clean Empty Output Folders
            </button>
          </div>
        {/if}
      </div>
    </div>
  </div>

  {#if v.isLoadingRows}
    <div id="qp-loading-rows" class="queue-empty-box muted" role="status">{v.loadingRowsLabel || 'Loading queue details…'}</div>
  {/if}

  {#if v.allRowsLoaded && v.isActionableView}
    <div class="qp-actionable-subbar" role="group" aria-label="Actionable filter">
      <div class="qp-actionable-seg" role="tablist" aria-label="Actionable view">
        <button
          type="button"
          class="qp-actionable-pill"
          class:active={!v.isMultiCodecView}
          role="tab"
          aria-selected={!v.isMultiCodecView}
          title="Completed encodes awaiting your keep/replace decision"
          onclick={() => v.onSelectActionableSub("undecided")}
        >
          Undecided <span class="qp-filter-cnt tabular-nums">{v.undecidedCount}</span>
        </button>
        <button
          type="button"
          class="qp-actionable-pill"
          class:active={v.isMultiCodecView}
          role="tab"
          aria-selected={v.isMultiCodecView}
          title="Compare multiple encoding presets for the same file and pick one to replace"
          onclick={() => v.onSelectActionableSub("multi_codec")}
        >
          Multiple Codec <span class="qp-filter-cnt tabular-nums">{v.visibleMultiCodecCount}</span>
        </button>
      </div>
  {#if v.allRowsLoaded && v.isMultiCodecView}
        <div class="inline-row" style="gap:10px;align-items:center;">
          {#if v.decidedUnusedCount > 0}
            <button
              type="button"
              id="qp-mc-clean-all-unused"
              class="btn btn-sm btn-danger-outline"
              disabled={!v.allRowsLoaded}
              title="Delete all unused sibling outputs for videos that already have a decided replacement"
              onclick={() => v.onCleanAllUnused()}
            >
              Clean Up Unused Outputs ({v.decidedUnusedCount})…
            </button>
          {/if}
          <label class="qp-mc-toggle" title="Show or hide files that have already been replaced">
            <input
              type="checkbox"
              id="qp-mc-include-decided"
              class="switch-chk"
              checked={v.multiCodecIncludeDecided}
              onchange={(e) => v.onToggleIncludeDecided((e.currentTarget as HTMLInputElement).checked)}
            />
            <span>Include decided</span>
          </label>
        </div>
      {/if}
    </div>
  {/if}

  <QueueTelemetryCard />

  {#if v.allRowsLoaded && v.checkedRemovableCount > 0}
    <div class="qp-selection-bar">
      <span class="tabular-nums" style="font-size:12px;font-weight:600;">{v.checkedRemovableCount} selected</span>
      <div class="inline-row" style="gap:6px;flex-wrap:wrap;">
        {#if v.sameIssueExpandableCount > 0}
          <button type="button" id="qp-sel-same-err" class="btn btn-sm btn-secondary" onclick={() => v.onSelectSameError()}>
            Select +{v.sameIssueExpandableCount} Same Error
          </button>
        {/if}
        {#if v.checkedRecoverableCount > 0}
          <button type="button" id="qp-batch-resolve" class="btn btn-sm btn-primary" onclick={() => v.onBatchResolve()}>
            Batch Resolve ({v.checkedRecoverableCount})…
          </button>
        {/if}
        {#if v.checkedRetryableCount > 0}
          <button
            type="button"
            id="qp-retry-checked"
            class="btn btn-sm"
            class:btn-secondary={v.checkedRecoverableCount > 0}
            class:btn-primary={v.checkedRecoverableCount === 0}
            title="Retry checked failed/interrupted items"
            onclick={() => v.onRetryChecked()}
          >
            Retry Failed ({v.checkedRetryableCount})
          </button>
        {/if}
        {#if v.checkedRequeueableCount > 0}
          <button
            type="button"
            id="qp-requeue-checked"
            class="btn btn-sm btn-secondary"
            title="Restart checked items using the current Queue Setup"
            onclick={() => v.onRequeueChecked()}
          >
            Restart ({v.checkedRequeueableCount})
          </button>
        {/if}
        <button type="button" id="qp-remove-checked" class="btn btn-sm btn-danger-outline" onclick={() => v.onRemoveChecked()}>
          Remove {v.checkedRemovableCount} from Queue
        </button>
        <button type="button" id="qp-clear-checked" class="btn btn-sm btn-ghost" onclick={() => v.onClearChecked()}>Clear</button>
      </div>
    </div>
  {/if}

  {#if v.allRowsLoaded && v.isMultiCodecView}
    {#if v.multiCodecGroups.length === 0}
      <div class="queue-empty-box">
        <strong>{v.allMultiCodecCount === 0 ? "No files with multiple codecs yet" : "All multiple-codec files are decided"}</strong>
        <p class="muted" style="font-size:12px;margin:6px 0 12px;">
          {v.allMultiCodecCount === 0
            ? "Re-queue a video with a different encoding setup to compare its outputs side-by-side here."
            : 'Turn on "Include decided" above to view files you have already replaced.'}
        </p>
        {#if v.allMultiCodecCount > 0 && !v.multiCodecIncludeDecided}
          <button type="button" id="qp-mc-show-decided" class="btn btn-sm btn-secondary" onclick={() => v.onShowDecided()}>
            Include decided ({v.allMultiCodecCount})
          </button>
        {/if}
      </div>
    {:else}
      <div id="qp-mc-list" class="mc-groups-list">
        {#each v.multiCodecGroups as group (group.sourcePath)}
          <div class="mc-group-card">
            <div class="mc-group-head">
              <div class="mc-group-title-wrap">
                <strong class="truncate" title={group.sourcePath}>{group.fileName}</strong>
                {#if group.srcMeta}
                  <span class="muted tabular-nums" style="font-size:11px;">{group.srcMeta}</span>
                {/if}
              </div>
              <div class="inline-row" style="gap:6px;align-items:center;">
                {#if group.unusedCount > 0}
                  <button
                    type="button"
                    class="btn btn-sm btn-danger-outline"
                    title={`Delete ${group.unusedCount} unused sibling output(s) (${group.unusedBytesLabel}) while keeping your decided replacement`}
                    onclick={() => v.onCleanGroupUnused(group.sourcePath)}
                  >
                    Clean Up {group.unusedCount} Unused ({group.unusedBytesLabel})…
                  </button>
                {/if}
                {#if group.decided}
                  <span class="badge badge-ok">Decided</span>
                {/if}
              </div>
            </div>
            {#each group.rows as row (row.jobId)}
              <!-- svelte-ignore a11y_click_events_have_key_events -->
              <!-- svelte-ignore a11y_no_static_element_interactions -->
              <div class="mc-format-row" class:selected={row.selected} onclick={() => v.onMcSelectJob(row.jobId)}>
                <div class="mc-format-col">
                  <div class="mc-format-recipe truncate">
                    <span class="mc-format-order tabular-nums">#{row.orderLabel}</span> {row.recipeLabel}
                  </div>
                  {#if row.destName}
                    <div class="mc-format-sub truncate" title={row.destName}>→ {row.destName}</div>
                  {/if}
                </div>
                <div class="mc-format-col">
                  {#if row.completedWithOut}
                    <div class="mc-format-out tabular-nums" class:is-warn={row.isLarger} class:is-ok={!row.isLarger}>Done · {row.ratioLabel}</div>
                    <div class="mc-format-sub tabular-nums">{row.outSubLabel}</div>
                  {:else}
                    <span class={`badge ${row.statusBadgeClass}`}>{row.statusLabel}</span>
                  {/if}
                </div>
                <div class="mc-format-actions">
                  {#if row.showOutputBtn}
                    <button
                      type="button"
                      class="btn btn-sm btn-secondary"
                      title="Reveal encoded output in file manager"
                      onclick={(e) => { e.stopPropagation(); v.onMcShowOutput(row.jobId); }}
                    >
                      Show Output
                    </button>
                  {/if}
                  {#if row.replaceBtnKind === "done"}
                    <button type="button" class="btn btn-sm btn-replace-done" disabled title="This version replaced the original">Replaced</button>
                  {:else if row.replaceBtnKind === "pending_sibling"}
                    <button type="button" class="btn btn-sm btn-secondary" disabled title={row.replaceBtnTitle}>{row.replaceBtnLabel}</button>
                  {:else if row.replaceBtnKind === "active"}
                    <button
                      type="button"
                      class={`btn btn-sm ${row.replaceBtnClass}`}
                      title={row.replaceBtnTitle}
                      onclick={(e) => { e.stopPropagation(); v.onMcReplace(row.jobId); }}
                    >
                      {row.replaceBtnLabel}
                    </button>
                  {/if}
                </div>
              </div>
            {/each}
          </div>
        {/each}
      </div>
    {/if}
  {:else if v.isLoadingRows}
    <div class="queue-empty-box" role="status">{v.loadingRowsLabel || 'Loading queue details…'}</div>
  {:else if v.visibleCount === 0}
    <div class="queue-empty-box">
      <strong>{v.allQueuedCount === 0 ? "This tab's Queue is empty" : "No queued items match this filter"}</strong>
      <p class="muted" style="font-size:12px;margin:6px 0 12px;">
        {v.allQueuedCount === 0
          ? 'Select videos in this tab\'s Video List and click Start to begin encoding.'
          : "Switch filter pills above to inspect other queued items."}
      </p>
      {#if v.allQueuedCount === 0}
        <button type="button" id="qp-empty-back" class="btn btn-sm btn-primary" onclick={() => v.onEmptyBack()}>
          Browse Videos in This Tab
        </button>
      {/if}
    </div>
  {:else if queuePageState.rowsMount}
    <div id="qp-table-wrap" class="transcode-table-wrap">
      {#key queuePageState.rowsMount.mountKey}
        <QueuePageRows
          bind:this={rowsRef}
          {...queuePageState.rowsMount.initialState}
          onToggle={queuePageState.rowsMount.onToggle}
          onToggleAll={queuePageState.rowsMount.onToggleAll}
          onSelect={queuePageState.rowsMount.onSelect}
          onBatchAction={queuePageState.rowsMount.onBatchAction}
          onAction={queuePageState.rowsMount.onAction}
        />
      {/key}
    </div>
    {#if v.pageCount > 1}
      <div class="inline-row" style="justify-content:center;padding:10px;">
        <button type="button" id="qp-page-previous" class="btn btn-sm btn-secondary" disabled={v.pageNumber <= 1} onclick={() => v.onPreviousPage()}>
          Previous
        </button>
        <span class="muted tabular-nums">Page {v.pageNumber.toLocaleString()} of {v.pageCount.toLocaleString()} · {v.totalDisplayedRows.toLocaleString()} rows</span>
        <button type="button" id="qp-page-next" class="btn btn-sm btn-secondary" disabled={v.pageNumber >= v.pageCount} onclick={() => v.onNextPage()}>
          Next
        </button>
        <button type="button" id="qp-page-last" class="btn btn-sm btn-secondary" disabled={v.pageNumber >= v.pageCount} onclick={() => v.onLastPage()}>
          Last
        </button>
      </div>
    {/if}
  {/if}
{/if}
