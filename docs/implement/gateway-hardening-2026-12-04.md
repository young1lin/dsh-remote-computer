# Gateway hardening after the flow review: implementation record (2026-12-04)

Owner authorization (2026-12-04): "all of it, you do it" for the findings and the recommended
answers of [the flow findings](../designs/gateway-flow-2026-12-04/2026-12-04-gateway-flow-findings.md)
and [the flow overview](../designs/gateway-flow-2026-12-04/2026-12-04-gateway-flow-overview.html):
the bugs R1, R4 and R5, the decisions Q1 to Q8 with their recommended option, and the document
fixes R8, R11 and R12. Q3 reverses the owner's 2026-12-03 decision that the machine cookie lives as
long as the Hub session; the owner accepted the reversal with this authorization.

Order of work: R1 → R4 → Q7 → Q3 → R5 with Q6 → Q8 → Q5, then the documents (Q2, R8, R11, R12).

Test environment: the Hub's PostgreSQL-backed tests run against a scratch database
(`postgresql://sim@<scratch-pg>/hardening`, the local cluster of the 2026-12-03 simulation),
never the owner's database. Cargo runs in WSL with `-j 4`, alone; vitest and `node --test` run
only while no cargo job runs. The cargo logs named below were written in WSL and are kept in
`.local/verify/20261204-wsl-cargo/` (not committed, like the rest of `.local/verify/`).

Baseline (before any change): `cargo test -p dsh-remote-hub -j 4` on the scratch database, 147
tests passed, none skipped.

## Task 1: R1 and Q1, a fresh proof before a factor changes or an invitation is issued

Status: done.

Problem: a stolen session cookie alone could turn off two-step sign-in (`POST /api/v0/totp/disable`
needed the cookie and the CSRF header only), add the thief's authenticator to an account that had a
passkey only (`POST /api/v0/totp/setup`, then verify), or issue an invitation and register the
thief's passkey (`POST /api/v0/invitations`). Each of those hands the thief a factor that then
passes every proof-gated action, opening machines included.

Decision (Q1, option a): each of those routes asks for a fresh **single-use** proof of a factor the
account already has (403 `proof_required`). A remembered ten-minute proof, which still covers an
Open, a renewal and a revoke, does not cover these: within its window a script on a relayed page
could otherwise hand its author a factor (see R2). Someone who lost their authenticator resets it on
the Hub host with `dsh-remote-hub account totp <name> --clear`. The routes:

- `POST /api/v0/totp/disable` while two-step sign-in is on. Clearing a pending secret that was
  never turned on needs none.
- `POST /api/v0/totp/setup` while a passkey is registered and two-step sign-in is off. An account
  with no factor at all keeps setting up its first one without a proof; with two-step sign-in on,
  setup stays 409 `totp_enabled` and spends no proof.
- `POST /api/v0/invitations`, always (the route is already locked to an account with a factor).

Files: `crates/hub/src/proofs.rs` (`Proofs::spend_single_use`), `crates/hub/src/router.rs`
(`single_use_proof`), `crates/hub/tests/accounts.rs`, `crates/hub/tests/passkeys.rs`,
`apps/web/src/pages/Totp.tsx`, `apps/web/src/pages/Devices.tsx`, `apps/web/src/pages/ProveDialog.tsx`.

Acceptance: a Hub test shows each refusal without a proof, each refusal with a remembered proof
only, each success after a single-use one, a single-use proof spent by one action, and a proof from
another IP refused; the web pages prove through `ProveDialog` every time, with no "remember" box
(`singleUse`), and retry once.

Correction during the same day: the first version of this task let a remembered proof pass these
routes too, which is not what was decided for Q1. It was found on review of the decisions before
delivery and fixed before any commit: `Proofs::spend_single_use` spends a live single-use proof
and neither takes nor touches a remembered one, and the pages no longer skip the dialog when a
remembered proof is live.

Interfaces: three new 403 `proof_required` answers (also when only a remembered proof is live), with the messages "Confirm it is you before
inviting a passkey", "... before adding an authenticator" and "... before turning off two-step
sign-in". The invitation's proof is checked after the body and the account name, so a malformed
request or another account's name spends no proof. No route, field or wire identifier changed.

Evidence:

