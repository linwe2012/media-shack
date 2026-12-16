// Mounted production controls with synthetic history. Never touch real files.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { readFile } from "node:fs/promises";
const require = createRequire(import.meta.url);
const { chromium } = require("playwright-core");
const executablePath = process.env.CHROME_PATH ?? await require("@sparticuz/chromium").default.executablePath();
const browser = await chromium.launch({ executablePath, headless: true });
const html = (await readFile("ui/dist/index.html", "utf8"))
  .replace('<script type="module"', '<script src="/stress/mock-tauri.js"></script><script type="module"');
const mock = (await readFile("stress/mock-tauri.js", "utf8")).replace("smoke: 1000", "smoke: 20")
  .replace('    if (command === "get_snapshot") return snapshot;', `
    if (command === "organize_list_history") {
      const h = window.historyFixture;
      h.reads++;
      if (h.failRead) {
        h.failRead = false;
        throw new Error("Synthetic read interrupted");
      }
      return Array.from({length:125}, (_, i) => ({
        id:"op-"+i, summary:"Operation "+i, created_at:5000-i,
        state: i===0 || (i===124 && h.left===0) ? "undone" : "partial",
        entry_count:3, pending_count:i===0 ? 0 : i===124 ? h.left : 1,
        undone_at:9999,
      }));
    }
    if (command === "organize_undo") {
      const h = window.historyFixture;
      h.ids.push(args.operationId);
      if (h.ids.length === 1) {
        await new Promise(resolve => { h.finish = resolve; });
        h.left = 1;
        return {succeeded:1, failed:1, errors:["Original path occupied. Move the other file first."]};
      }
      h.left = 0;
      h.failRead = true;
      return {succeeded:1, failed:0, errors:[]};
    }
    if (command === "get_snapshot") return snapshot;`);

try {
  for (const viewport of [{ width: 1320, height: 800 }, { width: 860, height: 640 }]) {
    const page=await browser.newPage({viewport});
    const errors=[];
    page.on("pageerror", error=>errors.push(String(error)));
    await page.route("**/*",route=>{
      const url=new URL(route.request().url());
      if (url.host!=="media-shack.test") return route.abort();
      if (url.pathname==="/ui/index.html") return route.fulfill({contentType:"text/html",body:html});
      if (url.pathname==="/stress/mock-tauri.js") return route.fulfill({contentType:"text/javascript",body:mock});
      const file=url.pathname.replace(/^\/ui\//,"/").replace(/^\/+/, "");
      if (/^[\w/-]+\.(?:js|css|woff2?|ico|svg|png)$/.test(file)) return route.fulfill({path:"ui/dist/"+file});
      return route.abort();
    });
    page.setDefaultTimeout(6500);
    await page.addInitScript(() => { window.historyFixture={reads:0, ids:[], left:2, failRead:true}; });
    await page.goto("https://media-shack.test/ui/index.html?stress=1&size=smoke");
    await page.locator('[data-tab-mode="organize"]').click();
    await page.locator('[data-org-side="batch"]').click();
    await page.locator("#btn-org-mode-history").click();
    const controls = page.locator("#org-controls-panel");
    const button = name => controls.getByRole("button", {name, exact:true});
    const rows = page.locator("#org-preview-wrap tbody tr");
    const old = rows.filter({hasText:"Operation 124"});
    const first = rows.filter({has:page.getByRole("cell",{name:"Operation 0",exact:true})});
    const ids = () => page.evaluate(() => window.historyFixture.ids);
    await controls.getByText(/Synthetic read interrupted/).waitFor();
    assert.equal(await page.locator("#btn-org-preview").isVisible(), false);
    await button("Retry").click();
    await first.waitFor();
    assert.equal(await first.getByRole("button").count(), 0);
    assert.equal(await rows.count(), 50);
    await button("Next").click();
    await button("Next").click();
    await old.waitFor();
    assert.equal(await rows.count(), 25);
    const undo = old.getByRole("button");
    await undo.click();
    await page.waitForFunction(() => typeof window.historyFixture.finish === "function");
    assert(await undo.isDisabled());
    assert(await rows.first().getByRole("button").isDisabled());
    assert.deepEqual(await ids(), ["op-124"]);
    await page.evaluate(() => window.historyFixture.finish());
    await controls.getByText(/Original path occupied/).waitFor();
    await old.getByText(/1 left/).waitFor();
    assert(await undo.isEnabled());
    await undo.click();
    await controls.getByText(/Synthetic read interrupted/).waitFor();
    await controls.getByText("1 undone", {exact:true}).waitFor();
    assert(await undo.isDisabled());
    assert.deepEqual(await ids(), ["op-124", "op-124"]);
    await button("Retry").click();
    await old.getByText("undone", {exact:true}).waitFor();
    assert.equal(await undo.count(), 0);
    assert.deepEqual(await ids(), ["op-124", "op-124"]);
    assert.deepEqual(errors, []);
    console.log(viewport.width, "history: initial retry, 125 operations, partial undo, refresh-only retry OK");
    await page.close();
  }
} finally {
  await browser.close();
}
