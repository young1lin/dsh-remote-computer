---
name: drc-workflow
description: Continuously advance authorized DSH Remote Computer development tasks by selecting ready items, implementing, verifying, reviewing, fixing, and recording completion; supports continuing from a task record. Design new contracts on demand; a standalone status query does not start the pipeline.
---

# DRC development pipeline

Read [AGENTS.md](../../../AGENTS.md) and the specifications involved in this task first. This skill is executed by the current model; keep advancing within the authorized scope, do not hand every stage back to the user for a confirmation click, and do not promise to run on its own after the process exits.

## Starting and continuing

Confirm the user's goal, deliverables, existing decisions, and authorization scope. Record complex or cross-stage tasks in `docs/implement/<topic>.md`, with fields per the [task record](references/task-record.md); small fixes may be noted briefly, and no empty files are created for the sake of the process.

When continuing an existing task, first read its status, dependencies, evidence, review, and Next Action, then check the actual files/commits and uncommitted changes. When the files that old evidence referred to have changed, treat the related verification as invalidated; you must not skip the check on the strength of a done mark or a ticked box, and you also do not re-implement work that has been verified and has not changed.

Enter [drc-design](../drc-design/SKILL.md) when a new decision is needed. Where authorization and contract are already clear, go straight to implementation; a missing key decision blocks only the tasks that depend on it.

## Select and execute the next item

From the unfinished items, choose a task whose dependencies are complete, whose goal is clear, and which is authorized; when there is no external dependency, move on to the next stage immediately instead of stopping at planning or status reporting.

| Status | Current work | Exit condition |
| --- | --- | --- |
| pending | Check contract, dependencies, and authorization | Goal and acceptance are actionable; move to implementing |
| implementing | Modify the actual files and the necessary tests | The behavior has landed and the relevant verification is selected; move to verifying |
| verifying | Gather evidence for the current files per drc-verify | All necessary checks pass; inapplicable items have a reason; move to reviewing |
| reviewing | Read the results and the actual changes, handle the review | No unresolved blockers, corrections re-verified, documents consistent with the task record; move to done |
| done | Record completion conditions, evidence, and conclusions | Continue with the next item; if related facts change, reopen the affected stage |
| blocked | Record the missing decision/environment and the condition for lifting it | Continue with tasks that have no dependency on it; once the condition is met, return to the last unfinished stage |

## Implement the current task

Follow the [implementation reference](references/implementation.md) to confirm the real packages, entry points, and consumers, and complete one observable behavior. Read the [DSH adaptation reference](references/dsh-adapter.md) only when the change touches what the plugin asks of DSH: the authentication provider, the web server routes, the plugin's lifecycle or its page. Do not expand to the whole product just because the orchestrator has started executing.

After implementation, enter [drc-verify](../drc-verify/SKILL.md); once it passes, enter [drc-review](../drc-review/SKILL.md). Use [drc-document](../drc-document/SKILL.md) when the user asks for an offline document set; do not generate document suites mechanically.

## Working method: the playbook per stage

The pstack skills installed on this machine (user-level `~/.agents/skills`, a curated set the owner chose on 2026-11-30) supply the general engineering discipline; the project skills stay the authority on what to do and when a stage exits. Load the pstack skill named for the stage when the stage's work is non-trivial; skip it for a one-line fix.