- `crates/hub/tests/accounts.rs` `changing_a_factor_or_inviting_needs_a_fresh_proof` (new): every
  refusal, the success after a proof, the spent single-use proof, the proof from another IP, the
  409 that spends nothing, and the passkey-only setup refusal. `totp_is_the_second_factor_of_the_password_login`
  and `a_second_factor_unlocks_the_account_surface` now prove before the guarded calls.
- `crates/hub/tests/passkeys.rs`: the passkey-only account proves with the soft authenticator
  before setup and before an invitation (`prove_with_passkey`).
- `cargo test -p dsh-remote-hub -j 4` on the scratch database: 148 passed, 0 failed, none skipped.
  The new test was written before the change but first run after it; the pre-change handlers
  answered 204 and 200 without a proof, as the old assertions of those tests show.
- `node scripts/verify-all.mjs --only web`: PASS (node tests, `tsc`, `vite build`), log
  `.local/verify/20261204-144223/01-web.log`. The pages were not exercised in a browser.
- After the single-use correction: `crates/hub/src/proofs.rs`
  `a_factor_change_takes_a_single_use_proof_only` (new unit test: a remembered proof neither covers
  nor loses its window, the single-use one is spent once and from its IP only, and lapses after 60
  s); `changing_a_factor_or_inviting_needs_a_fresh_proof` now asserts 403 `proof_required` for an
  invitation and for turning the factor off with only a remembered proof live;
  `a_second_factor_unlocks_the_account_surface` proves single-use before each guarded call. `cargo
  test -p dsh-remote-hub -j 4` on the scratch database: 153 passed, 0 failed, none skipped (log
  `q1-hub.log` in `.local/verify/20261204-wsl-cargo/`). `node scripts/verify-all.mjs --only web`: a
  first run failed `tsc` (TS2367, a branch the early return had made unreachable in `Totp.tsx`), log
  `.local/verify/20261204-154505/01-web.log`; after the fix PASS, 5 node tests, `tsc`, `vite build`,
  log `.local/verify/20261204-154521/01-web.log`.

## Task 2: R4 and Q4, a store outage is "try later", not a bad ticket or a refused machine

Status: done.

Problem: when PostgreSQL did not answer, the Hub refused a gate's hello with an `unauthorized`
error frame and 1008 `admission refused` (the TS gate took that as a refusal for good and stopped),
and a join with `bad_join_ticket` (terminal, so the plugin asked for a new ticket). A failure after
the ticket's take spent the ticket. The refusals also carried the database error text to an
unauthenticated peer.

Decision (Q4, option a): a "try again later" close that the gate retries. The Hub closes 1013
(RFC 6455 Try Again Later) with the reason `store_unavailable` and no frame before it; the store
error stays in the Hub's log. Gates already treat a close without an error frame that is not 1008
as a failure to reconnect from, so a gate built before this change retries too; both gates now
name the case.

