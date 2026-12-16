# Media Shack UI stress harness

This serves the built Svelte 5 application from `ui/dist/`. The small server injects `mock-tauri.js` before the compiled app module so the UI runs against deterministic in-memory queue/catalog records. The displayed 1 TB comes from file-size metadata. The harness uses no media files and launches no encoder.

## Launch

From the repository root:

```sh
npm ci
npm run build
python3 stress/server.py
```

Open [the stress harness](http://127.0.0.1:4173/stress/). Select **50,000** and click **Load dataset**. Search for `SENTINEL-LAST-FILE-050000.mkv`; the paged search asks the mock database for matches and should show and select the final row. Clear the filter, then try your browser's Find shortcut and scroll to the head, middle and tail. Click **Simulate encoding** to update the active file's progress while scrolling. Click **Stop simulation** to stop it. The 10k and 50k fixtures put the full count in the primary queue. A second queue references the same first 25 source records; those records are not counted as additional physical bytes. The primary queue sums to exactly 1,000,000,000,000 bytes at every dataset size. Each dataset ends in a unique `SENTINEL-LAST-FILE-######.mkv` fixture.

## Browser automation

For the Settings save/retry regression, run `CHROME_PATH=/path/to/chrome node stress/test-settings-persistence.mjs` after `npm run build` with `playwright-core` available. No server is needed. It holds and rejects in-memory IPC requests at two viewport sizes to check assistant toggles and drafts, paired queue recovery settings, and OCR alias retries. It does not call a model or a native backend.

The app lives in the `#app` iframe. After its `load` event, wait for `await frame.evaluate(() => window.__stressHarness.ready)` before measuring. The wrapper also exposes `window.__stressHarness` at the top level and proxies the inner methods.

- `metrics()` reports fixture count and bytes, visible/rendered row count, number of records loaded into the UI, queue ID, dataset, load time, and last search latency.
- `find("SENTINEL-LAST-FILE-010000.mkv")` performs a real UI search and returns whether the matching row is present in the DOM, its text, and synchronous search/render latency.
- `search(text)` aliases `find(text)`; use `search("")` to clear the search.
- `setScenario("progress")` starts deterministic progress events against a single active fixture row. `stop()` ends the timer.
- The CDP runner also races two task snapshots (80% returns before a delayed stale 15%), checks the single **Visual Analysis** running category, and verifies repair progress updates without replacing the repair row.
- Add `?replace=1` to the runner URL to mark the tail fixture as completed and exercise its real **Replace** row control. The mock confirms trash support and records the command in memory; the check fails if a confirmation modal appears or if the replace command is invoked more than once.
- Add `?allQueued=1&variants=1` to make all 50,000 jobs queued and create a three-output source group spanning the first page boundary. The runner opens Queue mode, waits for complete queue counts, checks the group, toggles visible selection, moves to the next page, and jumps to the final page to verify the tail row.

Queue mode keeps its table to about 500 rows per page. A source group is never split; a boundary group can make a page slightly larger. Use Previous/Next or Last to navigate directly through the loaded queue.

The HTTP server binds to loopback only. All mock invoke actions are in-memory no-ops or fixture mutations. Do not use the harness to test media encoding; it contains no media bytes and no encoder bridge.

With Node.js 22 or later and Chrome installed, run the benchmark from the repository root after starting the server.

```sh
node stress/run-benchmark.mjs smoke
node stress/run-benchmark.mjs 10k
node stress/run-benchmark.mjs 50k
node stress/run-benchmark.mjs smoke 'http://127.0.0.1:4173/stress/?replace=1'
node stress/run-benchmark.mjs 50k 'http://127.0.0.1:4173/stress/?allQueued=1&variants=1'
```

The runner looks for Chrome in standard macOS, Windows and Linux locations. Set `CHROME_BIN` to override the executable. It launches a fresh temporary profile, drives the app via Chrome DevTools Protocol, and prints JSON with fixture totals, database search and selection checks, rank scrolling, native `window.find`, progress DOM churn, browser memory, DOM counters, and environment details. The virtualized list begins with the 200-row snapshot and creates about 17 row elements at once; it requests additional 500-row pages as you scroll. `STRESS_TIMEOUT_MS` sets the run timeout. On systems with `ps`, `STRESS_MAX_RSS_MB` caps the sampled RSS of the isolated Chrome process tree (default 8192 MiB). The browser is stopped and the profile removed on completion or failure.

See [measured results](RESULTS.md).

## Mounted comparison regression

Run `npm run dev` after `npm ci` and open [preview-scrub.test.html](http://127.0.0.1:5173/preview-scrub.test.html) in Chrome. This development-only route mounts the actual Sample and Live comparison controls with synthetic frames and a mock IPC bridge. The browser must reject the unavailable preview video URLs so the fallback decoder is exercised. Expect `PASS` after the slow, 60-step seeks, Delta toggle, Fit, playhead and lease checks. The page is not included in production builds.
