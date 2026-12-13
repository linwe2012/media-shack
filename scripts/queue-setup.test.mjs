// Run with node --test scripts/queue-setup.test.mjs after npm ci.
// Vite loads the real TypeScript/Svelte state modules. Only the IPC boundary,
// queue data and surrounding shell are mocked; no physical media is touched.
import assert from 'node:assert/strict';
import { after, test } from 'node:test';
import { createServer } from 'vite';

const server = await createServer({
  server: { middlewareMode: true, hmr: false, watch: null },
  optimizeDeps: { noDiscovery: true, include: [] },
  logLevel: 'error',
});
after(() => server.close());
const { createSidebarController } = await server.ssrLoadModule('/src/controllers/sidebar.ts');
const { chromeState } = await server.ssrLoadModule('/src/chrome/chrome.svelte.ts');
const { defaultOutputConfig } = await server.ssrLoadModule('/src/controllers/helpers.ts');
const { defaultCompatOverrides } = await server.ssrLoadModule('/src/setup/recipe.ts');
const setup = () => chromeState.queueSetup;

function fixture() {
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
    activeQueue: () => snapshot.queues.find(x => x.id === snapshot.active_queue_id),
    activeQueueJobs: () => jobs, getSidebarOpen: () => true, getSidebarMode: () => 'setup',
    activeEncodeSubView: () => 'queue', queueCheckedIds: checked,
    getCurrentStoryboardInspectionKey: () => null, setCurrentStoryboardInspectionKey() {},
    getSelectedJobId: () => null, findJobById: () => null, findQueueVolumeInfo: () => null,
    $: () => null, schedulePreflightPreview() {},
    invoke: async (command, args) => {
      calls.push({ command, args });
      if (calls.length === 1) await delay;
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
