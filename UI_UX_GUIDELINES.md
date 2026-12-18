# UI/UX Design & Validation Guidelines

> Review companion: [Design Documents for AI-Assisted Development](docs/design-review.md) covers behavior contracts, user choice and evidence. This guide owns the visual and interaction rules, parity exceptions and release gate.

## 1. Guidelines (Expected Standards)

### Hide vs. Deactivate (with State Preservation)
- Hide controls that are irrelevant to the current mode, feature toggle, or lifecycle state—and preserve existing user settings when hiding a subpanel so toggling it back on restores previous values.
- Lifecycle buttons (e.g., "Download Model") should be visible when missing, show progress while running, and disappear (or convert to a subtle status badge) once completed.
- Empty vs. populated cards: Action buttons inside an empty card/table are acceptable when no data exists yet, but should hide once populated if redundant.
- Deactivate (disable) only when the action applies to the current view and the user can unlock it here; keep table action columns aligned and explain why a button is disabled via tooltip or inline hint. On the same surface, keep primary controls in their existing positions when they temporarily become unavailable (for example, Run and Stop during a Playground run). Do not swap or hide them merely because the task is starting, busy, or stopping.

### Task Control by Duration
- Put each state where the user can act on it. Table/tab reads belong in the table: preserve usable rows for that same view while refreshing, otherwise show local loading and then the real empty or error state. Missing previews, automatic prefetch and cache reads are not jobs or messages. Keep the column stable and offer Retry locally when useful.
- Reserve **Background Tasks** for meaningful work that needs cross-page visibility or control. Name the action and its target, use one stable identity through all phases, and derive counts and rows from the same accepted snapshot. Show measured progress with units or a specific waiting phase, not invented percentages. A poll failure is not completion. A preference commit is not completion of the underlying work. Show controls only where they operate the real worker.
- Bounded short tasks (under ~2–3 minutes, e.g., helper/model downloads): Must show a progress bar or active status and prevent duplicate triggers, but do not require Cancel/Pause buttons.
- Long-running or unbounded tasks (multi-minute batch jobs, full scans, transcoding): Must provide a working Stop/Cancel control (and Pause/Resume where feasible) that actually aborts the underlying work and leaves state clean.

**Transcode queue admission (GPUI and Tauri).** Beside Queue Setup, keep **Add to Queue** and **Start** as two visible buttons, with Start as the primary action. Both use the same selected videos, active recipe, preflight checks and cleanup review. Start adds eligible jobs and starts the queue as before. Add to Queue puts jobs in the queue without starting, resuming or clearing a scheduled pause; an already-running queue schedules them normally. Keep both buttons in place during submission, reject repeat clicks across either action, and keep a way to start the waiting jobs without selecting them again. Do not replace the buttons with a menu or add a second success message.

### Viewport-Visible & Non-Blocking Feedback
- One authoritative visible surface per state. The updated control, row or list can be sufficient feedback. For persistent on/off choices use one shared switch backed by the saved value, guard pending changes, and recover on failure. Where a second settings entry is useful, reuse the same component and command, not a pair of enable/disable buttons.
- At the message **caller**, ask what the user learns or can do. Keep decisions, safety consequences, useful failures and otherwise invisible results in the current viewport. Do not also emit a toast, banner or message-center entry for an obvious state change. Avoid blocking native alerts and off-screen-only feedback. See [the caller audit](NOTIFICATION_AUDIT.md).
- Keep product rationale and implementation reasoning in the spec; a non-goal tells you what to omit, not to display a sentence saying it does not happen. Explain a reason or limitation in the UI only when users need it to understand a consequence, take action or recover.
- A useful one-off confirmation (for example, admission to an off-screen queue) belongs in a brief overlay, never a sticky header. Show completed failures or partial outcomes long enough to read without treating them as active incidents. Keep one entry in Message Center; when that center is open, do not also show the plain overlay. Only an unresolved condition that needs cross-page attention or a supported action such as Retry may persist; prefer a local surface when it is visible, and clear it when its source recovers. Do not auto-dismiss a live action while a user can still act on it.
- Match semantic styling to outcome: never render error messages in success/primary green accents.

### Destructive vs. Regenerable Actions
- Irreversible user data (deleting source files, database records, catalogs): Require explicit confirmation or Undo.
- Regenerable/ephemeral state (clearing caches, temporary thumbnails): Do not require confirmation dialogs; execute immediately on click and show completion feedback.

### Draft-Safe Forms & Submit Guards
- Allow users to save empty or incomplete optional configuration fields (e.g., unconfigured endpoints/models) so they can save partial setups without friction; enforce required-field checks only where empty input creates broken records (e.g., blank key-to-value mappings).
- Always lock submit triggers while a request is in flight to prevent double submission.

### Visual Hierarchy & Responsiveness
- Use at most one primary-accent CTA per card or section; use secondary/ghost styling for per-row table actions.
- Local UI interactions (tab switches, toggles, menus) must respond visually in under 150 ms.

### Typography

