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
    if (result.exceptionDetails) throw new Error(result.exceptionDetails.text || 'Browser evaluation failed');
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

  const expectedCount = expectedCounts[size];
  const expectedBytes = 1_000_000_000_000;
  const sentinel = `SENTINEL-LAST-FILE-${String(expectedCount).padStart(6, '0')}`;
  const sentinelId = `stress-${String(expectedCount).padStart(6, '0')}`;
  const baseline = await evaluate('window.__stressHarness.metrics()');
  if (baseline.fileCount !== expectedCount || baseline.bytes !== expectedBytes ||
      baseline.uniquePhysicalBytes !== expectedBytes || baseline.visibleRows !== expectedCount) {
    throw new Error(`Bad fixture totals: ${JSON.stringify(baseline)}`);
  }
  const report = { size, url: url.toString(), timeoutMs, expectedSyntheticBytes: expectedBytes, baseline };

  // Use the application's queue search, then verify the last file was selected.
  const search = await evaluate(`
    (async () => {
      const harness = window.__stressHarness;
      const frame = harness.frame.contentWindow;
      const query = ${JSON.stringify(sentinel)};
      const started = performance.now();
      const result = harness.find(query);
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

  const inspection = await evaluate(`
    (() => {
      const doc = window.__stressHarness.frame.contentWindow.document;
      const row = doc.querySelector('#queue-rows tr[data-job-id="${sentinelId}"]');
      const disclosure = row.querySelector('.job-chevron');
      const checkbox = row.querySelector('.job-chk');
      const canSelect = !checkbox.disabled;
      checkbox.click();
      disclosure.click();
      const current = doc.querySelector('#queue-rows tr[data-job-id="${sentinelId}"]');
      return {
        canSelect,
        checked: current.querySelector('.job-chk').checked,
        expanded: current.querySelector('.job-chevron').getAttribute('aria-expanded'),
        detailsVisible: Boolean(current.nextElementSibling?.classList.contains('tc-subrow')) &&
          current.nextElementSibling.textContent.includes('H264')
      };
    })()
  `);
  if (!inspection.canSelect || !inspection.checked || inspection.expanded !== 'true' || !inspection.detailsVisible) {
    throw new Error(formatErrorWithBrowserExceptions(`Selection and expanded media check failed: ${JSON.stringify(inspection)}`));
  }
  report.inspection = inspection;

  // Clear the filter and visit head, middle, and tail rows.
  const ranks = await evaluate(`
    (async () => {
      const harness = window.__stressHarness;
      const frame = harness.frame.contentWindow;
      const doc = frame.document;
      harness.search('');
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      const rows = [...doc.querySelectorAll('#queue-rows tbody tr.tc-row')];
      const indexes = [0, Math.floor(rows.length / 2), rows.length - 1];
      const positions = [];
      for (const index of indexes) {
        const row = rows[index];
        const started = performance.now();
        row.scrollIntoView({ block: 'center' });
        await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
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
        restoredRows: rows.length,
        searchValue: doc.getElementById('enc-search-input')?.value || null,
        ranks: positions, tailJobId: rows.at(-1)?.dataset.jobId
      };
    })()
  `);
  const allRanksVisible = ranks.ranks.every(item => item.rowVisible);
  const scrollSignatures = ranks.ranks.map(item => JSON.stringify([item.windowScrollY, item.scrollParents]));
  const scrolledAcrossRanks = new Set(scrollSignatures).size === ranks.ranks.length;
  if (ranks.restoredRows !== expectedCount || ranks.tailJobId !== sentinelId || ranks.searchValue !== null || !allRanksVisible || !scrolledAcrossRanks) {
    throw new Error(`Filter clear/rank scroll validation failed: ${JSON.stringify(ranks)}`);
  }
  report.rankScroll = ranks;

  // Validate Chromium's native text find on the actual app iframe document.
  const nativeFind = await evaluate(`
    (() => {
      const frame = window.__stressHarness.frame.contentWindow;
      const doc = frame.document;
      const query = ${JSON.stringify(sentinel)};
      return {
        found: frame.find(query),
        searchValue: doc.getElementById('enc-search-input')?.value || null,
        bodyHasSentinel: doc.body.innerText.includes(query)
      };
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
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      const beforeRows = [...doc.querySelectorAll('#queue-rows tbody tr.tc-row')];
      const target = beforeRows.find(row => row.dataset.jobId === 'stress-000038');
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
      const afterRows = [...doc.querySelectorAll('#queue-rows tbody tr.tc-row')];
      const sameRowNodes = beforeRows.length === afterRows.length &&
        beforeRows.every((row, index) => row === afterRows[index]);
      const afterStatus = target?.querySelector('[data-status-cell]')?.innerHTML;
      return {
        rowCountBefore: beforeRows.length, rowCountAfter: afterRows.length,
        sameRowNodes, progressDomChanged: beforeStatus !== afterStatus,
        childMutations, statusMutations, metrics: harness.metrics()
      };
    })()
  `);
  if (!churn.sameRowNodes || !churn.progressDomChanged || churn.rowCountAfter !== expectedCount) {
    throw new Error(`Progress churn validation failed: ${JSON.stringify(churn)}`);
  }
  report.progressChurn = churn;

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
  if (browserExceptions.length > 0 && err instanceof Error && !err.message.includes('Browser exceptions (')) {
    err.message = formatErrorWithBrowserExceptions(err.message);
  }
  throw err;
} finally {
  clearInterval(rssTimer);
  clearTimeout(deadlineTimer);
  try { socket?.close(); } catch {}
  stopBrowser('SIGTERM');
  await delay(250);
  stopBrowser('SIGKILL');
  await rm(profile, { recursive: true, force: true });
}
