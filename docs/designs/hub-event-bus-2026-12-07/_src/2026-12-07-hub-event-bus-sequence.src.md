---
title: The Event Bus - From a Browser Subscribe to Live Deltas, and the Admin Pull Beside It
lead: The main chain of the account-scoped bus across the browser, the Hub, the sampler, the registry and the store, plus the admin and member pull, the degradations and the refusals. Revised after a five-agent review; all of it is an unimplemented design sequence.
eyebrow: DRC · Sequence
docset: sequence
phase: Design draft v2 · Planned, not executed
chips: WebSocket, account-scoped, warn: not implemented
updated: 2026-12-07
docs:
  - overview: [2026-12-07-hub-event-bus-overview.html, Overview]
  - sequence: [2026-12-07-hub-event-bus-sequence.html, Sequence]
  - frontend: [2026-12-07-hub-event-bus-frontend.md, Frontend integration]
---

[Overview](2026-12-07-hub-event-bus-overview.html#flow) · [Frontend integration](2026-12-07-hub-event-bus-frontend.md#api-scope). The full design is `hub-event-bus-2026-12-07.md` under docs/designs/. This page shows the logical order; the bus is planned, so every bus message is marked [New].

## Legend and participants {#legend}

<!-- seq-legend -->

| Participant | Code | Responsibilities and boundaries |
| --- | --- | --- |
| B Browser | `apps/web/src/bus.ts` | Talks to the Hub only; holds the session cookie; lazily connects on first subscribe, pauses when hidden |
| H Hub bus | `crates/hub/src/bus_ws.rs`, `bus.rs` | Runs locked_session, authorizes each topic per account, per-account channels fan out only own events |
| S Sampler | `crates/hub/src/traffic_sampler.rs` | Reads cumulative counters each second (after seed), diffs to rates, keeps the ring buffer |
| T Traffic registry | `crates/hub/src/traffic.rs` | The six cumulative counters per account x machine; the 5s flush owns drain_deltas |
| R Registry | `crates/hub/src/tunnel/registry.rs` | Machine online/offline moments; the presence source; captures audience before mutate |
| G Gate | `crates/gate` | The machine side; its connect/disconnect drives presence |
| DB Store | PostgreSQL via `DRC_PG_URL` | Cumulative traffic, hourly buckets, audit, grants; without it accounts=None and the bus refuses |

## Main chain: connect, subscribe, deltas {#flow}

Preconditions: the account is signed in with its second factor on. The bus is account-scoped; an admin receives only its own account here (D4). The client connects lazily on first subscribe; the singleton is per-page-load (the app has no router).

```mermaid
sequenceDiagram
%% title: Connect, subscribe, then receive deltas
%% sys: B=client, H=server, DB=db
participant B as Browser
participant H as Hub bus
participant DB as Store
B->>H: Open WS on first subscribe
H->>H: locked_session + Origin
H-->>B: 101 upgrade
B->>H: Subscribe topics + filter
H->>H: Authorize each topic
H->>DB: Read snapshot
DB-->>H: Current state
H-->>B: Subscribed + snapshot
loop Each second or event
  H-->>B: [New] Push account delta
end
```

### Figure 1 message descriptions

| Step | Description | Interface / parameters |
| --- | --- | --- |
| 1 | The browser opens the bus WebSocket on first subscribe (lazy) | `GET /api/v0/bus`; the session cookie is sent same-origin; grace-close on last unsubscribe |
| 2 | The Hub runs locked_session and validates Origin present-and-equal | `locked_session` router.rs:551-567 (503/401/403 second_factor_required); NOT tunnel_ws, which rejects any Origin |
| 3 | The upgrade completes | axum WebSocketUpgrade; explicit budgets (4 KiB uplink, 64 KiB send queue, caps) |
| 4 | The client subscribes (topic, machine-filter) keys | `{op:"subscribe", id, topics, machine}`; id client-unique; re-subscribe replaces the key |
| 5 | The Hub authorizes each topic server-side | presence = GET /machines scope; traffic = own counters; activity = list_own minus admin-actor/subject-other |
| 6–7 | A snapshot is read so the client starts consistent | register receiver first, buffer deltas, read snapshot, dedupe by key |
| 8 | The ack and snapshot are sent | `{t:"subscribed", id, topics, slots}` then `snapshot.begin/end` |
| 9 | Deltas are pushed as produced | only the account's own events via its channel; idle-silent |

## Traffic: counters to rates to the ECG {#traffic}

```mermaid
sequenceDiagram
%% title: The sampler turns counters into rates
%% sys: S=service, T=service, H=server, B=client
participant S as Sampler
participant T as Traffic registry
participant H as Hub bus
participant B as Browser
loop Every second
  S->>T: Read cumulative snapshot
  T-->>S: Six counters per pair
  S->>S: Diff vs previous sample
  S->>H: Publish account rates
  H-->>B: [New] traffic.sample binary
  B->>B: Scroll the ECG
end
```

### Figure 2 message descriptions

| Step | Description | Interface / parameters |
| --- | --- | --- |
| 1–2 | The sampler reads the cumulative snapshot, never drain_deltas | `Traffic::snapshot()` traffic.rs:106; the 5s flush owns the drained mark; spawned AFTER the seed |
| 3 | Rate = current minus the sampler's own previous sample | per account x machine, aggregated per account and per machine; first tick no rate; eviction bounds memory |
| 4 | Account-scoped rates are published to the account channel | a 180-point ring buffer per account pre-fills a new subscriber |
| 5 | The sample reaches the browser as a 26-byte binary frame | `[u8 kind][u8 slot][u64 ts][u32 wire_in][u32 wire_out][u32 tunnel_in][u32 tunnel_out]`; tunnel always in frame |
| 6 | The canvas ECG scrolls the trace | light/dark themes via CSS tokens; no inline style (CSP 'self'); client fills gaps flat between samples |

## Presence: a machine online or offline {#presence}

```mermaid
sequenceDiagram
%% title: A machine comes online or goes offline
%% sys: G=client, R=service, H=server, B=client
participant G as Gate
participant R as Registry
participant H as Hub bus
participant B as Browser
G->>R: Connect or disconnect
R->>R: Set online / offline
R->>H: Publish presence event
H-->>B: [New] machine presence
B->>B: Update the machine row
```

### Figure 3 message descriptions

| Step | Description | Interface / parameters |
| --- | --- | --- |
| 1 | A gate connects or disconnects | the existing tunnel admission |
| 2 | The registry sets online/offline | registry.rs:406 (online), registry.rs:442 (offline) |
| 3 | The moment is published to the affected account channel(s) | `machine.online/offline`; `machine.joined` carries joinId + matchCode; audience captured BEFORE removal/revoke |
| 4 | The audience is exactly what GET /machines returns | non-revoked grants incl. expired + own pending joins (relay.rs:946-1020), NOT a live-grant filter |
| 5 | The machines list and Add page update without a poll | retires the AddMachine.tsx:93 2s poll; grant revoke/expiry/renewal pushes presence.invalidate → row resync |

## Admin and member monitor: pull, not bus {#admin-pull}

```mermaid
sequenceDiagram
%% title: Cross-account admin and own member are pull
%% sys: B=client, H=server, DB=db
participant B as Browser
participant H as Hub
participant DB as Store
B->>H: GET admin or account traffic
H->>H: admin or locked gate
H->>DB: Aggregate buckets
DB-->>H: Rows, trend, totals
H-->>B: Daily/monthly + trend
Note over B,H: Cross-account is pulled, never pushed
```

### Figure 4 message descriptions

| Step | Description | Interface / parameters |
| --- | --- | --- |
| 1 | The admin Traffic page or member Usage page pulls the aggregate | `GET /api/v0/admin/traffic` (admin) or `GET /api/v0/account/traffic` (member), `?period&tzOffset` |
| 2 | The matching gate applies | `admin_session` router.rs:1681 for admin; `locked_session` for member; account_id from session only |
| 3–4 | Buckets are aggregated for the period and trend | hourly last 24h / daily last 30d, zero-filled; whole-hour tz offsets exact; 90-day window |
| 5 | Totals, daily/monthly cards and trend are returned | admin refresh pauses when hidden; member cannot pull another account's totals |

## Degradation: expiry, lag, hidden tab {#degrade}

```mermaid
sequenceDiagram
%% title: Expiry, lag and hidden tab
%% sys: B=client, H=server
participant B as Browser
participant H as Hub bus
alt Session ends
  H-->>B: Close with a code
  B->>H: Reconnect
  H-->>B: 401/403 terminal, login
else Lag or outbound full
  H-->>B: [New] resync signal
  B->>H: Resync snapshot
  H-->>B: Current state
else Tab hidden
  B->>B: Close the WS
  B->>H: Reopen when visible
  H-->>B: Snapshot + resume
end
```

### Figure 5 message descriptions

| Step | Description | Interface / parameters |
| --- | --- | --- |
| 1–3 | A live stream ends with its sign-in; kick_session closes the bus immediately, the ≤5s sweep catches expiry | hub.rs:347 kick_session; main.rs:397 expire_streams; reconnect 401/403 is terminal (no loop) |
| 4–6 | A slow consumer triggers resync on broadcast Lagged AND outbound-queue-full | the send loop detects its own try_send failure; per-topic sequence numbers; keepalive bounds detection; no permanent stale presence |
| 7–9 | A hidden tab closes the WS; visible/pageshow reopens and resyncs | D7; zero bytes while hidden; a grant revoke filters one machine, the bus stays open |

## Boundaries: refusals keep their code {#boundary}

```mermaid
sequenceDiagram
%% title: Refusals keep their code
%% sys: B=client, H=server
participant B as Browser
participant H as Hub bus
alt Foreign or missing Origin
  B->>H: Open WS
  H-->>B: Refuse Origin (CSWSH)
else Forged account or machine
  B->>H: accountId field / foreign id
  H-->>B: Refuse with a code
else Admin on the bus
  B->>H: Subscribe traffic
  H-->>B: Own account only
end
```

### Figure 6 message descriptions

| Step | Description | Interface / parameters |
| --- | --- | --- |
| 1–2 | A foreign or missing Origin on the upgrade is refused | Origin present-and-equal; SameSite=Strict cookie; the same-IP neighbor is same-site, so the mismatch check is load-bearing |
| 3–4 | A forged account field or a foreign machine id is refused | the protocol has no account field; account binding is implicit from the session; machine filter validated against own grants/pending |
| 5–6 | An admin on the bus still gets only its own account | D4; cross-account is the REST pull of Figure 4; the bus carries nothing beyond machines + account/activity + own-traffic REST (one-origin equivalence) |

## Scenario quick reference {#cases}

| Scenario | Behaviour | Figure |
| --- | --- | --- |
| C1 No PostgreSQL | bus + traffic refuse 503; counters in memory | [Figure 1](2026-12-07-hub-event-bus-sequence.html#flow) |
| C2 Session ends | close ≤5s; reconnect 401/403 terminal | [Figure 5](2026-12-07-hub-event-bus-sequence.html#degrade) |
| C3 Grant revoked | bus stays open; that machine ends + invalidate | [Figure 3](2026-12-07-hub-event-bus-sequence.html#presence) |
| C4 Tab hidden / bfcache | WS closed; reopened on visible/pageshow + resync | [Figure 5](2026-12-07-hub-event-bus-sequence.html#degrade) |
| C5 Slow consumer | Lagged/outbound-full → resync; producers never block | [Figure 5](2026-12-07-hub-event-bus-sequence.html#degrade) |
| C6 Forged account / foreign machine | refused with a code; no leak | [Figure 6](2026-12-07-hub-event-bus-sequence.html#boundary) |
| C7 CSWSH | Origin refused | [Figure 6](2026-12-07-hub-event-bus-sequence.html#boundary) |
| C8 Machine offline | machine.offline; rate → 0 | [Figure 3](2026-12-07-hub-event-bus-sequence.html#presence) |
| C9 Peer vanishes | pong deadline reclaims ≤~60s | [Figure 5](2026-12-07-hub-event-bus-sequence.html#degrade) |
| C10 Reconnect storm | capped backoff + jitter; server responsive | [Figure 5](2026-12-07-hub-event-bus-sequence.html#degrade) |
| C11 Activity push gap | not pushed; appears on next REST resync | [Figure 3](2026-12-07-hub-event-bus-sequence.html#presence) |

[Back to the overview](2026-12-07-hub-event-bus-overview.html#status)
