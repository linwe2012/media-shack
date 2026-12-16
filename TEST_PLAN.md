# FFmpeg Queue (Media Shack) — agent implementation and acceptance plan

**Assignment:** Fix the open issues below and verify their user-visible outcomes in the standard Tauri app and native GPUI app. Start with one real encode, then address file loss before reporting, tagging, responsiveness and packaging. The review observations came from the December 5, 2026 working tree based on `561e857`. Source paths were checked again at `614bded`. Check the current checkout before editing. If a fix has already landed, exercise its acceptance case and record the result.

| Order | Work | Evidence to deliver |
| --- | --- | --- |
| 1 | Establish the build, prepare disposable files and complete the first encode in each edition. | Exact build, OS, selected filename and independently playable output. |
| 2 | Implement changes 1–8. Use the affected UI or CLI to demonstrate each fix. | For each change, record the observed failure or prior evidence, code changed, and what happened with the fixed build. |
| 3 | Exercise the remaining desktop workflows and the applicable package matrix. | One result per case, edition and build, including evidence or a concrete blocker. |

## Organize · Largest size bars

- **Relative to largest** is the default and retains the previous scale. **Share of total size** uses all listed Largest results in the active tab, not the selection, viewport, or fetched page. It shows no percentage where size is unknown. Photo rows, and distinct listed entries referencing the same media, participate like any other listed row; that is not a deduplicated disk-usage estimate. Duplicates and other Organize tools keep their existing treatment.
- Check a synthetic dataset spanning multiple pages, then select rows, switch tabs, reopen the app and return to the original mode. The preference persists per app edition. Existing Largest has no text/tag filter; if adding one, pass precisely the accepted result set's aggregate to the ratio calculation.
- Cloud: `node stress/test-organize-size-share.mjs` mounts production Svelte with synthetic IPC; the native `organize_size` scoped GPUI tests use an isolated real SQLite fixture and rendered control geometry.


## Automated workflow evidence

Run `cargo test --release -p media-shack-core --test organize_workflow`. It calls the shared production Library service used by both editions and operates on actual playable MP4s in a disposable folder. It verifies that a file arriving after review is not overwritten, successful Move changes both disk and catalog, and a fresh service using the same SQLite profile can Undo without overwriting a new occupant of the original path. No filesystem or failure mocking. This is shared-service evidence, not a native window or cross-volume test. The desktop release check still needs native file pickers and controls.

## Desktop and fixtures

Use **Computer Use** for desktop cases. Open the real window, drop files from Finder or Explorer, use native pickers and dialogs, click, type, scroll, and quit and reopen. Use screenshots or the accessibility tree to locate controls. For GPUI controls without accessibility labels, inspect the window visually. Open outputs in an independent player. A Completed badge, a test-suite count, or a mocked UI result alone cannot establish what happened to a file.

| Edition | Test application | Main controls |
| --- | --- | --- |
| Tauri | macOS **Media Shack Dev** or Windows test copy of **media-shack.exe** | **Transcode → Video List**, row checkboxes, **Queue**, right-hand Setup and Preview. In **Repair**, use **Diagnose** and **Run Repair** on the row. |
| GPUI | macOS **Media Shack GPUI Dev** or Windows test copy of **media-shack-gpui.exe** | **Transcode**, native list and Queue view, **Queue Setup** and **Preview**. In **Repair**, select the file and use **Run Atom Diagnosis** and **Recover File**. |

On macOS the repo launchers for the isolated dev bundles are `./scripts/dev-app.sh --release` and `./scripts/dev-app.sh --gpui --release`. The launcher can reuse a binary. Identify the build actually opened. Use matching revisions for comparisons. Use a fresh test tab and separate writable folders for each edition. For installation, OCR bundle discovery and updates, use the actual distribution package in a disposable account or VM.

Keep untouched references outside every imported folder. Before replacement, repair or Trash operations, record SHA-256 hashes for sources and any existing output. For playback, note duration, codec, audio tracks and a recognizable ending. If audible sync cannot be observed, record the track information and mark audible sync unverified.

| Bring | Use |
| --- | --- |
| Short SDR movie A with motion, a clock, audible clap and red ending. Movie B has a different scene and blue ending. Two longer clips with distinct endings. | Tell which movie was selected, watch progress, seek and cancel during an active encode. Equivalent visibly distinct material works. |
| A as `clip.mkv` and B as `clip.mp4` in one folder. Two different, independently recoverable movies named `camera.mov` and `camera.mp4` in another. A healthy H.264/AAC control, an unreadable file and a clip that probes but fails during encoding. | Detect an overwritten sibling, a report pointing to the wrong movie, incorrect failure reporting and mid-queue failure behavior. |
| At least 501 separately named probeable videos. Two nested folders with different footage sharing a name, a filename with spaces and non-ASCII characters, and two byte-identical copies of A. | Exercise scrolling, selection, recursive imports, output naming and exact duplicates. |
| Multitrack MKV with two recognizable audio languages, styled subtitles, a font attachment and a chapter. Rotated, VFR, silent and HDR examples with known metadata. | Check what the selected recipe preserves or flags. |
| For the cases that need them, a readably watermarked clip, a large disposable video, an isolated size-limited volume, a detachable test drive and a healthy destination. | Verify OCR, responsiveness, reserve checks, disconnection and recovery. Keep system disks and personal libraries outside these cases. |

