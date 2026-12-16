# Architecture

The gateway line: what the repository builds, how its parts trust each other, and what is verified. The owner's
decisions are in [the final plan](designs/gateway-final-2026-12-03.md), the wire rules in
[page-tunnel-v0.md](../protocol/page-tunnel-v0.md), the features and their status in [FEATURES.md](FEATURES.md).
The Hub is version 0.1.11 (its own release line) and the plugin 0.1.4 (npm); every other crate and package is 0.1.0.

## 1. Goal and Deployment

A user runs DSH on several machines. From any other device, after signing in to a Hub they run themselves, they
open a machine's **official DSH web page, unchanged**, through the Hub. The Hub owns accounts and access and
relays the bytes; it does not rewrite the page. A machine joins with the DSH plugin and a one-time link: no
command line for the user, no open port on the machine, no administrator grant command.

```text
browser -- HTTPS / WSS --> nginx :8443 (TLS) --> Hub 127.0.0.1:50590 <-- WSS /tunnel -- gate (in the DSH Host) -- HTTP / WS --> DSH 127.0.0.1
```

Hub routes: `/api/v0/*` (accounts), `/tunnel` (gates) and `/m/<machine-id>/...` (a machine's page, relayed). One
public IP, no domain name, the Hub on a port of its own, 8443, since the IP's 443 may serve another site whose `/drc`
redirects to the Hub (owner decision of 2026-12-06, in [the Hub service recipe](../deploy/hub-service.md)): nginx only terminates TLS and forwards to the Hub on loopback, overwriting
`X-Real-IP` and `X-Forwarded-For` with the address it saw, so the Hub can bind tickets, proofs and machine cookies
to the client address. The Hub and every machine page share one origin. A build of this line runs on the owner's own
test server; there is no production deployment, and this document names no address (section 13).

## 2. Components and Trust Boundaries

| Component | Runs | Holds | Role and trust |
| --- | --- | --- | --- |
| Hub, `dsh-remote-hub` (`crates/hub`) | one process on the owner's server | password hashes, authenticator secrets sealed under the Hub's key (outside the database), passkeys, sessions, the device allowlist, grants, tickets, the live tunnels | Accounts, access and the relay; it reads the relayed page traffic in clear and holds owner control of every joined machine (below) |
| Web app (`apps/web`) | the browser, from the Hub's origin | the session cookie (HttpOnly) | Same-origin with the Hub by construction; the Hub sends a CSP of `'self'` only |
| PostgreSQL | the Hub host | the tables of section 10 | Storage |
| Plugin (`packages/dsh-plugin`) | inside the DSH Host process on the machine | the device key, the Hub pin, the pending link, the private header value | Inside the DSH trust boundary: its private header, or DSH's own cookie minted from the token the connection service hands out, admits the gate as the owner on the loopback listener |
| Gate: `dsh-gate` (`crates/gate`) and the library (`packages/drc-gate`) | the machine | the device key; DSH's official cookie or the private header | Turns tunnel streams into loopback requests |
| DSH web server | loopback on the machine | its own cookie, minted from the process launch token | The authority for every request; the browser never holds its cookie or the token |

- The browser is untrusted until it holds a Hub session with a second factor; a machine page also needs the machine
  cookie, bound to the same session and client address. Everything a peer, a browser or a relayed page sends is
  untrusted input; the tunnel codec refuses every malformed frame and never panics.
- The Hub's own paths (`/api/v0/*`, `/tunnel`, `/healthz`) are matched exactly, so nothing under `/m/<machine-id>/`
  reaches them: `..` and `%2e%2e` are relayed as the paths they spell. A mutating Hub route needs the header `x-drc: 1`,
  and an `Origin`, when sent, must be the public origin; no CORS header is ever sent.
- Only a loopback peer's forwarding headers are honoured (the proxy); a direct client's `X-Real-IP` is ignored
  (`crates/hub/src/client_address.rs`).
- **One origin is one trust domain** (Q2 of [the flow
  review](designs/gateway-flow-2026-12-04/2026-12-04-gateway-flow-findings.md), decided on 2026-12-04: one origin
  for the first release). The web app and every machine page opened in a browser share the Hub's origin, so its
  cookies, storage and cache. A script that runs in any machine page (DSH rendering hostile model output, files or
  tool results; a compromised machine serving its own page; a machine confirmed by mistake) acts with the account:
  it calls the Hub's API, since `x-drc: 1` and a same-origin `Origin` are what that page sends anyway, and it
  fetches another machine's page under `/m/<id>/` with that machine's cookie while the cookie lives. A cookie's
  `Path` is no boundary between machines. What bounds it: changing a factor or issuing an invitation needs a fresh
  single-use proof, which only the person can give (section 3); an Open needs a proof, and while the session's device
  is trusted (seven days since 2026-12-16, ten minutes before) a script can open another machine with it, as it can
  take a single-use proof, the one a
  sign-in gives included, by navigating first (the person's own Open then asks again); the machine cookie lasts at most
  12 hours, or until the trust ends on a trusted device (section 7); the relay refuses a foreign `Origin` on a
  state-changing request (also section 7); the matching code binds the joining device's key (section 5). What does
  not: while a machine cookie lives (12 hours, or a trusted device's seven days) a script in one machine's page
  can drive every other machine the same browser opened. Whether DSH pages of two machines collide in the shared
  `localStorage` or IndexedDB was not checked against the real DSH client. A separate origin per machine
  (`<machine-id>.<domain>`) returns when there is a domain name; passkeys turn on with it (section 3).
- **The web app speaks Chinese unless the reader chooses English; its theme is the system's unless the reader
  chooses** (2026-12-06, [the record](implement/ui-language-theme-2026-12-06.md); Chinese as the default is the
  owner's decision of the same day).
  The Hub serves one build. Every text of the app is looked up in an English and a Simplified Chinese dictionary
  (`apps/web/src/locales`), the choice kept in the browser under `drc.locale`; the light or dark palette is DSH's token
  set, hung on `body[data-ds-dark-theme]` and kept under `drc.theme`. Language and appearance settings are available
  from the account control and before sign-in. Appearance can be set back to Follow system. Changes take effect
  immediately and are shared between the Hub's open tabs through the
  `storage` event; the Hub reads neither. A classic script,
  `assets/theme-init.js`, applies the stored theme before the first paint, because the CSP admits no inline script.
  The Hub serves it, like the index, `no-cache`; a hashed asset name (Vite's `index-<hash>.js`) alone is a year
  `immutable` (`crates/hub/src/web.rs`).
- **The Hub is an authority, not only a reader** (R8 of the flow review). Every request a gate makes on the
  Hub's behalf carries the owner's private header, and a gate executes every `open` the Hub sends. A compromised
  Hub, or a Hub bug that sends an `open` for a machine the browser may not use, is owner access to every joined
  machine, where DSH runs agents and tools. End-to-end encryption of the page would not change this; only a
  machine-side check of a credential the Hub cannot mint would, and that is not built. The Hub's host, its
  database and its binary are therefore guarded like the machines themselves.

## 3. Sign-in

Accounts sign in on the web only (2026-12-05, [the record](implement/hub-admin-2026-12-05.md)): the session is the
cookie, and no route or hello takes an account token any more. The first account of a Hub is its **administrator**:
an account created while no administrator exists becomes one, under a transaction-scoped advisory lock so two
accounts created at once on an empty Hub make one administrator. An administrator manages the accounts on the web
(the Users page, the table below); the flag decides who manages accounts, never what an account may do on a machine
(section 6 has no levels). On the Hub host the same is `dsh-remote-hub account add <name> [passkey|password]`, which prints a
one-time invitation URL (15 minutes) at which the browser registers a passkey or the person sets the account's password, and
`account password`, `account totp <name> [--clear]` (the two-step state as JSON, never the secret; `--clear`
resets it),
`account admin <name> [--off]` and `account delete <name>` (JSON on stdout; passwords from the terminal or stdin).
The command line runs in its own process: in the transaction of a deletion, a disable or a session revoke it NOTIFYs
the PostgreSQL channel `hub_events`, and the running Hub ends those sessions' streams and machine cookies and closes
the removed machines' tunnels as if it had made the change itself (`crates/hub/src/hub_events.rs`, 2026-12-05); the
access a deletion ends on a shared machine goes through the grant channel, which tells its gate `access-revoked`. A
notification lost while the Hub was down delays nothing that decides access: every request reads the tables.

Passkeys need a public origin whose host is a domain name (a subdomain is enough): browsers refuse an IP literal
as the relying party id. On an IP origin the Hub starts with them off, their routes answer 503, `whoami` and the
administrator's account list carry `"passkeysAvailable": false`, and the web offers the authenticator app alone and
says that a domain name turns passkeys on. `account add` on an IP origin says so; its JSON carries `"passkeys": false` and
`"passwordSet"` (R12 of the flow review).

An invitation's method (2026-12-06, [the record](implement/invitation-method-2026-12-06.md)): the issuer chooses per link what it
does. A passkey invitation registers a passkey, as every invitation did before; a password invitation lets the person set the
account's password at the link, which is the way in on a Hub at an IP address. The default is the one the Hub can use
(`InvitationMethod::or_default`): a passkey where `passkeysAvailable` is true, else a password; a passkey link asked for on a
Hub without passkeys is refused 503 before the proof. Both live 15 minutes and answer once, and neither works for the other
purpose. The page that opens a link asks `POST /api/v0/invitation` what it does (the token in a body: a proxy's access log
keeps query strings). The schema keeps the method in
`account_invitations.method` (migration `0002`, the first after the baseline: the rows before it are passkey invitations).

| Flow | Route | Rule |
| --- | --- | --- |
| Password with TOTP | `POST /api/v0/login { account, password, totp?, keepSignedIn? }`, body at most 4 KiB; a `client` other than `web` is 400 `invalid_request`, and the answer sets the cookie and carries no token | Argon2id (64 MiB, t = 3, p = 1), at most 4 computations at once, 10 attempts per minute per address, lockout after 5 failures, a password of at least 12 characters. TOTP on and no code: 401 `totp_required`, not counted; a wrong or replayed code: 401 `totp_wrong`, counted. TOTP is RFC 6238 (HMAC-SHA1, 30-second steps, 6 digits, one step either side, no replay): `POST /api/v0/totp/setup` answers a 20-byte base32 secret and its `otpauth://` URI once, `/api/v0/totp/verify` turns it on with the first code, `/api/v0/totp/disable` turns it off. The secret reaches the owner once, here, and is sealed before it is stored (section 10) |
| Passkey | `GET /api/v0/webauthn/options`, `POST /api/v0/webauthn/verify` | A sign-in with no code. Discoverable credentials, a resident key and user verification are required. Registration goes through an invitation of the passkey method (`POST /api/v0/invitations` for the signed-in account, the administrator's `/api/v0/admin/accounts/<name>/invitation { method?: "passkey" }`, then `/api/v0/webauthn/register/options` and `/register`). `DELETE /api/v0/passkeys/{id}` removes one of the signed-in account's own passkeys after a single-use proof (403 `proof_required`): 404 `not_found` for a passkey of another account, 409 `passkey_last` while it is the last way to sign in (no other passkey, and not the password with two-step sign-in on; 2026-12-06). On an IP origin the WebAuthn routes answer 503 (above) |
| Password invitation | `POST /api/v0/invitation { account, invitation }` and `POST /api/v0/invitation/password { account, invitation, password }`, bodies at most 4 KiB, the Origin checked | No cookie: the invitation is the credential, sent in a body (never in a query string, which a proxy's access log keeps). The first answers `{ method, expiresAt }` for a live link of either method. The second: a live password invitation of that account answers once - the Argon2id hash replaces the password (the policy of the login row), the lockout resets, every live session of the account ends, and the invitation is consumed in the same transaction. Otherwise 403 `invitation_invalid`: unknown, spent, expired, another account's, a passkey link, or an unknown or disabled account (nothing tells which names exist) |
| Own password | `POST /api/v0/account/password { password }` | A single-use proof; at least 12 characters. The lockout resets and every other session of the account ends (its machine pages and streams close); this one stays. Answers `{ otherSessionsEnded }` |
| Administrator | `GET /api/v0/admin/accounts`; `POST /api/v0/admin/accounts { account, password?, invitation? }`; `POST /api/v0/admin/accounts/<name>/password`, `/second-factor/reset`, `/invitation { method? }`, `/admin { admin }`, `/delete` | A member gets 403 `admin_required`. The request is checked first (400 `invalid_request`, 409 `account_exists`, 404 `account_not_found`, 409 `own_account`: the administrator's own account is changed on Sign-in security), then a single-use proof. A new account gets an invitation of the asked method (a password one by default without passkeys) and the password when one is given. Overwriting a password and resetting the second factor (two-step sign-in off, every passkey deleted) end the account's sessions. Deleting an account ends its sessions and removes the machines only it reaches (their allowlist rows, accesses and join tickets; their tunnels close), while a machine another account holds stays; the deletion holds the lock of every machine it reaches, the one a grant and a join take, so an access granted to another account at the same moment keeps the machine (2026-12-05). The Hub keeps at least one administrator, a disabled one counted: 409 `last_admin` |
| Own sessions | `GET /api/v0/account/sessions`; `DELETE /api/v0/account/sessions/<id>`; `DELETE /api/v0/account/sessions` (both the Origin checked) | The list: the live sessions of the signed-in account, `current` naming the asking one (the browser's User-Agent excerpt, `signInIp`, `lastIp`, the times, `trustedUntilMs`); the addresses are labels for the eye, never a credential. The end by id takes no proof: 204, 404 `not_found` for an id that is none of this account's live sessions, 409 `current_session` for the asking session itself, 400 `invalid_request` for an id that is not 64 hex characters (2026-12-16). The same path with no id ends every other live session at once, the asking one staying: 200 `{ ended }` with a `session.revoked` record for each (2026-12-16, later the same day) |

Sessions (`crates/hub/src/sessions.rs`): the cookie `drc_session` (`__Host-drc_session` on https), HttpOnly,
SameSite = Strict, Secure on https; 256 bits, of which only the SHA-256 is stored; 12 hours, or 30 days with
"Keep me signed in"; no idle timeout; rows pruned after `DRC_PG_RETENTION_DAYS`. A session whose device is trusted
lives until the trust's end and 12 hours more, unless it already ends later (2026-12-16). Each row keeps the address
of its sign-in and the latest address a request of it came from, for the account to tell its sessions apart (the
command line's `account sessions`, and `GET /api/v0/account/sessions`); neither is a credential. Two rules sit on a session:

- **Second-factor lock.** A session of an account with neither TOTP nor a passkey gets 403 `second_factor_required`
  everywhere but `whoami`, `logout`, `login`, the `totp` routes and the passkey sign-in: the machine enter, the ticket
  and the relay refuse alike. Whoever logs in first after an account is created enrolls its TOTP.
- **Fresh proof.** Opening a machine, renewing or giving up an access, revoking a machine, issuing a passkey
  invitation, removing a passkey, turning two-step sign-in off, setting up an authenticator while a passkey is the account's factor,
  changing the account's own password and every administrator change ask for the second factor again, from the same
  address (the invitation and the factor changes since 2026-12-04, R1 of
  [the flow review](designs/gateway-flow-2026-12-04/2026-12-04-gateway-flow-findings.md)): `POST /api/v0/prove { code }` or `{ assertion }` (the challenge
  of `GET /api/v0/prove/options`). With `remember` false the proof is single-use, spent by the next gated action,
  and lapses after 60 seconds; with `remember` true the device is trusted for seven days, from the address that
  proved (2026-12-16, [the record](implement/hub-trusted-device-2026-12-16.md); ten minutes until then). The
  invitation, the two factor changes, the password and the administrator changes take a single-use proof only (the
  owner's Q1, extended on 2026-12-05): a trust does not cover handing out a factor or a credential, and
  the web asks for each one with no "remember" box. A sign-in that verified a second factor (the code of a
  password sign-in, or a passkey) is the new session's proof for one Open within 60 seconds, from the sign-in's
  address, and for nothing else; `whoami.signInProofUntil` reports it until an Open spends it, and the web then opens
  without the dialog (2026-12-15, [the record](implement/hub-sign-in-proof-2026-12-15.md): the code the sign-in took
  cannot be entered again, so the first Open used to wait for the next one). Proofs live in memory, so a Hub
  restart asks again; a trust lives with the session's row (`account_sessions.trusted_until`, `trusted_ip`,
  migration `0006`), so a restart does not, and it ends with the row (a logout, an expiry, a password change, a
  disabled account, the account ending the session). `whoami.rememberedProofUntil` reports it while it covers the
  request's address; the prove answer sends the session cookie again with the longer life. The account sees its
  sessions on the Sign-in security page and ends another of them (`DELETE /api/v0/account/sessions/<id>`: 204,
  no proof, audited as `session.revoked`; 404 `not_found` for any other id, 409 `current_session` for its own),
  every other of them at once (`DELETE /api/v0/account/sessions`: 200 `{ ended }`), and its own by signing out,
  from the shell or from the row; that is the way out of a trust given on a device that should not have one.
  Without one: 403 `proof_required`.

A change of an account's credentials (a new password, set by the account or an administrator; a second factor reset;
the account disabled) moves its `credential_epoch` in the same transaction that ends its sessions, and a login mints
its session only while the epoch still reads what the login read before it checked the password (2026-12-05): a
login that proved the old password leaves no session behind the change, and answers as a wrong password.

## 4. The Hello and Admission

The first frame of a `/tunnel` WebSocket is the signed hello of `crates/drc-protocol`:
`{"t":"hello","role":"host","deviceId","name","room","auth","caps":["drc.pagetunnel.v0"],"join":{"ticket"}}`.
`auth` carries a key id, the Ed25519 verifying key `pub`, a 32-byte `nonce`, `ts` in milliseconds and `sig`, the
signature over the canonical statement of `deviceId`, `nonce`, `role`, `room` and `ts` (and `session`, when present:
the statement keeps it, but a hello that carries `auth.session` is refused in both admission modes, `unauthorized`
with 1008, since accounts sign in on the web only; the refusal comes before a join ticket in the same hello is
looked at, so it spends none). Both gates send the fixed `Home` as `room`, and the Hub reads the
member nowhere but in the signature: a device id pins one key whatever value it names.
Rust (`crates/drc-client-core`) and TypeScript (`packages/drc-client-ts`) sign the same statement, checked against
the fixed vectors under `crates/drc-protocol/tests/vectors/`. The device key is `identity.json`: in the plugin's directory of
the DSH data dir the gate library writes it, and the Rust gate writes its own in its device key directory, with the same
`dsh-<12 hex>` device id and Ed25519 signing seed under other member names (`device_id`, `sign_seed`); neither gate reads the
other's file.

The Hub (`crates/hub/src/auth.rs`, `conn.rs`, `hub.rs`) checks:

1. Shape and encodings; `ts` within 5 minutes of the Hub clock; the signature under the presented key.
2. Admission, `HUB_ADMISSION`. Closed (the default): the hello is admitted only as a key on the allowlist
   (`device_allowlist`, one live row per device id), verified under exactly the listed key; a different key under a
   listed id is a changed key. Open: every hello joins without a proof, with a start-up warning.
3. The pin and the replay rule: the key pinned for a `deviceId` must match, and a nonce seen before is
   refused; both close the socket with 1008 and the reason.
4. For a gate: `role` is `host` and `caps` names `drc.pagetunnel.v0`.

A refused hello gets `{"t":"error","code","message"}` (`bad_message`, `already_hello`, `no_hello`, `room_required`,
`unauthorized`) and the socket closes with 1008. A hello the Hub cannot decide because PostgreSQL does not answer
is not refused: the socket closes with 1013 `store_unavailable` and no frame, and the gate tries again (R4 of the
flow review); the store's error stays in the Hub's log. An admitted hello gets `welcome` with its connection id; the
Hub tells a connection of no other connection.

## 5. Joining a Machine

1. On the Hub's `/add` page a signed-in account with a second factor issues a join ticket (`POST /api/v0/machines/join`):
   32 random bytes, 15 minutes, one use, stored hashed, bound to the account. The link is
   `<origin>/add#ticket=<t>` (a gate ignores the link's other parameters); the answer adds a `joinId`
   that names the pending row of this ticket.
   The link carries no code: the matching code binds the ticket and the key of the device that takes it (step 4).
2. The user pastes the link on the plugin's page. A Hub on another machine is reached over TLS only (2026-12-05):
   the plugin, the gate library and the Rust gate refuse an `http://` or `ws://` link or Hub address unless its host is
   this machine (`localhost`, 127.0.0.0/8, `::1`). The gate dials `<hub>/tunnel` and sends the hello with
   `join.ticket`. One conditional update takes the ticket (two gates with the same ticket get one registration),
   registers the device key on the allowlist with the issuing account as `added_by`, and grants nothing
   yet. The take and the registration are one transaction, under the machine's lock (section 3, the deletion of an
   account). A bad, used or expired ticket closes with 1008
   `bad_join_ticket`, which the gate treats as terminal; a store that does not answer closes with 1013
   `store_unavailable`, spends nothing, and the gate joins again with the same ticket.
3. The Hub answers `welcome`; the gate sends `{"t":"machine","id","name","capabilities"}` and the Hub answers
   `{"t":"tunnel-ready","heartbeatMs":15000,"maxStreams":256,"maxHeaderBytes":65536,"maxDataBytes":1048576}`.
4. Both pages show the matching code: the first 3 bytes of `SHA-256("drc-match-code/1" || SHA-256(ticket) || device
   public key)` modulo 10^6, which the gate computes from its own key and the Hub from the key the hello carried
   ([the vectors](../crates/page-tunnel/vectors/match-code-v0.json)). A device that took a leaked link shows another
   code than the account's own machine, so the comparison is what refuses it. The account confirms within 15 minutes
   (`POST /api/v0/machines/join/confirm { machineId, matchCode, days? }`) and the access is created with the chosen
   lifetime: 7, 30, 90 (the default), 365 days or never; the Hub sends `{"t":"machine-confirmed","grantExpiresAtMs":<ms or null>}`.
   A reject (`/api/v0/machines/join/reject`) removes the machine and its allowlist row and closes its tunnel.
5. The plugin pins the Hub's `/tunnel` URL (`hub-pin.json`, trust on first use: a signed welcome is not built);
   on a later start against another Hub it stops in `hub-changed` and connects nowhere. Before the first dial the
   plugin page names the Hub's origin and the person confirms it ("full control of this DSH"); a link for another
   Hub than the configured `hubUrl` is refused.

`dsh-remote-hub machine grant|revoke <machine-id> <account>` writes a grant from the Hub host; the running Hub reads
the newest row of a pair on every relayed request. There are no permission levels: an access lets the account do
everything the DSH owner can do on that machine.

## 6. The Page Tunnel

One outbound WebSocket per machine carries the browser's HTTP and WebSocket streams, multiplexed. The contract is
[page-tunnel-v0.md](../protocol/page-tunnel-v0.md); the codec is `crates/page-tunnel`, shared by the Hub and the
Rust gate and ported in `packages/drc-gate/src/codec`.

- Text frames: hello and welcome (section 4), then `machine`, `tunnel-ready`, `machine-confirmed`, `machine-leave`,
  `access-revoked` and `revoke-access`.
- Binary frames (a type byte, a u32 stream id, the payload): `open` (Hub to gate: method, path and query, headers),
  `head` (gate to Hub: status and headers), `data` (body chunks and WebSocket messages, both ways), `end`, `close`
  (`revoked`, `aborted`, `limit`, `upstream_error`), `credit`, `ping`, `pong`. Each stream direction starts with
  1 MiB of credit; the receiver grants more once half is consumed.
- Heartbeat: a `ping` every 15 seconds and a `pong` within two, else 1008. The gate reopens the tunnel with backoff
  (1 s, doubling, capped at 30 s). Every stream dies with the tunnel; one tunnel per machine id.

Routing on the Hub's own origin:

- `GET /m/<machine-id>` without the slash is 308 to `/m/<machine-id>/`: the page's relative URLs need it.
- Under `/m/<machine-id>/` the Hub strips the prefix and relays path and query to the machine. DSH's `set-cookie` is
  dropped, a `Location` that starts with `/` gets the prefix, and framing is made consistent. The page body is never
  rewritten. A WebSocket upgrade (DSH's event stream) is a `head` with status 101, then one `data` frame per message.
- A request of an open machine page for a path that is not one of the Hub's own files (a 404, or the web
  app's page for an address-bar route) goes back under that machine with a 307 when its `Referer` names the
  page under the Hub's public origin: a plugin that counts its paths from the root asks there. The browser
  asks again with the machine cookie and the relay's checks apply as to any request of the page. A
  navigation is never sent back: it gets the Hub's page, the machine list a refused navigation lands on
  among them. The Hub's files, its root page, its API and its tunnel stay the Hub's
  ([the record](implement/plugin-page-under-hub-2026-12-04.md)).
- On the machine the gate makes the same request to DSH's loopback listener with `host`, `origin` and `referer`
  rewritten to the loopback authority, under an owner credential: the Rust gate mints DSH's official cookie from the
  launch line. On DSH 0.2.3-alpha and later the plugin's library sets the private header
  `x-dsh-remote-computer-gate` (32 random bytes per Host process), which the authentication provider the
  plugin registered with DSH turns into the owner Peer for that exact header only. The installed runtime
  0.2.2-rc.5 has no registry (2026-12-04), so there the plugin asks the connection service for the launch
  URL (`connection.authenticatedUrl()`), mints DSH's official cookie from it in memory and stamps the
  gate's requests with it; the token reaches no file, argument, environment variable or log.

## 7. Opening a Machine: Enter Ticket and Machine Cookie

1. `GET /api/v0/machines/<id>/enter` checks the Hub session, the second factor, a live proof, the access and its
   expiry, and that the machine is online; it answers a navigation 303 to `<public origin>/m/<id>/?ticket=<t>` and
   takes the proof (a trusted device spends nothing; otherwise a single-use proof is spent, and only without one
   the sign-in's, so what may be left behind opens one machine at most).
   Any other request is the web client's ask before it navigates (a `fetch` that keeps the JSON of
   a refusal): 204, with no ticket and no proof taken, so a single-use proof yields one ticket (2026-12-04,
   [the record](implement/hub-enter-proof-2026-12-04.md)).
2. The ticket lasts 60 seconds, is single-use, and is bound to the machine, the Hub session and the client address.
   The Hub redeems it itself on `GET /m/<id>/?ticket=<t>` (403 `bad_ticket` when spent, stale, issued for another
   machine or presented under another session; 403 `ip_changed` from another address), sets `drc_machine_session`
   (`Path=/m/<id>/`, HttpOnly, SameSite = Lax, Secure on https) and answers 303 to `/m/<id>/`.
3. The machine cookie lives as long as the Hub session it names and at most 12 hours (2026-12-04, Q3 of the flow
   review; on a trusted device until the trust ends instead, 2026-12-16, so a page stays open for the week; the Hub
   checks the end itself, 401 `unauthenticated`; a WebSocket or a streamed answer opened before it
   closes within 5 seconds of it, 2026-12-05)
   and, being in the Hub's memory, ends at a Hub restart
   (401 `unauthenticated`). Its path is the machine's, so two machines can be open in two tabs.

Every relayed request is checked again. First, before any lookup, a request that can change state (any method but
GET and HEAD, or a WebSocket upgrade) whose `Origin` is sent and is not the public origin gets 403
`origin_not_allowed` (Q7 of the flow review): behind the gate DSH's own Origin check no longer sees the browser's
origin. Then the machine cookie (401 `unauthenticated`, 403 `ip_changed`), the second factor (403 `second_factor_required`), the access (403 `forbidden` with no row, 403
`access_revoked` for a revoked row, 403 `grant_expired` until a renewal through `POST /api/v0/machines/<id>/renew`,
which needs a proof) and the machine being online (503 `machine_offline`, 503 `machine_busy` at the stream limit). A
stream the Hub closed for a revocation answers 403 `access_revoked`; other closes by the machine are 502 `machine_aborted`.
A stream that is already open lives no longer than what admitted it (2026-12-05): every 5 seconds the Hub closes, with
`revoked`, the streams whose machine cookie has ended, and those whose access has ended unless the grant, read again,
was renewed, in which case their end moves with it ([the record](implement/hub-stream-expiry-2026-12-05.md)).

These refusals are JSON for the page's own requests. A page navigation that the Hub refuses on its own behalf - on
the relay, the ticket redemption or the enter route - is 303 to `/machines?machine=<id>&reason=<code>` instead (Q8 of
the flow review, 2026-12-04): a reload after a Hub restart, a network change or the end of the machine cookie lands on the
machine list, which says why in a fixed sentence per known code and drops the query. A navigation is
`Sec-Fetch-Mode: navigate`, or, from a browser that sends no fetch metadata, a GET without `Upgrade` whose `Accept`
names `text/html`. DSH's own answers are never turned (a 404 of the machine stays a 404), and neither are the Origin
refusal above and a path that names no machine (404 `not_a_machine`).

## 8. Revocation

Each side can revoke the other's credentials ([the final plan](designs/gateway-final-2026-12-03.md), section 8).

| Direction | How | Effect |
| --- | --- | --- |
| Hub, an account's access | `POST /api/v0/machines/<id>/grant/revoke` (the account's own, with a proof); `dsh-remote-hub machine revoke` | The row stays as a tombstone: 403 `access_revoked`, never `forbidden`, and nothing renews it; the account's streams close and the gate is told `{"t":"access-revoked","account","name"}` |
| Hub, the machine | `POST /api/v0/machines/<id>/revoke` with a proof, by the registering account or any account holding an access | The device key leaves the allowlist, every access is deleted, the tunnel closes with 1008 `machine_revoked`; the gate deletes its pin and key and does not reconnect |
| Machine, an account's access | The gate sends `{"t":"revoke-access","account"}` | The same removal; the Hub answers `access-revoked` once the access is gone |
| Machine, itself | The gate sends `{"t":"machine-leave"}` (the plugin's **Leave this Hub**) | Every access and the registration go; the tunnel closes with 1008 `machine_left` |

The Rust gate takes the machine-side commands on its control channel (stdin, one per line: `revoke-access <account id>`,
`leave`; a line asked while the tunnel is down goes out first at the next `tunnel-ready`) and exits 3 after
`machine_revoked` and 4 after `machine_left`. A revocation holds when the Hub applies it: a machine that cannot reach
the Hub cannot revoke until it reconnects. It stops new requests and does not erase what a page already showed.

## 9. The Machine Side

Two gates implement the machine side: the Rust binary `dsh-gate` (`crates/gate`) and the TypeScript library
(`packages/drc-gate`) that the DSH plugin bundles, a port of the first on the same codec vectors.

- `dsh-gate start --name <n> --hub <url> --device-key <dir or identity.json> [-- DSH and its arguments]`
  launches DSH, mints the official
  cookie from its launch line and serves the tunnel until DSH exits (`--upstream <addr> --token-file <file>`
  attaches to a running DSH). `dsh-gate join <link or ticket> ...` is `start` with a join
  ticket; `dsh-gate proxy` serves the loopback reverse proxy alone. Diagnostics go to stderr; the launch token reaches
  no output. Exit codes: 0 a clean stop, 1 DSH exited or the tunnel failed, 2 a usage or setup error, 3 revoked, 4 left.
- The plugin (`packages/dsh-plugin`) has a Host half and a page. The Host half reads its configuration (`enabled`,
  `hubUrl`, `machineName`), runs the gate library, admits the gate's loopback requests (`host/loopback-admission.ts`) and
  answers `/api/dsh-remote-computer/status`, `/join`, `/name` and `/leave` on this DSH's web server, each behind the
  marker header `x-dsh-remote-computer: 1` and the server's own Origin. `/join` answers 409 with the Hub's origin
  (`confirmHub`) until the call carries it back as `hubOrigin`, and 400 for a link of another Hub than `hubUrl`. Its files in `<DSH home>/drc/`:
  `identity.json`, `hub-pin.json`, `pending-join.json` (a link not yet spent), `machine.json` (the name and the Hub).
- The page shows the state in plain words (`idle`, `connecting`, `joined`, `bad-ticket`, `hub-changed`, `revoked`,
  `offline`, `stopped`, `no-web-server`), the matching code until the Hub confirms, the accounts whose access the
  Hub removed (`access-revoked`), the name field and **Leave this Hub**. The plugin's lifecycle is the DSH Host's:
  when the Host exits the machine is offline.
- The page's words are DSH's to choose (2026-12-06, [the record](implement/ui-language-theme-2026-12-06.md)).
  Every text of the Remote Computer page, its two dialogs and the row's **Configure** page is looked up through
  DSH's `locale` service (`@deepseek-ai/dsh-client-locale`) in the namespace `dsh-remote-computer`, whose English
  and Chinese tables the plugin registers. Chinese when DSH is set to Chinese, English for every other language,
  dates in that language, and a change made in DSH's Settings reaches the page at once; the theme is whatever DSH's
  shell applies, since the page draws with the same atoms. The plugin reads the service lazily, when its page first
  asks for a text: cordis has no optional `inject`, and a service need not be active when a later plugin's client
  starts. Where DSH has no such service the page speaks English and logs that once.
- The workspace folder picker (owner decision of 2026-12-05, [the record](implement/plugin-folder-picker-2026-12-05.md)).
  DSH's auto picker chooses once at boot, and on Windows or macOS with a loopback bind it mounts the native
  picker, whose system dialog opens on the machine's screen; through the Hub the gate reaches DSH on loopback, so
  a remote *Add workspace* would open a dialog nobody at the browser sees. While the row's volatile switch
  `browseDirectoryPicker` is on (the default), the plugin removes the native pair from the Loader's in-memory root
  tree and mounts DSH's browse pair there, which lists the machine's folders in the page; off removes the browse
  pair and restarts the auto entry. The profile's files are never written. The switch is applied on
  `app-boot/config-reload`, after DSH's settings write settled and passed its activation check; when the plugin
  itself starts in a running DSH, its activation awaits the first swap. The switch is a card on the Remote
  Computer page, written through DSH's `configForms` service, and the same card is the row's **Configure** page
  (`plugins.row.config`), because DSH 0.2.2-rc.5 draws no form for a third-party row. `folderPicker` in the
  status document reports what serves a pick.
- Revocation in the TypeScript library: 1008 `machine_revoked` ends the gate in `revoked` (the pin and the key are
  deleted, no reconnect; the plugin deletes its own files as on Leave), `access-revoked` is reported, and
  `revokeAccess(account)` sends `revoke-access`. The plugin page offers no per-account revocation: no frame lists
  the accounts that hold an access, and the Hub's pages show no account ids; **Leave this Hub** removes them all.

## 10. Storage

With `DRC_PG_URL` the Hub applies its migrations under `crates/hub/migrations/` (one baseline, `0001_init.sql`; `0002` gives
an invitation its method, `0003` the persisted machine names, `0004` the traffic totals and `0005` the hourly buckets; a
database remembers their checksums, so a binary older than an applied migration does not start against it), and uses:
`accounts` (the Argon2id hash, the lockout state, the authenticator secret, sealed, the administrator flag, the credential epoch);
`account_sessions` (web cookie sessions); `passkeys` and `account_invitations` (with each invitation's method); `device_allowlist`;
`machine_grants` (an access with its expiry) and `machine_join_tickets`; `machines` (the announced name of a machine,
synced from the plugin); `traffic` and `traffic_buckets` (the per-account x machine totals and the hourly buckets, which
are kept 90 days); `devices` and `device_keys`, written through one bounded queue (1024 entries; a full queue drops the write and counts it on
`/healthz`); `audit_events`, the audit trail (2026-12-06, [the record](implement/hub-audit-2026-12-06.md)): appended
by the action that caused each event, never updated, its names copied in so a record outlives its account and
machine, a failed write counted on `/healthz` as `auditWritesFailed`, read in full by an administrator and in part by
each account.

An authenticator secret is never stored in clear (2026-12-06, [the record](implement/totp-sealed-2026-12-06.md)).
The Hub seals it with AES-256-GCM under a 32-byte key that lives in the file `DRC_SECRETS_KEY_FILE`, outside
the database: a random 96-bit nonce per sealing, the account's row id as additional data (a sealed value opens
for its own row only), the column holding `v1.` and the nonce and ciphertext as base64url. The key file is
created by the Hub when it does not exist and never rewritten; with PostgreSQL and no key file named the Hub
refuses to start; with another key it opens no secret, refuses every sign-in with a code (nothing falls back to
clear), keeps the state of a factor readable, and its start-up line counts the sealed rows the key does not open
(`unopenable=`);
the rows an earlier Hub left in clear are sealed once at start, each by a compare-and-swap. A database or a
dump of it therefore holds nothing that computes a code; who holds both the key file and a dump does, as who
holds the password hashes can guess a password.

The schema holds those tables and nothing else: the first version started from one baseline (2026-12-06,
[the record](implement/schema-baseline-2026-12-06.md)); migrations `0002` to `0005` add the columns and tables
above. From 0.1.0 on a change to the schema is a new migration
and no applied file is edited or removed: a live database holds the checksums of the migration files, so a table
the Hub stops using stays in place.

Tunnels, streams, machine sessions, enter tickets, proofs and WebAuthn challenges are in memory only. Without
`DRC_PG_URL` nothing persists, the login answers 503 and closed admission refuses every hello (a mode for unit tests).

## 11. Configuration

| Setting | Meaning |
| --- | --- |
| `DRC_PG_URL` | A `postgresql://` URL, from the environment or `.env` in the working directory (the Hub reads the keys it names there, one by one, and exports nothing). Enables persistence and accounts. Never printed |
| `DRC_SECRETS_KEY_FILE` | The file holding the key the Hub seals each authenticator secret under (section 10): 32 bytes as base64, read from the environment or `.env` the same way. Required with `DRC_PG_URL`; created with mode 0600 when it does not exist, never rewritten. Keep it with the database backups |
| `HUB_ADMISSION` | `open` or `closed` (the default), section 4; closed needs `DRC_PG_URL` |
| `DRC_PG_RETENTION_DAYS` | Session rows are pruned after this many days (default 30) |
| `DRC_AUDIT_RETENTION_DAYS` | Audit records are pruned after this many days (default 365; 0 keeps them) |
| `DSH_HUB_BIND`, `--bind` | Listen address (default `0.0.0.0:50590`) |
| `DSH_HUB_PUBLIC_ORIGIN`, `--public-origin` | The origin browsers reach the Hub at: the scope of the session cookie, the Origin boundary, the CSP and the WebAuthn relying party (default `http://127.0.0.1:50590`); cookies are Secure only for https |
| `DSH_HUB_PING_MS` | The heartbeat interval of the Hub connection state (default 20000 ms), logged at start-up; the page tunnel runs on the 15-second heartbeat that `tunnel-ready` announces |

The proxy must pass WebSockets, keep the `Host` header, set `X-Forwarded-Proto`, overwrite `X-Real-IP` and `X-Forwarded-For`,
allow the body size DSH's `/api` transport accepts, turn buffering off and allow long idle streams. The recipe
[deploy/hub-service.md](../deploy/hub-service.md) has not been executed on a target host.

## 12. Limits

| Where | Limit |
| --- | --- |
| Login | Body 4 KiB; the other credential bodies (passkey, TOTP, proof, join) 16 KiB; 10 attempts per minute per address; lockout after 5 failures; 4 Argon2id computations at once; a password of at least 12 characters |
| Hello | `ts` within 5 minutes; replay cache of 4096 nonces |
| Tunnel | 256 concurrent streams per tunnel; header JSON 64 KiB; one `data` frame 1 MiB; 1 MiB of initial credit per stream direction; machine announcement at most 16 KiB |
| Hub queues | 256 messages and 16 MiB queued per peer before it is disconnected; 128 queued items per stream and 1024 per gate |
| Event bus | 8 connections per account and 64 globally, 3 topics per connection, 10 subscribe requests a second, a 64 KiB send queue per subscriber and a 4 KiB uplink frame per message |
| Memory tables | 4096 enter tickets, 4096 proofs, 65 536 machine sessions, 1024 pending WebAuthn challenges, 4096 entries in the address table |
| A relayed body | Not under the Hub's body limit: it flows under the tunnel's credit, so the proxy's limit is the effective one |
| Sessions | 12 hours, or 30 days with "Keep me signed in"; a trusted device's session until the trust's end and 12 hours more (7 days 12 hours at most without "Keep me signed in"); the machine cookie at most 12 hours (a trusted device's: until the trust ends) and never past its session |

These are budgets written in code, not measured results: no load test has been run.

## 13. What Is Verified and What Is Not

**Covered by tests** (`node scripts/verify-all.mjs`): the Hub's unit tests and, with `DRC_PG_URL`, its PostgreSQL-backed
integration tests (`crates/hub/tests/`); the codecs against their golden vectors (`crates/page-tunnel/vectors/v0.json`,
`crates/drc-protocol/tests/vectors/hello.json`); the Rust gate; the TypeScript gate library against an in-process fake
Hub and a fake DSH; the plugin's 94 cases, among them its page's words (English without the locale service, one
registration, a language change at once, a service that appears after the plugin started, disposal with the plugin);
the web app's pure helpers, with the key and placeholder parity of its two dictionaries and the theme store.
The administrator, the own password, the end of account devices and token sessions and the join link
(2026-12-05) are covered by the Hub's integration tests on a scratch database, the Rust gate's tests and
the TypeScript suites ([the record](implement/hub-admin-2026-12-05.md)); so are the one allowlist row, one
pinned key and one connection per device id, with the five findings of the independent review fixed at the
same time ([the record](implement/hub-rooms-removed-2026-12-05.md)), and the audit trail of 2026-12-06 with
who may read it ([the record](implement/hub-audit-2026-12-06.md)).

**Verified by the local production simulation** ([the record](implement/gateway-local-sim-2026-12-03.md), 25 checks
passed on 2026-12-04): the Hub and the Rust gate behind nginx with a self-signed certificate on `https://localhost:8443`,
two gates and a fake DSH. Covered: the TLS path; page bytes identical to a direct request; relative requests under the
prefix in a real browser; the cookie paths of two machines; the 308; path tricks; the Origin check; the client address
behind the proxy; a 5 MiB upload; streamed answers; an idle WebSocket of three minutes; the first TOTP enrollment; the
enter ticket; the proof windows; access expiry; revocation in both directions.

**Walked in a browser on 2026-12-06** ([the record](implement/ui-language-theme-2026-12-06.md)), headless Chromium:
the web app's sign-in, locked, Sign-in security, Machines, Add a machine, Users and Activity pages in Chinese and in
English, light and dark, on a temporary Hub built from the tree (a scratch database, an IP origin, a password and an
authenticator code); and the Remote Computer page, the Hub confirmation dialog and the row's Configure page on a DSH
0.2.2-rc.5 test instance in both languages and both themes, the language changed while the page was open.

**Run on the owner's test server (2026-12-07 to 2026-12-16):** builds up to 0.1.10 were installed behind TLS; each
one started, `/healthz` answered 200 with PostgreSQL enabled, both host peers reconnected, the served app files
matched the built ones; the 0.1.8 build's sign-in page also drew the build's wordmark in a headless browser.
The records name what
was and was not driven there; the signed-in shell and the sidebar chord were not. It is a test deployment, not a
production one, and no address is published.

**Not exercised or not built:**

- OpenResty (nginx stood in), a private or self-signed Hub certificate that a gate must be told to trust (the gates
  of the 2026-12-04 real-DSH run dialled `ws://` on loopback). Passkeys on either origin. The real DSH ran through a
  Hub on 2026-12-04 on loopback only, without TLS: a Hub in WSL and real Hosts of the installed runtime on Windows
  ([the plugin record](implement/plugin-real-dsh-2026-12-04.md), [the proof record](implement/hub-enter-proof-2026-12-04.md));
  the simulation itself used a fake.
- The TypeScript gate library and the plugin against `access-revoked`, `revoke-access` and the terminal
  `machine_revoked` (section 9): not implemented there, not run. Load, memory and connection budgets.
- The 2026-12-05 changes on a running Hub: the Users and Sign-in security pages in a browser, and the tunnels a
  deleted account's machines close with (the tests check the rows).
- The plugin's folder picker through the Hub: on a DSH 0.2.2-rc.5 test instance opened directly, headless
  Chromium turned the panel's switch off and on, opened *Add workspace* in the in-page browser and opened the
  row's Configure page; the same was not done through the Hub, and macOS was not run.
- The language and theme walk in another browser than Chromium, the passkey pages in their on state (the Hub of the
  walk was on an IP origin), and a machine list with a machine in it.
- A signed Hub welcome (the pin is by URL), permission levels, per-account quotas and rate limits beyond the login
  limiter and the event bus's budgets, end-to-end encryption of the relayed page: designed as not built. A production
  deployment: the test server is not one.
