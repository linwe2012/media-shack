<script lang="ts">
  import { onMount } from 'svelte';
  import { startApp } from './app';
  import { startPlatform } from './platform';
  import ResourceTabs from './chrome/ResourceTabs.svelte';
  import LineageSourcesDrawer from './chrome/LineageSourcesDrawer.svelte';
  import BrandIcon from './chrome/BrandIcon.svelte';
  import SettingsIcon from './chrome/SettingsIcon.svelte';
  import Overlays from './chrome/Overlays.svelte';
  import ExploreWorkspace from './explore/ExploreWorkspace.svelte';
  import ForwardReady from './explore/ForwardReady.svelte';
  import JobDetails from './setup/JobDetails.svelte';
  import QueueSetup from './setup/QueueSetup.svelte';
  import AddMediaButtons from './components/AddMediaButtons.svelte';
  import EmptyMediaActions from './components/EmptyMediaActions.svelte';
  import ProgressBar from './components/ProgressBar.svelte';
  import SegmentedControl from './components/SegmentedControl.svelte';
  import EncodeQueueRows from './EncodeQueueRows.svelte';
  import DriveOfflineBanner from './encode/DriveOfflineBanner.svelte';
  import MissingFfmpegBanner from './components/MissingFfmpegBanner.svelte';
  import EncodeBanners from './encode/EncodeBanners.svelte';
  import EncodeLoadMoreBar from './encode/EncodeLoadMoreBar.svelte';
  import FilterRulesDrawer from './encode/FilterRulesDrawer.svelte';
  import ColFilterPopover from './encode/ColFilterPopover.svelte';
  import EncodeStatsView from './encode/EncodeStatsView.svelte';
  import QueuePageView from './encode/QueuePageView.svelte';
  import EditWorkspace from './edit/EditWorkspace.svelte';
  import PlaygroundWorkspace from './playground/PlaygroundWorkspace.svelte';
  import RepairWorkspace from './repair/RepairWorkspace.svelte';
  import ModeConfigPanel from './sidebar/ModeConfigPanel.svelte';
  import ModeInspectPanel from './sidebar/ModeInspectPanel.svelte';
  import OrganizeSideRail from './organize/OrganizeSideRail.svelte';
  import OrganizeWorkspace from './organize/OrganizeWorkspace.svelte';
  import LibrarySidebar from './platform/LibrarySidebar.svelte';
  import LibraryInspector from './platform/LibraryInspector.svelte';
  import LibraryContextMenu from './platform/LibraryContextMenu.svelte';
  import BatchOrganizePanel from './platform/BatchOrganizePanel.svelte';
  import { encodeState, type EncodeRowsControllerHandle } from './encode/encode-state.svelte';
  import { chromeState, clearMessages, dismissMessage, markAllMessagesRead } from './chrome/chrome.svelte';
  import { emitAppEvent } from './chrome/events';
  import { settingsView } from './settings-view.svelte';
  import { tasksView } from './tasks-view.svelte';
  import type { BackgroundTaskPolicy } from './tasks-view.svelte';
  import { MODES, WORKSPACE_MODES } from './chrome/modes';

  let encodeRowsRef: EncodeRowsControllerHandle | undefined = $state(undefined);
  $effect(() => {
    const surface = encodeState.rowsSurface;
    const ref = encodeRowsRef ?? null;
    encodeState.rowsController = ref;
    if (ref && surface) {
      surface.onMounted?.(ref);
    }
  });

  const actions = $derived(chromeState.actions);
  const emptyWorkspace = $derived(chromeState.emptyWorkspace);
  const encodeStrip = $derived(chromeState.encodeStrip);
  let encActionsMenuOpen = $state(false);
  let encMetricMenuOpen = $state(false);
  let encColsMenuOpen = $state(false);
  let lineagePopoverOpen = $state(false);
  let runningEncodesPopoverOpen = $state(false);
  let bgTasksPopoverOpen = $state(false);
  let messageCenterOpen = $state(false);
  let messageFilter = $state<'all' | 'errors'>('all');
  let copiedMessageId = $state<number | null>(null);

  const unreadMessagesCount = $derived(chromeState.messages.filter((m) => !m.read).length);
  const unreadErrorCount = $derived(
    chromeState.messages.filter((m) => !m.read && ['warn', 'err', 'error', 'danger'].includes(m.tone)).length,
  );
  const filteredMessages = $derived(
    messageFilter === 'errors'
      ? chromeState.messages.filter((m) => ['warn', 'err', 'error', 'danger'].includes(m.tone))
      : chromeState.messages,
  );

  async function copyCenterMessage(id: number, text: string): Promise<void> {
    try {
      await navigator.clipboard.writeText(text);
      copiedMessageId = id;
      setTimeout(() => {
        if (copiedMessageId === id) copiedMessageId = null;
      }, 1500);
    } catch {
      // Ignore clipboard failures
    }
  }

  const bgManagedTasks = $derived(
    tasksView.tasks.filter((t) => ['queued', 'running', 'paused'].includes(t.state)),
  );
  const bgRunningCount = $derived(
    (chromeState.probeProgress ? 1 : 0)
    + (chromeState.posterWarm?.active ? 1 : 0)
    + (chromeState.previewTask ? 1 : 0)
    + chromeState.footerTasks.length
    + (chromeState.footer.bgLoadingText ? 1 : 0)
    + bgManagedTasks.filter((t) => t.state === 'running').length,
  );
  const bgQueuedCount = $derived(
    bgManagedTasks.filter((t) => t.state === 'queued').length,
  );
  const bgActiveCount = $derived(bgRunningCount + bgQueuedCount);
  const bgPausedCount = $derived(
    bgManagedTasks.filter((t) => t.state === 'paused').length
    + (tasksView.policy.previews_enabled && tasksView.policy.previews_paused ? 1 : 0)
    + (tasksView.policy.probing_enabled && tasksView.policy.probing_paused ? 1 : 0)
    + (tasksView.policy.analysis_enabled && tasksView.policy.analysis_paused ? 1 : 0)
    + (tasksView.policy.ocr_enabled && tasksView.policy.ocr_paused ? 1 : 0)
    + (tasksView.policy.scan_enabled && tasksView.policy.scan_paused ? 1 : 0),
  );
  const bgDisabledCount = $derived(
    (!tasksView.policy.previews_enabled ? 1 : 0)
    + (!tasksView.policy.probing_enabled ? 1 : 0)
    + (!tasksView.policy.analysis_enabled ? 1 : 0)
    + (!tasksView.policy.ocr_enabled ? 1 : 0)
    + (!tasksView.policy.scan_enabled ? 1 : 0),
  );
  const bgAllPaused = $derived(
    (!tasksView.policy.previews_enabled || tasksView.policy.previews_paused)
    && (!tasksView.policy.probing_enabled || tasksView.policy.probing_paused)
    && (!tasksView.policy.analysis_enabled || tasksView.policy.analysis_paused)
    && (!tasksView.policy.ocr_enabled || tasksView.policy.ocr_paused)
    && (!tasksView.policy.scan_enabled || tasksView.policy.scan_paused)
    && bgDisabledCount < 5,
  );
  const bgSummaryLabel = $derived.by(() => {
    if (bgRunningCount > 0) {
      if (bgRunningCount === 1 && bgQueuedCount === 0 && chromeState.posterWarm?.active) {
        return `Previews ${chromeState.posterWarm.done}/${chromeState.posterWarm.total}`;
      }
      if (bgRunningCount === 1 && bgQueuedCount === 0 && chromeState.probeProgress) {
        return `${chromeState.probeProgress.label} ${chromeState.probeProgress.percent}%`;
      }
      return bgQueuedCount > 0
        ? `${bgRunningCount} running · ${bgQueuedCount} queued`
        : `${bgRunningCount} running`;
    }
    if (bgQueuedCount > 0) return `${bgQueuedCount} queued`;
    if (bgPausedCount > 0) return 'Paused';
    if (bgDisabledCount > 0) return `Idle · ${bgDisabledCount} off`;
    return 'Idle';
  });

  function updateBgPolicy(patch: Partial<BackgroundTaskPolicy>): void {
    const next: BackgroundTaskPolicy = { ...tasksView.policy, ...patch };
    emitAppEvent('ms-bg-policy-update', { policy: next });
  }

  const BG_POLICY_ITEMS: Array<{
    key: 'previews' | 'probing' | 'analysis' | 'ocr' | 'scan';
    label: string;
    desc: string;
    enabledKey: keyof BackgroundTaskPolicy;
    pausedKey: keyof BackgroundTaskPolicy;
  }> = [
    { key: 'previews', label: 'Preview Thumbnails', desc: 'Background poster & preview caching', enabledKey: 'previews_enabled', pausedKey: 'previews_paused' },
    { key: 'probing', label: 'Media Probing', desc: 'Background ffprobe metadata inspection', enabledKey: 'probing_enabled', pausedKey: 'probing_paused' },
    { key: 'analysis', label: 'Visual Analysis', desc: 'Filmstrips, hashes & duplicate scan', enabledKey: 'analysis_enabled', pausedKey: 'analysis_paused' },
    { key: 'ocr', label: 'OCR Indexing', desc: 'Frame & subtitle text extraction', enabledKey: 'ocr_enabled', pausedKey: 'ocr_paused' },
    { key: 'scan', label: 'Folder Rescan', desc: 'Background folder & catalog scanning', enabledKey: 'scan_enabled', pausedKey: 'scan_paused' },
  ];

  function taskGroupForManagedTask(taskType: string, category: string): 'previews' | 'probing' | 'analysis' | 'ocr' | 'scan' {
    const tt = taskType.toLowerCase();
    const cat = category.toLowerCase();
    if (tt.includes('ocr') || cat.includes('ocr')) return 'ocr';
    if (tt.includes('dedup') || tt.includes('similar') || tt.includes('visual') || cat.includes('duplicates') || cat.includes('analysis')) return 'analysis';
    if (tt.includes('poster') || tt.includes('preview') || cat.includes('preview')) return 'previews';
    if (tt.includes('probe') || cat.includes('probe')) return 'probing';
    if (tt.includes('scan') || cat.includes('catalog') || cat.includes('scan')) return 'scan';
    return 'analysis';
  }

  function formatBgLastRun(key: 'previews' | 'probing' | 'analysis' | 'ocr' | 'scan', runningNow: boolean): string {
    if (runningNow) return 'Running now';
    let best = chromeState.bgLastRunAt[key] ?? 0;
    for (const t of tasksView.tasks) {
      if (taskGroupForManagedTask(t.task_type, t.category) === key) {
        const ts = t.completed_at ?? t.updated_at ?? 0;
        if (ts > best) best = ts;
      }
    }
    if (!best) return 'Last ran: Never';
    const now = Math.floor(Date.now() / 1000);
    const diff = Math.max(0, now - best);
    const d = new Date(best * 1000);
    const hhmm = d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', hour12: false });
    if (diff < 60) return 'Last ran just now';
    if (diff < 3600) return `Last ran ${Math.floor(diff / 60)}m ago · ${hhmm}`;
    if (diff < 86400) return `Last ran ${Math.floor(diff / 3600)}h ago · ${hhmm}`;
    const dayStr = d.toLocaleDateString([], { month: 'short', day: 'numeric' });
    return `Last ran ${dayStr} · ${hhmm}`;
  }

  $effect(() => {
    if (!chromeState.lineage || !settingsView.showStatusBar) {
      lineagePopoverOpen = false;
    }
  });

  $effect(() => {
    if (chromeState.runningEncodes.length === 0 || !settingsView.showStatusBar) {
      runningEncodesPopoverOpen = false;
    }
  });

  $effect(() => {
    if (!settingsView.showStatusBar) {
      bgTasksPopoverOpen = false;
      messageCenterOpen = false;
    }
  });

  function openSettingsTab(): void {
    emitAppEvent('ms-open-settings-tab');
    emitAppEvent('ms-request-switch-view', { view: 'settings' });
  }

  onMount(() => {
    startApp();
    startPlatform();
  });
