// Uses production Svelte assets, the synthetic bridge, and no network/files
// on the user's machine. The native regression exercises the real worker.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { readFile } from "node:fs/promises";

function cacheFixture() {
  // Injected into the isolated test renderer, never production code.
  const preferences = { posters: true, inline_previews: true, storyboards: true,
    analysis_frames: true, file_hashes: true, encrypt_image_caches: false };
  const catalog = { platform_label: "Synthetic", tools_bin_dir: "/mock", missing_required_count: 1,
    missing_optional_count: 0, items: [{ id: "ffmpeg", name: "FFmpeg", description: "Synthetic",
      category: "required", required: true, installed: false, supported_on_platform: true, size_hint: "", source_label: "test" }] };
  const sample = () => {
    const label = document.querySelector("#btn-status-bg-tasks")?.textContent?.replace(/\s+/g, " ").trim();
    const popover = document.querySelector("#status-bg-tasks-popover");
    const items = [...(popover?.querySelectorAll(".bg-task-item-name") || [])].map(el => el.textContent.trim());
    const controls = [...document.querySelectorAll('input[id$="-encrypt-images"]')];
    const checked = controls.map(el => el.checked);
    const disabled = controls.map(el => el.disabled);
    return { label, items, checked, disabled };
  };
  let task, release, attempt = 0;
  const lab = window.cacheLab = {
    unavailable: false, failWrite: false, frames: [], sample,
    publish(state, pct = 15) {
      task = { ...task, state, progress_pct: pct,
        error_message: state === "failed" ? "Temporary fixture read error" : null,
        throughput_label: pct === 15 ? "2/6 files · 15 MB of 100 MB" : "5/6 files · 80 MB of 100 MB" };
      window.__stressHarness.setTaskFixtures([task]);
      window.__stressHarness.emit("cache_migration", { task_id: task.id, state, message: task.throughput_label });
      window.__stressHarness.emit("task_updated", { task_id: task.id });
    },
    finishDownload(fail = false) {
      release({ downloaded: fail ? [] : ["ffmpeg"],
        failed: fail ? [{ id: "ffmpeg", error: "Fixture checksum mismatch" }] : [], catalog });
    },
    analysis(state, message, emit = false) {
      const row = { id: "actual-analysis", task_type: "integrity_verification", category: "integrity",
        priority: 3, state, progress_pct: state === "running" ? 20 : 100, throughput_label: message,
        error_message: state === "partial" ? message : null };
      window.__stressHarness.setTaskFixtures([row]);
      window.__stressHarness.emit("tasks_changed");
      if (emit) window.__stressHarness.emit("background_task_finished", { ...row, task_id: row.id, message });
      return row;
    },
    async invoke(command, args) {
      if (command === "cache_get_overview") return { categories: [], total_bytes: 1, total_items: 6, preferences: { ...preferences } };
      if (command === "get_resource_catalog") return catalog;
      if (command === "download_resource") return new Promise(resolve => { release = resolve; });
      if (command === "tasks_list" && lab.unavailable) throw Error("temporarily unavailable");
      if (command === "integrity_verify_files") {
        if (lab.rejectAnalysis) throw Error("No permission to read the fixture");
        return lab.analysis("running", "1/5 checked");
      }
      if (command === "cache_set_encryption") {
        const encrypt = args.encrypt;
        await new Promise(resolve => setTimeout(resolve, 160));
        if (lab.failWrite) throw Error("Fixture key unavailable");
        preferences.encrypt_image_caches = encrypt;
        task = { id: "conversion-" + ++attempt, task_type: "cache_encryption_migration", category: "cache",
          payload_json: JSON.stringify({ encrypt }), target_file_keys: [], updated_at: 1, created_at: 1 };
        lab.publish("running");
        return { ...preferences };
      }
      if (["tasks_cancel", "tasks_pause", "tasks_resume"].includes(command)) {
        if (args.taskId !== task.id) throw Error("wrong task");
        lab.publish(({ tasks_cancel: "canceled", tasks_pause: "paused", tasks_resume: "running" })[command]);
        return {};
      }
      return undefined;
    },
  };
  function frame() {
    if (lab.record && lab.frames.length < 600) lab.frames.push(sample());
    requestAnimationFrame(frame);
  }
  requestAnimationFrame(frame);
}

