(() => {
  const params = new URLSearchParams(location.search);
  const size = params.get("size") || "smoke";
  const replaceFixture = params.get("replace") === "1";
  const parentParams = (() => {
    try {
      return window.parent && window.parent !== window
        ? new URLSearchParams(window.parent.location.search)
        : null;
    } catch {
      return null;
    }
  })();
  const reviewFixture =
    params.get("review") === "1" || parentParams?.get("review") === "1";
  const REVIEW_TOKEN = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90";
  const REVIEW_REASON = "Original file changed on disk after encoding finished.";
  const allQueuedFixture = params.get("allQueued") === "1";
  const variantFixture = params.get("variants") === "1";
  const paged = params.get("paged") === "1" || params.get("paged") === "true";
  const N = { smoke: 1000, "10k": 10000, "50k": 50000 }[size] || 1000;
  const TOTAL_BYTES = 1_000_000_000_000;
  const recipe = {
    schema_version: 1,
    family: "archive",
    variant: "balanced",
    codec: "hevc",
    container: "mp4",
    crf: 20,
    effort: "slow",
    tune: null,
    ten_bit: true,
    aq_mode: null,
    is_custom: false,
    preset_name: "Stress fixture",
  };
  const makeQueue = (id, name, tab_order) => ({
    id,
    name,
    tab_order,
    tab_type: "encode",
    profile_id: "stress-profile",
    profile_name: "Stress fixture",
    recipe: { ...recipe },
    priority: "background",
    recursive_import: true,
    destination_root: `/mock/output/${id}`,
    keep_awake: false,
    error_policy: "continue",
    min_savings_enabled: false,
    min_savings_pct: 0,
    cleanup_policy: "keep_originals",
    full_decode_verify: false,
    is_running: false,
    is_paused: false,
    pause_after_current: false,
    waiting_reason: null,
  });
  const queues = [
    makeQueue("queue-main", "Primary · 1TB fixture", 0),
    makeQueue("queue-shared", "Shared source sample", 1),
  ];
  const jobs = [];
  const base = Math.floor(TOTAL_BYTES / N),
    remainder = TOTAL_BYTES - base * N;
  for (let i = 0; i < N; i++) {
    const index = String(i + 1).padStart(6, "0");
    const file =
      i === N - 1 ? `SENTINEL-LAST-FILE-${index}.mkv` : `clip-${index}.mkv`;
    const rel = `Archive/Batch-${String(Math.floor(i / 1000) + 1).padStart(3, "0")}/Set-${String(Math.floor(i / 100) % 10).padStart(2, "0")}/${file}`;
    jobs.push({
      id: `stress-${index}`,
      queue_id: "queue-main",
      batch_id: "stress-batch",
      position: i,
      source_path: `/mock/media/${rel}`,
      source_rel_path: rel,
      source_root: "/mock/media",
      source_fingerprint: null,
      destination_path: `/mock/output/queue-main/${rel}`,
      dest_volume_id: "mock-volume",
      recipe: { ...recipe },
      compat_overrides: {},
      status: allQueuedFixture || i < 128 ? "queued" : "listed",
      status_reason: null,
      probe: {
        streams: [
          {
            codec_type: "video",
            codec_name: "H264",
            width: 1920,
            height: 1080,
            bit_rate: 12000000,
            disposition: {},
          },
        ],
        format: { duration_secs: 720, bit_rate: 12000000 },
      },
      plan: {
        tracks: [
          {
            stream_index: 0,
            codec_type: "video",
            codec_name: "h264",
            action: "transcode_hevc",
            reason: "Encode video stream with HEVC",
          },
        ],
        issues: [],
        is_ready: true,
        has_omitted_tracks: false,
        has_approved_conversions: false,
        argv: ["ffmpeg", "-i", `/mock/media/${rel}`, "-c:v", "libx265", `/mock/output/queue-main/${rel}`],
        printable_command: `ffmpeg -i "/mock/media/${rel}" -c:v libx265 "/mock/output/queue-main/${rel}"`,
        target_pix_fmt: "yuv420p10le",
        preserve_rotation: true,
        muxer: "mp4",
      },
      input_bytes: base + (i < remainder ? 1 : 0),
      output_bytes: null,
      output_fingerprint: null,
      error_stage: null,
      error_message: null,
      diagnostics: null,
      cleanup_policy: "keep_originals",
      cleanup_outcome: "not_attempted",
      cleanup_error: null,
      consent_id: null,
      full_decode_verified: false,
      min_savings_enabled: false,
      min_savings_pct: 0,
      tool_versions: null,
      current_attempt_id: null,
      created_at: 1_700_000_000 + i,
      updated_at: 1_700_000_000 + i,
      completed_at: null,
    });
  }
  if (variantFixture && N > 500) {
    for (const job of [jobs[499], jobs[500]]) {
      job.source_path = jobs[498].source_path;
      job.source_rel_path = jobs[498].source_rel_path;
    }
  }
  if (replaceFixture && N > 0) {
    jobs[N - 1].status = "completed";
    jobs[N - 1].output_bytes = Math.max(1, Math.floor(jobs[N - 1].input_bytes * 0.62));
    jobs[N - 1].completed_at = 1_700_001_000;
  }
  // A second queue references the same first 25 source records; it adds no physical bytes.
  for (let i = 0; i < Math.min(25, N); i++)
    jobs.push({
      ...jobs[i],
      id: `shared-${String(i + 1).padStart(3, "0")}`,
      queue_id: "queue-shared",
      position: i,
      destination_path: `/mock/output/queue-shared/${jobs[i].source_rel_path}`,
    });
  const mainJobs = jobs.filter((j) => j.queue_id === "queue-main");
  const sharedJobs = jobs.filter((j) => j.queue_id === "queue-shared");
  const buildTabSummary = (queueId, list) => ({
    queue_id: queueId,
    total_count: list.length,
    queued_count: list.filter((j) => j.status === "queued").length,
    listed_count: list.filter((j) => j.status === "listed").length,
    completed_count: list.filter((j) => j.status === "completed").length,
    failed_count: list.filter((j) => j.status === "failed").length,
    needs_attention_count: list.filter((j) => j.status === "needs_attention").length,
    total_input_bytes: list.reduce((s, j) => s + (j.input_bytes || 0), 0),
  });
  const snapshot = {
    queues,
    active_queue_id: "queue-main",
    jobs: paged ? mainJobs.slice(0, 200).concat(sharedJobs) : jobs,
    jobs_paged: paged,
    tab_job_summaries: paged
      ? {
          "queue-main": buildTabSummary("queue-main", mainJobs),
          "queue-shared": buildTabSummary("queue-shared", sharedJobs),
        }
      : undefined,
    repair_sessions: [],
    tab_meta: { "queue-main": {}, "queue-shared": {} },
    job_decisions: {},
    protected_sources: [],
    tab_dedupe_groups: {},
    tab_repair_items: {},
    hash_cache_stats: {
      entry_count: 0,
      total_hashed_bytes: 0,
      cache_bytes_estimate: 0,
    },
    profiles: [
      {
        id: "stress-profile",
        name: "Stress fixture",
        recipe: { ...recipe },
        priority: "background",
        recursive_import: true,
        destination_root: "/mock/output",
        keep_awake: false,
        error_policy: "continue",
        min_savings_enabled: false,
        min_savings_pct: 0,
        cleanup_policy: "keep_originals",
        full_decode_verify: false,
        created_at: 1,
        updated_at: 1,
      },
    ],
    named_presets: [],
    tools: {
      discovered: true,
      capabilities: {
        ffmpeg_path: "MOCK",
        ffprobe_path: "MOCK",
        ffmpeg_version: "mock",
        ffprobe_version: "mock",
        has_libx265: true,
        has_libsvtav1: true,
        has_aac: true,
        has_matroska: true,
        has_mp4: true,
        has_mov_text: true,
        available_codecs: ["hevc", "av1"],
        smoke_tests: [],
        checked_at: 1,
        identity_key: "mock",
      },
      error: null,
      repair_hint: null,
    },
    volumes: [
      {
        volume_id: "mock-volume",
        mount_point: "/mock",
        free_bytes: 4_000_000_000_000,
        total_bytes: 5_000_000_000_000,
        reserve_bytes: 0,
        blocked_reason: null,
      },
    ],
    morning_summary: {
      queue_id: "queue-main",
      completed_count: 0,
      failed_count: 0,
      needs_attention_count: 0,
      below_savings_count: 0,
      canceled_count: 0,
      interrupted_count: 0,
      total_input_bytes: 0,
      total_output_bytes: 0,
      trashed_count: 0,
      kept_count: 0,
      cleanup_failed_count: 0,
      cleanup_uncertain_count: 0,
      recoverable_bytes_by_volume: {},
    },
    active_progress: null,
    sample_preview: null,
    live_preview: null,
    power_assertion_active: false,
    scheduler_busy_reason: null,
  };
  const listeners = new Map();
  let taskFixtures = [];
  const taskListResponses = [];
  const commandCalls = [];
  const loadedMainIndexes = new Set(mainJobs.slice(0, 200).map((job) => job.position));
  const pageRequests = [];
  const searchQueries = [];
  const fire = (name, payload) =>
    (listeners.get(name) || []).forEach((fn) => {
      try {
        fn({ payload });
      } catch (e) {
        console.error(e);
      }
    });
  let churnTimer = null,
    churnTick = 0;
  const enqueuedCalls = [];
  const physicalFiles = jobs.slice(0, N);
  const logicalBytes = physicalFiles.reduce(
    (sum, job) => sum + job.input_bytes,
    0,
  );
  function catalogEntry(job) {
    const video = job.probe.streams[0];
    return {
      asset_id: job.id,
      file_key: job.id,
      path: job.source_path,
      filename: job.source_path.split("/").pop(),
      media_type: "video",
      size_bytes: job.input_bytes,
      duration_secs: job.probe.format.duration_secs,
      width: video.width,
      height: video.height,
      bitrate: video.bit_rate,
      video_codec: video.codec_name,
      audio_codec: "aac",
      extension: "mkv",
      is_online: true,
      integrity_status: "unknown",
      tags: [],
    };
  }
  let recoveryPreferences = [false, false];
  let assistantPreferences = { enabled: false, provider: "ollama", endpoint_url: "", model_name: "", api_key: null };
  const creatorAliases = new Map();
  let finishRepair;
  async function invoke(command, args = {}) {
    commandCalls.push({ command, args });
    if (command === "get_snapshot") return snapshot;
    if (command === "cache_get_overview") return {
      categories: [], total_bytes: 0, total_items: 0,
      preferences: { posters: true, inline_previews: true,
        storyboards: true, analysis_frames: true, file_hashes: true, encrypt_image_caches: false },
    };
    if (command === "tasks_list") {
      const response = taskListResponses.shift();
      if (response) {
        await new Promise((resolve) => setTimeout(resolve, response.delayMs));
        return response.tasks;
      }
      return taskFixtures;
    }
    if (command === "get_replace_original_capabilities") return { supports_trash: true, trash_note: null };
    if (command === "check_tab_drive_status") return { offline_mounts: [], offline_count: 0, total_checked: 1 };
    if (command === "tasks_get_budgets") return {
      cpu_workers: 2, gpu_concurrency: 1, disk_io_concurrency: 2,
      max_ffmpeg_processes: 2, memory_limit_mb: 2048, cache_max_mb: 512,
      throttle_analysis_while_transcoding: true,
    };
    if (command === "tasks_get_policy") return {
      previews_enabled: true, previews_paused: false,
      probing_enabled: true, probing_paused: false,
      analysis_enabled: true, analysis_paused: false,
      ocr_enabled: true, ocr_paused: false,
      scan_enabled: true, scan_paused: false,
    };
    if (command === "cache_get_stats") return { total_bytes: 0, budget_bytes: 0, file_count: 0 };
    if (command === "catalog_get_stats")
      return {
        total_assets: N,
        total_files: N,
        online_files: N,
        offline_files: 0,
        total_bytes: logicalBytes,
        total_tags: 0,
        duplicate_edges: 0,
      };
    if (command === "catalog_list_roots")
      return [{ id: "stress-root", path: "/mock/media", label: "Mock media" }];
    if (command === "catalog_refresh_volumes")
      return snapshot.volumes.map((v) => ({ ...v, is_online: true }));
    if (["collections_list", "tags_list", "semantic_search"].includes(command))
      return [];
    if (command === "faces_get_enabled") return false;
    if (command === "get_queue_recovery_settings") return [...recoveryPreferences];
    if (command === "set_queue_recovery_settings") {
      recoveryPreferences = [args.autoRetryInterrupted, args.autoResumeQueue];
      return [...recoveryPreferences];
    }
    if (command === "llm_get_config") return { ...assistantPreferences };
    if (command === "llm_save_config") {
      assistantPreferences = { ...args.config };
      return null;
    }
    if (command === "ocr_list_detections") return [];
    if (command === "ocr_list_creator_aliases") return Object.fromEntries(creatorAliases);
    if (command === "ocr_save_creator_alias") {
      creatorAliases.set(args.alias, args.canonical);
      return null;
    }
    if (command === "catalog_query") {
      const filter = args.filter || {};
      const query = (filter.search_text || "").trim().toLowerCase();
      const matches = physicalFiles.filter((j) =>
        j.source_path.toLowerCase().includes(query),
      );
      const offset = filter.offset || 0;
      return {
        items: matches
          .slice(offset, offset + (filter.limit || 200))
          .map(catalogEntry),
        total_count: matches.length,
        online_count: matches.length,
        offline_count: 0,
        total_bytes: matches.reduce((sum, j) => sum + j.input_bytes, 0),
      };
    }
    if (command === "catalog_get_asset_detail") {
      const job = physicalFiles.find((j) => j.id === args.fileKey);
      if (!job) throw new Error("Unknown mock file");
      return {
        entry: catalogEntry(job),
        relationships: [],
        ocr_snippets: [],
        locations: [],
        integrity_checks: [],
      };
    }
    if (command === "select_queue_tab") {
      snapshot.active_queue_id = args.queueId;
      fire("snapshot_changed");
      return true;
    }
    if (command === "update_queue_settings") {
      const q = queues.find((x) => x.id === args.queueId);
      if (!q) throw new Error("Unknown mock queue");
      Object.assign(q, args.patch);
      fire("snapshot_changed");
      return q;
    }
    if (command === "set_job_decision") {
      const job = jobs.find((item) => item.id === args.jobId);
      if (!job) throw new Error("Unknown mock file");
      snapshot.job_decisions[job.id] = args.decision;
      fire("snapshot_changed");
      return true;
    }
    if (command === "get_tab_job_rows_page") {
      const list = jobs.filter((j) => j.queue_id === args.queueId);
      const offset = Number(args.offset || 0);
      const limit = Number(args.limit || 200);
      const slice = list.slice(offset, offset + limit).map((j) => ({
        ...j,
        video_codec: j.probe?.streams?.find((s) => s.codec_type === "video")?.codec_name ?? null,
        video_width: j.probe?.streams?.find((s) => s.codec_type === "video")?.width ?? null,
        video_height: j.probe?.streams?.find((s) => s.codec_type === "video")?.height ?? null,
        duration_secs: j.probe?.format?.duration_secs ?? null,
        bitrate_bps: j.probe?.streams?.find((s) => s.codec_type === "video")?.bit_rate ?? null,
        // Simulate lightweight paged row payload where full plan is omitted
        plan: null,
      }));
      pageRequests.push({ command, queueId: args.queueId, offset, limit, returned: slice.length });
      if (args.queueId === "queue-main" && args.sortBy === "position") {
        for (const job of slice) loadedMainIndexes.add(job.position);
      }
      return {
        queue_id: args.queueId,
        offset,
        limit,
        total_count: list.length,
        total_bytes: list.reduce((sum, job) => sum + job.input_bytes, 0),
        rows: slice,
        items: slice,
      };
    }
    if (command === "get_tab_jobs_page") {
      const list = jobs.filter((j) => j.queue_id === args.queueId);
      const offset = Number(args.offset || 0);
      const limit = Number(args.limit || 200);
      const search = String(args.search || "").trim().toLowerCase();
      const matches = search
        ? list.filter((job) => `${job.source_rel_path} ${job.source_path}`.toLowerCase().includes(search))
        : list;
      const items = matches.slice(offset, offset + limit);
      if (search) searchQueries.push({ queueId: args.queueId, search, offset, limit, returned: items.length, total: matches.length });
      pageRequests.push({ command, queueId: args.queueId, offset, limit, returned: items.length });
      return {
        queue_id: args.queueId,
        total_count: matches.length,
        total_bytes: matches.reduce((sum, job) => sum + job.input_bytes, 0),
        offset,
        limit,
        items,
      };
    }
    if (command === "enqueue_jobs") {
      const ids = Array.isArray(args.jobIds) ? args.jobIds : [];
      enqueuedCalls.push({ queueId: args.queueId, jobIds: ids.slice() });
      const idSet = new Set(ids);
      for (const j of jobs) {
        if (j.queue_id === args.queueId && idSet.has(j.id)) {
          j.status = "queued";
        }
      }
      const q = queues.find((x) => x.id === args.queueId);
      const started = args.startNow !== false;
      if (q && started) {
        Object.assign(q, { is_running: true, is_paused: false, pause_after_current: false, waiting_reason: null });
      }
      if (paged && snapshot.tab_job_summaries) {
        snapshot.tab_job_summaries["queue-main"] = buildTabSummary("queue-main", mainJobs);
      }
      fire("snapshot_changed");
      return {
        started, requires_cleanup_consent: false, accepted_input_ids: Array.from(idSet),
        skipped_input_ids: [], skipped_errors: [], enqueued_count: idSet.size,
      };
    }
    if (command === "start_queue" || command === "resume_queue") {
      const q = queues.find((x) => x.id === args.queueId);
      if (q) Object.assign(q, { is_running: true, is_paused: false, pause_after_current: false, waiting_reason: null });
      fire("snapshot_changed");
      return { started: true, requires_cleanup_consent: false, accepted_input_ids: [], skipped_input_ids: [], skipped_errors: [] };
    }
    if (command === "create_queue_tab") {
      const q = makeQueue(
        `queue-${queues.length + 1}`,
        `Mock queue ${queues.length + 1}`,
        queues.length,
      );
      queues.push(q);
      snapshot.active_queue_id = q.id;
      fire("snapshot_changed");
      return q;
    }
    if (command === "rename_queue_tab") {
      const q = queues.find((x) => x.id === args.queueId);
      if (q) q.name = args.name;
      fire("snapshot_changed");
      return true;
    }
    if (command === "set_queue_tab_type") {
      const q = queues.find((x) => x.id === args.queueId);
      if (q) q.tab_type = args.tabType;
      fire("snapshot_changed");
      return true;
    }
    if (command === "delete_queue_tab") {
      const i = queues.findIndex((x) => x.id === args.queueId);
      if (i >= 0 && queues.length > 1) queues.splice(i, 1);
      snapshot.active_queue_id = queues[0].id;
      fire("snapshot_changed");
      return true;
    }
    if (command === "locate_ffmpeg_tools" || command === "recheck_tools")
      return snapshot.tools;
    if (command === "prepare_staged_copy_review") return null;
    if (command === "get_cleanup_candidates") return [];
    if (command === "check_close_status") return false;
    if (command === "replace_original_with_completed_output" && replaceFixture && reviewFixture) {
      const token = args.reviewToken ?? null;
      if (!token) {
        throw `REPLACE_REVIEW:${REVIEW_TOKEN}:${REVIEW_REASON}`;
      }
      if (token !== REVIEW_TOKEN) {
        throw `Invalid review token: ${String(token)}`;
      }
      const job = jobs.find((item) => item.id === args.jobId) || null;
      return job ? { ...job, cleanup_outcome: "trashed" } : { ok: true };
    }
    if (command === "run_tab_repair_execute") {
      return new Promise(resolve => { finishRepair = () => resolve(1); });
    }
    // Destructive commands deliberately remain in-memory no-ops.
    return { ok: true, count: 0, items: [] };
  }
  window.__TAURI__ = {
    core: { invoke },
    event: {
      listen: async (name, fn) => {
        if (!listeners.has(name)) listeners.set(name, []);
        listeners.get(name).push(fn);
        return () => {
          const remaining = (listeners.get(name) || []).filter((listener) => listener !== fn);
          if (remaining.length) listeners.set(name, remaining);
          else listeners.delete(name);
        };
      },
    },
    dialog: {
      open: async () => null,
      save: async () => null,
      message: async () => {},
      ask: async () => false,
    },
    window: {
      getCurrentWindow: () => ({
        onDragDropEvent: async () => () => {},
        onCloseRequested: async () => () => {},
        onResized: async () => () => {},
        isFullscreen: async () => false,
        startDragging: async () => {},
        toggleMaximize: async () => {},
        close: async () => {},
        minimize: async () => {},
      }),
    },
  };
  const timing = {
    loadStarted: performance.now(),
    loadReady: null,
    lastSearchMs: null,
    searchCount: 0,
  };
  const metric = () => ({
    fileCount: N,
    bytes: logicalBytes,
    logicalBytes,
    visibleRows: document.querySelectorAll("#queue-rows tbody tr.tc-row:not([hidden])")
      .length,
    renderedRows: document.querySelectorAll("#queue-rows tbody tr.tc-row")
      .length,
    loadedRows: loadedMainIndexes.size,
    loadedTailPositions: [...loadedMainIndexes].sort((a, b) => a - b).slice(-8),
    totalQueueRows: mainJobs.length,
    paged,
    pageRequests: pageRequests.length,
    totalJobs: jobs.length,
    sharedRecords: Math.min(25, N),
    uniquePhysicalBytes: logicalBytes,
    activeQueue: snapshot.active_queue_id,
    status: timing.loadReady === null ? "loading" : "ready",
    dataset: size,
    loadMs: timing.loadReady ?? performance.now() - timing.loadStarted,
    lastSearchMs: timing.lastSearchMs,
    searchCount: timing.searchCount,
  });
  const find = async (needle) => {
    const input = document.getElementById("enc-search-input");
    if (!input) return { found: false, reason: "search input unavailable" };
    const started = performance.now();
    input.value = needle;
    input.dispatchEvent(new Event("input", { bubbles: true }));
    const deadline = performance.now() + 15000;
    let row = null;
    while (needle && performance.now() < deadline) {
      row = [...document.querySelectorAll("#queue-rows tbody tr.tc-row:not([hidden])")].find(
        (r) => r.textContent.includes(needle) || r.getAttribute("data-job-id")?.includes(needle),
      ) || null;
      if (row) break;
      await new Promise((resolve) => setTimeout(resolve, 20));
    }
    const rows = [...document.querySelectorAll("#queue-rows tbody tr.tc-row:not([hidden])")];
    if (row) { row.scrollIntoView({ block: "center" }); row.click(); }
    const result = {
      found: !!row,
      visibleRows: rows.length,
      text: row?.textContent.slice(0, 160) || null,
      needle,
      ms: performance.now() - started,
    };
    timing.lastSearchMs = result.ms;
    timing.searchCount++;
    return result;
  };
  const setScenario = (name) => {
    if (name !== "progress") return false;
    if (churnTimer) clearInterval(churnTimer);
    churnTimer = setInterval(() => {
      churnTick++;
      const j = jobs[37]; // One active encoder, as in a real overnight queue.
      j.status = "encoding";
      const p = {
        job_id: j.id,
        queue_id: j.queue_id,
        status: "encoding",
        out_time_secs: churnTick % 720,
        duration_secs: 720,
        speed: 1.25,
        fps: 30,
        bytes_written: churnTick * 1024,
        eta_secs: 500,
        est_final_ratio: 0.6,
        elapsed_secs: churnTick,
      };
      snapshot.active_progress = p;
      fire("job_progress", p);
    }, 100);
    return true;
  };
  const ready = new Promise((resolve) => {
    const check = () => {
      if (document.querySelector("#queue-rows tbody tr.tc-row")) {
        timing.loadReady = performance.now() - timing.loadStarted;
        resolve({
          ok: Boolean(document.querySelector("#queue-rows tbody tr.tc-row")),
          ...metric(),
        });
      } else setTimeout(check, 25);
    };
    check();
  });
  window.__stressHarness = {
    ready,
    metrics: metric,
    setScenario,
    waitForAllRowsLoaded: async (timeoutMs = 180000) => {
      const started = Date.now();
      while (loadedMainIndexes.size < mainJobs.length && Date.now() - started < timeoutMs) {
        await new Promise((resolve) => setTimeout(resolve, 25));
      }
      return {
        complete: loadedMainIndexes.size >= mainJobs.length,
        loadedRows: loadedMainIndexes.size,
        totalRows: mainJobs.length,
        pageRequests: pageRequests.slice(),
        elapsedMs: Date.now() - started,
      };
    },
    pageRequests,
    find,
    search: (s) => find(s),
    emit: (name, payload = null) => fire(name, payload),
    finishRepair: () => finishRepair?.(),
    setRepairFixture: (jobId, status) => {
      snapshot.tab_repair_items[jobId] = { status, output_path: null, output_bytes: null, diagnosis: null, error: null };
    },
    queueTaskListResponse: (tasks, delayMs) => taskListResponses.push({ tasks, delayMs }),
    setTaskFixtures: (tasks) => { taskFixtures = tasks; },
    commandCalls,
    stop: () => {
      if (churnTimer) clearInterval(churnTimer);
      churnTimer = null;
    },
    paged,
    reviewFixture: replaceFixture && reviewFixture
      ? { token: REVIEW_TOKEN, reason: REVIEW_REASON }
      : null,
    enqueuedCalls,
    searchQueries,
    data: { queues, jobs, snapshot },
  };
})();
