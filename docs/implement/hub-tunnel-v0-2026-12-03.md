# Hub page tunnel v0 — implementation record (2026-12-03)

Part C of [the gateway design](../designs/gateway-final-2026-12-03.md): the Hub half of
[page-tunnel/0](../../protocol/page-tunnel-v0.md). Status (2026-12-03 15:20): built and green on the
PostgreSQL-backed test rig; awaits the lead's review. The live Hub on 50590 was not restarted and does not
run this code yet.

## Goal

A machine's gate dials one WebSocket to the Hub (`/tunnel`). A browser that is signed in to the Hub and
holds a grant opens the official DSH page of that machine at `http://<machine-id>.<suffix>[:port]/`: plain
HTTP and WebSocket, carried by the Hub to the gate as page-tunnel/0 frames. No grant, no access; a
revoked grant ends the live streams.

## What was built (crates/hub)

**New**
- `src/tunnel/mod.rs`: the module root. `TunnelConfig` (heartbeat, `maxStreams`, `maxHeaderBytes`,
  `maxDataBytes`, initial credit, head timeout) and the defaults it re-exports from `page-tunnel`;
  `TunnelState` with the Host suffix (`DSH_HUB_MACHINE_HOST_SUFFIX`, default `localhost`);
  `machine_of_host` (Host to machine id: the lower-cased label before the suffix, a trailing root dot
  dropped, no port, no colon); `is_hub_path` (the paths that stay the Hub's on every Host).
- `src/tunnel/frames.rs`: the codec types the Hub uses, re-exported from `page-tunnel` (the Hub has no
  frame code of its own).
- `src/tunnel/registry.rs`: `Tunnels`, the machine registry and the live-stream table. One tunnel per
  machine id (a second one replaces the first and the gate of the first is told `replaced`); `MachineInfo`
  (id, name, capabilities, Room, online, first and last seen in ms, live stream count); `StreamHandle` with
  the browser-side queue, the owner (account, session hash, device id) and the sending credit;
  `SendCredit` (a sender waits for the gate's `credit`; the reason the Hub closed a stream stays readable
  there even when the queue is full); `inbound` (the gate's frames to the browser side, with the receive
  credit that answers `credit` at half a window); `close_stream` and the `close_streams_of_*` family;
  `decide` (the grant lookup: the store, or the in-memory table without one).
- `src/tunnel/socket.rs`: the `/tunnel` WebSocket. The first frame is the standard signed hello of a Host
  (`role: host`, `caps` with `drc.pagetunnel.v0`), admitted by the existing `conn::on_text_frame` exactly
  like `/ws` (open admission in the tests, the Hub's admission setting in production); the Hub answers the
  standard welcome; the gate sends `{"t":"machine","id","name","capabilities"}`; the Hub answers
  `{"t":"tunnel-ready","heartbeatMs":15000,"maxStreams":256,"maxHeaderBytes":65536,"maxDataBytes":1048576}`
  and registers the machine under the Room of the hello. Then binary frames: `ping` every heartbeat,
  `pong` within two; the frames of the streams; a frame the limits refuse closes the stream it names
  (`limit`), a frame that is not a frame closes the tunnel (1008).
- `src/tunnel/relay.rs`: the Host routing and the stream demux. HTTP: the request headers minus `cookie`
  and the hop-by-hop set (`connection`, `keep-alive`, `proxy-authenticate`, `proxy-authorization`, `te`,
  `trailer`, `transfer-encoding`; `upgrade` and `sec-websocket-*` pass), the body as `data` under the
  credit (a chunk over `maxDataBytes` is split) and `end`; the gate's `head` as the status line and
  headers (minus `set-cookie` and the hop-by-hop set), the body as a stream; a stream the Hub closes is a
  truncated body, never a clean end. WebSocket: an `open` whose headers carry `upgrade: websocket`; the
  gate's `head` 101 completes the browser's upgrade (the Hub sets `upgrade` and `connection` itself and
  forwards only the gate's `sec-websocket-protocol`; no `sec-websocket-extensions` is ever agreed, because
  the gate dials DSH without extensions); messages both ways as `data` with the text bit; a close on one
  side closes the other. `GET /api/v0/machines` lists the caller's grants with the tunnel state.
- `src/machine_grants.rs`: `Level` (read, operate, admin), `check_machine_id`, the grant rows (`grant`,
  `revoke`, `lookup`, `of_account`, `list`), the NOTIFY payload, and `listen` (the `machine_grants`
  channel, as the mailbox listener does it).
- `migrations/0008_machine_grants.sql`: `machine_grants` (account, machine id, level, granted and revoked
  by and at; one live row per machine and account; a revoked row stays as history, the newest row of a
  pair decides).
- `migrations/0009_machine_grants_id_check.sql`: fixes the shape check of 0008 (see the findings).
- `tests/tunnel.rs`: the eleven cases below.

**Changed**
- `src/router.rs`: `/tunnel` (an `Origin` on it is refused like a cross-origin `/ws`; it reads no cookie);
  the fallback relays a machine's Host except on the Hub's own paths (`/healthz`, `/tunnel`, `/api/v0/`);
  the `/ws` route hands a machine's Host to the relay before it extracts the upgrade; the Hub's base
  headers are not added to relayed answers; the fallback has no body limit (a relayed body streams under
  the tunnel's credit, the web app reads none); `revoke_device` closes the device's streams.
- `src/hub.rs`: `Hub::tunnels()`; `kick_session` closes the session's streams with `revoked`.
- `src/conn.rs`: `finish` is `pub(crate)` so the tunnel closes the way `/ws` does.
- `src/main.rs`: `machine list|grant|revoke` (the command line writes the store and NOTIFYs; exit 1
  without `DRC_PG_URL`, 2 refused; JSON on stdout, diagnostics on stderr), `DSH_HUB_MACHINE_HOST_SUFFIX`,
  the grants listener in the Hub process, a start-up log line of the tunnel settings.
- `src/lib.rs`: the two modules; `Cargo.toml`: `page-tunnel` and `futures-util`.
- `tests/{accounts,admission,passkeys}.rs`: the router state gains the tunnel settings.

## Decisions (where the plan left room)

1. **Hub paths on a machine Host**: `/healthz`, `/tunnel`, `/api/v0/`. Everything else is relayed, `/ws`
   included: the official page's socket is `/api/remote.mux` (the gate agent's reading of the running
   runtime), and a browser on a machine's Host never wants the Hub's protocol socket. The router's
   `/ws` route checks the Host first.
2. **Refusals**, in the contract's order, as `{"error","message"}` with `cache-control: no-store`: no
   session 401 `unauthenticated`; no grant 403 `forbidden`; a revoked grant 403 `device_revoked`; a
   machine in another Room 403 `forbidden`; offline 503 `machine_offline`; over `maxStreams` 503
   `machine_busy`; over `maxHeaderBytes` 431 `headers_too_large`; no `head` in 120 s 504
   `machine_timeout`; the tunnel or the stream gone before the `head` 502 `machine_offline` /
   `machine_aborted`; an answer the Hub cannot express 502 `machine_protocol`; no store 503
   `store_unavailable` / `accounts_unavailable`.
3. **Room**: the machine's Room (its hello) must equal the account's Room; with the machine offline the
   answer is the contract's 503, not a Room refusal.
4. **Level**: stored and listed; v0 relays the whole machine for every level (path rules are the gate's,
   a later part).
5. **Tunnel close codes** (all 1008): `a tunnel hello must be role host with caps drc.pagetunnel.v0`,
   `the machine id must be the hello's deviceId`, `bad tunnel frame`, `heartbeat timeout`, `no tunnel
   hello`, and the Hub's `replaced by a new connection`.
6. **How a stream ends from the Hub**: `close{aborted}` with the message (`the answer completed`, `the
   browser went away`, `the browser side ended (<outcome>)`); a revoke is `close{revoked, "machine grant
   revoked" | "device revoked" | "session ended"}`; a limit is `close{limit}`. The reason is kept on the
   stream's credit, so a browser that stopped reading sees the close ahead of what was queued for it.
7. **Logs**: the path without the query (the DSH launch token may ride `/?token=`); no cookie, no header
   values.
8. **Limits on the sockets**: `/tunnel` reads messages up to two `maxDataBytes` + 1 KiB; a relayed
   upgrade reads and writes frames up to `maxDataBytes` (so one DSH message over `maxDataBytes` cannot be
   relayed: see the open items).

## Verification (2026-12-03, WSL, cargo through `.local/tools/cargo.sh`)

| Command | Result |
| --- | --- |
| `cargo.sh build -p dsh-remote-hub -j 2` | ok, 0 warnings |
| `cargo.sh test -p dsh-remote-hub -j 4` | ok: 181 passed, 0 failed — lib 135, bin 4, `tests/accounts.rs` 9, `tests/admission.rs` 12, `tests/noise-loopback.rs` 4, `tests/op-journal.rs` 1, `tests/passkeys.rs` 4, `tests/postgres.rs` 1, `tests/tunnel.rs` 11, doc-tests 0 (158 before this part; the PostgreSQL-backed suites ran) |
| `node scripts/check-english.mjs` | ok: 656 files scanned, 0 lines with CJK text |
| `node scripts/check-doc-links.mjs` | ok: 118 Markdown files, 652 local links, 0 broken |

The rig of `tests/tunnel.rs`: a PostgreSQL-backed Hub in open admission with its full router served on a
loopback port; an account in a Room of its own; the fake DSH (an axum router: an HTML page with
`set-cookie`, a POST echo that reports what it saw, three delayed chunks, an endless body, a WebSocket
echo); a fake gate (tokio-tungstenite speaking page-tunnel/0 through the `page-tunnel` crate) in front of
it; a fake browser (tower `oneshot` over the router, a raw WebSocket client); the grants listener of the
Hub binary. The cases:

1. an HTTP page streams through with its status, headers and chunks, and the Hub adds nothing;
2. a 3 MiB request body reaches the gate under the stream credit (and the echo returns);
3. a WebSocket of the page echoes in both directions, text and binary; the browser's 101 has
   `upgrade`, `connection`, `sec-websocket-accept`, no `sec-websocket-extensions` (the browser offered
   deflate), no `set-cookie`; the open carries `upgrade: websocket` and the key, never the cookie;
4. no session is 401, no grant is 403, with the machine online;
5. an offline machine is 503, and comes online with its tunnel;
6. a revoked grant closes the live streams (a WebSocket with 1008 `revoked`, an endless body as a
   truncated one), the gate is told `close{revoked}` for both, the next request is `device_revoked`, and
   a fresh grant readmits;
7. over `maxStreams` the gate is told `open` then `close{limit}` for the reserved id and the browser gets
   503 `machine_busy`, while the live streams keep echoing;
8. a second tunnel for a machine replaces the first (1008 `replaced by a new connection`), and a gate that
   stops answering pings is closed with 1008 `heartbeat timeout`;
9. only a gate's hello opens the tunnel (an `Origin` on `/tunnel` is 403; a hello of another role or without
   the capability gets the standard `unauthorized` error, then 1008; a machine id that is not the hello's
   `deviceId` likewise, and nothing is registered);
10. `GET /api/v0/machines` lists the granted machines with level, online state, capabilities and last seen;
11. the contract's golden vectors decode through the Hub's codec (the valid ones byte for byte, the
    invalid ones refused; 40 cases or more).

Unit tests (11 new in the library, 1 in the binary): a machine Host and its label, the Hub's own paths,
the defaults and the suffix environment variable, the stream id of an over-limit frame, the gate hello
shape, the request and answer header filters, the routing of a machine Host, the levels, the machine id
shape, the NOTIFY payload, and the `machine grant|revoke` arguments.

## Findings while verifying (each fixed by a run)

- 0008's shape check used `[[:print:]]{1,256}`; PostgreSQL's regular expression engine refuses a repetition
  bound above 255, so **no grant could be written**. 0009 replaces the constraint with a match plus a
  length check. 0008 stays byte-identical because it was already applied to the development database
  (sqlx verifies checksums). The lead may squash the two before the commit if that database is reset.
- A migration file added after a build is not seen until the crate is rebuilt (`sqlx::migrate!` embeds
  the directory at expansion time): touch a source file after adding one.
- The router's `/ws` route matched the browser's upgrade on a machine Host before the fallback; and the
  route cannot hand the request on after it extracted the upgrade (the extraction takes the connection's
  one `OnUpgrade`). The Host check now comes first, on the raw request.
- The fallback had axum's default 2 MiB body limit; a relayed upload must stream under the credit.
- A Hub-side close queued behind data the browser had not read; it now comes from the credit, first.
- A refusal for a granted account on an offline machine was 403 (the Room check had nothing to compare);
  the contract's order makes it 503.
- A direct reply on `/tunnel` released queue budget it never reserved (the counter wrapped and the next
  push panicked): replies release nothing, as on `/ws`.

## Not done, not verified

- **The cookie did not reach the machine Host** (resolved the same day: Part 2 below). `drc_session` is a host-only
  cookie of the Hub's own Host and a browser does not send it to `<machine-id>.localhost`, so every relayed request was
  401. A `Domain` attribute was rejected (forbidden for `__Host-` names, and `.localhost` behaviour is unreliable); the
  one-time hand-off ticket of the contract is the fix.
- Persistence of the machine registry beyond the process (the list starts empty at every start).
- The in-memory grant fallback is covered by unit tests only: accounts and sessions need PostgreSQL, so a
  Hub without `DRC_PG_URL` cannot relay at all (it answers 503 `accounts_unavailable`).
- A DSH WebSocket message over `maxDataBytes` (1 MiB) cannot be relayed: the stream closes with `limit`.
- Not tested: a tunnel under load, a slow browser with a full queue on a WebSocket stream, HTTP/2 or
  CONNECT-style upgrades, a gate that sends a `head` twice, grant levels enforced (none are).
- Text frames of the peer table (`peers`, ops) reach the gate on `/tunnel` because the gate is a Host of
  its Room; the gate ignores text after `tunnel-ready`. The Hub does not send its JSON heartbeat there.
- Device ids with upper-case letters are lower-cased as Host labels; the registry matches them without
  case (`canonical`), and a grant is written for the id as the gate announced it.
- One warning predates this part in `tests/passkeys.rs` (an unused `mut`); not touched.
- The existing 158 tests were green before and are green after; `cargo test --workspace` was not run (the
  gate crate is being changed by another agent).

## Change requests for protocol/page-tunnel-v0.md (reported, not edited)

1. State that a Hub-side close of an HTTP stream arrives after the gate's `end` when the answer completed
   (the gate is asked to ignore a close for a stream it ended: the gate agent confirmed it does).
2. Say what a sender does with a chunk over `maxDataBytes` (split it): the Hub and the gate do, and a
   sender that does not deadlocks on its own window, as the fake gate did.
3. A WebSocket `head` 101 names what the Hub may forward to the browser (`sec-websocket-protocol` only;
   never `sec-websocket-extensions`).

## Part 2: the hand-off ticket (2026-12-03, after commit `324e62e`)

**Why.** The blocker listed under "Not done" above: the Hub's cookie is host-only, so a browser never sent it to a
machine's Host and every relayed request was 401. A `Domain` attribute was rejected (forbidden for `__Host-` names,
and `.localhost` behaviour is unreliable in browsers); the contract's one-time hand-off ticket (`protocol/page-tunnel-v0.md`,
"What the Hub checks") is the fix, and this part builds the Hub side of it.

