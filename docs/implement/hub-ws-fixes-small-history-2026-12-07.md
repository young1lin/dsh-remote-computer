# Hub WebSocket fixes and the small history first open

Date: 2026-12-07. Scope: local code, an installable patch kit, and verification only.
No release and no deployment in this round; those are handled separately.

This record covers three changes and one local end-to-end run:

1. A version-pinned patch kit that makes the DSH history first open small and caps
   every history page at a soft byte budget.
2. A fix to the Hub tunnel reader so a buffered continuation frame completes on the
   first `next()` call instead of stalling on the network.
3. A restriction of the Hub browser-hop compression to the `/api/remote.mux` channel
   only, leaving ordinary forwarded WebSockets plain.

Related records: [the browser hop compresses](hub-ws-deflate-2026-12-07.md) and
[a WebSocket message reaches the browser whole](tunnel-ws-message-boundary-2026-12-07.md).

## 1. Small first open and the page byte budget

The DSH source tree on this machine is partial (it has no `session-controller`
package), so a source build of the controller is not possible here. The deliverable
is therefore the task's fallback: a version-controlled, version-checked, repeatably
applicable patch kit under [patches/dsh-session-controller](../../patches/dsh-session-controller/README.md).

The kit pins `@deepseek-ai/dsh-api-session-controller` at `0.2.2-rc.5` and carries six
patched files (the history paginator and the browser client). Two client constants
change the windows the browser asks for:

- first open: `{ maxMessages: 8, turnWindow: { minMessages: 2, minTurns: 1 } }`
- load earlier: `{ maxMessages: 500, turnWindow: { minMessages: 50, minTurns: 2 } }`

The server-side `paginate()` gains a soft byte budget (`DEFAULT_MAX_PAGE_BYTES = 1 MiB`)
measured over the serialized UTF-8 `records` JSON. Whole message groups stay intact;
a single oversized group still travels whole and still advances the cursor, so a page
is at most the budget plus one group. The `turnWindow` and `maxMessages` semantics are
unchanged.

- `apply.mjs` refuses any other package name or version, then does a three-way SHA-256
  check per file (original -> apply, already patched -> skip, drifted -> refuse) and
  syntax-checks the patched bundles.
- `verify.mjs` checks every file hash and five functional markers in the real install.
- `test.mjs` runs the pagination suite: **6391 checks pass** on both the module code and
  the extracted bundle code, including the byte-budget and oversized-group cases.

Clean-install reproducibility was proven by restoring the six originals and re-applying
the kit from scratch (restore -> apply 6 -> verify). The kit takes effect only after the
DSH web host restarts; a DSH upgrade wipes it and it must be re-applied.

## 2. The tunnel reader drains buffered frames first

In [crates/hub/src/tunnel/ws.rs](../../crates/hub/src/tunnel/ws.rs) `WsReader::next` used a
let-chain loop that, after a frame whose `on_frame` returned `None` (a non-final
fragment), waited for a network read even when a second complete frame was already in
the buffer. Two normal fragments arriving in one buffer read therefore stalled.

The loop now parses a buffered frame first and only awaits `read_buf` when no complete
frame is buffered. `WsReader`/`WsWriter` became generic over `AsyncRead`/`AsyncWrite` so a
test can drive them with an in-memory duplex.

Two regression tests were added:

- `a_buffered_continuation_completes_on_the_first_next`: the client writes two normal
  fragments in one write and stays quiet; the first server `next()` must return the whole
  text (2 s timeout). Restoring the old let-chain loop makes this test fail with
  `Elapsed(())`, proving it catches the original bug.
- `buffered_whole_messages_drain_without_the_network`.

## 3. Compression is mux-only

In [crates/hub/src/tunnel/relay.rs](../../crates/hub/src/tunnel/relay.rs) `relay_websocket`
now computes `compress` from the request path with the query stripped
(`request.path.split('?').next() == Some("/api/remote.mux")`) and only calls
`ws::negotiate` when `compress` is true. Ordinary forwarded WebSockets stay plain.

The existing mux behavior is preserved: level 1, the 1 KiB text threshold,
`no_context_takeover` both ways, server window 15, and the gate's `data-more` pieces are
joined into a whole message before compression.

Three tests were added in [crates/hub/tests/tunnel.rs](../../crates/hub/tests/tunnel.rs):
the mux channel with a query string compresses; the mux channel without a browser offer
stays plain; an ordinary WebSocket path (`/ws-big`) does not compress even with an offer.
The fake gate now forwards the full request path (query included), matching the real gate.

