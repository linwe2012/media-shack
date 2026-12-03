# FFmpeg Queue follow-up review and agent handoff

## Current findings for v0.3.105

Reviewed December 3, 2026 at `561e2ff`. This release implements changes for all eight findings from the first pass. **The largest measured application-speed opportunity is now Explore List.** The strongest remaining correctness concern is the order in which overlapping preview requests change shared state. Each task below has an acceptance case. Use the same media, encoding recipe, generated FFmpeg arguments and verification settings for speed comparisons. [Reviewed release](https://github.com/linwe2012/media-shack/tree/561e2ff03b18ea36dd7d727b68ce4e2e07246fe8) · [Original architecture review](Improv.md)

### Where to work next

1. **Window Explore List and preserve selection.** On the same 10,000-file paged fixture, the released Gallery mounted 18 cards at the top and 12 at the bottom at a 756 × 382 viewport. The last file was reachable. Switching to List mounted 10,000 articles. List asks for the entire sorted slice on every rebuild. Reuse the gallery’s visible-range approach with list row heights. Test first, middle and last rows, keyboard focus, filter changes, and selection across view switches at 10k and 50k. Record mounted rows and filter-to-paint latency. [List slice](https://github.com/linwe2012/media-shack/blob/561e2ff03b18ea36dd7d727b68ce4e2e07246fe8/ui/src/explore/ExploreWorkspace.svelte#L119) · [List rendering](https://github.com/linwe2012/media-shack/blob/561e2ff03b18ea36dd7d727b68ce4e2e07246fe8/ui/src/explore/ExploreWorkspace.svelte#L309)
2. **Make the latest live-preview request win in the core.** GPUI now runs capture off the UI thread, resumes the existing session, and rejects stale results before updating the view. The background calls can still reach the core out of order. An older seek can set the shared seek target after Resume has cleared it. Conditional stop also checks the session and clears the active state in separate operations. Carry session and request IDs through the core mutation, or serialize these operations per session. Test with a barrier that delays the older seek until after Resume, then separately interleave a stale stop with a new job starting. Assert the stored seek target, current job and advancing frame sequence. This is a source-traced concurrency issue. [GPUI request](https://github.com/linwe2012/media-shack/blob/561e2ff03b18ea36dd7d727b68ce4e2e07246fe8/crates/media-shack-gpui/src/ui/preview_modal.rs#L243) · [Seek and conditional stop](https://github.com/linwe2012/media-shack/blob/561e2ff03b18ea36dd7d727b68ce4e2e07246fe8/crates/media-shack-core/src/preview.rs#L627)
3. **Repair the 50k benchmark fixture.** The mock creates a plan without `tracks`. The job details panel reads `plan.tracks.length`, which throws during selection. Waiting 450 ms and clicking a freshly queried disclosure button still left the row collapsed. Adding only `tracks: []` to a disposable copy of the mock made the unmodified 50k benchmark pass, including row expansion and track details. Generate fixture plans with the required fields, and make the benchmark surface browser exceptions alongside failed assertions. [Mock plan](https://github.com/linwe2012/media-shack/blob/561e2ff03b18ea36dd7d727b68ce4e2e07246fe8/stress/mock-tauri.js#L83) · [Job details](https://github.com/linwe2012/media-shack/blob/561e2ff03b18ea36dd7d727b68ce4e2e07246fe8/ui/src/setup/JobDetails.svelte#L288) · [Rust plan type](https://github.com/linwe2012/media-shack/blob/561e2ff03b18ea36dd7d727b68ce4e2e07246fe8/crates/media-shack-core/src/models.rs#L756)
4. **Bound the work to review one original for cleanup.** Opening the GPUI dialog now fetches candidates once in the background and exposes errors. The builder still loads all jobs and probes Trash availability for every completed job in the queue before GPUI filters to the selected IDs. Pass the selection into the query, and retain targeted cross-queue checks for other jobs referencing the source. With one selected job in a 10k-job database, count decoded records and Trash probes. A protected or replaced file must still be refused at execution. [GPUI request and filter](https://github.com/linwe2012/media-shack/blob/561e2ff03b18ea36dd7d727b68ce4e2e07246fe8/crates/media-shack-gpui/src/ui/app_shell.rs#L1752) · [Core discovery](https://github.com/linwe2012/media-shack/blob/561e2ff03b18ea36dd7d727b68ce4e2e07246fe8/crates/media-shack-core/src/cleanup.rs#L362)
5. **Retry a visible GPUI poster after a transient failure.** Scrolling now schedules the visible range and deduplicates background requests by source path. A failed request records a five-second deadline. The retry loop checks that deadline on a subsequent render or scheduling call. Add a wake-up for the earliest outstanding visible retry. With an idle gallery, fail one extraction, restore the tool, and verify the visible poster appears without another scroll. Measure extraction attempts when the user changes tabs. [Retry and scheduling](https://github.com/linwe2012/media-shack/blob/561e2ff03b18ea36dd7d727b68ce4e2e07246fe8/crates/media-shack-gpui/src/ui/app_shell.rs#L1646) · [Gallery visible range](https://github.com/linwe2012/media-shack/blob/561e2ff03b18ea36dd7d727b68ce4e2e07246fe8/crates/media-shack-gpui/src/ui/app_shell.rs#L7611)

### Status of the eight earlier findings

| Earlier finding | Verified change in v0.3.105 | Remaining acceptance |
| --- | --- | --- |
| Face consent and purge | Both GPUI controls use the saved backend value. A failed preference write has a regression test. Purge has a confirmation. | Cancel Purge in the packaged app against a disposable group and check that the crop and group survive. |
| Tauri Explore gallery | Card count fell from 10,000 in the previous fixture run to 18 initially in the release check. | Repeat selection and resize at another viewport. Explore List is task 1. |
| GPUI Resume Live | Resume clears the seek target on the same session. Capture runs off the UI thread and carries delta settings. | Exercise the overlapping requests in task 2. |
| GPUI poster warming | The virtual grid requests newly visible rows. In-flight deduplication and failure backoff replaced the first-80 limit. | Test automatic recovery as in task 5 using real disposable media. |
| Cleanup discovery | Rendering reads cached candidates. Loading, error and retry states are explicit. | Measure work per selected item as in task 4. |
| Move by Tag and duplicate keeper | Move review lists paths and conflicts. Duplicate groups show members and let users choose the keeper. Suggested or first member is preselected. | Cancel a cross-volume move and merge tags into the second asset of a three-member group. Verify paths and tags. |
| Package versions | Core, GPUI, Tauri, the lockfile and Tauri configuration agree on `0.3.105`. | Update the release checklist’s `0.3.104` label when next recording release measurements. |
| Shared poster writer | Analysis scores each sampled frame once. Both producers validate the temporary image before publishing it. Atomic publication and invalid-image tests pass. | If a previously cached poster fails to decode, evict and regenerate it. Existing cache hits still use a size check. |

**Remaining GPUI–Tauri differences.** GPUI already supports drop import, filtered reordering, ordinary Library paging, individual OCR review and tracked multi-file integrity. Tauri’s searchable source list with individual removal and its stacked path/text rules are still candidates for GPUI. In the other direction, GPUI’s root dialog exposes recursion, exclusions, symlink handling and analysis level, while Tauri’s folder picker uses defaults. GPUI’s Repair history fetches 50 entries. Test browsing older results if the product needs full history. [Tauri source drawer](https://github.com/linwe2012/media-shack/blob/561e2ff03b18ea36dd7d727b68ce4e2e07246fe8/ui/src/chrome/LineageSourcesDrawer.svelte#L30) · [GPUI root options](https://github.com/linwe2012/media-shack/blob/561e2ff03b18ea36dd7d727b68ce4e2e07246fe8/crates/media-shack-gpui/src/ui/library_view.rs#L250) · [Tauri root picker](https://github.com/linwe2012/media-shack/blob/561e2ff03b18ea36dd7d727b68ce4e2e07246fe8/ui/src/platform.ts#L1072) · [Repair history](https://github.com/linwe2012/media-shack/blob/561e2ff03b18ea36dd7d727b68ce4e2e07246fe8/crates/media-shack-gpui/src/ui/repair_view.rs#L26)

**Verification.** All 71 Rust workspace tests passed on macOS, including six GPUI tests. Both Svelte checks reported zero errors and warnings, the production build succeeded with a 741 kB minified JavaScript chunk warning, and the ten-pattern parity guard passed. The browser checks used Chrome and a mock Tauri bridge. The corrected 50k fixture completed with 50,000 queue rows and 1,500,367 elements under the queue in its full-DOM configuration. That result is a separate Transcode baseline. Packaged GPUI/Tauri interaction tests and native p50/p95 latency measurements remain open.

<details>
<summary>Earlier findings and acceptance cases from v0.3.104 and the unpublished snapshot</summary>


Reviewed December 3, 2026. The published baseline is v0.3.104 (`211d0d5`). The local review includes all 32 tracked files with staged or unstaged changes on top of it. To identify that exact snapshot, the SHA-256 of `git diff --binary --no-ext-diff HEAD -- .` was `ffe8b53a21cf89fb9c24ca607bd1dab1b193b849d35e82b83daa1aff36070759`. A fresh GitHub checkout contains the release-side code. Findings marked **local** refer to the unpublished snapshot. [Reviewed release](https://github.com/linwe2012/media-shack/tree/211d0d521d76d5361ab3c659b7bbf3427340aca4) · [Earlier review](Improv.md)

Start with the face-consent control for correctness and the Tauri Explore gallery for application speed. For performance comparisons, use identical media, recipes, stream mapping, generated encoding arguments and verification settings. Measure the time and work the application spends responding to the user.

## Findings and acceptance cases

### 1. Make face-grouping consent reflect the saved value · Release and local

Both GPUI toggles change the displayed value, discard the result of `faces_set_enabled`, and persist the UI preference. If saving an opt-out fails, the control can show Off while the backend still permits grouping. The backend already checks the database before grouping. The released Purge action also executes immediately. The local Organize view adds confirmation and cancellation.

**Change and verify.** Give both toggles one handler. On a successful write, display the saved value. On failure, display the authoritative state and the error. Inject a failed On → Off write, try grouping, and relaunch. Test cancelling Purge against a disposable database containing a known group and crop. Release anchors are `app_shell.rs:9479` and `organize_view.rs:744`. Local anchors are `app_shell.rs:9523`, `app_shell.rs:15127` and `organize_view.rs:937` under `crates/media-shack-gpui/src/ui/`. [Backend consent check](https://github.com/linwe2012/media-shack/blob/211d0d521d76d5361ab3c659b7bbf3427340aca4/crates/media-shack-gpui/src/backend_ext.rs#L1338)

### 2. Window the Tauri Explore gallery · Release and local

The 10,000-file paged browser fixture produced **10,000 mounted gallery cards, 50,000 buttons and 250,000 descendant elements** inside the grid after background loading completed. `renderExploreView` uses the accumulated job buffer, sorts and maps the rows, and Svelte mounts every card. The initial snapshot page limits only the first render. Lazy image loading still leaves all those controls in the DOM. [Explore controller](https://github.com/linwe2012/media-shack/blob/211d0d521d76d5361ab3c659b7bbf3427340aca4/ui/src/app.ts#L2162) · [Gallery loop](https://github.com/linwe2012/media-shack/blob/211d0d521d76d5361ab3c659b7bbf3427340aca4/ui/src/explore/ExploreWorkspace.svelte#L195)

**Change and verify.** Keep a filtered, sorted ID list. Build card data and mount controls for the visible grid rows plus a small overscan. Reuse the Transcode gallery’s windowing approach where it fits. Open `/stress/?size=10k&paged=1`, wait for full load and switch to Explore Gallery. Record mounted cards, filter-to-paint latency and scroll responsiveness at 10k and 50k. Verify that the last item is reachable and that selecting it survives a view switch.

### 3. Keep Resume Live from stopping its own preview · Local

Resume Live starts a new GPUI polling generation. When the old poller next wakes, it sees the generation mismatch and calls the shared `stop_live_preview()`. The core stops the active worker and clears its frames, which now belong to the newly resumed session. Manual scrub clicks also call a synchronous frame capture on the GPUI event thread. See `crates/media-shack-gpui/src/ui/preview_modal.rs:186`, `:209`, `:499`, `:540`, and `crates/media-shack-core/src/preview.rs:620`, `:641`.

**Change and verify.** Resume the existing session by clearing its seek target. Give the active owner responsibility for stopping it and discard stale async results. Run frame capture off the event thread. During a live job, seek twice, resume, wait several polling intervals, then switch jobs. Check that frame sequence and time advance for the current job and that input remains responsive.

### 4. Load GPUI posters for the visible files and retry transient failures · Local

`ensure_posters_warmed_for_active_tab` takes the first 80 filtered jobs. Scrolling the virtual gallery reads cached paths without scheduling the newly visible files. A failed extraction inserts `None` into the map, and `contains_key` makes later background passes skip that job. Opening a preview individually can take a separate warming path. See `crates/media-shack-gpui/src/ui/app_shell.rs:1607`, `:1642`, `:7448` and `:8398`.

**Change and verify.** Schedule the visible range and a bounded look-ahead, deduplicate in-flight requests by poster key, and allow transient failures to retry. With a cold cache, open 200 videos and scroll straight to item 150. Its poster should appear without opening it individually. Fail the first extraction for one visible item, restore the tool, and verify recovery. Count extractions during rapid scrolling.

### 5. Move cleanup discovery out of GPUI rendering · Local

Every render of `render_batch_resolve_modal` calls `get_cleanup_candidates` and then filters to the selected IDs. The core loads all jobs, evaluates completed jobs in the queue, and probes Trash support before returning. A repaint can repeat the database and filesystem work even for a single selected job. An error currently appears as an empty candidate list. See `crates/media-shack-gpui/src/ui/palette.rs:894` and `:909`. [Core candidate builder](https://github.com/linwe2012/media-shack/blob/211d0d521d76d5361ab3c659b7bbf3427340aca4/crates/media-shack-core/src/cleanup.rs#L362)

**Change and verify.** Fetch the review data off the UI thread on selection or queue changes, expose loading and error states, and retain the core’s identity and protection checks at execution. Instrument the builder with a 10k-job database. Opening the modal should trigger one load for a stable selection. Typing in the destination field and repainting should trigger zero further loads. Changing a file after review must still block unsafe cleanup.

### 6. Show the affected files before a move or metadata merge

- **Move by Tag · Release and local.** GPUI Library already displays each planned path and collision. Organize’s separate Move by Tag action displays a count, tag and destination before offering Execute. Reuse the per-file plan presentation. Preview a collision and a cross-volume move, inspect both paths, then cancel and verify that both files remain in place. Local `crates/media-shack-gpui/src/ui/organize_view.rs:770`. [Released action](https://github.com/linwe2012/media-shack/blob/211d0d521d76d5361ab3c659b7bbf3427340aca4/crates/media-shack-gpui/src/ui/organize_view.rs#L615)
- **Duplicate tag merge · Local.** The first returned group member becomes the keeper without a member picker. Show paths and let the user choose which asset receives the tags. In a three-member group, choose the second asset and verify that it receives the tags and all files survive. See `crates/media-shack-gpui/src/ui/organize_view.rs:410` and `:442`.

### 7. Reconcile package versions before releasing the local changes · Local

The local Tauri configuration and package manifests identify this build as `0.3.102`. The published baseline is `0.3.104`. Both update adapters use the compiled package version, so a build of this snapshot can offer the already reviewed release as an upgrade. Reconcile the version and lockfile with the intended release. Check both installed version displays and the updater’s same-version decision before tagging. [Tauri adapter](https://github.com/linwe2012/media-shack/blob/211d0d521d76d5361ab3c659b7bbf3427340aca4/src-tauri/src/commands.rs#L3418) · [GPUI adapter](https://github.com/linwe2012/media-shack/blob/211d0d521d76d5361ab3c659b7bbf3427340aca4/crates/media-shack-gpui/src/backend_ext.rs#L2038)

### 8. Publish complete posters through one shared writer · Local

Analysis saves its chosen JPEG directly to the final cache path. Both frontends accept a file at that path once it reaches 256 bytes. A reader can open a partial JPEG, and a failed write can leave a file that passes future size checks. The smart-poster extractor already writes the candidate to a temporary path and renames it. Analysis also decodes both candidates inside each `max_by` comparison, so the current winner can be decoded repeatedly. See `crates/media-shack-core/src/analysis.rs:400`, `:426` and `crates/media-shack-core/src/preview.rs:1148`, `:1433`.

**Change and verify.** Use one shared publication path for analysis and smart posters. Score each candidate once, save the winner into a unique temporary file in the destination directory, finish and validate it, then publish and register it. Inject a write failure and perform a concurrent gallery read. Every returned poster must decode successfully, and retry must recover. Count score evaluations against the number of sampled frames.

## Where the earlier GPUI–Tauri gaps stand

| Workflow | Present in v0.3.104 | Local progress and remaining acceptance |
| --- | --- | --- |
| Batch file operations | GPUI Library shows individual planned paths and conflicts. | Organize’s Move by Tag needs the same review. See finding 6. |
| Face controls | Group Faces consults stored consent. | Global purge has a confirmation. Verify cancellation and failed preference writes as in finding 1. |
| Preflight and original cleanup | GPUI renders per-file preflight paths and warnings. Manual cleanup uses recoverable Trash. | Review includes candidates, savings, volume warnings and a permanent-removal prompt. Decline on a mixed-volume fixture and verify every original survives. See finding 5 for the rendering cost. |
| Import, filter and order | GPUI accepts OS drops and both reorder directions use visible neighbors. | Tauri’s searchable, removable source list and stacked path/text rules remain useful GPUI targets. Test removing one of two imported sources and restoring the filtered selection. |
| Catalog duplicates, People and OCR | GPUI has per-detection OCR review. | Organize adds catalog duplicate groups and face observation actions. Test a split, an exclusion, and an explicit tag-merge destination. |
| Library paging and roots | GPUI pages ordinary results in groups of 250 and passes recursion, exclusions, symlink handling and analysis level from its root dialog. Tauri’s folder picker supplies defaults. | Browse to item 600. Compare root settings through both adapters and decide whether Tauri should expose the advanced choices. |
| Repair and integrity | GPUI Library already queues tracked multi-file integrity checks. | Repair adds an arbitrary-path workflow, SHA-256 export and scrollable history. The history request fetches 50 records. Verify the fifth entry and decide whether older entries need paging. |
| Tasks and budgets | GPUI listens for task updates and refreshes the open Tasks window. | GPU, memory and FFmpeg budget controls are present locally. Verify persistence and a task’s pause/resume/completion with that window open. |
| Preview comparison | GPUI provides stepped seeking and delta controls. | Scrubbing, Resume Live and expand/split are wired. Verify session ownership and advancing frames as in finding 3. |

## Verification

The frozen local snapshot passed **66 Rust tests** on macOS, including cross-page selection, hidden-row reordering, changed-source detection, Revert, failed publish-intent writes, stale task attempts, shared cache ownership and protection of updater files. Both Svelte checks had zero errors and warnings. Vite built successfully with a 738 kB minified JS chunk warning. The ten-pattern parity check passed. Keep the earlier safety cases in the regression suite. [Regression work](https://github.com/linwe2012/media-shack/commit/556b273)

The 10k Explore result above is a live browser DOM count with the mock Tauri bridge. The stock 50k queue benchmark reached the last file and failed its expansion assertion in `stress/run-benchmark.mjs:210`. Packaged side-by-side desktop interaction tests and native p50/p95 latency measurements remain open.

</details>
