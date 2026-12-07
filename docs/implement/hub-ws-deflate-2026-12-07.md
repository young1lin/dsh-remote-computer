# The Browser Hop Compresses, and the First Open Is Small (2026-12-07)

Status: implementing

## The request

The owner's plan of 2026-12-07 (after the byte-cap patch on the installed DSH Host earlier the
same day): deliver two things for the phone that opens a long session through the Hub.

1. **Hub egress compression.** Only the Hub -> browser `/api/remote.mux` WebSocket negotiates
   standard `permessage-deflate`, starting at **level 1 and a 1 KiB text threshold**: small live
   updates travel as they are, large history JSON compresses. The Hub joins the `data-more`
   pieces first (the contract of 2026-12-07) and the WebSocket layer compresses the whole
   message; the message caps keep applying to the ORIGINAL size. The browser inflates on its
   own; the official page and every existing gate are unchanged. Gate -> Hub compression is a
   later option if the machine's uplink or the Hub's ingress ever needs it.
2. **A small first open in the DSH client.** Opening a session and clicking "load earlier"
   share one window today (`maxMessages: 500`, `turnWindow {minMessages: 50, minTurns: 2}`).
   The first open gets its own: `maxMessages: 8`, `turnWindow {minMessages: 2, minTurns: 1}` -
   the latest turn first; scrolling up keeps the larger page. The installed 0.2.2-rc.5 Host
   already validates and serves these parameters; the client bundle is the artifact to patch.

The owner's own measurement (on their machine, a multi-turn sample, local WebSocket bytes):
first open at level 1 = 13.7 KiB, at level 6 = 11.3 KiB, level 1 with the small first open =
6.4 KiB. Public-network latency and Hub CPU were not measured there; this record's verification
section says what was measured here.

## Facts established here

- DSH itself already compresses DIRECT browser connections: `dsh-api-gateway`
  `websocketCompression` defaults to `'deflate'`, `ws` `perMessageDeflate` at zlib level 1,
  compressing text frames of at least 1024 bytes (`stream-server.ts`). The uncompressed path
  is exactly the relay: the gate strips `sec-websocket-extensions` when it dials DSH
  (`packages/drc-gate/src/upstream.ts`), and the Hub's contract pinned that no extension is
  agreed with the browser (`protocol/page-tunnel-v0.md`, the 101 rule; the test
  `a_websocket_of_the_page_echoes_in_both_directions`).
- The relay terminates the browser's WebSocket at the Hub (`ws_bridge`), so compression is
  per hop: compressing the gate's loopback dial would save the phone nothing. The browser hop
  is the metered one.
- Crate survey (2026-12-07, registry sources read): tungstenite 0.28/0.29/0.30 has NO
  permessage-deflate and rejects every RSV bit (`NonZeroReservedBits`); axum 0.8's ws extract
  is tungstenite without the extension; fastwebsockets 0.10 states "permessage-deflate is not
  supported yet"; ws-tool 0.11.1 implements it but hardcodes zlib **level 9, memLevel 9**,
  offers no threshold, keeps the state fields private, and pulls the C dependency libz-sys.
  No maintained crate meets the owner's parameters.

## Decision: a focused codec in the Hub, flate2 underneath