Files: `crates/hub/src/hub.rs` (`CLOSE_STORE_UNAVAILABLE`), `crates/hub/src/conn.rs`
(`store_unavailable` for every store error of the admission), `crates/hub/src/tunnel/socket.rs`
(`refusal_code`, the join's store errors), `crates/hub/src/machine_join.rs` (`join` replaces `take`
and `register`: one transaction), `crates/hub/src/allowlist.rs` (`allow_in`, the insert inside a
caller's transaction), `crates/gate/src/tunnel.rs` (`is_store_unavailable`),
`packages/drc-gate/src/tunnel.ts` (`STORE_UNAVAILABLE`, `TRY_AGAIN_LATER`),
`protocol/page-tunnel-v0.md` (Connection and Joining), and the tests below.

Interfaces: a new close of `/tunnel`, 1013 `store_unavailable`. No frame, field or identifier
changed; the page-tunnel vectors cover binary frames only and needed no change.

Evidence:

- `crates/hub/tests/tunnel.rs` `a_store_failure_during_a_join_is_try_again_and_spends_no_ticket`
  (new): a trigger raises on the allowlist insert of the test's own Room, after the ticket's
  take; the gate's socket gets 1013 `store_unavailable` with no frame before it, the ticket row
  stays unused, nothing is allowlisted, and once the trigger is gone the same ticket joins.
- `crates/gate/tests/tunnel.rs` `a_store_unavailable_close_is_try_again_and_the_gate_reconnects`
  (new; the fake Hub's `store_unavailable_first`).
- `packages/drc-gate/test/gate.test.ts` "a store_unavailable close (1013) is try-again" (new): the
  gate goes offline with the reason, never `bad-ticket`, and joins on the second connection with
  the same ticket; no ticket in the logs.
- `cargo test -p dsh-remote-hub -p dsh-gate -j 4` (scratch database): all passed, log `r4-rust.log`
  in `.local/verify/20261204-wsl-cargo/`. `node scripts/verify-all.mjs --only gate`: PASS, 60 tests,
  `.local/verify/20261204-144842/`.
- Not tested: a store failure inside the hello admission (`sessions::lookup`, `is_revoked`,
  `allowlist::lookup`, `devices::bind`). Those paths return the same `Outcome` that the join's
  path maps to 1013 through `refusal_code`; no test makes a SELECT fail.

## Task 3: Q7, the relay refuses a foreign Origin on a state-changing request

Status: done.

Problem (R9): the gate presents every relayed request to DSH as DSH's own, so DSH's Origin check
no longer sees the browser's origin, and the relay checked none. A page of another site that the
user opens while a machine cookie is live could make the browser send a cross-site form POST into
`/m/<id>/` (the machine cookie is SameSite=Lax, which keeps it off a cross-site POST in current
browsers, but that is the browser's rule, not the Hub's) or open a cross-site WebSocket (Lax
cookies do go with a WebSocket handshake).

Decision (Q7): the relay refuses, before any lookup, a request that can change state - any method
but GET and HEAD, or a WebSocket upgrade - whose `Origin` is sent and is not the public origin,
with 403 `origin_not_allowed`, the same answer and the same helper (`router::origin_allowed`) as
the Hub's own routes. A request without an `Origin` passes, as on the Hub's own routes. A GET is
not checked: it changes nothing on the Hub, and CORS keeps its answer from the other site.

Files: `crates/hub/src/tunnel/relay.rs` (`relay`), `crates/hub/src/router.rs` (`origin_allowed`
is `pub(crate)`), `crates/hub/tests/tunnel.rs`, `docs/ARCHITECTURE.md` (section 7, with the R1 and
R4 sentences of sections 3, 4 and 5), `docs/FEATURES.md`.

Interfaces: a new 403 `origin_not_allowed` under `/m/<id>/`. The relayed page's own requests carry
the Hub's public origin, which passes. The tunnel contract is unchanged (this is the browser side).

Evidence:

- `crates/hub/tests/tunnel.rs` `a_foreign_origin_cannot_write_through_the_relay` (new): POST and
  DELETE from another origin, a POST from the public origin's https lookalike, a POST without the
  machine cookie, and a cross-site WebSocket upgrade are each refused 403 `origin_not_allowed`, and
  none of them reaches the gate; a cross-site GET, a POST without an Origin and a WebSocket from the
  public origin pass. `a_request_body_reaches_the_gate_under_the_stream_credit` now posts with the
  public origin (it used a foreign one, which this change refuses).
- `cargo test -p dsh-remote-hub -j 4` on the scratch database: 150 passed, 0 failed (log
  `q7-hub.log` in `.local/verify/20261204-wsl-cargo/`).
- Not verified: the real DSH page in a browser through the relay (does every request it sends
  carry the Hub's origin or none). By the Fetch standard a same-origin page's POST and WebSocket
  carry its own origin, which here is the Hub's public origin.

## Task 4: Q3, the machine cookie lasts at most 12 hours

Status: done.

Problem: the machine cookie lived as long as the Hub session it named, so with "Keep me signed in"
it opened a machine's page for 30 days. It works without the Hub cookie and without a proof, and the
relay re-checks the session behind it, not the person holding it. The Hub also left the end to the
browser: a client that kept the cookie past its `Max-Age` was admitted while the session lived.

Decision (Q3): the cookie ends at the shorter of the Hub session's end and 12 hours after the
redemption, and the Hub keeps that end with the cookie and checks it on every relayed request
(401 `unauthenticated`, the cookie forgotten). This reverses the owner's setting of 2026-12-03; the
reason, the benefit and the cost are in section 8 of
[the final plan](../designs/gateway-final-2026-12-03.md).

Files: `crates/hub/src/tunnel/enter.rs` (`DEFAULT_MACHINE_COOKIE_TTL`, `redeem`),
`crates/hub/src/tunnel/mod.rs` (`TunnelConfig::machine_cookie_ttl`),
`crates/hub/src/tunnel/registry.rs` (`MachineSession::expires_at_ms`),
`crates/hub/src/tunnel/relay.rs` (`admit`), `crates/hub/tests/tunnel.rs`,
`docs/designs/gateway-final-2026-12-03.md` (section 8, whose table a paragraph had split),
`docs/ARCHITECTURE.md` (section 7), `docs/FEATURES.md`.

Interfaces: the machine cookie's `Max-Age` is at most 43200. No route, code or identifier changed;
the Hub session's own cookie is unchanged.

Evidence:

- `crates/hub/tests/tunnel.rs` `a_machine_cookie_lasts_at_most_twelve_hours_whatever_the_hub_session`
  (new, on the rig's clock): under a 30-day session the cookie's `Max-Age` is 43200; a second before
  the cap the page answers 200, at the cap 401 `unauthenticated` and again 401; the Hub session
  still answers `whoami` and enters again; under a 12-hour session the cookie keeps the session's
  shorter remaining life.
- `cargo test -p dsh-remote-hub -j 4` on the scratch database: 151 passed, 0 failed (log
  `q3-hub.log` in `.local/verify/20261204-wsl-cargo/`).
- Not handled: a WebSocket opened before the cap runs on until it closes. The relay checks each
  request when it opens, as it does for the expiry of an access.

## Task 5: R5 and Q6, mutual revocation in the plugin, and the Hub named before a join

Status: done.

Problem (R5): the TypeScript gate, the product gate, did not implement the contract's revocation.
A 1008 `machine_revoked` on a served tunnel was an ordinary end of session, so the gate reconnected,
was refused at the hello and settled in `offline`: the page said *Offline*, the key and the pin
stayed, and a revoked machine looked like a Hub that was down. `access-revoked` was ignored and
there was no way to send `revoke-access`.

Problem (R7): pasting a link was the only consent to give a Hub owner control of this DSH. The
page did not name the Hub, and a link's Hub won over the configured `hubUrl`.

Decision (R5, settled by the contract): a 1008 `machine_revoked`, or a `machine_left` the gate did
not ask for, on a served tunnel ends the gate in the new final state `revoked`; the library deletes
`identity.json` and `hub-pin.json` and the plugin deletes its own files as on Leave (the name
stays). `access-revoked` reaches a new `accessRevoked` event and the page lists the notices (at most
20, cleared by Leave). `revokeAccess(account)` sends `revoke-access` on a ready tunnel, or keeps it
and sends it first at the next tunnel-ready, as the Rust gate's control channel does.

Not done, by decision: the plugin page has no per-account revocation and no route for it. No frame
lists the accounts that hold an access to the machine, and the Hub's pages show no account ids, so
the page has nothing to offer the person; **Leave this Hub** removes every access. The library
method is in place for the day a frame carries that list.

Decision (Q6): `POST /join` answers 409 `{ error, confirmHub: "<origin>" }`, saving nothing, until
the body's `hubOrigin` is the origin of the Hub the join would dial (the link's; for a bare ticket
the configured, else the joined Hub). The page shows *Give the Hub at <origin> full control of this
DSH?* and resends with the origin once the person confirms. With `hubUrl` configured, a link that
names another Hub is 400 and saves nothing. A bare ticket with no Hub known is saved as before and
ends in `bad-ticket`. A pinned machine pasting another Hub's link is still asked, then stops in
`hub-changed` without connecting, as before.

Files: `packages/drc-gate/src/tunnel.ts` (`MACHINE_REVOKED`, `MACHINE_LEFT`, the `revoked` end,
`revokeAccess`, the outbox, `access-revoked`), `packages/drc-gate/src/gate.ts` (`GateHandle`, the
`revoked` state, `accessRevoked`), `packages/drc-gate/src/machine.ts` (`forgetHub`),
`packages/drc-gate/src/index.ts`, `packages/drc-gate/test/helpers/fake-hub.ts` (answers
`revoke-access`), `packages/drc-gate/test/gate.test.ts`; `packages/dsh-plugin/src/shared/status.ts`
(`revoked`, `revokedAccess`, `CONFIRM_HUB_FIELD`), `src/host/gate-service.ts`
(`configuredOrJoinedHub`, the `revoked` and `accessRevoked` handling), `src/host/routes.ts` (the
two-step join), `src/client/api.ts` (`HubConfirmation`), `src/client/gate-page.tsx`,
`src/client/state-words.ts`, the plugin tests; `protocol/page-tunnel-v0.md`, `docs/ARCHITECTURE.md`
(sections 4 and 9), `docs/FEATURES.md`, `docs/designs/gateway-final-2026-12-03.md` (sections 3 and
8), both package READMEs.

Interfaces: the library's `GateState` gains `revoked`, `GateEvents` gains `accessRevoked?`, the
handle gains `revokeAccess`; the plugin's status document gains `revokedAccess?`; `POST /join`
gains the optional `hubOrigin` and the 409 `confirmHub` answer. No wire frame, close code or
identifier changed: the gate now implements what the contract already said.

Evidence:

- `packages/drc-gate/test/gate.test.ts` (new): "a 1008 machine_revoked close ends the gate as
  revoked" (no reconnect after the backoff, never `offline`, the pin and the key deleted,
  `machine.json` kept, `revokeAccess` then `'not-running'`, no ticket in the logs) and
  "access-revoked is reported; revokeAccess sends revoke-access on a ready tunnel, and keeps it for
  the next one while down" (a malformed notice ignored, a non-decimal id refused, the kept frame on
  the wire after the reconnect).
- `node scripts/verify-all.mjs --only gate`: PASS, 62 tests, `.local/verify/20261204-150023/`.
- `packages/dsh-plugin/tests/`: the service's `revoked` (files deleted as on Leave, code and
  machine id cleared) and the bounded notices cleared by Leave; the routes' 409 until the right
  origin, the 400 for another Hub than the configured one, the bare ticket naming the configured
  Hub; the page API's `HubConfirmation` on a 409 with `confirmHub` only; the `revoked` words.
