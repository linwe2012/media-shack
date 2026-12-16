# Design Documents for AI-Assisted Development

> **Required review method for Media Shack.** Use this guide to write behavior contracts and audit GPUI, Tauri and the shared core. [UI/UX Design & Validation Guidelines](../UI_UX_GUIDELINES.md) remains the canonical source for visual and interaction rules, parity exceptions and the release gate. Examples here are not new product requirements. Record evidence against the reviewed revision in the [test plan](../TEST_PLAN.md) or the change’s review report.

The design doc should tell an agent **which decisions it must preserve, what the user should see in each state, and what evidence would prove the design is wrong**. Don’t ask an agent to infer a workflow from screenshots or call it done because CI is green.

Start with one existing workflow that keeps regressing. Add a short behavior contract and three or four checks before building a larger documentation system.

## Keep four things separate

| Artifact | Job | Where it belongs |
|---|---|---|
| Agent entry point | Tell an agent what to read and what it must verify before release. | Keep `AGENTS.md` short; link to the canonical guide, spec and tests. |
| Shared design rules | State durable rules for feedback, controls, layout and accessibility. | The existing UI/UX guide and shared component contracts. |
| Feature spec | Record the approved experience, protected behavior, exceptions and edge cases. | One versioned feature document in the repo. |
| Implementation and evidence | Record the proposed code changes separately from what actually passed on a given revision. | A short change plan, fixtures, tests and a release verification report. |

Use one canonical source for each decision. Design tokens can store values like spacing and contrast; they cannot tell an agent whether to open a dialog, change tabs, or show a notification. Keep diagrams and screenshots, but label what each is meant to govern. Pin normative references to the approved revision. If approved behavior and an existing test disagree, surface the discrepancy; don’t silently change either to get a pass.

