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

try {
  await fontTest(1320, false);
  await fontTest(820, false);
  await fontTest(820, true);
  assert.deepEqual(errors, []);
} finally {
  await browser.close();
}
