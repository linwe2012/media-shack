// Production Svelte with synthetic IPC from stress/server.py, after npm run build.
// NODE_PATH=/path/to/node_modules STRESS_PORT=4173 node stress/test-recipe-help.mjs
import assert from "node:assert/strict";
import { createRequire } from "node:module";
const require = createRequire(import.meta.url);
const { chromium } = require("playwright-core");
const executablePath = process.env.CHROME_PATH ?? await require("@sparticuz/chromium").default.executablePath();
const browser = await chromium.launch({ executablePath, headless: true });
const errors = [];
try {
  for (const [viewport, colorScheme] of [
    [{ width: 1320, height: 760 }, "dark"],
    [{ width: 820, height: 430 }, "light"],
    [{ width: 560, height: 350 }, "dark"],
  ]) {
    const page = await browser.newPage({ viewport: { width: 1320, height: 760 }, colorScheme });
    page.setDefaultTimeout(6000);
    page.on("pageerror", error => errors.push(String(error)));
    await page.goto("http://127.0.0.1:" + (process.env.STRESS_PORT ?? 4173) + "/ui/index.html?stress=1&size=smoke&replace=1");
    await page.locator("#btn-strip-queue:visible").first().click();
    const row = page.locator('#qp-table-wrap tr[data-job-id="stress-000001"]:visible');
    const recipe = row.locator(".qp-recipe-btn");
    await recipe.click();
    const modal = page.getByRole("dialog", { name: "Edit Job Recipe & Destination" });
    await modal.waitFor();
    await page.setViewportSize(viewport);
    const destination = modal.locator("#jrm-destination-path");
    await destination.fill("/synthetic/unsaved-draft.mkv");
    const choice = modal.getByRole("button", { name: "What does Pre-Encode Video Denoise do?", exact: true });
    const table = modal.getByRole("table", { name: "Compare pre-encode denoise options" });
    await choice.focus();
    await page.keyboard.press("Enter");
    await table.waitFor();
    assert.equal(await choice.getAttribute("aria-expanded"), "true");
    assert.deepEqual(await table.locator("tbody th").allTextContents(), ["Off (default)", "Temporal", "Chroma Speckles", "General"]);
    const bounds = await table.evaluate((table) => {
      const pane = table.closest(".modal-box"), body = pane.querySelector(".modal-body");
      const t = table.getBoundingClientRect(), p = pane.getBoundingClientRect();
      const owners = [...pane.querySelectorAll("*")].filter(el => /auto|scroll/.test(getComputedStyle(el).overflowY)
        && el.scrollHeight > el.clientHeight + 1);
      return { horizontalFit: t.left >= p.left && t.right <= p.right, fitsWindow: p.top >= 0 && p.bottom <= innerHeight + 1,
        owners: owners.length, usesBody: owners[0] === body, height: Math.round(t.height) };
    });
    assert(bounds.horizontalFit && bounds.fitsWindow && bounds.usesBody && bounds.owners === 1, JSON.stringify(bounds));
    assert.equal(await destination.inputValue(), "/synthetic/unsaved-draft.mkv");
    const footer = modal.getByRole("button", { name: "Cancel", exact: true });
    assert(await footer.evaluate(el => el.getBoundingClientRect().bottom <= innerHeight));
    await footer.focus();
    await page.keyboard.press("Escape");
    await table.waitFor({ state: "hidden" });
    assert.equal(await choice.getAttribute("aria-expanded"), "false");
    assert(await choice.evaluate(el => document.activeElement === el));
    assert.equal(await destination.inputValue(), "/synthetic/unsaved-draft.mkv");
    await page.keyboard.press("Escape");
    await modal.waitFor({ state: "hidden" });
    const writes = await page.evaluate(() => window.__stressHarness.commandCalls.filter(c => /update_job|requeue|dequeue_jobs/.test(c.command)));
    assert.deepEqual(writes, []);
    console.log("Queue Edit help, bounded table, two-stage Escape, untouched draft", viewport, colorScheme, bounds);
    await page.close();
  }
  assert.deepEqual(errors, []);
} finally {
  await browser.close();
}