## First encode in each edition

1. Open a new **Transcode** tab. For a packaged build, inspect the detected FFmpeg tools and verify a first queue opens without creating a profile. Separately, in a dev setup missing both tools, use **Locate FFmpeg tools** and relaunch. The selected pair must persist.
2. Drop the folder containing A and B. Expand B and compare filename, byte size, duration, dimensions, codec and audio with its original. Open Queue before pressing Start. Both files should still be listed and neither should be running.
3. Check **B only**. Choose **Archive → Balanced**, HEVC, MKV, **Keep originals** and an empty output folder. Capture the selection and Start count. Press **Start** once. Verify Queue contains B alone and A remains in Video List.
4. Reveal B’s output. Play the beginning, middle and blue ending in the independent player. Verify HEVC/MKV, duration, orientation and audio. Compare source hashes, input/output byte sizes and the history ratio. Quit and reopen. B’s saved row must open the same output. Record where a first-time user had difficulty locating the output or starting the job.

On macOS, if GPUI opens a second window or reports a startup error, capture the windows and job diagnostic. Supervisor dispatch already exists in the reviewed GPUI entry point. Treat this as a regression case until a current failure is observed.

## Requested changes and acceptance

### 1. Honor Protect during automatic replacement · shared core, both UIs

**Prior evidence.** The replacement helper removed a disposable source whose protection record read back as enabled. The manual path checked protection, while the automatic scheduler called the helper directly.

**Change.** Recheck file protection before automatic replacement mutates either path, including when protection changes after enqueue. Use the manual path’s shared protection rules. Preserve the original and any verified staged result when replacement is blocked. Surface the reason on the job. Start in `crates/media-shack-core/src/scheduler.rs`, `queue_ops.rs` and `platform/mod.rs`.

**Accept in each UI.** Mark A **Protect / Keep Original**, switch away and back, then request automatic **Replace Original** targeting its original container. Also mark a long job protected after enqueue and before publication. Verify the source path and hash, the row’s protection marker and its final explanation. On another protected copy try the completed-row **Replace** action. For a positive control, encode an unprotected disposable copy to a separate output, open **Replace**, cancel and inspect both files, then accept. It must produce the intended playable replacement exactly once. An unrelated encode failure leaves the publication case unverified.

### 2. Preserve an existing sibling when the container changes · shared core, both UIs

**Prior evidence.** The production resolver selected an unrelated `clip.mp4` as the target for `clip.mkv`. The publisher overwrote the MP4 and removed its backup.

**Change.** Distinguish the actual source from a different file already occupying the destination. Check at planning and again at publication. Block the collision or offer a distinct safe destination. Keep the verified output available for resolution. Start in `crates/media-shack-core/src/planner.rs` and `platform/mod.rs`.

**Accept in each UI.** Import only `clip.mkv` from the collision folder. Select automatic replacement to MP4. Inspect the proposed path and press Start. Decline any explicit overwrite of the unrelated sibling. Both original paths and hashes must survive, and the sibling must still play B’s blue ending. Repeat with the sibling appearing after planning, before publication. Resolve a blocked job to a fresh name and confirm that path opens A.

### 3. Publish distinct recovery outputs and protect inputs from aliases · both UIs and CLI

**Prior evidence.** Recovering `camera.mov` and `camera.mp4` produced two reports naming one output. Only the second movie survived. Giving CLI `recover` relative and absolute names for the same file changed the input before its checksum alarm. Giving `diagnose` its input as the report destination replaced the video with text and returned success.

**Change.** Reserve collision-safe names for recovery artifacts. Guard input identity and occupied destinations before writing a recovered movie or exporting a report. A post-write checksum is too late. Cover desktop, single-file CLI and batch paths. Start in `crates/media-shack-core/src/recovery/{mod,strategies}.rs`, `src-tauri/src/bin/video_recover.rs`, `src-tauri/src/commands.rs` and `crates/media-shack-gpui/src/backend_ext.rs`.

**Accept in each UI.** Diagnose and recover each same-stem movie. Export separate reports. Open the first recovered movie, finish the second recovery, then reopen the first movie **from the path in its report**. Each report must lead to its own recognizable movie. Check both input hashes. A collision prompt must preserve the first output and let the user choose a fresh path to finish the second. In the report picker, try the disposable input path and verify the source survives.

**Accept through the CLI.** Use the built `video-recover` and fresh copies in a private test directory. Record exit status, reported paths and before/after hashes for each branch.

- Run `video-recover batch inputs --output-dir recovered --json` with both same-stem inputs. Open both outputs using paths from the returned reports.
- Give `recover input.mp4 --output <absolute path to that same input.mp4>` two spellings of the same disposable file. It must refuse before changing any bytes. Also check an occupied output holding an unrelated movie.
- Give `diagnose input.mp4 --report input.mp4` the same input and report destination. Repeat the report collision with `recover`. Both must reject the write and preserve the source hash.

