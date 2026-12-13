# UI stress results

The latest run was on December 11, 2026 on an Apple M4 Mac with 16 GB of RAM using headless Chrome 158 and a fresh browser profile. Each dataset represented exactly 1,000,000,000,000 bytes. The benchmark ran the production HTML, CSS and JavaScript with an in-memory Tauri bridge. The 1k and 10k figures below are earlier runs before the current paged-search changes; only the 50k row was rerun against the current build.

| Files | List ready | Find and select final file | Jump to middle row | Jump to final row | Peak sampled Chrome RSS |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1,000 | 81 ms | 30 ms | 33 ms | 33 ms | 1.17 GiB |
| 10,000 | 490 ms | 67 ms | 100 ms | 50 ms | 1.47 GiB |
| 50,000 | 92 ms | 86 ms | 35 ms | 33 ms | 1.01 GiB |

The latest 50k Encode-list run began with 200 queue records in memory and 17 rendered row elements. It found and selected the final file with a database-backed search in 86 ms; the mock backend returned one match. Clearing the filter and jumping to the first, middle and final rows loaded 1,700 of 50,000 records total. Each scroll took 32–35 ms. Chromium's `window.find` found the tail sentinel after clearing the filter. All 17 rendered rows survived simulated progress updates while the active status cell changed. Peak sampled Chrome RSS was 1.01 GiB. The same run also confirmed the delayed 15% task response could not overwrite the newer 80% row, only Visual Analysis showed Running, and Repair progress reached 80% while preserving all 200 repair card nodes. A separate smoke run with `?replace=1` clicked the completed row's Replace control, invoked the replace command exactly once, and showed no confirmation modal.

A 50,000-job Queue-mode run using `?allQueued=1&variants=1` loaded all jobs in ten 5,000-row database pages before enabling actions. Queue counts reported all 50,000 active jobs. It rendered 501 rows on page 1 to keep the three-variant group crossing rank 500 intact, 500 on page 2, and 499 on the final page. **Last** landed on page 100 and ended at `stress-050000`. The page 1 master checkbox selected all 501 rows. Peak sampled Chrome RSS for this all-queued scenario was 1.78 GiB.

Earlier on the same machine, the 10,000-file list took 1.24 s to load and the Chrome process tree reported 3.19 GiB RSS at the end of the run. A 50,000-row run before grouping offscreen rows took 1.98 s to jump to the middle. These are individual runs, and browser memory measurements include the isolated Chrome process tree.

The separate macOS catalog test indexed 10,000 temporary placeholder files in about 40 seconds and rescanned them unchanged in 187 ms. That test exercises filesystem identity and SQLite, with media probing disabled. Real media I/O, FFmpeg throughput and packaged Windows/macOS webview behavior remain to be measured.

## v0.4.59 measured outcomes

- **GPUI 50k queue render/scroll benchmark** (`queue_page_renders_and_scrolls_50k_fixture_without_building_all_rows`, release with `--features queue-benchmark`):
  - Grouped 25k virtual items: initial render **96.2 ms** (**28** row IDs constructed), scroll to final job (`fixture-24999-b`) **86.8 ms**.
  - Flat 50k virtual items: render **84.4 ms**, scroll to the same final job **86.7 ms**.
  - Scope: uses a GPUI test window and direct queue route (no packaged app launch).
  - Repro:
    ```sh
    cargo test --release -p media-shack-gpui --features queue-benchmark queue_page_renders_and_scrolls_50k_fixture_without_building_all_rows -- --nocapture
    ```
- **Tauri built Svelte 50k mock IPC**: ready in **103.8 ms**, tail search/select in **116 ms**, **17** rendered rows.
- **Physical 50k catalog scan & exact duplicates** (`benchmark_real_50k_catalog_scan_and_exact_duplicates`, `MEDIA_SHACK_50K_FIXTURE` with unique 0.2 s H.264 96×64 `originals/clip-00000.mp4`–`clip-24999.mp4` plus independent `copies/`, level 0 probe disabled):
  - Initial scan: **169.45 s** (vs. **412.03 s** previously).
  - Unchanged rescan: **1.23 s**.
  - Exact duplicates: cold **4.12 s** hashing **161,514,308** bytes; repeat **1.27 s** with **0** rehashed (both reporting **25,000** exact groups).
  - Repro:
    ```sh
    MEDIA_SHACK_50K_FIXTURE=/path/to/fixture cargo test --release -p media-shack-core benchmark_real_50k_catalog_scan_and_exact_duplicates -- --ignored --nocapture
    ```
