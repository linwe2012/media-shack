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
        key, permanent_confirmation: localStorage.getItem("smb:permanently") ? "permanently"
          : localStorage.getItem("smb:share:"+key) ? "share"
          : window.__smbRememberSession ? "session" : null,
      }};
    }
    if (command === "reset_permanent_replace_confirmations") {
      window.__smbRememberSession = false;
      for (const key of Object.keys(localStorage)) if (key.startsWith("smb:")) localStorage.removeItem(key);
      return;
    }
    if (command === "replace_original_with_completed_output") {
      if (localStorage.getItem("current-output-test")) {
        if (!args.reviewToken) throw "REPLACE_REVIEW:aa11:Use the current output at '/mock/current.mkv' (128 bytes)?";
        if (args.reviewToken==="aa11") throw "REPLACE_REVIEW:bb22:Use the current output at '/mock/current.mkv' (256 bytes)?";
        if (args.reviewToken!=="bb22") throw Error("Wrong output review token");
        localStorage.removeItem("current-output-test");
      }
      const scope=args.backupScope;
      if (scope) {
        if (args.keepBackup || !args.permanentDelete || !scope.permanent_confirmation)
          throw Error("Invalid remembered permanent choice");
        if (localStorage.getItem("smb-worker-review")==="share") {
          localStorage.removeItem("smb-worker-review");
          throw "REPLACE_SHARE_REVIEW:The share or size changed.";
        }
        if (localStorage.getItem("smb-worker-review")==="yes") {
          localStorage.removeItem("smb-worker-review");
          throw "REPLACE_REVIEW:abcd:Original source changed";
        }
        if (scope.remember) {
          if (scope.permanent_confirmation === "session") window.__smbRememberSession = true;
          if (scope.permanent_confirmation === "permanently") localStorage.setItem("smb:permanently","yes");
          if (scope.permanent_confirmation === "share") localStorage.setItem("smb:share:"+scope.key,"yes");
        }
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
    const again = () => dialog.getByRole("checkbox",{name:"Don't ask again for permanent replacement"});
    const perm = dialog.getByRole("checkbox",{name:"Permanently delete original"});
    const permanent = dialog.getByRole("button",{name:"Replace & Delete Permanently",exact:true});
    const cancel = dialog.getByRole("button",{name:"Cancel",exact:true});
    const latest = () => page.evaluate(() => window.__stressHarness.commandCalls.filter(c=>c.command==="replace_original_with_completed_output").at(-1).args);
    const reloadQueue = async () => {
      await page.reload();
      await page.locator("#btn-strip-queue:visible").first().waitFor();
      if (!await page.locator('#qp-table-wrap tr[data-job-id="stress-000001"]:visible').count()) {
        await page.locator("#btn-strip-queue:visible").first().click();
      }
    };
    const chooseScope = async (label, kind) => {
      await openReplace(); await permanent.waitFor();
      assert.equal(await perm.isChecked(), true);
      assert.equal(await perm.isDisabled(), true);
      assert.equal(await again().isChecked(), false);
      await again().check();
      for (const scope of ["This session","Permanently","On this share"]) {
        assert.equal(await dialog.getByRole("button",{name:scope,exact:true}).count(), 1);
      }
      await dialog.getByRole("button",{name:label,exact:true}).click();
      const prev = await count();
      await permanent.click();
      await page.waitForFunction((expected)=>window.__stressHarness.commandCalls.filter(c=>c.command==="replace_original_with_completed_output").length===expected,prev+1);
      assert.equal((await latest()).backupScope.permanent_confirmation, kind);
      assert.equal((await latest()).backupScope.remember, true);
      assert.equal((await latest()).permanentDelete, true);
      await settle();
    };
    const expectBypass = async (scope, share) => {
      const prev = await count();
      await openReplace();
      await page.waitForFunction((expected)=>window.__stressHarness.commandCalls.filter(c=>c.command==="replace_original_with_completed_output").length===expected,prev+1);
      assert.equal(await dialog.isVisible(), false);
      assert.deepEqual((await latest()).backupScope,
        {key:share,larger:false,remember:false,permanent_confirmation:scope});
      assert.equal((await latest()).permanentDelete,true);
      assert.equal((await latest()).keepBackup,false);
      await settle();
    };
    await settle();
    // The normal confirmation was disabled. A distinct file arriving between
    // selection and staging needs an actionable, file-bound choice in place.
    await page.evaluate(()=>localStorage.setItem("current-output-test","true"));
    const beforeCurrent = await count();
    await openReplace();
    await dialog.getByText(/Use the current output.*128 bytes/).waitFor();
    await cancel.click();
    await settle();
    assert.equal(await count(),beforeCurrent+1);
    await openReplace();
    const acceptCurrent = dialog.getByRole("button",{name:"Replace anyway",exact:true});
    await acceptCurrent.click();
    await dialog.getByText(/Use the current output.*256 bytes/).waitFor();
    assert.equal((await latest()).reviewToken,"aa11");
    await acceptCurrent.click();
    await page.waitForFunction(()=>localStorage.getItem("current-output-test")===null);
    assert.equal((await latest()).reviewToken,"bb22");
    assert.equal((await latest()).permanentDelete,false);
    assert.equal((await latest()).keepBackup,false);
    assert.equal(await count(),beforeCurrent+4);
    await settle();
    console.log("Current-output override: cancel, stale choice, fresh choice and exact disposition OK",viewport);
    await setMode("smb");
    await page.evaluate(()=>localStorage.setItem("share-a:normal","legacy-backup"));
    await openReplace(); await permanent.waitFor();
    await again().check();
    await dialog.getByRole("button",{name:"Permanently",exact:true}).click();
    await cancel.click();
    assert.equal(await page.evaluate(()=>localStorage.getItem("smb:permanently")),null);
    await chooseScope("This session","session");
    await expectBypass("session","share-a");
    await reloadQueue();
    await openReplace(); await permanent.waitFor(); await cancel.click();

    await chooseScope("On this share","share");
    await reloadQueue(); await expectBypass("share","share-a");
    await page.evaluate(()=>localStorage.setItem("smb-worker-review","yes"));
    await openReplace(); await dialog.getByText(/Original source changed/).waitFor(); await cancel.click();
    await page.evaluate(()=>localStorage.setItem("smb-worker-review","share"));
    await openReplace(); await permanent.waitFor();
    await dialog.getByText(/share, file size, or saved choice changed/).waitFor();
    await cancel.click();
    await setMode("elsewhere");
    await openReplace(); await permanent.waitFor(); await cancel.click();

    await chooseScope("Permanently","permanently");
    await reloadQueue();
    await expectBypass("permanently","share-b");
    await setMode("smb"); await expectBypass("permanently","share-a");
    await setMode("unknown"); await openReplace();
    await dialog.getByRole("button",{name:"Replace & Keep Backup",exact:true}).waitFor();
    assert.equal(await again().isDisabled(), true);
    await cancel.click();
    await page.locator("#btn-open-settings-tab:visible").first().click();
    await page.getByRole("button",{name:"Reset permanent replacement confirmations",exact:true}).click();
    await page.waitForFunction(()=>localStorage.getItem("smb:permanently")===null);
    await setMode("smb");
    await reloadQueue();
    await openReplace(); await permanent.waitFor(); await cancel.click();
    assert.deepEqual(errors,[]);
    console.log("Permanent Replace scopes: cancel, session, share, durable global, reset, changed and unknown mounts",viewport);
    await page.close();
  }
} finally { await browser.close(); }