const html = (await readFile("ui/dist/index.html", "utf8"))
  .replace('<script type="module"', '<script src="/stress/mock-tauri.js"></script><script type="module"');
const mock = "(" + cacheFixture.toString() + ")();\n" + (await readFile("stress/mock-tauri.js", "utf8"))
  .replace("smoke: 1000", "smoke: 40")
  .replace("commandCalls.push({ command, args });", "$&\n    const synthetic = await window.cacheLab.invoke(command, args); if (synthetic !== undefined) return synthetic;");

const { chromium } = createRequire(import.meta.url)("playwright-core");
const browser = await chromium.launch({ executablePath: process.env.CHROME_PATH, headless: true });
const errors = [];

// The fixture mocks the IPC boundary, not the controls, application events,
// Svelte rendering, context menu, or message center.
async function verifyCallers(page) {
  const toast = page.locator("#toast-container .toast-msg");
  const tray = page.locator("#btn-status-bg-tasks:visible").first();
  const popup = page.locator("#status-bg-tasks-popover");
  await page.getByRole("button", { name: "Download FFmpeg", exact: true }).first().click();
  await page.waitForFunction(() => window.cacheLab.sample().label.includes("1 running"));
  await page.evaluate(() => window.cacheLab.finishDownload(true));
  await page.getByRole("alert").filter({ hasText: "Fixture checksum mismatch" }).waitFor();
  assert.equal(await page.getByText(/Fixture checksum mismatch/).count(), 1);
  assert.equal(await page.getByText(/Downloaded and verified FFmpeg/).count(), 0);

  await page.evaluate(() => {
    const h = window.__stressHarness;
    h.setTaskFixtures([{ id: "active-repair", task_type: "video_repair", category: "repair",
      state: "running", priority: 3, progress_pct: 15, error_message: null, throughput_label: null }]);
    h.emit("tasks_changed");
  });
  await tray.click();
  await popup.getByText("Cannot stop after launch").waitFor();
  // Preview preference controls remain available for actual poster warming,
  // but it is not work in the global list, and repair isn't analysis.
  assert.equal(await popup.locator(".bg-task-item").count(), 1);
  assert.equal(await popup.getByRole("button", { name: /Pause tasks|Stop tasks/ }).count(), 0);
  assert.equal(await popup.locator(".bg-task-item button, .bg-policy-row .is-running").count(), 0);
  assert.equal(await popup.getByRole("progressbar").count(), 0);
  assert.doesNotMatch(await popup.innerText(), /15%/);
  await tray.click();
  await page.locator('[data-tab-qid="queue-main"] .tab-select-btn:visible').first().click();
  await page.locator('[data-tab-mode="organize"]:visible').first().click();
  await page.locator('[data-org-side="library"]:visible').first().click();
  const verify = async () => {
    // The full row spans the horizontally scrollable table; use an
    // actual visible filename cell rather than its offscreen midpoint.
    await page.locator("#lib-table:visible tbody tr td:nth-child(2)").first().click({ button: "right", position: { x: 5, y: 7 } });
    await page.getByRole("menuitem", { name: /Verify Integrity/ }).click();
  };
  await verify();
  await page.waitForFunction(() => window.__stressHarness.commandCalls.some(x => x.command === "integrity_verify_files"));
  await tray.click();
  const integrity = popup.locator(".bg-task-item").filter({ hasText: "Verify file integrity" });
  await integrity.getByRole("button", { name: "Pause", exact: true }).waitFor();
  await integrity.getByRole("button", { name: "Stop", exact: true }).waitFor();
  assert.equal(await toast.filter({ hasText: /Started|Already running|Integrity verification/ }).count(), 0);
  await tray.click();

  // An invisible outcome still needs a result. A Stop notification or
  // unknown task must never be announced as successful verification.
  await page.evaluate(() => {
    const h = window.__stressHarness;
    h.emit("background_task_finished", { task_type: "other", state: "completed", message: "not a verification" });
    h.emit("background_task_finished", { task_type: "integrity_verification", state: "canceled", message: "old result" });
    window.cacheLab.analysis("partial", "3 valid, 1 flagged", true);
  });
  await toast.filter({ hasText: "3 valid, 1 flagged" }).waitFor();
  assert.equal(await toast.filter({ hasText: /old result|not a verification/ }).count(), 0);
  assert.equal(await toast.filter({ hasText: /Integrity verification/ }).count(), 1);
  await page.evaluate(() => { window.cacheLab.rejectAnalysis = true; });
  await verify();
  await toast.filter({ hasText: /Could not start analysis.*No permission/ }).waitFor();
  assert.equal(await toast.filter({ hasText: /No permission/ }).count(), 1);
  async function dismissMessages() {
    const dismiss = page.getByRole("button", { name: "Dismiss message", exact: true });
    for (let i = 0; i < 6 && await dismiss.count(); i++) await dismiss.first().click();
    assert.equal(await dismiss.count(), 0);
  }
  await dismissMessages();
  await page.locator('[data-org-side="tasks"]:visible').first().click();
  await page.evaluate(() => window.cacheLab.analysis("completed", "4 valid"));
  const displayed = page.locator('[data-task-row="actual-analysis"][data-task-state="completed"]:visible');
  const cell = displayed.locator("[data-task-result]");
  await cell.scrollIntoViewIfNeeded();
  assert.match(await cell.innerText(), /4 valid/);
  // The inspector is an overlay in compact windows. Behind the inspector
  // is *not* visible feedback. Expose the result and prove it receives hits.
  if (await cell.evaluate(el => {
    const box = el.getBoundingClientRect();
    return Boolean(document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2)?.closest("#side-panel"));
  })) {
    await page.evaluate(() => window.cacheLab.analysis("completed", "3 valid", true));
    await toast.filter({ hasText: /^Integrity verification: 3 valid$/ }).waitFor();
    await dismissMessages();
    await page.locator("#btn-toggle-inspector:visible").first().click();
    await page.evaluate(() => window.cacheLab.analysis("completed", "4 valid"));
  }
  await cell.click({ trial: true });
  await page.evaluate(() => window.cacheLab.analysis("completed", "4 valid", true));
  await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  assert.equal(await toast.filter({ hasText: /4 valid/ }).count(), 0);
  await page.locator('[data-org-side="library"]:visible').first().click();
  await page.evaluate(() => window.cacheLab.analysis("completed", "5 valid", true));
  await toast.filter({ hasText: "5 valid" }).waitFor();
  if (page.viewportSize().width >= 1200) {
    await dismissMessages();
    await page.locator("#btn-tools-status:visible").click();
    const modal = page.locator("#modal-root:visible");
    const reinstall = modal.getByRole("button", { name: /Reinstall FFmpeg/ });
    await reinstall.click();
    await modal.locator("#tools-modal-dl-status").waitFor();
    await page.evaluate(() => window.cacheLab.finishDownload(true));
    await modal.getByRole("alert").filter({ hasText: "Fixture checksum mismatch" }).waitFor();
    assert.doesNotMatch(await modal.innerText(), /Reinstalled|Downloaded and verified/);
    await reinstall.click();
    await modal.locator("#tools-modal-dl-status").waitFor();
    await modal.getByRole("button", { name: "Done", exact: true }).click();
    await page.evaluate(() => window.cacheLab.finishDownload(true));
    await toast.filter({ hasText: "Fixture checksum mismatch" }).waitFor();
    assert.equal(await modal.count(), 0, "late outcome did not reopen Tools");
  }
}

