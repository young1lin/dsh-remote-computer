# What an Invitation Does: a Passkey or a Password (2026-12-06)

The owner's Hub is deployed at an address without a domain name, where no browser makes a passkey,
so an invitation link could not be used there. He asked that the issuer of a link choose what the
person at it does: register a passkey, or set a password (paraphrased in English from a conversation
in Chinese). Three parts changed: the Hub (a migration, the invitation's store, five routes and the
command line), the web app (the Users page, the registration page, the activity sentences), and the
documents. The wire identifiers, the link's shape and the session, second factor, ticket and relay
rules are unchanged. Nothing was deployed: the owner's Hub still serves 0.1.0.

## What Was Built

- **Schema** (`crates/hub/migrations/0002_invitation_method.sql`): `account_invitations.method`,
  `passkey` (the default, so every existing row keeps its meaning) or `password`, with a CHECK.
  `0001_init.sql` is untouched: a live database holds its checksum.
- **Store** (`crates/hub/src/passkeys.rs`, `accounts.rs`): `InvitationMethod` and
  `InvitationMethod::or_default(asked, passkeys_available)`; an invitation is issued *for* a method
  and is consumed only by that method (`consume_invitation` checks the column); `live_invitation`
  answers what a link is for without spending it; `password_through_invitation` checks the policy,
  finds the account and a live password invitation of it before hashing, then in one transaction
  stores the password, ends the account's other sessions and consumes the invitation.
- **Routes** (`crates/hub/src/router.rs`):

  | Route | What it does |
  | --- | --- |
  | `POST /api/v0/admin/accounts { account, password?, invitation? }` | Creates an account with a link of the chosen method (`passkey` or `password`; nothing asked for: the default) |
  | `POST /api/v0/admin/accounts/{name}/invitation { method? }` | Issues a new link of either method |
  | `POST /api/v0/invitation { account, invitation }` | No cookie: `{ method, expiresAt }` for a live link of either method - the page that opens a link asks this |
  | `POST /api/v0/invitation/password { account, invitation, password }` | No cookie, once: sets the account's password (204) |
  | `POST /api/v0/invitations { account }` | The account's own link, a passkey one as before; now refused 503 before the proof where the Hub has no passkeys |

- **Command line** (`crates/hub/src/main.rs`): `account add <name> [passkey|password]` and
  `account invite <name> [passkey|password]`; the JSON of a link carries `method`. `account add` no
  longer prompts the terminal for a password: a password piped in (one line on stdin) is still set
  and reported as `passwordSet`.
- **Web app** (`apps/web/src`): the Users page offers the choice where the Hub has passkeys (one
  select on the create form, `Passkey link` and `Password link` on each row) and only the password
  where it has none; the create form takes an optional password beside the link. The registration
  page asks the Hub what an opened link does and shows the passkey form or a set-password form.
  The activity list has sentences for the new records.

## Decisions

These are technical defaults the lead chose; the owner may veto any of them.

- **The link's shape is unchanged.** `{origin}/register#invitation=<token>&account=<name>` carries
  no method: the page asks the Hub (`POST /api/v0/invitation`) when it opens with a whole link, or
  on Continue when the account and the token were typed. A link issued before this change is a
  passkey link, as its row's default says.
- **The default is the one the Hub can use**: a passkey where `passkeysAvailable` is true, else a
  password - on the web, on the command line and in the store's `or_default`. A passkey link asked
  for on a Hub without passkeys is refused 503 `passkeys_unavailable` *before* the single-use proof
  on the administrator's two routes and on the account's own route (the command line exits 2), so
  nobody spends a proof on a link that cannot work. The account's own link stays a passkey one: a
  password link for oneself would only be a password reset.
- **A password link is a password reset handed to one person.** It lives 15 minutes like a passkey
  link and answers once; the password set at it replaces the old one (even one the administrator set
  when creating the account), resets the lockout, and ends the account's other sessions. A refused
  use tells nothing: unknown, spent, expired, another account's, a passkey link, an unknown or a
  disabled account all answer 403 `invitation_invalid` on the two routes that need no cookie.
- **The second factor rule is unchanged.** After the link the person signs in with the password and
  sets up an authenticator app (or a passkey where there is a domain name); until then the account
  is locked as before.
- **The token travels in a body, never in a query string**: the look-up was first a GET with the
  token in the URL, which a proxy's access log would keep. Both no-cookie routes take at most 4 KiB
  and check the Origin.
- **Library level.** `Accounts::add`, `add_by` and `invite` stay passkey-only for callers that name
  no method; the web and the command line go through `add_with` and `invite_with`.

## Review

An independent review (the `invite-review` subagent, on the first complete tree) reported "no
defect found" and eight findings. The lead read the diff and adopted them as follows.

