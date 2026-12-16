// Production Svelte with a synthetic catalog and delayed IPC completion.
// Rust catalog tests cover the authoritative filesystem and database changes.
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {readFile} from 'node:fs/promises';
const {chromium}=createRequire(import.meta.url)('playwright-core');
const browser=await chromium.launch({executablePath:process.env.CHROME_PATH ?? await createRequire(import.meta.url)('@sparticuz/chromium').default.executablePath(),headless:true});
const html=(await readFile('ui/dist/index.html','utf8')).replace('<script type="module"','<script src="/stress/mock-tauri.js"></script><script type="module"');
const mock=(await readFile('stress/mock-tauri.js','utf8')).replace('smoke: 1000','smoke: 2')
.replace('  let churnTimer = null,','  window.auditFire = fire; let churnTimer = null,')
.replace('    if (command === "catalog_query") {','    if (command === "duplicates_list_groups") return [];\n    if (command === "catalog_query") {')
.replace('j.source_path.toLowerCase().includes(query),','j.source_path.toLowerCase().includes(query) && !window.auditRetired?.includes(j.id),');
try{
for(const viewport of [{width:1320,height:800},{width:860,height:640}]){
const page=await browser.newPage({viewport});
const errors=[];
page.on('pageerror',err=>errors.push(String(err)));
await page.route('**/*',route=>{
 const u=new URL(route.request().url());
 if(u.hostname!=='media-shack.test')return route.abort();
 if(u.pathname==='/ui/index.html')return route.fulfill({contentType:'text/html',body:html});
 if(u.pathname==='/stress/mock-tauri.js')return route.fulfill({contentType:'text/javascript',body:mock});
 const file=u.pathname.replace(/^\/ui\//,'');
 return /^[\w/-]+\.(?:js|css|woff2?|ico|svg|png)$/.test(file)?route.fulfill({path:'ui/dist/'+file}):route.abort();
});
await page.goto('https://media-shack.test/ui/index.html?stress=1&size=smoke');
await page.locator('[data-tab-mode="organize"]').click();
await page.locator('[data-org-side="library"]').click();
const checked=page.locator('#lib-table tbody input[type=checkbox]');
await checked.nth(1).waitFor();
assert.equal(await checked.count(),2);
await checked.first().click();
await checked.nth(1).click();
const finder=page.locator('#inp-lib-search');
const before=await finder.inputValue();
await page.evaluate(()=>{
 window.auditRetired=['stress-000001'];
 window.auditFire('catalog_changed',{retired_file_keys:window.auditRetired});
});
await page.waitForFunction(()=>document.querySelectorAll('#lib-table tbody input[type=checkbox]').length===1);
assert.equal(await checked.first().isChecked(),true,'surviving selection');
assert.equal(await page.locator('#lbl-lib-selected').textContent(),'1 selected');
assert.equal(await finder.inputValue(),before);
await page.locator('[data-org-side="catalog_dups"]').click();
await page.waitForFunction(()=>document.querySelector('#lbl-dup-summary')?.textContent.includes('0 groups'));
const listCalls=()=>page.evaluate(()=>window.__stressHarness.commandCalls?.filter(c=>c.command==='duplicates_list_groups').length??0);
const old=await listCalls();
assert(old>0);
await page.evaluate(()=>window.auditFire('catalog_changed',{}));
for(let i=0;i<20&&(await listCalls())===old;i++) await page.waitForTimeout(60);
assert((await listCalls())>old);
assert.deepEqual(errors,[]);
console.log('PASS',viewport,'catalog event retires one row, preserves selection and refreshes Duplicate groups');
await page.close();
}
}finally{await browser.close()}

