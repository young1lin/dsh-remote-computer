---
title: Sign the Hub's welcome so a gate checks the Hub's key, not only its address
lead: A teaching sketch on the gateway line of 2026-12-03: the Hub, the Rust gate, the gate library and the plugin change together; this file only demonstrates how a design document is written.
docset: design
phase: Project template example · Teaching sketch, not a decision
chips: Rust, TypeScript, page-tunnel-v0
updated: 2026-12-04
---

<!-- Replace the example topic and fields in use and delete this comment. The existing specification stays owned by ARCHITECTURE.md / FEATURES.md and the final plan; write only the current change and do not copy the whole specification. -->

## Goal and basis

Today a plugin keeps the Hub it joined (origin and `/tunnel` URL) in its device key directory and refuses another one until the user leaves and joins again. The wire contract names the next step and does not build it: the Hub has no identity key and its `welcome` is unsigned. This example designs that step: the Hub signs its `welcome`, the link names the key, and a gate verifies both before it trusts the tunnel. The target stays the official DSH page, relayed unchanged; the example changes whom the gate trusts, and nothing else.

This is a teaching sketch, not a decision and not an implementation. The paths, types, fields and option letters are proposed examples and must not be taken as existing code, a frozen wire format or an owner decision; the record of a real task replaces them. Existing requirements and settled decisions are recorded separately, and existing authorization is not requested again.

| Related | Behaviour touched by this example |
| --- | --- |
| The wire contract, "Hub pinning" | Its step 2 is described there as not built; building it is a change to that document and its vectors |
| The final plan, "Not built" | "A signed Hub welcome. Until then the plugin pins the tunnel URL on trust on first use" |
| The gate library | `pin.hubKeyId` is reserved for a signed welcome and unchecked today; `hub-changed` already ends the gate without connecting |
| What the plugin asks of DSH | Nothing new: the example stays inside the four extension points and does not read the launch token |

## Current state and factual evidence

| Fact | Current basis | What must not be inferred from it |
| --- | --- | --- |
| A machine joins with a one-time link and one outbound WebSocket to `/tunnel` | The wire contract and the plugin README | That the Hub's identity is proven to the gate today |
| The Hub answers `welcome`, then the gate sends `machine` and the Hub answers `tunnel-ready` | The wire contract, "Connection" | That a gate may skip the pin check before `machine` |
| The gate library ends in `hub-changed` when the pinned tunnel URL differs from the resolved one | `packages/drc-gate/src/gate.ts` | That two Hubs at one address can be told apart today |
| The Hub keeps accounts in PostgreSQL through `DRC_PG_URL`, in memory without it | `crates/hub/src/main.rs` | That an in-memory Hub could keep one identity key across restarts |

When the real DSH or the installed runtime is involved, record the actual checkout, HEAD, relevant uncommitted changes, public extension points, and source locations. For a capability without evidence, write to be verified; do not fill in placeholder commits or fake line numbers.

## Components and main flow

| Component | Implementation language | Responsible for |
| --- | --- | --- |
| Hub | Rust (`crates/hub`) | Generate its identity key at first start, keep it in the account store, sign each `welcome` |
| Wire frames | Rust (`crates/drc-protocol`) | The `welcome` frame with an optional `auth` member; a reader keeps members it does not use |
| Device identity | Rust (`crates/drc-client-core`) | Verify a signature over the connection id with a known public key |
| Rust gate | Rust (`crates/gate`) | Verify the `welcome` before it sends `machine`; stop without connecting on a mismatch |
| Gate library | TypeScript (`packages/drc-gate`) | The same verification in `startGate`; `hub-changed` on a mismatch |
| Plugin | TypeScript (`packages/dsh-plugin`) | Carry the key named in the link, keep `pin.hubKeyId`, show the refusal on its page |
| Web app | TypeScript (`apps/web`) | Name the Hub key in the add-a-machine link |

```mermaid
sequenceDiagram
    %% title: Main flow of the example
    %% sys: G=client, H=server, S=db
    participant G as Rust gate or TS gate library
    participant H as Rust Hub
    participant S as Account store

    G->>H: hello with the join ticket
    H->>S: Register the machine
    S-->>H: Stored
    H->>H: [New] Sign the welcome
    H-->>G: [New] welcome with auth
    G->>G: [New] Verify the signature
    alt Key equal to the pinned one
        G->>H: machine
        H-->>G: tunnel-ready
    else Another key
        G->>G: [New] End in hub-changed
    end
```

The last message is a refusal that stays on the gate: nothing is sent to the Hub after a failed verification, and the user must leave and join again with a new link.

## Resource and authorization boundary