| Finding | Disposition |
| --- | --- |
| F1. The look-up carried the token in a query string | Adopted: `POST /api/v0/invitation` with a body (web, Hub, documents, tests) |
| F2. The account's own route answered 503 only after the proof | Adopted: 503 before the proof, where the Hub has no passkeys |
| F3. An unknown or disabled account was told apart on the new routes | Adopted for both no-cookie routes (`invitation_refusal`). The passkey registration's `register/options` keeps its older 404/403 pair: outside this change, pending |
| F4. No record, no walk status | Adopted: this record; the two feature rows carry the walk's result |
| F5. A second word after the method on the command line was ignored | Adopted: a usage error (exit 2), covered by a unit test |
| F6. Test gaps (two uses at once, sessions ended, a disabled account's link, a password link's expiry, the route's 503 before the proof, a password link where the Hub has passkeys) | Adopted: all six are asserted |
| F7. Seven stale or missing comments (the create body, the registration's doc, the 503 message, "by default", the crate doc) | Adopted |
| F8. Indentation artifacts | Adopted |

Three things the adoptions turned up, fixed in the tests:

- The account and administrator suites used the account's own link on a Hub without passkeys as a
  vehicle for the single-use proof rules and for an audit row. With F2 that route answers 503 there,
  so the proof rules now use `totp/disable` (the factor is turned on again in between), and the
  audit trail is checked with an administrator's password link that the member uses: the trail
  holds `invitation.used` and `account.password_changed` by the account, from its address.
- The passkey suite's account is not an administrator (it shares the dev database's public schema),
  so the test sets the flag directly.
- Two uses of one link at once were tried through the store alone: exactly one succeeds. The
  records are the routes' to write.

## Verified

All runs were on this machine; the Hub's tests ran in WSL against the dev PostgreSQL database
(`DRC_PG_URL` of `.env`). The outputs are under
`.local/verify/invitation-method-2026-12-06/`, which is not in the repository.

| Check | Result |
| --- | --- |
| Hub: `cargo test -p dsh-remote-hub -j 4` (`hub-tests-13.log`) | 169 passed, 0 failed, 0 skipped: lib 98, main 4, accounts 15, admin 7, admission 6, passkeys 6, tunnel 33. New: `an_invitation_is_for_a_passkey_or_for_a_password`, `an_administrator_chooses_a_password_link_where_the_hub_has_passkeys`; extended: `an_administrator_chooses_what_an_invitation_does` (the routes, the command line), `the_audit_trail_records_and_each_account_reads_its_own` |
| Web app: `pnpm typecheck`, `pnpm test`, `pnpm build` | 0 errors; 27 of 27 (`register-link.test.ts`, `activity.test.ts` among them); built |
| Upgrade (`upgrade-new.out.log`, `upgrade-old.out.log`) | The new binary on a database at migration 1 applies `2 invitation method`. The deployed 0.1.0 binary then refuses to start: "migration 2 was previously applied but is missing in the resolved migrations" |
| Real run (`hub-temp.out.log`, the screenshots 01-07) | A temporary Hub built from the final tree (`web_app=embedded`), at `http://127.0.0.1:50591` on a scratch database, in headless Chromium: the steps below |
| Command line against that Hub (`cli-temp.out.log`) | `account add <name> password` and the word left out: a password link, 15.0 minutes, `passkeys: false`, `passwordSet: false`, the hint to hand the link over; `account add <name> passkey`: exit 2; a word that is no method, and a second word after it: a usage error, exit 2 |
| The audit trail of the run (read from the scratch database) | `invitation.issued` with `method: "password"` by the administrator and by the command line; `invitation.used { method: "password" }` and `account.password_changed { by: "invitation" }` by the account that used the link |
| `node scripts/verify-all.mjs` | on the final tree (run 20261206-142837): `docs`, `client-ts`, `gate`, `web`, `plugin` and `rust` all PASS; 23 Rust suites, 274 tests, 0 failed, 0 skipped; the web app 27 of 27, the plugin 94 of 94 |

The walk, in Chinese and the light theme, signed in as the administrator with an authenticator app:

1. The Users page's create form at an IP address: no select, an optional password, the hint that
   the Hub has no passkeys and the person sets a password at the link (`01-users-create-form.png`).
   Each row offers the password-link button only.
2. Creating `friend`: the single-use proof, then the notice and the link panel (`02-users-link-panel.png`).
   From a row, the panel for an account that has a password says the new one replaces it and ends
   its other sessions.
3. The link opened: the set-password form, the password twice, `autocomplete="new-password"`
   (`03-register-password-form.png`).
4. After it: the panel says the password is set and the invitation used, and to sign in and set
   the second factor (`04-register-done.png`).
5. The same link again, and the link with another account's name: the same refusal, telling nothing
   apart (`05-register-used.png`); in English and the dark theme too (`07-register-used-english-dark.png`).
6. `friend` signs in with the password set at the link and meets the lock until a second factor is
   on (`06-friend-locked.png`); `/users` is not a page for a member.
7. The browser console: 0 messages over the whole walk.

## Not Verified

- The passkey half was not walked in a browser: it needs a host name and an authenticator, and the
  temporary Hub is at an IP address. The Hub's tests cover it with a soft authenticator
  (`crates/hub/tests/passkeys.rs`).
- Only Chromium; no Firefox, Safari or a phone.
- Not walked, as before: the other actions of the Users page, a proxy's access log in front of the
  Hub, and the Hub without PostgreSQL (its login answers 503 there anyway).
- Production was not touched.

## Notes for the Deployment

- The upgrade applies migration 0002. Going back to the 0.1.0 binary afterwards needs
  `DELETE FROM _sqlx_migrations WHERE version = 2` first (the column and its constraint may stay:
  the old binary does not read the table's method column).
- The comment of `0001_init.sql` on the invitation table still describes a passkey-only
  invitation; an applied migration file is never edited, and this record supersedes it.
- `account add` does not prompt for a password any more: a script that relied on the prompt pipes
  the password instead.
