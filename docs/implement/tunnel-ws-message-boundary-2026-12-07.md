# A WebSocket Message Reaches the Browser Whole: the `data-more` Pieces (2026-12-07)

The owner opened a session of more than 100 steps from a phone, through a Hub on the public
address, and the page refused to load its history: `Failed to load history: api gateway: invalid
Remote stream frame (gateway/internal)`. The owner asked for the cause and a fix (paraphrased in
English from a conversation in Chinese), and chose to ship it as `0.1.1`, the first release that
npm's trusted publishing puts out.

## The Gap

A WebSocket message of DSH's that did not fit one `data` frame was cut, and every part was sent
as an ordinary `data` frame. The browser's page takes one `data` frame for one whole message,
so it met a truncated JSON message, refused it and closed the stream with 4002.

Where the cut was made, in both gates: the TypeScript one
(`packages/drc-gate/src/stream/websocket.ts`) and the Rust one (`crates/gate/src/tunnel.rs`,
`relay_websocket`) took `min(what is left, maxDataBytes, credit available)` bytes of the message
and sent them as a `data` frame with the message's text bit. Three things made it fire:

- A message over `maxDataBytes` (1 MiB): 118 of the owner's 2,366 session files are over 1 MiB
  compressed, the largest 20 MB, so the history of a long session is one large message. Raising
  the cap would only move the failure.
- A burst: two messages back to back, the first leaving less credit than the second needs. The
  second was cut at the credit left, although it was small. This is why a short session could
  fail too.
- The Hub delivered every frame as it came (`crates/hub/src/tunnel/relay.rs`, `ws_bridge`), one
  browser message each, so it could not know that the parts belonged together.

The contract allowed it: a sender "splits a body longer than `maxDataBytes` into several `data`
frames", and did not except a WebSocket message. The Hub also capped the browser socket's write
buffer at two data frames, so a message it might have joined over about 2 MiB would have been
refused by the socket before it was queued (a finding of the earlier audits).

## Decisions

### A piece is its own frame type: `data-more` (type 9)

- **Rule.** A WebSocket message of the gate's that does not fit one `data` frame travels as
  `data-more` pieces closed by one `data` frame. The final `data` frame carries the last piece
  and the type bit that names the kind of the whole message. A `data-more` frame has no type bit
  (`0x89` is an unknown type). It takes credit and is bounded by `maxDataBytes` exactly like a
  `data` frame; its payload may be empty; `credit`, `ping` and `pong` may come between two
  pieces. An `end`, a `close` or the end of the tunnel discards the pieces. On an HTTP stream a
  `data-more` is body bytes. Only a gate sends it; a Hub, a gate or a body reader that receives
  one treats it as `data` with the text bit off. A message that fits one frame and whose credit
  is whole is sent as before, byte for byte; one whose credit is short goes out as pieces too
  (the review below says why).
- **Reason.** The receiver must be able to tell a part from a message, and nothing in a `data`
  frame can say so without breaking every existing frame. The kind stays on the final frame so a
  message that fits one frame is unchanged on the wire.
- **Where.** `crates/page-tunnel/src/frame.rs` (`FrameType::DataMore`, `Frame::DataMore`),
  `limits.rs`, `vectors.rs`; `packages/drc-gate/src/codec/frame.ts` and `limits.ts`. The
  vectors' pinned unknown type moved from 9 to 10.

### The Hub joins the pieces, and judges the message whole

