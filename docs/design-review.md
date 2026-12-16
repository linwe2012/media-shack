# Design Documents for AI-Assisted Development

Use this guide for design and workflow reviews across GPUI, Tauri and the shared core. The [UI/UX guidelines](../UI_UX_GUIDELINES.md) own the interaction rules, intentional differences between editions, and release checks.

## Specify the decision

Write down what the user wants to accomplish, where it fails today, and what must still work after the change. Use a ticket and a regression test for a small fix; use a versioned spec for a new workflow or a change that risks data loss, privacy, accessibility, or compatibility. Link it from `AGENTS.md`; don't copy shared rules into each spec.

Label items **Required** (preserve this behavior), **Default** (follow the existing pattern), or **Delegated** (the implementer chooses). Keep observations, hypotheses, and proposals separate from approved decisions. Specify shared outcomes once; check documented exceptions before making both editions look or work alike. Don't change unrelated controls in the name of parity.

```text
Status: Draft | Approved | Superseded
User goal / observed failure:
Decision / why / what must stay unchanged:
Scenario: starting state → action → visible result → what must not happen
Verification: fixture, edition, expected evidence, failure and recovery
```

## Keep the user in control

- **Check only what the action depends on.** Before adding a prerequisite, limit, confirmation, disabled action, or irreversible default, name the harm it prevents, whom it blocks, and the least restrictive safe alternative. An internal batch size is not a user limit. Never silently truncate a selection or claim that a partial result is complete.
- **Give the user a way forward.** Let them override an advisory check when safe, retry a failure, or choose a compatible path. Don't bypass file-identity or authorization checks. If an applicable primary action is temporarily unavailable, keep it in place and show what makes it available again. Stop and Cancel must actually affect the underlying work.
- **Implement the spec; don't narrate it.** Keep implementation rationale, rejected options, and “we don't do X” out of the UI unless they help someone understand a consequence, choose, or recover. A visible change normally needs no duplicate message.
- **Audit messages and tasks separately.** Trace every [message caller](notification-callers.md), including wrappers and automated retries. Record the trigger, what the user already sees, and what they can do next. Keep necessary errors, accessibility announcements, and important results users would otherwise miss. Put routine loading in the view that depends on it; use [Background Tasks](../NOTIFICATION_AUDIT.md) only for work that benefits from cross-page tracking or control.

## Acceptance cases that catch real regressions

These are checks for future changes, not results from a build. Use synthetic media and a disposable profile.

- **Delete Output when the original is offline.** Make the source unavailable but leave a disposable encoded output present. Deleting the output should not require reading media metadata or hashing the original. Repeat with the output target resolving to the original: the operation must refuse. This separates an irrelevant check from the safeguard that protects the source.
- **Run a Playground selection larger than a worker batch.** Record the requested clip, codec, CRF, and effort combinations, then compare them with the completed set. A duplicate cannot stand in for a missing result. In a second run, stop after the first completion; once Stop takes effect, no later variant should start, and the completed result should remain usable.
- **Switch populated tabs during a download and preview-cache encryption.** Give each tab a different selection and delay their replies out of order. Look for any empty-state frame, lost selection, or third task. Finish only the download: the count should go from two to one. If an encryption error leaves a readable copy intact, show the error and a useful retry instead of claiming success.

## Verify the outcome

Run the normal workflow in each affected edition, including recovery, a narrow window, keyboard access, and reduced motion where relevant. For flashes and fleeting messages, review consecutive frames alongside timestamped state and message events. A screenshot can miss the flash; a log alone cannot show what rendered.

Record the revision, edition, environment, fixture, steps, and observed result in the [test plan](../TEST_PLAN.md) or review report. Distinguish **tested in app**, **simulated**, **compiled only**, and **not run**. Verify the shipped artifact separately when packaging matters.

Every consequential requirement needs evidence, and every hard gate in code or tests needs an approved reason. If a test or visual baseline contradicts the spec, review that change separately; don't weaken the check to make it pass. For a substantial change, name the user outcome to revisit after release and what would count as a regression.
