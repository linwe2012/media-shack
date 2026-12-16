// Run with node --test scripts/queue-setup.test.mjs after npm ci.
// Vite loads the real TypeScript/Svelte state modules. Only the IPC boundary,
// queue data and surrounding shell are mocked; no physical media is touched.
import assert from 'node:assert/strict';
import { after, test } from 'node:test';
import { createServer } from 'vite';

const server = await createServer({
  server: { middlewareMode: true, hmr: false, ws: false, watch: null },
  optimizeDeps: { noDiscovery: true, include: [] },
  logLevel: 'error',
});
after(() => server.close());
const { createSidebarController } = await server.ssrLoadModule('/src/controllers/sidebar.ts');
const { chromeState } = await server.ssrLoadModule('/src/chrome/chrome.svelte.ts');
const { defaultOutputConfig } = await server.ssrLoadModule('/src/controllers/helpers.ts');
const { defaultCompatOverrides } = await server.ssrLoadModule('/src/setup/recipe.ts');
const setup = () => chromeState.queueSetup;

function fixture({ rejectWrite = false } = {}) {
  const recipe = {
    family: 'archive', variant: 'balanced', codec: 'hevc', container: 'mkv',
    effort: 'slow', crf: 20, ten_bit: true, compat_overrides: defaultCompatOverrides(),
  };
  const q = {
    id: 'a', name: 'A', tab_type: 'encode', recipe, is_running: false,
    priority: 'normal', keep_awake: false, error_policy: 'continue',
    min_savings_enabled: false, min_savings_mb: 0, min_savings_pct: 5,
    output_config: defaultOutputConfig(), profile_id: null, profile_name: null,
  };
  const preset = { id: 'p', name: 'Small', recipe: { ...recipe, codec: 'av1', effort: '5', crf: 28 } };
  const profile = { ...q, id: 'w', name: 'Night', recipe: preset.recipe, keep_awake: true, priority: 'background' };
  let persisted = { active_queue_id: 'a', queues: [q, { ...q, id: 'b', name: 'B' }], profiles: [profile], named_presets: [preset] };
  let snapshot = structuredClone(persisted);
  const calls = [], jobs = [{ id: '1', status: 'ready' }, { id: '2', status: 'failed' }, { id: '3', status: 'completed' }];
  const checked = new Set();
  let seq = 0;
  let release;
  const delay = new Promise(resolve => { release = resolve; });
  const ctx = {
    getSnapshot: () => snapshot, getSnapshotSeq: () => seq,
    refreshSnapshot: async () => {},
    activeQueue: () => snapshot.queues.find(x => x.id === snapshot.active_queue_id),
    activeQueueJobs: () => jobs, getSidebarOpen: () => true, getSidebarMode: () => 'setup',
    activeEncodeSubView: () => 'queue', queueCheckedIds: checked,
    getCurrentStoryboardInspectionKey: () => null, setCurrentStoryboardInspectionKey() {},
    getSelectedJobId: () => null, findJobById: () => null, findQueueVolumeInfo: () => null,
    $: () => null, schedulePreflightPreview() {},
    invoke: async (command, args) => {
      calls.push({ command, args });
      if (calls.length === 1) await delay;
      if (rejectWrite) throw new Error('Storage rejected preset');
      const target = persisted.queues.find(x => x.id === args.queueId);
      if (command === 'select_profile_for_queue') {
        Object.assign(target, { profile_id: profile.id, profile_name: profile.name,
          recipe: profile.recipe, priority: profile.priority, keep_awake: profile.keep_awake });
      } else if (command === 'update_queue_settings') {
        Object.assign(target, structuredClone(args.patch), { profile_id: null, profile_name: null });
      } else if (command === 'apply_queue_settings_to_waiting') {
        return args.jobIds.length;
      } else assert.fail('unexpected action: ' + command);
      return structuredClone(target);
    },
  };
  const ctrl = createSidebarController(ctx);
  const activate = id => { snapshot.active_queue_id = id; ctrl.renderSidebar(); };
  function startSnapshot() {
    const incoming = structuredClone(persisted);
    const version = ++seq;
    return () => {
      incoming.queues[0].is_running = true;
      ctrl.reconcilePendingQueueSettings(incoming, version);
      snapshot = incoming;
      ctrl.renderSidebar();
    };
  }
  activate('a');
  return { activate, startSnapshot, calls, jobs, checked, release, persisted, ctrl };
}

