# @dsh-remote-computer/gate

The page-tunnel/0 gate as a TypeScript library for the DSH plugin: it keeps one WebSocket to the
Hub's `/tunnel`), announces this machine with the signed hello that opens the page-tunnel/0
connection (role `host`, capability `drc.pagetunnel.v0`, an optional join ticket), and turns every
stream the Hub opens into a request to this DSH's official loopback listener with the official
credential. It is the port of the Rust gate (`crates/gate`, recorded in
[docs/implement/gate-v0-2026-12-03.md](../../docs/implement/gate-v0-2026-12-03.md)) and of the
Rust codec (`crates/page-tunnel`); the protocol is
[protocol/page-tunnel-v0.md](../../protocol/page-tunnel-v0.md).

## Public API

`src/index.ts` is the whole surface; the plugin implements/consumes exactly this.

| Export | What it is |
| --- | --- |
| `startGate(opts: GateOptions, events: GateEvents): GateHandle` | Resolve the Hub, check the pin, load or create the device key, run the tunnel. Throws `TypeError` synchronously on options that cannot work. |
| `GateHandle` | `{ state; stop(); leave(); revokeAccess(account) }`. `leave()` sends `{"t":"machine-leave"}` after tunnel-ready, waits for the Hub's close (1008 `machine_left`) or 5 s, then stops: state `stopped`. `revokeAccess(account)` (the account's id on the Hub, decimal) sends `{"t":"revoke-access","account"}` and answers `'sent'`, or `'queued'` while the tunnel is down (sent first at the next tunnel-ready), or `'not-running'` once the gate ended; `TypeError` for an id that is not decimal. |
| `GateState` | `'idle' \| 'connecting' \| 'joined' \| 'bad-ticket' \| 'hub-changed' \| 'revoked' \| 'offline' \| 'stopped'` |
| `GateEvents` | `state(s, detail?)`, `joined({ machineId, name, matchCode })`, `confirmed({ grantExpiresAtMs })` (the Hub's `machine-confirmed` text frame: epoch ms or `null` for never; ignored without a join ticket), `accessRevoked?({ account, name })` (the Hub's `access-revoked`: that account lost its access), `log(line)` (never the ticket, the token or the cookie) |
| `GateOptions` | `hub`, `hubWs?`, `deviceKeyDir`, `name`, `join?`, `upstream`, `loopback`, `pin?`, `log?` (see `src/gate.ts` for each field) |
| `parseJoin(input): { ticket; hubWs?; hubKeyId? }` | A bare code, the Hub's add-machine url (`<origin>/add#ticket=<t>`, an optional `&hub=<key id>`; the `&room=` of an earlier release is ignored), or pasted text around either; `TypeError` on garbage. |
| `HELLO_ROOM` | `'Home'`: the `room` member every hello sends and signs. The Hub has no Rooms since 2026-12-05 ([the record](../../docs/implement/hub-rooms-removed-2026-12-05.md)) and only verifies the member inside the signature; the wire keeps it. |
| `matchCode(ticket, publicKey): string` | Six digits binding the ticket and the 32-byte Ed25519 public key of the device that took it: the first three bytes of sha256("drc-match-code/1" ‖ sha256(ticket) ‖ publicKey) as a big-endian integer, modulo 1e6, zero-padded. The Hub and the Rust gate compute the same (`page_tunnel::match_code`); [the vectors](../../crates/page-tunnel/vectors/match-code-v0.json) are tested on all three. `TypeError` on a key that is not 32 bytes. The `joined` event carries the code of this device's key. |
| `loopbackAuth` | `token(source, upstream, fetchImpl?)`: the official cookie minted with `GET /?token=`, re-minted once after a 401, a 403 or a 303 to a login page. `header(name, value)`: the plugin's private header, always set fresh, never forwarded from the browser's headers. |
| `LoopbackAuth` | `{ decorate(headers): Promise<void>; retried: boolean }`: the gate calls `decorate` before every upstream request and sets `retried` after a stale answer (one retry per stream). |

The states: `connecting` on every attempt, `joined` at every `tunnel-ready` (with `joined`),
`offline` when a session ended and a reconnect follows (after about 1 s, doubling to 30 s),
and four final states: `bad-ticket` (the Hub closed with 1008 `bad_join_ticket`), `hub-changed`
(the resolved `/tunnel` url is not the pinned one; nothing connects), `revoked` (the Hub closed a
served tunnel with 1008 `machine_revoked`, or `machine_left` without a `leave()`: `identity.json`
and `hub-pin.json` are deleted, `machine.json` stays) and `stopped` (a refused hello ends offline
for good too). A 1013 `store_unavailable` close is not final: the gate reconnects with the same
ticket. `stop()` and `leave()` leave `bad-ticket`, `hub-changed` and `revoked` in place, because
they are what the user must act on.

