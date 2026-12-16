// Production Tauri Svelte in Chromium, with a disposable synthetic IPC bridge.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createRequire } from "node:module";
const require = createRequire(import.meta.url);
const { chromium } = require("playwright-core");
const root = process.env.TEST_DIST ?? "ui/dist";
const html = (await readFile(root + "/index.html", "utf8"))
  .replace('<script type="module"', '<script src="/stress/mock-tauri.js"></script><script type="module"');
const mock = (await readFile("stress/mock-tauri.js", "utf8"))
  .replace("smoke: 1000", "smoke: 40")
  .replace('    if (command === "get_snapshot") return snapshot;', `
    const q = queues.find(row => row.id === "queue-main");
    if (!window.queueAdmissionLab) {
      for (const j of mainJobs) j.status = "listed";
      window.queueAdmissionLab = {
        hold: null, review: false,
        runtime: () => [q.is_running, q.is_paused, q.pause_after_current],
        setRuntime(running, paused, after) {
          Object.assign(q, { is_running: running, is_paused: paused, pause_after_current: after });
          fire("snapshot_changed");
        },
      };
    }
    if (command === "get_snapshot") return structuredClone(snapshot);`)
  .replace('    if (command === "enqueue_jobs") {', `
    if (command === "enqueue_jobs") {
      const lab = window.queueAdmissionLab;
      if (lab.hold === true) await new Promise(resolve => { lab.hold = resolve; });
      if (lab.review && !args.consentConfirmed) {
        const job = jobs.find(j => j.id === args.jobIds[0]);
        return {
          started: false, requires_cleanup_consent: true,
          consent_batch_id: "synthetic-admission-review", consent_jobs: [job],
          consent_total_bytes: job.input_bytes, accepted_input_ids: [], skipped_input_ids: [], skipped_errors: [],
        };
      }`);

const browser = await chromium.launch({
  executablePath: process.env.CHROME_PATH ?? await require("@sparticuz/chromium").default.executablePath(),
  headless: true,
});
try {
  for (const [width, height] of [[1320, 800], [820, 520]]) {
    const page = await browser.newPage({ viewport: { width, height } });
    page.setDefaultTimeout(7000);
    const errors = [];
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
    const add = page.locator("#btn-add-to-queue");
    const start = page.locator("#btn-start-queue");
    const checks = page.locator("#queue-rows tbody tr:visible .job-chk");
    const pending = page.locator('.toast-item[aria-busy="true"]');
    const notices = page.locator(".toast-item[data-notice-id]").filter({ hasText: /Queued 1 video\./ });
    const calls = c => page.evaluate(command => window.__stressHarness.commandCalls
      .filter(call => call.command === command).map(call => call.args), c);
    const runtime = () => page.evaluate(() => window.queueAdmissionLab.runtime());
    const pick = async (i) => {
      await checks.nth(i).check();
      assert(await add.isEnabled() && await start.isEnabled());
    };
    const act = async (button, count) => {
      await button.click();
      await page.waitForFunction(n => window.__stressHarness.commandCalls
        .filter(call => call.command === "enqueue_jobs").length === n, count);
      await pending.waitFor({ state: "hidden" });
    };

    await pick(0);
    const before = [await add.boundingBox(), await start.boundingBox()];
    assert(before.every(box => box && box.x >= 0 && box.x + box.width <= width && box.y + box.height <= height));
    assert.equal(before[0].y, before[1].y);
    await page.evaluate(() => { window.queueAdmissionLab.hold = true; });
    await add.click();
    await page.waitForFunction(() => typeof window.queueAdmissionLab.hold === "function");
    await pending.waitFor();
    assert(await add.isDisabled() && await start.isDisabled());
    assert.deepEqual([await add.boundingBox(), await start.boundingBox()], before, "pending shifted the controls");
    await page.evaluate(() => {
      for (const id of ["btn-start-queue", "btn-add-to-queue"]) document.getElementById(id).click();
    });
    assert.equal((await calls("enqueue_jobs")).length, 1);
    await page.evaluate(() => window.queueAdmissionLab.hold());
    await notices.first().waitFor();
    assert.equal(await notices.count(), 1);
    assert.equal((await calls("enqueue_jobs"))[0]?.startNow, false);
    assert.deepEqual(await runtime(), [false, false, false]);
    assert.equal((await calls("start_queue")).length, 0);

    await page.locator("#btn-strip-queue").click();
    await page.getByText("This tab's Queue is empty").waitFor({ state: "hidden" });
    const queueStart = page.locator("#btn-strip-resume");
    await queueStart.waitFor();
    assert.equal(await queueStart.innerText(), "Start");
    await queueStart.click();
    await pending.waitFor({ state: "hidden" });
    assert.equal((await calls("start_queue")).length, 1);
    assert.deepEqual(await runtime(), [true, false, false]);
    await page.locator("#btn-strip-videos").click();

    await page.evaluate(() => window.queueAdmissionLab.setRuntime(false, true, false));
    await pick(1);
    await act(add, 2);
    assert.deepEqual(await runtime(), [false, true, false]);
    await page.evaluate(() => window.queueAdmissionLab.setRuntime(true, false, false));
    await pick(2);
    await act(add, 3);
    assert.deepEqual(await runtime(), [true, false, false]);
    await page.evaluate(() => window.queueAdmissionLab.setRuntime(true, false, true));
    await pick(3);
    await act(add, 4);
    assert.deepEqual(await runtime(), [true, false, true]);

    // A cleanup prompt must replay Add, not the Start path.
    await page.evaluate(() => {
      window.queueAdmissionLab.setRuntime(false, true, false);
      window.queueAdmissionLab.review = true;
    });
    await pick(4);
    await add.click();
    const confirm = page.getByRole("button", { name: "Trash 1 verified originals" });
    await confirm.waitFor();
    const confirmBox = await confirm.boundingBox();
    assert.ok(confirmBox.x >= 0 && confirmBox.x + confirmBox.width <= width && confirmBox.y + confirmBox.height <= height);
    await confirm.click();
    await pending.waitFor({ state: "hidden" });
    assert.equal((await calls("enqueue_jobs"))[5]?.consentBatchId, "synthetic-admission-review");
    assert.equal((await calls("enqueue_jobs"))[5]?.startNow, false);
    assert.deepEqual(await runtime(), [false, true, false]);

    await page.evaluate(() => { window.queueAdmissionLab.review = false; });
    await pick(5);
    await act(start, 7);
    assert.deepEqual((await calls("enqueue_jobs")).map(args => args.startNow), [false, false, false, false, false, false, true]);
    assert.deepEqual(await runtime(), [true, false, false]);
    assert.deepEqual(errors, []);
    console.log(`PASS ${width}×${height}: separate Add/Start, shared lock, stable geometry, waiting Start, paused/running state and narrow cleanup replay`);
    await page.close();
  }
} finally {
  await browser.close();
}