This organization is a recommendation, not a universally proven template. OpenAI describes using a short repository index rather than one giant agent file. NASA’s requirements checklist supports observable, verifiable requirements, and Google Labs’ DESIGN.md illustrates separating structured visual values from rationale. [OpenAI’s engineering report](https://openai.com/index/harness-engineering/) · [NASA requirements checklist](https://www.nasa.gov/reference/appendix-c-how-to-write-a-good-requirement/) · [DESIGN.md](https://github.com/google-labs-code/design.md)

## Write decisions, not just adjectives

Label each significant instruction **Required**, **Default**, or **Delegated**. Required: a title-bar action doesn’t shift while adjacent progress text changes. Default: use the existing button or progress component. Delegated: choose the implementation in each framework. This keeps agents from inventing behavior or rebuilding controls while giving them room to solve technical problems.

Distinguish what was **observed**, what is a **hypothesis**, and what is **approved**. A plausible mockup is not an approved spec. Record the user’s goal, what must stay unchanged, the rejected alternative if it explains the decision, and what would justify revisiting it. Use a short ticket and regression test for a narrow reversible bug. Use a full spec for a new workflow or changes with data-loss, privacy, accessibility or compatibility risk.

For two frontends, share **one behavior contract**, then list legitimate platform exceptions. Use the same semantic design rules and tokens where practical; native and web implementations need not be identical. Verify both independently. Fix the behavior in the affected frontend; don’t use parity as a reason to redesign unrelated controls.

## Choose the surface before writing the message

**Implement the spec; don’t narrate it.** Keep rationale, rejected alternatives and non-goals in the spec. If a sentence doesn’t help someone understand the current state, make a choice or take action, leave it out. For example, “Don’t put routine tab loading in Background Tasks” means omit that task, not show “Tab loading isn’t a background task.”

Use these cases to test the [feedback and task rules](../UI_UX_GUIDELINES.md) against actual callers. Record results in the [notification audit](../NOTIFICATION_AUDIT.md) and [caller inventory](notification-callers.md).

| What happened? | What the user should see |
|---|---|
| The table has not loaded yet. | A loading state in the table. If rows are already usable, keep them stable during refresh. Show an empty state only after the app knows that the result is empty. |
| A routine thumbnail is missing or being generated. | No global task or toast. Keep the table usable; show a quiet placeholder or no image. Do not resize the table as individual previews arrive. |
| The user switched tabs, selected a preset, or changed a value already visible in the UI. | The new state in its own control. No announcement that duplicates it. |
| Long-running work matters across pages and the user benefits from tracking or managing it. | A stable, clearly named entry in Background Tasks. Say what is being worked on and offer Stop, Pause or Retry only when it actually works and is safe. |
| A meaningful failure, decision, or result cannot be seen where it happened. | Surface only the necessary message, with a plain explanation and a useful next step when one exists. |

**Audit emitters, not just strings.** Inventory each call to a toast, notification, banner or status API, including shared wrappers and automated callers. Record the trigger, audience, existing visible surface, severity, action, and decision to keep, move, consolidate or delete. Distinguish a one-shot failure notice from repeated polling errors. Keep critical warnings, accessibility announcements where needed, and results that would otherwise be missed. Review Background Tasks separately; a routine request does not become a task merely because it is asynchronous.

## Worked example: one cache encryption setting

This is a proposed acceptance contract, not a claim about the current build.

| ID | Required behavior |
|---|---|
| E1 | Privacy and Cache Management may both expose the same setting. Each shows one on/off control backed by the same persisted state. Neither shows separate on/off actions or internal implementation explanations. |
| E2 | Before starting, identify the affected local cache in plain language and distinguish it from original media. A new request must not start two migrations when toggled repeatedly or opened in both settings locations. |
| E3 | A long-running job may appear in Background Tasks. Give it one stable identity and a precise name. Waiting for a writer, counting files and processing them are different phases. Do not present completed-file percentage as byte progress or make up an ETA. Do not say encryption is on until the effective state is confirmed. |
| E4 | While a download and encryption run, routine tab switches, row loads and preview activity do not add tasks or cause the status to alternate. For a populated tab, keep a stable view rather than briefly claiming it is empty. If a previously saved state is unavailable, show the effective state instead. |
| E5 | On failure or interruption, show what is known, preserve recoverable data and offer an appropriate retry. Reopen Settings or restart the app and check that both entry points reflect the same real state. Don’t add a misleading cancel action. |

**Example message audit record:** Trigger: background table paging. Current surface: global task count. Decision: remove the global entry; use local loading only if the table has nothing to show. Regression check: under two concurrent jobs, paging emits neither a global task nor a toast. This check is about the caller, not merely whether the phrase “Loading tab” still exists.

## Require evidence before release

1. **Reproduce before fixing.** Use a repeatable synthetic fixture and an explicit sequence. Record the actual build and expected outcome. Start an encryption job and another meaningful job, switch between populated tabs, reopen Settings, test success and a meaningful failure or retry. Run with slow or out-of-order replies as well as the fast path.

2. **Drive the UI and capture what a snapshot misses.** Do a hands-on run of each frontend through the normal controls, in an isolated app profile. Record the screen or relevant window and inspect the critical sequence frame by frame. In a browser/WebView, also capture timestamped state changes, notification emissions and relevant rendered states around animation frames. In native UI, use the platform’s capture or instrument rendered states and task transitions. A test trace with action snapshots is useful but is not continuous video; an event trace cannot prove that the compositor never flashed. Use both when the risk is visual.

3. **Assert what must not happen.** No empty-state paint for a known populated tab; no 1→2→1 count when there was no qualifying task transition; no duplicate notification; no hover-only action becoming unreachable by keyboard; no clipped controls or lost modal scrolling at narrow sizes. Inspect actual emitted messages even if each flashed too quickly to read during the walkthrough.

4. **Protect the acceptance checks.** An implementer can propose changing a requirement or visual baseline, but review that change separately from the code. Show the previous expectation, the new one and why. Passing by weakening tests is not acceptance.

5. **Report the limits honestly.** List the exact revision, frontend, environment, fixtures and evidence. Distinguish compiled, simulated, exercised in the app, and not run. A cloud browser with mocked IPC is useful evidence for web interaction; it does not verify native rendering or real cache migration. If a required check cannot run, say what’s missing instead of marking it green.

[Playwright Trace Viewer](https://playwright.dev/docs/trace-viewer) · [Anthropic’s long-running-agent engineering report](https://www.anthropic.com/research/effective-harnesses-for-long-running-agents) · [GOV.UK moderated usability testing](https://www.gov.uk/service-manual/user-research/using-moderated-usability-testing)

## Copyable feature spec

```markdown
# Feature
Status: Draft / Approved / Superseded
Applies to: [frontends and platforms]
Related: [design guide, component contracts, approved references]

## Goal and boundaries
User outcome:
Observed problem:
Assumptions to verify:
What must stay unchanged:
Out of scope:

## Behavior and feedback
ID | Trigger + starting state | Visible outcome | Where it appears | What must NOT happen
List pending, success, failure, retry, interruption and concurrency where relevant.
Label decisions Required, Default or Delegated.
Record which jobs deserve cross-page visibility and what controls actually work.

## Acceptance
ID | Fixture and steps | Expected evidence | Frontend / environment
Include normal workflow, negative assertions and a meaningful failure path.
Capture short-lived states when the problem is visual.
Do not treat a check that wasn’t run as a pass.

## Decisions and update rule
Chosen approach and why:
What would make us reconsider:
Who reviews changes to this contract or its tests:
```

For a substantial change, define an after-release check: which user outcome should improve, how you’ll tell, and what would trigger a revisit. Prefer observable work outcomes and usability evidence to counting clicks or dismissals without context. [GOV.UK guidance on setting performance metrics](https://www.gov.uk/service-manual/measuring-success/how-to-set-performance-metrics-for-your-service)

## Start here

Keep feedback rules and the release gate in the [UI/UX guide](../UI_UX_GUIDELINES.md). Use the cache-encryption behavior contract above as the first worked example. In the next change, link the exact requirements and evidence in the release review. Add another rule only when it would have prevented a specific mistake; add a repeatable test when a rule alone isn’t enough.

## Keep valid choices under user control

An implementing agent can choose reversible technical details, but should surface a missing product decision instead of silently encoding an assumption in code and tests. A spec should say who a prerequisite excludes, what route remains, and what observable event proves completion. [GOV.UK One Login’s documented routes](https://www.sign-in.service.gov.uk/about/checking-users-identities/evidence-types) illustrate usable alternatives; [Stripe’s fulfillment guidance](https://docs.stripe.com/checkout/fulfillment) illustrates why completion cannot depend on a user returning to a particular screen.

### Apply that principle in review

**No new blocker without an approved reason.** Any new or changed cap, forced prerequisite, confirmation, disabled action, silent omission, or irreversible default needs a documented product decision. State which otherwise-valid workflow it would prevent, the concrete constraint or harm it addresses, and the least restrictive workable alternative. Check this in both directions: every consequential requirement has evidence, and every hard gate in code or tests traces back to an approved requirement. If the reason is only that the implementation processes work in batches, keep the batch size internal and process the entire intended selection. Never report a truncated run as complete. These are review rules derived from the research, not a claim that the public studies tested this exact policy. [OpenAI’s coding evaluation audit](https://openai.com/index/separating-signal-from-noise-coding-evaluations/) shows the related risk of tests enforcing assumptions that weren’t in the specification.

If a real constraint remains, show what it is before the user commits and give them the safest available way to proceed, such as smaller batches, a compatible alternative, a retry, or an explicit override when safe. Preserve file-safety and authorization checks. Keep an applicable primary control in place when temporarily disabled and explain what makes it available again. Keep cancellation, review, and recovery usable. [Nielsen’s User Control and Freedom heuristic](https://www.nngroup.com/articles/ten-usability-heuristics/#toc-3-user-control-and-freedom-3) supports accessible ways to back out or recover, not bypassing necessary safeguards.

### Acceptance examples

- **Beyond an old threshold:** Ask for more valid configurations than the former cap. Verify the exact requested set runs or is queued, the displayed total is truthful, and Stop leaves completed results available. Verify any genuine incompatibility is identified before work starts; don’t silently discard it.

- **Temporarily unavailable:** Start and then stop a run. Verify primary controls hold their position and footprint, remain reachable when applicable, and don’t trigger duplicate work. Verify that a routine state shown in its own control does not also emit a redundant message.

- **Concurrent and shipped behavior:** Use the real entry point at a representative narrow size while background work is active. Check for empty-state flashes, dropped selection, clipped controls, and misleading progress. Record the exact build and any simulated dependency; verify the actual package or release path separately.

These acceptance examples apply the research to Media Shack. They are not findings about a particular build.
