# Live Streams End With Their Sign-In and Their Access (2026-12-05)

The owner asked whether the line could go to a real cloud server. The answer listed what was missing, and the
owner agreed to fix two items locally before any deployment (paraphrased in English from a conversation in
Chinese): this one, and [a Hub on another machine over TLS only](gate-tls-only-2026-12-05.md). Nothing was
deployed for this change.

## The Gap

The relay checked the machine cookie, the Hub session, the second factor and the access when a request opened
(`crates/hub/src/tunnel/relay.rs`, `admit`). After that, a WebSocket or a streamed answer ran until the browser,
DSH or the gate closed it. A revocation and an ended session already closed the streams they owned
(`close_streams_of_grant`, `close_streams_of_session`, the grants listener). Expiry did not: a DSH page left
open across the machine cookie's 12-hour cap or the end of a 7-day access kept its live WebSocket, which carries
the page's whole traffic.

## Decisions

### Every stream keeps the ends of what admitted it

- **Rule.**
  - `StreamEnds { sign_in_ms, access_ms }` is stored with each stream (`crates/hub/src/tunnel/registry.rs`).
    `sign_in_ms` is the machine cookie's end: the Hub session's end or the cookie's cap, whichever comes first.
    `access_ms` is the grant's expiry (`None`: never).
  - `Decision::Granted` now carries the grant's `expires_at_ms`. The memory store and PostgreSQL both fill it.
  - `admit_owner` fills both ends; `admit` lowers the sign-in end to the cookie's own end. `open_stream` takes
    them with the owner.
- **Reason.** The checks of a request belong to the moment it opens; a stream needs its own end, and the Hub
  already knows both at admission.

### A sweep closes them, and reads the grant again first

- **Rule.** `Tunnels::expire_streams(pool, now_ms)`:
  - A stream whose sign-in end has passed closes with `close{revoked}` and the message
    `the machine page's sign-in ended; open the machine again from the Hub`. A sign-in end is final: a session
    is never extended.
  - For a stream whose access end has passed, the grant is read again, once per machine and account. A live
    grant moves the end of that pair's streams to its new expiry. An expired, revoked or missing grant closes
    them with `close{revoked}` and `this account's access to the machine expired`. Only streams whose own
    end has passed are closed, so a stream opened after a renewal keeps its later end.
  - A grant store that cannot answer closes the streams: their end, as the Hub knows it, has passed (no silent
    downgrade of a check).
  - The binary runs the sweep every 5 seconds (`STREAM_EXPIRY_EVERY`, `crates/hub/src/main.rs`), with or without
    PostgreSQL. The table lock is held only for the scan and the closes, never across the grant read.
- **Reason.** A renewal moves an access's end, so a timer per stream would need cancelling and re-arming. A
  sweep over the table every few seconds is simple and cheap at this line's scale.
- **Cost.**
  - A stream outlives its end by up to 5 seconds.
  - A renewal that commits between the sweep's read and the close still closes the stream. The access had ended
    at that moment; the page reconnects and the next request passes.
  - Each sweep with a due access end costs one grant query per (machine, account) pair.

### No new wire code

- **Rule.** The close is `revoked` with a message. The browser's WebSocket closes with 1008, a streamed answer
  is cut short, and the gate gets `close{revoked}` as for a revocation. The next request of that page answers
  401 `unauthenticated` or 403 `grant_expired`, and a navigation lands on the machine list with the reason.
  [The wire contract](../../protocol/page-tunnel-v0.md) describes it under "What the Hub checks".
- **Reason.** Wire identifiers stay unchanged (AGENTS.md); a gate needs to do nothing new.

## Verified

Outputs are under `.local/verify/expiry-2026-12-05/`.

- `cargo test -p dsh-remote-hub -j 4` in WSL against the scratch database (`hub-test-1.log`): every test
  passed and none printed `skipped`. The new ones:
  - `a_live_stream_ends_when_its_access_expires_unless_the_access_was_renewed` (`crates/hub/tests/tunnel.rs`):
    a WebSocket and an endless streamed answer under a 10-minute access. The access is renewed, the clock is moved
    to the old end and the sweep closes nothing; the WebSocket still echoes. At the new end the sweep closes
    both: the browser's WebSocket gets 1008 with the message, the body is truncated, the gate gets two
    `close{revoked}`, and the next request answers 403 `grant_expired`.
  - `a_live_stream_ends_with_the_machine_cookie_that_opened_it`: nothing closes a millisecond before the
    cookie's end. At the end the WebSocket gets 1008 with the sign-in message and the gate gets the close; the
    next request answers 401 `unauthenticated`.
  - The registry's unit tests, on the memory grants: the sign-in end; a renewal that moves the end of two
    streams while another account's stream lives on; an access gone by another path.
- `cargo test --workspace -j 4` in WSL against the scratch database (`rust-test-1.log`): every test passed.
- `cargo clippy --workspace --all-targets` (`rust-clippy-2.log`): no finding inside the changed lines except
  `result_large_err` on the relay's `open_stream`, whose `Result<_, Response>` signature predates this change.
  The workspace has older findings; a `never_loop` error in `crates/gate/tests/common/hub.rs` makes the command
  fail, also before this change.

## Deployed (2026-12-05)

At the owner's request, commit `b4695bd` (this change and the plugin's page) was deployed to the owner's Hub, the
WSL user service `dsh-remote-hub.service` on `http://localhost:50590`, the same way as
[the Hub without Rooms](hub-rooms-removed-2026-12-05.md). Outputs are under `.local/verify/deploy-2026-12-05-expiry/`.

- The deployment (`deploy-1.log`):
  - the release build;
  - a `pg_dump -Fc` of the database and a copy of the running binary, both under
    `~/.local/opt/dsh-remote-hub/backups/` with the stamp `20261205-213202`;
  - the binary swapped and the service restarted.

  No migration was added, and the embedded web app is the one already deployed.
- After the restart (`postcheck-1.log`):
  - the service is active, and `/healthz` answers 200;
  - the Hub serves `index-CjMz2513.js` and `index-wbulNBt8.css`;
  - it listens on `machine_grants` and `hub_events`;
  - the three test machines were admitted and `tunnel ready` within a second.

## Not Verified

- The binary's 5-second task: the tests call `expire_streams` themselves at chosen clock times. On the deployed
  Hub, no stream has yet been seen reaching its end.
- How DSH's page reacts to the close in a real browser (its reconnect, then the refusal) was not watched.