Replace ONLY the browser-facing WebSocket handling (`relay_websocket`'s upgrade and
`ws_bridge`'s socket) with a self-contained RFC 6455 server codec plus the RFC 7692
`permessage-deflate` subset, in `crates/hub/src/tunnel/ws.rs`, on the hyper-upgraded IO.
Compression uses flate2 (pure Rust, miniz_oxide backend; no C dependency). The `/tunnel`
endpoint, the gate's DSH dial and the page-tunnel frames are untouched.

Alternatives rejected: ws-tool as-is (level 9 against the owner's explicit level 1, no
threshold, C build on both gate machines); forking ws-tool (vendored unsafe zlib FFI);
passing compressed bytes through the tunnel (a contract change across both gates, and the
Hub still could not emit RSV1 frames through axum); a Node sidecar (the Hub is one binary).
The repository already keeps a hand-written RFC 6455 codec where libraries do not fit (the
TypeScript gate's `ws/rfc6455.ts`); this is the same practice on the server side, bounded by
cross-implementation vectors and the existing relay rig.

### The codec's rules

- Negotiation: the first compatible `permessage-deflate` offer is agreed with
  `server_no_context_takeover; client_no_context_takeover`. The Hub's compressor has one window
  size (miniz_oxide, 15 bits), so an offer demanding a smaller SERVER window is declined; the
  browser's own window (8-15) is negotiated down when it asks, and the 15-bit inflater reads
  any smaller window's stream. No compatible offer: plain RFC 6455, no extension header. DSH's
  own `sec-websocket-extensions` are still never forwarded; only `sec-websocket-protocol` is.
- No context takeover in either direction: every message compresses independently (fresh
  flate2 streams), so memory is bounded per message and a lost message cannot poison the next.
- Outbound: TEXT messages of at least 1024 bytes compress at level 1 (raw deflate, trailing
  `00 00 FF FF` removed, RSV1 on the first frame); binary and smaller text travel uncompressed
  (RSV1 clear - legal per RFC 7692). Messages fragment at `maxDataBytes` AFTER compression.
- Inbound: RSV1 messages are joined whole, the sync marker appended, raw-inflated with the
  negotiated client window; the cap applies to the INFLATED size. Uncompressed messages pass
  through. Text is UTF-8 judged whole (1007), as the bridge already judges the gate's text.
- Caps and faults (all on the original bytes): inbound frame and message at `maxDataBytes`
  (1009), control payload over 125 or fragmented (1002), unmasked client frame (1002),
  RSV2/RSV3 or misplaced RSV1 (1002), broken continuation (1002), invalid close payload (1002),
  invalid deflate data (1002). A fault sends the close and ends the stream as `browser-error`.
- Close: a browser close is echoed (its code when valid) and ends the stream; the Hub's own
  closes (revoked, limit, gate end) send the mapped code as before. Ping is answered with pong.
- The bridge's `data-more` joining, UTF-8 judgement, `maxMessageBytes` cap and credit rules are
  unchanged; compression sits below them, on the whole message.

### The DSH client patch (installed 0.2.2-rc.5, in place)

`OPEN_PAGE_OPTIONS = { maxMessages: 8, turnWindow: { minMessages: 2, minTurns: 1 } }` beside
the existing `HISTORY_PAGE_OPTIONS`; `doOpen` uses it, `prepareOlder` and the turn jump keep
the larger window. Artifacts: `src/client/sessions/session.ts` (canonical) and
`lib/client.js` (the bundle the Host serves the browser). The Host's `validateHistoryWindow`
already accepts the parameters; the 1 MiB page byte cap of earlier today stays as the backstop
for a turn with hundreds of steps. The re-apply kit under
`.local/dsh-history-byte-cap/` grows to cover the new files.

## Verification plan

- Codec unit tests with cross-implementation vectors (Node zlib produces the compressed
  fixtures; the Rust codec must inflate them, and Node must inflate the codec's output).
- The relay rig: negotiation agreed/refused, a compressed greeting on the wire (RSV1), the
  threshold (small text uncompressed), pieces joined then compressed, caps and faults, close
  echo, and the uncompressed path unchanged.
- `node scripts/verify-all.mjs` gates; the first-open measurement on the owner's real sessions
  (old window vs new window, bytes of the page the Host would send).
- Live: the running Hub + gate + a browser on the relayed page (what the phone sees).

## Evidence

- `cargo test -p dsh-remote-hub -j 4 --no-fail-fast` in WSL (Ubuntu) against a disposable
  scratch PostgreSQL (`<scratch-pg-container>`, postgres:16-alpine, trust auth, <scratch-pg-port>, started in
  the same WSL session as the tests): **112 unit + 4 binary + accounts 15 + admin 7 +
  admission 6 + passkeys 7 + tunnel 40, all passed**. The tunnel suite includes the three new
  cases (negotiation + compressed greeting on the wire + both-way echo + close echo; pieces
  joined before compression with the multi-byte greeting; the 1002/1009 faults) and the
  updated plain-path case. The raw browser client speaks the extension independently of the
  Hub's codec (hand-written handshake, fixed mask, flate2), and the accept key is checked
  against the RFC 6455 example vector.
- Codec unit tests (7): the RFC accept vector, negotiation (browser offer, valued windows,
  unknown parameters, a smaller server window declined), the Node-zlib fixture inflated byte
  for byte, the round trip, an incompressible payload whose compressed form grows, the
  inflation cap refused while it grows, close-payload validation.
- A first run found a real bug: `flate2::compress_vec` writes into spare capacity and may stop
  mid-flush; the first codec reserved half the input and could emit an incomplete stream on
  incompressible bytes. Fixed with a completion loop (reserve, compress, until the input is
  consumed AND the sync marker closed the stream); the incompressible-payload test pins it.
- First-open measurement on the owner's real sessions (the patched Host paginate with the
  1 MiB byte cap; `wire` = the page records as one JSON message, raw deflate level 1 with the
  sync marker removed, as the Hub now sends it):

  | session | old window (byte-capped) | new first open | new open on the wire |
  |---|---|---|---|
  | 04db88b0 | 222 ev, 1035 KB | 53 ev, 345 KB | **90 KB** |
  | c6ac09af | 681 ev, 1025 KB | 61 ev, 90 KB | **19 KB** |
  | 552f3e74 | 324 ev, 535 KB | 7 ev, 24.5 KB | **8 KB** |
  | b257e2b4 | 256 ev, 1042 KB (8.55 MB before the byte cap) | 30 ev, 115 KB | **36 KB** |

  The phone's original ~9 MB first page is ~36 KB on the wire with both changes. The latest
  turn of a hundred-step conversation still brings its tool events (53 ev on 04db88b0): the
  byte cap bounds it, and the owner's plan item 3 (a byte budget on the first open, detail
  views for large tool output) remains future work.
- DSH client artifacts patched in place (installed 0.2.2-rc.5): `src/client/sessions/session.ts`
  and `lib/client.js` (`OPEN_PAGE_OPTIONS` for `doOpen`; `prepareOlder` and the turn jump keep
  the larger window). `node --check` passes on the bundle.

- **Live check (real Edge, real Hub, real gate, real DSH)** — the disposable stack: the release
  Hub with the new codec on WSL 127.0.0.1:50591 (scratch PG, open admission, public origin
  http://127.0.0.1:50599), a byte-counting TCP proxy on 50599, the Windows gate
  (`dsh-gate join`, device key under `.local/e2e-device`) launching a second DSH
  (`DSH_HOME=.local/tmp-dshhome`, port 3094, cwd the english repo) with the copied session
  b257e2b4 ("Go Server", the 8.55 MB first-page session). Headless Edge with the machine
  cookie opened the relayed official page:
  - The mux handshake answered 101 with
    `permessage-deflate; server_no_context_takeover; client_no_context_takeover;
    server_max_window_bits=15; client_max_window_bits=15` — real Chrome negotiated the
    extension with the Hub's codec (CDP `webSocketHandshakeResponseReceived`).
  - The page booted, the session opened (its row's focus+Enter), the title "Go Server" and
    the latest turn rendered, the "load earlier" button present, **no** `Failed to load history`, no page
    errors. The small first open cost **54,226 bytes down / 3,444 up on the wire** (the
    decoded WS payloads of that window: 125,219 bytes — the codec compressed them ~2.3x).
  - "Load earlier" pulled the larger window: **300,791 bytes down / 1,926 up**, older turns
    rendered. (The CDP decoded-byte counter missed that window's frames; the wire count and
    the rendered content are the evidence.)
  - Against the owner's original phone experience (8.55 MB first page, uncompressed): the
    same session now opens at ~53 KB on the wire.
  - Scripts and outputs: `.local/dsh-history-byte-cap/live-*.cjs`, `live-counts.json`,
    `live-browser-result.json`, `live-browser.png`. The production Hub (the pinned
    the owner's public Hub) and the owner's live DSH were never touched.

## Review

Self-review (lead, code review of the diff against the drc-review checklist), 2026-12-07:

- **No blockers.** Admission is untouched: `take_ws_upgrade` validates exactly what axum's
  extractor did (GET, the upgrade/connection tokens, version 13, a 16-byte key); the Origin
  refusal, the session/access/online checks and the second-factor gate run as before. The
  relay still forwards the official page unchanged — compression is transport-level, and the
  rig's byte-for-byte echoes plus the live page prove the browser receives the identical
  messages. `set-cookie` dropping, the `/m/` prefix rule and the Hub's own routes are
  untouched. The tunnel frames, vectors and both gates are unchanged; the contract's 101
  rule and changelog were updated with this record.
- **Budgets**: inbound caps count original bytes (frame and message at `maxDataBytes`,
  inflation refused while it grows — the bomb test); outbound messages stay under
  `maxMessageBytes` (the bridge's `past_cap` before the codec) and fragment at `maxDataBytes`
  after compression. The write path awaits TCP directly (no unbounded buffer); a black-holed
  peer can stall a write until the OS times out — the same exposure the axum sink had, not a
  regression. Stream expiry still closes revoked streams at the loop top.
- **Accepted notes**: (1) a DSH `sec-websocket-protocol` the browser never offered now
  reaches the browser (which must close per RFC 6455) where axum's `protocols()` dropped the
  upgrade first — a pathological DSH case, both ends close, no check skipped; (2) the live
  check opened the session by the row's focus+Enter (a headless mouse click on the title
  landed on the hover card) — DSH's row behavior, untouched by this change; (3) the CDP
  decoded-byte counter missed the load-earlier window's frames, so the wire counts and the
  rendered content are that window's evidence.
- **The flate2 misuse** (compress_vec does not grow the vec and may stop mid-flush) was found
  by the first rig run, fixed with the completion loop, and pinned by the
  incompressible-payload test.
- clippy: no warning on a line this change wrote (the four in ws.rs fixed; the rest are the
  pre-existing patterns of relay.rs/mod.rs/tests).

## Verification summary

- `node scripts/verify-all.mjs --only docs,rust` with `DRC_WSL_DISTRO=Ubuntu`,
  `DRC_CARGO_TARGET_DIR=<cargo-target-dir>` and `DRC_PG_URL` at the scratch
  container: **docs PASS, rust PASS** (the full workspace suite, the Hub's 40 tunnel rig
  tests included, against real PostgreSQL). Output: `.local/verify/20261207-102820/`.
- The earlier with-PG suite run and the live browser check are recorded above; the
  disposable stack (Hub 50591, gate, e2e DSH 3094, proxy 50599, scratch PG) was stopped and
  the container removed afterwards. The production Hub and the owner's live DSH were never
  touched.

## Independent review of 2026-12-07 (range c78fcf0..63b76d3) and dispositions

An independent line-by-line review of ws.rs, the relay integration and the new tests, checked
against RFC 7692, found one must-fix and a few smaller points. Dispositions:

- **MUST FIX — `client_max_window_bits` carried unoffered (adopted, fixed).** RFC 7692
  section 7.1.2.2: a response to an offer without `client_max_window_bits` MUST NOT include
  it; section 7.1.3's simplest offer is bare `permessage-deflate`. `extension_response` always
  emitted it, so a bare-offer client (not a browser — they always send the parameter) would
  fail the handshake. Verified against the RFC text directly. Fix: `Deflate.client_window` is
  now `Option<u8>` (None when the offer lacked the parameter), the response carries it only
  for Some. `server_max_window_bits=15` stays unconditional — section 7.1.2.1 explicitly MAY
  carry it unoffered. Regression tests: a unit case (bare offer -> response without the
  parameter) and the rig case `a_bare_deflate_offer_is_answered_without_client_max_window_bits`
  (a raw client offering bare permessage-deflate negotiates and exchanges compressed messages).
- **MUST — duplicate parameters not declined (adopted, fixed).** Section 7.1.2: an offer
  repeating a parameter name is declined. `negotiate` now keeps a seen-set per offer; unit
  test `an_offer_repeating_a_parameter_is_declined`.
- **64-bit length high bit (adopted, fixed).** RFC 6455 section 5.2: the MSB MUST be 0; now a
  1002 protocol fault rather than relying on the frame cap. Rig case
  `a_frame_length_with_the_high_bit_set_is_a_protocol_fault`.
- **Close codes 1012-1014 (adopted, fixed).** Registered IANA codes, now accepted (1015 still
  reserved); unit case extended.
- **Truncated deflate stream accepted as complete (declined, harmless).** Inherent to the
  sync-flush framing (no end marker distinguishes a complete message from one cut at a block
  boundary); it only affects the sender's own stream, DSH rejects the bad JSON, no security
  impact. The reviewer agreed it is harmless.
- **Synchronous compression on a tokio worker (noted, deferred).** Measured (the ignored
  `bench_deflate_throughput` test, miniz_oxide level 1): **~116 MB/s — 1 MiB in ~9 ms, 10 MiB
  in ~88 ms**. A single-user Hub is unaffected; under many concurrent streams a large page
  could add latency spikes, and `spawn_blocking` is the option then. Not implemented now (no
  measured problem at this scale); the reviewer's estimate was conservative.
- **The DSH-side patches (out of repo, assessed by design).** The reviewer confirmed the
  small-first-open logic matches `paginate`. Two risks acknowledged: an upgrade wipes the
  in-place patch (the re-apply kit covers it; the repo gates cannot see it), and the byte cap
  cuts only at message-group boundaries, so a single event over `maxMessageBytes` (16 MiB)
  still cannot travel — that is the candidate-2 future work (summary-first for huge messages),
  already listed.

Re-verified after the fixes: ws unit tests 10 (incl. the bench), the tunnel rig **42 passed**
against the scratch PostgreSQL, clippy clean on ws.rs.

## Status

done.

## Next action

Commit with explicit paths (no push). The DSH-side patches live in the installed package;
the re-apply kit under `.local/dsh-history-byte-cap/` covers all six files. A production
rollout (the public Hub binary and the other machines' DSH installs) is a separate, explicit
decision.