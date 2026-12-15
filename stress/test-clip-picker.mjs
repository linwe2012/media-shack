// Built Svelte app with in-memory IPC; no WebView, media files, or HTTP server required.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { readFile } from "node:fs/promises";
const { chromium } = createRequire(import.meta.url)("playwright-core");
const browser = await chromium.launch({ executablePath: process.env.CHROME_PATH, headless: true });
const errors = [];
const html = (await readFile("ui/dist/index.html", "utf8"))
  .replace('<script type="module"', '<script src="/stress/mock-tauri.js"></script><script type="module"');
const ipc = (await readFile("stress/mock-tauri.js", "utf8"))
  .replace("smoke: 1000", "smoke: 226")
  .replace("posters: true", "posters: false")
  .replace('    if (command === "get_snapshot") return snapshot;',`
    if (command === "playground_get_session") return null;
    if (command === "playground_probe_source") return {
      path: args.sourcePath, name: args.sourcePath.split("/").pop(),
      duration_secs: 40, codec: "h264", width: 1280, height: 720, size_bytes: 1000
    };
    if (command === "get_snapshot") return snapshot;`);
async function mount(width, height, scale, theme, testWindow = false) {
  const page = await browser.newPage({ viewport: { width, height }, deviceScaleFactor: scale, colorScheme: theme });
  page.setDefaultTimeout(5000);
  if (testWindow) {
    await page.addInitScript(() => {
      Object.defineProperty(window, "__MEDIA_SHACK_UI_TEST__", {value: true});
    });
  }
  page.on("pageerror", e => errors.push(String(e)));
  let requested = 0;
  await page.route("**/*", async (route) => {
    const u = new URL(route.request().url());
    if (u.host === "media-shack.test") {
      if (u.pathname === "/ui/index.html") return route.fulfill({contentType:"text/html",body:html});
      if (u.pathname === "/stress/mock-tauri.js") return route.fulfill({
        contentType: "text/javascript",
        body: testWindow ? ipc + "\ndelete window.__TAURI__.dialog;" : ipc,
      });
      const file = u.pathname.replace(/^\/ui\//, "/").replace(/^\/+/, "");
      if (/^[\w/-]+\.(?:js|css|woff2?|ico|svg|png)$/.test(file)) return route.fulfill({ path:"ui/dist/"+file });
    }
    if (u.pathname.includes("poster/")) ++requested;
    return route.abort();
  });
  await page.goto("https://media-shack.test/ui/index.html?stress=1&size=smoke");
  await page.locator("#queue-rows [data-job-id]:visible").first().waitFor();
  if (testWindow) {
    await page.locator("#btn-add-files").click();
    await page.getByText(/UI Test uses only synthetic clips/).first().waitFor();
    assert(await page.evaluate(() => {
      const files = new DataTransfer();
      files.items.add(new File(["synthetic"], "synthetic.mp4"));
      const drop = new DragEvent("drop", {dataTransfer: files, cancelable: true, bubbles: true});
      return !document.body.dispatchEvent(drop) && drop.defaultPrevented;
    }));
    await page.waitForTimeout(2700); // startup would otherwise poll after 2500ms
    const commands = await page.evaluate(() => window.__stressHarness.commandCalls.map(c => c.command));
    assert(!commands.includes("check_for_updates"));
    assert(!commands.includes("ocr_get_engine_status"));
    assert(!commands.some(cmd => /import_scan|import_real_paths/.test(cmd)));
    await page.close();
    console.log("PASS: private web entry point without native dialogs, drops or startup update requests");
    return;
  }
  await page.locator('[data-tab-mode="playground"]').first().click();
  const pg = page.locator("#mode-view-playground");
  const picker = pg.getByRole("button",{name:/Pick from Video List/});
  await pg.locator(".pg-clip-pill-btn").first().waitFor();
  const d = pg.getByRole("dialog", {name:"Pick Videos from Video List"});
  const open = async () => {
    return picker.evaluate(el => new Promise(resolve => {
      const t = performance.now();
      el.click();
      requestAnimationFrame(() => {
        const title = document.querySelector(".pg-picker-card-title");
        title?.getBoundingClientRect(); // First laid-out name, not network-idle or a Playwright wait.
        resolve(Math.round(performance.now() - t));
      });
    }));
  };
  return { page, picker, open, pg, d, requests: ()=>requested };
}
try {
  for (const [w,h,s,theme] of [[1320,780,2,"dark"],[820,520,1,"light"]]) {
    const {page, picker, open, pg, d, requests} = await mount(w,h,s,theme);
    const cacheWork = () => page.evaluate(() => window.__stressHarness.commandCalls.filter(
      ({command}) => command === "warm_tab_posters" || command === "get_job_poster_preview"
    ).length);
    const initialGenerationCount = await cacheWork();
    const before = requests();
    const time = await open();
    await d.waitFor();
    const report = await d.evaluate(el=>{
      const grid=el.querySelector(".pg-picker-grid");
      const b=q=>{const {x,y,width,height}=el.querySelector(q).getBoundingClientRect();return [x,y,width,height].map(Math.round);};
      return {title:b(".pg-picker-card-title"),card:b(".pg-picker-card"),grid:b(".pg-picker-grid"),footer:b(".pg-picker-foot"),scroll:grid.scrollHeight,styles:getComputedStyle(grid).gridTemplateRows.slice(0,42),titleText:el.querySelector(".pg-picker-card-title").textContent.trim(),count:el.querySelectorAll(".pg-picker-card").length};
    });
    console.log({w,h,time,requested:requests()-before,...report});
    if (process.env.PICKER_SHOTS) await d.screenshot({path:process.env.PICKER_SHOTS+"-"+w+".png"});
    const input = d.getByRole("searchbox");
    assert.equal(report.count, 226);
    assert(report.card[3] >= 110 && report.title[1] + report.title[3] <= report.card[1] + report.card[3]);
    assert(report.scroll > report.grid[3] && report.grid[1] + report.grid[3] <= report.footer[1]);
    assert(report.footer[1] + report.footer[3] < h);
    assert(await input.evaluate(el => el === document.activeElement));
    const cards = d.locator(".pg-picker-card");
    assert(await cards.first().getByText("In Playground").isVisible());
    await page.waitForFunction(() => document.querySelector(".pg-picker-thumb img[src]"));
    const thumbStats = await d.evaluate(el => {
      const grid = el.querySelector(".pg-picker-grid").getBoundingClientRect();
      const thumbs = Array.from(el.querySelectorAll(".pg-picker-thumb img"));
      const visible = thumbs.filter(img => {
        const r = img.getBoundingClientRect();
        return r.bottom > grid.top && r.top < grid.bottom;
      });
      return [thumbs.filter(i => i.hasAttribute("src")).length, visible.length];
    });
    assert.equal(thumbStats[0],thumbStats[1]);
    assert(thumbStats[0] > 0 && thumbStats[0] < 20);
    // Geometry alone can pass for text clipped by another layer. Read the
    // actual pixels of the first filename with all poster requests failing.
    const titlePng = await cards.first().locator(".pg-picker-card-title").screenshot();
    const contrast = await page.evaluate(async encoded => {
      const data = Uint8Array.from(atob(encoded), c => c.charCodeAt(0));
      const frame = await createImageBitmap(new Blob([data], {type:"image/png"}));
      const canvas = document.createElement("canvas");
      canvas.width = frame.width;
      canvas.height = frame.height;
      const ctx = canvas.getContext("2d");
      ctx.drawImage(frame, 0, 0);
      const pixels = ctx.getImageData(0, 0, frame.width, frame.height).data;
      frame.close();
      let min = 255, max = 0;
      for (let i = 0; i < pixels.length; i += 4) {
        min = Math.min(min, pixels[i]);
        max = Math.max(max, pixels[i]);
      }
      return max - min;
    }, titlePng.toString("base64"));
    assert(contrast > 40, "filename must be painted, not just present in DOM");
    await page.keyboard.press("Tab"); // Select All
    await page.keyboard.press("Tab"); // Clear is disabled, then the first card.
    assert(await cards.first().evaluate(el => document.activeElement === el));
    await page.keyboard.press("Tab");
    await page.keyboard.press("Space");
    assert.equal(await cards.nth(1).getAttribute("aria-pressed"),"true");
    await d.locator(".pg-picker-grid").evaluate(el => el.scrollTop = el.scrollHeight);
    await cards.last().getByText("SENTINEL-LAST-FILE-000226.mkv").waitFor();
    await cards.last().click();
    assert.equal(await cards.last().getAttribute("aria-pressed"),"true");
    await input.fill("h264");
    await d.getByRole("button",{name:"Select All (226)"}).waitFor();
    assert.equal(await d.locator(".pg-picker-grid").evaluate(el => el.scrollTop),0);
    await input.fill("Not a matching movie");
    await d.getByText("No matching videos in the active tab.").waitFor();
    await input.fill("SENTINEL");
    assert.equal(await cards.count(),1);
    assert.equal(await cards.first().getAttribute("aria-pressed"),"true");
    assert.equal(await cacheWork(), initialGenerationCount, "browsing clips must not generate posters");
    await d.getByRole("button",{name:"Add to Playground (2)"}).click();
    assert(await picker.evaluate(el => document.activeElement === el));
    assert.equal(await pg.locator(".pg-clip-pill-btn").count(),3);
    await open();
    assert.equal(await input.inputValue(),"");
    assert.equal(await d.locator(".pg-picker-in-badge").count(),3);
    assert.equal(await d.locator(".pg-picker-grid").evaluate(el => el.scrollTop),0);
    await input.fill("clip-000001.mkv");
    await cards.first().click(); // Activate existing, not duplicate.
    await d.getByRole("button",{name:"Add to Playground (1)"}).click();
    assert.equal(await pg.locator(".pg-clip-pill-btn").count(),3);
    assert((await pg.locator('.pg-clip-pill-btn[aria-selected="true"]').getAttribute("title")).endsWith("clip-000001.mkv"));
    await open();
    await page.keyboard.press("Escape");
    assert.equal(await d.count(),0);
    assert(await picker.evaluate(el => document.activeElement === el));
    await open();
    await cards.nth(3).click();
    await page.locator('[data-tab-qid="queue-shared"] .tab-select-btn').first().evaluate(el => el.click());
    await page.locator('.tab-item.active[data-tab-qid="queue-shared"]').waitFor();
    await page.locator('[data-tab-mode="playground"]').first().click();
    await picker.waitFor();
    assert.equal(await d.count(),0);
    await open();
    assert.equal(await cards.count(),25);
    assert(await d.getByRole("button",{name:"Add to Playground (0)"}).isDisabled());
    assert.equal(await page.locator(".toast:visible").count(),0);
    console.log("PASS: filter, keyboard, scroll, existing clips, cancel, reopen and queue isolation",w);
    await page.close();
  }
  await mount(1320, 780, 1, "dark", true);
  assert.deepEqual(errors,[]);
} finally {await browser.close();}
