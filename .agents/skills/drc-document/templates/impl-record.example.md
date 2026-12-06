# The Signed Welcome — Implementation Record Example

Date: 2026-12-04. This document demonstrates the record structure; the step it describes is not built, and nothing of it has been run, committed, pushed, or deployed. The example paths of the new code are proposed locations and cannot be used as source evidence.

[Requirements Overview](overview.example.html#summary) · [Sequence](sequence.example.html#flow) · [Frontend integration](frontend.example.md#api-send) · [Acceptance](review.example.html#review-cases)

## Goal

A gate checks that the `welcome` it receives is signed by the Hub key the user's link named, before it sends `machine` or serves one stream; a gate that finds another key ends in `hub-changed` and connects to nothing. The page a browser opens is still the official DSH page, relayed unchanged.

## Architecture

The Hub owns the key and signs; the wire crates hold the shape and the check in Rust; the Rust gate and the gate library each run the check before they speak; the plugin keeps the key with its pin and its page explains a refusal; the web app names the key in the add-machine link. No new daemon, no new route for the user, and no change to admission, the second factor, the tickets or the access. The plugin's lifecycle is the DSH Host's.

## Global Constraints

A changed frame changes the wire contract, the vectors, the Hub, the Rust gate and the gate library together. A refusal keeps its code. Every completion conclusion must correspond to the current files and the verification actually run; a subagent's report is a claim until the lead has re-run the decisive check.

## File Structure

Proposed for the new code: `crates/drc-protocol/src/`, `crates/drc-client-core/src/`, `crates/hub/src/` with a new migration under `crates/hub/migrations/`, `crates/gate/src/`, `packages/drc-gate/src/`, `packages/dsh-plugin/src/`, `apps/web/src/`; the actual names and test commands are taken from the manifests at implementation time.

## Task 1: Verify the Signed Welcome on Both Gates

**Status**: pending

**Depends on**: the owner's answer on how the link names the Hub key; while it is missing, record the blocker here

**Files**
The proposed paths above plus `protocol/page-tunnel-v0.md` and the vectors under `crates/page-tunnel/vectors/`; list the actually modified files at implementation time.

**Interfaces**
The `welcome` frame with an optional `auth` member (`keyId`, `pub`, `sig` over the connection id) and the verify function a gate calls. The encoding is settled in the wire contract and nowhere else.

**Acceptance**
- [ ] A first join with the key in the link verifies, sends `machine`, and keeps the key as the pin.
- [ ] A reconnect verifies again; another key, another connection id, or a missing member ends the gate in `hub-changed` with no `machine` frame sent.
- [ ] The Rust gate and the gate library pass the same fixed vectors.
- [ ] Unloading and reloading the plugin releases everything and registers nothing twice.

**Evidence**
not_run. After real implementation, fill in the working directory, version or file snapshot, commands, exit codes, output evidence, and uncovered items.

**Review**
not_run. After implementation, mark self/independent and record each blocker, suggestion, handling, and re-verification result item by item.

**Next Action**
Ask the open decisions in the next decision round, then settle the wire contract and its vectors first. This example itself does not start product implementation.

## Verification vs. Requirements

| Scope | Evidence | Status |
| --- | --- | --- |
| Hub | The migration, the key, the tests under `crates/hub/tests/` with a scratch `DRC_PG_URL` | Not implemented / not run |
| Rust gate and gate library | The shared vectors, `cargo test -p dsh-gate -j 4`, then the typecheck and tests of `packages/drc-gate` | Not implemented / not run |
| Plugin and web app | `pnpm check`, the typecheck and tests of `apps/web`, and a plugin round on an installed DSH | Not implemented / not run |
| C1–C6 cross-end behavior | An isolated Hub, a gate, a plugin and a browser of the same build, plus fault injection | Not executed |
| Release | Explicit authorization, build version, environment, and rollback basis | Not deployed |

## Recovery and Release Constraints

When resuming, check the actual files, dependencies, and evidence validity; do not just look at the checkboxes. On failure, go back to the relevant task to fix and re-verify; when file changes invalidate old evidence, reopen the stage. Deployment and push are performed under the user's existing explicit authorization and do not happen automatically just because this section appears in a document.

## Revisions

- 2026-12-04: Teaching example on the gateway line, the signed Hub welcome the wire contract names as not built; all tasks and product acceptance remain incomplete.
