// Mounted production controls with synthetic catalog + task events. Never touch real files.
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
    if (command === "duplicates_run_scan") {
      const state = window.duplicateFixture;
      const id = "scan-" + ++state.count;
      fire("catalog_dup_progress", {task_id:id,state:"running",pct:17,phase:"Checking images"});
      if (state.count===1) {
        // Queue/permit cancellation can race with the command acknowledgement.
        fire("catalog_dup_progress", {task_id:id,state:"canceled",pct:0});
      }
      return {id};
    }
    if (command === "duplicate_comparison_frame") {
      const f=window.duplicateFixture;
      f.frames.push(args);
      if (f.holdFrame) {
        f.holdFrame=false;
        await new Promise(resolve=>{ f.releaseFrame=resolve; });
      }
      if (f.failure===args.target.file_key) {
        f.failure=null;
        throw new Error("Synthetic decode failure");
      }
      const canvas=document.createElement("canvas");
      canvas.width=8;
      canvas.height=8;
      return Uint8Array.from(atob(canvas.toDataURL("image/jpeg").split(",")[1]),c=>c.charCodeAt(0)).buffer;
    }
    if (command === "duplicates_list_groups") {
      const f = window.duplicateFixture;
      f.reads++;
      const kind=args.matchKind || "equivalent_stream";
      if (f.holdRead) {
        f.holdRead=false;
        await new Promise(resolve=> {f.releaseRead=resolve;});
      }
      if (f.failRead) { f.failRead=false; throw new Error("Synthetic read interrupted"); }
      const make=(i)=>({
        entry:{file_key:"k"+i,asset_id:"a"+i,location_id:"loc"+i,volume_id:"vol",os_file_id:"id"+i,filename:"clip"+i+".mp4",path:"/generated/clip"+i+".mp4",
          media_type:"video",size_bytes:50+i,duration_secs:10*i,is_online:true,integrity_status:"verified"},
        suggested_keep:i===1,keep_reason:i===1?"Primary":"Manual review"
      });
      return [{group_id:"dup-"+kind,match_kind:kind,confidence:0.93,
        estimated_savings_bytes:100,members:[make(1),make(2),make(3)],
        edges:[{id:"e1",file_key_a:"k1",file_key_b:"k2",match_kind:kind,confidence:0.93},
          {id:"e2",file_key_a:"k1",file_key_b:"k3",match_kind:kind,confidence:0.93}]}];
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
    await page.addInitScript(()=> {
      const f=window.duplicateFixture={reads:0,count:0,frames:[],revoked:[]};
      const revoke=URL.revokeObjectURL.bind(URL);
      URL.revokeObjectURL=url=>{f.revoked.push(url);revoke(url);};
    });
    await page.goto("https://media-shack.test/ui/index.html?stress=1&size=smoke");
    await page.locator('[data-tab-mode="organize"]').click();
    const side=page.locator('[data-org-side="catalog_dups"]');
    await side.click();
    const panel=page.locator("#view-duplicates");
    const scan=panel.locator("#btn-dup-scan");
    const chooseFilter=async name=>{
      await panel.locator(".ms-select-btn").click();
      await page.locator(".ms-select-opt").getByText(name,{exact:true}).click();
    };
    const detail=panel.locator("#dup-detail-pane");
    await detail.getByText("Group (equivalent_stream)").waitFor();
    const frames=detail.locator("#dup-compare-frames");
    const compare=frames.locator("#btn-dup-sync-load");
    const left=frames.getByLabel("Left comparison copy");
    const right=frames.getByLabel("Right comparison copy");
    const time=frames.locator("#dup-sync-ts");
    const calls=()=>page.evaluate(()=>window.duplicateFixture.frames);
    await right.selectOption("k3");
    assert.equal(await time.getAttribute("max"),"9.9","timestamp cannot exceed the shorter clip");
    await page.evaluate(()=>{window.duplicateFixture.holdFrame=true;});
    await compare.click();
    await page.waitForFunction(()=>typeof window.duplicateFixture.releaseFrame==="function");
    assert(await compare.isDisabled());
    await left.selectOption("k2");
    assert.equal(await time.getAttribute("max"),"19.9");
    await compare.click();
    assert.equal((await calls()).length,1,"a changed pair must not start a second decoder yet");
    await page.evaluate(()=>window.duplicateFixture.releaseFrame());
    await frames.getByAltText("Comparison frame for clip3.mp4").waitFor();
    assert.deepEqual((await calls()).map(c=>c.target.file_key),["k1","k2","k3"]);
    assert.equal((await calls())[2].target.edge_id,"e2");
    assert((await calls()).every(c=>!("mediaPath" in c) && !("path" in c.target)));
    assert.equal(await frames.getByAltText("Comparison frame for clip1.mp4").count(),0);
    const oldUrls=await frames.locator("img").evaluateAll(imgs=>imgs.map(img=>img.src));
    assert.equal(oldUrls.length,2);
    await time.press("ArrowRight");
    assert.equal(await frames.locator("img").count(),0);
    const revoked=await page.evaluate(()=>window.duplicateFixture.revoked);
    assert(oldUrls.every(url=>revoked.includes(url)));
    await page.evaluate(()=>{window.duplicateFixture.failure="k3";});
    await compare.click();
    await frames.getByRole("alert").filter({hasText:/clip3.mp4.*Synthetic decode failure/}).waitFor();
    assert.equal(await frames.locator("img").count(),0,"one failed side must not leave a misleading partial pair");
    await compare.click();
    await frames.getByAltText("Comparison frame for clip2.mp4").waitFor();
    assert.deepEqual((await calls()).slice(-2).map(c=>c.timestampSecs),[0.1,0.1]);
    await left.selectOption("k3");
    assert.equal(await right.inputValue(),"k2","choosing the other side swaps the two copies");
    assert.equal(await frames.locator("img").count(),0);
    const selected=detail.locator(".dup-copy-chk:checked");
    assert.equal(await selected.count(),0);
    const send=(id,state,extra={})=>page.evaluate(({id,state,extra})=>
      window.__stressHarness.emit("catalog_dup_progress",{task_id:id,state,...extra}),
      {id,state,extra});
    await scan.click();
    assert(await scan.isEnabled(),"Stopped duplicate scan must be restartable");
    await side.getByText("Stopped",{exact:true}).waitFor();
    await scan.click();
    assert(await scan.isDisabled());
    await send("scan-1","canceled");
    await send("scan-1","failed");
    assert(await scan.isDisabled(),"old task events cannot enable a new running scan");
    await send("scan-2","completed",{pct:100,reduced_coverage_buckets:8});
    await panel.locator("#dup-prog-detail").getByText(/sampled|sampling/i).waitFor();
    assert(await scan.isEnabled());
    await send("scan-2","running",{pct:4});
    assert(await scan.isEnabled(),"late progress cannot resurrect a finished task");

    await chooseFilter("Exact (BLAKE3)");
    await detail.getByText("Group (exact)").waitFor();
    assert.equal(await selected.count(),2);
    await detail.locator('.dup-copy-chk[value="k2"]').uncheck();
    await page.evaluate(()=> window.__stressHarness.emit("duplicates_changed",{}));
    await page.waitForFunction(()=>document.querySelector("#lbl-dup-summary").textContent.includes("groups"));
    assert.equal(await selected.count(),1,"refresh must not re-arm an unchecked Trash selection");

    await page.evaluate(()=> { window.duplicateFixture.failRead=true; });
    await chooseFilter("Perceptual Video");
    await detail.getByText(/Synthetic read interrupted/).waitFor();
    await detail.getByRole("button",{name:"Retry"}).click();
    await detail.getByText("Group (perceptual)").waitFor();
    assert.equal(await selected.count(),0);
    await page.evaluate(()=> {window.duplicateFixture.holdRead=true;});
    await chooseFilter("Exact (BLAKE3)");
    await page.waitForFunction(()=>typeof window.duplicateFixture.releaseRead==="function");
    await chooseFilter("All match types");
    await page.evaluate(()=>{
      const f=window.duplicateFixture;
      f.old=[];
      new MutationObserver(()=>{
        if(document.querySelector("#dup-detail-pane")?.innerText.includes("Group (exact)"))f.old.push("stale");
      }).observe(document.querySelector("#dup-detail-pane"),{subtree:true,childList:true,characterData:true});
      f.releaseRead();
    });
    await detail.getByText("Group (equivalent_stream)").waitFor();
    assert.deepEqual(await page.evaluate(()=>window.duplicateFixture.old),[]);
    assert.equal(await selected.count(),0);
    await scan.click();
    assert(await scan.isDisabled());
    await page.evaluate(()=>{
      const h=window.__stressHarness;
      h.setTaskFixtures([{id:"scan-3",task_type:"duplicate_similarity_scan",state:"canceled",
        progress_pct:0,category:"duplicates",priority:3,throughput_label:"",resource_kind:"cpu"}]);
      h.emit("tasks_changed");
    });
    await side.getByText("Stopped",{exact:true}).waitFor();
    assert(await scan.isEnabled(),"a stopped task must release Scan even without a final worker event");
    await scan.click();
    await send("scan-4","failed",{label:"Synthetic scan failure"});
    await panel.getByText("Synthetic scan failure").waitFor();
    assert(await scan.isEnabled());
    assert.deepEqual(errors, []);
    console.log(viewport.width, "duplicates: cancel/restart, stale progress, sampling, filter race, checked copies, retry OK");
    await page.close();
  }
} finally {
  await browser.close();
}
