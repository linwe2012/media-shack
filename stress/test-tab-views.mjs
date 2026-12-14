// Production Svelte UI + synthetic in-memory IPC. Run stress/server.py first.
// NODE_PATH=/path/to/node_modules CHROME_PATH=/path/to/chrome node stress/test-tab-views.mjs
import { createRequire } from "node:module";
import assert from "node:assert/strict";
const { chromium } = createRequire(import.meta.url)("playwright-core");
const browser = await chromium.launch({ executablePath: process.env.CHROME_PATH, headless: true });
const page = await browser.newPage({ viewport: { width: 1320, height: 780 } });
page.setDefaultTimeout(8000);
const errors = [];
page.on("pageerror", (error) => errors.push(String(error)));
const first = (selector) => page.locator(selector).first();
const tabSelector = (id) => '[data-tab-qid="queue-' + id + '"] .tab-select-btn';
const selected = (id) => '.tab-item.active[data-tab-qid="queue-' + id + '"]';
const tab = async (id) => {
  await first(tabSelector(id)).click();
  await first(selected(id)).waitFor();
};
const search = first("#enc-search-input");
const queueRow = (prefix) => first('#qp-table-wrap [data-job-id^="' + prefix + '-"]:visible');
const queueCheck = (prefix) => queueRow(prefix).locator(".qp-row-chk").first();
const videosRow = (prefix) => first('#queue-rows [data-job-id^="' + prefix + '-"]:visible');
const route = "http://127.0.0.1:" + (process.env.STRESS_PORT ?? 4494) + "/ui/index.html?stress=1&size=smoke&review=1&replace=1";
await page.route("**/stress/mock-tauri.js", async (intercept) => {
  const response = await intercept.fetch();
  const call = `
    const audit = window.tabAudit ??= { delay: 0, writes: [], activeWrites: 0, maxWrites: 0 };
    if (command === "edit_analyze_merge") {
      // Generic mock acknowledgments are not MergePreflightReport objects.
      // These paths are synthetic and must never be passed to a disk writer.
      return { clips: [], all_compatible: false, all_mpeg_ts: false,
        recommended_mode: "auto", recommended_container: "mkv", suggested_output_path: "",
        total_duration_secs: 0, total_bytes: 0, warnings: [],
        blocking_errors: ["Synthetic preview: source clips are not mounted."] };
    }
    if (command === "get_snapshot") {
      const result = structuredClone(snapshot);
      result.jobs = jobs.filter((j) => j.queue_id === result.active_queue_id);
      result.tab_job_summaries = Object.fromEntries(queues.map(q => [q.id, buildTabSummary(q.id, jobs.filter(j => j.queue_id === q.id))]));
      result.ui_filters = { tabs: JSON.parse(sessionStorage.getItem("auditFilters") || "{}") };

      if (new URLSearchParams(location.search).has("galleryAudit")) {
        result.queues[1].name = "Shared source sample with a very long queue name and details";
        result.jobs = structuredClone(jobs);
        for (const job of result.jobs.slice(0, 25)) {
          job.status = "completed";
          job.completed_at = 1700001000;
          job.output_bytes = 3333;
          job.full_decode_verified = true;
        }
        result.ui_filters = { tabs: {} };
      }
      if (audit.delay) await new Promise(resolve => setTimeout(resolve, audit.delay));
      return result;
    }
    if (command === "save_ui_filters" && args.section === "tabs") {
      ++audit.activeWrites;
      audit.maxWrites = Math.max(audit.maxWrites, audit.activeWrites);
      if (!audit.writes.length) await new Promise(resolve => setTimeout(resolve, 640));
      audit.writes.push(args.value);
      sessionStorage.setItem("auditFilters", JSON.stringify(args.value));
      --audit.activeWrites;
      return null;
    }
  `;
  const body = (await response.text())
    .replace('  const jobs = [];', '  queues.push(makeQueue("queue-empty", queues[0].name, 2));\n  const jobs = [];')
    .replace("smoke: 1000", page.url().includes("allQueued=1") ? "smoke: 1000" : "smoke: 180")
    .replace('    if (command === "get_snapshot") return snapshot;', call);
  assert(body.includes("tabAudit"));
  await intercept.fulfill({ response, body });
});

