// Production Svelte application, controlled Tauri bridge, no writes to media.
// Start stress/server.py on STRESS_PORT=4494; see test-tab-views.mjs for Chrome setup.
import { createRequire } from "node:module";
import assert from "node:assert/strict";
const { chromium } = createRequire(import.meta.url)("playwright-core");
const browser = await chromium.launch({ executablePath: process.env.CHROME_PATH, headless: true });
const page = await browser.newPage({ viewport: { width: 1320, height: 780 } });
const errors = [];
page.on("pageerror", (err) => errors.push(String(err)));
page.setDefaultTimeout(5000);
const route = "http://127.0.0.1:" + (process.env.STRESS_PORT ?? 4494) + "/ui/index.html?stress=1&size=smoke";
const pg = page.locator("#mode-view-playground");
const rows = page.locator("#queue-rows [data-job-id]:visible");
const active = pg.locator('.pg-clip-pill-btn[aria-selected="true"]');
const pgButton = (name) => pg.getByRole("button", { name, exact: typeof name === "string" });
const requests = () => page.evaluate(() => window.pgAudit.requests);
async function mode(name) {
  await page.locator('[data-tab-mode="' + name + '"]').first().click();
  await page.locator('[data-tab-mode="' + name + '"][aria-selected=true]').first().waitFor();
}
async function select(name, label) {
  await pgButton(name).click();
  await page.getByRole("listbox").getByRole("option", { name: label, exact: true }).click();
}
async function forward(index, viaModal, expectedSize = 1) {
  const row = rows.nth(index);
  const path = await row.locator(".job-name").getAttribute("title");
  await row.click({ button: "right" });
  if (viaModal) {
    await page.getByRole("menuitem", { name: /Forward/ }).first().click();
    await page.locator(".modal-box:visible").getByRole("button", { name: /Open (originals )?in Playground/ }).click();
  } else {
    await page.getByRole("menuitem", { name: "Send to Playground", exact: true }).click();
  }
  await pg.waitFor();
  assert.equal(await active.getAttribute("title"), path);
  assert.equal(await pg.locator(".pg-clip-pill-btn").count(), expectedSize);
  assert.equal(await pg.getByRole("dialog").count(), 0);
  return path;
}
await page.route("**/stress/mock-tauri.js", async (intercept) => {
  const response = await intercept.fetch();
  const call = `
    const a = window.pgAudit ??= { requests: [], canceled: 0, forwards: 0, unavailable: false };
    if (command === "get_snapshot") {
      snapshot.named_presets = [{ id: "movie", name: "Archive film", playground_only: true,
        recipe: { ...recipe, crf: 26, ten_bit: false, effort: "fast", max_height: 720, container: "mkv",
          denoise_filter: "off", video_transform: "none", preset_name: "Archive film", aq_mode: 3,
          custom_flags: "-metadata title=untouched", compat_overrides: { selected_video_stream: 1 } } }];
      return snapshot;
    }
    if (command === "playground_get_session") return null;
    if (command === "forward_resources_to_tab") { ++a.forwards; throw Error("Unexpected new tab"); }
    if (command === "playground_probe_source") {
      if (a.unavailable) throw Error("Synthetic offline source");
      return { path: args.sourcePath, name: args.sourcePath.split("/").pop(), duration_secs: 40,
        width: 1280, height: 720, size_bytes: 1000, codec: "h264" };
    }
    if (command === "playground_start_run") {
      if (!args.req || "request" in args) throw Error("Expected Rust argument req");
      const r = structuredClone(args.req);
      a.requests.push(r);
      const n = r.mode === "presets" ? r.presets.length :
        r.codec_matrices.reduce((total, group) => total + group.axes.reduce((n, axis) => n*axis.values.length, 1), 0);
      const run = {
        session_id: "session-" + a.requests.length, source_path: r.source_path,
        source_name: r.source_path.split("/").pop(), source_bytes: 1000, duration_secs: r.duration_secs,
        source_duration_secs: 40, start_secs: r.start_secs, mode: r.mode, status_message: "Starting",
        running: true, canceled: false, completed_count: 0, total_count: n, error: null, variants: [],
      };
      a.finish = (cancel = false) => {
        a.previous = run;
        fire("playground_updated", { ...run, running: false, canceled: cancel, completed_count: n,
          variants: Array.from({length:n},(_,i)=>({ id: "v-"+i, index: i, label: "Synthetic "+(i+1), recipe: r.base_recipe,
            status: cancel ? "canceled" : "ready", playback_rel_path: null })) });
      };
      a.replayPrevious = () => fire("playground_updated", { ...a.previous, running: false });
      fire("playground_updated", run);
      if (a.eventFirst) a.finish();
      if (a.delay) await new Promise((r) => setTimeout(r, a.delay));
      return run;
    }
    if (command === "playground_cancel_run") { ++a.canceled; a.finish(true); return true; }
  `;
  const body = (await response.text()).replace("smoke: 1000", "smoke: 24")
    .replace('    if (command === "get_snapshot") return snapshot;', call);
  assert(body.includes("pgAudit"));
  await intercept.fulfill({ response, body });
});
try {
  await page.goto(route);
  await rows.first().waitFor();
  const first = await forward(0, false);
  await mode("encode");
  const second = await forward(1, true);
  assert.notEqual(first, second);
  assert.equal(await page.evaluate(() => window.pgAudit.forwards), 0);
  assert.equal(await page.locator(".toast:visible").count(), 0);
  const picker = pgButton(/Pick from Video List/);
  await picker.click();
  const dialog = pg.getByRole("dialog", { name: "Pick Videos from Video List" });
  await dialog.waitFor();
  assert.equal(await dialog.locator(".pg-picker-card").count(), 24);
  assert(await dialog.getByRole("searchbox").evaluate((el) => el === document.activeElement));
  await dialog.locator(".pg-picker-card").first().click();
  await dialog.getByRole("button", { name: /Add to Playground/ }).click();
  assert.equal(await active.getAttribute("title"), first);
  assert.equal(await pg.locator(".pg-clip-pill-btn").count(), 2);
  assert(await picker.evaluate((el) => el === document.activeElement));
  console.log("PASS: direct and modal Forward activate the exact source in the same queue; independent full-list picker adds a second clip");

  await pg.getByText("Parameterize", { exact: true }).click();
  await select("Base preset", "Preset: Archive film");
  const setMode = async (field, mode) => select(field + " mode", mode);
  const fixedCrf = (codec) => pg.getByLabel(codec + " CRF fixed value", {exact:true});
  assert.equal(await fixedCrf("HEVC").getAttribute("max"), "51");
  await fixedCrf("HEVC").fill("0");
  await select("Fixed encoder", "AV1");
  assert.equal(await fixedCrf("AV1").getAttribute("min"), "1");
  assert.equal(await fixedCrf("AV1").getAttribute("max"), "63");
  assert.equal(await fixedCrf("AV1").inputValue(), "27");
  await fixedCrf("AV1").fill("30");
  await select("Fixed encoder", "HEVC");
  assert.equal(await fixedCrf("HEVC").inputValue(), "0");
  await select("Fixed encoder", "AV1");
  assert.equal(await fixedCrf("AV1").inputValue(), "30");
  await select("Fixed encoder", "HEVC");
  const qualityBands = pg.getByRole("group", { name: "HEVC CRF recommended bands" });
  await qualityBands.getByRole("button", { name: /Normal video/ }).click();
  assert.match(await qualityBands.innerText(), /Archive.*16–18/s);
  assert.match(await qualityBands.innerText(), /Max saving.*23–28/s);
  assert.equal(await fixedCrf("HEVC").inputValue(), "20");
  await setMode("HEVC CRF", "Parameterized");
  await setMode("HEVC AQ mode", "Parameterized");
  await pg.getByLabel("HEVC AQ mode values", { exact:true }).fill("1, 3");
  assert.equal(await pg.locator('select[aria-label="Bit Depth mode"]').count(), 1);
  assert.equal(await pg.locator('select[aria-label="Container mode"]').count(), 1);
  await setMode("Bit Depth", "Parameterized");
  const hevcCrf = pg.getByLabel("HEVC CRF values", { exact:true });
  await pg.getByLabel("HEVC Effort / Preset fixed value", { exact:true }).fill("slower");
  await setMode("HEVC Effort / Preset", "Parameterized");
  await pg.getByLabel("HEVC Effort / Preset values", { exact:true }).fill("fast, medium");
  await setMode("HEVC Effort / Preset", "Fixed");
  assert.equal(await pg.getByLabel("HEVC Effort / Preset fixed value", { exact:true }).inputValue(), "slower");
  const all = pgButton(/Run All Clips/);
  const perClip = pgButton(/Run Playground/);
  const count = pg.locator(".pg-experiment-count");
  assert.equal(await hevcCrf.inputValue(), "18, 20, 24");
  await qualityBands.getByRole("button", {name: /Normal video/}).click();
  assert.equal(await hevcCrf.inputValue(), "18, 24");
  await qualityBands.getByRole("button", {name: /Normal video/}).click();
  await hevcCrf.fill("52");
  assert(await perClip.isDisabled());
  assert.match(await pg.innerText(), /CRF: enter whole numbers from 0 to 51/);
  await hevcCrf.fill("18, 22, 26, 28, 30, 32");
  const rowCount = (label) => pg.getByLabel(label + " value count", {exact:true});
  assert.equal(await rowCount("HEVC CRF").innerText(), "6 values");
  assert.equal(await rowCount("HEVC AQ mode").innerText(), "2 values");
  assert.equal(await rowCount("Bit Depth").innerText(), "2 values");
  assert.equal(await rowCount("Container").count(), 0);
  assert.match(await count.innerText(), /24 variants × 2 clips = 48 outputs/);
  await hevcCrf.fill(Array.from({length:12},(_,i)=>String(16+i)).join(", "));
  assert(await all.isEnabled() && await perClip.isEnabled());
  assert.match(await count.innerText(), /48 variants × 2 clips = 96 outputs/);
  assert.equal((await requests()).length, 0);
  await hevcCrf.fill("18, 20, 22, 24, 26, 28, 30, 32, 34");
  assert.match(await count.innerText(), /36 variants × 2 clips = 72 outputs/);
  for (const width of [1320, 1080, 820]) {
    await page.setViewportSize({ width, height: 520 });
    assert(await pg.locator(".pg-setup-card").evaluate((el) => el.scrollWidth <= el.clientWidth + 1));
    const positions = await pg.locator(".pg-axis-head select").evaluateAll((selects) =>
      selects.map(select => (select.closest(".ms-select-wrap") ?? select).getBoundingClientRect().x));
    assert(positions.length > 3 && positions.every(x => Math.abs(x - positions[0]) < 1),
      "Fixed / Parameterized inputs must share a column at " + width);
    for (const control of [all, perClip, pgButton("Base preset")]) {
      await control.scrollIntoViewIfNeeded();
      assert(await control.evaluate((el) => {
        const r = el.getBoundingClientRect();
        return el.contains(document.elementFromPoint(r.x + r.width/2, r.y + r.height/2));
      }), "Sidebar obscured an experiment control at " + width);
    }
  }
  const stop=pgButton("Stop Run");
  assert(await stop.isDisabled());
  const controlBoxes=()=>Promise.all([all,perClip,stop].map(control=>control.boundingBox()));
  const idleBoxes=await controlBoxes();
  await all.click();
  await page.waitForFunction(()=>window.pgAudit.requests.length===1);
  assert(await all.isDisabled() && await perClip.isDisabled() && await stop.isEnabled());
  assert.deepEqual(await controlBoxes(),idleBoxes);
  await hevcCrf.fill("11");
  await pg.locator(".pg-clip-pill-btn").nth(1).click();
  await page.evaluate(() => window.pgAudit.finish());
  await page.waitForFunction(() => window.pgAudit.requests.length === 2);
  const [a, b] = await requests();
  assert.deepEqual(a.batch_source_paths, [second, first]);
  assert.deepEqual(b, { ...a, source_path: first });
  assert.equal(a.source_path, second);
  assert.deepEqual(a.codec_matrices[0].axes.find(x=>x.kind==="crf"), { kind: "crf", values: ["18", "20", "22", "24", "26", "28", "30", "32", "34"] });
  assert.deepEqual(a.codec_matrices[0].axes.find(x=>x.kind==="hevc_aq"), { kind: "hevc_aq", values: ["1", "3"] });
  assert(a.codec_matrices[0].axes.some(x=>x.kind==="ten_bit"));
  assert.deepEqual(a.codec_matrices[0].fixed, [{kind:"effort",value:"slower"}]);
  assert.equal(a.base_recipe.container, "mkv");
  assert.equal(a.base_recipe.max_height, 720);
  assert.equal(a.base_recipe.compat_overrides.selected_video_stream, 1);
  assert.equal(a.base_recipe.custom_flags, "-metadata title=untouched");
  await page.evaluate(() => window.pgAudit.replayPrevious());
  assert(await pgButton("Stop Run").isEnabled());
  await page.evaluate(() => window.pgAudit.finish());
  await page.waitForFunction(() => [...document.querySelectorAll("button")].some(b => b.textContent.includes("Run All Clips") && !b.disabled));
  assert.equal(await pg.locator(".pg-clip-dot.is-ready").count(), 2);
  const pages=pg.getByRole("navigation",{name:"Playground result pages"});
  await pages.getByText("Results page 1 of 2").waitFor();
  assert.equal(await pg.locator(".pg-tile").count(),24);
  await pages.getByRole("button",{name:"Next"}).click();
  assert.equal(await pg.locator(".pg-tile").count(),12);
  await pg.getByText("Synthetic 36",{exact:true}).waitFor();
  console.log("PASS: 72 requested outputs, frozen variants, stale event ignored, first and last outputs reachable");

  await select("Fixed encoder", "AV1");
  await setMode("AV1 Film Grain", "Parameterized");
  await setMode("AV1 Effort / Preset", "Parameterized");
  await pg.getByLabel("AV1 Effort / Preset values", { exact:true }).fill("5, 8");
  await page.evaluate(() => { window.pgAudit.delay = 200; });
  await all.click();
  await pgButton(/Stop Run/).click();
  await page.waitForFunction(() => [...document.querySelectorAll("button")].some(b => b.textContent.includes("Run All Clips") && !b.disabled));
  assert.equal((await requests()).length, 3);
  const av1 = (await requests())[2];
  assert.equal(av1.codec_matrices[0].base_recipe.codec, "av1");
  assert.equal(av1.codec_matrices[0].base_recipe.crf, 27);
  assert(av1.codec_matrices[0].fixed.some(({kind,value}) => kind === "crf" && value === "30"));
  assert.equal(av1.codec_matrices[0].base_recipe.max_height, 720);
  assert(av1.codec_matrices[0].axes.some(x=>x.kind==="film_grain"));
  assert.deepEqual(av1.codec_matrices[0].axes.find(x=>x.kind==="effort").values, ["5", "8"]);
  assert.equal(await page.evaluate(() => window.pgAudit.canceled), 1);
  await page.evaluate(() => { window.pgAudit.delay = 0; window.pgAudit.eventFirst = true; });
  await select("Codec mode", "Parameterized");
  assert.equal(await rowCount("Codec").innerText(), "2 encoders");
  assert.equal(await pg.getByLabel("HEVC Effort / Preset fixed value", { exact:true }).inputValue(), "slower");
  assert.equal(await pg.locator('select[aria-label="Bit Depth mode"]').count(), 1);
  assert.equal(await pg.locator('select[aria-label="Container mode"]').count(), 1);
  await pg.getByLabel("Container fixed value", { exact:true }).fill("mp4");
  assert.match(await count.innerText(), /16 variants × 2 clips = 32 outputs/);
  await all.click();
  await page.waitForFunction(() => window.pgAudit.requests.length === 5);
  await page.waitForFunction(() => [...document.querySelectorAll("button")].some(b => b.textContent.includes("Run All Clips") && !b.disabled));
  assert.equal(await pg.locator(".pg-clip-dot.is-ready").count(), 2);
  const compared = (await requests())[3].codec_matrices;
  assert.deepEqual(compared.map(group=>group.base_recipe.codec), ["hevc", "av1"]);
  for (const group of compared) {
    assert.deepEqual(group.axes.find(axis=>axis.kind==="ten_bit").values, ["8-bit","10-bit"]);
    assert(group.fixed.some(({kind,value})=>kind==="container" && value==="mp4"));
  }
  assert.deepEqual(compared[0].axes.find(axis=>axis.kind==="crf").values, ["11"]);
  assert(compared[1].fixed.some(({kind,value})=>kind==="crf" && value==="30"));
  console.log("PASS: scoped HEVC/AV1 Effort and CRF, fixed draft restored, stop and early completion preserved");

  await page.setViewportSize({ width: 1320, height: 780 });
  await mode("encode");
  assert.equal(await forward(1, true, 2), second);
  await mode("encode");
  const third = await forward(2, false, 3);
  assert.deepEqual(await pg.locator(".pg-clip-pill-btn").evaluateAll((els) => els.map((el) => el.title)),
    [second, first, third]);
  assert.equal(await pg.locator(".pg-clip-dot.is-ready").count(), 2);
  console.log("PASS: returning via Forward retains comparison clips and cached results, activates selected existing/new source only");

  await picker.click();
  await dialog.getByRole("button", { name: /Select All/ }).click();
  await dialog.getByRole("button", { name: /Add to Playground/ }).click();
  assert.match(await count.innerText(), /24 clips = 384 outputs/);
  assert(await all.isEnabled() && await perClip.isEnabled());
  assert.equal((await requests()).length, 5);
  await page.evaluate(() => { window.pgAudit.eventFirst = false; });
  await all.click();
  await page.waitForFunction(() => window.pgAudit.requests.length===6);
  await page.locator('[data-tab-qid="queue-shared"] .tab-select-btn').first().evaluate(el => el.click());
  await page.locator('.tab-item.active[data-tab-qid="queue-shared"]').waitFor();
  await page.evaluate(() => { window.pgAudit.eventFirst = true; window.pgAudit.finish(); });
  await page.waitForFunction(() => window.pgAudit.requests.length===29);
  await page.locator('[data-tab-qid="queue-main"] .tab-select-btn').first().evaluate(el => el.click());
  await page.locator('.tab-item.active[data-tab-qid="queue-main"]').waitFor();
  await mode("playground");
  await page.waitForFunction(() => document.querySelectorAll(".pg-clip-dot.is-ready").length===24);
  console.log("PASS: 24-clip batch survives queue-tab navigation, starts all 24 and retains every result");

  await page.evaluate(() => { window.pgAudit.unavailable = true; });
  await mode("encode");
  await forward(1, false, 24);
  await pg.getByRole("alert").filter({ hasText: "Synthetic offline source" }).waitFor();
  assert(await perClip.isDisabled());
  // Start with a mounted Transcode table so Forward must also refresh row
  // flags, not just update the selected-id set and the toolbar count.
  await page.goto(route);
  await rows.first().waitFor();
  const activeQueue = () => page.locator(".tab-item.active").first().getAttribute("data-tab-qid");
  const before = await activeQueue();
  await mode("explore");
  const target = page.locator("#explore-rows-list [data-job-id]:visible").nth(3);
  await target.click({ position: { x: 3, y: 6 } });
  const jobId = await target.getAttribute("data-job-id");
  await page.locator("#btn-forward-tab").click();
  const forwardModal = page.locator(".modal-box:visible");
  assert.equal(await forwardModal.getByRole("radio", { name: /This tab/ }).getAttribute("aria-checked"), "true");
  await forwardModal.getByRole("button", { name: "Forward", exact: true }).click();
  await forwardModal.waitFor({ state: "hidden" });
  await rows.first().waitFor();
  assert.equal(await activeQueue(), before);
  assert.equal(await page.evaluate(() => window.pgAudit.forwards), 0);
  const checkedRows = () => rows.evaluateAll(items => items.filter(row =>
    row.querySelector('input[type="checkbox"]')?.checked).map(row => row.dataset.jobId));
  assert.deepEqual(await checkedRows(), [jobId]);
  assert.equal(await page.locator("#queue-rows .tc-row.selected").getAttribute("data-job-id"), jobId);
  await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  assert.deepEqual(await checkedRows(), [jobId]);
  console.log("PASS: Explore → Transcode reuses the tab and checks and highlights the exact row on the mounted table");
  assert.deepEqual(errors, []);
  console.log("PASS: unavailable source remains visible, warned and not silently replaced by another file");
} catch (err) {
  console.error(errors.slice(-3), await pg.innerText().then((text) => text.slice(0, 500), () => ""));
  throw err;
} finally {
  await browser.close();
}
