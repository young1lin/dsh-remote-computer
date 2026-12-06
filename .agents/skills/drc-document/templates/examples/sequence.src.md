---
title: The Signed Welcome - From the Join Link to the Page
lead: The main chain of the example across the Hub, the gate, the plugin and a browser, plus the refusals, a reconnect, what each end keeps and the plugin's release; all of it is an unimplemented teaching sequence.
eyebrow: DRC EXAMPLE · Sequence
docset: sequence
phase: Teaching example · Planned, not executed
docs:
  - overview: [overview.example.html, Overview]
  - sequence: [sequence.example.html, Sequence]
  - frontend: [frontend.example.md, Frontend integration]
  - review: [review.example.html, Review]
updated: 2026-12-04
---

[Overview](overview.example.html#flow) · [Frontend integration](frontend.example.md#api-send) · [Acceptance](review.example.html#review-cases). This page shows the logical order; the member names of the signed `welcome` are the sketch of the wire contract and settle with a change to it.

## Legend and Participants {#legend}

<!-- seq-legend -->

| Participant | Responsibilities and boundaries |
| --- | --- |
| B Browser | Talks to the Hub only; holds the Hub session cookie and, after an enter ticket, the machine cookie |
| H Rust Hub | Accounts, sessions, the second factor, the device allowlist, access, the one-time tickets and the relay; in the example it also signs the `welcome` |
| G Rust gate or TS gate library | The machine side of the tunnel; in the example it verifies the `welcome` before it speaks |
| D DSH page | The official page on the machine's loopback listener; never changed by the Hub or the gate |
| P TS plugin | Runs the gate library inside the DSH Host; its lifecycle is the Host's |
| S Account store | PostgreSQL through `DRC_PG_URL`; in memory without it, which matters for the example's key |

## Main Chain: Join Link, Signed Welcome, Tunnel, Page {#flow}

Preconditions: the account exists with a second factor and its device is on the allowlist, and the machine runs DSH with the plugin. Steps 4, 8, 9 and 10 are the example's addition and do not exist today.

```mermaid
sequenceDiagram
%% title: A machine joins and a browser opens its page
%% sys: B=client, H=server, G=client, D=service, S=db
participant B as Browser
participant H as Rust Hub
participant G as Rust gate or TS gate library
participant D as DSH page
participant S as Account store

B->>H: Sign in with second factor
H-->>B: Session cookie set
B->>H: Print the add-machine link
H-->>B: Link naming the Hub key
G->>H: hello with the join ticket
H->>S: Register the machine
S-->>H: Stored
H->>H: [New] Sign the welcome
H-->>G: [New] welcome with auth
G->>G: [New] Verify the signature
G->>H: machine
H-->>G: tunnel-ready
B->>H: Open the machine page
H->>H: Check access and session
H->>G: Relay the page request
G->>D: Loopback page request
D-->>G: The official page
G-->>H: Page response
H-->>B: Page, cookie dropped
```

### Figure 1 Message Descriptions

| Step | Description | Interface / parameters |
| --- | --- | --- |
| 1 | The account signs in; a password alone is not enough when the Hub requires the second factor | `POST /api/v0/login`, then the TOTP or passkey route |
| 2 | The Hub sets its session cookie | Its lifetime follows the "Keep me signed in" checkbox |
| 3 | The web app asks the Hub for a join ticket and prints the one-time link | The ticket binds the account |
| 4 | In the example, the link also names the Hub's public key | `&hubKey=<pub>` in the wire contract's sketch; the spelling is not decided |
| 5 | The gate dials `/tunnel` and sends `hello` with the join ticket | Capability `drc.pagetunnel.v0`; the hello credential is signed with the device key |
| 6 | The Hub admits the machine: the ticket, the device allowlist, the account | `admit` in `crates/hub/src/tunnel/relay.rs`; `HUB_ADMISSION` open or closed |
| 7 | The machine is registered in the account store | PostgreSQL through `DRC_PG_URL` |
| 8 | In the example, the Hub signs the `welcome` over the connection id | The identity key, generated at first start and kept in the account store |
| 9 | In the example, the `welcome` carries `auth: { keyId, pub, sig }` | An optional member; a reader that does not know it keeps reading the frame |
| 10 | In the example, the gate verifies the signature against the key of the link or of its pin | `pin.hubKeyId` in `hub-pin.json`; today the pin compares the tunnel URL only |
| 11 | The gate sends `machine` | Only after the check; a refused welcome sends nothing |
| 12 | The Hub answers `tunnel-ready` | `heartbeatMs`, `maxStreams`, `maxHeaderBytes`, `maxDataBytes` |
| 13 | A browser opens the machine's page under `/m/<machine-id>/` | The Hub, not the machine |
| 14 | The Hub checks the account's access and the session, then issues an enter ticket | Enter ticket: 60 s, one use, bound to the machine, the Hub session and the client address |
| 15 | The Hub relays the request over the tunnel | The `/m/<machine-id>` prefix stripped; the machine cookie set with `Path=/m/<id>/` |
| 16 | The gate forwards to DSH's loopback listener | The machine's own listener; no port is opened to the network |
| 17 | DSH answers its official page | The page is not rewritten |
| 18 | The gate returns the response | Stream credit and the negotiated limits |
| 19 | The Hub passes the page on | DSH's `set-cookie` dropped; a relative `Location` prefixed |

## Another Key, Another Connection, No Member {#pin-check}

A gate that cannot trust the `welcome` connects to nothing. The branches are alternatives; their order in the figure is not an order of execution.

```mermaid
sequenceDiagram
%% title: A gate that cannot trust the welcome connects to nothing
%% sys: G=client, H=server
participant G as Rust gate or TS gate library
participant H as Rust Hub

G->>H: hello with the join ticket
H-->>G: [New] welcome with auth
alt Key equal to the pin
    G->>H: machine
    H-->>G: tunnel-ready
else First join, key in the link
    G->>H: machine
else Another key
    G->>G: [New] End in hub-changed
else Another connection id
    G->>G: [New] End in hub-changed
else No auth member
    G->>G: [New] First join: Q2 decides
end
```

### Figure 2 Message Descriptions

| Step | Description | Interface / parameters |
| --- | --- | --- |
| 1 | Every connection begins with `hello` | With the join ticket on a first join, without it on a reconnect |
| 2 | In the example, every `welcome` is signed | Over the connection id of this connection |
| 3–4 | The key equals the pin: the gate continues | `machine`, then `tunnel-ready` |
| 5 | A first join takes the key from the link and keeps it as the pin | `hub-pin.json` |
| 7, 9 | Another key, or a signature for another connection: the gate ends in `hub-changed` | Nothing leaves the gate; the user leaves and joins again |
| 11 | No member: refused once a pin exists; a first join is the design's open question | Q2 in [the overview](overview.example.html#decisions) |

## Tunnel Drop and Reconnect {#recovery}

```mermaid
sequenceDiagram
%% title: The tunnel drops and comes back with backoff
%% sys: G=client, H=server, D=service
participant G as Rust gate or TS gate library
participant H as Rust Hub
participant D as DSH page

G->>H: Heartbeat ping
H-->>G: Heartbeat pong
G->>H: Heartbeat ping
G->>G: No pong: close tunnel
loop Backoff, doubling to 30 s
    G->>H: hello without a ticket
    H-->>G: [New] welcome with auth
    G->>G: [New] Verify the signature
    alt Verified, Hub reachable
        G->>H: machine
        H-->>G: tunnel-ready
    else Hub not answering
        G->>G: Close and wait longer
    end
end
G->>D: Resume the page requests
```

### Figure 3 Message Descriptions

| Step | Description | Interface / parameters |
| --- | --- | --- |
| 1–4 | Heartbeats keep the tunnel alive; a tunnel whose pongs stop is closed | `heartbeatMs` from `tunnel-ready` |
| 5–8 | Every reconnect verifies the `welcome` again | Backoff 1 s, doubling, capped at 30 s |
| 9–10 | Verified: the tunnel is back | `machine`, `tunnel-ready` |
| 12 | The Hub does not answer: wait longer, then try again | Never a busy loop |
| 14 | The page requests resume over the new tunnel | Every stream died with the old tunnel |

A verified `welcome` that names another key is not a network failure: the gate ends in `hub-changed` for good and never retries. The [another key](#pin-check) branch above applies on a reconnect as on a first join.

## What Each End Keeps {#storage}

```mermaid
sequenceDiagram
%% title: What the Hub reads and writes while serving one page request
%% sys: H=server, S=db, G=client
participant H as Rust Hub
participant S as Account store
participant G as Rust gate or TS gate library

par Before an enter ticket
    H->>S: Read access and session
    S-->>H: Valid until its expiry
and On the tunnel
    H->>S: Read the device allowlist
    S-->>H: Allowed, or revoked
and Once, at the Hub's start
    H->>S: Store the identity key
    S-->>H: Kept
end
H->>G: Relay the page request
```

### Figure 4 Message Descriptions

| Step | Description | Interface / parameters |
| --- | --- | --- |
| 1–2 | The account's access and the Hub session are read before an enter ticket is issued | The expiry chosen at confirmation |
| 3–4 | The device is checked against the allowlist on the tunnel | A revoked machine ends the tunnel with 1008 `machine_revoked` |
| 5–6 | In the example, the identity key is written once and read on every `welcome` | A new migration; never an edit of an applied one |
| 7 | Only then is the page request relayed | A refused access keeps its code |

| End | What it keeps | What it must never keep |
| --- | --- | --- |
| Hub | Accounts and their second factors, passkey public keys, the device allowlist, machines and their access, the one-time tickets, sessions; in the example the identity key | A password in clear, a TOTP secret in a log, a session token in a log |
| Plugin and gate (the device key directory) | `identity.json` (the device id and its signing secret), `hub-pin.json` (the pinned tunnel URL; in the example also the key id), `machine.json` (the name and the Hub) | The DSH launch token, a Hub session cookie |
| Browser | The Hub session cookie; after an enter ticket the machine cookie `drc_machine_session` for `/m/<machine-id>/` | A join ticket outside the one-time link |
| Logs | Redacted lines through the shared redactor | A ticket, a token, a cookie, the private header, a TOTP secret |

## Plugin Unload and Reload {#lifecycle}

The plugin's lifecycle is the DSH Host's. Unloading stops the gate; leaving, the user's explicit act, deletes the pin and the device key as the contract says.

```mermaid
sequenceDiagram
%% title: The plugin's lifecycle is the DSH Host's
%% sys: O=service, P=server, G=client, H=server
participant O as DSH Host
participant P as TS plugin
participant G as TS gate library
participant H as Rust Hub

O->>P: Load with its schema
P->>O: Register routes, provider
P->>G: startGate
G->>H: hello without a ticket
H-->>G: [New] welcome with auth
O->>P: Unload
P->>G: stop the gate
P->>O: Withdraw routes, provider
G->>H: Close the tunnel
O->>P: Load again
P->>O: Register routes, provider
P->>G: startGate
```

### Figure 5 Message Descriptions

| Step | Description | Interface / parameters |
| --- | --- | --- |
| 1–3 | The plugin adapts DSH only through its extension points: configuration schema, routes, the authentication provider, its page | `ctx.get('webServer')`, `ctx.connection.authentication.register` |
| 4–5 | The gate library runs inside the plugin; in the example its welcome is verified as above | `startGate` |
| 6–9 | Unload withdraws the provider, unmounts the routes, stops the gate and releases its socket | Through the plugin's effects; the same Host never registers duplicate handlers |
| 10–12 | After a reload the pin and the device key are read again | `hub-pin.json`, `identity.json` |

## Scenario Quick Reference {#cases}

| Scenario | Behaviour | Figure |
| --- | --- | --- |
| C1 First join | The link's key becomes the pin; the gate sends `machine` | [Figure 2](#pin-check) |
| C2 Reconnect | The `welcome` is verified again; backoff stops once the Hub answers | [Figure 3](#recovery) |
| C3 Another Hub answers | `hub-changed`; nothing connects | [Figure 2](#pin-check) |
| C4 A replayed welcome | Fails on the connection id | [Figure 2](#pin-check) |
| C5 The page through the Hub | The official page, DSH's cookie dropped | [Figure 1](#flow) |
| C6 Plugin unload and reload | Everything is released; nothing registered twice | [Figure 5](#lifecycle) |

[Back to the overview](overview.example.html#status)
