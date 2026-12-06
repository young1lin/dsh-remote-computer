---
title: Sign the Hub's welcome so a gate checks the Hub's key, not only its address
lead: A coherent example on the gateway line of 2026-12-03: the Hub, the Rust gate, the gate library and the plugin change together; a teaching sketch with no run behind it.
eyebrow: DRC EXAMPLE · Requirements Overview
docset: overview
phase: Teaching example · Planned, not executed
chips: Rust, TypeScript, page-tunnel-v0
docs:
  - overview: [overview.example.html, Overview]
  - sequence: [sequence.example.html, Sequence]
  - frontend: [frontend.example.md, Frontend integration]
  - review: [review.example.html, Review]
updated: 2026-12-04
---

Document set: [Sequence](sequence.example.html#flow) · [Frontend integration](frontend.example.md#api-send) · [Acceptance](review.example.html#review-cases) · [Implementation record](impl-record.example.md). The paths, interfaces, types and member names of the step that is not built are teaching sketches and no decision; they must not be read as existing product code or a real DSH API.

## Goals and Scope {#summary}

A machine joins a Hub with a one-time link and one outbound WebSocket to `/tunnel`. Today the plugin pins the Hub's tunnel URL and cannot tell two Hubs at one address apart, because the Hub has no identity key and its `welcome` is unsigned. This example designs that next step, the one the wire contract names: the Hub signs each `welcome`, the link names the key, and a gate verifies both before it sends `machine`. What a browser opens at the end does not change: the machine's official DSH page, relayed by the Hub.

<!-- kpi -->
| Value | Description |
| --- | --- |
| Rust + TS | The Hub, the Rust gate and the wire crates are Rust; the gate library, the plugin and the web app are TypeScript |
| 6 | Ends that change together: the wire contract and its vectors, the Hub, the Rust gate, the gate library, the plugin and the web app |
| 6 | Acceptance scenarios C1–C6, all not executed |
| 0 | Runs, tests and deployments behind this example; the set only demonstrates the document structure |

| Component | Responsibility in the example |
| --- | --- |
| Rust Hub | Accounts, sessions, the second factor, the device allowlist, access, the one-time tickets and the relay; in the example also the identity key and the signed `welcome` |
| Rust gate and TS gate library | The machine side of the tunnel; in the example the check of the `welcome` before `machine` |
| Wire crates | The frames and the check in Rust (`crates/drc-protocol`, `crates/drc-client-core`); in the example an optional `auth` member |
| TS plugin | Runs the gate library inside the DSH Host; keeps the pin and the device key; its page shows a refusal in plain words |
| Web app | The Hub's browser client; in the example its add-a-machine link names the Hub key |

## Main Flow {#flow}

<a id="phase-1"></a>
<a id="phase-2"></a>
<a id="phase-3"></a>

<!-- steps -->
1. **Sign in and print the link**: The account signs in with its second factor and asks for an add-machine link; the link carries the one-time join ticket and, in the example, the Hub's public key. [Sequence](sequence.example.html#flow) [Planned]
2. **Join and check the welcome**: The gate sends `hello`, the Hub answers a `welcome` signed over the connection id, the gate verifies it against the key of the link or of its pin, and only then sends `machine`. [Another key](sequence.example.html#pin-check) [Planned]
3. **Serve the page**: The Hub answers `tunnel-ready`; a browser with an access enters with an enter ticket and opens the official DSH page under `/m/<machine-id>/`, relayed unchanged. [Reconnect](sequence.example.html#recovery) [Planned]

The pin check is not a new kind of access. Admission, the second factor, the tickets and the access are checked exactly as before; the example only changes whom the gate trusts.

## Interface and Code Sketches {#code-examples}

<a id="contract-api-01"></a>

| Logical interface | Preconditions | Result |
| --- | --- | --- |
| `welcome` with `auth` | Admission passed on this connection | A gate that trusts this Hub for this connection |
| `verifyWelcome(check)` | The connection id, the `auth` member and the pin | Verified, or `hub-changed` with the reason |
| The add-a-machine link | A signed-in account whose device is on the allowlist | A link that works once and still expires |

The JSON below sketches the logical `welcome` at the gate, with the member names the wire contract uses in its own sketch; the rest of the frame and the encoding of the key are not decided here:

```json
{
  "t": "welcome",
  "auth": {
    "keyId": "hub-example-001",
    "pub": "<the Hub's public key, encoded as the wire contract will settle>",
    "sig": "<the signature over the connection id>"
  }
}
```

TypeScript input of the check in the gate library; the shape is validated from the wire contract and must not be hand-copied on each end:

```typescript
type WelcomeCheck = {
  connectionId: string;
  auth: { keyId: string; pub: string; sig: string };
  pinnedKeyId: string | undefined;
};
```

Example commands of an isolated rig, as the local simulation record (`docs/implement/gateway-local-sim-2026-12-03.md`) describes it. The signed `welcome` is not built, so the second line today stops at the pin check by tunnel URL:

```bash
# Teaching example: a scratch database and an isolated Hub, never the owner's Hub on 50590.
dsh-remote-hub --bind 127.0.0.1:50597 --public-origin https://localhost:8443
dsh-gate join --ticket "<add-machine link>" -- <the DSH command>
cargo test -p dsh-gate -j 4
```

The address `wss://hub.example.invalid/tunnel` only illustrates where a gate dials. The Hub's session lives in a cookie; the join ticket appears in exactly one URL, the one-time link; a token, a cookie, the private header and the launch token never appear in a log line.

## Acceptance Entry Points {#scenarios}

<!-- scenarios -->
| Scenario | Preconditions | Steps | Expected checks | Status |
| --- | --- | --- | --- | --- |
| C1 First join {#case-c1} | A signed-in account, a link naming the Hub key, a machine with no pin | Join, then watch the tunnel come up | The `welcome` verifies; the gate sends `machine`; the pin keeps the key. [Acceptance C1](review.example.html#review-case-c1) | Not executed |
| C2 Reconnect {#case-c2} | A machine with a pin, the tunnel dropped | Reconnect with backoff | The `welcome` is verified again and matches the pin. [Reconnect](sequence.example.html#recovery) | Not executed |
| C3 Another Hub answers {#case-c3} | A pinned machine, a different Hub on the same address | Start the gate | `hub-changed`; no `machine` frame leaves the gate. [Another key](sequence.example.html#pin-check) | Not executed |
| C4 A replayed welcome {#case-c4} | A captured `welcome` for another connection | Present it to the gate | Verification fails on the connection id. [Acceptance C4](review.example.html#review-case-c4) | Not executed |
| C5 The page through the Hub {#case-c5} | A joined machine, a browser with an access | Open the page and compare it with DSH's own | The official page, byte for byte; DSH's `set-cookie` dropped. [Main chain](sequence.example.html#flow) | Not executed |
| C6 Plugin unload and reload {#case-c6} | A running gate, routes and a provider registered | Unload, then load again | Everything is released; after the reload the pin is read again and no handler is duplicated. [Lifecycle](sequence.example.html#lifecycle) | Not executed |

## Decisions and To-Be-Verified Items {#decisions}

| Item | Status | Basis or next step |
| --- | --- | --- |
| The gateway line: Hub, Rust gate, gate library, plugin, web app | Decided | The owner's decision of 2026-12-03, in the final plan (`docs/designs/gateway-final-2026-12-03.md`) |
| The Hub is pinned today by its tunnel URL; a key id is reserved and unchecked | Decided | The wire contract, "Hub pinning"; `pin.hubKeyId` in the gate library |
| How the link names the Hub key; a first join without a key; a Hub without an account store | Pending, the owner's decision | Not decided by a document; asked in the next decision round |
| The encoding of the key and the signature; that the Rust and the TypeScript check agree | To be verified | A change to the wire contract with vectors; fixed vectors run by both gates |

## Status and To-Dos {#status}

<!-- track -->
| ID | Stage | Status | Progress |
| --- | --- | --- | --- |
| 1 | Contract and vectors | Not implemented | 0% |
| 2 | The Hub signs its welcome | Not implemented | 0% |
| 3 | Both gates verify | Not implemented | 0% |
| 4 | Plugin and web app | Not implemented | 0% |
| 5 | Cross-end acceptance | Not implemented | 0% |

All business scenarios are not executed; compiling this document set and checking its links prove only the document tooling. [Review and unverified items](review.example.html#review-open)