for (const kind of ['preset', 'profile']) {
  test(kind + ': last edit survives slow IPC, stale snapshots, tab changes and reload', async () => {
    const f = fixture();
    const before = f.startSnapshot();
    const choose = kind === 'profile' ? setup().selectProfile('w') : setup().choosePreset('p');
    const edit1 = setup().update(p => { p.recipe.crf = 24; });
    const edit2 = setup().update(p => { p.recipe.ten_bit = false; });
    const check = () => {
      const q = setup().queue;
      assert.equal(q.recipe.codec, 'av1');
      assert.equal(q.recipe.crf, 24);
      assert.equal(q.recipe.ten_bit, false);
      if (kind === 'profile') {
        assert.equal(q.priority, 'background');
        assert.equal(q.keep_awake, true);
        assert.equal(q.profile_id, null);
      } else assert.equal(q.recipe.preset_name, 'Small');
    };
    check();
    before();
    check();
    assert.equal(setup().queue.is_running, true);
    const late = f.startSnapshot();
    const barrier = setup().waitForSettings();
    f.activate('b');
    assert.equal(setup().queue.recipe.crf, 20);
    f.release();
    await Promise.all([choose, edit1, edit2, barrier]);
    assert.equal(setup().queue.id, 'b');
    assert.equal(f.calls.length, 3);
    assert.ok(f.calls.every(c => c.args.queueId === 'a'));
    late();
    check();
    f.activate('b');
    f.activate('a');
    check();
    f.startSnapshot()();
    check();
    assert.equal(f.persisted.queues[1].recipe.crf, 20);
    assert.ok(!f.calls.some(c => c.command.includes('waiting')));
  });
}

test('choosing a preset is quiet, but a failed write stays visible in both feedback surfaces', async () => {
  const count = chromeState.messages.length;
  const toasts = chromeState.toasts.length;
  for (const rejectWrite of [false, true]) {
    const f = fixture({ rejectWrite });
    setup().choosePreset('p');
    f.release();
    await new Promise(resolve => setImmediate(resolve));
    assert.equal(f.calls[0].command, 'update_queue_settings');
    if (!rejectWrite) {
      assert.equal(f.persisted.queues[0].recipe.preset_name, 'Small');
      assert.equal(chromeState.messages.length, count);
      assert.equal(chromeState.toasts.length, toasts);
    } else {
      assert.match(chromeState.messages[0].message, /Storage rejected preset/);
      assert.equal(chromeState.toasts.at(-1).tone, 'warn');
      assert.equal(chromeState.toasts.length, toasts + 1);
    }
  }
});

test('Apply does not broaden an ineligible selection to other jobs', async () => {
  const f = fixture();
  f.checked.add('3');
  f.ctrl.renderSidebar();
  assert.equal(setup().canApplyWaiting, false);
  await setup().applyWaiting();
  assert.equal(f.calls.length, 0);
  f.checked.add('2');
  f.ctrl.renderSidebar();
  assert.equal(setup().waitingLabel, 'Apply to selected (1)');
  const edit = setup().update(p => { p.recipe.crf = 23; });
  const apply = setup().applyWaiting();
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(f.calls.length, 1);
  f.release();
  await Promise.all([edit, apply]);
  assert.deepEqual(f.calls[1].args.jobIds, ['2']);
  assert.equal(f.persisted.queues[0].recipe.crf, 23);
});

test('partial enqueue clears accepted inputs only; skipped rows remain checked', async () => {
  const { reportEnqueue } = await server.ssrLoadModule('/src/controllers/enqueue-result.ts');
  const ctx = { checkedJobIds: new Set(['a', 'b']), queueCheckedIds: new Set(['a', 'b']) };
  reportEnqueue(ctx, {
    started: true, accepted_input_ids: ['a'], skipped_input_ids: ['b'], skipped_errors: ['Needs a stream'],
  });
  assert.deepEqual([...ctx.checkedJobIds], ['b']);
  assert.deepEqual([...ctx.queueCheckedIds], ['b']);
  assert.equal(chromeState.toasts.at(-1).tone, 'warn');
  assert.match(chromeState.toasts.at(-1).message, /Queued 1, skipped 1.*Needs a stream/);
});

test('mode writes serialize per queue and ignore superseded failures', async () => {
  const { createLatestWrite } = await server.ssrLoadModule('/src/controllers/latest-write.ts');
  const run = createLatestWrite();
  const calls = [];
  let release;
  const delay = new Promise(resolve => { release = resolve; });
  const older = run('a', async () => { calls.push('explore'); await delay; throw Error('late'); });
  const latest = run('a', async () => { calls.push('repair'); });
  assert.equal(await run('b', async () => { calls.push('other'); }), true);
  assert.deepEqual(calls, ['explore', 'other']);
  release();
  assert.equal(await older, false);
  assert.equal(await latest, true);
  assert.deepEqual(calls, ['explore', 'other', 'repair']);
  await assert.rejects(run('a', async () => { throw Error('the latest failed'); }), /latest failed/);
});

test('closing before or after decoder acquisition releases exactly once', async () => {
  const { createDecoderLease } = await server.ssrLoadModule('/src/preview/decoder-lease.ts');
  for (const closeEarly of [true, false]) {
    let resolve;
    const calls = [];
    const lease = createDecoderLease(async command => {
      calls.push(command);
      if (command.startsWith('acquire')) await new Promise(done => { resolve = done; });
    });
    const acquired = lease.acquire();
    if (closeEarly) lease.close();
    resolve();
    assert.equal(await acquired, !closeEarly);
    lease.close();
    lease.close();
    assert.deepEqual(calls, ['acquire_persistent_comparison_decoder', 'release_persistent_comparison_decoder']);
  }
});

