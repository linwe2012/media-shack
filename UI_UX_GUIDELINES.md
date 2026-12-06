# UI/UX Review & Validation Guidelines

## 1. Major Categories Missing from Your Draft

### Destructive Actions & Guardrails
- **Confirmation for irreversible actions:** Deleting data, resetting state, or publishing should require explicit confirmation (or provide an Undo option).
- **Unsaved-changes protection:** Navigating away from a dirty form or closing a modal with unsaved edits should warn the user instead of silently wiping input.
- **Double-submit prevention:** Clicking a submit, payment, or create button rapidly must not trigger duplicate requests or duplicate records.

### Empty, Loading & Error States
- **Silent failures:** Failed API calls or exceptions that only log to the console without notifying the user in the UI.
- **Dead-end error states:** Error messages should explain what happened and offer a recovery path (e.g., "Retry", "Reload", or field-level fix), not raw stack traces or vague "Something went wrong" banners.
- **Empty states:** Tables, lists, and search results with zero items should display a clear empty state (and next action if applicable), not a blank white box or broken table header.
- **Loading flicker & layout shift:** Slow components should use skeletons or spinners without shifting buttons right before the user clicks them.

### Forms & Data Entry
- **Input retention on failure:** Submitting a form that fails validation or server checks must never clear the user's valid inputs.
- **Clear validation timing:** Showing red error messages before the user finishes typing is annoying; showing no error explaining why Submit is disabled is worse.
- **Required vs. optional clarity:** Users should see which fields are required and what format is expected (date format, password rules, character limits) before hitting submit.

### Layout, Overflow & Clickability
- **Clipped or overlapping elements:** Text cut off with no ellipsis/tooltip, buttons pushed off-screen, or dropdowns/modals clipped by `overflow: hidden` containers.
- **Viewport & zoom resilience:** Layouts that break at narrow window widths, standard laptop resolutions (e.g., 1280×720), or 125–150% zoom.
- **Z-index and scroll traps:** Modals opening behind sticky headers, background pages scrolling while a modal is open, or nested scrollbars fighting each other.
- **Cursor and hit-target mismatches:** Non-clickable text styled like a button or showing a pointer cursor, or clickable icon buttons with tiny hit areas.

### Navigation, Modals & State Persistence
- **Modal escape routes:** Every dialog or drawer needs a clear close action (`X` button, Cancel, `Escape` key, or backdrop click when safe).
- **State loss on navigation:** Switching tabs, using the browser Back button, or closing a detail view should not unexpectedly wipe active filters, search queries, or scroll position.
- **Broken back/URL behavior:** Navigating inside a multi-step view where the browser Back button exits the entire app instead of going back one step.

### Discoverability & Accessibility Basics
- **Unlabeled icon buttons:** Icon-only buttons without visible text or a hover tooltip (especially non-standard icons).
- **Unexplained disabled states:** Disabled buttons with no tooltip or inline hint explaining why they are disabled or how to enable them.
- **Keyboard traps & focus loss:** Users (or agents) unable to tab through primary controls, or focus disappearing after a modal closes.
- **Visual hierarchy conflicts:** Multiple competing "primary" colored buttons in the same view, or inconsistent Confirm/Cancel ordering across dialogs.

## 2. Tightening Your Existing Rules for an AI Agent

AI agents either miss issues or spam false positives when rules are subjective. Make your existing points testable:

- **Hide vs. Deactivate:** Add the flip side of your rule so the AI knows when deactivation is correct.
  - **Hide** when an action is irrelevant to the current mode, toggle state, or user role (or keep column layout aligned in tables by leaving an empty cell/placeholder rather than shifting columns).
  - **Deactivate (disable)** when the action applies to the current context, the user can satisfy the condition (e.g., filling required fields or selecting a table row), and a tooltip/hint explains what is missing.
- **Smooth experience:** Replace "instant" with measurable thresholds—local UI interactions (tabs, toggles, dropdowns) should give visual feedback in under 150 ms. If an interaction requires a network call, it must immediately show a loading state or optimistic update rather than freezing.
- **State visibility:** Specify that completion feedback should match the action's weight—a subtle toast or inline state change for minor updates, not a blocking alert popup for every click.
- **User control:** Add a rule that clicking Stop/Cancel on a long-running task must actually abort the underlying work (and clean up partial state), not just close the progress UI.