- `node scripts/verify-all.mjs --only plugin`: PASS (both typechecks, 53 tests, the bundle),
  `.local/verify/20261204-150558/`.
- Not run: the page in a browser (the dialog was typechecked, not clicked), the plugin against a
  real Hub, and the Hub's `machine_revoked` against the TypeScript gate (the Rust Hub's close is
  covered by its own tests and by the Rust gate's).

## Task 6: Q8, a refused page navigation lands on the machine list with its reason

Status: done.

Problem: every refusal under `/m/<id>/` was the contract's JSON. A person who reloads an open page
after a Hub restart, a network change or the end of the machine cookie saw
`{"error":"unauthenticated",...}` in place of DSH, with no way back but typing the Hub's address.
The same held for a ticket followed twice (a back button) and for an enter link opened from history
after the proof ran out.

Decision (Q8): when the request is a page navigation, a refusal the Hub gives on its own behalf
becomes 303 to `/machines?machine=<id>&reason=<code>` with `Cache-Control: no-store`; the machine
list puts known codes into fixed sentences and drops the query from the address bar. A navigation is
`Sec-Fetch-Mode: navigate`, or, without fetch metadata, a GET without `Upgrade` whose `Accept` names
`text/html`. The page's own requests (fetch, XHR, WebSocket, subresources) keep the JSON, so DSH's
client still reads the codes. Only the Hub's own refusals turn: `refused()` marks its response with
a response extension (`HubRefusal`, never on the wire), and the navigation wrapper looks for that
mark, so DSH's own 401 or 404 for a navigation is relayed as it is. The Origin refusal (Q7, built
by `router.rs`) and a path that names no machine (404 `not_a_machine`) stay JSON. The notice never
shows text from the query: an unknown code gets a generic sentence and a machine id that is not
1-64 characters of `[A-Za-z0-9._-]` is left out.

