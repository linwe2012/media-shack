# Deliberate Design Choices

Approved product and workflow invariants across GPUI, Tauri, and `media-shack-core`. Follow the specification format in [`docs/design-review.md`](./design-review.md). Items labeled **Required** must not be weakened or bypassed without explicit user approval.

---

## 1. Queue "Clear Finished" Only Clears Replaced & Fully Decided Videos

- **Status:** Approved
- **Priority:** **Required**
- **Applies to:** Tauri (`ui/src/controllers/queue-page.ts`, `ui/src/encode/QueuePageView.svelte`), GPUI (`crates/media-shack-gpui/src/ui/queue_view/toolbar.rs`)

### User goal / observed failure
When reviewing encoded videos in the Queue view, **Clear Finished** must only clean out videos whose replacement decision is completely done. Previously, Clear Finished cleared every job with status `completed`, `below_savings_target`, or `canceled` — including undecided completed jobs whose original had not been replaced yet, and multi-output videos where another variant was still undecided or uncleaned.

### Decision / why / what must stay unchanged
- **Required:** A queued job is eligible for **Clear Finished** only when:
  1. The job itself is **replaced and decided**: `status == completed` and (`cleanup_outcome == trashed` or `output_mode == replace_original` or `destination_path == source_path`).
  2. **All sibling queued jobs for the same `source_path` are also decided.** If a video has two (or more) outputs in the queue and even one side is not decided (e.g., still queued/encoding, still a separate unreplaced/uncleaned output on disk, `needs_attention`, `failed`, `below_savings_target`, or `canceled`), **none** of that video's queued jobs may be cleared by Clear Finished.
- **What must stay unchanged:** Users can still manually select and remove individual jobs via row actions or batch selection, and **Clean Up All Unused Outputs** remains the explicit action for deleting non-winning sibling outputs after choosing a replacement.

### Scenario
- **Single unreplaced video:** Video finishes encoding to a separate output file (not replaced) → user opens Queue `More` menu → **Clear Finished** count excludes it (`0` if no other decided videos exist) → clicking Clear Finished does **not** remove it.
- **Single replaced video:** User replaces original with the encoded output → **Clear Finished** includes it → clicking Clear Finished removes it from the Queue view.
- **Multi-output video with one undecided side:** Video has 2 outputs (e.g. AV1 + HEVC); Output 1 replaced the original, while Output 2 still has an uncleaned output on disk or is still encoding/undecided → **Clear Finished** excludes **both** rows → neither is cleared until Output 2 is also resolved/cleaned up.

### Verification
- Check both Tauri (`QueuePageView` / `queue-page.ts`) and GPUI (`queue_view/toolbar.rs`) compute `finishedIds` / `finished_all_ids` using identical source-group all-decided gating.
- Verify UI parity check (`python3 scripts/check-ui-parity.py`) and release build succeed.

---

## 2. Default Output Layout Uses One Flat Folder Per Tab

- **Status:** Approved
- **Priority:** **Required**
- **Applies to:** Core (`crates/media-shack-core/src/planner.rs`)

### User goal / observed failure
When encoding videos imported from nested folder trees without a custom path template, mirroring every source subdirectory (`dest_root/<sanitized_rel_dir>`) sprinkled dozens of nested output folders across disk and left behind empty directories after replacement/cleanup.

### Decision / why / what must stay unchanged
- **Required:** When `output_config.path_template` is unset (`None`), `evaluate_output_target` writes all outputs for a tab into **one flat folder** (`dest_root`) rather than creating nested source-relative subfolders.
- **What must stay unchanged:** Explicit user-configured `output_config.path_template` tokens (such as `{relDir}`) continue to work verbatim, and filename collisions within the flat folder continue to be disambiguated safely.

---

## 3. Queue Toolbox: On-Demand Output Recovery & Empty Folder Cleanup

- **Status:** Approved
- **Priority:** **Required**
- **Applies to:** Core (`crates/media-shack-core/src/planner.rs`, `crates/media-shack-core/src/app_service/queue.rs`), Tauri (`src-tauri/src/commands.rs`, `ui/src/encode/QueuePageView.svelte`, `ui/src/controllers/queue-page.ts`), GPUI (`crates/media-shack-gpui/src/backend_ext.rs`, `crates/media-shack-gpui/src/ui/queue_view/toolbar.rs`)

### User goal / observed failure
Earlier versions of **Clear Finished** reset undecided completed jobs to `Listed` while leaving encoded files on disk, and the old mirrored folder layout left behind many empty output folders. Recovery and folder cleanup should live in an on-demand **Toolbox** in the Queue `More` menu rather than running automatically on every load.

### Decision / why / what must stay unchanged
- **Required (Legacy Path Rule for Recovery):** **Recover Leaked Outputs** (`reassociate_orphaned_outputs`) MUST check each `Listed` job's already-stored `destination_path` first, and fall back **only** to `evaluate_output_target_legacy` (preserving the old mirrored `dest_root/<sanitized_rel_dir>` layout) — **never** the new flat per-tab default — so previously encoded outputs are matched accurately without introducing path-mismatch bugs.
- **Required (Source-Safe Empty Folder Cleanup):** **Clean Empty Output Folders** (`clean_empty_output_folders`) scans the tab's output folders (configured `destination_root`, job `destination_path` parent folders, and derived legacy roots) bottom-up and deletes only empty directories (ignoring `.DS_Store` / `Thumbs.db` / `desktop.ini`). It MUST protect every job's `source_root`, source parent directory, and their ancestors so source folders are never deleted.
- **On-demand UX:** Both actions live under **Toolbox** in the Queue `More` (`≡`) menu in both Tauri and GPUI and run only when explicitly clicked by the user.
