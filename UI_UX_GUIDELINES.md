# UI/UX Design & Validation Guidelines

## 1. Guidelines (Expected Standards)

### Hide vs. Deactivate (with State Preservation)
- Hide controls that are irrelevant to the current mode, feature toggle, or lifecycle state—and preserve existing user settings when hiding a subpanel so toggling it back on restores previous values.
- Lifecycle buttons (e.g., "Download Model") should be visible when missing, show progress while running, and disappear (or convert to a subtle status badge) once completed.
- Empty vs. populated cards: Action buttons inside an empty card/table are acceptable when no data exists yet, but should hide once populated if redundant.
- Deactivate (disable) only when the action applies to the current view and the user can unlock it here; keep table action columns aligned and explain why a button is disabled via tooltip or inline hint.

### Task Control by Duration
- Bounded short tasks (under ~2–3 minutes, e.g., helper/model downloads): Must show a progress bar or active status and prevent duplicate triggers, but do not require Cancel/Pause buttons.
- Long-running or unbounded tasks (multi-minute batch jobs, full scans, transcoding): Must provide a working Stop/Cancel control (and Pause/Resume where feasible) that actually aborts the underlying work and leaves state clean.

### Viewport-Visible & Non-Blocking Feedback
- Every mutation (save, delete, approve) must show in-flight loading state and non-blocking completion feedback (toast or inline banner) visible within the current viewport—never silently updating an off-screen banner at the top of a scrolled page, and never using blocking native `alert()` popups for routine actions.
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

### Shared Component Reuse (Mandatory for Agents & Contributors)
- Never hand-roll ad-hoc duplicate controls (buttons, segmented groups, toggle switches, checkboxes, dropdown/popover surfaces, progress bars, sidebar cards, or modal backdrops) locally inside a view file.
- **Tauri (`ui/src/components/`)**: Always import shared primitives (`AddMediaButtons.svelte`, `EmptyMediaActions.svelte`, `mediaActionsHtml.ts`, `SwitchRow.svelte`, `SegmentedControl.svelte`, `ProgressBar.svelte`, `DropdownMenu.svelte`) and rely on unified global CSS classes in `ui/src/styles.css` rather than scoping divergent overrides per container.
- **GPUI (`crates/media-shack-gpui/src/ui/components/`)**: Always import shared primitives from `crate::ui::components::*` (`buttons`, `toggles`, `segmented`, `progress`, `menus`, `surfaces`) instead of creating view-local copies.
- If a new reusable control or variant is needed, add it to the shared `components/` folder first and consume it from every view that needs it.

## 2. Problems (Hard Failures — Must Fix)
- **UI-to-Backend Capability Mismatch:** Visible controls or mode selectors pass values unsupported by the backend, fail on click, or fail to highlight the active backend state on initial load.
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

| Check Area | Inspect via Code Review | Inspect via Computer Use |
| --- | --- | --- |
| Backend Parity & Dead Controls | Compare UI option arrays/payloads against backend accepted enums/handlers; check initial active-state binding | Click every option in mode selectors; verify active highlight on load and state change on click |
| Error & Feedback Visibility | Check `try/catch` around async handlers and verify success banners only trigger on `Ok`/resolved promises | Scroll to bottom controls, trigger an error/save, and verify feedback is visible in the viewport with proper color |
| Hide vs. Deactivate & State | Verify conditional rendering on toggles preserves underlying state variables | Toggle features off and back on; confirm subpanels hide cleanly and previous values persist |
| Button Hierarchy & Lifecycle | Check button variant classes across cards/rows and post-download visibility conditions | Scan full views for competing primary green buttons and verify setup buttons disappear after completion |
| Disabled & Empty-Row States | Check `disabled` bindings and `title`/tooltip attributes on zero-item or busy states | Inspect empty (0 B) rows and disabled buttons for cursor behavior and explanatory tooltips |
| Cross-Tab Redundancy | Compare route/tab components and shared toolbars for duplicate handlers | Navigate across sibling tabs/tool panels and flag identical workflows exposed in multiple places |