| Stage or situation | pstack skill | What it adds here |
| --- | --- | --- |
| Understanding code before changing it | `how` (`why` for a decision) | A cited read of the real entry points before a design or a fix |
| A defect | `poteto-mode` playbook `bug-fix`, extended by the [DRC bug-fix playbook](../../playbooks/drc-bug-fix.md), with `principle-fix-root-causes` | Reproduce first, trace to the first place the system went wrong, a regression test when a cheap local target exists (`tdd`) |
| A feature or a contract change | `poteto-mode` playbook `feature`, extended by the [DRC feature playbook](../../playbooks/drc-feature.md), after drc-design | Steps that each end in a verifiable state (`principle-sequence-verifiable-units`) |
| A design choice among options | `architect`, then `arena` for a costly one | Candidates compared on types and signatures before code exists |
| Verifying | `principle-prove-it-works` with drc-verify, and the [live verification reference](../drc-verify/references/live-verification.md) for a change a user would see | Evidence against the real artifact, never a self-report or "it compiles" |
| Reviewing | `interrogate` with drc-review | Only a finding proven by a run survives; evidence grades: said, pointed to a line, reasoned, ran, reproduced |
| A long unattended run | `figure-it-out`, `show-me-your-work` | A decision log the owner can audit |
| A change with a wide reach | `blast-radius` | Run the one fact the change is safe because of |
| Resuming after a compaction or a break | `poteto-mode` playbook `session-pickup` with the task record | Check the actual files and commits before trusting an old mark |
| The same correction a second time | `correct`, `principle-encode-lessons-in-structure` | Turn it into a script, a type or a lint; [AGENTS.md](../../../AGENTS.md) lists what enforces each rule |
| Context filling up | `principle-guard-the-context-window` | Bulk work goes to subagents, summaries stay in the main thread |
| A mistake worth learning from | `reflect` | Route the lesson to a concrete edit on an existing skill |

Two project playbooks under `.agents/playbooks/` carry only the changes to the bundled steps: the surfaces to reproduce and verify on (the Hub, the Rust gate, the gate library, the plugin and the Hub's web app, each with the checks of its own manifest), the records to read, the one-heavy-job rule, the plugin round as the step that reaches an installed DSH, and the local commit in place of a PR. `node <pstack>/skills/poteto-mode/scripts/check-playbooks.mjs`, run from the repository root, fails when a pstack upgrade rewrites a step they anchor on; run it after a pstack upgrade and before trusting a playbook.

Dispatch rules on DSH: a pstack role name (`pstack:poteto-agent` and the like) is a prompt responsibility, not an agent type; put the role, the boundary and the expected result in the `subagent` brief, and state a read-only restriction there for a reviewer. Every dispatch omits `provider` and `model` (inherit-parent, the owner's choice of 2026-11-30); cross-provider panels (`arena`, `interrogate`) only when the owner asks for one. Playbook steps that do not fit this repository are skipped and named in the report: `no-comments` is not installed (the protocol-rationale comments stay), the "opening a PR" step becomes a commit with explicit paths and no push, and the Cursor-only hooks do not exist here. A subagent's report is a claim until the lead has read the diff and re-run the decisive check.

## Failure and repair loop

Verification fails: keep the failing command and conclusion, return to implementing to locate and fix, then re-run the affected checks. Review finds a blocker: record the trigger condition and impact, return to implementing; after the fix, re-verify and re-review that issue -- it must not be changed directly to done.

If a correction affects the contract, implementation, or evidence of a completed task, reopen the related items as well. When updating the task record, keep the relationship between earlier failures and the subsequent fixes, and mark which new result supersedes each old passing result.

A correction the lead has written a second time is a missing check: encode it as a script, a type or a lint before writing it a third (`correct`, `principle-encode-lessons-in-structure`).

Do not repeat the same failing command mechanically. When there is no new diagnostic evidence, a necessary environment is missing, or a user decision is genuinely required, record the specific blocker and a safe next step; you must not lower assertions, fake success, or expand permissions to keep the pipeline going.

## Completion and handover

A task is complete only when it satisfies its Acceptance, the necessary verification, and the review exit, recording the files/commits the evidence covers and whether the review was self or independent. Code having been written, tests exiting zero, or one run going idle cannot by itself prove that the user's goal is complete.

Deliver once every task in the current scope is done; if blockers remain, report the unfinished items and the required conditions clearly and do not claim everything is complete. Update Status, Evidence, Review, and Next Action at stage boundaries so that later sessions can continue. Commit, push, and deploy follow the user's existing authorization and are not implicit pipeline actions.
