---
name: drc-design
description: Look up facts, compare options, settle decisions, and split implementation tasks for new capabilities, contract changes, or untriaged defects in DSH Remote Computer. Plans that already have explicit authorization are executed directly; pure status queries and already-authorized small fixes do not restart the design approval.
---

# Project Design and Implementation Hand-off

This directory is the project-adapted edition of a user-provided skill and is the only packaged form; the repository ships no ZIP. Read [project constraints](references/project-constraints.md) first, reuse the existing architecture, feature clauses, and user decisions, and do not re-interview what is already settled.

## Choose the necessary design depth

| Situation | Approach |
| --- | --- |
| A feasibility question has to be answered or a phenomenon located | Read source / run read-only experiments; give facts and unknowns; do not turn it into an implementation task automatically |
| A small fix within an existing contract | Describe the impact and verification briefly, then fix directly under the current authorization |
| A new protocol, persistence format, authorization boundary, or multi-end behaviour | Present the options and trade-offs, revise the corresponding specification, and split Tasks by dependency |
| A plan already approved or explicitly required to land | Hand it to [drc-workflow](../drc-workflow/SKILL.md), reusing the existing authorization |

Design depth depends on behaviour and risk, not on file count. When the current task only asks to install the skill, do not start product implementation on the side.

## Facts first

Read the actual code, manifests, tests, and related historical decisions; a feature that is not implemented yet may only be written as a target design. Facts that can be looked up are not asked of the user; when permissions or a runtime environment are missing, mark the evidence boundary instead of filling the gap with guesses.

Anything touching what the plugin asks of DSH (the authentication provider, the web server routes, the plugin's lifecycle, its page) pins the two baselines per the [DSH adaptation reference](../drc-workflow/references/dsh-adapter.md). Reference repositories are read-only by default; an owner pass-through, a trusted proxy header or a deduplication scheme borrowed from another project is not this project's security guarantee. The trust model is the one of [the flow review](../../../docs/designs/gateway-flow-2026-12-03.md), and a change to it is the owner's decision.

## Decisions and authorization

User goals and settled requirements are decided by the user; reversible implementation details inside the scope are chosen autonomously with the reasoning stated. When a new requirement has an important ambiguity, merge the independent questions, present them with recommended options, and continue the work that does not depend on the answers.

Wait for a decision only when the missing decision really blocks a safe, correct implementation; silence must not be treated as approval. Existing explicit authorization stays valid and does not require a repeated nod for every Task, fix, test, or routine dependency.

For high-impact choices such as which end decides a check (the Hub, the gate or the plugin), a frame of the wire contract, a persistence format or a migration, the line between account, device, machine access and session, and a ticket's lifetime and binding, state the options, the recommendation, the cost, and the verification needed. Library compatibility or native idempotency semantics that have not been verified stay open; review wording must not be used to freeze a guarantee that does not hold.

## Decision rounds and the visual design package (merged from the owner's iq-design skill, 2026-12-02)

The owner decides; the lead presents and recommends. A decision that changes authorization, the protocol, the trust model or what a user must type is never taken by the lead, however "obvious" it looks.

- **Decision rounds.** Model the open decisions as a decision tree; the frontier is every question whose prerequisites are settled. Ask the whole frontier in one round so the owner can answer by number. Fixed format per question: `❓ Q<n> - <title>`, the question, then `➡️ recommended answer` with its cost. A question that depends on another answer of the same round waits for the next round.
- **Facts are looked up, not asked.** What the code, the manifest or a read-only experiment can answer is answered, and the answer is shown as a fact with its source. Only goals, risk appetite and user-facing behaviour are questions.
- **Technical defaults are disclosed separately.** Reversible implementation choices are made by the lead and listed as "technical default, you may veto", never mixed into the owner's decisions.
- **The end is a double gate:** the frontier is empty and the owner has confirmed the shared understanding.

A design of architectural depth (a new protocol, persistence format, authorization boundary or multi-end behaviour) is also compiled into a visual set the owner can open and approve, with [drc-document](../drc-document/SKILL.md), under `docs/designs/<topic>/` with sources in `_src/`:

- `<date>-<topic>-overview.src.md`: the title is a one-sentence conclusion; section 01 is the one-page conclusion (`kpi` numbers, then `cols: 3`: what will be done / what will not / why this trade-off), then the options compared as a table with the recommendation, the main flow as `steps`, and the owner's decisions as a `decisions` table whose Q numbers equal the `❓ Q<n>` of the chat.
- `<date>-<topic>-sequence.src.md`: `seq-legend`, the participants mapped to the real modules, and one sequence diagram per flow with its message table; every planned message is marked `[New]` and the phase line says the set is a design, not a test.
- The Markdown design (`docs/designs/<topic>.md` or the record under `docs/implement/`) stays the source of truth and links to the compiled set; the design is shown to the owner before implementation of that boundary starts. Already authorized work on the floor beneath it (for example the Hub pin by tunnel URL that a signed welcome later replaces) continues.

## Writing to disk and hand-off

The existing `docs/ARCHITECTURE.md` and `docs/FEATURES.md` are the maintained entry points for target architecture and features. Design changes update the corresponding sections; write a separate `docs/designs/<topic>.md` only when independent reasoning is needed, linking back to the owning document instead of copying the whole specification.

Cross-stage implementation tasks go into `docs/implement/<topic>.md`, keeping the following interface so an executor can take over with zero context:

```text
# Feature topic
## Goal
## Architecture
## Global Constraints
## File Structure
## Task 1: One complete behaviour
**Files**
Actual files, or files explicitly planned
**Interfaces**
Inputs, outputs, permissions, errors, and persistence semantics
- [ ] Implementation steps
- [ ] Matching acceptance and the live verification entry point
```

Complete status, dependencies, acceptance, evidence, review, and next steps per the [task record](../drc-workflow/references/task-record.md); order by dependency and record, per task, the owner decision and the section of the design it follows. Do not pass off "create an empty file" or "return a fake success first" as a completed capability.

Read the [spec example](templates/spec.example.md) or the [implement example](templates/implement.example.md) when a concrete template is needed. Both demonstrate the same thing: a signed Hub welcome, the step the wire contract names as not built, across the Hub, the Rust gate, the gate library and the plugin. The paths, types, and protocol fields are teaching sketches and no decision; they do not replace the product specification, the wire contract or the real DSH API. Keep plain Markdown when HTML is not needed; do not mechanically add KPIs, decision tables, or new files.

Use [drc-document](../drc-document/SKILL.md) when the user asks for an offline HTML document set, keeping sources and artifacts apart and marking the design / implementation / live-test stages. A skill installation request by itself does not trigger generating three product documents.

## Self-review exit

Check that scope, permissions, data ownership, failure outcomes, lifecycle, and resource cost are consistent with each other; link real gaps to the task record item or the open question they belong to. Where existing authorization covers it, move on to implementation; list the remaining questions that only the user can decide separately, instead of stopping the whole task on a generic "please approve".