async function verify(width, height) {
  const page = await browser.newPage({ viewport: { width, height } });
  page.setDefaultTimeout(4800);
  page.on("pageerror", e => errors.push(String(e)));
  await page.addInitScript(() => {
    localStorage.setItem("ms_auto_update_check", "false");
    localStorage.setItem("ms_show_status_bar", "true");
  });
  await page.route("**/*", async route => {
    const url = new URL(route.request().url());
    if (url.host === "media-shack.test") {
      if (url.pathname === "/ui/index.html") return route.fulfill({ contentType: "text/html", body: html });
      if (url.pathname === "/stress/mock-tauri.js") return route.fulfill({ contentType: "text/javascript", body: mock });
      const file = url.pathname.replace(/^\/ui\//, "/").replace(/^\/+/, "");
      if (/^[\w/-]+\.(?:js|css|woff2?|ico|svg|png)$/.test(file)) return route.fulfill({ path: "ui/dist/" + file });
    }
    return route.abort();
  });
  await page.goto("https://media-shack.test/ui/index.html?stress=1&size=smoke");
  const cache = page.locator("#st-cache-encrypt-images"), privacy = page.locator("#st-privacy-encrypt-images");
  const tray = page.locator("#btn-status-bg-tasks:visible").first();
  const popup = page.locator("#status-bg-tasks-popover");
  const check = expression => page.waitForFunction(expression);
  const sample = () => page.evaluate(() => window.cacheLab.sample());
  const settings = async () => {
    if (!await cache.isVisible()) await page.locator("#btn-open-settings-tab:visible").first().click();
    await cache.waitFor();
  };
  const writes = () => page.evaluate(() => window.__stressHarness.commandCalls.filter(x => x.command === "cache_set_encryption").length);
  try {
    await page.locator("#queue-rows [data-job-id]:visible").first().waitFor();
    await settings();
    await check(() => window.cacheLab.sample().disabled.every(d => !d));
    assert.deepEqual((await sample()).checked, [false, false]);
    assert.equal(await page.getByRole("switch", { name: "Encrypt preview cache", exact: true }).count(), 2);
    await page.getByRole("button", { name: "Download FFmpeg", exact: true }).first().click();
    await check(() => window.cacheLab.sample().label.includes("1 running"));
    await privacy.focus();
    await page.keyboard.press("Space");
    await check(() => window.cacheLab.sample().disabled.every(Boolean));
    assert.deepEqual((await sample()).checked, [false, false]);
    await page.evaluate(() => document.querySelector("#st-cache-encrypt-images").click());
    await check(() => window.cacheLab.sample().label.includes("2 running"));
    assert.deepEqual((await sample()).checked, [true, true]);
    assert.equal(await writes(), 1);
    await page.evaluate(() => {
      const lab = window.cacheLab;
      lab.record = true;
      const h = window.__stressHarness;
      h.emit("preview_task_status", { active: true, job_id: "single", file_name: "single.mp4" });
      h.emit("poster_warm_progress", { active: true, queue_id: "queue-main", done: 2, total: 9999, job_files: [] });
      h.queueTaskListResponse([], 220);
      h.emit("tasks_changed");
      setTimeout(() => lab.publish("running", 80), 30);
    });
    for (const id of ["shared", "main", "shared", "main"]) {
      await page.locator('[data-tab-qid="queue-' + id + '"] .tab-select-btn:visible').first().click();
    }
    await tray.click();
    await popup.waitFor();
    await popup.getByText(/80 MB of 100 MB/).waitFor();
    await page.evaluate(() => { window.cacheLab.unavailable = true; window.__stressHarness.emit("tasks_changed"); });
    await popup.getByText(/unavailable.*Retrying/).waitFor();
    await page.evaluate(() => { window.cacheLab.unavailable = false; });
    await popup.getByText(/unavailable.*Retrying/).waitFor({ state: "hidden" });
    if (process.env.MS_SHOT_DIR) await page.screenshot({ path: process.env.MS_SHOT_DIR + "/tasks-" + width + ".png" });
    const frames = await page.evaluate(() => { window.cacheLab.record = false; return window.cacheLab.frames; });
    assert.ok(frames.length > 10);
    assert.equal(frames.filter(f => !f.label?.includes("2 running")).length, 0, JSON.stringify(frames.filter(f => !f.label?.includes("2 running")).slice(0, 5)));
    for (const f of frames) {
      if (f.items.length) assert.deepEqual(f.items, ["Downloading FFmpeg", "Encrypting preview cache"]);
      if (f.checked.length) assert.ok(f.checked.every(Boolean) && f.disabled.every(Boolean));
    }
    assert.equal(await popup.getByText(/Running now|Last ran: Never/).count(), 0);
    const row = popup.locator(".bg-task-item").filter({ hasText: "Encrypting preview cache" });
    assert.equal(await popup.locator(".bg-task-item").filter({ hasText: "Downloading FFmpeg" }).getByRole("button").count(), 0);
    await row.getByRole("button", { name: "Pause", exact: true }).click();
    await check(() => window.cacheLab.sample().label.includes("1 running"));
    await popup.locator(".bg-task-item").filter({ hasText: "Encrypt preview cache" }).getByRole("button", { name: "Resume", exact: true }).click();
    await check(() => window.cacheLab.sample().label.includes("2 running"));
    await page.evaluate(() => window.cacheLab.publish("failed", 80));
    await check(() => window.cacheLab.sample().label.includes("1 running"));
    await tray.click();
    await settings();
    const privacyRow = page.locator(".settings-toggle-stack").filter({ has: privacy });
    await privacyRow.getByText("Temporary fixture read error").waitFor();
    assert.equal(await page.locator(".settings-toggle-stack [role=alert]").count(), 1);

    if (process.env.MS_SHOT_DIR) {
      await privacy.scrollIntoViewIfNeeded();
      await page.screenshot({ path: process.env.MS_SHOT_DIR + "/privacy-" + width + ".png" });
    }
    await privacyRow.getByRole("button", { name: "Retry" }).click();
    await check(() => window.cacheLab.sample().label.includes("2 running"));
    await page.evaluate(() => { window.cacheLab.publish("completed", 100); window.cacheLab.finishDownload(); });
    await check(() => window.cacheLab.sample().label.includes("Idle") && window.cacheLab.sample().disabled.every(d => !d));
    assert.equal(await writes(), 2);
    await cache.click();
    await check(() => window.cacheLab.sample().label.includes("1 running") && window.cacheLab.sample().checked.every(c => !c));
    await tray.click();
    await popup.locator(".bg-task-item").filter({ hasText: "Decrypting preview cache" }).getByRole("button", { name: "Stop", exact: true }).click();
    await tray.click();
    const cacheRow = page.locator(".settings-toggle-stack").filter({ has: cache });
    await cacheRow.getByText(/previous setting/).waitFor();
    await page.evaluate(() => { window.cacheLab.failWrite = true; });
    await cacheRow.getByRole("button", { name: "Retry" }).click();
    await cacheRow.getByText("Error: Fixture key unavailable").waitFor();
    assert.equal(await page.locator(".settings-toggle-stack [role=alert]").count(), 1);
    assert.deepEqual((await sample()).checked, [false, false]);
    assert.equal(await writes(), 4);
    assert.equal(await page.getByText(/Background generation is independent|cache encryption migration \(cache\)|Loading tab/i).count(), 0);
    await verifyCallers(page);
    assert.deepEqual(errors, []);
    console.log(JSON.stringify({ width, height, frames: frames.length, transientCountErrors: 0, noticeChecks: true, writes: 4, passed: true }));
  } catch (e) {
    console.error(JSON.stringify({ sample: await sample(), errors, tray: (await popup.textContent({timeout: 200}).catch(() => ""))?.slice(0, 480),
      settings: (await page.locator(".settings-toggle-stack").allTextContents()).map(x => x.slice(0, 150)).slice(-3) }));
    throw e;
  } finally { await page.close(); }
}

try {
  await verify(1320, 800);
  await verify(860, 640);
} finally { await browser.close(); }
