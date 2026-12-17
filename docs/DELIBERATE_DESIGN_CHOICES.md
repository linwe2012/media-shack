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
