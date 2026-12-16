// Production Svelte app + in-memory IPC only. See stress/test-tab-views.mjs.
import { createRequire } from "node:module";
import assert from "node:assert/strict";
const { chromium } = createRequire(import.meta.url)("playwright-core");
const browser = await chromium.launch({ executablePath: process.env.CHROME_PATH, headless: true });
const page = await browser.newPage({ viewport: { width: 1320, height: 800 } });
const route = "http://127.0.0.1:" + (process.env.STRESS_PORT ?? 4596) + "/ui/index.html?stress=1&size=smoke&paged=1";
page.setDefaultTimeout(7000);
const errors = [];
page.on("pageerror", (error) => errors.push(String(error)));
const first = (selector) => page.locator(selector).first();
const click = (selector) => first(selector).click();
const row = (id) => '#queue-rows [data-job-id="stress-' + String(id).padStart(6, "0") + '"]:visible';
const selection = async count => page.waitForFunction(n => {
  const label = document.querySelector("#btn-forward-tab")?.getAttribute("aria-label");
  return n ? label === "Forward " + n + " selected" : document.querySelector("#btn-forward-tab")?.disabled;
}, count);
const menu = async id => { await click("#btn-enc-actions-menu"); await click("#btn-" + id); };
const commands = (name) => page.evaluate(n => window.__stressHarness.commandCalls.filter(c => c.command === n).map(c => c.args), name);
const tab = (name) => click('[data-tab-qid="queue-' + name + '"] .tab-select-btn');
const cancel = () => page.getByRole("button", { name: "Cancel", exact: true }).last().click();
const go = async extra => {
  await page.goto(route + extra);
  await first(row(1)).waitFor();
  await page.evaluate(() => window.__stressHarness.stop());
};
await page.route("**/stress/mock-tauri.js", async intercept => {
  const response = await intercept.fetch();
  const injected = `
    const audit = window.actionAudit ??= { broken: false, delay: 0 };
    if (command === "get_tab_job_rows_page" && args.limit === 1000) {
      if (audit.delay) await new Promise(resolve => setTimeout(resolve, audit.delay));
      args = { ...args, limit: 333 };
      if (audit.broken && args.offset === 333) {
        return { queue_id: args.queueId, total_count: 1003, offset: args.offset, items: [] };
      }
    }
    if (["dequeue_jobs", "retry_jobs", "remove_pending_jobs"].includes(command)) return args.jobIds.length;
    if (command === "delete_job_sources") return args.jobIds.map(id => [id, { Ok: "synthetic" }]);
    if (command === "forward_resources_to_tab") {
      if (audit.outputGone && args.useOutputFile) throw Error("Output unavailable. Restore it or choose the original.");
      if (audit.slowForward) {
        await new Promise(resolve => audit.endForward = resolve);
        throw new Error("Forward stopped. Nothing was added.");
      }
      return queues[1];
    }
    if (command === "cancel_tab_forward") { audit.endForward(); return true; }
    if (command === "playground_get_session") return null;
    if (command === "playground_probe_source") return { path: args.sourcePath, name: args.sourcePath.split("/").at(-1),
      duration_secs: 25, width: 64, height: 64, size_bytes: 1024, codec: "h264" };
    if (command === "start_import_scan") {
      await new Promise(resolve => audit.endScan = resolve);
      return { queue_id: args.queueId, items: [{ include: true, source_path: "/test/ignored.mp4" }] };
    }
    if (command === "cancel_import_scan") { audit.endScan(); return true; }
    if (command === "run_tab_repair_execute") {
      if (audit.failRepair) throw new Error("synthetic repair failure");
      await new Promise(resolve => audit.endRepair = resolve);
      return 1;
    }
    if (command === "get_snapshot") {
      if (params.has("repairAudit")) {
        snapshot.queues[0].tab_type = "repair";
        const id = jobs[750].id;
        snapshot.tab_repair_items[id] = {
          job_id: id, queue_id: "queue-main", status: "partial", output_path: "/mock/partial-751.mp4", output_bytes: 121
        };
        snapshot.tab_repair_items[jobs[0].id] = {
          job_id: jobs[0].id, queue_id: "queue-main", status: "repairing"
        };
      }
      return structuredClone(snapshot);
    }
  `;
  const body = (await response.text())
    .replace("smoke: 1000", "smoke: 1003")
    .replace("open: async () => null,", 'open: async () => ["/test/ignored.mp4"],')
    .replace('  const snapshot = {', `
      if (!allQueuedFixture) {
        for (let i = 650; i < 872; i++) jobs[i].status = "failed";
        jobs[880].status = "completed";
        jobs[881].status = "canceled";
        jobs[881].status_reason = "Not selected";
      }
      const snapshot = {`)
    .replace('    if (command === "get_snapshot") return snapshot;', injected);
  assert(body.includes("actionAudit"));
  await intercept.fulfill({ response, body });
});