Files: `crates/hub/src/tunnel/relay.rs` (`relay` now wraps `relay_request`; `refused`,
`HubRefusal`, `is_navigation`, `to_machine_list`, `query_value`), `crates/hub/src/tunnel/enter.rs`
(`enter` wraps `issue`), `crates/hub/tests/tunnel.rs`, `apps/web/src/refusal.ts` (new),
`apps/web/src/refusal.test.ts` (new), `apps/web/src/pages/Machines.tsx`,
`protocol/page-tunnel-v0.md`, `docs/ARCHITECTURE.md` (section 7), `docs/FEATURES.md`.

Interfaces: a navigation's refusal is now 303 (it was 401, 403 or 503 with JSON); the query names
`machine` and `reason`. No code, route or identifier changed; a request that is not a navigation
gets the same answer as before.

Evidence:

- `crates/hub/tests/tunnel.rs` `a_refused_page_navigation_lands_on_the_machine_list_with_its_reason`
  (new): a navigation without a machine cookie, with and without fetch metadata, is 303 to
  `/machines?machine=<id>&reason=unauthenticated` with no-store and no body; `Sec-Fetch-Mode: cors`,
  a JSON `Accept`, no `Accept`, a POST and a WebSocket upgrade keep 401 `unauthenticated`; with
  access, DSH's 200 and DSH's own 404 for a navigation pass; a navigation from another address is
  `reason=ip_changed`; a spent ticket followed again is `reason=bad_ticket`; after the remembered
  proof runs out, the enter route answers `fetch` with 403 `proof_required` and a navigation with
  `reason=proof_required`; only the two admitted navigations reached the gate.