## Verification run

- `node scripts/verify-all.mjs --only docs,rust`: **both gates pass** (docs and rust),
  serially, with the scratch PostgreSQL container `<scratch-pg-container>` and
  `DRC_PG_URL=<scratch-pg-url>`. The Rust tunnel integration tests ran
  against that independent PostgreSQL (not skipped).
- Tunnel suite: **49 tests pass** (including the three new compression tests and the two
  new reader regression tests). The ws codec unit tests: **11 pass**.
- Pagination suite: **6391 checks pass**.
- The real installed artifact was checked: the Host-served
  `@deepseek-ai/dsh-api-session-controller/lib/client.js` carries both window constants
  (`maxMessages:8` and `maxMessages:500`), and `verify.mjs` passes on the real install.

## Local end-to-end run

A real local stack was assembled: the patched installed DSH (`0.2.2-rc.5`) on an
isolated `DSH_HOME` host (port 3099), a freshly built Hub binary carrying the fixes above
(port 50591, open admission, a disposable `e2e` account), the real plugin gate joined to
that Hub, a byte-counting TCP proxy (50599 -> 50591), and headless Edge driven through the
proxy. The session was a **synthetic 240-turn long session** (1680 events, ~2.76 MB log
body) crafted as a multi-frame zstd v4 log.

The browser opened the session, then triggered "load earlier". Both requests were
captured from the real browser through the real Hub and gate:

- First open (WebSocket `session/follow`):
  `maxMessages: 8, turnWindow: { minMessages: 2, minTurns: 1 }`.
- Load earlier (HTTP `POST /api/session/page`):
  `maxMessages: 500, turnWindow: { minMessages: 50, minTurns: 2 }`, `beforeSeq: 1673`.

Measured results:

| Quantity | First open | Load earlier |
| --- | --- | --- |
| Turns returned | 1 (turn 240) | 17 (turns 223-239) |
| Records returned | 11 | 119 |
| Uncompressed `records` JSON | 12,170 B | 199,394 B |
| Whole decoded response | 66,058 B (follow frame) | 199,538 B (HTTP body) |
| Hub -> browser wire down | ~11,193 B | ~4,218 B |

The pages connect: the load-earlier page's newest seq is 1672, exactly one below the
first open page's oldest seq 1673, so old messages join seamlessly.

The browser-hop WebSocket negotiated
`permessage-deflate; server_no_context_takeover; client_no_context_takeover;
server_max_window_bits=15; client_max_window_bits=15`, confirming the mux compression is
active on the real browser hop.

**Measurement scope.** The wire-down figures are the byte-counting proxy's downstream
delta over each phase window (12 s open, 9 s load-earlier), so they include the compressed
history response plus concurrent mux control and terminal/job/git stream traffic during
that window; they are not the history frame alone. The uncompressed `records` JSON column
is the history payload itself. The synthetic text is highly repetitive and compresses
very well, so these wire figures are a lower bound; a real session compresses less. For
reference, the real `b257e2b4` session measured earlier went 8.55 MB original first page
-> 1.02 MB byte cap -> 115 KB small window -> 36 KB compressed.

## Adoption steps for an existing 0.2.2-rc.5 user

1. `node patches/dsh-session-controller/apply.mjs` (defaults to the npm global install;
   set `DSH_PKG` to point elsewhere). It applies only to `0.2.2-rc.5` and skips files
   already patched.
2. `node patches/dsh-session-controller/verify.mjs` to confirm the hashes and markers.
3. Restart the DSH web host so the patched server bundle and client are served.
4. After any DSH upgrade, re-run apply (the upgrade wipes the patch).

The Hub fixes (parts 2 and 3) ship in the Hub binary; rebuild and redeploy the Hub to
adopt them (deployment is out of scope for this round).

## Limitations and what was not verified

- The DSH change is a version-pinned in-place patch, not an upstream source build: the
  local source tree lacks the controller package. It is pinned to `0.2.2-rc.5` and a
  different version is refused.
- The byte budget is soft: one oversized message group travels whole, so a page can
  exceed 1 MiB by at most one group.
- The end-to-end run used a synthetic session and a disposable local account; it did not
  exercise a real multi-machine deployment, TLS, or the public test server.
- The load-earlier button's React onClick did not fire under synthetic headless clicks;
  the request was triggered by invoking the handler directly, which produced the genuine
  `POST /api/session/page` through the Hub. The request shape and response are real; the
  click-delivery path in headless Edge was the only artificial step.
- No release tag, npm publish, or server deployment was performed in this round.