- **Opt-in probe/perceptual smoke test** (`real_probe_and_perceptual_smoke`, ignored by default): set `MEDIA_SHACK_PROBE_FIXTURE` (8 H.264 320×180 10 s originals plus 2 exact copies and 2 re-encodes), `MEDIA_SHACK_FFMPEG`, and `MEDIA_SHACK_FFPROBE` to verify 12 probes and signature reuse:
  ```sh
  MEDIA_SHACK_PROBE_FIXTURE=/path/to/probe-fixture MEDIA_SHACK_FFMPEG=/path/to/ffmpeg MEDIA_SHACK_FFPROBE=/path/to/ffprobe cargo test --release -p media-shack-core real_probe_and_perceptual_smoke -- --ignored --nocapture
  ```

## v0.4.60 measured outcomes

- **Focused release-mode core tests:** **15 passed**, covering FTS current path after replacement, preserved title, Unix alias parent and same-name replacement, and migration of a populated pre-v5 search index.
- **Physical 50k catalog scan & exact duplicates rerun** (same tiny-clip fixture, probing disabled):
  - Initial scan: **119,109.2 ms**.
  - Unchanged rescan: **1,151.4 ms**.
  - Exact duplicates: cold **3,590.8 ms** hashing **161,514,308** bytes; repeat **1,179.6 ms** with **0** bytes rehashed (both reporting **25,000** exact groups).

## Performance audit after v0.4.69

Apple M4, release-mode Rust and isolated headless Chrome. No personal catalog
or media was used. These are workload-specific observations, not latency promises.

| Path | Before | After | Scope |
| --- | ---: | ---: | --- |
| Read hash-cache statistics | 6.82 ms | 0.004 ms | Median across 11 calls with 50,000 entries; warm unchanged cache vs aggregate |
| Load rows for exact-duplicate scan | 28.4 ms | 5.6 ms | Median across 7 reads of 5,000 indexed rows; display projection vs scan projection |
| Reserve 1,500 same-basename outputs | 433 ms | 45 ms | Same simulated batch in both modes; exact output-path set preserved |
| Exact-duplicate scan, cold | 5.27 s | 2.80–4.67 s | One baseline and two candidate runs; 50,000 physical short H.264 clips, identical 25,000 groups and 161,514,308 bytes hashed |
| Exact-duplicate scan, repeat | 1.72 s | 0.48–0.87 s | Same fixture, 25,000 groups, zero bytes rehashed in all runs |

The 50,000-clip measurements were separate, not interleaved paired runs;
other local work can affect wall time. They do not measure the speed of
verifying or deleting a large output on an external drive. The browser mock's
50,000-row Encode list rendered 17 rows initially, found and selected the
last record, and loaded 1,700 rows by the end of the rank jumps. It does
not measure OS WebView or storage latency. The import progress regression
exercises a synthetic burst and the real staged scanner callback, confirming
that discovery, preparation and loading report their own counts, including
the final count without an unbounded stream of UI updates.

### Video comparison renderer

Mounted the real Svelte control in headless Chrome 158 on an Apple M4.
Only the app's preview protocol was substituted with same-origin Blobs holding
generated 1080p VP8 test clips. Figures are per canvas paint, not decoder
startup times or observed output FPS.

| Fixture | Active heatmap, median before → after | Paused gain, observed range before → after |
| --- | ---: | ---: |
| 1080p, 4 fps source | 70.4 → 44.2 ms | 78.7–91.4 → 15.2–19.4 ms |
| 1080p, 30 fps source | 71.0 → 32.4 ms | 85.1–93.8 → 17.4–18.9 ms |

With and without frame callbacks, unchanged re-seeks and paused gain changes
did not reread either video. The sampled paused RGB and heatmap canvases had
identical hashes to the baseline on both fixtures; gain and resize were
exercised, as were hiding/reopening panes and detaching media after close.
The 30 fps test supplied 30 fps source clips; it does not assert that every
frame was displayed. Installed WebView2, WebKit, native GPUI playback and
different GPUs are not covered by this renderer benchmark.

The GPUI 720p live-JPEG fallback microbenchmark ran five alternated pairs
on the M4. Median CPU processing for the raw pair was 10.08 ms instead of
23.21 ms through the old data-URL and extra-delta path. It preserves decoded
frames, timestamps, and MAE/PSNR, and does not reuse a missing frame; it does
not measure a whole GPUI paint or native libmpv transport. Reproduce with
`cargo test --release -p media-shack-gpui benchmark_native_live_pair -- --ignored --nocapture`.

Mounted Sample Preview, finished-output fallback, and persistent live
preview with a simulated 110 ms decoder delay. Sending 60 slider positions
in one event-loop turn now issues one pair request at the final position,
rather than a burst of up to 60. When events are spread 8 ms apart, each
route issued six requests at peak concurrency one and reached the last
position; closing mid-scrub ran no queued seek and left no active request
or decoder lease after the active one settled. Heatmap gain changes used
the current pair without further decoder calls. The decoder and timings
in this test are synthetic; they are not production seek-latency guarantees.
