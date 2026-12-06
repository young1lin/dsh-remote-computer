# Hub admission — implementation record (2026-12-02)

Design: [hub-admission-2026-12-02.md](../designs/hub-admission-2026-12-02.md). Status (2026-12-02 10:56): Q1, Q3-Q7
as recommended and Q2 as (b) - every controller pairs with every Host - decided by the owner; T1 implemented and its gates green (member `hub-admission-t1-adopt`, adopted 2026-12-02;
awaits the lead's review and live check); S-A implemented and its gates green (member `s-a-passkeys`, 2026-12-02 13:15, awaits the lead's review); S-B to S-E queued in that order; T2 and T3 are absorbed into
S-B, S-C and S-E (the plugin sign-in is the device flow, the web is the passkey); T4 stays. Owner priorities 2026-12-02: web client first, CLI development paused (the CLI keeps working
through the allowlist path, no new CLI command).

## Goal

A connection joins a Room only as a signed-in account or an allowlisted device; pairing stays the per-Host
authorization. Covers the plugin, the web client and the CLI hello.

## Global constraints

English only; no commit by agents (the lead commits); cargo `-j 4` in WSL, one cargo at a time; the live Hub
service on 50590 is never restarted by an agent (the lead switches the loopback to closed mode); secrets never
in logs; every refusal is `unauthorized` + 1008 and pins nothing.

## T1 — Hub admission (crates/hub, crates/drc-protocol)

**Files**: `crates/hub/src/conn.rs` (on_hello: admission after credential verification, before `hub.join`),
`crates/hub/src/hub.rs` (JoinRequest carries the principal), `crates/hub/src/auth.rs` (the six-member statement),
`crates/hub/src/{accounts,sessions,router,web}.rs` (login client kinds, `/ws` upgrade check, devices list and
revoke routes), new `crates/hub/src/allowlist.rs` and `devices.rs`, `crates/hub/migrations/0006_admission.sql`
(`device_allowlist`, `account_devices`), `crates/hub/src/main.rs` (`device allow|list|revoke`, the
`admission` setting), `crates/drc-protocol` (`hello_auth_statement` with the optional `session`), vectors.

**Interfaces**
- `POST /api/v0/login` body `{ account, password, keepSignedIn?, client?: "web" | "plugin" | "cli" }` (the S1 field
  names); web sets the cookie;
  plugin/cli answer `{ session, account, expiresAt }` (no cookie). Errors: 401 wrong password (counts), 423
  locked, 400 shape.
- `hello.auth` gains `session?: string` (unpadded base64url, 43 chars); it is the sixth signed member.
- Closed mode refusals: no proof → "this Hub admits signed-in accounts and allowlisted devices only"; revoked
  device → "device revoked"; token of another Room → "account is not a member of this Room".
- `GET /api/v0/devices` (cookie) lists the account's devices; `POST /api/v0/devices/revoke { deviceId }`.
- Setting: `HUB_ADMISSION=open|closed` (env, like the other Hub settings), default closed; `open` logs a warning.

- [x] Implementation steps: migration + store functions; allowlist subcommands; login client kinds; statement
      with `session` in Rust and the vectors; admission in on_hello; `/ws` upgrade check; devices routes.
      (`hub-admission-t1-m`, 2026-12-02.)
- [x] Acceptance: `cargo test -p dsh-remote-hub -j 4` with the cases of design section 5 (lib 118,
      `tests/admission.rs` 7, `tests/accounts.rs` 8, 139 in all); `cargo test --workspace -j 4` green;
      `node scripts/check-english.mjs` and `check-doc-links.mjs` clean; `apps/web` `pnpm build` ok.