test('paused delta paint is invalidation-only and stops on teardown', async () => {
  const { createComparisonPainter } = await server.ssrLoadModule('/src/preview/compare-paint.ts');
  let callback, draws = 0, id = 0;
  const painter = createComparisonPainter(() => draws++, fn => { callback = fn; return ++id; },
    () => { callback = undefined; });
  const tick = time => { const fn = callback; callback = undefined; fn?.(time); };
  painter.start(false);
  for (let i = 0; i < 60; i++) tick(i * 1000 / 60);
  assert.equal(draws, 1);
  assert.equal(callback, undefined);
  painter.invalidate();
  painter.invalidate();
  tick(1100);
  assert.equal(draws, 2);
  painter.start(true);
  tick(1200);
  tick(1300);
  assert.equal(draws, 4);
  painter.stop();
  assert.equal(callback, undefined);
});

test('column filters stay inside the viewport when the panel grows or resizes', async () => {
  const { fitFilterPopover } = await server.ssrLoadModule('/src/encode/popover-position.ts');
  const anchor = { anchorLeft: 815, anchorBottom: 575 };
  assert.deepEqual(fitFilterPopover(anchor, 250, 200, 820, 580), { left: 562, top: 372 });
  assert.deepEqual(fitFilterPopover(anchor, 250, 650, 820, 580), { left: 562, top: 8 });
  assert.deepEqual(fitFilterPopover(anchor, 250, 650, 220, 300), { left: 8, top: 8 });
  assert.deepEqual(fitFilterPopover({ anchorLeft: -40, anchorBottom: 20 }, 250, 180, 820, 580), { left: 8, top: 26 });
});

const { dequeueWithProgress, removalPassPercent, withFileVerification } =
  await server.ssrLoadModule('/src/controllers/output-removal.ts');

test('output removal tracks only its own verification and waits for actual completion', async () => {
  let emit, finish, sent, calls = 0, closed = 0, detached = 0;
  const ctx = {
    event: { listen: async (name, cb) => {
      assert.equal(name, 'output_removal_progress');
      emit = (id, p) => cb({ payload: [id, p] });
      return () => detached++;
    } },
    invoke: (name, args) => {
      assert.equal(name, 'dequeue_jobs');
      sent = args;
      calls++;
      return new Promise(resolve => { finish = resolve; });
    },
    releaseActiveVideoHandles: async () => {},
    closeModal: () => { closed++; chromeState.modal = null; },
  };
  chromeState.modal = { sessionId: 123 };
  const first = dequeueWithProgress(ctx, ['job'], false);
  assert.equal(await dequeueWithProgress(ctx, ['job'], false), null);
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(calls, 1);
  assert.equal(sent.deleteOutputs, false);
  const p = { item: 1, items: 1, status: 'Verifying encoded output…',
    bytes_read: 700, pass_read: 200, pass_total: 400 };
  emit('not-this-action', p);
  assert.equal(chromeState.modal.removalProgress.bytes_read, 0);
  emit(sent.progressRequestId, p);
  assert.equal(chromeState.modal.removalProgress.bytes_read, 700);
  assert.equal(removalPassPercent(chromeState.modal.removalProgress), 50);
  assert.equal(removalPassPercent({ ...p, pass_total: null }), null);
  assert.equal(removalPassPercent({ ...p, pass_total: 0 }), null);
  assert.equal(removalPassPercent({ ...p, pass_total: 100 }), null);
  emit(sent.progressRequestId, { ...p, pass_read: 400 });
  assert.equal(closed, 0);
  finish(1);
  assert.equal(await first, 1);
  assert.equal(closed, 1);
  assert.equal(detached, 1);
  chromeState.modal = { sessionId: 124 };
  emit(sent.progressRequestId, p);
  assert.equal(chromeState.modal.removalProgress, undefined);

  const stale = dequeueWithProgress(ctx, ['job'], true);
  await new Promise(resolve => setImmediate(resolve));
  chromeState.modal = { sessionId: 125 };
  emit(sent.progressRequestId, p);
  finish(1);
  assert.equal(await stale, 1);
  assert.equal(chromeState.modal.sessionId, 125);
  assert.equal(chromeState.modal.removalProgress, undefined);
  assert.equal(closed, 1);
  assert.equal(detached, 2);
  chromeState.modal = null;
});

test('dequeue verifier failures and zero removed never report success or lock out retry', async () => {
  let calls = 0;
  const ctx = {
    event: { listen: async () => () => {} },
    releaseActiveVideoHandles: async () => {},
    closeModal: () => assert.fail('closed on failure'),
    invoke: async () => {
      if (++calls === 1) throw new Error('REPLACE_REVIEW:changed');
      return 0;
    },
  };
  chromeState.modal = { sessionId: 126 };
  await assert.rejects(dequeueWithProgress(ctx, ['job'], false), /REPLACE_REVIEW/);
  assert.equal(chromeState.modal.removalProgress, undefined);
  await assert.rejects(dequeueWithProgress(ctx, ['job'], false), /No jobs/);
  assert.equal(chromeState.modal.removalProgress, undefined);
  assert.equal(calls, 2);
  chromeState.modal = null;
});

