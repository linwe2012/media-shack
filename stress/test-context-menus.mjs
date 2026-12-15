// Production Svelte with synthetic IPC only. Run npm run build first.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { readFile } from "node:fs/promises";
const require = createRequire(import.meta.url);
const { chromium } = require("playwright-core");
const executablePath = process.env.CHROME_PATH ?? await require("@sparticuz/chromium").default.executablePath();
const root = process.env.TEST_DIST ?? "ui/dist";
const html = (await readFile(root + "/index.html", "utf8"))
  .replace('<script type="module"', '<script src="/stress/mock-tauri.js"></script><script type="module"');
const mock = (await readFile("stress/mock-tauri.js", "utf8"))
  .replace("smoke: 1000", "smoke: 40")
  .replace("named_presets: [],", `named_presets: Array.from({length: 24}, (_, i) => ({
    id: 'context-' + i, name: 'Context menu preset ' + (i + 1), kind: 'builtin', recipe: {...recipe, crf: 33},
  })),`)
  .replaceAll("jobs[N - 1].", "jobs[0].");
const baseline = process.env.TEST_BASELINE === "1";
const browser = await chromium.launch({ executablePath, headless: true });
const errors = [];
const frame = (page) => page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
const clipped = async (menu) => menu.evaluate((node) => ({
  top: node.getBoundingClientRect().top, bottom: node.getBoundingClientRect().bottom,
  left: node.getBoundingClientRect().left, right: node.getBoundingClientRect().right,
  height: node.clientHeight, content: node.scrollHeight, scroll: node.scrollTop,
  windowW: innerWidth, windowH: innerHeight, owner: node.parentElement === document.body,
}));
function inside(rect) {
  assert(rect.top >= 0 && rect.bottom <= rect.windowH + 1 && rect.left >= 0 && rect.right <= rect.windowW + 1, JSON.stringify(rect));
  assert(rect.owner, "unclipped overlay should be above table-scroll ancestors");
}
const scrollOwners = (row) => row.evaluate(node => {
  const out = [];
  while (node) {
    if (node.scrollHeight > node.clientHeight && /auto|scroll/.test(getComputedStyle(node).overflowY)) out.push(node.scrollTop);
    node = node.parentElement;
  }
  return out;
});
try {
  for (const viewport of [{ width: 1320, height: 760 }, { width: 820, height: 430 }]) {
    const page = await browser.newPage({ viewport, permissions: ["clipboard-read", "clipboard-write"] });
    page.setDefaultTimeout(5000);
    page.on("pageerror", error => errors.push(String(error)));
    await page.route("**/*", route => {
      const url = new URL(route.request().url());
      if (url.host !== "media-shack.test") return route.abort();
      if (url.pathname === "/ui/index.html") return route.fulfill({ contentType: "text/html", body: html });
      if (url.pathname === "/stress/mock-tauri.js") return route.fulfill({ contentType: "text/javascript", body: mock });
      const file = url.pathname.replace(/^\/ui\//, "").replace(/^\/+/, "");
      return /^[\w/-]+\.(?:js|css|woff2?|ico|svg|png)$/.test(file)
        ? route.fulfill({ path: root + "/" + file }) : route.abort();
    });
    await page.goto("https://media-shack.test/ui/index.html?stress=1&size=smoke&replace=1");
    const video = page.locator('#queue-rows tr[data-job-id="stress-000002"]:visible');
    await video.waitFor();
    const checkbox = video.locator(".job-chk");
    await checkbox.focus();
    const menu = page.locator(".ms-ctx-menu");
    if (!baseline) {
      await checkbox.press("Shift+F10");
      await menu.waitFor();
      inside(await clipped(menu));
      assert.equal(await menu.locator(".ms-context-quick").count(), 1);
      assert.equal(await menu.getByRole("menuitem", { name: "Copy File Name", exact: true }).count(), 1);
      await page.keyboard.press("Escape");
      assert(await checkbox.evaluate(el => document.activeElement === el));
      await menu.waitFor({ state: "hidden" });
    }
    await page.locator("#btn-strip-queue:visible").first().click();
    const row = page.locator('#qp-table-wrap tr[data-job-id="stress-000001"]:visible');
    await row.scrollIntoViewIfNeeded();
    await frame(page);
    const label = row.locator("td:visible").nth(2);
    await label.scrollIntoViewIfNeeded();
    await frame(page);
    const anchor = await label.boundingBox();
    await page.mouse.click(Math.min(viewport.width - 12, anchor.x + 12), Math.min(viewport.height - 8, anchor.y + anchor.height - 5), { button: "right" });
    await menu.waitFor();
    const initial = await clipped(menu);
    assert(initial.content > initial.height || baseline, "fixture must create an overflowing full queue menu");
    if (baseline) {
      assert(initial.bottom > viewport.height, JSON.stringify(initial));
      console.log("Baseline queue context clipped", viewport, initial);
      await page.close();
      continue;
    }
    inside(initial);
    const before = await scrollOwners(row);
    const b = await menu.boundingBox();
    await page.mouse.move(b.x + b.width / 2, b.y + b.height / 2);
    await page.mouse.wheel(0, 388);
    await page.waitForFunction(() => document.querySelector(".ms-ctx-menu")?.scrollTop > 0);
    const wheel = await clipped(menu);
    assert.deepEqual(await scrollOwners(row), before, "mouse wheel escaped the menu");
    await page.keyboard.press("End");
    const destructive = menu.locator("button[role=menuitem]:not(:disabled)").last();
    const last = await destructive.evaluate(el => ({ visible: el.getBoundingClientRect().bottom <= el.closest(".ms-ctx-menu").getBoundingClientRect().bottom, focussed: document.activeElement === el }));
    assert.deepEqual(last, { visible: true, focussed: true });
    await page.keyboard.press("Escape");
    await menu.waitFor({ state: "hidden" });
    assert(await row.evaluate(el => document.activeElement === el));
    await row.press("Shift+F10");
    const first = menu.locator(".ms-context-quick [role=menuitem]").first();
    await first.waitFor();
    await page.keyboard.press("Home");
    const show = await first.getAttribute("aria-label");
    assert.match(show, /(?:Show|Reveal).*(?:Output|Finder|Explorer)|(?:Show|Reveal)/i);
    assert.equal(await menu.getByRole("menuitem", { name: show, exact: true }).count(), 1);
    await page.keyboard.press("Enter");
    await menu.waitFor({ state: "hidden" });
    assert.equal(await page.evaluate(() => window.__stressHarness.commandCalls.filter(c => c.command === "reveal_output").length), 1);

    await row.press("Shift+F10");
    await menu.getByRole("menuitem", { name: "Delete Output Permanently & Remove…", exact: true }).click();
    await page.getByRole("button", { name: "Cancel", exact: true }).click();
    assert.equal(await page.evaluate(() => window.__stressHarness.commandCalls.filter(c => c.command === "dequeue_jobs").length), 0);
    console.log("Viewport, independent wheel, keyboard, exact action and Cancel", viewport, initial, wheel.scroll);
    await page.close();
  }
  assert.deepEqual(errors, []);
} finally {
  await browser.close();
}