- Implementation notes. (1) D-A5 is scoped to the web client: the upgrade check applies to upgrades that
      carry an `Origin` header (every browser sends one), so the plugin and the CLI (D-A2, D-A3), which send
      neither `Origin` nor cookie, open their socket and prove themselves at the hello; the design carries
      the note. (2) `GET /api/v0/devices` lists the account's live devices only (`{ room, deviceId,
      publicKey, clientKind, firstSeenAt, lastSeenAt }`); a revoked row stays in the table as history and a
       fresh sign-in adds a new one. (3) `drc.proto` did not carry `auth.session` (JSON-link only, the CLI
       on the allowlist path); closed by the review fixes below (`HelloAuth.session = 6`, mapped in
       `crates/drc-proto/src/json.rs`).
      (4) `crates/drc-client-core` needed two one-line adaptations for the new `HelloAuth.session` field
      (`hello_auth.rs` `session: None`, `client.rs` test helper reads `auth/session`).

## T2 — Plugin sign-in (packages/dsh-plugin, packages/drc-client-ts)

**Files**: `packages/drc-client-ts/src/shared/hello-auth.ts` (six-member statement), `shared/hub-socket.ts`
(send `auth.session`), `packages/dsh-plugin/src/host/config.ts` (store the token, mode 600), the Hub card
(`src/client/hub-card.tsx`: sign-in form, signed-in state, sign out), label tables (English and zh when present),
unit tests (`tests/hello-auth.test.mjs` extension, a store/config test), e2e `tests/e2e-browser/hub-sign-in.spec.ts`.

**Interfaces**: the form posts `client: "plugin"` to the Hub's `/api/v0/login` over the Hub's HTTP origin (derived
from `hubUrl`, ws→http); the token is kept in the plugin config under the Hub URL; both links (Host and controller)
present it; a refusal with the admission text shows the form, never a silent retry loop.

- [ ] Steps, [ ] acceptance: unit gates, the sign-in spec on the loopback Hub in closed mode (the lead switches).

## T3 — Web admission and Devices (apps/web)

**Files**: `apps/web/src/` (the socket open: on HTTP 401 at the upgrade show the sign-in page; after login
reconnect), the Devices page (list, revoke), e2e.

- [ ] Steps, [ ] acceptance: on the loopback Hub in closed mode: log in, the socket opens, the device appears in
      Devices, revoke ends it, the socket is refused afterwards.

## Owner decisions 2026-12-02 10:41 and the stages that follow the floor

Q1-Q7 all as recommended (design section 2a). Order: T1 (running) → S-A passkeys on the web → S-B device
certificates → S-C the network lock → S-D SPAKE2 pairing → S-E the device flow. One member at a time; each stage
ends with its acceptance green, the lead's review and a commit. The web comes first (owner priority).

## S-A — Passkeys on the web and account bootstrapping (crates/hub, apps/web)

Status (2026-12-02 13:10): implemented, gates green, live check done (below); awaits the lead's review.

**Files**: `crates/hub/src/webauthn.rs` (the relying party over `webauthn-rs` 0.6.2: the policy, the
challenges in flight, the stored credential shape), `crates/hub/src/passkeys.rs` (the `passkeys` and
`account_invitations` rows), `crates/hub/src/accounts.rs` (register, sign in with a passkey, invitations,
`account add/invite/token/password`), `crates/hub/src/router.rs` (the routes below; `POST /api/v0/login`
refuses client kind web), `crates/hub/src/main.rs` (the relying party from `DSH_HUB_PUBLIC_ORIGIN`, the
account subcommands), `crates/hub/migrations/0007_passkeys.sql`, `crates/hub/tests/passkeys.rs`,
`apps/web/src/webauthn.ts`, `apps/web/src/pages/Login.tsx`, `Register.tsx`, `Devices.tsx`,
`App.tsx` (routes `/login`, `/register`, `/devices`), `apps/web/src/api.ts`,
`hub-web-client-s1-2026-12-02.md` (the password login moved to the fallback).

**Interfaces** (cookie and CSRF header as S1: `x-drc: 1` on every mutating route, the public origin
checked when an Origin is sent; bodies at most 16 KiB; every answer `Cache-Control: no-store`)

| Route | Body | Answers |
| --- | --- | --- |
| `GET /api/v0/webauthn/options` | - | `200 { publicKey }` (a username-less challenge: discoverable in production, the allow list under the test policy); `503 passkeys_unavailable` (no relying party: no PostgreSQL, or an IP-literal host) |
| `POST /api/v0/webauthn/verify` | `{ credential, keepSignedIn? }` | `204` + `Set-Cookie: drc_session=...` (12 h, 30 d with keep; client kind web); `401 passkey_refused` (unknown credential, wrong RP ID or origin, a counter that did not grow), `401 challenge_unknown` (5 minutes); `403 account_disabled`; `429` as S1 |
| `POST /api/v0/webauthn/register/options` | `{ account, invitation }` | `200 { publicKey }` (resident key required, user verification required, the account's passkeys excluded); `403 invitation_invalid` (unknown, used, expired or another account's) |
| `POST /api/v0/webauthn/register` | `{ account, invitation, name, credential }` | `204`; `403 invitation_invalid`, `403 passkey_exists` (credential id, or the name on that account, case-blind), `400 invalid` (name), `401 passkey_refused` (wrong RP ID or origin, attestation the crate refuses); the invitation is consumed last, so a refused registration leaves it usable |
| `POST /api/v0/invitations` (cookie) | `{ account }` | `200 { account, url, expiresAt }` (`url` = the public origin + `/register#invitation=<token>&account=<name>`, 15 minutes, shown once: the table keeps the SHA-256); `403 not_your_account` |
| `GET /api/v0/passkeys` (cookie) | - | `200 { account, passkeys: [{ id, name, algorithm, createdAtMs, lastUsedAtMs, ... }] }` |
| `POST /api/v0/login` with `client: "web"` | - | `403 password_login_refused` (the password serves `plugin` and `cli` until S-E) |