- The example changes trust in the Hub, not access to a machine. Admission, the second factor, the join ticket, the access and the enter ticket are checked exactly as before.
- A public key is public information; the private key stays in the Hub's account store and never reaches a link, a log or an answer. The signature is made over the connection id, so a captured `welcome` cannot be replayed to another connection.
- The gate verifies before it speaks: no `machine` frame, and no stream, leaves a gate whose check failed. The failure is `hub-changed`, a state the plugin's page already shows.
- The example Hub address is `wss://hub.example.invalid/tunnel`; the host is for teaching only. Tickets, tokens, cookies and the private header never go into a log or an ordinary command argument, and the join link is the only place a ticket appears in a URL.

## Interface and type sketch

Example `auth` member on the Rust side, omitting validation and the other members of `welcome`; not an existing module that compiles as is:

```rust
#[derive(serde::Serialize, serde::Deserialize)]
pub struct WelcomeAuth {
    pub key_id: String,
    pub public_key: String,
    pub signature: String,
}
```

Example input of the check on the TypeScript side; the shape is validated from the shared wire contract and must not be hand-copied on each end and evolved independently:

```typescript
type WelcomeCheck = {
  connectionId: string;
  auth: { keyId: string; publicKey: string; signature: string };
  pinnedKeyId: string | undefined;
};
```

`connectionId` is the id of this connection as the Hub issued it. Key encoding, signature encoding and the member names are teaching placeholders; they are settled by a change to the wire contract and its vectors, and this sketch must not replace it.

| Logical interface | Input and constraints | Output |
| --- | --- | --- |
| `welcome` with `auth` | A signed `welcome`, issued only after admission passed | A gate that trusts this Hub for this connection |
| `verifyWelcome(check)` | The connection id, the `auth` member and the pin | Verified, or `hub-changed` with the reason |
| The add-a-machine link | Issued to a signed-in account whose device is on the allowlist; names the Hub key | A link that still works once and still expires |

These are logical names and do not require new routes on the Hub. The error codes are teaching placeholders too and are maintained together with the wire contract when frozen.

## Failure semantics

| State or condition | Meaning | Gate action |
| --- | --- | --- |
| Verified, key equal to the pin | This is the Hub the machine joined | Send `machine`, then serve the tunnel |
| Verified, no pin yet (a first join) | The key came with the link the user pasted | Continue and keep the key as the pin |
| Another key | Another Hub, or the Hub's key was replaced | `hub-changed`; nothing connects; the user leaves and joins again |
| No `auth` member | An older Hub, or the member was stripped | Refused once a pin exists; an open question for a first join |
| A replayed `welcome` | Signed for another connection id | Fails verification; no `machine` frame is sent |

A refusal is final for the process: the gate does not retry with another key, and the page says what the user must do. The example adds no offline path and no automatic re-join.

## Storage, lifecycle, and resources

- The Hub generates its key once and keeps it in the account store. The order of generate, store and sign is explicit, and a store failure must not yield a `welcome` signed by a key nobody keeps.
- The plugin writes `pin.hubKeyId` beside the Hub it joined, in the plugin's own directory under the DSH home; an old pin file without the member is read as "no key yet".
- The plugin's provider, routes, gate and socket are released by its effects; after a reload the pin is read again and there is no duplicate handler.
- One signature check per connection is expected to cost nothing measurable; the claim is checked with the tunnel's own tests and not assumed. This document fills in no achieved numbers.

## Decisions and to-be-verified items

| ID | Status | Basis or lifting condition |
| --- | --- | --- |
| Q1 How the link names the Hub key: by key id, or by the public key itself | Pending, the owner's decision | The wire contract sketches the public key in the link; the page that prints the link must agree |
| Q2 Whether a first join without a key in the link is allowed | Pending, the owner's decision | It changes what the user must paste; a template does not decide it |
| Q3 What the Hub does when the account store is unavailable | Pending, the owner's decision | An in-memory Hub has a new key at every start |
| V1 The encoding of the key and of the signature | To be verified | A change to the wire contract with vectors for Rust and TypeScript |
| V2 The Rust and the TypeScript check agree | To be verified | The same fixed vectors, run by `crates/drc-client-core` and `packages/drc-gate` |

V1/V2 are technical questions that need evidence, not a request for the user to re-choose existing product requirements. Add options, recommendations, and impact only when a new, critical product ambiguity appears.

## Acceptance and implementation hand-off

| Scenario | Observable expectation | Current status |
| --- | --- | --- |
| First join with the key in the link | The `welcome` verifies and the gate sends `machine`; the pin keeps the key | Not executed |
| Reconnect | The `welcome` is verified again and matches the pin | Not executed |
| Another Hub answers | The gate ends in `hub-changed`; no `machine` frame leaves it | Not executed |
| A captured `welcome` is replayed | Verification fails on the connection id | Not executed |
| Plugin unload / reload | The provider, the routes, the gate and its socket are released; the pin is read again | Not executed |

The implementation split is in the [implement example](implement.example.md); each item includes status, dependencies, acceptance, evidence, review, and next step. Real tasks replace the teaching content with actual paths and results.
