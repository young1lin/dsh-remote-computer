//! DSH Remote Computer Hub: the gateway line of 2026-12-03 (docs/designs/gateway-final-2026-12-03.md).
//!
//! One Hub serves the owner's browsers and the owner's machines: accounts with a second factor
//! (TOTP or a passkey), cookie sessions, a machine allowlist with grants, one-time join and
//! enter tickets, and the page tunnel (`/tunnel`, `/m/<machine-id>/`) through which the official
//! DSH page of a machine is reached on the Hub's own origin. Persistence is PostgreSQL via
//! `DRC_PG_URL`; without it the Hub keeps accounts and grants in memory. Everything a peer sends
//! is untrusted input.
//!
//! A tunnel gate's hello is the Hub's standard hello, so the hello credential and admission
//! rules are the Hub's; it relays nothing but the page tunnel.
//! - [`proto`]: the `drc-protocol` crate re-exported (the hello, its credential, the error codes).
//! - [`hub`]: the peer table and the hello credential rules (pure, lock-only,
//!   unit-tested), and the page tunnel registry the connection tasks share.
//! - [`conn`]: the hello handshake and admission of one connection (no business frames).
//! - [`dotenv`]: reads `DRC_PG_URL` from `.env` (nothing else is taken from the file).
//! - [`store`]: optional PostgreSQL persistence (accounts, device keys, grants, tickets);
//!   without `DRC_PG_URL` the Hub is purely in-memory.
//! - [`auth`]: verification of the hello credential (Ed25519 over a canonical statement);
//!   the Hub pins a device's key per `deviceId` on its first authenticated hello
//!   (`hub::Hub::join`, persisted in `device_keys`), refuses a changed key with 1008 and lets
//!   an authenticated hello replace the device's earlier connection.
//! - The Hub-served web client and account login: [`router`] is the HTTP
//!   surface (`/healthz`, `/tunnel`, `/api/v0/*`, `/m/<machine-id>/`, the web app) with the
//!   security headers and the Origin boundary; [`accounts`] holds Argon2id password hashes,
//!   the lockout ladder, the per-IP rate limit and the administrators (2026-12-05: the first
//!   account is one; an administrator creates and deletes accounts, overwrites a password,
//!   resets a second factor); [`sessions`] the cookie sessions (SHA-256 of the value only);
//!   [`web`] the web app embedded by `build.rs` from `apps/web/dist`.
//! - Admission (design hub-admission-2026-12-02): in closed mode a hello must prove a key on
//!   the device allowlist, else it is `unauthorized`, closes with 1008 and pins nothing
//!   (`conn::admit`). A hello that carries an account session (`hello.auth.session`) is refused
//!   in every mode: the token login of a plugin or a command line and the account devices it
//!   bound left on 2026-12-05 (`docs/implement/hub-admin-2026-12-05.md`). [`allowlist`] is the
//!   SSH-like device allowlist (a confirmed join or the Hub binary writes it).
//! - Passkeys on the web (design hub-admission-2026-12-02, section 2a): the web never accepts
//!   a password without a second factor. [`webauthn`] is the Hub as a WebAuthn relying party
//!   (webauthn-rs 0.6.2: discoverable credentials, user verification required, the RP id is the
//!   public origin's host), [`passkeys`] the credential rows and the one-time 15-minute
//!   invitations that bootstrap an account; `account add` issues the invitation, which registers
//!   a passkey or lets the person set a password at the link (the issuer's choice, 2026-12-06),
//!   and a password is otherwise set by the Hub command line, an administrator or the account.
//! - page-tunnel/0 (record `docs/implement/hub-tunnel-v0-2026-12-03.md`): [`tunnel`] is the Hub
//!   side of the official DSH page relayed through a machine's gate: the `/tunnel` WebSocket
//!   (the standard hello and its admission, the `machine` announcement, page-tunnel
//!   frames), the machine registry and every live stream inside `Hub`, and the path routing
//!   (`/m/<machine-id>/`, the final plan of 2026-12-03) of the router; [`machine_grants`] the
//!   access of an account to a machine - on or off, with an expiry; there are no permission
//!   levels (the owner's decision of 2026-12-03) - written by a confirmed join or the Hub command line.
//! - [`client_address`] the client address of a request: behind the TLS proxy (a loopback peer)
//!   `X-Real-IP` or the last hop of `X-Forwarded-For`, else the socket address alone.
//! - TOTP (2026-12-03, record `docs/implement/hub-totp-2026-12-03.md`): [`totp`] is RFC 6238
//!   (HMAC-SHA1, 30 s steps, 6 digits, one step of window, no replay) and the base32 of its
//!   secret; an account that turned it on needs a code with every password login of
//!   `POST /api/v0/login` (the passkey sign-in does not). The owner's rules of the same day
//!   (19:37, widened at 20:35): a second factor on - two-step sign-in, or a registered passkey -
//!   before the account does anything else. Every session of an account with neither is refused
//!   403 `second_factor_required` by the account routes that pair, list, invite or administer
//!   (`router::locked_session`) and by the machine enter / ticket / relay gates
//!   (`tunnel::relay::second_factor_gate`); `GET /api/v0/whoami` answers `totpEnabled`,
//!   `passkeys`, `secondFactorOn` and `admin` for the page.
//! - [`sealed`] keeps an authenticator secret out of the database (2026-12-06, the owner's
//!   decision): `accounts.totp_secret` holds the secret sealed with AES-256-GCM under the key
//!   of `DRC_SECRETS_KEY_FILE`. The Hub opens it to verify a code and shows it to its account
//!   once, at the set-up; nobody else gets it (the command line no longer has it), and an
//!   administrator resets the factor. An account may hold several passkeys (one per device)
//!   and removes one of them itself: `DELETE /api/v0/passkeys/{id}` after a single-use proof.
//! - [`proofs`] the fresh proof of a second factor (the owner's design review of 2026-12-03
//!   20:05, rules of 20:37 and 20:45): `POST /api/v0/prove` with `{ code }` or `{ assertion }`
//!   (the challenge of `GET /api/v0/prove/options`), `remember` opt-in - remembered for ten
//!   minutes, else single-use for sixty seconds - and opening or removing a machine asks for
//!   one from the same IP (a factor change, an invitation, a password change and every
//!   administrator action ask for a single-use one): 403 `proof_required` without it.
//!   [`machine_join`] the join ticket (2026-12-03, owner decision: one command with a pasted
//!   link instead of an administrator's grant command): `POST /api/v0/machines/join` issues one
//!   to a locked-in account (15 minutes, one use, hashed in `machine_join_tickets`), and a
//!   gate's hello that carries it registers its device key as a machine and grants nothing until the account confirms the matching code (`tunnel::socket`); an
//!   invalid ticket closes 1008 `bad_join_ticket`. Mutual revocation (the evening decisions):
//!   the Hub's `access-revoked` text frame, the gate's `revoke-access`, and 1008
//!   `machine_revoked` when the Hub revokes the machine.
//! - [`audit`] the audit trail (2026-12-06, record `docs/implement/hub-audit-2026-12-06.md`): one
//!   `audit_events` row per invitation, account change, sign-in, pairing, access change and
//!   machine connection, written by the action that caused it (a failed write never fails the
//!   action; `/healthz` counts them), kept `DRC_AUDIT_RETENTION_DAYS` (365 by default). An
//!   administrator reads every record (`GET /api/v0/admin/activity`), an account its own
//!   (`GET /api/v0/account/activity`).

pub mod accounts;
pub mod allowlist;
pub mod auth;
pub mod audit;
pub mod bus;
pub mod bus_ws;
pub mod client_address;
pub mod conn;
pub mod dotenv;
pub mod hub;
pub mod hub_events;
pub mod logging;
pub mod machine_grants;
pub mod machine_join;
pub mod machine_names;
pub mod proofs;
pub mod passkeys;
pub mod proto;
pub mod router;
pub mod sealed;
pub mod sessions;
pub mod store;
pub mod totp;
pub mod traffic;
pub mod traffic_sampler;
pub mod traffic_store;
pub mod tunnel;
pub mod web;
pub mod webauthn;