try {
  await go("");
  const del = first("#btn-delete-selected");
  assert(await del.isVisible() && await del.isDisabled());
  await click(row(1) + " .job-chk");
  await selection(1);
  await page.evaluate(() => { window.actionAudit.broken = true; });
  await menu("sel-all-matching");
  await page.getByText(/This list changed/).first().waitFor();
  await selection(1);
  await page.evaluate(() => { window.actionAudit.broken = false; window.actionAudit.delay = 240; });
  await menu("sel-all-matching");
  await click("#action-read button");
  await page.waitForTimeout(300);
  await selection(1);
  await menu("sel-all-matching");
  await first("#action-read").waitFor();
  await tab("shared");
  await first('[data-tab-qid="queue-shared"].active').waitFor();
  await first("#action-read").waitFor({state: "detached"});
  await selection(0);
  await tab("main");
  await selection(1);
  await page.evaluate(() => { window.actionAudit.delay = 0; });
  console.log("PASS: empty page, cancellation and tab switch never apply a partial or stale selection");

  await menu("sel-all-matching");
  await selection(1003);
  assert.match(await del.getAttribute("aria-label"), /1003 selected/);
  await click("#btn-forward-tab");
  const next = page.getByRole("button", { name: "Next forwarding files" });
  await next.waitFor();
  for (let i = 0; i < 10; ++i) await next.click();
  assert(await next.isDisabled());
  await page.getByText("SENTINEL-LAST-FILE-001003.mkv", { exact: true }).first().waitFor();
  await page.getByRole("button", { name: "Forward", exact: true }).last().click();
  await page.waitForFunction(() => window.__stressHarness.commandCalls.some(c => c.command === "forward_resources_to_tab"));
  const forward = (await commands("forward_resources_to_tab")).at(-1);
  assert.equal(forward.jobIds.length, 1003);
  assert.equal(new Set(forward.jobIds).size, 1003);
  assert.equal(forward.jobIds.at(-1), "stress-001003");
  await first(row(1)).click({button: "right"});
  await page.getByText("Delete 1003 Source Videos…", {exact: true}).waitFor();
  await page.keyboard.press("Escape");
  await del.click();
  await page.getByText("Delete 1003 Source Videos?", {exact: true}).waitFor();
  await cancel();
  assert.equal((await commands("delete_job_sources")).length, 0);
  console.log("PASS: 1,003 items in Forward, last page, right-click batch and Delete review; Cancel is a no-op");

  await menu("desel-all");
  await selection(0);
  await menu("retry-failed");
  await page.waitForFunction(() => window.__stressHarness.commandCalls.filter(c => c.command === "retry_jobs").length === 3);
  const retries = await commands("retry_jobs");
  assert.deepEqual(retries.map(c => c.jobIds.length), [100, 100, 22]);
  assert.equal(retries.at(-1).jobIds.at(-1), "stress-000872");
  await menu("clear-completed");
  await page.waitForFunction(() => window.__stressHarness.commandCalls.some(c => c.command === "dequeue_jobs"));
  const removed = (await commands("dequeue_jobs")).at(-1);
  assert.deepEqual(removed.jobIds, ["stress-000881"]);
  assert.equal(removed.deleteOutputs, null);
  console.log("PASS: Retry and Remove finished reach beyond snapshot; never touch Not selected or any output");

  await go("&allQueued=1");
  await click(row(1) + " .job-chk");
  await selection(1);
  await click("#btn-strip-queue");
  await click("#qp-page-next");
  const row501 = first('#qp-table-wrap [data-job-id="stress-000501"] .qp-row-chk');
  await row501.click();
  await selection(1);
  await del.click();
  await page.getByText(/clip-000501.mkv/).last().waitFor();
  await page.getByRole("button", {name:"Move to Trash", exact:true}).last().click();
  await page.waitForFunction(() => window.__stressHarness.commandCalls.some(c => c.command === "delete_job_sources"));
  assert.deepEqual((await commands("delete_job_sources")).at(-1).jobIds, ["stress-000501"]);
  console.log("PASS: page-two Queue Delete submits only that row, never a stale Video List check");
  await go("&allQueued=1");
  await click("#btn-strip-queue");
  await click('#qp-table-wrap [data-job-id="stress-000002"] .qp-row-chk');
  await click("#qp-page-next");
  await row501.click();
  await selection(2);
  await click("#btn-forward-tab");
  await page.getByRole("button", { name: "Open in Playground", exact: true }).click();
  const pills = page.locator("#mode-view-playground .pg-clip-pill-btn");
  await pills.nth(1).waitFor();
  assert.deepEqual(await pills.evaluateAll(els => els.map(e => e.title.split("/").at(-1)).sort()),
    ["clip-000002.mkv", "clip-000501.mkv"]);
  assert.equal((await commands("forward_resources_to_tab")).length, 0);
  console.log("PASS: Forward to Playground sends exactly the two selected clips across pages in place");

  await go("");
  await menu("desel-all");
  await selection(0);
  await click(row(1) + " .job-chk");
  await selection(1);
  await click("#btn-forward-tab");
  await page.evaluate(() => { window.actionAudit.slowForward = true; });
  const modal = page.locator(".modal-box:visible");
  const submitForward = () => modal.getByRole("button", { name: "Forward", exact: true }).click();
  await submitForward();
  const stopForward = modal.getByRole("button", { name: "Stop", exact: true });
  await stopForward.waitFor();
  assert(await modal.getByRole("button", { name: "Forwarding…", exact: true }).isDisabled());
  assert(await modal.getByRole("button", { name: "Open in Playground", exact: true }).isDisabled());
  await stopForward.click();
  await page.getByText(/Forward stopped/).first().waitFor();
  assert.deepEqual(await commands("cancel_tab_forward"), [{ queueId: "queue-main" }]);
  await page.evaluate(() => { window.actionAudit.slowForward = false; });
  await submitForward();
  await modal.waitFor({ state: "hidden" });
  assert.deepEqual((await commands("forward_resources_to_tab")).map(c => c.jobIds), [["stress-000001"], ["stress-000001"]]);
  console.log("PASS: Forward disables double dispatch, Stop is tab-scoped, and retry preserves exact IDs");
  await click("#btn-add-files");
  await click("#import-scan-banner button");
  await first("#import-scan-banner").waitFor({ state:"hidden" });
  assert.deepEqual(await commands("cancel_import_scan"), [{ queueId:"queue-main" }]);
  assert.equal((await commands("commit_staged_import")).length, 0);
  console.log("PASS: import cancellation scoped to the owning queue prevents a late scan entering commit");

  await page.goto(route + "&repairAudit=1");
  await first("#btn-repair-fwd-all").waitFor();
  await page.evaluate(() => window.__stressHarness.stop());
  await page.getByText("Interrupted · retry", { exact: true }).first().waitFor();
  await click("#btn-repair-fwd-all");
  await page.getByText("partial-751.mp4", {exact:true}).first().waitFor();
  await page.getByRole("button", { name: "Forward", exact: true }).last().click();
  await page.waitForFunction(() => window.__stressHarness.commandCalls.some(c => c.command === "forward_resources_to_tab"));
  const repaired = (await commands("forward_resources_to_tab")).at(-1);
  assert.deepEqual(repaired.jobIds, ["stress-000751"]);
  assert.equal(repaired.useOutputFile, true);
  await page.evaluate(() => { window.actionAudit.outputGone = true; });
  await click("#btn-repair-fwd-all");
  await submitForward();
  await page.getByText(/Output unavailable/).first().waitFor();
  assert.equal((await commands("forward_resources_to_tab")).length, 2);
  await modal.getByRole("button", { name: "Use originals instead", exact:true }).click();
  await modal.getByText("clip-000751.mkv", { exact:true }).waitFor();
  await submitForward();
  await modal.waitFor({ state: "hidden" });
  const original = (await commands("forward_resources_to_tab")).at(-1);
  assert.equal(original.useOutputFile, false);
  assert.deepEqual(original.jobIds, repaired.jobIds);
  console.log("PASS: missing output never substitutes the original until explicitly chosen");
  await click("#btn-start-queue");
  const stop = first("#btn-stop-repair");
  await stop.click();
  assert(await stop.isDisabled());
  assert(await first("#btn-start-queue").isDisabled());
  await page.evaluate(() => window.actionAudit.endRepair());
  await stop.waitFor({ state: "detached" });
  assert.deepEqual((await commands("run_tab_repair_execute")).map(c => c.jobIds), [["stress-000001"]]);
  await page.evaluate(() => { window.actionAudit.failRepair = true; });
  await click("#btn-start-queue");
  await page.getByText(/synthetic repair failure/).first().waitFor();
  assert(await first("#btn-start-queue").isEnabled());
  console.log("PASS: real partial status forwards only the repaired output, Stop prevents the next file, failures unlock Retry");
  assert.deepEqual(errors, []);
} catch (error) {
  console.error({ errors, text: (await page.locator("body").innerText()).slice(-750) });
  throw error;
} finally {
  await browser.close();
}
