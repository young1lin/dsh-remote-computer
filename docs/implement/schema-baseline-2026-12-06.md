# The schema as one baseline migration (record, 2026-12-06)

Owner decision of 2026-12-06, as the repository became the first version: `crates/hub/migrations/` holds one
file, `0001_init.sql`, with every table the Hub reads or writes and nothing else. Until then 18 migrations had
accumulated between 2026-12-02 and 2026-12-06, among them tables and columns the Hub had stopped using on
2026-12-05 (the Rooms, the account devices and the token sessions) and kept only because a live database holds
the checksums of the files it applied. A first version has no such past to stay compatible with.

## What the baseline holds

`accounts`, `account_sessions`, `passkeys`, `account_invitations`, `device_allowlist`, `machine_grants`,
`machine_join_tickets`, `devices`, `device_keys` and `audit_events`, with the columns, constraints and indexes
the Hub's SQL names (every `INSERT`, `UPDATE` and `SELECT` of `crates/hub/src`). Their definitions are the final
state of the 18 files, so the rows a Hub writes are the same as before; only what nothing reads or writes left.

## What left with the 17 files

- Tables nothing reads or writes: `pairings`, `grants`, `mailboxes`, `receipts` and `ops` (the line before the
  gateway), `account_devices` and `room_memberships`.
- Columns nothing reads or writes: `room` on `devices`, `device_keys`, `device_allowlist` and
  `machine_join_tickets` (the Hub has no Rooms); `device_id`, `client_kind` and `fingerprint` on
  `account_sessions`; `level` on `machine_grants` and `machine_join_tickets` (there are no permission levels);
  `public_key` and `revoked_at` on `devices`.
- The data steps: the administrator backfill (0015), the revocation of duplicate live allowlist rows (0016) and
  the end of the plugin and command line sessions (0017). A first version has no rows to step.

## Code that followed the columns

- `store.rs`: `device_keys` is keyed by `device_id` alone (one pinned key per device id), read without the
  `DISTINCT ON` the `(room, device_id)` key needed, and written by a plain `ON CONFLICT (device_id) DO NOTHING`.
- `sessions.rs`: the session row is written without the three unused columns.
- `accounts.rs`: an account deletion no longer deletes `room_memberships` rows.
- Two tests that read a dropped object (`client_kind`, `room_memberships`) lost that assertion; everything else
  they check is unchanged.

## Cost: a database of before this change

A Hub database that applied the 18 migrations cannot start the binary of this version: sqlx refuses a migration
whose checksum changed and reports the versions that are missing. The Hub on the owner's WSL machine
(`127.0.0.1:5433/drc`) is such a database. The way is a new one: create it, start the Hub (it applies the
baseline), `account add` the accounts again, and let every machine join again with a new link (the allowlist row
and the access are written by that join). Editing `_sqlx_migrations` by hand is not supported.

## Evidence

- `node scripts/verify-all.mjs` on the tree of this record, every gate, cargo through WSL (`.local/verify/20261206-110346/`,
  58 s): docs, client-ts, gate, web and plugin PASS; rust PASS with 269 tests and 0 failed (`06-rust.log`), none
  skipped. The Hub's PostgreSQL-backed suites (accounts 15, admin 6, admission 6, passkeys 4, tunnel 33) ran
  against a fresh database of the 2026-12-03 scratch cluster (`postgresql://sim@<scratch-pg>/first_version`),
  never the Hub's; after the run it held the ten tables and one applied migration (version 1, success).
- Not run: this binary against the Hub's existing database (it would be refused, as said above), and nothing on
  a deployed Hub.