- The first run failed on the WebSocket case: the fallback rule took a GET upgrade that accepts
  HTML for a navigation (303 instead of 401). The rule now excludes `Upgrade`; the second run
  passed.
- `cargo test -p dsh-remote-hub -j 4` on the scratch database: 152 passed, 0 failed (logs
  `q8-hub.log`, the failing first run, and `q8-hub-2.log` in `.local/verify/20261204-wsl-cargo/`).
- `apps/web/src/refusal.test.ts` (new, 3 tests): known codes become their sentence with the
  machine id; a crafted reason or machine id writes no text of its own; no reason, no notice.
- `node scripts/verify-all.mjs --only web`: passed (5 tests, typecheck, build);
  `.local/verify/20261204-151606/`.
- Not run: a real browser (that it sends `Sec-Fetch-Mode: navigate` on a reload and follows the
  303 was not observed), a Hub behind the TLS proxy, and the notice on screen.

## Task 7: Q5, the match code binds the device key and the link no longer carries it

Status: done.

Problem: the matching code was the first 3 bytes of SHA-256 of the ticket, and the link carried it
(`&code=`). Anyone who saw the link (a chat history, a screen share, a shoulder) could join with it
from a device of their own, and the Hub page would show the very code the account expected: the
comparison proved that both sides held the same link, not that the device on the Hub was the
account's own machine.

Decision (Q5): the code binds the ticket and the key of the device that took it:
`SHA-256("drc-match-code/1" || SHA-256(ticket) || Ed25519 public key)`, the first 3 bytes as a
big-endian integer modulo 10^6, six digits. A leaked link taken by another device shows another code
than the plugin on the account's machine. One definition lives in the shared `page-tunnel` crate
(the Hub and the Rust gate use it) and the TypeScript gate reimplements it; all three are tested
against one vector file computed with Node. Since the code exists only after the take, the link and
the issue answer carry none; the answer carries `joinId` (16 hex digits of the ticket's hash, which
the Hub already stores; not a secret) so the Add page finds the pending row of its ticket. The Hub
computes a pending row's code from the live allowlist row (`revoked_at IS NULL`); a row whose key
was revoked shows `matchCode: null` and can only be rejected, and a confirmation is checked against
the same computation (403 `match_code_wrong` otherwise). The plugin no longer computes a code before
the join; the gate library reports it in the `joined` event from its own key. The Rust gate prints
it when it starts a join. A `code=` of a first-release link is ignored by every reader.

Files: `crates/page-tunnel/src/join.rs` (new), `crates/page-tunnel/vectors/match-code-v0.json`
(new), `crates/page-tunnel/Cargo.toml` (`sha2`), `crates/page-tunnel/src/lib.rs`,
`crates/hub/src/machine_join.rs`, `crates/hub/src/router.rs`, `crates/hub/src/tunnel/relay.rs`
(`MachineView.join_id`), `crates/hub/tests/tunnel.rs`, `crates/gate/src/main.rs`,
`crates/gate/tests/binary.rs`, `packages/drc-client-ts/src/shared/keys.ts` (`signingPublicKey`),
`packages/drc-gate/src/device-key.ts` (`signPk`), `packages/drc-gate/src/match-code.ts`,
`packages/drc-gate/src/gate.ts`, `packages/drc-gate/test/join.test.ts`,
`packages/drc-gate/test/gate.test.ts`, `packages/drc-gate/README.md`,
`packages/dsh-plugin/src/host/gate-service.ts`, `packages/dsh-plugin/tests/doubles/gate-stub.ts`,
`packages/dsh-plugin/tests/gate-join.test.mjs`, `packages/dsh-plugin/tests/gate-service.test.mjs`,
`packages/dsh-plugin/README.md`, `apps/web/src/api.ts`, `apps/web/src/pages/AddMachine.tsx`,
`apps/web/src/pages/TunnelMachines.tsx`, `protocol/page-tunnel-v0.md`, `docs/ARCHITECTURE.md`
(section 5), `docs/FEATURES.md`.