test('direct file actions isolate concurrent progress, reject overlap and clean up after errors', async () => {
  const listeners = [], detached = [];
  const ctx = { event: { listen: async (name, fn) => {
    assert.equal(name, 'output_removal_progress');
    listeners.push(fn);
    return () => { detached.push(fn); };
  } } };
  const emit = (id, count) => {
    for (const fn of listeners) fn({ payload: [id, {
      item: 1, items: 2, status: 'Checking', pass_total: null, pass_read: 0, bytes_read: count,
    }] });
  };
  let idA, idB, resolveA, rejectB;
  const a = withFileVerification(ctx, ['a', 'c'], id => {
    idA = id;
    return new Promise(resolve => { resolveA = resolve; });
  }, { label: 'Reverting' });
  const b = withFileVerification(ctx, ['b'], id => {
    idB = id;
    return new Promise((_, reject) => { rejectB = reject; });
  }, { label: 'Deleting' });
  await assert.rejects(withFileVerification(ctx, ['c'], () => assert.fail('dispatched twice')), /already in progress/);
  assert.notEqual(idA, idB);
  emit(idA, 400);
  emit(idB, 500);
  emit('unrelated', 1000);
  assert.equal(chromeState.fileVerifications[idA].progress.bytes_read, 400);
  assert.equal(chromeState.fileVerifications[idB].progress.bytes_read, 500);
  assert.equal(removalPassPercent(chromeState.fileVerifications[idB].progress), null);
  resolveA(2);
  assert.equal(await a, 2);
  emit(idA, 900);
  assert.deepEqual(Object.keys(chromeState.fileVerifications), [idB]);
  rejectB(new Error('REPLACE_REVIEW:changed'));
  await assert.rejects(b, /REPLACE_REVIEW/);
  emit(idB, 800);
  assert.equal(detached.length, 2);
  assert.deepEqual(Object.keys(chromeState.fileVerifications), []);
  assert.equal(await withFileVerification(ctx, ['b'], async () => 1), 1, 'retry after failure');
});

test('stale confirmation during listener setup never dispatches the file action', async () => {
  let connect, detached = 0;
  const ctx = { event: { listen: () => new Promise(resolve => { connect = resolve; }) } };
  const modal = chromeState.modal = { sessionId: 127 };
  const result = withFileVerification(ctx, ['job'], () => assert.fail('stale action'), { modal });
  chromeState.modal = { sessionId: 128 };
  connect(() => detached++);
  await assert.rejects(result, /no longer open/);
  assert.equal(detached, 1);
  assert.equal(chromeState.modal.removalProgress, undefined);
  assert.equal(modal.removalProgress, undefined);
  chromeState.modal = null;
});

test('preflight coalesces identical renders, runs only the newest queued scan and rejects stale replies', async (t) => {
  const { createModalsController } = await server.ssrLoadModule('/src/controllers/modals.ts');
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const q = { id: 'a', tab_type: 'encode', output_config: defaultOutputConfig() };
  const snapshot = { jobs: [], jobs_revision: 1 };
  const scans = [];
  let lastKey = '', lastReport = null, timer = null;
  const { schedulePreflightPreview: schedule } = createModalsController({
    activeQueue: () => q, getSnapshot: () => snapshot,
    getPreflightTimer: () => timer, setPreflightTimer: v => { timer = v; },
    getLastPreflightKey: () => lastKey, setLastPreflightKey: v => { lastKey = v; },
    getLastPreflightReport: () => lastReport, setLastPreflightReport: v => { lastReport = v; },
    invoke: (cmd, args) => {
      assert.equal(cmd, 'check_queue_preflight');
      return new Promise((resolve, reject) => scans.push({ resolve, reject, args }));
    },
  });
  const pass = { ok: true, warnings: [], previews: [], blocking_errors: [] };
  schedule(q);
  t.mock.timers.tick(100);
  schedule(q);
  t.mock.timers.tick(80);
  assert.equal(scans.length, 1, 'background renders must not starve preview');
  for (let i = 0; i < 40; i++) {
    schedule(q);
    t.mock.timers.tick(200);
  }
  for (const name of ['old', 'new']) {
    q.destination_root = name;
    schedule(q);
    t.mock.timers.tick(200);
  }
  assert.equal(scans.length, 1);
  scans[0].resolve({ ...pass, ok: false, blocking_errors: ['stale error'] });
  await Promise.resolve();
  assert.equal(scans.length, 2);
  assert.equal(scans[1].args.destinationRootOverride, 'new');
  assert.equal(chromeState.preflight.tone, 'pending');
  scans[1].resolve(pass);
  await Promise.resolve();
  assert.equal(chromeState.preflight.tone, 'ok');
  q.destination_root = 'other';
  schedule(q);
  t.mock.timers.tick(200);
  q.destination_root = 'new';
  schedule(q);
  scans[2].reject(new Error('late'));
  await Promise.resolve();
  assert.equal(chromeState.preflight.tone, 'ok', 'a cached key invalidates an older request too');
  snapshot.jobs_revision++;
  schedule(q);
  t.mock.timers.tick(200);
  assert.equal(scans.length, 4);
  schedule(null);
  scans[3].resolve(pass);
  await Promise.resolve();
  assert.equal(chromeState.preflight, null);
});

