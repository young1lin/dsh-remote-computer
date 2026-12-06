---
title: Acceptance and Evidence for the Signed Welcome Example
lead: Record acceptance with the same six scenarios, without writing templates, sketches, or tool checks as product passes.
eyebrow: DRC EXAMPLE · Review
docset: review
phase: Teaching example · Planned, not executed
docs:
  - overview: [overview.example.html, Overview]
  - sequence: [sequence.example.html, Sequence]
  - frontend: [frontend.example.md, Frontend integration]
  - review: [review.example.html, Review]
updated: 2026-12-04
---

[Requirements Overview](overview.example.html#summary) · [Sequence](sequence.example.html#flow) · [Frontend integration](frontend.example.md#api-send) · [Implementation record](impl-record.example.md)

## Review Scope {#review-scope}

Demonstrates the acceptance structure for the signed `welcome`, the step the wire contract names as not built. Nothing of it is implemented; every scenario, test and deployment below is not executed. Pass results from the document tooling are recorded separately and never change these statuses.

<!-- kpi -->
| Value | Description |
| --- | --- |
| 0 / 6 | Acceptance scenarios executed |
| 0 | Runs behind the example's new step |
| 1 | Existing code quoted below with its verdict: the pin check of today |

## Acceptance Scenarios {#review-cases}

<!-- scenarios -->
| Scenario | Preconditions | Steps | Expected checks | Status |
| --- | --- | --- | --- | --- |
| C1 First join {#review-case-c1} | A signed-in account, a link naming the Hub key, a machine with no pin | Join once and watch the tunnel come up | The `welcome` verifies; the gate sends `machine`; the pin keeps the key. [Sequence](sequence.example.html#flow) | Not executed |
| C2 Reconnect {#review-case-c2} | A pinned machine whose tunnel dropped | Reconnect with backoff | The `welcome` is verified again and matches the pin; backoff stops once the Hub answers. [Reconnect](sequence.example.html#recovery) | Not executed |
| C3 Another Hub answers {#review-case-c3} | A pinned machine, another Hub on the same address | Start the gate | `hub-changed`; no `machine` frame leaves the gate. [Another key](sequence.example.html#pin-check) | Not executed |
| C4 A replayed welcome {#review-case-c4} | A captured `welcome` for another connection | Present it to the gate | Verification fails on the connection id. [Another key](sequence.example.html#pin-check) | Not executed |
| C5 The page through the Hub {#review-case-c5} | A joined machine, a browser with an access | Open the page and compare it with DSH's own | The official page, byte for byte; DSH's `set-cookie` dropped. [Main chain](sequence.example.html#flow) | Not executed |
| C6 Plugin unload and reload {#review-case-c6} | A running gate, routes and a provider registered | Unload, then load again | Everything is released; the pin is read again and no handler is duplicated. [Lifecycle](sequence.example.html#lifecycle) | Not executed |

## Evidence Register {#review-evidence}

| Layer | Status | What should be recorded once actually run |
| --- | --- | --- |
| Document tooling | Verified separately | Commands, exit codes, link and asset checks |
| Hub | Not implemented for this step | The build, the migration, the tests under `crates/hub/tests/` with `DRC_PG_URL` naming a scratch database, the redacted output |
| Rust gate and gate library | Not implemented for this step | The vectors, `cargo test -p dsh-gate -j 4`, then the typecheck and tests of `packages/drc-gate` |
| Plugin and web app | Not implemented for this step | `pnpm check` in `packages/dsh-plugin`, the typecheck and tests of `apps/web`, and what a plugin round installed |
| Cross-end and failure recovery | Not executed | An isolated Hub, a gate, a plugin and a browser of the same build; fault injection |
| Deployment | Not deployed | The owner's authorization, the environment, the build version and the results |

The first block quotes the repository as it was on 2026-12-04, with real line numbers, and carries a verdict. The other two demonstrate the planned form: the code is a sketch, `loc` is a proposed location, and `from` and `hl` are example line numbers. A real review replaces them with the actual source and version and chooses the verdict according to the evidence.

```typescript loc="packages/drc-gate/src/gate.ts" verdict="holds" title="Today's pin: another tunnel URL ends the gate before it connects" hl="165-167" from="162" open
  // The pin: the /tunnel url of the Hub this machine joined. Another Hub is a changed Hub: the
  // user must join again; nothing connects. pin.hubKeyId is reserved for a signed welcome.
  const pin = readHubPin(dir)
  if (pin !== undefined && pin.hubWs !== hub.hubWs) {
    log.warn(`the Hub ${hub.hubWs} is not the one this machine joined (${pin.hubWs}); join again`)
    setState('hub-changed', `the Hub ${hub.hubWs} is not the pinned ${pin.hubWs}; join again`)
```

```rust loc="Illustrative: crates/drc-client-core/src/" verdict="planned" title="Planned sketch: the check both gates call before they speak" hl="2" from="1"
pub fn verify_welcome(welcome: &WelcomeAuth, connection_id: &str, key: &PublicKey) -> Result<(), Refused> {
    key.verify(connection_id.as_bytes(), &welcome.signature).map_err(|_| Refused::AnotherKey)
}
```

```typescript loc="Illustrative: packages/drc-gate/src/gate.ts" verdict="planned" title="Planned sketch: a refused welcome leaves the gate in hub-changed" hl="3-4" from="1"
function onWelcome(welcome: Welcome, pin: HubPin | undefined): GateState {
  const key = pin?.hubKeyId ?? joinLink?.hubKeyId
  if (key === undefined || !verifyWelcome(welcome.auth, connectionId, key)) return setState('hub-changed', 'the Hub is not the one this machine joined; join again')
  return sendMachine()
}
```

The sketch types and helper functions are illustrative and do not mean the check, the vectors or the page exist. The quoted and the sketched source is kept as written; syntax colouring is the builder's.

## Unverified Items and Next Steps {#review-open}

- The owner's three open decisions: how the link names the Hub key, a first join without a key, and a Hub without an account store.
- The encoding of the key and the signature, and that the Rust and the TypeScript check agree: fixed vectors, reviewed against the wire contract.
- That a captured `welcome` fails on another connection id, on a running Hub and gate: an isolated run with its output under `.local/`.
- That the plugin's page says what to do after `hub-changed`: a browser check on an installed DSH.
- This page has no product pass conclusions and no completion record of self-review or independent review; actual tasks fill in results and dispositions separately.

[Back to status](overview.example.html#status) · [Reconnect sequence](sequence.example.html#recovery)
