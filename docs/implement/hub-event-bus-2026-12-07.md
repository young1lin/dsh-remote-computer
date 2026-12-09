# Hub Event Bus + Live Traffic — Implementation Record (2026-12-07)

Status: **implemented, gate-verified, merged into main (`3137922`) and DEPLOYED to the test server as Hub v0.1.7 (`fcc5baa`); NOT pushed to any git remote at the time of writing.** The design is [hub-event-bus-2026-12-07](../designs/hub-event-bus-2026-12-07.md) (v2, five-agent reviewed; section 14 = adjudication). This record states what was built, what was verified, the as-built wire deltas from the design proposal, and what was NOT covered.

Update (2026-12-09): the work is pushed on `main` (`8c9f326`; `v0.1.8` is at `15dc3e0`), and the test Hub runs 0.1.8. Everything else here is the 2026-12-07 snapshot.

## What changed

Rust Hub (T1–T7), all under `crates/hub`:
- **T1** `migrations/0005_traffic_buckets.sql` (additive hourly buckets, account FK cascade, un-FK'd machine_id mirroring 0004) + `traffic_store.rs`: `flush_deltas` writes the cumulative `traffic` row and the current-hour bucket in ONE explicit transaction; `aggregate` computes local today/month sums and the 24h hourly / 30d daily trend (zero-filled) under a tzOffset of minutes east of UTC; `prune_buckets` drops rows older than 90 days. `main.rs` flush calls the combined transactional flush.
- **T2** `traffic_sampler.rs`: a 1s task reads `Traffic::snapshot()` (never `drain_deltas`), diffs against its own previous snapshot into per-account and per-machine rates, keeps 180-point rings, evicts idle (TTL) / removed / over-cap state, and is spawned AFTER the cumulative seed (no seed spike). Binary sample = 26 bytes little-endian.
- **T3** `bus.rs`: one tokio broadcast channel per account (scoping by construction), subscription registry keyed (topic, machine-filter), per-topic sequence numbers, byte-budgeted send queue, and the budgets (broadcast 256, send queue 64 KiB, uplink 4 KiB, ≤3 topics, subscribe 10/s, per-account 8 / global 64 connections, resync debounce 1s). The uplink parser whitelists fields per op (a forged `accountId` is rejected).
- **T4** `bus_ws.rs` + `router.rs` `GET /api/v0/bus`: Origin present-AND-equal then `locked_session` verbatim; register receiver → snapshot.begin/end → buffered deltas; resync on broadcast Lagged AND outbound-queue-full; WS PING 20s + 2-missed-pong deadline; `kick_session` + a shared ≤5s expiry sweep re-resolving the full LiveSession close the connection; a grant revoke filters one machine (bus stays open).
- **T5** presence producer in `tunnel/registry.rs` (+ machine_grants tap): online/offline/joined/confirmed/rejected/removed/left + presence.invalidate; audience = exactly `GET /machines` scope (non-revoked grants incl. expired + own pending joins), captured BEFORE removal/revoke.
- **T6** activity producer: `audit::record` bus hook with the `list_own` predicate MINUS actor-self/subject-other records, the same per-recipient IP masking, and a field whitelist; best-effort (CLI/expiry-sweep/renewal reach the client via REST resync, not push).
- **T7** `router.rs`: `GET /api/v0/admin/traffic` extended backward-compatibly (period/tzOffset/summary/trend beside the existing rows/rollups); new `GET /api/v0/account/traffic` behind `locked_session` with account_id bound from the session only.

Web app (T8–T11), all under `apps/web`:
- **T8** `bus.ts` + `bus-frame.ts` + `bus-reconnect.ts`: per-page-load lazily-connected singleton, grace-close, visibility/bfcache pause+reopen, capped backoff (1s→30s ±25% jitter), terminal 401/403 (detected by a REST whoami re-auth probe, since the browser WS cannot read the upgrade status), binary+text codec, seq-gap self-resync; injectable seams tested with a fake socket. `vite.config.ts` WS proxy (`ws:true`).
- **T9** `ecg.ts` + `components/TrafficEcg.tsx` + `pages/Usage.tsx` + `components/TrendChart.tsx` + `traffic.ts`: canvas ECG (wire in green / out amber, tunnel overlay + machine selector client-side, colors from CSS tokens, redraw on theme/resize/DPR, no inline style), `/usage` page with own daily/monthly cards; the four coordinated edits (Page union + NAV row in Shell, route + lock list + TwoStepNotice in App); usage+bus i18n both locales.
- **T10** `presence.ts` + `TunnelMachines.tsx` + `AddMachine.tsx`: pure presence reducer (snapshot replace, merge-by-id, enter synthesis, invalidate→resync); the Add page 2s poll REMOVED, pending join matched by joinId.
- **T11** `Traffic.tsx` (period selector + cards + zero-filled trend; 10s poll replaced by on-load + Refresh + 30s hidden-paused refresh; never subscribes the bus) + `Activity.tsx` RecentActivity live prepend via `activity-merge.ts` (dedupe-by-id) + `components/SumCard.tsx`; traffic i18n extended.
- **Review fix** (`49a3759`): unsubscribe a still-pending key too (a quick subscribe/unsubscribe must not orphan the server subscription).

## As-built wire deltas from the design proposal

The implementation settled concrete forms (owner decisions D1–D8, Q4–Q6 unchanged); the design `4 now carries an as-built note:
- Uplink uses `{"t":"subscribe"|"unsubscribe"|"ping"}` (the design proposed `op`).
- The presence snapshot streams `{"t":"machine.row","row":…}` per machine (the design said "current machines list").
- Trend points use `tsMs` (the design proposed `bucketStartMs`).
- `machine.joined` carries no `pending` field; the client infers it from the snapshot row.
- There is no separate `live` frame; liveness is the subscribe ack + snapshot.
- The activity envelope omits account ids/names (rendered as "an account" until the richer REST snapshot record wins the dedupe).

## What was verified (actually run)

- **Rust crate suite** (lead re-run, an isolated scratch database on a scratch PG container, a warm cargo target dir, `cargo test -p dsh-remote-hub -j 4`): **252 passed / 0 failed / 1 pre-existing ignored** — lib 141, main 4, accounts 15, admin 7, admission 6, passkeys 7, **traffic_buckets 7 (PG, ran not skipped)**, tunnel 65 (includes the bus auth/CSWSH/filter/expiry/grant-revoke/lag-resync rig tests). The shared main-worktree database `drc` was NOT touched (0005 applied only to the scratch database), so main-tree migration checksums are intact.
- **Web gate** (lead re-run at HEAD `49a3759`, `apps/web`): `pnpm typecheck` exit 0; `pnpm test` (`node --test src/*.test.ts`, root-only, no DOM) **76 pass / 0 fail** (31 pre-existing + 45 new); `pnpm build` exit 0 (144 modules, dist 411 kB JS / 69 kB CSS); `node scripts/check-english.mjs` 0 CJK violations. `pnpm install --frozen-lockfile` succeeded first.
- **Full `verify-all`** (lead run, `DRC_WSL_DISTRO=Ubuntu`, `DRC_CARGO_TARGET_DIR` set to a warm cargo target dir, `DRC_PG_URL` pointing at a loopback scratch database (no credential)): **6 gates passed / 0 failed / 0 skipped** in 1m25s — docs 0.9s, client-ts 0.7s, gate 18.2s, web 4.5s, plugin 3.9s, rust 56.3s. Log: `.local/verify/20261207-171943/` (summary.md). The four TypeScript projects were `pnpm install --frozen-lockfile`-ed in the worktree first.

## What was NOT covered (live checks, deferred)

Canvas rendering / theme appearance, real bandwidth and idle-silence measurement, bfcache and visibility behavior in a real browser, the Vite WS proxy against a running Hub (`--public-origin`), and any end-to-end Hub+gate integration. The gates are pure-logic + typecheck + build + PG rig only. The design's bandwidth thresholds (hidden 0; visible-no-subscriber ≤ keepalive; ECG-open ≤ ~55 B/s) and the C1–C11 scenarios remain to be exercised live before any deployment.

## Limitations (carried from the design)

No history beyond 90 days (hourly only; daily tier dropped). Half-hour/DST tz offsets approximate (owner +480 exact). A crash loses ≤5s of deltas. Without `DRC_PG_URL` the bus and traffic routes refuse 503 (auth needs PG). Activity push is best-effort. The deployed nginx bus proxy config is outside this checkout (confirm at deploy).

## Commits (branch hub-event-bus, base main 0452679)

docs `89797ae` · T1 `5ac25d6` · T3 `dbd9500` · T2 `d4c011a` · T4 `106ffcf` (+cleanup `01bd4f6`) · T5 `1e36667` · T6 `9d1bfb2` · T7 `ab2963a` · T8 `96a8440` · T9 `69fc2e5` · T10 `bfdf933` · T11 `1924cb0` · review fix `49a3759`. Nothing pushed; the main worktree untouched.

## Review adjudication

The five-agent design review (security/protocol/frontend/persistence/verification) is adjudicated in the design section 14; no settled decision was reversed. The implementation review fix (pending-key unsubscribe) is `49a3759`.
