// Production Svelte with synthetic IPC, no native dialogs or personal media.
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
  .replace('    if (command === "get_snapshot") return snapshot;', `
    const lab = window.modeNoticeLab ??= {
      holdNextRead: false, pendingRead: null, failSnapshot: false, failNextMode: false,
      modeWrites: [], snapshots: [],
      mode: () => queues.find(q => q.id === "queue-main").tab_type,
      runtimeWrite(legacy = false) {
        const q = queues.find(q => q.id === "queue-main");
        q.waiting_reason = "Synthetic runtime update";
        if (legacy) q.tab_type = "encode";
        fire("snapshot_changed");
      },
    };
    if (command === "get_snapshot") {
      if (lab.failSnapshot) throw new Error("Synthetic snapshot unavailable");
      const response = structuredClone(snapshot);
      lab.snapshots.push(response.queues.find(q => q.id === "queue-main").tab_type);
      if (lab.holdNextRead) {
        lab.holdNextRead = false;
        await new Promise(resolve => { lab.pendingRead = () => { lab.pendingRead = null; resolve(); }; });
      }
      return response;
    }
    if (command === "edit_analyze_merge") {
      return { clips: [], all_compatible: false, all_mpeg_ts: false,
        recommended_mode: "auto", recommended_container: "mkv", suggested_output_path: "",
        total_duration_secs: 0, total_bytes: 0, warnings: [],
        blocking_errors: ["Synthetic preview: source clips are not mounted."] };
    }
    if (command === "set_queue_tab_type") {
      lab.modeWrites.push(args.tabType);
      if (lab.failNextMode) {
        lab.failNextMode = false;
        throw new Error("Synthetic mode write refused");
      }
    }`);
const legacy = process.env.TEST_BASELINE === "1";
const browser = await chromium.launch({ executablePath, headless: true });
const errors = [];
const clock = (page, milliseconds) => page.clock.runFor(milliseconds);