`/api/v0/webauthn/register/options` is not in the stage's list: the browser needs the creation options
before `navigator.credentials.create`, so the register step is two routes like the sign-in step.

Hub binary: `account add <name> --room R` asks for no password and prints
`{ account, invitation: { url, expiresAt } }` (a password piped on stdin is still accepted for the
fallback); `account invite <name>` issues another link; `account token <name>` prompts for the password
and prints `{ session, account, expiresAt, client: "cli" }` (the password fallback, Q3); `account
password <name>` prompts twice; list, set-disabled (`disable`/`enable`), sessions and revoke-session
as before. The invitation URL's origin is `DSH_HUB_PUBLIC_ORIGIN`; an IP-literal host gets a warning
(browsers refuse it as the relying party id). The Hub logs `passkeys enabled rp_id=<host>` or
`passkeys disabled: ...` at start.

- [x] Spike (record below): the crate, the RP ID, the resident-key requirement, the authenticators.
- [x] Steps: migration 0007, store, routes, binary, web pages, tests. Tests (`tests/passkeys.rs`):
  `register_through_an_invitation_sign_in_with_the_cookie_and_whoami`,
  `a_replayed_assertion_a_wrong_origin_and_an_unknown_challenge_are_refused`,
  `invitations_are_single_use_and_expire_and_names_are_unique_per_account`,
  `the_password_fallback_of_the_hub_command_line_admits_a_hello`; the web password refusal in
  `tests/accounts.rs` `mutating_routes_need_the_csrf_header_and_the_public_origin` (403, no cookie,
  no failed login counted) and `tests/admission.rs` `login(None)`; the relying party's unit tests in
  `webauthn.rs`.
- [x] Acceptance: `cargo test -p dsh-remote-hub -j 4` (lib 123, accounts 8, admission 11,
  noise-loopback 4, op-journal 1, passkeys 4, postgres 1), `pnpm build` in apps/web, the live check below.

**S-A spike record** (2026-12-02, member `s-a-passkeys`)

- Crate: [`webauthn-rs` 0.6.2](https://crates.io/crates/webauthn-rs) (Firstyear Identity, the
  Kanidm project), a facade over `webauthn-rs-core = 0.6.2` (RustCrypto: no OpenSSL). Dependencies:
  nothing beyond the core. Features are all empty (no extra dependencies): `attestation` (default),
  `conditional-ui`, `danger-allow-state-serialisation`, `danger-credential-internals`,
  `danger-user-presence-only-security-keys`, `resident-key-support`,
  `workaround-google-passkey-specific-issues`. The Hub uses `default-features = false, features =
  ["conditional-ui"]` (the discoverable sign-in API lives behind `conditional-ui`); the test-only soft
  authenticator is `webauthn-authenticator-rs = 0.6.2` with `features = ["softpasskey"]`.
- Credential model: `Webauthn` (one relying party) built with `WebauthnBuilder::new(rp_id, origin)`;
  registration `start_passkey_registration` / `finish_passkey_registration` -> a `Passkey`
  (`pub struct Passkey { cred: Credential }`, `Serialize + Deserialize`: the crate says it may be
  persisted; the Hub stores that JSON in `passkeys.credential`); sign-in `start_discoverable_authentication`
  / `finish_discoverable_authentication_v2(request, state, &passkey)` (production) or
  `start_passkey_authentication(&[passkeys])` / `finish_passkey_authentication` (allow list, the
  tests); `AuthenticationResult` carries `counter()`, `backup_eligible()`, `backup_state()`. Algorithms:
  ES256, ES384, RS256, EdDSA. The facade's registration leaves the resident key to the authenticator
  (`require_resident_key(false)`), so the Hub sets `resident_key = Required` itself: a roaming key
  without one could never sign in without an account name.
- Counter: the crate compares the assertion's counter with the credential its own state held when the
  challenge was issued, not with the Hub's stored value; the Hub adds the same rule against
  `passkeys.sign_count` (a zero on either side skips the check), so two sign-ins in flight cannot both
  pass on one step of the authenticator (test: assertion A held back, B signs in, A replayed -> 401).
- Soft authenticator (`SoftPasskey::new(falsify_uv)`): ES256 only, no resident key, allow-list
  assertions only (`user_handle: None`), returns an empty `client_data_json` the test fills in. So the
  tests run under `PasskeyPolicy::SOFT_AUTHENTICATOR_TESTS` (allow list over every stored passkey) and
  the discoverable flow is exercised live only (the virtual authenticator has a resident key).
