# Media Shack UI stress harness

This serves the built Svelte 5 application from `ui/dist/`. The small server injects `mock-tauri.js` before the compiled app module so the UI runs against deterministic in-memory queue/catalog records. The displayed 1 TB comes from file-size metadata. The harness uses no media files and launches no encoder.

## Launch

From the repository root:

```sh
npm ci
npm run build
python3 stress/server.py
```

Open [the stress harness](http://127.0.0.1:4173/stress/). Select **50,000** and click **Load dataset**. Search for `SENTINEL-LAST-FILE-050000.mkv`, expand that row, then clear the filter and try your browser's Find shortcut. Click **Simulate encoding** to update the active file's progress while scrolling. Click **Stop simulation** to stop it. The 10k and 50k fixtures put the full count in the primary queue. A second queue references the same first 25 source records; those records are not counted as additional physical bytes. The primary queue sums to exactly 1,000,000,000,000 bytes at every dataset size. Each dataset ends in a unique `SENTINEL-LAST-FILE-######.mkv` fixture.

## Browser automation

The app lives in the `#app` iframe. After its `load` event, wait for `await frame.evaluate(() => window.__stressHarness.ready)` before measuring. The wrapper also exposes `window.__stressHarness` at the top level and proxies the inner methods.

- `metrics()` reports fixture count and bytes, visible/rendered row count, queue ID, dataset, load time, and last search latency.
- `find("SENTINEL-LAST-FILE-010000.mkv")` performs a real UI search and returns whether the matching row is present in the DOM, its text, and synchronous search/render latency.
- `search(text)` aliases `find(text)`; use `search("")` to clear the search.
- `setScenario("progress")` starts deterministic progress events against a single active fixture row. `stop()` ends the timer.

The HTTP server binds to loopback only. All mock invoke actions are in-memory no-ops or fixture mutations. Do not use the harness to test media encoding; it contains no media bytes and no encoder bridge.

With Node.js 22 or later and Chrome installed, run the benchmark from the repository root after starting the server.

```sh
node stress/run-benchmark.mjs smoke
node stress/run-benchmark.mjs 10k
node stress/run-benchmark.mjs 50k
```

The runner looks for Chrome in standard macOS, Windows and Linux locations. Set `CHROME_BIN` to override the executable. It launches a fresh temporary profile, drives the app via Chrome DevTools Protocol, and prints JSON with fixture totals, filter/search/selection checks, rank scrolling, native `window.find`, progress DOM churn, browser memory, DOM counters, and environment details. `STRESS_TIMEOUT_MS` sets the run timeout. On systems with `ps`, `STRESS_MAX_RSS_MB` caps the sampled RSS of the isolated Chrome process tree (default 8192 MiB). The browser is stopped and the profile removed on completion or failure.

See [measured results](RESULTS.md).