![Recreated typography reference: Inter, role sizes and aligned figures](docs/design/typography.svg)

- Use the same offline [Inter 4.1 release](crates/media-shack-gpui/assets/fonts/README.md) in both editions. Tauri uses Inter Variable (100–900) with automatic optical sizing. GPUI uses native text faces (400 regular, 500 medium, 600 semibold, 700 bold) so the platform can match each weight without synthetic bold.
- Start with **14 px** body text, **13 px** sidebar labels and **11 px** uppercase section labels where the script has case. Use **1.65** line height for explanatory prose only. Keep compact rows compact: do not change the global rem grid, control heights, tab geometry, or table density to achieve these sizes.
- Where supported, enable `cv02`, `cv03`, `cv04`, `cv11`, and `ss01`. Use tabular figures for changing numbers such as durations, sizes and bitrates. Keep paths and technical values legible without changing their text.
- Respect display scaling, native smoothing and script fallback. Check mixed CJK and Latin filenames, long labels and numeric columns in light and dark at 1× and 2×. Compare readability and clipping, not pixel identity across different text engines.

### Motion

![Recreated motion reference: five timings and the shared ease-out curve](docs/design/motion.svg)

- Start feedback immediately. Use `cubic-bezier(0.22, 1, 0.36, 1)` for short, one-shot transitions. Keep the named timings in [Tauri CSS](ui/src/styles/motion.css) and [GPUI primitives](crates/media-shack-gpui/src/ui/components/motion.rs) in sync. These are durations, never input delays.
- **Menu · 110 ms:** subtle scale or fade on opening a dropdown. **Press · 150 ms:** a slight icon scale or contrast change when pressing a button. **Notice · 180 ms:** a small rise and scale or fade for an important notification, not a reason to create one.
- **Sidebar · 240 ms:** soften the reveal of newly expanded content. **Card · up to 340 ms:** one gentle entrance on a stable surface, never on each update, recycled row or tab switch.
- Animate paint, not geometry. Keep the final hit regions and keyboard order available from the first frame; use opacity when scaling would displace a target. Never animate scrolling, scrubbing or the transition between queues. Respect system Reduce Motion in both editions and stop requesting frames at rest. Check rapid toggles, focus, Escape, modal scrolling and tab switches with motion both on and off.

### Visual & Interaction Principles

- **Neutral first.** Reserve color for meaningful states and pair it with text, an icon or a shape. A neutral primary or selected control must still look actionable, not disabled.
- **One clear surface.** Use subtle elevation, thin separators, readable muted labels and ghost buttons for secondary actions. Avoid stacks of heavy shadows, gradients, borders and nested cards. Reuse spacing, corner radii and control sizes across matching roles.
- **Keep the next action close.** Leave essential actions visible beside their content. Reveal optional actions on hover **and** keyboard focus, with a discoverable alternative on touch. Do not repeat an already visible selection or tab change in a toast. Keep errors and consequential results visible.
- **Keep users oriented.** Preserve component state and each tab's filters, selection and scroll position. Do not rebuild the table, flash an empty state or move controls when data arrives. Preserve the tab selector and drag space. Keep long Recipe and Review content scrollable inside its modal, with footer actions in reach.

### Shared Component Reuse (Mandatory for Agents & Contributors)
- Never hand-roll ad-hoc duplicate controls (buttons, segmented groups, toggle switches, checkboxes, dropdown/popover surfaces, progress bars, sidebar cards, or modal backdrops) locally inside a view file.
- **Tauri (`ui/src/components/`)**: Always import shared primitives (`AddMediaButtons.svelte`, `EmptyMediaActions.svelte`, `mediaActionsHtml.ts`, `SwitchRow.svelte`, `SegmentedControl.svelte`, `ProgressBar.svelte`, `DropdownMenu.svelte`) and rely on unified global CSS classes in `ui/src/styles.css` rather than scoping divergent overrides per container.
- **GPUI (`crates/media-shack-gpui/src/ui/components/`)**: Always import shared primitives from `crate::ui::components::*` (`buttons`, `toggles`, `segmented`, `progress`, `menus`, `surfaces`) instead of creating view-local copies.
- **GPUI Control Height Scale**: Never size buttons or segmented controls with ad-hoc vertical padding (`py(...)`). Use the shared scale in `components/buttons.rs`: `CTRL_H_SM` (`24px`) for compact row actions and inner segmented options, `CTRL_H_MD` (`30px`, aliased as `CTRL_BAR_HEIGHT`) for all standard buttons, segmented tracks (`seg_track`, `seg_track_bar`), and download triggers, and `CTRL_H_LG` (`34px`) for empty-state hero CTAs. Use `settings_status_pill` for right-aligned Settings status pills.
- If a new reusable control or variant is needed, add it to the shared `components/` folder first and consume it from every view that needs it.

### Intentional Design Differences (Parity Exceptions)

Check this registry before a parity or deduplication change. Share behavior, data, labels and lower-level primitives where useful; matching behavior does not require identical presentation.