test('resume confirmation remains scoped to its reviewed queue and cancel never dispatches', async () => {
  const { createQueuePageController } = await server.ssrLoadModule('/src/controllers/queue-page.ts');
  const calls = [];
  let active = 'a', buttons, finish;
  const ctx = {
    activeQueue: () => ({ id: active }),
    openModalEl: (_title, _body, controls) => { buttons = controls; },
    closeModal: () => { chromeState.modal = null; },
    invoke: (cmd, args) => {
      calls.push({ cmd, args });
      return new Promise(resolve => { finish = resolve; });
    },
  };
  const controller = createQueuePageController(ctx);
  const preview = { consent_jobs: [{ id: 'one' }], consent_total_bytes: 42, consent_batch_id: 'reviewed' };
  controller.openResumeQueueConsentModal('a', preview);
  await buttons[0].onClick();
  assert.equal(calls.length, 0);
  controller.openResumeQueueConsentModal('a', preview);
  active = 'b';
  const launch = buttons[1].onClick();
  assert.match(chromeState.queueLaunch, /Rechecking/);
  await buttons[1].onClick();
  assert.deepEqual(calls, [{ cmd: 'start_queue', args: {
    queueId: 'a', consentConfirmed: true, consentBatchId: 'reviewed',
  } }]);
  finish({ started: true });
  await launch;
  assert.equal(chromeState.queueLaunch, null);
});

test('multiple enqueue clicks while settings or probes are pending submit one immutable selection', async () => {
  const { createModalsController } = await server.ssrLoadModule('/src/controllers/modals.ts');
  let release, finish, consent;
  const delayed = new Promise(resolve => { release = resolve; });
  const calls = [];
  const ctx = {
    waitForQueueSettings: () => delayed,
    invoke: (cmd, args) => {
      calls.push({ cmd, args });
      return new Promise(resolve => { finish = resolve; });
    },
    openEnqueueConsentModal: (q, resp, ids) => { consent = { queue: q.id, token: resp.consent_batch_id, ids }; },
  };
  const q = { id: 'original' };
  const { requeueJobsWithCurrentSetup: enqueue } = createModalsController(ctx);
  const jobs = ['checked'];
  const first = enqueue(q, jobs);
  jobs.push('not-reviewed');
  await enqueue(q, jobs);
  assert.equal(calls.length, 0);
  release();
  await Promise.resolve();
  await enqueue(q, jobs);
  assert.equal(calls.length, 1);
  assert.deepEqual(calls[0].args.jobIds, ['checked']);
  finish({ requires_cleanup_consent: true, consent_batch_id: 'unchanged' });
  await first;
  assert.deepEqual(consent, { queue: 'original', token: 'unchanged', ids: ['checked'] });
  assert.equal(chromeState.queueLaunch, null);
});

test('import counters start at zero after discovery and show the current phase', async () => {
  const { importProgressView } = await server.ssrLoadModule('/src/file-commands.ts');
  const progress = { phase: 'discovering', total: 0, probed: 0, discovered: 10000, current_file: '' };
  assert.deepEqual(importProgressView(progress),
    { done: 10000, total: 0, phase: 'Scanning', percent: null });
  assert.deepEqual(importProgressView({ ...progress, phase: 'preparing', total: 10000 }),
    { done: 0, total: 10000, phase: 'Preparing', percent: 0 });
  assert.deepEqual(importProgressView({ ...progress, phase: 'probing', total: 9000, probed: 4500 }),
    { done: 4500, total: 9000, phase: 'Inspecting', percent: 50 });
  assert.deepEqual(importProgressView({ ...progress, phase: 'loading', total: 9000, probed: 9000 }),
    { done: 9000, total: 9000, phase: 'Loading', percent: 100 });
});

test('frame decoder admits one running and one latest seek; errors and duplicate requests never stall it', async () => {
  const { createLatestFrameRequest } = await server.ssrLoadModule('/src/preview/latest-frame.ts');
  const queue = createLatestFrameRequest();
  const started = [], releases = [];
  let running = 0, peak = 0;
  const load = n => queue.request(String(n), async () => {
    started.push(n);
    peak = Math.max(peak, ++running);
    try { return await new Promise((ok, fail) => { releases.push({ ok, fail }); }); }
    finally { running--; }
  });
  const first = load(1);
  await Promise.resolve();
  assert.equal(load(1), first);
  const skip = Array.from({ length: 58 }, (_, n) => load(n + 2));
  const last = load(60);
  assert.deepEqual(await Promise.all(skip), Array(58).fill(undefined));
  assert.deepEqual(started, [1]);
  releases[0].fail(new Error('old seek failed'));
  await assert.rejects(first, /old seek failed/);
  assert.deepEqual(started, [1, 60]);
  releases[1].ok('last frame');
  assert.equal(await last, 'last frame');
  assert.equal(peak, 1);
  const burst = Array.from({ length: 60 }, (_, n) => load(n));
  await Promise.resolve();
  assert.deepEqual(started, [1, 60, 59]);
  releases[2].ok('newest');
  assert.equal((await Promise.all(burst)).at(-1), 'newest');
});