## 3. Split Checks Between Code Review and Computer Use

Because your AI has both capabilities, tell it which tool catches what so it doesn't waste computer-use steps on code-level bugs or miss runtime defects by reading code alone.

| Check Area | Inspect via Code Review | Inspect via Computer Use |
| --- | --- | --- |
| Dead / broken actions | Empty `onClick` handlers, swallowed `catch` blocks, missing disabled guards during loading | Click every visible interactive element; verify observable state or DOM change |
| Long-running tasks | `AbortController` / cancellation plumbing, progress callbacks, optimistic vs. pessimistic updates | Trigger task; verify progress indicator appears, Stop/Pause responds, completion feedback renders |
| Forms & mutations | Double-submit locks, validation schemas, form reset logic on error | Submit empty, invalid, and rapid double-clicks; check error clarity and input retention |
| Layout & overflow | Hardcoded pixel widths, `overflow: hidden` on modal parents, conflicting `z-index` values | Resize viewport, inject long strings, open dropdowns/modals near screen edges |
| Hide vs. Deactivate | Conditional rendering vs. `disabled` prop consistency across table columns | Toggle controlling switches/filters; check if dependent buttons hide cleanly without shifting columns |
| Error & empty states | Unhandled promise rejections, missing empty-array branches | Trigger empty search/filter results and simulate failed requests if possible |

## 4. Expanded Draft Structure (Plug-and-Play)

### Guidelines (Expected Standards)
- **Hide vs. Deactivate:** Keep table action columns vertically aligned. Hide controls made irrelevant by a mode or toggle; disable controls only when the user can unlock them in the current view, and explain why they are disabled.
- **User Control:** Long-running tasks (over 3 seconds) must support Cancel/Stop, plus Pause/Resume where feasible. Canceling must stop the underlying work and leave UI state clean.
- **State Visibility & Feedback:** Every mutation (save, send, delete) must show loading state while in flight and clear success or error feedback upon completion. Downloads and long tasks must show determinate progress (or an explicit indeterminate indicator if duration is unknown).
- **Responsiveness:** Common local interactions (tab switches, toggles, menus) must respond visually in under 150 ms without freezing the page.
- **Error Prevention & Recovery:** Destructive actions require confirmation or Undo. Dirty forms must warn before discarding changes. Errors must be user-readable and offer a recovery path.
- **Layout & Clarity:** Interactive elements must be distinguishable from static text, have clear labels or tooltips, stay accessible across standard viewports, and avoid overlapping or clipped content.

### Problems (Hard Failures — Must Fix)
- **Dead or misleading controls:** An active button/link does nothing when clicked, throws an unhandled error, or performs an action contradicting its label.
- **Silent failure:** A user action fails in the network/console while the UI stays silent or falsely reports success.
- **Double-execution bug:** Rapidly clicking a submit/action button triggers duplicate mutations.
- **Data loss without warning:** Validation errors wipe user input, or closing/navigating silently destroys unsaved work.
- **Unrecoverable trap:** A modal cannot be closed, an infinite spinner never resolves on error, or a broken layout makes a primary action unclickable.
- **Fake cancellation:** Clicking Stop/Cancel closes the UI indicator but leaves the task running or corrupts state.

### Flags (Warnings — Human Review)
- **Duplicated controls:** Two or more buttons in the same view perform the exact same action.
- **Unexplained disabled state:** A button is disabled with no visible hint or tooltip explaining how to enable it.
- **Inconsistent patterns:** Mixed hide/disable behavior in the same table column, inconsistent Confirm/Cancel button order, or multiple primary-styled buttons competing in one panel.
- **Ambiguous icon-only buttons:** Non-obvious icons without text labels or hover tooltips.
- **Missing empty state:** A table or list renders blank space instead of explaining that no data exists.
- **Sluggish common action:** A routine UI interaction takes noticeably long (over 300 ms) without immediate feedback.