### 4. Report the selected recovery accurately · shared core and CLI

**Prior evidence.** A lossless H.264/AAC remux with identical decoded audio and video hashes was labeled partial because another strategy found a gap. A batch containing only an unrecoverable file returned exit code zero.

**Change.** Derive status, gaps and provenance from the candidate actually published. Preserve genuine partial results. Make batch failure visible in the process exit status while retaining an outcome for each input. Start in `crates/media-shack-core/src/recovery/strategies.rs` and `src-tauri/src/bin/video_recover.rs`.

**Accept.** Recover the healthy control, compare the decoded video and audio streams separately, and inspect its exported report. A complete lossless result must report complete recovery without gaps attributed to a discarded strategy. Repeat with a genuinely partial sample and inspect the stated omissions. Run an all-unrecoverable CLI batch, then a mixed batch containing a recoverable and an unrecoverable file. Expect nonzero exit, truthful per-file outcomes and a playable successful output in the mixed batch. In both desktop Repair views confirm that the unreadable file shows its own failed outcome and that the source hash survives.

### 5. Keep tagging and selection attached to the right file after scrolling · Tauri repair, GPUI comparison

**Prior evidence.** Initial Tauri Largest rows used registered tag commands. Recreated rows in paged tabs invoked unregistered `add_job_tag` and `remove_job_tag`.

**Change.** Use the same supported add/remove handlers for initial and recreated rows, with the visible row’s job identity. Surface a failed edit. Start in `ui/src/app.ts` and `src-tauri/src/lib.rs`.

**Accept on Tauri.** Import the 501-file fixture. In **Organize → Largest**, note the first visible name and scroll until all visible names change. Add `ui-scroll` to a newly visible file. Switch away and back. Confirm the intended file alone has the tag. Scroll away and back to recreate its row, remove the tag and reopen the view to verify removal.

**Compare on GPUI.** In **Organize → Watermarks → Collection Files & Tags**, note a visible filename from the first 60. Check only that file in Transcode. Return and use **Tag Selected**. If it reads **Tag All**, record lost selection before clicking. Verify the tag on the intended file and its absence on a neighbor. Remove it using the chip and verify after reopening.

**Accept queue selection on both.** In Video List check one early file and one beyond row 500. Switch tabs and return. Press Start. Capture the two selected names, their positions and the exact two filenames admitted to Queue.

### 6. Keep native diagnosis responsive · GPUI

**Prior evidence.** The standalone picker ran diagnosis and its full-file hash inside the window update callback.

**Change.** Run diagnosis off the UI thread, show its active state and deliver the result or error to the intended file. Start in `crates/media-shack-gpui/src/ui/repair_view.rs` and `backend_ext.rs`.

**Accept.** Use the standalone picker on a large disposable movie. While the read is still active, scroll, resize and select another visible panel. Capture a response before diagnosis finishes, then inspect the result and its filename. Try an unreadable file and verify the user can make another selection afterward.

### 7. Discover the bundled OCR helper · packaged macOS GPUI

**Prior evidence.** The package put the Python helper in `Contents/Resources/workers`. Finder-launch discovery missed that location.

**Change.** Resolve the helper from the installed bundle and expose whether the requested Python OCR engine is ready. Preserve native-model and developer-folder discovery. Start in `crates/media-shack-core/src/intelligence.rs` and the packaging steps in `.github/workflows/build.yml`.

**Accept.** Use the packaged Apple Silicon GPUI app on a test desktop with the supported Python OCR dependencies available. Launch from Finder outside the source checkout. Select the Python OCR mode, inspect engine status, and process a clip with a clear watermark whose words occur only in the picture. Verify the selected engine and a detection matching those words on the correct file. Capture engine status and the detection. If the Python dependency itself is missing, record that prerequisite separately from worker discovery. Check the native engine remains selectable.

### 8. Install updates for the running edition · packaged GPUI, Tauri regression

**Prior evidence.** macOS offered the native ZIP to a DMG mount routine. Windows portable validation looked for `media-shack.exe` inside a GPUI package containing `media-shack-gpui.exe`.

**Change.** Select, unpack, validate and relaunch the artifact for the running edition, OS and architecture. Preserve the standard DMG, Windows installer and standard portable paths. Start in `crates/media-shack-core/src/updater.rs` and `.github/workflows/build.yml`.

**Accept through Settings.** Start from an older disposable installation with a newer build available. Save a test tab containing a completed job. Check for updates, record the offered asset, download, install and relaunch. Verify the running edition and new version, open the saved tab and play its existing output. Exercise the macOS GPUI ZIP and Windows GPUI ZIP on their respective platforms, then verify the standard package formats in the sign-off matrix below. A downloaded archive alone leaves installation unverified.

## Desktop regression cases for both editions

Run the following using the named build and record what is visible in its window and on disk. Reuse evidence from the change acceptance cases when the same action, build and fixture already establish the outcome.

