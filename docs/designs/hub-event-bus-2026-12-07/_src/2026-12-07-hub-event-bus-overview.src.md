---
title: Push live account-scoped events over one WebSocket bus, and turn traffic into a real-time ECG with daily and monthly totals
lead: Design draft v2 for the Hub web app, revised after a five-agent review - an account-level event bus (presence, own traffic, own activity), a live traffic ECG, hourly buckets for daily/monthly totals, and an admin cross-account monitor that stays REST pull. Pending owner approval; not implemented.
eyebrow: DRC · Requirements Overview
docset: overview
phase: Design draft v2 · Reviewed, pending approval, not implemented
chips: Rust, TypeScript, WebSocket, account-scoped, warn: not implemented
updated: 2026-12-07
docs:
  - overview: [2026-12-07-hub-event-bus-overview.html, Overview]
  - sequence: [2026-12-07-hub-event-bus-sequence.html, Sequence]
  - frontend: [2026-12-07-hub-event-bus-frontend.md, Frontend integration]
---

Document set: [Sequence](2026-12-07-hub-event-bus-sequence.html#flow) · [Frontend integration](2026-12-07-hub-event-bus-frontend.md#api-scope). The full source of truth is the design Markdown `hub-event-bus-2026-12-07.md` under docs/designs/ (section 14 records the review adjudication); this overview is the reading entry and summarizes it rather than copying it. Everything here is planned, not executed.

## One-page conclusion {#summary}

The Hub web app learns live state by polling today: the admin Traffic page every 10s and the Add-a-machine page every 2s while a join link is shown; the machines list itself refetches only on mount and after actions (no interval). This design adds one account-scoped WebSocket bus, lazily connected, that pushes live events, a real-time traffic ECG of the account's own traffic, and hourly buckets giving daily/monthly totals and a trend. The admin cross-account monitor stays REST pull (owner decision D4); a new member own-traffic pull route feeds the account page's cards.

<!-- kpi -->
| Value | Meaning |
| --- | --- |
| 1 | WebSocket bus carries every live topic (presence, traffic, activity), scoped to one account, lazily connected |
| 26 B | binary traffic sample (kind + slot + ts + wire in/out + tunnel in/out); ~4x frugaler than minimal JSON |
| 0005 | additive hourly-bucket migration; daily/monthly/trend aggregated from hourly within 90 days |
| 0 | cross-account bytes pushed over the bus: admin cross-account stays REST pull |

<!-- cols: 3 -->
#### What to do
- One WS bus `/api/v0/bus`, account-scoped, subscribe-with-filters, lazy connect on first subscribe.
- Topics: presence (my machines), traffic (my own rates), activity (my own records).
- Live ECG of my own traffic; hourly buckets → daily/monthly + 24h/30d trend.
- Frugal: compact deltas, idle-silent, hidden-pause; retire the Traffic 10s and Add 2s polls.

#### What not to do
- No cross-account push, even for an admin (D4); admin cross-account is REST pull.
- No change to the relay, the wire identifiers, or migrations 0001–0004.
- No WebRTC/STUN/TURN/MCP, no separate daemon; the bus lives in the Hub.
- No chart dependency; the ECG is hand-drawn canvas under the CSP 'self'; no DOM test harness.

#### Why this trade-off
- A bus needs a client uplink (subscribe/filter), which is where WebSocket beats SSE.
- Per-account channels make authorization structural, not a filter that could leak.
- Push + lazy connect + idle-silent + hidden-pause beats the Traffic 10s and Add 2s polls (D7).
- The event sources already exist (registry online/offline, audit scoping).
<!-- /cols -->

## Requirements and gaps {#gaps}

| Requirement | Current state | Conclusion | Notes |
| --- | --- | --- | --- |
| Real-time in/out speed ECG | Traffic page shows lifetime totals only, 10s poll | Add a 1s sampler + bus traffic topic + canvas ECG | Account-scoped (own traffic) |
| Daily / monthly totals | Cumulative counters only, no time dimension | Hourly buckets (0005) + SQL aggregation | Whole-hour tz offsets exact; 90-day window |
| Live machine presence | Add page polls 2s; machines list refetches on actions | Bus presence topic from registry online/offline | Scope = what GET /machines returns |
| Member own daily/monthly | No member traffic route exists | New GET /api/v0/account/traffic (locked_session) | account_id from session only |
| Admin cross-account monitor | REST `/admin/traffic` | Keep REST pull, extend period/trend | Never pushed (D4) |
| Bandwidth | Traffic 10s + Add 2s polls | One lazily-connected filtered socket, idle-silent, hidden-pause | D7 hard priority |

## Main flow {#flow}

<!-- steps -->
1. **Connect and authorize**: on first subscribe the browser opens `/api/v0/bus`; the Hub runs `locked_session` (cookie, Origin present-and-equal, second factor), then upgrades. [Sequence](2026-12-07-hub-event-bus-sequence.html#flow) [Planned]
2. **Subscribe with filters**: the client subscribes (topic, machine-filter) keys; the Hub authorizes each server-side and sends a snapshot first, then deltas. [Subscribe](2026-12-07-hub-event-bus-sequence.html#flow) [Planned]
3. **Push deltas**: the sampler publishes traffic rates each second; the registry publishes presence; audit publishes activity. Per-account channels fan out only the account's own events. [Traffic](2026-12-07-hub-event-bus-sequence.html#traffic) [Planned]
4. **Render**: the ECG scrolls the traffic samples; the machines list and Add page flip presence live; RecentActivity prepends activity; the admin monitor pulls its cross-account aggregate separately. [Admin pull](2026-12-07-hub-event-bus-sequence.html#admin-pull) [Planned]

The bus does not change admission, the second factor, the tickets or the access; it reuses `locked_session` and the same own-account scoping the audit trail already applies (`crates/hub/src/audit.rs:345`), minus admin-actor/subject-other records and with the same IP masking.

## For you to decide {#decisions}

<!-- decisions -->
| Q | Question | Rationale | Options | Recommended | Status |
| --- | --- | --- | --- | --- | --- |
| Q1 | Bus authorization scope | One rule, no cross-account leak | (a) Account-level; admin own-account only, cross-account REST pull;(b) Admin gets cross-account push too | a | Decided a |
| Q2 | Subscription model | Bandwidth + the uplink that justifies WS | (a) Client subscribe with topic+filter;(b) Server pushes all authorized events, client filters | a | Decided a |
| Q3 | Phasing | Owner asked for the whole design at once | (a) Phase traffic first, presence later;(b) No phasing, design everything now | b | Decided b |
| Q4 | Live ECG vs admin monitor UX | D4 makes the push ECG account-scoped | (a) Account live ECG on /usage + admin cross-account pull on /traffic;(b) Also a pull-derived cross-account ECG on /traffic | a | Decided a |
| Q5 | Where the account ECG lives | New nav surface vs reuse | (a) New /usage page + sidebar row;(b) Fold the ECG into the Machines page | a | Decided a |
| Q6 | Activity topic consumer | A member feed already exists (RecentActivity) | (a) A member own-activity feed consuming the bus activity topic;(b) Drop the activity topic for now | a | Decided a |

## Degradation and boundaries {#scenarios}

<!-- scenarios -->
| Scenario | Preconditions | Steps | Expected checks | Status |
| --- | --- | --- | --- | --- |
| C1 No PostgreSQL {#case-c1} | Hub without DRC_PG_URL | open the bus | bus + admin/member traffic refuse 503 (no accounts → no session); counters/sampler in memory; no crash | Not executed |
| C2 Session ends {#case-c2} | signed-in, bus open | TTL passes, logout, disable or factor-off | bus closes ≤5s (kick_session immediate); reconnect 401/403 terminal → login | Not executed |
| C3 Grant revoked (1 of 2) {#case-c3} | account holds two grants, bus open | admin/command revokes one | bus stays open; that machine's presence ends + invalidate; other machine's samples continue | Not executed |
| C4 Tab hidden / bfcache {#case-c4} | bus open, ECG running | switch tab away and back | WS closed while hidden (zero bytes); reopened on visible/pageshow + resync | Not executed |
| C5 Slow consumer {#case-c5} | a browser stops reading | producers keep publishing | Lagged or outbound-full → resync; producers never block; no permanent stale presence | Not executed |
| C6 Forged account / foreign machine {#case-c6} | member bus open | forged accountId field or a foreign machine id | refused with a code; no leak; admin bus still own-account only | Not executed |
| C7 CSWSH {#case-c7} | upgrade from a foreign or missing Origin | open the WS | Origin refused (close/403); no events | Not executed |
| C8 Machine offline {#case-c8} | machine online, ECG running | gate disconnects | machine.offline pushed; that machine's rate → 0 | Not executed |
| C9 Peer vanishes {#case-c9} | half-open TCP after a phone sleeps | no close frame | pong deadline reclaims the connection ≤~60s | Not executed |
| C10 Reconnect storm {#case-c10} | K clients reconnect after a restart | capped backoff + jitter | server responsive; bounded accept rate | Not executed |
| C11 Activity push gap {#case-c11} | CLI revoke / expiry sweep / renewal | record written off the in-process hook | not pushed; appears on the next REST resync | Not executed |

## Interface summary and code {#code-examples}

| Logical interface | Preconditions | Result |
| --- | --- | --- |
| `GET /api/v0/bus` (WS) | locked_session + Origin present-and-equal | an account-scoped event stream |
| `subscribe {topics, machine}` | authorized per (topic, machine) key | snapshot.begin/end, then deltas |
| `GET /api/v0/account/traffic?period&tzOffset` | locked_session | own daily/monthly + trend (pull) |
| `GET /api/v0/admin/traffic?period&tzOffset` | admin_session | rows + rollups + daily/monthly + trend (pull) |

Subscribe uplink and a traffic sample (proposed, not integration-tested):

```json
{ "op": "subscribe", "id": "s1", "topics": ["traffic", "presence"], "machine": "all" }
```

```json
{ "t": "subscribed", "id": "s1", "topics": ["traffic", "presence"], "slots": { "dsh-abc": 1 } }
```

```text
traffic.sample (binary, 26 B, little-endian):
  [u8 kind][u8 machine-slot][u64 ts_ms][u32 wire_in][u32 wire_out][u32 tunnel_in][u32 tunnel_out]
presence (text JSON): { "t": "machine.online", "machineId": "dsh-abc", "name": "Office", "at": 1733578902123 }
```

Admin pull query (proposed):

```bash
curl -b "<session cookie>" "https://<hub>/api/v0/admin/traffic?period=month&tzOffset=480"
```

No token, cookie or private header appears in an event, a log line or an answer beyond the session cookie the browser already holds; only the token hash is held after upgrade.

## Status and to-dos {#status}

<!-- track -->
| ID | Stage | Status | Progress |
| --- | --- | --- | --- |
| T1 | Buckets persistence (0005) | Not implemented | 0% |
| T2 | Traffic sampler | Not implemented | 0% |
| T3 | Bus core | Not implemented | 0% |
| T4 | Bus WS handler | Not implemented | 0% |
| T5 | Presence producer | Not implemented | 0% |
| T6 | Activity producer | Not implemented | 0% |
| T7 | Pull routes (admin + member) | Not implemented | 0% |
| T8 | Web bus client | Not implemented | 0% |
| T9 | ECG + Usage page | Not implemented | 0% |
| T10 | Presence live (machines + Add) | Not implemented | 0% |
| T11 | Admin Traffic pull + RecentActivity live | Not implemented | 0% |
| T12 | Gates, review, record, commit | Not implemented | 0% |

All scenarios are not executed; compiling this set and checking its links prove only the document tooling. Five review agents (security, protocol, frontend, persistence, verification) reviewed v1; every finding was adjudicated against the source and the design revised (section 14 of the design Markdown). Open points Q4–Q6 are decided (a/a/a). The full design is `hub-event-bus-2026-12-07.md` under docs/designs/.
