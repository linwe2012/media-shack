(() => {
  const { core, event, dialog, window: tauriWindow } = window.__TAURI__;
  const invoke = core.invoke;
  const $ = (id) => document.getElementById(id);

  // =========================================================================
  // 1. STATE & CONSTANTS
  // =========================================================================
  const APP_ICON_PATH = "icons/media-shack.svg";

  const MODE_META = {
    explore: {
      label: "Explore",
      fullLabel: "Explore & Triage",
      desc: "Sort largest first, preview scenes, protect important videos, and tag the rest.",
      icon: `<svg width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" viewBox="0 0 24 24"><path stroke-linecap="round" stroke-linejoin="round" d="m21 21-5.197-5.197m0 0A7.5 7.5 0 1 0 5.196 5.196a7.5 7.5 0 0 0 10.607 10.607Z"/></svg>`,
    },
    encode: {
      label: "Transcode",
      fullLabel: "Videos to Transcode",
      desc: "Filter & configure videos, then add selected files to the Encode Queue.",
      icon: `<svg width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" viewBox="0 0 24 24"><path stroke-linecap="round" stroke-linejoin="round" d="M3.75 13.5l10.5-11.25L12 10.5h8.25L9.75 21.75 12 13.5H3.75z"/></svg>`,
    },
    organize: {
      label: "Organize",
      fullLabel: "Organize Collection",
      desc: "Largest files, exact & similar duplicates (SQLite cache), watermark & face tags, sort into folders.",
      icon: `<svg width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" viewBox="0 0 24 24"><path stroke-linecap="round" stroke-linejoin="round" d="M3.75 9.776c.112-.017.227-.026.344-.026h15.812c.117 0 .232.009.344.026m-16.5 0a2.25 2.25 0 0 0-1.883 2.542l.857 6a2.25 2.25 0 0 0 2.227 1.932H19.05a2.25 2.25 0 0 0 2.227-1.932l.857-6a2.25 2.25 0 0 0-1.883-2.542m-16.5 0V6A2.25 2.25 0 0 1 6 3.75h3.879a1.5 1.5 0 0 1 1.06.44l2.122 2.12a1.5 1.5 0 0 0 1.06.44H18A2.25 2.25 0 0 1 20.25 9v.776"/></svg>`,
    },
    repair: {
      label: "Repair",
      fullLabel: "Repair Videos",
      desc: "Diagnose atoms & recover unseekable or truncated MP4/MOV clips non-destructively.",
      icon: `<svg width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" viewBox="0 0 24 24"><path stroke-linecap="round" stroke-linejoin="round" d="M11.42 15.17 17.25 21A2.652 2.652 0 0 0 21 17.25l-5.877-5.877M11.42 15.17l2.496-3.03c.317-.384.74-.626 1.208-.766M11.42 15.17l-4.655 5.653a2.548 2.548 0 1 1-3.586-3.586l6.837-5.63"/></svg>`,
    },
  };

  let snapshot = null;
  // Rebuilt once per snapshot. Queue rows consult these O(1) indexes instead
  // of scanning every job in every other tab during each table render.
  let protectedSourceSet = new Set();
  let sharedSourceQueue = new Map();
  let encodeRowNodes = new Map();
  let encodeJobsById = new Map();
  let renderedEncodeJobs = [];
  let renderedEncodeAllJobs = [];
  let compactEncodeView = null;
  let selectedJobId = null;
  let sidebarOpen = true;
  let sidebarMode = "setup"; // "setup" | "job"
  let exploreFilterMode = "all"; // "all" | "unreviewed" | "compress" | "protected" | "repair"
  let sortMode = "manual"; // "manual" | "largest" | "bitrate" (Explore)
  let encodeSort = { col: null, dir: "desc" }; // Transcode table column sort
  let persistedTabFilters = {};
  let filtersHydratedFromDb = false;
  let appliedFilterTabId = null;
  let lastSavedFilterSigByTab = new Map();
  let saveTabFiltersTimer = null;
  let liveSpeedJobId = null;
  let liveSpeedHistory = [];
  let telemetryChartMetric = "speed"; // "speed" | "ratio" | "compare"
  let lastPreflightReport = null;
  let lastPreflightKey = "";
  let preflightTimer = null;

  function defaultOutputConfig() {
    return {
      mode: "template_folder",
      replace_behavior: "auto_delete_original",
      path_template: null,
      regex_find: null,
      regex_replace: null,
    };
  }
  function isPublishRecoverableJob(j) {
    return Boolean(j && (j.staged_path || j.error_stage === "publishing" || j.error_stage === "confirm_replace"));
  }
  function knownJobOutputBytes(j) {
    return Number(j?.output_bytes || j?.staged_bytes || 0);
  }
  function errorGroupKey(j) {
    if (!j) return "";
    return `${j.error_stage || j.status || ""}::${(j.error_message || "").trim()}`;
  }
  const encodeFilters = {
    search: "",
    searchMode: "name", // "name" | "path" | "regex"
    searchInvert: false,
    codec: "all",
    selectedCodecs: new Set(),
    resOp: "ge",
    resHeight: 0,
    durOp: "ge",
    durSecs: 0,
    durUnit: "m",
    sizeOp: "ge",
    minMb: 0,
    sizeUnit: "GB",
    bitrateOp: "ge",
    minMbps: 0,
    target: "all",
    status: "all",
  };
  let activeColPopover = null; // DOM ref for column filter popover
  let dedupeAlsoSha256 = true;
  let dedupePerceptual = true;
  let dedupeScanning = false;
  let organizeSideTab = "largest"; // "largest" | "duplicates" | "watermarks" | "faces" | "folder" | "library" | "catalog_dups" | "batch" | "catalog_people" | "integrity" | "tasks"
  let activeEmbeddedTool = null;
  let organizeOverview = null;
  let organizeOverviewQueueId = null;
  let latestTasksCount = 0;
  let catalogFacesEnabled = false;
  const EMBEDDED_ORG_PANELS = {
    library: "view-library",
    catalog_dups: "view-duplicates",
    batch: "view-organize",
    catalog_people: "view-people",
    integrity: "view-repair",
    tasks: "view-tasks",
  };
  let ocrScanning = false;
  let faceScanning = false;
  const tabDedupeProgressByQueue = new Map(); // queue_id -> { phase, done, total, pct, current_file }
  const tabDedupeCompletedQueues = new Set();
  const tabOcrCompletedQueues = new Set();
  const tabFacesCompletedQueues = new Set();
  let catalogDupStatus = { status: "idle", pct: 0, count: null, scanned: false };
  const orgSelectedByQueue = new Map(); // queue_id -> Set<job_id>
  function getOrgSelectedSet(qid = activeQueueId) {
    if (!qid) return new Set();
    let s = orgSelectedByQueue.get(qid);
    if (!s) {
      s = new Set();
      orgSelectedByQueue.set(qid, s);
    }
    return s;
  }
  let moveFolderTargetDir = "";
  let moveSelectedTag = "";
  let moveCopyOnly = false;
  let movePreserveSubfolders = false;
  let moveCollisionPolicy = "keep_existing";
  let movePreviewResult = null;
  let settingsTabOpen = false;
  let currentPlatformView = "transcode";

  const expandedJobIds = new Set();
  const checkedJobIds = new Set();
  const queueCheckedIds = new Set();
  const encodeSubViewByTab = new Map(); // queue_id -> "list" | "stats" | "queue"
  let exploreViewMode = "list"; // "list" | "stats"
  let queuePageFilter = "all"; // "all" | "active" | "completed" | "failed"
  let queuePageNodes = new Map();

  const ENCODE_COL_DEFAULTS = { chk: 34, file: 315, codec: 86, res: 100, duration: 86, size: 96, bitrate: 102, status: 165, actions: 112 };
  const QUEUE_COL_DEFAULTS = { chk: 34, rank: 76, video: 280, recipe: 185, source: 92, compression: 195, status: 165, actions: 140 };
  const loadColWidths = (key, defs) => {
    try {
      const raw = localStorage.getItem(key);
      if (raw) {
        const parsed = JSON.parse(raw);
        if (parsed && typeof parsed === "object") return { ...defs, ...parsed };
      }
    } catch (_) {}
    return { ...defs };
  };
  const saveColWidths = (key, widths) => {
    try { localStorage.setItem(key, JSON.stringify(widths)); } catch (_) {}
  };
  let encodeColWidths = loadColWidths("ms_encode_col_widths_v1", ENCODE_COL_DEFAULTS);
  let queueColWidths = loadColWidths("ms_queue_col_widths_v1", QUEUE_COL_DEFAULTS);
  let isTableHeaderInteracting = false;
  let isColResizing = false;
  let isChartInteracting = false;
  let isWorkspacePointerDown = false;
  let deferredFullRender = false;
  let deferredStatsRedraw = false;
  let suppressSortClickUntil = 0;

  function isUiInteractionBusy() {
    return isTableHeaderInteracting || isColResizing || isChartInteracting || isWorkspacePointerDown;
  }

  function activeEncodeSubView(q) {
    return (q && encodeSubViewByTab.get(q.id)) || "list";
  }

  function setActiveEncodeSubView(q, subView) {
    if (!q) return;
    const next = ["queue", "stats"].includes(subView) ? subView : "list";
    encodeSubViewByTab.set(q.id, next);
  }
  let queueJobsById = new Map();
  const storyboardCache = new Map(); // job_id -> array of data/blob URLs
  const storyboardErrorByJob = new Map(); // job_id -> error message string
  const storyboardInflight = new Set();
  const repairLiveProgress = new Map(); // job_id -> progress obj

  let stagingState = null;
  let livePreviewTimer = null;
  let currentLiveJobId = null;
  let openSampleRefresh = null;

  // =========================================================================
  // 2. SNAPSHOT & HELPERS
  // =========================================================================
  function escapeHtml(s) {
    if (s === null || s === undefined) return "";
    return String(s)
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  }

  function fmtBytes(b) {
    if (b === null || b === undefined) return "—";
    if (b === 0) return "0 B";
    const u = ["B", "KB", "MB", "GB", "TB"];
    let v = b;
    let i = 0;
    while (v >= 1000 && i < u.length - 1) {
      v /= 1000;
      i++;
    }
    return `${v >= 100 ? v.toFixed(0) : v >= 10 ? v.toFixed(1) : v.toFixed(2)} ${u[i]}`;
  }

  function fmtDuration(s) {
    if (!s || !isFinite(s)) return "0:00";
    const h = Math.floor(s / 3600);
    const m = Math.floor((s % 3600) / 60);
    const sec = Math.floor(s % 60);
    const pad = (n) => String(n).padStart(2, "0");
    return h > 0 ? `${h}:${pad(m)}:${pad(sec)}` : `${m}:${pad(sec)}`;
  }

  function fmtRatio(inp, out) {
    if (!out || out <= 0) return "—";
    const pct = Math.round((1 - out / inp) * 100);
    return `${(inp / out).toFixed(2)}:1 · ${pct}% smaller`;
  }

  function jobFileName(j) {
    const p = j.source_rel_path || j.source_path || "";
    const parts = p.split(/[\\/]/);
    return parts[parts.length - 1] || p;
  }

  function jobVideoInfo(j) {
    const isPendingStats = !j.probe && !j.error_message && (
      j.status_reason === "Computing media stats…" ||
      ["listed", "ready", "queued", "probing"].includes(j.status)
    );
    const v = j.probe?.streams?.find((s) => s.codec_type === "video" && !s.disposition?.attached_pic);
    const dur = j.probe?.format?.duration_secs || 0;
    const br = j.probe?.format?.bit_rate || v?.bit_rate || (dur > 0 ? Math.round((j.input_bytes * 8) / dur) : 0);
    const mbps = br > 0 ? +(br / 1_000_000).toFixed(1) : 0;
    const codec = v?.codec_name ? v.codec_name.toUpperCase() : (isPendingStats ? "STATS…" : "VIDEO");
    const res = v?.width && v?.height ? `${v.width}×${v.height}` : (isPendingStats ? "Computing stats…" : "—");
    return { v, dur, br, mbps, codec, res, isPendingStats };
  }

  function activeQueue() {
    if (!snapshot) return null;
    return snapshot.queues.find((q) => q.id === snapshot.active_queue_id) || snapshot.queues[0] || null;
  }

  function isImagePath(p) {
    return /\.(jpg|jpeg|png|webp|bmp|gif|tiff?|heic|heif)$/i.test(p || "");
  }

  function activeMode(q) {
    const raw = (q?.tab_type || "encode").toLowerCase();
    return raw === "dedupe" ? "organize" : raw;
  }

  function activeTabMeta(q) {
    if (!q || !snapshot?.tab_meta) return { resource_source: null, forwarded_from: null, repair_refs: [], repair_video_only: false, repair_deep_scan: true, repair_timeout_secs: 300 };
    return snapshot.tab_meta[q.id] || { resource_source: null, forwarded_from: null, repair_refs: [], repair_video_only: false, repair_deep_scan: true, repair_timeout_secs: 300 };
  }

  function activeQueueJobs() {
    const q = activeQueue();
    if (!q || !snapshot) return [];
    return snapshot.jobs.filter((j) => j.queue_id === q.id);
  }

  function jobDecision(j) {
    return snapshot?.job_decisions?.[j.id] || "unreviewed";
  }

  function isProtectedSource(sourcePath) {
    return protectedSourceSet.has(sourcePath);
  }

  function sharedQueueName(j) {
    if (!snapshot) return null;
    if (isProtectedSource(j.source_path)) return "Protected ★";
    const owners = sharedSourceQueue.get(j.source_path);
    if (!owners) return null;
    if (owners.has(j.queue_id)) {
      for (const [queueId, name] of owners) if (queueId !== j.queue_id) return name;
      return null;
    }
    return owners.values().next().value || null;
  }

  function rebuildSourceLookups() {
    protectedSourceSet = new Set(snapshot?.protected_sources || []);
    sharedSourceQueue = new Map();
    if (!snapshot) return;
    const queueById = new Map(snapshot.queues.map((q) => [q.id, q]));
    for (const job of snapshot.jobs) {
      if (job.status === "completed" || !job.source_path) continue;
      let owners = sharedSourceQueue.get(job.source_path);
      if (!owners) sharedSourceQueue.set(job.source_path, owners = new Map());
      if (!owners.has(job.queue_id)) owners.set(job.queue_id, queueById.get(job.queue_id)?.name || "Other tab");
    }
    const queueOrder = new Map(snapshot.queues.map((q, index) => [q.id, index]));
    for (const [path, owners] of sharedSourceQueue) {
      if (owners.size > 1) {
        sharedSourceQueue.set(path, new Map([...owners].sort((a, b) => (queueOrder.get(a[0]) ?? 0) - (queueOrder.get(b[0]) ?? 0))));
      }
    }
  }

  function showToast(message, tone = "info", action = null) {
    const container = $("toast-container");
    if (!container) return;
    const el = document.createElement("div");
    el.className = `toast-item ${tone}`;
    const span = document.createElement("span");
    span.textContent = message;
    el.appendChild(span);
    if (action && action.label && typeof action.onClick === "function") {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "btn btn-sm";
      btn.style.background = "rgba(255,255,255,0.18)";
      btn.style.color = "#fff";
      btn.textContent = action.label;
      btn.onclick = () => {
        action.onClick();
        el.remove();
      };
      el.appendChild(btn);
    }
    container.appendChild(el);
    setTimeout(() => el.remove(), action ? 4600 : 3000);
  }

  function findQueueVolumeInfo(q) {
    if (!snapshot || !q) return null;
    if (q.destination_root) {
      const match = snapshot.volumes.find((v) => q.destination_root.startsWith(v.mount_point));
      if (match) return match;
    }
    const jobs = activeQueueJobs();
    if (jobs.length > 0 && jobs[0].dest_volume_id) {
      return snapshot.volumes.find((v) => v.volume_id === jobs[0].dest_volume_id) || snapshot.volumes[0];
    }
    return snapshot.volumes[0] || null;
  }

  function recordLiveSpeedPoint(ev) {
    if (!ev?.job_id) return;
    if (liveSpeedJobId !== ev.job_id) {
      liveSpeedJobId = ev.job_id;
      liveSpeedHistory = [];
    }
    if (ev.speed != null && ev.speed > 0) {
      liveSpeedHistory.push({
        elapsed_secs: ev.elapsed_secs || 0,
        out_time_secs: ev.out_time_secs || 0,
        speed: ev.speed,
        fps: ev.fps ?? null,
        bytes_written: ev.bytes_written || 0,
        est_final_ratio: ev.est_final_ratio ?? null,
      });
      if (liveSpeedHistory.length > 240) {
        liveSpeedHistory = liveSpeedHistory.filter((_, i, a) => i % 2 === 0 || i === a.length - 1);
      }
    }
  }

  let snapshotInFlight = false;
  let snapshotPending = false;
  let snapshotDebounceTimer = null;
  let didStartupProbeResume = false;

  function scheduleRefreshSnapshot(delayMs = 180) {
    if (snapshotDebounceTimer) clearTimeout(snapshotDebounceTimer);
    snapshotDebounceTimer = setTimeout(() => {
      snapshotDebounceTimer = null;
      refreshSnapshot();
    }, delayMs);
  }

  function flushDeferredRender() {
    if (!deferredFullRender || isUiInteractionBusy()) return;
    deferredFullRender = false;
    renderAll();
  }

  async function refreshSnapshot() {
    if (snapshotInFlight) {
      snapshotPending = true;
      return;
    }
    snapshotInFlight = true;
    try {
      snapshot = await invoke("get_snapshot");
      const ap = snapshot.active_progress;
      const srvHist = snapshot.active_speed_history || [];
      if (ap?.job_id) {
        if (liveSpeedJobId !== ap.job_id || srvHist.length >= liveSpeedHistory.length) {
          liveSpeedJobId = ap.job_id;
          liveSpeedHistory = srvHist.slice();
        }
      } else {
        liveSpeedJobId = null;
        liveSpeedHistory = [];
      }
      rebuildSourceLookups();
      const jobs = activeQueueJobs();
      if (!selectedJobId || !jobs.some((j) => j.id === selectedJobId)) {
        selectedJobId = jobs[0]?.id || null;
      }
      if (!didStartupProbeResume && (snapshot.jobs || []).some((j) => !j.probe && !j.error_message)) {
        didStartupProbeResume = true;
        invoke("resume_pending_probes").catch(() => {});
      }
      if (!filtersHydratedFromDb && snapshot.ui_filters && typeof snapshot.ui_filters === "object") {
        filtersHydratedFromDb = true;
        if (snapshot.ui_filters.tabs && typeof snapshot.ui_filters.tabs === "object") {
          persistedTabFilters = { ...snapshot.ui_filters.tabs };
        }
      }
      const qBeforeRender = activeQueue();
      if (qBeforeRender) applySavedTabFilters(qBeforeRender.id);
      if (isUiInteractionBusy()) {
        deferredFullRender = true;
        renderTabs();
        renderQueueBadges();
        renderActionBar();
        renderLineageBar();
      } else {
        deferredFullRender = false;
        renderAll();
      }
      const q = activeQueue();
      if (q && activeMode(q) === "organize" && !isUiInteractionBusy()) {
        loadOrganizeOverview(q.id, true);
      }
    } finally {
      snapshotInFlight = false;
      if (snapshotPending) {
        snapshotPending = false;
        scheduleRefreshSnapshot(120);
      }
    }
  }

  let orgOverviewInflight = null;
  async function loadOrganizeOverview(queueId, force = false) {
    if (!queueId) return;
    if (!force && organizeOverviewQueueId === queueId && organizeOverview) return;
    if (orgOverviewInflight === queueId && !force) return;
    orgOverviewInflight = queueId;
    try {
      const ov = await invoke("tab_get_organize_overview", { queueId });
      organizeOverview = ov;
      organizeOverviewQueueId = queueId;
      const tags = ov?.available_tags || [];
      if (tags.length > 0 && (!moveSelectedTag || !tags.includes(moveSelectedTag))) {
        moveSelectedTag = tags[0];
      }
      const q = activeQueue();
      if (q && q.id === queueId && activeMode(q) === "organize") {
        renderOrganizeView(q, activeQueueJobs());
        renderActionBar();
        renderSidebar();
      }
    } catch (_) {
    } finally {
      if (orgOverviewInflight === queueId) orgOverviewInflight = null;
    }
  }

  // =========================================================================
  // 3. TOP-LEVEL RENDERERS
  // =========================================================================
  function renderAll() {
    if (!snapshot) return;
    renderTabs();
    renderQueueBadges();
    renderActionBar();
    renderLineageBar();
    renderWorkspace();
    renderSidebar();
    renderFooter();
  }

  function renderTabs() {
    const strip = $("tabs-strip");
    strip.innerHTML = "";
    const queues = snapshot.queues || [];
    const activeIdx = queues.findIndex((q) => q.id === snapshot.active_queue_id);

    queues.forEach((q, idx) => {
      const isResourceActive = q.id === snapshot.active_queue_id && currentPlatformView === "transcode";
      const beforeActive = currentPlatformView === "transcode"
        ? idx === activeIdx - 1
        : (settingsTabOpen && currentPlatformView === "settings" && idx === queues.length - 1);
      const mode = activeMode(q);
      const qJobs = (snapshot.jobs || []).filter((j) => j.queue_id === q.id);
      const dedupeGroups = snapshot.tab_dedupe_groups?.[q.id] || [];
      const count = mode === "organize" && organizeSideTab === "duplicates" && dedupeGroups.length > 0
        ? dedupeGroups.reduce((a, g) => a + g.items.length, 0)
        : qJobs.length;

      const repairBusy = mode === "repair" && qJobs.some((j) => {
        const rs = snapshot.tab_repair_items?.[j.id]?.status;
        return rs === "diagnosing" || rs === "recovering";
      });
      const encBusy = mode === "encode" && q.is_running && !q.is_paused && qJobs.some((j) => ["encoding", "verifying", "publishing"].includes(j.status));
      const meta = MODE_META[mode] || MODE_META.encode;

      const item = document.createElement("div");
      item.dataset.tabQid = q.id;
      item.className = "tab-item chrome-tab " + (isResourceActive ? "active chrome-tab-active" : "chrome-tab-inactive") + (beforeActive ? " hide-divider" : "");

      const btn = document.createElement("button");
      btn.type = "button";
      btn.role = "tab";
      btn.className = "tab-select-btn";
      btn.setAttribute("aria-selected", String(isResourceActive));

      const tabProg = encBusy
        ? computeDualProgressMetrics(q, qJobs, snapshot?.active_progress?.queue_id === q.id ? snapshot.active_progress : null)
        : null;

      const iconWrap = document.createElement("span");
      iconWrap.className = "tab-mode-icon";
      if (mode === "encode" && (encBusy || qJobs.some((j) => j.status === "encoding"))) {
        iconWrap.style.color = "#F59E0B";
      }
      iconWrap.title = meta.fullLabel;
      iconWrap.innerHTML = encBusy || repairBusy ? `<span class="dot pulse" style="margin-right:2px;"></span>${meta.icon}` : meta.icon;
      btn.appendChild(iconWrap);

      const label = document.createElement("span");
      label.className = "tab-label";
      label.textContent = q.name;
      btn.appendChild(label);

      if (tabProg) {
        const progPill = document.createElement("span");
        progPill.className = "tab-prog-pill";
        progPill.setAttribute("data-tab-prog-pct", "");
        progPill.textContent = `${Math.round(tabProg.totPct)}%`;
        progPill.title = `${count} items · Total queue progress ${tabProg.totPct.toFixed(1)}%`;
        btn.appendChild(progPill);
      } else {
        const pill = document.createElement("span");
        pill.className = "tab-count-pill";
        pill.textContent = String(count);
        btn.appendChild(pill);
      }

      btn.addEventListener("click", async () => {
        if (currentPlatformView !== "transcode") {
          window.dispatchEvent(new CustomEvent("ms-request-switch-view", { detail: { view: "transcode" } }));
        }
        if (q.id !== snapshot.active_queue_id) {
          await invoke("select_queue_tab", { queueId: q.id });
        } else {
          renderTabs();
        }
      });
      btn.addEventListener("dblclick", () => {
        openPromptModal("Rename Resource Tab", "Tab name:", q.name, async (next) => {
          await invoke("rename_queue_tab", { queueId: q.id, name: next });
        });
      });
      item.appendChild(btn);

      if (queues.length > 1) {
        const close = document.createElement("button");
        close.type = "button";
        close.className = "tab-close";
        close.innerHTML = `<svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><path stroke-linecap="round" stroke-linejoin="round" d="M6 18 18 6M6 6l12 12"/></svg>`;
        close.title = "Close tab";
        close.addEventListener("click", (e) => {
          e.stopPropagation();
          requestCloseTab(q, count, encBusy || repairBusy);
        });
        item.appendChild(close);
      }

      if (encBusy) {
        const track = document.createElement("div");
        track.className = "tab-prog-track";
        const fill = document.createElement("div");
        fill.className = "tab-prog-fill";
        fill.setAttribute("data-tab-prog-fill", "");
        const tabPct = computeDualProgressMetrics(q, qJobs, snapshot?.active_progress?.queue_id === q.id ? snapshot.active_progress : null)?.totPct || 0;
        fill.style.width = `${Math.max(2, tabPct).toFixed(1)}%`;
        track.appendChild(fill);
        item.appendChild(track);
      }

      strip.appendChild(item);
    });

    // Special System Tab: Settings (pinned cleanly at the end of the strip when open)
    if (settingsTabOpen) {
      const isSettingsActive = currentPlatformView === "settings";
      const sItem = document.createElement("div");
      sItem.className = "tab-item chrome-tab " + (isSettingsActive ? "active chrome-tab-active" : "chrome-tab-inactive");

      const sBtn = document.createElement("button");
      sBtn.type = "button";
      sBtn.role = "tab";
      sBtn.className = "tab-select-btn";
      sBtn.setAttribute("aria-selected", String(isSettingsActive));
      sBtn.innerHTML = `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path stroke-linecap="round" stroke-linejoin="round" d="M9.594 3.94c.09-.542.56-.94 1.11-.94h2.593c.55 0 1.02.398 1.11.94l.213 1.281c.063.374.313.686.645.87.074.04.147.083.22.127.325.196.72.257 1.075.124l1.217-.456a1.125 1.125 0 0 1 1.37.49l1.296 2.247a1.125 1.125 0 0 1-.26 1.431l-1.003.827c-.293.241-.438.613-.43.992a7.723 7.723 0 0 1 0 .255c-.008.378.137.75.43.991l1.004.827c.424.35.534.955.26 1.43l-1.298 2.247a1.125 1.125 0 0 1-1.369.491l-1.217-.456c-.355-.133-.75-.072-1.076.124a6.47 6.47 0 0 1-.22.128c-.331.183-.581.495-.644.869l-.213 1.281c-.09.543-.56.94-1.11.94h-2.594c-.55 0-1.019-.398-1.11-.94l-.213-1.281c-.062-.374-.312-.686-.644-.87a6.52 6.52 0 0 1-.22-.127c-.325-.196-.72-.257-1.076-.124l-1.217.456a1.125 1.125 0 0 1-1.369-.49l-1.297-2.247a1.125 1.125 0 0 1 .26-1.431l1.004-.827c.292-.24.437-.613.43-.991a6.932 6.932 0 0 1 0-.255c.007-.38-.138-.751-.43-.992l-1.004-.827a1.125 1.125 0 0 1-.26-1.43l1.297-2.247a1.125 1.125 0 0 1 1.37-.491l1.216.456c.356.133.751.072 1.076-.124.072-.044.146-.086.22-.128.332-.183.582-.495.644-.869l.214-1.28Z"/><path stroke-linecap="round" stroke-linejoin="round" d="M15 12a3 3 0 1 1-6 0 3 3 0 0 1 6 0Z"/></svg><span class="tab-label">Settings</span>`;
      sBtn.onclick = () => {
        window.dispatchEvent(new CustomEvent("ms-request-switch-view", { detail: { view: "settings" } }));
      };
      sItem.appendChild(sBtn);

      const sClose = document.createElement("button");
      sClose.type = "button";
      sClose.className = "tab-close";
      sClose.innerHTML = `<svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><path stroke-linecap="round" stroke-linejoin="round" d="M6 18 18 6M6 6l12 12"/></svg>`;
      sClose.title = "Close Settings tab";
      sClose.onclick = (e) => {
        e.stopPropagation();
        settingsTabOpen = false;
        if (currentPlatformView === "settings") {
          window.dispatchEvent(new CustomEvent("ms-request-switch-view", { detail: { view: "transcode" } }));
        } else {
          renderTabs();
        }
      };
      sItem.appendChild(sClose);
      strip.appendChild(sItem);
    }
  }

  function requestCloseTab(q, count, isBusy) {
    if (snapshot.queues.length <= 1) {
      return showToast("At least one workspace tab must remain open.", "info");
    }
    if (count === 0 && !isBusy) {
      invoke("delete_queue_tab", { queueId: q.id }).catch((e) => showToast(String(e), "warn"));
      return;
    }
    if (isBusy) {
      return showToast("Pause or cancel active work in this tab before closing it.", "warn");
    }
    openModal(
      `Delete "${q.name}" tab?`,
      `<p>This ${(MODE_META[activeMode(q)] || MODE_META.encode).fullLabel} tab holds <strong>${count}</strong> item${count === 1 ? "" : "s"}. Deleting the tab removes its workspace list only — your original videos on disk are never touched.</p>`,
      [
        { label: "Cancel", cls: "btn", onClick: closeModal },
        {
          label: "Delete Tab",
          cls: "btn btn-danger",
          onClick: async () => {
            closeModal();
            try {
              await invoke("delete_queue_tab", { queueId: q.id });
              showToast(`Deleted tab "${q.name}"`, "info");
            } catch (err) {
              showToast(String(err), "warn");
            }
          },
        },
      ]
    );
  }

  function renderActionBar() {
    const q = activeQueue();
    if (!q) return;
    const mode = activeMode(q);
    const jobs = activeQueueJobs();

    // Update mode switcher active state
    document.querySelectorAll("#tab-mode-switcher .tab-mode-btn").forEach((btn) => {
      const targetMode = btn.getAttribute("data-tab-mode");
      btn.classList.toggle("active", targetMode === mode);
    });

    // Show Preview 15s in Explore & Transcode when resources attached
    const prevBtn = $("btn-preview-15s");
    const showPreview = (mode === "explore" || mode === "encode") && jobs.length > 0;
    prevBtn.classList.toggle("hidden", !showPreview);

    // Forward button state + count
    const fwdPlan = getDefaultForwardPlan(q, jobs);
    const fwdBtn = $("btn-forward-tab");
    const fwdCount = $("forward-tab-count");
    fwdBtn.disabled = jobs.length === 0;
    if (fwdPlan.jobIds.length > 0) {
      fwdCount.textContent = String(fwdPlan.jobIds.length);
      fwdCount.classList.remove("hidden");
    } else {
      fwdCount.classList.add("hidden");
    }

    // Filter pills & Primary CTA per mode
    const pills = $("filter-pills-container");
    pills.innerHTML = "";
    const startBtn = $("btn-start-queue");
    const pauseBtn = $("btn-pause-after");
    const cancelBtn = $("btn-cancel-current");
    pauseBtn.classList.add("hidden");
    cancelBtn.classList.add("hidden");

    if (mode === "encode") {
      const selectable = (j) => isEncodeSelectableJob(j);
      const selectedReadyCount = jobs.filter((j) => checkedJobIds.has(j.id) && selectable(j) && j.plan?.is_ready).length;
      const selectedProbingCount = jobs.filter((j) => checkedJobIds.has(j.id) && selectable(j) && !j.plan).length;
      const tabQueued = jobs.filter(isQueuedJob);
      const activeOrWaitingCount = tabQueued.filter((j) => ["ready", "queued", "probing", "encoding", "verifying", "publishing"].includes(j.status)).length;
      const attCount = jobs.filter((j) => j.status === "needs_attention").length;
      const activeJob = tabQueued.find((j) => ["encoding", "verifying", "publishing"].includes(j.status));
      const inTabQueue = activeEncodeSubView(q) === "queue";

      const viewQueueBtn = $("btn-view-encode-queue");
      const viewStatsBtn = $("btn-view-encode-stats");
      const subViewNow = activeEncodeSubView(q);
      if (viewStatsBtn) {
        viewStatsBtn.classList.toggle("hidden", jobs.length === 0);
        viewStatsBtn.classList.toggle("active", subViewNow === "stats");
        viewStatsBtn.textContent = subViewNow === "stats" ? "← Video List" : "Stats & Graphs";
      }
      if (viewQueueBtn) {
        viewQueueBtn.classList.toggle("hidden", jobs.length === 0 && tabQueued.length === 0);
        viewQueueBtn.classList.toggle("active", inTabQueue);
        if (inTabQueue) {
          viewQueueBtn.textContent = "← Video List";
        } else {
          const cnt = activeOrWaitingCount > 0 ? activeOrWaitingCount : tabQueued.length;
          viewQueueBtn.textContent = `Queue (${cnt})`;
        }
      }

      if (attCount > 0) {
        const b = document.createElement("button");
        b.type = "button";
        b.className = "pill-filter-btn" + (encodeFilters.status === "needs_attention" ? " active" : "");
        b.textContent = `${attCount} need review`;
        b.onclick = () => {
          encodeFilters.status = encodeFilters.status === "needs_attention" ? "all" : "needs_attention";
          renderWorkspace();
          renderActionBar();
        };
        pills.appendChild(b);
      }

      if (activeJob) {
        pauseBtn.classList.remove("hidden");
        pauseBtn.textContent = q.pause_after_current ? "Pause scheduled" : "Pause after file";
        cancelBtn.classList.remove("hidden");
      }

      startBtn.classList.toggle("hidden", inTabQueue || subViewNow === "stats");
      startBtn.disabled = selectedReadyCount === 0;
      startBtn.textContent = selectedReadyCount > 0
        ? `Add ${selectedReadyCount} to Queue`
        : selectedProbingCount > 0
          ? `Waiting Stats (${selectedProbingCount})…`
          : "Select Videos to Queue";
    } else {
      startBtn.classList.remove("hidden");
      $("btn-view-encode-stats")?.classList.add("hidden");
      $("btn-view-encode-stats")?.classList.remove("active");
      const prevViewBtn = $("btn-view-encode-queue");
      if (prevViewBtn) {
        prevViewBtn.classList.add("hidden");
        prevViewBtn.classList.remove("active");
      }
    }
    if (mode === "explore") {
      const compCount = jobs.filter((j) => ["compress_balanced", "compress_compact"].includes(jobDecision(j))).length;
      startBtn.disabled = compCount === 0;
      startBtn.textContent = compCount > 0 ? `Send ${compCount} to Transcode` : "Tag Videos to Compress";
    } else if (mode === "organize") {
      const trashCount = getOrgSelectedSet(q?.id).size;
      const isEmbedded = Boolean(EMBEDDED_ORG_PANELS[organizeSideTab]);
      startBtn.classList.toggle("hidden", isEmbedded);
      startBtn.disabled = jobs.length === 0 || dedupeScanning || ocrScanning || faceScanning;
      if (!isEmbedded) {
        if (organizeSideTab === "duplicates") {
          if (dedupeScanning) {
            startBtn.textContent = "Scanning…";
          } else if (trashCount > 0) {
            startBtn.textContent = `Delete ${trashCount} Selected`;
          } else {
            startBtn.textContent = "Scan Duplicates";
            startBtn.disabled = jobs.length < 2;
          }
        } else if (organizeSideTab === "watermarks") {
          startBtn.textContent = ocrScanning ? "Extracting…" : "Extract Watermarks";
        } else if (organizeSideTab === "faces") {
          startBtn.textContent = faceScanning ? "Grouping…" : "Detect People";
        } else if (organizeSideTab === "folder") {
          startBtn.textContent = "Preview Move/Copy";
        } else {
          startBtn.textContent = trashCount > 0 ? `Delete ${trashCount} Selected` : "Scan Duplicates";
        }
      }
    } else if (mode === "repair") {
      startBtn.classList.remove("hidden");
      const unrepaired = jobs.filter((j) => {
        const st = snapshot.tab_repair_items?.[j.id]?.status;
        return !["recovered", "partial_recovery"].includes(st);
      });
      const busy = jobs.some((j) => ["diagnosing", "recovering"].includes(snapshot.tab_repair_items?.[j.id]?.status));
      startBtn.disabled = jobs.length === 0 || busy || unrepaired.length === 0;
      startBtn.textContent = busy ? "Repairing…" : unrepaired.length > 0 ? `Repair ${unrepaired.length} Clip${unrepaired.length > 1 ? "s" : ""}` : "All Clips Repaired";
    }
  }

  const statsProgressByQueue = new Map(); // queueId -> { done, total, current_file }
  function renderStatsProgressBanner(q, jobs) {
    const banner = $("stats-progress-banner");
    if (!banner) return;
    if (!q || !jobs || jobs.length === 0) {
      banner.classList.add("hidden");
      return;
    }
    const pendingJobs = jobs.filter((j) => !j.probe && !j.error_message && (
      j.status_reason === "Computing media stats…" ||
      ["listed", "ready", "queued", "probing"].includes(j.status)
    ));
    const sp = statsProgressByQueue.get(q.id);
    const total = Math.max(jobs.length, sp?.total || 0);
    const done = Math.max(0, total - pendingJobs.length);
    if (pendingJobs.length === 0 && !(sp && sp.done < sp.total)) {
      banner.classList.add("hidden");
      return;
    }
    const showDone = sp && sp.total >= total ? Math.max(done, sp.done) : done;
    const pct = total > 0 ? Math.min(100, Math.round((showDone / total) * 100)) : 0;
    const rem = Math.max(0, total - showDone);
    banner.classList.remove("hidden");
    const tEl = $("stats-prog-title");
    const fEl = $("stats-prog-file");
    const pEl = $("stats-prog-pct");
    const fillEl = $("stats-prog-fill");
    if (tEl) tEl.textContent = `Computing media stats: ${showDone} / ${total} done (${rem} remaining)`;
    if (fEl) fEl.textContent = sp?.current_file ? `· ${sp.current_file}` : "";
    if (pEl) pEl.textContent = `${pct}%`;
    if (fillEl) fillEl.style.width = `${Math.max(2, pct)}%`;
  }

  function renderLineageBar() {
    const q = activeQueue();
    const bar = $("resource-lineage-bar");
    const jobs = activeQueueJobs();
    if (!q || jobs.length === 0) {
      bar.classList.add("hidden");
      renderStatsProgressBanner(null, []);
      return;
    }
    bar.classList.remove("hidden");
    const meta = activeTabMeta(q);
    const totalBytes = jobs.reduce((a, b) => a + (b.input_bytes || 0), 0);
    const badgeHtml = meta.forwarded_from
      ? `<span class="badge" style="margin-right:6px;">← Forwarded from ${escapeHtml(meta.forwarded_from)}</span>`
      : "";
    $("resource-lineage-text").innerHTML = `${badgeHtml}<span>${escapeHtml(meta.resource_source || `${jobs.length} attached resource${jobs.length === 1 ? "" : "s"}`)}</span>`;
    const sp = statsProgressByQueue.get(q.id);
    const statsLabel = sp && sp.done < sp.total
      ? `Analyzing stats ${sp.done}/${sp.total}… · `
      : "";
    $("resource-lineage-meta").textContent = `${statsLabel}${(MODE_META[activeMode(q)] || MODE_META.encode).fullLabel} · ${jobs.length} items · ${fmtBytes(totalBytes)}`;
    renderStatsProgressBanner(q, jobs);
  }

  function renderWorkspace() {
    const q = activeQueue();
    if (!q) return;
    applySavedTabFilters(q.id);
    const mode = activeMode(q);
    const jobs = activeQueueJobs();

    const views = {
      explore: $("mode-view-explore"),
      encode: $("mode-view-encode"),
      organize: $("mode-view-organize"),
      repair: $("mode-view-repair"),
    };
    Object.values(views).forEach((el) => el.classList.add("hidden"));
    $("forward-sticky-bar").classList.add("hidden");

    if (jobs.length === 0 && mode !== "organize") {
      $("empty-drop-state").classList.remove("hidden");
      renderEmptyState(q, mode);
      return;
    }
    $("empty-drop-state").classList.add("hidden");

    if (mode !== "organize" && activeEmbeddedTool !== null) {
      activeEmbeddedTool = null;
      window.dispatchEvent(new CustomEvent("ms-org-tool-deactivated"));
    }

    if (mode === "explore") {
      views.explore.classList.remove("hidden");
      renderExploreView(q, jobs);
    } else if (mode === "organize") {
      views.organize.classList.remove("hidden");
      renderOrganizeView(q, jobs);
    } else if (mode === "repair") {
      views.repair.classList.remove("hidden");
      renderRepairView(q, jobs);
    } else {
      views.encode.classList.remove("hidden");
      const listView = $("tab-encode-list-view");
      const statsView = $("tab-encode-stats-view");
      const queueView = $("tab-encode-queue-view");
      const subView = activeEncodeSubView(q);
      listView?.classList.toggle("hidden", subView !== "list");
      statsView?.classList.toggle("hidden", subView !== "stats");
      queueView?.classList.toggle("hidden", subView !== "queue");
      if (subView === "queue") {
        renderTabQueueView(q, jobs);
      } else if (subView === "stats") {
        renderStatsGraphView(statsView, q, jobs, { mode: "encode" });
      } else {
        renderBanners(q, jobs);
        renderQueueList(q, jobs);
      }
    }
  }

  function renderEmptyState(q, mode) {
    const meta = MODE_META[mode] || MODE_META.encode;
    $("empty-drop-title").textContent = `Attach videos or a folder to "${q.name}"`;
    $("empty-defaults-summary").textContent = `Active mode: ${meta.fullLabel} — ${meta.desc}`;

    const picker = $("empty-mode-picker");
    picker.innerHTML = Object.entries(MODE_META).map(([key, m]) => `
      <button type="button" data-empty-mode="${key}" class="empty-mode-card ${key === mode ? "active" : ""}">
        <div class="inline-row" style="gap:6px;font-size:12px;font-weight:600;">${m.icon}<span>${m.label}</span></div>
        <div class="muted" style="font-size:10.5px;margin-top:4px;line-height:1.35;">${escapeHtml(m.desc)}</div>
      </button>
    `).join("");

    picker.querySelectorAll("[data-empty-mode]").forEach((btn) => {
      btn.addEventListener("click", async () => {
        const nextMode = btn.getAttribute("data-empty-mode");
        await invoke("set_queue_tab_type", { queueId: q.id, tabType: nextMode });
      });
    });
  }

  // =========================================================================
  // 4. MODE VIEWS: EXPLORE | TRANSCODE | ORGANIZE | REPAIR
  // =========================================================================
  function renderExploreView(q, jobs) {
    const el = $("mode-view-explore");
    const counts = {
      all: jobs.length,
      unreviewed: jobs.filter((j) => jobDecision(j) === "unreviewed").length,
      compress: jobs.filter((j) => ["compress_balanced", "compress_compact"].includes(jobDecision(j))).length,
      protected: jobs.filter((j) => jobDecision(j) === "protected").length,
      repair: jobs.filter((j) => jobDecision(j) === "repair").length,
    };

    let visible = [...jobs];
    if (exploreFilterMode === "unreviewed") visible = visible.filter((j) => jobDecision(j) === "unreviewed");
    else if (exploreFilterMode === "compress") visible = visible.filter((j) => ["compress_balanced", "compress_compact"].includes(jobDecision(j)));
    else if (exploreFilterMode === "protected") visible = visible.filter((j) => jobDecision(j) === "protected");
    else if (exploreFilterMode === "repair") visible = visible.filter((j) => jobDecision(j) === "repair");

    if (sortMode === "bitrate") visible.sort((a, b) => jobVideoInfo(b).br - jobVideoInfo(a).br);
    else visible.sort((a, b) => b.input_bytes - a.input_bytes);

    const maxBytes = Math.max(1, ...jobs.map((j) => j.input_bytes || 0));

    el.innerHTML = `
      <div class="explore-filter-bar">
        <div class="inline-row" style="flex-wrap:wrap;">
          ${[
            ["all", `All (${counts.all})`],
            ["unreviewed", `Unreviewed (${counts.unreviewed})`],
            ["compress", `To Compress (${counts.compress})`],
            ["protected", `Protected ★ (${counts.protected})`],
            ["repair", `Repair (${counts.repair})`],
          ].map(([k, lbl]) => `<button type="button" data-exp-flt="${k}" class="pill-filter-btn ${exploreFilterMode === k ? "active" : ""}">${lbl}</button>`).join("")}
        </div>
        <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
          <div class="btn-segmented-group" role="group" aria-label="Explore display mode">
            <button type="button" data-exp-view="list" class="btn btn-sm ${exploreViewMode !== "stats" ? "btn-primary" : "btn-secondary"}">List</button>
            <button type="button" data-exp-view="stats" class="btn btn-sm ${exploreViewMode === "stats" ? "btn-primary" : "btn-secondary"}">Stats &amp; Graphs</button>
          </div>
          <label class="inline-row muted" style="font-size:12px;">
            <span>Sort:</span>
            <select id="sel-explore-sort" class="compact-sel">
              <option value="largest" ${sortMode !== "bitrate" ? "selected" : ""}>Largest First (Reclaim Max GB)</option>
              <option value="bitrate" ${sortMode === "bitrate" ? "selected" : ""}>Highest Bitrate First</option>
            </select>
          </label>
        </div>
      </div>
      <div id="explore-rows-list" class="sidebar-panel-stack"></div>
    `;

    el.querySelectorAll("[data-exp-view]").forEach((b) => {
      b.onclick = () => {
        exploreViewMode = b.getAttribute("data-exp-view") || "list";
        renderExploreView(q, jobs);
      };
    });
    el.querySelectorAll("[data-exp-flt]").forEach((b) => {
      b.onclick = () => {
        exploreFilterMode = b.getAttribute("data-exp-flt");
        persistActiveTabFiltersIfChanged(q);
        renderExploreView(q, jobs);
      };
    });
    el.querySelector("#sel-explore-sort").onchange = (e) => {
      sortMode = e.target.value;
      persistActiveTabFiltersIfChanged(q);
      renderExploreView(q, jobs);
    };

    const list = el.querySelector("#explore-rows-list");
    if (exploreViewMode === "stats") {
      renderStatsGraphView(list, q, visible, { mode: "explore" });
      return;
    }
    for (const j of visible) {
      const dec = jobDecision(j);
      const info = jobVideoInfo(j);
      const pct = Math.max(4, Math.round(((j.input_bytes || 0) / maxBytes) * 100));
      const row = document.createElement("article");
      const decCls = dec === "protected" ? "dec-protected" : dec.startsWith("compress") ? "dec-compress" : dec === "repair" ? "dec-repair" : "";
      row.className = `explore-row ${decCls} ${j.id === selectedJobId ? "selected" : ""}`;

      let badgeHtml = `<span class="badge">Unreviewed</span>`;
      if (dec === "protected") badgeHtml = `<span class="badge badge-warn">★ Protected · Keep Original</span>`;
      else if (dec === "compress_balanced") badgeHtml = `<span class="badge badge-ok">Compress · Balanced HEVC</span>`;
      else if (dec === "compress_compact") badgeHtml = `<span class="badge badge-ok">Compress · Compact AV1</span>`;
      else if (dec === "repair") badgeHtml = `<span class="badge badge-err">Needs Repair</span>`;

      row.innerHTML = `
        <div class="explore-size-fill" style="width:${pct}%"></div>
        <div class="explore-row-inner">
          <div class="min-w-0" style="flex:1;">
            <div class="inline-row" style="flex-wrap:wrap;gap:6px;">
              <strong style="font-size:13px;">${escapeHtml(jobFileName(j))}</strong>
              ${badgeHtml}
            </div>
            <div class="muted tabular-nums" style="font-size:11.5px;margin-top:3px;">
              ${escapeHtml(info.codec)} · ${escapeHtml(info.res)} · ${info.mbps > 0 ? info.mbps + " Mbps" : "—"} · ${fmtDuration(info.dur)} · <span class="mono">${escapeHtml(j.source_rel_path)}</span>
            </div>
          </div>
          <div class="inline-row" style="gap:10px;">
            <div style="text-align:right;" class="tabular-nums">
              <div style="font-size:13px;font-weight:700;">${fmtBytes(j.input_bytes)}</div>
              <div class="muted" style="font-size:10.5px;">${pct}% of largest</div>
            </div>
            <div class="triage-group">
              <button type="button" class="triage-btn ${dec === "protected" ? "active-protect" : ""}" data-tag="${j.id}:protected">★ Keep</button>
              <button type="button" class="triage-btn ${dec === "compress_balanced" ? "active-balanced" : ""}" data-tag="${j.id}:compress_balanced">Balanced</button>
              <button type="button" class="triage-btn ${dec === "compress_compact" ? "active-compact" : ""}" data-tag="${j.id}:compress_compact">Compact</button>
              <button type="button" class="triage-btn ${dec === "repair" ? "active-repair" : ""}" data-tag="${j.id}:repair">Repair</button>
            </div>
            <button type="button" class="btn btn-ghost btn-sm" data-rm="${j.id}" title="Remove from tab">×</button>
          </div>
        </div>
      `;

      row.addEventListener("click", (e) => {
        if (e.target.closest("button")) return;
        selectedJobId = j.id;
        sidebarMode = "job";
        sidebarOpen = true;
        renderAll();
      });
      row.querySelectorAll("[data-tag]").forEach((b) => {
        b.onclick = async (e) => {
          e.stopPropagation();
          const [jid, val] = b.getAttribute("data-tag").split(":");
          const next = dec === val ? "unreviewed" : val;
          selectedJobId = jid;
          await invoke("set_job_decision", { jobId: jid, decision: next });
        };
      });
      row.querySelector("[data-rm]").onclick = (e) => {
        e.stopPropagation();
        invoke("remove_pending_jobs", { jobIds: [j.id] });
      };
      list.appendChild(row);
    }

    // Sticky pipeline handoff bar
    const compressItems = jobs.filter((j) => ["compress_balanced", "compress_compact"].includes(jobDecision(j)));
    const repairItems = jobs.filter((j) => jobDecision(j) === "repair");
    if (compressItems.length > 0 || repairItems.length > 0) {
      const bar = $("forward-sticky-bar");
      bar.classList.remove("hidden");
      const compBytes = compressItems.reduce((a, b) => a + b.input_bytes, 0);
      bar.innerHTML = `
        <div class="tabular-nums" style="font-size:12px;">
          <strong>Ready to forward:</strong>
          ${compressItems.length > 0 ? `<span style="color:var(--ok);margin-left:8px;">${compressItems.length} to Compress (${fmtBytes(compBytes)})</span>` : ""}
          ${repairItems.length > 0 ? `<span style="color:var(--danger);margin-left:8px;">${repairItems.length} to Repair</span>` : ""}
        </div>
        <div class="inline-row">
          ${repairItems.length > 0 ? `<button type="button" id="stk-fwd-repair" class="btn btn-sm btn-danger-outline">Forward ${repairItems.length} → Repair Tab</button>` : ""}
          ${compressItems.length > 0 ? `<button type="button" id="stk-fwd-transcode" class="btn btn-sm btn-primary">Forward ${compressItems.length} → Transcode Tab</button>` : ""}
        </div>
      `;
      bar.querySelector("#stk-fwd-transcode")?.addEventListener("click", () => {
        openForwardModal(compressItems.map((j) => j.id), "encode", "clips tagged for compression", false);
      });
      bar.querySelector("#stk-fwd-repair")?.addEventListener("click", () => {
        openForwardModal(repairItems.map((j) => j.id), "repair", "damaged clips for repair", false);
      });
    }
  }

  function computeDualProgressMetrics(q, jobs, prog) {
    const batchJobs = (jobs || []).filter(isQueuedJob);
    if (batchJobs.length === 0) return null;

    const doneJobs = batchJobs.filter((j) => ["completed", "below_savings_target"].includes(j.status));
    const completedJobs = batchJobs.filter((j) => j.status === "completed");
    const waitingJobs = batchJobs.filter((j) => ["queued", "ready", "probing"].includes(j.status));
    const failedCount = batchJobs.filter((j) => ["failed", "interrupted", "needs_attention", "canceled"].includes(j.status)).length;
    const activeJob = (prog && batchJobs.find((j) => j.id === prog.job_id))
      || batchJobs.find((j) => ["encoding", "verifying", "publishing"].includes(j.status))
      || null;
    const liveProg = activeJob && prog && prog.job_id === activeJob.id ? prog : null;

    let curPct = 0;
    let curTitle = "";
    let curStat = "";
    if (activeJob) {
      if (["verifying", "publishing"].includes(activeJob.status)) {
        curPct = 99;
        curTitle = `${jobFileName(activeJob)} (${statusLabel(activeJob.status)})`;
        curStat = "99%";
      } else {
        const dur = liveProg?.duration_secs || activeJob.probe?.format?.duration_secs || 0;
        const outTime = liveProg?.out_time_secs || 0;
        curPct = dur > 0 ? Math.min(100, (outTime / dur) * 100) : 0;
        const parts = [`${curPct.toFixed(1)}%`];
        if (liveProg?.speed) parts.push(`${liveProg.speed.toFixed(2)}x`);
        if (liveProg?.eta_secs) parts.push(`ETA ${fmtDuration(liveProg.eta_secs)}`);
        curTitle = jobFileName(activeJob);
        curStat = parts.join(" · ");
      }
    } else if (waitingJobs.length > 0) {
      curPct = 0;
      curTitle = `${q?.is_paused ? "Paused · Next" : "Next"}: ${jobFileName(waitingJobs[0])}`;
      curStat = "Waiting";
    } else {
      curPct = 100;
      curTitle = failedCount > 0 ? `Finished (${failedCount} need review)` : "All queued videos finished";
      curStat = "100%";
    }

    const totalBytes = batchJobs.reduce((s, j) => s + (j.input_bytes || 0), 0);
    const doneBytes = doneJobs.reduce((s, j) => s + (j.input_bytes || 0), 0);
    const activeFracBytes = activeJob ? (activeJob.input_bytes || 0) * (curPct / 100) : 0;
    const totPct = totalBytes > 0
      ? Math.min(100, ((doneBytes + activeFracBytes) / totalBytes) * 100)
      : (batchJobs.length > 0 ? (doneJobs.length / batchJobs.length) * 100 : 0);
    const totTitle = `${doneJobs.length} / ${batchJobs.length} videos · ${fmtBytes(doneBytes + activeFracBytes)} / ${fmtBytes(totalBytes)}`;
    const totStat = `${totPct.toFixed(1)}%`;

    let summaryText = "";
    if (completedJobs.length > 0) {
      const sumIn = completedJobs.reduce((s, j) => s + (j.input_bytes || 0), 0);
      const sumOut = completedJobs.reduce((s, j) => s + (j.output_bytes || 0), 0);
      if (sumIn > 0 && sumOut > 0) {
        const saved = Math.max(0, sumIn - sumOut);
        const pctSaved = Math.round((saved / sumIn) * 100);
        const keptCount = completedJobs.filter((j) => j.cleanup_outcome !== "trashed").length;
        summaryText = `${fmtBytes(sumIn)} → ${fmtBytes(sumOut)} (${pctSaved}% smaller · ${fmtBytes(saved)} saved) · ${keptCount} kept`;
      }
    }

    return {
      activeJob,
      completedJobs,
      curPct,
      curTitle,
      curStat,
      totPct,
      totTitle,
      totStat,
      summaryText,
    };
  }

  function buildDualProgressCardHtml(q, jobs, prog, opts = {}) {
    const m = computeDualProgressMetrics(q, jobs, prog);
    if (!m) return "";
    const inQueuePage = Boolean(opts.inQueuePage);
    return `
      <div class="dual-progress-card ${inQueuePage ? "in-queue-page" : ""}" data-dual-prog-card>
        <div class="dual-prog-header">
          <div class="inline-row" style="gap:8px;min-width:0;flex-wrap:wrap;">
            <strong>${m.activeJob ? "Encoding Queue Active" : m.completedJobs.length > 0 ? "Queue Progress" : "Queue Ready"}</strong>
            ${m.summaryText ? `<span class="muted tabular-nums" data-dual-summary>${escapeHtml(m.summaryText)}</span>` : ""}
          </div>
          <div class="inline-row" style="gap:6px;flex-wrap:wrap;">
            ${m.activeJob && !inQueuePage ? `<button type="button" class="btn btn-sm btn-secondary" data-dual-live>Live</button>` : ""}
            ${m.completedJobs.length > 0 ? `<button type="button" class="btn btn-sm btn-secondary" data-dual-show>Show Output</button><button type="button" class="btn btn-sm btn-primary" data-dual-review>Review Originals…</button>` : ""}
          </div>
        </div>
        <div class="dual-prog-bars">
          <div class="dual-prog-item">
            <div class="dual-prog-row">
              <span class="truncate" style="min-width:0;" title="${escapeHtml(m.curTitle)}"><strong>Current Video:</strong> <span data-dual-cur-title>${escapeHtml(m.curTitle)}</span></span>
              <span class="tabular-nums muted" style="flex-shrink:0;font-weight:600;" data-dual-cur-stat>${escapeHtml(m.curStat)}</span>
            </div>
            <div class="dual-prog-track"><div class="dual-prog-fill" data-dual-cur-fill style="width:${m.curPct.toFixed(1)}%"></div></div>
          </div>
          <div class="dual-prog-item">
            <div class="dual-prog-row">
              <span class="truncate" style="min-width:0;"><strong>Total Progress:</strong> <span data-dual-tot-title>${escapeHtml(m.totTitle)}</span></span>
              <span class="tabular-nums muted" style="flex-shrink:0;font-weight:600;" data-dual-tot-stat>${escapeHtml(m.totStat)}</span>
            </div>
            <div class="dual-prog-track"><div class="dual-prog-fill is-total" data-dual-tot-fill style="width:${m.totPct.toFixed(1)}%"></div></div>
          </div>
        </div>
      </div>
    `;
  }

  function wireDualProgressCardActions(rootEl, q, jobs, prog) {
    if (!rootEl) return;
    const m = computeDualProgressMetrics(q, jobs, prog);
    if (!m) return;
    rootEl.querySelector("[data-dual-live]")?.addEventListener("click", () => {
      if (m.activeJob) openLivePreviewModal(m.activeJob.id);
    });
    rootEl.querySelector("[data-dual-show]")?.addEventListener("click", () => {
      if (m.completedJobs.length > 0) invoke("reveal_output", { path: m.completedJobs[0].destination_path });
    });
    rootEl.querySelector("[data-dual-review]")?.addEventListener("click", () => openReviewOriginalsModal(q.id));
  }

  function updateDualProgressBarsDom(q, jobs, prog) {
    const m = computeDualProgressMetrics(q, jobs, prog);
    if (!m) return;
    document.querySelectorAll("[data-dual-prog-card]").forEach((card) => {
      const cTitle = card.querySelector("[data-dual-cur-title]");
      const cStat = card.querySelector("[data-dual-cur-stat]");
      const cFill = card.querySelector("[data-dual-cur-fill]");
      const tTitle = card.querySelector("[data-dual-tot-title]");
      const tStat = card.querySelector("[data-dual-tot-stat]");
      const tFill = card.querySelector("[data-dual-tot-fill]");
      if (cTitle) cTitle.textContent = m.curTitle;
      if (cStat) cStat.textContent = m.curStat;
      if (cFill) cFill.style.width = `${m.curPct.toFixed(1)}%`;
      if (tTitle) tTitle.textContent = m.totTitle;
      if (tStat) tStat.textContent = m.totStat;
      if (tFill) tFill.style.width = `${m.totPct.toFixed(1)}%`;
    });
  }

  function renderBanners(q, jobs) {
    const area = $("banner-area");
    area.innerHTML = "";
    const activeProg = snapshot?.active_progress && snapshot.active_progress.queue_id === q.id
      ? snapshot.active_progress
      : null;
    const dualHtml = buildDualProgressCardHtml(q, jobs, activeProg, { inQueuePage: false });
    if (dualHtml) {
      area.innerHTML = dualHtml;
      wireDualProgressCardActions(area, q, jobs, activeProg);
    }

    const otherRunning = snapshot.queues.find((oq) =>
      oq.id !== q.id && oq.is_running && !oq.is_paused && snapshot.jobs.some((j) => j.queue_id === oq.id && ["encoding", "verifying"].includes(j.status))
    );
    if (q.waiting_reason || (otherRunning && q.is_running && !q.is_paused)) {
      const w = document.createElement("div");
      w.className = "banner-card warn";
      const txt = q.waiting_reason || `Waiting: "${otherRunning.name}" is using the single-encoder engine.`;
      w.innerHTML = `
        <span style="font-size:12px;">${escapeHtml(txt)}</span>
        ${otherRunning ? `<button type="button" id="bn-jump-active" class="btn-link">View ${escapeHtml(otherRunning.name)} →</button>` : ""}
      `;
      w.querySelector("#bn-jump-active")?.addEventListener("click", () => invoke("select_queue_tab", { queueId: otherRunning.id }));
      area.appendChild(w);
    }
  }

  function jobStatusIconHtml(status) {
    if (["encoding", "verifying", "publishing"].includes(status)) {
      return `<span class="job-status-icon running"><svg class="ms-spinner" width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><path d="M21 12a9 9 0 1 1-6.219-8.56" stroke-linecap="round"/></svg></span>`;
    }
    if (status === "completed") {
      return `<span class="job-status-icon done"><svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.3" stroke-linecap="round" stroke-linejoin="round"><path d="M22 11.08V12a10 10 0 1 1-5.93-9.14"/><polyline points="22 4 12 14.01 9 11.01"/></svg></span>`;
    }
    if (["failed", "needs_attention"].includes(status)) {
      return `<span class="job-status-icon failed"><svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><line x1="12" y1="8" x2="12" y2="12"/><line x1="12" y1="16" x2="12.01" y2="16"/></svg></span>`;
    }
    if (["interrupted", "canceled"].includes(status)) {
      return `<span class="job-status-icon paused"><svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><line x1="10" y1="15" x2="10" y2="9"/><line x1="14" y1="15" x2="14" y2="9"/></svg></span>`;
    }
    return `<span class="job-status-icon"><svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="12" cy="12" r="9"/><polyline points="12 7 12 12 15 14"/></svg></span>`;
  }

  function isModernCodec(codecUpper) {
    return ["HEVC", "H265", "AV1"].includes((codecUpper || "").toUpperCase());
  }

  function isQueuedJob(j) {
    if (!j) return false;
    if (["queued", "probing", "ready", "encoding", "verifying", "publishing", "completed", "below_savings_target", "failed", "interrupted"].includes(j.status)) {
      return true;
    }
    if (j.status === "canceled" && j.status_reason !== "Not selected") return true;
    if (j.status === "needs_attention" && (["encoding", "verifying", "publishing", "confirm_replace"].includes(j.error_stage) || j.staged_path)) {
      return true;
    }
    return false;
  }

  function isEncodeSelectableJob(j) {
    return !isQueuedJob(j) && ["listed", "canceled"].includes(j.status) && !j.error_message;
  }

  function renderQueueBadges() {
    // Queue badges now render per-tab in the tab strip and in the active tab's action bar.
  }

  function closeColFilterPopover() {
    if (activeColPopover) {
      activeColPopover.remove();
      activeColPopover = null;
    }
  }

  function serializeActiveTabFilters() {
    return {
      filters: {
        search: encodeFilters.search || "",
        searchMode: encodeFilters.searchMode || "name",
        searchInvert: Boolean(encodeFilters.searchInvert),
        codec: encodeFilters.codec || "all",
        selectedCodecs: Array.from(encodeFilters.selectedCodecs || []),
        resOp: encodeFilters.resOp || "ge",
        resHeight: Number(encodeFilters.resHeight) || 0,
        durOp: encodeFilters.durOp || "ge",
        durSecs: Number(encodeFilters.durSecs) || 0,
        durUnit: encodeFilters.durUnit || "m",
        sizeOp: encodeFilters.sizeOp || "ge",
        minMb: Number(encodeFilters.minMb) || 0,
        sizeUnit: encodeFilters.sizeUnit || "GB",
        bitrateOp: encodeFilters.bitrateOp || "ge",
        minMbps: Number(encodeFilters.minMbps) || 0,
        target: encodeFilters.target || "all",
        status: encodeFilters.status || "all",
      },
      sort: { col: encodeSort.col || null, dir: encodeSort.dir || "desc" },
      queuePageFilter: queuePageFilter || "all",
      exploreFilterMode: exploreFilterMode || "all",
      sortMode: sortMode || "manual",
    };
  }

  function applySavedTabFilters(queueId) {
    if (!queueId || appliedFilterTabId === queueId) return;
    appliedFilterTabId = queueId;
    const saved = persistedTabFilters[queueId] || null;
    resetAllEncodeFilters();
    encodeSort = { col: null, dir: "desc" };
    queuePageFilter = "all";
    exploreFilterMode = "all";
    sortMode = "manual";
    if (saved && typeof saved === "object") {
      const f = saved.filters || {};
      encodeFilters.search = String(f.search || "");
      encodeFilters.searchMode = f.searchMode || "name";
      encodeFilters.searchInvert = Boolean(f.searchInvert);
      encodeFilters.codec = f.codec || "all";
      encodeFilters.selectedCodecs = new Set(Array.isArray(f.selectedCodecs) ? f.selectedCodecs : []);
      encodeFilters.resOp = f.resOp || "ge";
      encodeFilters.resHeight = Number(f.resHeight) || 0;
      encodeFilters.durOp = f.durOp || "ge";
      encodeFilters.durSecs = Number(f.durSecs) || 0;
      encodeFilters.durUnit = f.durUnit || "m";
      encodeFilters.sizeOp = f.sizeOp || "ge";
      encodeFilters.minMb = Number(f.minMb) || 0;
      encodeFilters.sizeUnit = f.sizeUnit || "GB";
      encodeFilters.bitrateOp = f.bitrateOp || "ge";
      encodeFilters.minMbps = Number(f.minMbps) || 0;
      encodeFilters.target = f.target || "all";
      encodeFilters.status = f.status || "all";
      if (saved.sort && typeof saved.sort === "object") {
        encodeSort = { col: saved.sort.col || null, dir: saved.sort.dir || "desc" };
      }
      queuePageFilter = saved.queuePageFilter || "all";
      exploreFilterMode = saved.exploreFilterMode || "all";
      sortMode = saved.sortMode || "manual";
    }
    lastSavedFilterSigByTab.set(queueId, JSON.stringify(serializeActiveTabFilters()));
    if ($("enc-search-input") && document.activeElement !== $("enc-search-input")) {
      $("enc-search-input").value = encodeFilters.search;
    }
  }

  function persistActiveTabFiltersIfChanged(q) {
    if (!q || appliedFilterTabId !== q.id) return;
    const cur = serializeActiveTabFilters();
    const sig = JSON.stringify(cur);
    if (lastSavedFilterSigByTab.get(q.id) === sig) return;
    lastSavedFilterSigByTab.set(q.id, sig);
    persistedTabFilters[q.id] = cur;
    if (saveTabFiltersTimer) clearTimeout(saveTabFiltersTimer);
    saveTabFiltersTimer = setTimeout(() => {
      saveTabFiltersTimer = null;
      invoke("save_ui_filters", { section: "tabs", value: persistedTabFilters }).catch(() => {});
    }, 180);
  }

  function resetAllEncodeFilters() {
    encodeFilters.search = "";
    encodeFilters.searchMode = "name";
    encodeFilters.searchInvert = false;
    encodeFilters.codec = "all";
    encodeFilters.selectedCodecs.clear();
    encodeFilters.resOp = "ge";
    encodeFilters.resHeight = 0;
    encodeFilters.durOp = "ge";
    encodeFilters.durSecs = 0;
    encodeFilters.sizeOp = "ge";
    encodeFilters.minMb = 0;
    encodeFilters.bitrateOp = "ge";
    encodeFilters.minMbps = 0;
    encodeFilters.target = "all";
    encodeFilters.status = "all";
    if ($("enc-search-input")) $("enc-search-input").value = "";
  }

  function canonicalCodecLabel(j) {
    const raw = String(jobVideoInfo(j).codec || "").toUpperCase();
    if (!raw || raw === "VIDEO" || raw === "STATS…" || raw === "—") return "";
    if (["H264", "AVC", "AVC1"].includes(raw)) return "H.264";
    if (["HEVC", "H265", "HVC1", "HEV1"].includes(raw)) return "HEVC";
    if (["AV1", "AV01"].includes(raw)) return "AV1";
    if (["PRORES", "APCH", "APCN", "APCS", "APCO", "AP4H", "AP4X"].includes(raw)) return "ProRes";
    return raw;
  }

  function compileEncodeSearchMatcher() {
    const raw = encodeFilters.search.trim();
    if (!raw) return { active: false, valid: true, error: null, test: () => true };
    const mode = encodeFilters.searchMode || "name";
    const inv = !!encodeFilters.searchInvert;
    if (mode === "regex") {
      try {
        const re = new RegExp(raw, "i");
        return {
          active: true,
          valid: true,
          error: null,
          test: (j) => {
            const hay = `${j.source_path || ""} ${j.source_rel_path || ""} ${jobFileName(j)}`;
            const matched = re.test(hay);
            return inv ? !matched : matched;
          },
        };
      } catch (err) {
        return { active: true, valid: false, error: err.message || "Invalid regex", test: () => false };
      }
    }
    const qLower = raw.toLowerCase();
    return {
      active: true,
      valid: true,
      error: null,
      test: (j) => {
        const hay = mode === "path"
          ? `${j.source_path || ""} ${j.source_rel_path || ""}`.toLowerCase()
          : jobFileName(j).toLowerCase();
        const matched = hay.includes(qLower);
        return inv ? !matched : matched;
      },
    };
  }

  function encodeFilterColumnMatch(j, searchMatcher = null) {
    const info = jobVideoInfo(j);
    const sm = searchMatcher || compileEncodeSearchMatcher();
    if (sm.active && !sm.test(j)) return false;
    const codec = (info.codec || "").toUpperCase();
    if (encodeFilters.selectedCodecs.size > 0) {
      const canon = canonicalCodecLabel(j);
      if (!canon || !encodeFilters.selectedCodecs.has(canon)) return false;
    } else {
      if (encodeFilters.codec === "non_modern" && (!j.probe || isModernCodec(codec))) return false;
      if (encodeFilters.codec === "only_h264" && !["H264", "AVC", "AVC1"].includes(codec)) return false;
      if (encodeFilters.codec === "only_legacy" && (isModernCodec(codec) || ["H264", "AVC", "AVC1", "VIDEO", "STATS…"].includes(codec))) return false;
      if (encodeFilters.codec === "modern_only" && !isModernCodec(codec)) return false;
    }

    const h = info.v?.height || 0;
    const w = info.v?.width || 0;
    if (encodeFilters.resHeight > 0) {
      if (h === 0 && w === 0) return false;
      const effH = Math.max(Math.min(w, h), Math.round(Math.max(w, h) * 9 / 16));
      if (encodeFilters.resOp === "lt") {
        if (effH >= encodeFilters.resHeight) return false;
      } else if (effH < encodeFilters.resHeight) {
        return false;
      }
    }

    const dur = info.dur || 0;
    if (encodeFilters.durSecs > 0) {
      if (dur <= 0) return false;
      if (encodeFilters.durOp === "lt") {
        if (dur >= encodeFilters.durSecs) return false;
      } else if (dur < encodeFilters.durSecs) {
        return false;
      }
    }

    if (encodeFilters.minMb > 0) {
      const threshBytes = encodeFilters.minMb * 1024 * 1024;
      const sz = j.input_bytes || 0;
      if (encodeFilters.sizeOp === "lt") {
        if (sz >= threshBytes) return false;
      } else if (sz < threshBytes) {
        return false;
      }
    }

    if (encodeFilters.minMbps > 0) {
      const mbpsVal = info.mbps || 0;
      if (mbpsVal <= 0) return false;
      if (encodeFilters.bitrateOp === "lt") {
        if (mbpsVal >= encodeFilters.minMbps) return false;
      } else if (mbpsVal < encodeFilters.minMbps) {
        return false;
      }
    }

    if (encodeFilters.status === "listed" && !(!isQueuedJob(j) && j.status === "listed")) return false;
    if (encodeFilters.status === "selected" && !(isEncodeSelectableJob(j) && checkedJobIds.has(j.id))) return false;
    if (encodeFilters.status === "ready" && !["queued", "ready"].includes(j.status)) return false;
    if (encodeFilters.status === "completed" && j.status !== "completed") return false;
    if (encodeFilters.status === "needs_attention" && j.status !== "needs_attention") return false;
    if (encodeFilters.status === "failed" && !["failed", "interrupted", "canceled"].includes(j.status)) return false;

    return true;
  }

  function sortEncodeJobs(list) {
    if (!encodeSort.col) return list;
    const mul = encodeSort.dir === "asc" ? 1 : -1;
    const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });
    const cmpText = (a, b) => collator.compare(a, b) * mul;
    const cmpNum = (a, b) => (a - b) * mul;
    return list.sort((a, b) => {
      const ia = jobVideoInfo(a);
      const ib = jobVideoInfo(b);
      switch (encodeSort.col) {
        case "file":
          return cmpText(jobFileName(a), jobFileName(b));
        case "codec":
          return cmpText(ia.codec || "", ib.codec || "");
        case "res": {
          const pxA = (ia.v?.width || 0) * (ia.v?.height || 0);
          const pxB = (ib.v?.width || 0) * (ib.v?.height || 0);
          return cmpNum(pxA, pxB);
        }
        case "duration":
          return cmpNum(ia.dur || 0, ib.dur || 0);
        case "size":
          return cmpNum(a.input_bytes || 0, b.input_bytes || 0);
        case "bitrate":
          return cmpNum(ia.br || 0, ib.br || 0);
        case "target": {
          const ta = a.recipe.family === "remux" ? `remux ${a.recipe.container}` : `${a.recipe.codec} ${a.recipe.crf}`;
          const tb = b.recipe.family === "remux" ? `remux ${b.recipe.container}` : `${b.recipe.codec} ${b.recipe.crf}`;
          return cmpText(ta, tb);
        }
        case "status":
          return cmpText(a.status || "", b.status || "");
        default:
          return 0;
      }
    });
  }

  const SIZE_FILTER_PRESETS = [0, 100, 500, 1024, 2048, 5120];
  const DUR_FILTER_PRESETS = [0, 60, 300, 900, 3600];
  const BITRATE_FILTER_PRESETS = [0, 5, 10, 20, 50];
  const RES_FILTER_PRESETS = [0, 480, 720, 1080, 1440, 2160];

  function opSym(op) {
    return op === "lt" ? "<" : "≥";
  }
  function formatResFilterLabel(op, h) {
    if (!h || h <= 0) return "Any";
    const name = h === 2160 ? "4K (2160p)" : `${h}p`;
    return `${opSym(op)} ${name}`;
  }
  function formatDurFilterLabel(op, secs) {
    if (!secs || secs <= 0) return "Any";
    let txt;
    if (secs >= 3600 && secs % 60 === 0) txt = `${+(secs / 3600).toFixed(2)}h`;
    else if (secs >= 60) txt = `${+(secs / 60).toFixed(1)}m`;
    else txt = `${+Number(secs).toFixed(1)}s`;
    return `${opSym(op)} ${txt}`;
  }
  function formatMinSizeLabel(minMb, op = "ge") {
    if (!minMb || minMb <= 0) return "Any Size";
    if (minMb >= 1024) {
      const gb = +(minMb / 1024).toFixed(2);
      return `${opSym(op)} ${gb} GB`;
    }
    const mb = +Number(minMb).toFixed(1);
    return `${opSym(op)} ${mb} MB`;
  }
  function formatBitrateFilterLabel(op, mbps) {
    if (!mbps || mbps <= 0) return "Any";
    return `${opSym(op)} ${+Number(mbps).toFixed(1)} Mbps`;
  }

  function syncEncodeFilterControls(searchMatcher = null) {
    const sm = searchMatcher || compileEncodeSearchMatcher();
    const inp = $("enc-search-input");
    if (inp) {
      if (document.activeElement !== inp) inp.value = encodeFilters.search;
      const ph = {
        name: "Search file name…",
        path: "Search full file path…",
        regex: "Regex pattern (e.g. s01e\\d+.*1080p)…",
      };
      inp.placeholder = ph[encodeFilters.searchMode] || ph.name;
      inp.classList.toggle("has-error", !sm.valid);
      inp.title = sm.error ? `Invalid regex: ${sm.error}` : "";
    }
    $("enc-search-mode-seg")?.querySelectorAll("[data-search-mode]").forEach((b) => {
      b.classList.toggle("active", b.getAttribute("data-search-mode") === encodeFilters.searchMode);
    });

    const chips = [];
    if (encodeFilters.search.trim()) {
      const modeLbl = encodeFilters.searchMode === "path" ? "Path" : encodeFilters.searchMode === "regex" ? "Regex" : "Name";
      const opLbl = encodeFilters.searchInvert ? " ≠ " : ": ";
      const errTag = !sm.valid ? " (invalid regex)" : "";
      chips.push({ key: "search", col: "file", label: `${modeLbl}${opLbl}"${encodeFilters.search.trim()}"${errTag}` });
    }
    if (encodeFilters.selectedCodecs.size > 0) {
      chips.push({ key: "selectedCodecs", col: "codec", label: `Codec: ${Array.from(encodeFilters.selectedCodecs).join(", ")}` });
    } else if (encodeFilters.codec !== "all") {
      const m = { non_modern: "Exclude HEVC & AV1", only_h264: "Only H.264", only_legacy: "Only Legacy", modern_only: "HEVC / AV1 only" };
      chips.push({ key: "codec", col: "codec", label: `Codec: ${m[encodeFilters.codec] || encodeFilters.codec}` });
    }
    if (encodeFilters.resHeight > 0) {
      chips.push({ key: "resHeight", col: "res", label: `Res: ${formatResFilterLabel(encodeFilters.resOp, encodeFilters.resHeight)}` });
    }
    if (encodeFilters.durSecs > 0) {
      chips.push({ key: "durSecs", col: "duration", label: `Duration: ${formatDurFilterLabel(encodeFilters.durOp, encodeFilters.durSecs)}` });
    }
    if (encodeFilters.minMb > 0) {
      chips.push({ key: "minMb", col: "size", label: `Size: ${formatMinSizeLabel(encodeFilters.minMb, encodeFilters.sizeOp)}` });
    }
    if (encodeFilters.minMbps > 0) {
      chips.push({ key: "minMbps", col: "bitrate", label: `Bitrate: ${formatBitrateFilterLabel(encodeFilters.bitrateOp, encodeFilters.minMbps)}` });
    }
    if (encodeFilters.status !== "all") {
      const m = { listed: "Not Yet Queued", selected: "Checked", ready: "In Queue", completed: "Completed", needs_attention: "Needs Attention", failed: "Failed / Interrupted" };
      chips.push({ key: "status", col: "status", label: `Status: ${m[encodeFilters.status] || encodeFilters.status}` });
    }

    const chipsEl = $("enc-active-chips");
    if (chipsEl) {
      chipsEl.innerHTML = chips.map((c) => `
        <span class="enc-chip">
          <button type="button" class="enc-chip-edit" data-edit-chip="${c.col}" title="Click to change filter">
            <span>${escapeHtml(c.label)}</span>
            <span class="enc-chip-caret" aria-hidden="true">▾</span>
          </button>
          <button type="button" class="enc-chip-clear" data-clear-chip="${c.key}" title="Remove filter">×</button>
        </span>
      `).join("") + (chips.length > 1 ? `<button type="button" id="enc-chips-clear-all" class="btn btn-sm btn-ghost" style="height:24px;padding:0 8px;font-size:11px;">Clear all</button>` : "");
      chipsEl.querySelectorAll("[data-edit-chip]").forEach((btn) => {
        btn.onclick = (e) => {
          e.stopPropagation();
          const col = btn.getAttribute("data-edit-chip");
          if (activeColPopover && activeColPopover.dataset?.chipCol === col) {
            closeColFilterPopover();
            return;
          }
          openColFilterPopover(col, btn);
          if (activeColPopover) activeColPopover.dataset.chipCol = col;
        };
      });
      chipsEl.querySelectorAll("[data-clear-chip]").forEach((btn) => {
        btn.onclick = (e) => {
          e.stopPropagation();
          closeColFilterPopover();
          const k = btn.getAttribute("data-clear-chip");
          if (k === "search") {
            encodeFilters.search = "";
            encodeFilters.searchInvert = false;
          } else if (k === "selectedCodecs") {
            encodeFilters.selectedCodecs.clear();
          } else if (k === "resHeight") {
            encodeFilters.resHeight = 0;
          } else if (k === "durSecs") {
            encodeFilters.durSecs = 0;
          } else if (k === "minMb") {
            encodeFilters.minMb = 0;
          } else if (k === "minMbps") {
            encodeFilters.minMbps = 0;
          } else encodeFilters[k] = "all";
          renderQueueList(activeQueue(), activeQueueJobs());
          renderActionBar();
        };
      });
      chipsEl.querySelector("#enc-chips-clear-all")?.addEventListener("click", () => {
        closeColFilterPopover();
        resetAllEncodeFilters();
        renderQueueList(activeQueue(), activeQueueJobs());
        renderActionBar();
      });
    }

    const moreBtn = $("btn-more-filters");
    if (moreBtn) {
      const nonSearchCount = chips.filter((c) => c.key !== "search").length;
      const isOpen = !$("encode-more-filter-drawer")?.classList.contains("hidden");
      moreBtn.textContent = nonSearchCount > 0 ? `Filters (${nonSearchCount}) ${isOpen ? "▴" : "▾"}` : `Filters ${isOpen ? "▴" : "▾"}`;
      moreBtn.classList.toggle("active", isOpen || nonSearchCount > 0);
    }
    const resetSortBtn = $("btn-reset-col-sort");
    if (resetSortBtn) resetSortBtn.classList.toggle("hidden", !encodeSort.col);
  }

  function renderFilterRulesDrawer(allJobs = activeQueueJobs(), matchedJobs = null) {
    const dr = $("encode-more-filter-drawer");
    if (!dr || dr.classList.contains("hidden")) return;

    const sm = compileEncodeSearchMatcher();
    const matched = matchedJobs || allJobs.filter((j) => encodeFilterColumnMatch(j, sm));
    const selectableMatches = matched.filter(isEncodeSelectableJob);
    const matchBytes = selectableMatches.reduce((a, b) => a + (b.input_bytes || 0), 0);

    // Build dynamic codec counts in current tab
    const codecCounts = new Map([["H.264", 0], ["AV1", 0], ["HEVC", 0], ["ProRes", 0]]);
    for (const j of allJobs) {
      const c = canonicalCodecLabel(j);
      if (!c) continue;
      codecCounts.set(c, (codecCounts.get(c) || 0) + 1);
    }
    const codecEntries = Array.from(codecCounts.entries()).filter(([name, cnt]) =>
      cnt > 0 || ["H.264", "AV1", "HEVC", "ProRes"].includes(name)
    );

    const bestSavingsActive = encodeFilters.codec === "non_modern" && encodeFilters.selectedCodecs.size === 0 && encodeFilters.sizeOp === "ge" && encodeFilters.minMb === 1024;
    const exclModernActive = encodeFilters.codec === "non_modern" && encodeFilters.selectedCodecs.size === 0;
    const bitrate20Active = encodeFilters.bitrateOp === "ge" && encodeFilters.minMbps === 20;
    const modernOnlyActive = encodeFilters.codec === "modern_only" && encodeFilters.selectedCodecs.size === 0;

    // Preserve active numeric input if user is currently typing inside the drawer
    const activeId = document.activeElement && dr.contains(document.activeElement) ? document.activeElement.id : null;
    if (activeId && ["fr-size-val", "fr-mbps-val", "fr-res-val", "fr-dur-val"].includes(activeId)) {
      const statEl = dr.querySelector("#fr-match-stat");
      if (statEl) {
        statEl.innerHTML = `<span class="fr-match-dot"></span><span><strong>${selectableMatches.length}</strong> match${selectableMatches.length === 1 ? "" : "es"} (${fmtBytes(matchBytes)})</span>` +
          (matched.length !== selectableMatches.length ? `<span class="muted">· ${matched.length} total</span>` : "");
      }
      const selBtn = dr.querySelector("#fr-act-select");
      if (selBtn) {
        selBtn.textContent = `Select ${selectableMatches.length}`;
        selBtn.disabled = selectableMatches.length === 0;
      }
      const addBtn = dr.querySelector("#fr-act-add");
      if (addBtn) addBtn.disabled = selectableMatches.length === 0;
      const deBtn = dr.querySelector("#fr-act-deselect");
      if (deBtn) deBtn.disabled = selectableMatches.length === 0;
      return;
    }

    const sizeUnit = encodeFilters.sizeUnit === "MB" ? "MB" : "GB";
    const sizeValStr = encodeFilters.minMb > 0
      ? String(+(encodeFilters.minMb / (sizeUnit === "GB" ? 1024 : 1)).toFixed(2))
      : "";
    const mbpsValStr = encodeFilters.minMbps > 0 ? String(+Number(encodeFilters.minMbps).toFixed(1)) : "";
    const resValStr = encodeFilters.resHeight > 0 ? String(encodeFilters.resHeight) : "";
    const durUnit = ["s", "m", "h"].includes(encodeFilters.durUnit) ? encodeFilters.durUnit : "m";
    const durMult = durUnit === "h" ? 3600 : durUnit === "s" ? 1 : 60;
    const durValStr = encodeFilters.durSecs > 0 ? String(+(encodeFilters.durSecs / durMult).toFixed(2)) : "";

    dr.innerHTML = `
      <div class="fr-head">
        <span class="fr-title">Filter &amp; Smart Selection Rules</span>
        <div class="fr-head-actions">
          <button type="button" id="fr-clear-all" class="fr-link-btn">Clear all</button>
          <button type="button" id="fr-close" class="fr-close-btn" title="Close filter rules">×</button>
        </div>
      </div>

      <div class="fr-smart-row">
        <button type="button" class="fr-smart-pill ${bestSavingsActive ? "active" : ""}" data-fr-smart="best_savings">Best Savings (≥1 GB)</button>
        <button type="button" class="fr-smart-pill ${exclModernActive ? "active" : ""}" data-fr-smart="non_modern">Exclude HEVC &amp; AV1</button>
        <button type="button" class="fr-smart-pill ${bitrate20Active ? "active" : ""}" data-fr-smart="bitrate_20">Bitrate ≥20 Mbps</button>
        <button type="button" class="fr-smart-pill is-amber ${modernOnlyActive ? "active" : ""}" data-fr-smart="modern_only">HEVC / AV1 Only</button>
      </div>

      <div class="fr-divider"></div>

      <div>
        <div class="fr-sec-head">
          <span class="fr-sec-label">Encodings in Queue (Multi-Select)</span>
          <div class="fr-quick-links">
            <button type="button" class="fr-qlink ${encodeFilters.selectedCodecs.size === 0 && encodeFilters.codec === "all" ? "active" : ""}" data-fr-codec-quick="all">Any</button>
            <span>·</span>
            <button type="button" class="fr-qlink ${exclModernActive ? "active" : ""}" data-fr-codec-quick="non_modern">Non-HEVC/AV1</button>
          </div>
        </div>
        <div class="fr-codec-grid">
          ${codecEntries.map(([name, cnt]) => {
            const active = encodeFilters.selectedCodecs.has(name);
            return `
              <button type="button" class="fr-codec-chip ${active ? "active" : ""}" data-fr-codec="${escapeHtml(name)}">
                <span class="fr-chk-box" aria-hidden="true">${active ? "✓" : ""}</span>
                <span>${escapeHtml(name)}</span>
                <span class="fr-codec-cnt">(${cnt})</span>
              </button>
            `;
          }).join("")}
        </div>
      </div>

      <div class="fr-divider"></div>

      <div class="fr-thresh-grid">
        <div class="fr-thresh-block">
          <span class="fr-sec-label">File Size (Custom)</span>
          <div class="fr-compound-input">
            <button type="button" id="fr-size-op" class="fr-op-toggle" title="Click to toggle ≥ / <">${opSym(encodeFilters.sizeOp)}</button>
            <input id="fr-size-val" class="fr-num-input" type="number" min="0" step="any" placeholder="Any" value="${escapeHtml(sizeValStr)}" />
            <button type="button" id="fr-size-unit" class="fr-unit-toggle" title="Click to switch GB / MB">${sizeUnit}</button>
          </div>
          <div class="fr-preset-row">
            ${[[0, "Any"], [500, "500 MB"], [1024, "1 GB"], [2560, "2.5 GB"], [5120, "5 GB"]].map(([v, lbl]) => `
              <button type="button" class="fr-preset-btn ${encodeFilters.minMb === v ? "active" : ""}" data-fr-size-preset="${v}">${lbl}</button>
            `).join("")}
          </div>
        </div>

        <div class="fr-thresh-block">
          <span class="fr-sec-label">Bitrate (Custom)</span>
          <div class="fr-compound-input">
            <button type="button" id="fr-mbps-op" class="fr-op-toggle" title="Click to toggle ≥ / <">${opSym(encodeFilters.bitrateOp)}</button>
            <input id="fr-mbps-val" class="fr-num-input" type="number" min="0" step="any" placeholder="Any" value="${escapeHtml(mbpsValStr)}" />
            <span class="fr-unit-toggle fr-unit-static">Mbps</span>
          </div>
          <div class="fr-preset-row">
            ${[[0, "Any"], [10, "10M"], [20, "20M"], [40, "40M"]].map(([v, lbl]) => `
              <button type="button" class="fr-preset-btn ${encodeFilters.minMbps === v ? "active" : ""}" data-fr-mbps-preset="${v}">${lbl}</button>
            `).join("")}
          </div>
        </div>

        <div class="fr-thresh-block">
          <span class="fr-sec-label">Resolution (Custom)</span>
          <div class="fr-compound-input">
            <button type="button" id="fr-res-op" class="fr-op-toggle" title="Click to toggle ≥ / <">${opSym(encodeFilters.resOp)}</button>
            <input id="fr-res-val" class="fr-num-input" type="number" min="0" step="60" placeholder="Any" value="${escapeHtml(resValStr)}" />
            <span class="fr-unit-toggle fr-unit-static">p</span>
          </div>
          <div class="fr-preset-row">
            ${[[0, "Any"], [720, "720p"], [1080, "1080p"], [2160, "4K"]].map(([v, lbl]) => `
              <button type="button" class="fr-preset-btn ${encodeFilters.resHeight === v ? "active" : ""}" data-fr-res-preset="${v}">${lbl}</button>
            `).join("")}
          </div>
        </div>

        <div class="fr-thresh-block">
          <span class="fr-sec-label">Duration (Custom)</span>
          <div class="fr-compound-input">
            <button type="button" id="fr-dur-op" class="fr-op-toggle" title="Click to toggle ≥ / <">${opSym(encodeFilters.durOp)}</button>
            <input id="fr-dur-val" class="fr-num-input" type="number" min="0" step="any" placeholder="Any" value="${escapeHtml(durValStr)}" />
            <button type="button" id="fr-dur-unit" class="fr-unit-toggle" title="Click to switch min / sec / hr">${durUnit === "h" ? "hr" : durUnit === "s" ? "sec" : "min"}</button>
          </div>
          <div class="fr-preset-row">
            ${[[0, "Any"], [60, "1m"], [300, "5m"], [900, "15m"], [3600, "1h"]].map(([v, lbl]) => `
              <button type="button" class="fr-preset-btn ${encodeFilters.durSecs === v ? "active" : ""}" data-fr-dur-preset="${v}">${lbl}</button>
            `).join("")}
          </div>
        </div>
      </div>

      <div class="fr-divider"></div>

      <div class="fr-footer">
        <div id="fr-match-stat" class="fr-match-stat">
          <span class="fr-match-dot"></span>
          <span><strong>${selectableMatches.length}</strong> match${selectableMatches.length === 1 ? "" : "es"} (${fmtBytes(matchBytes)})</span>
          ${matched.length !== selectableMatches.length ? `<span class="muted">· ${matched.length} total</span>` : ""}
        </div>
        <div class="fr-footer-actions">
          <button type="button" id="fr-act-deselect" class="btn btn-sm btn-secondary" ${selectableMatches.length === 0 ? "disabled" : ""}>− Deselect</button>
          <button type="button" id="fr-act-add" class="btn btn-sm btn-secondary" ${selectableMatches.length === 0 ? "disabled" : ""}>+ Add</button>
          <button type="button" id="fr-act-select" class="btn btn-sm fr-cta-select" ${selectableMatches.length === 0 ? "disabled" : ""}>Select ${selectableMatches.length}</button>
        </div>
      </div>
    `;

    const refreshAll = () => {
      const q = activeQueue();
      const jobs = activeQueueJobs();
      renderQueueList(q, jobs);
      renderActionBar();
    };

    dr.querySelector("#fr-close")?.addEventListener("click", () => {
      dr.classList.add("hidden");
      $("btn-more-filters")?.setAttribute("aria-expanded", "false");
      syncEncodeFilterControls();
    });
    dr.querySelector("#fr-clear-all")?.addEventListener("click", () => {
      resetAllEncodeFilters();
      refreshAll();
    });

    dr.querySelectorAll("[data-fr-smart]").forEach((btn) => {
      btn.onclick = () => {
        const k = btn.getAttribute("data-fr-smart");
        encodeFilters.selectedCodecs.clear();
        if (k === "best_savings") {
          if (bestSavingsActive) {
            encodeFilters.codec = "all";
            encodeFilters.minMb = 0;
          } else {
            encodeFilters.codec = "non_modern";
            encodeFilters.sizeOp = "ge";
            encodeFilters.minMb = 1024;
          }
        } else if (k === "non_modern") {
          encodeFilters.codec = exclModernActive ? "all" : "non_modern";
        } else if (k === "bitrate_20") {
          encodeFilters.minMbps = bitrate20Active ? 0 : 20;
          encodeFilters.bitrateOp = "ge";
        } else if (k === "modern_only") {
          encodeFilters.codec = modernOnlyActive ? "all" : "modern_only";
        }
        refreshAll();
      };
    });

    dr.querySelectorAll("[data-fr-codec-quick]").forEach((btn) => {
      btn.onclick = () => {
        const mode = btn.getAttribute("data-fr-codec-quick");
        encodeFilters.selectedCodecs.clear();
        encodeFilters.codec = mode === "non_modern" ? "non_modern" : "all";
        refreshAll();
      };
    });

    dr.querySelectorAll("[data-fr-codec]").forEach((btn) => {
      btn.onclick = () => {
        const c = btn.getAttribute("data-fr-codec");
        encodeFilters.codec = "all";
        if (encodeFilters.selectedCodecs.has(c)) encodeFilters.selectedCodecs.delete(c);
        else encodeFilters.selectedCodecs.add(c);
        refreshAll();
      };
    });

    // Clickable >= / < toggles (zero dropdowns)
    dr.querySelector("#fr-size-op")?.addEventListener("click", () => {
      encodeFilters.sizeOp = encodeFilters.sizeOp === "lt" ? "ge" : "lt";
      refreshAll();
    });
    dr.querySelector("#fr-mbps-op")?.addEventListener("click", () => {
      encodeFilters.bitrateOp = encodeFilters.bitrateOp === "lt" ? "ge" : "lt";
      refreshAll();
    });
    dr.querySelector("#fr-res-op")?.addEventListener("click", () => {
      encodeFilters.resOp = encodeFilters.resOp === "lt" ? "ge" : "lt";
      refreshAll();
    });
    dr.querySelector("#fr-dur-op")?.addEventListener("click", () => {
      encodeFilters.durOp = encodeFilters.durOp === "lt" ? "ge" : "lt";
      refreshAll();
    });

    // Unit toggles & custom inputs
    dr.querySelector("#fr-size-unit")?.addEventListener("click", () => {
      encodeFilters.sizeUnit = encodeFilters.sizeUnit === "GB" ? "MB" : "GB";
      const val = parseFloat(dr.querySelector("#fr-size-val")?.value || "");
      if (Number.isFinite(val) && val > 0) {
        encodeFilters.minMb = val * (encodeFilters.sizeUnit === "GB" ? 1024 : 1);
      }
      refreshAll();
    });
    dr.querySelector("#fr-size-val")?.addEventListener("input", (e) => {
      const val = parseFloat(e.target.value || "");
      encodeFilters.minMb = Number.isFinite(val) && val > 0 ? val * (encodeFilters.sizeUnit === "GB" ? 1024 : 1) : 0;
      refreshAll();
    });
    dr.querySelectorAll("[data-fr-size-preset]").forEach((btn) => {
      btn.onclick = () => {
        const v = Number(btn.getAttribute("data-fr-size-preset") || 0);
        encodeFilters.minMb = v;
        if (v >= 1024) encodeFilters.sizeUnit = "GB";
        else if (v > 0) encodeFilters.sizeUnit = "MB";
        refreshAll();
      };
    });

    dr.querySelector("#fr-mbps-val")?.addEventListener("input", (e) => {
      const val = parseFloat(e.target.value || "");
      encodeFilters.minMbps = Number.isFinite(val) && val > 0 ? val : 0;
      refreshAll();
    });
    dr.querySelectorAll("[data-fr-mbps-preset]").forEach((btn) => {
      btn.onclick = () => {
        encodeFilters.minMbps = Number(btn.getAttribute("data-fr-mbps-preset") || 0);
        refreshAll();
      };
    });

    dr.querySelector("#fr-res-val")?.addEventListener("input", (e) => {
      const val = parseFloat(e.target.value || "");
      encodeFilters.resHeight = Number.isFinite(val) && val > 0 ? Math.round(val) : 0;
      refreshAll();
    });
    dr.querySelectorAll("[data-fr-res-preset]").forEach((btn) => {
      btn.onclick = () => {
        encodeFilters.resHeight = Number(btn.getAttribute("data-fr-res-preset") || 0);
        refreshAll();
      };
    });

    dr.querySelector("#fr-dur-unit")?.addEventListener("click", () => {
      const order = ["m", "s", "h"];
      encodeFilters.durUnit = order[(order.indexOf(encodeFilters.durUnit) + 1) % order.length];
      const mult = encodeFilters.durUnit === "h" ? 3600 : encodeFilters.durUnit === "s" ? 1 : 60;
      const val = parseFloat(dr.querySelector("#fr-dur-val")?.value || "");
      if (Number.isFinite(val) && val > 0) {
        encodeFilters.durSecs = val * mult;
      }
      refreshAll();
    });
    dr.querySelector("#fr-dur-val")?.addEventListener("input", (e) => {
      const val = parseFloat(e.target.value || "");
      const mult = encodeFilters.durUnit === "h" ? 3600 : encodeFilters.durUnit === "s" ? 1 : 60;
      encodeFilters.durSecs = Number.isFinite(val) && val > 0 ? val * mult : 0;
      refreshAll();
    });
    dr.querySelectorAll("[data-fr-dur-preset]").forEach((btn) => {
      btn.onclick = () => {
        const v = Number(btn.getAttribute("data-fr-dur-preset") || 0);
        encodeFilters.durSecs = v;
        if (v >= 3600) encodeFilters.durUnit = "h";
        else if (v > 0) encodeFilters.durUnit = "m";
        refreshAll();
      };
    });

    // Footer batch selection actions
    dr.querySelector("#fr-act-deselect")?.addEventListener("click", () => {
      selectableMatches.forEach((j) => checkedJobIds.delete(j.id));
      refreshAll();
      renderSidebar();
    });
    dr.querySelector("#fr-act-add")?.addEventListener("click", () => {
      selectableMatches.forEach((j) => checkedJobIds.add(j.id));
      refreshAll();
      renderSidebar();
    });
    dr.querySelector("#fr-act-select")?.addEventListener("click", () => {
      checkedJobIds.clear();
      selectableMatches.forEach((j) => checkedJobIds.add(j.id));
      refreshAll();
      renderSidebar();
    });
  }

  function openColFilterPopover(colKey, anchorEl) {
    closeColFilterPopover();
    const pop = document.createElement("div");
    pop.className = "col-filter-popover";

    const specs = {
      file: { title: "Filter by Name", type: "search" },
      codec: {
        title: "Filter Codec",
        field: "codec",
        options: [
          ["all", "All Codecs"],
          ["non_modern", "Exclude HEVC & AV1"],
          ["only_h264", "Only H.264 / AVC"],
          ["only_legacy", "Only Legacy"],
          ["modern_only", "HEVC / AV1 only"],
        ],
      },
      res: {
        title: "Filter Resolution",
        type: "res_slider",
      },
      duration: {
        title: "Filter Duration",
        type: "numeric_custom",
        opField: "durOp",
        valField: "durSecs",
        options: [
          [0, "Any Duration"],
          [60, "1 min"],
          [300, "5 min"],
          [900, "15 min"],
          [3600, "1 hour"],
        ],
        units: [["s", "sec", 1], ["m", "min", 60], ["h", "hr", 3600]],
        placeholder: "e.g. 12",
      },
      size: {
        title: "Filter File Size",
        type: "numeric_custom",
        opField: "sizeOp",
        valField: "minMb",
        options: [
          [0, "Any Size"],
          [100, "100 MB"],
          [500, "500 MB"],
          [1024, "1 GB"],
          [2048, "2 GB"],
          [5120, "5 GB"],
        ],
        units: [["MB", "MB", 1], ["GB", "GB", 1024]],
        placeholder: "e.g. 250",
      },
      bitrate: {
        title: "Filter Bitrate",
        type: "numeric_custom",
        opField: "bitrateOp",
        valField: "minMbps",
        options: [
          [0, "Any Bitrate"],
          [5, "5 Mbps"],
          [10, "10 Mbps"],
          [20, "20 Mbps"],
          [50, "50 Mbps"],
        ],
        units: [["Mbps", "Mbps", 1]],
        placeholder: "e.g. 8.5",
      },
      target: {
        title: "Filter Target Recipe",
        field: "target",
        options: [
          ["all", "All Recipes"],
          ["hevc", "HEVC"],
          ["av1", "AV1"],
          ["remux", "Remux"],
        ],
      },
      status: {
        title: "Filter Status",
        field: "status",
        options: [
          ["all", "All Statuses"],
          ["listed", "Not Yet Queued"],
          ["selected", "Checked"],
          ["ready", "In Queue"],
          ["completed", "Completed"],
          ["needs_attention", "Needs Attention"],
          ["failed", "Failed / Interrupted"],
        ],
      },
    };
    const cfg = specs[colKey];
    if (!cfg) return;

    if (cfg.type === "search") {
      const sm = compileEncodeSearchMatcher();
      pop.style.minWidth = "250px";
      pop.innerHTML = `
        <div class="col-filter-popover-title">${cfg.title}</div>
        <input id="col-pop-search" class="full-input ${!sm.valid ? "has-error" : ""}" type="search" value="${escapeHtml(encodeFilters.search)}" placeholder="Pattern or substring…" style="height:28px;font-size:12px;" />
        ${!sm.valid ? `<div id="col-pop-regex-err" style="font-size:11px;color:var(--danger,#e5484d);">${escapeHtml(sm.error)}</div>` : `<div id="col-pop-regex-err" class="hidden" style="font-size:11px;color:var(--danger,#e5484d);"></div>`}
        <div class="col-filter-popover-title" style="margin-top:2px;">Match Scope</div>
        <div class="inline-row" style="gap:4px;">
          ${[
            ["name", "File name"],
            ["path", "Full path"],
            ["regex", "Regex"],
          ].map(([m, lbl]) => `<button type="button" class="pill-filter-btn ${encodeFilters.searchMode === m ? "active" : ""}" data-pop-smode="${m}" style="flex:1;justify-content:center;font-size:11px;padding:3px 6px;">${lbl}</button>`).join("")}
        </div>
        <label class="inline-row" style="gap:6px;font-size:11.5px;margin-top:2px;cursor:pointer;">
          <input id="col-pop-sinv" type="checkbox" class="switch-chk" ${encodeFilters.searchInvert ? "checked" : ""} />
          <span>Exclude matching files (invert)</span>
        </label>
      `;
    } else if (cfg.type === "res_slider") {
      pop.style.minWidth = "250px";
      pop.innerHTML = `
        <div class="col-filter-popover-title">${cfg.title}</div>
        <div class="inline-row" style="gap:4px;">
          <button type="button" class="pill-filter-btn ${encodeFilters.resOp === "ge" ? "active" : ""}" data-pop-res-op="ge" style="flex:1;justify-content:center;font-size:11px;padding:4px 6px;">At least (≥)</button>
          <button type="button" class="pill-filter-btn ${encodeFilters.resOp === "lt" ? "active" : ""}" data-pop-res-op="lt" style="flex:1;justify-content:center;font-size:11px;padding:4px 6px;">Smaller than (&lt;)</button>
        </div>
        <div style="margin-top:4px;">
          <div class="setup-row-between" style="font-size:12px;margin-bottom:3px;">
            <span class="muted">Threshold</span>
            <strong id="col-pop-res-readout">${escapeHtml(formatResFilterLabel(encodeFilters.resOp, encodeFilters.resHeight))}</strong>
          </div>
          <input id="col-pop-res-slider" type="range" min="0" max="2160" step="60" value="${encodeFilters.resHeight || 0}" style="width:100%;accent-color:var(--accent-solid);" />
        </div>
        <div class="inline-row" style="gap:4px;flex-wrap:wrap;margin-top:2px;">
          ${[
            [0, "Any"],
            [480, "480p"],
            [720, "720p"],
            [1080, "1080p"],
            [1440, "1440p"],
            [2160, "4K"],
          ].map(([rv, rlbl]) => `<button type="button" class="pill-filter-btn ${encodeFilters.resHeight === rv ? "active" : ""}" data-pop-res-snap="${rv}" style="font-size:11px;padding:2px 7px;">${rlbl}</button>`).join("")}
        </div>
      `;
    } else if (cfg.type === "numeric_custom") {
      const curOp = encodeFilters[cfg.opField] || "ge";
      const curVal = encodeFilters[cfg.valField] || 0;
      const opSign = opSym(curOp);
      pop.style.minWidth = "235px";
      pop.innerHTML = `
        <div class="col-filter-popover-title">${cfg.title}</div>
        <div class="inline-row" style="gap:4px;margin-bottom:2px;">
          <button type="button" class="pill-filter-btn ${curOp === "ge" ? "active" : ""}" data-pop-num-op="ge" style="flex:1;justify-content:center;font-size:11px;padding:3px 6px;">At least (≥)</button>
          <button type="button" class="pill-filter-btn ${curOp === "lt" ? "active" : ""}" data-pop-num-op="lt" style="flex:1;justify-content:center;font-size:11px;padding:3px 6px;">Smaller than (&lt;)</button>
        </div>
        ${cfg.options.map(([val, lbl]) => `
          <button type="button" class="col-filter-opt ${curVal === val ? "active" : ""}" data-pop-val="${val}">
            <span>${val === 0 ? escapeHtml(lbl) : `<span class="pop-op-txt">${opSign}</span> ${escapeHtml(lbl)}`}</span>
            <span>${curVal === val ? "✓" : ""}</span>
          </button>
        `).join("")}
        <div style="border-top:1px solid var(--border);margin-top:4px;padding-top:6px;">
          <div class="col-filter-popover-title" style="margin-bottom:4px;">Custom Threshold (<span class="pop-op-txt">${opSign}</span>)</div>
          <div class="inline-row" style="gap:4px;">
            <input id="col-pop-num-val" class="full-input" type="number" min="0" step="any" placeholder="${escapeHtml(cfg.placeholder || "")}" style="width:74px;height:26px;font-size:12px;" />
            ${cfg.units.length > 1 ? `
              <select id="col-pop-num-unit" class="compact-sel" style="height:26px;">
                ${cfg.units.map(([u, ul]) => `<option value="${u}">${ul}</option>`).join("")}
              </select>
            ` : `<span class="muted" style="font-size:11px;">${cfg.units[0][1]}</span>`}
            <button id="col-pop-num-apply" class="btn btn-sm btn-primary" type="button" style="height:26px;padding:0 8px;">Apply</button>
          </div>
        </div>
      `;
    } else {
      const curVal = encodeFilters[cfg.field];
      pop.innerHTML = `<div class="col-filter-popover-title">${cfg.title}</div>` +
        cfg.options.map(([val, lbl]) => `
          <button type="button" class="col-filter-opt ${curVal === val ? "active" : ""}" data-pop-val="${escapeHtml(String(val))}">
            <span>${escapeHtml(lbl)}</span>
            <span>${curVal === val ? "✓" : ""}</span>
          </button>
        `).join("");
    }

    document.body.appendChild(pop);
    activeColPopover = pop;
    const rect = anchorEl.getBoundingClientRect();
    const left = Math.min(window.innerWidth - pop.offsetWidth - 10, Math.max(8, rect.left - 8));
    pop.style.left = `${left}px`;
    pop.style.top = `${Math.min(window.innerHeight - pop.offsetHeight - 10, rect.bottom + 6)}px`;

    if (cfg.type === "search") {
      const inp = pop.querySelector("#col-pop-search");
      const errBox = pop.querySelector("#col-pop-regex-err");
      inp.focus();
      inp.select();
      const refreshRegexHint = () => {
        const smNow = compileEncodeSearchMatcher();
        inp.classList.toggle("has-error", !smNow.valid);
        if (errBox) {
          errBox.textContent = smNow.error || "";
          errBox.classList.toggle("hidden", smNow.valid);
        }
      };
      inp.addEventListener("input", () => {
        encodeFilters.search = inp.value;
        refreshRegexHint();
        renderQueueList(activeQueue(), activeQueueJobs());
      });
      pop.querySelectorAll("[data-pop-smode]").forEach((mb) => {
        mb.onclick = () => {
          encodeFilters.searchMode = mb.getAttribute("data-pop-smode");
          pop.querySelectorAll("[data-pop-smode]").forEach((x) => x.classList.toggle("active", x === mb));
          refreshRegexHint();
          renderQueueList(activeQueue(), activeQueueJobs());
        };
      });
      pop.querySelector("#col-pop-sinv")?.addEventListener("change", (ev) => {
        encodeFilters.searchInvert = !!ev.target.checked;
        renderQueueList(activeQueue(), activeQueueJobs());
      });
    } else if (cfg.type === "res_slider") {
      const slider = pop.querySelector("#col-pop-res-slider");
      const readout = pop.querySelector("#col-pop-res-readout");
      const syncResPopUI = () => {
        readout.textContent = formatResFilterLabel(encodeFilters.resOp, encodeFilters.resHeight);
        slider.value = String(encodeFilters.resHeight || 0);
        pop.querySelectorAll("[data-pop-res-op]").forEach((b) => b.classList.toggle("active", b.getAttribute("data-pop-res-op") === encodeFilters.resOp));
        pop.querySelectorAll("[data-pop-res-snap]").forEach((b) => b.classList.toggle("active", Number(b.getAttribute("data-pop-res-snap")) === encodeFilters.resHeight));
      };
      pop.querySelectorAll("[data-pop-res-op]").forEach((b) => {
        b.onclick = () => {
          encodeFilters.resOp = b.getAttribute("data-pop-res-op");
          syncResPopUI();
          renderQueueList(activeQueue(), activeQueueJobs());
          renderActionBar();
        };
      });
      slider.addEventListener("input", () => {
        encodeFilters.resHeight = Number(slider.value || 0);
        syncResPopUI();
        renderQueueList(activeQueue(), activeQueueJobs());
        renderActionBar();
      });
      pop.querySelectorAll("[data-pop-res-snap]").forEach((b) => {
        b.onclick = () => {
          encodeFilters.resHeight = Number(b.getAttribute("data-pop-res-snap") || 0);
          syncResPopUI();
          renderQueueList(activeQueue(), activeQueueJobs());
          renderActionBar();
        };
      });
    } else if (cfg.type === "numeric_custom") {
      const nVal = pop.querySelector("#col-pop-num-val");
      const nUnit = pop.querySelector("#col-pop-num-unit");
      const nApply = pop.querySelector("#col-pop-num-apply");
      const curRaw = encodeFilters[cfg.valField] || 0;
      if (curRaw > 0 && nVal) {
        let picked = cfg.units[0];
        for (let i = cfg.units.length - 1; i >= 0; i--) {
          if (curRaw >= cfg.units[i][2]) { picked = cfg.units[i]; break; }
        }
        if (nUnit) nUnit.value = picked[0];
        nVal.value = String(+(curRaw / picked[2]).toFixed(2));
      }
      pop.querySelectorAll("[data-pop-num-op]").forEach((b) => {
        b.onclick = () => {
          const nextOp = b.getAttribute("data-pop-num-op");
          encodeFilters[cfg.opField] = nextOp;
          pop.querySelectorAll("[data-pop-num-op]").forEach((x) => x.classList.toggle("active", x === b));
          pop.querySelectorAll(".pop-op-txt").forEach((s) => { s.textContent = opSym(nextOp); });
          if (encodeFilters[cfg.valField] > 0) {
            renderQueueList(activeQueue(), activeQueueJobs());
            renderActionBar();
          }
        };
      });
      pop.querySelectorAll("[data-pop-val]").forEach((btn) => {
        btn.onclick = () => {
          encodeFilters[cfg.valField] = Number(btn.getAttribute("data-pop-val") || 0);
          closeColFilterPopover();
          renderQueueList(activeQueue(), activeQueueJobs());
          renderActionBar();
        };
      });
      const applyCustomNum = () => {
        const num = parseFloat(nVal?.value || "");
        const mult = nUnit
          ? (cfg.units.find((u) => u[0] === nUnit.value)?.[2] || 1)
          : cfg.units[0][2];
        encodeFilters[cfg.valField] = Number.isFinite(num) && num > 0 ? num * mult : 0;
        closeColFilterPopover();
        renderQueueList(activeQueue(), activeQueueJobs());
        renderActionBar();
      };
      nApply.onclick = applyCustomNum;
      nVal?.addEventListener("keydown", (e) => {
        if (e.key === "Enter") { e.preventDefault(); applyCustomNum(); }
      });
    } else {
      pop.querySelectorAll("[data-pop-val]").forEach((btn) => {
        btn.onclick = () => {
          encodeFilters[cfg.field] = btn.getAttribute("data-pop-val");
          closeColFilterPopover();
          renderQueueList(activeQueue(), activeQueueJobs());
          renderActionBar();
        };
      });
    }
  }

  let statsRedrawTimer = null;
  function runStatsViewRedrawNow() {
    if (isUiInteractionBusy()) {
      deferredStatsRedraw = true;
      return;
    }
    deferredStatsRedraw = false;
    const q = activeQueue();
    if (!q) return;
    const jobs = activeQueueJobs();
    if (activeMode(q) === "encode" && activeEncodeSubView(q) === "stats") {
      renderStatsGraphView($("tab-encode-stats-view"), q, jobs, { mode: "encode" });
    } else if (activeMode(q) === "explore" && exploreViewMode === "stats") {
      const list = document.querySelector("#explore-rows-list");
      if (list) renderStatsGraphView(list, q, jobs, { mode: "explore" });
    }
  }
  function flushDeferredStatsRedraw() {
    if (!deferredStatsRedraw || isUiInteractionBusy()) return;
    runStatsViewRedrawNow();
  }
  function scheduleStatsViewRedraw() {
    if (statsRedrawTimer) return;
    statsRedrawTimer = setTimeout(() => {
      statsRedrawTimer = null;
      runStatsViewRedrawNow();
    }, 650);
  }

  function initResizableTable(tbl, colKeys, widthsMap, defaultsMap, storageKey, onUpdate) {
    if (!tbl) return;
    const colgroup = document.createElement("colgroup");
    colKeys.forEach((key) => {
      const col = document.createElement("col");
      col.dataset.colKey = key;
      const w = Math.max(key === "chk" ? 34 : 56, Number(widthsMap[key] || defaultsMap[key] || 110));
      col.style.width = `${w}px`;
      colgroup.appendChild(col);
    });
    tbl.insertBefore(colgroup, tbl.firstChild);

    const thead = tbl.tHead;
    if (thead) {
      thead.addEventListener("mouseenter", () => { isTableHeaderInteracting = true; });
      thead.addEventListener("mouseleave", () => {
        if (!isColResizing) {
          isTableHeaderInteracting = false;
          flushDeferredRender();
        }
      });
    }

    tbl.querySelectorAll(".col-resize-handle[data-resize-col]").forEach((handle) => {
      handle.addEventListener("dblclick", (ev) => {
        ev.preventDefault();
        ev.stopPropagation();
        const next = { ...defaultsMap };
        onUpdate(next);
        saveColWidths(storageKey, next);
        colKeys.forEach((k) => {
          const col = colgroup.querySelector(`col[data-col-key="${k}"]`);
          if (col) col.style.width = `${next[k]}px`;
        });
      });

      handle.addEventListener("mousedown", (ev) => {
        if (ev.button !== 0) return;
        ev.preventDefault();
        ev.stopPropagation();
        const key = handle.getAttribute("data-resize-col");
        const col = colgroup.querySelector(`col[data-col-key="${key}"]`);
        const th = handle.closest("th");
        if (!col || !th) return;
        const startX = ev.clientX;
        const startWidth = th.getBoundingClientRect().width || Number(widthsMap[key] || defaultsMap[key] || 120);
        isColResizing = true;
        isTableHeaderInteracting = true;
        handle.classList.add("active");
        document.body.style.cursor = "col-resize";

        const onMove = (mv) => {
          const nextW = Math.max(60, Math.min(820, Math.round(startWidth + (mv.clientX - startX))));
          col.style.width = `${nextW}px`;
          widthsMap[key] = nextW;
        };
        const onUp = () => {
          window.removeEventListener("mousemove", onMove);
          window.removeEventListener("mouseup", onUp);
          isColResizing = false;
          suppressSortClickUntil = Date.now() + 240;
          handle.classList.remove("active");
          document.body.style.cursor = "";
          const next = { ...widthsMap };
          onUpdate(next);
          saveColWidths(storageKey, next);
          if (!tbl.tHead?.matches(":hover")) {
            isTableHeaderInteracting = false;
            flushDeferredRender();
          }
        };
        window.addEventListener("mousemove", onMove);
        window.addEventListener("mouseup", onUp);
      });
    });
  }

  function renderJobStatusBadgeHtml(j, info) {
    const listKnownOut = knownJobOutputBytes(j);
    const isChecked = checkedJobIds.has(j.id);
    if (j.status === "completed" && listKnownOut > 0) {
      return `<span class="badge badge-ok">Done ${fmtRatio(j.input_bytes, listKnownOut)} · ${fmtBytes(listKnownOut)}</span>`;
    }
    if (["verifying", "publishing"].includes(j.status)) {
      return `<span class="badge badge-active">${escapeHtml(statusLabel(j.status))}</span>`;
    }
    if (info.isPendingStats) {
      return `<span class="badge">Computing stats…</span>`;
    }
    if (["ready", "queued"].includes(j.status)) {
      return `<span class="badge badge-active">In Queue</span>`;
    }
    if (j.status === "listed" || (j.status === "canceled" && j.status_reason === "Not selected")) {
      return isChecked ? `<span class="badge badge-active">Selected</span>` : `<span class="badge">Ready</span>`;
    }
    if (listKnownOut > 0) {
      return `<span class="badge ${statusBadgeClass(j.status)}">${escapeHtml(statusLabel(j.status))} · ${fmtRatio(j.input_bytes, listKnownOut)} · ${fmtBytes(listKnownOut)}</span>`;
    }
    return `<span class="badge ${statusBadgeClass(j.status)}">${escapeHtml(statusLabel(j.status))}</span>`;
  }

  function patchSingleEncodeRowStats(updatedJob) {
    if (!updatedJob || !snapshot) return;
    const idx = (snapshot.jobs || []).findIndex((j) => j.id === updatedJob.id);
    if (idx >= 0) snapshot.jobs[idx] = updatedJob;
    else snapshot.jobs.push(updatedJob);
    if (encodeJobsById.has(updatedJob.id)) encodeJobsById.set(updatedJob.id, updatedJob);
    const aIdx = renderedEncodeAllJobs.findIndex((j) => j.id === updatedJob.id);
    if (aIdx >= 0) renderedEncodeAllJobs[aIdx] = updatedJob;
    const rIdx = renderedEncodeJobs.findIndex((j) => j.id === updatedJob.id);
    if (rIdx >= 0) renderedEncodeJobs[rIdx] = updatedJob;

    const q = activeQueue();
    if (!q || q.id !== updatedJob.queue_id) return;
    const qJobs = activeQueueJobs();
    renderStatsProgressBanner(q, qJobs);
    scheduleStatsViewRedraw();

    const tr = encodeRowNodes.get(updatedJob.id);
    if (tr) {
      const info = jobVideoInfo(updatedJob);
      const codecBadgeClass = isModernCodec(info.codec) ? "badge-warn" : "";
      const cCell = tr.querySelector('[data-col="codec"]');
      if (cCell) cCell.innerHTML = `<span class="badge ${codecBadgeClass}">${escapeHtml(info.codec)}</span>`;
      const rCell = tr.querySelector('[data-col="res"]');
      if (rCell) {
        rCell.textContent = info.res;
        rCell.title = info.res;
      }
      const dCell = tr.querySelector('[data-col="duration"]');
      if (dCell) dCell.textContent = info.dur > 0 ? fmtDuration(info.dur) : "—";
      const bCell = tr.querySelector('[data-col="bitrate"]');
      if (bCell) bCell.textContent = info.mbps > 0 ? `${info.mbps} Mbps` : "—";
      const sCell = tr.querySelector('[data-col="status"]');
      const activeProg = snapshot.active_progress;
      const prog = activeProg && activeProg.job_id === updatedJob.id ? activeProg : null;
      if (sCell && !prog) sCell.innerHTML = renderJobStatusBadgeHtml(updatedJob, info);
      const chk = tr.querySelector(".job-chk");
      if (chk) chk.disabled = !isEncodeSelectableJob(updatedJob);
    }

    const alreadyHevc = qJobs.filter((j) => !isQueuedJob(j) && j.status === "listed" && isModernCodec(jobVideoInfo(j).codec));
    const skipBtn = $("btn-triage-skip-hevc");
    if (skipBtn) {
      skipBtn.classList.toggle("hidden", alreadyHevc.length === 0);
      if (alreadyHevc.length > 0) skipBtn.textContent = `Remove ${alreadyHevc.length} HEVC/AV1`;
    }
    if (activeMode(q) === "encode" && activeEncodeSubView(q) === "list") {
      const selectedReadyCount = qJobs.filter((j) => checkedJobIds.has(j.id) && isEncodeSelectableJob(j) && j.plan?.is_ready).length;
      const selectedProbingCount = qJobs.filter((j) => checkedJobIds.has(j.id) && isEncodeSelectableJob(j) && !j.plan).length;
      const startBtn = $("btn-start-queue");
      if (startBtn) {
        startBtn.disabled = selectedReadyCount === 0;
        startBtn.textContent = selectedReadyCount > 0
          ? `Add ${selectedReadyCount} to Queue`
          : selectedProbingCount > 0
            ? `Waiting Stats (${selectedProbingCount})…`
            : "Select Videos to Queue";
      }
    }
  }

  function renderStatsGraphView(container, q, jobs, opts = {}) {
    if (!container) return;
    const totalFiles = jobs.length;
    const totalBytes = jobs.reduce((a, b) => a + (b.input_bytes || 0), 0);
    const probedJobs = jobs.filter((j) => Boolean(j.probe));
    const infos = jobs.map((j) => ({ job: j, info: jobVideoInfo(j), canon: canonicalCodecLabel(j) || "PENDING" }));
    const totalDur = infos.reduce((a, x) => a + (x.info.dur || 0), 0);
    const avgBrMbps = totalDur > 0 ? +(((totalBytes * 8) / totalDur) / 1_000_000).toFixed(1) : 0;

    const modernItems = infos.filter((x) => x.job.probe && isModernCodec(x.info.codec));
    const modernBytes = modernItems.reduce((a, x) => a + (x.job.input_bytes || 0), 0);
    const reencodeItems = infos.filter((x) => x.job.probe && !isModernCodec(x.info.codec));
    const reencodeBytes = reencodeItems.reduce((a, x) => a + (x.job.input_bytes || 0), 0);

    // 1. Format / Codec distribution
    const codecMap = new Map();
    for (const x of infos) {
      const key = x.job.probe ? (x.canon || x.info.codec || "OTHER") : "Computing stats…";
      const cur = codecMap.get(key) || { label: key, count: 0, bytes: 0, isModern: x.job.probe && isModernCodec(x.info.codec), pending: !x.job.probe };
      cur.count += 1;
      cur.bytes += x.job.input_bytes || 0;
      codecMap.set(key, cur);
    }
    const codecBuckets = Array.from(codecMap.values()).sort((a, b) => b.bytes - a.bytes);
    const maxCodecBytes = Math.max(1, ...codecBuckets.map((b) => b.bytes));

    // 2. Size distribution histogram
    const MB = 1024 * 1024;
    const GB = 1024 * MB;
    const sizeDefs = [
      { label: "< 100 MB", min: 0, max: 100 * MB },
      { label: "100 – 500 MB", min: 100 * MB, max: 500 * MB },
      { label: "500 MB – 1 GB", min: 500 * MB, max: 1 * GB },
      { label: "1 – 2 GB", min: 1 * GB, max: 2 * GB },
      { label: "2 – 5 GB", min: 2 * GB, max: 5 * GB },
      { label: "5+ GB", min: 5 * GB, max: Infinity },
    ];
    const sizeBuckets = sizeDefs.map((d) => {
      const items = jobs.filter((j) => (j.input_bytes || 0) >= d.min && (j.input_bytes || 0) < d.max);
      return { label: d.label, count: items.length, bytes: items.reduce((a, j) => a + (j.input_bytes || 0), 0) };
    });
    const maxSizeBytes = Math.max(1, ...sizeBuckets.map((b) => b.bytes));

    // 3. Resolution breakdown
    const resMap = new Map([
      ["4K (2160p+)", { label: "4K (2160p+)", count: 0, bytes: 0 }],
      ["1440p", { label: "1440p", count: 0, bytes: 0 }],
      ["1080p", { label: "1080p", count: 0, bytes: 0 }],
      ["720p", { label: "720p", count: 0, bytes: 0 }],
      ["SD (< 720p)", { label: "SD (< 720p)", count: 0, bytes: 0 }],
      ["Unknown / Pending", { label: "Unknown / Pending", count: 0, bytes: 0 }],
    ]);
    for (const x of infos) {
      const h = x.info.v?.height || 0;
      const w = x.info.v?.width || 0;
      const effH = (h || w) ? Math.max(Math.min(w, h), Math.round(Math.max(w, h) * 9 / 16)) : 0;
      const key = effH >= 2000 ? "4K (2160p+)" : effH >= 1350 ? "1440p" : effH >= 1000 ? "1080p" : effH >= 680 ? "720p" : effH > 0 ? "SD (< 720p)" : "Unknown / Pending";
      const cur = resMap.get(key);
      cur.count += 1;
      cur.bytes += x.job.input_bytes || 0;
    }
    const resBuckets = Array.from(resMap.values()).filter((b) => b.count > 0);
    const maxResBytes = Math.max(1, ...resBuckets.map((b) => b.bytes));

    // 4. Bitrate breakdown
    const brDefs = [
      { label: "> 20 Mbps (Very High)", match: (m) => m > 20 },
      { label: "10 – 20 Mbps (High)", match: (m) => m >= 10 && m <= 20 },
      { label: "4 – 10 Mbps (Medium)", match: (m) => m >= 4 && m < 10 },
      { label: "< 4 Mbps (Compact)", match: (m) => m > 0 && m < 4 },
      { label: "Unknown / Pending", match: (m) => !m || m <= 0 },
    ];
    const brBuckets = brDefs.map((d) => {
      const items = infos.filter((x) => d.match(x.info.mbps));
      return { label: d.label, count: items.length, bytes: items.reduce((a, x) => a + (x.job.input_bytes || 0), 0) };
    }).filter((b) => b.count > 0);
    const maxBrBytes = Math.max(1, ...brBuckets.map((b) => b.bytes));

    const topLargest = [...infos].sort((a, b) => (b.job.input_bytes || 0) - (a.job.input_bytes || 0)).slice(0, 8);
    const maxTopBytes = Math.max(1, topLargest[0]?.job?.input_bytes || 1);

    container.innerHTML = `
      <div class="stats-graph-wrap">
        <div class="summary-hero-card">
          <div>
            <strong style="font-size:14px;">Collection Distribution &amp; Media Statistics · ${escapeHtml(q.name)}</strong>
            <div class="muted" style="font-size:12px;margin-top:3px;">${probedJobs.length} / ${totalFiles} probed · Click any encoding format bar to filter &amp; inspect those files in Video List.</div>
          </div>
          <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
            ${reencodeItems.length > 0 ? `<button type="button" id="st-sel-nonmodern" class="btn btn-sm btn-primary">Filter Non-HEVC/AV1 (${reencodeItems.length})</button>` : ""}
            <button type="button" id="st-back-list" class="btn btn-sm btn-secondary">Back to List</button>
          </div>
        </div>

        <div class="stats-kpi-grid">
          <div class="stats-kpi-card">
            <span class="stats-kpi-label">Total Collection</span>
            <span class="stats-kpi-val">${fmtBytes(totalBytes)}</span>
            <span class="stats-kpi-sub">${totalFiles} file(s) · ${fmtDuration(totalDur)}</span>
          </div>
          <div class="stats-kpi-card">
            <span class="stats-kpi-label">Re-encodable (H.264 / Legacy)</span>
            <span class="stats-kpi-val" style="color:var(--accent-text);">${fmtBytes(reencodeBytes)}</span>
            <span class="stats-kpi-sub">${reencodeItems.length} file(s) · ${totalBytes > 0 ? Math.round((reencodeBytes / totalBytes) * 100) : 0}% of size</span>
          </div>
          <div class="stats-kpi-card">
            <span class="stats-kpi-label">Already HEVC / AV1</span>
            <span class="stats-kpi-val" style="color:var(--ok);">${fmtBytes(modernBytes)}</span>
            <span class="stats-kpi-sub">${modernItems.length} file(s) · ${totalBytes > 0 ? Math.round((modernBytes / totalBytes) * 100) : 0}% of size</span>
          </div>
          <div class="stats-kpi-card">
            <span class="stats-kpi-label">Weighted Avg Bitrate</span>
            <span class="stats-kpi-val">${avgBrMbps > 0 ? `${avgBrMbps} Mbps` : "—"}</span>
            <span class="stats-kpi-sub">${probedJobs.length}/${totalFiles} media stats loaded</span>
          </div>
        </div>

        <div class="stats-chart-grid">
          <section class="stats-chart-card">
            <div class="inline-row" style="justify-content:space-between;">
              <strong>Encoding Format Distribution</strong>
              <span class="muted" style="font-size:11px;">By total size · Click to filter</span>
            </div>
            <div class="stats-bar-list">
              ${codecBuckets.map((b) => {
                const wPct = Math.max(2, Math.round((b.bytes / maxCodecBytes) * 100));
                const sharePct = totalBytes > 0 ? ((b.bytes / totalBytes) * 100).toFixed(1) : "0.0";
                const fillCls = b.isModern ? "is-ok" : b.pending ? "is-warn" : "";
                return `
                  <div class="stats-bar-row ${!b.pending ? "is-clickable" : ""}" ${!b.pending ? `data-st-codec="${escapeHtml(b.label)}"` : ""}>
                    <div class="stats-bar-head">
                      <span><strong>${escapeHtml(b.label)}</strong> <span class="muted">(${b.count} file${b.count === 1 ? "" : "s"})</span></span>
                      <span class="tabular-nums"><strong>${fmtBytes(b.bytes)}</strong> <span class="muted">(${sharePct}%)</span></span>
                    </div>
                    <div class="stats-bar-track"><div class="stats-bar-fill ${fillCls}" style="width:${wPct}%"></div></div>
                  </div>
                `;
              }).join("")}
            </div>
          </section>

          <section class="stats-chart-card">
            <div class="inline-row" style="justify-content:space-between;">
              <strong>File Size Distribution</strong>
              <span class="muted" style="font-size:11px;">Count &amp; storage per bucket</span>
            </div>
            <div class="stats-bar-list">
              ${sizeBuckets.map((b) => {
                const wPct = b.bytes > 0 ? Math.max(2, Math.round((b.bytes / maxSizeBytes) * 100)) : 0;
                const sharePct = totalBytes > 0 ? ((b.bytes / totalBytes) * 100).toFixed(1) : "0.0";
                return `
                  <div class="stats-bar-row">
                    <div class="stats-bar-head">
                      <span><strong>${escapeHtml(b.label)}</strong> <span class="muted">(${b.count} file${b.count === 1 ? "" : "s"})</span></span>
                      <span class="tabular-nums"><strong>${fmtBytes(b.bytes)}</strong> <span class="muted">(${sharePct}%)</span></span>
                    </div>
                    <div class="stats-bar-track"><div class="stats-bar-fill" style="width:${wPct}%"></div></div>
                  </div>
                `;
              }).join("")}
            </div>
          </section>

          <section class="stats-chart-card">
            <div class="inline-row" style="justify-content:space-between;">
              <strong>Resolution Tiers</strong>
              <span class="muted" style="font-size:11px;">Storage by height</span>
            </div>
            <div class="stats-bar-list">
              ${resBuckets.map((b) => {
                const wPct = Math.max(2, Math.round((b.bytes / maxResBytes) * 100));
                return `
                  <div class="stats-bar-row">
                    <div class="stats-bar-head">
                      <span><strong>${escapeHtml(b.label)}</strong> <span class="muted">(${b.count})</span></span>
                      <span class="tabular-nums">${fmtBytes(b.bytes)}</span>
                    </div>
                    <div class="stats-bar-track"><div class="stats-bar-fill" style="width:${wPct}%"></div></div>
                  </div>
                `;
              }).join("")}
            </div>
          </section>

          <section class="stats-chart-card">
            <div class="inline-row" style="justify-content:space-between;">
              <strong>Bitrate Distribution</strong>
              <span class="muted" style="font-size:11px;">Best targets for savings are &gt;10 Mbps</span>
            </div>
            <div class="stats-bar-list">
              ${brBuckets.map((b) => {
                const wPct = Math.max(2, Math.round((b.bytes / maxBrBytes) * 100));
                return `
                  <div class="stats-bar-row">
                    <div class="stats-bar-head">
                      <span><strong>${escapeHtml(b.label)}</strong> <span class="muted">(${b.count})</span></span>
                      <span class="tabular-nums">${fmtBytes(b.bytes)}</span>
                    </div>
                    <div class="stats-bar-track"><div class="stats-bar-fill" style="width:${wPct}%"></div></div>
                  </div>
                `;
              }).join("")}
            </div>
          </section>
        </div>

        <section class="stats-chart-card">
          <div class="inline-row" style="justify-content:space-between;">
            <strong>Top ${topLargest.length} Largest Files</strong>
            <span class="muted" style="font-size:11px;">Click a row to inspect in sidebar</span>
          </div>
          <div class="stats-bar-list">
            ${topLargest.map((x, idx) => {
              const wPct = Math.max(2, Math.round(((x.job.input_bytes || 0) / maxTopBytes) * 100));
              return `
                <div class="stats-bar-row is-clickable" data-st-job="${escapeHtml(x.job.id)}">
                  <div class="stats-bar-head">
                    <span class="truncate" style="min-width:0;flex:1;">#${idx + 1} <strong>${escapeHtml(jobFileName(x.job))}</strong> <span class="badge">${escapeHtml(x.info.codec)}</span> <span class="muted">${escapeHtml(x.info.res)}${x.info.mbps > 0 ? ` · ${x.info.mbps} Mbps` : ""}</span></span>
                    <span class="tabular-nums" style="flex-shrink:0;"><strong>${fmtBytes(x.job.input_bytes)}</strong></span>
                  </div>
                  <div class="stats-bar-track"><div class="stats-bar-fill ${isModernCodec(x.info.codec) ? "is-ok" : ""}" style="width:${wPct}%"></div></div>
                </div>
              `;
            }).join("")}
          </div>
        </section>
      </div>
    `;

    const statsWrap = container.querySelector(".stats-graph-wrap");
    if (statsWrap) {
      statsWrap.addEventListener("mouseenter", () => { isChartInteracting = true; });
      statsWrap.addEventListener("mouseleave", () => {
        isChartInteracting = false;
        flushDeferredRender();
        flushDeferredStatsRedraw();
      });
    }

    container.querySelector("#st-back-list")?.addEventListener("click", () => {
      isChartInteracting = false;
      if (opts.mode === "explore") {
        exploreViewMode = "list";
        renderExploreView(q, jobs);
      } else {
        setActiveEncodeSubView(q, "list");
        renderWorkspace();
        renderActionBar();
      }
    });
    container.querySelector("#st-sel-nonmodern")?.addEventListener("click", async () => {
      isChartInteracting = false;
      if (activeMode(q) !== "encode") {
        await invoke("set_queue_tab_type", { queueId: q.id, tabType: "encode" });
      }
      resetAllEncodeFilters();
      encodeFilters.codec = "non_modern";
      setActiveEncodeSubView(q, "list");
      renderWorkspace();
      renderActionBar();
    });
    container.querySelectorAll("[data-st-codec]").forEach((row) => {
      row.addEventListener("click", async () => {
        const codecName = row.getAttribute("data-st-codec");
        if (!codecName) return;
        isChartInteracting = false;
        if (activeMode(q) !== "encode") {
          await invoke("set_queue_tab_type", { queueId: q.id, tabType: "encode" });
        }
        resetAllEncodeFilters();
        encodeFilters.selectedCodecs.add(codecName);
        setActiveEncodeSubView(q, "list");
        renderWorkspace();
        renderActionBar();
      });
    });
    container.querySelectorAll("[data-st-job]").forEach((row) => {
      row.addEventListener("click", () => {
        selectedJobId = row.getAttribute("data-st-job");
        sidebarMode = "job";
        sidebarOpen = true;
        renderSidebar();
      });
    });
  }

  function renderQueueList(q, allJobs) {
    persistActiveTabFiltersIfChanged(q);
    const searchMatcher = compileEncodeSearchMatcher();
    const useCompactList = allJobs.length >= 2500;
    const matchingJobs = allJobs.filter((job) => encodeFilterColumnMatch(job, searchMatcher));
    const jobs = useCompactList ? matchingJobs : sortEncodeJobs(matchingJobs);

    const totalBytes = allJobs.reduce((a, b) => a + (b.input_bytes || 0), 0);
    const visibleBytes = jobs.reduce((a, b) => a + (b.input_bytes || 0), 0);
    const checkedJobs = allJobs.filter((j) => checkedJobIds.has(j.id) && isEncodeSelectableJob(j));
    const checkedBytes = checkedJobs.reduce((a, b) => a + (b.input_bytes || 0), 0);
    const filterLbl = $("lbl-queue-filter-bar");
    if (filterLbl) {
      const isFiltered = jobs.length !== allJobs.length;
      filterLbl.classList.toggle("hidden", !isFiltered);
      if (isFiltered) {
        filterLbl.textContent = `${jobs.length} of ${allJobs.length} matching (${fmtBytes(visibleBytes)})`;
      }
    }
    if ($("lbl-encode-sel-pill")) {
      $("lbl-encode-sel-pill").textContent = `${checkedJobs.length} selected (${fmtBytes(checkedBytes)})`;
      $("lbl-encode-sel-pill").classList.toggle("hidden", checkedJobs.length === 0);
    }
    if ($("btn-desel-all")) {
      $("btn-desel-all").classList.toggle("hidden", checkedJobs.length === 0);
    }
    syncEncodeFilterControls(searchMatcher);
    renderFilterRulesDrawer(allJobs, jobs);

    const alreadyHevc = allJobs.filter((j) => !isQueuedJob(j) && j.status === "listed" && isModernCodec(jobVideoInfo(j).codec));
    const skipBtn = $("btn-triage-skip-hevc");
    skipBtn.classList.toggle("hidden", alreadyHevc.length === 0);
    if (alreadyHevc.length > 0) skipBtn.textContent = `Remove ${alreadyHevc.length} HEVC/AV1`;

    const hasEncoding = allJobs.some((j) => j.status === "encoding");
    $("btn-live-monitor").classList.toggle("hidden", !hasEncoding);

    const hasRetryable = allJobs.some((j) => ["failed", "canceled", "interrupted", "needs_attention"].includes(j.status) && j.status_reason !== "Not selected");
    const hasFinished = allJobs.some((j) => ["completed", "below_savings_target", "canceled"].includes(j.status));
    $("btn-retry-failed").classList.toggle("hidden", !hasRetryable);
    $("btn-clear-completed").classList.toggle("hidden", !hasFinished);

    // Large queues use a keyed, compact full-DOM table. The row nodes survive
    // filtering and progress ticks; only their visibility or changed cells move.
    if (useCompactList) {
      renderCompactEncodeList(q, allJobs, jobs);
      return;
    }
    compactEncodeView = null;

    const rowsEl = $("queue-rows");
    rowsEl.innerHTML = "";
    encodeRowNodes = new Map();
    renderedEncodeJobs = jobs;
    renderedEncodeAllJobs = allJobs;
    encodeJobsById = new Map(jobs.map((job) => [job.id, job]));
    const activeProg = snapshot.active_progress;

    const selectableVisible = jobs.filter(isEncodeSelectableJob);
    const checkedVisibleCount = selectableVisible.filter((j) => checkedJobIds.has(j.id)).length;
    const allVisibleChecked = selectableVisible.length > 0 && checkedVisibleCount === selectableVisible.length;
    const someVisibleChecked = checkedVisibleCount > 0 && !allVisibleChecked;

    const funnelSvg = `<svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><polygon points="22 3 2 3 10 12.46 10 19 14 21 14 12.46 22 3"/></svg>`;
    const colHdr = (key, label, rightAlign, filtered) => {
      const sorted = encodeSort.col === key;
      const sortGlyph = sorted ? (encodeSort.dir === "asc" ? "↑" : "↓") : "⇅";
      const sortTitle = sorted
        ? `Sorted ${encodeSort.dir === "asc" ? "ascending" : "descending"} (click to switch / reset)`
        : `Click to sort by ${label}`;
      return `
        <th class="col-th ${rightAlign ? "col-th-right" : ""}" style="${rightAlign ? "text-align:right;" : ""}">
          <span class="col-th-inner">
            <button type="button" class="col-sort-btn ${sorted ? "is-sorted" : ""}" data-col-sort="${key}" title="${escapeHtml(sortTitle)}">
              <span>${label}</span>
              <span class="col-sort-icon" aria-hidden="true">${sortGlyph}</span>
            </button>
            <button type="button" class="col-flt-btn ${filtered ? "is-filtered" : ""}" data-col-flt="${key}" title="Filter ${label}">
              ${funnelSvg}
            </button>
          </span>
          <span class="col-resize-handle" data-resize-col="${key}" title="Drag to resize · Double-click to reset widths"></span>
        </th>
      `;
    };

    const tbl = document.createElement("table");
    tbl.className = "transcode-table tc-fixed";
    tbl.innerHTML = `
      <thead>
        <tr>
          <th style="width:34px;"><input type="checkbox" id="tc-chk-master" ${allVisibleChecked ? "checked" : ""} ${selectableVisible.length === 0 ? "disabled" : ""} title="Toggle all visible selectable files" /></th>
          ${colHdr("file", "File", false, Boolean(encodeFilters.search.trim()))}
          ${colHdr("codec", "Codec", false, encodeFilters.codec !== "all" || encodeFilters.selectedCodecs.size > 0)}
          ${colHdr("res", "Resolution", false, encodeFilters.resHeight > 0)}
          ${colHdr("duration", "Duration", false, encodeFilters.durSecs > 0)}
          ${colHdr("size", "Size", true, encodeFilters.minMb > 0)}
          ${colHdr("bitrate", "Bitrate", true, encodeFilters.minMbps > 0)}
          ${colHdr("status", "Status", false, encodeFilters.status !== "all")}
          <th class="col-th" style="text-align:right;">Actions<span class="col-resize-handle" data-resize-col="actions" title="Drag to resize · Double-click to reset widths"></span></th>
        </tr>
      </thead>
      <tbody></tbody>
    `;
    const tbody = tbl.querySelector("tbody");
    const masterChk = tbl.querySelector("#tc-chk-master");
    if (masterChk) masterChk.indeterminate = someVisibleChecked;

    masterChk.addEventListener("change", (e) => {
      if (e.target.checked) selectableVisible.forEach((j) => checkedJobIds.add(j.id));
      else selectableVisible.forEach((j) => checkedJobIds.delete(j.id));
      syncEncodeSelectionUi();
      renderActionBar();
      renderSidebar();
    });

    tbody.addEventListener("click", (e) => {
      const row = e.target.closest("tr.tc-row");
      if (!row) return;
      const id = row.dataset.jobId;
      const job = encodeJobsById.get(id);
      if (!job) return;
      if (e.target.closest(".job-chevron")) {
        if (expandedJobIds.has(id)) expandedJobIds.delete(id);
        else expandedJobIds.add(id);
        renderQueueList(q, allJobs);
        return;
      }
      if (e.target.closest("button, input")) return;
      encodeRowNodes.get(selectedJobId)?.classList.remove("selected");
      selectedJobId = id;
      row.classList.add("selected");
      sidebarMode = "job";
      sidebarOpen = true;
      renderSidebar();
    });
    tbody.addEventListener("change", (e) => {
      if (!e.target.matches(".job-chk")) return;
      const id = e.target.closest("tr.tc-row")?.dataset.jobId;
      if (!id) return;
      if (e.target.checked) checkedJobIds.add(id);
      else checkedJobIds.delete(id);
      syncEncodeSelectionUi(id);
      renderActionBar();
      renderSidebar();
    });

    tbl.querySelectorAll("[data-col-sort]").forEach((btn) => {
      btn.addEventListener("click", () => {
        if (Date.now() < suppressSortClickUntil) return;
        const col = btn.getAttribute("data-col-sort");
        const numFirst = ["res", "duration", "size", "bitrate"].includes(col);
        if (encodeSort.col !== col) {
          encodeSort = { col, dir: numFirst ? "desc" : "asc" };
        } else if (encodeSort.dir === (numFirst ? "desc" : "asc")) {
          encodeSort = { col, dir: numFirst ? "asc" : "desc" };
        } else {
          encodeSort = { col: null, dir: "desc" };
        }
        renderQueueList(q, allJobs);
      });
    });

    tbl.querySelectorAll("[data-col-flt]").forEach((btn) => {
      btn.addEventListener("click", (e) => {
        e.stopPropagation();
        const col = btn.getAttribute("data-col-flt");
        if (activeColPopover && activeColPopover.dataset?.col === col) {
          closeColFilterPopover();
          return;
        }
        openColFilterPopover(col, btn);
        if (activeColPopover) activeColPopover.dataset.col = col;
      });
    });

    jobs.forEach((j) => {
      const isSel = j.id === selectedJobId;
      const isExp = expandedJobIds.has(j.id);
      const isChecked = checkedJobIds.has(j.id);
      const canChk = isEncodeSelectableJob(j);
      const prog = activeProg && activeProg.job_id === j.id ? activeProg : null;
      const shared = sharedQueueName(j);
      const info = jobVideoInfo(j);

      let statusHtml = "";
      const listKnownOut = knownJobOutputBytes(j);
      if (j.status === "completed" && listKnownOut > 0) {
        statusHtml = `<span class="badge badge-ok">Done ${fmtRatio(j.input_bytes, listKnownOut)} · ${fmtBytes(listKnownOut)}</span>`;
      } else if (prog) {
        statusHtml = buildInlineProgressHtml(j, prog, false);
      } else if (["verifying", "publishing"].includes(j.status)) {
        statusHtml = `<span class="badge badge-active">${escapeHtml(statusLabel(j.status))}</span>`;
      } else if (info.isPendingStats) {
        statusHtml = `<span class="badge">Computing stats…</span>`;
      } else if (["ready", "queued"].includes(j.status)) {
        statusHtml = `<span class="badge badge-active">In Queue</span>`;
      } else if (j.status === "listed" || (j.status === "canceled" && j.status_reason === "Not selected")) {
        statusHtml = isChecked ? `<span class="badge badge-active">Selected</span>` : `<span class="badge">Ready</span>`;
      } else if (listKnownOut > 0) {
        statusHtml = `<span class="badge ${statusBadgeClass(j.status)}">${escapeHtml(statusLabel(j.status))} · ${fmtRatio(j.input_bytes, listKnownOut)} · ${fmtBytes(listKnownOut)}</span>`;
      } else {
        statusHtml = `<span class="badge ${statusBadgeClass(j.status)}">${escapeHtml(statusLabel(j.status))}</span>`;
      }

      const codecBadgeClass = isModernCodec(info.codec) ? "badge-warn" : "";

      const tr = document.createElement("tr");
      tr.dataset.jobId = j.id;
      tr.className = "tc-row" + (isSel ? " selected" : "") + (canChk && !isChecked ? " tc-unchecked" : "");
      tr.innerHTML = `
        <td><input type="checkbox" class="job-chk" ${isChecked ? "checked" : ""} ${canChk ? "" : "disabled"} /></td>
        <td data-col="file" class="min-w-0">
          <div class="inline-row" style="gap:6px;min-width:0;">
            <button type="button" class="job-chevron ${isExp ? "open" : ""}" aria-expanded="${isExp}" title="Toggle stream tracks" style="flex-shrink:0;">
              <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><polyline points="9 18 15 12 9 6"/></svg>
            </button>
            ${jobStatusIconHtml(j.status)}
            <div class="min-w-0" style="flex:1;overflow:hidden;">
              <div class="inline-row" style="gap:5px;min-width:0;">
                <span class="job-name truncate" title="${escapeHtml(j.source_path)}">${escapeHtml(jobFileName(j))}</span>
                ${shared ? `<span class="badge badge-warn" style="flex-shrink:0;">${escapeHtml(shared)}</span>` : ""}
              </div>
              <div class="mono muted truncate" style="font-size:10.5px;" title="${escapeHtml(j.source_rel_path)}">${escapeHtml(j.source_rel_path)}</div>
            </div>
          </div>
        </td>
        <td data-col="codec"><span class="badge ${codecBadgeClass}">${escapeHtml(info.codec)}</span></td>
        <td data-col="res" class="tabular-nums muted" title="${escapeHtml(info.res)}">${escapeHtml(info.res)}</td>
        <td data-col="duration" class="tabular-nums muted">${info.dur > 0 ? fmtDuration(info.dur) : "—"}</td>
        <td data-col="size" class="tabular-nums" style="text-align:right;font-weight:600;">${fmtBytes(j.input_bytes)}</td>
        <td data-col="bitrate" class="tabular-nums muted" style="text-align:right;">${info.mbps > 0 ? `${info.mbps} Mbps` : "—"}</td>
        <td data-col="status" data-status-cell>${statusHtml}</td>
        <td data-col="actions" style="text-align:right;"><div class="row-actions-slot inline-row" style="justify-content:flex-end;gap:3px;"></div></td>
      `;

      const acts = tr.querySelector(".row-actions-slot");
      if (j.status === "encoding") {
        const b = document.createElement("button");
        b.type = "button";
        b.className = "btn btn-sm btn-secondary";
        b.textContent = "Live";
        b.onclick = (e) => { e.stopPropagation(); openLivePreviewModal(j.id); };
        acts.appendChild(b);
      }
      if (j.status === "completed") {
        const b = document.createElement("button");
        b.type = "button";
        b.className = "btn btn-sm btn-secondary";
        b.textContent = "Show";
        b.onclick = (e) => { e.stopPropagation(); invoke("reveal_output", { path: j.destination_path }); };
        acts.appendChild(b);
      }
      if (["failed", "interrupted", "needs_attention"].includes(j.status) || (j.status === "canceled" && j.status_reason !== "Not selected")) {
        if (isPublishRecoverableJob(j)) {
          const b = document.createElement("button");
          b.type = "button";
          b.className = "btn btn-sm btn-primary";
          b.textContent = "Resolve…";
          b.onclick = (e) => { e.stopPropagation(); openResolveStagedModal(j.id); };
          acts.appendChild(b);
        } else {
          const b = document.createElement("button");
          b.type = "button";
          b.className = "btn btn-sm btn-secondary";
          b.textContent = "Retry";
          b.onclick = (e) => { e.stopPropagation(); invoke("retry_jobs", { jobIds: [j.id] }); };
          acts.appendChild(b);
        }
      }
      if (canChk || ["ready", "queued", "needs_attention", "interrupted", "failed", "completed", "below_savings_target"].includes(j.status)) {
        const rm = document.createElement("button");
        rm.type = "button";
        rm.className = "btn btn-ghost btn-sm";
        rm.textContent = "×";
        rm.title = isQueuedJob(j)
          ? "Remove from Queue (returns video to list)"
          : "Remove from tab (keeps file on disk)";
        rm.onclick = (e) => {
          e.stopPropagation();
          checkedJobIds.delete(j.id);
          if (isQueuedJob(j)) invoke("dequeue_jobs", { jobIds: [j.id] });
          else invoke("remove_pending_jobs", { jobIds: [j.id] });
        };
        acts.appendChild(rm);
      }

      tbody.appendChild(tr);
      encodeRowNodes.set(j.id, tr);

      if (j.status === "needs_attention" && j.error_message) {
        const errTr = document.createElement("tr");
        errTr.className = "tc-subrow";
        const recoverable = isPublishRecoverableJob(j);
        const sameGroup = recoverable
          ? allJobs.filter((x) => isPublishRecoverableJob(x) && errorGroupKey(x) === errorGroupKey(j))
          : [];
        const canMkv = j.plan?.issues?.some((iss) => iss.can_use_mkv);
        errTr.innerHTML = `
          <td colspan="9">
            <div class="inline-row" style="justify-content:space-between;gap:8px;flex-wrap:wrap;">
              <span style="font-size:11.5px;color:var(--warn);"><strong>${escapeHtml(j.error_message)}</strong></span>
              <div class="inline-row" style="gap:6px;">
                ${recoverable ? `
                  <button type="button" class="btn btn-sm btn-secondary" data-open-staged="${j.id}">Open Staged Folder</button>
                  ${sameGroup.length > 1 ? `<button type="button" class="btn btn-sm btn-primary" data-resolve-same="${j.id}">Resolve All ${sameGroup.length} Same…</button>` : ""}
                ` : `
                  <button type="button" class="btn btn-sm btn-secondary" data-fwd-rep="${j.id}">Send to Repair</button>
                  ${canMkv ? `<button type="button" class="btn btn-sm btn-primary" data-fix-mkv="${j.id}">Use MKV</button>` : ""}
                `}
              </div>
            </div>
          </td>
        `;
        errTr.querySelector("[data-open-staged]")?.addEventListener("click", (e) => {
          e.stopPropagation();
          invoke("reveal_staged_file", { jobId: j.id }).catch((err) => showToast(String(err), "warn"));
        });
        errTr.querySelector("[data-resolve-same]")?.addEventListener("click", (e) => {
          e.stopPropagation();
          openBatchResolveModal(sameGroup.map((x) => x.id));
        });
        errTr.querySelector("[data-fwd-rep]")?.addEventListener("click", (e) => {
          e.stopPropagation();
          openForwardModal([j.id], "repair", "file needing repair", false);
        });
        errTr.querySelector("[data-fix-mkv]")?.addEventListener("click", (e) => {
          e.stopPropagation();
          invoke("update_pending_job", { jobId: j.id, patch: { recipe: { ...j.recipe, container: "mkv" } } });
        });
        tbody.appendChild(errTr);
      }

      if (isExp) {
        const detTr = document.createElement("tr");
        detTr.className = "tc-subrow";
        detTr.innerHTML = `<td colspan="9">${renderExpandedMediaHtml(j)}</td>`;
        tbody.appendChild(detTr);
      }
    });

    rowsEl.appendChild(tbl);
    initResizableTable(tbl, ["chk", "file", "codec", "res", "duration", "size", "bitrate", "status", "actions"], encodeColWidths, ENCODE_COL_DEFAULTS, "ms_encode_col_widths_v1", (next) => {
      encodeColWidths = next;
    });
  }

  function renderCompactEncodeList(q, allJobs, visibleJobs) {
    const rowsEl = $("queue-rows");
    const visibleIds = new Set(visibleJobs.map((j) => j.id));
    const sameQueue = compactEncodeView?.queueId === q.id;
    let state = sameQueue ? compactEncodeView : null;
    if (!state) {
      rowsEl.replaceChildren();
      encodeRowNodes = new Map();
      const tbl = document.createElement("table");
      tbl.className = "transcode-table tc-compact-table";
      const funnelSvg = '<svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><polygon points="22 3 2 3 10 12.46 10 19 14 21 14 12.46 22 3"/></svg>';
      const hdr = (key, label, filtered = false) => `<th class="col-th"><span class="col-th-inner"><button type="button" class="col-sort-btn ${encodeSort.col === key ? "is-sorted" : ""}" data-col-sort="${key}"><span>${label}</span><span class="col-sort-icon">${encodeSort.col === key ? (encodeSort.dir === "asc" ? "↑" : "↓") : "⇅"}</span></button><button type="button" class="col-flt-btn ${filtered ? "is-filtered" : ""}" data-col-flt="${key}" title="Filter ${label}">${funnelSvg}</button></span></th>`;
      tbl.innerHTML = `<thead><tr>
        <th><input type="checkbox" id="tc-chk-master" title="Toggle all visible selectable files" /></th>
        ${hdr("file", "File", Boolean(encodeFilters.search.trim()))}${hdr("codec", "Codec", encodeFilters.codec !== "all")}${hdr("res", "Resolution", encodeFilters.resHeight > 0)}${hdr("duration", "Duration", encodeFilters.durSecs > 0)}
        ${hdr("size", "Size", encodeFilters.minMb > 0)}${hdr("bitrate", "Bitrate", encodeFilters.minMbps > 0)}${hdr("target", "Target Recipe", encodeFilters.target !== "all")}${hdr("status", "Status", encodeFilters.status !== "all")}<th>Actions</th>
      </tr></thead>`;
      rowsEl.appendChild(tbl);
      state = { queueId: q.id, table: tbl, groups: [], rows: new Map(), details: new Map(), errors: new Map(), order: [] };
      compactEncodeView = state;
      const body = state.table;
      body.addEventListener("click", (event) => {
        const row = event.target.closest("tr.tc-row") || event.target.closest("tr.tc-compact-error")?.previousElementSibling;
        if (!row) return;
        const job = encodeJobsById.get(row.dataset.jobId);
        if (!job) return;
        const action = event.target.closest("[data-row-action]")?.dataset.rowAction;
        if (action === "details") {
          const disclosure = event.target.closest(".job-chevron");
          const expanded = !expandedJobIds.has(job.id);
          if (expanded) {
            expandedJobIds.add(job.id);
            const detail = document.createElement("tr");
            detail.className = "tc-subrow tc-compact-detail";
            detail.innerHTML = `<td colspan="10">${renderExpandedMediaHtml(job)}</td>`;
            state.details.set(job.id, detail);
            (state.errors.get(job.id) || row).after(detail);
          } else {
            expandedJobIds.delete(job.id);
            state.details.get(job.id)?.remove();
            state.details.delete(job.id);
          }
          disclosure.setAttribute("aria-expanded", String(expanded));
          disclosure.classList.toggle("open", expanded);
          return;
        }
        if (action === "live") { openLivePreviewModal(job.id); return; }
        if (action === "show") { invoke("reveal_output", { path: job.destination_path }); return; }
        if (action === "retry") { invoke("retry_jobs", { jobIds: [job.id] }); return; }
        if (action === "repair") { openForwardModal([job.id], "repair", "file needing repair", false); return; }
        if (action === "fix-mkv") { invoke("update_pending_job", { jobId: job.id, patch: { recipe: { ...job.recipe, container: "mkv" } } }); return; }
        if (action === "remove") {
          checkedJobIds.delete(job.id);
          if (isQueuedJob(job)) invoke("dequeue_jobs", { jobIds: [job.id] });
          else invoke("remove_pending_jobs", { jobIds: [job.id] });
          return;
        }
        if (event.target.closest("button, input")) return;
        encodeRowNodes.get(selectedJobId)?.classList.remove("selected");
        selectedJobId = job.id;
        row.classList.add("selected");
        sidebarMode = "job";
        sidebarOpen = true;
        renderSidebar();
      });
      body.addEventListener("change", (event) => {
        if (!event.target.matches(".job-chk")) return;
        const row = event.target.closest("tr.tc-row");
        if (!row) return;
        event.target.checked ? checkedJobIds.add(row.dataset.jobId) : checkedJobIds.delete(row.dataset.jobId);
        syncEncodeSelectionUi(row.dataset.jobId);
        renderActionBar();
        renderSidebar();
      });
      tbl.querySelector("#tc-chk-master").addEventListener("change", (event) => {
        for (const job of renderedEncodeJobs) {
          if (!isEncodeSelectableJob(job)) continue;
          event.target.checked ? checkedJobIds.add(job.id) : checkedJobIds.delete(job.id);
        }
        syncEncodeSelectionUi();
        renderActionBar();
        renderSidebar();
      });
      tbl.querySelectorAll("[data-col-sort]").forEach((button) => button.addEventListener("click", () => {
        const col = button.dataset.colSort;
        const numFirst = ["res", "duration", "size", "bitrate"].includes(col);
        if (encodeSort.col !== col) encodeSort = { col, dir: numFirst ? "desc" : "asc" };
        else if (encodeSort.dir === (numFirst ? "desc" : "asc")) encodeSort = { col, dir: numFirst ? "asc" : "desc" };
        else encodeSort = { col: null, dir: "desc" };
        renderQueueList(activeQueue(), activeQueueJobs());
      }));
      tbl.querySelectorAll("[data-col-flt]").forEach((button) => button.addEventListener("click", (event) => {
        event.stopPropagation();
        const col = button.dataset.colFlt;
        if (activeColPopover && activeColPopover.dataset?.col === col) closeColFilterPopover();
        else { openColFilterPopover(col, button); if (activeColPopover) activeColPopover.dataset.col = col; }
      }));
    }

    const sameJobs = state.sourceJobs === snapshot.jobs;
    const nextSort = encodeSort.col + ":" + encodeSort.dir;
    const sameOrder = sameJobs && state.sortKey === nextSort;
    const orderedJobs = sameOrder ? state.orderedJobs : sortEncodeJobs([...allJobs]);
    if (!sameJobs) encodeJobsById = new Map(allJobs.map((job) => [job.id, job]));
    renderedEncodeAllJobs = allJobs;
    renderedEncodeJobs = orderedJobs.filter((job) => visibleIds.has(job.id));
    const selectableVisible = visibleJobs.filter(isEncodeSelectableJob);
    const checkedVisible = selectableVisible.filter((job) => checkedJobIds.has(job.id)).length;
    const master = state.table.querySelector("#tc-chk-master");
    master.checked = selectableVisible.length > 0 && checkedVisible === selectableVisible.length;
    master.indeterminate = checkedVisible > 0 && checkedVisible < selectableVisible.length;
    const activeFilters = {
      file: Boolean(encodeFilters.search.trim()), codec: encodeFilters.codec !== "all",
      res: encodeFilters.resHeight > 0, duration: encodeFilters.durSecs > 0,
      size: encodeFilters.minMb > 0, bitrate: encodeFilters.minMbps > 0,
      target: encodeFilters.target !== "all", status: encodeFilters.status !== "all",
    };
    for (const button of state.table.querySelectorAll("[data-col-sort]")) {
      const sorted = button.dataset.colSort === encodeSort.col;
      button.classList.toggle("is-sorted", sorted);
      button.querySelector(".col-sort-icon").textContent = sorted ? (encodeSort.dir === "asc" ? "↑" : "↓") : "⇅";
    }
    for (const button of state.table.querySelectorAll("[data-col-flt]")) {
      button.classList.toggle("is-filtered", activeFilters[button.dataset.colFlt]);
    }

    if (sameJobs) {
      for (const [id, row] of state.rows) {
        const hidden = !visibleIds.has(id);
        if (row.hidden === hidden) continue;
        row.hidden = hidden;
        const job = encodeJobsById.get(id);
        if (!hidden && isEncodeSelectableJob(job)) syncEncodeRowSelection(job, checkedJobIds.has(id));
        if (state.errors.has(id)) state.errors.get(id).hidden = hidden;
        if (state.details.has(id)) state.details.get(id).hidden = hidden;
      }
    } else {
      for (const [id, row] of state.rows) {
        if (!encodeJobsById.has(id)) { row.remove(); state.rows.delete(id); encodeRowNodes.delete(id); state.details.get(id)?.remove(); state.details.delete(id); state.errors.get(id)?.remove(); state.errors.delete(id); }
      }

      for (const job of allJobs) {
        let row = state.rows.get(job.id);
        if (!row) {
          row = document.createElement("tr");
          row.className = "tc-row tc-compact-row";
          row.dataset.jobId = job.id;
          row.innerHTML = `<td><input type="checkbox" class="job-chk"></td>
            <td class="tc-compact-file"><button type="button" class="job-chevron" data-row-action="details" title="Show media details" aria-label="Show details">›</button><div class="tc-compact-file-text"><span class="job-name truncate"></span><small class="tc-compact-path mono muted truncate"></small><span class="tc-compact-shared badge badge-warn hidden"></span></div></td>
            <td class="tc-compact-codec"></td><td class="tc-compact-res tabular-nums muted"></td><td class="tc-compact-duration tabular-nums muted"></td>
            <td class="tc-compact-size tabular-nums"></td><td class="tc-compact-bitrate tabular-nums muted"></td><td class="tc-compact-recipe muted"></td>
            <td class="tc-compact-status" data-status-cell></td><td class="tc-compact-actions"></td>`;
          row._compact = {
            checkbox: row.querySelector(".job-chk"), name: row.querySelector(".job-name"), path: row.querySelector(".tc-compact-path"),
            codec: row.querySelector(".tc-compact-codec"), res: row.querySelector(".tc-compact-res"), duration: row.querySelector(".tc-compact-duration"), size: row.querySelector(".tc-compact-size"), bitrate: row.querySelector(".tc-compact-bitrate"), recipe: row.querySelector(".tc-compact-recipe"), shared: row.querySelector(".tc-compact-shared"),
            status: row.querySelector("[data-status-cell]"), actions: row.querySelector(".tc-compact-actions"), details: row.querySelector(".job-chevron"),
          };
          state.rows.set(job.id, row);
          encodeRowNodes.set(job.id, row);
        }
        const refs = row._compact;
        const fileName = jobFileName(job), info = jobVideoInfo(job);
        const setText = (el, value) => { if (el && el.textContent !== value) el.textContent = value; };
        setText(refs.name, fileName);
        setText(refs.path, job.source_rel_path || job.source_path || "");
        if (refs.name.title !== (job.source_path || "")) refs.name.title = job.source_path || "";
        setText(refs.codec, info.codec);
        setText(refs.res, info.res);
        setText(refs.duration, info.dur > 0 ? fmtDuration(info.dur) : "—");
        setText(refs.size, fmtBytes(job.input_bytes));
        setText(refs.bitrate, info.mbps > 0 ? `${info.mbps} Mbps` : "—");
        const targetDesc = job.recipe.family === "remux" ? `Remux · ${job.recipe.container.toUpperCase()}` : `${job.recipe.codec.toUpperCase()} CRF ${job.recipe.crf} · ${job.recipe.container.toUpperCase()}`;
        setText(refs.recipe, targetDesc);
        const sharedName = sharedQueueName(job);
        setText(refs.shared, sharedName || ""); refs.shared.classList.toggle("hidden", !sharedName);
        const box = refs.checkbox;
        box.disabled = !isEncodeSelectableJob(job); box.checked = checkedJobIds.has(job.id);
        row.classList.toggle("tc-unchecked", isEncodeSelectableJob(job) && !box.checked);
        row.classList.toggle("selected", job.id === selectedJobId);
        refs.details.classList.toggle("open", expandedJobIds.has(job.id));
        refs.details.setAttribute("aria-expanded", String(expandedJobIds.has(job.id)));
        const statusCell = refs.status;
        const progress = snapshot.active_progress?.job_id === job.id ? snapshot.active_progress : null;
        const statusHtml = progress ? buildInlineProgressHtml(job, progress, false)
          : job.status === "completed" && job.output_bytes ? `<span class="badge badge-ok">Done ${fmtRatio(job.input_bytes, job.output_bytes)}</span>`
          : info.isPendingStats ? '<span class="badge">Computing stats…</span>'
          : ["ready", "queued"].includes(job.status) ? '<span class="badge badge-active">In Queue</span>'
          : job.status === "listed" || (job.status === "canceled" && job.status_reason === "Not selected") ? `<span class="badge ${box.checked ? "badge-active" : ""}">${box.checked ? "Selected" : "Ready"}</span>`
          : `<span class="badge ${statusBadgeClass(job.status)}">${escapeHtml(statusLabel(job.status))}</span>`;
        if (statusCell.innerHTML !== statusHtml) statusCell.innerHTML = statusHtml;
        const actions = refs.actions;
        const actionSpec = [];
        if (job.status === "encoding") actionSpec.push(["live", "Live"]);
        if (job.status === "completed") actionSpec.push(["show", "Show"]);
        if (["failed", "interrupted", "needs_attention"].includes(job.status) || (job.status === "canceled" && job.status_reason !== "Not selected")) actionSpec.push(["retry", "Retry"]);
        if (isEncodeSelectableJob(job) || ["ready", "queued", "needs_attention", "interrupted", "failed", "completed", "below_savings_target"].includes(job.status)) actionSpec.push(["remove", "×"]);
        const actionKey = actionSpec.map((item) => item[0]).join(",");
        if (actions.dataset.action !== actionKey) {
          actions.dataset.action = actionKey;
          actions.innerHTML = actionSpec.map(([action, label]) => `<button type="button" class="btn btn-ghost btn-sm" data-row-action="${action}" title="${action === "remove" ? (isQueuedJob(job) ? "Remove from Queue" : "Remove from tab") : label}">${label}</button>`).join("");
        }
        row.hidden = !visibleIds.has(job.id);
        if (job.status === "needs_attention" && job.error_message) {
          let errorRow = state.errors.get(job.id);
          if (!errorRow) {
            errorRow = document.createElement("tr"); errorRow.className = "tc-subrow tc-compact-error";
            state.errors.set(job.id, errorRow);
          }
          const canMkv = job.plan?.issues?.some((issue) => issue.can_use_mkv);
          const errorCell = errorRow.firstElementChild || errorRow.appendChild(document.createElement("td"));
          errorCell.colSpan = 10;
          errorCell.textContent = "";
          const label = document.createElement("strong"); label.textContent = job.error_message; label.className = "tc-compact-error-message"; errorCell.appendChild(label);
          const actionsEl = document.createElement("span"); actionsEl.className = "tc-compact-error-actions";
          const repair = document.createElement("button"); repair.className = "btn btn-sm btn-secondary"; repair.type = "button"; repair.dataset.rowAction = "repair"; repair.textContent = "Send to Repair"; actionsEl.appendChild(repair);
          if (canMkv) { const mkv = document.createElement("button"); mkv.className = "btn btn-sm btn-primary"; mkv.type = "button"; mkv.dataset.rowAction = "fix-mkv"; mkv.textContent = "Use MKV"; actionsEl.appendChild(mkv); }
          errorCell.appendChild(actionsEl); errorRow.hidden = !visibleIds.has(job.id); row.after(errorRow);
        } else { state.errors.get(job.id)?.remove(); state.errors.delete(job.id); }
        if (expandedJobIds.has(job.id)) {
          let detail = state.details.get(job.id);
          if (!detail) {
            detail = document.createElement("tr"); detail.className = "tc-subrow tc-compact-detail";
            detail.innerHTML = `<td colspan="10">${renderExpandedMediaHtml(job)}</td>`;
            state.details.set(job.id, detail);
            (state.errors.get(job.id) || row).after(detail);
          }
          detail.hidden = !visibleIds.has(job.id);
        } else { state.details.get(job.id)?.remove(); state.details.delete(job.id); }
      }
    }
    const orderChanged = state.order.length !== orderedJobs.length ||
      orderedJobs.some((job, index) => job.id !== state.order[index]);
    if (orderChanged) {
      const fragment = document.createDocumentFragment();
      const groupSize = 200;
      state.groups.forEach((group) => group.remove());
      state.groups = [];
      for (let index = 0; index < orderedJobs.length; index += groupSize) {
        const group = document.createElement("tbody");
        group.className = "tc-compact-group";
        for (const job of orderedJobs.slice(index, index + groupSize)) {
          group.appendChild(state.rows.get(job.id));
          const error = state.errors.get(job.id);
          if (error) group.appendChild(error);
          const detail = state.details.get(job.id);
          if (detail) group.appendChild(detail);
        }
        state.groups.push(group);
        fragment.appendChild(group);
      }
      state.table.appendChild(fragment);
      state.order = orderedJobs.map((job) => job.id);
    }
    const groupCounts = new Map();
    for (const job of visibleJobs) {
      const group = state.rows.get(job.id)?.parentElement;
      if (group) groupCounts.set(group, (groupCounts.get(group) || 0) + 1);
    }
    for (const group of state.groups) {
      const count = groupCounts.get(group) || 0;
      group.hidden = count === 0;
      if (String(count) !== group.dataset.visibleCount) {
        group.style.setProperty("--tc-estimated-group-height", `${count * 48}px`);
        group.dataset.visibleCount = String(count);
      }
    }
    state.sourceJobs = snapshot.jobs;
    state.orderedJobs = orderedJobs;
    state.sortKey = nextSort;
  }

  function syncEncodeRowSelection(job, checked) {
    const row = encodeRowNodes.get(job.id);
    if (!row) return;
    row.classList.toggle("tc-unchecked", !checked);
    const checkbox = row._compact?.checkbox || row.querySelector(".job-chk");
    if (checkbox) checkbox.checked = checked;
    const status = row._compact?.status || row.querySelector("[data-status-cell]");
    const showSelection = job.status === "listed" || (job.status === "canceled" && job.status_reason === "Not selected");
    if (status && showSelection && !jobVideoInfo(job).isPendingStats) {
      const label = checked ? "Selected" : "Ready";
      if (status.textContent !== label) {
        status.innerHTML = `<span class="badge${checked ? " badge-active" : ""}">${label}</span>`;
      }
    }
  }

  function syncEncodeSelectionUi(changedId) {
    let checkedCount = 0;
    let checkedBytes = 0;
    let selectableVisible = 0;
    let checkedVisible = 0;
    for (const job of renderedEncodeAllJobs) {
      if (checkedJobIds.has(job.id) && isEncodeSelectableJob(job)) {
        checkedCount++;
        checkedBytes += job.input_bytes || 0;
      }
    }
    for (const job of renderedEncodeJobs) {
      if (!isEncodeSelectableJob(job)) continue;
      selectableVisible++;
      const checked = checkedJobIds.has(job.id);
      if (checked) checkedVisible++;
      if (!changedId || job.id === changedId) syncEncodeRowSelection(job, checked);
    }
    const pill = $("lbl-encode-sel-pill");
    if (pill) {
      pill.textContent = `${checkedCount} selected (${fmtBytes(checkedBytes)})`;
      pill.classList.toggle("hidden", checkedCount === 0);
    }
    $("btn-desel-all")?.classList.toggle("hidden", checkedCount === 0);
    const master = $("tc-chk-master");
    if (master) {
      master.checked = selectableVisible > 0 && checkedVisible === selectableVisible;
      master.indeterminate = checkedVisible > 0 && checkedVisible < selectableVisible;
    }
  }

  function buildInlineProgressHtml(job, prog, detailed = true) {
    const dur = prog.duration_secs || 1;
    const pct = Math.min(100, (prog.out_time_secs / dur) * 100);
    const outSz = prog.bytes_written > 0 ? fmtBytes(prog.bytes_written) : "0 B";
    const ratio = prog.est_final_ratio && prog.est_final_ratio > 0 ? prog.est_final_ratio : null;
    const savedPct = ratio ? Math.round((1 - 1 / ratio) * 100) : null;
    const ratioStr = ratio ? `${ratio.toFixed(2)}:1 (${savedPct >= 0 ? `-${savedPct}%` : `+${Math.abs(savedPct)}%`})` : null;
    const spStr = prog.speed ? `${prog.speed.toFixed(2)}x` : null;
    const topParts = [`${pct.toFixed(1)}%`];
    if (spStr) topParts.push(spStr);
    topParts.push(outSz);
    if (ratioStr) topParts.push(ratioStr);
    topParts.push(`ETA ${prog.eta_secs ? fmtDuration(prog.eta_secs) : "—"}`);
    return `<div class="tabular-nums" style="min-width:${detailed ? 210 : 185}px;"><div style="font-size:11px;font-weight:600;color:var(--accent-text);">${topParts.join(" · ")}</div><div class="progress-track" style="height:5px;margin-top:3px;"><div class="progress-fill" style="width:${pct.toFixed(1)}%"></div></div></div>`;
  }

  function buildQueueCompressionCellHtml(job, prog) {
    const knownOut = knownJobOutputBytes(job);
    if (job.status === "completed" && knownOut > 0) {
      const ratio = job.input_bytes > 0 ? job.input_bytes / knownOut : null;
      const savedPct = ratio && ratio > 0 ? Math.round((1 - 1 / ratio) * 100) : null;
      return `
        <div class="tabular-nums">
          <div style="font-weight:600;color:var(--ok);">${escapeHtml(fmtRatio(job.input_bytes, knownOut))}${savedPct !== null ? ` <span class="muted" style="font-weight:500;">(${savedPct >= 0 ? `-${savedPct}%` : `+${Math.abs(savedPct)}%`})</span>` : ""}</div>
          <div class="mono muted" style="font-size:10.5px;">Out ${fmtBytes(knownOut)}</div>
        </div>
      `;
    }
    if (prog && prog.job_id === job.id) {
      const outSz = prog.bytes_written > 0 ? fmtBytes(prog.bytes_written) : "0 B";
      const ratio = prog.est_final_ratio && prog.est_final_ratio > 0 ? prog.est_final_ratio : null;
      const savedPct = ratio ? Math.round((1 - 1 / ratio) * 100) : null;
      const estFinal = ratio && job.input_bytes > 0 ? Math.round(job.input_bytes / ratio) : null;
      const etaStr = prog.eta_secs ? fmtDuration(prog.eta_secs) : "—";
      return `
        <div class="tabular-nums">
          <div style="font-weight:600;color:var(--accent-text);">${ratio ? `${ratio.toFixed(2)}:1 (${savedPct >= 0 ? `-${savedPct}%` : `+${Math.abs(savedPct)}%`})` : "Estimating…"}</div>
          <div class="mono muted" style="font-size:10.5px;">Now ${outSz}${estFinal ? ` → ~${fmtBytes(estFinal)}` : ""} · ETA ${etaStr}</div>
        </div>
      `;
    }
    if (knownOut > 0) {
      const ratio = job.input_bytes > 0 ? job.input_bytes / knownOut : null;
      const savedPct = ratio && ratio > 0 ? Math.round((1 - 1 / ratio) * 100) : null;
      const prefix = job.staged_path ? "Staged" : "Out";
      return `
        <div class="tabular-nums">
          <div style="font-weight:600;color:var(--warn, #f59e0b);">${escapeHtml(fmtRatio(job.input_bytes, knownOut))}${savedPct !== null ? ` <span class="muted" style="font-weight:500;">(${savedPct >= 0 ? `-${savedPct}%` : `+${Math.abs(savedPct)}%`})</span>` : ""}</div>
          <div class="mono muted" style="font-size:10.5px;">${prefix} ${fmtBytes(knownOut)}</div>
        </div>
      `;
    }
    if (["encoding", "verifying", "publishing"].includes(job.status)) {
      return `<span class="muted" style="font-size:11px;">Starting…</span>`;
    }
    return `<span class="muted">—</span>`;
  }

  function renderSingleMetricChartSvg(pts, opts) {
    const {
      getVal,
      emptyText,
      fmtTick,
      fmtDotTitle,
      refValue = 1.0,
      refLabel = "",
      gradId = "qpMetricGrad",
      strokeColor = "var(--accent-text, var(--accent, #3b82f6))",
      stopColor = "var(--accent, #3b82f6)",
      minScaleFloor = 0.25,
    } = opts;
    const valid = (pts || [])
      .map((p) => ({ t: p.elapsed_secs || 0, v: getVal(p) }))
      .filter((p) => typeof p.v === "number" && Number.isFinite(p.v) && p.v > 0);
    if (valid.length < 2) {
      return `<div class="muted" style="font-size:11px;padding:18px 0;text-align:center;">${escapeHtml(emptyText)}</div>`;
    }
    const minT = valid[0].t;
    const maxT = Math.max(minT + 1, valid[valid.length - 1].t);
    const rawMax = Math.max(...valid.map((p) => p.v));
    const maxV = Math.max(minScaleFloor, rawMax * 1.15);

    const xPct = (t) => ((t - minT) / (maxT - minT)) * 100;
    const yPct = (v) => 100 - (Math.min(v, maxV) / maxV) * 100;

    const polyCoords = valid.map((p) => `${xPct(p.t).toFixed(2)},${yPct(p.v).toFixed(2)}`);
    const linePath = `M ${polyCoords.join(" L ")}`;
    const areaPath = `${linePath} L ${xPct(valid[valid.length - 1].t).toFixed(2)},100 L ${xPct(valid[0].t).toFixed(2)},100 Z`;

    const last = valid[valid.length - 1];
    const peak = valid.reduce((a, b) => (b.v > a.v ? b : a), valid[0]);

    const refY = yPct(refValue);
    const showRef = Boolean(refLabel) && maxV >= refValue;
    const refLine = showRef
      ? `<line x1="0" y1="${refY.toFixed(2)}" x2="100" y2="${refY.toFixed(2)}" stroke="currentColor" stroke-opacity="0.32" stroke-width="1" stroke-dasharray="4 3" vector-effect="non-scaling-stroke" />`
      : "";
    const refTag = showRef
      ? `<span class="qp-ref-tag" style="top:${refY.toFixed(2)}%;">${escapeHtml(refLabel)}</span>`
      : "";

    const midT = (minT + maxT) * 0.5;
    return `
      <div class="qp-chart-layout">
        <div class="qp-y-axis">
          <span>${escapeHtml(fmtTick(maxV))}</span>
          <span>${escapeHtml(fmtTick(maxV * 0.5))}</span>
          <span>${escapeHtml(fmtTick(0))}</span>
        </div>
        <div class="qp-plot-col">
          <div class="qp-plot-area">
            <svg class="qp-speed-svg" viewBox="0 0 100 100" preserveAspectRatio="none" style="color:var(--text);">
              <defs>
                <linearGradient id="${escapeHtml(gradId)}" x1="0" y1="0" x2="0" y2="1">
                  <stop offset="0%" stop-color="${stopColor}" stop-opacity="0.30" />
                  <stop offset="100%" stop-color="${stopColor}" stop-opacity="0.02" />
                </linearGradient>
              </defs>
              <line x1="0" y1="0.5" x2="100" y2="0.5" stroke="currentColor" stroke-opacity="0.12" stroke-width="1" stroke-dasharray="3 3" vector-effect="non-scaling-stroke" />
              <line x1="0" y1="50" x2="100" y2="50" stroke="currentColor" stroke-opacity="0.12" stroke-width="1" stroke-dasharray="3 3" vector-effect="non-scaling-stroke" />
              <line x1="0" y1="99.5" x2="100" y2="99.5" stroke="currentColor" stroke-opacity="0.14" stroke-width="1" vector-effect="non-scaling-stroke" />
              ${refLine}
              <path d="${areaPath}" fill="url(#${escapeHtml(gradId)})" />
              <path d="${linePath}" fill="none" stroke="${strokeColor}" stroke-width="2" stroke-linejoin="round" stroke-linecap="round" vector-effect="non-scaling-stroke" />
            </svg>
            ${refTag}
            <span class="qp-dot-marker qp-dot-peak" style="left:${xPct(peak.t).toFixed(2)}%;top:${yPct(peak.v).toFixed(2)}%;" title="Peak ${escapeHtml(fmtDotTitle(peak.v))}"></span>
            <span class="qp-dot-marker qp-dot-cur" style="left:${xPct(last.t).toFixed(2)}%;top:${yPct(last.v).toFixed(2)}%;background:${strokeColor};" title="Current ${escapeHtml(fmtDotTitle(last.v))}"></span>
          </div>
          <div class="qp-x-axis">
            <span>${fmtDuration(minT)}</span>
            <span>${fmtDuration(midT)}</span>
            <span>${fmtDuration(maxT)}</span>
          </div>
        </div>
      </div>
    `;
  }

  function renderCompareSpeedRatioSvg(pts) {
    const valid = (pts || []).filter(
      (p) => p && typeof p.speed === "number" && p.speed > 0 && typeof p.est_final_ratio === "number" && p.est_final_ratio > 0
    );
    if (valid.length < 2) {
      return `<div class="muted" style="font-size:11px;padding:18px 0;text-align:center;">Collecting simultaneous Speed &amp; Ratio samples… comparison renders once 2+ ratio ticks arrive.</div>`;
    }
    const minT = valid[0].elapsed_secs || 0;
    const maxT = Math.max(minT + 1, valid[valid.length - 1].elapsed_secs || 0);
    const maxSp = Math.max(0.25, Math.max(...valid.map((p) => p.speed)) * 1.15);
    const maxR = Math.max(1.5, Math.max(...valid.map((p) => p.est_final_ratio)) * 1.15);

    const xPct = (t) => ((t - minT) / (maxT - minT)) * 100;
    const ySp = (v) => 100 - (Math.min(v, maxSp) / maxSp) * 100;
    const yRa = (v) => 100 - (Math.min(v, maxR) / maxR) * 100;

    const spPath = `M ${valid.map((p) => `${xPct(p.elapsed_secs).toFixed(2)},${ySp(p.speed).toFixed(2)}`).join(" L ")}`;
    const raPath = `M ${valid.map((p) => `${xPct(p.elapsed_secs).toFixed(2)},${yRa(p.est_final_ratio).toFixed(2)}`).join(" L ")}`;
    const last = valid[valid.length - 1];
    const midT = (minT + maxT) * 0.5;
    const fmtSp = (v) => `${v.toFixed(v >= 2 ? 1 : 2)}x`;
    const fmtRa = (v) => `${v.toFixed(2)}:1`;

    return `
      <div class="qp-chart-layout">
        <div class="qp-y-axis qp-y-speed">
          <span>${fmtSp(maxSp)}</span>
          <span>${fmtSp(maxSp * 0.5)}</span>
          <span>0x</span>
        </div>
        <div class="qp-plot-col">
          <div class="qp-plot-area">
            <svg class="qp-speed-svg" viewBox="0 0 100 100" preserveAspectRatio="none" style="color:var(--text);">
              <line x1="0" y1="0.5" x2="100" y2="0.5" stroke="currentColor" stroke-opacity="0.12" stroke-width="1" stroke-dasharray="3 3" vector-effect="non-scaling-stroke" />
              <line x1="0" y1="50" x2="100" y2="50" stroke="currentColor" stroke-opacity="0.12" stroke-width="1" stroke-dasharray="3 3" vector-effect="non-scaling-stroke" />
              <line x1="0" y1="99.5" x2="100" y2="99.5" stroke="currentColor" stroke-opacity="0.14" stroke-width="1" stroke-dasharray="3 3" vector-effect="non-scaling-stroke" />
              <path d="${spPath}" fill="none" stroke="var(--accent-text, #3b82f6)" stroke-width="2" stroke-linejoin="round" stroke-linecap="round" vector-effect="non-scaling-stroke" />
              <path d="${raPath}" fill="none" stroke="var(--ok, #10b981)" stroke-width="2" stroke-linejoin="round" stroke-linecap="round" stroke-dasharray="5 2.5" vector-effect="non-scaling-stroke" />
            </svg>
            <span class="qp-dot-marker qp-dot-cur" style="left:${xPct(last.elapsed_secs).toFixed(2)}%;top:${ySp(last.speed).toFixed(2)}%;background:var(--accent-text, #3b82f6);" title="Speed ${last.speed.toFixed(2)}x"></span>
            <span class="qp-dot-marker qp-dot-cur" style="left:${xPct(last.elapsed_secs).toFixed(2)}%;top:${yRa(last.est_final_ratio).toFixed(2)}%;background:var(--ok, #10b981);" title="Ratio ${last.est_final_ratio.toFixed(2)}:1"></span>
          </div>
          <div class="qp-x-axis">
            <span>${fmtDuration(minT)}</span>
            <span>${fmtDuration(midT)}</span>
            <span>${fmtDuration(maxT)}</span>
          </div>
        </div>
        <div class="qp-y-axis qp-y-ratio">
          <span>${fmtRa(maxR)}</span>
          <span>${fmtRa(maxR * 0.5)}</span>
          <span>0:1</span>
        </div>
      </div>
    `;
  }

  function renderCompressionDistributionHtml(activeJob, liveRatio) {
    const queueJobs = activeQueueJobs() || [];
    const buildEntries = (list) => {
      const items = [];
      for (const j of list) {
        if (activeJob && j.id === activeJob.id && liveRatio && liveRatio > 0) {
          items.push({
            id: j.id,
            name: jobFileName(j),
            codec: (j.recipe?.codec || "").toUpperCase(),
            bytesIn: j.input_bytes || 0,
            bytesOut: j.input_bytes ? Math.round(j.input_bytes / liveRatio) : 0,
            ratio: liveRatio,
            isLive: true,
          });
        } else if (j.status === "completed" && j.input_bytes > 0 && j.output_bytes > 0) {
          items.push({
            id: j.id,
            name: jobFileName(j),
            codec: (j.recipe?.codec || "").toUpperCase(),
            bytesIn: j.input_bytes,
            bytesOut: j.output_bytes,
            ratio: j.input_bytes / j.output_bytes,
            isLive: false,
          });
        }
      }
      return items;
    };

    let scopeLabel = "This Tab";
    let entries = buildEntries(queueJobs);
    if (entries.length < 2) {
      const wsEntries = buildEntries(snapshot?.jobs || []);
      if (wsEntries.length > entries.length) {
        entries = wsEntries;
        scopeLabel = "Workspace Files";
      }
    }
    entries.sort((a, b) => b.ratio - a.ratio);

    if (entries.length === 0) {
      return `
        <div class="qp-dist-section">
          <div class="qp-dist-head">
            <strong>Compression Ratio Distribution Across Files</strong>
            <span class="muted">No completed or estimated file ratios yet</span>
          </div>
        </div>`;
    }

    const avgRatio = entries.reduce((s, e) => s + e.ratio, 0) / entries.length;
    const minRatio = entries[entries.length - 1].ratio;
    const maxRatio = entries[0].ratio;
    const scaleMax = Math.max(1.5, maxRatio * 1.08);

    const buckets = [
      { label: "< 1.5:1", count: entries.filter((e) => e.ratio < 1.5).length },
      { label: "1.5 – 2.5:1", count: entries.filter((e) => e.ratio >= 1.5 && e.ratio < 2.5).length },
      { label: "2.5 – 4.0:1", count: entries.filter((e) => e.ratio >= 2.5 && e.ratio < 4.0).length },
      { label: "4.0:1+", count: entries.filter((e) => e.ratio >= 4.0).length },
    ];

    const bucketsHtml = buckets.map((b) => {
      const pct = (b.count / entries.length) * 100;
      return `
        <div class="qp-dist-bucket">
          <div class="qp-dist-bucket-top">
            <span>${b.label}</span>
            <strong class="tabular-nums">${b.count}</strong>
          </div>
          <div class="qp-dist-bucket-bar"><div class="qp-dist-bucket-fill" style="width:${pct.toFixed(1)}%"></div></div>
        </div>`;
    }).join("");

    const barsHtml = entries.map((e) => {
      const savedPct = Math.round((1 - 1 / e.ratio) * 100);
      const wPct = Math.min(100, (e.ratio / scaleMax) * 100);
      return `
        <div class="qp-dist-row ${e.isLive ? "is-live" : ""}" title="${escapeHtml(e.name)} · ${fmtBytes(e.bytesIn)} → ${fmtBytes(e.bytesOut)}">
          <div class="qp-dist-name truncate">
            ${e.isLive ? `<span class="qp-live-tag">LIVE</span>` : ""}
            <span>${escapeHtml(e.name)}</span>
          </div>
          <div class="qp-dist-bar-track">
            <div class="qp-dist-bar-fill ${e.isLive ? "is-live" : ""}" style="width:${wPct.toFixed(1)}%"></div>
          </div>
          <div class="qp-dist-val tabular-nums">${e.ratio.toFixed(2)}:1 <span class="muted">(${savedPct >= 0 ? `-${savedPct}%` : `+${Math.abs(savedPct)}%`})</span></div>
        </div>`;
    }).join("");

    return `
      <div class="qp-dist-section">
        <div class="qp-dist-head">
          <strong>Compression Ratio Distribution · ${escapeHtml(scopeLabel)}</strong>
          <span class="muted tabular-nums">${entries.length} file${entries.length === 1 ? "" : "s"} · Avg ${avgRatio.toFixed(2)}:1 · Range ${minRatio.toFixed(2)}–${maxRatio.toFixed(2)}:1</span>
        </div>
        <div class="qp-dist-buckets">${bucketsHtml}</div>
        <div class="qp-dist-list">${barsHtml}</div>
      </div>
    `;
  }

  function computeQueueTelemetryState(job, prog, history) {
    if (!job) return null;
    const p = prog && prog.job_id === job.id ? prog : null;
    const dur = p?.duration_secs || jobVideoInfo(job).dur || 0;
    const outTime = p?.out_time_secs || 0;
    const pct = dur > 0 ? Math.min(100, (outTime / dur) * 100) : 0;
    const bytesOut = p?.bytes_written || 0;
    const ratio = p?.est_final_ratio || null;
    const estFinalBytes = ratio && ratio > 0 ? Math.round(job.input_bytes / ratio) : null;
    const savedPct = ratio && ratio > 0 ? Math.round((1 - 1 / ratio) * 100) : null;
    const outMbps = outTime > 1 && bytesOut > 0 ? ((bytesOut * 8) / outTime / 1_000_000).toFixed(2) : null;

    const pts = (history || []).filter((x) => typeof x.speed === "number" && x.speed > 0);
    const curSpeed = p?.speed ?? (pts.length ? pts[pts.length - 1].speed : null);
    const avgSpeed = pts.length ? pts.reduce((s, x) => s + x.speed, 0) / pts.length : curSpeed;
    const peakSpeed = pts.length ? Math.max(...pts.map((x) => x.speed)) : curSpeed;

    const ratioPts = pts.filter((x) => typeof x.est_final_ratio === "number" && x.est_final_ratio > 0);
    const curRatio = ratio ?? (ratioPts.length ? ratioPts[ratioPts.length - 1].est_final_ratio : null);
    const avgRatio = ratioPts.length ? ratioPts.reduce((s, x) => s + x.est_final_ratio, 0) / ratioPts.length : curRatio;
    const peakRatio = ratioPts.length ? Math.max(...ratioPts.map((x) => x.est_final_ratio)) : curRatio;

    const ratioMain = ratio ? `${ratio.toFixed(2)}:1` : "Estimating…";
    const ratioSub = ratio
      ? `${savedPct}% smaller · Est. ${fmtBytes(estFinalBytes)}${dur > 0 && outTime / dur < 0.10 ? " (early)" : ""}`
      : (outTime > 0 ? "Waiting for ≥2s output data" : `Source: ${fmtBytes(job.input_bytes)}`);

    const outMain = bytesOut > 0 ? fmtBytes(bytesOut) : "0 B";
    const outSub = `of ${fmtBytes(job.input_bytes)}${outMbps ? ` · ~${outMbps} Mbps out` : ""}`;

    const speedMain = curSpeed ? `${curSpeed.toFixed(2)}x` : "—";
    const speedSubParts = [];
    if (p?.fps) speedSubParts.push(`${p.fps.toFixed(1)} fps`);
    if (avgSpeed) speedSubParts.push(`Avg ${avgSpeed.toFixed(2)}x`);
    if (peakSpeed) speedSubParts.push(`Peak ${peakSpeed.toFixed(2)}x`);
    const speedSub = speedSubParts.length ? speedSubParts.join(" · ") : "Measuring speed…";

    const progMain = `${pct.toFixed(1)}%`;
    const progSub = `${fmtDuration(outTime)} / ${dur > 0 ? fmtDuration(dur) : "—"} · ETA ${p?.eta_secs ? fmtDuration(p.eta_secs) : "—"}`;
    const elapsedText = `Elapsed ${p ? fmtDuration(p.elapsed_secs) : "—"}`;

    let chartTitle = "Encode Speed Over Time (realtime multiplier)";
    let chartLegend = `● Current ${curSpeed ? curSpeed.toFixed(2) + "x" : "—"} · Peak ${peakSpeed ? peakSpeed.toFixed(2) + "x" : "—"} · Avg ${avgSpeed ? avgSpeed.toFixed(2) + "x" : "—"}`;
    let chartBody = "";

    if (telemetryChartMetric === "ratio") {
      chartTitle = "Compression Ratio Over Time & File Distribution";
      chartLegend = `● Current ${curRatio ? curRatio.toFixed(2) + ":1" : "—"} · Peak ${peakRatio ? peakRatio.toFixed(2) + ":1" : "—"} · Avg ${avgRatio ? avgRatio.toFixed(2) + ":1" : "—"}`;
      chartBody = renderSingleMetricChartSvg(pts, {
        getVal: (x) => x.est_final_ratio,
        emptyText: "Collecting compression ratio samples… curve renders once 2+ progress ticks arrive.",
        fmtTick: (v) => `${v.toFixed(2)}:1`,
        fmtDotTitle: (v) => `${v.toFixed(2)}:1`,
        refValue: 1.0,
        refLabel: "1.00:1 same size",
        gradId: "qpRatioGrad",
        strokeColor: "var(--ok, #10b981)",
        stopColor: "var(--ok, #10b981)",
        minScaleFloor: 1.5,
      }) + renderCompressionDistributionHtml(job, curRatio);
    } else if (telemetryChartMetric === "compare") {
      chartTitle = "Encode Speed vs. Compression Ratio Over Time";
      chartLegend = `<span style="color:var(--accent-text, #3b82f6);">━ Speed ${curSpeed ? curSpeed.toFixed(2) + "x" : "—"}</span> · <span style="color:var(--ok, #10b981);">┅ Ratio ${curRatio ? curRatio.toFixed(2) + ":1" : "—"}</span>`;
      chartBody = renderCompareSpeedRatioSvg(pts);
    } else {
      chartBody = renderSingleMetricChartSvg(pts, {
        getVal: (x) => x.speed,
        emptyText: "Collecting live speed samples… diagram renders once 2+ progress ticks arrive.",
        fmtTick: (v) => `${v.toFixed(v >= 2 ? 1 : 2)}x`,
        fmtDotTitle: (v) => `${v.toFixed(2)}x`,
        refValue: 1.0,
        refLabel: "1.0x realtime",
        gradId: "qpSpeedGrad",
        strokeColor: "var(--accent-text, var(--accent, #3b82f6))",
        stopColor: "var(--accent, #3b82f6)",
        minScaleFloor: 0.25,
      });
    }

    return {
      pct,
      elapsedText,
      ratioMain,
      ratioSub,
      outMain,
      outSub,
      speedMain,
      speedSub,
      progMain,
      progSub,
      chartTitle,
      chartLegend,
      chartBody,
    };
  }

  function buildQueueTelemetryShellHtml(job, state) {
    if (!job) return "";
    const s = state || {
      pct: 0,
      elapsedText: "Elapsed —",
      ratioMain: "Estimating…",
      ratioSub: "",
      outMain: "0 B",
      outSub: "",
      speedMain: "—",
      speedSub: "Measuring speed…",
      progMain: "0.0%",
      progSub: "—",
      chartTitle: "",
      chartLegend: "",
      chartBody: "",
    };
    return `
      <div class="qp-telemetry-card" data-tel-job-id="${escapeHtml(job.id)}">
        <div class="qp-tel-head">
          <div class="inline-row" style="gap:8px;min-width:0;flex-wrap:wrap;">
            <span class="badge badge-active" data-tel-status>${escapeHtml(statusLabel(job.status))}</span>
            <strong class="truncate" style="font-size:13px;" title="${escapeHtml(job.source_path)}">${escapeHtml(jobFileName(job))}</strong>
            <span class="muted tabular-nums" style="font-size:11.5px;" data-tel-elapsed>${escapeHtml(s.elapsedText)}</span>
          </div>
          <div class="progress-track" style="width:200px;height:6px;max-width:100%;">
            <div class="progress-fill" data-tel-head-fill style="width:${s.pct.toFixed(1)}%"></div>
          </div>
        </div>

        <div class="qp-tel-grid">
          <button type="button" class="qp-tel-kpi qp-tel-kpi-btn ${telemetryChartMetric === "ratio" ? "is-active" : ""}" data-tel-metric="ratio" title="Click to view Compression Ratio Over Time & File Distribution">
            <div class="qp-tel-label">Est. Compression Ratio <span class="qp-tel-click-hint">Chart</span></div>
            <div class="qp-tel-value" data-tel-ratio-main>${escapeHtml(s.ratioMain)}</div>
            <div class="qp-tel-sub" data-tel-ratio-sub title="${escapeHtml(s.ratioSub)}">${escapeHtml(s.ratioSub)}</div>
          </button>
          <div class="qp-tel-kpi">
            <div class="qp-tel-label">Current Output Size</div>
            <div class="qp-tel-value" data-tel-out-main>${escapeHtml(s.outMain)}</div>
            <div class="qp-tel-sub" data-tel-out-sub title="${escapeHtml(s.outSub)}">${escapeHtml(s.outSub)}</div>
          </div>
          <button type="button" class="qp-tel-kpi qp-tel-kpi-btn ${telemetryChartMetric === "speed" ? "is-active" : ""}" data-tel-metric="speed" title="Click to view Encode Speed Over Time">
            <div class="qp-tel-label">Encode Speed <span class="qp-tel-click-hint">Chart</span></div>
            <div class="qp-tel-value" data-tel-speed-main>${escapeHtml(s.speedMain)}</div>
            <div class="qp-tel-sub" data-tel-speed-sub>${escapeHtml(s.speedSub)}</div>
          </button>
          <div class="qp-tel-kpi">
            <div class="qp-tel-label">Progress &amp; ETA</div>
            <div class="qp-tel-value" data-tel-prog-main>${escapeHtml(s.progMain)}</div>
            <div class="qp-tel-sub" data-tel-prog-sub>${escapeHtml(s.progSub)}</div>
          </div>
        </div>

        <div class="qp-chart-box">
          <div class="qp-chart-head">
            <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
              <strong data-tel-chart-title>${escapeHtml(s.chartTitle)}</strong>
              <div class="qp-metric-seg" role="group" aria-label="Telemetry chart metric">
                <button type="button" class="qp-metric-btn ${telemetryChartMetric === "speed" ? "active" : ""}" data-tel-metric="speed">Speed</button>
                <button type="button" class="qp-metric-btn ${telemetryChartMetric === "ratio" ? "active" : ""}" data-tel-metric="ratio">Ratio + Files</button>
                <button type="button" class="qp-metric-btn ${telemetryChartMetric === "compare" ? "active" : ""}" data-tel-metric="compare">Speed vs Ratio</button>
              </div>
            </div>
            <span class="muted tabular-nums" data-tel-chart-legend>${s.chartLegend}</span>
          </div>
          <div data-tel-chart-body>${s.chartBody}</div>
        </div>
      </div>
    `;
  }

  function buildQueueTelemetryHtml(job, prog, history) {
    const s = computeQueueTelemetryState(job, prog, history);
    return s ? buildQueueTelemetryShellHtml(job, s) : "";
  }

  // Keep interactive buttons/KPI cards mounted during live progress ticks so clicks never get dropped mid-flight.
  function patchQueueTelemetryCard(wrap, job, prog, history) {
    if (!wrap || !job) return;
    const s = computeQueueTelemetryState(job, prog, history);
    if (!s) return;
    wrap.classList.remove("hidden");

    const card = wrap.firstElementChild;
    if (!card || card.getAttribute("data-tel-job-id") !== job.id) {
      wrap.innerHTML = buildQueueTelemetryShellHtml(job, s);
      return;
    }

    const setText = (sel, text) => {
      const n = card.querySelector(sel);
      if (n && n.textContent !== text) n.textContent = text;
    };
    setText("[data-tel-status]", statusLabel(job.status));
    setText("[data-tel-elapsed]", s.elapsedText);
    const fill = card.querySelector("[data-tel-head-fill]");
    if (fill) fill.style.width = `${s.pct.toFixed(1)}%`;

    setText("[data-tel-ratio-main]", s.ratioMain);
    const ratioSubEl = card.querySelector("[data-tel-ratio-sub]");
    if (ratioSubEl) {
      if (ratioSubEl.textContent !== s.ratioSub) ratioSubEl.textContent = s.ratioSub;
      if (ratioSubEl.title !== s.ratioSub) ratioSubEl.title = s.ratioSub;
    }
    setText("[data-tel-out-main]", s.outMain);
    const outSubEl = card.querySelector("[data-tel-out-sub]");
    if (outSubEl) {
      if (outSubEl.textContent !== s.outSub) outSubEl.textContent = s.outSub;
      if (outSubEl.title !== s.outSub) outSubEl.title = s.outSub;
    }
    setText("[data-tel-speed-main]", s.speedMain);
    setText("[data-tel-speed-sub]", s.speedSub);
    setText("[data-tel-prog-main]", s.progMain);
    setText("[data-tel-prog-sub]", s.progSub);

    card.querySelectorAll(".qp-tel-kpi-btn[data-tel-metric]").forEach((btn) => {
      btn.classList.toggle("is-active", btn.getAttribute("data-tel-metric") === telemetryChartMetric);
    });
    card.querySelectorAll(".qp-metric-btn[data-tel-metric]").forEach((btn) => {
      btn.classList.toggle("active", btn.getAttribute("data-tel-metric") === telemetryChartMetric);
    });

    setText("[data-tel-chart-title]", s.chartTitle);
    const legendEl = card.querySelector("[data-tel-chart-legend]");
    if (legendEl && legendEl.innerHTML !== s.chartLegend) {
      legendEl.innerHTML = s.chartLegend;
    }

    const bodyEl = card.querySelector("[data-tel-chart-body]");
    if (bodyEl && bodyEl.innerHTML !== s.chartBody) {
      const prevDistScroll = bodyEl.querySelector(".qp-dist-list")?.scrollTop || 0;
      bodyEl.innerHTML = s.chartBody;
      if (prevDistScroll > 0) {
        const nextDist = bodyEl.querySelector(".qp-dist-list");
        if (nextDist) nextDist.scrollTop = prevDistScroll;
      }
    }
  }

  function updateQueueTelemetryDom(prog) {
    const wrap = $("qp-telemetry-wrap");
    if (!wrap || !prog?.job_id) return;
    const job = queueJobsById.get(prog.job_id) || (snapshot?.jobs || []).find((x) => x.id === prog.job_id);
    if (!job || !["encoding", "verifying", "publishing"].includes(job.status)) return;
    patchQueueTelemetryCard(wrap, job, prog, liveSpeedHistory);
  }

  function updateEncodeProgressDom(progress) {
    if (!progress?.job_id) return;
    const aq = activeQueue();
    if (aq && progress.queue_id === aq.id) {
      updateDualProgressBarsDom(aq, activeQueueJobs(), progress);
    }
    const row = encodeRowNodes.get(progress.job_id);
    if (!row) return;
    const job = encodeJobsById.get(progress.job_id);
    if (!job || job.status !== "encoding") return;
    const cell = row.querySelector("[data-status-cell]");
    if (!cell) return;
    cell.innerHTML = buildInlineProgressHtml(job, progress, false);
  }

  function updateQueuePageProgressDom(progress) {
    const aq = activeQueue();
    if (aq && progress?.queue_id === aq.id) {
      updateDualProgressBarsDom(aq, activeQueueJobs(), progress);
    }
    updateQueueTelemetryDom(progress);
    if (!progress?.job_id) return;
    const row = queuePageNodes.get(progress.job_id);
    if (!row) return;
    const job = queueJobsById.get(progress.job_id);
    if (!job || job.status !== "encoding") return;
    const cell = row.querySelector("[data-q-status-cell]");
    if (cell) cell.innerHTML = buildInlineProgressHtml(job, progress, true);
    const ratioCell = row.querySelector("[data-q-ratio-cell]");
    if (ratioCell) ratioCell.innerHTML = buildQueueCompressionCellHtml(job, progress);
  }

  function openEnqueueConsentModal(q, resp, jobIds) {
    openModal(
      "Confirm Batch Source Cleanup",
      `<p><strong>Automatic Trash is enabled for "${escapeHtml(q.name)}".</strong> Move ${resp.consent_jobs.length} verified originals (${fmtBytes(resp.consent_total_bytes)}) to OS Trash after full decode verification?</p>`,
      [
        {
          label: "Cancel",
          cls: "btn btn-ghost",
          onClick: closeModal,
        },
        {
          label: "Keep originals (recommended)",
          cls: "btn btn-primary",
          onClick: async () => {
            await invoke("update_queue_settings", {
              queueId: q.id,
              patch: { ...q, cleanup_policy: "keep_originals" },
            });
            closeModal();
            await invoke("enqueue_jobs", { queueId: q.id, jobIds, startNow: true, consentConfirmed: false });
            jobIds.forEach((id) => checkedJobIds.delete(id));
            showToast(`Added ${jobIds.length} video${jobIds.length === 1 ? "" : "s"} to the Encode Queue — processing started.`, "success");
          },
        },
        {
          label: `Trash ${resp.consent_jobs.length} verified originals`,
          cls: "btn btn-danger",
          onClick: async () => {
            closeModal();
            await invoke("enqueue_jobs", { queueId: q.id, jobIds, startNow: true, consentConfirmed: true });
            jobIds.forEach((id) => checkedJobIds.delete(id));
            showToast(`Added ${jobIds.length} video${jobIds.length === 1 ? "" : "s"} to the Encode Queue — processing started.`, "success");
          },
        },
      ]
    );
  }

  function openResumeQueueConsentModal(resp) {
    openModal(
      "Confirm Automatic Cleanup to Resume Queue",
      `<p><strong>Trash after verification is enabled</strong> on ${resp.consent_jobs.length} queued file(s) (${fmtBytes(resp.consent_total_bytes)}).</p>`,
      [
        {
          label: "Cancel",
          cls: "btn btn-ghost",
          onClick: closeModal,
        },
        {
          label: "Confirm & Resume Queue",
          cls: "btn btn-danger",
          onClick: async () => {
            closeModal();
            await invoke("start_all_ready_queues", { consentConfirmed: true });
          },
        },
      ]
    );
  }

  function renderTabQueueView(q, tabJobs) {
    const el = $("tab-encode-queue-view");
    if (!el || !q || !snapshot) return;
    persistActiveTabFiltersIfChanged(q);

    const allQueued = (tabJobs || [])
      .filter(isQueuedJob)
      .sort((a, b) => (a.position || 0) - (b.position || 0));

    const activeList = allQueued.filter((j) =>
      ["ready", "queued", "probing", "encoding", "verifying", "publishing"].includes(j.status)
    );
    const completedList = allQueued.filter((j) => j.status === "completed");
    const failedList = allQueued.filter((j) =>
      ["failed", "interrupted", "below_savings_target", "needs_attention", "canceled"].includes(j.status)
    );

    const visible = queuePageFilter === "active"
      ? activeList
      : queuePageFilter === "completed"
        ? completedList
        : queuePageFilter === "failed"
          ? failedList
          : allQueued;

    const removableVisible = visible.filter((j) =>
      !["probing", "encoding", "verifying", "publishing"].includes(j.status)
    );
    const checkedRemovable = allQueued.filter((j) =>
      queueCheckedIds.has(j.id) && !["probing", "encoding", "verifying", "publishing"].includes(j.status)
    );
    const allChecked = removableVisible.length > 0 && removableVisible.every((j) => queueCheckedIds.has(j.id));
    const someChecked = removableVisible.some((j) => queueCheckedIds.has(j.id)) && !allChecked;

    const isEncodingNow = allQueued.find((j) => ["encoding", "verifying", "publishing"].includes(j.status));
    const hasPausedWaiting = Boolean(q.is_paused) && allQueued.some((j) =>
      ["ready", "queued", "interrupted"].includes(j.status)
    );
    const retryableIds = allQueued.filter((j) => ["failed", "interrupted", "canceled", "needs_attention"].includes(j.status) && !isPublishRecoverableJob(j)).map((j) => j.id);
    const allRecoverable = allQueued.filter(isPublishRecoverableJob);
    const checkedRecoverable = checkedRemovable.filter(isPublishRecoverableJob);
    const checkedErrKeys = new Set(checkedRemovable.filter((j) => j.error_message).map(errorGroupKey));
    const sameIssueExpandable = checkedErrKeys.size > 0
      ? allQueued.filter((j) => j.error_message && checkedErrKeys.has(errorGroupKey(j)) && !queueCheckedIds.has(j.id) && !["probing", "encoding", "verifying", "publishing"].includes(j.status))
      : [];
    const finishedIds = allQueued.filter((j) => ["completed", "below_savings_target", "canceled"].includes(j.status)).map((j) => j.id);
    const activeProg = snapshot.active_progress && snapshot.active_progress.queue_id === q.id
      ? snapshot.active_progress
      : null;

    el.innerHTML = `
      <div class="queue-page-header">
        <div>
          <div class="inline-row" style="gap:10px;flex-wrap:wrap;">
            <h2 style="margin:0;font-size:16px;">${escapeHtml(q.name)} · Queue</h2>
            <span class="counts-pill tabular-nums">${activeList.length} active/waiting · ${completedList.length} completed${failedList.length ? ` · ${failedList.length} failed` : ""}</span>
          </div>
          <div class="muted" style="font-size:12px;margin-top:3px;">Showing queued &amp; active jobs for this tab. Removing an item takes it off the Queue while keeping it in this tab's Video List.</div>
        </div>
        <div class="inline-row" style="gap:6px;flex-wrap:wrap;">
          <button type="button" id="qp-back-videos" class="btn btn-sm btn-secondary">← Back to Video List</button>
          ${isEncodingNow ? `<button type="button" id="qp-live" class="btn btn-sm btn-secondary"><span class="dot pulse"></span> Live Preview</button>` : ""}
          ${isEncodingNow ? `<button type="button" id="qp-pause" class="btn btn-sm btn-warn-outline">Pause After File</button>` : ""}
          ${isEncodingNow ? `<button type="button" id="qp-cancel" class="btn btn-sm btn-danger-outline">Cancel Current</button>` : ""}
          ${(!isEncodingNow && hasPausedWaiting) ? `<button type="button" id="qp-resume" class="btn btn-sm btn-primary">Resume Queue</button>` : ""}
          ${sameIssueExpandable.length > 0 ? `<button type="button" id="qp-sel-same-err" class="btn btn-sm btn-secondary">Select +${sameIssueExpandable.length} Same Error</button>` : ""}
          ${checkedRecoverable.length > 0
            ? `<button type="button" id="qp-batch-resolve" class="btn btn-sm btn-primary">Batch Resolve (${checkedRecoverable.length})…</button>`
            : (allRecoverable.length > 1 ? `<button type="button" id="qp-resolve-all" class="btn btn-sm btn-primary">Resolve All (${allRecoverable.length})…</button>` : "")}
          ${retryableIds.length > 0 ? `<button type="button" id="qp-retry-all" class="btn btn-sm btn-secondary">Retry Failed (${retryableIds.length})</button>` : ""}
          ${checkedRemovable.length > 0 ? `<button type="button" id="qp-remove-checked" class="btn btn-sm btn-danger-outline">Remove ${checkedRemovable.length} from Queue</button>` : ""}
          ${finishedIds.length > 0 ? `<button type="button" id="qp-clear-finished" class="btn btn-sm btn-ghost">Clear Finished (${finishedIds.length})</button>` : ""}
        </div>
      </div>

      <div class="queue-page-subbar">
        <div class="inline-row" style="gap:6px;flex-wrap:wrap;">
          <button type="button" class="pill-filter-btn ${queuePageFilter === "all" ? "active" : ""}" data-qp-flt="all">All (${allQueued.length})</button>
          <button type="button" class="pill-filter-btn ${queuePageFilter === "active" ? "active" : ""}" data-qp-flt="active">Queued &amp; Active (${activeList.length})</button>
          <button type="button" class="pill-filter-btn ${queuePageFilter === "completed" ? "active" : ""}" data-qp-flt="completed">Completed (${completedList.length})</button>
          <button type="button" class="pill-filter-btn ${queuePageFilter === "failed" ? "active" : ""}" data-qp-flt="failed">Failed / Interrupted (${failedList.length})</button>
        </div>
        <label class="inline-row muted" style="font-size:12px;gap:6px;" title="OS CPU scheduling priority for this queue's FFmpeg encodes">
          <span>CPU Priority:</span>
          <select id="qp-sel-priority" class="compact-sel">
            <option value="background" ${q.priority === "background" ? "selected" : ""}>Background (Low)</option>
            <option value="below_normal" ${q.priority === "below_normal" ? "selected" : ""}>Quiet / Below Normal</option>
            <option value="normal" ${q.priority === "normal" ? "selected" : ""}>Normal (Full Speed)</option>
          </select>
        </label>
      </div>

      ${buildDualProgressCardHtml(q, tabJobs, activeProg, { inQueuePage: true })}

      ${isEncodingNow ? `<div id="qp-telemetry-wrap">${buildQueueTelemetryHtml(isEncodingNow, activeProg, liveSpeedHistory)}</div>` : `<div id="qp-telemetry-wrap" class="hidden"></div>`}

      ${visible.length === 0 ? `
        <div class="queue-empty-box">
          <strong>${allQueued.length === 0 ? "This tab's Queue is empty" : "No queued items match this filter"}</strong>
          <p class="muted" style="font-size:12px;margin:6px 0 12px;">${allQueued.length === 0 ? "Select videos in this tab's Video List and click \"Add to Queue\" — they enter here and begin processing right away." : "Switch filter pills above to inspect other queued items."}</p>
          ${allQueued.length === 0 ? `<button type="button" id="qp-empty-back" class="btn btn-sm btn-primary">Browse Videos in This Tab</button>` : ""}
        </div>
      ` : `<div id="qp-table-wrap" class="transcode-table-wrap"></div>`}
    `;

    if (!el.dataset.telBound) {
      el.dataset.telBound = "1";
      el.addEventListener("click", (ev) => {
        const btn = ev.target.closest("[data-tel-metric]");
        if (!btn) return;
        const nextMetric = btn.getAttribute("data-tel-metric");
        if (!nextMetric || !["speed", "ratio", "compare"].includes(nextMetric)) return;
        telemetryChartMetric = nextMetric;
        const aq = activeQueue();
        const aProg = snapshot?.active_progress && aq && snapshot.active_progress.queue_id === aq.id
          ? snapshot.active_progress
          : null;
        const aJob = aProg
          ? (queueJobsById.get(aProg.job_id) || (snapshot?.jobs || []).find((x) => x.id === aProg.job_id))
          : (snapshot?.jobs || []).find((x) => aq && x.queue_id === aq.id && ["encoding", "verifying", "publishing"].includes(x.status));
        if (aJob) {
          const wrap = $("qp-telemetry-wrap");
          if (wrap) patchQueueTelemetryCard(wrap, aJob, aProg, liveSpeedHistory);
        }
      });
    }

    wireDualProgressCardActions(el, q, tabJobs, activeProg);

    el.querySelector("#qp-back-videos")?.addEventListener("click", () => {
      setActiveEncodeSubView(q, "list");
      renderWorkspace();
      renderActionBar();
    });
    el.querySelector("#qp-empty-back")?.addEventListener("click", () => {
      setActiveEncodeSubView(q, "list");
      renderWorkspace();
      renderActionBar();
    });
    el.querySelectorAll("[data-qp-flt]").forEach((b) => {
      b.onclick = () => { queuePageFilter = b.getAttribute("data-qp-flt"); renderTabQueueView(q, tabJobs); };
    });
    el.querySelector("#qp-sel-priority")?.addEventListener("change", async (e) => {
      const nextPrio = e.target.value;
      await patchActiveQueueSettings((p) => { p.priority = nextPrio; });
      const labels = { background: "Background (Low)", below_normal: "Quiet / Below Normal", normal: "Normal (Full Speed)" };
      showToast(`Queue CPU priority set to ${labels[nextPrio] || nextPrio}.`, "info");
    });
    el.querySelector("#qp-resume")?.addEventListener("click", async () => {
      try {
        const resp = await invoke("start_queue", { queueId: q.id, consentConfirmed: null });
        if (resp && resp.requires_cleanup_consent) openResumeQueueConsentModal(resp);
      } catch (err) {
        showToast(String(err), "warn");
      }
    });
    el.querySelector("#qp-pause")?.addEventListener("click", () => {
      if (isEncodingNow) invoke("pause_after_current", { queueId: isEncodingNow.queue_id });
    });
    el.querySelector("#qp-cancel")?.addEventListener("click", () => invoke("cancel_current_file", { jobId: null }));
    el.querySelector("#qp-live")?.addEventListener("click", () => {
      if (isEncodingNow) openLivePreviewModal(isEncodingNow.id);
    });
    el.querySelector("#qp-sel-same-err")?.addEventListener("click", () => {
      sameIssueExpandable.forEach((x) => queueCheckedIds.add(x.id));
      renderTabQueueView(q, tabJobs);
      renderSidebar();
    });
    el.querySelector("#qp-batch-resolve")?.addEventListener("click", () => {
      openBatchResolveModal(checkedRecoverable.map((x) => x.id));
    });
    el.querySelector("#qp-resolve-all")?.addEventListener("click", () => {
      openBatchResolveModal(allRecoverable.map((x) => x.id));
    });
    el.querySelector("#qp-retry-all")?.addEventListener("click", () => {
      if (retryableIds.length > 0) invoke("retry_jobs", { jobIds: retryableIds });
    });
    el.querySelector("#qp-remove-checked")?.addEventListener("click", async () => {
      const ids = checkedRemovable.map((j) => j.id);
      if (!ids.length) return;
      await invoke("dequeue_jobs", { jobIds: ids });
      ids.forEach((id) => queueCheckedIds.delete(id));
      showToast(`Removed ${ids.length} item(s) from Queue (still in Video List).`, "info");
    });
    el.querySelector("#qp-clear-finished")?.addEventListener("click", async () => {
      if (!finishedIds.length) return;
      await invoke("dequeue_jobs", { jobIds: finishedIds });
      finishedIds.forEach((id) => queueCheckedIds.delete(id));
      showToast(`Cleared ${finishedIds.length} finished item(s) from Queue.`, "info");
    });

    const wrap = el.querySelector("#qp-table-wrap");
    if (!wrap) return;

    const tbl = document.createElement("table");
    tbl.className = "transcode-table tc-fixed";
    tbl.innerHTML = `
      <thead>
        <tr>
          <th style="width:34px;"><input type="checkbox" id="qp-chk-master" ${allChecked ? "checked" : ""} ${removableVisible.length === 0 ? "disabled" : ""} /></th>
          <th class="col-th" style="width:76px;">#<span class="col-resize-handle" data-resize-col="rank" title="Drag to resize · Double-click to reset"></span></th>
          <th class="col-th">Video &amp; Tab<span class="col-resize-handle" data-resize-col="video" title="Drag to resize · Double-click to reset"></span></th>
          <th class="col-th">Target Recipe<span class="col-resize-handle" data-resize-col="recipe" title="Drag to resize · Double-click to reset"></span></th>
          <th class="col-th" style="text-align:right;">Source<span class="col-resize-handle" data-resize-col="source" title="Drag to resize · Double-click to reset"></span></th>
          <th class="col-th">Compression &amp; Output<span class="col-resize-handle" data-resize-col="compression" title="Drag to resize · Double-click to reset"></span></th>
          <th class="col-th">Queue Status<span class="col-resize-handle" data-resize-col="status" title="Drag to resize · Double-click to reset"></span></th>
          <th class="col-th" style="text-align:right;">Actions<span class="col-resize-handle" data-resize-col="actions" title="Drag to resize · Double-click to reset"></span></th>
        </tr>
      </thead>
      <tbody></tbody>
    `;
    const tbody = tbl.querySelector("tbody");
    const masterChk = tbl.querySelector("#qp-chk-master");
    if (masterChk) masterChk.indeterminate = someChecked;
    masterChk?.addEventListener("change", (e) => {
      if (e.target.checked) removableVisible.forEach((j) => queueCheckedIds.add(j.id));
      else removableVisible.forEach((j) => queueCheckedIds.delete(j.id));
      renderTabQueueView(q, tabJobs);
      renderSidebar();
    });

    queuePageNodes = new Map();
    queueJobsById = new Map(visible.map((j) => [j.id, j]));

    visible.forEach((j, idx) => {
      const qObj = q;
      const info = jobVideoInfo(j);
      const isBusy = ["probing", "encoding", "verifying", "publishing"].includes(j.status);
      const prog = activeProg && activeProg.job_id === j.id ? activeProg : null;
      const targetDesc = j.recipe.family === "remux"
        ? `Remux · ${j.recipe.container.toUpperCase()}`
        : `${j.recipe.codec.toUpperCase()} CRF ${j.recipe.crf} · ${j.recipe.container.toUpperCase()}`;

      let stHtml = "";
      if (j.status === "completed" && j.output_bytes) {
        stHtml = `<span class="badge badge-ok">Done ${fmtRatio(j.input_bytes, j.output_bytes)} · ${fmtBytes(j.output_bytes)}</span>`;
      } else if (prog) {
        stHtml = buildInlineProgressHtml(j, prog, true);
      } else if (["encoding", "verifying", "publishing", "probing"].includes(j.status)) {
        stHtml = `<span class="badge badge-active">${escapeHtml(statusLabel(j.status))}</span>`;
      } else if (["ready", "queued"].includes(j.status)) {
        stHtml = qObj?.is_paused
          ? `<span class="badge">Paused</span>`
          : `<span class="badge badge-active">Queued</span>`;
      } else {
        stHtml = `<span class="badge ${statusBadgeClass(j.status)}">${escapeHtml(statusLabel(j.status))}</span>`;
      }

      const sameQWaiting = allQueued.filter((x) => x.queue_id === j.queue_id && ["ready", "queued"].includes(x.status));
      const waitPos = sameQWaiting.findIndex((x) => x.id === j.id);
      const canUp = waitPos > 0;
      const canDn = waitPos >= 0 && waitPos < sameQWaiting.length - 1;

      const tr = document.createElement("tr");
      tr.className = "tc-row";
      tr.dataset.jobId = j.id;
      tr.innerHTML = `
        <td><input type="checkbox" class="qp-row-chk" ${queueCheckedIds.has(j.id) ? "checked" : ""} ${isBusy ? "disabled" : ""} /></td>
        <td class="tabular-nums">
          <div class="inline-row" style="gap:3px;">
            <span class="muted" style="min-width:18px;">${idx + 1}</span>
            ${canUp ? `<button type="button" class="btn btn-ghost btn-sm qp-mv-up" title="Move earlier" style="padding:0 4px;">↑</button>` : ""}
            ${canDn ? `<button type="button" class="btn btn-ghost btn-sm qp-mv-dn" title="Move later" style="padding:0 4px;">↓</button>` : ""}
          </div>
        </td>
        <td class="min-w-0" style="max-width:300px;">
          <div class="inline-row" style="gap:6px;">
            ${jobStatusIconHtml(j.status)}
            <div class="min-w-0" style="flex:1;">
              <div class="inline-row" style="gap:6px;flex-wrap:wrap;">
                <strong class="truncate" title="${escapeHtml(j.source_path)}">${escapeHtml(jobFileName(j))}</strong>
                ${qObj ? `<span class="badge">${escapeHtml(qObj.name)}</span>` : ""}
              </div>
              <div class="mono muted truncate" style="font-size:10.5px;">${escapeHtml(info.codec)} · ${escapeHtml(info.res)} · ${info.dur > 0 ? fmtDuration(info.dur) : "—"}</div>
            </div>
          </div>
        </td>
        <td class="min-w-0" style="max-width:220px;">
          <div>${escapeHtml(targetDesc)}</div>
          <div class="mono muted truncate" style="font-size:10.5px;" title="${escapeHtml(j.destination_path)}">→ ${escapeHtml(j.destination_path.split(/[/\\]/).pop() || "")}</div>
        </td>
        <td class="tabular-nums" style="text-align:right;font-weight:600;">${fmtBytes(j.input_bytes)}</td>
        <td data-q-ratio-cell>${buildQueueCompressionCellHtml(j, prog)}</td>
        <td data-q-status-cell>${stHtml}</td>
        <td style="text-align:right;">
          <div class="inline-row" style="justify-content:flex-end;gap:4px;">
            ${j.status === "encoding" ? `<button type="button" class="btn btn-sm btn-secondary qp-act-live">Live</button>` : ""}
            ${j.status === "completed" ? `<button type="button" class="btn btn-sm btn-secondary qp-act-show">Show</button>` : ""}
            ${isPublishRecoverableJob(j)
              ? `${j.staged_path || j.error_stage === "confirm_replace" ? `<button type="button" class="btn btn-sm btn-secondary qp-act-cmp-staged">Compare</button>` : ""}<button type="button" class="btn btn-sm btn-primary qp-act-resolve">Resolve…</button>`
              : (["failed", "interrupted", "canceled", "needs_attention"].includes(j.status) ? `<button type="button" class="btn btn-sm btn-secondary qp-act-retry">Retry</button>` : "")}
            ${!isBusy ? `<button type="button" class="btn btn-sm btn-ghost qp-act-deq" title="Remove from Queue (keeps file in Video List)">Remove</button>` : ""}
          </div>
        </td>
      `;

      tr.querySelector(".qp-row-chk")?.addEventListener("change", (ev) => {
        if (ev.target.checked) queueCheckedIds.add(j.id);
        else queueCheckedIds.delete(j.id);
        renderTabQueueView(q, tabJobs);
        renderSidebar();
      });
      tr.querySelector(".qp-mv-up")?.addEventListener("click", async () => {
        const ids = (snapshot.jobs || []).filter((x) => x.queue_id === j.queue_id).map((x) => x.id);
        const a = ids.indexOf(j.id);
        const b = ids.indexOf(sameQWaiting[waitPos - 1].id);
        if (a >= 0 && b >= 0) {
          [ids[a], ids[b]] = [ids[b], ids[a]];
          await invoke("reorder_jobs", { queueId: j.queue_id, orderedJobIds: ids });
        }
      });
      tr.querySelector(".qp-mv-dn")?.addEventListener("click", async () => {
        const ids = (snapshot.jobs || []).filter((x) => x.queue_id === j.queue_id).map((x) => x.id);
        const a = ids.indexOf(j.id);
        const b = ids.indexOf(sameQWaiting[waitPos + 1].id);
        if (a >= 0 && b >= 0) {
          [ids[a], ids[b]] = [ids[b], ids[a]];
          await invoke("reorder_jobs", { queueId: j.queue_id, orderedJobIds: ids });
        }
      });
      tr.querySelector(".qp-act-live")?.addEventListener("click", () => openLivePreviewModal(j.id));
      tr.querySelector(".qp-act-show")?.addEventListener("click", () => invoke("reveal_output", { path: j.destination_path }));
      tr.querySelector(".qp-act-cmp-staged")?.addEventListener("click", async () => {
        try {
          const info = await invoke("get_staged_output_info", { jobId: j.id });
          openStagedCompareModal(info);
        } catch (err) {
          showToast(String(err), "warn");
        }
      });
      tr.querySelector(".qp-act-resolve")?.addEventListener("click", () => openResolveStagedModal(j.id));
      tr.querySelector(".qp-act-retry")?.addEventListener("click", () => invoke("retry_jobs", { jobIds: [j.id] }));
      tr.querySelector(".qp-act-deq")?.addEventListener("click", () => {
        queueCheckedIds.delete(j.id);
        invoke("dequeue_jobs", { jobIds: [j.id] });
      });

      tbody.appendChild(tr);
      queuePageNodes.set(j.id, tr);

      if (["failed", "needs_attention"].includes(j.status) && j.error_message) {
        const errRow = document.createElement("tr");
        errRow.className = "tc-subrow";
        if (isPublishRecoverableJob(j)) {
          const sameGroup = allQueued.filter((x) => isPublishRecoverableJob(x) && errorGroupKey(x) === errorGroupKey(j));
          errRow.innerHTML = `<td colspan="8"><div class="inline-row" style="justify-content:space-between;gap:8px;flex-wrap:wrap;"><span style="font-size:11.5px;color:var(--warn);"><strong>${escapeHtml(j.error_message)}</strong></span><div class="inline-row" style="gap:6px;"><button type="button" class="btn btn-sm btn-secondary qp-err-finder">Open Staged Folder</button>${sameGroup.length > 1 ? `<button type="button" class="btn btn-sm btn-primary qp-err-batch">Resolve All ${sameGroup.length} Same…</button>` : ""}</div></div></td>`;
          errRow.querySelector(".qp-err-finder")?.addEventListener("click", () => invoke("reveal_staged_file", { jobId: j.id }).catch((e) => showToast(String(e), "warn")));
          errRow.querySelector(".qp-err-batch")?.addEventListener("click", () => openBatchResolveModal(sameGroup.map((x) => x.id)));
        } else {
          errRow.innerHTML = `<td colspan="8"><span style="font-size:11.5px;color:var(--warn);"><strong>${escapeHtml(j.error_message)}</strong></span></td>`;
        }
        tbody.appendChild(errRow);
      }
    });

    wrap.appendChild(tbl);
    initResizableTable(tbl, ["chk", "rank", "video", "recipe", "source", "compression", "status", "actions"], queueColWidths, QUEUE_COL_DEFAULTS, "ms_queue_col_widths_v1", (next) => {
      queueColWidths = next;
    });
  }

  function renderExpandedMediaHtml(j) {
    if (!j.probe) return `<p class="muted">No ffprobe stream details cached yet.</p>`;
    const f = j.probe.format;
    const summary = `Container: <strong>${escapeHtml(f.format_long_name || f.format_name || "—")}</strong> · Size: <strong>${fmtBytes(j.input_bytes)}</strong> · Duration: <strong>${fmtDuration(f.duration_secs)}</strong> · Bitrate: <strong>${f.bit_rate ? Math.round(f.bit_rate / 1000) + " kbps" : "—"}</strong>`;
    let rows = "";
    for (const s of j.probe.streams) {
      const specs = s.codec_type === "video"
        ? `${s.width || "?"}×${s.height || "?"} · ${s.r_frame_rate || s.avg_frame_rate || "—"} fps · ${s.pix_fmt || "—"}`
        : s.codec_type === "audio"
          ? `${s.channel_layout || (s.channels ? s.channels + " ch" : "—")} · ${s.sample_rate ? s.sample_rate + " Hz" : "—"}`
          : (s.title || "—");
      rows += `<tr><td>#${s.index}</td><td>${escapeHtml(s.codec_type)}</td><td>${escapeHtml(s.codec_name)}</td><td>${escapeHtml(s.language || "—")}</td><td>${escapeHtml(specs)}</td></tr>`;
    }
    return `<div>${summary}</div><table class="media-tracks-table"><thead><tr><th>#</th><th>Type</th><th>Codec</th><th>Lang</th><th>Specs</th></tr></thead><tbody>${rows}</tbody></table>`;
  }

  function imageMimeFromPath(p) {
    const ext = (p || "").split(".").pop()?.toLowerCase() || "";
    if (ext === "png") return "image/png";
    if (ext === "webp") return "image/webp";
    if (ext === "gif") return "image/gif";
    if (ext === "bmp") return "image/bmp";
    return "image/jpeg";
  }

  async function loadLocalImageUrl(mediaPath) {
    const bytes = await invoke("read_local_media_preview", { mediaPath });
    return URL.createObjectURL(new Blob([new Uint8Array(bytes)], { type: imageMimeFromPath(mediaPath) }));
  }

  async function openMediaPreviewModal(item) {
    const path = item.source_path || item.path || "";
    const name = item.name || (item.source_rel_path || path).split(/[\\/]/).pop() || "Media";
    const isImg = isImagePath(path);
    const dur = Math.max(1, Math.floor(item.duration_secs || item.probe?.format?.duration_secs || 60));
    let seekT = Math.min(Math.floor(dur * 0.25), Math.max(0, dur - 1));
    let activeBlobUrl = null;

    const wrap = document.createElement("div");
    wrap.className = "sidebar-panel-stack";
    wrap.innerHTML = `
      <div class="inline-row" style="justify-content:space-between;font-size:12px;flex-wrap:wrap;gap:6px;">
        <span class="mono muted truncate" style="max-width:460px;">${escapeHtml(path)}</span>
        <span class="badge">${isImg ? "Image" : "Video"}${item.input_bytes ? " · " + fmtBytes(item.input_bytes) : ""}</span>
      </div>
      <div class="media-preview-stage" style="min-height:240px;">
        <span id="mprev-status" class="muted" style="font-size:12px;">Loading preview…</span>
        <img id="mprev-img" class="hidden" alt="${escapeHtml(name)}" />
      </div>
      ${isImg ? "" : `
        <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
          <input type="range" id="mprev-seek" min="0" max="${dur}" step="1" value="${seekT}" style="flex:1;min-width:160px;" />
          <span id="mprev-time" class="mono muted tabular-nums" style="font-size:11px;min-width:52px;">${fmtDuration(seekT)}</span>
          <button type="button" class="btn btn-sm btn-secondary" data-jump="0.1">10%</button>
          <button type="button" class="btn btn-sm btn-secondary" data-jump="0.5">50%</button>
          <button type="button" class="btn btn-sm btn-secondary" data-jump="0.8">80%</button>
        </div>
      `}
    `;

    const imgEl = wrap.querySelector("#mprev-img");
    const statusEl = wrap.querySelector("#mprev-status");

    const loadFrame = async (tSec) => {
      statusEl.textContent = "Loading preview…";
      statusEl.classList.remove("hidden");
      try {
        let nextUrl;
        if (isImg) {
          nextUrl = await loadLocalImageUrl(path);
        } else {
          const bytes = await invoke("get_comparison_frame", {
            mediaPath: path,
            timestampSecs: tSec,
            fullResolution: false,
          });
          nextUrl = URL.createObjectURL(new Blob([new Uint8Array(bytes)], { type: "image/jpeg" }));
        }
        if (activeBlobUrl) URL.revokeObjectURL(activeBlobUrl);
        activeBlobUrl = nextUrl;
        imgEl.src = nextUrl;
        imgEl.classList.remove("hidden");
        statusEl.classList.add("hidden");
      } catch (err) {
        statusEl.textContent = `Preview unavailable: ${String(err)}`;
        imgEl.classList.add("hidden");
      }
    };

    if (!isImg) {
      const seekInp = wrap.querySelector("#mprev-seek");
      const timeLbl = wrap.querySelector("#mprev-time");
      seekInp.oninput = (e) => {
        seekT = Number(e.target.value);
        timeLbl.textContent = fmtDuration(seekT);
      };
      seekInp.onchange = () => loadFrame(seekT);
      wrap.querySelectorAll("[data-jump]").forEach((b) => {
        b.onclick = () => {
          seekT = Math.max(0, Math.floor(dur * Number(b.getAttribute("data-jump"))));
          seekInp.value = String(seekT);
          timeLbl.textContent = fmtDuration(seekT);
          loadFrame(seekT);
        };
      });
    }

    const buttons = [];
    if (!isImg && path) {
      buttons.push({
        label: "Open in Default Player",
        cls: "btn btn-secondary",
        onClick: () => invoke("open_output_player", { path }),
      });
    }
    buttons.push({
      label: "Close",
      cls: "btn btn-primary",
      onClick: () => {
        if (activeBlobUrl) URL.revokeObjectURL(activeBlobUrl);
        closeModal();
      },
    });

    openModalEl(`Preview · ${name}`, wrap, buttons, { wide: true });
    loadFrame(seekT);
  }

  function renderJobTagsHtml(jobId, tags, inline = false) {
    const list = tags || [];
    return `
      <div class="${inline ? "org-largest-tags" : "inline-row"}" style="${inline ? "" : "gap:4px;flex-wrap:wrap;margin-top:4px;"}">
        ${list.map((t) => `<span class="tag-chip">${escapeHtml(t)}<button type="button" class="tag-chip-x" data-untag="${escapeHtml(jobId)}::${escapeHtml(t)}" title="Remove tag">×</button></span>`).join("")}
        <button type="button" class="btn-link" style="font-size:11px;white-space:nowrap;" data-add-tag-job="${escapeHtml(jobId)}">+ Tag</button>
      </div>
    `;
  }

  function renderOrganizeView(q, jobs) {
    const el = $("mode-view-organize");
    const sideRail = $("org-side-rail");
    const tabPane = $("org-tab-pane");
    const embeddedHost = $("org-embedded-tools");
    if (!el || !sideRail || !tabPane || !embeddedHost) return;

    if (!organizeOverview || organizeOverviewQueueId !== q.id) {
      loadOrganizeOverview(q.id, false);
    }

    const ov = organizeOverview && organizeOverviewQueueId === q.id
      ? organizeOverview
      : { job_tags: {}, available_tags: [], ocr_detections: [], face_groups: [], hash_cache: snapshot.hash_cache_stats || {} };
    const cacheStats = ov.hash_cache || snapshot.hash_cache_stats || { entry_count: 0, total_hashed_bytes: 0, cache_bytes_estimate: 0 };
    const groups = snapshot.tab_dedupe_groups?.[q.id] || [];
    const jobById = new Map(jobs.map((j) => [j.id, j]));

    const dedupeProg = tabDedupeProgressByQueue.get(q.id);
    const dedupeStatus = dedupeScanning
      ? { text: `Running ${Math.round(dedupeProg?.pct || 0)}%`, cls: "is-running" }
      : groups.length > 0
        ? { text: `${groups.length} grp`, cls: "is-done" }
        : tabDedupeCompletedQueues.has(q.id)
          ? { text: "Clean · 0", cls: "is-done" }
          : { text: "Not started", cls: "is-idle" };

    const ocrCount = (ov.ocr_detections || []).length;
    const ocrStatus = ocrScanning
      ? { text: "Running…", cls: "is-running" }
      : ocrCount > 0
        ? { text: `${ocrCount} found`, cls: "is-done" }
        : tabOcrCompletedQueues.has(q.id)
          ? { text: "Clean · 0", cls: "is-done" }
          : { text: "Not started", cls: "is-idle" };

    const faceCount = (ov.face_groups || []).length;
    const faceStatus = faceScanning
      ? { text: "Running…", cls: "is-running" }
      : faceCount > 0
        ? { text: `${faceCount} ppl`, cls: "is-done" }
        : tabFacesCompletedQueues.has(q.id)
          ? { text: "Clean · 0", cls: "is-done" }
          : { text: "Not started", cls: "is-idle" };

    const tagCount = (ov.available_tags || []).length;
    const catDupBadge = catalogDupStatus.status === "running"
      ? { text: `Running ${Math.round(catalogDupStatus.pct || 0)}%`, cls: "is-running" }
      : catalogDupStatus.status === "failed"
        ? { text: "Failed", cls: "is-err" }
        : catalogDupStatus.scanned
          ? { text: `${catalogDupStatus.count ?? 0} grp`, cls: "is-done" }
          : { text: "Not started", cls: "is-idle" };

    const tabSideItems = [
      { id: "largest", label: "Largest Files", statusText: `${jobs.length}`, statusCls: "is-idle" },
      { id: "duplicates", label: "Duplicates & Similar", statusText: dedupeStatus.text, statusCls: dedupeStatus.cls },
      { id: "watermarks", label: "Watermarks & Tags", statusText: ocrStatus.text, statusCls: ocrStatus.cls },
      { id: "faces", label: "People & Faces", statusText: faceStatus.text, statusCls: faceStatus.cls },
      { id: "folder", label: "Sort to Folder", statusText: tagCount > 0 ? `${tagCount} tags` : "No tags", statusCls: tagCount > 0 ? "is-done" : "is-idle" },
    ];
    const toolSideItems = [
      { id: "library", label: "Catalog Library", statusText: null, statusCls: "" },
      { id: "catalog_dups", label: "Catalog Duplicates", statusText: catDupBadge.text, statusCls: catDupBadge.cls },
      { id: "batch", label: "Batch Rename & AI", statusText: null, statusCls: "" },
      ...(catalogFacesEnabled ? [{ id: "catalog_people", label: "Catalog People", statusText: null, statusCls: "" }] : []),
      { id: "integrity", label: "Integrity & PAR2", statusText: null, statusCls: "" },
      { id: "tasks", label: "Tasks & Budgets", statusText: latestTasksCount > 0 ? `Running ${latestTasksCount}` : "Idle", statusCls: latestTasksCount > 0 ? "is-running" : "is-idle" },
    ];

    const renderSideBtn = (s) => `
      <button type="button" class="org-side-tab ${organizeSideTab === s.id ? "active" : ""}" data-org-side="${s.id}">
        <span class="truncate">${escapeHtml(s.label)}</span>
        ${s.statusText !== null && s.statusText !== undefined ? `<span class="org-side-status ${s.statusCls}">${escapeHtml(s.statusText)}</span>` : ""}
      </button>
    `;
    sideRail.innerHTML = `
      <div class="org-side-group-label">This Tab</div>
      ${tabSideItems.map(renderSideBtn).join("")}
      <div class="org-side-group-label" style="margin-top:6px;">Library &amp; Tools</div>
      ${toolSideItems.map(renderSideBtn).join("")}
    `;

    sideRail.querySelectorAll("[data-org-side]").forEach((btn) => {
      btn.onclick = () => {
        const nextTool = btn.getAttribute("data-org-side");
        if (nextTool === organizeSideTab && EMBEDDED_ORG_PANELS[nextTool]) {
          activeEmbeddedTool = null;
        }
        organizeSideTab = nextTool;
        movePreviewResult = null;
        renderOrganizeView(q, jobs);
        renderActionBar();
        renderSidebar();
      };
    });

    const embeddedPanelId = EMBEDDED_ORG_PANELS[organizeSideTab];
    if (embeddedPanelId) {
      tabPane.classList.add("hidden");
      tabPane.innerHTML = "";
      embeddedHost.classList.remove("hidden");
      Object.values(EMBEDDED_ORG_PANELS).forEach((pid) => {
        const panel = $(pid);
        if (panel) panel.classList.toggle("hidden", pid !== embeddedPanelId);
      });
      const toolChanged = activeEmbeddedTool !== organizeSideTab;
      activeEmbeddedTool = organizeSideTab;
      if (toolChanged) {
        window.dispatchEvent(new CustomEvent("ms-org-tool-activated", { detail: { tool: organizeSideTab } }));
      }
      return;
    }

    if (activeEmbeddedTool !== null) {
      activeEmbeddedTool = null;
      window.dispatchEvent(new CustomEvent("ms-org-tool-deactivated"));
    }

    embeddedHost.classList.add("hidden");
    tabPane.classList.remove("hidden");

    if (jobs.length === 0) {
      tabPane.innerHTML = `
        <div class="queue-empty-box">
          <strong>No files attached to "${escapeHtml(q.name)}" yet</strong>
          <p class="muted" style="font-size:12px;margin:6px 0 12px;">Attach videos or a folder to analyze largest files, duplicates, watermarks, faces, and tag sorting in this tab — or browse global tools on the left.</p>
          <div class="inline-row" style="justify-content:center;gap:8px;">
            <button type="button" id="org-empty-folder" class="btn btn-sm btn-primary">Browse Folder…</button>
            <button type="button" id="org-empty-files" class="btn btn-sm btn-secondary">Add Files…</button>
          </div>
        </div>
      `;
      tabPane.querySelector("#org-empty-folder")?.addEventListener("click", () => $("btn-add-folder")?.click());
      tabPane.querySelector("#org-empty-files")?.addEventListener("click", () => $("btn-add-files")?.click());
      return;
    }

    const orgSel = getOrgSelectedSet(q.id);
    let mainHtml = "";

    if (organizeSideTab === "largest") {
      const sorted = [...jobs].sort((a, b) => (b.input_bytes || 0) - (a.input_bytes || 0));
      const maxBytes = sorted[0]?.input_bytes || 1;
      const totalBytes = sorted.reduce((a, b) => a + (b.input_bytes || 0), 0);
      const selectedTrashBytes = sorted.filter((j) => orgSel.has(j.id)).reduce((a, b) => a + (b.input_bytes || 0), 0);

      mainHtml = `
        <div class="summary-hero-card">
          <div>
            <strong style="font-size:14px;">Largest Files in Collection · ${fmtBytes(totalBytes)} Total</strong>
            <div class="muted" style="font-size:12px;margin-top:3px;">Sorted largest first across all ${jobs.length} videos &amp; images in this tab. Preview, apply tags, forward big videos to compress, or move unwanted files to Trash.</div>
          </div>
          <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
            ${orgSel.size > 0 ? `<button type="button" id="org-trash-selected" class="btn btn-sm btn-danger">Move ${orgSel.size} (${fmtBytes(selectedTrashBytes)}) to Trash</button>` : ""}
            <button type="button" id="org-fwd-largest" class="btn btn-sm btn-primary" ${jobs.length === 0 ? "disabled" : ""}>Forward Videos → Transcode</button>
          </div>
        </div>
        <div class="sidebar-panel-stack">
          ${sorted.map((j, idx) => {
            const name = jobFileName(j);
            const info = jobVideoInfo(j);
            const isImg = isImagePath(j.source_path);
            const prot = isProtectedSource(j.source_path);
            const tags = ov.job_tags?.[j.id] || [];
            const pct = Math.max(3, Math.round(((j.input_bytes || 0) / maxBytes) * 100));
            const subLine = isImg ? "Photo / Image" : `${fmtDuration(info.dur)}${info.mbps > 0 ? ` · ${info.mbps} Mbps` : ""}`;
            return `
              <article class="org-largest-row ${selectedJobId === j.id ? "selected" : ""}" data-org-job-card="${escapeHtml(j.id)}">
                <div class="org-size-fill" style="width:${pct}%"></div>
                <div class="org-largest-inner">
                  <input type="checkbox" class="org-del-chk" data-org-del-id="${escapeHtml(j.id)}" ${orgSel.has(j.id) ? "checked" : ""} ${prot ? "disabled" : ""} />
                  <div class="org-largest-meta">
                    <div class="org-largest-line1">
                      <span class="muted tabular-nums" style="font-size:11px;font-weight:700;flex-shrink:0;">#${idx + 1}</span>
                      <strong style="font-size:13px;" class="truncate">${escapeHtml(name)}</strong>
                      <span class="badge" style="flex-shrink:0;">${isImg ? "Image" : escapeHtml(info.res)}</span>
                      ${prot ? `<span class="badge badge-warn" style="flex-shrink:0;">Protected ★</span>` : ""}
                      ${renderJobTagsHtml(j.id, tags, true)}
                    </div>
                    <div class="mono muted truncate" style="font-size:11px;" title="${escapeHtml(j.source_path)}">${escapeHtml(j.source_path)}</div>
                  </div>
                  <div class="org-largest-right">
                    <div class="org-largest-stats">
                      <div style="font-size:13px;font-weight:700;">${fmtBytes(j.input_bytes)}</div>
                      <div class="muted" style="font-size:11px;">${escapeHtml(subLine)}</div>
                    </div>
                    <button type="button" class="btn btn-sm btn-secondary" data-preview-job="${escapeHtml(j.id)}">Preview</button>
                  </div>
                </div>
              </article>
            `;
          }).join("")}
        </div>
      `;
    } else if (organizeSideTab === "duplicates") {
      const redundant = groups
        .filter((g) => String(g.match_type || "").startsWith("Exact"))
        .flatMap((g) => g.items)
        .filter((i) => i.role === "trash" && !i.trashed);
      const selectedCount = orgSel.size;
      const selectedBytes = Array.from(orgSel).reduce((acc, jid) => acc + (jobById.get(jid)?.input_bytes || 0), 0);

      mainHtml = `
        <div class="org-cache-bar">
          <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
            <strong>SQLite Hash Cache:</strong>
            <span class="tabular-nums">${cacheStats.entry_count || 0} files cached · ${fmtBytes(cacheStats.total_hashed_bytes || 0)} indexed · ${fmtBytes(cacheStats.cache_bytes_estimate || 0)} cache DB</span>
          </div>
          <div class="inline-row" style="gap:8px;">
            <button type="button" id="org-clear-cache" class="btn btn-sm btn-secondary" ${(cacheStats.entry_count || 0) === 0 ? "disabled" : ""}>Delete Hash Cache</button>
          </div>
        </div>
        <div class="summary-hero-card">
          <div>
            <strong style="font-size:14px;">${groups.length} Exact / Similar Group${groups.length === 1 ? "" : "s"}</strong>
            <div class="muted" style="font-size:12px;margin-top:3px;">Uses cached BLAKE3/SHA-256 + perceptual frame/image hashes in SQLite. Exact copies can be bulk-selected safely; visually similar clips require manual review before Trashing.</div>
          </div>
          <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
            <button type="button" id="btn-tab-dedupe-scan" class="btn btn-sm btn-secondary" ${dedupeScanning || jobs.length < 2 ? "disabled" : ""}>${dedupeScanning ? `Scanning (${Math.round(dedupeProg?.pct || 0)}%)…` : "Scan Duplicates & Similar"}</button>
            ${redundant.length > 0 ? `<button type="button" id="org-select-redundant" class="btn btn-sm btn-secondary">Select Recommended (${redundant.length})</button>` : ""}
            ${selectedCount > 0 ? `<button type="button" id="org-trash-selected" class="btn btn-sm btn-danger">Review Trash (${selectedCount} · ${fmtBytes(selectedBytes)})</button>` : ""}
          </div>
        </div>
        ${dedupeScanning ? `
          <div id="org-dedupe-progress" class="setup-card" style="padding:10px 14px;">
            <div class="inline-row" style="justify-content:space-between;font-size:12px;">
              <strong id="org-dedupe-prog-title">${escapeHtml(dedupeProg?.phase || "Scanning files…")}${dedupeProg?.total ? ` (${dedupeProg.done || 0}/${dedupeProg.total})` : ""}</strong>
              <span id="org-dedupe-prog-pct" class="muted tabular-nums">${Math.round(dedupeProg?.pct || 0)}%</span>
            </div>
            <div style="height:5px;border-radius:999px;background:var(--surface-2);overflow:hidden;margin:6px 0;">
              <div id="org-dedupe-prog-fill" style="height:100%;width:${Math.max(2, Math.min(100, Math.round(dedupeProg?.pct || 0)))}%;background:var(--accent-solid);transition:width .15s ease;"></div>
            </div>
            <div id="org-dedupe-prog-file" class="mono muted truncate" style="font-size:11px;">${escapeHtml(dedupeProg?.current_file || "Preparing…")}</div>
          </div>
        ` : ""}
        ${groups.length === 0 ? `
          <div class="setup-card" style="padding:24px;text-align:center;">
            <strong style="font-size:13px;">${jobs.length < 2 ? "Attach at least 2 videos or images to find duplicates" : "No exact or similar duplicates computed yet (or every file is unique)"}</strong>
            <p class="muted" style="font-size:12px;margin:4px 0 0;">Click <strong>Scan Duplicates &amp; Similar</strong> above. File hashes are stored in SQLite so future scans skip re-hashing unchanged files.</p>
          </div>
        ` : `<div class="sidebar-panel-stack">
          ${groups.map((g) => {
            const isExact = String(g.match_type || "").startsWith("Exact");
            return `
            <section class="dedupe-group-box">
              <div class="dedupe-group-head">
                <strong>${escapeHtml(g.match_type)}</strong>
                <span class="muted tabular-nums">${isExact ? `${g.items.length} copies` : `${g.items.length} clips · Visual Review (check audio &amp; ending)`}</span>
              </div>
              <div>
                ${g.items.map((it) => {
                  const j = jobById.get(it.job_id);
                  const prot = j ? isProtectedSource(j.source_path) : false;
                  const checked = orgSel.has(it.job_id);
                  const roleLabel = it.trashed ? "In OS Trash" : it.role === "keep" ? "Master Copy" : isExact ? "Exact Duplicate" : "Visual Review";
                  const roleCls = it.trashed ? "" : it.role === "keep" ? "badge-ok" : isExact ? "badge-warn" : "";
                  return `
                    <div class="dedupe-member-row ${it.trashed ? "trashed" : ""}">
                      <div class="inline-row min-w-0" style="gap:10px;flex:1;">
                        <input type="checkbox" class="org-del-chk" data-org-del-id="${escapeHtml(it.job_id)}" ${checked ? "checked" : ""} ${it.trashed || prot ? "disabled" : ""} />
                        <div class="min-w-0" style="flex:1;">
                          <div class="inline-row" style="gap:6px;flex-wrap:wrap;">
                            <strong style="font-size:12.5px;">${escapeHtml(it.name)}</strong>
                            <span class="badge ${roleCls}">${roleLabel}</span>
                            ${prot ? `<span class="badge badge-warn">Protected ★</span>` : ""}
                          </div>
                          <div class="mono muted truncate" style="font-size:11px;margin-top:2px;">${escapeHtml(it.rel_path)}</div>
                        </div>
                      </div>
                      <div class="inline-row tabular-nums" style="gap:8px;">
                        <div style="text-align:right;">
                          <div style="font-size:12px;font-weight:600;">${fmtBytes(it.input_bytes)}</div>
                          <div class="muted" style="font-size:10.5px;">${escapeHtml(it.resolution)} · ${it.bitrate_mbps} Mbps</div>
                        </div>
                        ${j ? `<button type="button" class="btn btn-sm btn-secondary" data-preview-job="${escapeHtml(j.id)}">Preview</button>` : ""}
                      </div>
                    </div>
                  `;
                }).join("")}
              </div>
            </section>
          `;
          }).join("")}
        </div>`}
      `;
    } else if (organizeSideTab === "watermarks") {
      const hits = ov.ocr_detections || [];
      const jobByPath = new Map();
      for (const j of jobs) jobByPath.set(j.source_path, j);

      mainHtml = `
        <div class="summary-hero-card">
          <div>
            <strong style="font-size:14px;">Watermark Extraction &amp; Tagging</strong>
            <div class="muted" style="font-size:12px;margin-top:3px;">Scans corner &amp; frame regions on videos and images to extract channel handles, watermarks, and studio overlays into searchable SQLite tags.</div>
          </div>
          <div class="inline-row" style="gap:8px;">
            <button type="button" id="org-ocr-scan" class="btn btn-sm btn-primary" ${ocrScanning || jobs.length === 0 ? "disabled" : ""}>${ocrScanning ? "Extracting Watermarks…" : "Extract Watermarks"}</button>
          </div>
        </div>
        ${hits.length > 0 ? `
          <div class="setup-card">
            <span class="setup-kicker">Detected Watermarks &amp; Text (${hits.length})</span>
            <div class="sidebar-panel-stack" style="gap:8px;">
              ${hits.map((h) => {
                const matchedJob = jobByPath.get(h.path) || jobs.find((x) => h.path.endsWith("/" + jobFileName(x)));
                const suggested = h.suggested_creator_tag || h.normalized_text || h.raw_text;
                return `
                  <div class="dedupe-member-row">
                    <div class="min-w-0" style="flex:1;">
                      <div class="inline-row" style="gap:6px;flex-wrap:wrap;">
                        <strong style="font-size:12.5px;">${escapeHtml(h.normalized_text || h.raw_text)}</strong>
                        <span class="badge badge-ok">${Math.round((h.confidence || 0) * 100)}% conf</span>
                        <span class="badge">${escapeHtml(h.classification || "watermark")}</span>
                      </div>
                      <div class="mono muted truncate" style="font-size:11px;margin-top:2px;">${escapeHtml(h.path)} @ ${fmtDuration(h.timestamp_secs || 0)}</div>
                    </div>
                    <div class="inline-row" style="gap:6px;">
                      ${matchedJob ? `<button type="button" class="btn btn-sm btn-secondary" data-preview-job="${escapeHtml(matchedJob.id)}">Preview</button>` : ""}
                      ${matchedJob && suggested ? `<button type="button" class="btn btn-sm btn-primary" data-apply-wm-tag="${escapeHtml(matchedJob.id)}::${escapeHtml(suggested)}">Tag "${escapeHtml(suggested)}"</button>` : ""}
                    </div>
                  </div>
                `;
              }).join("")}
            </div>
          </div>
        ` : `
          <div class="setup-card" style="padding:20px;text-align:center;">
            <strong style="font-size:13px;">No watermarks extracted for these files yet</strong>
            <p class="muted" style="font-size:12px;margin:4px 0 0;">Click <strong>Extract Watermarks</strong> above, or apply custom tags directly to any file below.</p>
          </div>
        `}
        <div class="setup-card">
          <div class="setup-row-between" style="flex-wrap:wrap;gap:8px;">
            <span class="setup-kicker" style="margin:0;">Collection Files &amp; Tags (${jobs.length})</span>
            <div class="inline-row" style="gap:6px;">
              <input type="text" id="org-batch-tag-input" class="compact-sel" placeholder="Tag all / selected…" style="min-width:160px;" />
              <button type="button" id="org-batch-tag-btn" class="btn btn-sm btn-secondary">Apply Tag</button>
            </div>
          </div>
          <div class="sidebar-panel-stack" style="gap:6px;margin-top:8px;">
            ${jobs.map((j) => `
              <div class="inline-row" style="justify-content:space-between;padding:8px 10px;border-radius:9px;background:var(--surface-2);border:1px solid var(--border);gap:10px;">
                <div class="min-w-0" style="flex:1;">
                  <div class="inline-row" style="gap:6px;">
                    <input type="checkbox" class="org-del-chk" data-org-del-id="${escapeHtml(j.id)}" ${orgSel.has(j.id) ? "checked" : ""} />
                    <strong style="font-size:12.5px;" class="truncate">${escapeHtml(jobFileName(j))}</strong>
                  </div>
                  ${renderJobTagsHtml(j.id, ov.job_tags?.[j.id] || [])}
                </div>
                <button type="button" class="btn btn-sm btn-secondary" data-preview-job="${escapeHtml(j.id)}">Preview</button>
              </div>
            `).join("")}
          </div>
        </div>
      `;
    } else if (organizeSideTab === "faces") {
      const clusters = ov.face_groups || [];
      mainHtml = `
        <div class="summary-hero-card">
          <div>
            <strong style="font-size:14px;">People &amp; Face Grouping</strong>
            <div class="muted" style="font-size:12px;margin-top:3px;">Detects &amp; clusters faces locally on your Mac. Name a person once to automatically apply their <code class="mono">person:Name</code> tag to all matching clips.</div>
          </div>
          <div class="inline-row" style="gap:8px;">
            <button type="button" id="org-face-scan" class="btn btn-sm btn-primary" ${faceScanning || jobs.length === 0 ? "disabled" : ""}>${faceScanning ? "Detecting Faces…" : "Detect People"}</button>
          </div>
        </div>
        ${clusters.length === 0 ? `
          <div class="setup-card" style="padding:24px;text-align:center;">
            <strong style="font-size:13px;">No face clusters detected in this tab yet</strong>
            <p class="muted" style="font-size:12px;margin:4px 0 0;">Click <strong>Detect People</strong> above to sample frames &amp; group recurring faces privately offline.</p>
          </div>
        ` : `
          <div class="face-cluster-grid">
            ${clusters.map((grp) => `
              <div class="face-cluster-card">
                <div class="inline-row" style="gap:10px;">
                  <img class="face-crop-thumb" data-crop-path="${escapeHtml(grp.sample_crop_path || "")}" alt="Face sample" />
                  <div class="min-w-0" style="flex:1;">
                    <div style="font-size:12.5px;font-weight:700;">${escapeHtml(grp.label || "Unnamed Person")}</div>
                    <div class="muted tabular-nums" style="font-size:11px;">${grp.observation_count} sighting${grp.observation_count === 1 ? "" : "s"} · ${grp.matched_job_ids.length} file${grp.matched_job_ids.length === 1 ? "" : "s"}</div>
                  </div>
                </div>
                <div class="inline-row" style="gap:6px;">
                  <input type="text" class="full-input" id="face-name-${escapeHtml(grp.group_id)}" placeholder="Enter person name…" value="${escapeHtml(grp.label || "")}" />
                  <button type="button" class="btn btn-sm btn-primary" data-label-face="${escapeHtml(grp.group_id)}">Name &amp; Tag</button>
                </div>
                <div class="inline-row" style="gap:4px;flex-wrap:wrap;">
                  ${grp.matched_job_ids.slice(0, 5).map((jid) => {
                    const mj = jobById.get(jid);
                    return mj ? `<button type="button" class="tag-chip" style="cursor:pointer;" data-preview-job="${escapeHtml(mj.id)}">${escapeHtml(jobFileName(mj))}</button>` : "";
                  }).join("")}
                </div>
              </div>
            `).join("")}
          </div>
        `}
      `;
    } else if (organizeSideTab === "folder") {
      const availTags = ov.available_tags || [];
      if (!moveFolderTargetDir && q.destination_root) {
        moveFolderTargetDir = q.destination_root;
      }
      const prevRes = movePreviewResult && movePreviewResult._queueId === q.id ? movePreviewResult : null;
      const validMoveCount = prevRes?.items?.filter((x) => x.valid).length || 0;

      mainHtml = `
        <div class="summary-hero-card">
          <div>
            <strong style="font-size:14px;">Sort Files Into Folder by Tag</strong>
            <div class="muted" style="font-size:12px;margin-top:3px;">Pick any watermark, person, or custom tag and move (or copy) matching files into a target folder using a reviewed, atomic plan.</div>
          </div>
        </div>
        <div class="setup-card">
          <span class="setup-kicker">1. Pick Tag &amp; Destination Folder</span>
          ${availTags.length > 0 ? `
            <div class="inline-row" style="gap:6px;flex-wrap:wrap;">
              ${availTags.map((t) => `<button type="button" class="pill-filter-btn ${moveSelectedTag === t ? "active" : ""}" data-pick-move-tag="${escapeHtml(t)}">${escapeHtml(t)}</button>`).join("")}
            </div>
          ` : `<p class="muted" style="font-size:12px;margin:0;">No tags found on files in this tab yet. Add tags in Largest, Watermarks, or People first.</p>`}
          <div class="seg-pair-grid">
            <div class="field-block">
              <label class="field-label" for="org-move-tag">Selected Tag</label>
              <input id="org-move-tag" class="full-input" type="text" value="${escapeHtml(moveSelectedTag)}" placeholder="e.g. person:Alex or channel..." />
            </div>
            <div class="field-block">
              <label class="field-label" for="org-move-dest">Destination Folder</label>
              <div class="inline-row" style="gap:6px;">
                <input id="org-move-dest" class="full-input mono" type="text" value="${escapeHtml(moveFolderTargetDir)}" placeholder="/path/to/target/folder" />
                <button type="button" id="org-move-browse" class="btn btn-sm btn-secondary">Browse…</button>
              </div>
            </div>
          </div>
          <div class="seg-pair-grid" style="margin-top:4px;">
            <label class="check-row" style="gap:8px;"><input type="checkbox" id="org-move-subfolders" class="switch-chk" ${movePreserveSubfolders ? "checked" : ""} /><span>Preserve original subfolders inside target</span></label>
            <div class="field-block">
              <label class="field-label" for="org-move-collision">Filename Collisions</label>
              <select id="org-move-collision" class="compact-sel" style="width:100%;">
                <option value="keep_existing" ${moveCollisionPolicy === "keep_existing" ? "selected" : ""}>Keep existing (skip &amp; warn — safest)</option>
                <option value="number" ${moveCollisionPolicy === "number" ? "selected" : ""}>Auto-number duplicates (e.g. clip (1).mp4)</option>
                <option value="skip" ${moveCollisionPolicy === "skip" ? "selected" : ""}>Skip conflicting files silently</option>
              </select>
            </div>
          </div>
          <div class="setup-row-between" style="flex-wrap:wrap;gap:8px;">
            <label class="check-row" style="gap:8px;"><input type="checkbox" id="org-move-copy" class="switch-chk" ${moveCopyOnly ? "checked" : ""} /><span>Copy files instead of moving them</span></label>
            <div class="inline-row" style="gap:8px;">
              <button type="button" id="org-move-preview" class="btn btn-sm btn-secondary" ${!moveSelectedTag || !moveFolderTargetDir ? "disabled" : ""}>Preview Matching Files</button>
              ${prevRes && validMoveCount > 0 && prevRes.plan_id ? `<button type="button" id="org-move-exec" class="btn btn-sm btn-primary">${moveCopyOnly ? "Copy" : "Move"} ${validMoveCount} Matching File(s)</button>` : ""}
            </div>
          </div>
        </div>
        ${prevRes ? `
          <div class="setup-card">
            <span class="setup-kicker">Preview (${prevRes.items.length} file${prevRes.items.length === 1 ? "" : "s"} matched "${escapeHtml(prevRes.tag)}")</span>
            ${prevRes.items.length === 0 ? `<p class="muted" style="font-size:12px;margin:0;">No files in this tab carry the tag "${escapeHtml(prevRes.tag)}".</p>` : `
              <table class="table-simple">
                <thead><tr><th>File</th><th>Destination</th><th>Size</th><th>Status</th></tr></thead>
                <tbody>
                  ${prevRes.items.map((it) => `
                    <tr>
                      <td><strong>${escapeHtml(it.filename)}</strong>${it.cross_volume ? ` <span class="badge">Cross-vol</span>` : ""}</td>
                      <td class="mono muted truncate" style="max-width:260px;">${escapeHtml(it.new_path)}</td>
                      <td class="tabular-nums">${fmtBytes(it.size_bytes)}</td>
                      <td>${it.copied_original_retained ? `<span class="badge badge-warn">Copied; original retained</span>` : it.valid ? `<span class="badge badge-ok">Ready</span>` : `<span class="badge badge-err">${escapeHtml(it.error || "Skipped")}</span>`}</td>
                    </tr>
                  `).join("")}
                </tbody>
              </table>
            `}
          </div>
        ` : ""}
      `;
    }

    tabPane.innerHTML = mainHtml;

    // Wire selection checkboxes
    el.querySelectorAll(".org-del-chk").forEach((chk) => {
      chk.onchange = () => {
        const jid = chk.getAttribute("data-org-del-id");
        const s = getOrgSelectedSet(q.id);
        if (chk.checked) s.add(jid);
        else s.delete(jid);
        renderOrganizeView(q, jobs);
        renderActionBar();
      };
    });

    // Wire preview buttons (both images and videos)
    el.querySelectorAll("[data-preview-job]").forEach((btn) => {
      btn.onclick = (ev) => {
        ev.stopPropagation();
        const j = jobById.get(btn.getAttribute("data-preview-job"));
        if (j) openMediaPreviewModal(j);
      };
    });

    // Wire selecting a job card in Largest view
    el.querySelectorAll("[data-org-job-card]").forEach((card) => {
      card.onclick = (ev) => {
        if (ev.target.closest("button, input")) return;
        selectedJobId = card.getAttribute("data-org-job-card");
        renderOrganizeView(q, jobs);
        renderSidebar();
      };
    });

    // Wire untag / add-tag
    el.querySelectorAll("[data-untag]").forEach((btn) => {
      btn.onclick = async (ev) => {
        ev.stopPropagation();
        const [jobId, ...rest] = btn.getAttribute("data-untag").split("::");
        await invoke("tab_untag_resource", { jobId, tagName: rest.join("::") });
        await loadOrganizeOverview(q.id, true);
      };
    });
    el.querySelectorAll("[data-add-tag-job]").forEach((btn) => {
      btn.onclick = (ev) => {
        ev.stopPropagation();
        const jobId = btn.getAttribute("data-add-tag-job");
        openPromptModal("Add Tag", "Tag name:", "", async (val) => {
          await invoke("tab_tag_resources", { jobIds: [jobId], tagNames: [val] });
          await loadOrganizeOverview(q.id, true);
        });
      };
    });

    // Side-tab-specific handlers
    el.querySelector("#org-fwd-largest")?.addEventListener("click", () => {
      const videoJobs = jobs.filter((j) => !isImagePath(j.source_path));
      openForwardModal(videoJobs.map((j) => j.id), "encode", "videos from Organize", false);
    });

    el.querySelector("#org-trash-selected")?.addEventListener("click", () => trashOrgSelected(q));

    el.querySelector("#org-select-redundant")?.addEventListener("click", () => {
      const s = getOrgSelectedSet(q.id);
      groups
        .filter((g) => String(g.match_type || "").startsWith("Exact"))
        .flatMap((g) => g.items)
        .filter((i) => i.role === "trash" && !i.trashed)
        .forEach((i) => {
          const j = jobById.get(i.job_id);
          if (j && !isProtectedSource(j.source_path)) s.add(i.job_id);
        });
      renderOrganizeView(q, jobs);
      renderActionBar();
    });

    el.querySelector("#btn-tab-dedupe-scan")?.addEventListener("click", () => triggerTabDedupeScan(q));

    el.querySelector("#org-clear-cache")?.addEventListener("click", async () => {
      const removed = await invoke("clear_hash_cache");
      showToast(`Deleted ${removed} cached SQLite file hash entr${removed === 1 ? "y" : "ies"}.`, "info");
      await loadOrganizeOverview(q.id, true);
    });

    el.querySelector("#org-ocr-scan")?.addEventListener("click", () => triggerTabWatermarkScan(q));

    el.querySelectorAll("[data-apply-wm-tag]").forEach((btn) => {
      btn.onclick = async () => {
        const [jobId, ...rest] = btn.getAttribute("data-apply-wm-tag").split("::");
        const tag = rest.join("::");
        await invoke("tab_tag_resources", { jobIds: [jobId], tagNames: [tag] });
        showToast(`Tagged file with "${tag}"`, "success");
        await loadOrganizeOverview(q.id, true);
      };
    });

    el.querySelector("#org-batch-tag-btn")?.addEventListener("click", async () => {
      const val = el.querySelector("#org-batch-tag-input")?.value.trim();
      if (!val) return showToast("Enter a tag name first.", "warn");
      const s = getOrgSelectedSet(q.id);
      const targets = s.size > 0 ? Array.from(s) : jobs.map((j) => j.id);
      const count = await invoke("tab_tag_resources", { jobIds: targets, tagNames: [val] });
      showToast(`Tagged ${count} item(s) with "${val}".`, "success");
      await loadOrganizeOverview(q.id, true);
    });

    el.querySelector("#org-face-scan")?.addEventListener("click", () => triggerTabFaceScan(q));

    el.querySelectorAll("[data-crop-path]").forEach((imgEl) => {
      const cp = imgEl.getAttribute("data-crop-path");
      if (!cp) return;
      loadLocalImageUrl(cp).then((url) => { imgEl.src = url; }).catch(() => {});
    });

    el.querySelectorAll("[data-label-face]").forEach((btn) => {
      btn.onclick = async () => {
        const gid = btn.getAttribute("data-label-face");
        const inp = el.querySelector(`#face-name-${CSS.escape(gid)}`);
        const label = inp?.value.trim();
        if (!label) return showToast("Enter a person name first.", "warn");
        const tagged = await invoke("tab_label_face_and_tag", { queueId: q.id, groupId: gid, label });
        showToast(`Named "${label}" and tagged ${tagged} matching file(s).`, "success");
        await loadOrganizeOverview(q.id, true);
      };
    });

    el.querySelectorAll("[data-pick-move-tag]").forEach((btn) => {
      btn.onclick = () => {
        moveSelectedTag = btn.getAttribute("data-pick-move-tag");
        movePreviewResult = null;
        renderOrganizeView(q, jobs);
      };
    });

    el.querySelector("#org-move-tag")?.addEventListener("input", (e) => {
      moveSelectedTag = e.target.value;
      movePreviewResult = null;
      const prevBtn = el.querySelector("#org-move-preview");
      if (prevBtn) prevBtn.disabled = !moveSelectedTag.trim() || !moveFolderTargetDir.trim();
      const execBtn = el.querySelector("#org-move-exec");
      if (execBtn) execBtn.disabled = true;
    });

    el.querySelector("#org-move-dest")?.addEventListener("input", (e) => {
      moveFolderTargetDir = e.target.value;
      movePreviewResult = null;
      const prevBtn = el.querySelector("#org-move-preview");
      if (prevBtn) prevBtn.disabled = !moveSelectedTag.trim() || !moveFolderTargetDir.trim();
      const execBtn = el.querySelector("#org-move-exec");
      if (execBtn) execBtn.disabled = true;
    });

    el.querySelector("#org-move-browse")?.addEventListener("click", async () => {
      const dir = await dialog.open({ directory: true, defaultPath: moveFolderTargetDir || q.destination_root || undefined });
      if (dir) {
        moveFolderTargetDir = Array.isArray(dir) ? dir[0] : dir;
        movePreviewResult = null;
        renderOrganizeView(q, jobs);
      }
    });

    el.querySelector("#org-move-copy")?.addEventListener("change", (e) => {
      moveCopyOnly = e.target.checked;
      movePreviewResult = null;
      renderOrganizeView(q, jobs);
    });

    el.querySelector("#org-move-subfolders")?.addEventListener("change", (e) => {
      movePreserveSubfolders = e.target.checked;
      movePreviewResult = null;
      renderOrganizeView(q, jobs);
    });

    el.querySelector("#org-move-collision")?.addEventListener("change", (e) => {
      moveCollisionPolicy = e.target.value;
      movePreviewResult = null;
      renderOrganizeView(q, jobs);
    });

    el.querySelector("#org-move-preview")?.addEventListener("click", () => runMoveByTag(q, true));
    el.querySelector("#org-move-exec")?.addEventListener("click", () => runMoveByTag(q, false));
  }

  function renderRepairView(q, jobs) {
    const el = $("mode-view-repair");
    const repairedJobs = jobs.filter((j) => {
      const r = snapshot.tab_repair_items?.[j.id];
      return r && ["recovered", "partial_recovery"].includes(r.status) && r.output_path;
    });

    el.innerHTML = `
      <div class="summary-hero-card">
        <div>
          <strong style="font-size:14px;">Non-Destructive Video Diagnosis &amp; Bitstream Recovery</strong>
          <div class="muted" style="font-size:12px;margin-top:3px;">Inspects MP4/MOV atoms, matches reference parameters, and writes a fresh recovered file without altering damaged originals.</div>
        </div>
        ${repairedJobs.length > 0 ? `<button type="button" id="btn-repair-fwd-all" class="btn btn-sm btn-primary">Forward ${repairedJobs.length} Repaired → Transcode</button>` : ""}
      </div>
      <div id="repair-cards-list" class="sidebar-panel-stack"></div>
    `;

    el.querySelector("#btn-repair-fwd-all")?.addEventListener("click", () => {
      openForwardModal(repairedJobs.map((j) => j.id), "encode", "verified repaired outputs", true);
    });

    const list = el.querySelector("#repair-cards-list");
    for (const j of jobs) {
      const rState = snapshot.tab_repair_items?.[j.id];
      const st = rState?.status || "idle";
      const isDone = ["recovered", "partial_recovery"].includes(st);
      const isBusy = st === "diagnosing" || st === "recovering";
      const lp = repairLiveProgress.get(j.id);

      const badgeCls = isDone ? "badge-ok" : isBusy ? "badge-active" : st === "failed" || st === "unrecoverable" ? "badge-err" : "badge-warn";
      const stText = {
        idle: "Ready to Diagnose / Repair",
        diagnosing: "Diagnosing container…",
        diagnosed: "Diagnosed",
        recovering: "Recovering streams…",
        recovered: "Repaired & Verified",
        partial_recovery: "Partial Recovery",
        failed: "Recovery Failed",
        unrecoverable: "Unrecoverable",
      }[st] || st;

      const diagSummary = rState?.diagnosis
        ? `${rState.diagnosis.detected_issues?.[0] || "Container analyzed"} · Size: ${fmtBytes(rState.diagnosis.actual_file_size)}`
        : (j.error_message || "Click Diagnose or Run Repair to analyze MP4/MOV atoms and streams");

      const card = document.createElement("article");
      card.className = `repair-item-card ${j.id === selectedJobId ? "selected" : ""}`;
      card.innerHTML = `
        <div class="inline-row" style="justify-content:space-between;gap:12px;flex-wrap:wrap;">
          <div class="min-w-0" style="flex:1;">
            <div class="inline-row" style="gap:7px;flex-wrap:wrap;">
              <strong style="font-size:13px;">${escapeHtml(jobFileName(j))}</strong>
              <span class="badge ${badgeCls}">${escapeHtml(stText)}</span>
            </div>
            <div class="muted" style="font-size:11.5px;margin-top:4px;">${escapeHtml(diagSummary)}</div>
            ${rState?.output_path ? `<div style="font-size:11px;color:var(--ok);margin-top:4px;" class="mono truncate">Output: ${escapeHtml(rState.output_path)} (${fmtBytes(rState.output_bytes || 0)})</div>` : ""}
            ${rState?.error ? `<div style="font-size:11px;color:var(--danger);margin-top:4px;">${escapeHtml(rState.error)}</div>` : ""}
          </div>
          <div class="inline-row" style="gap:6px;flex-shrink:0;">
            ${isDone && rState?.output_path ? `
              <button type="button" class="btn btn-sm btn-secondary" data-show-rep="${j.id}">Show</button>
              <button type="button" class="accent-pill-btn" data-fwd-rep="${j.id}">Forward Output →</button>
            ` : `
              <button type="button" class="btn btn-sm btn-secondary" data-diag="${j.id}" ${isBusy ? "disabled" : ""}>Diagnose</button>
              <button type="button" class="btn btn-sm btn-primary" data-run-rep="${j.id}" ${isBusy ? "disabled" : ""}>Run Repair</button>
            `}
            <button type="button" class="btn btn-ghost btn-sm" data-rm="${j.id}" title="Remove from tab">×</button>
          </div>
        </div>
        ${isBusy && lp ? `
          <div class="progress-wrap" style="margin-top:8px;">
            <div class="inline-row" style="justify-content:space-between;font-size:11px;margin-bottom:3px;">
              <span>${escapeHtml(lp.stage || "Working…")}</span>
              <span class="mono muted">${Math.round((lp.fraction || 0) * 100)}%</span>
            </div>
            <div class="progress-track"><div class="progress-fill" style="width:${Math.round((lp.fraction || 0) * 100)}%"></div></div>
          </div>
        ` : ""}
      `;

      card.addEventListener("click", (e) => {
        if (e.target.closest("button")) return;
        selectedJobId = j.id;
        sidebarMode = "job";
        sidebarOpen = true;
        renderAll();
      });
      card.querySelector("[data-diag]")?.addEventListener("click", (e) => {
        e.stopPropagation();
        selectedJobId = j.id;
        sidebarMode = "job";
        invoke("run_tab_repair_diagnosis", { queueId: q.id, jobId: j.id });
      });
      card.querySelector("[data-run-rep]")?.addEventListener("click", (e) => {
        e.stopPropagation();
        selectedJobId = j.id;
        sidebarMode = "job";
        invoke("run_tab_repair_execute", { queueId: q.id, jobIds: [j.id] });
      });
      card.querySelector("[data-show-rep]")?.addEventListener("click", (e) => {
        e.stopPropagation();
        if (rState?.output_path) invoke("reveal_output", { path: rState.output_path });
      });
      card.querySelector("[data-fwd-rep]")?.addEventListener("click", (e) => {
        e.stopPropagation();
        openForwardModal([j.id], "encode", "repaired output", true);
      });
      card.querySelector("[data-rm]").onclick = (e) => {
        e.stopPropagation();
        invoke("remove_pending_jobs", { jobIds: [j.id] });
      };

      list.appendChild(card);
    }
  }

  // =========================================================================
  // 5. CONTEXTUAL RIGHT SIDEBAR
  // =========================================================================
  function renderSidebar() {
    const sp = $("side-panel");
    sp.classList.toggle("collapsed", !sidebarOpen);
    $("btn-toggle-inspector").setAttribute("aria-expanded", String(sidebarOpen));
    if (!sidebarOpen) return;

    const q = activeQueue();
    if (!q) return;
    const mode = activeMode(q);
    const jobs = activeQueueJobs();

    const labels = {
      encode: ["Queue Setup", "Job Details"],
      explore: ["Tab Resources", "Inspect & Decide"],
      organize: ["Organize Rules", "Tags & Preview"],
      repair: ["Repair Policy", "Diagnosis"],
    }[mode] || ["Setup", "Details"];

    $("sidebar-tab-setup").textContent = labels[0];
    $("sidebar-tab-job").textContent = labels[1];
    $("sidebar-tab-setup").classList.toggle("active", sidebarMode === "setup");
    $("sidebar-tab-job").classList.toggle("active", sidebarMode === "job");

    $("panel-queue-setup").classList.add("hidden");
    $("side-panel-content").classList.add("hidden");
    $("panel-mode-config").classList.add("hidden");
    $("panel-mode-inspect").classList.add("hidden");

    if (sidebarMode === "setup") {
      if (mode === "encode") {
        $("panel-queue-setup").classList.remove("hidden");
        renderQueueSetupPanel(q, jobs);
      } else {
        $("panel-mode-config").classList.remove("hidden");
        renderModeConfigPanel(q, mode, jobs);
      }
    } else {
      if (mode === "encode") {
        $("side-panel-content").classList.remove("hidden");
        renderEncodeJobDetailsPanel(q, jobs);
      } else {
        $("panel-mode-inspect").classList.remove("hidden");
        renderModeInspectPanel(q, mode, jobs);
      }
    }
  }

  function renderQueueSetupPanel(q, jobs) {
    const selProf = $("sel-profile");
    selProf.innerHTML = `<option value="">Custom / Queue Settings</option>`;
    for (const p of snapshot.profiles) {
      const opt = document.createElement("option");
      opt.value = p.id;
      opt.textContent = p.name;
      if (q.profile_id === p.id) opt.selected = true;
      selProf.appendChild(opt);
    }

    const pendingEditStatuses = ["queued", "ready", "needs_attention", "interrupted", "failed", "canceled"];
    const subView = activeEncodeSubView(q);
    const queuedWaitJobs = jobs.filter((j) => j.status !== "listed" && pendingEditStatuses.includes(j.status));
    const checkedQueuedWait = queuedWaitJobs.filter((j) => queueCheckedIds.has(j.id)).length;
    const showApplyForQueue = subView === "queue" && queuedWaitJobs.length > 0;
    const btnApply = $("btn-apply-waiting");
    if (btnApply) {
      btnApply.classList.toggle("hidden", !showApplyForQueue);
      btnApply.disabled = !showApplyForQueue;
      if (showApplyForQueue) {
        btnApply.textContent = checkedQueuedWait > 0
          ? `Apply to ${checkedQueuedWait} selected in queue`
          : `Apply to ${queuedWaitJobs.length} in queue`;
      }
    }
    if ($("lbl-apply-waiting-hint")) {
      $("lbl-apply-waiting-hint").textContent = showApplyForQueue
        ? "Updates already-queued waiting items"
        : "Used automatically when adding to Queue";
    }

    const r = q.recipe;
    $("sel-family").value = r.family;
    $("sel-variant").value = r.variant;
    $("sel-codec").value = r.codec;
    $("sel-container").value = r.container;

    document.querySelectorAll("[data-seg]").forEach((grp) => {
      const key = grp.getAttribute("data-seg");
      grp.querySelectorAll(".seg-btn").forEach((btn) => {
        btn.classList.toggle("active", btn.getAttribute("data-val") === r[key]);
      });
    });

    const isRemux = r.family === "remux";
    $("wrap-encode-controls").classList.toggle("hidden", isRemux);
    $("badge-custom").classList.toggle("hidden", !r.is_custom);
    $("btn-reset-preset").classList.toggle("hidden", !r.is_custom);

    const crfMax = r.codec === "hevc" ? 51 : 63;
    $("lbl-crf-range").textContent = `0–${crfMax}`;
    $("inp-crf").max = crfMax;
    $("inp-crf").value = r.crf;
    $("rng-crf").max = crfMax;
    $("rng-crf").value = r.crf;

    const efforts = r.codec === "hevc" ? ["medium", "slow", "slower", "veryslow"] : ["6", "5", "4", "3"];
    const effortTitles = r.codec === "hevc"
      ? {
          medium: "Medium: Fastest HEVC encode, slightly larger files",
          slow: "Slow: Daily balance between speed and file size",
          slower: "Slower: Smaller files for overnight batches",
          veryslow: "Veryslow: Maximum storage savings at very slow speed",
        }
      : {
          "6": "P6: Fastest AV1 encode, slightly larger files",
          "5": "P5: Balanced encode speed and file size",
          "4": "P4: Smaller files (better storage efficiency, slower encode)",
          "3": "P3: Maximum storage savings (slowest encode, best overnight)",
        };
    const effPills = $("effort-pills");
    effPills.innerHTML = "";
    const selEff = $("sel-effort");
    selEff.innerHTML = "";
    for (const ef of efforts) {
      const opt = document.createElement("option");
      opt.value = ef;
      opt.textContent = ef;
      if (String(r.effort) === ef) opt.selected = true;
      selEff.appendChild(opt);

      const b = document.createElement("button");
      b.type = "button";
      b.className = "seg-btn" + (String(r.effort) === ef ? " active" : "");
      b.textContent = r.codec === "av1" ? `P${ef}` : ef.charAt(0).toUpperCase() + ef.slice(1);
      b.title = effortTitles[ef] || "";
      b.onclick = () => patchActiveQueueSettings((p) => { p.recipe.effort = ef; });
      effPills.appendChild(b);
    }

    const effortHelp = $("help-effort-box");
    if (effortHelp) {
      effortHelp.innerHTML = r.codec === "hevc"
        ? `<strong>Encoding Effort (Speed vs. Storage Space):</strong><br>At the same CRF quality, higher effort spends more CPU time to compress further for a <strong>smaller file</strong> (better storage efficiency).<br>• <strong>Medium</strong>: Faster encode, larger files<br>• <strong>Slow</strong>: Daily balance (good compression without long waits)<br>• <strong>Slower</strong>: Smaller files for overnight batches<br>• <strong>Veryslow</strong>: Tiny extra storage savings, much slower`
        : `<strong>Encoding Effort (Speed vs. Storage Space):</strong><br>At the same CRF quality, lower P-numbers spend more CPU time so the video takes <strong>less storage space</strong> (better compression efficiency).<br>• <strong>P6</strong>: Fastest encode, larger files<br>• <strong>P5</strong>: Balanced daily encode speed &amp; size<br>• <strong>P4</strong>: Better storage efficiency (smaller file, slower encode)<br>• <strong>P3</strong>: Maximum storage savings (very slow; best overnight)`;
    }

    const crfHelp = $("help-crf-box");
    if (crfHelp) {
      crfHelp.innerHTML = r.codec === "hevc"
        ? `<strong>HEVC (x265) CRF guide:</strong><br>• <strong>16–18</strong>: Archival / near-lossless (Anime BD, masters)<br>• <strong>19–21</strong>: Balanced sweet spot (sharp lines, big savings)<br>• <strong>22–24</strong>: Compact space-saver (slight softness)`
        : `<strong>AV1 (SVT-AV1) CRF guide:</strong><br>• <strong>20–24</strong>: Archival / high detail<br>• <strong>25–29</strong>: Balanced everyday compression<br>• <strong>30–34</strong>: Compact library storage`;
    }

    if ($("sel-tune")) {
      const isAv1 = r.codec === "av1";
      $("sel-tune").disabled = isAv1;
      $("sel-tune").value = isAv1 ? "" : (r.tune || "");
      $("sel-aq-mode").disabled = isAv1;
      $("sel-aq-mode").value = isAv1 ? "" : (r.aq_mode ? String(r.aq_mode) : "");
      $("chk-ten-bit").checked = Boolean(r.ten_bit);
      $("btn-anime-preset-quick").classList.toggle("hidden", isAv1);
    }

    const selNp = $("sel-named-preset");
    const prevNp = selNp.value;
    selNp.innerHTML = `<option value="">Load saved preset…</option>`;
    for (const np of snapshot.named_presets) {
      const opt = document.createElement("option");
      opt.value = np.id;
      opt.textContent = np.name;
      if (prevNp === np.id) opt.selected = true;
      selNp.appendChild(opt);
    }
    $("btn-delete-named-preset").classList.toggle("hidden", !selNp.value);

    const outCfg = { ...defaultOutputConfig(), ...(q.output_config || {}) };
    const isReplace = outCfg.mode === "replace_original";
    document.querySelectorAll("#seg-output-mode [data-out-mode]").forEach((btn) => {
      btn.classList.toggle("active", btn.getAttribute("data-out-mode") === outCfg.mode);
    });
    $("wrap-out-folder")?.classList.toggle("hidden", isReplace);
    $("wrap-out-replace")?.classList.toggle("hidden", !isReplace);
    $("wrap-cleanup-policy")?.classList.toggle("hidden", isReplace);
    if ($("sel-replace-behavior")) $("sel-replace-behavior").value = outCfg.replace_behavior || "auto_delete_original";
    if ($("inp-out-template") && document.activeElement !== $("inp-out-template")) {
      $("inp-out-template").value = outCfg.path_template || "";
    }
    if ($("inp-out-regex-find") && document.activeElement !== $("inp-out-regex-find")) {
      $("inp-out-regex-find").value = outCfg.regex_find || "";
    }
    if ($("inp-out-regex-replace") && document.activeElement !== $("inp-out-regex-replace")) {
      $("inp-out-regex-replace").value = outCfg.regex_replace || "";
    }
    const curTmpl = outCfg.path_template || "";
    document.querySelectorAll(".out-chip-btn[data-out-tmpl]").forEach((btn) => {
      btn.classList.toggle("active", (btn.getAttribute("data-out-tmpl") || "") === curTmpl);
    });

    $("lbl-dest-root").textContent = q.destination_root || "Same folder as source";
    $("btn-reset-dest-root")?.classList.toggle("hidden", !q.destination_root);
    const vol = findQueueVolumeInfo(q);
    $("lbl-dest-space").textContent = vol ? `${fmtBytes(vol.free_bytes)} free (${vol.mount_point})` : "Auto";
    if (vol && vol.total_bytes > 0) {
      const usedPct = Math.min(100, Math.max(4, Math.round(((vol.total_bytes - vol.free_bytes) / vol.total_bytes) * 100)));
      $("disk-bar-fill").style.width = `${usedPct}%`;
    }
    schedulePreflightPreview(q, outCfg);

    const keepOrigLater = isReplace
      ? (outCfg.replace_behavior || "auto_delete_original") === "keep_for_comparison"
      : q.cleanup_policy !== "trash_after_each_file";
    if ($("chk-keep-original-later")) $("chk-keep-original-later").checked = keepOrigLater;
    if ($("lbl-keep-original-sub")) {
      $("lbl-keep-original-sub").textContent = isReplace
        ? (keepOrigLater ? "Stages replacement so you can compare before swapping" : "Auto-replaces & removes original after verify")
        : (keepOrigLater ? "Keeps source files so you can compare & delete or revert later" : "Auto-moves verified originals to Trash");
    }

    $("sel-cleanup-policy").value = q.cleanup_policy;
    $("chk-min-savings").checked = q.min_savings_enabled;
    $("inp-min-savings-pct").value = q.min_savings_pct;
    if ($("inp-min-savings-mb") && document.activeElement !== $("inp-min-savings-mb")) {
      $("inp-min-savings-mb").value = q.min_savings_mb || 0;
    }
    document.querySelectorAll("[data-savings-preset]").forEach((btn) => {
      const [pVal, mVal] = (btn.getAttribute("data-savings-preset") || "").split(":").map(Number);
      btn.classList.toggle(
        "active",
        Boolean(q.min_savings_enabled) && Number(q.min_savings_pct) === pVal && Number(q.min_savings_mb || 0) === mVal
      );
    });
    const completedAll = jobs.filter((j) => j.status === "completed");
    const completedKept = completedAll.filter((j) => j.cleanup_outcome !== "trashed");
    const recoverableJobs = jobs.filter((j) => isPublishRecoverableJob(j));
    if ($("btn-side-review-originals")) {
      $("btn-side-review-originals").textContent = completedKept.length > 0
        ? `Choose / Delete Originals (${completedKept.length})…`
        : `Review Originals (${completedAll.length})…`;
      $("btn-side-review-originals").disabled = completedAll.length === 0;
    }
    if ($("btn-side-resolve-staged")) {
      $("btn-side-resolve-staged").classList.toggle("hidden", recoverableJobs.length === 0);
      $("btn-side-resolve-staged").textContent = `Compare Staged (${recoverableJobs.length})…`;
    }
    $("sel-priority").value = q.priority;
    $("sel-error-policy").value = q.error_policy;
    $("chk-recursive").checked = q.recursive_import;
    $("chk-keep-awake").checked = q.keep_awake;
    $("chk-full-decode").checked = q.full_decode_verify;
    $("lbl-advanced-summary").textContent = `${q.priority} · ${q.keep_awake ? "Keep awake" : "Allow sleep"} · ${q.error_policy === "continue" ? "Continue on error" : "Pause on error"}`;
  }

  function renderEncodeJobDetailsPanel(q, jobs) {
    const el = $("side-panel-content");
    const j = jobs.find((x) => x.id === selectedJobId) || jobs[0];
    if (!j) {
      el.innerHTML = `<div class="setup-card" style="text-align:center;padding:24px;"><span class="muted" style="font-size:12px;">Select a file to inspect its stream plan, output path, and FFmpeg command.</span></div>`;
      return;
    }

    const info = jobVideoInfo(j);
    const recoverable = isPublishRecoverableJob(j);
    const knownOut = knownJobOutputBytes(j);
    el.innerHTML = `
      <div class="setup-card">
        <span class="setup-kicker">Selected Job</span>
        <div style="font-size:12.5px;font-weight:600;word-break:break-all;">${escapeHtml(jobFileName(j))}</div>
        <div class="muted tabular-nums" style="font-size:11px;">${fmtBytes(j.input_bytes)} · ${fmtDuration(info.dur)} · ${escapeHtml(info.codec)} ${info.mbps > 0 ? info.mbps + " Mbps" : ""}</div>
        ${knownOut > 0 ? `<div class="tabular-nums" style="font-size:11.5px;font-weight:600;color:${j.status === "completed" ? "var(--ok)" : "var(--warn)"};">${j.staged_path && j.status !== "completed" ? "Staged output" : "Output"}: ${fmtBytes(knownOut)} · ${escapeHtml(fmtRatio(j.input_bytes, knownOut))}</div>` : ""}
        <div class="inline-row" style="gap:6px;">
          <button type="button" id="jd-preview" class="accent-pill-btn" style="flex:1;">Preview 15s</button>
          ${j.status === "encoding"
            ? `<button type="button" id="jd-live" class="btn btn-sm btn-secondary" style="flex:1;">Live View</button>`
            : `<button type="button" id="jd-fwd" class="btn btn-sm btn-secondary" style="flex:1;">Forward →</button>`}
        </div>
      </div>

      ${recoverable ? `
        <div class="setup-card" style="border-color:rgba(245,158,11,0.45);background:rgba(245,158,11,0.07);">
          <span class="setup-kicker">${j.error_stage === "confirm_replace" ? "Ready to Compare &amp; Finalize" : "Staged Output Preserved"}</span>
          <div style="font-size:11.5px;line-height:1.4;margin-bottom:6px;">${escapeHtml(j.error_message || "Encoded output is saved and waiting for your decision.")}</div>
          ${j.staged_path ? `<div class="mono muted" style="font-size:10px;word-break:break-all;margin-bottom:6px;">${escapeHtml(j.staged_path)}${j.staged_bytes ? ` (${fmtBytes(j.staged_bytes)})` : ""}</div>` : ""}
          <div class="inline-row" style="gap:6px;flex-wrap:wrap;">
            <button type="button" id="jd-resolve-staged" class="btn btn-sm btn-primary" style="flex:1;">Resolve / Save…</button>
            <button type="button" id="jd-reveal-staged" class="btn btn-sm btn-secondary">Finder</button>
          </div>
        </div>
      ` : ""}

      <div class="setup-card">
        <div class="setup-card-head">
          <span class="setup-kicker">Planned Output Path</span>
          ${["queued", "ready", "needs_attention", "interrupted", "failed", "canceled"].includes(j.status) ? `<button type="button" id="jd-dest" class="btn-link">Change</button>` : ""}
        </div>
        <div class="mono muted" style="font-size:11px;word-break:break-all;">${escapeHtml(j.destination_path)}</div>
      </div>

      ${j.plan ? `
        <div class="setup-card">
          <span class="setup-kicker">Explicit Stream Plan (${j.plan.tracks.length} tracks)</span>
          <div class="sidebar-panel-stack" style="gap:5px;">
            ${j.plan.tracks.map((t) => `
              <div style="font-size:11px;padding:6px 8px;border-radius:7px;background:var(--surface);border:1px solid var(--border);">
                <span class="mono">#${t.stream_index}</span> <strong>${escapeHtml(t.codec_type)}</strong> (${escapeHtml(t.codec_name)}) → ${escapeHtml(t.action)}
              </div>
            `).join("")}
          </div>
        </div>
      ` : ""}

      <div class="setup-card">
        <span class="setup-kicker">FFmpeg Command</span>
        <pre class="mono muted" style="font-size:10px;white-space:pre-wrap;word-break:break-all;margin:0;">${escapeHtml(j.plan?.printable_command || "Will be planned before encode")}</pre>
      </div>

      ${j.error_message || j.diagnostics ? `
        <div class="setup-card">
          <span class="setup-kicker">Error &amp; FFmpeg Log</span>
          ${j.error_message ? `<div style="font-size:11.5px;color:var(--err);word-break:break-word;margin-bottom:6px;">${escapeHtml(j.error_message)}</div>` : ""}
          ${j.diagnostics ? `
            <details>
              <summary class="btn-link" style="font-size:11px;cursor:pointer;">Show full FFmpeg output</summary>
              <pre class="mono muted" style="font-size:10px;white-space:pre-wrap;word-break:break-all;margin:6px 0 0;max-height:220px;overflow:auto;">${escapeHtml(j.diagnostics.split("\n").slice(-80).join("\n"))}</pre>
            </details>
          ` : ""}
        </div>
      ` : ""}
    `;

    el.querySelector("#jd-preview").onclick = () => openSamplePreviewModal(j);
    el.querySelector("#jd-live")?.addEventListener("click", () => openLivePreviewModal(j.id));
    el.querySelector("#jd-resolve-staged")?.addEventListener("click", () => openResolveStagedModal(j.id));
    el.querySelector("#jd-reveal-staged")?.addEventListener("click", () => invoke("reveal_staged_file", { jobId: j.id }).catch((e) => showToast(String(e), "warn")));
    el.querySelector("#jd-fwd")?.addEventListener("click", () => {
      openForwardModal([j.id], j.status === "needs_attention" ? "repair" : "explore", "selected file", j.status === "completed");
    });
    el.querySelector("#jd-dest")?.addEventListener("click", async () => {
      const picked = await dialog.save({ defaultPath: j.destination_path });
      if (picked) await invoke("update_pending_job", { jobId: j.id, patch: { destination_path: picked } });
    });
  }

  function renderModeConfigPanel(q, mode, jobs) {
    const el = $("panel-mode-config");
    const meta = activeTabMeta(q);

    if (mode === "explore") {
      const totalB = jobs.reduce((a, b) => a + (b.input_bytes || 0), 0);
      const protB = jobs.filter((j) => jobDecision(j) === "protected").reduce((a, b) => a + (b.input_bytes || 0), 0);
      const compB = jobs.filter((j) => ["compress_balanced", "compress_compact"].includes(jobDecision(j))).reduce((a, b) => a + (b.input_bytes || 0), 0);
      el.innerHTML = `
        <div class="setup-card">
          <span class="setup-kicker">Resource Bundle Summary</span>
          <div class="mono muted" style="font-size:11px;word-break:break-all;background:var(--surface);padding:7px;border-radius:7px;border:1px solid var(--border);">${escapeHtml(meta.resource_source || `${jobs.length} files attached`)}</div>
          <div class="seg-pair-grid tabular-nums">
            <div style="padding:7px;border-radius:8px;background:var(--surface);border:1px solid var(--border);">
              <div class="muted" style="font-size:10px;">Total Scanned</div>
              <div style="font-size:12.5px;font-weight:700;">${fmtBytes(totalB)}</div>
            </div>
            <div style="padding:7px;border-radius:8px;background:var(--surface);border:1px solid var(--border);">
              <div style="font-size:10px;color:var(--warn);">Protected ★</div>
              <div style="font-size:12.5px;font-weight:700;">${fmtBytes(protB)}</div>
            </div>
          </div>
          <div style="padding:8px;border-radius:8px;background:rgba(16,185,129,0.1);border:1px solid rgba(16,185,129,0.28);">
            <div style="font-size:10px;color:var(--ok);">Tagged for Compression</div>
            <div style="font-size:12px;font-weight:600;">${fmtBytes(compB)} selected</div>
          </div>
        </div>
        <div class="setup-card">
          <span class="setup-kicker">Pipeline Tip</span>
          <p class="muted" style="font-size:11.5px;line-height:1.45;margin:0;">Click any video to load real extracted storyboard frames in <strong>Inspect &amp; Decide</strong>. Mark key masters <strong>★ Keep</strong>, tag the rest <strong>Balanced</strong> or <strong>Compact</strong>, then click <strong>Forward →</strong> to send them straight to a Transcode tab.</p>
        </div>
      `;
    } else if (mode === "organize") {
      const ov = organizeOverview && organizeOverviewQueueId === q.id ? organizeOverview : null;
      const cacheStats = ov?.hash_cache || snapshot.hash_cache_stats || { entry_count: 0, total_hashed_bytes: 0, cache_bytes_estimate: 0 };
      const tags = ov?.available_tags || [];
      el.innerHTML = `
        <div class="setup-card">
          <span class="setup-kicker">Duplicate &amp; Similar Scan Rules</span>
          <label class="check-row-card" style="cursor:pointer;"><span class="check-title">Exact BLAKE3 + SHA-256 hash</span><input type="checkbox" id="cfg-ded-sha" class="switch-chk" ${dedupeAlsoSha256 ? "checked" : ""} /></label>
          <label class="check-row-card" style="cursor:pointer;"><span class="check-title">Perceptual match (≥88%)</span><input type="checkbox" id="cfg-ded-perc" class="switch-chk" ${dedupePerceptual ? "checked" : ""} /></label>
          <button type="button" id="cfg-ded-run" class="btn btn-sm btn-primary" ${dedupeScanning || jobs.length < 2 ? "disabled" : ""}>Run Duplicate Scan</button>
        </div>
        <div class="setup-card">
          <span class="setup-kicker">SQLite Hash Cache</span>
          <div class="muted tabular-nums" style="font-size:11.5px;">${cacheStats.entry_count || 0} cached files · ${fmtBytes(cacheStats.total_hashed_bytes || 0)} indexed (${fmtBytes(cacheStats.cache_bytes_estimate || 0)})</div>
          <button type="button" id="cfg-clear-cache" class="btn btn-sm btn-secondary" ${(cacheStats.entry_count || 0) === 0 ? "disabled" : ""}>Delete Hash Cache</button>
        </div>
        <div class="setup-card">
          <span class="setup-kicker">Tags in This Tab (${tags.length})</span>
          <div class="inline-row" style="gap:4px;flex-wrap:wrap;">
            ${tags.length > 0 ? tags.map((t) => `<span class="tag-chip">${escapeHtml(t)}</span>`).join("") : `<span class="muted" style="font-size:11px;">No tags yet — extract watermarks, group faces, or add tags manually.</span>`}
          </div>
        </div>
      `;
      el.querySelector("#cfg-ded-sha").onchange = (e) => { dedupeAlsoSha256 = e.target.checked; };
      el.querySelector("#cfg-ded-perc").onchange = (e) => { dedupePerceptual = e.target.checked; };
      el.querySelector("#cfg-ded-run").onclick = () => triggerTabDedupeScan(q);
      el.querySelector("#cfg-clear-cache").onclick = async () => {
        const removed = await invoke("clear_hash_cache");
        showToast(`Deleted ${removed} cached SQLite file hash entr${removed === 1 ? "y" : "ies"}.`, "info");
        await loadOrganizeOverview(q.id, true);
      };
    } else {
      el.innerHTML = `
        <div class="setup-card">
          <span class="setup-kicker">Repair Policy &amp; References</span>
          <div class="field-block">
            <div class="setup-row-between">
              <span class="field-label">Reference Videos (${meta.repair_refs.length})</span>
              <button type="button" id="rp-add-ref" class="btn-link">+ Add ref…</button>
            </div>
            <div id="rp-refs-list" class="sidebar-panel-stack" style="gap:4px;">
              ${meta.repair_refs.length === 0 ? `<span class="muted" style="font-size:11px;">None (recommended if moov is missing)</span>` : meta.repair_refs.map((p, idx) => `
                <div class="inline-row" style="justify-content:space-between;padding:4px 7px;border-radius:6px;background:var(--surface);border:1px solid var(--border);font-size:11px;">
                  <span class="truncate mono">${escapeHtml(p.split(/[\\/]/).pop())}</span>
                  <button type="button" class="btn-link" data-rm-ref="${idx}">×</button>
                </div>
              `).join("")}
            </div>
          </div>
          <label class="check-row-card" style="cursor:pointer;"><span class="check-title">Deep bitstream &amp; candidate scan</span><input type="checkbox" id="rp-deep" class="switch-chk" ${meta.repair_deep_scan ? "checked" : ""} /></label>
          <label class="check-row-card" style="cursor:pointer;"><span class="check-title">Prioritize video-only (omit audio)</span><input type="checkbox" id="rp-vonly" class="switch-chk" ${meta.repair_video_only ? "checked" : ""} /></label>
          <div class="setup-row-between">
            <span class="field-label">Timeout (s)</span>
            <input type="number" id="rp-timeout" min="15" max="3600" value="${meta.repair_timeout_secs || 300}" style="width:72px;" />
          </div>
        </div>
      `;
      el.querySelector("#rp-add-ref").onclick = async () => {
        const res = await dialog.open({ multiple: true });
        if (!res) return;
        const nextRefs = [...meta.repair_refs, ...(Array.isArray(res) ? res : [res])];
        await invoke("set_tab_workspace_meta", { queueId: q.id, meta: { ...meta, repair_refs: Array.from(new Set(nextRefs)) } });
      };
      el.querySelectorAll("[data-rm-ref]").forEach((b) => {
        b.onclick = () => {
          const idx = Number(b.getAttribute("data-rm-ref"));
          const nextRefs = meta.repair_refs.filter((_, i) => i !== idx);
          invoke("set_tab_workspace_meta", { queueId: q.id, meta: { ...meta, repair_refs: nextRefs } });
        };
      });
      const saveRepairMeta = () => {
        invoke("set_tab_workspace_meta", {
          queueId: q.id,
          meta: {
            ...meta,
            repair_deep_scan: el.querySelector("#rp-deep").checked,
            repair_video_only: el.querySelector("#rp-vonly").checked,
            repair_timeout_secs: Number(el.querySelector("#rp-timeout").value) || 300,
          },
        });
      };
      el.querySelector("#rp-deep").onchange = saveRepairMeta;
      el.querySelector("#rp-vonly").onchange = saveRepairMeta;
      el.querySelector("#rp-timeout").onchange = saveRepairMeta;
    }
  }

  function renderModeInspectPanel(q, mode, jobs) {
    const el = $("panel-mode-inspect");
    const j = jobs.find((x) => x.id === selectedJobId) || jobs[0];

    if (mode === "organize") {
      if (!j) {
        el.innerHTML = `<div class="setup-card" style="text-align:center;padding:24px;"><span class="muted" style="font-size:12px;">Select a file in Organize to preview or edit tags.</span></div>`;
        return;
      }
      const tags = (organizeOverview && organizeOverviewQueueId === q.id ? organizeOverview.job_tags?.[j.id] : []) || [];
      el.innerHTML = `
        <div class="setup-card">
          <span class="setup-kicker">Selected Resource</span>
          <div style="font-size:13px;font-weight:700;">${escapeHtml(jobFileName(j))}</div>
          <div class="mono muted" style="font-size:11px;word-break:break-all;">${escapeHtml(j.source_path)}</div>
          <div class="muted tabular-nums" style="font-size:11.5px;">${fmtBytes(j.input_bytes)} · ${isImagePath(j.source_path) ? "Image" : `${jobVideoInfo(j).res} · ${jobVideoInfo(j).dur}`}</div>
          <button type="button" id="org-ins-preview" class="btn btn-sm btn-primary">Preview ${isImagePath(j.source_path) ? "Image" : "Video"}</button>
        </div>
        <div class="setup-card">
          <span class="setup-kicker">Tags (${tags.length})</span>
          <div class="inline-row" style="gap:4px;flex-wrap:wrap;">
            ${tags.length > 0 ? tags.map((t) => `<span class="tag-chip">${escapeHtml(t)}<button type="button" class="tag-chip-x" data-ins-untag="${escapeHtml(t)}">×</button></span>`).join("") : `<span class="muted" style="font-size:11px;">No tags yet.</span>`}
          </div>
          <div class="inline-row" style="gap:6px;margin-top:4px;">
            <input type="text" id="org-ins-tag-inp" class="full-input" placeholder="Add tag…" />
            <button type="button" id="org-ins-tag-add" class="btn btn-sm btn-secondary">Add</button>
          </div>
        </div>
      `;
      el.querySelector("#org-ins-preview").onclick = () => openMediaPreviewModal(j);
      el.querySelectorAll("[data-ins-untag]").forEach((b) => {
        b.onclick = async () => {
          await invoke("tab_untag_resource", { jobId: j.id, tagName: b.getAttribute("data-ins-untag") });
          await loadOrganizeOverview(q.id, true);
        };
      });
      el.querySelector("#org-ins-tag-add").onclick = async () => {
        const val = el.querySelector("#org-ins-tag-inp").value.trim();
        if (!val) return;
        await invoke("tab_tag_resources", { jobIds: [j.id], tagNames: [val] });
        await loadOrganizeOverview(q.id, true);
      };
      return;
    }

    if (!j) {
      el.innerHTML = `<div class="setup-card" style="text-align:center;padding:24px;"><span class="muted" style="font-size:12px;">Select an item on the left to inspect it.</span></div>`;
      return;
    }

    if (mode === "repair") {
      const rState = snapshot.tab_repair_items?.[j.id];
      const diag = rState?.diagnosis;
      const rep = rState?.report;
      const protoBase = navigator.userAgent.includes("Windows") ? "http://preview.localhost" : "preview://localhost";
      el.innerHTML = `
        <div class="setup-card">
          <span class="setup-kicker">Repair Diagnosis</span>
          <div style="font-size:12.5px;font-weight:600;word-break:break-all;">${escapeHtml(jobFileName(j))}</div>
          ${diag ? `
            <div class="muted tabular-nums" style="font-size:11px;">
              Size: ${fmtBytes(diag.actual_file_size)} · SHA-256: <span class="mono">${escapeHtml((diag.sha256 || "").slice(0, 14))}…</span>
            </div>
            ${diag.detected_issues?.length ? `<ul style="margin:4px 0 0 16px;padding:0;font-size:11px;color:var(--warn);">${diag.detected_issues.map((x) => `<li>${escapeHtml(x)}</li>`).join("")}</ul>` : ""}
            ${diag.atoms?.length ? `<div class="muted mono" style="font-size:10.5px;margin-top:4px;">Atoms: ${diag.atoms.slice(0, 8).map((a) => `${a.box_type}(${fmtBytes(a.size)})`).join(" → ")}</div>` : ""}
          ` : `<p class="muted" style="font-size:11.5px;margin:0;">Click <strong>Diagnose</strong> or <strong>Run Repair</strong> to inspect MP4 atoms and recover streams.</p>`}
        </div>
        ${rState?.preview_sheet_filename ? `
          <div class="setup-card">
            <span class="setup-kicker">Recovered Contact Sheet</span>
            <img src="${protoBase}/${encodeURIComponent(rState.preview_sheet_filename)}" style="width:100%;border-radius:8px;border:1px solid var(--border);" alt="Recovered contact sheet" />
          </div>
        ` : ""}
        ${rep ? `
          <div class="setup-card">
            <span class="setup-kicker">Recovery Report</span>
            <div style="font-size:11.5px;">Strategy: <strong>${escapeHtml(rep.selected_strategy || "—")}</strong></div>
            <div class="muted tabular-nums" style="font-size:11px;">Frames: ${rep.decoded_frames ?? "—"} · Duration: ${fmtDuration(rep.recovered_duration_secs || 0)} · Integrity: ${rep.source_checksum_verified ? "Original untouched ✓" : "—"}</div>
            <div class="inline-row" style="gap:6px;margin-top:4px;">
              <button type="button" id="rep-exp-json" class="btn btn-sm btn-secondary">Export JSON</button>
              <button type="button" id="rep-exp-txt" class="btn btn-sm btn-secondary">Export TXT</button>
            </div>
          </div>
        ` : ""}
      `;
      el.querySelector("#rep-exp-json")?.addEventListener("click", async () => {
        const dest = await dialog.save({ defaultPath: `${jobFileName(j)}.recovery.json` });
        if (dest) invoke("export_tab_repair_report", { jobId: j.id, destPath: dest, format: "json" });
      });
      el.querySelector("#rep-exp-txt")?.addEventListener("click", async () => {
        const dest = await dialog.save({ defaultPath: `${jobFileName(j)}.recovery.txt` });
        if (dest) invoke("export_tab_repair_report", { jobId: j.id, destPath: dest, format: "txt" });
      });
      return;
    }

    // Explore Inspector with REAL 6-Frame Storyboard via get_comparison_frame!
    const dec = jobDecision(j);
    const info = jobVideoInfo(j);
    const stamps = [0.10, 0.25, 0.40, 0.60, 0.75, 0.90];
    const cachedUrls = storyboardCache.get(j.id);
    const sbErr = storyboardErrorByJob.get(j.id);

    el.innerHTML = `
      <div class="setup-card">
        <div class="setup-card-head">
          <span class="setup-kicker">6-Frame Scene Preview</span>
          <div class="inline-row" style="gap:8px;">
            ${sbErr ? `<button type="button" id="ins-sb-retry" class="btn-link">Retry Frames</button>` : ""}
            <button type="button" id="ins-preview-15" class="btn-link">15s Compare</button>
          </div>
        </div>
        <div class="storyboard-grid">
          ${stamps.map((pct, i) => `
            <div class="storyboard-cell">
              ${cachedUrls && cachedUrls[i] ? `<img src="${cachedUrls[i]}" alt="Frame ${Math.round(pct * 100)}%" />` : `<div style="width:100%;height:100%;display:flex;align-items:center;justify-content:center;color:#71717A;font-size:10px;">${sbErr ? "Unavailable" : "Loading…"}</div>`}
              <span class="storyboard-ts">${Math.round(pct * 100)}%</span>
            </div>
          `).join("")}
        </div>
        ${sbErr ? `<div class="muted" style="font-size:10.5px;">Preview frame skipped: ${escapeHtml(sbErr)}</div>` : ""}
        <div>
          <div style="font-size:12px;font-weight:600;word-break:break-all;">${escapeHtml(jobFileName(j))}</div>
          <div class="muted tabular-nums" style="font-size:11px;margin-top:2px;">${fmtBytes(j.input_bytes)} · ${fmtDuration(info.dur)} · ${escapeHtml(info.codec)} ${info.mbps > 0 ? info.mbps + " Mbps" : ""}</div>
        </div>
      </div>

      <div class="setup-card">
        <span class="setup-kicker">Decision for This Video</span>
        <button type="button" data-ins-dec="protected" class="decision-btn ${dec === "protected" ? "active" : ""}">
          <span>★ Protect &amp; Keep Original</span><span class="muted" style="font-size:10px;">Lock file</span>
        </button>
        <button type="button" data-ins-dec="compress_balanced" class="decision-btn ${dec === "compress_balanced" ? "active" : ""}">
          <span>Compress · Balanced</span><span class="muted" style="font-size:10px;">HEVC CRF 20</span>
        </button>
        <button type="button" data-ins-dec="compress_compact" class="decision-btn ${dec === "compress_compact" ? "active" : ""}">
          <span>Compress · Compact (Max GB)</span><span class="muted" style="font-size:10px;">AV1 CRF 28</span>
        </button>
        <button type="button" data-ins-dec="repair" class="decision-btn ${dec === "repair" ? "active" : ""}">
          <span>Needs Repair</span><span class="muted" style="font-size:10px;">Fix header</span>
        </button>
        <button type="button" id="ins-fwd-one" class="btn btn-sm btn-primary" style="width:100%;margin-top:4px;">Forward This File to Another Tab →</button>
      </div>
    `;

    el.querySelector("#ins-sb-retry")?.addEventListener("click", () => {
      storyboardErrorByJob.delete(j.id);
      storyboardCache.delete(j.id);
      renderSidebar();
    });
    el.querySelector("#ins-preview-15").onclick = () => openSamplePreviewModal(j);
    el.querySelector("#ins-fwd-one").onclick = () => openForwardModal([j.id], dec === "repair" ? "repair" : "encode", "selected file", false);
    el.querySelectorAll("[data-ins-dec]").forEach((b) => {
      b.onclick = () => {
        const val = b.getAttribute("data-ins-dec");
        invoke("set_job_decision", { jobId: j.id, decision: dec === val ? "unreviewed" : val });
      };
    });

    if (!cachedUrls && !sbErr && !storyboardInflight.has(j.id)) {
      loadRealStoryboardFrames(j, info.dur, stamps);
    }
  }

  async function loadRealStoryboardFrames(job, durSecs, stamps) {
    storyboardInflight.add(job.id);
    const dur = Math.max(2, durSecs || 12);
    const urls = [];
    let firstErr = null;
    try {
      for (let i = 0; i < stamps.length; i++) {
        const frac = stamps[i];
        try {
          const ts = Math.min(dur - 0.2, Math.max(0.1, dur * frac));
          const bytes = await invoke("get_comparison_frame", {
            mediaPath: job.source_path,
            timestampSecs: ts,
            fullResolution: false,
            jobId: job.id,
          });
          urls.push(URL.createObjectURL(new Blob([new Uint8Array(bytes)], { type: "image/jpeg" })));
        } catch (err) {
          if (i === 0) {
            firstErr = String(err || "Unable to decode frame");
            break;
          }
          urls.push("");
        }
      }
      if (urls.some(Boolean)) {
        storyboardErrorByJob.delete(job.id);
        storyboardCache.set(job.id, urls);
      } else if (firstErr) {
        storyboardErrorByJob.set(job.id, firstErr);
      }
      if (selectedJobId === job.id) renderSidebar();
    } finally {
      storyboardInflight.delete(job.id);
    }
  }

  function renderFooter() {
    const q = activeQueue();
    const dot = $("tool-dot");
    const ts = snapshot.tools;
    if (ts.discovered && ts.capabilities) {
      const codecs = ts.capabilities.available_codecs.map((c) => c.toUpperCase()).join(" + ") || "Remux";
      dot.className = "dot ok";
      $("tool-label").textContent = `FFmpeg ready · ${codecs}`;
    } else {
      dot.className = "dot err";
      $("tool-label").textContent = "Locate FFmpeg";
    }

    const activeJob = snapshot.jobs.find((j) => j.status === "encoding");
    if (snapshot.power_assertion_active || activeJob) {
      $("lbl-power-status").textContent = activeJob
        ? `Encoding ${jobFileName(activeJob)}`
        : "Awake assertion active";
      $("footer-awake-badge").classList.remove("hidden");
    } else {
      $("lbl-power-status").textContent = `Idle · ${snapshot.queues.length} workspace tab${snapshot.queues.length === 1 ? "" : "s"}`;
      $("footer-awake-badge").classList.add("hidden");
    }
    $("lbl-scheduler-status").textContent = snapshot.scheduler_busy_reason || "";
  }

  // =========================================================================
  // 6. FORWARD MODAL & EXISTING FEATURE MODALS
  // =========================================================================
  function getDefaultForwardPlan(q, jobs) {
    const mode = activeMode(q);
    if (mode === "explore") {
      const comp = jobs.filter((j) => ["compress_balanced", "compress_compact"].includes(jobDecision(j)));
      if (comp.length > 0) return { jobIds: comp.map((j) => j.id), targetMode: "encode", label: "clips tagged for compression", useOutputFile: false };
      const rep = jobs.filter((j) => jobDecision(j) === "repair");
      if (rep.length > 0) return { jobIds: rep.map((j) => j.id), targetMode: "repair", label: "clips tagged for repair", useOutputFile: false };
      const sel = jobs.find((j) => j.id === selectedJobId);
      const nonProt = jobs.filter((j) => jobDecision(j) !== "protected");
      const pick = sel ? [sel] : nonProt;
      return { jobIds: pick.map((j) => j.id), targetMode: "encode", label: "selected clips", useOutputFile: false };
    }
    if (mode === "repair") {
      const repDone = jobs.filter((j) => {
        const st = snapshot.tab_repair_items?.[j.id]?.status;
        return ["recovered", "partial_recovery"].includes(st);
      });
      if (repDone.length > 0) return { jobIds: repDone.map((j) => j.id), targetMode: "encode", label: "verified repaired outputs", useOutputFile: true };
      return { jobIds: jobs.map((j) => j.id), targetMode: "encode", label: "clips", useOutputFile: false };
    }
    if (mode === "organize") {
      const s = getOrgSelectedSet(q.id);
      if (s.size > 0) {
        const kept = jobs.filter((j) => !s.has(j.id));
        if (kept.length > 0) return { jobIds: kept.map((k) => k.id), targetMode: "encode", label: "organized items", useOutputFile: false };
      }
      return { jobIds: jobs.map((j) => j.id), targetMode: "encode", label: "collection items", useOutputFile: false };
    }
    // encode mode
    const done = jobs.filter((j) => j.status === "completed");
    if (done.length > 0) return { jobIds: done.map((j) => j.id), targetMode: "explore", label: "completed outputs", useOutputFile: true };
    const review = jobs.filter((j) => j.status === "needs_attention");
    if (review.length > 0) return { jobIds: review.map((j) => j.id), targetMode: "repair", label: "clips needing repair", useOutputFile: false };
    return { jobIds: jobs.map((j) => j.id), targetMode: "explore", label: "queue clips", useOutputFile: false };
  }

  function openForwardModal(customJobIds = null, targetMode = null, customLabel = null, useOutputFile = null) {
    const q = activeQueue();
    if (!q) return;
    const jobs = activeQueueJobs();
    const def = getDefaultForwardPlan(q, jobs);
    const jobIds = customJobIds || def.jobIds;
    const destMode = targetMode || def.targetMode;
    const label = customLabel || def.label;
    const useOut = useOutputFile !== null ? useOutputFile : def.useOutputFile;
    if (!jobIds || jobIds.length === 0) {
      return showToast("Select, tag, or finish at least one file to forward it.", "warn");
    }

    const chosenJobs = jobIds.map((id) => snapshot.jobs.find((j) => j.id === id)).filter(Boolean);
    const otherTabs = snapshot.queues.filter((oq) => oq.id !== q.id);
    const preferredExisting = otherTabs.find((oq) => activeMode(oq) === destMode);
    const defaultNewName = destMode === "encode" ? `${q.name} · Compress` : destMode === "repair" ? `${q.name} · Repair` : destMode === "organize" ? `${q.name} · Organize` : `${q.name} · Explore`;

    const wrap = document.createElement("div");
    wrap.className = "sidebar-panel-stack";
    wrap.innerHTML = `
      <div class="muted" style="font-size:12px;">Forwarding <strong>${chosenJobs.length}</strong> ${escapeHtml(label)} from "${escapeHtml(q.name)}"</div>
      <div style="max-height:150px;overflow-y:auto;padding:8px;border-radius:10px;background:var(--surface-2);border:1px solid var(--border);display:flex;flex-direction:column;gap:5px;">
        ${chosenJobs.map((j) => `
          <div class="inline-row" style="justify-content:space-between;font-size:11.5px;">
            <span class="truncate" style="font-weight:500;">${escapeHtml(useOut && snapshot.tab_repair_items?.[j.id]?.output_path ? snapshot.tab_repair_items[j.id].output_path.split(/[\\/]/).pop() : jobFileName(j))}</span>
            <span class="muted tabular-nums">${fmtBytes(j.input_bytes)}</span>
          </div>
        `).join("")}
      </div>
      <div class="field-block">
        <label class="field-label" for="fwd-target-sel">Destination Tab</label>
        <select id="fwd-target-sel" class="full-input">
          ${otherTabs.map((ot) => `<option value="${escapeHtml(ot.id)}" ${preferredExisting?.id === ot.id ? "selected" : ""}>Existing: ${escapeHtml(ot.name)} (${(MODE_META[activeMode(ot)] || MODE_META.encode).label})</option>`).join("")}
          <option value="__new__" ${!preferredExisting ? "selected" : ""}>+ Create New ${(MODE_META[destMode] || MODE_META.encode).fullLabel} Tab…</option>
        </select>
      </div>
      <div id="fwd-new-row" class="${preferredExisting ? "hidden" : ""} seg-pair-grid">
        <div class="field-block">
          <label class="field-label" for="fwd-new-name">New Tab Name</label>
          <input id="fwd-new-name" class="full-input" type="text" value="${escapeHtml(defaultNewName)}" />
        </div>
        <div class="field-block">
          <label class="field-label" for="fwd-new-mode">Action Mode</label>
          <select id="fwd-new-mode" class="full-input">
            <option value="encode" ${destMode === "encode" ? "selected" : ""}>Transcode Queue</option>
            <option value="repair" ${destMode === "repair" ? "selected" : ""}>Repair Videos</option>
            <option value="organize" ${destMode === "organize" ? "selected" : ""}>Organize Collection</option>
            <option value="explore" ${destMode === "explore" ? "selected" : ""}>Explore &amp; Triage</option>
          </select>
        </div>
      </div>
    `;

    const sel = wrap.querySelector("#fwd-target-sel");
    const newRow = wrap.querySelector("#fwd-new-row");
    sel.onchange = () => newRow.classList.toggle("hidden", sel.value !== "__new__");

    openModalEl("Forward Resources to Tab", wrap, [
      { label: "Cancel", cls: "btn", onClick: closeModal },
      {
        label: "Forward & Open Tab",
        cls: "btn btn-primary",
        onClick: async () => {
          const isNew = sel.value === "__new__";
          try {
            const dest = await invoke("forward_resources_to_tab", {
              fromQueueId: q.id,
              targetQueueId: isNew ? null : sel.value,
              newTabName: isNew ? wrap.querySelector("#fwd-new-name").value : null,
              newTabMode: isNew ? wrap.querySelector("#fwd-new-mode").value : null,
              jobIds,
              useOutputFile: Boolean(useOut),
            });
            closeModal();
            showToast(`Forwarded ${chosenJobs.length} item${chosenJobs.length === 1 ? "" : "s"} to "${dest.name}"`, "success");
          } catch (err) {
            showToast(String(err), "warn");
          }
        },
      },
    ]);
  }

  function openIconShowcaseModal() {
    const wrap = document.createElement("div");
    wrap.className = "sidebar-panel-stack";
    wrap.innerHTML = `
      <div class="seg-pair-grid">
        <div style="border-radius:14px;background:#121212;border:1px solid rgba(255,255,255,0.1);padding:20px;display:flex;flex-direction:column;align-items:center;gap:10px;">
          <div style="width:96px;height:96px;display:flex;align-items:center;justify-content:center;"><img src="${APP_ICON_PATH}" alt="Media Shack" style="width:100%;height:100%;object-fit:contain;" /></div>
          <span style="font-size:11px;color:#A1A1AA;">In-app · dark</span>
        </div>
        <div style="border-radius:14px;background:#F4F4F2;border:1px solid #E4E4E2;padding:20px;display:flex;flex-direction:column;align-items:center;gap:10px;">
          <div style="width:96px;height:96px;display:flex;align-items:center;justify-content:center;"><img src="${APP_ICON_PATH}" alt="Media Shack" style="width:100%;height:100%;object-fit:contain;" /></div>
          <span style="font-size:11px;color:#52525B;">In-app · light</span>
        </div>
      </div>
      <div class="setup-row-between" style="padding:10px;border-radius:10px;background:var(--surface-2);border:1px solid var(--border);">
        <span class="muted" style="font-size:12px;">Transparent Media Shack mark (SVG)</span>
        <button type="button" id="ic-dl-btn" class="btn btn-sm btn-primary">Save SVG…</button>
      </div>
    `;
    wrap.querySelector("#ic-dl-btn").onclick = async () => {
      const a = document.createElement("a");
      a.href = APP_ICON_PATH;
      a.download = "media-shack-icon.svg";
      document.body.appendChild(a);
      a.click();
      a.remove();
      showToast("Saved media-shack-icon.svg", "success");
    };
    openModalEl("Media Shack — App Icon", wrap, [{ label: "Done", cls: "btn btn-primary", onClick: closeModal }]);
  }

  // Import & Staging Flow
  let latestImportProgress = null;
  function updateScanProgressDom() {
    const wrap = $("import-scan-progress-box");
    if (!wrap || !latestImportProgress) return;
    const p = latestImportProgress;
    const titleEl = wrap.querySelector("#scan-prog-title");
    const subEl = wrap.querySelector("#scan-prog-sub");
    const fillEl = wrap.querySelector("#scan-prog-fill");
    const pct = p.total > 0 ? Math.min(100, Math.round((p.probed / p.total) * 100)) : 28;
    if (p.phase === "discovering") {
      if (titleEl) titleEl.textContent = `Discovering files… Found ${p.discovered} item${p.discovered === 1 ? "" : "s"}`;
      if (fillEl) fillEl.style.width = `${Math.min(45, 10 + Math.min(35, p.discovered))}%`;
    } else if (p.phase === "loading") {
      if (titleEl) titleEl.textContent = `Loading ${p.probed} / ${p.total} discovered files (stats run asynchronously)…`;
      if (fillEl) fillEl.style.width = `${pct}%`;
    } else {
      if (titleEl) titleEl.textContent = `Probing stats ${p.probed} / ${p.total} (${p.discovered} discovered)…`;
      if (fillEl) fillEl.style.width = `${pct}%`;
    }
    if (subEl) subEl.textContent = p.current_file || "Scanning directories…";
  }

  async function startImportFlow(paths) {
    const q = activeQueue();
    if (!q || !paths || paths.length === 0) return;
    const mode = activeMode(q);
    latestImportProgress = { phase: "discovering", discovered: 0, probed: 0, total: 0, current_file: "Scanning folders…" };
    const scanBox = document.createElement("div");
    scanBox.id = "import-scan-progress-box";
    scanBox.className = "sidebar-panel-stack";
    scanBox.innerHTML = `
      <div id="scan-prog-title" style="font-size:13px;font-weight:600;">Discovering media for "${escapeHtml(q.name)}"…</div>
      <div class="progress-track"><div id="scan-prog-fill" class="progress-fill" style="width:12%;"></div></div>
      <div id="scan-prog-sub" class="mono muted truncate" style="font-size:11px;">Starting scan…</div>
    `;
    openModalEl("Scanning media…", scanBox, [
      { label: "Cancel scan", cls: "btn", onClick: async () => { await invoke("cancel_import_scan"); closeModal(); } },
    ]);
    try {
      const scan = await invoke("start_import_scan", {
        queueId: q.id,
        paths,
        recursive: q.recursive_import,
        destinationRootOverride: q.destination_root,
        deferProbe: true,
      });
      if (scan.canceled) return closeModal();

      // In Repair mode, include even unreadable/damaged containers so user can diagnose/recover them
      if (mode === "repair") {
        scan.items.forEach((it) => { if (!it.duplicate_in_queue) it.include = true; });
      }
      stagingState = scan;

      // Unified Table / Workspace Flow: always load discovered items directly & compute stats async
      const chosen = scan.items.filter((i) => i.include).map((i) => ({
        source_path: i.source_path,
        source_rel_path: i.source_rel_path,
        source_root: i.source_root,
        destination_path: i.destination_path,
        input_bytes: i.input_bytes,
        probe: i.probe,
        plan: i.plan,
        unreadable_error: i.unreadable_error,
      }));
      if (chosen.length > 0) {
        await invoke("commit_staged_import", {
          queueId: scan.queue_id,
          destinationRoot: scan.destination_root,
          recipe: scan.recipe,
          items: chosen,
        });
        closeModal();
        showToast(
          mode === "encode"
            ? `Loaded ${chosen.length} file${chosen.length === 1 ? "" : "s"} into table — check rows or apply criteria to queue.`
            : `Loaded ${chosen.length} file${chosen.length === 1 ? "" : "s"} into "${q.name}" — computing media stats in background.`,
          "success"
        );
        return;
      }
      closeModal();
      showToast(`No new files found to attach (${scan.skipped_count} skipped).`, "info");
    } catch (err) {
      openModal("Import Error", `<p>${escapeHtml(String(err))}</p>`, [{ label: "Close", cls: "btn btn-primary", onClick: closeModal }]);
    }
  }

  function renderStagingModal() {
    const s = stagingState;
    if (!s) return;
    const isRepairMode = activeMode(activeQueue()) === "repair";
    let sortBy = "name";
    const draw = () => {
      const sorted = [...s.items].sort((a, b) => sortBy === "size" ? b.input_bytes - a.input_bytes : sortBy === "bitrate" ? (b.bit_rate || 0) - (a.bit_rate || 0) : a.source_rel_path.localeCompare(b.source_rel_path));
      const includedCount = s.items.filter((i) => i.include).length;
      const body = document.createElement("div");
      body.innerHTML = `
        <div class="setup-row-between" style="flex-wrap:wrap;margin-bottom:10px;">
          <div>
            <strong>Tab:</strong> ${escapeHtml(s.queue_name)}
            <div class="muted" style="font-size:12px;margin-top:2px;">Dest: <span class="mono">${escapeHtml(s.destination_root)}</span> <button id="stg-dest-btn" class="btn-link" type="button">Change…</button></div>
          </div>
          <label class="inline-row" style="font-size:12px;"><span>Sort:</span>
            <select id="stg-sort" class="compact-sel">
              <option value="name" ${sortBy === "name" ? "selected" : ""}>Name</option>
              <option value="size" ${sortBy === "size" ? "selected" : ""}>Largest</option>
              <option value="bitrate" ${sortBy === "bitrate" ? "selected" : ""}>Bitrate</option>
            </select>
          </label>
        </div>
        <table class="table-simple">
          <thead><tr><th>Add</th><th>File</th><th>Codec / Bitrate</th><th>Size</th><th>Status</th></tr></thead>
          <tbody id="stg-tbody"></tbody>
        </table>`;
      const tbody = body.querySelector("#stg-tbody");
      for (const it of sorted) {
        const tr = document.createElement("tr");
        const stNotes = [];
        if (it.duplicate_in_queue) stNotes.push("Already in tab");
        if (it.unreadable_error) stNotes.push(it.unreadable_error);
        else if (it.plan && !it.plan.is_ready) stNotes.push("Needs review");
        const disableChk = it.unreadable_error && !isRepairMode;
        tr.innerHTML = `<td><input type="checkbox" ${it.include ? "checked" : ""} ${disableChk ? "disabled" : ""}/></td>
          <td><div class="truncate" style="max-width:250px;">${escapeHtml(it.source_rel_path)}</div></td>
          <td>${escapeHtml(it.current_codec || "—")} · ${it.bit_rate ? Math.round(it.bit_rate / 1000) + " kbps" : "—"}</td>
          <td class="tabular-nums">${fmtBytes(it.input_bytes)}</td>
          <td>${escapeHtml(stNotes.join("; ") || "Ready")}</td>`;
        tr.querySelector("input").addEventListener("change", (e) => { it.include = e.target.checked; draw(); });
        tbody.appendChild(tr);
      }
      body.querySelector("#stg-dest-btn").onclick = async () => {
        const dir = await dialog.open({ directory: true, defaultPath: s.destination_root });
        if (dir) { s.destination_root = dir; draw(); }
      };
      body.querySelector("#stg-sort").onchange = (e) => { sortBy = e.target.value; draw(); };
      openModalEl(`Attach Resources (${includedCount} of ${s.items.length})`, body, [
        { label: "Cancel", cls: "btn", onClick: closeModal },
        {
          label: `Add ${includedCount} files to ${s.queue_name}`,
          cls: "btn btn-primary",
          disabled: includedCount === 0,
          onClick: async () => {
            const chosen = s.items.filter((i) => i.include).map((i) => ({
              source_path: i.source_path, source_rel_path: i.source_rel_path, source_root: i.source_root,
              destination_path: i.destination_path, input_bytes: i.input_bytes, probe: i.probe, plan: i.plan, unreadable_error: i.unreadable_error,
            }));
            await invoke("commit_staged_import", { queueId: s.queue_id, destinationRoot: s.destination_root, recipe: s.recipe, items: chosen });
            closeModal();
          },
        },
      ]);
    };
    draw();
  }

  // Settings & Recipe Helpers
  function checkRecipeCustom(r) {
    if (r.family === "remux") return false;
    const defaults = { "best:hevc": [17, "slower"], "balanced:hevc": [20, "slow"], "best:av1": [22, "3"], "balanced:av1": [27, "5"] }[`${r.variant}:${r.codec}`];
    const hasCustomTuning = Boolean(r.tune) || (r.ten_bit === false) || Boolean(r.aq_mode);
    return (defaults ? (Number(r.crf) !== defaults[0] || String(r.effort) !== defaults[1]) : false) || hasCustomTuning;
  }

  function applyCodecDefaults(r) {
    if (r.family === "remux") {
      r.crf = 0; r.effort = "none"; r.tune = null; r.ten_bit = false; r.aq_mode = null; r.is_custom = false;
      return;
    }
    const defaults = { "best:hevc": [17, "slower"], "balanced:hevc": [20, "slow"], "best:av1": [22, "3"], "balanced:av1": [27, "5"] }[`${r.variant}:${r.codec}`];
    if (defaults) { r.crf = defaults[0]; r.effort = defaults[1]; }
    r.ten_bit = true;
    if (r.codec === "av1") { r.tune = null; r.aq_mode = null; }
    r.is_custom = checkRecipeCustom(r);
  }

  async function patchActiveQueueSettings(mutator) {
    const q = activeQueue();
    if (!q) return;
    const patch = {
      recipe: { ...q.recipe }, priority: q.priority, recursive_import: q.recursive_import, destination_root: q.destination_root,
      output_config: { ...defaultOutputConfig(), ...(q.output_config || {}) },
      keep_awake: q.keep_awake, error_policy: q.error_policy, min_savings_enabled: q.min_savings_enabled, min_savings_pct: q.min_savings_pct, min_savings_mb: q.min_savings_mb || 0,
      cleanup_policy: q.cleanup_policy, full_decode_verify: q.full_decode_verify,
    };
    mutator(patch);
    patch.recipe.is_custom = checkRecipeCustom(patch.recipe);
    await invoke("update_queue_settings", { queueId: q.id, patch });
  }

  function statusLabel(st) {
    return { listed: "Ready", queued: "Queued", probing: "Probing", ready: "In Queue", needs_attention: "Needs review", encoding: "Encoding", verifying: "Verifying", publishing: "Publishing", completed: "Verified", below_savings_target: "Kept original (<savings)", failed: "Failed", canceled: "Canceled", interrupted: "Interrupted" }[st] || st;
  }
  function statusBadgeClass(st) {
    if (st === "completed") return "badge-ok";
    if (["encoding", "verifying", "publishing"].includes(st)) return "badge-active";
    if (st === "failed") return "badge-err";
    if (["needs_attention", "interrupted", "below_savings_target"].includes(st)) return "badge-warn";
    return "";
  }
  function cleanupOutcomeLabel(co) {
    return { none: "Original kept", kept: "Original kept", pending: "Pending review", trashed: "Moved to Trash", skipped: "Cleanup skipped", declined: "Kept by user", uncertain: "Review cleanup", failed: "Cleanup failed" }[co] || co;
  }

  // Shared Modal Utilities + Preview / Review / Live / Tools / Profiles
  function openModal(title, html, buttons, opts) {
    const div = document.createElement("div");
    div.innerHTML = html;
    openModalEl(title, div, buttons, opts);
  }
  function openModalEl(title, bodyEl, buttons, opts = {}) {
    const root = $("modal-root");
    const box = $("modal-box");
    const wide = Boolean(opts && opts.wide);
    const keepExpanded = !root.classList.contains("hidden") && wide && box.classList.contains("modal-preview") && box.classList.contains("modal-expanded");
    box.classList.toggle("modal-preview", wide);
    box.classList.toggle("modal-expanded", keepExpanded);
    box.innerHTML = "";
    const head = document.createElement("div");
    head.className = "modal-head";
    head.innerHTML = `<h2>${escapeHtml(title)}</h2>`;
    const headActions = document.createElement("div");
    headActions.className = "modal-head-actions";
    if (wide) {
      const expBtn = document.createElement("button");
      expBtn.type = "button";
      expBtn.className = "btn btn-ghost btn-sm";
      expBtn.title = "Toggle larger / fullscreen preview";
      const syncExpLabel = () => {
        const exp = box.classList.contains("modal-expanded");
        expBtn.textContent = exp ? "⤡ Restore" : "⤢ Expand";
      };
      syncExpLabel();
      expBtn.onclick = () => {
        box.classList.toggle("modal-expanded");
        syncExpLabel();
      };
      headActions.appendChild(expBtn);
    }
    const xBtn = document.createElement("button");
    xBtn.type = "button"; xBtn.className = "btn btn-ghost btn-sm"; xBtn.textContent = "×"; xBtn.onclick = closeModal;
    headActions.appendChild(xBtn);
    head.appendChild(headActions);
    const body = document.createElement("div");
    body.className = "modal-body";
    body.appendChild(bodyEl);
    const foot = document.createElement("div");
    foot.className = "modal-foot";
    for (const b of buttons) {
      const btn = document.createElement("button");
      btn.type = "button"; btn.className = b.cls || "btn"; btn.textContent = b.label; btn.disabled = !!b.disabled;
      if (b.autofocus) btn.autofocus = true;
      btn.onclick = b.onClick;
      foot.appendChild(btn);
    }
    box.append(head, body, foot);
    root.classList.remove("hidden");
  }
  function closeModal() {
    $("modal-root").classList.add("hidden");
    const box = $("modal-box");
    if (box) box.classList.remove("modal-preview", "modal-expanded");
    openSampleRefresh = null;
    if (livePreviewTimer) { clearInterval(livePreviewTimer); livePreviewTimer = null; }
    if (currentLiveJobId) { invoke("stop_live_preview").catch(() => {}); currentLiveJobId = null; }
  }
  function openPromptModal(title, label, defaultValue, onConfirm) {
    const wrap = document.createElement("div");
    wrap.innerHTML = `<div class="field"><label for="prm-input">${escapeHtml(label)}</label><input id="prm-input" class="full-input" type="text" value="${escapeHtml(defaultValue || "")}" /></div>`;
    const inputEl = wrap.querySelector("#prm-input");
    const submit = async () => { const v = inputEl.value.trim(); if (!v) return; closeModal(); await onConfirm(v); };
    inputEl.addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); submit(); } });
    openModalEl(title, wrap, [{ label: "Cancel", cls: "btn", onClick: closeModal }, { label: "Save", cls: "btn btn-primary", onClick: submit }]);
    setTimeout(() => { inputEl.focus(); inputEl.select(); }, 20);
  }

  function openToolsModal() {
    const ts = snapshot.tools;
    const caps = ts.capabilities;
    let html = caps
      ? `<p><strong>ffmpeg:</strong> <span class="mono">${escapeHtml(caps.ffmpeg_path)}</span><br><span class="muted">${escapeHtml(caps.ffmpeg_version)}</span></p>
         <p><strong>ffprobe:</strong> <span class="mono">${escapeHtml(caps.ffprobe_path)}</span><br><span class="muted">${escapeHtml(caps.ffprobe_version)}</span></p>
         <p><strong>Available encoders:</strong> ${caps.available_codecs.map((c) => c.toUpperCase()).join(", ") || "None (Remux only)"}</p>`
      : `<p><strong>Status:</strong> ${escapeHtml(ts.error || "Not found")}</p><p>${escapeHtml(ts.repair_hint || "")}</p>`;
    openModal("FFmpeg & ffprobe Tools", html, [
      { label: "Select tools folder…", cls: "btn", onClick: async () => { const dir = await dialog.open({ directory: true }); if (dir) { await invoke("locate_ffmpeg_tools", { toolsDir: dir }); openToolsModal(); } } },
      { label: "Recheck", cls: "btn", onClick: async () => { await invoke("recheck_tools"); openToolsModal(); } },
      { label: "Done", cls: "btn btn-primary", onClick: closeModal },
    ]);
  }

  function openProfilesModal() {
    const q = activeQueue();
    if (!q) return;
    const wrap = document.createElement("div");
    wrap.className = "sidebar-panel-stack";
    wrap.innerHTML = `<p class="muted" style="margin:0;font-size:12px;">Save or manage reusable batch workflow profiles.</p>`;
    for (const p of snapshot.profiles) {
      const row = document.createElement("div");
      row.className = "setup-row-between";
      row.style.cssText = "padding:8px 10px;border:1px solid var(--border);border-radius:8px;font-size:12px;";
      row.innerHTML = `<span><strong>${escapeHtml(p.name)}</strong> <span class="muted">(${p.recipe.family === "remux" ? "Remux" : `${p.recipe.codec.toUpperCase()} CRF ${p.recipe.crf}`})</span></span>
        <div class="inline-row" style="gap:4px;"><button type="button" class="btn btn-sm" data-upd>Update</button><button type="button" class="btn btn-sm btn-danger-outline" data-del>Delete</button></div>`;
      row.querySelector("[data-upd]").onclick = async () => { await invoke("save_profile_from_queue", { queueId: q.id, name: p.name, existingProfileId: p.id }); openProfilesModal(); };
      row.querySelector("[data-del]").onclick = async () => { await invoke("delete_profile", { profileId: p.id }); await refreshSnapshot(); openProfilesModal(); };
      wrap.appendChild(row);
    }
    openModalEl("Manage Workflow Profiles", wrap, [
      { label: "Save current as new profile…", cls: "btn btn-primary", onClick: () => openPromptModal("Save Workflow Profile", "Profile name:", "Overnight archive", async (nm) => { await invoke("save_profile_from_queue", { queueId: q.id, name: nm, existingProfileId: null }); await refreshSnapshot(); openProfilesModal(); }) },
      { label: "Close", cls: "btn", onClick: closeModal },
    ]);
  }

  function openCleanupConsentModal(q, resp, selectedJobIds = null) {
    openModal(
      "Confirm Batch Source Cleanup",
      `<p><strong>Automatic Trash is enabled for this queue.</strong> Move ${resp.consent_jobs.length} verified originals (${fmtBytes(resp.consent_total_bytes)}) to OS Trash after full decode verification?</p>`,
      [
        { label: "Keep originals (recommended)", cls: "btn btn-primary", onClick: async () => { await patchActiveQueueSettings((p) => { p.cleanup_policy = "keep_originals"; }); closeModal(); await invoke("start_queue", { queueId: q.id, consentConfirmed: false, selectedJobIds }); } },
        { label: `Trash ${resp.consent_jobs.length} verified originals`, cls: "btn btn-danger", onClick: async () => { closeModal(); await invoke("start_queue", { queueId: q.id, consentConfirmed: true, selectedJobIds }); } },
      ]
    );
  }

  async function openReviewOriginalsModal(queueId) {
    let candidates;
    try {
      candidates = await invoke("get_cleanup_candidates", { queueId });
    } catch (err) {
      return showToast(String(err), "warn");
    }
    const qObj = (snapshot.queues || []).find((x) => x.id === queueId);
    const selectedIds = new Set();
    let isRunning = false;
    let ruleMinPct = qObj && qObj.min_savings_enabled ? Number(qObj.min_savings_pct ?? 5) : 5;
    let ruleMinMb = qObj && qObj.min_savings_enabled ? Number(qObj.min_savings_mb ?? 50) : 50;

    const isRowDeletable = (c) => c.eligible && c.cleanup_outcome !== "trashed" && !isProtectedSource(c.source_path);
    const isRowRevertable = (c) => c.cleanup_outcome !== "trashed" && c.source_path !== c.output_path;
    const isRowSelectable = (c) => isRowDeletable(c) || isRowRevertable(c);
    const candStats = (c) => {
      const savedBytes = Number(c.input_bytes || 0) - Number(c.output_bytes || 0);
      const savedPct = c.input_bytes > 0 ? (savedBytes / c.input_bytes) * 100 : 0;
      const savedMb = savedBytes / 1048576;
      const passes = savedBytes > 0 && savedPct >= ruleMinPct && savedMb >= ruleMinMb;
      return { savedBytes, savedPct, savedMb, passes };
    };

    const draw = () => {
      const wrap = document.createElement("div");
      const selectableIds = candidates.filter(isRowSelectable).map((c) => c.job_id);
      const winnerIds = candidates.filter((c) => isRowDeletable(c) && candStats(c).passes).map((c) => c.job_id);
      const underIds = candidates.filter((c) => isRowRevertable(c) && !candStats(c).passes).map((c) => c.job_id);

      const selectedCands = candidates.filter((c) => selectedIds.has(c.job_id));
      const selectedDeletable = selectedCands.filter(isRowDeletable);
      const selectedRevertable = selectedCands.filter(isRowRevertable);
      const totalDeleteOrigBytes = selectedDeletable.reduce((acc, c) => acc + c.input_bytes, 0);
      const totalRevertOutBytes = selectedRevertable.reduce((acc, c) => acc + c.output_bytes, 0);
      const nonTrashCount = selectedDeletable.filter((c) => !c.trash_supported).length;

      wrap.innerHTML = `
        <div class="inline-row" style="justify-content:space-between;align-items:center;margin-bottom:8px;gap:8px;flex-wrap:wrap;">
          <p style="font-size:12px;margin:0;">Choose which completed files keep the new encode (delete original) or switch back to the original (remove encoded file).</p>
          <div class="inline-row" style="gap:6px;">
            <button type="button" id="rev-select-all" class="btn btn-sm btn-secondary" ${isRunning || selectableIds.length === 0 ? "disabled" : ""}>All (${selectableIds.length})</button>
            <button type="button" id="rev-clear-all" class="btn btn-sm btn-ghost" ${isRunning || selectedIds.size === 0 ? "disabled" : ""}>Clear</button>
          </div>
        </div>
        <div class="resolve-card" style="margin-bottom:8px;">
          <div class="inline-row" style="justify-content:space-between;gap:8px;flex-wrap:wrap;margin-bottom:6px;">
            <div class="inline-row" style="gap:6px;flex-wrap:wrap;font-size:12px;">
              <strong>Batch Selection Rule:</strong>
              <span>Keep new if saved ≥</span>
              <input id="rev-rule-pct" type="number" min="0" max="95" step="1" value="${ruleMinPct}" class="pct-inline-inp" ${isRunning ? "disabled" : ""} />%
              <span>AND ≥</span>
              <input id="rev-rule-mb" type="number" min="0" max="50000" step="1" value="${ruleMinMb}" class="pct-inline-inp" style="width:56px;" ${isRunning ? "disabled" : ""} /> MB
            </div>
            <div class="out-preset-chips">
              <button type="button" class="out-chip-btn ${ruleMinPct === 5 && ruleMinMb === 50 ? "active" : ""}" data-rev-preset="5:50" ${isRunning ? "disabled" : ""}>5% &amp; 50 MB</button>
              <button type="button" class="out-chip-btn ${ruleMinPct === 5 && ruleMinMb === 5 ? "active" : ""}" data-rev-preset="5:5" ${isRunning ? "disabled" : ""}>5% &amp; 5 MB</button>
              <button type="button" class="out-chip-btn ${ruleMinPct === 0 && ruleMinMb === 0 ? "active" : ""}" data-rev-preset="0:0" ${isRunning ? "disabled" : ""}>Larger only (&gt; 0%)</button>
            </div>
          </div>
          <div class="inline-row" style="justify-content:space-between;gap:8px;flex-wrap:wrap;font-size:11.5px;">
            <span class="muted">${winnerIds.length} pass (keep new) · ${underIds.length} underperform or grew larger (revert to original)</span>
            <div class="inline-row" style="gap:6px;">
              <button type="button" id="rev-sel-winners" class="btn btn-sm btn-secondary" ${isRunning || winnerIds.length === 0 ? "disabled" : ""}>Select Winners (${winnerIds.length})</button>
              <button type="button" id="rev-sel-under" class="btn btn-sm btn-secondary" ${isRunning || underIds.length === 0 ? "disabled" : ""}>Select Underperformers (${underIds.length})</button>
            </div>
          </div>
        </div>
        <div id="rev-progress-card" class="resolve-card hidden" style="margin-bottom:8px;">
          <div class="inline-row" style="justify-content:space-between;font-size:12px;">
            <strong id="rev-prog-title">Processing…</strong>
            <span id="rev-prog-pct" class="muted tabular-nums">0%</span>
          </div>
          <div style="height:6px;border-radius:999px;background:var(--surface-2);overflow:hidden;margin:6px 0;">
            <div id="rev-prog-fill" style="height:100%;width:0%;background:var(--accent);transition:width .15s ease;"></div>
          </div>
          <div id="rev-prog-detail" class="muted truncate" style="font-size:11px;">Preparing…</div>
        </div>`;

      const tbl = document.createElement("table");
      tbl.className = "table-simple";
      tbl.innerHTML = `<thead><tr><th>Pick</th><th>Source</th><th>Original → Output</th><th>Savings &amp; Rule</th><th>Status</th></tr></thead><tbody></tbody>`;
      const tbody = tbl.querySelector("tbody");
      for (const c of candidates) {
        const prot = isProtectedSource(c.source_path);
        const canSelect = isRowSelectable(c) && !isRunning;
        const st = candStats(c);
        const tr = document.createElement("tr");
        let statusHtml = "";
        if (c.cleanup_outcome === "trashed") statusHtml = "Original Deleted / Trashed";
        else if (prot) statusHtml = "Protected ★ (revertable)";
        else if (!c.eligible) statusHtml = escapeHtml(c.ineligibility_reason || "Ineligible");
        else if (!c.trash_supported) statusHtml = `${escapeHtml(c.codec_label)} · <span style="color:var(--warn);">Direct delete (no OS Trash)</span>`;
        else statusHtml = `${escapeHtml(c.codec_label)} · OS Trash`;

        let savingsHtml = "";
        if (st.savedBytes <= 0) {
          savingsHtml = `<span style="color:var(--err);font-weight:600;">+${fmtBytes(Math.abs(st.savedBytes))} larger</span> · <span class="badge badge-warn">Revert</span>`;
        } else if (st.passes) {
          savingsHtml = `<span style="color:var(--ok);font-weight:600;">-${fmtBytes(st.savedBytes)} (${st.savedPct.toFixed(1)}%)</span> · <span class="badge badge-ok">Keep New</span>`;
        } else {
          savingsHtml = `<span style="color:var(--warn);font-weight:600;">-${fmtBytes(st.savedBytes)} (${st.savedPct.toFixed(1)}%)</span> · <span class="badge badge-warn">&lt; Rule</span>`;
        }

        tr.innerHTML = `<td><input type="checkbox" ${selectedIds.has(c.job_id) ? "checked" : ""} ${canSelect ? "" : "disabled"}/></td>
          <td class="mono truncate" style="max-width:220px;" title="${escapeHtml(c.source_path)}">${escapeHtml(c.source_path)}</td>
          <td class="tabular-nums">${fmtBytes(c.input_bytes)} → ${fmtBytes(c.output_bytes)}</td>
          <td class="tabular-nums">${savingsHtml}</td>
          <td>${statusHtml}</td>`;
        tr.querySelector("input").addEventListener("change", (e) => {
          if (e.target.checked) selectedIds.add(c.job_id);
          else selectedIds.delete(c.job_id);
          draw();
        });
        tbody.appendChild(tr);
      }
      wrap.appendChild(tbl);
    initResizableTable(tbl, ["chk", "rank", "video", "recipe", "source", "compression", "status", "actions"], queueColWidths, QUEUE_COL_DEFAULTS, "ms_queue_col_widths_v1", (next) => {
      queueColWidths = next;
    });

      const actionLabel = nonTrashCount > 0
        ? `Delete ${selectedDeletable.length} Original(s) (${fmtBytes(totalDeleteOrigBytes)}; ${nonTrashCount} perm)`
        : `Trash ${selectedDeletable.length} Original(s) (${fmtBytes(totalDeleteOrigBytes)})`;

      const runWithProgress = async (titlePrefix, fn) => {
        if (isRunning) return;
        isRunning = true;
        wrap.querySelectorAll("button, input").forEach((el) => { el.disabled = true; });
        const pCard = wrap.querySelector("#rev-progress-card");
        const pTitle = wrap.querySelector("#rev-prog-title");
        const pPct = wrap.querySelector("#rev-prog-pct");
        const pFill = wrap.querySelector("#rev-prog-fill");
        const pDet = wrap.querySelector("#rev-prog-detail");
        if (pTitle) pTitle.textContent = titlePrefix;
        pCard?.classList.remove("hidden");
        let unlisten = null;
        try {
          unlisten = await event.listen("review_originals_progress", (ev) => {
            const p = ev.payload || {};
            const tot = Math.max(1, p.total || selectedIds.size);
            const done = Math.min(tot, p.done || 0);
            const pct = Math.round((done / tot) * 100);
            if (pTitle) pTitle.textContent = `${titlePrefix} ${done} / ${tot}… (${p.succeeded || 0} done${p.failed ? `, ${p.failed} failed` : ""})`;
            if (pPct) pPct.textContent = `${pct}%`;
            if (pFill) pFill.style.width = `${pct}%`;
            if (pDet) pDet.textContent = p.current_file ? `Working on ${p.current_file}…` : "";
          });
          await fn();
        } catch (err) {
          isRunning = false;
          showToast(String(err), "warn");
          draw();
        } finally {
          if (unlisten) unlisten();
        }
      };

      openModalEl("Review Originals & Savings", wrap, [
        { label: "Keep remaining & Close", cls: "btn", disabled: isRunning, onClick: closeModal },
        {
          label: `Switch ${selectedRevertable.length} → Keep Original (${fmtBytes(totalRevertOutBytes)})`,
          cls: "btn btn-secondary",
          disabled: isRunning || selectedRevertable.length === 0,
          onClick: async () => {
            const passingCount = selectedRevertable.filter((c) => candStats(c).passes).length;
            const warnExtra = passingCount > 0 ? `\n\nNote: ${passingCount} selected file(s) actually met your savings rule.` : "";
            const ok = window.confirm(
              `Delete ${selectedRevertable.length} encoded output file(s) (${fmtBytes(totalRevertOutBytes)}) and keep the original source files instead?${warnExtra}`
            );
            if (!ok) return;
            await runWithProgress("Switching back to original", async () => {
              const res = await invoke("revert_jobs_to_original", { jobIds: selectedRevertable.map((c) => c.job_id) });
              const errs = (res || []).filter((r) => r[1] && r[1].Err).map((r) => r[1].Err);
              const okCnt = (res || []).length - errs.length;
              await refreshSnapshot();
              if (errs.length > 0) showToast(`Reverted ${okCnt}/${res.length}: ${errs[0]}`, "warn");
              else showToast(`Kept original & removed ${okCnt} encoded output(s).`, "success");
              openReviewOriginalsModal(queueId);
            });
          },
        },
        {
          label: actionLabel,
          cls: "btn btn-danger",
          disabled: isRunning || selectedDeletable.length === 0,
          onClick: async () => {
            if (nonTrashCount > 0) {
              const ok = window.confirm(
                `${nonTrashCount} selected original(s) are on a network or non-Trash volume and will be PERMANENTLY deleted after verifying the encoded outputs. Continue?`
              );
              if (!ok) return;
            }
            await runWithProgress("Deleting originals", async () => {
              const res = await invoke("trash_selected_originals", {
                jobIds: selectedDeletable.map((c) => c.job_id),
                allowPermanentDelete: nonTrashCount > 0,
              });
              const errs = (res || []).filter((r) => r[1] && r[1].Err).map((r) => r[1].Err);
              const okCnt = (res || []).length - errs.length;
              await refreshSnapshot();
              if (errs.length > 0) showToast(`Deleted ${okCnt}/${res.length} original(s): ${errs[0]}`, "warn");
              else showToast(`Deleted ${okCnt} verified original(s).`, "success");
              openReviewOriginalsModal(queueId);
            });
          },
        },
      ], { wide: true });

      wrap.querySelector("#rev-rule-pct")?.addEventListener("change", (e) => {
        ruleMinPct = Math.max(0, Math.min(95, Number(e.target.value) || 0));
        draw();
      });
      wrap.querySelector("#rev-rule-mb")?.addEventListener("change", (e) => {
        ruleMinMb = Math.max(0, Number(e.target.value) || 0);
        draw();
      });
      wrap.querySelectorAll("[data-rev-preset]").forEach((btn) => {
        btn.addEventListener("click", () => {
          const [pVal, mVal] = (btn.getAttribute("data-rev-preset") || "5:50").split(":").map(Number);
          ruleMinPct = pVal;
          ruleMinMb = mVal;
          draw();
        });
      });
      wrap.querySelector("#rev-sel-winners")?.addEventListener("click", () => {
        selectedIds.clear();
        winnerIds.forEach((id) => selectedIds.add(id));
        draw();
      });
      wrap.querySelector("#rev-sel-under")?.addEventListener("click", () => {
        selectedIds.clear();
        underIds.forEach((id) => selectedIds.add(id));
        draw();
      });
      wrap.querySelector("#rev-select-all")?.addEventListener("click", () => {
        selectableIds.forEach((id) => selectedIds.add(id));
        draw();
      });
      wrap.querySelector("#rev-clear-all")?.addEventListener("click", () => {
        selectedIds.clear();
        draw();
      });
    };
    draw();
  }

  async function openSamplePreviewModal(job) {
    const dur = job.probe?.format?.duration_secs || 60;
    const defaultStart = dur > 15 ? Math.min(dur * 0.25, Math.max(0, dur - 15)) : 0;
    let startInput = defaultStart;
    let seekOffset = 0;
    let zoom100 = false;
    let usingFrameFallback = false;
    let soloPane = null;

    const draw = async () => {
      const sp = snapshot.sample_preview && snapshot.sample_preview.job_id === job.id ? snapshot.sample_preview : null;
      const wrap = document.createElement("div");
      wrap.innerHTML = `
        <div class="inline-row" style="gap:8px;margin-bottom:10px;flex-wrap:wrap;">
          <label>Start (s):</label>
          <input id="smp-start" type="number" min="0" max="${Math.max(0, dur - 1).toFixed(1)}" step="1" value="${startInput.toFixed(1)}" style="width:75px" />
          <input id="smp-scrub" type="range" min="0" max="${Math.max(0, dur - 1).toFixed(1)}" step="0.5" value="${startInput.toFixed(1)}" style="flex:1" />
          <button id="smp-run" class="btn btn-primary btn-sm" type="button">Encode 15s sample</button>
        </div>`;
      if (sp) {
        if (sp.status === "queued" || sp.status === "encoding") {
          wrap.innerHTML += `<p>${escapeHtml(sp.waiting_reason || "Encoding 15-second sample…")}</p>`;
        } else if (sp.status === "failed") {
          wrap.innerHTML += `<div class="banner-card warn">${escapeHtml(sp.error || "Sample failed")}</div>`;
        } else if (sp.status === "ready") {
          const proj = sp.projected_bytes ? ` · Projected full file: ${fmtBytes(sp.projected_bytes)} (~${fmtDuration(sp.projected_secs)})` : "";
          wrap.innerHTML += `<p><strong>Sample ready:</strong> ${fmtBytes(sp.measured_bytes)} in ${sp.elapsed_secs?.toFixed(1)}s${proj}</p>
            <div class="inline-row" style="gap:8px;margin-bottom:8px;flex-wrap:wrap;">
              <button id="cmp-play" class="btn btn-sm" type="button">Play / Pause</button>
              <input id="cmp-seek" type="range" min="0" max="${sp.duration_secs.toFixed(1)}" step="0.2" value="${seekOffset}" style="flex:1;min-width:120px;" />
              <button id="cmp-zoom" class="btn btn-sm" type="button">${zoom100 ? "Fit" : "100%"}</button>
              <button id="cmp-frames" class="btn btn-sm" type="button">Exact frames</button>
              <label class="inline-row" style="gap:4px;font-size:12px;cursor:pointer;"><input type="checkbox" id="cmp-delta-chk" /> Show Delta</label>
              <select id="cmp-delta-gain" class="hidden" style="width:74px;font-size:11px;"><option value="4" selected>4× diff</option><option value="8">8× diff</option><option value="16">16× diff</option></select>
              <span id="cmp-delta-stats" class="muted tabular-nums" style="font-size:11px;"></span>
            </div>
            <div id="cmp-grid" class="compare-grid">
              <div id="pane-cmp-orig" class="compare-pane ${zoom100 ? "zoom-100" : ""}"><div class="compare-label"><span>Reference (Original)</span><button type="button" class="compare-pane-expand-btn" data-solo-pane="orig">Expand</button></div><video id="vid-orig" controls muted playsinline></video><img id="img-orig" class="hidden" /></div>
              <div id="pane-cmp-enc" class="compare-pane ${zoom100 ? "zoom-100" : ""}"><div class="compare-label"><span>Test (Encoded · ${escapeHtml(sp.recipe_snapshot.codec.toUpperCase())} CRF ${sp.recipe_snapshot.crf})</span><button type="button" class="compare-pane-expand-btn" data-solo-pane="enc">Expand</button></div><video id="vid-enc" controls muted playsinline></video><img id="img-enc" class="hidden" /></div>
              <div id="pane-cmp-delta" class="compare-pane ${zoom100 ? "zoom-100" : ""} hidden"><div class="compare-label"><span>Delta (Amplified Diff)</span><button type="button" class="compare-pane-expand-btn" data-solo-pane="delta">Expand</button></div><img id="img-cmp-delta" /></div>
            </div>`;
        }
      }
      openModalEl(`15-Second Sample — ${jobFileName(job)}`, wrap, [{ label: "Done", cls: "btn btn-primary", onClick: closeModal }], { wide: true });
      wrap.querySelector("#smp-start").onchange = (e) => { startInput = Number(e.target.value); wrap.querySelector("#smp-scrub").value = startInput; };
      wrap.querySelector("#smp-scrub").oninput = (e) => { startInput = Number(e.target.value); wrap.querySelector("#smp-start").value = startInput; };
      wrap.querySelector("#smp-run").onclick = async () => { await invoke("request_sample_preview", { jobId: job.id, startSecs: startInput }); await refreshSnapshot(); draw(); };

      if (sp && sp.status === "ready") {
        const vo = wrap.querySelector("#vid-orig"), ve = wrap.querySelector("#vid-enc"), io = wrap.querySelector("#img-orig"), ie = wrap.querySelector("#img-enc");
        const deltaPane = wrap.querySelector("#pane-cmp-delta"), deltaImg = wrap.querySelector("#img-cmp-delta"), deltaChk = wrap.querySelector("#cmp-delta-chk"), deltaGain = wrap.querySelector("#cmp-delta-gain"), deltaStats = wrap.querySelector("#cmp-delta-stats"), cmpGrid = wrap.querySelector("#cmp-grid");
        const syncSoloState = () => {
          if (soloPane === "delta" && deltaPane.classList.contains("hidden")) soloPane = null;
          cmpGrid.classList.toggle("has-solo", Boolean(soloPane));
          for (const key of ["orig", "enc", "delta"]) {
            wrap.querySelector(`#pane-cmp-${key}`)?.classList.toggle("pane-solo", soloPane === key);
            const btn = wrap.querySelector(`[data-solo-pane="${key}"]`);
            if (btn) btn.textContent = soloPane === key ? "Split View" : "Expand";
          }
        };
        wrap.querySelectorAll("[data-solo-pane]").forEach((btn) => {
          btn.onclick = () => {
            const key = btn.getAttribute("data-solo-pane");
            soloPane = soloPane === key ? null : key;
            syncSoloState();
          };
        });
        syncSoloState();
        const protoBase = navigator.userAgent.includes("Windows") ? "http://preview.localhost" : "preview://localhost";
        vo.src = `${protoBase}/${encodeURIComponent(`${job.id}/original_sample.mp4`)}`;
        ve.src = `${protoBase}/${encodeURIComponent(`${job.id}/encoded_sample.${sp.recipe_snapshot.container}`)}`;
        const loadExactFrames = async (t) => {
          usingFrameFallback = true;
          const showDelta = Boolean(deltaChk?.checked);
          const gain = Number(deltaGain?.value || 4);
          const pair = await invoke("get_sample_comparison_pair", {
            sourcePath: job.source_path,
            encodedPath: sp.encoded_sample_path,
            origTs: sp.start_secs + t,
            encTs: t,
            fullResolution: zoom100,
            includeDelta: showDelta,
            deltaGain: gain,
          });
          io.src = pair.orig_data_url;
          ie.src = pair.enc_data_url;
          vo.classList.add("hidden"); ve.classList.add("hidden"); io.classList.remove("hidden"); ie.classList.remove("hidden");
          if (showDelta && pair.delta_data_url) {
            deltaImg.src = pair.delta_data_url;
            deltaPane.classList.remove("hidden");
            cmpGrid.classList.add("cols-3");
            if (deltaStats) deltaStats.textContent = `Diff MAE ${pair.mae_pct?.toFixed(2) ?? "—"}% · PSNR ${pair.psnr_db?.toFixed(1) ?? "—"} dB`;
          } else {
            deltaPane.classList.add("hidden");
            cmpGrid.classList.remove("cols-3");
            if (deltaStats) deltaStats.textContent = "";
          }
          syncSoloState();
        };
        deltaChk?.addEventListener("change", () => {
          deltaGain?.classList.toggle("hidden", !deltaChk.checked);
          if (deltaChk.checked) {
            vo.pause(); ve.pause();
            loadExactFrames(seekOffset).catch(() => {});
          } else {
            deltaPane.classList.add("hidden");
            cmpGrid.classList.remove("cols-3");
            if (deltaStats) deltaStats.textContent = "";
            syncSoloState();
          }
        });
        deltaGain?.addEventListener("change", () => { if (deltaChk?.checked) loadExactFrames(seekOffset).catch(() => {}); });
        ve.onerror = () => loadExactFrames(seekOffset).catch(() => {});
        vo.onerror = () => loadExactFrames(seekOffset).catch(() => {});
        wrap.querySelector("#cmp-play").onclick = () => { if (vo.paused) { vo.play().catch(() => {}); ve.play().catch(() => {}); } else { vo.pause(); ve.pause(); } };
        wrap.querySelector("#cmp-seek").oninput = (e) => { seekOffset = Number(e.target.value); vo.currentTime = seekOffset; ve.currentTime = seekOffset; if (usingFrameFallback || deltaChk?.checked) loadExactFrames(seekOffset).catch(() => {}); };
        wrap.querySelector("#cmp-zoom").onclick = () => { zoom100 = !zoom100; usingFrameFallback = zoom100; draw(); };
        wrap.querySelector("#cmp-frames").onclick = () => loadExactFrames(seekOffset);
      }
    };
    openSampleRefresh = draw;
    draw();
  }

  function renderPreflightBox(report, q) {
    const box = $("out-preflight-box");
    const statusEl = $("lbl-preflight-status");
    const sampleEl = $("lbl-out-preview-sample");
    if (!box || !statusEl || !sampleEl) return;

    box.classList.remove("has-err", "has-warn");
    if (!report) {
      statusEl.className = "badge";
      statusEl.textContent = "Preflight pending";
      sampleEl.textContent = "Add files to preview resolved paths";
      return;
    }

    if (!report.ok || (report.blocking_errors && report.blocking_errors.length > 0)) {
      box.classList.add("has-err");
      statusEl.className = "badge badge-err";
      statusEl.textContent = `${report.blocking_errors.length} preflight error(s)`;
      sampleEl.textContent = report.regex_error || report.blocking_errors[0] || "Fix destination settings";
      return;
    }

    const first = report.previews && report.previews[0];
    if (report.warnings && report.warnings.length > 0) {
      box.classList.add("has-warn");
      statusEl.className = "badge badge-warn";
      statusEl.textContent = first?.fs_type ? `Ready · ${first.fs_type.toUpperCase()} (safe fallback)` : "Preflight warnings";
    } else {
      statusEl.className = "badge badge-ok";
      statusEl.textContent = first?.fs_type ? `Ready · ${first.fs_type.toUpperCase()}` : "Preflight OK";
    }
    if (first) {
      sampleEl.textContent = `→ ${first.destination_path}`;
      sampleEl.title = first.destination_path;
    } else {
      sampleEl.textContent = q?.output_config?.mode === "replace_original" ? "Will replace originals in source folder" : "No waiting files in tab";
    }
  }

  function schedulePreflightPreview(q, overrideCfg) {
    if (!q || q.tab_type !== "encode") return;
    const cfg = overrideCfg || q.output_config || defaultOutputConfig();
    const jobsCount = (snapshot?.jobs || []).filter((j) => j.queue_id === q.id && !["completed", "below_savings_target"].includes(j.status)).length;
    const key = JSON.stringify([q.id, q.destination_root || "", q.recipe?.container, q.recipe?.codec, q.recipe?.crf, q.cleanup_policy, cfg, jobsCount]);
    if (key === lastPreflightKey && lastPreflightReport) {
      renderPreflightBox(lastPreflightReport, q);
      return;
    }
    clearTimeout(preflightTimer);
    preflightTimer = setTimeout(async () => {
      try {
        const rep = await invoke("check_queue_preflight", {
          queueId: q.id,
          outputConfigOverride: cfg,
          destinationRootOverride: q.destination_root || null,
        });
        lastPreflightKey = key;
        lastPreflightReport = rep;
        renderPreflightBox(rep, q);
      } catch (err) {
        lastPreflightReport = { ok: false, regex_error: String(err), blocking_errors: [String(err)], warnings: [], previews: [] };
        renderPreflightBox(lastPreflightReport, q);
      }
    }, 180);
  }

  async function openPreflightPreviewModal(q) {
    if (!q) return;
    const rep = await invoke("check_queue_preflight", {
      queueId: q.id,
      outputConfigOverride: q.output_config || defaultOutputConfig(),
      destinationRootOverride: q.destination_root || null,
    });
    const wrap = document.createElement("div");
    const errHtml = rep.blocking_errors?.length
      ? `<div class="banner-card warn" style="border-color:rgba(239,68,68,0.45);background:rgba(239,68,68,0.08);margin-bottom:10px;"><div><strong>Blocking Preflight Issues:</strong><ul style="margin:4px 0 0 18px;padding:0;font-size:12px;">${rep.blocking_errors.map((e) => `<li>${escapeHtml(e)}</li>`).join("")}</ul></div></div>`
      : "";
    const warnHtml = rep.warnings?.length
      ? `<div class="banner-card warn" style="margin-bottom:10px;"><div><strong>Filesystem &amp; Safety Advisories:</strong><ul style="margin:4px 0 0 18px;padding:0;font-size:12px;">${rep.warnings.map((w) => `<li>${escapeHtml(w)}</li>`).join("")}</ul></div></div>`
      : "";
    const rows = (rep.previews || []).map((p) => `
      <tr>
        <td class="mono" style="font-size:11px;word-break:break-all;">${escapeHtml(p.source_path)}</td>
        <td class="mono" style="font-size:11px;word-break:break-all;${p.error ? "color:var(--danger,#ef4444);" : ""}">${escapeHtml(p.destination_path)}</td>
        <td style="font-size:11px;white-space:nowrap;">${p.fs_type ? escapeHtml(p.fs_type.toUpperCase()) : "—"}${p.atomic_no_replace_supported === false ? " (safe fallback)" : ""}</td>
        <td style="font-size:11px;">${p.error ? `<span class="badge badge-err">${escapeHtml(p.error)}</span>` : (p.target_exists ? `<span class="badge badge-warn">${q.output_config?.mode === "replace_original" ? "Replace" : "Exists"}</span>` : `<span class="badge badge-ok">Ready</span>`)}</td>
      </tr>
    `).join("");

    wrap.innerHTML = `
      ${errHtml}
      ${warnHtml}
      ${rep.previews?.length ? `
        <div style="max-height:52vh;overflow:auto;">
          <table class="transcode-table">
            <thead><tr><th>Source</th><th>Resolved Output Path</th><th>FS</th><th>Check</th></tr></thead>
            <tbody>${rows}</tbody>
          </table>
        </div>
      ` : `<p class="muted">No pending files in this tab yet.</p>`}
    `;
    openModalEl("Preflight & Output Path Preview", wrap, [{ label: "Close", cls: "btn btn-primary", onClick: closeModal }], { wide: true });
  }

  async function openStagedCompareModal(info) {
    const compPath = info.staged_exists && info.staged_path ? info.staged_path : info.destination_path;
    if (!compPath) return showToast("No encoded file path available to compare.", "warn");
    const jobRec = (snapshot?.jobs || []).find((x) => x.id === info.job_id);
    const dur = Math.max(2, Number(jobRec?.probe?.format?.duration_secs || 60));
    let seekOffset = Math.min(dur * 0.25, Math.max(0, dur - 2));
    let zoom100 = false;
    let soloPane = null;

    const wrap = document.createElement("div");
    wrap.innerHTML = `
      <div class="inline-row" style="gap:8px;margin-bottom:8px;flex-wrap:wrap;">
        <span class="muted tabular-nums" style="font-size:12px;">Position:</span>
        <input id="stg-cmp-seek" type="range" min="0" max="${Math.max(1, dur - 0.5).toFixed(1)}" step="0.5" value="${seekOffset.toFixed(1)}" style="flex:1;min-width:140px;" />
        <span id="stg-cmp-ts" class="mono tabular-nums" style="font-size:12px;">${fmtDuration(seekOffset)} / ${fmtDuration(dur)}</span>
        <button id="stg-cmp-zoom" class="btn btn-sm" type="button">100%</button>
        <label class="inline-row" style="gap:4px;font-size:12px;cursor:pointer;"><input type="checkbox" id="stg-cmp-delta" checked /> Show Delta</label>
        <select id="stg-cmp-gain" style="width:74px;font-size:11px;"><option value="4" selected>4× diff</option><option value="8">8× diff</option><option value="16">16× diff</option></select>
        <span id="stg-cmp-stats" class="muted tabular-nums" style="font-size:11px;"></span>
      </div>
      <div id="stg-cmp-grid" class="compare-grid cols-3">
        <div id="stg-pane-orig" class="compare-pane"><div class="compare-label"><span>Original (${escapeHtml((info.source_path || "").split(/[/\\]/).pop() || "")})</span><button type="button" class="compare-pane-expand-btn" data-stg-solo="orig">Expand</button></div><img id="stg-img-orig" alt="Original frame" /></div>
        <div id="stg-pane-enc" class="compare-pane"><div class="compare-label"><span>Encoded (${fmtBytes(info.staged_bytes || jobRec?.output_bytes || 0)})</span><button type="button" class="compare-pane-expand-btn" data-stg-solo="enc">Expand</button></div><img id="stg-img-enc" alt="Encoded frame" /></div>
        <div id="stg-pane-delta" class="compare-pane"><div class="compare-label"><span>Delta Diff</span><button type="button" class="compare-pane-expand-btn" data-stg-solo="delta">Expand</button></div><img id="stg-img-delta" alt="Delta diff" /></div>
      </div>
    `;
    openModalEl("Compare Original vs Encoded Output", wrap, [
      { label: "Resolve Output…", cls: "btn btn-primary", onClick: () => openResolveStagedModal(info.job_id) },
      { label: "Close", cls: "btn", onClick: closeModal },
    ], { wide: true });

    const grid = $("stg-cmp-grid");
    const syncSolo = () => {
      if (soloPane === "delta" && $("stg-pane-delta")?.classList.contains("hidden")) soloPane = null;
      grid?.classList.toggle("has-solo", Boolean(soloPane));
      for (const k of ["orig", "enc", "delta"]) {
        $(`stg-pane-${k}`)?.classList.toggle("pane-solo", soloPane === k);
        $(`stg-pane-${k}`)?.classList.toggle("zoom-100", zoom100);
        const btn = wrap.querySelector(`[data-stg-solo="${k}"]`);
        if (btn) btn.textContent = soloPane === k ? "Split View" : "Expand";
      }
    };
    wrap.querySelectorAll("[data-stg-solo]").forEach((btn) => {
      btn.onclick = () => {
        const k = btn.getAttribute("data-stg-solo");
        soloPane = soloPane === k ? null : k;
        syncSolo();
      };
    });

    const loadPair = async () => {
      const showDelta = Boolean($("stg-cmp-delta")?.checked);
      const gain = Number($("stg-cmp-gain")?.value || 4);
      $("stg-cmp-ts").textContent = `${fmtDuration(seekOffset)} / ${fmtDuration(dur)}`;
      const pair = await invoke("get_sample_comparison_pair", {
        sourcePath: info.source_path,
        encodedPath: compPath,
        origTs: seekOffset,
        encTs: seekOffset,
        fullResolution: zoom100,
        includeDelta: showDelta,
        deltaGain: gain,
      });
      $("stg-img-orig").src = pair.orig_data_url;
      $("stg-img-enc").src = pair.enc_data_url;
      if (showDelta && pair.delta_data_url) {
        $("stg-img-delta").src = pair.delta_data_url;
        $("stg-pane-delta")?.classList.remove("hidden");
        grid?.classList.add("cols-3");
        $("stg-cmp-stats").textContent = `Diff MAE ${pair.mae_pct?.toFixed(2) ?? "—"}% · PSNR ${pair.psnr_db?.toFixed(1) ?? "—"} dB`;
      } else {
        $("stg-pane-delta")?.classList.add("hidden");
        grid?.classList.remove("cols-3");
        $("stg-cmp-stats").textContent = "";
      }
      syncSolo();
    };
    $("stg-cmp-seek")?.addEventListener("change", (e) => { seekOffset = Number(e.target.value); loadPair().catch((err) => showToast(String(err), "warn")); });
    $("stg-cmp-seek")?.addEventListener("input", (e) => { seekOffset = Number(e.target.value); $("stg-cmp-ts").textContent = `${fmtDuration(seekOffset)} / ${fmtDuration(dur)}`; });
    $("stg-cmp-zoom")?.addEventListener("click", () => { zoom100 = !zoom100; $("stg-cmp-zoom").textContent = zoom100 ? "Fit" : "100%"; loadPair().catch(() => {}); });
    $("stg-cmp-delta")?.addEventListener("change", () => { $("stg-cmp-gain")?.classList.toggle("hidden", !$("stg-cmp-delta").checked); loadPair().catch(() => {}); });
    $("stg-cmp-gain")?.addEventListener("change", () => loadPair().catch(() => {}));
    loadPair().catch((err) => showToast(String(err), "warn"));
  }

  async function openResolveStagedModal(jobId) {
    let info;
    try {
      info = await invoke("get_staged_output_info", { jobId });
    } catch (err) {
      return showToast(String(err), "warn");
    }

    const isConfirmSideBySide = info.error_stage === "confirm_replace" && !info.staged_exists && info.target_exists;
    const capTxt = info.capabilities
      ? `${info.capabilities.fs_type.toUpperCase()} · ${info.capabilities.mount_point}${info.capabilities.supports_atomic_no_replace ? " · Atomic move" : " · Fault-tolerant fallback"}${info.capabilities.supports_trash ? " · Trash OK" : " · No OS Trash"}`
      : "Unknown destination filesystem";

    const wrap = document.createElement("div");
    wrap.innerHTML = `
      <div class="banner-card warn" style="margin-bottom:10px;">
        <span style="font-size:12px;"><strong>${escapeHtml(info.error_message || "Output waiting for your decision.")}</strong></span>
      </div>
      <div class="resolve-card">
        <div class="setup-kicker">Preserved Files (Not Deleted)</div>
        <div style="font-size:11.5px;margin-top:4px;"><strong>Source:</strong> <span class="mono">${escapeHtml(info.source_path)}</span> ${info.source_exists ? "" : `<span class="badge badge-warn">missing</span>`}</div>
        <div style="font-size:11.5px;margin-top:4px;"><strong>Planned Destination:</strong> <span class="mono">${escapeHtml(info.destination_path)}</span> ${info.target_exists ? `<span class="badge badge-warn">exists</span>` : ""}</div>
        ${info.staged_path ? `<div style="font-size:11.5px;margin-top:4px;"><strong>Staged Output:</strong> <span class="mono">${escapeHtml(info.staged_path)}</span> ${info.staged_exists ? `<span class="badge badge-ok">${fmtBytes(info.staged_bytes)} ready</span>` : `<span class="badge badge-warn">not on disk</span>`}</div>` : ""}
        <div class="muted" style="font-size:11px;margin-top:6px;">Filesystem: ${escapeHtml(capTxt)}</div>
      </div>

      <div class="resolve-card">
        <div class="setup-kicker">Inspect &amp; Open in Finder / Explorer</div>
        <div class="inline-row" style="gap:8px;flex-wrap:wrap;margin-top:6px;">
          ${(info.staged_exists || info.target_exists) ? `<button type="button" id="res-compare" class="btn btn-sm btn-secondary">Compare Original vs Encoded</button>` : ""}
          ${info.staged_exists ? `<button type="button" id="res-open-staged" class="btn btn-sm btn-secondary">Open Staged File in Finder</button>` : ""}
          <button type="button" id="res-open-dest" class="btn btn-sm btn-secondary">Open Destination Folder</button>
          <button type="button" id="res-open-src" class="btn btn-sm btn-ghost">Open Source Folder</button>
        </div>
      </div>

      <div class="resolve-card">
        <div class="setup-kicker">Choose How to Finish (Without Re-encoding)</div>
        <label class="inline-row" style="gap:6px;font-size:12px;margin:6px 0 8px;cursor:pointer;">
          <input type="checkbox" id="res-keep-backup" checked />
          <span>Do not delete original file (keep original / <code>.orig</code> backup copy)</span>
        </label>
        <div class="resolve-actions-grid">
          ${info.staged_exists ? `
            <button type="button" id="res-save-as" class="btn btn-sm btn-primary">Save / Move to New Path…</button>
            <button type="button" id="res-keep-both" class="btn btn-sm btn-secondary">Keep Both (Auto Name)</button>
            <button type="button" id="res-replace-ft" class="btn btn-sm btn-secondary">Fault-Tolerant Replace Target</button>
          ` : ""}
          ${isConfirmSideBySide ? `
            <button type="button" id="res-confirm-del" class="btn btn-sm btn-primary">Apply Replace / Original Setting</button>
            <button type="button" id="res-keep-both" class="btn btn-sm btn-secondary">Keep Both Files</button>
          ` : ""}
          <button type="button" id="res-mark-done" class="btn btn-sm btn-ghost">I Moved It Manually (Mark Done)</button>
          ${info.staged_exists ? `<button type="button" id="res-discard" class="btn btn-sm btn-danger-outline">Discard Staged &amp; Re-encode</button>` : ""}
        </div>
        <div id="res-busy-banner" class="banner-card hidden" style="margin-top:8px;">
          <span id="res-busy-text" style="font-size:12px;">Applying output action on destination volume…</span>
        </div>
      </div>
    `;

    openModalEl("Resolve Encoded Output", wrap, [{ label: "Close", cls: "btn", onClick: closeModal }]);

    let busy = false;
    const runAction = async (action, extra = {}) => {
      if (busy) return;
      busy = true;
      const keepBackup = Boolean($("res-keep-backup")?.checked);
      wrap.querySelectorAll("button, input").forEach((el) => { el.disabled = true; });
      const banner = wrap.querySelector("#res-busy-banner");
      const bTxt = wrap.querySelector("#res-busy-text");
      if (banner) banner.classList.remove("hidden");
      if (bTxt) bTxt.textContent = "Applying action & verifying on destination volume…";
      try {
        await invoke("resolve_staged_publish", {
          jobId,
          action,
          targetPath: extra.targetPath || null,
          keepOriginalBackup: keepBackup,
        });
        closeModal();
        showToast("Updated output resolution.", "success");
      } catch (err) {
        showToast(String(err), "warn");
        wrap.querySelectorAll("button, input").forEach((el) => { el.disabled = false; });
        if (banner) banner.classList.add("hidden");
      } finally {
        busy = false;
      }
    };

    wrap.querySelector("#res-compare")?.addEventListener("click", () => openStagedCompareModal(info));
    wrap.querySelector("#res-open-staged")?.addEventListener("click", () => invoke("reveal_staged_file", { jobId }).catch((e) => showToast(String(e), "warn")));
    wrap.querySelector("#res-open-dest")?.addEventListener("click", () => invoke("reveal_folder", { path: info.destination_path }).catch((e) => showToast(String(e), "warn")));
    wrap.querySelector("#res-open-src")?.addEventListener("click", () => invoke("reveal_folder", { path: info.source_path }).catch((e) => showToast(String(e), "warn")));
    wrap.querySelector("#res-save-as")?.addEventListener("click", async () => {
      const picked = await dialog.save({ defaultPath: info.destination_path });
      if (picked) await runAction("publish_no_replace", { targetPath: picked });
    });
    wrap.querySelector("#res-keep-both")?.addEventListener("click", () => runAction("keep_both"));
    wrap.querySelector("#res-replace-ft")?.addEventListener("click", () => runAction("fault_tolerant_replace"));
    wrap.querySelector("#res-confirm-del")?.addEventListener("click", () => runAction("confirm_delete_original"));
    wrap.querySelector("#res-mark-done")?.addEventListener("click", () => runAction("mark_completed_manual"));
    wrap.querySelector("#res-discard")?.addEventListener("click", () => runAction("discard_staged"));
  }

  function openBatchResolveModal(jobIds) {
    const all = snapshot?.jobs || [];
    const jobs = (jobIds || []).map((id) => all.find((j) => j.id === id)).filter(Boolean);
    if (!jobs.length) return showToast("No recoverable jobs selected.", "info");

    const totalIn = jobs.reduce((a, b) => a + (b.input_bytes || 0), 0);
    const totalOut = jobs.reduce((a, b) => a + knownJobOutputBytes(b), 0);
    const withStagedCount = jobs.filter((j) => Boolean(j.staged_path)).length;
    const distinctErrs = Array.from(new Set(jobs.map((j) => (j.error_message || "").trim()).filter(Boolean)));
    const q = activeQueue();
    let chosenDir = null;

    const wrap = document.createElement("div");
    wrap.innerHTML = `
      <div class="resolve-card">
        <div class="setup-kicker">Selected Items Summary (${jobs.length} files)</div>
        <div class="tabular-nums" style="font-size:12.5px;font-weight:600;margin-top:4px;">
          ${fmtBytes(totalIn)} input${totalOut > 0 ? ` → ${fmtBytes(totalOut)} encoded (${escapeHtml(fmtRatio(totalIn, totalOut))})` : ""}
        </div>
        <div class="muted" style="font-size:11.5px;margin-top:4px;">
          ${withStagedCount} of ${jobs.length} have verified staged files preserved in <code>.ffq-staging/</code>.
        </div>
        ${distinctErrs.length === 1
          ? `<div style="font-size:11.5px;color:var(--warn);margin-top:6px;"><strong>Shared issue:</strong> ${escapeHtml(distinctErrs[0])}</div>`
          : (distinctErrs.length > 1
            ? `<div style="font-size:11.5px;color:var(--warn);margin-top:6px;">${distinctErrs.length} different issues across selection.</div>`
            : "")}
      </div>

      <div class="resolve-card">
        <div class="setup-kicker">Destination Override (Optional)</div>
        <div class="inline-row" style="gap:8px;margin-top:6px;">
          <button type="button" id="bres-pick-dir" class="btn btn-sm btn-secondary">Choose Target Folder…</button>
          <span id="bres-dir-lbl" class="mono muted truncate" style="font-size:11px;flex:1;">Use each job's planned path / template</span>
          <button type="button" id="bres-clear-dir" class="btn-link hidden" style="font-size:11px;">Clear</button>
        </div>
        <div class="field-block" style="margin-top:8px;">
          <span class="field-label">Or custom path template (applied per file, e.g. <code>$sourceFolder/encoded/$sourceFileName</code>)</span>
          <input id="bres-tmpl" type="text" class="full-input mono" style="font-size:11px;" value="${escapeHtml(q?.output_config?.path_template || "")}" placeholder="Leave empty to use Base / Target Folder" />
        </div>
        <div class="out-regex-row" style="margin-top:6px;">
          <input id="bres-rgx-find" type="text" class="full-input mono" style="font-size:11px;" value="${escapeHtml(q?.output_config?.regex_find || "")}" placeholder="Regex find on stem (optional)" />
          <input id="bres-rgx-rep" type="text" class="full-input mono" style="font-size:11px;" value="${escapeHtml(q?.output_config?.regex_replace || "")}" placeholder="Replace with" />
        </div>
      </div>

      <div class="resolve-card">
        <div class="setup-kicker">Batch Action (No Re-encoding Required)</div>
        <label class="inline-row" style="gap:6px;font-size:12px;margin:6px 0 8px;cursor:pointer;">
          <input type="checkbox" id="bres-keep-backup" checked />
          <span>Do not delete original files (keep originals / <code>.orig</code> backup copies)</span>
        </label>
        <div class="resolve-actions-grid">
          <button type="button" id="bres-publish" class="btn btn-sm btn-primary">Save All to Folder / Template</button>
          <button type="button" id="bres-keep-both" class="btn btn-sm btn-secondary">Keep Both (Auto Name)</button>
          <button type="button" id="bres-replace" class="btn btn-sm btn-secondary">Fault-Tolerant Replace All</button>
          <button type="button" id="bres-discard" class="btn btn-sm btn-danger-outline">Discard Staged &amp; Reset</button>
        </div>
        <div id="bres-progress-card" class="hidden" style="margin-top:10px;padding-top:8px;border-top:1px solid var(--border);">
          <div class="inline-row" style="justify-content:space-between;font-size:12px;">
            <strong id="bres-prog-title">Starting batch resolve…</strong>
            <span id="bres-prog-pct" class="muted tabular-nums">0%</span>
          </div>
          <div style="height:6px;border-radius:999px;background:var(--surface-2);overflow:hidden;margin:6px 0;">
            <div id="bres-prog-fill" style="height:100%;width:0%;background:var(--accent);transition:width .15s ease;"></div>
          </div>
          <div id="bres-prog-detail" class="muted truncate" style="font-size:11px;">Preparing…</div>
        </div>
      </div>
    `;

    openModalEl(`Batch Resolve ${jobs.length} Files`, wrap, [{ label: "Close", cls: "btn", onClick: closeModal }]);

    wrap.querySelector("#bres-pick-dir")?.addEventListener("click", async () => {
      const dir = await dialog.open({ directory: true });
      if (dir) {
        chosenDir = dir;
        if ($("bres-dir-lbl")) $("bres-dir-lbl").textContent = dir;
        $("bres-clear-dir")?.classList.remove("hidden");
      }
    });
    wrap.querySelector("#bres-clear-dir")?.addEventListener("click", () => {
      chosenDir = null;
      if ($("bres-dir-lbl")) $("bres-dir-lbl").textContent = "Use each job's planned path / template";
      $("bres-clear-dir")?.classList.add("hidden");
    });

    let batchRunning = false;
    const runBatch = async (action) => {
      if (batchRunning) return;
      batchRunning = true;
      const tmpl = ($("bres-tmpl")?.value || "").trim() || null;
      const rgxFind = ($("bres-rgx-find")?.value || "").trim() || null;
      const rgxRep = ($("bres-rgx-rep")?.value || "");
      const keepBackup = Boolean($("bres-keep-backup")?.checked);

      wrap.querySelectorAll("button, input").forEach((el) => { el.disabled = true; });
      const closeBtn = document.querySelector("#modal-actions button");
      if (closeBtn) closeBtn.disabled = true;
      const pCard = wrap.querySelector("#bres-progress-card");
      const pTitle = wrap.querySelector("#bres-prog-title");
      const pPct = wrap.querySelector("#bres-prog-pct");
      const pFill = wrap.querySelector("#bres-prog-fill");
      const pDet = wrap.querySelector("#bres-prog-detail");
      pCard?.classList.remove("hidden");

      let unlisten = null;
      try {
        unlisten = await event.listen("batch_resolve_progress", (ev) => {
          const p = ev.payload || {};
          const tot = Math.max(1, p.total || jobs.length);
          const done = Math.min(tot, p.done || 0);
          const pct = Math.round((done / tot) * 100);
          if (pTitle) pTitle.textContent = `Resolved ${done} / ${tot}… (${p.succeeded || 0} ok${p.failed ? `, ${p.failed} failed` : ""})`;
          if (pPct) pPct.textContent = `${pct}%`;
          if (pFill) pFill.style.width = `${pct}%`;
          if (pDet) pDet.textContent = p.current_file ? `${p.phase || "Working"}: ${p.current_file}` : "";
        });

        const res = await invoke("batch_resolve_staged_publish", {
          jobIds: jobs.map((x) => x.id),
          action,
          targetDir: chosenDir,
          pathTemplate: tmpl,
          regexFind: rgxFind,
          regexReplace: rgxFind ? rgxRep : null,
          keepOriginalBackup: keepBackup,
        });
        jobs.forEach((x) => queueCheckedIds.delete(x.id));
        closeModal();
        if (res.failed === 0) {
          showToast(`Batch resolved all ${res.succeeded} file(s).`, "success");
        } else {
          const firstErr = (res.results || []).find((r) => !r.ok)?.error || "Some items failed";
          showToast(`Resolved ${res.succeeded}/${res.total} file(s) (${res.failed} failed: ${firstErr}).`, "warn");
        }
      } catch (err) {
        showToast(String(err), "warn");
        wrap.querySelectorAll("button, input").forEach((el) => { el.disabled = false; });
        if (closeBtn) closeBtn.disabled = false;
      } finally {
        if (unlisten) unlisten();
        batchRunning = false;
      }
    };

    wrap.querySelector("#bres-publish")?.addEventListener("click", () => runBatch("publish_no_replace"));
    wrap.querySelector("#bres-keep-both")?.addEventListener("click", () => runBatch("keep_both"));
    wrap.querySelector("#bres-replace")?.addEventListener("click", () => runBatch("fault_tolerant_replace"));
    wrap.querySelector("#bres-discard")?.addEventListener("click", () => runBatch("discard_staged"));
  }

  async function openLivePreviewModal(jobId) {
    currentLiveJobId = jobId;
    await invoke("start_live_preview", { jobId });
    let showSideBySide = true;
    let showDelta = false;
    let deltaGain = 4;
    let soloPane = null;
    const jobRec = (snapshot?.jobs || []).find((x) => x.id === jobId) || null;
    let totalDur = Number(
      (snapshot?.active_progress?.job_id === jobId ? snapshot.active_progress.duration_secs : 0) ||
      jobRec?.probe?.format?.duration_secs ||
      0
    );
    let encodedSecs = Number(snapshot?.active_progress?.job_id === jobId ? snapshot.active_progress.out_time_secs : 0) || 0;
    let pinnedSeekSecs = null;
    let isScrubbing = false;
    let seekInFlight = false;

    const wrap = document.createElement("div");
    wrap.innerHTML = `
      <div class="inline-row" style="justify-content:space-between;gap:8px;margin-bottom:8px;flex-wrap:wrap;">
        <div id="lp-meta" class="tabular-nums" style="font-size:12px;">Waiting for first decodable frame…</div>
        <div class="inline-row" style="gap:10px;flex-wrap:wrap;">
          <label class="inline-row" style="gap:4px;font-size:12px;cursor:pointer;"><input type="checkbox" id="lp-sbs-chk" checked /> Ref | Test side-by-side</label>
          <label class="inline-row" style="gap:4px;font-size:12px;cursor:pointer;"><input type="checkbox" id="lp-delta-chk" /> Show Delta</label>
          <select id="lp-delta-gain" class="hidden" style="width:74px;font-size:11px;"><option value="4" selected>4× diff</option><option value="8">8× diff</option><option value="16">16× diff</option></select>
        </div>
      </div>
      <div id="lp-player-bar" class="lp-player-bar">
        <button type="button" id="lp-follow-btn" class="btn btn-sm lp-follow-btn is-live" title="Follow latest encoded frame">● Live</button>
        <span id="lp-time-cur" class="mono tabular-nums lp-time-lbl">${fmtDuration(encodedSecs)}</span>
        <div class="lp-track-wrap" title="Drag to inspect any already-encoded timestamp">
          <div class="lp-track-bg"></div>
          <div id="lp-track-encoded" class="lp-track-encoded" style="width:0%"></div>
          <div id="lp-track-playhead" class="lp-track-playhead" style="width:0%"></div>
          <input id="lp-scrub" class="lp-scrub-input" type="range" min="0" max="${totalDur > 0 ? totalDur.toFixed(2) : Math.max(10, encodedSecs).toFixed(2)}" step="0.2" value="${encodedSecs.toFixed(2)}" />
        </div>
        <span id="lp-time-end" class="mono tabular-nums lp-time-lbl muted">${fmtDuration(encodedSecs)} encoded${totalDur > 0 ? ` / ${fmtDuration(totalDur)} (0%)` : ""}</span>
      </div>
      <div id="lp-grid" class="compare-grid">
        <div id="lp-pane-orig" class="compare-pane">
          <div class="compare-label"><span>Reference (Original)</span><button type="button" class="compare-pane-expand-btn" data-lp-solo="orig">Expand</button></div>
          <img id="lp-img-orig" alt="Reference frame" />
        </div>
        <div id="lp-pane-enc" class="compare-pane">
          <div class="compare-label"><span>Test (Encoded Live)</span><button type="button" class="compare-pane-expand-btn" data-lp-solo="enc">Expand</button></div>
          <img id="lp-img-enc" alt="Live encoded frame" />
        </div>
        <div id="lp-pane-delta" class="compare-pane hidden">
          <div class="compare-label"><span id="lp-delta-lbl">Delta (Amplified 4× Diff)</span><button type="button" class="compare-pane-expand-btn" data-lp-solo="delta">Expand</button></div>
          <img id="lp-img-delta" alt="Delta difference frame" />
        </div>
      </div>
    `;
    openModalEl("Live Comparison Preview (Silent)", wrap, [{ label: "Hide preview", cls: "btn btn-primary", onClick: closeModal }], { wide: true });

    const syncGridLayout = () => {
      const grid = $("lp-grid");
      const pOrig = $("lp-pane-orig");
      const pEnc = $("lp-pane-enc");
      const pDelta = $("lp-pane-delta");
      if (!grid || !pOrig || !pEnc || !pDelta) return;
      pOrig.classList.toggle("hidden", !showSideBySide);
      pDelta.classList.toggle("hidden", !showDelta);
      if ((soloPane === "orig" && !showSideBySide) || (soloPane === "delta" && !showDelta)) {
        soloPane = null;
      }
      grid.classList.remove("cols-1", "cols-3");
      const panesVisible = (showSideBySide ? 1 : 0) + 1 + (showDelta ? 1 : 0);
      if (panesVisible === 1) grid.classList.add("cols-1");
      else if (panesVisible === 3) grid.classList.add("cols-3");
      grid.classList.toggle("has-solo", Boolean(soloPane));
      pOrig.classList.toggle("pane-solo", soloPane === "orig");
      pEnc.classList.toggle("pane-solo", soloPane === "enc");
      pDelta.classList.toggle("pane-solo", soloPane === "delta");
      wrap.querySelectorAll("[data-lp-solo]").forEach((btn) => {
        const key = btn.getAttribute("data-lp-solo");
        btn.textContent = soloPane === key ? "Split View" : "Expand";
      });
      if ($("lp-delta-lbl")) $("lp-delta-lbl").textContent = `Delta (Amplified ${deltaGain}× Diff)`;
    };
    wrap.querySelectorAll("[data-lp-solo]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const key = btn.getAttribute("data-lp-solo");
        soloPane = soloPane === key ? null : key;
        syncGridLayout();
      });
    });

    const sbsChk = $("lp-sbs-chk");
    const deltaChk = $("lp-delta-chk");
    const gainSel = $("lp-delta-gain");
    const scrubEl = $("lp-scrub");
    const followBtn = $("lp-follow-btn");
    const trackEnc = $("lp-track-encoded");
    const trackPlay = $("lp-track-playhead");
    const timeCurEl = $("lp-time-cur");
    const timeEndEl = $("lp-time-end");

    const syncPlayerBar = (li, ap, matchedTs) => {
      if (ap?.duration_secs > 0) totalDur = Number(ap.duration_secs);
      encodedSecs = Math.max(
        encodedSecs,
        Number(li?.encoded_secs || 0),
        Number(ap?.out_time_secs || 0),
        Number(li?.media_time_secs || 0)
      );
      const sliderMax = totalDur > 0 ? totalDur : Math.max(10, encodedSecs, 1);
      if (scrubEl) {
        scrubEl.max = sliderMax.toFixed(2);
        scrubEl.disabled = Boolean(li?.limitation);
      }
      const curPos = isScrubbing
        ? Number(scrubEl?.value || 0)
        : (pinnedSeekSecs != null
            ? (matchedTs != null ? matchedTs : pinnedSeekSecs)
            : (matchedTs != null ? matchedTs : encodedSecs));
      const encPct = sliderMax > 0 ? Math.min(100, (encodedSecs / sliderMax) * 100) : 0;
      const playPct = sliderMax > 0 ? Math.min(100, (curPos / sliderMax) * 100) : 0;
      if (trackEnc) trackEnc.style.width = `${encPct.toFixed(2)}%`;
      if (trackPlay) trackPlay.style.width = `${playPct.toFixed(2)}%`;
      if (scrubEl && !isScrubbing) {
        scrubEl.value = Math.min(sliderMax, Math.max(0, curPos)).toFixed(2);
      }
      if (timeCurEl) timeCurEl.textContent = fmtDuration(curPos);
      if (timeEndEl) {
        const pctTotal = totalDur > 0 ? ` / ${fmtDuration(totalDur)} (${Math.min(100, (encodedSecs / totalDur) * 100).toFixed(0)}%)` : "";
        timeEndEl.textContent = `${fmtDuration(encodedSecs)} encoded${pctTotal}`;
      }
      if (followBtn) {
        const isLive = pinnedSeekSecs == null && !isScrubbing;
        followBtn.classList.toggle("is-live", isLive);
        followBtn.textContent = isLive ? "● Live" : "↺ Resume Live";
      }
    };

    const applyBundle = (bundle) => {
      const li = bundle?.info;
      const ap = snapshot?.active_progress && snapshot.active_progress.job_id === jobId ? snapshot.active_progress : null;
      const ts = bundle?.matched_ts_secs != null ? bundle.matched_ts_secs : li?.media_time_secs;
      syncPlayerBar(li, ap, ts);
      if ($("lp-meta")) {
        const lpParts = [];
        if (li && !li.waiting_first_frame) {
          lpParts.push(`${pinnedSeekSecs != null ? "Scrubbed" : "Live"} ${fmtDuration(ts ?? 0)} · Frame #${li.frame_seq} · ${li.mode}`);
        } else if (li?.limitation) {
          lpParts.push(li.limitation);
        } else {
          lpParts.push("Waiting for first decodable frame…");
        }
        if (ap) {
          if (ap.bytes_written > 0) lpParts.push(`Output ${fmtBytes(ap.bytes_written)}`);
          if (ap.est_final_ratio) lpParts.push(`Est. Ratio ${ap.est_final_ratio.toFixed(2)}:1`);
          if (ap.speed) lpParts.push(`${ap.speed.toFixed(2)}x${ap.fps ? ` (${ap.fps.toFixed(1)} fps)` : ""}`);
        }
        if (showDelta && bundle?.mae_pct != null) {
          lpParts.push(`MAE ${bundle.mae_pct.toFixed(2)}% · PSNR ${bundle.psnr_db?.toFixed(1) ?? "—"} dB`);
        }
        $("lp-meta").textContent = lpParts.join(" · ");
      }
      if (bundle?.enc_data_url && $("lp-img-enc")) $("lp-img-enc").src = bundle.enc_data_url;
      if (bundle?.orig_data_url && $("lp-img-orig")) $("lp-img-orig").src = bundle.orig_data_url;
      if (showDelta && bundle?.delta_data_url && $("lp-img-delta")) $("lp-img-delta").src = bundle.delta_data_url;
    };

    scrubEl?.addEventListener("input", () => {
      isScrubbing = true;
      const raw = Number(scrubEl.value);
      const clamped = Math.min(raw, Math.max(0, encodedSecs));
      if (raw > clamped) scrubEl.value = clamped.toFixed(2);
      pinnedSeekSecs = clamped;
      syncPlayerBar(null, null, clamped);
    });
    scrubEl?.addEventListener("change", async () => {
      const target = Math.min(Number(scrubEl.value), Math.max(0, encodedSecs));
      pinnedSeekSecs = target;
      isScrubbing = false;
      syncPlayerBar(null, null, target);
      if (seekInFlight) return;
      seekInFlight = true;
      try {
        const b = await invoke("seek_live_preview", {
          jobId,
          timestampSecs: target,
          includeDelta: showDelta,
          deltaGain,
        });
        applyBundle(b);
      } catch (_) {} finally {
        seekInFlight = false;
      }
    });
    followBtn?.addEventListener("click", async () => {
      pinnedSeekSecs = null;
      isScrubbing = false;
      syncPlayerBar(null, null, encodedSecs);
      try {
        const b = await invoke("seek_live_preview", {
          jobId,
          timestampSecs: null,
          includeDelta: showDelta,
          deltaGain,
        });
        applyBundle(b);
      } catch (_) {}
    });

    sbsChk?.addEventListener("change", () => { showSideBySide = sbsChk.checked; syncGridLayout(); });
    deltaChk?.addEventListener("change", () => {
      showDelta = deltaChk.checked;
      gainSel?.classList.toggle("hidden", !showDelta);
      syncGridLayout();
    });
    gainSel?.addEventListener("change", () => { deltaGain = Number(gainSel.value || 4); syncGridLayout(); });
    syncGridLayout();

    const pollOnce = async () => {
      try {
        const bundle = await invoke("get_live_comparison_bundle", {
          includeDelta: showDelta,
          deltaGain,
        });
        applyBundle(bundle);
      } catch (_) {}
    };

    pollOnce();
    livePreviewTimer = setInterval(pollOnce, 550);
  }

  function openTrashReviewModal(plan, onConfirm) {
    const wrap = document.createElement("div");
    const blockedNote = !plan.trash_supported && plan.trash_support_error
      ? `<div class="setup-card" style="border-color:var(--danger,#e5484d);margin-bottom:10px;"><strong style="color:var(--danger,#e5484d);">Recoverable OS Trash Unavailable</strong><div class="muted" style="font-size:12px;margin-top:4px;">${escapeHtml(plan.trash_support_error)}</div></div>`
      : "";
    const rowsHtml = (plan.items || []).map((it) => `
      <tr>
        <td><strong>${escapeHtml(it.filename)}</strong></td>
        <td class="mono muted" style="max-width:240px;word-break:break-all;">${escapeHtml(it.parent_dir)}</td>
        <td class="tabular-nums">${fmtBytes(it.size_bytes)}</td>
        <td>${it.eligible ? `<span class="badge badge-ok">Ready</span>` : `<span class="badge badge-warn">${escapeHtml(it.reason || "Blocked")}</span>`}</td>
      </tr>
    `).join("");

    wrap.innerHTML = `
      ${blockedNote}
      <p style="margin:0 0 8px;"><strong>Scope:</strong> ${escapeHtml(plan.queue_name || "Library Duplicate Selection")} · <strong>${plan.eligible_count}</strong> file${plan.eligible_count === 1 ? "" : "s"} (${fmtBytes(plan.total_bytes)}) will move to recoverable OS Trash${plan.blocked_count > 0 ? ` · <strong>${plan.blocked_count}</strong> protected/blocked` : ""}.</p>
      <div style="max-height:260px;overflow:auto;border:1px solid var(--border);border-radius:8px;">
        <table class="table-simple" style="margin:0;">
          <thead><tr><th>Filename</th><th>Folder</th><th>Size</th><th>Status</th></tr></thead>
          <tbody>${rowsHtml}</tbody>
        </table>
      </div>
    `;
    const btns = [{ label: "Cancel", cls: "btn", onClick: closeModal }];
    if (plan.eligible_count > 0 && (plan.trash_supported || plan.eligible_count > 0)) {
      btns.push({
        label: `Move ${plan.eligible_count} (${fmtBytes(plan.total_bytes)}) to OS Trash`,
        cls: "btn btn-danger",
        onClick: async () => {
          closeModal();
          await onConfirm();
        },
      });
    }
    openModalEl("Review Files Before Moving to OS Trash", wrap, btns);
  }

  async function trashOrgSelected(q) {
    const selSet = getOrgSelectedSet(q.id);
    const ids = Array.from(selSet);
    if (ids.length === 0) return;
    try {
      const reason = organizeSideTab === "duplicates" ? "queue_duplicate_group" : "queue_specific_items";
      const plan = await invoke("preview_tab_trash", {
        queueId: q.id,
        itemIds: ids,
        removalReason: reason,
      });
      openTrashReviewModal(plan, async () => {
        try {
          const res = await invoke("execute_tab_trash_plan", { planId: plan.plan_id });
          for (const o of res.outcomes || []) {
            if (o.moved) selSet.delete(o.item_id);
          }
          const firstErr = (res.outcomes || []).find((o) => !o.moved && o.error)?.error;
          if (res.moved_count > 0) {
            showToast(
              `Moved ${res.moved_count} file${res.moved_count === 1 ? "" : "s"} to recoverable OS Trash${res.failed_count > 0 ? ` (${res.failed_count} kept: ${firstErr || "blocked"})` : ""}.`,
              res.failed_count > 0 ? "warn" : "success"
            );
          } else {
            showToast(firstErr || "No files were moved to Trash.", "warn");
          }
          await refreshSnapshot();
        } catch (err) {
          showToast(String(err), "warn");
        }
      });
    } catch (err) {
      showToast(String(err), "warn");
    }
  }

  async function triggerTabWatermarkScan(q) {
    if (!q || ocrScanning) return;
    ocrScanning = true;
    renderAll();
    try {
      const count = await invoke("tab_extract_watermarks", { queueId: q.id });
      tabOcrCompletedQueues.add(q.id);
      showToast(`Extracted ${count} watermark / text hit${count === 1 ? "" : "s"}.`, count > 0 ? "success" : "info");
      await loadOrganizeOverview(q.id, true);
    } catch (err) {
      showToast(String(err), "warn");
    } finally {
      ocrScanning = false;
      renderAll();
    }
  }

  async function triggerTabFaceScan(q) {
    if (!q || faceScanning) return;
    faceScanning = true;
    renderAll();
    try {
      const count = await invoke("tab_run_face_grouping", { queueId: q.id });
      tabFacesCompletedQueues.add(q.id);
      showToast(`Detected ${count} face observation${count === 1 ? "" : "s"}.`, count > 0 ? "success" : "info");
      await loadOrganizeOverview(q.id, true);
    } catch (err) {
      showToast(String(err), "warn");
    } finally {
      faceScanning = false;
      renderAll();
    }
  }

  async function runMoveByTag(q, dryRun) {
    const tagName = moveSelectedTag.trim();
    const destDir = moveFolderTargetDir.trim();
    if (!tagName || !destDir) return showToast("Pick both a tag and a destination folder.", "warn");
    try {
      const planId = dryRun ? null : movePreviewResult?.plan_id || null;
      if (!dryRun && !planId) {
        return showToast("Click Preview Matching Files first to review the exact destinations.", "warn");
      }
      const res = await invoke("tab_move_by_tag", {
        queueId: q.id,
        tagName,
        destDir,
        copyOnly: moveCopyOnly,
        dryRun,
        preserveSubfolders: movePreserveSubfolders,
        collisionPolicy: moveCollisionPolicy,
        planId,
      });
      res._queueId = q.id;
      movePreviewResult = res;
      if (!dryRun) {
        const retNote = res.retained_count > 0 ? ` · ${res.retained_count} copied; original retained` : "";
        showToast(
          `${moveCopyOnly ? "Copied" : "Moved"} ${res.moved_count} file(s) tagged "${tagName}"${retNote}.`,
          res.moved_count > 0 && res.errors.length === 0 ? "success" : "warn"
        );
        await refreshSnapshot();
      } else {
        renderOrganizeView(q, activeQueueJobs());
      }
    } catch (err) {
      showToast(String(err), "warn");
    }
  }

  async function triggerTabDedupeScan(q) {
    if (!q || dedupeScanning) return;
    dedupeScanning = true;
    tabDedupeProgressByQueue.set(q.id, { phase: "Starting", done: 0, total: 0, pct: 0, current_file: "" });
    renderAll();
    try {
      const res = await invoke("run_tab_dedupe_scan", {
        queueId: q.id,
        alsoSha256: dedupeAlsoSha256,
        includePerceptual: dedupePerceptual,
      });
      tabDedupeCompletedQueues.add(q.id);
      showToast(
        `Scan finished: ${res.length} exact / similar group${res.length === 1 ? "" : "s"} found.`,
        res.length > 0 ? "success" : "info"
      );
      await loadOrganizeOverview(q.id, true);
    } catch (err) {
      showToast(String(err), "warn");
    } finally {
      dedupeScanning = false;
      await refreshSnapshot();
    }
  }

  // =========================================================================
  // 7. EVENT LISTENERS & BACKEND SUBSCRIPTIONS
  // =========================================================================
  $("open-icon-modal-btn").onclick = openIconShowcaseModal;
  $("footer-icon-btn").onclick = openIconShowcaseModal;
  $("btn-tools-status").onclick = openToolsModal;
  $("btn-new-queue").onclick = async () => {
    await invoke("create_queue_tab", { name: null, tabType: "explore" });
    if (currentPlatformView !== "transcode") {
      window.dispatchEvent(new CustomEvent("ms-request-switch-view", { detail: { view: "transcode" } }));
    }
  };

  window.addEventListener("ms-open-settings-tab", () => {
    settingsTabOpen = true;
    renderTabs();
  });
  window.addEventListener("ms-view-changed", (e) => {
    currentPlatformView = e.detail?.view || "transcode";
    if (currentPlatformView === "settings") settingsTabOpen = true;
    renderTabs();
  });
  window.addEventListener("ms-tasks-count-changed", (e) => {
    latestTasksCount = Number(e.detail?.count || 0);
    const q = activeQueue();
    if (q && activeMode(q) === "organize") renderOrganizeView(q, activeQueueJobs());
  });
  window.addEventListener("ms-catalog-dup-status", (e) => {
    const d = e.detail || {};
    catalogDupStatus = {
      status: d.status || catalogDupStatus.status,
      pct: d.pct ?? catalogDupStatus.pct,
      count: d.count !== undefined ? d.count : catalogDupStatus.count,
      scanned: Boolean(d.scanned || catalogDupStatus.scanned),
    };
    const pill = document.querySelector('#org-side-rail [data-org-side="catalog_dups"] .org-side-status');
    if (pill) {
      pill.className = `org-side-status ${
        catalogDupStatus.status === "running"
          ? "is-running"
          : catalogDupStatus.status === "failed"
            ? "is-err"
            : catalogDupStatus.scanned
              ? "is-done"
              : "is-idle"
      }`;
      pill.textContent = catalogDupStatus.status === "running"
        ? `Running ${Math.round(catalogDupStatus.pct || 0)}%`
        : catalogDupStatus.status === "failed"
          ? "Failed"
          : catalogDupStatus.scanned
            ? `${catalogDupStatus.count ?? 0} grp`
            : "Not started";
    }
  });
  event.listen("tab_dedupe_progress", (e) => {
    const p = e.payload || {};
    if (!p.queue_id) return;
    tabDedupeProgressByQueue.set(p.queue_id, p);
    const q = activeQueue();
    if (!q || q.id !== p.queue_id || activeMode(q) !== "organize") return;
    const pill = document.querySelector('#org-side-rail [data-org-side="duplicates"] .org-side-status');
    if (pill && dedupeScanning) {
      pill.className = "org-side-status is-running";
      pill.textContent = `Running ${Math.round(p.pct || 0)}%`;
    }
    const titleEl = $("org-dedupe-prog-title");
    const pctEl = $("org-dedupe-prog-pct");
    const fillEl = $("org-dedupe-prog-fill");
    const fileEl = $("org-dedupe-prog-file");
    const btnEl = $("btn-tab-dedupe-scan");
    const pct = Math.max(0, Math.min(100, Math.round(p.pct || 0)));
    if (titleEl) titleEl.textContent = `${p.phase || "Scanning"}${p.total ? ` (${p.done || 0}/${p.total})` : ""}`;
    if (pctEl) pctEl.textContent = `${pct}%`;
    if (fillEl) fillEl.style.width = `${Math.max(2, pct)}%`;
    if (fileEl) fileEl.textContent = p.current_file || "";
    if (btnEl && dedupeScanning) btnEl.textContent = `Scanning (${pct}%)…`;
  });
  window.addEventListener("ms-faces-enabled-changed", (e) => {
    const nextEnabled = Boolean(e.detail?.enabled);
    if (catalogFacesEnabled === nextEnabled) return;
    catalogFacesEnabled = nextEnabled;
    const q = activeQueue();
    if (q && activeMode(q) === "organize") renderOrganizeView(q, activeQueueJobs());
  });
  window.addEventListener("ms-open-organize-subtab", async (e) => {
    const subtab = e.detail?.subtab || "library";
    if (currentPlatformView !== "transcode") {
      window.dispatchEvent(new CustomEvent("ms-request-switch-view", { detail: { view: "transcode" } }));
    }
    const q = activeQueue();
    if (q && activeMode(q) !== "organize") {
      await invoke("set_queue_tab_type", { queueId: q.id, tabType: "organize" });
    }
    organizeSideTab = subtab;
    activeEmbeddedTool = null;
    const aq = activeQueue();
    if (aq) {
      renderOrganizeView(aq, activeQueueJobs());
      renderActionBar();
      renderSidebar();
    }
  });
  window.addEventListener("ms-open-tab-encode", async () => {
    if (currentPlatformView !== "transcode") {
      window.dispatchEvent(new CustomEvent("ms-request-switch-view", { detail: { view: "transcode" } }));
    }
    const q = activeQueue();
    if (q) {
      setActiveEncodeSubView(q, "list");
      if (activeMode(q) !== "encode") {
        await invoke("set_queue_tab_type", { queueId: q.id, tabType: "encode" });
      }
      renderWorkspace();
      renderActionBar();
      renderSidebar();
    }
  });
  window.addEventListener("ms-open-tools-modal", openToolsModal);

  $("btn-toggle-inspector").onclick = () => {
    sidebarOpen = !sidebarOpen;
    renderSidebar();
  };
  $("sidebar-tab-setup").onclick = () => { sidebarMode = "setup"; renderSidebar(); };
  $("sidebar-tab-job").onclick = () => { sidebarMode = "job"; renderSidebar(); };

  document.querySelectorAll("#tab-mode-switcher .tab-mode-btn").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const q = activeQueue();
      if (!q) return;
      const nextMode = btn.getAttribute("data-tab-mode");
      if (activeMode(q) === nextMode) return;
      sidebarMode = nextMode === "explore" || nextMode === "repair" ? "job" : "setup";
      await invoke("set_queue_tab_type", { queueId: q.id, tabType: nextMode });
      showToast(`Switched "${q.name}" to ${(MODE_META[nextMode] || MODE_META.encode).fullLabel} mode`, "info");
    });
  });

  const pickFiles = async () => {
    const res = await dialog.open({ multiple: true });
    if (res) startImportFlow(Array.isArray(res) ? res : [res]);
  };
  const pickFolder = async () => {
    const res = await dialog.open({ directory: true, multiple: true });
    if (res) startImportFlow(Array.isArray(res) ? res : [res]);
  };
  $("btn-add-files").onclick = pickFiles;
  $("btn-empty-files").onclick = pickFiles;
  $("btn-add-folder").onclick = pickFolder;
  $("btn-empty-folder").onclick = pickFolder;

  $("btn-preview-15s").onclick = () => {
    const jobs = activeQueueJobs();
    const job = jobs.find((j) => j.id === selectedJobId) || jobs[0];
    if (job) openSamplePreviewModal(job);
  };

  $("btn-forward-tab").onclick = () => openForwardModal();

  $("btn-start-queue").onclick = async () => {
    const q = activeQueue();
    if (!q) return;
    const mode = activeMode(q);
    const jobs = activeQueueJobs();

    if (mode === "explore") {
      const comp = jobs.filter((j) => ["compress_balanced", "compress_compact"].includes(jobDecision(j)));
      return openForwardModal(comp.map((j) => j.id), "encode", "clips tagged for compression", false);
    }
    if (mode === "organize") {
      if (organizeSideTab === "watermarks") return triggerTabWatermarkScan(q);
      if (organizeSideTab === "faces") return triggerTabFaceScan(q);
      if (organizeSideTab === "folder") return runMoveByTag(q, true);
      if (getOrgSelectedSet(q.id).size > 0) return trashOrgSelected(q);
      return triggerTabDedupeScan(q);
    }
    if (mode === "repair") {
      const unrepaired = jobs.filter((j) => !["recovered", "partial_recovery"].includes(snapshot.tab_repair_items?.[j.id]?.status)).map((j) => j.id);
      if (unrepaired.length > 0) await invoke("run_tab_repair_execute", { queueId: q.id, jobIds: unrepaired });
      return;
    }

    const selectedIds = jobs.filter((j) => checkedJobIds.has(j.id) && isEncodeSelectableJob(j) && j.plan?.is_ready).map((j) => j.id);
    if (selectedIds.length === 0) {
      return showToast("Check at least one video in the list before adding to the Queue.", "warn");
    }
    try {
      const resp = await invoke("enqueue_jobs", { queueId: q.id, jobIds: selectedIds, startNow: true, consentConfirmed: null });
      if (resp && resp.requires_cleanup_consent) {
        openEnqueueConsentModal(q, resp, selectedIds);
      } else {
        selectedIds.forEach((id) => checkedJobIds.delete(id));
        showToast(`Added ${selectedIds.length} video${selectedIds.length === 1 ? "" : "s"} to the Encode Queue — processing started.`, "success");
      }
    } catch (err) {
      showToast(String(err), "warn");
    }
  };

  $("btn-view-encode-stats")?.addEventListener("click", () => {
    const q = activeQueue();
    if (!q) return;
    setActiveEncodeSubView(q, activeEncodeSubView(q) === "stats" ? "list" : "stats");
    renderWorkspace();
    renderActionBar();
  });

  $("btn-view-encode-queue")?.addEventListener("click", () => {
    const q = activeQueue();
    if (!q) return;
    setActiveEncodeSubView(q, activeEncodeSubView(q) === "queue" ? "list" : "queue");
    renderWorkspace();
    renderActionBar();
  });

  $("btn-pause-after").onclick = () => invoke("pause_after_current", { queueId: activeQueue().id });
  $("btn-cancel-current").onclick = () => invoke("cancel_current_file", { jobId: null });
  $("btn-live-monitor").onclick = () => {
    const enc = activeQueueJobs().find((j) => j.status === "encoding");
    if (enc) openLivePreviewModal(enc.id);
  };
  $("btn-reset-col-sort")?.addEventListener("click", () => {
    encodeSort = { col: null, dir: "desc" };
    renderQueueList(activeQueue(), activeQueueJobs());
  });
  $("enc-search-input")?.addEventListener("input", (e) => {
    encodeFilters.search = e.target.value;
    renderQueueList(activeQueue(), activeQueueJobs());
  });
  $("enc-search-mode-seg")?.querySelectorAll("[data-search-mode]").forEach((btn) => {
    btn.addEventListener("click", () => {
      encodeFilters.searchMode = btn.getAttribute("data-search-mode");
      renderQueueList(activeQueue(), activeQueueJobs());
    });
  });
  $("btn-more-filters")?.addEventListener("click", () => {
    const dr = $("encode-more-filter-drawer");
    if (!dr) return;
    const isHidden = dr.classList.toggle("hidden");
    $("btn-more-filters").setAttribute("aria-expanded", String(!isHidden));
    syncEncodeFilterControls();
    if (!isHidden) renderFilterRulesDrawer(activeQueueJobs());
  });
  document.addEventListener("click", (e) => {
    if (activeColPopover && !activeColPopover.contains(e.target) && !e.target.closest("[data-col-flt]") && !e.target.closest("[data-edit-chip]")) {
      closeColFilterPopover();
    }
  });
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") closeColFilterPopover();
  });
  $("btn-sel-non-modern").onclick = () => {
    const jobs = activeQueueJobs();
    checkedJobIds.clear();
    let count = 0;
    for (const j of jobs) {
      const info = jobVideoInfo(j);
      if (isEncodeSelectableJob(j) && j.probe && !isModernCodec(info.codec)) {
        checkedJobIds.add(j.id);
        count++;
      }
    }
    syncEncodeSelectionUi();
    renderActionBar();
    renderSidebar();
    showToast(`Selected ${count} non-HEVC/AV1 file${count === 1 ? "" : "s"}.`, "info");
  };
  $("btn-desel-all").onclick = () => {
    checkedJobIds.clear();
    syncEncodeSelectionUi();
    renderActionBar();
    renderSidebar();
  };
  $("btn-triage-skip-hevc").onclick = async () => {
    const ids = activeQueueJobs().filter((j) => !isQueuedJob(j) && j.status === "listed" && isModernCodec(jobVideoInfo(j).codec)).map((j) => j.id);
    if (ids.length > 0) {
      ids.forEach((id) => checkedJobIds.delete(id));
      await invoke("remove_pending_jobs", { jobIds: ids });
      showToast(`Removed ${ids.length} already HEVC/AV1 file${ids.length === 1 ? "" : "s"} from tab`, "info");
    }
  };
  $("btn-retry-failed").onclick = () => {
    const ids = activeQueueJobs().filter((j) => ["failed", "canceled", "interrupted", "needs_attention"].includes(j.status)).map((j) => j.id);
    if (ids.length > 0) invoke("retry_jobs", { jobIds: ids });
  };
  $("btn-clear-completed").onclick = () => {
    const ids = activeQueueJobs().filter((j) => ["completed", "below_savings_target", "canceled"].includes(j.status)).map((j) => j.id);
    if (ids.length > 0) invoke("dequeue_jobs", { jobIds: ids });
  };

  // Segmented setup controls in sidebar
  document.querySelectorAll("[data-seg]").forEach((grp) => {
    const key = grp.getAttribute("data-seg");
    grp.querySelectorAll(".seg-btn").forEach((btn) => {
      btn.addEventListener("click", () => {
        const val = btn.getAttribute("data-val");
        patchActiveQueueSettings((p) => {
          p.recipe[key] = val;
          if (key === "family" || key === "codec" || key === "variant") applyCodecDefaults(p.recipe);
        });
      });
    });
  });

  $("sel-profile").onchange = (e) => { if (e.target.value) invoke("select_profile_for_queue", { queueId: activeQueue().id, profileId: e.target.value }); };
  $("btn-profile-menu").onclick = openProfilesModal;
  $("btn-apply-waiting").onclick = async () => {
    const q = activeQueue();
    if (!q || activeEncodeSubView(q) !== "queue") return;
    const pendingStatuses = ["queued", "ready", "needs_attention", "interrupted", "failed", "canceled"];
    const qJobs = activeQueueJobs().filter((j) => j.status !== "listed" && pendingStatuses.includes(j.status));
    const checkedQueued = qJobs.filter((j) => queueCheckedIds.has(j.id)).map((j) => j.id);
    const targetIds = checkedQueued.length > 0 ? checkedQueued : qJobs.map((j) => j.id);
    if (targetIds.length === 0) return;
    const btn = $("btn-apply-waiting");
    const prevText = btn.textContent;
    btn.disabled = true;
    btn.textContent = "Applying…";
    try {
      const updated = await invoke("apply_queue_settings_to_waiting", { queueId: q.id, jobIds: targetIds });
      showToast(`Updated target recipe on ${updated} queued item${updated === 1 ? "" : "s"}.`, "success");
    } catch (err) {
      showToast(String(err), "warn");
    } finally {
      btn.textContent = prevText;
      renderSidebar();
    }
  };

  $("rng-crf").oninput = (e) => { $("inp-crf").value = e.target.value; };
  $("rng-crf").onchange = (e) => patchActiveQueueSettings((p) => { p.recipe.crf = Number(e.target.value); });
  $("inp-crf").onchange = (e) => { $("rng-crf").value = e.target.value; patchActiveQueueSettings((p) => { p.recipe.crf = Number(e.target.value); }); };
  $("btn-reset-preset").onclick = () => patchActiveQueueSettings((p) => {
    p.recipe.tune = null;
    p.recipe.ten_bit = p.recipe.family !== "remux";
    p.recipe.aq_mode = null;
    applyCodecDefaults(p.recipe);
  });
  $("sel-tune")?.addEventListener("change", (e) => patchActiveQueueSettings((p) => {
    p.recipe.tune = e.target.value || null;
  }));
  $("sel-aq-mode")?.addEventListener("change", (e) => patchActiveQueueSettings((p) => {
    p.recipe.aq_mode = e.target.value ? Number(e.target.value) : null;
  }));
  $("chk-ten-bit")?.addEventListener("change", (e) => patchActiveQueueSettings((p) => {
    p.recipe.ten_bit = e.target.checked;
  }));
  $("btn-anime-preset-quick")?.addEventListener("click", () => {
    patchActiveQueueSettings((p) => {
      p.recipe.codec = "hevc";
      p.recipe.tune = "animation";
      p.recipe.ten_bit = true;
      p.recipe.aq_mode = 3;
      if (Number(p.recipe.crf) > 21) p.recipe.crf = 19;
    });
    showToast("Applied Anime 10-bit HEVC tuning (animation + 10-bit + AQ 3).", "success");
  });
  document.querySelectorAll("[data-help-toggle]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const box = $(btn.getAttribute("data-help-toggle"));
      if (!box) return;
      const open = !box.classList.toggle("hidden");
      btn.classList.toggle("active", open);
    });
  });
  $("btn-choose-dest").onclick = async () => { const dir = await dialog.open({ directory: true }); if (dir) patchActiveQueueSettings((p) => { p.destination_root = dir; }); };
  $("btn-reset-dest-root")?.addEventListener("click", () => patchActiveQueueSettings((p) => { p.destination_root = null; }));
  document.querySelectorAll("#seg-output-mode [data-out-mode]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const mode = btn.getAttribute("data-out-mode");
      patchActiveQueueSettings((p) => { p.output_config = { ...(p.output_config || defaultOutputConfig()), mode }; });
    });
  });
  $("sel-replace-behavior")?.addEventListener("change", (e) => {
    patchActiveQueueSettings((p) => { p.output_config = { ...(p.output_config || defaultOutputConfig()), replace_behavior: e.target.value }; });
  });
  document.querySelectorAll(".out-chip-btn[data-out-tmpl]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const val = btn.getAttribute("data-out-tmpl") || "";
      if ($("inp-out-template")) $("inp-out-template").value = val;
      patchActiveQueueSettings((p) => { p.output_config = { ...(p.output_config || defaultOutputConfig()), path_template: val || null }; });
    });
  });
  $("inp-out-template")?.addEventListener("change", (e) => {
    const val = e.target.value.trim();
    patchActiveQueueSettings((p) => { p.output_config = { ...(p.output_config || defaultOutputConfig()), path_template: val || null }; });
  });
  $("inp-out-regex-find")?.addEventListener("change", (e) => {
    const val = e.target.value;
    patchActiveQueueSettings((p) => { p.output_config = { ...(p.output_config || defaultOutputConfig()), regex_find: val.trim() ? val : null }; }).catch((err) => showToast(String(err), "warn"));
  });
  $("inp-out-regex-replace")?.addEventListener("change", (e) => {
    const val = e.target.value;
    patchActiveQueueSettings((p) => { p.output_config = { ...(p.output_config || defaultOutputConfig()), regex_replace: val !== "" ? val : null }; });
  });
  $("btn-preflight-preview")?.addEventListener("click", () => {
    const q = activeQueue();
    if (q) openPreflightPreviewModal(q).catch((err) => showToast(String(err), "warn"));
  });
  $("btn-volume-reserve").onclick = () => {
    const vol = findQueueVolumeInfo(activeQueue());
    if (!vol) return showToast("Choose a destination folder first.", "info");
    openPromptModal("Configure Volume Reserve", `Reserve (GiB) for ${vol.mount_point}:`, (vol.reserve_bytes / (1024 ** 3)).toFixed(1), (val) => {
      invoke("set_volume_reserve", { volumeId: vol.volume_id, mountHint: vol.mount_point, reserveBytes: Math.round((Number(val) || 0) * 1024 ** 3) });
    });
  };
  $("chk-keep-original-later")?.addEventListener("change", (e) => {
    const keep = Boolean(e.target.checked);
    patchActiveQueueSettings((p) => {
      const mode = p.output_config?.mode || "template_folder";
      if (mode === "replace_original") {
        p.output_config = { ...(p.output_config || defaultOutputConfig()), replace_behavior: keep ? "keep_for_comparison" : "auto_delete_original" };
      } else {
        p.cleanup_policy = keep ? "review_after_completion" : "trash_after_each_file";
      }
    });
  });
  $("sel-cleanup-policy").onchange = (e) => patchActiveQueueSettings((p) => { p.cleanup_policy = e.target.value; });
  $("chk-min-savings").onchange = (e) => patchActiveQueueSettings((p) => { p.min_savings_enabled = e.target.checked; });
  $("inp-min-savings-pct").onchange = (e) => patchActiveQueueSettings((p) => { p.min_savings_pct = Number(e.target.value); });
  $("inp-min-savings-mb")?.addEventListener("change", (e) => patchActiveQueueSettings((p) => { p.min_savings_mb = Math.max(0, Number(e.target.value) || 0); }));
  document.querySelectorAll("[data-savings-preset]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const [pVal, mVal] = (btn.getAttribute("data-savings-preset") || "5:50").split(":").map(Number);
      patchActiveQueueSettings((p) => {
        p.min_savings_enabled = true;
        p.min_savings_pct = pVal;
        p.min_savings_mb = mVal;
      });
    });
  });
  $("btn-side-review-originals")?.addEventListener("click", () => {
    const q = activeQueue();
    if (q) openReviewOriginalsModal(q.id);
  });
  $("btn-side-resolve-staged")?.addEventListener("click", () => {
    const ids = activeQueueJobs().filter((j) => isPublishRecoverableJob(j)).map((j) => j.id);
    if (ids.length > 0) openBatchResolveModal(ids);
  });
  $("sel-priority").onchange = (e) => patchActiveQueueSettings((p) => { p.priority = e.target.value; });
  $("sel-error-policy").onchange = (e) => patchActiveQueueSettings((p) => { p.error_policy = e.target.value; });
  $("chk-recursive").onchange = (e) => patchActiveQueueSettings((p) => { p.recursive_import = e.target.checked; });
  $("chk-keep-awake").onchange = (e) => patchActiveQueueSettings((p) => { p.keep_awake = e.target.checked; });
  $("chk-full-decode").onchange = (e) => patchActiveQueueSettings((p) => { p.full_decode_verify = e.target.checked; });
  $("btn-toggle-advanced").onclick = () => {
    const body = $("advanced-drawer");
    const isHidden = body.classList.toggle("hidden");
    $("btn-toggle-advanced").setAttribute("aria-expanded", String(!isHidden));
  };
  $("btn-save-named-preset").onclick = () => openPromptModal("Save Encode Preset", "Preset name:", "", (nm) => invoke("save_named_preset", { name: nm, recipe: activeQueue().recipe }));
  $("btn-delete-named-preset").onclick = () => { const id = $("sel-named-preset").value; if (id) invoke("delete_named_preset", { id }); };
  $("sel-named-preset").onchange = (e) => {
    const np = snapshot.named_presets.find((x) => x.id === e.target.value);
    $("btn-delete-named-preset").classList.toggle("hidden", !e.target.value);
    if (np) patchActiveQueueSettings((p) => { p.recipe = { ...np.recipe }; });
  };

  // Drag & Drop into active Resource Tab
  tauriWindow.getCurrentWindow().onDragDropEvent((ev) => {
    if (ev.payload.type === "over") $("empty-drop-state").classList.add("drag-over");
    else if (ev.payload.type === "leave") $("empty-drop-state").classList.remove("drag-over");
    else if (ev.payload.type === "drop") {
      $("empty-drop-state").classList.remove("drag-over");
      startImportFlow(ev.payload.paths);
    }
  });

  // Safe Close Guard
  let forceAllowClose = false;
  tauriWindow.getCurrentWindow().onCloseRequested(async (ev) => {
    if (forceAllowClose) return;
    ev.preventDefault();
    try {
      const busy = await invoke("check_close_status");
      if (!busy) { forceAllowClose = true; return tauriWindow.getCurrentWindow().close(); }
      openModal("Encoding Still in Progress", `<p><strong>Media Shack</strong> is currently processing jobs.</p>`, [
        { label: "Keep Running (Minimize)", cls: "btn btn-primary", onClick: async () => { closeModal(); await tauriWindow.getCurrentWindow().minimize(); } },
        { label: "Stop and Quit", cls: "btn btn-danger", onClick: () => invoke("stop_and_quit") },
        { label: "Stay Here", cls: "btn", onClick: closeModal },
      ]);
    } catch (_) {
      forceAllowClose = true;
      tauriWindow.getCurrentWindow().close();
    }
  });

  // Cross-platform Chrome-style overlay titlebar (tauri-plugin-decorum)
  function initTitlebarChrome() {
    const ua = navigator.userAgent || "";
    const isWindows = ua.includes("Windows");
    const isMac = !isWindows && (ua.includes("Mac") || ua.includes("Macintosh"));
    document.body.classList.toggle("os-windows", isWindows);
    document.body.classList.toggle("os-macos", isMac);
    document.body.classList.toggle("os-other", !isWindows && !isMac);

    const header = $("chrome-header");
    const curWin = tauriWindow?.getCurrentWindow?.();
    if (!curWin) return;

    if (isMac) {
      const setFs = (fs) => document.body.classList.toggle("is-fullscreen", Boolean(fs));
      event.listen("will-enter-fullscreen", () => setFs(true));
      event.listen("did-enter-fullscreen", () => setFs(true));
      event.listen("will-exit-fullscreen", () => setFs(false));
      event.listen("did-exit-fullscreen", () => setFs(false));
      if (typeof curWin.isFullscreen === "function") {
        curWin.isFullscreen().then(setFs).catch(() => {});
      }
      if (typeof curWin.onResized === "function") {
        curWin.onResized(() => {
          if (typeof curWin.isFullscreen === "function") {
            curWin.isFullscreen().then(setFs).catch(() => {});
          }
        });
      }
    }

    if (header) {
      const interactiveSel = "button, a, input, select, textarea, .tab-item, .chrome-tab, .utility-menu, .window-controls-slot";
      header.addEventListener("mousedown", (e) => {
        if (e.button !== 0 || e.detail > 1) return;
        if (e.target.hasAttribute?.("data-tauri-drag-region")) return;
        if (e.target.closest?.(interactiveSel)) return;
        curWin.startDragging?.().catch(() => {});
      });
      header.addEventListener("dblclick", (e) => {
        if (e.target.closest?.(interactiveSel)) return;
        curWin.toggleMaximize?.().catch(() => {});
      });
    }
  }
  initTitlebarChrome();

  event.listen("import_scan_progress", (e) => {
    latestImportProgress = e.payload;
    updateScanProgressDom();
  });
  event.listen("probe_stats_progress", (e) => {
    const p = e.payload;
    if (!p || !p.queue_id) return;
    if (p.done >= p.total) statsProgressByQueue.delete(p.queue_id);
    else statsProgressByQueue.set(p.queue_id, p);
    const aq = activeQueue();
    if (aq && aq.id === p.queue_id) {
      renderStatsProgressBanner(aq, activeQueueJobs());
    }
    renderLineageBar();
  });
  event.listen("job_stats_updated", (e) => {
    const updatedJob = e.payload?.job;
    if (!updatedJob || !snapshot) return;
    patchSingleEncodeRowStats(updatedJob);
  });
  event.listen("snapshot_changed", () => scheduleRefreshSnapshot(180));
  function updateTabProgressDom(prog) {
    if (!prog?.queue_id || !snapshot) return;
    const tabEl = document.querySelector(`#tabs-strip [data-tab-qid="${CSS.escape(prog.queue_id)}"]`);
    if (!tabEl) return;
    const q = (snapshot.queues || []).find((x) => x.id === prog.queue_id);
    if (!q) return;
    const qJobs = (snapshot.jobs || []).filter((j) => j.queue_id === q.id);
    const m = computeDualProgressMetrics(q, qJobs, prog);
    if (!m) return;
    const pctEl = tabEl.querySelector("[data-tab-prog-pct]");
    if (pctEl) pctEl.textContent = `${Math.round(m.totPct)}%`;
    const fillEl = tabEl.querySelector("[data-tab-prog-fill]");
    if (fillEl) fillEl.style.width = `${Math.max(2, m.totPct).toFixed(1)}%`;
  }

  event.listen("job_progress", (e) => {
    if (!snapshot) return;
    snapshot.active_progress = e.payload;
    recordLiveSpeedPoint(e.payload);
    updateTabProgressDom(e.payload);
    const aq = activeQueue();
    if (aq && activeMode(aq) === "encode") {
      if (activeEncodeSubView(aq) === "queue" && e.payload?.queue_id === aq.id) {
        updateQueuePageProgressDom(e.payload);
      } else if (activeEncodeSubView(aq) === "list") {
        updateEncodeProgressDom(e.payload);
      }
    }
  });
  event.listen("sample_preview_progress", async () => {
    snapshot = await invoke("get_snapshot");
    if (openSampleRefresh) openSampleRefresh();
  });
  event.listen("repair_progress", (e) => {
    if (e.payload?.job_id && e.payload?.progress) {
      repairLiveProgress.set(e.payload.job_id, e.payload.progress);
      if (activeMode(activeQueue()) === "repair") renderRepairView(activeQueue(), activeQueueJobs());
    }
  });

  // Custom themed dropdowns replacing macOS WKWebView native NSMenu popups
  function initCustomSelects() {
    let openMenu = null;
    let openTriggerBtn = null;

    const closeOpenMenu = () => {
      if (openMenu) {
        openMenu.remove();
        openMenu = null;
      }
      if (openTriggerBtn) {
        openTriggerBtn.classList.remove("open");
        openTriggerBtn.setAttribute("aria-expanded", "false");
        openTriggerBtn = null;
      }
    };

    const nativeValDesc = Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, "value");
    if (nativeValDesc && !HTMLSelectElement.prototype._msPatched) {
      HTMLSelectElement.prototype._msPatched = true;
      Object.defineProperty(HTMLSelectElement.prototype, "value", {
        configurable: true,
        get() { return nativeValDesc.get.call(this); },
        set(v) {
          nativeValDesc.set.call(this, v);
          if (typeof this._msSync === "function") this._msSync();
        },
      });
      const nativeIdxDesc = Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, "selectedIndex");
      if (nativeIdxDesc) {
        Object.defineProperty(HTMLSelectElement.prototype, "selectedIndex", {
          configurable: true,
          get() { return nativeIdxDesc.get.call(this); },
          set(v) {
            nativeIdxDesc.set.call(this, v);
            if (typeof this._msSync === "function") this._msSync();
          },
        });
      }
    }

    const enhance = (sel) => {
      if (!sel || sel.dataset.msEnhanced === "1" || sel.multiple || (sel.size && sel.size > 1)) return;
      if (sel.classList.contains("hidden")) return;
      sel.dataset.msEnhanced = "1";

      const isFull = sel.classList.contains("full-input") || sel.style.width === "100%";
      const wrap = document.createElement("div");
      wrap.className = "ms-select-wrap" + (isFull ? " ms-full" : "");
      if (sel.style.width && !isFull) wrap.style.width = sel.style.width;
      if (sel.style.minWidth) wrap.style.minWidth = sel.style.minWidth;

      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "ms-select-btn";
      btn.setAttribute("aria-haspopup", "listbox");
      btn.setAttribute("aria-expanded", "false");
      if (sel.title) btn.title = sel.title;

      const lbl = document.createElement("span");
      lbl.className = "ms-select-label";
      btn.appendChild(lbl);
      btn.insertAdjacentHTML("beforeend", `<svg class="ms-select-chev" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="m6 9 6 6 6-6"/></svg>`);

      const sync = () => {
        const chosen = sel.options[sel.selectedIndex] || sel.options[0];
        lbl.textContent = chosen ? chosen.textContent : "—";
        btn.disabled = Boolean(sel.disabled);
        wrap.classList.toggle("hidden", sel.classList.contains("hidden"));
      };
      sel._msSync = sync;

      sel.parentNode.insertBefore(wrap, sel);
      wrap.appendChild(btn);
      wrap.appendChild(sel);
      sel.classList.add("ms-select-native-hidden");
      sync();

      sel.addEventListener("change", sync);
      const optObs = new MutationObserver(sync);
      optObs.observe(sel, { childList: true, subtree: true, characterData: true, attributes: true, attributeFilter: ["disabled", "class"] });

      btn.addEventListener("click", (ev) => {
        ev.stopPropagation();
        if (btn.disabled) return;
        const wasSame = openTriggerBtn === btn;
        closeOpenMenu();
        if (wasSame) return;

        const rect = btn.getBoundingClientRect();
        const menu = document.createElement("div");
        menu.className = "ms-select-menu";
        menu.setAttribute("role", "listbox");

        Array.from(sel.options).forEach((opt) => {
          const item = document.createElement("button");
          item.type = "button";
          item.className = "ms-select-opt" + (opt.value === sel.value ? " active" : "");
          item.disabled = Boolean(opt.disabled);
          item.setAttribute("role", "option");
          item.setAttribute("aria-selected", opt.value === sel.value ? "true" : "false");
          item.innerHTML = `<span class="truncate">${escapeHtml(opt.textContent)}</span>${opt.value === sel.value ? `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"><polyline points="20 6 9 17 4 12"/></svg>` : ""}`;
          item.addEventListener("click", (e) => {
            e.stopPropagation();
            if (opt.disabled) return;
            const changed = sel.value !== opt.value;
            sel.value = opt.value;
            closeOpenMenu();
            if (changed) sel.dispatchEvent(new Event("change", { bubbles: true }));
          });
          menu.appendChild(item);
        });

        document.body.appendChild(menu);
        menu.style.minWidth = `${Math.max(rect.width, 150)}px`;
        const mRect = menu.getBoundingClientRect();
        const spaceBelow = window.innerHeight - rect.bottom - 8;
        const top = (spaceBelow >= mRect.height || spaceBelow >= rect.top)
          ? Math.min(window.innerHeight - mRect.height - 8, rect.bottom + 4)
          : Math.max(8, rect.top - mRect.height - 4);
        const left = Math.min(Math.max(8, rect.left), window.innerWidth - mRect.width - 8);
        menu.style.top = `${top}px`;
        menu.style.left = `${left}px`;

        btn.classList.add("open");
        btn.setAttribute("aria-expanded", "true");
        openMenu = menu;
        openTriggerBtn = btn;
      });
    };

    document.addEventListener("click", closeOpenMenu);
    window.addEventListener("resize", closeOpenMenu);
    document.addEventListener("keydown", (e) => {
      if (e.key === "Escape") closeOpenMenu();
    });

    document.querySelectorAll("select").forEach(enhance);
    const rootObs = new MutationObserver((muts) => {
      for (const m of muts) {
        for (const node of m.addedNodes) {
          if (node.nodeType !== 1) continue;
          if (node.tagName === "SELECT") enhance(node);
          else if (node.querySelectorAll) node.querySelectorAll("select").forEach(enhance);
        }
      }
    });
    rootObs.observe(document.body, { childList: true, subtree: true });
  }

  function initWorkspacePointerGuard() {
    const wsEl = $("workspace");
    if (!wsEl || wsEl.dataset.pointerGuardBound) return;
    wsEl.dataset.pointerGuardBound = "1";
    wsEl.addEventListener("mousedown", () => { isWorkspacePointerDown = true; });
    window.addEventListener("mouseup", () => {
      if (!isWorkspacePointerDown) return;
      isWorkspacePointerDown = false;
      // Delay deferred full redraws past the synchronous post-mouseup click dispatch.
      setTimeout(() => {
        if (isWorkspacePointerDown) return;
        if (!document.querySelector(".stats-graph-wrap:hover")) isChartInteracting = false;
        flushDeferredRender();
        flushDeferredStatsRedraw();
      }, 30);
    });
  }

  initWorkspacePointerGuard();
  initCustomSelects();
  refreshSnapshot();
})();