### Preview, pause, cancel and retry

1. Select the clock clip in inline **Preview**, press Play, seek to a recognizable scene, then select another file and return. The displayed movie must follow the selection. Record a supported poster fallback separately from moving playback.
2. Before encoding, generate a **15-second sample** away from the opening. Compare Original and Encoded at the same time and at 100% zoom. Check its length, size and elapsed time. Change CRF and inspect the stale-sample indication. Repeat on a clip shorter than 15 seconds. The sample must stop at the source boundary and leave the job and original intact.
3. Start a long encode with a second long clip waiting. Open live comparison mid-job. Capture the visible clock at two times in **Original**, **New output** and **Delta**. Seek backwards, resume live, then close and reopen Preview. The clock advances again, the same job continues, and the captured scene matches that timestamp in the final file. A dark delta is plausible for matching frames.
4. Request **Pause after current file**. Verify the second job stays waiting after the first finishes. Resume, cancel the second job while active and use that row's **Retry**. The first output stays unchanged. The second job eventually yields one complete playable movie.
5. For release coverage exercise each combination of MKV or standard MP4, HEVC or AV1, and Balanced or Best. Record resolved settings, output media information and two live timestamps for each. On one HEVC and one AV1 run per OS, end only the identified preview worker using Activity Monitor or Task Manager. Confirm the main encode advances and finishes once. If the worker cannot be identified, mark this branch Blocked. Compare a representative run with preview open and closed on the same machine. Record opening delay, stale frames, elapsed time and observed CPU/memory.

### Codec controls, imports and duplicate review

| Case | Operate the UI | Observable outcome |
| --- | --- | --- |
| Film grain and noise reduction | Encode two fresh copies of A to different paths. For AV1, set **Film Grain Synthesis** to 15 and **Denoise before encoding** on. Click its help button. For HEVC, choose **Noise Reduction → Medium (300)**. Reopen each job. | Help leaves the switch on. Media information reports the respective codecs. Job details or logs show `film-grain=15`, `film-grain-denoise=1` for AV1 and `nr-inter=300`, `nr-intra=300` for HEVC. If the edition exposes only the saved recipe, record it and leave the applied arguments unverified. |
| Independent tabs and profiles | Save a disposable **Overnight** profile. Create Family and Travel, select the profile in both and give each a different destination. Drop a nested folder into Family, switch mid-scan and add another movie to Travel via its file picker. Search for the nested file. Repeat a separate import with recursion toggled. | The correct files and proposed output folders appear in each tab. Recursion changes only the intended import. |
| Scheduling and saved settings | Start both queues. Inspect Travel's waiting reason, pause Family after its current file and reorder two waiting Travel jobs. Change Travel's profile for future additions, then explicitly apply settings to one waiting job. Quit with pending work, reopen, rename a tab and delete the disposable profile. | Only one queue encode runs at a time. Eligible work advances in the selected order. The active job and the other tab keep their settings. After relaunch, membership, saved per-job recipes, history, order and destinations still match. |
| Exact duplicate keeper | Add two byte-identical copies of A in different folders, plus distinct B, to a test library root. In **Organize**, run exact duplicate detection. Inspect full member paths, select the desired keeper wherever offered, review the proposed action and cancel. | Only the copies of A belong to the group. The proposed action identifies its affected paths and preserves the chosen keeper. All three hashes survive cancellation. |
| Library rescan after deletion | Index two matching synthetic videos in separate roots, run **Exact**, select both in the Library, and delete only one through the test filesystem. Rescan its root. Repeat after deleting a nested folder, after deleting the attached folder while its original device is still available, with a canceled scan, with an unreadable folder, and with an unmounted share. | A complete scan removes only the missing path and its selection; the surviving path and unrelated selections remain. No duplicate group or badge remains for the pair. A confirmed folder deletion removes its missing descendants without deleting the indexed history. An incomplete scan or disconnected share leaves previous entries intact and reports the unavailable scope. Repeat in both editions. |
| Rescan preserves copies and staged work | Index three byte-identical synthetic clips. Delete the exact group's stored anchor and rescan. Separately, rescan an imported folder with a source removed; stop during “Probing changed videos”. Retry with a pending staged result for that missing source. | The two surviving clips still have an exact group and badges. Stop does not commit queue retirement. The staged result remains linked to its job; a matching path with different file identity must not silently become the target of Replace. |

### Media, interruption and drive handling