try {
  for (const [viewport, reducedMotion] of [
    [{ width: 1320, height: 800 }, "no-preference"],
    [{ width: 860, height: 640 }, "reduce"],
  ]) {
    const page = await browser.newPage({ viewport, reducedMotion });
    page.setDefaultTimeout(6500);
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
    await page.goto("https://media-shack.test/ui/index.html?stress=1&size=smoke");
    const mode = (id) => page.locator('[data-tab-mode="' + id + '"]:visible').first();
    const playground = page.locator("#mode-view-playground");
    const queue = page.locator("#tab-encode-queue-view");
    const notices = page.locator(".toast-item[data-notice-id]");
    const history = page.locator("#btn-status-messages");
    const table = page.locator("#queue-rows tbody tr:visible").first();
    await table.waitFor();
    await page.locator("#btn-strip-queue:visible").first().click();
    await queue.waitFor();
    await page.evaluate(() => {
      window.modeNoticeLab.holdNextRead = true;
      window.__stressHarness.emit("snapshot_changed");
    });
    await page.waitForFunction(() => window.modeNoticeLab.pendingRead);
    await mode("playground").click();
    await playground.waitFor();
    await page.waitForFunction(() => window.modeNoticeLab.mode() === "playground");
    await page.evaluate(() => window.modeNoticeLab.pendingRead());
    await page.waitForFunction(() => window.modeNoticeLab.snapshots.includes("playground"));
    assert(await playground.isVisible(), "an in-flight stale read overtook the explicit click");
    await page.evaluate(legacy => window.modeNoticeLab.runtimeWrite(legacy), legacy);
    if (legacy) {
      await queue.waitFor();
      await playground.waitFor({ state: "hidden" });
      console.log("Baseline bounce replayed from obsolete persisted mode", viewport);
      await page.close();
      continue;
    }
    await page.waitForFunction(() => window.modeNoticeLab.snapshots.filter(m => m === "playground").length >= 2);
    assert(await playground.isVisible());
    assert.equal(await notices.count(), 0, "navigation must be silent");
    await mode("edit").click();
    await mode("playground").click();
    await page.waitForFunction(() => window.modeNoticeLab.modeWrites.slice(-2).join(",") === "edit,playground");
    assert(await playground.isVisible());
    await mode("encode").click();
    await queue.waitFor();
    await page.locator("#btn-strip-videos").click();

    await page.clock.install();
    await table.locator(".job-chk").check();
    const header = page.locator("#view-transcode .action-bar:visible");
    const initialHeader = await header.boundingBox();
    await page.locator("#btn-start-queue").click();
    const success = notices.filter({ hasText: /Queued 1 video\./ });
    await success.waitFor();
    assert.equal(await success.count(), 1);
    assert.deepEqual(await header.boundingBox(), initialHeader, "a temporary confirmation moved the page");
    assert.equal(await page.evaluate(() => window.__stressHarness.commandCalls.filter(c => c.command === "enqueue_jobs").length), 1);
    assert(!(await success.getByRole("button", { name: "Copy" }).evaluate(el => el === document.activeElement)), "a toast stole focus");
    const copy = success.getByRole("button", { name: "Copy" });
    await copy.focus();
    await clock(page, 4800);
    assert(await success.isVisible(), "focused controls disappeared");
    await header.locator("button:visible").first().focus();
    await clock(page, 3900);
    assert(await success.isVisible());
    await clock(page, 310);
    await success.waitFor({ state: "detached" });
    await history.click();
    assert.equal(await page.locator(".msg-center-text").filter({ hasText: /^Queued 1 video\.$/ }).count(), 1);
    await page.getByRole("button", { name: "Close Message Center" }).click();

    await page.evaluate(() => { window.modeNoticeLab.failNextMode = true; });
    await mode("playground").click();
    const warning = notices.filter({ hasText: /Synthetic mode write refused/ });
    await warning.waitFor();
    await page.mouse.move(1, 1);
    await clock(page, 5000);
    assert(await warning.isVisible(), "one-off error needs more reading time than an ordinary success");

    await page.evaluate(() => { window.modeNoticeLab.failSnapshot = true; window.__stressHarness.emit("snapshot_changed"); });
    await clock(page, 350);
    const issue = page.locator(".workspace-refresh-notice");
    await issue.waitFor();
    await clock(page, 8300);
    await warning.waitFor({ state: "detached" });
    assert(await issue.isVisible(), "the unresolved issue expired along with a transient warning");
    assert.equal(await issue.getByRole("button", { name: "Dismiss" }).count(), 0);
    await issue.getByRole("button", { name: "Retry" }).click();
    await issue.waitFor();
    await page.evaluate(() => { window.modeNoticeLab.failSnapshot = false; });
    await issue.getByRole("button", { name: "Retry" }).click();
    await issue.waitFor({ state: "hidden" });
    await history.click();
    assert.equal(await page.locator(".msg-center-text").filter({ hasText: /Could not refresh the workspace\. .*Synthetic snapshot unavailable/ }).count(), 1);
    assert.equal(await page.locator(".msg-center-text").filter({ hasText: /Synthetic mode write refused/ }).count(), 1);
    await page.getByRole("button", { name: "Close Message Center" }).click();
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await page.getByRole("switch", { name: "Show bottom status bar" }).uncheck();
    await history.waitFor({ state: "hidden" });
    await page.keyboard.press("Control+p");
    const palette = page.getByRole("dialog", { name: "Command Palette" });
    await palette.locator("input").fill("message center");
    await palette.getByRole("option", { name: /Open Message Center/ }).click();
    const hiddenFooterCenter = page.getByRole("dialog", { name: "Message Center" });
    await hiddenFooterCenter.waitFor();
    assert.equal(await hiddenFooterCenter.locator(".msg-center-text").filter({ hasText: /^Queued 1 video\.$/ }).count(), 1);
    await page.keyboard.press("Escape");
    await hiddenFooterCenter.waitFor({ state: "hidden" });
    console.log("PASS", viewport, reducedMotion, "Queue → Playground, explicit return, timed overlay + history, real retry");
    await page.close();
  }
  assert.deepEqual(errors, []);
} finally {
  await browser.close();
}
