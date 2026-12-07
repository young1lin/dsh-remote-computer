# Machine names persist on the Hub, and the plugin page owns the rename (2026-12-07)

Released as plugin 0.1.4 (npm) and Hub 0.1.4 (binary deployed to the owner's test server).
Design: [hub-machine-name-2026-12-07](../designs/hub-machine-name-2026-12-07.md).

## What changed

Two defects, one feature:

1. The plugin page could not rename a machine whose profile config set `machineName`: the name
   field was disabled (`nameLocked`) and `effectiveName` let the configured name override the
   saved runtime name in `machine.json`. Now `machine.json.name` is the source of truth
   (`effectiveName = machine.json.name || machineName || hostname()`), the config is only a
   default, and the name field is always editable. A rename writes `machine.json` and
   re-announces through the gate's `machine` frame (the existing `POST /name` -> `reconfigure`
   path); the unused `machine.name_locked` words were removed from both dictionaries.
2. The Hub kept machine names in memory only, so a Hub restart or an offline machine fell back
   to the raw machine id in `GET /api/v0/machines`. A new `machines` table (migration
   `0003_machines.sql`, one row per `machine_id`) holds the name; the register upserts the
   announced name (`machine_names::remember_name`, best-effort: a store failure logs and never
   blocks the tunnel), and `machines()` reads the persisted name when the in-memory registry
   does not hold the machine (`machine_names::names`).

Sync is plugin -> Hub: the local name is authoritative, the Hub mirrors it on each register.
There is no Hub-side rename. The wire is unchanged; an old gate or plugin still works.

## Verification

- `cargo test -p dsh-remote-hub` against the scratch PostgreSQL: all suites pass, including the
  new `a_machine_name_persists_past_the_hubs_memory` (register persists the name; after
  `forget_machine` empties the registry, `GET /api/v0/machines` still shows the persisted name,
  online=false).
- A live test of the compiled release binary (`dsh-remote-hub 0.1.4`) in WSL against the same
  PostgreSQL with a real WebSocket gate: register a name -> the `machines` row holds it;
  restart the binary (fresh memory) -> the row still holds it; re-register a new name -> the
  row updates. `/healthz` reports version 0.1.4.
- `pnpm check` in `packages/dsh-plugin`: 94 tests pass, including the rename re-announce and the
  flipped name precedence; the docs gate passes.

## Release and deploy

- The plugin npm publish is decoupled from the Hub: `publish.yml` triggers on `plugin-v*` tags
  only; a plain `v*` tag marks a Hub release without republishing plugin bytes.
- npm `@young1lin/dsh-remote-computer@0.1.4` (tag `plugin-v0.1.4`, Trusted Publishing,
  provenance); Hub binary 0.1.4 (tag `v0.1.4`) built in WSL and deployed to the owner's test
  server (recipe and rollback in the swiss notes, topic dsh-remote-hub). The local web-profile
  plugin was updated to 0.1.4; the DSH Host restart that loads it is the owner's.

## Not covered

- The traffic monitor (per account x machine bytes) is a separate, stashed change.
- `machines()` loads every persisted name per call (the table is one row per machine ever seen;
  small for a personal Hub). The persisted-name lookup is by exact machine id (canonical
  lowercase device ids), while the in-memory lookup stays case-insensitive.