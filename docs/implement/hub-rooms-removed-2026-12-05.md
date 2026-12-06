# The Hub Without Rooms, and the Findings of the Independent Review (2026-12-05)

An independent review of [the administrators change](hub-admin-2026-12-05.md) (commit `605e73f`) reported
five important findings and three minor ones, and among its checks it exercised a hello that named a Room other
than the default. The owner's answer, paraphrased in English from a conversation in Chinese: the Room concept was
meant to be gone, so remove it everywhere rather than test it, and fix the findings. The review's report is the
owner's local copy under `.local/verify/admin-2026-12-05/independent/`.

## Decisions

Each changes a settled part of the line, so each states its reason, benefit and cost.

### Rooms go

- **Reason.** An account reaches a machine through its access to that machine, and nothing else decides it
  (the owner's rule: access per account and per machine, no levels). A Room only keyed the allowlist, the pinned
  keys and the connection table, and picked the allowlist row a hello matched. Earlier the same day the join link
  stopped naming a Room, but the Hub still took one from the allowlist row and the gates still sent one; the
  review then tested Rooms as a feature.
- **Rules.**
  - A machine is its device id: one live allowlist row per id (migration 0016 revokes the older ones and adds the
    unique index `device_allowlist_live_machine`), one pinned key per id (at start-up the earliest pinned row of an
    id wins), one connection per id (a second hello of the id replaces the first).
  - Closed admission is `allowlist::resolve(device_id, key)`; open admission admits every hello. Neither reads the
    hello's `room`.
  - The Hub's command line: `account add <name>`; `device allow <deviceId> --key <base64url> [--label TEXT]
    [--by NAME]`, `device list`, `device revoke <deviceId>`. A `--room` is refused with
    `--room is gone: the Hub has no Rooms since 2026-12-05`. No output carries `roomId` or `room`.
  - The API: `whoami`, the administrator's account list, an account's own machines (`OwnMachine`) and the machine
    list carry no `roomId` or `room`. The relay's check that the account shares the machine's Room is gone: the
    access alone decides.
  - The Rust gate has no `--room`; both gates send the fixed `HELLO_ROOM` (`Home`; `crates/gate/src/tunnel.rs`,
    `packages/drc-gate/src/tunnel.ts`). The library has no `room` option and writes no `room` into
    `machine.json`; the plugin reads none, and its Leave removes the one an earlier release wrote. The web app's
    types lost `roomId` and `room`.
- **Benefit.** One meaning of access; a machine cannot be listed twice under one id; every lookup of a device
  takes one key.
- **Cost.**
  - A device id live in two Rooms keeps only its newest allowlist row, and a key pinned in two Rooms keeps the
    earliest. Whether the owner's database holds such ids was not checked.
  - A script that passes `--room` to `dsh-remote-hub` or `dsh-gate` now stops with a usage error.
  - Open admission (a development mode) no longer separates hellos by Room.
  - A gate of an earlier build that sends another `room` still joins: the Hub does not read it.

### The wire keeps `room`

- **Reason.** Wire identifiers stay unchanged (AGENTS.md); the member is inside the signed statement, the shared
  vectors sign it, and `crates/drc-protocol` refuses a hello without it (`room_required`).
- **Rule.** Both gates send `Home`; the Hub verifies the member inside the signature and reads it nowhere else.
  [The wire contract](../../protocol/page-tunnel-v0.md) says so.

### The database keeps the Room columns

- **Reason.** A live database holds the checksums of the applied migrations, so no migration is edited.
- **Rule.** Migration 0016 gives the `room` columns of `device_allowlist`, `device_keys`, `devices` and
  `machine_join_tickets` the default `''` and a comment that marks them unused, marks `room_memberships` unused,
  and makes the live allowlist row unique per device id. Deleting an account still deletes its
  `room_memberships` rows, which reference it. A later cleanup may drop all of them once no binary of before this
  change runs against the database.

## The Review's Findings

| Finding | Fix | Test |
| --- | --- | --- |
| 1, important. An account deletion decided which machines only it reached, and a grant to another account made right after that decision was deleted with them; a join could likewise leave an allowlist row behind | One transaction-scoped lock per machine, `pg_advisory_xact_lock(0x4452434d, hashtext(machine_id))` (`machine_grants::lock_machine`), taken by `grant_in`, by `machine_join::join` and by `Accounts::delete`, which locks every machine the account reaches in id order, then the account row, and decides again among the locked machines | `a_machine_granted_to_another_account_during_a_deletion_stays` (`crates/hub/tests/admin.rs`) |
| 2, important. A login that had read the old password hash could mint a session after a password change ended the account's sessions; the change and the revocation were two transactions | `accounts.credential_epoch` (migration 0017): a password set by the account, an administrator or the command line, a second factor reset and a disable move it in the transaction that ends the sessions; `mint_session` reads it again `FOR SHARE` and refuses as a wrong password (`credentials_changed` in the log) when it moved | `a_login_that_read_the_account_before_a_credential_change_gets_no_session` (`crates/hub/tests/accounts.rs`) |
| 3, important. Escape closed the proof dialog while a proof was on its way, and the proof's success still ran the action the person had cancelled | `apps/web/src/proof-guard.ts`: Escape and the mask wait for the answer, one proof at a time, and an answer after the dialog closed acts on nothing (`pages/ProveDialog.tsx`) | `apps/web/src/proof-guard.test.ts` |
| 4, important. `account delete`, `disable` and `revoke-session` on the command line left a running Hub's streams, machine cookies and tunnels open | `crates/hub/src/hub_events.rs`: a store with no Hub attached NOTIFYs the channel `hub_events` in its transaction; the Hub binary listens and ends the sessions and closes the removed machines' tunnels; the access a deletion ends on a shared machine goes through the grant channel | `the_command_line_s_session_revoke_and_account_delete_reach_the_running_hub` (`crates/hub/tests/tunnel.rs`) |
| 5, important. A hello with both a join ticket and an account session spent the ticket and registered the key before the session was refused | `crates/hub/src/tunnel/socket.rs` refuses a hello with `auth.session` (`unauthorized`, 1008) before it looks at the join ticket | `a_hello_with_an_account_session_is_refused_before_it_spends_its_join_ticket` (`crates/hub/tests/tunnel.rs`) |
| Minor. Live sessions of the removed plugin and command-line clients stayed valid on an upgraded database | Migration 0017 revokes them | Not tested on data that holds such rows |
| Minor. The session insert still writes the compatibility columns (`client_kind 'web'`, `device_id` and `fingerprint` null) | Pending: harmless, and a cleanup migration drops them with the columns | |
| Minor. On an IP origin the proof dialog still offers the passkey of an account that registered one on a domain, and the administrator's invitation API can spend a proof on an invitation that cannot register | Pending, unchanged by this work (the web hides the invitation on an IP origin) | |
| Minor (from the review's notes). A concurrent change can make the store answer `last_admin` after the single-use proof was spent | Pending: the person proves again | |

## Verified

Every run was alone on the machine; the outputs are under `.local/verify/rooms-2026-12-05/` (the `verify-all`
summaries under `.local/verify/20261205-052143/`, `20261205-052241/` and `20261205-052733/`).

| Check | Output | Result |
| --- | --- | --- |
| The Hub's tests on the scratch PostgreSQL database (never the owner's) | `test-hub-2.log` | lib 91, main 4, accounts 15, admin 5, admission 6, passkeys 4, tunnel 31 passed; none skipped (`test-hub-1.log` failed on a test's schema name, fixed) |
| Every Rust crate, the gate and the protocol crates included | `test-workspace-1.log` | `drc-client-core` 11; `drc-protocol` 9 and vectors 1; `dsh-gate` lib 14, main 1, binary 5, proxy 13, tunnel 16; `page-tunnel` 27, property 3, vectors 3; the Hub as above; none skipped |
| The Hub again after a disable moved the credential epoch | `test-hub-3.log` | the same counts, none skipped |
| The shared TypeScript, the TypeScript gate, the web app | `verify-ts-1.log` | client-ts typecheck passed; gate 62 of 62; web typecheck, 7 of 7 (the two new) and the build passed |
| The plugin: typecheck, 57 cases, the bundle | `verify-ts-1.log`, then `verify-plugin-2.log` | the first run failed on two assertions that still expected a Room in `machine.json`; after they were aligned, passed |
| The documents: links, English, skills | `verify-docs-1.log` | passed |

The decisive tests beside the five above: `an_allowlisted_key_joins_whatever_room_its_hello_names`
(`crates/hub/tests/admission.rs`), `account_add_takes_a_name_and_no_room` and
`device_commands_name_the_device_only` (`crates/hub/src/main.rs`),
`account_add_from_the_command_line_prints_the_invitation_and_no_room` (`crates/hub/tests/accounts.rs`), the Rust
gate's binary test that joins with a link carrying `&room=Elsewhere` and sends `HELLO_ROOM`, and the library's
test that a `room` an earlier release left in `machine.json` stays there and is not sent
(`packages/drc-gate/test/gate.test.ts`).

## Deployed (2026-12-05)

At the owner's request, commit `856b366` was deployed to the owner's Hub, the WSL user service
`dsh-remote-hub.service` on `http://localhost:50590`, the same way as
[the administrators change](hub-admin-2026-12-05.md) (outputs under `.local/verify/rooms-2026-12-05/`):

- Before: read-only counts on the deployment database (`precheck-1.log`): 15 migrations applied, 2 live
  allowlist rows, no machine id live in two rows, none pinned with two keys, every pinned key in one Room, and no
  live plugin or command-line session. So migrations 0016 and 0017 revoked nothing there.
- The deployment (`deploy-1.log`): a `pg_dump -Fc` of the database and a copy of the running binary under
  `~/.local/opt/dsh-remote-hub/backups/` with the stamp `20261205-133148`, the release build, the binary swapped
  and the service restarted. Rolling back is the old binary put back and the dump restored by the restore rule of
  [the service recipe](../../deploy/hub-service.md).
- After (`postcheck-1.log`): the service is active; the Hub listens on the channels `machine_grants` and
  `hub_events`; both joined machines were admitted and `tunnel ready` within a second of the restart; `/healthz`
  answers 200; the Hub serves the web build of this change (`index-CjMz2513.js`, `index-wbulNBt8.css`); 17
  migrations applied, all successful; 2 live allowlist rows; `account list` shows the first account an
  administrator.

## Not Verified

- The Hub binary's `hub_events` listener ends a session or closes a tunnel: the deployed Hub starts it (its log
  says `postgres listening channel=hub_events`), but no command-line change was made beside it; the test
  starts the listener itself.
- The proof dialog was not driven in a browser: the guard is tested, the component only typechecked and built.
- The plugin on the installed DSH and a real gate against a running Hub were not run for this change.
- Passkeys on a domain origin over https: not run (no domain name).
