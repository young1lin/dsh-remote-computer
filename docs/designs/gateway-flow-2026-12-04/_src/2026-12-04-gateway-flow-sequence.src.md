---
title: The gateway line in sequence - from an account to a relayed page, every refusal and every end
lead: Eleven figures that follow main at 4730da9 message by message - the main chain, each stage, the refusals, revocation, recovery - and the two boundary cases behind findings R1, R2 and R4. Read from the tree on 2026-12-04; nothing was run for this document.
eyebrow: DRC GATEWAY · Sequence
docset: sequence
phase: Implemented · the figures marked R are what the code does today, not what it should do
updated: 2026-12-04
docs:
  - overview: [2026-12-04-gateway-flow-overview.html, Overview]
  - sequence: [2026-12-04-gateway-flow-sequence.html, Sequence]
  - findings: [2026-12-04-gateway-flow-findings.md, Findings]
---

[Overview](2026-12-04-gateway-flow-overview.html#flowchart) · [Findings R1-R12](2026-12-04-gateway-flow-findings.md) · the wire contract (`protocol/page-tunnel-v0.md`). Messages marked `[New]` in a figure do not exist today: they are the direction a finding proposes and wait for the owner's decision.

## Legend and Participants {#legend}

<!-- seq-legend -->

| Participant | Responsibilities and boundaries |
| --- | --- |
| B Browser | Any device the user signs in from; the Hub web app at `/` and every machine page under `/m/<id>/` share its one origin |
| H Hub | `dsh-remote-hub` behind nginx on the public IP: accounts, the second factor, proofs, tickets, access, the tunnel registry and the relay |
| S PostgreSQL | Accounts, sessions, the device allowlist, access rows, join tickets (hashed); proofs, enter tickets and machine cookies are in the Hub's memory instead |
| P Plugin page | The plugin's page inside the DSH page at the machine; the user pastes the link here and reads the state |
| G Plugin and gate | The plugin's Host half running the gate library inside the DSH Host: device key, Hub pin, the tunnel, the private header |
| D DSH | DSH's own web server on the machine's loopback; the private header is the owner Peer to it |
| C Hub command line | `dsh-remote-hub account ...` run by the operator on the Hub host |

## Main Chain, End to End {#flow}

Preconditions: an account made on the Hub host with TOTP already on; DSH running with the plugin. One pass from sign-in to a relayed page.

```mermaid
sequenceDiagram
%% title: From sign-in to the official page through the Hub
%% sys: B=client, H=server, S=db, P=client, G=gateway, D=service
participant B as Browser
participant H as Hub
participant S as PostgreSQL
participant P as Plugin page
participant G as Plugin and gate
participant D as DSH

B->>H: login: password + code
H->>S: Check hash and TOTP step
H-->>B: Session cookie
B->>H: POST machines/join
H->>S: Ticket hash, 15 min
H-->>B: Link: ticket, Room, code
B->>P: The user pastes the link
P->>G: Join with the link
G->>H: hello + join ticket
H->>S: Take ticket, allowlist key
H-->>G: welcome
G->>H: machine
H-->>G: tunnel-ready
B->>H: Poll: pending, same code
B->>H: join/confirm, lifetime
H->>S: Create the access row
H-->>G: machine-confirmed
B->>H: POST prove with a code
B->>H: GET machines/id/enter
H-->>B: 303 with an enter ticket
B->>H: GET /m/id/?ticket=
H-->>B: 303, machine cookie
B->>H: GET /m/id/ + cookie
H->>G: open, end
G->>D: Loopback + owner header
D-->>G: The official page
G-->>H: head, data, end
H-->>B: Page, set-cookie dropped
```

### Figure 1 Message Descriptions

| Step | Description | Interface / parameters |
| --- | --- | --- |
| 1–3 | One request carries the password and the code once TOTP is on; the session is not bound to an address | `POST /api/v0/login`; 401 `totp_required` or `totp_wrong`; 12 h, or 30 d with "Keep me signed in" |
| 4–6 | A one-time link for the account's Room | `POST /api/v0/machines/join`; `https://<IP>/add#ticket=…&room=…&code=…` (R6) |
| 7–8 | The user carries the link to the machine; the plugin page hands it to its Host half | `POST /api/dsh-remote-computer/join` (R7: no prompt about what is granted) |
| 9–13 | The gate dials out; the Hub takes the ticket once, allowlists the key with no access, and the tunnel is up | `crates/hub/src/tunnel/socket.rs:313`; `hello`, `welcome`, `machine`, `tunnel-ready` |
| 14–17 | The web page finds the pending row with the same code; the account confirms and picks the lifetime | `POST /api/v0/machines/join/confirm { ticket, matchCode, days }`; frame `machine-confirmed` |
| 18–22 | A fresh proof, the enter route, the enter ticket redeemed for the machine cookie | `crates/hub/src/tunnel/enter.rs:71`, `:154`; Figure 4 |
| 23–28 | Every request is checked again and relayed as a stream; the gate replays it on loopback | `crates/hub/src/tunnel/relay.rs:98`; Figure 5 |

## Account and First Sign-In {#signin}

```mermaid
sequenceDiagram
%% title: The operator makes the account; the first login enrolls TOTP
%% sys: C=service, B=client, H=server, S=db
participant C as Hub command line
participant B as Browser
participant H as Hub
participant S as PostgreSQL

C->>S: account add, password
C->>C: Prints a dead invitation
B->>H: login: password only
H->>S: Verify Argon2id hash
H-->>B: Session, factor missing
B->>H: GET machines
H-->>B: 403 second_factor_required
B->>H: POST totp/setup
H->>S: Store secret, still off
H-->>B: Secret and otpauth URI
B->>H: totp/verify with a code
H->>S: TOTP on, step recorded
H-->>B: Lock lifted
note over B,H: Every later login: password and code together
```

### Figure 2 Message Descriptions

| Step | Description | Interface / parameters |
| --- | --- | --- |
| 1–2 | The account exists only once the operator runs the command; the passkey invitation it prints is useless on the IP origin (R12) | `crates/hub/src/main.rs:678` |
| 3–5 | Without a factor the session is locked: only `whoami`, `logout` and the TOTP routes answer | `crates/hub/src/router.rs` login |
| 6–7 | Every other route refuses | 403 `second_factor_required` |
| 8–10 | Setup answers a new secret whenever TOTP is off; the secret is shown once, never logged | `POST /api/v0/totp/setup`, `crates/hub/src/accounts.rs:613` |
| 11–13 | One valid code turns it on | `POST /api/v0/totp/verify`; the step is kept against replay |

## Join and Confirm {#join}

```mermaid
sequenceDiagram
%% title: A machine joins with a one-time link and waits for the owner's confirmation
%% sys: B=client, H=server, S=db, P=client, G=gateway
participant B as Browser
participant H as Hub
participant S as PostgreSQL
participant P as Plugin page
participant G as Plugin and gate

B->>H: POST machines/join, days
H->>S: Store the ticket hash
H-->>B: Link and matching code
B->>P: The user pastes the link
P->>G: POST join with the link
G->>G: Make or load device key
G->>H: hello + auth + join ticket
H->>S: Key already a machine?
S-->>H: Not yet
H->>S: Take the ticket, once
H->>S: Allowlist row, no access
H-->>G: welcome
G->>G: Pin the Hub by URL
G->>H: machine: id, name
H-->>G: tunnel-ready
G->>P: Joined, shows the code
loop Every 2 s, up to 15 min
    B->>H: GET machines
    H-->>B: Pending row, same code
end
alt Confirm
    B->>H: join/confirm code, days
    H->>S: Create the access row
    H-->>G: machine-confirmed
    G->>P: Paired as the name
else Reject
    B->>H: join/reject
    H->>S: Delete machine rows
    H-->>G: Close the tunnel
end
```

### Figure 3 Message Descriptions

| Step | Description | Interface / parameters |
| --- | --- | --- |
| 1–3 | A ticket of 15 minutes, hashed at rest, bound to the account and its Room; the code is SHA-256 of the ticket, first 3 bytes | `crates/hub/src/machine_join.rs:42`, `:151`, `:178` |
| 4–6 | The plugin keeps `identity.json`: a `dsh-<12 hex>` device id and its Ed25519 key | `packages/dsh-plugin/src/host/gate-service.ts`; the link's Hub wins over a configured one (`:75`, R7) |
| 7–11 | The ticket is read only for a key that is not yet a machine; it is spent before the rows are written | `crates/hub/src/tunnel/socket.rs:313-345`; a bad or spent ticket: 1008 `bad_join_ticket` |
| 12–16 | The usual exchange; the plugin pins the tunnel URL (trust on first use) | `hub-pin.json` |
| 17–19 | The web page polls for a pending row whose code equals the one it already holds (R6: so does anyone holding the link) | `apps/web/src/pages/AddMachine.tsx:95`, `:140` |
| 20–23 | Confirm within 15 minutes of the take; the lifetime is 7, 30, 90 (default), 365 days or never | `crates/hub/src/machine_join.rs:274` |
| 24–27 | Reject removes the machine and its allowlist row and closes its tunnel | `POST /api/v0/machines/join/reject` |

## Open: Proof, Enter, Redeem {#open}

```mermaid
sequenceDiagram
%% title: Opening a machine turns a fresh proof into a machine cookie
%% sys: B=client, H=server, S=db
participant B as Browser
participant H as Hub
participant S as PostgreSQL

B->>H: POST prove: code, remember
H->>S: Check code and step
H->>H: Proof: session and IP
H-->>B: Proof held
B->>H: GET machines/id/enter
H->>S: Session live, factor on
H->>H: Proof from this IP, spent
H->>S: Newest access row
H->>H: Machine online, same Room
H-->>B: 303 /m/id/?ticket=
B->>H: GET /m/id/?ticket=
H->>H: Take ticket: session, IP
H->>S: Session still live
H-->>B: 303 /m/id/, cookie set
note over B,H: Machine cookie: Path=/m/id/, SameSite=Lax, lives as long as the session (R3)
```

### Figure 4 Message Descriptions

| Step | Description | Interface / parameters |
| --- | --- | --- |
| 1–4 | A proof is single use within 60 s, or with `remember` a 10-minute proof; both bound to the session and the address | `POST /api/v0/prove { code, remember }`; `crates/hub/src/proofs.rs` |
| 5–10 | Checks in order: session, factor, proof, access and expiry, online, Room; no ticket is issued on any refusal | `crates/hub/src/tunnel/relay.rs:236` (`admit_session`), 403 `proof_required` |
| 10 | The Location is built on the configured public origin, never on a Host header | `crates/hub/src/tunnel/enter.rs:83` |
| 11–14 | The ticket (60 s, once) redeems only under the session that asked for it and from the same address; it is spent either way | `crates/hub/src/tunnel/enter.rs:154`; 403 `bad_ticket`, `ip_changed` |

## Relay: HTTP and WebSocket {#relay}

```mermaid
sequenceDiagram
%% title: Every relayed request is admitted again and replayed on the machine's loopback
%% sys: B=client, H=server, G=gateway, D=service
participant B as Browser
participant H as Hub
participant G as Plugin and gate
participant D as DSH

B->>H: GET /m/id/path + cookie
H->>H: Cookie, IP, session
H->>H: Factor, access, online
H->>G: open: path, cookie dropped
H->>G: end
G->>G: Loopback Host and Origin
G->>D: Request + private header
D->>D: Header is the owner Peer
D-->>G: Status, headers, body
G-->>H: head, data, end
H-->>B: Same, set-cookie dropped
B->>H: Upgrade under /m/id/
H->>H: Same admission
H->>G: open with upgrade
G->>D: Loopback WebSocket
G-->>H: head 101
H-->>B: 101 Switching Protocols
loop Each message, either way
    B->>H: WebSocket message
    H->>G: data
    G->>D: Message
end
```

### Figure 5 Message Descriptions

| Step | Description | Interface / parameters |
| --- | --- | --- |
| 1–3 | The machine cookie is the only credential read here; the Hub's own cookie under `/m/` is ignored | `crates/hub/src/tunnel/relay.rs:191` (`admit`) |
| 4–5 | `/m/<id>` is stripped; the browser's `cookie` never travels | `relay.rs:69` (`DROPPED_REQUEST_HEADERS`), binary `open` then `end` |
| 6–8 | The gate sets `host`, `origin`, `referer` to the loopback listener and adds the private header; DSH's provider answers the owner Peer for its exact value | `packages/drc-gate/src/headers.ts:68`; `packages/dsh-plugin/src/host/private-header.ts:67` (R8, R9) |
| 9–11 | Status and body pass unchanged; DSH's `set-cookie` is dropped, a `Location` starting with `/` gets the prefix | `relay.rs:72`, `:617`; 1 MiB of credit per stream direction |
| 12–17 | An upgrade is an `open` whose headers carry `upgrade: websocket`; the Hub forwards only `sec-websocket-protocol` of the 101 | `relay.rs:379` (`relay_websocket`) |
| 18–21 | Each WebSocket message is one `data` frame; control frames stay on each side | The contract, "Streams" |

## Refusals on a Relayed Request {#refusals}

The branches follow the order of the checks in `admit` and `admit_owner`; the first that fails answers. The enter route runs the same checks with the Hub's cookie and a proof instead of the machine cookie.

```mermaid
sequenceDiagram
%% title: The first failed check answers, with its code
%% sys: B=client, H=server, S=db
participant B as Browser
participant H as Hub
participant S as PostgreSQL

B->>H: GET /m/id/... + cookie
alt No cookie, or unknown
    H-->>B: 401 unauthenticated
else Device revoked
    H-->>B: 403 device_revoked
else Another address
    H-->>B: 403 ip_changed
else Hub session ended
    H-->>B: 401 unauthenticated
else Factor turned off
    H-->>B: 403 second_factor_required
else Access row unreadable
    H-->>B: 503 store_unavailable
else Access revoked
    H-->>B: 403 access_revoked
else Access expired
    H-->>B: 403 grant_expired
else No access row
    H-->>B: 403 forbidden
else Tunnel not connected
    H-->>B: 503 machine_offline
else Another Room
    H-->>B: 403 forbidden
else At maxStreams
    H-->>B: 503 machine_busy
end
```

### Figure 6 Message Descriptions

| Step | Description | Interface / parameters |
| --- | --- | --- |
| 2 | No machine cookie, or one the Hub's memory does not know (after a restart, every cookie) | `relay.rs:195-200` |
| 3 | The device that entered was revoked | `relay.rs:202` |
| 4 | The cookie works from the address that entered only; it is kept, so the same device can come back | `relay.rs:211`; S6 in [the overview](2026-12-04-gateway-flow-overview.html#scenarios) |
| 5–6 | The Hub session is resolved again on every request | `relay.rs:215`; `relay.rs:170` |
| 7–10 | The newest access row decides; a store error is 503 here (contrast R4 on the tunnel) | `relay.rs:259-281` |
| 11–12 | Online, then the Room | `relay.rs:286-293` |
| 13 | Over the tunnel's stream limit | `relay.rs:317` |

None of these answers is a page: an open DSH page receives JSON it does not know (R10).

## Revocation and Leave {#revocation}

The branches are alternatives. Messages marked `[New]` are what the contract requires of the plugin and the TypeScript gate does not do yet (R5).

```mermaid
sequenceDiagram
%% title: Four ways an access or a machine ends
%% sys: B=client, H=server, S=db, G=gateway, P=client
participant B as Browser
participant H as Hub
participant S as PostgreSQL
participant G as Plugin and gate
participant P as Plugin page

alt The Hub revokes an access
    B->>H: grant/revoke + proof
    H->>S: Mark the access revoked
    H->>G: close{revoked} on streams
    H-->>G: access-revoked
    G->>P: [New] Show the notice
else The Hub revokes the machine
    B->>H: revoke machine + proof
    H->>S: Delete allowlist row
    H-->>G: 1008 machine_revoked
    G->>G: Today: reconnect, refused
    G->>P: Today: shows offline
    G->>G: [New] Delete pin and key
    G->>P: [New] Show revoked
else The machine revokes an account
    P->>G: [New] Revoke this account
    G->>H: [New] revoke-access
    H->>S: Mark the access revoked
    H-->>G: access-revoked
else The machine leaves
    P->>G: Leave
    G->>H: machine-leave
    H->>S: Delete access and allowlist
    H-->>G: 1008 machine_left
    G->>G: Delete pin and key
end
```

### Figure 7 Message Descriptions

| Step | Description | Interface / parameters |
| --- | --- | --- |
| 1–5 | The account's streams close at once; its next request answers 403 `access_revoked` | `POST /api/v0/machines/<id>/grant/revoke` with a proof |
| 6–12 | Today the TypeScript gate reads the 1008 after `tunnel-ready` as a dropped tunnel, reconnects, is refused at the hello and stops in `offline` with its key and pin (R4's mapping, R5) | `POST /api/v0/machines/<id>/revoke`; `packages/drc-gate/src/tunnel.ts:276` |
| 13–16 | Only the Rust gate can send `revoke-access` today (a stdin line); the plugin page has no control | The contract, "Access and mutual revocation" |
| 17–21 | Leave is implemented in the plugin; the machine must join again with a new link | `POST /api/dsh-remote-computer/leave` |

An access that expires needs no message: the next request answers 403 `grant_expired`, and the owner renews it with a proof (`POST /api/v0/machines/<id>/renew`).

## Recovery: Tunnel Drop and Hub Restart {#recovery}

```mermaid
sequenceDiagram
%% title: What comes back by itself and what needs the user
%% sys: B=client, H=server, G=gateway
participant B as Browser
participant H as Hub
participant G as Plugin and gate

alt The tunnel drops
    G->>H: ping
    G->>G: No pong for 2 beats: close
    H->>H: Machine offline, streams end
    B->>H: GET /m/id/...
    H-->>B: 503 machine_offline
    loop Backoff 1 s, doubling to 30 s
        G->>H: hello, no ticket
        H-->>G: welcome
        G->>H: machine
        H-->>G: tunnel-ready
    end
    B->>H: Same cookie: page again
else The Hub restarts
    H->>H: Memory cleared
    G->>H: Reconnect as above
    B->>H: GET /m/id/ + old cookie
    H-->>B: 401 unauthenticated
    B->>H: prove, then enter again
    H-->>B: New machine cookie
end
```

### Figure 8 Message Descriptions

| Step | Description | Interface / parameters |
| --- | --- | --- |
| 1–3 | Heartbeats every 15 s both ways; two missed beats close the tunnel; every stream dies with it | `heartbeatMs` 15000; `crates/hub/src/tunnel/socket.rs:226` |
| 4–5 | While the tunnel is down the page gets 503 | `machine_offline` |
| 6–10 | The gate reconnects with backoff; a machine already registered ignores any ticket | `packages/drc-gate/src/tunnel.ts` |
| 11 | The machine cookie survives a tunnel drop (it lives in the Hub, not in the tunnel) | |
| 12–17 | Proofs, enter tickets and machine cookies live in the Hub's memory; the Hub session cookie survives in PostgreSQL | R10: the open page sees JSON 401, not the way back |

## A Transient Store Error Stops the Gate (R4) {#stuck}

```mermaid
sequenceDiagram
%% title: A database hiccup during a reconnect ends the plugin's gate until DSH restarts
%% sys: H=server, S=db, G=gateway, P=client
participant H as Hub
participant S as PostgreSQL
participant G as Plugin and gate
participant P as Plugin page

G->>H: hello, after a drop
H->>S: Allowlist lookup
S-->>H: Error: pool timed out
alt Today
    H-->>G: 1008 admission refused
    G->>G: 1008 in handshake: refused
    G->>P: offline, gate stopped
    note over G,P: No retry until the DSH Host restarts
else After Q4 (a)
    H-->>G: [New] 1013 store_unavailable
    G->>G: [New] Back off and retry
    G->>H: [New] hello again
end
```

### Figure 9 Message Descriptions

| Step | Description | Interface / parameters |
| --- | --- | --- |
| 1–3 | Any store error at admission | `crates/hub/src/conn.rs:314-324` |
| 4 | The same close as a stranger's hello | `CLOSE_ADMISSION` (1008) |
| 5–6 | Any 1008 that is not `bad_join_ticket` during the handshake is `refused`, and `refused` ends the run loop | `packages/drc-gate/src/tunnel.ts:276-277`, `:181`; `packages/drc-gate/src/gate.ts:222` |
| 7–9 | Proposed: a close code that means "try later", retried with the usual backoff | A contract change; Q4 in [the overview](2026-12-04-gateway-flow-overview.html#decisions) |

The first join has the same edge: a store error before the take closes with `bad_join_ticket the account store is unavailable` (`crates/hub/src/tunnel/socket.rs:316-336`), so the plugin shows `bad-ticket` and asks for a new link although the ticket may never have been spent.

## One Origin: A Machine Page Reaches Further (R2) {#one-origin}

What a script in machine A's page can do today with the browser's own cookies. Nothing here needs a bug in the Hub: it is what one origin means.

```mermaid
sequenceDiagram
%% title: A script in machine A's page uses machine B and the Hub API
%% sys: X=client, H=server, G=gateway, D=service
participant X as Script in A's page
participant H as Hub
participant G as Machine B gate
participant D as Machine B DSH

X->>H: fetch /m/B/api/...
note over X,H: The browser adds B's cookie: the path matches
H->>H: B's cookie, same IP: admit
H->>G: open on machine B
G->>D: Request as owner Peer
D-->>G: Answer
G-->>H: head, data, end
H-->>X: Readable: same origin
X->>H: POST /api/v0/totp/disable
note over X,H: x-drc: 1 and the Hub's own Origin pass
H-->>X: TOTP off (R1)
```

### Figure 10 Message Descriptions

| Step | Description | Interface / parameters |
| --- | --- | --- |
| 1–7 | A cookie's `Path` decides when the browser sends it, by the request's URL, not by the page that asks; no proof is needed while B's cookie lives (R3) | `relay.rs:191`; the cookie's `Path=/m/<id>/` |
| 8–9 | The Hub API checks the session, `x-drc: 1` and the Origin; a same-origin script has all three | `crates/hub/src/router.rs:339-357` |
| — | Not shown: `localStorage`, `IndexedDB` and caches are shared by the Hub app and every machine page (to verify against DSH) | R2, item 3 |

## A Stolen Session Takes the Second Factor (R1) {#stolen}

```mermaid
sequenceDiagram
%% title: A Hub session alone replaces the owner's TOTP
%% sys: A=client, H=server, S=db
participant A as Another device
participant H as Hub
participant S as PostgreSQL

A->>H: totp/disable, stolen cookie
H->>H: Session and Origin only
H->>S: Secret cleared, factor off
A->>H: POST totp/setup
H-->>A: A new secret
A->>H: totp/verify with a code
H->>S: Factor on, new secret
A->>H: prove, enter, redeem
H-->>A: Machine cookie
note over A,H: The owner learns of it when their own codes stop working
alt After Q1 (a)
    A->>H: totp/disable, no proof
    H-->>A: [New] 403 proof_required
end
```

### Figure 11 Message Descriptions

| Step | Description | Interface / parameters |
| --- | --- | --- |
| 1–3 | `totp_disable` reads the session cookie and checks the Origin; no code, no proof | `crates/hub/src/router.rs:1359`, `crates/hub/src/accounts.rs:701` |
| 4–7 | Setup answers a secret whenever TOTP is off; one code from it turns it on | `router.rs:1185`, `accounts.rs:613` |
| 8–9 | The proof and the enter ticket are bound to the attacker's own address, so they pass | Figure 4 |
| 10–11 | Proposed: disabling needs a single-use proof made with the current secret | Q1 in [the overview](2026-12-04-gateway-flow-overview.html#decisions) |

## Scenario Quick Reference {#cases}

| Scenario | Behaviour today | Figure |
| --- | --- | --- |
| First sign-in | Locked until TOTP is on | [Figure 2](2026-12-04-gateway-flow-sequence.html#signin) |
| Join and confirm | One link, one take, one confirmation with the code | [Figure 3](2026-12-04-gateway-flow-sequence.html#join) |
| Open a machine | Proof, enter ticket, machine cookie | [Figure 4](2026-12-04-gateway-flow-sequence.html#open) |
| Use the page | Every request re-checked, official page unchanged | [Figure 5](2026-12-04-gateway-flow-sequence.html#relay) |
| A refused request | JSON with its code; the first failed check answers | [Figure 6](2026-12-04-gateway-flow-sequence.html#refusals) |
| Revocation from either side | Works on the Hub and the Rust gate; the plugin shows `offline` (R5) | [Figure 7](2026-12-04-gateway-flow-sequence.html#revocation) |
| Tunnel drop, Hub restart | The tunnel comes back alone; after a restart the user enters again | [Figure 8](2026-12-04-gateway-flow-sequence.html#recovery) |
| Database hiccup at reconnect | The plugin's gate stops until DSH restarts (R4) | [Figure 9](2026-12-04-gateway-flow-sequence.html#stuck) |
| A script in a machine page | Reaches other opened machines and the Hub API (R2) | [Figure 10](2026-12-04-gateway-flow-sequence.html#one-origin) |
| A stolen Hub cookie | Replaces the TOTP and opens every machine (R1) | [Figure 11](2026-12-04-gateway-flow-sequence.html#stolen) |

[Back to the overview](2026-12-04-gateway-flow-overview.html#status)