Interfaces: `POST /api/v0/machines/join` answers `joinId` in place of `matchCode`, and its `url`
has no `code=`; a pending row of `GET /api/v0/machines` adds `joinId` and its `matchCode` may be
`null`; the code of a join changes value. A first-release plugin shows a code from the ticket
alone, which never matches the code the Hub shows for its join, so the person rejects it; such a
plugin cannot join this Hub until it is updated, and a new link does not help. The Hub never
receives the plugin's code, so nothing refuses it on the wire: 403 `match_code_wrong` answers a
confirm whose code is not the Hub's own. `matchCode(ticket)` of the gate library is now
`matchCode(ticket, publicKey)`. The confirm and reject routes, the hello and every wire identifier
are unchanged; no migration.

Evidence:

- `crates/page-tunnel/src/join.rs` tests: the four vector cases (ticket hash and code) and another
  key giving another code for the same ticket.
- `crates/hub/src/machine_join.rs` unit tests: the url has no code; the code of the vectors' first
  two cases; no code without a key or with a key that is not 32 bytes; `joinId` of a known hash.
- `crates/hub/tests/tunnel.rs` `a_join_ticket_registers_a_new_machine_and_the_confirmation_grants_the_account`:
  the link is `<origin>/add#ticket=<t>&room=<Room>`; the issue answer has `joinId` and no
  `matchCode`; the pending row has the same `joinId` and the code of the ticket and the gate's key;
  the code of another key and the ticket-only code are both 403 `match_code_wrong`; the right code
  confirms.
- `crates/gate/tests/binary.rs` `join_carries_the_ticket_pins_the_hub_and_start_then_refuses_another_hub`:
  the gate prints the code of the ticket and the key its hello carried, and neither the ticket nor
  the old `code=` of the link.
- `cargo test -p page-tunnel -p dsh-remote-hub -p dsh-gate -j 4` on the scratch database (WSL,
  alone): exit 0, 214 passed, 0 failed over 14 test binaries, no `skipped` line (log `q5-rust.log`
  in `.local/verify/20261204-wsl-cargo/`). WSL interleaved that log, so `cargo test -p dsh-gate -j
  4` ran once more with the log written inside WSL: 49 passed, the join binary test by name
  (`q5-gate.log`).
- `packages/drc-gate/test/join.test.ts`: the TypeScript code equals the four vector codes; another
  key gives another code; a 31-byte key is a `TypeError`. `gate.test.ts`: the `joined` event's code
  is the one of the ticket and the key of the signed hello.
- `packages/dsh-plugin/tests/gate-join.test.mjs`: the bundled library meets the same vectors;
  `gate-service.test.mjs`: no code before the gate joined, the joined event's code shown after.
- `node scripts/verify-all.mjs --only client-ts,gate,plugin,web`: client-ts (tsc), gate (62 tests)
  and plugin (53 tests) passed; web failed in `tsc` on a narrowing in `TunnelMachines.tsx`
  (`.local/verify/20261204-152959/`). After the fix, `--only web` passed (5 tests, tsc, build;
  `.local/verify/20261204-153029/`).
- Not run: the plugin inside a real DSH Host joined to a running Hub, the Add page and the plugin
  page side by side in a browser, and a first-release plugin against this Hub (by design its code
  never matches the Hub's, so the person rejects the join; the machine joins once its plugin is
  updated).

## Task 8: documents (Q2, R8, R11, R12)

Status: done.

Problem: the trust model did not say that the Hub and every opened machine page share one origin
(R2, Q2), nor that the Hub holds owner control of every machine rather than only reading its
traffic (R8). The public IP deployment did not say what the address and its certificate tie
together (R11). On an IP origin `account add` printed a passkey invitation that could not be used
and left the account without a password (R12).

