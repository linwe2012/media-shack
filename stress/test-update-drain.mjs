// The actual titlebar and Settings controls with in-memory updater IPC.
// The shared Rust tests exercise the scheduler and persisted restart intent.
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { readFile } from 'node:fs/promises';
const require = createRequire(import.meta.url);
const { chromium } = require('playwright-core');
const root = process.env.TEST_DIST ?? 'ui/dist';
const html = (await readFile(root + '/index.html', 'utf8'))
  .replace('<script type="module"', '<script src="/stress/mock-tauri.js"></script><script type="module"');
const mock = (await readFile('stress/mock-tauri.js', 'utf8')).replace('smoke: 1000', 'smoke: 3')
  .replace('    if (command === "get_snapshot") return snapshot;', `
    if (command === "check_for_updates") return {
      update_available: true, current_version: "0.6.12", latest_version: "0.6.13",
      tag_name: "v0.6.13", asset_name: "synthetic.dmg",
      asset_url: "https://github.com/linwe2012/media-shack/releases/download/v0.6.13/synthetic.dmg",
      release_notes: "", release_name: "Synthetic", asset_size: 100, platform_label: "fixture"
    };
    if (command === "download_and_install_update") return new Promise((_, reject) => {
      window.failInstall = reject;
      setTimeout(() => fire("update_download_progress", { status: "waiting_for_queue", percent: null, downloaded_bytes: 0, total_bytes: null }), 10);
    });
    if (command === "cancel_update_wait") {
      window.failInstall("Update canceled. The queue can continue.");
      return null;
    }
    if (command === "get_snapshot") return snapshot;
  `);
const browser = await chromium.launch({ executablePath: process.env.CHROME_PATH, headless: true });
try {
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  const errors = [];
  page.on('pageerror', (error) => errors.push(String(error)));
  await page.route('**/*', route => {
    const url = new URL(route.request().url());
    if (url.hostname !== 'media-shack.test') return route.abort();
    if (url.pathname === '/ui/index.html') return route.fulfill({ contentType: 'text/html', body: html });
    if (url.pathname === '/stress/mock-tauri.js') return route.fulfill({ contentType: 'text/javascript', body: mock });
    const file = url.pathname.replace(/^\/ui\//, '');
    return /^[\w/-]+\.(?:js|css|woff2?|ico|svg|png)$/.test(file)
      ? route.fulfill({ path: root + '/' + file }) : route.abort();
  });
  await page.goto('https://media-shack.test/ui/index.html?stress=1&size=smoke');
  await page.locator('#btn-open-settings-tab:visible').first().click();
  const pill = page.locator('#btn-update-pill');
  const install = page.getByRole('button', { name: 'Update & Restart', exact: true });
  await pill.click();
  await page.getByRole('button', { name: 'Cancel Update', exact: true }).waitFor();
  assert.match(await pill.getAttribute('aria-label'), /wait.*running jobs/i);
  await pill.click();
  await install.waitFor();
  await install.click();
  const cancel = page.getByRole('button', { name: 'Cancel Update', exact: true });
  await cancel.click();
  await install.waitFor();
  await install.click();
  await cancel.waitFor();
  await page.evaluate(() => window.failInstall('Synthetic installer failure'));
  await page.getByRole('alert').filter({ hasText: 'Synthetic installer failure' }).waitFor();
  const calls = await page.evaluate(() => window.__stressHarness.commandCalls);
  const updates = calls.filter((x) => x.command === 'download_and_install_update');
  assert.equal(updates.length, 3);
  assert(updates.every((x) => x.args.waitForRunningJobs === true && !x.args.forceQuitActive));
  assert.equal(calls.filter((x) => x.command === 'cancel_update_wait').length, 2);
  assert.equal(calls.filter((x) => /^(stop|cancel).*queue/.test(x.command)).length, 0);
  assert.deepEqual(errors, []);
  console.log('PASS: titlebar and Settings drain, cancel, retry and installer failure');
} finally {
  await browser.close();
}
