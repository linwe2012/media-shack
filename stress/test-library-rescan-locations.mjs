// Mount the production frontend with a synthetic catalog and the real Rescan root control.
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { readFile } from 'node:fs/promises';

const require = createRequire(import.meta.url);
const { chromium } = require('playwright-core');
const executablePath = process.env.CHROME_PATH ?? await require('@sparticuz/chromium').default.executablePath();
const dist = process.env.TEST_DIST ?? 'ui/dist';
const html = (await readFile(dist + '/index.html', 'utf8'))
  .replace('<script type="module"', '<script src="/stress/mock-tauri.js"></script><script type="module"');
const fixture = (await readFile('stress/mock-tauri.js', 'utf8'))
  .replace('file_key: job.id,', 'file_key: window.testAliases ? "stress-000001" : job.id, location_id: job.id,')
  .replace('    if (command === "catalog_query") {', `
    if (command === "duplicates_list_groups") return [];
    if (command === "catalog_scan_root") {
      setTimeout(() => {
        window.retired = window.victim;
        fire("catalog_changed", {
          retired_location_ids: [window.victim],
          retired_file_keys: window.testAliases ? [] : [window.victim],
        });
      }, 60);
      return { id: "synthetic-scan" };
    }
    if (command === "catalog_query") {`)
  .replace('j.source_path.toLowerCase().includes(query),',
    'j.source_path.toLowerCase().includes(query) && j.id !== window.retired,');
const browser = await chromium.launch({ executablePath, headless: true });
try {
  for (const width of (process.env.TEST_VIEWPORT ? [Number(process.env.TEST_VIEWPORT)] : [1320, 860])) {
    for (const scenario of (process.env.TEST_SCENARIO ? [process.env.TEST_SCENARIO] : ['empty last page', 'retired shift anchor', 'hard links'])) {
      const aliases = scenario === 'hard links';
      const paged = scenario === 'empty last page';
      const page = await browser.newPage({ viewport: { width, height: 740 } });
      const errors = [];
      page.on('pageerror', (err) => errors.push(String(err)));
      page.setDefaultTimeout(6500);
      await page.addInitScript((value) => { window.testAliases = value; }, aliases);
      const mock = fixture.replace('smoke: 1000', 'smoke: ' + (paged ? 201 : 2));
      await page.route('**/*', (route) => {
        const url = new URL(route.request().url());
        if (url.hostname !== 'media-shack.test') return route.abort();
        if (url.pathname === '/ui/index.html') return route.fulfill({ contentType: 'text/html', body: html });
        if (url.pathname === '/stress/mock-tauri.js') return route.fulfill({ contentType: 'text/javascript', body: mock });
        const file = url.pathname.replace(/^\/ui\//, '');
        return /^[\w/-]+\.(?:js|css|woff2?|ico|svg|png)$/.test(file)
          ? route.fulfill({ path: dist + '/' + file }) : route.abort();
      });
      await page.goto('https://media-shack.test/ui/index.html?stress=1&size=smoke');
      await page.locator('[data-tab-mode="organize"]').click();
      await page.locator('[data-org-side="library"]').click();
      const rows = page.locator('#lib-table tbody tr');
      const checks = page.locator('#lib-table tbody input[type=checkbox]');
      const pill = page.locator('#lbl-lib-selected');
      const search = page.locator('#inp-lib-search');
      const next = page.locator('#btn-lib-next');
      await checks.first().waitFor();
      if (paged) {
        await search.fill('mock/media');
        await page.waitForFunction(() => window.__stressHarness.commandCalls
          .some((call) => call.command === 'catalog_query' && call.args.filter.search_text === 'mock/media'));
        await next.press('Enter');
        await page.waitForFunction(() => document.querySelectorAll('#lib-table tbody input[type=checkbox]').length === 1);
      }
      if (aliases) {
        assert.equal(await checks.count(), 2);
        await checks.first().click();
        assert(await checks.first().isChecked());
        assert(!(await checks.last().isChecked()), 'checking one alias must not check the other');
        const lastName = (await checks.last().getAttribute('aria-label')).replace(/^Select /, '');
        await checks.last().click();
        assert.equal(await pill.textContent(), '2 selected');
        await page.locator('#lib-inspector').getByText(lastName, { exact: true }).first().waitFor();
      } else {
        await rows.last().click({ position: { x: 20, y: 10 } });
      }
      await page.evaluate((id) => { window.victim = id; }, paged ? 'stress-000201' : 'stress-000002');
      await page.locator('[title="Rescan root"]').click();
      const wanted = paged ? 200 : 1;
      await page.waitForFunction((count) => window.retired
        && document.querySelectorAll('#lib-table tbody input[type=checkbox]').length === count, wanted);
      if (paged) {
        assert.equal(await search.inputValue(), 'mock/media');
        assert.equal(await pill.textContent(), '0 selected');
      } else if (aliases) {
        assert(await checks.first().isChecked());
        assert.equal(await pill.textContent(), '1 selected');
      } else {
        await rows.first().click({ position: { x: 20, y: 10 }, modifiers: ['Shift'] });
        assert.equal(await pill.textContent(), '1 selected');
      }
      assert.deepEqual(errors, []);
      console.log('PASS', width, scenario);
      await page.close();
    }
  }
} finally {
  await browser.close();
}
