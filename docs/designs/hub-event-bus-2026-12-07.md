# Hub Event Bus + Live Traffic (2026-12-07)

Status: **design draft v2, revised after a five-agent review; pending owner approval; not implemented.** The visual set is [hub-event-bus-2026-12-07/](hub-event-bus-2026-12-07/2026-12-07-hub-event-bus-overview.html). This document is the source of truth, written to be understood with zero prior context. Section 14 records the adjudication of every review finding.

## 0. What this is, in one paragraph

The Hub (`dsh-remote-hub`) relays a machine's official DSH page to a browser. The Hub's own web app (`apps/web`) learns live state by **polling**: the admin Traffic page refetches every ten seconds (`apps/web/src/pages/Traffic.tsx:88`) and the Add-a-machine page polls `api.machines()` every two seconds while a join link is shown (`apps/web/src/pages/AddMachine.tsx:93`). The machines list itself refetches only on mount and after actions (`apps/web/src/pages/TunnelMachines.tsx:44-57`, deps `[version, answered]` — **no interval**). There is **no server-to-browser push channel**. Traffic accounting ([hub-traffic-2026-12-07](hub-traffic-2026-12-07.md), implemented) keeps six cumulative byte counters per account x machine (`crates/hub/src/traffic.rs`), flushed to PostgreSQL every five seconds (`crates/hub/src/main.rs:367`); the admin Traffic page shows **lifetime totals only**.

This design adds, together (no phasing, D6):

1. A **Hub-to-browser event bus** over one WebSocket (`GET /api/v0/bus`), **account-scoped**, **subscribe-with-filters**, **lazily connected**, pushing machine presence, the account's own traffic rates, and the account's own activity. It retires the Traffic 10s poll and the Add page 2s poll.
2. A **live traffic ECG** of the account's **own** traffic, fed by the bus `traffic` topic.
3. A **traffic time dimension**: hourly buckets (migration `0005`) giving daily totals, monthly totals and a 24h/30d trend.
4. The **admin cross-account monitor stays REST pull** (D4); a new **member own-traffic pull route** feeds the account page's daily/monthly cards.

## 1. Owner decisions (chat, 2026-12-07)

| # | Decision |
| --- | --- |
| D1 | Real-time in/out speed ECG plus daily and monthly totals. |
| D2 | ECG shows browser **wire** in/out by default with a **tunnel** overlay toggle; all-my-machines aggregate plus a single-machine selector; the account dimension stays in tables. |
| D3 | **Hourly** buckets (24h trend plus daily/monthly). |
| D4 | The bus is **account-level**; an admin receives only its **own** account over the bus; cross-account admin info is **REST pull**, never push. |
| D5 | **Subscribe-with-filters** uplink. |
| D6 | **No phasing**; design everything at once; list every task. |
| D7 | **Bandwidth is a hard priority**: compact deltas, idle-silent, lazy connect, pause when hidden. |
| D8 | Transport is a **WebSocket bus** (the subscribe uplink and multi-topic multiplexing justify bidirectionality). |
| Q4 | **Decided (a)**: account live ECG on `/usage`; admin cross-account pull on `/traffic`. |
| Q5 | **Decided (a)**: new `/usage` page plus a sidebar row. |
| Q6 | **Decided (a)**: a member own-activity feed consuming the bus `activity` topic — the consumer is the **existing** `RecentActivity` on Sign-in security (`apps/web/src/pages/Activity.tsx:199-211`, rendered at `Security.tsx:365` when `factorOn`). |

## 2. Why a bus, and why WebSocket

A one-way feed would be cheapest as SSE, but a general bus needs a client **uplink** (subscribe/filter), where WebSocket's bidirectionality earns its keep. The event sources already exist: machine online/offline (`registry.rs:406/442`), the own-account scoping rule (`audit.rs:345-351` `list_own`), and an event-vocabulary/listener precedent (`hub_events.rs`, `machine_grants.rs` — internal NOTIFY buses). The browser bus is a new **per-account tokio broadcast** fan-out tapped from those moments. One lazily-connected, filtered socket is frugaler than the Traffic 10s and Add 2s polls (D7).

## 3. Authorization model