test('frame decoder discards queued and late work on reset even for identical input in a new session', async () => {
  const { createLatestFrameRequest } = await server.ssrLoadModule('/src/preview/latest-frame.ts');
  const queue = createLatestFrameRequest();
  let resolveOld;
  const old = queue.request('same', () => new Promise(ok => { resolveOld = ok; }));
  await Promise.resolve();
  const superseded = queue.request('outdated', () => assert.fail('ran a canceled decode'));
  queue.reset();
  assert.equal(await old, undefined);
  assert.equal(await superseded, undefined);
  const reopened = queue.request('same', async () => 'new frame');
  resolveOld('stale frame');
  assert.equal(await reopened, 'new frame');
  const pending = queue.request('closing', () => assert.fail('started after unmount'));
  queue.reset();
  assert.equal(await pending, undefined);
});

test('comparison heatmap is byte-exact through all nonsaturated RGB differences and gain boundaries', async () => {
  const { colorDifference, readDifference } = await server.ssrLoadModule('/src/preview/compare-difference.ts');
  const { sampleHeatmapColor } = await server.ssrLoadModule('/src/preview/compare-helpers.ts');
  let reads = 0;
  const ctx = {
    drawImage() {},
    getImageData() {
      const rgb = ++reads === 1 ? [30, 0, 200, 128] : [100, 26, 171, 254];
      return { data: Uint8ClampedArray.from(rgb) };
    },
  };
  const still = readDifference(ctx, {}, {}, 1, 1);
  assert.deepEqual([...colorDifference(still, false, 4).data], [255, 104, 116, 255]);
  colorDifference(still, true, 8);
  assert.deepEqual([...colorDifference(still, false, 4).data], [255, 104, 116, 255]);
  assert.equal(reads, 2, 'recoloring must not read another frame');
  for (const gain of [4, 8, 16]) {
    const size = Math.ceil(255 / (0.65 * gain)) + 1;
    const raw = new Uint8ClampedArray(size ** 3 * 4 + 4);
    const expected = new Uint8ClampedArray(raw.length);
    for (let j = 0; j < size ** 3; j++) {
      const r = Math.floor(j / (size * size)), g = Math.floor(j / size) % size, b = j % size;
      const i = 4 * j;
      raw[i] = r; raw[i + 1] = g; raw[i + 2] = b;
      const err = Math.max(0.114 * b + 0.587 * g + 0.299 * r, Math.max(r, g, b) * 0.65);
      const [hr, hg, hb] = sampleHeatmapColor(Math.min(1, err * gain / 255));
      expected[i] = hr; expected[i + 1] = hg; expected[i + 2] = hb; expected[i + 3] = 255;
    }
    raw.fill(255, raw.length - 4);
    expected.fill(255, expected.length - 4);
    const frame = { raw, output: { data: new Uint8ClampedArray(raw.length) } };
    const actual = colorDifference(frame, true, gain).data;
    const mismatch = Buffer.compare(Buffer.from(actual.buffer), Buffer.from(expected.buffer));
    assert.equal(mismatch, 0, 'gain ' + gain + ' must preserve every channel');
  }
});

test('video presentation callbacks stop on teardown, and older WebViews skip unchanged decoded frames', async () => {
  const { watchComparisonFrames } = await server.ssrLoadModule('/src/preview/compare-paint.ts');
  let draws = 0;
  const handles = new Map();
  let next = 0;
  const request = callback => { handles.set(++next, callback); return next; };
  const cancel = id => { handles.delete(id); };
  const video = { requestVideoFrameCallback: request, cancelVideoFrameCallback: cancel };
  const stop = watchComparisonFrames([video, video], () => draws++);
  const frame = handles.get(1);
  handles.delete(1);
  frame();
  assert.equal(draws, 1);
  assert.equal(handles.size, 2);
  stop();
  frame();
  assert.equal(draws, 1);
  assert.equal(handles.size, 0);

  const prevRequest = globalThis.requestAnimationFrame, prevCancel = globalThis.cancelAnimationFrame;
  globalThis.requestAnimationFrame = request;
  globalThis.cancelAnimationFrame = cancel;
  try {
    const clock = { currentTime: 1 }, counters = { frames: 1, currentTime: 1,
      getVideoPlaybackQuality() { return { totalVideoFrames: this.frames }; } };
    const end = watchComparisonFrames([counters, clock], () => draws++);
    const tick = now => { const f = handles.get(next); handles.delete(next); f(now); };
    counters.currentTime = 2;
    tick(20);
    tick(120);
    assert.equal(draws, 1, 'a stalled frame is not a new frame');
    counters.frames++;
    tick(220);
    assert.equal(draws, 2);
    clock.currentTime++;
    tick(320);
    assert.equal(draws, 3);
    end();
    assert.equal(handles.size, 0);
  } finally {
    if (prevRequest) globalThis.requestAnimationFrame = prevRequest;
    else delete globalThis.requestAnimationFrame;
    if (prevCancel) globalThis.cancelAnimationFrame = prevCancel;
    else delete globalThis.cancelAnimationFrame;
  }
});

const { planVideoActions, queueInlineActions } = await server.ssrLoadModule('/src/encode/row-actions.ts');

