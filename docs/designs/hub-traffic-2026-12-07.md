# Hub Traffic Accounting (2026-12-07)

Status: implemented (2026-12-07); the record is [hub-traffic-2026-12-07](../implement/hub-traffic-2026-12-07.md). The migration shipped as `0004_traffic.sql` (the machine-name feature took `0003`).

## The request

The owner asked for a traffic monitor: which account, which machine, how much inbound and
outbound traffic. It does not exist today — the Hub's `Outbound.queued_bytes` is a queue
budget (backpressure) and `SendCredit` is flow control; neither accumulates per-account or
per-machine totals.

## Owner decisions (2026-12-07)

- **Durable + admin page**: a PostgreSQL table survives restarts; an admin-only API and a
  page in the existing `/admin` web app show account×machine rows with rollups.
- **Both hops**: count the browser↔Hub hop AND the gate↔Hub tunnel hop, separately.

## Design

### What is counted (per account × machine)

| Counter | Meaning | Where |
| --- | --- | --- |
| browser_wire_in / out | raw socket bytes on the browser WebSocket (compressed; the phone's real traffic) | `ws.rs` reader/writer byte totals |
| browser_orig_in / out | uncompressed message payload bytes (logical content; shows the compression saving) | `ws_bridge` message payloads |
| tunnel_in / out | page-tunnel `data`/`data-more` payload bytes of the stream (gate→Hub / Hub→gate) | registry `inbound` / `send_data` |

Tunnel frame overhead (headers, credit, ping/pong) is shared per machine and not attributed
to an account; the tunnel counters count stream payload bytes. Wire bytes include WebSocket
framing; original bytes are the message payloads.

### Counting and aggregation

- A `Traffic` registry (in `crates/hub/src/traffic.rs`) holds `Arc<Counters>` (six `AtomicU64`)
  per `(account_id, machine_id)`. Each stream looks up its entry at open and holds the Arc;
  the hot path only does atomic adds (no lock, no allocation per frame).
- The browser codec (`WsReader`/`WsWriter`) takes the wire-byte atomics and adds what it
  reads/writes; the bridge adds original message bytes; the registry adds tunnel payload
  bytes. The codec stays generic (it is handed atomics, it does not know accounts).

### Persistence

- Migration `0004_traffic.sql`: table `traffic(account_id BIGINT, machine_id TEXT,
  browser_wire_in/out BIGINT, browser_orig_in/out BIGINT, tunnel_in/out BIGINT,
  updated_at_ms BIGINT, PRIMARY KEY(account_id, machine_id))`. Additive; existing migrations
  untouched (the schema rule).
- A background flush task drains counter deltas every few seconds and on stream end into
  `INSERT ... ON CONFLICT DO UPDATE SET col = col + EXCLUDED.col` (batched, not per frame).
- On Hub start the registry is seeded from the table so cumulative totals continue across
  restarts. Without `DRC_PG_URL` the counters stay in memory (the Hub's existing degradation).

### Exposure

- `GET /api/v0/admin/traffic` (adminOnly, like the other admin routes): rows joined with
  account and machine names, plus per-account and per-machine rollups.
- A `/admin/traffic` page in `apps/web`: a table (account, machine, browser in/out wire,
  original in/out, tunnel in/out, total, last activity) with the rollups; human-readable
  byte units.

## Tasks (by dependency)

1. `traffic.rs` registry + counters; wire them into the codec, bridge and registry; unit tests.
2. Migration `0003` + store traffic methods + flush task + seed on start; PG tests.
3. Admin API `GET /api/v0/admin/traffic`; tests.
4. Web app `/admin/traffic` page + nav; tests.
5. verify-all gates, review, record, commit.

## Verification plan

- Unit: counters add correctly; deltas drain; codec wire totals match bytes on the socket.
- Rig: a relayed exchange increments the right account×machine counters (browser wire +
  original + tunnel); the flush persists and a reload seeds them.
- API/web: admin-only access; rows and rollups correct; a non-admin is refused.
- Live: open a session through a running Hub, watch the counters rise.