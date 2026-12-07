# Hub Traffic Accounting (2026-12-07)

Status: implemented, verified locally, and deployed to the test Hub as v0.1.5; the design is [hub-traffic-2026-12-07](../designs/hub-traffic-2026-12-07.md).

## What changed

- `crates/hub/src/traffic.rs`: the per-account x machine registry. Six relaxed `AtomicU64` counters
  per pair (browser wire in/out, browser original in/out, tunnel in/out); a stream holds the `Arc`
  for its lifetime and adds without a lock. `drain_deltas` returns the bytes since the last flush;
  `seed` continues stored totals without reflushing them; `restore_deltas` puts a failed flush back.
- The hot path wiring (T1): `tunnel/ws.rs` `WsReader`/`WsWriter` add the wire bytes they read/write;
  `tunnel/relay.rs` `ws_bridge` adds the original message bytes both ways and `send_data`/`pump_body`
  add the tunnel payload bytes out; `tunnel/registry.rs` `inbound` adds the tunnel payload bytes in
  and `open_stream` hands each stream its pair's counters.
- `crates/hub/src/traffic_store.rs` + `migrations/0004_traffic.sql`: the durable totals. One batched
  `INSERT ... ON CONFLICT DO UPDATE SET col = col + EXCLUDED.col` adds a flush's deltas; `load_all`
  reads every row to seed on start. The table references `accounts(id) ON DELETE CASCADE`. (The
  design named `0003`; the machine-name feature took `0003` first, so this is `0004` — additive, the
  schema rule.)
- `crates/hub/src/main.rs`: on start (with PostgreSQL) the registry seeds from the table, then a
  background task flushes deltas every five seconds; a failed flush restores its deltas for retry.
- `crates/hub/src/router.rs`: `GET /api/v0/admin/traffic` (the shared `admin_session` gate) returns
  the rows joined with account and machine names, plus per-account and per-machine rollups. `total`
  is the wire bytes of both hops (browser wire in/out + tunnel in/out).
- `apps/web`: `pages/Traffic.tsx` (the administrator Traffic page, reloads every ten seconds and on
  Refresh), the sidebar row and `/traffic` route, the `traffic` locale area (en + zh), and a numeric
  table style on the settings-card tokens.

## What was verified

- `traffic.rs` unit tests (2): counters accumulate per pair, deltas drain, seeding continues without
  reflushing.
- `traffic_counters_record_a_relayed_exchange` (rig, real PostgreSQL): a relayed WebSocket exchange
  raises all six counters of the right account x machine (browser wire and original both ways, tunnel
  both ways).
- `traffic_totals_persist_and_seed_across_a_reload` (PostgreSQL): a flush adds to the stored totals, a
  second flush adds again, `load_all` seeds a fresh registry that continues the totals and does not
  reflush the seed.
- `admin_traffic_reports_rows_and_rollups` (PostgreSQL): the admin API returns the row and both rollups
  with the wire total; a request without a session is refused. The member refusal (403 admin_required)
  is the shared `admin_session` gate, covered by the accounts tests.
- The web app typechecks and builds (`pnpm --dir apps/web run build`, 129 modules).
- The full `dsh-remote-hub` suite (PostgreSQL-backed): 116 lib tests and 85 integration tests, 0
  failed. The TypeScript gates: client-ts typecheck, gate 68 tests, plugin check, web 30 tests and
  build — all green; the docs gate 433 links / 0 broken / 0 CJK.

## Limitations

- The flush is periodic (five seconds): a crash loses up to that much of the in-memory deltas; the
  database lags the live counters by one flush.
- Without `DRC_PG_URL` the counters stay in memory (the Hub's existing degradation); the admin API
  still reads them, but they do not survive a restart.
- Tunnel frame overhead (headers, credit, ping/pong) is shared per machine and not attributed to an
  account; the tunnel counters count stream payload bytes.
- The admin API reads every account name and machine name per call (small tables); the persisted
  machine-name lookup is exact-match (canonical lowercase device ids).