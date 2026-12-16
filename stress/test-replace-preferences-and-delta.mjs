// Production Tauri shell with synthetic IPC. No access to media or OS dialogs.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { readFile } from "node:fs/promises";

const require = createRequire(import.meta.url);
const { chromium } = require("playwright-core");
const chromiumPath = process.env.CHROME_PATH ?? await require("@sparticuz/chromium").default.executablePath();
const browser = await chromium.launch({ executablePath: chromiumPath, headless: true });
const errors = [];
const html = (await readFile("ui/dist/index.html", "utf8"))
  .replace('<script type="module"', '<script src="/stress/mock-tauri.js"></script><script type="module"');
const mock = (await readFile("stress/mock-tauri.js", "utf8"))
  .replace("smoke: 1000", "smoke: 40")
  .replace('if (replaceFixture && N > 0)', `
    if (N > 1) {
      Object.assign(jobs[1], {
        status: "needs_attention",
        error_stage: "publishing",
        error_message: "Synthetic publish fixture",
        staged_path: "/mock/synthetic/staged.mkv",
        staged_bytes: 1048576,
      });
    }
    if (replaceFixture && N > 0)`)
  .replaceAll("jobs[N - 1].", "jobs[0].")
  .replace('    if (command === "get_snapshot") return snapshot;', `
    if (command === "replace_original_with_completed_output") {
      return { ...jobs.find(j => j.id === args.jobId), cleanup_outcome: "trashed" };
    }
    if (command === "get_sample_comparison_pair") {
      const png="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%22200%22%20height=%22100%22%3E%3Crect%20width=%22200%22%20height=%22100%22%20fill=%22gray%22/%3E%3C/svg%3E";
      return { orig_data_url:png,enc_data_url:png,delta_data_url:args.includeDelta?png:null,mae_pct:1,psnr_db:35 };
    }
    if (command === "dequeue_jobs") return new Promise((resolve, reject) => {
      window.removalLab = { args, finish(blocked) {
        if (blocked) reject("Encoded output changed. No file was removed.");
        else {
          jobs.find(j => j.id === args.jobIds[0]).status = "listed";
          resolve(1);
        }
      } };
    });
    if (command === "get_staged_output_info") {
      const j = jobs.find(j => j.id === args.jobId);
      return { job_id: j.id, source_path: j.source_path, destination_path: j.destination_path,
        staged_path: j.staged_path, staged_bytes: j.staged_bytes, staged_exists: true,
        target_exists: false, source_exists: true, error_stage: j.error_stage,
        error_message: j.error_message };
    }
    if (command === "get_snapshot") return snapshot;`);

try {
  for (const viewport of [{ width: 1320, height: 800 }, { width: 860, height: 640 }]) {
    const page = await browser.newPage({ viewport });
    page.setDefaultTimeout(5000);
    page.on("pageerror", error => errors.push(String(error)));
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
    await page.goto("https://media-shack.test/ui/index.html?stress=1&size=smoke&replace=1");
    await page.locator("#btn-strip-queue:visible").first().click();
    const menu = async (id, name) => {
      const row = page.locator(`#qp-table-wrap tr[data-job-id="stress-00000${id}"]:visible`);
      const more = row.locator(".qp-row-menu-trigger");
      await more.scrollIntoViewIfNeeded();
      await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
      await more.press("Enter");
      const action = page.getByRole("menuitem", { name, exact: true });
      try {
        await action.click();
      } catch (error) {
        console.error("Expected action:", name, "Row:", await row.innerText(),
          "Menu:", await page.getByRole("menu").allTextContents());
        throw error;
      }
    };
    await menu(2, "Compare Staged");
    const dialog = page.getByRole("dialog");
    const delta = dialog.getByRole("checkbox", {name: "Show Delta"});
    await delta.waitFor();
    assert.equal(await page.locator("#app").evaluate(el => el.inert), true);
    const preview = dialog.locator(".compare-grid").first();
    const b = await preview.boundingBox();
    assert(b);
    await page.mouse.move(b.x+20,b.y+30);
    await page.mouse.down();
    await page.mouse.move(8, viewport.height-100,{steps:12});
    await page.mouse.up();
    assert.equal(await page.evaluate(() => {
      const s=window.getSelection();
      return s?.containsNode(document.querySelector("#app"),true);
    }),false,"the table may not be involved in a comparison drag");
    await delta.focus();
    await page.keyboard.press("Space");
    assert.equal(await delta.isChecked(),false);
    await page.keyboard.press("Escape");
    await dialog.waitFor({state:"hidden"});
    assert.equal(await page.locator("#app").evaluate(el => el.inert),false);

    const openReplace = async () => {
      const row=page.locator('#qp-table-wrap tr[data-job-id="stress-000001"]:visible');
      const direct=row.getByRole("button",{name:"Replace",exact:true});
      if (await direct.isVisible()) await direct.click();
      else await menu(1,"Replace Original");
    };
    const count = () => page.evaluate(() => window.__stressHarness.commandCalls.filter(c=>c.command==="replace_original_with_completed_output").length);
    const dontAsk = () => dialog.getByRole("checkbox",{name:/Don't ask again/});
    const confirm = dialog.getByRole("button",{name:"Replace & Move to Trash",exact:true});
    await openReplace();
    await dontAsk().check();
    await dialog.getByRole("button",{name:"Forever",exact:true}).click();
    await dialog.getByRole("button",{name:"Cancel",exact:true}).click();
    assert.equal(await count(),0);
    assert.equal(await page.evaluate(()=>localStorage.getItem("ms_confirm_replace_original")),null);
    await openReplace();
    await dontAsk().check();
    await dialog.getByRole("button",{name:"Forever",exact:true}).click();
    await confirm.click();
    await page.waitForFunction(()=>localStorage.getItem("ms_confirm_replace_original")==="false");
    assert.equal(await count(),1);
    await openReplace();
    await page.waitForFunction(()=>window.__stressHarness.commandCalls.filter(c=>c.command==="replace_original_with_completed_output").length===2);
    await page.reload();
    await page.locator("#btn-strip-queue:visible").first().click();
    await openReplace();
    await page.waitForFunction(()=>window.__stressHarness.commandCalls.filter(c=>c.command==="replace_original_with_completed_output").length===1);
    assert.deepEqual(errors,[]);
    console.log("Compare background inert and keyboard responsive; confirmed Replace preference persisted and bypassed cold/warm",viewport);
    await page.close();
  }
} finally { await browser.close(); }