| Case | Operate the UI | Observable outcome |
| --- | --- | --- |
| Mixed batch | Stage an unreadable file. Queue valid A, a clip that fails mid-encode, then valid B. Try **Continue** and **Pause on first error** separately. Retry the failed row. | The staging error identifies its cause. Continue finishes A and B. Pause holds B until resumed. The failed source survives. A partial is never presented as a completed movie. Retry targets that row. |
| Track compatibility | Request MP4 for the multitrack MKV. Inspect the conflict and choose **Use MKV for this file**. Play the result, switch languages, enable subtitles and visit the chapter. | The UI explains the affected tracks. The MKV retains the planned tracks, flags, attachment and chapter. Another waiting MP4 keeps its recipe. |
| Rotated, VFR, silent and HDR footage | Encode the supported samples. Inspect orientation, track count, timing at the beginning and end, and HDR metadata. | Output matches the intended presentation. An unsupported HDR workflow gives **Needs attention** with a reason. |
| Folder output collisions | Pre-create a recognizable destination movie. Import same-name files from different folders, a Unicode filename and a duplicate drop in ordinary folder-output mode. | The sources stay distinguishable, the duplicate decision is visible, and output names are distinct. The pre-existing file's hash survives. |
| Close and reopen | During an active encode choose **Keep running**, reopen, then try **Stop and quit** on another attempt with pending work. | Only the intended attempt stops. The reopened queue distinguishes finished, interrupted and pending work. |
| Crash during encode or publication | Force-quit the isolated app mid-encode. Relaunch and retry. Repeat near finalization with fresh copies. Record the phase actually observed. | The encoder exits or is reaped. Relaunch explains the outcome, preserves sources and yields at most one complete result. Record any phase that could not be reached. |
| Disk reserve | On a size-limited test volume, set the reserve above available space before Start. In a separate run begin above the reserve and cross it during encoding. Queue another job on a healthy volume. | The app identifies the affected drive, holds its jobs and allows eligible work on the healthy destination. Adjust space or destination and retry. Originals survive. |
| Minimum savings | Measure one encode, then repeat with a savings minimum above the measured reduction and another below it. Keep source and recipe the same. | The first reports **Below savings target**, preserves the source and excludes the staged movie from published totals. The second publishes a playable movie. |
| Detachable destination | Safely disconnect the disposable test volume during a job, then reconnect and retry. | The app waits for the correct volume, keeps the source and avoids publishing into a different folder that reuses its path. |

### Recoverable source cleanup

Use a disposable test account or volume. Inspect the source folder, output folder and OS Trash or Recycle Bin. Compare hashes before and after each branch. Leave unrelated items in Trash alone.

| Branch | Action and required evidence |
| --- | --- |
| Default and declined consent | Finish once with **Keep originals**. In a separate batch decline confirmation for automatic Trash. Both named copies remain at their original paths. |
| Confirmed recoverable Trash | Approve one named source on a supported volume. Confirm full verification finished, play the output, find the original in Trash, restore it through the OS and compare its hash. |
| Consent scope | Queue the same source in two tabs. Approve cleanup on the first while the second is pending. Add a different file after consent. The pending job keeps access to its source and the new file receives no inherited consent. |
| Files changed after encoding | In review mode substitute a different file at the completed output path before requesting cleanup. Repeat with a different file at the original source path. Cleanup detects each identity change and both replacement files survive. |
| Ineligible work | Cancel or interrupt verification. Try cleanup on the interrupted attempt, a sample and a failed encode. All remain ineligible. Retry creates a fresh attempt. |
| Unsupported Trash | Request cleanup on a volume without verified recoverable Trash. The UI identifies the limitation, preserves the original and leaves the valid output Completed. |

### Check scope for output-only actions

| Action | Checks that belong here |
| --- | --- |
| **Delete Output**, **Delete Permanently & Remove**, and Trash Output | Verify ownership, size and recorded content of the encoded file only. Reject identical paths, hard links or resolved aliases to the original; those checks need only path metadata. A missing, content-edited, or data-read-denied original is not a reason to keep a verified separate output. If path metadata itself is denied or unreliable, do not assume it is a distinct file. An output review approves only the concrete job, target identity and action. Recheck target metadata just before removal; verified OS Trash additionally checks the open target before moving it. |
| **Remove from Queue / Keep Files** | Do not check either file's contents. Refuse to reset an actively processing job; it can still write output and update its queue record. |
| **Discard Staged & Reset** | Confirm the stored staged path, reject active jobs, non-regular targets and original aliases, and report deletion errors without clearing the row. Do not validate publishing regex, reserve destination names or discover FFmpeg. Leave other files in the staging directory alone. |
| **Compare Staged / Reveal** | Comparison needs the actual media pair; its decoder validates authorized paths and may fail if either file is unavailable. Reveal only needs its path. Neither needs a writable output destination or recoverable Trash support. |
| **Replace Original / Revert / Trash Original** | Keep original/output and coverage checks where applicable. These actions use a verified replacement or need a proven usable original to switch back to. Keep protected-source, same-file, last-copy, duplicate-target and safe publication/Trash checks. |
| **Publish / Queue Add / Start** | Keep checks on relevant destinations, unfinished sibling work, actual collisions, recipe compatibility and exact admission consent. They prevent accidental overwrites, unworkable jobs and unreviewed source deletion; they are not prerequisites for read-only or discard actions. |

