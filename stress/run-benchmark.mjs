#!/usr/bin/env node
/**
 * Bounded browser benchmark for the synthetic queue harness.
 * Starts installed Chrome with an isolated temporary profile. No media files
 * are created; fixture rows stay in memory.
 */
import { spawn, execFile } from 'node:child_process';
import { promisify } from 'node:util';
import { existsSync } from 'node:fs';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { tmpdir, totalmem, cpus } from 'node:os';
import { join } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';

const execFileAsync = promisify(execFile);
const sizes = new Set(['smoke', '10k', '50k']);
const expectedCounts = { smoke: 1_000, '10k': 10_000, '50k': 50_000 };
const size = process.argv[2] || 'smoke';
const baseUrl = process.argv[3] || 'http://127.0.0.1:4173/stress/';
const queueOnly = new URL(baseUrl).searchParams.has('allQueued');
const tasksOnly = new URL(baseUrl).searchParams.has('tasksOnly');
const timeoutMs = Number(process.env.STRESS_TIMEOUT_MS || 180_000);
const maxRssKb = Number(process.env.STRESS_MAX_RSS_MB || 8192) * 1024;
if (!sizes.has(size)) throw new Error('Usage: node stress/run-benchmark.mjs [smoke|10k|50k] [base-url]');
if (!Number.isFinite(timeoutMs) || timeoutMs < 1_000) throw new Error('STRESS_TIMEOUT_MS must be at least 1000');

const chromeCandidates = process.env.CHROME_BIN
  ? [process.env.CHROME_BIN]
  : process.platform === 'win32'
    ? [
        join(process.env.PROGRAMFILES || 'C:\\Program Files', 'Google', 'Chrome', 'Application', 'chrome.exe'),
        join(process.env['PROGRAMFILES(X86)'] || 'C:\\Program Files (x86)', 'Google', 'Chrome', 'Application', 'chrome.exe')
      ]
    : process.platform === 'darwin'
      ? ['/Applications/Google Chrome.app/Contents/MacOS/Google Chrome']
      : ['/usr/bin/google-chrome', '/usr/bin/chromium', '/usr/bin/chromium-browser'];
const chrome = chromeCandidates.find(existsSync);
if (!chrome) throw new Error(`Chrome not found. Set CHROME_BIN (checked: ${chromeCandidates.join(', ')})`);

const profile = await mkdtemp(join(tmpdir(), 'ffmpeg-queue-stress-'));
let browser;
let socket;
let rssTimer;
let deadlineTimer;
let peakBrowserRssKb = 0;
let memoryLimitExceeded = false;
let tasksOnlyCompleted = false;
let commandId = 0;
const pending = new Map();
const browserExceptions = [];

function formatErrorWithBrowserExceptions(message) {
  if (browserExceptions.length === 0) return message;
  return `${message}\nBrowser exceptions (${browserExceptions.length}): ${JSON.stringify(browserExceptions.slice(0, 10))}`;
}

function send(method, params = {}) {
  const id = ++commandId;
  socket.send(JSON.stringify({ id, method, params }));
  return new Promise((resolve, reject) => pending.set(id, { resolve, reject }));
}

function stopBrowser(signal) {
  if (!browser?.pid) return;
  try { process.kill(-browser.pid, signal); } catch {
    try { browser.kill(signal); } catch {}
  }
}

