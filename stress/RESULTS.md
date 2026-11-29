# UI stress results

Run on November 28, 2026 on an Apple M4 Mac with 16 GB of RAM using headless Chrome 158 and a fresh browser profile per run. Each dataset represented exactly 1,000,000,000,000 bytes. The benchmark ran the production HTML, CSS and JavaScript with an in-memory Tauri bridge.

| Files | List ready | Find and select final file | Jump to middle row | Jump to final row | Peak sampled Chrome RSS |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1,000 | 81 ms | 30 ms | 33 ms | 33 ms | 1.17 GiB |
| 10,000 | 490 ms | 67 ms | 100 ms | 50 ms | 1.47 GiB |
| 50,000 | 2.06 s | 206 ms | 79 ms | 36 ms | 2.48 GiB |

All three runs found the final file with the app filter and Chromium's `window.find`. Each run selected the file, expanded its media details, cleared the filter, and scrolled to the first, middle and last rows. All row elements survived six simulated progress updates while the active status cell changed.

Earlier on the same machine, the 10,000-file list took 1.24 s to load and the Chrome process tree reported 3.19 GiB RSS at the end of the run. A 50,000-row run before grouping offscreen rows took 1.98 s to jump to the middle. These are individual runs, and browser memory measurements include the isolated Chrome process tree.

The separate macOS catalog test indexed 10,000 temporary placeholder files in about 40 seconds and rescanned them unchanged in 187 ms. That test exercises filesystem identity and SQLite, with media probing disabled. Real media I/O, FFmpeg throughput and packaged Windows/macOS webview behavior remain to be measured.
