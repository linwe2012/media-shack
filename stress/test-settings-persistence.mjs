// Run from the repo root after npm run build. Production Svelte, in-memory
// Tauri calls only. No live assistant endpoint, real files or network.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { readFile } from "node:fs/promises";

function preferences() {
  const lab = window.preferencesLab = {
    llm: { enabled: true, provider: "ollama", endpoint_url: "http://localhost:11434", model_name: "fixture", api_key: null },
    recovery: [false, false],
    aliases: {},
    pending: [],
    reviewed: [],
    writes: [],
    holds: {},
    fail: null,
    hold(command) {
      this.holds[command] = new Promise(resolve => { this.release = resolve; });
    },
    async invoke(command, args) {
      const snapshot = {
        llm_get_config: { ...this.llm },
        get_queue_recovery_settings: [...this.recovery],
        ocr_list_creator_aliases: { ...this.aliases },
        ocr_list_detections: [...this.pending],
      };
      const write = ["llm_save_config", "set_queue_recovery_settings", "ocr_save_creator_alias"].includes(command);
      if (write) this.writes.push({ command, args });
      if (command === "ocr_review_batch") this.reviewed.push(args);
      const hold = this.holds[command];
      if (hold) {
        delete this.holds[command];
        await hold;
      }
      if (this.fail === command) throw Error("Synthetic rejection: " + command);
      if (command in snapshot) return snapshot[command];
      if (command === "ocr_review_batch") {
        const ids = new Set(args.detectionIds);
        const before = this.pending.length;
        this.pending = this.pending.filter(item => !ids.has(item.id) || (args.tagPrefix && !item.suggested_creator_tag));
        return before - this.pending.length;
      }
      if (command === "set_queue_recovery_settings") {
        this.recovery = [args.autoRetryInterrupted, args.autoResumeQueue];
        return [...this.recovery];
      }
      if (command === "llm_save_config") this.llm = { ...args.config };
      if (command === "ocr_save_creator_alias") this.aliases[args.alias] = args.canonical;
      if (write) return null;
    },
  };
}
const html = (await readFile("ui/dist/index.html", "utf8"))
  .replace('<script type="module"', '<script src="/stress/mock-tauri.js"></script><script type="module"');
const mock = "(" + preferences.toString() + ")();\n" + (await readFile("stress/mock-tauri.js", "utf8"))
  .replace("smoke: 1000", "smoke: 40")
  .replace("commandCalls.push({ command, args });",
    "$&\n    const result = await window.preferencesLab.invoke(command, args); if (result !== undefined) return result;");

const { chromium } = createRequire(import.meta.url)("playwright-core");
const browser = await chromium.launch({ executablePath: process.env.CHROME_PATH, headless: true });
async function verifyOcrReview(page, { hold, fail, release, waitFor }) {
  const card = page.locator(".settings-card").filter({ hasText: "OCR & Watermark Review Queue" });
  const btn = name => card.getByRole("button", { name, exact: true });
  const all = btn("Approve All Creator Tags");
  const refresh = btn("Refresh OCR review");
  const next = btn("Next OCR detections");
  const receipt = () => page.evaluate(() => window.preferencesLab.reviewed);
  const pending = n => card.getByText(`${n} pending`, { exact: true }).waitFor();
  assert.equal(await all.isDisabled(), true);
  await page.evaluate(() => {
    window.preferencesLab.pending = Array.from({ length: 703 }, (_, i) => ({
      id: `id-${i}`, path: `/synthetic/clip-${i}.mp4`, classification: i < 500 ? "subtitle" : "watermark",
      normalized_text: `label-${i}`, confidence: 0.9, frequency: 3, review_status: "pending",
      suggested_creator_tag: i < 500 ? null : `creator:label-${i}`,
    }));
  });
  await refresh.click();
  await pending(703);
  assert.equal(await card.locator("tbody tr").count(), 50);
  await next.click();
  await card.getByText("clip-50.mp4", { exact: true }).waitFor();

  await hold("ocr_review_batch");
  await all.click();
  await waitFor(() => window.preferencesLab.reviewed.length === 1);
  assert.equal(await all.isDisabled(), true);
  await btn("Stop").click();
  await release();
  await pending(603);
  assert.equal((await receipt()).length, 1);
  await all.click();
  await pending(500);
  const batches = await receipt();
  assert.deepEqual(batches.map(b => b.detectionIds.length), [100, 100, 3]);
  assert.deepEqual(batches.flatMap(b => b.detectionIds), Array.from({ length: 203 }, (_, i) => `id-${i + 500}`));
  assert.ok(batches.every(b => b.approve && b.tagPrefix === "creator"));
  assert.equal(await all.isDisabled(), true);

  await fail("ocr_review_batch");
  await btn("Reject").first().click();
  await waitFor(() => window.preferencesLab.reviewed.length === 4);
  await pending(500);
  await fail("ocr_list_detections");
  await btn("Reject").first().click();
  await pending(499);
  await btn("Retry OCR review").waitFor();
  assert.deepEqual((await receipt()).slice(-2), [
    { detectionIds: ["id-50"], approve: false, tagPrefix: null },
    { detectionIds: ["id-50"], approve: false, tagPrefix: null },
  ]);
  assert.equal(await card.getByText("clip-50.mp4", { exact: true }).count(), 0);
  await fail(null);
  await btn("Retry OCR review").click();
  await refresh.waitFor();
  await btn("Approve Text").first().click();
  await pending(498);
  assert.deepEqual((await receipt()).at(-1), { detectionIds: ["id-51"], approve: true, tagPrefix: null });
  console.log("PASS: 703 OCR detections, exact tail creator IDs, Stop/retry, text-only approval and failed refresh");
}

