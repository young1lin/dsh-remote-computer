# Authenticator secrets sealed at rest, and an account that removes its own passkey (2026-12-06)

## The owner's question and decision

The owner asked (in Chinese, here in summary): *"If I can get at the database, can I sign in with
somebody else's TOTP? If so, change it: each person may use only their own account; the TOTP is
known to its owner alone unless an administrator resets it; and one person may have several devices,
so several passkeys."*

The answer, from the code of that day:

- `accounts.totp_secret` held every account's authenticator secret as **clear base32**. Whoever held
  the database (a dump, a backup, a read-only copy) could compute every account's current code.
  That alone did not open an account: a sign-in still needed the password (an Argon2id hash in the
  same table, guessable offline like any password hash) or a passkey (a public key only). But
  against whoever held the database the second factor was no second factor.
- `dsh-remote-hub account totp <name>` **printed any account's secret** (and created one when there
  was none), and `--code <n>` verified a code from the command line: anyone who could run a command
  as the Hub's user read any secret.
- Sessions, invitations and join tickets were stored hashed already. Several passkeys per account
  were supported, but none could be removed (the store's delete was reached by a test only).
- An administrator could reset a second factor without seeing it, and could overwrite a password.

The owner authorized the change ("then change it"). This record is what changed, why it is shaped this way,
and what was verified.

## What changed

**Sealed at rest** ([`crates/hub/src/sealed.rs`](../../crates/hub/src/sealed.rs), `accounts.rs`, `main.rs`):

- An authenticator secret is sealed with **AES-256-GCM** (the `aes-gcm` crate, 0.11, already in the
  lock as a transitive dependency) under a **256-bit key**, with a fresh random 96-bit nonce at every
  sealing. The account's row id is the additional data, so a sealed value opens in its own row only.
- The stored form is text: `v1.` then the base64url of the nonce and of the ciphertext with its tag.
  It goes into the same column `accounts.totp_secret`: **no migration, no wire change**.
- The key lives **outside the database**: 32 bytes as base64 in the file `DRC_SECRETS_KEY_FILE`
  names (the environment or `.env`). The Hub creates the file when it does not exist (mode 0600 on
  unix) and never rewrites an existing one.
- With PostgreSQL and no key file named, the Hub **refuses to start**, on the command line as on
  the service. With another key, `open` fails: every check of a code (the sign-in with the right password
  and the right code, a proof, the set-up's first code) is refused, 500 `internal`; **nothing falls back
  to clear**. A secret is opened only where a code is checked, so the state of a factor (the
  Security page, `account totp <name>`) stays readable under a key that opens nothing, which is when
  an administrator needs to see it, to reset it.
- What an earlier Hub left in clear is sealed once at start (`seal_clear_totp`), each row by a
  compare-and-swap on its old value; the start-up log line says how many, and never a value. The
  start also counts the sealed rows this key does not open (`survey`) and warns of them:
  `authenticator secrets sealed at rest key=DRC_SECRETS_KEY_FILE in_clear_sealed=N sealed_rows=K unopenable=M`.
- The owner sees the secret **once**, at the set-up (`POST /api/v0/totp/setup`), as before.

**The command line** ([`crates/hub/src/main.rs`](../../crates/hub/src/main.rs)): `account totp <name>`
prints `{ account, enabled, pending }` and nothing of the secret; `account totp <name> --clear`
forgets the secret and turns two-step sign-in off (what an administrator's reset does on the web),
and writes the `totp.disabled` audit record when the factor was on. `--code` is gone: the command
line no longer verifies a code. Every `account` subcommand loads the key file, so a command and
the running Hub always seal under one key.

**Removing a passkey** ([`crates/hub/src/router.rs`](../../crates/hub/src/router.rs),
`accounts.rs`, `passkeys.rs`): `DELETE /api/v0/passkeys/{id}`, for the signed-in account's own
passkey, after a **single-use proof** (403 `proof_required` until one, the Origin and the CSRF header
checked like every mutating route). 404 `not_found` for a passkey of another account (the same
answer as an unknown id: nothing tells whose passkey an id is). **409 `passkey_last`** while it is
the last way to sign in: no other passkey, and not the password with two-step sign-in on. The
account's row is locked for the decision, so two removals at once judge the same list. A
`passkey.removed` audit record names the passkey. The last way to sign in is kept by the Hub, not
by the page.

**The web app** ([`apps/web/src/pages/Security.tsx`](../../apps/web/src/pages/Security.tsx),
`api.ts`): each passkey row has a **Remove** button; it asks for the proof through the same
`ProveDialog` as the other actions, then sends the DELETE, and the Hub's `passkey_last` has words in
both dictionaries. The client's request helper sends the CSRF header on DELETE as on POST, and
`apps/web/src/api.test.ts` asserts the requests it makes.

**Documents**: [the architecture](../ARCHITECTURE.md) (the route table, the rules, section 10 and
the configuration table), [the feature list](../FEATURES.md), both READMEs (the variable and the
command), [the service recipe](../../deploy/hub-service.md) (the environment file, the first
account, backups), [the web app's README](../../apps/web/README.md) and [AGENTS.md](../../AGENTS.md)
(a product constraint, the secrets rule, the cryptography rule, the reading order).

## Why it is shaped this way

Each of these is a technical default the owner can veto.

1. **AES-256-GCM with a random nonce per sealing.** An authenticated cipher through a maintained
   crate (the repository's rule: no invented algorithm, handshake or nonce scheme). With a random
   96-bit nonce the bound is 2^32 sealings per key (NIST SP 800-38D); the Hub seals once per
   set-up, so it is never near it. The row id as additional data makes a copied sealed value
   useless in another row.
2. **A key file outside the database, not a column, not an environment value.** A value in the
   database would be sealed by nothing; a value in the environment reaches process listings and
   unit dumps more easily than a file does. The Hub creates the file so that nothing else has to
   generate a key, and never rewrites it so that a typo in the path cannot orphan every secret.
3. **Refuse to start without a key, fail closed with another.** The alternative, reading clear
   secrets when the key is missing or wrong, is the silent downgrade of a security check that this
   line forbids. Cost: an upgrade must name `DRC_SECRETS_KEY_FILE` before the new binary starts. The
   state of a factor needs no secret, so it is never refused for the key's sake; and the start says
   how many sealed rows the key does not open, so a replaced key file is seen at once, not as a 500
   at somebody's sign-in.
4. **The same column, a versioned text form.** No migration file changes and no wire identifier
   moves (the rules of [the schema baseline](schema-baseline-2026-12-06.md)); `v1.` lets a later
   form be told apart, and the start-up sealing tells a legacy clear value by its missing prefix.
5. **The command line tells the state and resets.** An operator who can run the Hub's command line
   does not need the secret for anything the Hub cannot do with `--clear`; printing it was the one
   place the secret left the owner's control.
6. **The last way to sign in stays.** Without the rule an account could remove its only factor and
   be locked out of everything but the first-factor set-up; a password alone is no second factor
   here, so it counts only with two-step sign-in on.

## Limits that remain

- **TOTP is a shared secret by design.** The Hub must hold it to verify a code, so whoever holds
  both the key file and a database dump can compute codes. A passkey is the factor where the Hub
  holds a public key only; removing passkeys makes using several of them practical.
- **Root on the Hub host reads the key file** (and the Hub's memory). Sealing at rest protects the
  database, its dumps and its backups, not a compromised host.
- **An administrator can take over an account**: overwriting its password (`/admin/accounts/<name>/
  password`) and resetting its second factor are administrator actions by design, audited, and
  they end the account's sessions. They let an administrator *replace* a factor, never *read* one.
  This was not changed; it is the administrator's trust, as [the administrator
  record](hub-admin-2026-12-05.md) states it.
- **A lost key file costs every account its authenticator**: the Hub refuses those logins until an
  administrator runs `account totp <name> --clear` and the account sets a new one up (the start-up
  line's `unopenable` count says how many accounts are concerned, not which: `account totp <name>`
  tells each one's state). The key file must be backed up with the database, and restored with it.
- **One key, no rotation command.** A later key is a new file and a re-enrolment of every
  authenticator; there is no re-sealing command yet.


## Verification

Run on 2026-12-06, on the owner's machine (the Hub's tests through WSL against the development
PostgreSQL named by `DRC_PG_URL` in `.env`):

- **The Hub's tests**, the `rust` gate of `node scripts/verify-all.mjs` (`cargo test --workspace -j 4`):
  102 unit tests of the library (4 of `sealed.rs`: a sealed secret opens for its account and nobody
  else, every sealing is its own, the key file is created once and read back, a key file of the wrong
  shape is refused), 4 of the binary (`account_totp_parses_its_two_forms` among them), and with
  PostgreSQL: `accounts` 15, `admin` 7, `admission` 6, `passkeys` 7, `tunnel` 33: **all passed**.
  - `the_command_line_s_totp_commands_see_the_state_and_never_the_secret`: the column holds `v1.` and
    not the secret; a wrong code is refused; under another key the state is still told, a proof and
    the sign-in with the right password and the right code are refused, and `survey` counts the row
    (`sealed: 1, unopenable: 1`, and `unopenable: 0` under the right key); a store with no key neither
    seals nor opens one; `--clear`'s reset; a legacy clear row is sealed once (scoped to that account).
  - `account_add_from_the_command_line_prints_the_invitation` runs the real binary: it creates the
    named key file (44 characters, mode 0600), prints the key nowhere, and keeps the file on the
    second run.
  - `an_account_removes_one_of_its_passkeys_after_a_proof`: without a proof 403 `proof_required`; with
    one 204 and a `passkey.removed` record naming the passkey; the id of another account's passkey 404
    `not_found`; the last passkey 409 `passkey_last`, with no password and with one (the factor is off);
    with two-step sign-in on it goes, and `whoami` then says 0 passkeys and `secondFactorOn`.
- **The web app's tests**, the `web` gate: `apps/web/src/api.test.ts` (new, 3 tests) sends nothing and
  asserts the request: the removal is `DELETE /api/v0/passkeys/{id}` with the CSRF header, a GET carries
  none, and a refusal keeps its status, code, words and retry hint.
- **Every gate**, `node scripts/verify-all.mjs`, last run `20261206-193830`: `docs`, `client-ts`, `gate`,
  `web`, `plugin`, `rust`: **6 of 6 passed**. The runs before it, the same day: `20261206-191429`
  (`docs` failed on two lines of Chinese in this record; reworded), `20261206-192741` and
  `20261206-193402` (6 of 6), `20261206-193317` (`rust` did not compile a test I had just edited, an
  `await` dropped; restored). The logs are under `.local/verify/`.
- **Found by reading the diff before the commit**: the first build of the web app sent the removal to
  `/api/v0/passkeys/` with no id in it. The typecheck and the build pass on that, and the walk's first
  bundle check matched the path alone. Fixed; `api.test.ts` asserts the request, and the walk's bundle
  check looks for the id after the path.

**The real artifact**: the release binary (`cargo build --release -p dsh-remote-hub`, sha256
`a3ee2358a6e8b18a…`, 13,415,048 bytes) on a scratch database of the 2026-12-03 simulation cluster
(port 5434, database `totp_sealed`, dropped afterwards) and port 50592, by `.local/totp-sealed-walk.sh`;
the output is `.local/verify/totp-sealed-2026-12-06/walk.log`. The script proves the database by name
and port before anything runs. What it showed:

1. `account add` with no key file named: exit 1 with the reason, and no account made.
2. With `DRC_SECRETS_KEY_FILE`: the command line created the file (mode 0600, 45 bytes), added the
   account, and set its password.
3. The Hub started: `authenticator secrets sealed at rest key=DRC_SECRETS_KEY_FILE in_clear_sealed=0
   sealed_rows=0 unopenable=0` on a fresh database; the served app (`assets/index-B2qlW2R4.js`) holds
   the removal call with the passkey's id after the path, and the `passkey_last` texts of both
   dictionaries.
4. The set-up answered `secret, uri, enabled`; the column held `v1.` and 83 characters, and did not
   contain the secret. A wrong code: 401 `totp_wrong`; the right one: on. The set-up asked again while
   on: `totp_enabled`. A wrong code at the sign-in: `totp_wrong`; the code that turned the factor on,
   sent again: 401.
5. The sign-in without the code: `totp_required`; with the code of the next step: a session, and
   `whoami` said `secondFactorOn: true, passkeys: 0`.
6. `account totp lead` printed `{"account":"lead","enabled":true,"pending":false}` and no secret.
7. Under another key the Hub started; its line said `sealed_rows=1 unopenable=1` and the warning named
   the remedy. The state route and the command line still answered (no secret is read for them). The
   sign-in with the right password and the right code was refused with 500 `internal` ("Database
   error"), and the account's failure count did not move (0 and 0).
8. With no variable, and with a file that is not a key: exit 1 before listening, each with its reason.
9. A row put back in clear by hand was sealed at the next start (`in_clear_sealed=1 sealed_rows=1
   unopenable=0`; a second start: 0), and its code signed in.
10. `account totp lead --clear`: the column `NULL`, the state `enabled: false, pending: false`, a
    `totp.disabled` record, and the sign-in needs no code again.

The Hub's logs of the walk and the command line's output held no line with a secret or with the key.

**A fault of the first walk, undone.** Its database URL came out of a failed `sed`, so the Hub and the
command line fell back to `DRC_PG_URL` of the repository's `.env`: the **development** database (5433),
not the service's. In it the walk added an account `lead`, and its start-up sealing sealed the five
rows that were still in clear under the walk's temporary key. Afterwards: the account was removed the
way a test's cleanup removes one; the five rows were accounts that failed test runs had left behind
(869 and 887 of this day's two failed runs, 259 and 255 of an earlier day's; every name is a rig's
own, `<prefix>-<pid>-<nanos>`) and were removed the same way, since the temporary key was gone and
the secrets were test values; the development database holds 0 sealed rows and 0 accounts a rig
named. The production service was not touched. The walk script now refuses to run unless
`current_database()` and `inet_server_port()` are the scratch ones.

**Not run**: the Remove button in a browser (a passkey row needs a registered passkey; the route is
covered through the real router with the crate's soft authenticator, the page's request by
`api.test.ts`, and the page by the typecheck and the build); the removal with a physical authenticator;
the service recipe of [deploy/hub-service.md](../../deploy/hub-service.md); and nothing was deployed:
the Hub on the owner's server still runs the version before this change, with its secrets in clear,
until it is upgraded with `DRC_SECRETS_KEY_FILE` set.

**A note for WSL**: a key file under `/mnt/c` (a Windows drive) shows mode 777 there, whatever the
Hub asks for, because the mount carries no Unix modes; the file is still created once and never
rewritten. Keep the key on the Linux filesystem (`/var/lib/dsh-remote-hub` in the recipe), where the
walk read mode 600.
