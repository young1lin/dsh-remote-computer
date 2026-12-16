# page-tunnel/0: the official DSH page relayed through the Hub (2026-12-03)

Status: the contract release 0.1.0 speaks (owner decision 2026-12-03: the Hub relays the official
page over its own WebSocket tunnel). The codec lives in `crates/page-tunnel`; the machine side in
`crates/gate`; the Hub side in `crates/hub`.

## What travels

The browser talks plain HTTP and WebSocket to the Hub. The Hub carries each request, response
chunk and WebSocket frame to the machine's gate over one outbound WebSocket per machine. The
gate turns them back into HTTP and WebSocket against the official DSH listener on 127.0.0.1,
stamping the official cookie it minted once from the process launch token. The browser never
holds the official cookie or the token.

```text
browser --HTTP/WS--> Hub (public, account auth) --page-tunnel/0 WS--> gate (machine) --HTTP/WS--> DSH 127.0.0.1
```

## Connection

- The gate dials `wss://<hub>/tunnel` (loopback development: `ws://127.0.0.1:50590/tunnel`).
- The first message is the standard signed `hello`, the frame `crates/drc-protocol` defines, as the
  plugin's Host half sends it (`t: "hello"`, `role: "host"`, `deviceId`, `name`, `room`, `auth`,
  `caps`), with `caps` listing the tunnel capability `drc.pagetunnel.v0`. It is verified by the same
  admission as a plugin Host (`crates/hub/src/auth.rs`, `allowlist.rs`): under closed admission
  only an allowlisted device key joins. `room` is a required, signed member of the hello: both
  gates send the fixed `Home`, and the Hub reads the member only inside the signature, so a device
  id pins one key whatever value it names. A hello that carries
  an account session (`auth.session`) is refused in both admission modes with `unauthorized` and
  1008, before a join ticket in it is looked at: accounts sign in on the web only.
- The Hub answers its standard `welcome` (`{"t":"welcome","connId":N}` and nothing else), then
  the gate sends a text frame
  `{"t":"machine","id":"<deviceId>","name":"<display name>","capabilities":{<free JSON>}}` and the
  Hub answers a text frame `{"t":"tunnel-ready","heartbeatMs":15000,"maxStreams":256,
  "maxHeaderBytes":65536,"maxDataBytes":1048576,"maxMessageBytes":16777216}`, or closes with 1008
  and a reason. The machine id is the gate's device key id; the Hub keeps one tunnel per machine
  id (a second tunnel replaces the first). `maxMessageBytes` (2026-12-07) is the most bytes one
  WebSocket message may take, and its presence is the Hub's promise to join `data-more` pieces
  (below). A Hub built before 2026-12-07 sends none: such a Hub closes the whole tunnel with 1008
  on a `data-more` frame, so a gate that received no `maxMessageBytes` must never send one.
- Both sides send a binary frame `ping` (type 7) every `heartbeatMs`; a `pong` (type 8) must come
  back within 2 heartbeats or the tunnel is closed and reopened with backoff (1 s, doubling,
  capped at 30 s). Every stream dies with the tunnel.
- Revocation of the machine, a refused hello, or the Hub shutting down closes the tunnel with 1008.
- A hello or a join that the Hub cannot decide because its account store does not answer closes
  with 1013 (Try Again Later) and the reason `store_unavailable`, with no frame before it (R4 of
  the 2026-12-04 flow review). It is not a refusal: the gate reconnects with the usual backoff,
  a join with the same ticket. The Hub takes the ticket and registers the key in one transaction,
  so a failed attempt spends nothing. The store's own error stays in the Hub's log.