async function expectVideos(id, query, scope, gallery) {
  await videosRow(id).waitFor();
  assert.equal(await search.inputValue(), query);
  assert.equal(await first("[data-search-mode].active").getAttribute("data-search-mode"), scope);
  assert.equal(await first("#btn-enc-view-gallery").getAttribute("aria-pressed"), String(gallery));
}
try {
  await page.goto(route);
  await videosRow("stress").waitFor();
  await search.fill("clip-0000");
  await first('[data-search-mode="path"]').click();
  await first("#btn-enc-view-gallery").click();
  await expectVideos("stress", "clip-0000", "path", true);
  await page.waitForFunction(() => window.tabAudit.activeWrites === 1);
  await tab("shared");
  await expectVideos("shared", "", "name", false);
  await search.fill("clip");
  await first('[data-search-mode="regex"]').click();
  await tab("main");
  await expectVideos("stress", "clip-0000", "path", true);
  await tab("shared");
  await expectVideos("shared", "clip", "regex", false);
  await tab("empty");
  assert.equal(await search.inputValue(), "");
  await tab("main");
  await expectVideos("stress", "clip-0000", "path", true);
  await page.waitForFunction(() => window.tabAudit.writes.at(-1)?.["queue-shared"]?.filters.search === "clip");
  assert.equal(await page.evaluate(() => window.tabAudit.maxWrites), 1);
  console.log("PASS: delayed saves, focused search, scope, empty tab, List/Gallery and same-source rows");
  await first("#btn-strip-queue").click();
  await queueRow("stress").waitFor();
  await first("#qp-group-source-btn").click();
  await queueCheck("stress").check();
  await tab("shared");
  await videosRow("shared").waitFor();
  await first("#btn-strip-queue").click();
  await queueRow("shared").waitFor();
  assert.equal(await queueCheck("shared").isChecked(), false);
  assert.equal(await first("#qp-group-source-btn").getAttribute("aria-pressed"), "false");
  await page.locator(".qp-filter-tab").filter({ hasText: "Done" }).click();
  await tab("main");
  await queueRow("stress").waitFor();
  assert.equal(await queueCheck("stress").isChecked(), true);
  assert.equal(await first("#qp-group-source-btn").getAttribute("aria-pressed"), "true");
  assert.match(await first(".qp-filter-tab.active").innerText(), /All/);
  await tab("shared");
  await page.waitForFunction(() => document.querySelector(".qp-filter-tab.active")?.textContent.includes("Done"));
  console.log("PASS: independent Queue/Video subviews, queue selection, status filter and grouping");
  await page.evaluate(() => { window.tabAudit.delay = 280; });
  await tab("main");
  await tab("shared");
  await tab("main");
  await queueRow("stress").waitFor();
  assert.equal(await queueCheck("stress").isChecked(), true);
  assert.equal(await page.locator('#qp-table-wrap [data-job-id^="shared-"]:visible').count(), 0);
  await page.evaluate(() => { window.tabAudit.delay = 0; });
  await first('[data-tab-qid="queue-empty"] .tab-close').click();
  await first(tabSelector("empty")).waitFor({ state: "detached" });
  await first("#btn-new-queue").click();
  await first(selected("3")).waitFor();
  assert.equal(await search.inputValue(), "");
  await tab("main");
  await queueRow("stress").waitFor();
  assert.equal(await queueCheck("stress").isChecked(), true);
  await page.reload();
  await expectVideos("stress", "clip-0000", "path", true);
  await tab("shared");
  await expectVideos("shared", "clip", "regex", false);
  console.log("PASS: delayed rapid A→B→A, close/new and persisted search/display on reload");
  await page.goto(route + "&allQueued=1&paged=1");
  await first("#btn-strip-queue").click();
  await first("#qp-page-next").click();
  const onSecond = await queueRow("stress").getAttribute("data-job-id");
  assert.equal(onSecond, "stress-000501");
  await tab("shared");
  await first("#btn-strip-queue").click();
  await page.waitForFunction(() => document.querySelector(".qp-filter-tab.active")?.textContent.includes("Done"));
  await page.locator(".qp-filter-tab").filter({ hasText: /^All/ }).click();
  await queueRow("shared").waitFor();
  await tab("main");
  assert.equal(await queueRow("stress").getAttribute("data-job-id"), onSecond);
  console.log("PASS: 1,000 queued rows, 500 per page; returning to page two");
  // A new page load keeps each resource's saved preferences but drops the
  // transient selection, queue subview, and earlier fixture notifications.
  await page.goto(route + "&workspaces=1");
  for (const mode of ["explore", "playground", "edit", "organize", "repair", "encode"]) {
    const button = '[data-tab-mode="' + mode + '"]';
    await first(button).click();
    await first(button + '[aria-selected="true"]').waitFor();
    if (mode === "edit") {
      await page.getByText("Synthetic preview: source clips are not mounted.").first().waitFor();
      assert(await page.getByRole("button", { name: /^Merge [0-9]+ Clips/ }).first().isDisabled());
    }
    assert.equal(await page.locator(".toast:visible").count(), 0, mode);
  }
  await first("#btn-status-bg-tasks").click();
  const tasks = first('[aria-label="Background tasks manager"]');
  await tasks.waitFor();
  await tasks.press("Escape");
  await first("#btn-status-messages").click();
  await page.getByText(/No messages yet/).first().waitFor();
  await first('[aria-label="Close Message Center"]').click();
  await first("#btn-open-settings-tab").click();
  await first('[aria-label="Close Settings tab"]').waitFor();
  console.log("PASS: all six modes, blocked Edit preflight, Tasks, quiet Message Center and Settings");

  // A 1400px window with an open setup sidebar produces *narrower* cards
  // than a single-column 820px window. Exercise completed-row actions on both.
  await page.setViewportSize({ width: 1400, height: 800 });
  await page.goto(route + "&galleryAudit=1");
  await first('#btn-enc-view-gallery').click();
  const card = first('.tc-gallery-card[data-job-id="stress-000001"]');
  const actions = card.locator('.tc-gallery-actions');
  const menu = actions.locator('[role=menu]');
  const more = actions.locator('.qp-row-menu-trigger');
  const badge = card.locator('.tc-gallery-sub > .badge');
  await badge.waitFor();
  assert.match(await badge.getAttribute("title"), /^Shared source sample/);
  let seenNarrow = false;
  for (const width of [1400, 820, 1040, 1400]) {
    await page.setViewportSize({ width, height: 800 });
    await page.waitForFunction(() => {
      const track = document.querySelector('.tc-gallery-actions');
      return track?.querySelector('button[title^="Replace"]') && track.clientWidth > 140;
    });
    await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
    const bounds = await card.evaluate((article) => {
      const bar = article.querySelector('.tc-gallery-actions');
      const rect = bar.getBoundingClientRect();
      const info = article.querySelector('.tc-gallery-sub');
      const problems = [...bar.querySelectorAll('button')].filter(b => {
        const r = b.getBoundingClientRect();
        return r.left < rect.left - 1 || r.right > rect.right + 1 ||
          r.width < 24 || r.height < 24 || !b.contains(document.elementFromPoint(r.x+r.width/2, r.y+r.height/2));
      }).map(b => b.title);
      return { width: rect.width, problems, overflow: info.scrollWidth - info.clientWidth };
    });
    assert.deepEqual(bounds.problems, [], JSON.stringify(bounds));
    assert.equal(bounds.overflow, 0);
    seenNarrow ||= bounds.width < 240;
    await more.focus();
    await page.keyboard.press('Enter');
    await menu.waitFor();
    assert(await menu.evaluate(m => m.contains(document.activeElement)));
    const all = (await actions.locator('button').allTextContents()).map(t => t.trim());
    for (const label of ['Delta','Show','Replace']) {
      assert.equal(all.filter(t => t === label).length, 1, JSON.stringify(all));
    }
    assert(await menu.evaluate(m => [...m.querySelectorAll('button')].every(b => {
      const r = b.getBoundingClientRect();
      return b.contains(document.elementFromPoint(r.x+r.width/2, r.y+r.height/2));
    })), "menu item occluded");
    await page.keyboard.press('End');
    await page.keyboard.press('Escape');
    assert(await more.evaluate(trigger => document.activeElement === trigger));
  }
  assert(seenNarrow);
  console.log("PASS: completed Gallery cards, long shared badges, keyboard menu and action hit-testing across resizes");
  assert.deepEqual(errors, []);
} finally {
  await browser.close();
}
