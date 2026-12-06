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

## Deployed

At the owner's request the release build of `25e15da` (`v0.1.0`) replaced the Hub on the WSL user service
(`http://localhost:50590`), and the deployment database behind `127.0.0.1:5433` was dropped and created empty,
under its name and owner again, so the service's configuration kept working. Outputs are under
`.local/deploy-2026-12-06-release/`.

- `build.log`: `cargo build --release -p dsh-remote-hub` through WSL from `25e15da`, with the web build of the
  verification run embedded (`index-COTCxZ-z.js`). A first attempt failed before compiling: the Windows
  `~/.cargo/config.toml` names `sccache.exe` as the rustc wrapper and is a parent of the repository under
  `/mnt/c`, so the wrapper is disabled the way `scripts/verify-all.mjs` disables it.
- `deploy-1.log`: the service stopped, then a copy of the running binary and a `pg_dump -Fc` of the old database
  under the backups directory of the install, stamp `20261206-112046` (emptied afterwards, see below). The old
  database held 18 applied migrations, 2 accounts, 3 allowlisted devices and 9 audit events.
- `deploy-2.log`: `DROP DATABASE` and `CREATE DATABASE` as the cluster's superuser.
- `deploy-3.log` and `postcheck.log`: the binary swapped (SHA-256 prefix `dfda7929ac08e29f`), the service active
  with no restart; `_sqlx_migrations` holds version 1 (`init`, success) and the ten tables exist, empty;
  `/healthz` answers 200 with PostgreSQL enabled and `auditWritesFailed` 0; `/` serves the app and
  `/api/v0/whoami` answers 401 without a session; the three machines that were online returned within a second
  and were refused with `unauthorized`, `admission refused`, the explicit answer of an empty allowlist, and had
  not returned again in the three minutes after.
- `wipe-databases.log` and `wipe-and-account.log`: at the owner's request nothing of the old data is kept. The
  backups directory of the install is emptied (15 files: the dumps and the binary copies of earlier deployments),
  and the two databases of earlier builds on the cluster (14 and 10 applied migrations) are dropped and created
  empty under their owners. The first account, `liam`, is created by `account add` (the administrator), then given
  the password the owner chose through `account password` on stdin (`set-password.log`); neither the password nor
  its one-time passkey link is recorded here.
- Exercised once on the deployed Hub (`verify-password.log`): the password sign-in on `/api/v0/login` answered
  200, `/api/v0/whoami` named the administrator, and the probe's session was logged out (204) and is revoked.
  Not exercised: the join of a machine; until one joins, the Hub admits no machine.
