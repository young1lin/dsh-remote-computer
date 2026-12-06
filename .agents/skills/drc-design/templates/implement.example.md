# Signing the Hub's welcome - implementation template example

Date: 2026-12-04. Companion of the [design example](spec.example.md). All product paths and types are proposed examples of a step the wire contract names as not built; nothing below has been run, and there is no test result or deployment for it. New tasks land in `docs/implement/<topic>.md`, replacing this file's topic and resource links.

## Goal

A gate checks that the `welcome` it receives is signed by the Hub key the user's link named, before it sends `machine` or serves one stream; a gate that finds another key ends in `hub-changed` and connects to nothing. The page a browser opens is still the official DSH page, relayed unchanged.

## Architecture

The Hub owns the key and signs; the wire frames and the device identity crates hold the shape and the check in Rust; the Rust gate and the gate library each run the check before they speak; the plugin keeps the key with its pin and its page explains a refusal; the web app names the key in the add-a-machine link. No new daemon, no new route for the user and no change to admission, the second factor, tickets or access. The product specification is owned by the architecture and feature documents and by the final plan.

## Global Constraints

- Every task below is pending; the example has not been run and all Evidence fields are not_run.
- Progress is determined by status, acceptance, and evidence covering the current files together. Checkboxes record steps and cannot prove completion on their own.
- Status and continuation rules follow the [task record](../../drc-workflow/references/task-record.md); when resuming, check the real files and evidence, and reopen the affected stages once the related files change.
- The example changes trust in the Hub only. Admission, the second factor, the join ticket, the access and the enter ticket stay as they are, and a refusal keeps its code.
- A changed frame changes the wire contract, the vectors, the Hub, the Rust gate and the gate library together. Wire identifiers stay as they are, and a migration is a new file, never an edit of an applied one.
- One heavy job at a time: cargo with `-j 4`, and no `node --test` or vitest beside it. Record the verifications actually run, with what they did not cover.
- A subagent's report is a claim until the lead has read the diff and re-run the decisive check.
- While the owner's decisions of the design example are pending, the tasks that depend on them stay blocked and the rest continues; silence is not approval.
- Review marks self/independent truthfully. Entering the review stage must not automatically start agents, pushes, or deployments.

## File Structure

```text
protocol/page-tunnel-v0.md            The contract: the signed welcome replaces "not built yet"
crates/drc-protocol/src/              The welcome frame and its optional auth member
crates/drc-client-core/src/           The signature check beside the hello signer
crates/hub/src/                       The identity key, its store and the signed welcome
crates/hub/migrations/                A new migration for the key; never an edit of an applied one
crates/page-tunnel/vectors/v0.json    The vectors both gates run
crates/gate/src/                      The Rust gate's check before machine
packages/drc-gate/src/                The gate library's check and hub-changed
packages/dsh-plugin/src/              pin.hubKeyId and the page's plain-words state
apps/web/src/                         The add-a-machine link
```

At implementation time create only the modules the current behaviour actually needs; do not generate the whole empty directory tree first.

## Task 1: Settle the contract and its vectors

**Status**: pending

**Depends on**: the owner's answer to Q1 of the design example

**Files**
`protocol/page-tunnel-v0.md`, `crates/drc-protocol/src/`, `crates/drc-client-core/src/`, `crates/page-tunnel/vectors/v0.json`.

**Interfaces**
The `welcome` frame with its optional `auth` member (key id, public key, signature over the connection id) and the verify function a gate calls. The encoding is settled here, with vectors, and nowhere else; a reader that does not know the member keeps reading the frame.

**Acceptance**
- [ ] The wire contract describes the member, what is signed, and what a gate does without it; the "not built yet" sentence is replaced in the same change.
- [ ] Fixed vectors cover a valid signature, a signature for another connection id, a wrong key and a malformed member, for Rust and for TypeScript.
- [ ] `cargo test -p drc-protocol -j 4` and `cargo test -p drc-client-core -j 4` pass with the vectors.

**Evidence**
not_run. After implementation, fill in the real directories, version / file snapshot, commands, exit codes, results, and uncovered items.

**Review**
not_run. A protocol change is reviewed against the contract itself; stay incomplete while the evidence is missing.

**Next Action**
Ask Q1 in the next decision round; the vectors cannot be written before the link's spelling is known.

## Task 2: The Hub signs its welcome

**Status**: pending

**Depends on**: Task 1, the owner's answer to Q3

**Files**
`crates/hub/src/` and a new migration under `crates/hub/migrations/`.

**Interfaces**
The Hub generates its Ed25519 identity key at first start and keeps it in the account store; every `welcome` it answers carries the `auth` member signed over the connection id. A Hub without the store has no key, and what it answers then follows the owner's answer to Q3.

**Acceptance**
- [ ] Two Hubs started with the same store answer with the same key; a Hub started with an empty store has its own.
- [ ] The private key appears in no log line, answer or command line; the tests under `crates/hub/tests/` cover it.
- [ ] A store failure produces no signed `welcome`; the Hub answers as it does today or refuses, never with a throwaway key.

