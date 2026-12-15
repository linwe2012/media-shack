// Production bundle + synthetic, in-memory Tauri bridge. No open port,
// filesystem dialogs, installed-font list or network traffic.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { readFile } from "node:fs/promises";
const { chromium } = createRequire(import.meta.url)("playwright-core");
const browser = await chromium.launch({ executablePath: process.env.CHROME_PATH, headless: true });
const html = (await readFile("ui/dist/index.html", "utf8"))
  .replace('<script type="module"', '<script src="/stress/mock-tauri.js"></script><script type="module"');
const mock = (await readFile("stress/mock-tauri.js", "utf8")).replace("smoke: 1000", "smoke: 40");
const errors = [];

async function mount(width, height, { privateWindow = false, ipc = mock } = {}) {
  const page = await browser.newPage({ viewport: { width, height } });
  page.setDefaultTimeout(5000);
  page.on("pageerror", e => errors.push(String(e)));
  await page.addInitScript(privateMode => {
    if (privateMode) Object.defineProperty(window, "__MEDIA_SHACK_UI_TEST__", { value: true });
    localStorage.setItem("ms_auto_update_check", "false");
    localStorage.setItem("ms_show_status_bar", "false");
  }, privateWindow);
  await page.route("**/*", async route => {
    const url = new URL(route.request().url());
    if (url.host === "media-shack.test") {
      if (url.pathname === "/ui/index.html") return route.fulfill({ contentType: "text/html", body: html });
      if (url.pathname === "/stress/mock-tauri.js") return route.fulfill({ contentType: "text/javascript", body: ipc });
      const file = url.pathname.replace(/^\/ui\//, "/").replace(/^\/+/, "");
      if (/^[\w/-]+\.(?:js|css|woff2?|ico|svg|png)$/.test(file)) {
        return route.fulfill({ path: "ui/dist/" + file });
      }
    }
    // Local fonts and an in-process bridge only. Broken poster loads are fine.
    if (url.host === "untrusted-font.test") errors.push("untrusted font request");
    return route.abort();
  });
  await page.goto("https://media-shack.test/ui/index.html?stress=1&size=smoke");
  await page.locator("#queue-rows [data-job-id]:visible").first().waitFor();
  return page;
}

async function fontTest(width, privateWindow) {
  const page = await mount(width, 720, { privateWindow });
  const read = () => page.evaluate(() => ({
    label: document.documentElement.dataset.uiFont,
    family: getComputedStyle(document.getElementById("btn-new-queue")).fontFamily,
    size: getComputedStyle(document.documentElement).getPropertyValue("--table-font-size"),
    saved: localStorage.getItem("ms_interface_font"),
  }));
  const control = page.getByRole("group", { name: "Interface Font" });
  const button = label => control.getByRole("button", { name: label, exact: true });
  const settings = async () => {
    if (!await control.isVisible()) await page.locator("#btn-open-settings-tab:visible").first().click();
    await control.waitFor();
  };
  const restart = async () => {
    await page.reload();
    await page.waitForFunction(() => document.documentElement.hasAttribute("data-ui-font"));
  };
  assert.match((await read()).family, /Media Shack Inter/);
  await settings();
  assert.equal(await button("Inter").getAttribute("aria-pressed"), "true");
  assert.equal(await control.getByRole("button").count(), privateWindow ? 2 : 4);
  if (privateWindow) {
    assert.equal(await page.evaluate(() => window.__stressHarness.commandCalls
      .some(c => c.command === "check_for_updates")), false);
  }
  const checks = privateWindow ? [["System UI", "system"]] :
    [["Verdana", "verdana"], ["Arial", "arial"], ["Inter", "inter"], ["System UI", "system"]];
  const original = await page.locator("#btn-new-queue").boundingBox();
  for (const [label, key] of checks) {
    await button(label).click();
    await page.evaluate(() => document.fonts.ready);
    const snapshot = await read();
    assert.equal(snapshot.label, key);
    assert.equal(snapshot.saved, key);
    assert.equal(snapshot.size, "11px");
    assert.match(snapshot.family, /PingFang SC/);
    assert(snapshot.family.toLowerCase().replaceAll('"', "").startsWith(
      key === "inter" ? "media shack inter" : key === "system" ? "system-ui" : key));
    assert.equal(await button(label).getAttribute("aria-pressed"), "true");
    const [ones, eights] = await page.evaluate(() => {
      const sample = document.createElement("span");
      sample.className = "tabular-nums";
      sample.style.cssText = "position:absolute;visibility:hidden;font-size:14px";
      document.body.append(sample);
      const widths = ["111111", "888888"].map(text => {
        sample.textContent = text;
        return sample.getBoundingClientRect().width;
      });
      sample.remove();
      return widths;
    });
    assert.equal(ones, eights, key + " must not kern columns of repeated digits");
    const b = await page.locator("#btn-new-queue").boundingBox();
    assert.equal(b.width, original.width);
    assert.equal(b.height, original.height);
    const overflow = await control.evaluate(el => [...el.querySelectorAll("button")].some(button =>
      button.scrollWidth > button.clientWidth + 1 || button.getBoundingClientRect().right > innerWidth
    ));
    assert(!overflow, "font choices must be reachable at " + width);
  }
  const table = page.getByRole("group", { name: "Table Font Size" });
  await table.getByRole("button", { name: "13px" }).click();
  await restart();
  assert.equal((await read()).label, "system");
  assert.equal((await read()).size, "13px");
  await settings();
  assert.equal(await button("System UI").getAttribute("aria-pressed"), "true");
  await page.evaluate(() => localStorage.setItem("ms_interface_font", "url(https://untrusted-font.test/x.woff2)"));
  await restart();
  assert.equal((await read()).label, "inter");
  assert.equal((await read()).size, "13px");
  assert.equal(await page.locator(".toast:visible").count(), 0);
  console.log("PASS: interface font, live layout, persistence, independent size and safe fallback", width, {privateWindow});
  await page.close();
}

async function updateSlotTest(width, count, platform) {
  // Leave the real controller, event subscription and all UI handlers in place.
  // Neither a real network check nor an installer is ever invoked.
  const ipc = mock.replace("  const jobs = [];",
    "  for (let i=2; i<" + count + "; i++) queues.push(makeQueue('more-'+i, 'Long queue name '+i, i));\n  const jobs = [];")
    .replace('    if (command === "get_snapshot") return snapshot;', [
      '    if (command === "check_for_updates") return new Promise(resolve => {',
      '      window.__finishCheck = (available=true) => {',
      '        delete window.__finishCheck;',
      '        resolve({ update_available:available, current_version:"0.5.4", latest_version:"2.0.0",',
      '          tag_name:"v2.0.0", asset_name:"synthetic", asset_url:"https://test.invalid/update",',
      '          release_notes:"", release_name:"Synthetic", asset_size:100, platform_label:"fixture" });',
      '      };',
      '    });',
      '    if (command === "download_and_install_update") return new Promise((_, reject) => {',
      '      window.__rejectInstall = () => { delete window.__rejectInstall; reject("Synthetic update failure"); };',
      '    });',
      '    if (command === "get_snapshot") return snapshot;',
    ].join("\n"));
  const page = await mount(width, 720, { ipc });
  const pill = page.locator("#btn-update-pill");
  await page.evaluate(platform => {
    document.body.classList.remove("os-other", "os-macos", "os-windows");
    document.body.classList.add("os-" + platform);
    if (platform === "windows") {
      // The actual decorum plugin adds three adjacent 46px controls.
      for (let i = 0; i < 3; i++) {
        const win = document.createElement("div");
        win.className = "decorum-tb-btn";
        document.getElementById("window-controls-slot").append(win);
      }
    }
  }, platform);
  await page.locator("#btn-open-settings-tab:visible").first().click();
  const checking = () => page.waitForFunction(() => !!window.__finishCheck);
  await checking();
  await page.evaluate(() => document.fonts.ready);
  const samples = [];
  const measure = async (name, busy, expected) => {
    const value = await page.evaluate(async () => {
      await new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));
      const plus = document.querySelector("#btn-new-queue");
      const pill = document.querySelector("#btn-update-pill");
      const label = document.querySelector("#lbl-update-pill");
      const slot = pill.parentElement;
      const hit = node => {
        const rect = node.getBoundingClientRect();
        return document.elementFromPoint(rect.x + rect.width / 2, rect.y + rect.height / 2);
      };
      const box = node => {
        const { x,y,width,height } = node.getBoundingClientRect();
        return [x,y,width,height];
      };
      return {
        plus: box(plus), arrow: getComputedStyle(plus).cursor,
        pill: box(pill), busy: pill.disabled, tooltip: pill.title, accessible: pill.getAttribute("aria-label"),
        text: label.textContent.trim(), overflow: pill.scrollWidth - pill.clientWidth,
        dragWidth: box(document.querySelector(".chrome-drag-spacer"))[2],
        plusHit: plus.contains(hit(plus)), updaterHit: pill.contains(hit(slot)),
        dragHit: slot.hasAttribute("data-tauri-drag-region") && hit(slot) === slot,
        fill: document.getElementById("update-pill-fill").style.width,
      };
    });
    samples.push({name, ...value});
    assert(value.dragWidth >= 28);
    assert.equal(value.arrow, "default");
    assert(value.plusHit, "New tab must remain clickable");
    assert.equal(value.busy, busy, name);
    if (!expected) {
      assert.equal(value.pill[2], 0);
      assert(value.dragHit, "hidden update slot is a window drag region");
    } else {
      if (!busy) assert(value.updaterHit, "ready/retry button must be clickable");
      assert(value.pill[2] > 0 && value.pill[0] > value.plus[0] + value.plus[2]);
      assert(value.overflow <= 1, "clipped updater: " + value.text);
      assert.match(value.tooltip, expected);
      assert.equal(value.accessible, value.tooltip);
    }
  };
  const ready = /Download v2\.0\.0, install, and restart Media Shack/;
  await measure("hidden", false);
  await page.evaluate(() => window.__finishCheck());
  await pill.waitFor();
  await measure("available", false, ready);
  await pill.click();
  await checking();
  await measure("checking", true, /Checking/);
  await page.evaluate(() => window.__finishCheck());
  await page.waitForFunction(() => !!window.__rejectInstall);
  await measure("start", true, /0%/);
  for (const [status, percent, expected] of [
    ["downloading", null, /Downloading/],
    ...[0, 1, 9, 10, 99, 100].map(n => ["downloading", n, new RegExp(n + "%")]),
    ["preparing", null, /Preparing/], ["installing", null, /Installing/], ["ready", 100, /installer ready/],
  ]) {
    await page.evaluate(([status, percent]) => window.__stressHarness.emit("update_download_progress",
      { status, percent, total_bytes: percent == null ? null : 100, downloaded_bytes: percent ?? 0 }
    ), [status, percent]);
    await measure(status + ":" + percent, true, expected);
    if (status === "downloading") {
      const last = samples.at(-1);
      assert.equal(last.fill, (percent ?? 0) + "%");
      assert.equal(last.text, percent == null ? "Update…" : percent + "%");
    }
  }
  await page.evaluate(() => window.__rejectInstall());
  await page.waitForFunction(() => !document.getElementById("btn-update-pill").disabled);
  await page.getByText("Synthetic update failure", { exact: false }).first().waitFor();
  await measure("failed/retry", false, ready);
  await page.getByRole("button", { name: "Check Now" }).click();
  await checking();
  await page.evaluate(() => window.__finishCheck(false));
  await pill.waitFor({ state:"hidden" });
  await measure("up-to-date", false);
  assert.equal(await page.evaluate(() => window.__stressHarness.commandCalls
    .filter(c => c.command === "download_and_install_update").length), 1);
  for (const sample of samples) {
    assert.deepEqual(sample.plus, samples[0].plus, sample.name + " must not move +");
    if (sample.pill[2]) assert.deepEqual(sample.pill, samples[1].pill, sample.name + " must not move updater");
  }
  console.log("PASS: fixed plus and update hit targets", { platform, width, count,
    phases: samples.length, plus: samples[0].plus, update: samples[1].pill });
  await page.close();
}

try {
  await updateSlotTest(820, 19, "windows");
  await updateSlotTest(820, 19, "macos");
  await updateSlotTest(1320, 19, "macos");
  await updateSlotTest(1320, 2, "windows");
  await fontTest(1320, false);
  await fontTest(820, false);
  await fontTest(820, true);
  assert.deepEqual(errors, []);
} finally {
  await browser.close();
}