### What was built (crates/hub)

- `src/tunnel/enter.rs` (new). `GET /api/v0/machines/<id>/enter` on the Hub's own Host, authenticated by the Hub
  cookie and checked like a relayed request (`admit_session`: session, grant, Room, online, in the contract's order),
  answers 303 to `http(s)://<machine-id>.<suffix>[:port]/?ticket=<ticket>`: the port is the request's Host port, else
  the public origin's; the scheme is the request's when it is an absolute URI, else the public origin's. Without a
  session 401, without a grant 403, with the machine offline 503, as JSON on the Hub's own Host and without a ticket.
  The redemption of `GET /?ticket=<t>` on a machine's Host takes the ticket (single use), checks it is for this
  machine and that its Hub session still lives, mints `drc_machine_session`, and answers 303 to `/`, so the ticket
  never stays in the address bar. `ticket_of` redeems only `GET /` with a 43-character value: any other request
  that carries `?ticket=` is relayed as it is. `enter_url` percent-encodes the id as one path segment.
- `src/tunnel/registry.rs`. `Ticket` (machine id, the Hub session's token hash, account, device, an expiry by
  `Instant`) and `MachineSession` (what the machine cookie resolves to). Both tables are in memory and bounded:
  4096 outstanding tickets (expired ones are purged on every issue, the oldest is dropped past the cap) and 65 536
  cookies (the least recently issued is dropped past the cap). `issue_ticket`, `take_ticket`, `bind_machine_session`,
  `machine_session`, `forget_machine_session`, `end_machine_sessions_of`, `revoke_machine_sessions_of_device`;
  `close_streams_of_session` also ends the session's machine cookies.
- `src/tunnel/relay.rs`. A machine Host authenticates with `drc_machine_session` only (`admit`). The cookie names
  the hash of a Hub session, resolved again on every request through `Accounts::whoami_hash`: an ended session is
  401 (and the cookie is forgotten), a revoked device is 403 `device_revoked` (the revoke route flags the mapping), a
  revoked grant is 403 `device_revoked` as before, and the streams' owner carries the Hub session hash, so
  `kick_session`, `revoke_device` and a grant revocation close them exactly as before. The Hub's cookie sent to a
  machine Host is ignored (401): a browser never sends it there, and a client that does is a stranger. `admit_owner`
  is the shared tail (grant, Room, online). `GET /api/v0/machines` lists an `enter` URL per machine (a path on the
  Hub's own Host, same origin as the web client).
- `src/router.rs`: the route; `revoke_device` flags the device's machine cookies and logs how many.
- `src/accounts.rs`: `whoami_hash` (the Hub keeps the hash of the session a machine cookie names, never its value).
- `src/tunnel/mod.rs`: `TunnelConfig.ticket_ttl` (60 s), `MACHINE_COOKIE_NAME` re-exported.

### Decisions (where the lead's list left room)

- The machine cookie is `drc_machine_session=<token>; Path=/; HttpOnly; SameSite=Lax; Max-Age=<the Hub session's
  remaining seconds>` with `Secure` when the public origin is https and never a `Domain` attribute. A random token
  of the same shape as the Hub's cookie values (32 bytes, base64url).
- Entering again while carrying a machine cookie replaces that cookie's mapping (the old value is 401 from then on).
  A browser that enters under another session without carrying the old cookie keeps both.
- A wrong Host, a second use and an expired ticket are all 403 `bad_ticket` (the list named no code); a ticket
  presented to another machine's Host is spent by the refusal.
- The redemption needs the ticket's Hub session to be live (401 otherwise): a ticket never outlives its session.
- Open admission (the rig's mode) binds a device only when the `/ws` upgrade carried the account's cookie and the
  hello carries a credential; that is the existing admission rule, and the device test sends both.

### Verification (2026-12-03, WSL, cargo through `.local/tools/cargo.sh`)

| Command | Result |
| --- | --- |
| `cargo.sh build -p dsh-remote-hub -j 4` | ok, 0 warnings |
| `cargo.sh test -p dsh-remote-hub -j 4` | ok: 188 passed, 0 failed — lib 137, bin 4, `tests/accounts.rs` 9, `tests/admission.rs` 12, `tests/noise-loopback.rs` 4, `tests/op-journal.rs` 1, `tests/passkeys.rs` 4, `tests/postgres.rs` 1, `tests/tunnel.rs` 16, doc-tests 0 (181 before this part; the PostgreSQL-backed suites ran) |
| `node scripts/check-english.mjs` | ok: 658 files scanned, 0 lines with CJK text |
| `node scripts/check-doc-links.mjs` | ok: 119 Markdown files, 655 local links, 0 broken |

The eleven cases of `tests/tunnel.rs` now reach the machine through the real hand-off (the rig's `machine_cookie`:
the enter route, then the redemption on the machine's Host) and send `drc_machine_session`; the Hub's cookie on a
machine Host is no longer accepted anywhere. Five cases were added (12 to 17):

12. enter: 401 without a session, 403 without a grant (no ticket), 503 with the machine offline, as JSON on the Hub's
    own Host; with a grant 303 to `http://<machine-id>.<suffix>:<listener port>/?ticket=<43 characters>` with
    `cache-control: no-store`; the redemption on that Host answers 303 `/` and sets `drc_machine_session` with
    `Path=/`, `HttpOnly`, `SameSite=Lax`, a `Max-Age`, and no `Domain` attribute; the Location carries no ticket
    and the Hub keeps the ticket no longer; a relayed request and a WebSocket upgrade pass with the cookie;
    `?ticket=` on another path is relayed as it is;
13. a ticket used twice, expired (the rig's TTL is 300 ms), or presented to another machine's Host is 403
    `bad_ticket` and sets nothing; a stranger's well-formed value on the page root is refused the same way, a
    malformed one is relayed (401 without a cookie);
14. a machine Host with only the Hub's cookie is 401, under the machine cookie's name too (case 4): this is why
    the ticket exists;
15. entering again under another Hub session replaces the machine cookie (the old one is 401, the new one passes);
16. `revoke_device` (the account's route, by another session of the account): the device's machine cookie answers
    403 `device_revoked`, its WebSocket closes 1008, its endless body ends truncated, the gate is told `revoked`
    for both, and the session that bound the device is dead on the Hub's Host too;
17. an ended Hub session (logout): the machine cookie is 401 on the machine Host, the Hub's cookie is 401 on the
    Hub's Host, and the live stream closes 1008 `session ended`.

Unit tests (2 new, `enter.rs`): what counts as a redemption (method, path, query, value shape); the machine cookie
read by name and the enter URL's encoding.

### Findings while verifying (each fixed by a run)

- `admit_owner` accepted a machine that was online before and is offline now (`machine()` keeps its row): the relay
  only caught it later in `open_stream`, and the enter route handed out a ticket for it. The check reads `online`.
- The `welcome` of `/ws` precedes the device binding by a moment (the bind is a later `await`): the device case
  waits for the row instead of reading it at once.
- In open admission a signed hello binds its device only when the upgrade carried the cookie (`conn.rs`), so the
  device case sends both.
- axum 0.8 re-exports no `percent_encoding`: `enter.rs` decodes `%XX` itself.

### Not done, not verified (Part 2)

- Tickets and mappings live in memory: a Hub restart empties them and every browser enters again.
- The enter route has no rate limit of its own beyond the ticket cap; a client that asks for tickets in a loop
  evicts older tickets (never issues more than 4096).
- The web client's link to `enter` is not built here (the web app is out of this part's scope).
- `.localhost` resolution and cookie behaviour in a real browser are still to be proven live (Part E); the ticket
  moves the cookie problem off the Hub's Host, it does not solve name resolution.

## Part 3: the join ticket (2026-12-03, owner decision 19:45)

Only the gateway line stays: joining a machine becomes one command with a pasted link instead of an
administrator's grant command. The contract is the lead's addition to
[page-tunnel/0](../../protocol/page-tunnel-v0.md) ("Joining with a ticket").

### What was built (crates/hub)

- Migration `0011_machine_join_tickets.sql`: the table `machine_join_tickets` - the SHA-256 of the
  ticket (a 32-byte value, base64url, like a session), the account, its Room, the level, the name hint,
  `issued_at_ms`, `expires_at_ms`, `used_at_ms`. A table, not memory like the hand-off ticket, so a
  ticket survives a Hub restart within its 15 minutes (the gate is started by hand, minutes later);
  the account's rows go with the account (`ON DELETE CASCADE`); rows that expired a day ago are dropped
  when the next one is issued.
- [`machine_join`](../../crates/hub/src/machine_join.rs): `issue` (the clear ticket answered once, never
  stored), `take` (the one use: a conditional `UPDATE ... WHERE used_at_ms IS NULL AND expires_at_ms >
  $3 AND room = $2 RETURNING`, so two gates presenting the same ticket get exactly one registration),
  `register` (the hello's key on the Room's device allowlist, label = the name hint, `added_by = join`;
  `machine_grants::grant` for the ticket's account at its level, `granted_by = join`).
- `POST /api/v0/machines/join`: a signed-in account with a second factor on (`locked_session`, so 403
  `second_factor_required` without one), CSRF then Origin, body `{ name?, level? }` (`read` / `operate` / `admin`,
  default `admin`; anything else is 400 `invalid_request`; a name over 256 characters or with control
  characters too) answers 200 `{ ticket, url, expiresAt, room, matchCode }` with
  `url = <public origin>/add#ticket=<ticket>&room=<Room>` and `cache-control: no-store`. The Room lets the
  plugin derive its hello's room from the link (the lead's addendum of 20:20); `matchCode` is the six-digit
  code both sides show after the join - the first three bytes of SHA-256(ticket) as a big-endian integer
  modulo 1,000,000, zero-padded, the same as Node's
  `String(sha256(ticket).readUIntBE(0, 3) % 1e6).padStart(6, '0')` - so the page shows it without
  re-implementing the hash and the plugin computes it from the ticket. An account without a Room is 409
  `no_room`.
- `tunnel::socket::join_before_admission`, run between the gate's own hello checks and the `/ws`
  admission: a hello with `join.ticket` whose key is not on the Room's allowlist takes the ticket and
  registers; a key already on the allowlist ignores the ticket (logged); a hello without `join` is
  unchanged. Failures close 1008 with a reason starting `bad_join_ticket`: unknown, expired, used or
  for another Room (one text, so a guessed ticket learns nothing), no device key on the hello, no
  account store, a store failure.

### Decisions (where the lead's list left room)

- The registration happens at the hello, before the admission, not after the `machine` frame: closed
  mode admits an allowlisted key or an account only, so an unknown key with a ticket would be refused
  before its `machine` frame; and splitting the allowlist row from the spend would leave a key
  registered but ungranted if the gate never sent a valid `machine` frame. The `machine` frame still
  names the machine (the registry's display name), as before.
- The key is read from `hello.auth.pub` before the signature is verified. That is safe: nothing happens
  without a valid ticket, and whoever holds one may register any key they choose (their own gate's);
  a forged signature only wastes that holder's ticket, and the gate then reconnects as a registered
  machine without a ticket.
- The ticket is spent before the rows are written. A store failure after that closes with
  `bad_join_ticket` and the account issues a new ticket (said so in the reason); the other order
  would let one ticket register two machines on a retry.
- A ticket is bound to the hello's Room through `take`'s `WHERE room = $2`, so a mismatch is refused
  without spending it.
- In-memory was the smaller change; the table was chosen for the restart case above and because the
  Hub already stores every other one-time value (sessions, invitations, passkey challenges) hashed
  in PostgreSQL.

### Verification (2026-12-03, WSL, cargo through `.local/tools/cargo.sh -j 2`)

- `cargo.sh build -p dsh-remote-hub -j 2`: 0 warnings.
- `cargo.sh test -p dsh-remote-hub -j 2 -- --test-threads=8`: 203 passed, 0 failed (lib 144 with the ticket
  shape test and the pinned match code,
  bin 5, accounts 13, admission 13, noise-loopback 4, op-journal 1, passkeys 4, postgres 1, tunnel 18 with the link's `room` and the `matchCode`,
  doc 0).
- `tests/tunnel.rs::a_join_ticket_registers_a_new_machine_and_grants_the_account`: the issue route's
  answer (shape, URL, expiry, the row holds the SHA-256 with the Room, level and name hint), 400 on a
  bad level, 403 with the factor off; a new key's signed hello with the ticket reaches `tunnel-ready`,
  the allowlist row (`label`, `added_by = join`), `Decision::Granted(Operate)`, the spent row, the
  machine listed with its level, the link carrying `room=<Room>` and `matchCode` of the ticket; the same
  ticket from a second key closes 1008 `bad_join_ticket` and
  registers nothing; an expired one (the rig's clock moved 15 minutes) likewise; the registered key
  ignores the used ticket (welcome); a key without a ticket joins as before (open mode).

### Findings while verifying

- The suite hit PostgreSQL's `max_connections` (100) once every rig of the tunnel suite ran at once
  (18 rigs on 20 cores, each an 8-connection store pool, a 4-connection admin pool and a LISTEN
  connection, beside the two live Hubs' 19): "pool timed out while waiting for an open connection".
  The rig's admin pool is 3 now (its own queries and the listener). The server limit is the ceiling
  of the whole rig, not of this part; the server is not restarted because the live Hub uses it, so the
  lead's rule from here on is `-- --test-threads=8` for the Hub tests (8 rigs at most beside the Hubs).
- The lead's addendum also asked for `&hub=<key id>` in the URL, "the id the Hub's signed welcome
  carries". The Hub signs no welcome today: `welcome` is `{ t, connId, peers }` unsigned, and the crate
  has no Hub identity key (the only signing keys in it are devices'). No value was invented. What it
  needs, as a task of its own: a Hub identity key (generated at first start and stored, or from the
  environment), a signed `welcome` (`welcome.auth` over the conn id and the peer's nonce, like a
  hello's), the plugin's pin check, and then `&hub=<key id>` (the plugin also needs the key bytes, so
  the link would carry `&hubKey=<pub>` or the welcome its `auth.pub`).

### Not done, not verified

- The gate's half (`dsh-gate join --ticket`, exit 2 on `bad_join_ticket`) and the `/add` web page: the
  lead's. The Hub side was proven with a signed hello from the test, not with the real gate.
- Closed mode with a join ticket is not exercised by a test: the tunnel rig runs in open mode, where
  the admission joins any key; the join step itself runs before the admission and is the same code.
- The machine keeps the name of its `machine` frame; a second `machine` frame after `tunnel-ready` is
  ignored, as before (a re-announce updates nothing - the lead's later item C asks for that).- `cargo test --workspace` was not run (the gate crate is being changed by another agent).