**Evidence**
not_run. `cargo test -p dsh-remote-hub -j 4` with `DRC_PG_URL` naming a scratch database; without it the PostgreSQL-backed tests print `skipped`, and that is not a pass.

**Review**
not_run. Re-check the order of generate, store and sign, and the migration's place in the sequence.

**Next Action**
Implement once Task 1 passes; the Hub tests apply migrations to the database they are given, so the database is a scratch one.

## Task 3: Both gates verify before they speak

**Status**: pending

**Depends on**: Task 1

**Files**
`crates/gate/src/`, `crates/gate/tests/`, `packages/drc-gate/src/`, `packages/drc-gate/test/`.

**Interfaces**
Each gate verifies the `welcome` with the key it resolved (the pin, else the link) before it sends `machine`. A failed check ends the gate in `hub-changed`: no `machine` frame, no stream, no retry with another key.

**Acceptance**
- [ ] A valid `welcome` lets the gate continue to `machine` and `tunnel-ready`; the vectors of Task 1 give the other cases.
- [ ] A captured `welcome` for another connection id fails, and nothing leaves the gate afterwards.
- [ ] `cargo test -p dsh-gate -j 4` passes, then `pnpm typecheck` and `pnpm test` in `packages/drc-gate`, one after the other.

**Evidence**
not_run. Record each command's exit code and counts; a gate without a Hub proves the check through the vectors and a scripted `welcome`, not through a screenshot.

**Review**
not_run. Check that the check has one home per gate and no copy at a call site.

**Next Action**
Implement the Rust gate and the gate library from the same vectors, in two steps that each end green.

## Task 4: The plugin keeps the key and the page explains a refusal

**Status**: pending

**Depends on**: Task 3, the owner's answer to Q2

**Files**
`packages/dsh-plugin/src/`, `packages/dsh-plugin/tests/`, `apps/web/src/`.

**Interfaces**
The plugin keeps `pin.hubKeyId` beside the Hub it joined, reads it again on reload, and shows `hub-changed` in plain words with what to do next. The web app's add-a-machine link names the Hub key in the spelling Task 1 settled.

**Acceptance**
- [ ] Join, reload and leave keep the pin file consistent with the device key directory; an old pin file without the member reads as "no key yet".
- [ ] Unload withdraws the provider, unmounts the routes, stops the gate and releases its socket; after a reload there is no duplicate handler.
- [ ] `pnpm check` passes in `packages/dsh-plugin` (typecheck, tests, bundle), then `pnpm typecheck` and `pnpm test` in `apps/web`.

**Evidence**
not_run. A proof on an installed DSH counts only after `pnpm check` and a plugin round; record what the round installed and what was not run.

**Review**
not_run. Check that the page's copy says what to do and that the plugin stays inside its four extension points.

**Next Action**
Implement once Task 3 passes; the first-join path waits for Q2.

## Task 5: Cross-end behaviour acceptance and hand-off

**Status**: pending

**Depends on**: Task 2, Task 3, Task 4

**Files**
Actual test entry points, the wire contract, the record of the run and this task record; no new empty modules without consumers.

**Interfaces**
Acceptance runs the real pieces: a Hub of this build on its own port with a scratch database, a gate and a plugin in an isolated profile, and a browser on the Hub's page. The unit checks of Tasks 1 to 4 cannot replace this item; without the environment it stays incomplete.

**Acceptance**
- [ ] A first join, a reconnect, another Hub's answer and a replayed `welcome` each have their output file under `.local/`.
- [ ] The page a browser opens after a successful join is byte for byte the page DSH serves on its own loopback listener.
- [ ] A refusal is visible on the plugin's page and carries its code in the Hub's log line, with no key material in either.
- [ ] All acceptance of this run is complete and the evidence covers the current files; the owner's pending decisions have not been marked resolved because the template was updated.

**Evidence**
not_run. Record the versions, commands, exit codes, redacted evidence, and coverage boundary, including the browser and its version.

**Review**
not_run. Fill in self/independent per the actual process; never write the author's self-review as an independent review.

**Next Action**
When verification fails, go back to the related Task and re-verify after fixing; deliver once everything is complete, with no implicit push or deployment.

## Verification

| Layer | What is checked | Status |
| --- | --- | --- |
| Hub | Key generation, the store, the signed welcome, no secret in a log | Not run |
| Rust gate and gate library | The check before `machine`, `hub-changed`, the shared vectors | Not run |
| Plugin and web app | The pin across join, reload and leave; the link; the page's copy | Not run |
| Cross-end behaviour | An isolated Hub, a gate, a plugin and a browser, with fault injection | Not executed |
| Release | Explicit authorization, build version, environment, and rollback basis | Not deployed |

## Recovery and Release Constraints

When resuming, check the actual files, dependencies, and evidence validity; do not just look at the checkboxes. On failure, go back to the relevant task to fix and re-verify; when file changes invalidate old evidence, reopen the stage. Deployment and push are performed under the user's existing explicit authorization and do not happen automatically just because this section appears in a document.

## Revisions

- 2026-12-04: Teaching template on the gateway line, the signed Hub welcome the wire contract names as not built; all tasks remain pending and untested.