test('Videos actions fit at every saved column width and never silently lose a command', () => {
  const action = id => ({ id, label: id, title: id, className: '', disabled: id === 'replace-orig' });
  const ids = ['live', 'show', 'replace-orig', 'reveal-source', 'remove'];
  const row = { actions: ids.map(action), overflowActions: ['requeue', 'delete-source'].map(action) };
  for (let width = 116; width <= 820; width++) {
    const { inline, overflow, remove } = planVideoActions(row, width);
    const sizes = [...inline.map(a => a.width), 28, 28];
    assert.ok(sizes.reduce((a, b) => a + b) + (sizes.length - 1) * 4 + 16 <= width);
    const all = [...inline.map(a => a.action), ...overflow, remove];
    assert.deepEqual(all.map(a => a.id).sort(), [...ids, 'requeue', 'delete-source'].sort());
    assert.equal(all.find(a => a.id === 'replace-orig'), row.actions[2]);
    assert.equal(remove.id, 'remove');
  }
  assert.deepEqual(planVideoActions(row, 300).inline.map(a => a.action.id), ids.slice(0, -1));
  assert.deepEqual(planVideoActions(row, 116).overflow.map(a => a.id), ['live', 'show', 'replace-orig', 'requeue', 'delete-source']);
});

test('Videos reserve no destructive action for an active job and keep unfamiliar actions accessible', () => {
  const row = { actions: [{ id: 'live' }, { id: 'future-action' }], overflowActions: [] };
  const { inline, overflow, remove } = planVideoActions(row, 116);
  assert.deepEqual(inline.map(a => a.action.id), ['live']);
  assert.deepEqual(overflow, [row.actions[1]]);
  assert.equal(remove, undefined);
});

test('Queue gives Stop priority at narrow widths and retains the full menu model', () => {
  for (const commands of [
    ['live', 'suspend-encode', 'stop'], ['live', 'resume-encode', 'stop'],
    ['live', 'replace-orig'], ['live', 'jump-replaced:abc'], ['stop', 'remove'],
  ]) {
    const actions = commands.map(id => Object.freeze({ id }));
    const model = Object.freeze(actions);
    for (let width = 116; width <= 204; width++) {
      const inline = queueInlineActions(model, width);
      assert.ok(inline.reduce((total, a) => total + a.width + 4, 16 + 28) <= width);
      if (commands.includes('stop')) assert.ok(inline.some(a => a.action.id === 'stop'));
      if (width === 204) assert.deepEqual(inline.map(a => a.action.id), commands);
    }
  }
});

test('queue rows require the confirmed tab and a post-write snapshot, even on A→B→A', async () => {
  const { queueSnapshotDisposition: decide } = await server.ssrLoadModule('/src/controllers/latest-write.ts');
  const queues = [{ id: 'a' }, { id: 'b' }];
  const a = { active_queue_id: 'a', queues, jobs: [] };
  const b = { active_queue_id: 'b', queues, jobs: [{ queue_id: 'a', status: 'encoding' }] };
  assert.equal(decide('a', 4, 2, a), 'defer');
  assert.equal(decide('a', 4, 3, b), 'defer');
  assert.equal(decide('a', 4, 4, b), 'defer');
  assert.equal(decide('a', 4, 4, a), 'ready');
  assert.equal(decide('a', 4, 3, { ...b, queues: [{ id: 'b' }] }), 'defer');
  assert.equal(decide('a', 4, 4, { ...b, queues: [{ id: 'b' }] }), 'removed');
});

test('Forward originals opens this Transcode tab, not another queue; explicit destinations still transfer', async () => {
  const { createImportController } = await server.ssrLoadModule('/src/controllers/import.ts');
  const q = { id: 'a', name: 'A', tab_type: 'explore' };
  const other = { id: 'b', name: 'B', tab_type: 'encode' };
  const jobs = ['first', 'second'].map(id => ({ id, queue_id: q.id, source_path: '/' + id, input_bytes: 10 }));
  const checkedJobIds = new Set(['first']);
  const calls = [];
  let selection, footer, anchor;
  let cachedChecks = [...checkedJobIds];
  const ctx = {
    getSnapshot: () => ({ queues: [q, other], jobs }),
    activeQueue: () => q, activeQueueJobs: () => jobs,
    resolveActionJobs: async (tab, ids) => jobs.filter(j => j.queue_id === tab.id && (!ids || ids.includes(j.id))),
    findJobById: id => jobs.find(job => job.id === id),
    jobDecision: () => 'compress_balanced', checkedJobIds,
    activeEncodeSubView: () => 'list',
    openModalEl: (title, body, buttons) => {
      // Make a separate live state, like Svelte's deep reactive proxy.
      chromeState.modal = { title, body: { ...body, state: { ...body.state } }, buttons };
      footer = buttons.at(-1).onClick;
    },
    closeModal: () => { chromeState.modal = null; },
    switchQueueModeOptimistic: async (queue, mode) => { queue.tab_type = mode; return true; },
    setActiveEncodeSubView: (queue, view) => assert.equal(view, 'list'),
    setSelectedJobId: id => { selection = id; },
    persistCheckedJobsForQueue: id => assert.equal(id, q.id),
    setLastCheckedJobId: id => { anchor = id; },
    setEncodeRowsCache: cache => { cachedChecks = cache; },
    renderWorkspace() { cachedChecks ??= [...checkedJobIds]; },
    renderActionBar() {}, renderSidebar() {}, setSidebarMode() {},
    invoke: async (action, payload) => calls.push({ action, payload }),
  };
  const ctrl = createImportController(ctx);
  await ctrl.openForwardModal(['second', 'second'], 'encode', 'selected', false);
  assert.equal(chromeState.modal.body.state.selectedTargetId, q.id);
  await Promise.all([footer(), footer()]);
  assert.equal(q.tab_type, 'encode');
  assert.equal(selection, 'second');
  assert.equal(anchor, 'second');
  assert.deepEqual(cachedChecks, ['second']);
  assert.deepEqual([...checkedJobIds], ['second']);
  assert.equal(calls.length, 0);
  assert.equal(chromeState.modal, null);
  await ctrl.openForwardModal(['second'], 'encode', 'selected', false);
  chromeState.modal.body.state.selectedTargetId = '__new__';
  chromeState.modal.body.state.newTabName = 'Another';
  await footer();
  assert.equal(calls[0].payload.newTabName, 'Another');
  assert.equal(calls[0].payload.targetQueueId, null);
  await ctrl.openForwardModal(['first'], 'encode', 'repaired', true);
  assert.equal(chromeState.modal.body.state.selectedTargetId, other.id);
  await footer();
  assert.equal(calls[1].payload.targetQueueId, other.id);
  assert.equal(calls[1].payload.useOutputFile, true);
  assert.equal(calls.length, 2);
});