Regression fixtures: use `dequeue_progress_counts_hash_bytes_and_preserves_review_guards`,
`output_deletion_` and `batch_discard_ignores_publish_settings_and_preserves_other_files`
from the core release tests. With GPUI test selectors enabled run
`native_delete_output_and_remove_uses_real_worker_without_original`. Build Svelte,
then run `CHROME_PATH=/path/to/chromium node stress/test-output-removal.mjs` with
Playwright Core. That browser check uses synthetic IPC and does not prove native
WebView or OS Trash behavior. The reference dequeue fixture reads 2 MiB of output
instead of 8 MiB total (including 6 MiB of needless original sampling).

## Package and overnight sign-off

**v0.5.13 workspace navigation and notification checks.** Run the core queue
test filtered by stale_runtime_write and the mounted GPUI suite filtered by
mounted_ (queue-benchmark with native test selectors). The regression clicks
Queue → Playground, completes a delayed scheduler metadata write, and checks
that the accepted refresh stays on Playground. An explicit return to Transcode
must keep its existing Queue subview. Run stress/test-mode-notices.mjs against
the production Svelte build and synthetic IPC at normal and compact sizes.
Test early/late snapshots, rapid mode changes, real enqueue, overlapping
notifications, focus, reduced motion, one history entry and Retry after a
failed workspace refresh, including Message Center with the footer hidden.
TEST_BASELINE=1 replays the confirmed obsolete DB mode into the previous
renderer, rather than pretending the browser harness uses the native database.
These checks do not replace the tagged packaging workflow or physical desktop
sign-off.

**v0.5.12 menu and Queue Edit checks.** Run the mounted GPUI tests filtered by
native_queue_ with queue-benchmark and GPUI test selectors enabled, and
stress/test-context-menus.mjs plus stress/test-recipe-help.mjs against the
production Svelte build with synthetic IPC. The long Queue fixture (24 named
presets) exits the old viewport; the revised context menu scrolls independently,
keeps the table still, and restores focus on Escape. Exercise quick-action
keyboard activation and Cancel before destructive mutation. Check both modal
sizes and a constrained offscreen viewport, including the four-option denoise
table, one scroll body, reachable footer, draft preservation, and two-stage
Escape. These checks are not installed WebView or physical desktop input
sign-off; release packaging still follows the tagged workflow.

**v0.5.11 hosted runner fallback.** Both Apple Silicon jobs use GitHub's macOS 15 ARM64 image and explicitly select Xcode 26.3 (macOS 26.2 SDK), with Metal checked before Rust work and image-specific native caches. This changes the CI host, not the Apple Silicon target, deployment setting, installed-app capability rules, test suite or signing process. Validation covers complete patch and minor release asset sets and rejects missing/empty assets; native builds must still pass the tagged workflow.

**v0.5.10 output-only checks.** The Linux cloud core suite passed all 269 standard tests, with eight opt-in cases skipped. The real GPUI test window exercised Cancel and Delete Permanently & Remove with a synthetic unavailable original; the output was removed and the job returned to the Video List. The production Svelte fixture passed comparison, cancel, matching output progress, failure and retry at 1320×800 and 860×640 with simulated IPC. Type checks, 27 frontend tests and 60 parity checks passed. Installed desktop and OS Trash sign-off are separate.

**v0.5.8 preview cache and activity checks.** Linux cloud, isolated synthetic data. Core release-profile tests and mounted GPUI tests passed. Run `cargo test --release -p media-shack-core --test cache_timing -- --ignored --nocapture` for the opt-in 517-file timing probe. With GPUI's test support and debug selectors enabled, run the `native_cache_switch_uses_real_worker` test: Settings → Privacy and Cache Management, blocked writer, simulated download, six tab switches, real encrypted/decrypted files, missing-key refusal. `npm run build`, then `CHROME_PATH=/path/to/chrome node stress/test-cache-tasks.mjs` with Playwright Core exercises the production Svelte UI against in-memory IPC at 1320×800 and 860×640. It records successive frames and checks simultaneous activities, slow/failing task reads, rapid controls, Pause/Resume/Stop, retry and failure. These are not installed-app or network tests. Recheck packaged controls with `--ui-test-window` on each supported desktop; do not import user media.