- RP ID: the host of `DSH_HUB_PUBLIC_ORIGIN` (the crate takes the domain; an IP literal has no
  domain -> `RpError::Configuration`, the routes answer 503). Browser check with Playwright's Chromium
  159.0.8154.6 and Chrome 158.0.8127.37 through CDP `WebAuthn.addVirtualAuthenticator`
  (`ctap2`, `internal`, resident key, user verification): on `http://localhost:<port>` the credential is
  created and asserted (allow-list and discoverable, user handle 16 bytes); on `http://127.0.0.1:<port>`
  `navigator.credentials.create` refuses with `SecurityError: "This is an invalid domain."`. Evidence:
  `.local/verify-app/round-20261202-am/s1-00-rpid-spike.txt` and `s1-00-rpid-spike-chrome.txt`.
  The web app names the requirement: an IP-literal or non-secure origin shows "Passkeys need the Hub
  opened by name, not by IP address. Open the Hub at http://localhost:<port> ..." instead of the button.
- Lock conflict and the uuid patch (lead's decision 2026-12-02 12:30, option B now, A as its own task):
  webauthn-rs 0.6.2 (and 0.5.5) need `uuid ^1.19`; uuid 1.17+ enables `js-sys?/std` in its `std`
  feature and its wasm32 `wasm-bindgen` dependency carries `features = ["msrv"]`, while `drc-crypto`
  pins `js-sys = "=0.3.66"` (no `std` feature before 0.3.77) and `wasm-bindgen = "=0.2.89"` (no `msrv`
  feature); Cargo resolves the lock with every feature of every package, so the resolution failed.
  Option B, done: `[patch.crates-io] uuid = { path = "crates/hub/vendor/uuid" }` in the workspace
  `Cargo.toml` - uuid 1.19.0 as published (both licence files kept) with exactly two lines removed
  from its `Cargo.toml` (`"js-sys?/std"` and `features = ["msrv"]`; `README.md` there says what, why and
  when it goes). The patch is workspace-wide. Option C (`passkey` 0.6, used by the Hub 0.6 generation)
  was rejected: it ships no soft authenticator. Option A, queued as "bump the wasm-bindgen generation":
  raise `drc-crypto` to `wasm-bindgen = "=0.2.1xx"` and `js-sys = "=0.3.77+"`, install the matching
  `wasm-bindgen-cli` on Windows, update the version check in
  `packages/dsh-plugin/scripts/build-noise-wasm.mjs`, rebuild the WASM (`pnpm` build of
  `packages/dsh-plugin`) and its vectors, then drop the patch and the vendor directory and regenerate
  `Cargo.lock`.


## S-B — Device certificates (crates/hub, crates/drc-protocol, packages/drc-client-ts, packages/dsh-plugin)

**Files**: new `crates/hub/src/certs.rs` (Ed25519 signing key of the Hub, issuance, renewal, the refuse
list), `crates/hub/src/conn.rs` (admission by certificate), `crates/drc-protocol` (`hello_auth_statement`
with `cert`), `packages/drc-client-ts/src/shared/hello-auth.ts` (the TS statement), the plugin's config
(store the certificate, mode 600), the web (store the certificate beside the device key), vectors.

**Interfaces**
- Certificate: a canonical JSON statement `{ v, account, deviceId, room, scopes, notBefore, notAfter }`
  signed by the Hub key (Ed25519, unpadded base64url), `notAfter = now + 24 h`; renewal through
  `POST /api/v0/device/renew` while the session is live; the Hub's signing key is generated at first start
  and stored in the database (never in a log).
- `hello.auth` carries `cert` (web and plugin) or the T1 `session`; the statement signs whichever is present.
- The refuse list (`account_devices.revoked_at`) is checked on every hello; a revoked certificate is
  `unauthorized` "device revoked".

- [ ] Steps: signing key, issuance at the first admitted hello of an account device, renew route, the
      refuse check, the statement in Rust and TS, the vectors (both languages), the stores.
- [ ] Acceptance: Rust and TS unit cases for the statement and the signature; the vector scripts 0 mismatches;
      plugin gates (tsc x2, unit); a loopback run where the second hello shows the certificate and a revoked
      device is refused.

## S-C — The network lock (crates/hub, apps/web, packages/dsh-plugin)

**Files**: `crates/hub/src/conn.rs` (a Host-capable or terminal hello without a certificate or a signer-signed
key becomes pending: refused, recorded, listed), `crates/hub/src/allowlist.rs` (the signer set, the signed
keys), `crates/drc-protocol` (`auth.signedKey`), the web Devices page (pending devices, fingerprint,
Approve), the plugin Home card (the same two steps on the owner's computer), tests.

**Interfaces**
- Pending device: `pending_devices(id, room, device_id, public_key, role, created_at, expires_at)`, 15 minutes.
- Signing: `POST /api/v0/devices/sign { pendingId }` from a certified device (`auth.cert` on the socket or
  the cookie); the signer signs `room, deviceId, publicKey` with its device key; the Hub stores
  `signed_keys`. The hello of the new device carries `auth.signedKey`; the Hub checks the signer's
  certificate is live, then issues a certificate.
- By role (Q7): client_kind `web` with role controller needs no signer; the plugin with publishing on, the
  plugin as a terminal and the CLI need one; the Hub command `device allow` stays as the recovery path.
- The fingerprint shown to the owner: the first 8 groups of 4 of the key's base32.

- [ ] Steps: pending record, sign route, the hello check, the two UIs, the tests (a stranger stays pending and
      is never in a roster; a signed key joins; a removed signer's later signatures are refused).
- [ ] Acceptance: `cargo test -p dsh-remote-hub -j 4`; a loopback run: a fresh DSH home is pending, the owner
      approves it on the web, it joins; the Hub alone (direct SQL) cannot add it.

## S-D — SPAKE2 pairing for every controller (crates/hub mailbox relay, packages/drc-client-ts, apps/web)

**Files**: the D-2 spike record; `packages/drc-client-ts/src/shared/pairing-v1.ts` (the PAKE messages replace
the custom code-bound proof), `crates/drc-protocol`, the Hub's pairing relay (two opaque messages, claim
counting), the web pairing page, vectors Rust/TS/WASM.

**Interfaces**
- The Host draws a six-digit code locally; the controller sends PAKE message 1 with `pairing.claim`; the Hub
  relays both messages and counts claims (three wrong codes void the invitation); both ends derive the key and
  check a proof; the scope request and the grant are sealed with the derived key as today.
- Every controller (Q2, b): same account or not, the Host authorizes only through the pairing grant; the account on a certificate is information for the Host's confirmation screen.

- [ ] Spike (D-2 P0): the crate, the code-to-scalar mapping, the attempt limits; then steps and vectors.
- [ ] Acceptance: vectors in three runtimes; the existing pairing e2e rewritten on the PAKE; a loopback
      cross-account pairing from the web.

## S-E — The device flow for terminals (crates/hub, packages/dsh-plugin, crates/drc-cli later)

**Files**: `crates/hub/src/router.rs` (`POST /api/v0/device-auth`, `POST /api/v0/device-auth/confirm`,
`GET /api/v0/device-auth/poll`), the plugin Hub card ("Confirm 4821-93 at <url>"), the web confirmation page,
tests. The CLI gets its `drc login` only when CLI development resumes (owner decision 2026-12-02).

**Interfaces**: RFC 8628 shape; the user code is shown with a hyphen; five minutes; the confirmation binds the
pending device key to the account and issues a certificate (S-B).

- [ ] Steps and acceptance: the three routes, the plugin card, the web page; a loopback run where a fresh
      plugin home signs in without typing a password and joins.

## T4 — Documents and protocol

- [ ] `protocol/loopback-v0.md`: a `v0.13 - admission` section (hello `auth.session`, the statement, the
      refusals, `/ws` 401, the login client kinds, the two tables).
- [ ] ARCHITECTURE authorization paragraph, FEATURES F-04 (discovery lists admitted devices only) and F-15
      (account path), R-19 (the upload route's admission) in the open items.

## T1 - live check for the lead

Not run by the member (it touches the live Hub service). Every step is on the loopback Hub in closed mode,
after the lead's own restart. Checked values come from the code and the test runs of 2026-12-02; the
behaviour of the plugin page under refusal is the lead's to read.

0. Before the restart. (a) Build the web app first (`cd apps/web && pnpm build`; the Hub embeds
   `apps/web/dist` at compile time), then the binary:
   `wsl -e bash -lc 'cd /mnt/c/Users/<windows-user>/dev/dsh-remote-computer && CARGO_TARGET_DIR=~/target-drc cargo build --config "build.rustc-wrapper=\"\"" -j 4'`.
   The test runs of 2026-12-02 already rebuilt `~/target-drc/debug/dsh-remote-hub` from this tree; the
   running unit keeps the previous binary in memory until it is restarted. (b) The repository `.env` has no
   `HUB_ADMISSION` key, so the restart brings the loopback Hub up **closed** (the default). To keep it
   open instead, add `HUB_ADMISSION=open` to `.env` first; the start-up log then carries the
   `admission=open` warning and the steps below do not apply.
1. Restart the unit (`.local\tools\hub-restart.ps1`, the lead's action) and read the log
   (`wsl -e journalctl --user -u dsh-remote-hub -n 30 --no-pager`): the line
   `admission=closed: a hello must prove an account session of the Room or an allowlisted device key`, and
   `hub listening ... admission=closed web_app=embedded`.
2. Account (Room `home`, the plugin's default). In an interactive WSL terminal, so the password is
   prompted twice and never typed on a command line:
   `cd /mnt/c/Users/<windows-user>/dev/dsh-remote-computer && ~/target-drc/debug/dsh-remote-hub account add lead`
   (12 characters or more). `account list` shows `{"name":"lead","roomId":"home",...}`.
3. Allowlist the plugin. Read its device id and public key from the Hub card ("Device identity") of the
   instance to admit, or from the plugin's `<DSH_HOME>/drc/identity.json` (read only; never edit). Then
   `~/target-drc/debug/dsh-remote-hub device allow <deviceId> --room home --key <publicKey> --label "lead-1"`
   (the device id is positional; there is no `--device` flag). `device list --room home` shows the row with
   `revokedAtMs: null`. The three owner instances (3082, 3083, 3084) each need their own row.
4. The allowlisted plugin joins with no account: its links (Host and controller) come up, and the Hub log
   shows `admitted conn=<id> room=home device=<deviceId> as=device label=lead-1` for each connection.
5. Browser sign-in. Open `http://127.0.0.1:50590/login` in a private window: the page loads and signs in
   as `lead` (it goes to `/machines`). The upgrade check, from Windows PowerShell (the cookie-less form a
   stranger's browser takes):
   `curl.exe -s -o NUL -w "%{http_code}\n" -H "Origin: http://127.0.0.1:50590" -H "Connection: Upgrade" -H "Upgrade: websocket" -H "Sec-WebSocket-Version: 13" -H "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==" http://127.0.0.1:50590/ws`
   answers `401`; the same request with `-H "Cookie: drc_session=<value from devtools>"` answers `101`
   (the socket opens; the tool then drops it). `/healthz` stays `200` without a cookie. The browser's own
   device row is written only once the web hello is signed (S-B); with the S1 page nothing is listed yet.
6. A refused unknown device. Point a fourth plugin (a DSH profile that is not allowlisted and not signed in)
   at the loopback: its link never comes up and the Hub card shows the refusal text "this Hub admits
   signed-in accounts and allowlisted devices only" (close code 1008, reason "admission refused"); the
   Hub log shows `hello refused conn=<id> room=home device=<deviceId> code=unauthorized reason=admission refused`
   at each retry. The device appears in no roster, `device list` is unchanged, and in psql
   (`wsl -d Ubuntu-26.04 -u postgres -- psql -p 5433 -d drc`) `select count(*) from device_keys where
   device_id = '<deviceId>'` is `0`: nothing was pinned. A browser's upgrade without the cookie never reaches a hello
   (step 5: `401`, no socket).
7. Revoke (optional, the SSH-like path's exit): `device revoke <deviceId> --room home` marks the row
   (`revokedAtMs` set). The allowlisted device is refused from its next hello with the admission text; its
   live socket stays until it reconnects (an allowlisted device has no account session to end; the
   account path, which closes the socket at once, is covered by
   `revoke_ends_the_device_sessions_closes_its_socket_and_a_new_sign_in_readmits_it`).
8. After the check: remove the rows you do not want to keep (`device revoke`), leave `HUB_ADMISSION`
   unset for closed or set it to `open` while the plugin login (S-E) and the web upgrade (S-B) are still
   pending. Do not use `pkill -TERM -x dsh-remote-hub` on this machine: it also stops the live unit.

## T1 - review fixes

The read-only security review of commit 1c95143 (findings 1 to 8) fixed on the current tree by
`admission-review-fixes` on 2026-12-02. Nothing is committed; every fix has a test that fails without it.

- Finding 1 (HIGH, a device id claimed by an account member): `crates/hub/src/conn.rs` `admit` - the
  account path reads the Room's allowlist row for the hello's device id **before** the join and refuses
  the hello as a changed key (`1008 "device key changed"`) when the row names another key, writing
  nothing; the Hub's pinned key stays the join's own check; the bind (`devices::bind`) now runs only
  after `Hub::join` succeeded, so a refused hello pins no key, binds no device and ties no session;
  `crates/hub/src/devices.rs` `is_revoked` takes the hello's verified key and counts only the rows under
  it; `crates/hub/src/hub.rs` gains `kick_account_device` (only the peers admitted as that account)
  and `crates/hub/src/router.rs` `revoke_device` uses it (the 404 of a device the account never
  admitted already closed nothing). Tests: `tests/admission.rs`
  `an_account_hello_that_claims_an_allowlisted_device_id_under_another_key_writes_nothing` (scenarios
  A and B, then the 404), `a_revoked_row_under_another_key_does_not_make_the_allowlisted_key_a_revoked_device`;
  `conn.rs` `a_kick_by_session_closes_only_that_sessions_sockets_and_a_revoke_only_the_accounts_peers`.
  The live index of `account_devices` stays on `(room, device_id)`: with the two checks two keys can no
  longer be live under one id through a hello, so no migration (0008) was needed.
- Finding 2 (MEDIUM, a refused hello bound the device): covered by the bind after the join. Test:
  `tests/admission.rs` `a_refused_account_hello_binds_nothing_and_leaves_the_session_untied` (a
  replayed nonce and a changed key under a pinned id: no live row for the refused session, its
  `account_sessions.device_id` stays NULL, the first connection stays the live one).
- Finding 3 (MEDIUM, live sockets outlive their session): `hub.rs` `kick_session(hash, reason)`
  (1008 `session ended`, every Room, roster refreshed); `accounts.rs` holds the serving Hub in an
  `OnceLock` (`end_sessions_through`) and calls it from `logout`, `set_disabled(true)` (every live
  session of the account) and `revoke_session`; `main.rs` attaches the Hub before it serves.
  **Choice for `account revoke-session`:** the subcommand keeps its store effect and loses the claim
  of a live-socket end - it runs in its own process and has no path to the serving Hub's peer table;
  the smaller honest change (documented in `deploy/hub-dev.md` and in the code) over an admin-token
  route. Test: `tests/admission.rs` `logout_and_disabling_the_account_close_the_sessions_sockets`
  (the rig attaches the Hub like `main.rs`).
- Finding 4 (D-A8 cross-language): `packages/drc-client-ts/src/shared/hello-auth.ts` signs the optional
  sixth member (`helloAuthStatement(fields, nonce, ts, session?)`, `HelloAuthOptions.session`,
  `verifyHelloAuth` reads it); `protocol.ts` `HelloAuth.session?`; `protocol/drc.proto`
  `HelloAuth.session = 6` and its mapping in `crates/drc-proto/src/json.rs` (the T1 note (3) is
  closed); `protocol/loopback-v0.md` names the mapping. Vector: committed on both sides with a comment
  naming the other (the existing convention; no shared vector file exists) - Rust `crates/hub/src/auth.rs`
  `VECTOR_SESSION_SIG`, TS `packages/dsh-plugin/tests/hello-auth.test.mjs` (three `node:test` cases:
  statement bytes, the signature under @noble/curves and node:crypto, the verifier's binding and
  refusals).
- Finding 5: `router.rs` `attached_account` refuses a foreign `Origin` first (`403 origin_not_allowed`),
  with or without a cookie, in either mode. Test: `router.rs`
  `a_foreign_origin_is_refused_at_the_ws_upgrade_without_a_cookie_in_either_mode`.
- Finding 6: the Room-mismatch refusal sends and logs the constant `NOT_A_MEMBER` text only; the
  account id and its Room stay in the Hub's log line (`admission_refusal_detail`). Test:
  `tests/admission.rs` `a_token_of_another_room_is_refused_and_pins_nothing` asserts equality.
- Finding 7: the doc comment of `admit` says what open mode refuses (a store error, a Room mismatch).
- Finding 8: `sessions.rs` names the cookie `__Host-drc_session` on an https public origin
  (`Secure`, `Path=/`, no `Domain`) and `drc_session` on http; `cookie_value` reads either. Test:
  `sessions.rs` `set_cookie_carries_the_attributes_and_secure_only_for_https`,
  `cookie_header_parsing_takes_only_a_well_formed_value`; the rule is in `deploy/hub-dev.md`.
- Gates of 2026-12-02 (WSL, `-j 4`, beside the S-A passkeys tree): `cargo test -p dsh-remote-hub` exit 0
  (lib 123, accounts 8, admission 11, noise-loopback 4, op-journal 1, passkeys 4, postgres 1);
  `cargo test --workspace` exit 0 (213 tests, `v12_hello_auth_and_peer_auth_round_trip` with the
  six-member mapping among them); plugin `tsc -p tsconfig.json` and `tsc -p tsconfig.client.json` exit 0;
  `node --test packages/dsh-plugin/tests/*.test.mjs` 223 pass (the three of `hello-auth.test.mjs` among
  them); `check-english.mjs` 0 lines, `check-doc-links.mjs` 0 broken. Not run: a live Hub (the review
  fixes are covered by the loopback rig of `tests/admission.rs` only).
- Test isolation (the lead's full run caught it): the admission tests run in parallel against one
  database and shared Room `home`, so one test's bind could retire another test's device row (a
  correct revoke under D-A4) between its reads. Each rig now has a Room of its own
  (`<account name>-room`, `Rig::room()`), and the cleanup helpers delete by (room, device id).
  Product code unchanged. `cargo test -p dsh-remote-hub --test admission` three times in a row:
  11 passed each.
- Finding 5 follow-up (the lead's live stack): refusing every Origin but the public one at the `/ws`
  upgrade took the DSH shells' Remote pages (origins 3082-3084) down, since a browser always sends
  `Origin` and the public origin is the web app's. Design D-A5's allowlist is now implemented:
  `DSH_HUB_ALLOWED_ORIGINS` (comma-separated exact origins, `PublicOrigin::parse_list`, read beside
  `DSH_HUB_PUBLIC_ORIGIN` in `main.rs`) becomes `AppState.allowed_origins`; `attached_account` lets
  the public origin and the allowed ones through (a cookie counts only from the public origin; an
  allowed shell origin opens without one and its hello proves itself, D-A6), and refuses every other
  `Origin` with `403 origin_not_allowed` in either mode. Tests: `router.rs`
  `the_allowed_origins_list_parses_like_the_public_origin` and the extended
  `a_foreign_origin_is_refused_at_the_ws_upgrade_without_a_cookie_in_either_mode`;
  `tests/admission.rs` `an_allowed_shell_origin_opens_the_socket_without_a_cookie_and_a_foreign_one_is_refused`.
  The setting is in `main.rs` USAGE and `deploy/hub-dev.md`.
## S-A - live check (2026-12-02 13:03, member `s-a-passkeys`)

Probe Hub: `~/target-drc/debug/dsh-remote-hub --bind 0.0.0.0:50591` from the repository root in WSL with
`HUB_ADMISSION=closed DSH_HUB_PUBLIC_ORIGIN=http://localhost:50591` (rebuilt after `pnpm build`: the web
app is embedded at compile time); the live Hub on 50590 kept running. Browser: Playwright 1.65.1 with
Chrome/Chromium and a CDP virtual authenticator (`ctap2`, `internal`, resident key, user verification).
Steps: `account add saprobe-lead --room home` printed `{ account: { hasPassword: false, ... },
invitation: { url: "http://localhost:50591/register#invitation=<43 chars>&account=saprobe-lead",
expiresAt } }`; the page registered "Probe passkey"; the same browser signed in on /login; the checks
below ran from the page; the probe was stopped by its PID and the rows `saprobe-*` deleted with psql.

Evidence (`.local/verify-app/round-20261202-am/`): `saprobe-live.txt` (every check), `saprobe-hub-events.txt`
(the Hub's log lines), `saprobe-register.png` ("Passkey created" on /register), `saprobe-signed-in.png`
(/machines signed in as saprobe-lead); scripts `saprobe-start.sh`, `saprobe-live.mjs`,
`saprobe-ws-refused.mjs`, `saprobe-cleanup.sql`.

| Check | Result |
| --- | --- |
| the invitation URL opens /register with account and invitation filled, "Register a passkey" | ok |
| `navigator.credentials.create` with the virtual authenticator -> "Passkey created"; the fragment leaves the address bar | ok (`passkey registered account_id=321 passkey_id=31 algorithm=ES256`) |
| /login has no password field; "Sign in with a passkey" lands on /machines | ok (`passkey sign-in ok account_id=321 passkey_id=31 keep=false`) |
| `GET /api/v0/whoami` from the signed-in page | 200 `{ account: "saprobe-lead", roomId: "home", ... }` |
| `/ws` from the signed-in page (cookie attached by the browser) | handshake request with the cookie, response 101 |
| /devices lists "Probe passkey ES256"; `POST /api/v0/invitations` | 200, `url` = `http://localhost:50591/register#invitation=...` |
| Sign out, then whoami | 401 |
| `POST /api/v0/login { account, password, client: "web" }` | 403 `password_login_refused` (`login refused reason=password_login_refused`) |
| `/ws` from a cookie-less browser context on the same Origin | never opens (closed 1006, no cookie on the request; Chrome emits no handshake response for a refused upgrade); curl with `Origin:` and no cookie: 401 |

Not determined live: the discoverable flow with a real platform authenticator (Windows Hello, a
synced passkey) - the virtual authenticator stands in; the soft authenticator of the tests cannot do it.

## S-A progress log (member `s-a-passkeys`, 2026-12-02)

- 11:10 Spike: webauthn-rs 0.6.2 chosen (facade over the RustCrypto core, maintained, no OpenSSL);
  the browser check of the RP ID recorded above (localhost works, 127.0.0.1 refused).
- 11:40 Cargo resolution blocked by the uuid / js-sys / wasm-bindgen lock conflict; escalated with
  three options; the lead chose B (vendored uuid 1.19.0, two lines removed), A queued, C rejected.
- 12:05 Migration 0007, `passkeys.rs`, `webauthn.rs`, the accounts and router changes, the binary
  commands, the web pages written.
- 12:50 Hub builds (the crate's `Passkey` JSON is the stored credential; `conditional-ui` on).
- 12:58 `tests/passkeys.rs` green: the invitation is consumed last, the stored counter is the
  authority, the test policy's allow-list sign-in offers every stored passkey, `to_jsonb` for the
  counter update (psql probe), the rig is named `localhost`.
- 13:03 Web typecheck and build green; live check on the probe Hub 50591 done and cleaned up.
- 13:15 Documents: this record, the S1 record, `deploy/hub-dev.md`, `docs/FEATURES.md`,
  `docs/ARCHITECTURE.md`; `check-english` and `check-doc-links`.