test('disabled prefetch keeps cache-only table URLs and click loads; failed previews stop until Retry or a new identity', async () => {
  const { createPreviewController } = await server.ssrLoadModule('/src/controllers/preview.ts');
  const { tasksView } = await server.ssrLoadModule('/src/tasks-view.svelte.ts');
  const old = tasksView.policy.previews_enabled;
  const nav = Object.getOwnPropertyDescriptor(globalThis, 'navigator');
  if (!nav) Object.defineProperty(globalThis, 'navigator', { configurable: true, value: { userAgent: 'test' } });
  try {
    tasksView.policy.previews_enabled = false;
    const q = { id: 'q', tab_type: 'encode' };
    const job = { id: 'j', source_path: '/clip.mp4', input_bytes: 12, source_fingerprint: { mtime_ns: 1 } };
    let calls = 0;
    let fail = true;
    const ctx = {
      activeQueue: () => q, findJobById: () => job,
      posterRevByJob: new Map(), posterErrorByJob: new Map(), getPosterRev: () => 0,
      setEncodeRowsCache() {}, setLastWarmedPosterTabSig() {},
      invoke: async action => {
        assert.equal(action, 'get_job_poster_preview');
        calls++;
        if (fail) throw new Error('decode failed');
        return { rel_path: 'posters/test.msenc', cached: false, size_bytes: 42 };
      },
    };
    const ctrl = createPreviewController(ctx);
    ctrl.triggerBackgroundPosterWarm(q, [job], true);
    const before = ctrl.jobPosterUrl(job.id);
    assert.match(before, /poster\/j/);
    assert.equal(calls, 0);
    await Promise.all(Array.from({ length: 10 }, () => assert.rejects(ctrl.getJobPosterForJob(job.id), /decode failed/)));
    await assert.rejects(ctrl.getJobPosterForJob(job.id), /decode failed/);
    assert.equal(calls, 1);
    assert.equal(ctrl.jobPosterUrl(job.id), before);
    job.source_fingerprint.mtime_ns++;
    await assert.rejects(ctrl.getJobPosterForJob(job.id), /decode failed/);
    assert.equal(calls, 2);
    fail = false;
    await ctrl.getJobPosterForJob(job.id, true);
    assert.equal(calls, 3);
    assert.notEqual(ctrl.jobPosterUrl(job.id), before);
    assert.equal(ctx.posterErrorByJob.size, 0);
  } finally {
    tasksView.policy.previews_enabled = old;
    if (!nav) delete globalThis.navigator;
  }
});

test('Organize size bars use the chosen denominator without inventing shares for missing bytes', async () => {
  const { organizeSizeBar, readOrganizeSizeScale } = await server.ssrLoadModule('/src/organize/size-scale.ts');
  assert.equal(readOrganizeSizeScale(null), 'relative_to_largest');
  assert.equal(readOrganizeSizeScale('unsupported'), 'relative_to_largest');
  assert.deepEqual(organizeSizeBar(200, 400, 700, 'relative_to_largest'), { pct: 50, share: null });
  assert.equal(organizeSizeBar(200, 400, 700, 'share_of_total').share, '28.6%');
  assert.equal(organizeSizeBar(1, 400, 100_000, 'share_of_total').share, '<0.1%');
  for (const bytes of [0, -1, NaN, Infinity]) {
    assert.deepEqual(organizeSizeBar(bytes, 400, 700, 'share_of_total'), { pct: 0, share: null });
  }
  for (const total of [0, -1, NaN, Infinity, 199]) {
    assert.deepEqual(organizeSizeBar(200, 400, total, 'share_of_total'), { pct: 0, share: null });
  }
});