## Files under `deviceKeyDir`

| File | Owner | Content |
| --- | --- | --- |
| `identity.json` | the gate; the plugin only deletes it on leave (`packages/dsh-plugin/src/host/state-files.ts`) | the device id (`dsh-<12 hex>`) and the signing key of the hello; created when missing, keys added to an older file |
| `machine.json` | shared | the gate sets `name` only while the plugin has not; the plugin owns `name` and `hub`; every write merges into the document on disk, so the `room` an earlier release wrote stays there, read by nobody |
| `hub-pin.json` | the gate | `{ hubWs }`: the `/tunnel` url of the Hub this machine joined, written after a join (and after the first connection of a machine with no pin); `pin.hubKeyId` is reserved for a signed welcome and unchecked today |

## Layout

```
src/index.ts            the public API
src/gate.ts             startGate: hub resolution, pin, device key, states
src/tunnel.ts           the tunnel client: hello, welcome, machine, tunnel-ready, heartbeat, streams, reconnect
src/stream/http.ts      one HTTP stream (request body by framing, one replay, response under credit)
src/stream/websocket.ts one WebSocket stream (RFC 6455 dial to DSH, both ways, every ending)
src/upstream.ts         node:http requests and the WebSocket dial to the loopback listener
src/loopback-auth.ts    the two loopback credentials
src/headers.ts          the header rules (crates/gate/src/headers.rs)
src/codec/              the page-tunnel/0 codec: frame, payload, credit, limits, connection
src/ws/rfc6455.ts       the WebSocket framing the dial and the test Hub use
src/join.ts, match-code.ts, device-key.ts, machine.ts, token.ts, log.ts, async-queue.ts
test/                   node:test files, helpers/bundle.ts (esbuild in memory), the fake Hub and the fake DSH
```

## Decisions

- **Node's global WebSocket for the Hub tunnel** (Node 22 or newer, where it exists and is
  proxy-aware like the DSH Host): binary frames arrive as `ArrayBuffer` with
  `binaryType = 'arraybuffer'` and the hello needs no custom header, so no `ws` dependency.
- **A small RFC 6455 module over `node:http`'s `upgrade` event for the dial to DSH**: the global
  WebSocket cannot set the Cookie, Origin and browser's Sec-WebSocket-Key headers the dial needs.
  The same module is the server side of the test Hub. Protocol-level ping and pong are answered
  on that socket and never travel on the tunnel.
- **The request body follows the Rust gate's framing rule**: no content-length and no
  transfer-encoding means no body (sent at once; the contract sends `end` right after `open`
  anyway); a content-length within 1 MiB is buffered until complete (so a stale answer can be
  replayed once); a chunked body is buffered up to 1 MiB and streamed beyond that, never replayed.
- **A Hub on another machine is reached over TLS only** (2026-12-05): an `http://` or `ws://` join
  link or Hub url whose host is not this machine (`localhost`, 127.0.0.0/8, `::1`) is refused with a
  `TypeError` that names the host and never the ticket. The tunnel gives the Hub control of this DSH
  and the relayed pages carry the browser's session, so neither travels in clear between machines.
  A loopback Hub keeps `ws://` for local work and the simulations.
- **The pin compares the `/tunnel` url**: the Hub's welcome is unsigned today, so a key id cannot
  be checked; `pin.hubKeyId` is kept for the signed welcome that follows.
- **The hello reports `pluginVersion: 'drc-gate/<version>'`** (this package's version): the plugin's
  own version is not in the hello.
- **Join confirmations and leaving are the contract's two text frames**: the Hub's
  `{"t":"machine-confirmed","grantExpiresAtMs":<ms or null>}` becomes `confirmed` (ignored when
  this machine did not join with a ticket); `leave()` sends `{"t":"machine-leave"}` after
  tunnel-ready, waits for the Hub's close (1008 `machine_left`) or 5 s, then stops. The plugin
  deletes its pin and key after a leave, as the contract says.
- The credit counters are JS numbers bounded by MAX_SAFE_INTEGER where the Rust codec's is a u64;
  a grant past the bound is refused, nothing wraps.

## Checks

```powershell
pnpm install      # offline works from the local store
pnpm typecheck    # tsc -p tsconfig.json
pnpm test         # node --test test/*.test.ts
```

The tests load the sources through esbuild in memory (`test/helpers/bundle.ts`), because the
sources use `.js` specifiers and the shared client package exports `.ts`; the codec is checked
against the golden vectors of `crates/page-tunnel/vectors/v0.json` (decoded and re-encoded byte
for byte), the credit against the Rust codec's test vectors, and the gate end to end against an
in-process fake Hub (which verifies the hello signature) and an in-process fake DSH.
