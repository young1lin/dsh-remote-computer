# Hub Event Bus + Live Traffic — Frontend Integration

Stage: design draft v2, revised after a five-agent review; proposed, NOT implemented and NOT integration-tested. The types, routes and fields below are the proposed contract; they settle with the implementation and must not be read as existing code. Companions: [Overview](2026-12-07-hub-event-bus-overview.html#code-examples), [Sequence](2026-12-07-hub-event-bus-sequence.html#flow). The full source of truth is the design Markdown `hub-event-bus-2026-12-07.md` under docs/designs/ (section 14 = review adjudication).

<a id="api-scope"></a>
## Integration boundary

The Hub web app (`apps/web`) talks to the Hub only. A new bus client (`apps/web/src/bus.ts`) holds one WebSocket to `/api/v0/bus`, **lazily connected on first subscribe** and closed after a ~5s grace when the last subscriber unsubscribes. The app has **no router** (nav is plain anchors, `Shell.tsx:167-178`), so the singleton is **per-page-load**: every navigation re-authenticates and resyncs. Pages subscribe topics through it; they never open their own socket. The admin cross-account Traffic page does NOT use the bus — it pulls REST (D4). The relayed DSH page under `/m/<machine-id>/` is untouched.

The upgrade runs **`locked_session`** (`router.rs:551-567`): 503 without an account store, 401 without/dead cookie, 403 `second_factor_required` unless `second_factor_on()`. Origin must be **present AND equal** to the public origin (the bus is browser-only; do not copy `tunnel_ws`, which rejects any Origin). The cookie is `SameSite=Strict`; the same-IP:443 neighbor is same-site, so the Origin mismatch check is the load-bearing CSWSH defense. No token, cookie, private header or launch token appears in a URL, a log line or an answer; only the token hash is held after upgrade.

## Common conventions

- Auth: same-origin session cookie (`api.ts:194` `credentials: 'same-origin'`). The WS upgrade carries it automatically; nothing is put in the query string. Uplink ops are connection-local (subscribe/unsubscribe/ping) and mutate no persistent state, so the WS inability to carry the `x-drc` CSRF header is safe.
- Errors keep the Hub's code (`ApiError`); a refusal is shown with its code, never a silent pass. **401/403 upgrade refusals are terminal** — stop reconnecting, return to login.
- CSP is 'self' (`web.rs:131-137`): no inline style; the ECG draws on canvas (width/height are drawing attributes, not styles) and lays out with CSS classes; `connect-src 'self' ws:/wss:` already admits the same-origin bus — **no CSP change**.
- All new UI text goes through i18n (en + zh): register `usage` and `bus` areas in **both** `locales/{en,zh}/index.ts` plus `shell.nav_usage` in both `shell.ts`; the `bus` area has real text (live / reconnecting / stale); extend `traffic`.

<a id="api-bus"></a>
## Bus client and subscribe protocol (proposed)

```typescript
type BusTopic = 'presence' | 'traffic' | 'activity';

type Subscribe = {
  op: 'subscribe';
  id: string;                 // client-unique correlation, echoed by ack/error
  topics: BusTopic[];         // <= 3 topics
  machine?: string | 'all';   // (topic, machine) is the subscription key
};
type Unsubscribe = { op: 'unsubscribe'; id: string; topics: BusTopic[]; machine?: string | 'all' };

type BusEvent =
  | { t: 'subscribed'; id: string; topics: BusTopic[]; slots: Record<string, number> }
  | { t: 'unsubscribed'; id: string; topics: BusTopic[] }
  | { t: 'snapshot.begin'; topic: BusTopic }
  | { t: 'snapshot.end'; topic: BusTopic }
  | { t: 'error'; id?: string; code: string; message: string }
  | { t: 'resync'; topics: BusTopic[] }       // server lost events (Lagged / outbound full)
  | { t: 'machine.online'; machineId: string; name: string; at: number }
  | { t: 'machine.offline'; machineId: string; at: number }
  | { t: 'machine.joined'; machineId: string; name: string; pending: boolean; joinId: string; matchCode?: string | null }
  | { t: 'machine.confirmed'; machineId: string }
  | { t: 'machine.rejected'; machineId: string }
  | { t: 'machine.removed'; machineId: string }
  | { t: 'machine.left'; machineId: string }
  | { t: 'presence.invalidate'; machineId: string }   // grant revoke/expiry/renewal -> re-pull row
  | { t: 'activity.record'; id: string; kind: string; at: number; machineId?: string }
  | { t: 'pong' };

// traffic.sample arrives as a BINARY frame (26 B, little-endian), decoded to:
type TrafficSample = {
  kind: number;        // aggregate vs per-machine discriminator
  slot: number;        // machine slot assigned in the subscribe ack
  ts: number;          // epoch ms
  wireIn: number; wireOut: number;       // B/s, u32 saturating
  tunnelIn: number; tunnelOut: number;   // always present; overlay toggle is client-side
};
```

| Field | Requirement |
| --- | --- |
| `id` | client-unique correlation; ack/error echo it; re-subscribe **replaces** that (topic, machine) key |
| `topics` | only topics the account may see; unknown op/topic, oversized frame (>4 KiB), over-cap topics/rate → `{t:"error", code}` |
| `machine` | 'all' aggregates the account's machines; a specific id filters to it; validated against own grants + pending joins server-side |
| binary `traffic.sample` | the only high-frequency topic; 26 B fixed layout; tunnel rates always in frame so the D2 toggle needs no re-subscribe |
| `resync` | emitted on broadcast Lagged **and** outbound-queue-full; per-topic sequence numbers let the client detect gaps; debounced; re-pull REST snapshot + re-authorize |

The client API (proposed): `bus.subscribe(topics, machine, onEvent) → unsubscribe`; `bus.onState(cb)`. The manager handles lazy connect, grace-close, reconnect (cap 30s + jitter), visibility-pause, bfcache reopen and snapshot resync; pages only subscribe and render. Pure logic (frame codec, dispatch, reconnect state machine) lives in root modules tested by `src/*.test.ts` with a **fake WebSocket + injectable visibility seam** (the web gate is `node --test src/*.test.ts`, root-only, no DOM — no component harness).

<a id="api-traffic"></a>
## Traffic topic and the ECG (proposed)

- The ECG (`apps/web/src/components/TrafficEcg.tsx`) draws two left-scrolling traces: in (green) and out (amber), browser `wire` B/s by default; a toggle overlays the tunnel rates. Y auto-scales B/s→MB/s; current-value labels are **drawn on the canvas**.
- **Follows light AND dark themes**: colors read from CSS tokens (`getComputedStyle`, `theme.ts`), redrawn on `subscribeTheme`/system change, resize and devicePixelRatio. Scale/series/ring math is a pure root module (tested); rendering is live-checked.
- Scope selector: all-my-machines aggregate (default) or one machine. The account dimension stays in the tables, not the ECG (D2).
- On subscribe the server sends the 180-point ring (~3 min) so the chart is pre-filled. **Zero-tick semantics**: the server publishes on a nonzero delta plus a coarse heartbeat (~5s) while subscribed; the client fills gaps flat (idle-silent even with the ECG open).
- The account live page (`apps/web/src/pages/Usage.tsx`, route `/usage`, Q5 decided) hosts the ECG plus the account's own daily/monthly cards (pull `GET /api/v0/account/traffic`). **Four coordinated edits**: `Page` union (`Shell.tsx:17`), a non-admin NAV row (`Shell.tsx:107-114`), the route branch **and the second-factor lock list + TwoStepNotice title mapping** (`App.tsx:59-66`). Admins see two distinct rows: "My usage" (`/usage`) vs "Traffic (all accounts)" (`/traffic`).

<a id="api-admin"></a>
## Pull routes — admin cross-account and member own (proposed)

```typescript
type TrafficPeriod = 'today' | 'month' | 'all';
type TrafficQuery = { period?: TrafficPeriod; tzOffset?: number }; // minutes EAST of UTC; client sends -getTimezoneOffset()
type TrafficTrendPoint = { bucketStartMs: number; browserWireIn: number; browserWireOut: number; tunnelIn: number; tunnelOut: number };
type TrafficView = {
  rows: TrafficRow[];            // admin only; existing, unchanged
  byAccount: TrafficAccountRollup[];   // admin only
  byMachine: TrafficMachineRollup[];   // admin only
  summary?: { today: TrafficCounters; month: TrafficCounters; all: TrafficCounters };
  trend?: TrafficTrendPoint[];   // hourly last 24h or daily last 30d, zero-filled
};
```

```bash
curl -b "<session cookie>" "https://<hub>/api/v0/admin/traffic?period=month&tzOffset=480"   # admin_session
curl -b "<session cookie>" "https://<hub>/api/v0/account/traffic?period=month&tzOffset=480"  # locked_session, own only
```

- **Admin** `Traffic.tsx` pulls on load + Refresh + a slow auto-refresh (30s) that **pauses when hidden**; aggregate tables + daily/monthly cards + trend chart; never subscribes the bus.
- **Member** `Usage.tsx` pulls its own daily/monthly cards from `account/traffic`; `account_id` is bound from the session only — a member cannot pull another account's totals. Without PG: 503 (cards unavailable; disclosed).
- `tzOffset` is east-positive and range-validated; **exact for fixed whole-hour offsets** (owner +480); DST zones and non-whole-hour offsets (+5:30, +5:45) are approximate (≤ one boundary hour/day). Trend zero-fills missing hours (buckets exist only for hours with deltas). Hourly buckets are pruned at 90 days — no history beyond that.

<a id="api-consumers"></a>
## Presence and activity consumers (proposed)

- **`TunnelMachines.tsx`** subscribes `presence`: row merge synthesizes `enter` (a pure function of the machine id, `enter.rs:61-63`), carries `expiresAtMs/expired` from the snapshot, and resyncs on `presence.invalidate`.
- **`AddMachine.tsx`** subscribes `presence` for the pending join, **replacing the 2s `api.machines()` poll** (`AddMachine.tsx:93`); it matches the pending row by `joinId` (now in `machine.joined`).
- **`RecentActivity`** (`Activity.tsx:199-211`, on Security when `factorOn`, `Security.tsx:365`) is the `activity` consumer (Q6 decided): live prepend, **dedupe-by-id** against the paged `own_activity` snapshot (`usePagedActivity` merge), lag→REST resync. Push is **best-effort** (in-process `audit::record` hook, IP-masked, own-scoped minus admin-actor/subject-other); CLI-process records, the expiry sweep and renewal are not pushed but appear on the next resync.

<a id="api-state"></a>
## State management

| Connection state | UI | Follow-up |
| --- | --- | --- |
| `connecting` | subtle "live" indicator pending | no data shown as live until the snapshot arrives |
| `live` | ECG scrolls; presence updates | normal |
| `reconnecting` | "reconnecting" note; last data held | capped backoff (30s) + jitter; re-subscribe + resync on reopen |
| `paused-hidden` | nothing (tab hidden) | WS closed; zero bytes; reopen on visible/pageshow |
| `closed-auth` | redirect to login | 401/403 terminal; do NOT retry |

Deduplication: presence keyed by `machineId` (latest wins); activity keyed by record `id`; traffic latest-wins per `ts`. A `resync` replaces the snapshot wholesale rather than merging stale deltas. **bfcache/pageshow**: keep the existing handler (`Machines.tsx:43-53`) and reopen+resync the bus on restore.

<a id="api-errors"></a>
## Degradation behavior (important)

- **No PostgreSQL**: `accounts = None`, login answers 503, so the bus and admin/member traffic **refuse 503 `accounts_unavailable`** — there is no authenticated viewer. Counters/sampler may run in memory, but the live ECG requires PG-backed sign-in; the auth model is never weakened to satisfy a scenario.
- Session ends (expiry/logout/disable/factor-off): `kick_session` closes the bus immediately (≤5s sweep catches expiry); reconnect 401/403 is terminal → login.
- Grant revoked (1 of 2): the bus **stays open**; that machine's presence ends + `presence.invalidate`; the other machine's samples continue.
- Slow consumer: Lagged or outbound-full → `resync`; producers never block; other viewers unaffected; no permanent stale presence.
- Tab hidden / bfcache: WS closed (zero bytes); on visible/pageshow it reopens, re-subscribes and resyncs.
- A refused subscribe (forged account field, foreign machine id, foreign/missing Origin) keeps its code; the page never falls back to showing another account's data.

<a id="api-dev"></a>
## Dev workflow

`apps/web/vite.config.ts` proxies `'/api'` in string shorthand with no `ws: true`, and `origin_allowed` refuses the Vite origin unless `--public-origin` matches it. Add a **WS-enabled proxy entry** for `/api/v0/bus` and document the dev public-origin, else `pnpm dev` bus verification silently fails. The live Hub-origin path is unaffected.

<a id="api-checks"></a>
## Integration checklist

| Scenario | Expected |
| --- | --- |
| C1 No PostgreSQL | bus + traffic refuse 503; counters in memory; no crash |
| C2 Session ends | bus closes ≤5s; reconnect 401/403 terminal → login |
| C3 Grant revoked | bus stays open; machine drops from presence after resync |
| C4 Tab hidden / bfcache | zero bytes while hidden; resync on visible/pageshow |
| C5 Slow consumer | resync; producers unaffected; no permanent stale |
| C6 Forged account / foreign machine | refused with a code; no leak |
| C7 CSWSH | Origin refused on upgrade |
| C8 Machine offline | machine.offline rendered; rate → 0 |
| C9 Peer vanishes | pong deadline reclaims ≤~60s |
| C10 Reconnect storm | capped backoff + jitter; server responsive |
| C11 Activity push gap | not pushed; appears on next REST resync |
| Bandwidth | hidden = 0; visible no subscribers ≤ keepalive (~0.1 B/s); ECG open ≤ ~55 B/s; measured on rig raw socket + browser netlog |

All scenarios are NOT executed. Web tests cover pure root modules (bus codec/dispatch/reconnect with fake WebSocket; ECG math; presence reducer); canvas rendering and bandwidth are live-checked. Before real integration, replace the proposed contract with the settled one and record the environment, versions, commands, results and limitations.

## Integration prerequisites

- The bus WS handler, sampler, buckets, producers and pull routes implemented and rig-tested (T1–T7); rig helper extracted to a shared module; producer wiring in the lib so main.rs and the rig both call it.
- The member gate is **resolved**: `locked_session` (router.rs:551-567); the bus reuses it verbatim.
- Binary vs minimal-JSON encoding measured as a T2/T4 unit assertion (desk estimate ~4x; TLS per-record overhead shrinks the wire ratio).
- Open points Q4–Q6 **decided** (a/a/a): /usage ECG + admin /traffic pull; new /usage page + nav row; RecentActivity is the activity consumer.
- Five-agent review findings adjudicated against the source (design section 14) before implementation.
