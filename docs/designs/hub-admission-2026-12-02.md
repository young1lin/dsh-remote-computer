# Hub admission: only signed-in accounts and allowlisted devices join a Room (design, 2026-12-02)

Owner decision 2026-12-02 (paraphrased from the chat): connecting to the Hub must require an account and
password, or the server must keep an SSH-like allowlist of device keys, so that only listed devices can connect;
today anyone who knows the Hub URL joins a Room, which is not acceptable. The web client is part of the
requirement.

Visual design set (compiled 2026-12-02, decisions Q1-Q6 waiting for the owner): [overview](hub-admission-2026-12-02/2026-12-02-hub-admission-overview.html) · [the flows as sequence diagrams](hub-admission-2026-12-02/2026-12-02-hub-admission-sequence.html). Sections 1 and 2 below are the floor; the four-layer target above them is proposed in the set and not approved yet.

Owning documents: [ARCHITECTURE.md](../ARCHITECTURE.md) (authorization), [FEATURES.md](../FEATURES.md) (the
feature list) and [page-tunnel-v0.md](../../protocol/page-tunnel-v0.md) (the connection: the signed hello, its
admission and the WebSocket route `/tunnel`). This file holds the reasoning the others summarize. Two
decisions of 2026-12-03 that this design works with are recorded elsewhere: an account needs a second factor
before it does anything but turning one on ([the flow](gateway-flow-2026-12-03.md), step 3.1), and the web
signs in with a password again, with TOTP as that login's second factor
([the record](../implement/hub-totp-2026-12-03.md)); that reverses Q3's "the web has no password" below.

## 1. Facts (read from the tree on 2026-12-02)

- A connection joins a Room at its `hello` (`crates/hub/src/conn.rs` on_hello, `crates/hub/src/auth.rs`,
  migration `0003_device_keys.sql`): a hello with an `auth` credential is verified (timestamp window, Ed25519
  signature over the canonical five-member statement) and the key is pinned on first use - trust on first use.
  A hello **without** a credential is admitted as `auth: false`. Nothing checks whether the device is known to
  the operator: anyone with the Hub URL joins the Room and appears in the roster.
- Accounts (uncommitted in the tree that day, `crates/hub/src/{accounts,sessions,router,web}.rs`, migration
  `0005_accounts.sql`): accounts with Argon2id passwords, lockout, `POST /api/v0/login` → a cookie session
  whose value is stored as SHA-256 only (`sessions.rs`), `/api/v0/whoami`, `/api/v0/logout`, the
  `account add` subcommand of the Hub binary. The WebSocket route `/tunnel` does not look at the session.
- The plugin signs its hello with the device key it keeps (`packages/drc-client-ts/src/shared/hello-auth.ts`);
  the Rust gate does the same (`crates/drc-client-core`).

## 2. Decisions (lead, 2026-12-02; reversible details state their reasoning)

**Admission is decided at the hello, before anything is pinned or listed.** A connection joins a Room only
when its hello proves one of two principals; otherwise the Hub answers `unauthorized` and closes with 1008
(the path a bad credential takes) and **pins nothing** - trust on first use ends for strangers.

- `account`: the hello carries a login token of an account of that Room (`auth.session`; the account session
  below).
- `device`: the hello's signing key is in the Room's device allowlist (the allowlist below).

**The account session, for clients without a browser cookie.** `POST /api/v0/login` takes a client kind:
`client: "web"` (the cookie is set), `client: "plugin"` or `"cli"` (the body answers `{ "session": "<token>", "account": "<name>", "expiresAt": <ms> }` and sets no cookie). The token
is the same session row (`sessions.rs`: random 32 bytes, stored hashed, lifetime by `keep`, revocable). The
plugin keeps it in its config next to the device key (file mode 600, never logged) and presents it as
`hello.auth.session`.

**The device allowlist, SSH-like.** Table `device_allowlist(room, device_id, public_key, label, added_at,
added_by, revoked_at NULL)`; the Hub binary gains `device allow --room R --device ID --key <base64url ed25519
public key> --label "lead-1"`, `device list --room R`, `device revoke --room R --device ID`. A hello whose
credential verifies under an allowlisted key (same device id, same key) is admitted as `device`; a different
key under the same device id is refused ("device key changed"). Only the Hub binary writes the allowlist
(the operator's admin path, like `authorized_keys`); the web shows it read-only and revokes sessions (the
devices decision below), never adds keys.

**Devices of an account.** A connection admitted as `account` binds its device key to the account:
`account_devices(account_id, room, device_id, public_key, client_kind, first_seen_at, last_seen_at,
revoked_at NULL)`. The account's Devices page lists them and "Revoke" ends their sessions and sets
`revoked_at`; a revoked device key is refused (`unauthorized`, "device revoked") until it signs in again
with a password (which re-enables it as a new device). One device key belongs to at most one account per Room.