</script>

<svelte:window
  onclick={() => {
    if (encActionsMenuOpen) encActionsMenuOpen = false;
    if (encMetricMenuOpen) encMetricMenuOpen = false;
    if (encColsMenuOpen) encColsMenuOpen = false;
    if (lineagePopoverOpen) lineagePopoverOpen = false;
    if (runningEncodesPopoverOpen) runningEncodesPopoverOpen = false;
    if (bgTasksPopoverOpen) bgTasksPopoverOpen = false;
    if (messageCenterOpen) messageCenterOpen = false;
  }}
  onkeydown={(e) => {
    if (e.key === 'Escape') {
      if (encActionsMenuOpen) encActionsMenuOpen = false;
      if (encMetricMenuOpen) encMetricMenuOpen = false;
      if (encColsMenuOpen) encColsMenuOpen = false;
      if (lineagePopoverOpen) lineagePopoverOpen = false;
      if (runningEncodesPopoverOpen) runningEncodesPopoverOpen = false;
      if (bgTasksPopoverOpen) bgTasksPopoverOpen = false;
      if (messageCenterOpen) messageCenterOpen = false;
    }
  }}
/>


  <div id="app" class="app-shell">
    <!-- Unified Chrome-Style Top Header (First-Class Resource Tabs) -->
    <header id="chrome-header" class="chrome-header" data-tauri-drag-region>
      <div class="chrome-strip" data-tauri-drag-region>
        <div class="brand-icon-wrap" aria-hidden="true" data-tauri-drag-region>
          <BrandIcon size={25} />
        </div>

        <ResourceTabs />

        <button id="btn-new-queue" class="btn btn-tab-add" type="button" title="New independent resource tab" aria-label="New tab">
          <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1"><path stroke-linecap="round" stroke-linejoin="round" d="M12 5v14m7-7H5"/></svg>
        </button>
        <div class="chrome-drag-spacer" data-tauri-drag-region aria-hidden="true"></div>
      </div>

      <div class="chrome-right" data-tauri-drag-region>
        <button id="btn-update-pill" class="btn btn-sm update-pill-btn hidden" type="button" title="Download, install, and restart Media Shack">
          <span id="update-pill-fill" class="update-pill-fill" style="width:0%;"></span>
          <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1" style="position:relative;z-index:1;"><path stroke-linecap="round" stroke-linejoin="round" d="M12 3v12m0 0 4.5-4.5M12 15 7.5 10.5M4.5 18.75h15"/></svg>
          <span id="lbl-update-pill" style="position:relative;z-index:1;">Update &amp; Restart</span>
        </button>


        {#if !settingsView.showStatusBar}
          <button
            id="btn-open-settings-tab"
            class="btn btn-sm panel-toggle-btn icon-only-btn"
            class:active={Boolean(chromeState.settings?.active)}
            type="button"
            title="Open Settings Tab (Theme, Accent, Updates, FFmpeg, Privacy)"
            aria-label="Settings"
            onclick={openSettingsTab}
          >
            <SettingsIcon />
          </button>
        {/if}
      </div>
      <div id="window-controls-slot" class="window-controls-slot" data-tauri-decorum-tb></div>
    </header>

    <!-- ================================================================== -->
    <!-- HERO VIEW: FIRST-CLASS RESOURCE TABS (Explore / Transcode / Organize / Repair) -->
    <!-- ================================================================== -->
    <div id="view-transcode" class="nav-view">
      <!-- Streamlined Connected Action Bar -->
      <section class="action-bar" aria-label="Tab Mode and Resource Actions">
        <div class="action-bar-left">
          <div id="tab-mode-switcher" class="mode-switcher" role="tablist" aria-label="Tab action mode">
            <button data-tab-mode="explore" role="tab" aria-selected={actions.mode === "explore"} class="tab-mode-btn" class:active={actions.mode === "explore"} type="button">
              <svg width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.9" viewBox="0 0 24 24" aria-hidden="true"><path stroke-linecap="round" stroke-linejoin="round" d="m21 21-5.197-5.197m0 0A7.5 7.5 0 1 0 5.196 5.196a7.5 7.5 0 0 0 10.607 10.607Z"/></svg>
              <span>Explore</span>
            </button>
            <button data-tab-mode="encode" role="tab" aria-selected={actions.mode === "encode"} class="tab-mode-btn" class:active={actions.mode === "encode"} type="button">
              <svg width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.9" viewBox="0 0 24 24" aria-hidden="true"><path stroke-linecap="round" stroke-linejoin="round" d="M3.75 13.5l10.5-11.25L12 10.5h8.25L9.75 21.75 12 13.5H3.75z"/></svg>
              <span>Transcode</span>
            </button>
            <button data-tab-mode="playground" role="tab" aria-selected={actions.mode === "playground"} class="tab-mode-btn" class:active={actions.mode === "playground"} type="button">
              <svg width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.9" viewBox="0 0 24 24" aria-hidden="true"><path stroke-linecap="round" stroke-linejoin="round" d={MODES.playground.iconPath}/></svg>
              <span>Playground</span>
            </button>
            <button data-tab-mode="edit" role="tab" aria-selected={actions.mode === "edit"} class="tab-mode-btn" class:active={actions.mode === "edit"} type="button">
              <svg width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.9" viewBox="0 0 24 24" aria-hidden="true"><path stroke-linecap="round" stroke-linejoin="round" d={MODES.edit.iconPath}/></svg>
              <span>Edit</span>
            </button>
            <button data-tab-mode="organize" role="tab" aria-selected={actions.mode === "organize"} class="tab-mode-btn" class:active={actions.mode === "organize"} type="button">
              <svg width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.9" viewBox="0 0 24 24" aria-hidden="true"><path stroke-linecap="round" stroke-linejoin="round" d="M3.75 9.776c.112-.017.227-.026.344-.026h15.812c.117 0 .232.009.344.026m-16.5 0a2.25 2.25 0 0 0-1.883 2.542l.857 6a2.25 2.25 0 0 0 2.227 1.932H19.05a2.25 2.25 0 0 0 2.227-1.932l.857-6a2.25 2.25 0 0 0-1.883-2.542m-16.5 0V6A2.25 2.25 0 0 1 6 3.75h3.879a1.5 1.5 0 0 1 1.06.44l2.122 2.12a1.5 1.5 0 0 0 1.06.44H18A2.25 2.25 0 0 1 20.25 9v.776"/></svg>
              <span>Organize</span>
            </button>
            <button data-tab-mode="repair" role="tab" aria-selected={actions.mode === "repair"} class="tab-mode-btn" class:active={actions.mode === "repair"} type="button">
              <svg width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.9" viewBox="0 0 24 24" aria-hidden="true"><path stroke-linecap="round" stroke-linejoin="round" d={MODES.repair.iconPath}/></svg>
              <span>Repair</span>
            </button>
          </div>

          <AddMediaButtons filesId="btn-add-files" folderId="btn-add-folder" />
        </div>

        <div class="action-bar-right">
          <div id="filter-pills-container" class="inline-row">
            {#if actions.reviewCount > 0}
              <button type="button" class="pill-filter-btn" class:active={actions.reviewActive} onclick={actions.toggleReview}>
                {actions.reviewCount} need review
              </button>
            {/if}
          </div>

          <button id="btn-forward-tab" class="btn btn-secondary btn-sm action-icon-btn" disabled={actions.forwardDisabled} type="button" aria-label={actions.forwardCount > 0 ? `Forward ${actions.forwardCount} selected` : "Forward selected items"} title={actions.forwardCount > 0 ? `Forward ${actions.forwardCount} selected item${actions.forwardCount === 1 ? "" : "s"} to another tab` : "Select items to forward to another tab"}>
            <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M14.536 21.686a.5.5 0 0 0 .937-.024l6.5-19a.496.496 0 0 0-.635-.635l-19 6.5a.5.5 0 0 0-.024.937l7.93 3.18a2 2 0 0 1 1.112 1.11z"/><path d="m21.854 2.147-10.94 10.939"/></svg>
          </button>

          <button id="btn-delete-selected" class="btn btn-danger-outline btn-sm action-icon-btn" class:hidden={actions.forwardCount === 0} type="button" aria-label={`Delete ${actions.forwardCount} selected source video${actions.forwardCount === 1 ? "" : "s"}`} title={`Delete ${actions.forwardCount} selected source video${actions.forwardCount === 1 ? "" : "s"} (Trash or Permanent)`}>
            <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 6h18"/><path d="M19 6v14c0 1-1 2-2 2H7c-1 0-2-1-2-2V6"/><path d="M8 6V4c0-1 1-2 2-2h4c1 0 2 1 2 2v2"/></svg>
          </button>

          <button id="btn-view-encode-stats" class="btn btn-secondary btn-sm action-icon-btn" class:hidden={!actions.statsLabel} class:active={actions.statsActive} aria-pressed={actions.statsActive} aria-label={actions.statsActive ? "Back to Video List" : "Stats & Graphs"} type="button" title={actions.statsActive ? "Back to Video List" : "Stats & Graphs"}>
            <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 3v18h18"/><path d="M18 17V9"/><path d="M13 17V5"/><path d="M8 17v-3"/></svg>
          </button>
          <button id="btn-view-encode-queue" class="btn btn-secondary btn-sm" class:hidden={!actions.queueLabel || Boolean(encodeStrip)} class:active={actions.queueActive} type="button" title="Show this tab's Encode Queue">{actions.queueLabel || "Queue (0)"}</button>
          <button id="btn-pause-after" class="btn btn-sm btn-secondary" class:hidden={!actions.pauseLabel || Boolean(encodeStrip)} type="button">{actions.pauseLabel}</button>
          <button id="btn-cancel-current" class="btn btn-sm btn-danger-outline" class:hidden={!actions.pauseLabel || Boolean(encodeStrip)} type="button">Cancel file</button>
          <button id="btn-start-queue" class="btn btn-primary btn-sm primary-cta-btn" class:hidden={actions.startHidden} disabled={actions.startDisabled || Boolean(chromeState.queueLaunch)} title={chromeState.queueLaunch || (actions.startDisabled ? (actions.startLabel.startsWith('Waiting') ? 'Waiting for video metadata (ffprobe) to finish' : 'Select one or more videos in the list to start encoding') : actions.startLabel)} type="button">{chromeState.queueLaunch ? "Preparing…" : actions.startLabel}</button>
          <button id="btn-toggle-inspector" class="btn btn-secondary btn-sm action-icon-btn" type="button" title="Toggle Side Panel" aria-label="Toggle Side Panel" aria-expanded="true">
            <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M15 4v16"/></svg>
          </button>
        </div>
      </section>

      <!-- Workspace Body: Left/Center Resources + Smart Contextual Right Sidebar -->
      <div class="ws-body">
        <main class="ws-main">
          <!-- Resource Bundle / Pipeline Lineage Strip (shown inline only when bottom status bar is hidden) -->
          <div id="resource-lineage-bar" class="lineage-bar" class:hidden={!chromeState.lineage || settingsView.showStatusBar}>
            <div class="lineage-bar-row">
              <div class="lineage-left">
                {#if chromeState.lineage && chromeState.lineage.sources.length > 0}
                  <button
                    id="btn-lineage-expand"
                    type="button"
                    class="lineage-expand-btn"
                    aria-expanded={chromeState.lineage.expanded}
                    title={chromeState.lineage.expanded ? "Hide added folders and files" : "Show added folders and files"}
                    onclick={chromeState.lineage.toggleExpanded}
                  >
                    <svg class="lineage-chevron" class:open={chromeState.lineage.expanded} width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="9 18 15 12 9 6" /></svg>
                  </button>
                {/if}
                {#if chromeState.lineage && !chromeState.lineage.expanded}
                  <svg width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.9" viewBox="0 0 24 24"><path stroke-linecap="round" stroke-linejoin="round" d="M2.25 12.75V12A2.25 2.25 0 0 1 4.5 9.75h15A2.25 2.25 0 0 1 21.75 12v.75m-8.69-6.44-2.12-2.12a1.5 1.5 0 0 0-1.061-.44H4.5A2.25 2.25 0 0 0 2.25 6v12a2.25 2.25 0 0 0 2.25 2.25h15A2.25 2.25 0 0 0 21.75 18V9a2.25 2.25 0 0 0-2.25-2.25h-5.379a1.5 1.5 0 0 1-1.06-.44Z"/></svg>
                  <span id="resource-lineage-text" class="truncate">
                    {#if chromeState.lineage.forwardedFrom}
                      <span class="badge" style:margin-right="6px">← Forwarded from {chromeState.lineage.forwardedFrom}</span>
                    {/if}
                    <span>{chromeState.lineage.source}</span>
                  </span>
                {:else if chromeState.lineage?.forwardedFrom}
                  <span class="badge">← Forwarded from {chromeState.lineage.forwardedFrom}</span>
                {/if}
                {#if chromeState.lineage && (chromeState.lineage.sources.length > 1 || chromeState.lineage.expanded)}
                  <button
                    type="button"
                    class="lineage-count-pill"
                    onclick={chromeState.lineage.toggleExpanded}
                  >{chromeState.lineage.sources.length} {chromeState.lineage.sources.length === 1 ? "source" : "sources"}</button>
                {/if}
              </div>
              <div class="lineage-right">
                <span id="resource-lineage-meta" class="tabular-nums muted">{chromeState.lineage?.summary}</span>
                {#if chromeState.lineage}
                  <button
                    id="btn-lineage-rescan"
                    type="button"
                    class="lineage-rescan-btn"
                    class:is-folded={!chromeState.lineage.expanded}
                    class:is-rescanning={chromeState.lineage.rescanning}
                    title={chromeState.lineage.rescanning && (chromeState.lineage.rescanStage || chromeState.lineage.rescanDetail)
                      ? [chromeState.lineage.rescanStage, chromeState.lineage.rescanDetail].filter(Boolean).join(" — ")
                      : "Delta-rescan all attached folders for new, changed, or removed files"}
                    onclick={chromeState.lineage.rescanning ? chromeState.lineage.cancelRescan : chromeState.lineage.rescan}
                  >
                    {#if chromeState.lineage.rescanning && chromeState.lineage.rescanPercent !== null}
                      <span class="lineage-rescan-fill" style:width={`${Math.max(4, Math.min(100, chromeState.lineage.rescanPercent))}%`}></span>
                    {/if}
                    {#if chromeState.lineage.rescanning}
                      <svg class="ms-spinner" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.3" aria-hidden="true"><path d="M21 12a9 9 0 1 1-6.219-8.56" stroke-linecap="round" /></svg>
                      <span class="lineage-rescan-label">Stop · {chromeState.lineage.rescanPercent !== null ? `${chromeState.lineage.rescanStage || "Rescanning"} ${chromeState.lineage.rescanPercent}%` : `${chromeState.lineage.rescanStage || "Rescanning"}…`}</span>
                    {:else}
                      <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M21 12a9 9 0 1 1-2.64-6.36" /><polyline points="21 3 21 9 15 9" /></svg>
                      <span class="lineage-rescan-label">{chromeState.lineage.sources.length > 1 ? "Rescan All" : "Rescan"}</span>
                    {/if}
                  </button>
                {/if}
              </div>
            </div>
            {#if chromeState.lineage && chromeState.lineage.expanded && chromeState.lineage.sources.length > 0}
              <LineageSourcesDrawer
                queueId={chromeState.lineage.queueId}
                sources={chromeState.lineage.sources}
              />
            {/if}
            {#if chromeState.lineage && (chromeState.lineage.rescanning || chromeState.lineage.sources.some((s) => s.rescanning))}
              <div class="stats-prog-banner" style="margin-top:6px;">
                <div class="inline-row" style="justify-content:space-between;gap:10px;">
                  <div class="inline-row" style="gap:8px;min-width:0;flex:1;">
                    <svg class="ms-spinner" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.3" aria-hidden="true"><path d="M21 12a9 9 0 1 1-6.219-8.56" stroke-linecap="round" /></svg>
                    <strong style="font-size:12px;white-space:nowrap;">{chromeState.lineage.rescanStage || "Rescanning folders"}</strong>
                    {#if chromeState.lineage.rescanDetail}
                      <span class="mono muted truncate" style="font-size:11px;" title={chromeState.lineage.rescanDetail}>{chromeState.lineage.rescanDetail}</span>
                    {/if}
                  </div>
                  {#if chromeState.lineage.rescanPercent !== null}
                    <span class="tabular-nums muted" style="font-size:11px;white-space:nowrap;">{chromeState.lineage.rescanPercent}%</span>
                  {/if}
                </div>
                {#if chromeState.lineage.rescanPercent !== null}
                  <ProgressBar
                    pct={Math.max(4, Math.min(100, chromeState.lineage.rescanPercent))}
                    height={4}
                    ariaLabel="Folder rescan progress"
                    className="stats-prog-track"
                    style="margin-top:4px;"
                  />
                {/if}
              </div>
            {/if}
          </div>

          <div id="import-scan-banner" class="stats-prog-banner" class:hidden={!chromeState.importScan}>
            <div class="inline-row" style="justify-content:space-between;gap:10px;">
              <div class="inline-row" style="gap:8px;min-width:0;flex:1;">
                <svg class="ms-spinner" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.3" aria-hidden="true"><path d="M21 12a9 9 0 1 1-6.219-8.56" stroke-linecap="round" /></svg>
                <strong class="truncate" style="font-size:12px;">{chromeState.importScan?.label}</strong>
                <span class="mono muted truncate" style="font-size:11px;">{chromeState.importScan?.file}</span>
              </div>
              <div class="inline-row" style="gap:8px;flex-shrink:0;">
                <span class="tabular-nums muted" style="font-size:11.5px;font-weight:600;">{chromeState.importScan?.percent ?? 0}%</span>
                <button type="button" class="btn btn-ghost btn-sm" onclick={() => chromeState.importScan?.cancel()}>Cancel</button>
              </div>
            </div>
            <ProgressBar
              pct={Math.max(4, chromeState.importScan?.percent ?? 0)}
              height={4}
              ariaLabel="Import scan progress"
              className="stats-prog-track"
            />
          </div>

          {#if chromeState.workspaceLoad}
            {@const load = chromeState.workspaceLoad}
            {#if load.error}
              <div id="workspace-load-error" class="workspace-load" role="alert">
                <strong>Could not load “{load.queueName}”</strong>
                <span class="muted">{load.error}</span>
                <button id="workspace-retry" class="btn btn-secondary btn-sm" type="button" onclick={load.retry}>Retry</button>
              </div>
            {:else}
              <div id="workspace-loading" class="workspace-load muted" role="status">Loading “{load.queueName}”…</div>
            {/if}
          {/if}

          <!-- Empty State Drop Zone -->
          <div id="empty-drop-state" class="empty-drop hidden">
            <div class="empty-card">
              <div class="empty-icon-box">
                <svg width="28" height="28" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" aria-hidden="true">
                  <path d="M12 16V4m0 0l-4 4m4-4l4 4" stroke-linecap="round" stroke-linejoin="round"/>
                  <path d="M4 17v2a2 2 0 002 2h12a2 2 0 002-2v-2" stroke-linecap="round"/>
                </svg>
              </div>
              <h2 id="empty-drop-title">{emptyWorkspace ? `Attach videos or a folder to "${emptyWorkspace.queueName}"` : "Attach videos or a folder to this tab"}</h2>
              <p id="empty-defaults-summary" class="muted">{emptyWorkspace ? `Active mode: ${MODES[emptyWorkspace.mode].fullLabel} — ${MODES[emptyWorkspace.mode].desc}` : "Attach resources once, switch modes freely, and forward items to other tabs."}</p>

              <div id="empty-mode-picker" class="empty-mode-grid">
                {#if emptyWorkspace}
                  {#each WORKSPACE_MODES as mode (mode)}
                    {@const meta = MODES[mode]}
                    <button type="button" data-empty-mode={mode} class="empty-mode-card" class:active={mode === emptyWorkspace.mode} onclick={() => chromeState.emptyWorkspace?.select(mode)}>
                      <div class="inline-row" style="gap:6px;font-size:12px;font-weight:600;">
                        <svg aria-hidden="true" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" viewBox="0 0 24 24">
                          <path stroke-linecap="round" stroke-linejoin="round" d={meta.iconPath}/>
                        </svg>
                        <span>{meta.label}</span>
                      </div>
                      <div class="muted" style="font-size:10.5px;margin-top:4px;line-height:1.35;">{meta.desc}</div>
                    </button>
                  {/each}
                {/if}
              </div>

              <EmptyMediaActions folderId="btn-empty-folder" filesId="btn-empty-files" />
            </div>
          </div>

          <DriveOfflineBanner />
          <MissingFfmpegBanner />

          <!-- Mode A: Explore & Triage -->
          <ExploreWorkspace />

          <!-- Mode B: Transcode Queue (Unified Selection Table + Per-Tab Queue) -->
          <section id="mode-view-encode" class="mode-view hidden" aria-label="Transcode Queue">
            {#if encodeStrip && encodeStrip.subView !== 'stats'}
              <div id="encode-strip-bar" class="encode-strip-bar" role="region" aria-label="Videos and Queue Switcher">
                <div class="encode-strip-left">
                  <div class="mode-switcher encode-strip-seg" role="tablist" aria-label="Transcode view">
                    <button
                      id="btn-strip-videos"
                      type="button"
                      role="tab"
                      aria-selected={encodeStrip.subView === 'list'}
                      class="tab-mode-btn"
                      class:active={encodeStrip.subView === 'list'}
                      onclick={encodeStrip.selectVideos}
                    >
                      <span>Videos</span>
                      <span class="encode-strip-cnt tabular-nums">{encodeStrip.videosCount.toLocaleString()}</span>
                    </button>
                    <button
                      id="btn-strip-queue"
                      type="button"
                      role="tab"
                      aria-selected={encodeStrip.subView === 'queue'}
                      class="tab-mode-btn"
                      class:active={encodeStrip.subView === 'queue'}
                      onclick={encodeStrip.selectQueue}
                    >
                      {#if encodeStrip.isRunning || encodeStrip.activeCount > 0}
                        <span class="encode-strip-dot" aria-hidden="true"></span>
                      {/if}
                      <span>Queue</span>
                      <span class="encode-strip-cnt is-queue tabular-nums" class:has-items={encodeStrip.queueCount > 0}>{encodeStrip.queueCount.toLocaleString()}</span>
                    </button>
                  </div>
                </div>

                {#if encodeStrip.queueCount > 0}
                  <div class="encode-strip-progress" data-encode-strip-progress>
                    <div class="encode-strip-prog-item" class:is-idle={!encodeStrip.isRunning} title={`Current: ${encodeStrip.curTitle} (${encodeStrip.curStat})`}>
                      {#if encodeStrip.isRunning}
                        <span class="encode-strip-prog-lbl">Current</span>
                        <div class="encode-strip-track">
                          <div class={`encode-strip-fill ${encodeStrip.curTone}`} data-strip-cur-fill style:width={`${Math.max(0, Math.min(100, encodeStrip.curPct)).toFixed(1)}%`}></div>
                        </div>
                      {/if}
                      <span class="encode-strip-pct tabular-nums" data-strip-cur-stat>{encodeStrip.curStat}</span>
                    </div>
                    <span class="encode-strip-sep" aria-hidden="true">·</span>
                    <div class="encode-strip-prog-item" title={`Total: ${encodeStrip.doneCount}/${encodeStrip.queueCount} done (${encodeStrip.totStat})`}> 
                      <span class="encode-strip-prog-lbl tabular-nums" data-strip-tot-count>{encodeStrip.doneCount}/{encodeStrip.queueCount} done</span>
                      <div class="encode-strip-track is-segmented">
                        <div class="encode-strip-seg-fill is-ok" data-strip-tot-ok style:width={`${encodeStrip.totOkPct.toFixed(2)}%`}></div>
                        <div class="encode-strip-seg-fill is-active" data-strip-tot-active style:width={`${encodeStrip.totActivePct.toFixed(2)}%`}></div>
                        <div class="encode-strip-seg-fill is-err" data-strip-tot-err style:width={`${encodeStrip.totErrPct.toFixed(2)}%`}></div>
                        <div class="encode-strip-seg-fill is-warn" data-strip-tot-warn style:width={`${encodeStrip.totWarnPct.toFixed(2)}%`}></div>
                      </div>
                      <span class="encode-strip-pct is-ok tabular-nums" data-strip-tot-stat>{encodeStrip.totStat}</span>
                      {#if encodeStrip.savedLabel}
                        <span class="encode-strip-saved tabular-nums" data-strip-saved>· {encodeStrip.savedLabel}</span>
                      {/if}
                    </div>
                  </div>
                {/if}

                <div class="encode-strip-right">
                  {#if encodeStrip.isRunning}
                    <button
                      id="btn-strip-pause"
                      type="button"
                      class="btn btn-sm btn-secondary"
                      class:active={encodeStrip.pauseScheduled}
                      aria-pressed={encodeStrip.pauseScheduled}
                      onclick={encodeStrip.pauseAfter}
                      title={encodeStrip.pauseScheduled ? 'Cancel pausing after the current file' : 'Pause queue after the current file finishes'}
                    >
                      <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" aria-hidden="true"><rect x="6" y="4" width="4" height="16" rx="1"/><rect x="14" y="4" width="4" height="16" rx="1"/></svg>
                      <span>{encodeStrip.pauseScheduled ? 'Cancel Pause' : 'Pause After'}</span>
                    </button>
                  {:else if encodeStrip.hasPausedWaiting}
                    <button
                      id="btn-strip-resume"
                      type="button"
                      class="btn btn-sm btn-primary"
                      onclick={encodeStrip.resumeQueue}
                      title="Resume queued encodes"
                    >
                      <svg width="12" height="12" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M8 5v14l11-7z"/></svg>
                      <span>Resume</span>
                    </button>
                  {/if}
                  {#if encodeStrip.activeCount > 0}
                    <button
                      id="btn-strip-stop"
                      type="button"
                      class="btn btn-sm btn-danger-outline"
                      onclick={encodeStrip.stopAll}
                      title="Stop all active and queued jobs in this tab"
                    >
                      <svg width="11" height="11" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><rect x="5" y="5" width="14" height="14" rx="2.5"/></svg>
                      <span>Stop</span>
                    </button>
                  {/if}
                  {#if encodeStrip.reviewCount > 0}
                    <button
                      id="btn-strip-review"
                      type="button"
                      class="btn btn-sm btn-secondary"
                      onclick={encodeStrip.openReview}
                      title="Review originals and encoded outputs"
                    >
                      <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7-10-7-10-7Z"/><circle cx="12" cy="12" r="3"/></svg>
                      <span>Review ({encodeStrip.reviewCount})</span>
                    </button>
                  {/if}
                </div>
              </div>
            {/if}
            <div id="tab-encode-list-view" class="tab-encode-subview">
              <EncodeBanners />
              <div id="queue-controls-bar" class="queue-controls-bar enc-unified-bar">
                <div class="enc-unified-left">
                  <div class="enc-search-wrap">
                    <svg class="enc-search-icon" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="11" cy="11" r="8"/><line x1="21" y1="21" x2="16.65" y2="16.65"/></svg>
                    <input id="enc-search-input" class="enc-search-input" type="search" aria-label="Search transcode files" placeholder="Search file name…" autocomplete="off" />
                    <div id="enc-search-mode-seg" class="enc-search-mode-seg" role="group" aria-label="Search target">
                      <button type="button" class="enc-mode-btn active" data-search-mode="name" title="Match file name only">Name</button>
                      <button type="button" class="enc-mode-btn" data-search-mode="path" title="Match full file path">Path</button>
                      <button type="button" class="enc-mode-btn" data-search-mode="regex" aria-label="Regular expression search" title="Match regular expression (against full path)">.*</button>
                    </div>
                  </div>
                  <button id="btn-more-filters" class="btn btn-sm btn-secondary" type="button" aria-expanded={Boolean(encodeState.filterDrawer?.open)}>
                    <span id="lbl-more-filters">Filters</span>
                    <svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="6 9 12 15 18 9"/></svg>
                  </button>
                  <div id="enc-active-chips" class="enc-active-chips">
                    {#each encodeState.activeChips as chip (chip.key)}
                      <span class="enc-chip" class:is-exclude={chip.tone === 'exclude'} class:is-error={chip.tone === 'error'}>
                        <button
                          type="button"
                          class="enc-chip-edit"
                          title={`Change filter: ${chip.label}`}
                          onclick={(e) => { e.stopPropagation(); encodeState.onEditChip(chip.col, e.currentTarget); }}
                        >
                          <span>{chip.label}</span>
                          <span class="enc-chip-caret" aria-hidden="true">▾</span>
                        </button>
                        <button
                          type="button"
                          class="enc-chip-clear"
                          title={`Remove filter: ${chip.label}`}
                          aria-label={`Remove filter: ${chip.label}`}
                          onclick={(e) => { e.stopPropagation(); encodeState.onClearChip(chip.key); }}
                        >
                          ×
                        </button>
                      </span>
                    {/each}
                    {#if encodeState.activeChips.length > 1}
                      <button
                        type="button"
                        id="enc-chips-clear-all"
                        class="btn btn-sm btn-ghost"
                        onclick={() => encodeState.onClearAllChips()}
                      >
                        Clear all
                      </button>
                    {/if}
                  </div>
                  <span id="lbl-queue-filter-bar" class="tabular-nums muted hidden"></span>
                </div>
                <div class="enc-unified-right">
                  <div class="mode-switcher mode-switcher-sm" role="group" aria-label="Transcode display mode">
                    <button id="btn-enc-view-list" type="button" class="tab-mode-btn enc-icon-btn active" aria-pressed="true" title="List view" aria-label="List view">
                      <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><line x1="8" y1="6" x2="21" y2="6"/><line x1="8" y1="12" x2="21" y2="12"/><line x1="8" y1="18" x2="21" y2="18"/><line x1="3" y1="6" x2="3.01" y2="6"/><line x1="3" y1="12" x2="3.01" y2="12"/><line x1="3" y1="18" x2="3.01" y2="18"/></svg>
                    </button>
                    <button id="btn-enc-view-gallery" type="button" class="tab-mode-btn enc-icon-btn" aria-pressed="false" title="Gallery view" aria-label="Gallery view">
                      <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="3" width="7" height="7" rx="1"/><rect x="14" y="3" width="7" height="7" rx="1"/><rect x="3" y="14" width="7" height="7" rx="1"/><rect x="14" y="14" width="7" height="7" rx="1"/></svg>
                    </button>
                  </div>
                  <div id="lbl-enc-columns" class="qp-row-menu-wrap">
                    <button
                      id="btn-enc-columns"
                      type="button"
                      class="btn btn-sm btn-secondary metric-bar-trigger"
                      class:active={encColsMenuOpen}
                      aria-haspopup="menu"
                      aria-expanded={encColsMenuOpen}
                      aria-label="Configure visible table columns"
                      title="Configure visible table columns"
                      onclick={(e) => { e.stopPropagation(); encActionsMenuOpen = false; encMetricMenuOpen = false; encColsMenuOpen = !encColsMenuOpen; }}
                    >
                      <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="3" width="18" height="18" rx="2"/><line x1="12" y1="3" x2="12" y2="21"/></svg>
                      <svg width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="6 9 12 15 18 9"/></svg>
                    </button>
                    <div
                      class="qp-row-menu"
                      class:hidden={!encColsMenuOpen}
                      role="menu"
                      tabindex="-1"
                      onclick={(e) => e.stopPropagation()}
                      onkeydown={(e) => { if (e.key === 'Escape') encColsMenuOpen = false; }}
                    >
                      <button type="button" class="qp-row-menu-item" data-enc-col="rowNum" role="menuitemcheckbox" aria-checked="true">Row #</button>
                      <button type="button" class="qp-row-menu-item" data-enc-col="preview" role="menuitemcheckbox" aria-checked="true">Preview</button>
                      <button type="button" class="qp-row-menu-item" data-enc-col="codec" role="menuitemcheckbox" aria-checked="true">Codec</button>
                      <button type="button" class="qp-row-menu-item" data-enc-col="res" role="menuitemcheckbox" aria-checked="true">Resolution</button>
                      <button type="button" class="qp-row-menu-item" data-enc-col="duration" role="menuitemcheckbox" aria-checked="true">Duration</button>
                      <button type="button" class="qp-row-menu-item" data-enc-col="size" role="menuitemcheckbox" aria-checked="true">Size</button>
                      <button type="button" class="qp-row-menu-item" data-enc-col="bitrate" role="menuitemcheckbox" aria-checked="true">Bitrate</button>
                      <button type="button" class="qp-row-menu-item" data-enc-col="status" role="menuitemcheckbox" aria-checked="true">Status</button>
                    </div>
                  </div>
                  <div id="lbl-enc-metric-bar" class="qp-row-menu-wrap metric-bar-menu-wrap hidden">
                    <button
                      id="btn-enc-metric-bar"
                      type="button"
                      class="btn btn-sm btn-secondary metric-bar-trigger"
                      aria-haspopup="menu"
                      aria-expanded={encMetricMenuOpen}
                      aria-label="Progress bar target"
                      title="Progress bar: Size"
                      onclick={(e) => { e.stopPropagation(); encActionsMenuOpen = false; encColsMenuOpen = false; encMetricMenuOpen = !encMetricMenuOpen; }}
                    >
                      <span id="enc-metric-bar-icon" class="metric-bar-icon-slot" aria-hidden="true">
                        <svg data-bar-icon="size" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><ellipse cx="12" cy="5" rx="9" ry="3"/><path d="M3 5v14a9 3 0 0 0 18 0V5"/><path d="M3 12a9 3 0 0 0 18 0"/></svg>
                        <svg data-bar-icon="bitrate" class="hidden" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M22 12h-4l-3 9L9 3l-3 9H2"/></svg>
                        <svg data-bar-icon="duration" class="hidden" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><polyline points="12 6 12 12 16 14"/></svg>
                        <svg data-bar-icon="off" class="hidden" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><line x1="4.93" y1="4.93" x2="19.07" y2="19.07"/></svg>
                      </span>
                      <svg width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="6 9 12 15 18 9"/></svg>
                    </button>
                    <div
                      class="qp-row-menu metric-bar-menu"
                      class:hidden={!encMetricMenuOpen}
                      role="menu"
                      tabindex="-1"
                      onclick={() => { encMetricMenuOpen = false; }}
                      onkeydown={(e) => { if (e.key === 'Escape') encMetricMenuOpen = false; }}
                    >
                      <button type="button" role="menuitemradio" aria-checked="true" class="qp-row-menu-item metric-bar-opt active" data-enc-metric-bar="size">
                        <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><ellipse cx="12" cy="5" rx="9" ry="3"/><path d="M3 5v14a9 3 0 0 0 18 0V5"/><path d="M3 12a9 3 0 0 0 18 0"/></svg>
                        <span>Size</span>
                        <span class="metric-bar-chk" aria-hidden="true">✓</span>
                      </button>
                      <button type="button" role="menuitemradio" aria-checked="false" class="qp-row-menu-item metric-bar-opt" data-enc-metric-bar="bitrate">
                        <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M22 12h-4l-3 9L9 3l-3 9H2"/></svg>
                        <span>Bitrate</span>
                        <span class="metric-bar-chk" aria-hidden="true">✓</span>
                      </button>
                      <button type="button" role="menuitemradio" aria-checked="false" class="qp-row-menu-item metric-bar-opt" data-enc-metric-bar="duration">
                        <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="10"/><polyline points="12 6 12 12 16 14"/></svg>
                        <span>Duration</span>
                        <span class="metric-bar-chk" aria-hidden="true">✓</span>
                      </button>
                      <button type="button" role="menuitemradio" aria-checked="false" class="qp-row-menu-item metric-bar-opt" data-enc-metric-bar="off">
                        <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="10"/><line x1="4.93" y1="4.93" x2="19.07" y2="19.07"/></svg>
                        <span>Off</span>
                        <span class="metric-bar-chk" aria-hidden="true">✓</span>
                      </button>
                    </div>
                  </div>
                  <span id="lbl-encode-sel-pill" class="counts-pill hidden">0 selected</span>
                  <div class="qp-row-menu-wrap enc-actions-menu-wrap">
                    <button
                      id="btn-enc-actions-menu"
                      class="btn btn-sm btn-secondary"
                      type="button"
                      aria-haspopup="menu"
                      aria-expanded={encActionsMenuOpen}
                      onclick={(e) => { e.stopPropagation(); encColsMenuOpen = false; encMetricMenuOpen = false; encActionsMenuOpen = !encActionsMenuOpen; }}
                    >
                      <span>Actions</span>
                      <svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="6 9 12 15 18 9"/></svg>
                    </button>
                    <div
                      id="enc-actions-menu"
                      class="qp-row-menu enc-actions-menu"
                      class:hidden={!encActionsMenuOpen}
                      role="menu"
                      tabindex="-1"
                      onclick={() => { encActionsMenuOpen = false; }}
                      onkeydown={(e) => {
                        const menuEl = e.currentTarget;
                        const items = Array.from(menuEl.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')).filter((b) => !b.classList.contains('hidden'));
                        const idx = items.indexOf(document.activeElement as HTMLButtonElement);
                        if (e.key === 'ArrowDown') {
                          e.preventDefault();
                          items[(idx + 1) % Math.max(1, items.length)]?.focus();
                        } else if (e.key === 'ArrowUp') {
                          e.preventDefault();
                          items[(idx - 1 + items.length) % Math.max(1, items.length)]?.focus();
                        } else if (e.key === 'Escape') {
                          e.preventDefault();
                          encActionsMenuOpen = false;
                        } else if (e.key === 'Enter' || e.key === ' ') {
                          if (document.activeElement instanceof HTMLButtonElement && menuEl.contains(document.activeElement)) {
                            encActionsMenuOpen = false;
                          }
                        }
                      }}
                    >
                      <button id="btn-sel-non-modern" class="qp-row-menu-item" role="menuitem" type="button" title="Select all ready files not yet encoded in HEVC or AV1">Select Non-HEVC/AV1</button>
                      <button id="btn-desel-all" class="qp-row-menu-item hidden" role="menuitem" type="button">Clear Selection</button>
                      <button id="btn-triage-skip-hevc" class="qp-row-menu-item is-warn hidden" role="menuitem" type="button">Remove HEVC/AV1</button>
                      <button id="btn-retry-failed" class="qp-row-menu-item hidden" role="menuitem" type="button">Retry failed</button>
                      <button id="btn-clear-completed" class="qp-row-menu-item hidden" role="menuitem" type="button">Remove finished</button>
                      <button id="btn-reset-col-sort" class="qp-row-menu-item hidden" role="menuitem" type="button" title="Restore original queue order">Reset Sort</button>
                      <div class="enc-actions-menu-sep" role="separator"></div>
                      <button id="btn-reload-ffprobe-tab" class="qp-row-menu-item" role="menuitem" type="button" onclick={() => emitAppEvent('ms-reload-ffprobe', { scope: 'tab' })}>Reload ffprobe data</button>
                    </div>
                  </div>
                </div>
              </div>
              <FilterRulesDrawer />
              <div id="queue-rows" class="transcode-table-wrap" role="region" aria-label="Transcode file list">
                {#if encodeState.rowsSurface}
                  {#key encodeState.rowsSurface.mountKey}
                    <EncodeQueueRows
                      bind:this={encodeRowsRef}
                      {...encodeState.rowsSurface.initialState}
                      onAction={encodeState.rowsSurface.onAction}
                      onBatchAction={encodeState.rowsSurface.onBatchAction}
                      onSelect={encodeState.rowsSurface.onSelect}
                      onToggleSelection={encodeState.rowsSurface.onToggleSelection}
                      onToggleAll={encodeState.rowsSurface.onToggleAll}
                      onSort={encodeState.rowsSurface.onSort}
                      onFilter={encodeState.rowsSurface.onFilter}
                      onClearFilters={encodeState.rowsSurface.onClearFilters}
                      onRetryPoster={encodeState.rowsSurface.onRetryPoster}
                    />
                  {/key}
                {/if}
              </div>
              <EncodeLoadMoreBar />
            </div>
            <div id="tab-encode-stats-view" class="tab-encode-subview hidden">
              <EncodeStatsView />
            </div>
            <div id="tab-encode-queue-view" class="tab-encode-subview hidden">
              <QueuePageView />
            </div>
          </section>

          <!-- Mode B1: Transcode Playground (Preset Shootout & A x B Sweeps) -->
          <section id="mode-view-playground" class="mode-view hidden" aria-label="Transcode Playground">
            <PlaygroundWorkspace />
          </section>

          <!-- Mode B2: Edit Videos (Merge Clips / Rotate & Flip) -->
          <section id="mode-view-edit" class="mode-view hidden" aria-label="Edit Videos">
            <EditWorkspace />
          </section>

          <!-- Mode C: Organize (Tab Tools + Catalog Library, Duplicates, Batch Rename, Integrity, Tasks) -->
          <section id="mode-view-organize" class="mode-view hidden" aria-label="Organize Resources">
            <div class="org-split-layout">
              <OrganizeSideRail />
              <div class="org-main-pane">
                <OrganizeWorkspace />
                <div id="org-embedded-tools" class="org-embedded-tools hidden">
                  <!-- Embedded Catalog Library -->
                  <div id="view-library" class="org-embedded-panel hidden">
                    <section class="toolbar" aria-label="Library Toolbar">
                      <div class="toolbar-left">
                        <button id="btn-lib-add-folder" class="btn btn-primary btn-sm" type="button">+ Add Folder</button>
                        <button id="btn-lib-add-file" class="btn btn-secondary btn-sm" type="button">+ Add File</button>
                        <button id="btn-lib-refresh-vols" class="btn btn-ghost btn-sm" type="button" title="Reconcile drives and offline status">Refresh Drives</button>
                        <span id="lbl-lib-selected" class="counts-pill hidden">0 selected</span>
                        <div class="divider-v"></div>
                        <input id="inp-lib-search" class="search-input" type="search" placeholder="Search filename, path, tag, creator, OCR… (Ctrl+F)" />
                        <label class="toggle-inline" title="Use local visual semantic similarity search">
                          <input type="checkbox" id="chk-lib-semantic" />
                          <span>Semantic</span>
                        </label>
                        <select id="sel-lib-type" class="compact-sel" title="Media Type">
                          <option value="all">All types</option>
                          <option value="video">Video</option>
                          <option value="image">Image</option>
                          <option value="audio">Audio</option>
                        </select>
                        <select id="sel-lib-online" class="compact-sel" title="Availability">
                          <option value="all">Online + Offline</option>
                          <option value="online">Online only</option>
                          <option value="offline">Offline only</option>
                        </select>
                        <button id="btn-lib-adv-filters" class="btn btn-ghost btn-sm" type="button">
                          <span>Filters</span>
                          <svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="6 9 12 15 18 9"/></svg>
                        </button>
                      </div>
                      <div class="toolbar-right">
                        <button id="btn-lib-view-mode" class="btn btn-ghost btn-sm" type="button">Grid</button>
                        <button id="btn-lib-columns" class="btn btn-ghost btn-sm" type="button">Columns</button>
                        <button id="btn-lib-bulk-tag" class="btn btn-secondary btn-sm" type="button">Tag</button>
                        <button id="btn-lib-send-organize" class="btn btn-secondary btn-sm" type="button">Organize</button>
                        <button id="btn-lib-send-transcode" class="btn btn-secondary btn-sm" type="button">Transcode</button>
                        <button id="btn-lib-analyze-menu" class="btn btn-ghost btn-sm" type="button">
                          <span>Analyze</span>
                          <svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="6 9 12 15 18 9"/></svg>
                        </button>
                      </div>
                    </section>

                    <div id="lib-adv-filters-bar" class="advanced-drawer hidden">
                      <div class="compact-filter-row">
                        <label>Dir <input id="flt-dir" type="text" placeholder="Folder prefix" style="width:120px" /></label>
                        <label>Codec <input id="flt-codec" type="text" placeholder="h264 / hevc / av1" style="width:105px" /></label>
                        <label>Min W <input id="flt-min-w" type="number" placeholder="1920" style="width:68px" /></label>
                        <label>Min MB <input id="flt-min-mb" type="number" placeholder="0" style="width:68px" /></label>
                        <label>Min Dur(s) <input id="flt-min-dur" type="number" placeholder="0" style="width:62px" /></label>
                        <label>Max Dur(s) <input id="flt-max-dur" type="number" placeholder="" style="width:62px" /></label>
                        <label>Include tags <input id="flt-inc-tags" type="text" placeholder="tag1, tag2" style="width:120px" /></label>
                        <select id="flt-tag-mode" class="compact-sel">
                          <option value="and">AND</option>
                          <option value="or">OR</option>
                        </select>
                        <label>Exclude tags <input id="flt-exc-tags" type="text" placeholder="tag3" style="width:100px" /></label>
                        <label>Creator <input id="flt-creator" type="text" placeholder="creator" style="width:90px" /></label>
                        <label>OCR <input id="flt-ocr" type="text" placeholder="OCR text" style="width:90px" /></label>
                        <label>Integrity
                          <select id="flt-integrity" class="compact-sel">
                            <option value="all">Any</option>
                            <option value="valid">Valid</option>
                            <option value="corrupted">Corrupted</option>
                            <option value="changed">Changed</option>
                            <option value="unverified">Unverified</option>
                          </select>
                        </label>
                        <label class="toggle-inline"><input type="checkbox" id="flt-vr-only" /><span>VR</span></label>
                        <label class="toggle-inline"><input type="checkbox" id="flt-dup-only" /><span>Dups</span></label>
                        <label class="toggle-inline"><input type="checkbox" id="flt-untagged-only" /><span>Untagged</span></label>
                        <label class="toggle-inline"><input type="checkbox" id="flt-wm-only" /><span>Watermarked</span></label>
                        <button id="btn-flt-apply" class="btn btn-primary btn-sm" type="button">Apply</button>
                        <button id="btn-flt-save-col" class="btn btn-secondary btn-sm" type="button">Save Collection…</button>
                        <button id="btn-flt-clear" class="btn btn-ghost btn-sm" type="button">Reset</button>
                      </div>
                    </div>

                    <main class="library-workspace">
                      <LibrarySidebar />
                      <div class="resizer-v" data-target="lib-sidebar" data-side="left"></div>

                      <section class="lib-main">
                        <div id="lib-table-wrap" class="lib-table-wrap">
                          <table class="dense-table" id="lib-table">
                            <thead id="lib-thead"></thead>
                            <tbody id="lib-tbody"></tbody>
                          </table>
                        </div>
                        <div id="lib-grid-wrap" class="lib-grid-wrap hidden"></div>
                        <div class="lib-pagination">
                          <span id="lib-page-info" class="muted">0 items</span>
                          <div class="inline-row">
                            <button id="btn-lib-select-all" class="btn btn-ghost btn-sm" type="button">Select page</button>
                            <button id="btn-lib-prev" class="btn btn-ghost btn-sm" type="button">Prev</button>
                            <button id="btn-lib-next" class="btn btn-ghost btn-sm" type="button">Next</button>
                          </div>
                        </div>
                      </section>

                      <div class="resizer-v" data-target="lib-inspector" data-side="right"></div>
                      <aside id="lib-inspector" class="side-panel">
                        <LibraryInspector />
                      </aside>
                    </main>
                  </div>

                  <!-- Embedded Catalog Duplicates -->
                  <div id="view-duplicates" class="org-embedded-panel hidden">
                    <section class="toolbar">
                      <div class="toolbar-left">
                        <button id="btn-dup-scan" class="btn btn-primary btn-sm" type="button">Scan Duplicates &amp; Similar</button>
                        <label class="toggle-inline"><input type="checkbox" id="chk-dup-sha256" /><span>Also SHA-256</span></label>
                        <label class="toggle-inline"><input type="checkbox" id="chk-dup-perceptual" checked /><span>Perceptual &amp; Partial Overlap</span></label>
                        <div class="divider-v"></div>
                        <select id="sel-dup-filter" class="compact-sel">
                          <option value="all">All match types</option>
                          <option value="exact">Exact (BLAKE3)</option>
                          <option value="equivalent_stream">Equivalent Streams</option>
                          <option value="perceptual">Perceptual Video</option>
                          <option value="partial_overlap">Partial / Clip Overlap</option>
                        </select>
                      </div>
                      <div class="toolbar-right">
                        <span id="lbl-dup-summary" class="muted">0 groups</span>
                      </div>
                    </section>
                    <div id="dup-scan-progress" class="dup-progress-banner hidden">
                      <div class="inline-row" style="justify-content:space-between;font-size:12px;">
                        <strong id="dup-prog-title">Scanning catalog duplicates…</strong>
                        <span id="dup-prog-pct" class="muted tabular-nums">0%</span>
                      </div>
                      <div style="height:5px;border-radius:999px;background:var(--surface-2);overflow:hidden;">
                        <div id="dup-prog-fill" style="height:100%;width:0%;background:var(--accent-solid);transition:width .15s ease;"></div>
                      </div>
                      <div id="dup-prog-detail" class="muted truncate" style="font-size:11px;">Preparing scan…</div>
                    </div>
                    <main class="split-workspace">
                      <aside class="dup-groups-pane" id="dup-groups-list"></aside>
                      <section class="dup-detail-pane" id="dup-detail-pane">
                        <p class="muted">Run a duplicate scan or select a candidate group to compare copies side-by-side.</p>
                      </section>
                    </main>
                  </div>

                  <!-- Embedded Batch Rename, Move/Copy & AI Rules -->
                  <div id="view-organize" class="org-embedded-panel hidden">
                    <section class="toolbar">
                      <div class="toolbar-left">
                        <span id="lbl-org-selected" class="counts-pill">0 files selected from Library</span>
                        <button id="btn-org-mode-rename" class="btn btn-secondary btn-sm" type="button">Batch Rename</button>
                        <button id="btn-org-mode-move" class="btn btn-ghost btn-sm" type="button">Move / Copy</button>
                        <button id="btn-org-mode-llm" class="btn btn-ghost btn-sm" type="button">AI Rules (Optional)</button>
                        <button id="btn-org-mode-history" class="btn btn-ghost btn-sm" type="button">History &amp; Undo</button>
                      </div>
                      <div class="toolbar-right">
                        <button id="btn-org-preview" class="btn btn-secondary btn-sm" type="button">Preview Changes</button>
                        <button id="btn-org-execute" class="btn btn-primary btn-sm" type="button" disabled title="Run Preview Changes first to review and enable execution">Execute Operation</button>
                      </div>
                    </section>
                    <BatchOrganizePanel />
                  </div>

                  <!-- Embedded Catalog People (Opt-In Face Grouping) -->
                  <div id="view-people" class="org-embedded-panel hidden">
                    <section class="toolbar">
                      <div class="toolbar-left">
                        <button id="btn-people-scan-selected" class="btn btn-primary btn-sm" type="button">Group Faces in Selected Library Files</button>
                        <button id="btn-people-refresh" class="btn btn-ghost btn-sm" type="button">Refresh</button>
                      </div>
                      <div class="toolbar-right">
                        <button id="btn-people-purge" class="btn btn-danger-outline btn-sm" type="button">Delete All Biometric Data</button>
                      </div>
                    </section>
                    <main class="split-workspace">
                      <aside class="dup-groups-pane" id="people-groups-list"></aside>
                      <section class="dup-detail-pane" id="people-detail-pane">
                        <p class="muted">Face grouping is local-only and opt-in. Select a person group to label, merge, split, or exclude observations.</p>
                      </section>
                    </main>
                  </div>

                  <!-- Embedded Integrity & PAR2 -->
                  <div id="view-repair" class="org-embedded-panel hidden">
                    <section class="toolbar">
                      <div class="toolbar-left">
                        <button id="btn-rep-pick-damaged" class="btn btn-secondary btn-sm" type="button">Select Damaged Video…</button>
                        <input id="inp-rep-damaged" type="text" class="search-input" placeholder="Path to damaged MP4/MOV/MKV…" style="width:280px" />
                        <button id="btn-rep-pick-ref" class="btn btn-ghost btn-sm" type="button">Reference Video…</button>
                        <input id="inp-rep-ref" type="text" class="search-input" placeholder="Optional healthy reference MP4…" style="width:230px" />
                      </div>
                      <div class="toolbar-right">
                        <button id="btn-rep-diagnose" class="btn btn-secondary btn-sm" type="button">Diagnose</button>
                        <button id="btn-rep-run" class="btn btn-primary btn-sm" type="button">Repair (Non-Destructive)</button>
                        <button id="btn-int-par2" class="btn btn-ghost btn-sm" type="button">Create PAR2 Parity</button>
                        <button id="btn-int-export" class="btn btn-ghost btn-sm" type="button">Export Checksum Manifest</button>
                      </div>
                    </section>
                    <div id="archival-repair-workspace" class="panel-workspace">
                      <div id="repair-result-panel" class="card-panel">
                        <p class="muted">Choose a damaged video (or right-click a file in Catalog Library → Send to Repair) to inspect MP4 atoms (<code>ftyp</code>/<code>moov</code>/<code>mdat</code>), FFprobe readability, and recovery options.</p>
                      </div>
                      <div id="integrity-history-panel" class="card-panel"></div>
                    </div>
                  </div>

                  <!-- Embedded Tasks & Resource Budgets -->
                  <div id="view-tasks" class="org-embedded-panel hidden">
                    <section class="toolbar">
                      <div class="toolbar-left">
                        <strong>Unified Task Manager &amp; Resource Budgets</strong>
                      </div>
                      <div class="toolbar-right">
                        <button id="btn-tasks-refresh" class="btn btn-ghost btn-sm" type="button">Refresh</button>
                        <button id="btn-cache-evict" class="btn btn-secondary btn-sm" type="button">Enforce Cache Budget</button>
                        <button id="btn-cache-clear" class="btn btn-danger-outline btn-sm" type="button">Clear Visual Cache</button>
                      </div>
                    </section>
                    <div id="tasks-workspace" class="panel-workspace"></div>
                  </div>
                </div>
              </div>
            </div>
          </section>

          <!-- Mode D: Repair Videos -->
          <section id="mode-view-repair" class="mode-view hidden" aria-label="Repair Resources">
            <RepairWorkspace />
          </section>

          <!-- Sticky Handoff Footer -->
          <ForwardReady />
        </main>

        <!-- Smart Contextual Right Sidebar -->
        <div id="side-panel-resizer" class="resizer-v" data-target="side-panel" data-side="right" title="Drag to resize panel"></div>
        <aside id="side-panel" class="side-panel" aria-label="Contextual Inspector">
          <div class="sidebar-switcher-wrap">
            <div class="sidebar-switcher">
              <button id="sidebar-tab-setup" class="sidebar-tab-btn active" type="button">Queue Setup</button>
              <button id="sidebar-tab-job" class="sidebar-tab-btn" type="button">Job Details</button>
            </div>
          </div>

          <div class="sidebar-body">
            <!-- Panel A: Transcode Queue Setup -->
            <QueueSetup />

            <!-- Panel B: Selected Job Details -->
            <JobDetails />

            <!-- Panel C: Mode Setup (Explore / Dedupe / Repair) -->
            <div id="panel-mode-config" class="sidebar-panel-stack hidden">
              <ModeConfigPanel />
            </div>

            <!-- Panel D: Mode Inspector (Storyboard / Copy Compare / Diagnosis) -->
            <div id="panel-mode-inspect" class="sidebar-panel-stack hidden">
              <ModeInspectPanel />
            </div>
          </div>
        </aside>
      </div>
    </div>

    <!-- ================================================================== -->
    <!-- VIEW: SETTINGS, UPDATES, OCR REVIEW & BACKUP                       -->
    <!-- ================================================================== -->
    <div id="view-settings" class="nav-view hidden">
      <section class="action-bar settings-action-bar" aria-label="Settings Header">
        <div class="action-bar-left">
          <strong style="font-size:13.5px;">Settings</strong>
          <span class="muted" style="font-size:12px;">Appearance, backdrop, updates, local tools, and privacy</span>
        </div>
        <div class="action-bar-right">
          <button
            type="button"
            class="btn btn-sm btn-secondary"
            onclick={() => emitAppEvent('ms-settings-back')}
          >← Back to Resource Tabs</button>
        </div>
      </section>
      <div class="settings-scroll-body">
        <div id="settings-workspace" class="panel-workspace settings-workspace-inner"></div>
      </div>
    </div>

    <!-- Footer Status -->
    <footer class="status-bar" class:hidden={!settingsView.showStatusBar}>
      <div class="status-bar-left" role="status" aria-live="polite">
        {#if chromeState.runningEncodes.length > 0}
          {@const oldest = chromeState.runningEncodes[0]}
          {@const verb = oldest.status === "verifying" ? "Verifying" : oldest.status === "publishing" ? "Publishing" : "Encoding"}
          <div class="status-bar-encode-wrap">
            <button
              id="btn-status-running-encodes"
              type="button"
              class="status-bar-status-btn tabular-nums"
              class:active={runningEncodesPopoverOpen}
              aria-expanded={runningEncodesPopoverOpen}
              aria-haspopup="dialog"
              title={chromeState.runningEncodes.length > 1 ? `${verb} ${oldest.fileName} (+${chromeState.runningEncodes.length - 1} more) — click to view all running tasks` : `${verb} ${oldest.fileName} — click to inspect`}
              onclick={(e) => {
                e.stopPropagation();
                lineagePopoverOpen = false;
                bgTasksPopoverOpen = false;
                runningEncodesPopoverOpen = !runningEncodesPopoverOpen;
              }}
            >
              <span class="status-bar-dot is-active" aria-hidden="true"></span>
              <span class="status-bar-encode-verb">{verb}</span>
              <span class="status-bar-primary truncate" style="max-width:200px;">{oldest.fileName}</span>
              {#if oldest.percent !== null}
                <ProgressBar
                  pct={Math.max(3, Math.min(100, oldest.percent))}
                  height={4}
                  ariaLabel="Current encode progress"
                  className="footer-progress-track"
                />
                <span class="status-bar-encode-pct">{Math.round(oldest.percent)}%</span>
              {/if}
              {#if chromeState.runningEncodes.length > 1}
                <span class="status-bar-encode-more tabular-nums">+{chromeState.runningEncodes.length - 1}</span>
              {/if}
            </button>
            {#if runningEncodesPopoverOpen}
              <div
                id="status-encode-popover"
                class="status-bar-encode-popover"
                role="dialog"
                aria-label="Running encoding tasks"
                tabindex="-1"
                onclick={(e) => e.stopPropagation()}
                onkeydown={(e) => { if (e.key === 'Escape') runningEncodesPopoverOpen = false; }}
              >
                <div class="status-lineage-pop-head">
                  <div class="status-lineage-pop-title">
                    <strong>Running Encodes</strong>
                    <span class="muted tabular-nums">{chromeState.runningEncodes.length} active</span>
                  </div>
                </div>
                <div class="status-encode-list">
                  {#each chromeState.runningEncodes as item (item.jobId)}
                    <button
                      type="button"
                      class="status-encode-item"
                      onclick={() => {
                        runningEncodesPopoverOpen = false;
                        item.select();
                      }}
                    >
                      <div class="status-encode-item-top">
                        <span class="status-encode-item-name truncate" title={item.fileName}>{item.fileName}</span>
                        <span class="status-encode-item-meta tabular-nums">
                          {#if chromeState.tabs.length > 1}
                            <span class="badge" style="font-size:10px;padding:1px 5px;">{item.queueName}</span>
                          {/if}
                          {#if item.speedLabel}<span>{item.speedLabel}</span>{/if}
                          {#if item.etaLabel}<span>{item.etaLabel}</span>{/if}
                          <strong>{item.percent !== null ? `${Math.round(item.percent)}%` : item.status}</strong>
                        </span>
                      </div>
                      <ProgressBar
                        pct={Math.max(3, Math.min(100, item.percent ?? 5))}
                        height={4}
                        ariaLabel={`${item.fileName} progress`}
                        className="status-encode-item-bar"
                      />
                    </button>
                  {/each}
                </div>
              </div>
            {/if}
          </div>
        {:else}
          <span class="status-bar-status">
            <span
              class="status-bar-dot"
              class:is-idle={chromeState.footer.powerTone === "idle"}
              class:is-active={chromeState.footer.powerTone === "active"}
              class:is-awake={chromeState.footer.powerTone === "awake"}
              aria-hidden="true"
            ></span>
            <span id="lbl-power-status" class="status-bar-primary status-bar-hidable-status truncate">{chromeState.footer.powerStatus}</span>
          </span>
        {/if}
        <span class="status-bar-sep" aria-hidden="true"></span>
        <div class="status-bar-encode-wrap" style="height:100%;">
          <button
            id="btn-status-bg-tasks"
            type="button"
            class="status-bar-btn status-bar-bg-tasks-btn tabular-nums"
            class:active={bgTasksPopoverOpen}
            aria-expanded={bgTasksPopoverOpen}
            aria-haspopup="dialog"
            title="Manage all background and asynchronous tasks (pause, stop, or disable)"
            onclick={(e) => {
              e.stopPropagation();
              runningEncodesPopoverOpen = false;
              lineagePopoverOpen = false;
              bgTasksPopoverOpen = !bgTasksPopoverOpen;
              if (bgTasksPopoverOpen) {
                emitAppEvent('ms-bg-refresh-tasks');
              }
            }}
          >
            {#if bgActiveCount > 0}
              <svg class="ms-spinner" width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" aria-hidden="true"><path d="M21 12a9 9 0 1 1-6.219-8.56" stroke-linecap="round" /></svg>
            {:else}
              <span class="status-bar-dot" class:is-idle={bgPausedCount === 0 && bgDisabledCount === 0} class:warn={bgPausedCount > 0 || bgDisabledCount > 0} aria-hidden="true"></span>
            {/if}
            <span>Background Tasks</span>
            <span class="muted">· {bgSummaryLabel}</span>
          </button>
          {#if bgTasksPopoverOpen}
            <div
              id="status-bg-tasks-popover"
              class="status-bg-tasks-popover"
              role="dialog"
              aria-label="Background tasks manager"
              tabindex="-1"
              onclick={(e) => e.stopPropagation()}
              onkeydown={(e) => { if (e.key === 'Escape') bgTasksPopoverOpen = false; }}
            >
              <div class="status-lineage-pop-head">
                <div class="status-lineage-pop-title">
                  <strong>Background Tasks</strong>
                  <span class="muted tabular-nums">{bgSummaryLabel}</span>
                </div>
                <div class="status-lineage-pop-actions">
                  {#if bgAllPaused}
                    <button type="button" class="btn btn-sm btn-secondary" onclick={() => emitAppEvent('ms-bg-resume-all')}>Resume All</button>
                  {:else}
                    <button type="button" class="btn btn-sm btn-secondary" onclick={() => emitAppEvent('ms-bg-pause-all')}>Pause All</button>
                  {/if}
                  {#if bgActiveCount > 0 || bgManagedTasks.length > 0}
                    <button type="button" class="btn btn-sm btn-danger-outline" onclick={() => emitAppEvent('ms-bg-stop-all')}>Stop All</button>
                  {/if}
                </div>
              </div>
              <div class="bg-tasks-body">
                <div class="bg-tasks-section">
                  <div class="bg-tasks-sec-head">Active &amp; Queued</div>
                  {#if bgActiveCount === 0 && bgManagedTasks.length === 0 && !chromeState.posterWarm}
                    <div class="bg-tasks-empty muted">All background tasks are idle.</div>
                  {:else}
                    <div class="bg-tasks-active-list">
                      {#if chromeState.posterWarm}
                        {@const pwPct = Math.max(3, Math.min(100, Math.round((chromeState.posterWarm.done / Math.max(1, chromeState.posterWarm.total)) * 100)))}
                        <div class="bg-task-item">
                          <div class="bg-task-item-top">
                            <span class="bg-task-item-name truncate">Preview Thumbnails · {chromeState.posterWarm.current_file || `${chromeState.posterWarm.done}/${chromeState.posterWarm.total}`}</span>
                            <span class="bg-task-item-actions tabular-nums">
                              <span class="muted">{chromeState.posterWarm.done}/{chromeState.posterWarm.total}</span>
                              {#if chromeState.posterWarm.active}
                                <button type="button" class="btn btn-sm btn-ghost" onclick={() => updateBgPolicy({ previews_paused: !tasksView.policy.previews_paused })}>{tasksView.policy.previews_paused ? 'Resume' : 'Pause'}</button>
                                <button type="button" class="btn btn-sm btn-danger-outline" onclick={() => emitAppEvent('ms-bg-stop-category', { category: 'previews' })}>Stop</button>
                              {:else}
                                <span class="bg-state-pill">Complete</span>
                              {/if}
                            </span>
                          </div>
                          {#if chromeState.posterWarm.active}<ProgressBar pct={pwPct} height={4} ariaLabel="Preview thumbnails progress" className="status-encode-item-bar" />{/if}
                          <div class="bg-preview-job-list" aria-label="All preview jobs">
                            {#each chromeState.posterWarm.job_files as [jobId, fileName] (jobId)}
                              {@const failure = chromeState.posterWarm.error_jobs?.find(([id]) => id === jobId)?.[1]}
                              {@const isDone = chromeState.posterWarm.done_job_ids?.includes(jobId) ?? false}
                              {@const isCurrent = !failure && !isDone && chromeState.posterWarm.current_file === fileName}
                              <div class="bg-preview-job-row" title={failure || fileName}>
                                <span class="bg-task-item-name truncate">{fileName}</span>
                                {#if failure}
                                  <span class="bg-state-pill is-error" title={failure}>Failed</span>
                                  <button type="button" class="btn btn-sm btn-ghost" onclick={() => emitAppEvent('ms-retry-poster', { jobId })}>Retry</button>
                                {:else if isDone}
                                  <span class="bg-state-pill is-done">Ready</span>
                                {:else if isCurrent}
                                  <span class="bg-state-pill is-running">Working</span>
                                {:else}
                                  <span class="bg-state-pill">Queued</span>
                                {/if}
                              </div>
                            {/each}
                          </div>
                        </div>
                      {/if}
                      {#if chromeState.previewTask}
                        <div class="bg-task-item">
                          <div class="bg-task-item-top">
                            <span class="bg-task-item-name truncate">Loading Preview · {chromeState.previewTask.file_name}</span>
                            <span class="bg-task-item-actions"><span class="bg-state-pill is-running">Running</span></span>
                          </div>
                        </div>
                      {/if}
                      {#if chromeState.probeProgress}
                        <div class="bg-task-item">
                          <div class="bg-task-item-top">
                            <span class="bg-task-item-name truncate">{chromeState.probeProgress.label}{chromeState.probeProgress.file ? ` · ${chromeState.probeProgress.file}` : ''}</span>
                            <span class="bg-task-item-actions tabular-nums"><span class="muted">{chromeState.probeProgress.percent}%</span></span>
                          </div>
                          <ProgressBar pct={Math.max(3, chromeState.probeProgress.percent)} height={4} ariaLabel="Media probing progress" className="status-encode-item-bar" />
                        </div>
                      {/if}
                      {#each chromeState.footerTasks as ftask (ftask.id)}
                        <div class="bg-task-item">
                          <div class="bg-task-item-top">
                            <span class="bg-task-item-name truncate">{ftask.label}{ftask.detail ? ` · ${ftask.detail}` : ''}</span>
                            {#if ftask.percent !== null}<span class="bg-task-item-actions tabular-nums"><span class="muted">{Math.round(ftask.percent)}%</span></span>{/if}
                          </div>
                          {#if ftask.percent !== null}<ProgressBar pct={Math.max(3, Math.min(100, ftask.percent))} height={4} ariaLabel={`${ftask.label} progress`} className="status-encode-item-bar" />{/if}
                        </div>
                      {/each}
                      {#if chromeState.footer.bgLoadingText}
                        <div class="bg-task-item">
                          <div class="bg-task-item-top">
                            <span class="bg-task-item-name truncate">{chromeState.footer.bgLoadingText}</span>
                            <span class="bg-task-item-actions"><span class="bg-state-pill is-running">Loading</span></span>
                          </div>
                        </div>
                      {/if}
                      {#each bgManagedTasks as task (task.id)}
                        <div class="bg-task-item">
                          <div class="bg-task-item-top">
                            <span class="bg-task-item-name truncate">{task.task_type} <span class="muted">({task.category})</span></span>
                            <span class="bg-task-item-actions tabular-nums">
                              <span class="muted">{Math.round(task.progress_pct)}%</span>
                              {#if task.state === 'paused'}
                                <button type="button" class="btn btn-sm btn-ghost" onclick={() => emitAppEvent('ms-task-resume', { taskId: task.id })}>Resume</button>
                              {:else}
                                <button type="button" class="btn btn-sm btn-ghost" onclick={() => emitAppEvent('ms-task-pause', { taskId: task.id })}>Pause</button>
                              {/if}
                              <button type="button" class="btn btn-sm btn-danger-outline" onclick={() => emitAppEvent('ms-task-cancel', { taskId: task.id })}>Stop</button>
                            </span>
                          </div>
                          <ProgressBar pct={Math.max(3, Math.min(100, task.progress_pct))} height={4} ariaLabel={`${task.task_type} progress`} className="status-encode-item-bar" />
                        </div>
                      {/each}
                    </div>
                  {/if}
                </div>
                <div class="bg-tasks-section">
                  <div class="bg-tasks-sec-head">Task Controls</div>
                  <div class="bg-policy-box">
                    {#each BG_POLICY_ITEMS as item (item.key)}
                      {@const enabled = Boolean(tasksView.policy[item.enabledKey])}
                      {@const paused = Boolean(tasksView.policy[item.pausedKey])}
                      {@const isRunningNow = (item.key === 'previews' && Boolean(chromeState.posterWarm?.active || chromeState.previewTask)) || (item.key === 'probing' && Boolean(chromeState.probeProgress)) || bgManagedTasks.some((t) => t.state === 'running' && taskGroupForManagedTask(t.task_type, t.category) === item.key)}
                      {@const isQueuedNow = !isRunningNow && bgManagedTasks.some((t) => t.state === 'queued' && taskGroupForManagedTask(t.task_type, t.category) === item.key)}
                      <div class="bg-policy-row">
                        <div class="bg-policy-info min-w-0">
                          <div class="bg-policy-title-row">
                            <span class="bg-policy-title">{item.label}</span>
                            <span class="bg-state-pill" class:is-running={enabled && !paused && isRunningNow} class:is-paused={enabled && paused} class:is-disabled={!enabled}>{!enabled ? 'Disabled' : paused ? 'Paused' : isRunningNow ? 'Running' : isQueuedNow ? 'Queued' : 'Idle'}</span>
                          </div>
                          <div class="bg-policy-desc truncate">{item.desc}</div>
                          <div class="bg-policy-desc truncate" style="font-size:10px;opacity:0.8;">{formatBgLastRun(item.key, isRunningNow)}</div>
                        </div>
                        <div class="bg-policy-controls">
                          {#if enabled}
                            <button type="button" class="btn btn-sm btn-ghost" onclick={() => updateBgPolicy({ [item.pausedKey]: !paused })}>{paused ? 'Resume' : 'Pause'}</button>
                          {/if}
                          <input
                            type="checkbox"
                            class="switch-chk"
                            checked={enabled}
                            aria-label={`Enable ${item.label}`}
                            title={enabled ? `Disable ${item.label} to prevent it from running` : `Enable ${item.label}`}
                            onchange={(e) => updateBgPolicy({ [item.enabledKey]: e.currentTarget.checked, [item.pausedKey]: false })}
                          />
                        </div>
                      </div>
                    {/each}
                  </div>
                </div>
              </div>
            </div>
          {/if}
        </div>
      </div>
      {#if chromeState.lineage}
        <div class="status-bar-center">
          <div class="status-bar-lineage-wrap">
            <button
              id="btn-status-lineage"
              type="button"
              class="status-bar-btn status-bar-lineage-btn"
              class:active={lineagePopoverOpen}
              aria-expanded={lineagePopoverOpen}
              aria-haspopup="dialog"
              title={`${chromeState.lineage.firstPath} · ${chromeState.lineage.totalBytesLabel} (Click to manage folders & rescan)`}
              onclick={(e) => { e.stopPropagation(); runningEncodesPopoverOpen = false; bgTasksPopoverOpen = false; lineagePopoverOpen = !lineagePopoverOpen; }}
            >
              <svg width="12" height="12" fill="none" stroke="currentColor" stroke-width="1.9" viewBox="0 0 24 24" aria-hidden="true"><path stroke-linecap="round" stroke-linejoin="round" d="M2.25 12.75V12A2.25 2.25 0 0 1 4.5 9.75h15A2.25 2.25 0 0 1 21.75 12v.75m-8.69-6.44-2.12-2.12a1.5 1.5 0 0 0-1.061-.44H4.5A2.25 2.25 0 0 0 2.25 6v12a2.25 2.25 0 0 0 2.25 2.25h15A2.25 2.25 0 0 0 21.75 18V9a2.25 2.25 0 0 0-2.25-2.25h-5.379a1.5 1.5 0 0 1-1.06-.44Z"/></svg>
              <span class="status-bar-lineage-path truncate">{chromeState.lineage.firstPath}</span>
              {#if chromeState.lineage.sources.length > 1}
                <span class="status-bar-lineage-more tabular-nums">+{chromeState.lineage.sources.length - 1}</span>
              {/if}
              <span class="status-bar-lineage-size tabular-nums">{chromeState.lineage.totalBytesLabel}</span>
            </button>
            {#if lineagePopoverOpen}
              <div
                id="status-lineage-popover"
                class="status-bar-lineage-popover"
                role="dialog"
                aria-label="Attached folders and files"
                tabindex="-1"
                onclick={(e) => e.stopPropagation()}
                onkeydown={(e) => { if (e.key === 'Escape') lineagePopoverOpen = false; }}
              >
                <div class="status-lineage-pop-head">
                  <div class="status-lineage-pop-title">
                    <strong>Sources</strong>
                    <span class="muted tabular-nums">{chromeState.lineage.sources.length} {chromeState.lineage.sources.length === 1 ? 'source' : 'sources'} · {chromeState.lineage.totalBytesLabel}</span>
                  </div>
                  <div class="status-lineage-pop-actions">
                    <AddMediaButtons
                      compact={true}
                      onAddFiles={() => { lineagePopoverOpen = false; chromeState.lineage?.addFiles(); }}
                      onAddFolder={() => { lineagePopoverOpen = false; chromeState.lineage?.addFolder(); }}
                    />
                    <button
                      type="button"
                      class="btn btn-sm btn-primary"
                      disabled={chromeState.lineage.rescanning}
                      onclick={() => chromeState.lineage?.rescan()}
                    >{chromeState.lineage.rescanning ? 'Rescanning…' : 'Rescan All'}</button>
                  </div>
                </div>
                {#if chromeState.lineage.sources.length > 0}
                  <LineageSourcesDrawer
                    queueId={chromeState.lineage.queueId}
                    sources={chromeState.lineage.sources}
                  />
                {:else}
                  <div class="lineage-sources-empty muted">No folders or files attached yet.</div>
                {/if}
              </div>
            {/if}
          </div>
        </div>
      {/if}
      <div class="status-bar-right">
        {#if chromeState.footer.schedulerStatus}
          <span id="lbl-scheduler-status" class="status-bar-secondary status-bar-hidable-scheduler">{chromeState.footer.schedulerStatus}</span>
          <span class="status-bar-sep status-bar-hidable-scheduler" aria-hidden="true"></span>
        {/if}
        {#if settingsView.isDevBuild}
          <button
            id="btn-status-sandbox"
            class="status-bar-btn status-bar-hidable-sandbox"
            class:sandbox-warn={!settingsView.devSandboxEnabled}
            type="button"
            title={settingsView.devSandboxEnabled ? "Sandbox Mode is ON (Dev) — click to allow external local files" : "Sandbox Mode is OFF (Dev: Local) — click to re-enable Dev Sandbox Mode"}
            onclick={() => emitAppEvent("ms-settings-dev-sandbox", { enabled: !settingsView.devSandboxEnabled })}
          >
            <span
              class="status-bar-dot"
              class:accent={settingsView.devSandboxEnabled}
              class:warn={!settingsView.devSandboxEnabled}
              aria-hidden="true"
            ></span>
            <span>{settingsView.devSandboxEnabled ? "Sandbox" : "Dev: Local"}</span>
          </button>
          <span class="status-bar-sep status-bar-hidable-sandbox" aria-hidden="true"></span>
        {/if}
        {#if settingsView.showCpuUsage && settingsView.showStatusBar}
          <span
            id="status-cpu-usage"
            class="status-bar-secondary tabular-nums"
            title="System CPU utilization (all logical cores)"
          >
            CPU {chromeState.footer.cpuUsagePct != null ? `${Math.round(chromeState.footer.cpuUsagePct)}%` : '…'}
          </span>
          <span class="status-bar-sep" aria-hidden="true"></span>
        {/if}
        <button id="btn-tools-status" class="status-bar-btn status-bar-hidable-tools" type="button" title="Inspect or locate FFmpeg and ffprobe">
          <span
            class="status-bar-dot"
            class:ok={chromeState.footer.toolsTone === "ok"}
            class:err={chromeState.footer.toolsTone === "err"}
            id="tool-dot"
            aria-hidden="true"
          ></span>
          <span id="tool-label">{chromeState.footer.toolsLabel}</span>
        </button>
        {#if settingsView.showStatusBar}
          <span class="status-bar-sep status-bar-hidable-tools" aria-hidden="true"></span>
          <div class="status-bar-encode-wrap" style="height:100%;">
            <button
              id="btn-status-messages"
              class="status-bar-btn tabular-nums"
              class:active={messageCenterOpen}
              type="button"
              aria-expanded={messageCenterOpen}
              aria-haspopup="dialog"
              title="Open Message Center"
              onclick={(e) => {
                e.stopPropagation();
                runningEncodesPopoverOpen = false;
                bgTasksPopoverOpen = false;
                lineagePopoverOpen = false;
                messageCenterOpen = !messageCenterOpen;
                if (messageCenterOpen) {
                  markAllMessagesRead();
                }
              }}
            >
              <span
                class="status-bar-dot"
                class:err={unreadErrorCount > 0}
                class:accent={unreadErrorCount === 0 && unreadMessagesCount > 0}
                class:is-idle={unreadMessagesCount === 0}
                aria-hidden="true"
              ></span>
              <span>Messages</span>
              {#if unreadMessagesCount > 0}
                <span class="status-msg-badge">{unreadMessagesCount}</span>
              {/if}
            </button>
            {#if messageCenterOpen}
              <div
                id="status-message-center-popover"
                class="status-message-center-popover"
                role="dialog"
                aria-label="Message Center"
                tabindex="-1"
                onclick={(e) => e.stopPropagation()}
                onkeydown={(e) => { if (e.key === 'Escape') messageCenterOpen = false; }}
              >
                <div class="status-lineage-pop-head">
                  <div class="status-lineage-pop-title">
                    <strong>Message Center</strong>
                    <span class="muted tabular-nums">{chromeState.messages.length}</span>
                  </div>
                  <div class="status-lineage-pop-actions">
                    <SegmentedControl
                      size="sm"
                      ariaLabel="Filter messages"
                      options={[
                        { value: 'all', label: 'All' },
                        { value: 'errors', label: 'Errors' },
                      ]}
                      value={messageFilter}
                      onchange={(v) => { messageFilter = v; }}
                    />
                    {#if chromeState.messages.length > 0}
                      <button type="button" class="btn btn-sm btn-ghost" onclick={clearMessages}>Clear</button>
                    {/if}
                    <button
                      type="button"
                      class="btn btn-sm btn-ghost"
                      aria-label="Close Message Center"
                      onclick={() => { messageCenterOpen = false; }}
                    >×</button>
                  </div>
                </div>
                <div class="msg-center-body">
                  {#if filteredMessages.length === 0}
                    <div class="msg-center-empty muted">
                      {messageFilter === 'errors' ? 'No errors or warnings recorded.' : 'No messages yet. Errors, warnings, and status updates appear here.'}
                    </div>
                  {:else}
                    {#each filteredMessages as entry (entry.id)}
                      {@const isWarnOrErr = ['warn', 'err', 'error', 'danger'].includes(entry.tone)}
                      <div class="msg-center-item" class:is-error={isWarnOrErr}>
                        <div class="msg-center-item-head">
                          <span
                            class="status-bar-dot"
                            class:err={entry.tone === 'err' || entry.tone === 'error' || entry.tone === 'danger'}
                            class:warn={entry.tone === 'warn'}
                            class:ok={entry.tone === 'success'}
                            class:accent={entry.tone === 'info'}
                            aria-hidden="true"
                          ></span>
                          <span class="msg-center-time tabular-nums">{entry.timestamp}</span>
                          <div class="msg-center-actions">
                            <button
                              type="button"
                              class="btn btn-sm btn-ghost"
                              onclick={() => void copyCenterMessage(entry.id, entry.message)}
                            >{copiedMessageId === entry.id ? 'Copied' : 'Copy'}</button>
                            <button
                              type="button"
                              class="btn btn-sm btn-ghost"
                              aria-label="Dismiss message"
                              onclick={() => dismissMessage(entry.id)}
                            >×</button>
                          </div>
                        </div>
                        <div class="msg-center-text">{entry.message}</div>
                      </div>
                    {/each}
                  {/if}
                </div>
              </div>
            {/if}
          </div>
          <span class="status-bar-sep" aria-hidden="true"></span>
          <button
            id="btn-open-palette"
            class="status-bar-btn"
            type="button"
            title="Open Command Palette (Cmd/Ctrl+P)"
            aria-label="Open Command Palette"
            onclick={() => emitAppEvent("ms-open-command-palette")}
          >
            <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
              <path d="M15 6v12a3 3 0 1 0 3-3H6a3 3 0 1 0 3 3V6a3 3 0 1 0-3 3h12a3 3 0 1 0-3-3" />
            </svg>
            <span>Command</span>
          </button>
          <span class="status-bar-sep" aria-hidden="true"></span>
          <button
            id="btn-open-settings-tab"
            class="status-bar-icon-btn"
            class:active={Boolean(chromeState.settings?.active)}
            type="button"
            title="Open Settings Tab (Theme, Accent, Updates, FFmpeg, Privacy)"
            aria-label="Settings"
            onclick={openSettingsTab}
          >
            <SettingsIcon size={14} />
          </button>
        {/if}
      </div>
    </footer>
  </div>

  <!-- Context Menu -->
  <LibraryContextMenu />

  <ColFilterPopover />
  <Overlays />
