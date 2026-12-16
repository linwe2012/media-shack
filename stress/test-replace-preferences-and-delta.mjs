// Production Tauri shell with synthetic IPC. No access to media or OS dialogs.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { readFile } from "node:fs/promises";
import { execFileSync } from "node:child_process";

const require = createRequire(import.meta.url);
const { chromium } = require("playwright-core");
const chromiumPath = process.env.CHROME_PATH ?? await require("@sparticuz/chromium").default.executablePath();
const browser = await chromium.launch({ executablePath: chromiumPath, headless: true });
const errors = [];
const fixtureVideo=execFileSync(process.env.FFMPEG_BIN ?? "ffmpeg",[
  "-v","error","-f","lavfi","-i","testsrc2=size=160x96:rate=8:duration=1",
  "-c:v","libvpx","-f","webm","pipe:1",
]);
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
    if (command === "get_replace_original_capabilities") {
      const mode=localStorage.getItem("smb-test-mode");
      if (mode==="unknown") throw Error("Cannot inspect mount");
      if (!mode) return {supports_trash:true,trash_note:null};
      const key=mode==="elsewhere" ? "share-b" : "share-a";
      return {supports_trash:false, replace_backup:{
        key, smaller_or_equal:localStorage.getItem(key+":normal")==="yes",
        larger:localStorage.getItem(key+":larger")==="yes",
      }};
    }
    if (command === "replace_original_with_completed_output") {
      if (args.permanentDelete && localStorage.getItem("smb-test-mode")) {
        throw "REPLACE_REVIEW:abcd:This comparison checked sampled bytes, not the entire files.";
      }
      const scope=args.backupScope;
      if (scope) {
        if (!args.keepBackup || args.permanentDelete) throw Error("Invalid remembered choice");
        if (localStorage.getItem("smb-worker-review")==="share") {
          localStorage.removeItem("smb-worker-review");
          throw "REPLACE_SHARE_REVIEW:The share or size changed.";
        }
        if (localStorage.getItem("smb-worker-review")==="yes") {
          localStorage.removeItem("smb-worker-review");
          throw "REPLACE_REVIEW:abcd:Original source changed";
        }
        if (scope.remember) localStorage.setItem(scope.key+(scope.larger?":larger":":normal"),"yes");
      }
      return { ...jobs.find(j => j.id === args.jobId), cleanup_outcome: args.keepBackup ? "kept" : "trashed" };
    }
    if (command === "get_sample_comparison_pair") {
      const png="data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%22200%22%20height=%22100%22%3E%3Crect%20width=%22200%22%20height=%22100%22%20fill=%22gray%22/%3E%3C/svg%3E";
      return { orig_data_url:png,enc_data_url:png,delta_data_url:args.includeDelta?png:null,mae_pct:1,psnr_db:35 };
    }
    if (command === "get_job_comparison_availability") {
      const j=jobs.find(j=>j.id===args.jobId);
      return { job_id:j.id, job_status:j.status, is_encoding:j.status==="encoding",
        source_path:j.source_path,encoded_path:j.destination_path,original_available:true,
        encoded_available:true,can_compare:true,duration_secs:1 };
    }
    if (command === "get_staged_output_info") {
      const j = jobs.find(j => j.id === args.jobId);
      return { job_id: j.id, source_path: j.source_path, destination_path: j.destination_path,
        staged_path: j.staged_path, staged_bytes: j.staged_bytes, staged_exists: true,
        target_exists: false, source_exists: true, error_stage: j.error_stage,
        error_message: j.error_message };
    }
    if (command === "get_snapshot") {
      if(localStorage.getItem("smb-test-mode")==="larger") {
        jobs[0].output_bytes=jobs[0].input_bytes+1_000_000;
      }
      return snapshot;
    }`);

try {
  for (const viewport of [{ width: 1320, height: 800 }, { width: 860, height: 640 }]) {
    const page = await browser.newPage({ viewport, userAgent:"Windows Media Shack synthetic browser" });
    page.setDefaultTimeout(5000);
    await page.addInitScript(() => {
      // Stock default already skips ordinary confirmations. Simulate a user
      // who previously opted in, then changes their mind from the dialog.
      if (!sessionStorage.getItem("replace-fixture-seeded")) {
        sessionStorage.setItem("replace-fixture-seeded","1");
        localStorage.setItem("ms_confirm_replace_original","true");
        localStorage.setItem("ms_confirm_replace_larger","true");
      }
    });
    page.on("pageerror", error => errors.push(String(error)));
    await page.route("**/*", route => {
      const url = new URL(route.request().url());
      if (url.host === "preview.localhost") {
        const range = /^bytes=(\d+)-(\d*)$/.exec(route.request().headers().range ?? "");
        const headers = {"access-control-allow-origin":"*", "accept-ranges":"bytes"};
        if (range) {
          const first=Number(range[1]), last=Math.min(fixtureVideo.length-1,range[2] ? Number(range[2]) : fixtureVideo.length-1);
          if (first>last) return route.fulfill({status:416, headers:{"content-range":`bytes */${fixtureVideo.length}`}});
          return route.fulfill({status:206, contentType:"video/webm",body:fixtureVideo.subarray(first,last+1),
            headers:{...headers,"content-range":`bytes ${first}-${last}/${fixtureVideo.length}`}});
        }
        return route.fulfill({contentType:"video/webm",body:fixtureVideo,headers});
      }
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

    const tableSelection=()=>page.evaluate(()=> Array.from(document.querySelectorAll("#qp-table-wrap tr.selected[data-job-id]"),el=>el.dataset.jobId));
    const checked=()=>page.evaluate(()=> Array.from(document.querySelectorAll("#qp-table-wrap tr[data-job-id] input:checked"),el=>el.closest("tr").dataset.jobId));
    const beforeSelected=await tableSelection(), beforeChecked=await checked();
    const directDelta=page.locator('#qp-table-wrap tr[data-job-id="stress-000001"]:visible').getByRole("button",{name:"Delta",exact:true});
    if (await directDelta.isVisible()) await directDelta.click();
    else await menu(1,"Delta");
    await dialog.getByText("Live Delta Window (Finished Output)",{exact:true}).waitFor();
    const liveDelta=dialog.locator("#lp-pane-delta:visible");
    await liveDelta.waitFor();
    assert.equal(await dialog.getByRole("button",{name:"RGB Diff",exact:true}).getAttribute("aria-pressed"),"true");
    // The desktop protocol can fall back from direct video to decoded frames in this harness.
    let d;
    for (let attempt=0; attempt<20 && !d; attempt++) {
      await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
      d=await liveDelta.boundingBox();
    }
    assert(d,"Live Delta pane must be visible after decoder startup/fallback");
    await page.mouse.move(d.x+d.width/2,d.y+d.height/2);
    await page.mouse.down();
    await page.mouse.move(8, viewport.height-150,{steps:16});
    await page.mouse.up();
    assert.deepEqual(await tableSelection(),beforeSelected);
    assert.deepEqual(await checked(),beforeChecked);
    assert.equal(await page.evaluate(()=>window.getSelection()?.containsNode(document.querySelector("#app"),true)),false);
    const seek=dialog.getByRole("slider",{name:"Seek video comparison timestamp"});
    await seek.focus();
    await page.keyboard.press("Home");
    const step=await seek.evaluate(el=>Number(el.step));
    await page.keyboard.press("ArrowRight");
    assert(Math.abs(await seek.evaluate(el=>el.valueAsNumber)-step)<1e-6);
    await page.keyboard.press("Escape");
    await dialog.waitFor({state:"hidden"});
    const restoredRow=page.locator('#qp-table-wrap tr[data-job-id="stress-000001"]:visible');
    const checkRow=restoredRow.locator("input[type=checkbox]");
    const wasChecked=await checkRow.isChecked();
    await checkRow.click();
    assert.equal(await checkRow.isChecked(),!wasChecked);

    await menu(1,"Delete Output…");
    assert.equal(await dialog.getByRole("checkbox").count(),0,"standalone Delete Output has no saved-skip checkbox");
    await dialog.getByRole("button",{name:"Cancel",exact:true}).click();

    await menu(1,"Delete Source Video…");
    await dialog.getByRole("button",{name:"Move to Trash",exact:true}).waitFor();
    assert.equal(await dialog.getByRole("checkbox").count(),0,"Delete Source has no saved-skip checkbox");
    await dialog.getByRole("button",{name:"Cancel",exact:true}).click();

    await menu(1,"Delete Output Permanently & Remove…");
    await dialog.getByRole("button",{name:"Delete Permanently & Remove",exact:true}).waitFor();
    assert.equal(await dialog.getByRole("checkbox").count(),0,"Permanently delete and remove has no saved-skip checkbox");
    await dialog.getByRole("button",{name:"Cancel",exact:true}).click();

    const openReplace = async () => {
      const row=page.locator('#qp-table-wrap tr[data-job-id="stress-000001"]:visible');
      const direct=row.getByRole("button",{name:"Replace",exact:true});
      if (await direct.isVisible()) await direct.click();
      else await menu(1,"Replace");
    };
    const count = () => page.evaluate(() => window.__stressHarness.commandCalls.filter(c=>c.command==="replace_original_with_completed_output").length);
    const dontAsk = () => dialog.getByRole("checkbox",{name:/Don't ask again/});
    const confirm = dialog.getByRole("button",{name:"Replace & Move to Trash",exact:true});
    await openReplace();
    try { await confirm.waitFor(); } catch (error) { console.error("dialog",await dialog.allTextContents(),"calls",await page.evaluate(()=>window.__stressHarness.commandCalls.slice(-12))); throw error; }
    await dontAsk().check();
    await dialog.getByRole("button",{name:"Forever",exact:true}).click();
    await dialog.getByRole("button",{name:"Cancel",exact:true}).click();
    assert.equal(await count(),0);
    assert.equal(await page.evaluate(()=>localStorage.getItem("ms_confirm_replace_original")),"true");
    await openReplace();
    await dontAsk().check();
    await dialog.getByRole("button",{name:"Forever",exact:true}).click();
    await confirm.click();
    await page.waitForFunction(()=>localStorage.getItem("ms_confirm_replace_original")==="false");
    assert.equal(await count(),1);
    await openReplace();
    await page.waitForFunction(()=>window.__stressHarness.commandCalls.filter(c=>c.command==="replace_original_with_completed_output").length===2);
    await page.reload();
    await page.locator("#btn-strip-queue:visible").first().waitFor();
    if (!await page.locator('#qp-table-wrap tr[data-job-id="stress-000001"]:visible').count()) {
      await page.locator("#btn-strip-queue:visible").first().click();
    }
    await openReplace();
    await page.waitForFunction(()=>window.__stressHarness.commandCalls.filter(c=>c.command==="replace_original_with_completed_output").length===1);
    assert.deepEqual(errors,[]);
    console.log("Compare background inert and keyboard responsive; confirmed Replace preference persisted and bypassed cold/warm",viewport);

    const settle = () => page.waitForTimeout(175); // dispatch log precedes mock completion and in-flight unlock
    const setMode = (value) => page.evaluate((value)=>localStorage.setItem("smb-test-mode",value),value);
    const again = () => dialog.getByRole("checkbox",{name:/Don't ask again on this share/});
    const keep = dialog.getByRole("button",{name:"Replace & Keep Backup",exact:true});
    const latest = () => page.evaluate(() => window.__stressHarness.commandCalls.filter(c=>c.command==="replace_original_with_completed_output").at(-1).args);
    await settle();
    await setMode("smb");
    await openReplace();
    try { await keep.waitFor(); } catch (error) {
      console.error("SMB modal/calls:", await dialog.allTextContents(), await page.evaluate(()=>window.__stressHarness.commandCalls.slice(-6))); throw error;
    }
    assert.equal(await again().isEnabled(),true);
    await again().check();
    await dialog.getByRole("button",{name:"Cancel",exact:true}).click();
    assert.equal(await page.evaluate(()=>localStorage.getItem("share-a:normal")),null);
    await openReplace(); await again().check(); await keep.click();
    await page.waitForFunction(()=>localStorage.getItem("share-a:normal")==="yes");
    assert.deepEqual((await latest()).backupScope,{key:"share-a",larger:false,remember:true});
    assert.equal((await latest()).permanentDelete,false);
    await settle();
    await openReplace();
    await page.waitForFunction(()=>window.__stressHarness.commandCalls.filter(c=>c.command==="replace_original_with_completed_output").length===3);
    assert.deepEqual((await latest()).backupScope,{key:"share-a",larger:false,remember:false});
    await page.reload();
    await page.locator("#btn-strip-queue:visible").first().waitFor();
    if (!await page.locator('#qp-table-wrap tr[data-job-id="stress-000001"]:visible').count()) {
      await page.locator("#btn-strip-queue:visible").first().click();
    }
    await openReplace();
    await page.waitForFunction(()=>window.__stressHarness.commandCalls.filter(c=>c.command==="replace_original_with_completed_output").length===1);
    assert.equal((await latest()).keepBackup,true);
    await settle();
    await page.evaluate(()=>localStorage.setItem("smb-worker-review","yes"));
    await openReplace();
    await dialog.getByText(/Original source changed/).waitFor();
    await dialog.getByRole("button",{name:"Cancel",exact:true}).click();
    await page.evaluate(()=>localStorage.setItem("smb-worker-review","share"));
    await openReplace();
    await keep.waitFor();
    await dialog.getByText(/share, file size, or saved choice changed/).waitFor();
    assert.equal(await again().isDisabled(),true);
    await dialog.getByRole("button",{name:"Cancel",exact:true}).click();
    await setMode("elsewhere"); await openReplace(); await keep.waitFor();
    assert.equal(await again().isChecked(),false);
    await dialog.getByRole("checkbox",{name:"Permanently delete original"}).check();
    assert.equal(await again().isDisabled(),true);
    await dialog.getByRole("button",{name:"Replace & Delete Permanently",exact:true}).click();
    await dialog.getByText(/sampled bytes, not the entire files/).waitFor();
    await dialog.getByRole("button",{name:"Keep Backup Instead",exact:true}).click();
    await page.waitForFunction(()=>window.__stressHarness.commandCalls
      .filter(c=>c.command==="replace_original_with_completed_output").at(-1)?.args.keepBackup===true);
    assert.equal((await latest()).permanentDelete,false);
    assert.equal((await latest()).backupScope,null);
    await settle();
    await setMode("unknown"); await openReplace(); await keep.waitFor();
    assert.equal(await again().isDisabled(),true);
    await dialog.getByRole("button",{name:"Cancel",exact:true}).click();
    await setMode("larger"); await page.reload();
    await page.locator("#btn-strip-queue:visible").first().waitFor();
    if (!await page.locator('#qp-table-wrap tr[data-job-id="stress-000001"]:visible').count()) {
      await page.locator("#btn-strip-queue:visible").first().click();
    }
    await openReplace();
    await dialog.getByRole("button",{name:"Replace Anyway & Keep Backup",exact:true}).waitFor();
    assert.equal(await dialog.getByRole("checkbox",{name:/larger outputs on this share/}).isChecked(),false);
    await dialog.getByRole("button",{name:"Cancel",exact:true}).click();
    assert.deepEqual(errors,[]);
    console.log("SMB: backup by default; canceled consent not saved; share/restart/larger isolation, unknown capability and worker review passed",viewport);
    await page.close();
  }
} finally { await browser.close(); }