- **One WS connection = one account.** The upgrade calls **`locked_session` verbatim** (`router.rs:551-567`): 503 `accounts_unavailable` without an account store, 401 without/dead cookie, `accounts.whoami`, then 403 `second_factor_required` unless `live.second_factor_on()` (`sessions.rs:115-117`). This is the gate `machines` (`relay.rs:947`) and `own_activity` (`router.rs:2129`) use. **`admin_session` is NOT the bus gate** (D4). No fresh proof is required for read-only own data.
- **Origin**: require Origin **present AND equal** to the public origin on `/api/v0/bus` (a browser-only channel). Do **not** copy `tunnel_ws`, which rejects *any* Origin (`router.rs:260-263`, gate-only). The cookie is `SameSite=Strict` (`sessions.rs:144`); because the same-IP:443 neighbor is **same-site** (site ignores port), the Origin **mismatch** check is the load-bearing CSWSH defense. Uplink ops are connection-local (subscribe/unsubscribe/ping) and mutate no persistent state, so the WS inability to carry the `x-drc` CSRF header is safe.
- **Account binding is implicit and unforgeable**: the account id comes only from the session; the protocol has **no account field**; unknown fields (e.g. a forged `accountId`) are rejected; the `machine` filter is validated against the account's own grants and pending joins. Traffic counters are keyed `(account_id, machine_id)` from the admitted stream owner (`traffic.rs:85-92`), so own-account filtering is sound by construction.
- **Topic scope**:
  - `presence` = **exactly what `GET /api/v0/machines` returns** for the account (`relay.rs:946-1020`): non-revoked grants **including expired** (marked `expired`) **plus the account's own pending joins** (which have no grant row yet). NOT "live grants". Producers capture the affected account set **before** removal/revoke deletes grants.
  - `traffic` = the account's **own** counters, **all of them regardless of grant state** (decision: option (a), simplest; still own-account-only, no D4 issue). Rates aggregate over the account's machines; a grant revoke stops that machine's *presence*, not the account's traffic aggregate.
  - `activity` = the `list_own` predicate (`audit.rs:350-351`: actor=self OR subject=self OR (online/offline AND machine in own non-revoked grants)) **MINUS actor-self/subject-other records** — those name another account (every admin action) and stay **pull** (`own_activity`/`admin_activity`), enforcing D4 more strictly. The same **IP CASE masking** applies (`audit.rs:348`: ip shown only when actor=self OR actor_kind='visitor'); a member never receives a gate's or an admin's IP. An explicit **field whitelist** bounds the envelope; `detail` payloads at the inspected call sites are secret-free, and the join ticket appears only in the HTTP answer, never in audit.
- **Expiry / lifecycle**: each connection is registered under its session hash with `sign_in_ms = live.expires_at_ms`. It closes from **`kick_session`** (`hub.rs:347-349` — logout, admin disable/delete/reset, password overwrite, cross-process via `hub_events::SessionsEnded`), from the **≤5s `expire_streams` sweep** (`main.rs:397-407`) re-resolving the **full** `LiveSession` (factor flags included), and on a WS pong deadline. **Only session end closes the connection**; a grant revoke filters that one machine and pushes its removal (`on_grant_change`, `machine_grants` NOTIFY) — the bus stays open for the account's other machines. Close codes reuse `CLOSE_SESSION_ENDED` / `POLICY`. The client closes on sign-out / `secondFactorOn` turning false and treats **401/403 upgrade refusals as terminal** (no reconnect loop).
- **Secrets**: hold only the token **hash** after upgrade (`accounts.rs:915-919` `whoami_hash`); log `account_id` and at most a hash prefix (`hub_events.rs:78` pattern), never the cookie/token/private header/launch token/password.
- **One-origin equivalence**: a script in a relayed machine page is same-origin and can open the bus with the account's cookie, exactly as it can call the member REST routes today. The bus must carry **nothing beyond** what `machines` + `account/activity` + own-traffic REST already expose to that account (rig-verified, T4).

## 4. Bus protocol

> As-built note (T12): the implementation settled the concrete wire forms — uplink uses §{"t":"subscribe"|"unsubscribe"|"ping"}§ (not §op§), the presence snapshot streams §{"t":"machine.row","row":…}§ per machine, trend points use §tsMs§, and §machine.joined§ carries no §pending§ field (the client infers it). There is no separate §live§ frame; liveness is the subscribe ack + snapshot. The as-built contract and verification are in [the record](../implement/hub-event-bus-2026-12-07.md). Owner decisions D1–D8 and Q4–Q6 are unchanged.