async function verify(width, height) {
  const page = await browser.newPage({ viewport: { width, height }, reducedMotion: "reduce" });
  page.setDefaultTimeout(8000);
  const errors = [];
  page.on("pageerror", err => errors.push(String(err)));
  await page.addInitScript(() => localStorage.setItem("ms_auto_update_check", "false"));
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
  const open = () => page.locator("#btn-open-settings-tab:visible").first().click();
  const back = () => page.locator('[data-tab-qid="queue-main"] .tab-select-btn:visible').first().click();
  const hold = name => page.evaluate(cmd => window.preferencesLab.hold(cmd), name);
  const fail = name => page.evaluate(cmd => { window.preferencesLab.fail = cmd; }, name);
  const release = () => page.evaluate(() => window.preferencesLab.release());
  const waitFor = fn => page.waitForFunction(fn);
  const sw = page.getByRole("switch", { name: "Local LLM Assistant" });
  const save = page.getByRole("button", { name: "Save LLM Config" });
  const field = page.getByRole("textbox", { name: "LLM model name" });
  const a = page.locator("#st-auto-retry-interrupted");
  const b = page.locator("#st-auto-resume-queue");
  const from = page.getByRole("textbox", { name: "OCR alias" });
  const to = page.getByRole("textbox", { name: "Canonical creator" });
  const alias = page.getByRole("button", { name: "Save Alias" });
  try {
    await page.goto("https://media-shack.test/ui/index.html?stress=1&size=smoke");
    await page.locator("#queue-rows [data-job-id]:visible").first().waitFor();
    await open();
    await save.waitFor();

    await hold("llm_save_config");
    await field.fill("approved");
    await save.click();
    await waitFor(() => window.preferencesLab.writes.length === 1);
    await field.fill("unsaved");
    await sw.focus();
    await page.keyboard.press("Space");
    assert.equal(await sw.isChecked(), false);
    assert.equal(await page.evaluate(() => window.preferencesLab.writes.length), 1);
    await release();
    await waitFor(() => !window.preferencesLab.llm.enabled);
    assert.deepEqual(await page.evaluate(() => window.preferencesLab.writes.map(w => [w.args.config.enabled, w.args.config.model_name])),
      [[true, "approved"], [false, "approved"]]);
    await back(); await open();
    assert.equal(await sw.isChecked(), false);
    await sw.click();
    assert.equal(await field.inputValue(), "unsaved");
    assert.equal(await page.evaluate(() => window.preferencesLab.llm.enabled), false, "a draft does not activate the assistant");
    await sw.click();
    await sw.click();
    assert.equal(await page.evaluate(() => window.preferencesLab.writes.length), 2, "draft toggles are not a Save request");
    await save.click();
    await waitFor(() => window.preferencesLab.llm.enabled);
    await fail("llm_save_config");
    await sw.click();
    await page.getByRole("alert").filter({ hasText: /assistant is still on/ }).waitFor();
    assert.equal(await sw.isChecked(), true);
    assert.equal(await sw.getAttribute("aria-checked"), "true");
    await fail(null);
    await hold("llm_save_config");
    await sw.click();
    await sw.click();
    await release();
    await waitFor(() => window.preferencesLab.writes.length === 6 && window.preferencesLab.llm.enabled);
    assert.equal(await sw.isChecked(), true);
    assert.equal(await page.getByRole("alert").filter({ hasText: /assistant is still on/ }).count(), 0);

    await hold("set_queue_recovery_settings");
    await a.click();
    await b.click();
    await waitFor(() => window.preferencesLab.writes.length === 7);
    assert.deepEqual([await a.isChecked(), await b.isChecked()], [true, true]);
    await release();
    await waitFor(() => window.preferencesLab.recovery.every(Boolean));
    assert.deepEqual(await page.evaluate(() => window.preferencesLab.writes.slice(6).map(({ args }) =>
      [args.autoRetryInterrupted, args.autoResumeQueue])), [[true, false], [true, true]]);
    await fail("set_queue_recovery_settings");
    await a.click();
    await page.getByRole("alert").filter({ hasText: /Previous settings restored/ }).waitFor();
    assert.deepEqual([await a.isChecked(), await b.isChecked()], [true, true]);
    await fail(null);
    await back();
    await hold("get_queue_recovery_settings");
    await open();
    await waitFor(() => !window.preferencesLab.holds.get_queue_recovery_settings);
    await b.click();
    await waitFor(() => !window.preferencesLab.recovery[1]);
    await release();
    await page.evaluate(() => new Promise(requestAnimationFrame));
    assert.deepEqual([await a.isChecked(), await b.isChecked()], [true, false], "late read must not undo a write");

    await from.fill("watermark");
    await to.fill("Creator");
    await fail("ocr_save_creator_alias");
    await alias.click();
    await page.getByText(/Failed to save alias:.*ocr_save_creator_alias/).first().waitFor();
    assert.deepEqual([await from.inputValue(), await to.inputValue()], ["watermark", "Creator"]);
    await fail("ocr_list_detections");
    await alias.click();
    await page.getByText(/Saved alias watermark.*Could not refresh OCR review/).first().waitFor();
    const receipts = page.locator("#toast-container .toast-msg");
    assert.equal(await receipts.filter({ hasText: /Failed to save alias:.*ocr_list_detections/ }).count(), 0);
    assert.equal(await receipts.filter({ hasText: "Saved alias watermark" }).count(), 1);
    assert.deepEqual([await from.inputValue(), await to.inputValue()], ["", ""]);
    await fail(null);
    await hold("ocr_save_creator_alias");
    await from.fill("new");
    await to.fill("New");
    await alias.click();
    await from.fill("next");
    await to.fill("Next");
    await release();
    await waitFor(() => window.preferencesLab.aliases.new === "New");
    await alias.waitFor();
    assert.deepEqual([await from.inputValue(), await to.inputValue()], ["next", "Next"]);
    await sw.click();
    await waitFor(() => !window.preferencesLab.llm.enabled);
    await sw.click();
    await field.fill("failed draft");
    await fail("llm_save_config");
    await save.click();
    await page.getByRole("alert").filter({ hasText: /assistant is still off/ }).waitFor();
    assert.equal(await sw.isChecked(), false);
    await fail(null);
    await sw.click();
    assert.equal(await field.inputValue(), "failed draft");
    assert.equal(await page.evaluate(() => window.preferencesLab.llm.enabled), false);
    await save.click();
    await waitFor(() => window.preferencesLab.llm.enabled && window.preferencesLab.llm.model_name === "failed draft");
    await verifyOcrReview(page, { hold, fail, release, waitFor });
    assert.deepEqual(errors, []);
    console.log("PASS", width, height, "assistant reversal + rejection, paired recovery + stale read, alias retry + refresh + newer draft");
  } finally {
    await page.close();
  }
}
try {
  await verify(860, 640);
  await verify(1320, 800);
} finally {
  await browser.close();
}
