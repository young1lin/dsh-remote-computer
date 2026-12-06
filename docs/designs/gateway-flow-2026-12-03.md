# The gateway flow of 2026-12-03 (for review)

Status: this is the design as the owner settled it on 2026-12-03 between 16:00 and 20:50, with the
state of the code at the end of that day. A reviewer should read it next to
`protocol/page-tunnel-v0.md` (the wire contract) and the records under `docs/implement/`.
Section 6 says what is built, what is in flight and what is not built; section 7 lists the
questions the owner wants an outside reviewer to answer.

## 1. Goal

A user runs DSH (DeepSeek Harness) on several machines. From any other device, after signing in
to a Hub they run themselves, they open a machine's **official DSH web page, unchanged**, through
the Hub. The Hub owns accounts and authorization and relays bytes; it does not read them. The
machine joins with nothing but a DSH plugin and a one-time link; there is no command line, no
open port on the machine and no administrator grant command.

## 2. Actors

| Actor | Where it runs | What it holds |
| --- | --- | --- |
| Browser | the user's other device | the Hub session cookie (host-only on the Hub's Host), a per-browser device key, a FingerprintJS visitor id |
| Hub | a public server (HTTPS in production) | accounts (Argon2id), TOTP secrets, passkeys, sessions, Rooms, device allowlists, machine grants, one-time tickets, traffic counters |
| Plugin | inside the DSH Host process on the machine (`packages/dsh-plugin`, built on `packages/drc-gate`) | the machine's device key, the Hub pin, a per-process private header value |
| DSH web server | loopback on the machine (`http://127.0.0.1:<port>`) | its own cookie (minted from the per-process launch token, which no plugin can read) |

The wire between plugin and Hub is page-tunnel/0: one outbound WebSocket (`/tunnel`) carrying
multiplexed HTTP streams as binary frames.

## 3. The flow, step by step

### 3.1 Sign in (browser -> Hub)

1. Password + TOTP: `POST /api/v0/login { account, password, keepSignedIn?, totp?, fingerprint? }`.
   The password is verified first (Argon2id, a lockout ladder per IP); with TOTP on and no code the
   answer is 401 `totp_required` (not counted); a wrong or replayed code is 401 `totp_wrong`
   (counted). A passkey sign-in (`/api/v0/webauthn/options` + `/verify`) needs no code.
2. The web client gets a host-only HttpOnly cookie; the plugin gets a token instead.
3. Every request of an account without a second factor is refused except the nine routes that
   let it turn one on (whoami, logout, the four totp routes, login, passkey options and verify):
   the Hub answers 403 `second_factor_required`, `/tunnel` refuses the hello, the machine enter,
   ticket and relay gates refuse alike. **A second factor is a passkey or TOTP, whichever is on.**
   The first passkey is registered through an administrator's invitation link, never by a bare
   session, so a stolen session cannot add itself a passkey.

### 3.2 Add a machine (browser -> Hub)

4. `POST /api/v0/machines/join { name?, level? }` (CSRF + origin, second factor on) issues a
   **join ticket**: 32 random bytes, base64url, 15 minutes, one use, stored hashed, bound to the
   account, its Room and a grant level (`admin` by default). The answer is
   `{ ticket, url: <origin>/add#ticket=<t>&room=<Room>, expiresAt, room, matchCode }`; the
   page shows the link and a 6-digit **matching code** (the first 3 bytes of SHA-256 of the
   ticket as a decimal).

### 3.3 Join (plugin -> Hub)

5. The user installs the plugin, sets the Hub address under Plugins -> Configure, opens the
   plugin's "Remote Computer" page and pastes the whole link. The plugin parses it (ticket, Room,
   Hub origin), creates or loads the machine's **device key** (Ed25519, in the DSH data dir),
   opens the WebSocket to `<hub>/tunnel` and sends the standard signed hello (`role: host`,
   `caps: [drc.pagetunnel.v0]`, `join: { ticket }`).
6. The Hub takes the ticket with one conditional UPDATE (two plugins presenting the same ticket
   get exactly one registration), registers the device key on the Room's allowlist, grants the
   account at the ticket's level, and answers `welcome`, then the plugin sends its `machine`
   frame (name, capabilities) and the Hub answers `tunnel-ready`. An unknown, expired, used or
   other-Room ticket closes the socket with 1008 `bad_join_ticket` and registers nothing. The
   plugin pins the Hub's tunnel URL (`hub-pin.json`); a later start against another Hub stops in
   `hub-changed` until the user leaves and joins again. The plugin shows the same 6-digit code;
   the user compares it with the Hub page.