Decision: Q2 (a), one origin is accepted for this release and written into the trust model with
its remaining risk (within a remembered proof's window a script on one page can open another
machine; Q1, Q3 and Q7 are the hardening, and a separate origin per machine waits for a domain).
R8 is stated next to "reads in clear". R11 is written into the deployment recipe. R12 is a code
change: on an origin where passkeys are off, `account add` says so on stderr, asks a terminal for
the password (piped or no input keeps the optional read), and adds `passkeys` and, when a password
was given or not, `passwordSet` to its JSON; with no password it names the command that sets one.

Files: `crates/hub/src/main.rs` (`account_outcome` takes `passkeys`; the invitation JSON),
`crates/hub/tests/accounts.rs`
(`account_add_without_room_creates_the_membership_in_the_plugin_default_room`, now one run on an
IP origin with no input and one on `localhost` with a piped password), `docs/ARCHITECTURE.md`
(section 2: "One origin is one trust domain" and "The Hub is an authority, not only a reader";
section 3: `account add`), `docs/designs/gateway-final-2026-12-03.md` (section 9, section 11),
`docs/FEATURES.md`, `deploy/hub-service.md` ("The public IP deployment: the address and the
certificate"), the findings (an outcome per finding) and the overview (the decisions and the
tracks) of `docs/designs/gateway-flow-2026-12-04/`.

Interfaces: the JSON of `account add` gains `passkeys` (always) and `passwordSet` (when the
command knows); the stderr lines are new. No route, frame or wire identifier changed.

Evidence:

- `cargo test -p dsh-remote-hub -j 4` on the scratch database after the R12 change: 152 passed, 0
  failed, none skipped (log `r12-hub.log` in `.local/verify/20261204-wsl-cargo/`). The binary test
  asserts `passkeys: false` and `passwordSet: false` with the stderr hints on
  `http://127.0.0.1:50590` (no Hub listens there; the command only names the origin), and `passkeys:
  true`, `passwordSet: true`, the password never printed and an Argon2id hash stored on
  `http://localhost:50590`.
- The documents: `node scripts/verify-all.mjs --only docs` (English, local links, skill files) and
  the doc set's `check_docs.py`, in the final verification below.

Not run: the terminal prompt of `account add` (the test feeds a pipe or nothing); a real public IP
deployment; the certificate check of `deploy/hub-service.md` against a real certificate, and
whether Let's Encrypt's IP certificates last as long as the recipe says (marked "to check").

## Final verification (2026-12-04)

Each heavy job ran alone, in this order; nothing was retried except where a failure was fixed first.

- Rust: `cargo test --workspace -j 4` in WSL on the scratch database: 256 passed, 0 failed, none
  skipped (drc-client-core 11, drc-protocol 10, dsh-gate 49, dsh-remote-hub 153, page-tunnel 33),
  log `final-rust.log` in `.local/verify/20261204-wsl-cargo/`.
- Clippy, not a gate of this repository: `cargo clippy --workspace --all-targets --keep-going -j 4`
  reported 88 locations. 80 are on lines unchanged since `4730da9`, among them the error
  `never_loop` at `crates/gate/tests/common/hub.rs:125`, which keeps clippy from finishing the
  gate's test targets (they build and pass under `cargo test`). Of the 8 on lines this work
  changed, the two needless borrows in `crates/hub/src/tunnel/socket.rs` were fixed; the other six
  (`type_complexity` in `machine_join.rs`, `result_large_err` on `single_use_proof` and a closure
  in `relay.rs`, the same as on `fresh_proof`, and three `collapsible_if`) follow the code's
  existing style and were left. After the fix: `cargo test -p dsh-remote-hub -j 4`, 153 passed,
  none skipped (`final-hub.log`), and the Hub's clippy no longer reports `socket.rs`.
- `node scripts/verify-all.mjs --only docs,client-ts,gate,plugin,web`: 5 passed,
  `.local/verify/20261204-154752/`: the doc links, English and skill checks; `tsc` of the shared
  TypeScript; the TS gate's `tsc` and 62 tests; the web's 5 tests, `tsc` and `vite build`; the
  plugin's two `tsc` projects, 53 tests and its bundle.
- The doc set: `check_docs.py docs/designs/gateway-flow-2026-12-04`, 5 files, 0 errors, 0 warnings,
  after the rebuild from `_src`.

Not run: verify-all's `rust` gate, because `.env` points `DRC_PG_URL` at the owner's database (the
Rust runs above replace it on the scratch database); a real DSH Host with the plugin; a browser on
the web pages; a Hub and gates running together on this change (the local simulation of 2026-12-03
predates it); the TLS and public IP deployment.