- Joining with a ticket (2026-12-03, owner decision: one command with a pasted link instead of
  an administrator's grant command): the hello may carry `"join": {"ticket": "<text>"}` when the
  gate was started with a ticket (`dsh-gate join --ticket <code or add-machine URL>`). The ticket
  is issued by `POST /api/v0/machines/join` to a signed-in account with two-step sign-in on
  (15 minutes, one use, hashed at rest like the hand-off ticket) and binds the account.
  The Hub reads it only for a device key that is not yet a machine: a valid ticket registers that
  key as a machine of the account under the name of the `machine` frame and grants the
  account access (the first release has no permission levels), then the usual
  `welcome` / `machine` / `tunnel-ready` exchange follows. An invalid, expired or used ticket
  closes the WebSocket with 1008 and a reason starting `bad_join_ticket`; the gate treats that close as
  terminal (no reconnect) and exits 1. A store that does not answer is 1013 `store_unavailable`
  instead (above), never `bad_join_ticket`.
  A device key that is already a registered machine ignores the ticket.
- Confirmation by matching code (owner decision of 2026-12-03 21:10: the server relays only
  after the two sides have been paired on the code). The take registers the machine and its
  allowlist row but grants nothing yet; the machine is listed for the ticket's account as
  joined, waiting for confirmation, with the 6-digit matching code. Since 2026-12-04 (Q5 of the
  flow review) the code binds the ticket and the device key that took it:
  `SHA-256("drc-match-code/1" || SHA-256(ticket as UTF-8) || the 32-byte Ed25519 public key of
  the hello)`, its first 3 bytes as a big-endian integer, modulo 1000000, written as 6 digits
  with leading zeros. The Hub, the Rust gate and the TypeScript gate compute it with one
  definition (`page_tunnel::match_code`, `@dsh-remote-computer/gate` `matchCode`) and are tested
  against [the vectors](../crates/page-tunnel/vectors/match-code-v0.json). The code exists only
  once a device has taken the ticket, so the issue answer and the add-machine link carry none:
  the link is `<origin>/add#ticket=<ticket>`, a gate ignores its other parameters, and the issue
  answer is `{ ticket, url, expiresAt, joinId }`. `joinId` (16 hex
  digits of SHA-256 of the ticket, not a secret) names the pending row of that ticket, which the
  machine list shows with the same `joinId` and its `matchCode`; a pending row whose device key
  is no longer on the allowlist shows `matchCode: null` and can only be rejected. A device that
  took a leaked link shows a code that differs from the one on the account's own machine, so
  the person who compares the two screens does not confirm it. The account confirms on the Hub
  (`POST /api/v0/machines/join/confirm { machineId, matchCode }` or `{ ticket, matchCode }`,
  with the optional `days` of the grant; the code must be the one of the ticket and the joined
  device's key, otherwise 403 `match_code_wrong`) within
  15 minutes of the take, and only then is the grant created; a
  reject (`POST /api/v0/machines/join/reject { machineId }` or `{ ticket }`) removes the machine and its
  allowlist row and closes its tunnel. When the Hub has confirmed, it sends the gate the text
  frame `{"t":"machine-confirmed","grantExpiresAtMs":<ms or null>}`.
- The grant's lifetime (owner decision of 2026-12-03 21:10): chosen at the confirmation
  (7, 30, 90 (the default), 365 days or never); an expired grant refuses enter and relay with
  403 `grant_expired`, the machine stays listed as expired, and the owning account renews it
  (`POST /api/v0/machines/<id>/renew { days }`, fresh proof) or the machine joins again.
- Leaving from the machine (the same decision): the gate may send `{"t":"machine-leave"}` after
  tunnel-ready; the Hub deletes the machine's grants and allowlist row, forgets the machine and
  closes the tunnel with 1008 `machine_left`; the plugin then deletes its pin and key. The
  Hub side revokes through the grants routes as before.
- Access and mutual revocation (owner decision of 2026-12-03, evening; the first release has no permission
  levels, so an account has access to a machine or it does not):
  - Hub to gate: revoking an account's access closes that account's streams to the machine with
    `close{revoked}` and sends `{"t":"access-revoked","account":"<account id>","name":"<display name>"}`.
    Revoking the machine itself removes its device key from the allowlist; the tunnel closes with
    1008 `machine_revoked`. The plugin treats that as terminal: it deletes its Hub pin and device
    key and does not reconnect. Expiry needs no text frame: the Hub closes the account's live
    streams with `close{revoked}` when the access ends (see "What the Hub checks") and refuses
    the next request.
  - Gate to Hub: `{"t":"revoke-access","account":"<account id>"}` removes that account's access the
    same way, and the Hub answers `access-revoked` once the access is gone.
  - Limits: a revocation takes effect when the Hub applies it. A revoked account's next relayed
    request gets 403 `access_revoked`, its streams close with `revoked`, and its enter tickets
    stop working. A request that was on its way when the Hub applied the revocation answers 403
    `access_revoked` as well, not a 502. Revocation does not erase what a page already showed.
  - The new frames are text frames. A gate that does not know them ignores them, as it does
    `machine-confirmed`. The TypeScript gate (`packages/drc-gate`), the product gate, implements
    them and the terminal handling (2026-12-04): a 1008 `machine_revoked` (or a `machine_left` it
    did not ask for) on a served tunnel ends it in the state `revoked`, with `identity.json` and
    `hub-pin.json` removed and no reconnect; `access-revoked` reaches its `accessRevoked` event;
    `revokeAccess(account)` sends `revoke-access`, kept while the tunnel is down and sent first at
    the next `tunnel-ready`.
  - A revoked access keeps its row as a tombstone: from then on the machine's page, the enter
    route and the relay answer 403 `access_revoked` (never `forbidden`: the account knows it
    was thrown out), and nothing renews it; the account can be granted access again. The Hub
    side of a revocation (`POST /api/v0/machines/<id>/grant/revoke` for the account's own
    access, `POST /api/v0/machines/<id>/revoke` for the machine) needs a fresh proof. The
    machine revoke is allowed to the account whose ticket registered the machine and to any
    account that holds an access to it; after it (and after a leave) the machine's cookie is a
    stranger's, so its page answers 401 `unauthenticated`.
  - Told once: the side that applies a revocation tells the gate. A revocation applied inside
    the Hub process (the web route, a socket's `revoke-access`, the Hub command line) sends
    `access-revoked` from there; one that reaches the Hub through the database notification
    channel (another Hub process) is told by the listener. The notification carries the
    applying side (`by`), so the two never both send.
  - The Rust gate binary (`crates/gate`) has a control channel on stdin, one command per
    line: `revoke-access <account id>` sends `revoke-access`, `leave` sends `machine-leave`;
    a line asked while the tunnel is down goes out first at the next tunnel-ready, and the end
    of stdin changes nothing. It exits 3 after `machine_revoked` and 4 after `machine_left`,
    having removed `identity.json` (or the key file) and `hub-pin.json`; 1 after a refused
    join ticket, a failed tunnel or DSH's own exit; 2 for a usage or setup error (including
    a `start` against a Hub other than the pinned one). The exit is immediate, so a control
    channel whose stdin stays open cannot hold the process alive. The gate never echoes a Close
    frame: it answers the Hub's 1008 by ending the connection.
  - A gate may receive any connection-phase text (`machine-confirmed`, `access-revoked`) at
    any time after tunnel-ready, and logs the ones it does not act on. Before `tunnel-ready` the
    Rust gate skips a bounded number of texts that are not of the connection phase, and takes a
    connection-phase text before `tunnel-ready` as a failed handshake.
- Both text frames share `page_tunnel::ConnectionMessage` with `machine` and `tunnel-ready`;
  a gate that does not know `machine-confirmed` ignores it.
- Hub pinning (owner decision of 2026-12-03, for the plugin; malware on the machine must not
  repoint the plugin at another Hub silently). Step 1, plugin-side now: the plugin keeps the
  Hub it joined (origin and `/tunnel` URL) in its device key directory and refuses to connect
  to another one until the user leaves and joins again with a new link. Step 2, not built yet:
  the Hub has no identity key and its `welcome` is unsigned today; a signed `welcome`
  (`auth: { keyId, pub, sig }` over the connection id) with the key generated at first start
  and kept in the account store, the key in the link (`&hubKey=<pub>`), and the plugin's
  verification are a change to this document when they are built.

## Binary frame format

Every binary WebSocket message is one frame, big-endian:

| Offset | Size | Field |
| --- | --- | --- |
| 0 | 1 | type: 1 open, 2 head, 3 data, 4 end, 5 close, 6 credit, 7 ping, 8 pong, 9 data-more (2026-12-07); bit 7 (0x80) on data marks a text WebSocket frame, off marks binary. The bit is only legal on data; on any other type (data-more included) and for any other type byte the frame is an unknown type |
| 1 | 4 | stream id (u32), exactly 0 on ping and pong and non-zero on every other type; either rule broken refuses the frame |
| 5 | rest | payload |

| type | direction | payload |
| --- | --- | --- |
| open | Hub -> gate | UTF-8 JSON `{"method":"GET","path":"/api/x?y=1","headers":[["name","value"],...]}` (path and query only, never an absolute URL; no body here) |
| head | gate -> Hub | UTF-8 JSON `{"status":200,"headers":[["name","value"],...]}`; for a WebSocket upgrade `status` is 101 |
| data | both | raw bytes: request body, response body chunk, or one WebSocket message (text or binary by the type bit); after data-more pieces on a WebSocket stream, the last piece of that message, and its bit is the kind of the whole message |
| data-more | gate -> Hub | raw bytes: a piece of a WebSocket message of the gate's that did not fit one `data` frame, with more to follow (2026-12-07). No type bit: the kind of the message is the final `data` frame's. On an HTTP stream a receiver treats it as `data` |
| end | both | empty: the sender finished this direction (request body complete, response complete) |
| close | both | UTF-8 JSON `{"code":"revoked\|aborted\|limit\|upstream_error","message":"..."}`; the stream is gone in both directions |
| credit | both | u32: additional bytes the peer may send on this stream |
| ping, pong | both | empty |

Every field of the three JSON payloads (`open`, `head`, `close`) is required; unknown fields are ignored. `maxHeaderBytes` covers the `open` and `head` payloads; a `close` payload is bounded by `maxDataBytes`.

## Streams

- A stream starts with `open` (Hub -> gate), gets a `head` and then `data`/`end` back (gate -> Hub).
  A request body is `data` frames after `open`, closed by `end`; a bodyless request sends `end`
  right after `open`.
- A WebSocket upgrade is an `open` whose `headers` carry the pair `upgrade: websocket` (there is no separate field); the gate answers `head` 101,
  then every WebSocket message is one `data` frame in either direction; `close` ends it.
- Message pieces (2026-12-07): a WebSocket message of the gate's larger than one `data` frame
  travels as `data-more` pieces closed by one `data` frame whose payload is the last piece and
  whose type bit is the kind of the whole message. The Hub sends nothing of it to the browser
  until that final `data` frame, then one whole message; the pieces may cut a multi-byte UTF-8
  character, so a text message is judged UTF-8 whole and is binary when it is not. An `end`, a
  `close` or the tunnel's end before the final frame discards the pieces. Every piece takes
  credit and is bounded by `maxDataBytes` like a `data` frame; `credit`, `ping` and `pong` may
  come between two pieces. Only the gate sends pieces: a browser's message is bounded by one
  `data` frame; a Hub receives one on a WebSocket stream as a piece of the message being sent
  (above) and on an HTTP stream as body bytes; a gate or an HTTP body reader that receives one
  treats it as `data`.
  `tunnel-ready` carried `maxMessageBytes`; without it a gate never splits a message, and a
  message it cannot send as one `data` frame closes the stream with `limit`: one over
  `maxDataBytes`, and one the credit does not cover at that moment, for the Hub grants credit
  when it receives a frame and a gate that holds a whole message and waits would wait for
  nothing (below, flow control). With the cap announced, the final `data` frame goes out only
  when the credit covers it, and a message the credit does not cover starts at once as pieces
  of what the credit allows. A message over `maxMessageBytes` closes the stream with `limit` on
  either side: the gate before sending a piece, the Hub when its pieces run past the cap.
  either side: the gate before sending a piece, the Hub when its pieces run past the cap.
- A `close` for a stream that is already gone is ignored on both sides (the Hub's close after the
  gate's `end` is normal bookkeeping, not an error).
- A frame that does not decode for a reason other than a limit: the Hub closes the tunnel with
  1008; the gate ignores the frame and keeps serving.
- WebSocket control frames and close codes do not travel: the gate answers DSH's protocol-level
  ping and pong on its own socket, and a DSH close reaches the Hub as `close{aborted}` with DSH's
  code in the message.
- The browser's `expect` header is dropped (the gate answers the browser side itself).
- On a WebSocket `head` 101 the Hub forwards only `sec-websocket-protocol` to the browser,
  never DSH's `sec-websocket-extensions` (the gate dials DSH without negotiation). The Hub
  negotiates its OWN `permessage-deflate` with the browser (2026-12-07): level 1, text of at
  least 1 KiB, no context takeover in either direction, the Hub's 15-bit server window, the
  browser's window honoured when it asks for a smaller one. The caps keep counting the
  ORIGINAL bytes, and the gate's pieces join before compression. A browser that offers no
  compatible extension gets plain RFC 6455. The tunnel frames and both gates are unchanged;
  the record: [hub-ws-deflate-2026-12-07.md](../docs/implement/hub-ws-deflate-2026-12-07.md).
- Headers the gate must set or rewrite on the way to DSH: `host` to the loopback authority,
  `origin` and `referer` to that authority, `cookie` to the official cookie (the browser's
  cookie is dropped). The gate strips `set-cookie` from what goes back.
- Flow control: each side starts a stream with 1 MiB of credit; the receiver grants more with
  `credit` once half is consumed, and only after it received a frame: a sender that waits for
  credit sends nothing, so nothing comes. A sender never exceeds the credit it has, and splits a
  body longer than `maxDataBytes` into several `data` frames; a sender that waits for credit
  while holding a chunk it cannot split deadlocks on its own window, so it does not: the chunk
  goes out in pieces, or the stream closes with `limit`. A WebSocket message is the one
  thing a sender must not cut into `data` frames: it goes as `data-more` pieces closed by a
  `data` frame, or whole (above).
- Limits (from `tunnel-ready`): at most `maxStreams` concurrent streams per tunnel, header JSON at
  most `maxHeaderBytes`, one `data` or `data-more` frame at most `maxDataBytes`, one WebSocket
  message at most `maxMessageBytes` (when announced; without it a message is bounded by
  `maxDataBytes`). Over the limit: `close` with `limit`.

## What the Hub checks

- Every browser request: the account session, the account's access to this machine and its
  expiry, and the machine being online. A session that ends (a sign-out, a password change, an
  administrator's reset or deletion) closes every live stream it opened with `revoked`.
- Live streams (2026-12-05): a stream lives no longer than what admitted it. Each stream keeps
  two ends: the machine cookie's (the Hub session's end or the cookie's cap, whichever comes
  first) and the access's expiry. The Hub checks them every 5 seconds. At the cookie's end the
  stream closes with `close{revoked}`, message `the machine page's sign-in ended; open the machine
  again from the Hub`. At the access's end the Hub reads the grant again: a renewed access moves
  the end of the account's streams on that machine; an expired, revoked or missing one (or a grant
  store that cannot answer) closes them with `close{revoked}`, message `this account's access to
  the machine expired`. The browser's WebSocket closes with 1008 and the message, a streamed
  answer is cut short, and the gate gets the `close`. No new code or text frame: a gate treats it
  as any `revoked` close.
- Routing: the path names the machine: `/m/<machine-id>/...` on the Hub's own origin. The Hub
  strips `/m/<machine-id>` and relays the rest (path and query) to DSH. A request to
  `/m/<machine-id>` without the slash answers 308 to `/m/<machine-id>/`. The machine list's
  `enter` link is `GET /api/v0/machines/<id>/enter`, which answers a navigation 303 to
  `https://<hub>/m/<machine-id>/?ticket=<one-time ticket>`; any other request (the web client's
  ask before it navigates) gets 204, no ticket and no proof taken. The Hub redeems the ticket itself
  (60 s, once) and sets `drc_machine_session` with `Path=/m/<machine-id>/`, then answers 303 to
  that path. Both cookies name the same Hub session, so a revoked session fails on every machine.
  The design is in [gateway-final-2026-12-03.md](../docs/designs/gateway-final-2026-12-03.md).
  The client address behind the TLS proxy: a loopback TCP peer is the proxy, so the address
  is its `X-Real-IP`; any other peer is taken from the last `X-Forwarded-For` hop. The proxy
  must set both from the socket address (overwriting whatever the client sent); the rule is
  in `crates/hub/src/client_address.rs` and is used by the login limiter, `whoami`, the
  proofs and the enter route.
- The Hub relays status, headers and chunks unchanged except for dropping `set-cookie`, and
  fixes `content-length` / `transfer-encoding` consistency when it re-chunks.
- Second factor (owner decisions of 2026-12-03): an account needs one before it does anything
  but turning one on. In the first release that is the authenticator app (TOTP); passkeys need a domain name and
  are off on the IP origin. The enter
  route, the ticket redemption and every relayed request refuse an account without one with 403
  `second_factor_required`; and such an account gets the same refusal for every `/api/v0/*`
  route, except `whoami`, `logout`, the `totp`
  routes, `login` and the passkey sign-in. The machine cookie stops working the moment the last
  factor is turned off.
- Fresh proof (the same decisions): opening a machine and revoking a machine need a proof of the
  second factor within the session - `POST /api/v0/prove { code }` or `{ assertion }` (the
  challenge of `GET /api/v0/prove/options`), with `remember` false by default: a single-use
  proof spent by the next gated action (lapses after 60 s), or with `remember: true` the device
  trusted for 7 days for the session and its IP, kept with the session's row
  (`whoami.rememberedProofUntil`; 2026-12-16, ten minutes until then). A sign-in that verified a
  second factor (the code of a password sign-in, or a passkey) is the new session's proof for one
  machine enter within 60 s, from the sign-in's IP, and for nothing else
  (`whoami.signInProofUntil` until an enter navigation spends it; 2026-12-15). Without one: 403
  `proof_required`. The hand-off ticket and the machine cookie carry the IP of the enter; a
  request from another IP is 403 `ip_changed`. The ticket also carries the Hub session that
  asked for it: redeemed without that session or under another one it answers 403 `bad_ticket`,
  spent, so a ticket that leaks into a log or a history is worthless.
- Access decisions of the relay: no row for the account on the machine is 403 `forbidden`; a
  row revoked is 403 `access_revoked`; a row whose expiry has passed is 403 `grant_expired`;
  the machine cookie names a session that no longer holds access, 401 `unauthenticated`. A
  stream the Hub itself revoked while the request was on its way answers 403 `access_revoked`,
  not 502 `machine_aborted`. Machine sessions live in the Hub's memory: a Hub restart ends every
  machine cookie (401 `unauthenticated`), and the browser enters the machine again.
- Refusals and navigations (2026-12-04): the refusals above are the JSON `{"error","message"}`
  with `Cache-Control: no-store`. When the request is a page navigation (`Sec-Fetch-Mode:
  navigate`; without fetch metadata, a GET without `Upgrade` that accepts `text/html`), a refusal
  the Hub gives on its own behalf on the relay, the redemption or the enter route is 303 to
  `/machines?machine=<id>&reason=<code>` (no-store) instead. What the machine answers is relayed
  as it is, whatever the request; the 403 `origin_not_allowed` and 404 `not_a_machine` stay JSON.
- The Hub's own routes (`/api/v0/*`, `/tunnel`, `/healthz`) are matched exactly, so
  nothing under `/m/<machine-id>/` can reach them: `/m/<id>/../healthz`, `%2e%2e` and the
  like are relayed to the machine as the paths they spell. A path outside `/m/` that names
  no route is the web shell's page (200 HTML).

The two text frames after the standard `hello` and `welcome` (`machine`, `tunnel-ready`) share one type,
`page_tunnel::ConnectionMessage`, so the Hub and the gate cannot drift apart.

## Vectors

`crates/page-tunnel/vectors/v0.json` holds golden frames: every type (data-more and an empty
data-more since 2026-12-07), a text and a binary data frame, a stream id above 255, a close with
each code, and the refusals (the text bit on a data-more among them since 2026-12-07). The
codec's unit tests decode and re-encode them byte for byte; the Hub, the Rust gate and the
TypeScript gate tests use the same vectors. Regenerate with
`cargo run -p page-tunnel --example gen-vectors` and check with `-- --check`.

## Changes

A change to this document is a change to `crates/page-tunnel`, the gate and the Hub at the same
time; the version string `page-tunnel/0` in `hello` and `welcome` changes with it.

- 2026-12-03: the join ticket in `hello` (optional, ignored by a registered machine); the
  two-step sign-in refusals. Neither changes a frame or the version string.
- 2026-12-03 (later): machine routing moves from the Host name to the path `/m/<machine-id>/` on
  the Hub's origin, so a machine needs no domain name. The Hub redeems the enter ticket itself
  and checks the client address that the reverse proxy passes. Hub only: no frame or version
  change.
- 2026-12-03 (evening): the first release has no permission levels. A grant is access to one machine for one
  account, with the expiry chosen at confirmation, and DSH's own rules decide what the page may do.
  Mutual revocation adds two text frames (`access-revoked`, `revoke-access`) and one close reason
  (`machine_revoked`). The version string stays `page-tunnel/0` while the first release is unreleased.
- 2026-12-03 (night, with the local simulation): the refused join ticket is terminal for the
  gate (exit 1); the Rust gate binary's stdin control channel and exit codes 3 and 4; the
  revoked-access tombstone (`access_revoked`, never `forbidden`); the told-once rule for
  `access-revoked`; the client-address rule behind the proxy. Found by the simulation and
  changed in the same night: the enter ticket is bound to the Hub session that asked for it; a
  stream revoked under way answers 403 `access_revoked`; the gate skips the Hub's room roster
  before `tunnel-ready`; the gate exits immediately. No frame change.
- 2026-12-07: the WebSocket message boundary. Frame type 9 `data-more`: a piece of a message
  of the gate's, closed by a `data` frame that is the last piece and names the kind; the Hub
  joins the pieces and the browser gets one whole message, never a truncated one.
  `tunnel-ready` gains the optional `maxMessageBytes` (default 16 MiB), whose absence is a Hub
  built before this day: such a Hub closes the tunnel on a `data-more` frame, so a gate sends
  pieces only when the cap was announced. A message over the cap closes its stream with `limit`.
  The Hub, the Rust gate and the TypeScript gate change together; the version string stays
  `page-tunnel/0` (a gate and a Hub of either build still interwork, by the rule above). The
  record: [tunnel-ws-message-boundary-2026-12-07.md](../docs/implement/tunnel-ws-message-boundary-2026-12-07.md).
- 2026-12-07 (later): the browser hop compresses. The Hub's browser-facing WebSocket is its
  own codec (RFC 6455 + the permessage-deflate subset of RFC 7692, flate2): the metered hop
  carries compressed whole messages, the gate and the tunnel frames are unchanged, and DSH's
  own extensions still never pass. No frame change; the version string stays `page-tunnel/0`.
  The record: [hub-ws-deflate-2026-12-07.md](../docs/implement/hub-ws-deflate-2026-12-07.md).
- 2026-12-06: editorial. The text above states the contract as it stands and stops narrating what
  earlier builds sent or left out; the dated entries of this log are history and stay as written.
  No frame change: a hello still names `room`, and both gates still send `Home`.
