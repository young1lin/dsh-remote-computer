# What the Retired Line Left Behind, Removed (2026-12-06)

The owner read the wire contract and found it still explaining a Room. The concept went on
2026-12-05 ([the record](hub-rooms-removed-2026-12-05.md)), but the contract, the architecture, the
feature list, three READMEs and the comments and tests of the Hub, the Rust gate, the gate library
and the plugin still told the story of what had been removed. His instruction, paraphrased from a
conversation in Chinese: change it, the Room concept is gone; look for other outdated concepts and
things not yet removed, and remove them.

## What Was Found and What It Is Now

| Leftover | Where | Now |
| --- | --- | --- |
| The Room told as history: "the Hub has no Rooms since 2026-12-05", "a `&room=` of an earlier link is ignored", "a `room` an earlier release wrote" | [the contract](../../protocol/page-tunnel-v0.md), [the architecture](../ARCHITECTURE.md), [the feature list](../FEATURES.md), the READMEs of the gate library and the plugin, two skill references, a web app comment, code comments and tests | Gone. Each place states what is: a hello names the fixed `Home` as `room` and the Hub reads the member only inside the signature; a gate ignores the other parameters of a link; a key of `machine.json` that neither writer owns is kept, unread |
| "The overlay stays an optional direct path"; "Status: proposed contract for the first release" | the contract | Gone. Browsers talk to the Hub only; the contract is the one release 0.1.0 speaks |
| `--room` on the Hub's command line had a refusal text of its own | `crates/hub/src/main.rs` | Gone. Where a command parses options (`account add|invite|admin|totp`, every `device` subcommand) it is a usage error like any unknown option (`account: --room is not an invitation's method: passkey or password`, `device: unknown argument "--room"`), exit 2 as before. The commands that take positionals only never read what follows them, as before |
| Leave removed a `room` key from `machine.json`; `updateMachine` took `room?: null` | `packages/dsh-plugin/src/host/state-files.ts` | Gone. A `room` that a build before the release wrote into `machine.json` stays there, read by nobody |
| The Rust gate's `identity.json` carried the command line's fields (`alias`, `client_kind: "cli"`, `hub_url`, `room`, `trusted_hosts`: pairing, leases, safety numbers) and minted `dev_cli_<16 hex>` ids; `create(alias, hub_url, room)` took three unused parameters; a `save` nobody called | `crates/drc-client-core/src/identity.rs` | The format [AGENTS.md](../../AGENTS.md) documents: `schema_version`, a `dsh-<12 hex>` device id derived from the seed, `sign_seed`, `dh_secret`, `created_at`. `create()` and `load_or_create()` take nothing. A key file of the earlier format loads with its key and its id and is never rewritten; a new unit test writes one |
| `drc-protocol` described itself as "the hello, roster, heartbeat and error frames of the gateway and its client core" | `crates/drc-protocol/Cargo.toml` | "The hello, welcome, heartbeat and error frames of the DSH Remote Computer page tunnel: one schema for the Hub, the Rust gate and its client core; the TypeScript gate signs the same statement" |

No frame changed and no version string moved: the contract's entry of 2026-12-06 under "Changes"
says so.

## Kept on Purpose

- **On the wire:** `hello.room` (required, signed), the roles `ctrl` and `both`, and the `peers`
  counts of `GET /healthz`. A deployed 0.1.0 gate sends them and a deployed 0.1.0 Hub requires
  them ([the decision of 2026-12-05](hub-rooms-removed-2026-12-05.md)). Dropping them is a protocol
  version with a coordinated upgrade of the Hub and every plugin, the step the contract's pinning
  section reserves for the signed welcome. Until then the documents name `room` as what it is: a
  frame member.
- **The handshake admits a `ctrl` or `both` hello** (`crates/hub/src/conn.rs`, unit-tested), and the
  tunnel socket then requires `host` (`crates/hub/tests/tunnel.rs`). A non-host hello gets a welcome
  and no tunnel: dead surface of the controller line, and it grants nothing.
- **The X25519 secret of the device key pair** (`dh_secret` in Rust, `dhSk` in the plugin's key
  file): the design keeps the pair ([gateway-final-2026-12-03.md](../designs/gateway-final-2026-12-03.md)),
  although nothing in this line uses it.
- **The login refuses the `client` kinds `plugin` and `cli`** (`crates/hub/tests/admission.rs`): a
  rule of this line, not a leftover.
- **The dated records** under `docs/implement/` and `docs/designs/` keep their Rooms and their command
  line. They are records of their day.

## Verified

- `node scripts/verify-all.mjs`, run `20261206-144831` (each gate's output under
  `.local/verify/20261206-144831/`): `docs`, `client-ts`, `gate`, `web`, `plugin` and `rust` PASS.
  Rust: 23 suites, 275 tests passed, none failed or ignored, and no Hub test printed `skipped`
  (the PostgreSQL-backed suites ran against the development database through `DRC_PG_URL`).
  TypeScript: the gate library 63, the plugin 94 and the web app 27 tests passed, with the typechecks
  and the web build.
- What the new and rewritten tests prove: a key file of the earlier Rust format loads with its key
  and its id and is left byte for byte; a new identity gets a `dsh-<12 hex>` id and a file of five
  members; `--room` on the Hub's command line is a usage error like any unknown option; the link's
  other parameters are ignored by both gates; a key of `machine.json` that neither writer owns
  survives the plugin's merge.
- A first run, `20261206-144642`, failed in the Rust gate on a bracket missing from one rewritten
  unit test of `crates/hub/src/main.rs`. The bracket was restored and the whole entry was run again.
- After the review's fixes, run `20261206-145819`: 6 of 6 gates PASS again, with the same counts.
- An independent reviewer read the diff (findings and dispositions below).

## Review

An independent reviewer read the diff (read-only, no test run): 13 findings, no blocker.

| # | Finding | Disposition |
| --- | --- | --- |
| 1 | "the the" left in the architecture's coverage paragraph by the rewrite | Adopted: the paragraph is re-wrapped |
| 2 | The architecture said the Rust gate keeps "the same kind of file" as the plugin. The two files are not interchangeable: the same id format and key material under other member names. The Rust reader requires `schema_version`, which the plugin's file lacks; the plugin's reader requires `deviceId` and sets a Rust file aside as `identity.json.invalid-<ts>` | Adopted: the sentence now says so, and that neither gate reads the other's file. The two never share a directory; readers that interoperate would be a change of their own |
| 3 | `drc-protocol` described itself as one schema for "both gates"; the TypeScript gate does not use the crate | Adopted |
| 4 | The identity's doc comment called the X25519 secret part of "the same key pair" (it is minted beside the seed) and said a stored id always derives from the seed (a stored id is kept as written) | Adopted |
| 5 | The record said `--room` is a usage error "like any unknown option". The commands that take positionals only (`account password`, `delete`, `disable`, `enable`, `sessions`, `revoke-session`, `machine revoke`) never read what follows them | Adopted: the record is precise. Those commands are as they were |
| 6 | A gate library test's title claimed "not sent" for a key of `machine.json`, proven only by the fixed `room`; a Rust comment joined two facts with a colon | Adopted: the title says "kept", a new assertion checks the key is in no hello, the comment uses a semicolon |
| 7 | The signer's unit test still used `dev_cli_x`, `cli` and `home` | Adopted: `dsh-0123456789ab`, `gate`, `Home` |
| 8 | "roster" in two places of `crates/hub/tests/admission.rs`, a 139-character line and a ragged module doc | Adopted: "peer table", re-wrapped |
| 9 | A comment in `conn.rs` said "a frame type of the retired relay" | Adopted: "a frame type this Hub does not handle" |
| 10 | A comment in `crates/gate/src/tunnel.rs` said "or an earlier Hub's broadcast" | Adopted: "or a text the gate does not act on" |
| 11 | A comment in `crates/hub/tests/tunnel.rs` said "the ticket-only code of the first release" | Adopted: "a code computed from the ticket alone" |
| 12 | The contract's dated entry of 2026-12-03 still says "the gate skips the Hub's room roster" | Rejected: an entry of the Changes log is a dated record and stays as written. The entry of 2026-12-06 now says so in its own words |
| 13 | A comment in `packages/drc-gate/src/gate.ts` kept the clause "; every hello names the fixed HELLO_ROOM", the remainder of a deleted sentence | Adopted: the clause is gone; the fact stands at the tunnel client's `HELLO_ROOM` |

The reviewer also checked and found correct: no path now accepts `--room` silently where options
are parsed; a key file of the earlier Rust format loads and is not rewritten; the new id matches
the plugin's `/^dsh-[0-9a-f]{12}$/`; the Hub reads `hello.room` only inside the signed statement;
both gates read only `ticket` from a link; every relative link resolves; no wire identifier moved.

## Not Verified

- The Rust gate binary was not run against a running Hub for this change: its tests use the
  in-process fake Hub and the fake DSH.
- The key file of the earlier Rust format was written by the new unit test, not by the retired
  command line.
- The production Hub and the installed plugin were not touched.