- **Rule.** `ws_bridge` keeps the pieces of one message and sends the browser one message when
  the final `data` frame arrives: text when that frame's bit is set and the WHOLE message is
  UTF-8, otherwise binary (a text message that is not UTF-8 is binary, as before the change).
  The pieces may cut a multi-byte character, so no piece is ever judged alone. A message whose
  pieces run past `maxMessageBytes` closes the stream with `limit` and the browser gets nothing
  of it. The browser socket's `max_write_buffer_size` is `maxMessageBytes + 2 * maxDataBytes +
  1024`, so the one send of a whole message is never refused by the buffer.
- **Reason.** The Hub is the only side that sees the whole message and the browser's socket.
  The buffer cap was raised because tungstenite refuses a message larger than the write buffer
  before it queues it, which would have lost exactly the messages the change is for.
- **Where.** `crates/hub/src/tunnel/relay.rs`, `registry.rs`, `socket.rs`, `mod.rs`.

### `tunnel-ready` announces `maxMessageBytes`, and its absence forbids the pieces

- **Rule.** `tunnel-ready` carries the optional `maxMessageBytes` (camelCase, default 16 MiB,
  the gates' own RFC 6455 reader cap). A gate sends `data-more` only when it was announced. A
  Hub built before this day sends none, and closes the WHOLE tunnel with 1008 `bad tunnel frame`
  on a `data-more` frame: to such a Hub a gate never splits a message. A message the credit does
  not cover at that moment closes its stream with `limit`, as one over `maxDataBytes` does (an
  explicit refusal, where before it was a silent corruption): the Hub grants credit when it
  receives a frame, so a gate that holds a whole message and waits for credit waits for nothing.
  With the cap announced, a message over it closes the stream with `limit` before any piece is
  sent, and one the credit does not cover goes out as pieces of what the credit allows.
- **Reason.** Gates are updated with the plugin and the Hub by hand on the owner's server; the
  two will meet in both orders. The rule makes every pairing safe: the worst case of an old Hub
  is a refused stream (a message over 1 MiB, or over the credit left), never a dead tunnel,
  never a hung stream and never a truncated message.
- **Where.** `crates/page-tunnel/src/connection.rs` (`TunnelReady::max_message_bytes`,
`tunnel_ready_with`), `crates/hub/src/tunnel/mod.rs`, `crates/gate/src/tunnel.rs`
(`TunnelLimits::max_message_bytes`), `packages/drc-gate/src/codec/connection.ts`
(`maxMessageBytesOf`) and `src/tunnel.ts`.

### The version string stays `page-tunnel/0`

- **Rule.** No wire identifier changes: not `page-tunnel/0`, not `drc.pagetunnel.v0`, not a route.
- **Reason.** The change is additive under the rule above, and a gate and a Hub of either build
  still interwork; the owner's decision is to keep the line's identifiers.

## Verified

The verifications actually run, on 2026-12-07:

- `cargo test -p page-tunnel -j 4`: 29 + 3 + 3 passed. The vectors file was regenerated
  (`cargo run -p page-tunnel --example gen-vectors`, 45 cases, was 40) and `-- --check` passes.
  A test asserts that every frame type's name in the vectors is its `as_str`: the first cut
  serialized `DataMore` as `datamore` (serde's lower-case), which the TypeScript codec refused.
- `packages/drc-gate`: typecheck passes; `node --test test/*.test.ts` 67 passed. Four tests were
  added to `test/gate.test.ts` against the in-process fake Hub and fake DSH: a 3 MiB + 12,345
  byte text message arrives as 16 `data-more` pieces and one `data` frame under a 64 KiB data
  frame and joins byte for byte; two 600 KiB messages back to back keep their boundary (the
  second waits for credit, sends nothing of itself short); against a Hub that announced no
  `maxMessageBytes` no piece is ever sent, two small messages go whole and one over
  `maxDataBytes` closes the stream with `limit`; a message of three-byte characters cut by a
  piece boundary arrives whole as text, and one over `maxMessageBytes` closes with `limit`.
- `cargo test -p dsh-gate --test tunnel -j 4`: 19 passed. Three tests were added: a
  3 MiB + 12,345 byte message of the fake DSH reaches the fake Hub as three `data-more` pieces
  and one `data` frame, byte for byte, each piece within the credit the gate had; against a Hub
  that announced no cap no piece is ever sent and a message over `maxDataBytes` closes with
  `limit`; a message over `maxMessageBytes` closes with `limit`. The fake DSH answers
  `big:<bytes>` with one text message of that size (its WebSocket limit was raised to DSH's 16 MiB).
- The Hub, in WSL (Ubuntu) against a real PostgreSQL 16 (`docker run postgres:16-alpine` on a
  loopback port of its own; `DRC_PG_URL` set for the run; `CARGO_TARGET_DIR` in the WSL home):
  `cargo test -p dsh-remote-hub -j 4` passed 105 + 4 unit, 15 accounts, 7 admin, 6 admission,
  7 passkeys and 37 tunnel tests. The tunnel file gained four cases, on a tunnel whose data frame
  is 4096 bytes: a 20,000-byte greeting arrives as four `data-more` pieces and one `data` frame
  and the browser gets ONE text message (and the same bytes as one binary message when the final
  frame has no text bit); a greeting of two-byte characters cut by the first piece boundary
  arrives whole as text; pieces past `maxMessageBytes` close the stream with `limit` and the
  browser gets a 1009 close and nothing of the message (once by a piece, once by the final frame
  only), the tunnel staying open; an HTTP body sent in pieces is delivered as the body. Unit tests
  cover the registry (a piece takes credit like data and is body bytes on an HTTP stream) and
  the socket (`0x89` is a bad frame; a piece over `maxDataBytes` closes its stream with `limit`).
- Found on the way, and kept as it is: the Hub's `/tunnel` socket takes no message larger than
  `maxDataBytes` (`crates/hub/src/router.rs`, the tunnel upgrade), so a Hub configured with a
  data frame smaller than a hello, an `open` or a `head` refuses its own gates before any stream.
  The default (1 MiB) is far above every one of them. The first cut of the piece tests used 1024
  bytes and never reached `tunnel-ready`; they now use 4096.

## Review

An independent-model review (a reader with the drc-review questions, given the diff; no cargo, no
`node --test` on its side) found one blocker and six suggestions; the lead verified each against
the code before acting. Self-review: the emission sites of `0x09` (one per gate, both behind the
announced cap) and the old Hub's codec at `84ffc7a` (`FrameType::ALL` of 8, so `0x09` is
`UnknownType`) were read directly.

- **`1 (blocker, adopted): a message that fits one frame but not the credit left was never sent.**
  The first cut made the final `data` frame wait for the credit of all that is left. The Hub
  grants credit only when it receives a frame (`crates/hub/src/tunnel/registry.rs`, `inbound`:
  `consume` then `take_grant`), and a gate that waits sends nothing, so the wait never ended:
  the stream hung in the DSH-to-browser direction with no close and no log. The committed gate
  never did this (it waited only at zero credit, and cut the message: the corruption being fixed).
  Corrected in both gates: the final frame goes out only when the credit covers it; otherwise a
  piece of `min(left - 1, maxData`ytes, credit)` goes out at once, and the gate waits only at zero
  credit, which the Hub always answers. The test that had encoded the wait ("a burst of small
  messages") was rewritten to assert the piece; a Rust twin was added (`never_waits`: the piece
  must arrive within 700 ms, before the fake Hub's 2 s grant).
- **`1, the no-cap path (adopted, wider than the review proposed):** to a Hub that announced no
  `maxMessage`ytes` nothing may be split, and the same wait would hang the same way. The review
  offered "close with `limit` when the deadlock is certain (`available > initial / 2`)"; the lead
  found the condition wider: the Hub grants only on receipt, so ANY message the credit does not
  cover at that moment can never be sent whole. Such a message now closes the stream with `limit`
  at once, in both gates, with a test each. The record's rule and the contract say so.
- **S1 (adopted):** the Rust gate sent an empty `data-more` piece once per browser frame during a
  credit drought (one `recv`, then `take` of 0). The two waits became one loop that waits at zero
  credit until credit arrives. The lead's first correction of this loop broke the other rule
  (`!whole_frame` bypassed the zero-credit wait and spun on empty pieces: the existing 3 Mi` test
  hung at 96% CPU for 23 minutes); the second cut has one condition, and the 3 Mi` test passes.
- **S2 (rejected, kept as is):** a zero or malformed `maxMessage`ytes` fails the session in Rust
  (reconnect) and is treated as absent in TypeScript. `oth are safe and the Hub always sends a
  positive value; a unification now would touch a parser for no observed failure. Recorded as a
  known difference.
- **S3 (adopted):** the contract's "a Hub that receives one treats it as `data`" was true for HTTP
  streams only; corrected in `protocol/page-tunnel-v0.md` to name the WebSocket join.
- **S4 (adopted):** the TypeScript no-cap test now asserts the `data-more` count, not only the
  `data` frames; `codec.test.ts` pins 45 vectors; the two stale counts ("47 full pieces",
  "16 pieces") were corrected. The Hub's discard of pieces on `end`, `close` or the tunnel's end
  is read as right but still has no test of its own: under Not Verified.
- **S5 (adopted):** the TypeScript `tunnel ready` log line carries the message cap, as the Rust one.
- **S6 (adopted):** `AGENTS.md` no longer says every package is 0.1.0; the plugin is 0.1.1.
- **T1 (not verified):** how often the credit band is hit on a live session is not measured.
- **After the review (2026-12-07 02:58 +08:00):** the plugin was packed again from the committed
  tree (`b11fc9e`; the bundle carries the corrected gate, checked by its new log line), installed
  into the e2e profile in place of the first cut, and the e2e DSH restarted. The Chromium run was
  repeated on the same five sessions through the WSL Hub: 33 Remote stream frames, the same four
  messages over 1 Mi` (9,135,897 / 4,804,182 / 2,459,050 / 1,487,278 bytes) arriving whole, 0 frame
  errors, no `Failed to load history`. The Hub's log: `tunnel ready conn=3` after the
  restart, 0 `ERROR`.
- **Deployed (02:56 +08:00):** the Hub of `b11fc9e` built in WSL (sha256 `a7e23003...`, 13,459,624
  bytes) was installed on the swiss target `test` in place of the build of 2026-12-06 (kept as
  `dsh-remote-hub.pre-0.1.1`); the service restarted, `/healthz` 200 with PostgreSQL on, and both
  machines of the owner reconnected within a second (their plugins are still 0.1.0: the
  new-Hub-old-gate pairing, where nothing is split). The owner's `web` profile now holds the
  published 0.1.1 and takes it at the next start of DSH.

## The Real Artifacts

The owner asked for an end-to-end run in WSL, with the long sessions a phone could not load
through the Hub (2026-12-07 01:25 +08:00). What ran, all built from this working tree:

- The Hub: `cargo build --release -p dsh-remote-hub` in WSL (Ubuntu, cargo 1.99.0; 1m 42s), run
  there on `0.0.0.0:50591` with `HUB_ADMISSION=open` and the same throwaway PostgreSQL 16.
  Its `/healthz` answered with PostgreSQL enabled.
- The plugin: `pnpm pack` of `packages/dsh-plugin` at 0.1.1, added to a second DSH profile
  (`dsh e2e --from-default-profile web`, then `dsh plugin --profile e2e add <tarball>`), run as
  DSH 0.2.2-rc.5 on port 3081 under its own `DSH_HOME` (the plugin keeps the device identity
  and the joined Hub under the DSH home, so a second profile on the shared home would have read
  the owner's machine and its Hub). That home holds a copy of one session folder of the owner's
  (`english`, 36 files, 73 MB, the largest session file 19 MB compressed).
- The join, as the pages do it: `account add` with a password, the second factor turned on through
  `/api/v0/totp/setup` and `/verify`, `POST /api/v0/machines/join` for the ticket, the plugin's
  `POST /api/dsh-remote-computer/join` with `hubOrigin` after its 409 asked for it,
  `/api/v0/prove` with an authenticator code, `/api/v0/machines/join/confirm` (the match code
  the plugin showed), and `GET /api/v0/machines/<id>/enter` as a navigation (`Sec-Fetch-Mode:
  navigate`: the Hub hands the ticket and the machine cookie to a navigation only). The machine
  was listed `online`, `pending: false`, and the Hub's log shows `tunnel ready`.
- A real Chromium (puppeteer-core 26 driving Chrome, headless, 1400x900) opened the machine page
  through the Hub (`/m/<id>/`: 200, DSH's page with `__DSH_BOOT__`, 37 relayed requests, the
  plugin's row among the page's own), dismissed the preview note, and opened the five sessions of
  the history in turn (the owner's English-site work: a deployment task run in PTC mode with two
  subagents, a hand-over session with 23 subagents, the IP certificate session, a project setup
  session, and a Go upgrade; their titles are in `.local/e2e-ws-report.json`). The gateway's Remote stream (`ws://.../m/<id>/api/remote.mux`)
  was measured frame by frame with the DevTools protocol (`.local/e2e-ws-report.json`):
  24 text frames received, 4 of them over 1 MiB: 9,135,897 bytes, 4,804,182, 2,459,050 and
  1,487,182 (each one JSON frame `{"type":"item","streamId":...}` that `parseRemoteStreamServerMessage`
  accepted); 0 frame errors, 0 `Failed to load history`, 0 `invalid Remote stream frame`, the
  socket open after the last session. The page showed each session's turns (5 to 13 turn stamps,
  2 to 6 completed-turn marks). The Hub's log for the run: 0 `ERROR`, 0 panics, 0 `limit`; every
  WebSocket stream ended `browser-closed`. The relayed page assets came whole too (two plugin
  bundles of 5.3 MB in 249 chunks and 2.0 MB).
- What this is: DSH's `dsh-api-gateway/src/client/stream-client.ts` throws `api gateway:
  invalid Remote stream frame` when a text message of that socket is not one whole JSON frame;
  the old Hub delivered each piece of a large gate message as a message of its own. The frames
  above are the kind that failed on the phone, and arrived whole.
- Why the negotiation is safety-critical, checked in the deployed Hub's codec rather than assumed:
  `crates/page-tunnel/src/frame.rs` at `84ffc7a` has `FrameType::ALL` of 8 and
  `from_wire_byte(0x09)` is `None`, so the Hub of 2026-12-06 answers a `data-more` piece with
  `UnknownType` and closes the whole tunnel (`bad tunnel frame`); every stream on it dies. That
  is what a gate avoids by never sending a piece to a Hub that announced no `maxMessageBytes`.
- Not part of this run: the Chromium was driven by script, not by a person on a phone; the
  Hub was a loopback one without TLS; the mixed-version path (plugin 0.1.1 against the old Hub)
  was covered by the gate tests, not by this Hub.

## Not Verified

- Nothing was deployed while this record was written. The deployed Hub is the build of 2026-12-06,
  which announces no `maxMessageBytes`: the plugin `0.1.1` against it never splits a message and
  refuses one over 1 MiB with `limit` (an explicit error, no longer a truncated history); the
  pieces are used once the Hub is redeployed.
- The Hub's browser-side write buffer was sized by reading tungstenite. The real-artifact run
  above delivered a 9.1 MB message through a real Chromium socket with the default limits; a Hub
  configured with a larger `maxMessageBytes` was not exercised.
- Browser-to-Hub messages over 1 MiB stay refused by the Hub's reader (`max_message_size`):
  a finding of the earlier audits, not changed here.
