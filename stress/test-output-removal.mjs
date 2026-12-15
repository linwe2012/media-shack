// Production Tauri shell with synthetic IPC. No access to media or OS dialogs.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { readFile } from "node:fs/promises";

const require = createRequire(import.meta.url);
const { chromium } = require("playwright-core");
const chromiumPath = process.env.CHROME_PATH ?? await require("@sparticuz/chromium").default.executablePath();
const browser = await chromium.launch({ executablePath: chromiumPath, headless: true });
const errors = [];
const html = (await readFile("ui/dist/index.html", "utf8"))
  .replace('<script type="module"', '<script src="/stress/mock-tauri.js"></script><script type="module"');
const mock = (await readFile("stress/mock-tauri.js", "utf8"))
  .replace("smoke: 1000", "smoke: 40")
  .replace('if (replaceFixture && N > 0)', `
    if (N > 1) {
      Object.assign(jobs[1], {
        status: "needs_attention",
        error_stage: "publishing",
        error_message: "Synthetic publish fixture",
        staged_path: "/mock/synthetic/staged.mkv",
        staged_bytes: 1048576,
      });
    }
    if (replaceFixture && N > 0)`)
  .replaceAll("jobs[N - 1].", "jobs[0].")
  .replace('    if (command === "get_snapshot") return snapshot;', `
    if (command === "dequeue_jobs") return new Promise((resolve, reject) => {
      window.removalLab = { args, finish(blocked) {
        if (blocked) reject("Encoded output changed. No file was removed.");
        else {
          jobs.find(j => j.id === args.jobIds[0]).status = "listed";
          resolve(1);
        }
      } };
    });
    if (command === "get_staged_output_info") {
      const j = jobs.find(j => j.id === args.jobId);
      return { job_id: j.id, source_path: j.source_path, destination_path: j.destination_path,
        staged_path: j.staged_path, staged_bytes: j.staged_bytes, staged_exists: true,
        target_exists: false, source_exists: true, error_stage: j.error_stage,
        error_message: j.error_message };
    }
    if (command === "get_snapshot") return snapshot;`);

try {
  for (const viewport of [{ width: 1320, height: 800 }, { width: 860, height: 640 }]) {
    const page = await browser.newPage({ viewport });
    page.setDefaultTimeout(5000);
    page.on("pageerror", error => errors.push(String(error)));
    await page.route("**/*", route => {
      const url = new URL(route.request().url());
      if (url.host === "media-shack.test") {
        if (url.pathname === "/ui/index.html") return route.fulfill({ contentType: "text/html", body: html });
        if (url.pathname === "/stress/mock-tauri.js") return route.fulfill({ contentType: "text/javascript", body: mock });
        const file = url.pathname.replace(/^\/ui\//, "/").replace(/^\/+/, "");
        if (/^[\w/-]+\.(?:js|css|woff2?|ico|svg|png)$/.test(file)) return route.fulfill({ path: "ui/dist/" + file });
      }
      return route.abort();
    });
    await page.goto("https://media-shack.test/ui/index.html?stress=1&size=smoke&replace=1");
    await page.locator("#btn-strip-queue:visible").first().click();
    const menu = async (id, name) => {
      const row = page.locator(`#qp-table-wrap tr[data-job-id="stress-00000${id}"]:visible`);
      const more = row.locator(".qp-row-menu-trigger");
      await more.scrollIntoViewIfNeeded();
      await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
      await more.press("Enter");
      const action = page.getByRole("menuitem", { name, exact: true });
      try {
        await action.click();
      } catch (error) {
        console.error("Expected action:", name, "Row:", await row.innerText(),
          "Menu:", await page.getByRole("menu").allTextContents());
        throw error;
      }
    };
    // Comparison still opens, but its lookup explicitly excludes the
    // writability/Trash capability work needed only by Resolve Output.
    await menu(2, "Compare Staged");
    await page.getByText("Compare Original vs Encoded Output", { exact: true }).waitFor();
    const lookup = await page.evaluate(() => window.__stressHarness.commandCalls.find(c => c.command === "get_staged_output_info"));
    assert.deepEqual(lookup.args, { jobId: "stress-000002", comparisonOnly: true });
    await page.keyboard.press("Escape");

    const openDelete = () => menu(1, "Delete Output Permanently & Remove…");
    const confirm = page.getByRole("button", { name: "Delete Permanently & Remove", exact: true });
    const calls = () => page.evaluate(() => window.__stressHarness.commandCalls.filter(c => c.command === "dequeue_jobs").length);
    await openDelete();
    await page.getByRole("button", { name: "Cancel", exact: true }).click();
    await confirm.waitFor({ state: "hidden" });
    assert.equal(await calls(), 0);
    await openDelete();
    for (const failure of [true, false]) {
      await confirm.click();
      await page.waitForFunction(() => window.removalLab?.args.progressRequestId !== undefined);
      const args = await page.evaluate(() => {
        const { args } = window.removalLab;
        const event = {
          item: 1, items: 1, bytes_read: 1048576, pass_read: 1048576, pass_total: 2097152,
          status: "Verifying encoded output…",
        };
        window.__stressHarness.emit("output_removal_progress", ["old-request", { ...event, status: "Verifying original…" }]);
        window.__stressHarness.emit("output_removal_progress", [args.progressRequestId, event]);
        return args;
      });
      assert.deepEqual(args.jobIds, ["stress-000001"]);
      assert.equal(args.deleteOutputs, false);
      const verifyBar = page.getByRole("progressbar", { name: "Verifying encoded output…" });
      await verifyBar.waitFor();
      assert.equal(await verifyBar.getAttribute("aria-valuenow"), "50");
      assert.equal(await page.getByText("Verifying original…", { exact: true }).count(), 0);
      assert.equal(await confirm.isDisabled(), true);
      await page.keyboard.press("Escape");
      assert.equal(await verifyBar.isVisible(), true, "an in-flight destructive operation cannot be dismissed");
      await page.evaluate(blocked => {
        window.removalLab.finish(blocked);
        delete window.removalLab;
      }, failure);
      if (failure) {
        await page.getByText("Encoded output changed. No file was removed.", { exact: true }).waitFor();
        await page.waitForFunction(() => [...document.querySelectorAll(".modal-foot button")].some(
          b => b.textContent.trim() === "Delete Permanently & Remove" && !b.disabled,
        ));
        assert.equal(await calls(), 1);
      }
    }
    await confirm.waitFor({ state: "hidden" });
    assert.equal(await calls(), 2);
    await page.close();
    console.log(`PASS ${viewport.width}×${viewport.height}: compare scope, cancel, output progress, retry, and completion`);
  }
  assert.deepEqual(errors, []);
} finally {
  await browser.close();
}
