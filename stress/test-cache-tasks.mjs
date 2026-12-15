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
    finishDownload() { release({ downloaded: ["FFmpeg"], failed: [], catalog }); },
    async invoke(command, args) {
      if (command === "cache_get_overview") return { categories: [], total_bytes: 1, total_items: 6, preferences: { ...preferences } };
      if (command === "get_resource_catalog") return catalog;
      if (command === "download_resource") return new Promise(resolve => { release = resolve; });
      if (command === "tasks_list" && lab.unavailable) throw Error("temporarily unavailable");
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
    assert.deepEqual(errors, []);
    console.log(JSON.stringify({ width, height, frames: frames.length, transientCountErrors: 0, writes: 4, passed: true }));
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