### 4.1 Endpoint, upgrade, budgets

`GET /api/v0/bus` → axum `WebSocketUpgrade`. Auth + Origin per `3. The bus goes through **axum/tungstenite**, NOT the relay's custom deflate codec (`ws.rs` serves the relayed page hop), so frames travel **uncompressed** (fine for small frames). WS-level ping/pong is answered by tungstenite (`socket.rs:130`). Explicit budgets (T3/T4 assert them): uplink `max_message_size = 4 KiB`; ≤3 topics per subscribe; subscribe-op rate ≤10/s; per-account connection cap 8, global cap 64; per-connection send-queue byte budget **64 KiB** (far below the relay's 16 MiB, `hub.rs:64-65`); broadcast capacity 256. Keepalive is a **WS-level PING every 20s** (2-byte control payload) with a **2-missed-pong deadline** (`conn.rs:51-52` pattern) so a vanished peer is reclaimed ≤~60s; the send loop never holds the subscription lock across `ws.send().await`.

### 4.2 Envelope and encoding

- **Control and sparse events**: text JSON `{ "t": "<topic>.<kind>", … }`.
- **Traffic samples**: binary, fixed layout (little-endian): `[u8 kind][u8 machine-slot][u64 ts_ms][u32 wire_in][u32 wire_out][u32 tunnel_in][u32 tunnel_out]` = **26 bytes**. `kind` discriminates aggregate vs per-machine; `machine-slot` is assigned in the subscribe ack; rates are **B/s**, `ts_ms` epoch-ms, u32 saturating. **Tunnel rates are always in the frame** so the D2 overlay toggle needs no re-subscribe. The snapshot is concatenated fixed-width records. Desk estimate ~4x frugaler than minimal JSON (~60-85 B); at 1 Hz each frame is its own TLS record (~29 B overhead), so the wire ratio is smaller — **measured as a T2/T4 unit assertion**, not assumed.

### 4.3 Subscribe protocol (uplink, D5)

Subscriptions are keyed by **(topic, machine-filter)**. `id` is a client-unique correlation echoed in ack/error.

| Client | Server |
| --- | --- |
| `{op:"subscribe", id, topics:[…], machine?:"<id>"\|"all"}` | authorize each topic; `{t:"subscribed", id, topics, slots}`; then `{t:"snapshot.begin", topic}` … records … `{t:"snapshot.end", topic}`; then deltas |
| `{op:"unsubscribe", id, topics:[…], machine?}` | `{t:"unsubscribed", id, topics}`; stop that key |
| `{op:"ping"}` | `{t:"pong"}` |

Re-subscribe **replaces** that key. Unknown op/topic, oversized frame, over-cap topics/rate → `{t:"error", id?, code, message}` (codes kept, no silent pass). A subscribe to a topic/filter the account may not see is refused; the meaningful cross-account tests are a **forged account field** and a **foreign machine id** (the protocol has no account field to "subscribe another account" with).

### 4.4 Topics and events

| Topic | Events | Snapshot |
| --- | --- | --- |
| `presence` | `machine.online/offline {machineId,name,at}`; `machine.joined {machineId,name,pending,joinId,matchCode}`; `machine.confirmed/rejected {machineId}`; `machine.removed/left {machineId}`; `presence.invalidate {machineId}` on grant revoke/expiry/renewal → client re-pulls that row | current `machines` list |
| `traffic` | binary `traffic.sample` (aggregate or per-machine by slot) | 180-point ring (~3 min) |
| `activity` | `activity.record {id,kind,at,machineId?,…}` (whitelisted, IP-masked, own-scoped minus admin-actor/subject-other) | recent `own_activity` page |

`joinId` is required (the Add page matches the pending row by it, `AddMachine.tsx:87`); `matchCode` authorizes nothing and is already REST-exposed. `enter` is a pure function of the machine id (`enter.rs:61-63`), so the client synthesizes it on an online flip; grant renew/revoke/expiry arriving via `presence.invalidate` (or `activity`) triggers a presence resync. Event kinds align with the audit vocabulary (`audit.rs:86/98`).

### 4.5 Fan-out, backpressure, resync, lifecycle

- **Per-account broadcast channels** (a channel map keyed by account id): a connection receives only its account's events — **authorization by construction**, fan-out proportional to actual subscribers (decision over a global bus + filter, which makes the filter the only leak barrier and costs O(accounts x connections)/s). Producers publish to the affected account channel(s); `broadcast::send` is non-blocking.
- Each connection: a broadcast receiver + subscription set + a bounded send queue (64 KiB). **Every drop path emits a resync signal**: the send loop treats broadcast `Lagged` **and** its own outbound-queue-full (`Outbound.try_send` false, which happens *after* recv so broadcast never reports it) as triggers → `{t:"resync", topics:[…]}`; per-topic **sequence numbers** let the client detect gaps itself. Keepalives ride the same receiver, so a dropped terminal `offline` with no following traffic is detected ≤ one keepalive period. Resync is debounced; the client re-pulls the REST snapshot and re-authorizes the session (it may have ended).
- **Snapshot/delta ordering (single authoritative path)**: register the receiver first, buffer deltas, read the snapshot, send `snapshot.begin/end`, then flush buffered deltas; dedupe by key (presence `machineId`, activity `id`, traffic `ts`). The WS snapshot is the subscribe path; REST is for resync and the admin/member pull cards — no redundant double read.
- **Lazy connect (D7)**: the client connects on **first subscribe** and closes after a ~5s grace when the **last subscriber unsubscribes**; the singleton is **per-page-load** (the app has no router — nav is plain anchors, `Shell.tsx:167-178`), so each navigation re-authenticates + resyncs. **Visibility-pause**: close on `visibilitychange` hidden, reopen on visible. **bfcache/pageshow**: keep the existing handler (`Machines.tsx:43-53`) and reopen+resync the bus on restore. Reconnect backoff cap **30s + jitter**; 401/403 terminal.

## 5. Traffic accounting extension

### 5.1 Sampler

A 1s task reads `Traffic::snapshot()` (cumulative, read-only — never `drain_deltas`, which the 5s flush solely owns, `main.rs:374`), diffs against its **own** previous snapshot → per-account x machine rates, aggregated per account and per machine, published to the account's bus channel; keeps a 180-point ring per account (+ per machine for the filter). **Spawn AFTER the cumulative seed completes** (`main.rs:215-224`) so the first diff is never the lifetime total; the first tick produces no rate. **Eviction**: drop ring/registry state on account-delete / machine-remove + an idle TTL, with a cap (the registry has no eviction API today, `traffic.rs:82-152`); a recreated entry resets the baseline (counters restart at 0 → no negative diff). Keep the `snapshot()` mutex hold short (the relay hot path shares it).

### 5.2 Hourly buckets (migration 0005, D3)

`crates/hub/migrations/0005_traffic_buckets.sql` (additive; FK `accounts(id) ON DELETE CASCADE`, un-FK'd `machine_id TEXT`, mirroring `0004`):

```sql
CREATE TABLE traffic_buckets (
    account_id BIGINT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    machine_id TEXT NOT NULL,
    hour_start_ms BIGINT NOT NULL,
    browser_wire_in BIGINT NOT NULL DEFAULT 0,
    browser_wire_out BIGINT NOT NULL DEFAULT 0,
    browser_orig_in BIGINT NOT NULL DEFAULT 0,
    browser_orig_out BIGINT NOT NULL DEFAULT 0,
    tunnel_in BIGINT NOT NULL DEFAULT 0,
    tunnel_out BIGINT NOT NULL DEFAULT 0,
    PRIMARY KEY (account_id, machine_id, hour_start_ms)
);
```

The 5s flush adds deltas to **both** `traffic` and the current hour bucket in **one explicit transaction** (`pool.begin()`; today's upsert is a single autocommit statement, `traffic_store.rs:42`). Idle pairs write no rows (drain omits zero deltas). **No daily tier** (decision: drop the rollup — D3 settled only hourly; simpler, no consumer needed): hourly buckets are **pruned at 90 days**; daily/monthly/trend are computed from hourly within that window; **no history beyond 90 days** (disclosed). Hour attribution bound = **time since the last successful flush** (5s steady-state; the outage duration after a failure, since `restore_deltas` retries the backlog into the recovery hour).

### 5.3 Aggregation (pull)

SQL over buckets with `tzOffset` = **minutes east of UTC** (east-positive; JS `getTimezoneOffset()` is negated, so the client sends `-getTimezoneOffset()`), range-validated. Daily/monthly group by the offset-shifted local range; trend = last 24h hourly / last 30d daily, **zero-filling** missing hours (buckets exist only for hours with deltas). **Exact for fixed whole-hour offsets** (owner +480); **DST zones and non-whole-hour offsets (+5:30, +5:45) are approximate** (≤ one boundary hour/day) — disclosed; an IANA zone is a future option if other viewers need exactness.

### 5.4 Restart / degradation

Cumulative totals seed from `traffic` (existing); buckets durable; the ring starts empty. **Without `DRC_PG_URL`**: `accounts = None` (`main.rs:184-187`), login answers 503, so **`locked_session` refuses the bus and admin traffic 503 `accounts_unavailable`** — there is no authenticated viewer. The counters/sampler may run in memory, but **the live ECG requires PG-backed sign-in**; the auth model is never weakened to satisfy a scenario. A crash loses ≤5s of deltas (existing).

## 6. Pull routes (admin cross-account + member own)

- **`GET /api/v0/admin/traffic`** (extended backward-compatibly): rows + rollups (existing) + `period` (today/month/all) + `tzOffset` + daily/monthly summary + trend. Behind `admin_session`. The admin Traffic page pulls on load + Refresh + a **slow auto-refresh (30s) that pauses when hidden**; tables + cards + trend chart; **never subscribes the bus**.
- **`GET /api/v0/account/traffic`** (new): the member's **own** daily/monthly/total + trend, behind **`locked_session`**, `account_id` bound from the session only, `period`/`tzOffset` validated, reusing `5.3` aggregation. A member cannot pull another account's totals. Without PG: 503 (cards unavailable; disclosed).

## 7. Frontend integration

The owner subsequently approved a single Usage entry. `/usage` opens the account view, and
`/usage?scope=all` selects the administrator view. Old `/traffic` links select that scope for
administrators. The scope switch updates the presentation decisions in Q4 and Q5. D4 governs
the personal WebSocket and administrator REST paths.

- **Bus client** `apps/web/src/bus.ts`: per-page-load singleton, **lazy connect on first subscribe**, grace-close on last unsubscribe, visibility-pause, bfcache reopen+resync, capped backoff+jitter, 401/403 terminal; parses binary traffic + text events; injectable transport + visibility seams for tests. Pure logic (frame codec, dispatch, reconnect state machine) lives in root modules tested by `src/*.test.ts`.
- **ECG** `apps/web/src/components/TrafficEcg.tsx`: canvas, two left-scrolling traces (in green / out amber), wire default + tunnel toggle, machine selector, auto-scale Y (B/s→MB/s), current-value labels **drawn on canvas**. **Follows light AND dark themes** — colors read from CSS tokens (`getComputedStyle`), redrawn on `subscribeTheme`/system change, resize and devicePixelRatio (`theme.ts`). **No inline style** (CSP `style-src 'self'`, `web.rs:133`); canvas width/height are drawing attributes, not styles; `connect-src 'self' ws:/wss:` already admits the same-origin bus (`web.rs:134`) — **no CSP change**. Scale/series/ring math is a pure root module (tested); rendering is live-checked.
- **`/usage` page** `apps/web/src/pages/Usage.tsx` (Q5): the account live ECG + own daily/monthly cards (pull `account/traffic`). Four coordinated edits: `Page` union (`Shell.tsx:17`), a **non-admin NAV row** (`Shell.tsx:107-114`), the route branch **and the second-factor lock list + TwoStepNotice title mapping** (`App.tsx:59-66`). Admins see two distinct rows: "My usage" (`/usage`) vs "Traffic (all accounts)" (`/traffic`).
- **Presence live**: `TunnelMachines.tsx` subscribes `presence` (row merge: synthesize `enter`, carry `expiresAtMs/expired` from snapshot, resync on `presence.invalidate`). **`AddMachine.tsx` subscribes `presence` for the pending join, replacing the 2s poll** (matches by `joinId`).
- **Activity consumer**: the existing **`RecentActivity`** (`Activity.tsx:199-211`, on Security when `factorOn`) subscribes `activity`: live prepend, **dedupe-by-id** against the paged `own_activity` snapshot (`usePagedActivity` merge), lag→REST resync. Push is **best-effort** (in-process `audit::record` hook); CLI-process records, the expiry sweep's direct `INSERT…SELECT` and renewal (no NOTIFY) are **not pushed** but appear on the next resync — disclosed and tested as a boundary.
- **Admin Traffic page** `Traffic.tsx`: pull period/trend/cards; replace the 10s poll with on-demand + hidden-paused 30s refresh; trend zero-fill.
- **i18n**: register `usage` and `bus` areas in **both** `locales/{en,zh}/index.ts` + `shell.nav_usage` in both `shell.ts`; the `bus` area has real text (live / reconnecting / stale indicator). Extend `traffic`.
- **Dev**: `apps/web/vite.config.ts` proxy needs a **WS-enabled** entry (`ws: true`) for `/api/v0/bus` and a dev `--public-origin` matching the Vite origin, else `origin_allowed` refuses it.

## 8. File structure

**Hub**: `bus.rs` (per-account channels, subscription registry, auth filter, envelope), `bus_ws.rs` (upgrade/auth/subscribe/send loops, budgets, keepalive, resync, lifecycle), `traffic_sampler.rs` (1s sampler, ring, eviction), `traffic_store.rs` (bucket upsert in flush tx, aggregation, prune), `migrations/0005_traffic_buckets.sql`, `main.rs` (spawn sampler after seed; thin loops, tick logic in lib), `router.rs` (`/api/v0/bus`, `admin_traffic` extension, `account/traffic`), `tunnel/registry.rs` (presence publish, capture-before-mutate), `audit.rs` (activity hook + filter/mask), `hub.rs`/`hub_events.rs` (kick_session closes bus), `machine_grants.rs` tap (grant-change presence). Rig helper extracted to a **shared module**; producer wiring in the **lib** so main.rs and the rig both call it.
**Web**: `bus.ts` + root codec/dispatch/reconnect modules, `components/TrafficEcg.tsx` + root math module, `pages/Usage.tsx`, `pages/Traffic.tsx`, `pages/TunnelMachines.tsx`, `pages/AddMachine.tsx`, `pages/Activity.tsx` (RecentActivity), `App.tsx`, `Shell.tsx`, `api.ts`, `vite.config.ts`, `locales/{en,zh}/{usage,bus,traffic,shell}.ts`.
**Tests**: root `src/*.test.ts` (bus codec/disconnect/reconnect state machine with fake WebSocket + visibility seam; ECG math; presence reducer); Hub unit (bus auth filter, sampler, buckets); rig integration (shared helper, real PG + WS).

## 9. Tasks (no phasing; dependency-ordered; each with a verification entry)

- **T1 Buckets**: 0005 + flush tx (cumulative+hour) + aggregation/prune. *Verify*: PG tests (one-tx, aggregation/trend/zero-fill, tzOffset +480 exact / +5:30 approximate, prune cutoff, seed/restart; daily/monthly proven by seeding bucket rows). Dep: none.
- **T2 Sampler**: 1s diff, ring, eviction, spawn-after-seed, binary layout + byte measurement. *Verify*: unit (rates, first-tick no rate, no seed spike, eviction bounded, binary-vs-JSON bytes). Dep: T1.
- **T3 Bus core**: per-account channels, subscribe keys, auth filter, envelope, sequence numbers, budgets. *Verify*: unit (account scoping by construction, forged-field/foreign-machine refusal, caps, lag drop, receiver released on disconnect). Dep: none.
- **T4 Bus WS**: upgrade (locked_session+Origin), subscribe/send loops, PING keepalive+pong deadline, resync on Lagged/outbound-full, kick_session/expiry close, one-origin equivalence. *Verify*: rig (auth, CSWSH, filter, expiry/logout/disable/factor-off close ≤5s, grant-revoke filters one machine, lag→resync no permanent stale, peer-vanish reclaim, K-client reconnect storm, bus ⊆ REST exposure). Dep: T3.
- **T5 Presence producer**: registry online/offline + join/confirm/reject/removed/left + grant-change invalidate, capture-before-mutate, scope = machines. *Verify*: rig (pending visible only to issuer, left/removed to former holder, expired listed, join→confirm→online). Dep: T4.
- **T6 Activity producer**: record hook + list_own-minus-admin predicate + IP mask + whitelist; best-effort boundary. *Verify*: unit/rig (no gate/admin IP, no cross-account record, subject-self arrives, CLI/expiry appear via resync). Dep: T4.
- **T7 Pull routes**: admin_traffic extension + account/traffic (locked_session). *Verify*: PG/API (period/trend, member cannot pull another account, non-admin refused admin, backward compatible). Dep: T1.
- **T8 Web bus client**: lazy connect, grace-close, visibility/bfcache, backoff, binary+text parse, injectable seams. *Verify*: root tests (fake WebSocket: reconnect, pause, dispatch, terminal 401/403). Dep: T4.
- **T9 ECG + Usage**: canvas ECG (themes/dpr), Usage page, 4 coordinated edits, locales. *Verify*: root math tests + live (ECG rises on relayed traffic; theme switch). Dep: T2, T7, T8.
- **T10 Presence live**: TunnelMachines + AddMachine subscribe presence (retire 2s poll), row merge, resync. *Verify*: root reducer tests + live (online/offline/join flips without poll). Dep: T5, T8.
- **T11 Admin Traffic pull + RecentActivity live**: period/trend/cards hidden-paused refresh; RecentActivity live prepend+dedupe+resync. *Verify*: root tests + live. Dep: T6, T7.
- **T12 Gates/review/record/commit**: verify-all serial; adjudication recorded; live entry names env/record/method/thresholds. Dep: T1–T11.

## 10. Verification plan

Unit (auth filter, sampler, buckets, bus codec/reconnect, ECG math, presence reducer) → rig (real PG + WS via the shared helper; producer wiring in lib; ≤3 PG connections/rig; Hub clock advanced for expiry) → live (running Hub + gate: ECG rises, presence flips, daily/monthly via seeded buckets + current-hour growth; bandwidth measured on the rig raw socket + browser netlog). **Bandwidth thresholds**: hidden = 0; visible no subscribers ≤ keepalive (~0.1 B/s); ECG open ≤ ~55 B/s (26 B binary + WS/TLS overhead). **Zero-tick semantics**: the server publishes on a nonzero delta plus a coarse heartbeat sample (~5s) while subscribed; the client fills gaps flat (idle-silent even with the ECG open). Gates: `node scripts/verify-all.mjs` serial, no retry; new tests land in existing gates (no DOM harness smuggled in).

## 11. Degradation and boundary scenarios (acceptance-ready; not executed)

| Scenario | Expected |
| --- | --- |
| C1 No PostgreSQL | bus + admin/member traffic refuse 503; counters/sampler in memory; no crash |
| C2 Session expires / logout / disable / factor-off | bus closes ≤5s (kick_session immediate); reconnect 401/403 terminal → login |
| C3 Grant revoked (1 of 2) | bus stays open; that machine's presence ends + invalidate; other machine's samples continue |
| C4 Tab hidden / bfcache restore | WS closed while hidden (0 bytes); reopen + resync on visible/pageshow |
| C5 Slow consumer | Lagged/outbound-full → resync; producers never block; others unaffected; no permanent stale presence |
| C6 Forged account field / foreign machine id | refused with a code; no leak; admin bus own-account only |
| C7 CSWSH (foreign/missing Origin) | refused; no events |
| C8 Machine offline | machine.offline; rate → 0 |
| C9 Peer vanishes (half-open) | pong deadline reclaims ≤~60s |
| C10 Reconnect storm (K clients) | capped backoff+jitter; server responsive; bounded accept |
| C11 Activity push gap (CLI/expiry/renewal) | not pushed; appears on next REST resync |

## 12. Limitations and open verification items

- No history beyond 90 days (hourly only; daily tier dropped). Half-hour/DST tz offsets approximate (owner +480 exact). Crash loses ≤5s; no-PG refuses the bus (auth needs PG).
- Activity push is best-effort; CLI/expiry-sweep/renewal records reach the client via resync, not push.
- **To verify (rig/live, owning tasks)**: binary-vs-JSON bytes (T2/T4); lag→resync no permanent stale (T4); idle/hidden/per-nav bandwidth (T4/T9 live); sampler cost at 100/1000 pairs (T2); slow-viewer isolation (T4); one-origin equivalence (T4); grant-revoke latency (T5); Vite dev WS proxy (T8); bfcache×visibility per browser (T10); reconnect storm (T4).
- The deployed test-host nginx `proxy_read_timeout` / Upgrade map for `/api/v0/bus` is outside this checkout — confirm at deploy (the recipe sets `proxy_buffering off`, `hub-service.md:307`).

## 13. What this does NOT do

No cross-account push (D4); no relay change (the Hub still forwards DSH's page unchanged); no WebRTC/STUN/TURN/MCP, no separate daemon; no change to migrations 0001–0004 or wire identifiers; REST snapshots remain for resync and pull cards; no DOM test harness added to the web gate.

## 14. Multi-agent review adjudication (2026-12-07)

Five independent agents reviewed v1 (security, protocol, frontend, persistence, verification); the lead verified each decisive claim against source. Disposition:

- **Adopted (design changed)**: presence predicate = `machines` scope + capture-before-mutate + `joinId` (sec B2 / proto B4 / front B1 / ver B1 → `3/`4.4/T5); activity `list_own`-minus-admin + IP mask + whitelist + best-effort boundary (sec B1 / proto S1 / ver S5 → `3/`4.4/T6); lifecycle bound to kick_session/expiry sweep + only-session-end-closes + terminal 401/403 + pong deadline (sec B3 / front B4 / proto S3 / ver B2/S3 → `3/`4.1/`4.5); no-PG refuses bus (per B2 / sec S4 / ver B3 → `5.4/C1); **daily tier dropped** (per B1 / ver B4 → `5.2); member `account/traffic` route (sec B4 / front B2 → `6/T7); subscribe keys/error/snapshot-framing/caps (proto B1 → `4.3); binary layout 26 B + tunnel-always (proto B2 / per S3 → `4.2); resync on Lagged **and** outbound-full + sequence numbers (proto B3 / ver V2 → `4.5); single snapshot path + dedupe (proto B5 → `4.5); **lazy connect** (front B3 → `4.5/`7); AddMachine 2s poll retired (front B1 / ver S1 → `7/T10); activity consumer = existing RecentActivity (front B5 → `7/Q6/T11); web tests = pure root modules, no DOM harness (ver B5 / front S7 → `8/`9); numeric budgets + PING keepalive (ver S2/S3 / front S8 → `4.1); bandwidth thresholds + zero-tick semantics + owning measurement task (ver S6 → `10); rig helper shared + producer wiring in lib + thin loops + per-task verification entry (ver S8 → `8/`9); reconnect-storm rig (ver S7 → C10); **per-account channels** over global+filter (ver S9 → `4.5); ECG light/dark themes + CSP-safe (front S1 → `7); Vite WS proxy (front S2 → `7/`8); admin refresh hidden-pause + trend zero-fill (front S3 → `6/`5.3); tzOffset east-positive + DST disclosure (front S4 / per S2 → `5.3); presence row merge + enter synthesis (front S5 → `4.4); /usage four coordinated edits + distinct admin labels (front S6 → `7); locale registration + bus text (front S7 → `7); Origin present-and-equal + connection-local ops (sec S1 / proto S4 → `3); unforgeable account binding + rewritten cross-account test (sec S2 → `3/`4.3/C6); traffic scope = all own counters (sec S3 → `3); token-hash-only + log discipline (sec S6 → `3); one-origin equivalence rig (sec V4 → `3/T4); sampler eviction + spawn-after-seed + short mutex hold (per S4 / ver S4 → `5.1); hour-attribution = since last successful flush (per S1 → `5.2); grant-set cache refresh (proto S2 → `3/`4.5); citation fixes (`0 machines no-interval, audit.rs:98 pairing, StreamEnds registry.rs:73, locked_session resolved, binary ~4x).
- **Rejected**: adding a DOM/component test harness to the web gate (ver B5 alternative) — a larger separate decision; pure root modules + live rendering check instead. IANA-zone aggregation now — future option; owner +480 is exact with a scalar offset.
- **Pending (owner / deploy)**: the deployed nginx bus proxy config (confirm at deploy); retention window 90d is a veto-able technical default.
- **Resolved from source (no experiment)**: the member gate is `locked_session`; CSP already bus-ready; sampler/drain non-interference; 0005 is the next additive number.

No settled decision (D1–D8, Q4–Q6) was reversed; the activity fix enforces D4 more strictly than v1.
