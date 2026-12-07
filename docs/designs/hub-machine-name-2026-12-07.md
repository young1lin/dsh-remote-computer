# Machine name: local rename works, and the Hub keeps it (2026-12-07)

## Problem

Two defects, one feature:

1. **The page cannot rename a machine.** The profile config sets `machineName` (here
   `yyl-windows`). The plugin page disables the name field whenever `machineName` is
   non-empty (`nameLocked`), and `effectiveName` returns `machineName || machine.json.name
   || hostname()`, so the configured name overrides the saved runtime name. A rename written
   to `machine.json` never shows and the field is locked.
2. **The Hub keeps machine names in memory only.** `Tunnels.machines()` reads the in-memory
   registry; after a Hub restart, or for an offline machine, `machines()` falls back to the
   raw `machine_id`. The name a gate announced is lost on every Hub reload.

## Decision

- The machine name is owned by the machine and edited on the plugin page. `machine.json.name`
  is the source of truth; `config.machineName` becomes a default used only when no runtime name
  is saved. The page name field is always editable (the config no longer locks it).
- A rename already re-announces: `POST /name` writes `machine.json`, `reconfigure()` restarts
  the gate, and the `machine` frame carries the new name. No wire change.
- The Hub persists the name in a `machines` table keyed by `machine_id` (a device id is one
  machine, shared by every account granted on it). On register the Hub upserts the announced
  name (best-effort: a store failure never blocks the tunnel). `machines()` reads the persisted
  name for a machine the in-memory registry does not hold, so the name survives a Hub restart
  and shows for offline machines.
- Sync direction is plugin -> Hub: the local name is authoritative and the Hub mirrors it on
  each register. There is no Hub-side rename in this change.

## Changes

- `crates/hub/migrations/0003_machines.sql`: `machines(machine_id PK, name, first_seen_at_ms,
  last_seen_at_ms)`.
- `crates/hub/src/machine_grants.rs`: `remember_name` (upsert) and `names` (load all).
- `crates/hub/src/tunnel/socket.rs`: upsert the name on register (warn on store failure).
- `crates/hub/src/tunnel/relay.rs`: `machines()` merges persisted names (and last-seen for
  offline machines).
- `packages/dsh-plugin/src/host/gate-service.ts`: `effectiveName` prefers the saved runtime name.
- `packages/dsh-plugin/src/client/gate-page.tsx`: the name field is always editable.

## Verification

- Rust: `remember_name` upsert + `names` round-trip against the scratch PostgreSQL; a register
  persists the name; `machines()` shows the persisted name with an empty in-memory registry.
- Plugin: `effectiveName` prefers `machine.json` over config; the page rename is not locked.
- `node scripts/verify-all.mjs` (rust + plugin gates).

## Release

Bundled with the plugin-npm decoupling (`plugin-v*` tags) as 0.1.4: Hub binary deployed to the
swiss `test` server, plugin published to npm, local web-profile plugin updated.

## Not covered

- The traffic monitor (stashed) is a separate change, not in this release.
- No Hub-side rename UI; the rename lives on the plugin page.