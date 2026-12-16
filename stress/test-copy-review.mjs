// Mounted production UI with synthetic IPC. No access to the real filesystem.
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
  .replace("if (replaceFixture && N > 0)", `
    if (N > 1) Object.assign(jobs[0],{
      status:"completed",cleanup_outcome:"kept",output_bytes:4096,destination_path:"/mock/encoded/clip.mkv",
    });
    if (N > 1) Object.assign(jobs[1],{
      status:"needs_attention",error_stage:"exact_copy_review",error_message:"Matching copies found",
      staged_path:"/mock/staged/clip.mkv",staged_bytes:4096,
    });
    if (replaceFixture && N > 0)`)
  .replace('    if (command === "get_snapshot") return snapshot;', `
    if (command === "get_staged_output_info") {
      const job=jobs.find(j=>j.id===args.jobId);
      return {job_id:job.id,source_path:job.source_path,source_exists:true,
        destination_path:job.destination_path,target_exists:job.status==="completed",error_stage:job.error_stage,
        error_message:job.error_message,staged_path:job.staged_path,staged_exists:Boolean(job.staged_path),staged_bytes:4096};
    }
    if (command === "prepare_staged_copy_review") {
      return {token:"synthetic-plan",rows:["/mock/a/clip.mkv","/mock/b/clip.mkv"].map(path=>({
        path,replace_blocked:null,delete_blocked:null,
      }))};
    }
    if (command === "apply_staged_copy_review") {
      if (args.token !== "synthetic-plan") throw new Error("Wrong review");
      return args.choices.map(row=>({...row,error:null,backup_path:row.disposition==="replace"?row.path+".orig":null}));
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
    await page.goto("https://media-shack.test/ui/index.html?stress=1&size=smoke");
    await page.locator("#btn-strip-queue:visible").first().click();
    const dialog=page.getByRole("dialog");
    const row=page.locator('tr[data-job-id="stress-000002"]:visible');
    const renderRow=async(target)=>{
      await target.waitFor();
      await target.scrollIntoViewIfNeeded();
      await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
    };
    const open=async()=>{
      await renderRow(row);
      const direct=row.locator("button:visible").filter({hasText:/^Resolve…$/});
      if (await direct.isVisible()) await direct.click();
      else {
        await row.locator(".qp-row-menu-trigger").press("Enter");
        try {
          await page.getByRole("menuitem",{name:"Resolve…",exact:true}).click({timeout:5000});
        } catch (err) {
          console.error("Expected Resolve action", await row.innerText(),
            await page.getByRole("menu").allTextContents());
          throw err;
        }
      }
      await dialog.getByText("Review Matching Copies",{exact:true}).waitFor();
    };
    const a=dialog.getByRole("combobox",{name:"Disposition for /mock/a/clip.mkv"});
    const b=dialog.getByRole("combobox",{name:"Disposition for /mock/b/clip.mkv"});
    const apply=dialog.getByRole("button",{name:"Apply choices",exact:true});
    const calls=()=>page.evaluate(()=>window.__stressHarness.commandCalls
      .filter(entry=>entry.command==="apply_staged_copy_review").map(entry=>entry.args.choices));
    await open();
    assert.equal(await a.inputValue(),"keep");
    assert.equal(await b.inputValue(),"keep");
    assert.equal(await apply.isDisabled(),true);
    await a.selectOption("replace");
    await dialog.getByRole("button",{name:"Close",exact:true}).click();
    assert.deepEqual(await calls(),[]);
    await open();
    await a.selectOption("replace");
    await apply.click();
    await dialog.getByRole("list",{name:"Results"}).waitFor();
    assert.deepEqual((await calls()).at(-1),[{path:"/mock/a/clip.mkv",disposition:"replace"}]);
    await dialog.getByRole("button",{name:"Close",exact:true}).click();
    await open();
    await a.selectOption("replace"); await b.selectOption("replace");
    await apply.click();
    await dialog.getByRole("list",{name:"Results"}).waitFor();
    assert.deepEqual((await calls()).at(-1),[
      {path:"/mock/a/clip.mkv",disposition:"replace"},{path:"/mock/b/clip.mkv",disposition:"replace"},
    ]);
    await dialog.getByRole("button",{name:"Close",exact:true}).click();
    await open();
    await b.selectOption("delete"); await apply.click();
    await dialog.getByText(/Moved to Trash/).waitFor();
    assert.deepEqual((await calls()).at(-1),[{path:"/mock/b/clip.mkv",disposition:"delete"}]);
    await dialog.getByRole("button",{name:"Close",exact:true}).click();
    const completed=page.locator('tr[data-job-id="stress-000001"]:visible');
    await renderRow(completed);
    const replace=completed.locator("button:visible").filter({hasText:/^Replace$/});
    if (await replace.isVisible()) await replace.click();
    else {
      await completed.locator(".qp-row-menu-trigger").press("Enter");
      await page.getByRole("menuitem",{name:"Replace",exact:true}).click();
    }
    await a.waitFor();
    assert.equal(await a.inputValue(),"keep");
    assert.equal(await dialog.getByRole("button",{name:/Delete Permanently/}).count(),0,
      "completed duplicate uses the same chooser without a second legacy prompt");
    assert.deepEqual(errors,[]);
    console.log("Per-copy defaults, cancel, replace one, replace both and explicit Delete",viewport);
    await page.close();
  }
} finally { await browser.close(); }