| Surfaces | Approved difference and rationale | Preserve and verify |
|---|---|---|
| Queue **Edit Job Recipe & Destination** dialog vs. **Queue Setup** sidebar, in GPUI and Tauri | The dialog can spend its width on richer contextual help. Its pre-encode denoise help compares options in a three-column table; the narrower sidebar keeps its compact contextual explanations. This does not make either presentation a replacement for the other. | Same recipe option meanings, defaults, validation, encoding and help facts. In the dialog, help is on demand, wraps at short/narrow sizes, uses the existing body scroll, never edits the draft, and closes before the dialog on Escape. In the sidebar, existing help and recipe state stay intact. Verify both surfaces in both frontends. |

Add a row only after confirming an intentional decision. Name the surfaces, rationale, invariant behavior and a practical verification step. An existing mismatch, duplicate implementation, or bug is not evidence of an intentional exception.

## 2. Problems (Hard Failures — Must Fix)
- **UI-to-Backend Capability Mismatch:** Visible controls or mode selectors pass values unsupported by the backend, fail on click, or fail to highlight the active backend state on initial load.
  - **Window materials (GPUI and Tauri):** Gate selection and rendering on runtime support, not just the build target. When a saved Liquid Glass preference is unavailable, show the effective Classic Blur selection (Acrylic on Windows), hide Glass Style, and do not apply the Clear tint.
- **Dead or Misleading Controls:** An active button does nothing when clicked (including enabled "Delete" buttons on already-empty 0 B rows with no disabled state or hint) or performs an action contradicting its label.
- **Swallowed Errors & False Success:** Async handlers lack error handling, silently fail in the console, or display a success message before checking whether the backend operation succeeded.
- **Invisible or Misstyled Feedback:** Feedback banners render off-screen outside the current scroll viewport, or error messages use success/green styling.
- **Blocking Alerts for Routine Actions:** Native `alert()` popups interrupt the user for normal completions (saves, backups, batch approvals) instead of non-blocking toast or inline feedback.
- **Double-Submit Vulnerability:** Rapidly clicking a save/submit/action button fires duplicate mutations.
- **Unrecoverable Trap or Raw Markup Leak:** A modal cannot be closed, an infinite spinner never clears on error, or unrendered raw Markdown/template syntax appears verbatim in the UI.

## 3. Flags (Warnings — Human Review)
- **Duplicate Controls & Redundant Entry Points:** Two buttons in the same view perform the exact same action, or the same tool/workflow is duplicated across sibling tabs and menus.
- **Competing Primary Buttons:** Multiple full-accent primary buttons compete within the same scroll view, or primary styling is repeated on every row of a table.
- **Unexplained Disabled States:** A button is disabled (e.g., empty cache or active sibling download) with no tooltip or inline hint explaining why.
- **Missing Actionable Setup Controls:** The UI reports a missing dependency or model ("Not Downloaded") without providing an inline action to download or configure it.
- **Toggle-Off Data Loss or Visibility Mismatch:** Toggling a feature off leaves its configuration form active and highlighted instead of cleanly hiding it (or hides it while wiping saved values).
- **Missing Empty States:** Tables or lists with zero items render blank space instead of a clear empty-state message.

## 4. Verification Split: Code Review vs. Computer Use

**Release gate for affected workflows (GPUI and Tauri):** Trace each action through its callers, events, UI state and worker. Exercise the actual controls with isolated fixtures, including concurrent work, rapid tab switches, slow/out-of-order responses, failure and retry. Capture successive frames or event transitions and emitted messages, not just the final screenshot. Reject a candidate that shows a false empty state, stale action, spurious count change, duplicate notice or fake completion. Record exactly which entry points ran and distinguish real backend, simulated IPC and untested desktop targets.

| Check Area | Inspect via Code Review | Inspect via Computer Use |
| --- | --- | --- |
| Backend Parity & Dead Controls | Compare UI option arrays/payloads against backend accepted enums/handlers; check initial active-state binding | Click every option in mode selectors; verify active highlight on load and state change on click |
| Error & Feedback Visibility | Check `try/catch` around async handlers and verify success banners only trigger on `Ok`/resolved promises | Scroll to bottom controls, trigger an error/save, and verify feedback is visible in the viewport with proper color |
| Hide vs. Deactivate & State | Verify conditional rendering on toggles preserves underlying state variables | Toggle features off and back on; confirm subpanels hide cleanly and previous values persist |
| Button Hierarchy & Lifecycle | Check button variant classes across cards/rows and post-download visibility conditions | Scan full views for competing primary green buttons and verify setup buttons disappear after completion |
| Disabled & Empty-Row States | Check `disabled` bindings and `title`/tooltip attributes on zero-item or busy states | Inspect empty (0 B) rows and disabled buttons for cursor behavior and explanatory tooltips |
| Cross-Tab Redundancy | Compare route/tab components and shared toolbars for duplicate handlers | Navigate across sibling tabs/tool panels and flag identical workflows exposed in multiple places |
