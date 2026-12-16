// Actual production Svelte interactions with synthetic deterministic IPC.
// Real media writes, ordering and safety are verified by the core fixture.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { readFile } from "node:fs/promises";
const require = createRequire(import.meta.url);
const { chromium } = require("playwright-core");
const executablePath = process.env.CHROME_PATH ?? await require("@sparticuz/chromium").default.executablePath();
const root = process.env.TEST_DIST ?? "ui/dist";
const html = (await readFile(root + "/index.html","utf8"))
  .replace('<script type="module"','<script src="/stress/mock-tauri.js"></script><script type="module"');
const mock = (await readFile("stress/mock-tauri.js","utf8")).replace('    if (command === "get_snapshot") return snapshot;', `
    const clips = window.__editClips ||= { "queue-shared": [] };
    const steps = window.__editSteps ||= {};
    const calls = window.__editCalls ||= [];
    if (command === "get_snapshot") return structuredClone(snapshot);
    if (command === "playground_get_session") return null;
    if (command === "playground_probe_source") {
      return { path: args.sourcePath, name: args.sourcePath.split("/").pop(), duration_secs: 40,
        width: 1280, height: 720, size_bytes: 1000, codec: "h264" };
    }
    if (command === "edit_workspace_clips") return [...(clips[args.queueId] || [])];
    if (command === "edit_queue_steps") return structuredClone(steps[args.queueId] || []);
    if (command === "edit_forward_jobs" || command === "forward_resources_to_tab") {
      calls.push({ command, args });
      const throughModal = command === "forward_resources_to_tab";
      if (throughModal && args.newTabMode !== "edit") throw Error("Wrong modal destination");
      const tab = args.targetQueueId ? queues.find(q => q.id === args.targetQueueId)
          : { ...makeQueue(throughModal ? "fixture-edit-forward" : "fixture-edit-new",
              throughModal ? args.newTabName : "New Edit",queues.length), tab_type:"edit" };
      if (!args.targetQueueId) { queues.push(tab); snapshot.tab_meta[tab.id] = {}; }
      clips[tab.id] = [...new Set([...(clips[tab.id] || []),...args.jobIds.map(id => mainJobs.find(j => j.id===id).source_path)])];
      return tab;
    }
    if (command === "edit_move_clip") {
      calls.push({ command,args });
      clips[args.queueId] = clips[args.queueId].filter(p => p !== args.path);
      clips[args.targetQueueId] = [...(clips[args.targetQueueId] || []),args.path];
      return;
    }
    if (command === "edit_queue_add") {
      calls.push({command,args});
      const list = steps[args.req.queue_id] ||= [];
      list.push({id:"step-"+list.length,status:list.length ? "waiting" : "running",request:args.req,result:null,error:null});
      fire("edit_queue_changed",{queue_id:args.req.queue_id});
      return;
    }
    if (command === "edit_queue_stop" || command === "edit_queue_clear" || command === "edit_queue_retry") {
      calls.push({command,args});
      if(command === "edit_queue_clear") steps[args.queueId] = [];
      else for (const step of steps[args.queueId]) step.status = command === "edit_queue_stop" ? "stopped" : "waiting";
      fire("edit_queue_changed",{queue_id:args.queueId});
      return;
    }
  `);