Local automated evidence for `v0.4.60` (15 release-mode core tests and the 50k physical catalog/duplicate rerun) is recorded in [stress/RESULTS.md](stress/RESULTS.md#v0460-measured-outcomes); installed desktop checks remain unrun.

| Test installation | Package | Build or artifact | Desktop result and evidence |
| --- | --- | --- | --- |
| macOS Apple Silicon · Tauri | DMG | | Unrun |
| macOS Apple Silicon · GPUI | ZIP with app bundle | | Unrun |
| macOS Intel · Tauri | DMG | | Unrun |
| Windows x64 · Tauri | NSIS installer | | Unrun |
| Windows x64 · Tauri | Portable ZIP | | Unrun |
| Windows x64 · GPUI | Portable ZIP | | Unrun |

- For each candidate, match the three package manifest versions, workspace lockfile, Tauri configuration and tag. Record the artifact filename, size, signing or notarization status, detected FFmpeg/ffprobe version and observed launch behavior. Apply change 8 to the corresponding older test installation.
- Start two queues with enough real footage for an overnight run, one bad input, background priority, keep-awake and Keep originals. Record start time, free space, queue order and power settings. On a laptop use AC power with the lid open. Use the desktop briefly, minimize the app and allow the display to sleep. In the morning inspect both histories, the failed row, ratios, remaining space and first and last playable outputs. Verify the sleep request is released when idle.
- Check Retina on macOS and 100%, 150% and 200% scaling on Windows. Resize, switch light/dark mode, navigate with the keyboard and move the window between available displays. Start, Pause, row expansion, Preview and cleanup choices must stay visible and operable.
- Record any loss of a source, unrelated overwrite, broken output reported complete, drop into the wrong tab, or preview failure that kills the main encode as a release blocker. Identify the filesystem and volume for cleanup or replacement failures.

## Completion record

For each requested change report **Implemented**, **Already present** or **Open**, include the affected files, and link to its acceptance evidence. Classify each test separately as **Passed**, **Failed**, **Blocked** or **Unrun**. A missing build, prerequisite or test desktop is Blocked. A witnessed mismatch is Failed. Leave each untested platform or package explicitly Unrun.

| Change or case / branch | Edition, build, OS | Fixture and last action | Expected | Observed | Result | Evidence |
| --- | --- | --- | --- | --- | --- | --- |
| | | | | | | Screenshot or job message, output path, player info, hashes or CLI exit status |

Include the shortest reproduction and exact visible error for failures. For an apparent stall, give two timestamped observations and whether the window accepted another action. Preserve the remaining evidence after an unexpected file mutation and continue independent cases using fresh copies. A source-code trace or a component reproduction can explain a failure. Record a desktop pass only after observing that edition on that build.

### Playground experiments and rescan identity (post-v0.4.75)

Cloud Linux, isolated app data and generated clips only. Playground code:
`0207a9b`, `f193a09`, `c263ad9`, `d112c52`. Cache correction: `4c0e078`.

| Entry point | Acceptance evidence |
| --- | --- |
| Tauri production Svelte in Chromium, **in-memory IPC** | Direct and modal Forward activated the selected source in the same queue; the independent picker could add a second clip. Returning with an existing or new source retained the comparison. Saved preset, three axes, keyboard codec selection, frozen per-clip requests, stale/early events, Stop during startup, unavailable input and excessive selection were exercised. Six Playground and six desktop scenarios passed. This does **not** exercise Tauri's native command transport. |
| GPUI offscreen controls → SQLite → FFmpeg/ffprobe | Imported three synthetic clips through the file-picker completion callback. Forward activated B, and the queue picker added A. A 24-variant request launched nothing. Three CRFs × two bit depths × one effort × two clips produced 12 actual HEVC files, 40 frames each. Both clip results retained the saved preset's unswept settings despite edits during the run. AV1 Film Grain produced a 40-frame SVT-AV1 file. Run Current and Run All stayed within 820 × 520. Stop did not start the next clip. The source bytes and queue records were unchanged. A separate encode → Review → Inspect → preset → requeue workflow also passed. |
| Rescan and cleanup | On `741ee8d`, swapping equal-length files could attach history to the old path. Before the fix (`d112c52`), repeated swap checks failed 16/16 across two Linux filesystems. With `4c0e078` the regression forces equal timestamps and passed 16/16. Changing the file or volume identity misses the cache, a stale full hash is not retained, and a real old-schema SQLite row misses until fresh capture. All 32 rescan and 12 cleanup cases passed. No destructive operation was inferred from the old history mismatch. |

The editor exposes Fixed or Parameterized for each applicable setting. HEVC and
AV1 have separate Effort, CRF, and codec-specific drafts. A fixed value does not
multiply the run count; codec comparisons sum each encoder’s matrix. Exercise
fixed→parameterized→fixed restoration, incompatible values, at least three
parameters and mixed codecs on one and multiple clips. There is no fixed per-clip,
clip-count, or total-output admission cap. Display the exact count and process
clips and variants sequentially; Stop prevents later work from being admitted.
Exercise more than 16 variants per clip and more than 64 outputs total. Do not
silently truncate a request. The rescan cache now checks volume and file identity in addition to path, size and mtime;
it is not a new full-file integrity check for in-place edits that restore those
attributes and does not repair previously misattributed histories.

Reproduction:
- Build with `npm run build`, start `STRESS_PORT=4494 python3 stress/server.py`,
  then run `node stress/test-playground.mjs` and `node stress/test-tab-views.mjs`
  with `playwright-core` resolvable and `CHROME_PATH` set.
- With FFmpeg (libx264, libx265, libsvtav1) and ffprobe available, run
  `cargo test -p media-shack-gpui --features queue-benchmark native_real_playground -- --ignored --test-threads=1 --nocapture`
  and repeat with `native_real_encode` in place of `native_real_playground`.
  These debug GPUI harnesses use offscreen windows, not a physical desktop.
- Run `cargo test -p media-shack-core -p media-shack-gpui --features queue-benchmark -- --test-threads=1`.
  Use disposable directories on the same filesystem for `TMPDIR` and
  `XDG_DATA_HOME` on Linux so the recoverable Trash fixture can operate.
  Core: 247 passed, 8 ignored. GPUI: 50 passed, 4 ignored. The two real
  workflows above were run separately from the default suite.

Physical OS file dialogs, native WebView, installed macOS/Windows builds
and visual playback quality were not checked in this pass.

### 0.4.0 queue and comparison checks

| Edition | Fixture and action | Observed |
| --- | --- | --- |
| Tauri on Apple Silicon | Open the six-frame Explore storyboard for a five-second H.264 clip, then reopen it. | All six frames appeared. The FFmpeg invocation log contained six frame extractions across both opens. |
| GPUI on Apple Silicon | Compare generated identical and lossy video frames, seek near the end, then release both decoder contexts. | Identical frames had zero mean absolute error. The lossy encode had a nonzero difference, including after seeking. |
| Shared queue core | Queue two replacement candidates for one source, then exercise replacement with sibling records. | The focused queue tests passed for distinct destinations, source identity and sibling record updates. |

| Tauri on Apple Silicon, filename grouping | Group one source with three variants and a different file interleaved at #2, then turn grouping off. | The grouped source showed #1, #3 and #4. The flat table restored #1, #2, #3, #4. The sidebar copy action confirmed success, and the completed pair opened with both frames and measured delta. |

### Forward and preview-cache regression checks (post-0.5.0)

Use a disposable profile and three synthetic clips. Do not use personal media.

- In Explore, check B while another tab is open. Forward original → Transcode
  should activate B in this queue without creating a tab, importing a second
  copy, or changing the other queue. Repeat with explicit New Tab and repaired
  outputs: these still use the transfer path. Forward to Playground should
  continue to activate the exact source.
- Warm A, leave B and C cold, turn background preview generation off, then
  reopen the table. A displays from disk. Clicking B generates and persists B
  only. A failure must settle rather than restart on each render; retry by
  explicit action or after changing the source. Cover both list and gallery.
- With warming still off, run Encrypt from Cache or Privacy. Both controls
  start the same background job. Check progress, reject a simultaneous
  migration, and verify an in-flight writer finishes before the scan. Test
  posters, storyboards, analysis frames and legacy inline proxies. Verify
  readable encrypted samples with the source offline. During encryption use
  direct playback, not creation of a persistent plaintext MP4 proxy.
- Simulate a conflicting destination, failed SQL update, cancellation and
  missing key. No loss of the last readable original, no silent plaintext
  fallback or automatic retry loop. Resolve the error and rerun explicitly.

Cloud Linux checks: run the serial Rust suites and both ignored native workflows
described above. The offscreen native_real_playground fixture exercises the
A/B/C scenario and same-tab Forward through real GPUI controls. Core fixtures
cover a blocked writer, recovery, authenticated readback and offline analysis.
The serial suites passed (250 core, 51 GPUI; 8 and 4 ignored respectively);
native_real_encode and native_real_playground also passed separately.
Run npm run check (27 tests and both Svelte checks), npm run build, and
python3 scripts/check-ui-parity.py (60 checks). The mounted Svelte Settings
controls emitted the same action at 640 and 960 px with mocked IPC. These
checks do not establish installed WebView or physical desktop behavior.

### Edit working tabs

- New Edit mode starts with no implicit files. Add explicit local clips, Forward or drag checked Transcode rows (only the dragged row if it is not checked). Drop on the Edit mode control for a new tab or on an existing Edit tab for inclusion there. Playground drop opens the selected clip in the existing workset. Move between Edit tabs transfers a working reference, not media; duplicates and unresolved actions on that clip block move without losing either workset.
- Add Rotate then Flip. The second action reads the accepted prior output, never the original by fallback. Check both footprints are intact. Stop must pause admission of later steps; Retry is explicit; a write that may have published before interruption cannot silently retry. Clear affects the action list, never source or output files.
- Cloud: production Svelte with synthetic IPC `node stress/test-edit-workspace.mjs`; offscreen GPUI with real SQLite `cargo test --release -p media-shack-gpui --features queue-benchmark native_edit_workspace`; real FFmpeg/ffprobe incl. libx265 `cargo test --release -p media-shack-core --lib edit_workspace_real -- --ignored` (override tool paths with `MEDIA_SHACK_TEST_FFMPEG` and `MEDIA_SHACK_TEST_FFPROBE`). Native release matrix and physical drag from Finder/Explorer remain separate package checks.

### Update while queues are running

With isolated synthetic files, start at least two concurrent encodes and leave additional jobs waiting in both an active and a manually paused queue. Choose **Update & Restart** (Tauri) or **Download & Install** (GPUI). No new job may start, including a duplicate output spawned by the finishing job. Wait for both running jobs; only then can the updater install. After reopening, the active queue resumes its waiting jobs without needing the general auto-resume preference. The manually paused queue stays paused. Cancel during the wait and inject an installer failure separately: both must release the admission hold without changing the queue's pause choices. If using a synthetic updater, verify the installed package's handoff and relaunch separately on each supported platform.