try {
  browser = spawn(chrome, [
    '--headless=new', '--disable-gpu', '--disable-extensions',
    '--no-first-run', '--no-default-browser-check', '--hide-scrollbars',
    '--remote-debugging-port=0', `--user-data-dir=${profile}`, 'about:blank'
  ], { stdio: 'ignore', detached: true });

  rssTimer = setInterval(async () => {
    try {
      const { stdout } = await execFileAsync('ps', ['-axo', 'rss=,command=']);
      const rss = stdout.split('\n')
        .filter(line => line.includes(profile))
        .map(line => Number(line.trim().split(/\s+/, 1)[0]))
        .filter(Number.isFinite)
        .reduce((total, value) => total + value, 0);
      peakBrowserRssKb = Math.max(peakBrowserRssKb, rss);
      if (rss > maxRssKb) {
        memoryLimitExceeded = true;
        stopBrowser('SIGTERM');
      }
    } catch {}
  }, 500);

  const activePort = join(profile, 'DevToolsActivePort');
  const chromeStartedAt = Date.now();
  let port;
  while (Date.now() - chromeStartedAt < 15_000) {
    try {
      port = (await readFile(activePort, 'utf8')).split('\n')[0];
      break;
    } catch { await delay(100); }
  }
  if (!port) throw new Error('Chrome did not start its DevTools endpoint');

  const targets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
  const page = targets.find(target => target.type === 'page');
  if (!page) throw new Error('Chrome did not expose a page target');
  socket = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => {
    socket.addEventListener('open', resolve, { once: true });
    socket.addEventListener('error', reject, { once: true });
  });
  function rejectPending() {
    const reason = memoryLimitExceeded
      ? `Chrome exceeded the RSS limit (${maxRssKb / 1024} MiB)`
      : 'Chrome DevTools disconnected';
    for (const { reject } of pending.values()) reject(new Error(reason));
    pending.clear();
  }
  socket.addEventListener('close', rejectPending, { once: true });
  socket.addEventListener('error', rejectPending, { once: true });
  deadlineTimer = setTimeout(() => {
    for (const { reject } of pending.values()) reject(new Error('Benchmark timed out'));
    pending.clear();
    stopBrowser('SIGTERM');
    socket?.close();
  }, timeoutMs);
  socket.addEventListener('message', event => {
    const message = JSON.parse(event.data);
    if (message.method === 'Runtime.exceptionThrown') {
      const details = message.params?.exceptionDetails;
      browserExceptions.push({
        type: 'exception',
        text: details?.exception?.description || details?.text || 'Uncaught exception',
        url: details?.url || null,
        line: details?.lineNumber ?? null,
        column: details?.columnNumber ?? null,
      });
      return;
    }
    if (message.method === 'Runtime.consoleAPICalled' && message.params?.type === 'error') {
      const text = (message.params.args || []).map(a => a.description ?? a.value ?? '').filter(Boolean).join(' ');
      if (text) browserExceptions.push({ type: 'console.error', text });
      return;
    }
    if (!message.id || !pending.has(message.id)) return;
    const { resolve, reject } = pending.get(message.id);
    pending.delete(message.id);
    message.error ? reject(new Error(message.error.message)) : resolve(message.result);
  });

  await send('Page.enable');
  await send('Runtime.enable');
  await send('Performance.enable');
  const url = new URL(baseUrl);
  url.searchParams.set('size', size);
  await send('Page.navigate', { url: url.toString() });

  const evaluate = async (expression, awaitPromise = true) => {
    if (memoryLimitExceeded) throw new Error(`Chrome exceeded the RSS safety limit (${maxRssKb / 1024} MB)`);
    const result = await send('Runtime.evaluate', {
      expression, awaitPromise, returnByValue: true, timeout: timeoutMs
    });
    if (result.exceptionDetails) throw new Error(JSON.stringify(result.exceptionDetails));
    return result.result?.value;
  };

  await evaluate(`
    (async () => {
      const deadline = Date.now() + ${timeoutMs};
      while (Date.now() < deadline) {
        if (window.__stressHarness?.metrics?.()?.status === 'ready') return true;
        await new Promise(resolve => setTimeout(resolve, 25));
      }
      throw new Error('Harness did not become ready');
    })()
  `);

  const report = { size, url: url.toString(), timeoutMs };

  const taskRace = await evaluate(`
    (async () => {
      const h = window.__stressHarness;
      const task = (progress) => [{ id: 'race-task', task_type: 'visual_analysis', category: 'analysis', priority: 5,
        state: 'running', progress_pct: progress, throughput_label: null, resource_kind: 'cpu', error_message: null }];
      h.setTaskFixtures(task(80));
      h.queueTaskListResponse(task(15), 260);
      h.queueTaskListResponse(task(80), 25);
      h.emit('tasks_changed');
      h.emit('tasks_changed');
      await new Promise(resolve => setTimeout(resolve, 340));
      const doc = h.frame.contentWindow.document;
      doc.getElementById('btn-status-bg-tasks')?.click();
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      const pop = doc.getElementById('status-bg-tasks-popover');
      const text = pop?.innerText || '';
      const summaryText = pop?.querySelector('.status-lineage-pop-title .muted')?.textContent?.trim() || '';
      const runningCategories = [...(pop?.querySelectorAll('.bg-policy-row') || [])]
        .filter(row => row.innerText.includes('Running'))
        .map(row => row.querySelector('.bg-policy-title')?.textContent?.trim());
      return { progressText: text.match(/\\b\\d+%/g) || [], shows80: /80%/.test(text), shows15: /15%/.test(text),
        runningCategories, summaryText, hasPassivePagingAsTask: /Showing \\d[\\d,]* of \\d[\\d,]* items/.test(text), text: text.slice(0, 800) };
    })()
  `);
  if (!taskRace.shows80 || taskRace.shows15 || taskRace.runningCategories.filter(x => x === 'Media Analysis').length !== 1 || taskRace.summaryText !== '1 running' || taskRace.hasPassivePagingAsTask) {
    throw new Error(`Task refresh race/category validation failed: ${JSON.stringify(taskRace)}`);
  }
  report.taskRace = taskRace;
  if (tasksOnly) {
    report.baseline = await evaluate('window.__stressHarness.metrics()');
    console.log(JSON.stringify(report, null, 2));
    tasksOnlyCompleted = true;
    throw new Error('Tasks-only verification complete');
  }

  const replaceTest = await evaluate(`
    (async () => {
      const h = window.__stressHarness;
      const params = new URL(location.href).searchParams;
      if (!params.has('replace') || params.get('review') === '1') return { skipped: true };
      const doc = h.frame.contentWindow.document;
      const needle = 'SENTINEL-LAST-FILE-${String(expectedCounts[size]).padStart(6, '0')}';
      const result = await h.find(needle);
      const row = [...doc.querySelectorAll('#queue-rows tr[data-job-id]')]
        .find(el => el.dataset.jobId === 'stress-${String(expectedCounts[size]).padStart(6, '0')}');
      const replace = row?.querySelector('[data-row-action="replace-orig"]');
      replace?.click();
      const deadline = performance.now() + 1500;
      while (!h.commandCalls.some(call => call.command === 'replace_original_with_completed_output') && performance.now() < deadline)
        await new Promise(resolve => setTimeout(resolve, 20));
      return { found: result.found, button: Boolean(replace), invoked: h.commandCalls.some(call => call.command === 'replace_original_with_completed_output'),
        modalOpen: Boolean(doc.querySelector('#modal-root:not(.hidden)')),
        calls: h.commandCalls.filter(call => call.command === 'replace_original_with_completed_output').length };
    })()
  `);
  if (!replaceTest.skipped && (!replaceTest.found || !replaceTest.button || !replaceTest.invoked || replaceTest.modalOpen || replaceTest.calls !== 1)) {
    throw new Error(`One-click replace validation failed: ${JSON.stringify(replaceTest)}`);
  }
  report.oneClickReplace = replaceTest;

  const replaceReviewTest = await evaluate(`
    (async () => {
      const h = window.__stressHarness;
      const params = new URL(location.href).searchParams;
      if (params.get('replace') !== '1' || params.get('review') !== '1') return { skipped: true };
      const frameHarness = h.frame.contentWindow.__stressHarness;
      const expected = frameHarness?.reviewFixture;
      const doc = h.frame.contentWindow.document;
      const padded = '${String(expectedCounts[size]).padStart(6, '0')}';
      const jobId = 'stress-' + padded;
      const needle = 'SENTINEL-LAST-FILE-' + padded;
      const getRowButton = () => {
        const r = [...doc.querySelectorAll('#queue-rows tr[data-job-id]')]
          .find(el => el.dataset.jobId === jobId);
        return r?.querySelector('[data-row-action="replace-orig"]') || null;
      };
      const waitForModal = async (expectedOpen, timeout = 1500) => {
        const deadline = performance.now() + timeout;
        while (performance.now() < deadline) {
          const open = Boolean(doc.querySelector('#modal-root:not(.hidden)'));
          if (open === expectedOpen) return true;
          await new Promise(resolve => setTimeout(resolve, 20));
        }
        return false;
      };
      const waitForButtonUnlocked = async (timeout = 1500) => {
        const deadline = performance.now() + timeout;
        while (performance.now() < deadline) {
          const btn = getRowButton();
          if (btn && !btn.disabled && btn.dataset.inFlight !== '1') return btn;
          await new Promise(resolve => setTimeout(resolve, 20));
        }
        return null;
      };
      const getReplaceCalls = () =>
        h.commandCalls.filter(call => call.command === 'replace_original_with_completed_output');
      const getModalState = () => {
        const title = doc.getElementById('modal-title')?.textContent?.trim() || '';
        const reason = doc.querySelector('.replace-warn-callout')?.textContent?.trim() || '';
        const buttons = [...doc.querySelectorAll('#modal-root .modal-foot button')];
        return {
          title,
          reason,
          buttonLabels: buttons.map(b => b.textContent?.trim() || ''),
          cancelBtn: buttons.find(b => b.textContent?.trim() === 'Cancel') || null,
          confirmBtn: buttons.find(b => b.textContent?.trim() === 'Replace anyway') || null,
        };
      };

      const result = await h.find(needle);
      const initialBtn = await waitForButtonUnlocked();
      if (!result.found || !initialBtn || !expected || !/^[0-9a-fA-F]{64}$/.test(expected.token)) {
        return {
          found: result.found,
          button: Boolean(initialBtn),
          fixtureValid: Boolean(expected && /^[0-9a-fA-F]{64}$/.test(expected.token)),
        };
      }

      // 1. Initial Replace triggers REPLACE_REVIEW modal.
      initialBtn.click();
      const openedFirst = await waitForModal(true);
      const firstModal = getModalState();
      const firstCallCount = getReplaceCalls().length;
      const firstHasReason = Boolean(firstModal.reason && firstModal.reason.includes(expected.reason));
      const firstHasChoices = Boolean(firstModal.cancelBtn && firstModal.confirmBtn);

      // 2. Cancel closes modal and unlocks the row button.
      firstModal.cancelBtn?.click();
      const closedAfterCancel = await waitForModal(false);
      const reopenBtn = await waitForButtonUnlocked();
      const unlockedAfterCancel = Boolean(reopenBtn);

      // 3. Reopen triggers REPLACE_REVIEW modal again.
      reopenBtn?.click();
      const openedSecond = await waitForModal(true);
      const secondModal = getModalState();
      const secondCallCount = getReplaceCalls().length;
      const secondHasReason = Boolean(secondModal.reason && secondModal.reason.includes(expected.reason));
      const secondHasChoices = Boolean(secondModal.cancelBtn && secondModal.confirmBtn);

      // 4. Replace anyway sends exact token only once and unlocks on success.
      secondModal.confirmBtn?.click();
      secondModal.confirmBtn?.click();
      const closedAfterConfirm = await waitForModal(false);
      const waitCallsDeadline = performance.now() + 1500;
      while (!getReplaceCalls().some(c => Boolean(c.args?.reviewToken)) && performance.now() < waitCallsDeadline) {
        await new Promise(resolve => setTimeout(resolve, 20));
      }
      const unlockedBtnAfterSuccess = await waitForButtonUnlocked();
      const allCalls = getReplaceCalls();
      const withoutToken = allCalls.filter(c => !c.args?.reviewToken);
      const withToken = allCalls.filter(c => Boolean(c.args?.reviewToken));
      const sentToken = withToken[0]?.args?.reviewToken || null;
      const toastText = doc.querySelector('#toast-container .toast-item.success .toast-msg')?.textContent?.trim() || null;

      return {
        found: result.found,
        button: true,
        fixtureValid: true,
        openedFirst,
        firstTitle: firstModal.title,
        firstHasReason,
        firstHasChoices,
        firstButtonLabels: firstModal.buttonLabels,
        firstCallCount,
        closedAfterCancel,
        unlockedAfterCancel,
        openedSecond,
        secondTitle: secondModal.title,
        secondHasReason,
        secondHasChoices,
        secondCallCount,
        closedAfterConfirm,
        unlockedAfterSuccess: Boolean(unlockedBtnAfterSuccess),
        totalCalls: allCalls.length,
        callsWithoutToken: withoutToken.length,
        callsWithToken: withToken.length,
        tokenMatches: sentToken === expected.token,
        tokenIsHex64: Boolean(sentToken && /^[0-9a-fA-F]{64}$/.test(sentToken)),
        toastText,
      };
    })()
  `);
  if (!replaceReviewTest.skipped && (
    !replaceReviewTest.found ||
    !replaceReviewTest.button ||
    !replaceReviewTest.fixtureValid ||
    !replaceReviewTest.openedFirst ||
    replaceReviewTest.firstTitle !== 'Review before replacing original?' ||
    !replaceReviewTest.firstHasReason ||
    !replaceReviewTest.firstHasChoices ||
    replaceReviewTest.firstCallCount !== 1 ||
    !replaceReviewTest.closedAfterCancel ||
    !replaceReviewTest.unlockedAfterCancel ||
    !replaceReviewTest.openedSecond ||
    replaceReviewTest.secondTitle !== 'Review before replacing original?' ||
    !replaceReviewTest.secondHasReason ||
    !replaceReviewTest.secondHasChoices ||
    replaceReviewTest.secondCallCount !== 2 ||
    !replaceReviewTest.closedAfterConfirm ||
    !replaceReviewTest.unlockedAfterSuccess ||
    replaceReviewTest.totalCalls !== 3 ||
    replaceReviewTest.callsWithoutToken !== 2 ||
    replaceReviewTest.callsWithToken !== 1 ||
    !replaceReviewTest.tokenMatches ||
    !replaceReviewTest.tokenIsHex64
  )) {
    throw new Error(`Replace review validation failed: ${JSON.stringify(replaceReviewTest)}`);
  }
  report.replaceReview = replaceReviewTest;

  const expectedCount = expectedCounts[size];
  const expectedBytes = 1_000_000_000_000;
  const sentinel = `SENTINEL-LAST-FILE-${String(expectedCount).padStart(6, '0')}`;
  const sentinelId = `stress-${String(expectedCount).padStart(6, '0')}`;
  const baseline = await evaluate('window.__stressHarness.metrics()');
  if (baseline.fileCount !== expectedCount || baseline.bytes !== expectedBytes ||
      baseline.uniquePhysicalBytes !== expectedBytes || !baseline.paged ||
      baseline.totalQueueRows !== expectedCount || baseline.renderedRows >= expectedCount ||
      baseline.loadedRows >= expectedCount) {
    throw new Error(`Bad fixture totals: ${JSON.stringify(baseline)}`);
  }
  Object.assign(report, { expectedSyntheticBytes: expectedBytes, baseline });

  // Queue-only fixture has every item queued, so run its Queue checks separately
  // from Encode-list filtering, search, and rank-scroll checks.
  if (!queueOnly) {
  // Use the application's queue search, then verify the last file was selected.
  const search = await evaluate(`
    (async () => {
      const harness = window.__stressHarness;
      const frame = harness.frame.contentWindow;
      const query = ${JSON.stringify(sentinel)};
      const started = performance.now();
      const result = await harness.find(query);
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      const doc = frame.document;
      const rows = [...doc.querySelectorAll('#queue-rows tbody tr.tc-row:not([hidden])')];
      const row = rows.find(item => item.textContent.includes(query));
      return {
        query, result, elapsedMs: performance.now() - started,
        filteredRows: rows.length, visibleMatch: Boolean(row),
        selected: row?.classList.contains('selected') || false,
        selectedId: row?.dataset.jobId || null,
        queueSearch: doc.getElementById('enc-search-input')?.value || null
      };
    })()
  `);
  if (!search.visibleMatch || search.filteredRows !== 1 || !search.selected || search.selectedId !== sentinelId) {
    throw new Error(`Sentinel search/selection validation failed: ${JSON.stringify(search)}`);
  }
  report.searchValidation = search;
  report.searchQueries = await evaluate('window.__stressHarness.searchQueries');
  if (!report.searchQueries.some(item => item.search === sentinel.toLowerCase() && item.total === 1)) {
    throw new Error(`Sentinel search did not reach the database paging bridge: ${JSON.stringify(report.searchQueries)}`);
  }

  const inspection = await evaluate(`
    (async () => {
      const doc = window.__stressHarness.frame.contentWindow.document;
      const deadline = performance.now() + 1500;
      let row = null;
      while (performance.now() < deadline) {
        row = doc.querySelector('#queue-rows tr.tc-row:not([hidden])[data-job-id="${sentinelId}"]');
        if (row) break;
        await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      }
      if (!row) return { canSelect: false, selected: false, selectedId: null, missing: true };
      const checkbox = row.querySelector('.job-chk');
      return {
        canSelect: Boolean(checkbox && !checkbox.disabled),
        selected: row.classList.contains('selected'),
        selectedId: row.dataset.jobId,
      };
    })()
  `);
  if (!inspection.canSelect || !inspection.selected || inspection.selectedId !== sentinelId) {
    throw new Error(formatErrorWithBrowserExceptions(`Selection check failed: ${JSON.stringify(inspection)}`));
  }
  report.inspection = inspection;

  // Clear the filter and visit head, middle, and tail rows through the real
  // virtualized scroll window. Only the current window should exist in the DOM.
  const ranks = await evaluate(`
    (async () => {
      const harness = window.__stressHarness;
      const frame = harness.frame.contentWindow;
      const doc = frame.document;
      harness.search('');
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      const list = doc.querySelector('#queue-rows');
      const indexes = [0, Math.floor(${expectedCount} / 2), ${expectedCount - 1}];
      const positions = [];
      for (const index of indexes) {
        const started = performance.now();
        list.scrollTop = index * 52;
        list.dispatchEvent(new Event('scroll'));
        const jobId = 'stress-' + String(index + 1).padStart(6, '0');
        let row = null;
        const deadline = performance.now() + 1200;
        while (!row && performance.now() < deadline) {
          await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
          row = doc.querySelector('#queue-rows tr[data-job-id="' + jobId + '"]');
        }
        if (!row) {
          positions.push({ rank: index, jobId, missing: true, scrollTop: list.scrollTop,
            scrollHeight: list.scrollHeight, clientHeight: list.clientHeight,
            rendered: [...doc.querySelectorAll('#queue-rows tr[data-job-id]')].map(r => r.dataset.jobId).slice(-12) });
          continue;
        }
        const rect = row.getBoundingClientRect();
        const scrollParents = [];
        let parent = row.parentElement;
        while (parent && parent !== doc.documentElement) {
          const style = frame.getComputedStyle(parent);
          if (parent.scrollHeight > parent.clientHeight + 2 && /auto|scroll/.test(style.overflowY)) {
            scrollParents.push({ id: parent.id, className: parent.className, scrollTop: parent.scrollTop });
          }
          parent = parent.parentElement;
        }
        positions.push({
          rank: index, jobId: row.dataset.jobId,
          scrollMs: performance.now() - started,
          windowScrollY: frame.scrollY, scrollParents, rowTop: rect.top,
          rowVisible: rect.bottom > 0 && rect.top < frame.innerHeight
        });
      }
      return {
        renderedRows: doc.querySelectorAll('#queue-rows tbody tr.tc-row').length,
        loadedRows: harness.metrics().loadedRows,
        loadedTailPositions: harness.metrics().loadedTailPositions,
        pageRequests: harness.pageRequests,
        searchValue: doc.getElementById('enc-search-input')?.value || null,
        ranks: positions, tailJobId: positions.at(-1)?.jobId
      };
    })()
  `);
  const allRanksVisible = ranks.ranks.every(item => item.rowVisible);
  const scrollSignatures = ranks.ranks.map(item => JSON.stringify([item.windowScrollY, item.scrollParents]));
  const scrolledAcrossRanks = new Set(scrollSignatures).size === ranks.ranks.length;
  if (ranks.renderedRows >= expectedCount || ranks.tailJobId !== sentinelId || ranks.searchValue !== null || !allRanksVisible || !scrolledAcrossRanks) {
    throw new Error(`Filter clear/rank scroll validation failed: ${JSON.stringify(ranks)}`);
  }
  report.rankScroll = ranks;

  // Validate Chromium's native text find on the actual app iframe document.
  const nativeFind = await evaluate(`
    (() => {
      const frame = window.__stressHarness.frame.contentWindow;
      const doc = frame.document;
      const query = ${JSON.stringify(sentinel)};
      const list = doc.querySelector('#queue-rows');
      list.scrollTop = list.scrollHeight;
      list.dispatchEvent(new Event('scroll'));
      return (async () => {
        const deadline = performance.now() + 5000;
        while (!doc.body.innerText.includes(query) && performance.now() < deadline) {
          await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
        }
        return {
          found: frame.find(query),
          searchValue: doc.getElementById('enc-search-input')?.value || null,
          bodyHasSentinel: doc.body.innerText.includes(query)
        };
      })();
    })()
  `);
  if (!nativeFind.found || !nativeFind.bodyHasSentinel || nativeFind.searchValue !== null) {
    throw new Error(`Native window.find validation failed: ${JSON.stringify(nativeFind)}`);
  }
  report.nativeFind = nativeFind;

  // Observe whether live progress updates mutate existing row nodes in place.
  const churn = await evaluate(`
    (async () => {
      const harness = window.__stressHarness;
      const doc = harness.frame.contentWindow.document;
      harness.search('');
      const list = doc.querySelector('#queue-rows');
      list.scrollTop = 37 * 52;
      list.dispatchEvent(new Event('scroll'));
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      const beforeRows = [...doc.querySelectorAll('#queue-rows tbody tr.tc-row')];
      const targetId = 'stress-000038';
      let target = beforeRows.find(row => row.dataset.jobId === targetId);
      const beforeStatus = target?.querySelector('[data-status-cell]')?.innerHTML;
      let childMutations = 0;
      let statusMutations = 0;
      const observer = new MutationObserver(records => {
        for (const record of records) {
          if (record.type === 'childList') childMutations++;
          if (record.target.closest?.('[data-status-cell]')) statusMutations++;
        }
      });
      observer.observe(doc.querySelector('#queue-rows'), {
        subtree: true, childList: true, characterData: true
      });
      harness.setScenario('progress');
      await new Promise(resolve => setTimeout(resolve, 650));
      harness.stop();
      observer.disconnect();
      target = doc.querySelector('#queue-rows tr[data-job-id="' + targetId + '"]');
      const afterRows = [...doc.querySelectorAll('#queue-rows tbody tr.tc-row')];
      const sameRowNode = beforeRows.includes(target);
      const afterStatus = target?.querySelector('[data-status-cell]')?.innerHTML;
      return {
        rowCountBefore: beforeRows.length, rowCountAfter: afterRows.length,
        sameRowNodes: sameRowNode, progressDomChanged: beforeStatus !== afterStatus,
        childMutations, statusMutations, metrics: harness.metrics()
      };
    })()
  `);
  if (!churn.sameRowNodes || !churn.progressDomChanged || churn.rowCountAfter >= expectedCount) {
    throw new Error(`Progress churn validation failed: ${JSON.stringify(churn)}`);
  }
  report.progressChurn = churn;
  }

  const queuePaging = await evaluate(`
    (async () => {
      const h = window.__stressHarness;
      const doc = h.frame.contentWindow.document;
      const params = new URL(location.href).searchParams;
      if (!params.has('allQueued')) return { skipped: true };
      doc.querySelector('#btn-view-encode-queue')?.click();
      const deadline = performance.now() + 60000;
      let loadingShown = false;
      while (performance.now() < deadline) {
        if (doc.querySelector('#qp-loading-rows')) loadingShown = true;
        if (loadingShown && !doc.querySelector('#qp-loading-rows')) break;
        await new Promise(resolve => setTimeout(resolve, 25));
      }
      if (!loadingShown || doc.querySelector('#qp-loading-rows')) return { loaded: false, loadingText: doc.querySelector('#qp-loading-rows')?.innerText, metrics: h.metrics() };
      let groupButton = doc.querySelector('#qp-group-source-btn');
      if (groupButton && groupButton.getAttribute('aria-pressed') !== 'true') groupButton.click();
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      // Grouped rows start folded; expand the boundary group to verify that
      // every variant stays together when the 500 row window is cut.
      doc.querySelector('#qp-table-wrap .qp-group-folded-row')?.click();
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      const allTab = [...doc.querySelectorAll('.qp-filter-tab')].find(button => button.textContent.includes('All'));
      const visibleRows = doc.querySelectorAll('#qp-table-wrap tr[data-job-id]:not([hidden])').length;
      const variantRows = doc.querySelectorAll('#qp-table-wrap tr.qp-group-variant-row[data-job-id]').length;
      const master = doc.querySelector('#qp-chk-master');
      master?.click();
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      const selectedText = doc.querySelector('.qp-selection-bar')?.innerText || '';
      const firstPageRows = visibleRows;
      doc.querySelector('#qp-page-next')?.click();
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      const secondPageRows = doc.querySelectorAll('#qp-table-wrap tr[data-job-id]:not([hidden])').length;
      doc.querySelector('#qp-page-last')?.click();
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      const lastPageRows = doc.querySelectorAll('#qp-table-wrap tr[data-job-id]:not([hidden])').length;
      const lastPageLastId = [...doc.querySelectorAll('#qp-table-wrap tr[data-job-id]:not([hidden])')].at(-1)?.dataset.jobId || null;
      return { loaded: true, allTab: allTab?.innerText || '', firstPageRows, secondPageRows,
        variantRows, masterTitle: master?.title || '', selectedText,
        lastPageRows, lastPageLastId,
        totalLabel: doc.querySelector('#qp-page-last')?.parentElement?.innerText || null,
        queueButton: doc.querySelector('#btn-view-encode-queue')?.outerHTML || null,
        groupButton: groupButton?.outerHTML || null,
        variantSources: h.frame.contentWindow.__stressHarness.data.jobs.filter(job => ['stress-000499','stress-000500','stress-000501'].includes(job.id)).map(job => [job.id,job.source_path]),
        queueViewClass: doc.querySelector('#tab-encode-queue-view')?.className || null,
        queueText: doc.querySelector('#tab-encode-queue-view')?.innerText.slice(0, 1000) || null,
        requests: h.pageRequests.slice(-12), metrics: h.metrics(),
        counts: [...doc.querySelectorAll('.qp-filter-tab')].map(el => el.innerText),
        appMode: doc.querySelector('#mode-view-encode')?.className || null };
    })()
  `);
  if (!queuePaging.skipped && (!queuePaging.loaded || !/50,?000/.test(queuePaging.allTab) || queuePaging.firstPageRows <= 500 || queuePaging.firstPageRows > 700 || queuePaging.secondPageRows < 450 || queuePaging.secondPageRows > 501 || queuePaging.lastPageRows < 1 || queuePaging.lastPageRows > 501 || queuePaging.lastPageLastId !== `stress-${String(expectedCount).padStart(6, '0')}` || queuePaging.variantRows < 3 || !/50[01] selected/.test(queuePaging.selectedText))) {
    throw new Error(`50k Queue paging/variants validation failed: ${JSON.stringify(queuePaging)}`);
  }
  report.queuePaging = queuePaging;

  // Opening Repair prefetches the tab; do this only after cold paging checks.
  const repairProgress = await evaluate(`
    (async () => {
      const h = window.__stressHarness;
      const doc = h.frame.contentWindow.document;
      const jobId = 'stress-000001';
      h.setRepairFixture(jobId, 'recovering');
      doc.querySelector('[data-tab-mode="repair"]')?.click();
      const deadline = performance.now() + 1200;
      let row = null;
      while (!row && performance.now() < deadline) {
        await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
        row = doc.querySelector('#repair-cards-list .repair-item-card');
      }
      if (!row) return { visible: false };
      // Only an actual in-flight worker owns progress; a stale persisted
      // recovering status now offers retry instead of locking the tab.
      row.querySelector("button.btn-primary")?.click();
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      const before = row;
      const beforeCount = doc.querySelectorAll('#repair-cards-list .repair-item-card').length;
      const mutations = [];
      const observer = new MutationObserver(records => mutations.push(...records.map(record => record.type)));
      observer.observe(row, { attributes: true, childList: true, subtree: true, characterData: true });
      h.emit('repair_progress', { queue_id: 'queue-main', job_id: jobId, progress: { stage: 'Scanning file', current_strategy: 'fixture',
        bytes_scanned: 80, total_bytes: 100, recognized_packets: 0, recovered_frames: 0, elapsed_secs: 1 } });
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      observer.disconnect();
      const after = doc.querySelector('#repair-cards-list .repair-item-card');
      const text = after?.innerText || '';
      h.finishRepair();
      const finishedBy = performance.now() + 3000;
      while (row.querySelector("button.btn-primary")?.disabled && performance.now() < finishedBy) {
        await new Promise(resolve => requestAnimationFrame(resolve));
      }
      if (row.querySelector("button.btn-primary")?.disabled) throw Error("Repair never unlocked");
      doc.querySelector('[data-tab-mode="encode"]')?.click();
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      return { visible: true, progressVisible: /80%/.test(text), sameRowNode: before === after,
        rowCountBefore: beforeCount, rowCountAfter: doc.querySelectorAll('#repair-cards-list .repair-item-card').length,
        mutations: mutations.length, text: text.slice(0, 240) };
    })()
  `);
  if (!repairProgress.visible || !repairProgress.progressVisible || !repairProgress.sameRowNode || repairProgress.rowCountBefore !== repairProgress.rowCountAfter) {
    throw new Error(`Repair progress/churn validation failed: ${JSON.stringify(repairProgress)}`);
  }
  report.repairProgress = repairProgress;

  report.host = {
    platform: process.platform, architecture: process.arch,
    physicalMemoryBytes: totalmem(), cpuModel: cpus()[0]?.model || null
  };
  report.environment = await evaluate(`({
    userAgent: navigator.userAgent, platform: navigator.platform,
    hardwareConcurrency: navigator.hardwareConcurrency,
    deviceMemory: navigator.deviceMemory || null,
    viewport: { width: innerWidth, height: innerHeight }, dpr: devicePixelRatio
  })`);
  report.browserProcessRssKb = await (async () => {
    try {
      const { stdout } = await execFileAsync('ps', ['-axo', 'rss=,command=']);
      return stdout.split('\n')
        .filter(line => line.includes(profile))
        .map(line => Number(line.trim().split(/\s+/, 1)[0]))
        .filter(Number.isFinite)
        .reduce((total, rss) => total + rss, 0);
    } catch { return null; }
  })();
  report.peakBrowserProcessRssKb = Math.max(peakBrowserRssKb, report.browserProcessRssKb || 0);
  report.peakBrowserProcessRssMiB = Math.round(report.peakBrowserProcessRssKb / 1024);
  report.computedFixtureBytes = await evaluate(`
    window.__stressHarness.frame.contentWindow.__stressHarness.data.jobs
      .filter(job => job.queue_id === 'queue-main')
      .reduce((total, job) => total + job.input_bytes, 0)
  `);
  if (report.computedFixtureBytes !== expectedBytes) {
    throw new Error(`Computed fixture bytes mismatch: ${report.computedFixtureBytes}`);
  }
  report.attachedDomCounts = await evaluate(`
    (() => {
      const doc = window.__stressHarness.frame.contentWindow.document;
      const queue = doc.querySelector('#queue-rows');
      return {
        wrapperElements: document.querySelectorAll('*').length,
        appElements: doc.querySelectorAll('*').length,
        queueElements: queue?.querySelectorAll('*').length ?? null,
        queueRows: queue?.querySelectorAll('tbody tr.tc-row').length ?? null,
        documentScrollY: doc.defaultView.scrollY,
        viewportHeight: doc.defaultView.innerHeight
      };
    })()
  `);
  report.browserExceptions = browserExceptions;
  report.domCounters = await send('Memory.getDOMCounters');
  report.performanceMetrics = (await send('Performance.getMetrics')).metrics;
  if (memoryLimitExceeded) throw new Error(`Chrome exceeded the RSS safety limit (${maxRssKb / 1024} MB)`);
  if (browserExceptions.length > 0) {
    throw new Error(formatErrorWithBrowserExceptions('Uncaught browser exceptions occurred during benchmark'));
  }
  console.log(JSON.stringify(report, null, 2));
} catch (err) {
  if (tasksOnlyCompleted) {
    // The early result is intentional; the finally block still closes Chrome.
  } else {
  if (browserExceptions.length > 0 && err instanceof Error && !err.message.includes('Browser exceptions (')) {
    err.message = formatErrorWithBrowserExceptions(err.message);
  }
  throw err;
  }
} finally {
  clearInterval(rssTimer);
  clearTimeout(deadlineTimer);
  try { socket?.close(); } catch {}
  stopBrowser('SIGTERM');
  await delay(250);
  stopBrowser('SIGKILL');
  await rm(profile, { recursive: true, force: true });
}