const browser = await chromium.launch({ executablePath, headless:true, args:["--no-sandbox"] });
try {
  for (const viewport of [{width:1280,height:760},{width:860,height:560}]) {
    const page=await browser.newPage({viewport,reducedMotion:"reduce"});
    page.setDefaultTimeout(8000);
    const errors=[];
    page.on("pageerror", e => errors.push(String(e)));
    await page.route("**/*",route=>{
      const url = new URL(route.request().url());
      if(url.host!=="media-shack.test") return route.abort();
      if(url.pathname==="/ui/index.html") return route.fulfill({contentType:"text/html",body:html});
      if(url.pathname==="/stress/mock-tauri.js") return route.fulfill({contentType:"text/javascript",body:mock});
      const file=url.pathname.replace(/^\/ui\//,"").replace(/^\/+/, "");
      return /^[\w/-]+\.(?:js|css|woff2?|ico|svg|png)$/.test(file) ? route.fulfill({path:root+"/"+file}) : route.abort();
    });
    await page.goto("https://media-shack.test/ui/index.html?stress=1&size=smoke&paged=1");
    const rail=mode=>page.locator('[data-tab-mode="'+mode+'"]');
    const tab=id=>page.locator('[data-tab-qid="'+id+'"] [role=tab]');
    await tab("queue-shared").click();
    await rail("edit").click();
    await page.getByText("Add clips here, or drag a video from Transcode onto an Edit tab.").waitFor();
    await tab("queue-main").click();
    const video=page.locator('[data-workspace-job="stress-000001"]:visible').first();
    await video.waitFor();
    const drag=async (from,to)=>{
      const source=await from.elementHandle(), target=await to.elementHandle();
      await page.evaluate(({source,target})=>{
        const dataTransfer=new DataTransfer();
        source.dispatchEvent(new DragEvent("dragstart",{bubbles:true,cancelable:true,dataTransfer}));
        target.dispatchEvent(new DragEvent("dragover",{bubbles:true,cancelable:true,dataTransfer}));
        target.dispatchEvent(new DragEvent("drop",{bubbles:true,cancelable:true,dataTransfer}));
        source.dispatchEvent(new DragEvent("dragend",{bubbles:true,cancelable:true,dataTransfer}));
      },{source,target});
    };
    // Text/plain and unrelated drags must not add any clip.
    await rail("edit").evaluate(el=>{
      const dataTransfer=new DataTransfer();
      dataTransfer.setData("text/plain","/external/media.mkv");
      el.dispatchEvent(new DragEvent("drop",{bubbles:true,cancelable:true,dataTransfer}));
    });
    assert.deepEqual(await page.evaluate(()=>window.__editCalls??[]),[]);
    await drag(video,rail("edit"));
    await tab("fixture-edit-new").waitFor();
    await page.locator("#mode-view-edit:visible").getByText("Add Clips…",{exact:true}).waitFor();
    await page.getByRole("button",{name:"Rotate / Flip",exact:true}).click();
    const add=page.getByRole("button",{name:"Add to Edit Queue",exact:true});
    await add.waitFor();
    await add.focus();
    await page.keyboard.press("Enter");
    await page.getByRole("region",{name:"Edit queue"}).getByText(/running/).waitFor();
    await page.getByRole("button",{name:"Flip H",exact:true}).click();
    await add.click();
    await page.getByRole("region",{name:"Edit queue"}).getByText(/waiting/).waitFor();
    const calls=await page.evaluate(()=>window.__editCalls);
    assert.deepEqual(calls[0].args.jobIds,["stress-000001"]);
    assert.equal(calls[0].args.targetQueueId,null);
    assert.deepEqual(calls.filter(s=>s.command==="edit_queue_add").map(s=>s.args.req.transform),["rotate_90_cw","flip_horizontal"]);
    assert.equal(calls[1].args.req.input_path,calls[2].args.req.input_path);
    await page.getByRole("button",{name:"Stop",exact:true}).click();
    await page.getByRole("button",{name:"Retry",exact:true}).waitFor();
    await page.getByRole("button",{name:"Clear queue",exact:true}).click();
    await page.getByLabel("Move clip to Edit tab",{exact:true}).selectOption("queue-shared");
    await page.getByRole("button",{name:"Move",exact:true}).click();
    await page.getByText("Add clips here, or drag a video from Transcode onto an Edit tab.").waitFor();
    await tab("queue-shared").click();
    await page.getByRole("button",{name:"Add to Edit Queue",exact:true}).waitFor();
    assert.equal(await page.evaluate(()=>window.__editClips["queue-shared"].length),1);
    await tab("queue-main").click();
    await drag(page.locator('[data-workspace-job="stress-000002"]:visible').first(),tab("queue-shared"));
    await page.getByRole("button",{name:"Add to Edit Queue",exact:true}).waitFor();
    assert.equal(await page.evaluate(()=>window.__editClips["queue-shared"].length),2);
    await tab("queue-main").click();
    const playgroundSource=page.locator('[data-workspace-job="stress-000003"]:visible').first();
    await playgroundSource.waitFor();
    const sourcePath=await playgroundSource.locator(".job-name").getAttribute("title");
    const countBefore=await page.evaluate(()=>window.__editCalls.length);
    await page.evaluate(({source,target})=>{
      const dataTransfer=new DataTransfer();
      source.dispatchEvent(new DragEvent("dragstart",{bubbles:true,cancelable:true,dataTransfer}));
      source.dispatchEvent(new DragEvent("dragend",{bubbles:true,cancelable:true,dataTransfer}));
      target.dispatchEvent(new DragEvent("drop",{bubbles:true,cancelable:true,dataTransfer}));
    },{source:await playgroundSource.elementHandle(),target:await rail("playground").elementHandle()});
    assert.equal(await rail("playground").getAttribute("aria-selected"),"false");
    await drag(playgroundSource,rail("playground"));
    const activated=page.locator(".pg-clip-pill-btn[aria-selected=true]");
    await activated.waitFor();
    assert.equal(await activated.getAttribute("title"),sourcePath);
    assert.equal(await tab("queue-main").getAttribute("aria-selected"),"true");
    assert.equal(await page.evaluate(()=>window.__editCalls.length),countBefore);
    await rail("encode").click();
    const fourth=page.locator('[data-workspace-job="stress-000004"]:visible').first();
    await fourth.click({button:"right"});
    await page.getByRole("menuitem",{name:/^Forward/}).first().click();
    const modal=page.locator(".modal-box:visible");
    await modal.getByRole("radio",{name:/New Tab/}).click();
    await modal.getByRole("button",{name:"Edit",exact:true}).click();
    await modal.getByLabel("New Tab Name").fill("Forwarded exact clip");
    await modal.getByRole("button",{name:"Forward",exact:true}).click();
    await tab("fixture-edit-forward").waitFor();
    await page.getByRole("button",{name:"Add to Edit Queue",exact:true}).waitFor();
    const forwarded=await page.evaluate(()=>window.__editCalls.find(call=>call.command==="forward_resources_to_tab"));
    assert.equal(forwarded.args.newTabMode,"edit");
    assert.deepEqual(forwarded.args.jobIds,["stress-000004"]);
    assert.equal(await tab("fixture-edit-forward").getAttribute("aria-selected"),"true");
    assert.equal(await page.evaluate(()=>window.__editClips["fixture-edit-forward"].length),1);
    assert.deepEqual(errors,[]);
    console.log("Edit: empty, new/existing drop, exact source, keyboard, Rotate/Flip queue, Stop/Clear, Move, canceled completed Playground drops, and modal Forward to Edit passed",viewport);
    await page.close();
  }
} finally { await browser.close(); }
