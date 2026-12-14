// npm run build; start stress/server.py on STRESS_PORT, then use the Chromium
// and NODE_PATH setup from test-tab-views.mjs. This fixture never loads media.
import { createRequire } from "node:module";
import assert from "node:assert/strict";
const { chromium } = createRequire(import.meta.url)("playwright-core");
const browser = await chromium.launch({ executablePath: process.env.CHROME_PATH, headless: true });
const port = process.env.STRESS_PORT ?? 4494;
const route = "http://127.0.0.1:" + port + "/ui/index.html?stress=1&size=smoke";
const test = async (colorScheme, deviceScaleFactor, reducedMotion) => {
  const page = await browser.newPage({
    colorScheme, deviceScaleFactor, reducedMotion, viewport: { width: 1440, height: 850 },
  });
  page.setDefaultTimeout(6000);
  const errors = [];
  page.on("pageerror", e => errors.push(String(e)));
  await page.route("**/stress/mock-tauri.js", async request => {
    const response = await request.fetch();
    const body = (await response.text()).replace("smoke: 1000", "smoke: 24")
      .replace("const file =", 'const file = i === 0 ? "東京影视 · 東京 07.mkv" :');
    await request.fulfill({ response, body });
  });
  await page.goto(route);
  const row = page.locator("#queue-rows .tc-row:visible").first();
  await row.waitFor();
  const file = row.locator(".job-name").first();
  assert.match(await file.innerText(), /東京影视/);
  await page.evaluate(async () => { await document.fonts.ready; });
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("DOM.enable");
  await cdp.send("CSS.enable");
  const { root } = await cdp.send("DOM.getDocument");
  const { nodeId } = await cdp.send("DOM.querySelector", {
    nodeId: root.nodeId, selector: "#queue-rows .tc-row:not([hidden]) .job-name",
  });
  const { fonts } = await cdp.send("CSS.getPlatformFontsForNode", { nodeId });
  console.log("Actual glyph sources:", fonts.map(f => f.familyName + ": " + f.glyphCount));
  assert(fonts.some(f => f.isCustomFont && f.glyphCount > 0 && f.familyName.includes("Inter")));
  const type = await page.evaluate(() => {
    const first = document.querySelector("#queue-rows .tc-row:not([hidden])");
    const digits = [...first.querySelectorAll("td[data-col]")].filter(x => ["duration", "size", "bitrate"].includes(x.dataset.col));
    const width = text => {
      const sample = document.createElement("span");
      sample.className = "tabular-nums";
      sample.style.cssText = "position:absolute;visibility:hidden;font-size:14px";
      sample.textContent = text;
      document.body.append(sample);
      const w = sample.getBoundingClientRect().width;
      sample.remove();
      return w;
    };
    return {
      loaded: [...document.fonts].some(f => f.family.includes("Media Shack Inter") && f.status === "loaded"),
      family: getComputedStyle(first.querySelector(".job-name")).fontFamily,
      features: getComputedStyle(first.querySelector(".job-name")).fontFeatureSettings,
      widths: [width("111111"), width("888888")],
      cells: digits.map(td => [td.dataset.col, td.clientWidth, td.scrollWidth, getComputedStyle(td).fontVariantNumeric]),
      rowHeight: first.getBoundingClientRect().height,
      body: getComputedStyle(document.body).backgroundColor,
    };
  });
  console.log(colorScheme, deviceScaleFactor, reducedMotion, JSON.stringify(type));
  assert(type.loaded && type.family.includes("Media Shack Inter"));
  assert.equal(type.widths[0], type.widths[1]);
  assert.equal(type.cells.length, 3);
  for (const [name, visible, required, variant] of type.cells) {
    assert(visible > 0 && required <= visible + 1, "clipped " + name);
    assert.equal(variant, "tabular-nums");
  }
  if (process.env.TEXT_SHOTS) {
    await page.screenshot({path: process.env.TEXT_SHOTS + "/" + colorScheme + deviceScaleFactor + "-" + reducedMotion + ".png"});
  }
  const trigger = page.locator("#btn-enc-columns");
  const menu = page.locator("#lbl-enc-columns [role=menu]");
  const advanced = page.locator("#btn-toggle-advanced");
  const motion = async (el, key, ms) => {
    const values = await el.evaluate(e => {
      const c = getComputedStyle(e);
      return [c.animationName, parseFloat(c.animationDuration) * 1000];
    });
    if (reducedMotion === "reduce") assert.equal(values[0], "none");
    else assert.deepEqual(values, [key, ms]);
  };
  await trigger.click();
  await motion(menu, "ms-menu-in", 110);
  await menu.focus();
  await menu.press("Escape");
  await menu.waitFor({state: "hidden"});
  await trigger.evaluate(btn => { btn.click(); btn.click(); btn.click(); btn.click(); });
  assert.equal(await trigger.getAttribute("aria-expanded"), "false");
  await advanced.click();
  await motion(page.locator("#advanced-drawer"), "ms-sidebar-in", 240);
  await advanced.click();
  assert.equal(await advanced.getAttribute("aria-expanded"), "false");
  await page.locator("#btn-open-settings-tab").click();
  await motion(page.locator(".settings-card").first(), "ms-card-in", 340);
  assert.deepEqual(errors, []);
  await page.close();
};
try {
  for (const scheme of ["light", "dark"]) {
    for (const scale of [1, 2]) await test(scheme, scale, "no-preference");
  }
  await test("dark", 1, "reduce");
  console.log("PASS: offline font, mixed names, numeric widths, menu, Escape, drawer, settings and reduced motion");
} finally {
  await browser.close();
}