*Implementation note (2026-12-02).* The plugin sends neither `Origin` nor cookie: its socket opens and the
hello goes through admission like any other (no proof, nothing joins, 1008).

**Mode and rollout.** Hub setting `admission = "open" | "closed"`, default **closed** (the owner's
requirement; secure by default). `open` keeps the behaviour before admission and logs a startup warning naming the setting. A Hub runs `open`
until the plugin login is deployed on it; its devices are then allowlisted or signed in and it switches to
`closed` as the live proof. Refusal text in closed mode: "this Hub admits signed-in accounts and allowlisted
devices only".

**Signed statement.** `auth.session` is part of the signed statement: the canonical statement has a sixth
member `session` (the token text) **only when the hello carries one**; a five-member statement remains valid.
This binds the token to the key that presents it, so a stolen token cannot enrol another key into the account.
Both signers (TS `hello-auth.ts`, Rust `drc-protocol`) and the vectors change together.

**Other Hub HTTP routes** (`/healthz` stays open; `/api/v0/*` already needs the cookie) are unchanged by this
design.

## 2a. Decisions taken by the owner on 2026-12-02 (visual set, section 05: all as recommended)

| Q | Decision |
| --- | --- |
| Q1 Scope | (a) The four layers are the target, staged: the floor, then passkeys and device certificates, then the network lock, then the device flow for clients without a browser. |
| Q3 Password | (a) The password login stays for the Hub command line only; the web has no password. (Reversed 2026-12-03 at the owner's request: the web signs in with account and password, TOTP as that login's second factor.) |
| Q4 Signers | (a) Any device that holds a certificate of the account may sign a new device's key; the owner confirms the fingerprint. |
| Q6 Clients without a browser | (a) The device flow: a code shown by the client, confirmed in the signed-in browser. |
| Q7 Several clients of one person | (a) By role: a controller-only web session needs the passkey alone; the network lock applies to devices that publish a computer and to terminals; a passkey-signed-in web session is a trusted signer. |

What this amends in the floor above (the floor keeps running; nothing is wasted):

- **The device allowlist becomes the signer set.** `device_allowlist` is kept as the table of trusted signing devices (who may sign a new key) rather than the list of admitted keys; the Hub binary's `device allow` keeps its shape and names a signer.
- **The account session becomes the certificate's first issuance.** The plugin no longer stores a long-lived session token: the first sign-in (the device flow) yields a 24 h certificate that the hello shows; until the device flow lands, the plugin uses the session token of the floor.
- **The signed statement gains the certificate.** `hello.auth` carries either the `session` member or a `cert` member (the Hub-signed statement of account, deviceId, Room, scopes, not-after); both are signed into the statement.
- **Q7 by role.** A web client that never publishes a computer is admitted by its passkey session alone; its device key is recorded in `account_devices` with client_kind `web` and no signer. A Host-capable device (the plugin with publishing on) needs a signer-signed key (the network lock) or the Hub command.
- **Admission never authorizes.** An account operates a Host only through the grant the Host confirmed, whatever account it belongs to, and the account name on a certificate is shown to the Host as information, not as a grant. The rule that a Hub-returned identity is not first-trust evidence stays unchanged; no open question is added.

## 3. Rejected options

- Account password in every hello: the password would sit in the plugin config and on every reconnect; a
  revocable token is the standard answer (the account session).
- Allowlist file re-read at startup (`authorized_keys` style): the Hub already has an admin binary and a
  database; a file adds a second source of truth. The binary subcommands keep the SSH feel (the device allowlist).
- Default `open` for compatibility: the owner's requirement is the opposite; a Hub runs `open` only until its
  clients can sign in (mode and rollout).

## 4. Tasks (dependency order; details in [the implementation record](../implement/hub-admission-2026-12-02.md))

| Task | Delivers | Depends on |
| --- | --- | --- |
| Hub | admission at the hello, allowlist table and subcommands, account_devices, the login client kinds, the signed `session` member, `closed` mode, Rust tests and vectors | the accounts in the tree |
| Plugin | sign in from the Hub card, the stored token, `auth.session` in both links, sign out, the refusal surfaces, unit tests | the Hub |
| Web | the Devices page with revoke, the refusal surfaces, a browser check on a local Hub | the Hub, the web app |
| Docs | ARCHITECTURE authorization and the feature list | with the Hub |

## 5. Verification the design needs

- Rust: a hello without proof in closed mode is `unauthorized` and pins nothing; a hello with a valid session
  token of an account of the Room joins and binds the device; a token of another Room is refused; an
  allowlisted key joins with no account; a revoked device is refused; a six-member statement verifies, a
  five-member one still does; the vectors cover both.
- Plugin: the Hub card shows the sign-in form when the Hub refuses with the admission text; after sign-in the
  link comes up; sign out drops the token and the link falls to the sign-in state.
- Live (a Hub in closed mode): the instances after `device allow` or sign-in are online; a fourth,
  unknown device is refused and never appears in a roster; the web logs in, lists its device, revokes it.