7. From now on the machine is **online** whenever its DSH Host runs (the plugin's lifecycle is the
   Host's: no service, no wake-on-lan). The Machines page lists it with the account's level.

### 3.4 Open a machine (browser -> Hub -> plugin -> DSH)

8. Clicking Open needs a **fresh proof**: a 6-digit code, or a passkey assertion
   (`GET /api/v0/prove/options`, `POST /api/v0/prove`). By default the proof is single-use
   (consumed by the next gated action, lapse after 60 s); a checkbox "Don't ask again for 10
   minutes" makes it a remembered proof for the session and the IP. Without one the Hub answers
   403 `proof_required` and the page asks in a dialog.
9. `GET /api/v0/machines/<id>/enter` checks: the Hub session, the second factor, the proof, the
   device's grant for the machine, the Room, the machine online; then answers 303 to
   `http://<machine-id>.<suffix>/?ticket=<one-time>` (development suffix `localhost`).
10. The machine Host redeems the ticket once (60 s), sets its own host-only cookie
    (`drc_machine_session`, bound to the Hub session and the IP of the enter) and answers 303
    `/`. **Every relayed request** re-resolves the Hub session: ended 401 `unauthenticated`,
    revoked device or grant 403 `device_revoked`, second factor off 403
    `second_factor_required`, another IP 403 `ip_changed`.
11. The Hub forwards the request as a page-tunnel stream; the plugin makes the same request to
    the loopback DSH server with **a private header** (`x-dsh-remote-computer-gate: <32 random
    bytes>`) that an authentication provider the plugin registered turns into an owner peer
    (the official extension point; the launch token itself is unreachable by design). Host,
    Origin and Referer are rewritten to the loopback origin; the answer streams back unchanged
    except `set-cookie` dropped and framing made consistent. WebSocket upgrades (the DSH event
    stream) are relayed too.

### 3.5 Devices, revocation, traffic

12. `GET /api/v0/devices` lists the account's browsers with their names (editable) and
    fingerprints; **revoking a device needs a fresh proof** like opening a machine. A revoked
    device's live streams are closed and its cookie fails on every Host.
13. The Hub counts the bytes it forwards per machine and per browser device (live speed as a
    5 s average, totals since connect, totals per day persisted), and shows them in the Hub.

## 4. Trust model

| Threat | Mitigation |
| --- | --- |
| A stolen Hub cookie | useless without a second factor on the account; and useless for opening a machine or revoking a device without a fresh proof; a machine cookie from another IP is refused |
| A stolen TOTP code (real-time phishing) | not prevented by TOTP; a passkey is the stronger factor and is offered everywhere TOTP is |
| Malware on the machine joining the user's machines to an attacker's Hub silently | needs the one-time link (issued only to a signed-in account with a second factor, single use, 15 min) and the user pasting it into that machine; the plugin pins its Hub, so repointing needs a new link and a leave |
| A stranger with a guessed ticket | 256-bit random, hashed at rest, single use, rate-uninteresting |
| A process on the machine talking to the loopback DSH server | it still needs DSH's own cookie; the plugin's header is a 32-byte secret that lives in process memory only |
| The Hub operator | reads everything in the first release (no end-to-end encryption of the page traffic); the Hub is the user's own server, HTTPS at its edge; E2E is a later line of work |
| Guessing a 6-digit matching code | the code is for humans to compare; it authorizes nothing |

## 5. Owner decisions of the day (the rules above come from these)

- 16:02 wrapper around the official DSH pages: own auth, relay, multi-machine; official pages raw.
- 17:18 two-step sign-in required before a machine can be opened; 19:37 required before **anything**
  but setting it up; 20:35 passkey **or** TOTP satisfies it.
- 19:47 the plugin way only: no command line and no administrator grant command joins a machine.
- 20:05 every open needs a fresh authenticator proof; a 10-minute window for the same device and IP;
  20:45 that window is opt-in (a checkbox), off by default.
- 20:05 a one-time link plus a matching code to join (a virus must not be able to join a machine
  silently); FingerprintJS ids and user-defined names for devices; 20:20 pin the Hub's key.
- 20:37 revoking a device needs the proof too.
- 20:47 the Hub measures per-device speed and traffic (bandwidth and quota are finite).

## 6. State of the code (end of 2026-12-03)

Built and committed on `main`: password + TOTP sign-in and the TOTP routes (`21fc508`, `486a8e2`);
the tunnel, the hand-off ticket and the Rust gate (`324e62e`, `e010917`, `5236b67`); the Hub pages
in the DSH design (`7d1dfca`, `22bc77d`); the TypeScript gate library (`fb81763`); the Rust gate's
join half (`ede7490`); this contract (`bf81740`, `e3392f9`).

In flight at the time of writing (uncommitted or being written): the Hub's second-factor lock, the
join ticket, the fresh proof (code or passkey, opt-in remember, IP binding), device fingerprints and
names, traffic counters; the rewritten plugin; the web's Add a machine page, the proof dialog, the
traffic page. **Not built:** a signed Hub welcome (the Hub has no identity key; the plugin pins the
tunnel URL instead), per-machine quotas and rate limits, end-to-end encryption of the relayed page,
the DSH page's own `/settings` rules for non-admin grants.

## 7. Questions for the reviewer

1. Is the fresh proof well placed? It gates **opening** a machine, not using an already open page:
   a page kept open after the window keeps working until the Hub session ends. Is that the right
   trade between strictness and usability, and should the relayed requests re-ask after some
   absolute time (an hour, a day)?
2. The proof is bound to session + IP. Mobile networks change IPs; is the owner right to accept
   re-proving on every change, and is a per-session proof without the IP a weaker but acceptable
   alternative?
3. A single-use proof lapses after 60 s and is consumed by the next gated action; the page proves
   and immediately navigates to `enter`. Any failure mode in that hand-off (a double click, a
   prefetch, a back navigation) that would consume the proof without opening the page?
4. The plugin authenticates its loopback requests with a private header that an authentication
   provider turns into an owner peer. The header is a process-memory secret; the DSH web server
   trusts it on every route once the plugin is loaded. What would you add (a per-request nonce, a
   loopback-only route, a narrower peer scope) without touching DSH itself?
5. Hub pinning by tunnel URL today (TOFU), signed welcome later: is TOFU acceptable for the first
   release given that the join link already comes from the signed-in Hub page over HTTPS?
6. The Hub sees the page traffic in clear in the first release. The owner accepts this for their own server; what
   is the smallest step towards end-to-end encryption that does not break the "official pages raw"
   rule?
7. The second-factor lock exempts nine routes. Is the invitation-based passkey registration safe
   to leave outside the lock, and should `GET /api/v0/passkeys` stay locked?
8. Anything in the one-time join that a malicious plugin on the **same** Hub could abuse (ticket
   exhaustion, allowlist flooding, registering keys for Rooms it does not belong to)?
