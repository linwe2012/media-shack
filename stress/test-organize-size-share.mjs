// Production Svelte renderer, deterministic app bridge; no read of real media.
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
  .replace("input_bytes: base + (i < remainder ? 1 : 0),", "input_bytes: i === 0 ? 400 : i === 1 ? 200 : 100,")
  .replace("total_input_bytes: list.reduce", "total_bytes: list.reduce")
  .replace('    if (command === "get_snapshot") return snapshot;', `
    if (command === "tab_get_organize_overview") return {job_tags: {}, available_tags: [], ocr_detections: [], face_groups: [], hash_cache: {}};
    if (command === "get_snapshot") return structuredClone(snapshot);
  `);
const browser = await chromium.launch({ executablePath, headless: true });
try {
  for (const viewport of [{ width: 1280, height: 760 }, { width: 860, height: 560 }]) {
    const page = await browser.newPage({ viewport, reducedMotion: "reduce" });
    page.setDefaultTimeout(7000);
    const errors = [];
    page.on("pageerror", e => errors.push(String(e)));
    await page.route("**/*", route => {
      const url = new URL(route.request().url());
      if (url.host !== "media-shack.test") return route.abort();
      if (url.pathname === "/ui/index.html") return route.fulfill({ contentType: "text/html", body: html });
      if (url.pathname === "/stress/mock-tauri.js") return route.fulfill({ contentType: "text/javascript", body: mock });
      const file = url.pathname.replace(/^\/ui\//, "").replace(/^\/+/, "");
      return /^[\w/-]+\.(?:js|css|woff2?|ico|svg|png)$/.test(file)
        ? route.fulfill({ path: root + "/" + file }) : route.abort();
    });
    const url = "https://media-shack.test/ui/index.html?stress=1&size=smoke&paged=1";
    await page.goto(url);
    const enterOrganize = async () => {
      const button = page.locator('[data-tab-mode="organize"]');
      if ((await button.getAttribute("aria-selected")) !== "true") await button.click();
    };
    await enterOrganize();
    const a = page.locator('[data-org-job-card="stress-000001"]:visible');
    const b = page.locator('[data-org-job-card="stress-000002"]:visible');
    const width = async r => parseFloat(await r.locator(".org-size-fill").evaluate(el => el.style.width));
    await a.waitFor();
    assert.equal(await width(a), 100);
    assert.equal(await width(b), 50);
    await page.getByRole("button", { name: "Share of total size", exact: true }).focus();
    await page.keyboard.press("Enter");
    // The bottom half of the result is absent from the first 500-row page.
    const expected = 400 / 100_400 * 100;
    await a.getByText("0.4%", { exact: true }).waitFor();
    assert(Math.abs(await width(a) - expected) < 1e-5);
    assert.equal(await page.evaluate(() => localStorage.getItem("ms_org_size_scale")), "share_of_total");
    await a.locator('input[type="checkbox"]').check();
    assert(Math.abs(await width(a) - expected) < 1e-5, "selected rows are not the scale");
    await page.locator('[data-tab-qid="queue-shared"] [role=tab]').click();
    await enterOrganize();
    const shared = page.locator('[data-org-job-card="shared-001"]:visible');
    await shared.getByText("13.8%", { exact: true }).waitFor();
    assert(Math.abs(await width(shared) - 400 / 2900 * 100) < 1e-4,
      "the same source referenced in another tab has that tab's own denominator");
    await page.locator('[data-tab-qid="queue-main"] [role=tab]').click();
    await a.getByText("0.4%", { exact: true }).waitFor();
    assert(Math.abs(await width(a) - expected) < 1e-5);
    await page.reload();
    await enterOrganize();
    await a.waitFor();
    assert(Math.abs(await width(a) - expected) < 1e-5, "first usable render after reopen should keep the selected scale");
    await page.getByRole("button", { name: "Relative to largest", exact: true }).click();
    assert.equal(await width(a), 100);
    assert.equal(await width(b), 50);
    assert.deepEqual(errors, []);
    console.log("Largest whole-result scaling, default, keyboard, selection and reopen passed", viewport);
    await page.close();
  }
} finally { await browser.close(); }
