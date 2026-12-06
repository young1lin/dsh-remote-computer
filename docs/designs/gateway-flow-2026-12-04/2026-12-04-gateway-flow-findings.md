# Gateway flow: review findings (2026-12-04)

Status: a self-review of the design and the code on `main` at `4730da9`, read on 2026-12-04. Each
finding names the owner question it feeds (Q1–Q8 in
[the overview](2026-12-04-gateway-flow-overview.html#decisions)). No test, build or simulation was
run for this review; every location below was read in the tree, and the items marked "to verify"
lack an experiment.

Decided the same day: the owner took option (a) of every question and authorized every fix. Each
finding now ends with its outcome; the work, the files and the tests run are in
[the hardening record](../../implement/gateway-hardening-2026-12-04.md). The findings themselves are left as they were read, so their line
numbers refer to `4730da9`.

The flow these findings refer to is drawn in [the overview](2026-12-04-gateway-flow-overview.html#flowchart)
and in [the sequence set](2026-12-04-gateway-flow-sequence.html#legend). The owner's decisions are in
[the final plan](../gateway-final-2026-12-03.md); the trust model this review starts from is in
[the flow review](../gateway-flow-2026-12-03.md), section 4.

## Summary

| ID | Finding | Kind | Question | Outcome (2026-12-04) |
| --- | --- | --- | --- | --- |
| R1 | A session alone can turn TOTP off and enroll a new secret: second-factor takeover | Blocker | Q1 | Fixed: a single-use proof (Task 1) |
| R2 | The Hub and every machine page share one origin: any script in one page reaches the Hub API and every other opened machine | Blocker (owner decision) | Q2 | Accepted and documented (Task 8) |
| R3 | The machine cookie lives as long as the session (up to 30 days); the proof gates only the open | Suggestion (owner decision) | Q3 | Fixed: 12-hour cap (Task 4) |
| R4 | A transient Hub-side failure during a reconnect stops the plugin's gate for good | Blocker for release | Q4 | Fixed: 1013 `store_unavailable` (Task 2) |
| R5 | The plugin's gate does not handle revocation; a revoked machine looks "offline" | Blocker for release (known) | settled | Fixed (Task 5) |
| R6 | The matching code comes from the ticket alone and travels in the link | Suggestion | Q5 | Fixed: the code binds the key (Task 7) |
| R7 | The first join trusts whatever Hub the pasted link names | Suggestion | Q6 | Fixed: the plugin names the Hub (Task 5) |
| R8 | The Hub does not only read the traffic: it holds owner control of every machine | Documentation | none | Documented (Task 8) |
| R9 | The gate erases DSH's own Origin fence and the relay checks no Origin | Defence in depth | Q7 | Fixed: the relay checks Origin (Task 3) |
| R10 | A Hub restart or an IP change breaks an open DSH page with the Hub's JSON answers | To verify | Q8 | Fixed: 303 to the machine list (Task 6) |
| R11 | The IP-only deployment ties every machine to one address and a short-lived certificate | Operations, to verify | none | Documented; still to verify (Task 8) |
| R12 | `account add` prints a passkey invitation that is dead on the IP origin | Minor | none | Fixed (Task 8) |

## R1 A session alone can take over the second factor

- **Where**: `crates/hub/src/router.rs:1359` (`totp_disable`) checks the session cookie and the
  Origin, nothing else; `crates/hub/src/accounts.rs:701` clears the secret. `totp_setup`
  (`router.rs:1185`, `accounts.rs:613`) answers a new secret in clear whenever TOTP is off.
- **Trigger**: anyone holding the Hub session cookie: a stolen cookie from any address (the session
  is not bound to an address; only proofs, enter tickets and machine cookies are), or a script on
  the Hub's origin (R2).
- **Chain**: `POST /api/v0/totp/disable` → `POST /api/v0/totp/setup` (the new secret) →
  `POST /api/v0/totp/verify` with a code from that secret → `POST /api/v0/prove` →
  `GET /api/v0/machines/<id>/enter` → owner on every machine the account can open.
- **Impact**: the threat model row "A stolen Hub cookie: useless without a second factor … and
  without a fresh proof" ([flow review](../gateway-flow-2026-12-03.md), section 4) does not hold.
  The real owner learns of it only when their authenticator stops working.
- **Same class, dormant**: `POST /api/v0/invitations` (`router.rs:1136`) lets a session issue a
  passkey invitation for its own account without a proof. Passkeys answer 503 on the IP origin, so
  it cannot be used today; it opens the moment a domain is used.
- **Direction**: (a) `totp/disable` and `invitations` need a fresh **single-use** proof (a
  remembered 10-minute proof is not enough); or (b) remove `totp/disable` from the web and keep
  the reset on the Hub host (`account totp <name> --clear` exists). Add Hub tests: disable without
  a proof answers 403 `proof_required`; with a remembered proof it answers the same.
- **Outcome (2026-12-04)**: Q1 (a), fixed. `totp/disable` while two-step sign-in is on, `totp/setup` while a passkey is
  the only factor, and `invitations` take a fresh single-use proof; a remembered proof does not
  cover them (403 `proof_required`), and the web asks for each with no "remember" box. The reset
  for a lost authenticator stays on the Hub host (`account totp <name> --clear`).
  [Task 1](../../implement/gateway-hardening-2026-12-04.md#task-1-r1-and-q1-a-fresh-proof-before-a-factor-changes-or-an-invitation-is-issued).

## R2 One origin for the Hub and every machine page

- **Where**: [final plan](../gateway-final-2026-12-03.md) sections 1 and 9; `relay.rs:26-28` (the
  Hub adds none of its own headers to a relayed answer); `router.rs:339-357` (`origin_allowed`,
  `origin_check`).
- **Trigger**: any script that runs in a relayed DSH page: an XSS in DSH's rendering of model output,
  files or tool results; a compromised machine serving its own page; a pending machine confirmed by
  mistake (see R6).
- **Impact**:
  1. The script calls the Hub API with the user's session. `x-drc: 1` and a same-origin `Origin`
     are trivially satisfied, so `origin_check` passes. With R1 that is the whole account.
  2. The script opens another machine. A cookie's `Path` is not a security boundary:
     `fetch('/m/B/...')` from machine A's page carries machine B's cookie, and that cookie lives as
     long as the session (R3). No proof is asked; the relay sees a valid machine B request.
  3. All machine pages share one `localStorage`, `IndexedDB` and cache partition: DSH state of one
     machine can leak into or collide with another's. **To verify** against the real DSH client.
- **Why it happened**: the flow of 20:50 ([flow review](../gateway-flow-2026-12-03.md), section 3.4,
  step 9) opened each machine on `<machine-id>.<suffix>`, a separate origin with a host-only
  cookie. The owner's later decision for one IP and no domain name (no filing) moved the page to
  `/m/<id>/` and lost that isolation; section 9 of the final plan records the fact but the
  mitigation it names covers cross-origin requests only.
- **Direction**, for the owner (Q2):
  - (a) Keep one origin for the first release, state the consequence in the trust model ("every
    machine opened in one browser session is one trust domain; a script in any machine page holds
    the account"), and harden: R1, every sensitive Hub route behind a single-use proof, R3.
  - (b) One port per machine (`https://<IP>:<port>/`): a separate origin for scripts and storage.
    Cookies are not isolated by port, so the relay must also refuse a cross-origin `Origin` or
    `Sec-Fetch-Site` (R9). Costs the "no extra ports" decision and a firewall range.
  - (c) Return to one subdomain per machine when a domain name is possible; passkeys return with it.
- **Outcome (2026-12-04)**: Q2 (a): one origin is accepted for this release and written into the trust model
  ([ARCHITECTURE.md](../../ARCHITECTURE.md) section 2, [the final plan](../gateway-final-2026-12-03.md)
  section 9), with the remaining risk named; Q1, Q3 and Q7 are its hardening.
  [Task 8](../../implement/gateway-hardening-2026-12-04.md#task-8-documents-q2-r8-r11-r12).

## R3 The machine cookie outlives the proof by up to 30 days

- **Where**: [final plan](../gateway-final-2026-12-03.md) section 8 (`drc_machine_session` follows
  the Hub session, the 12-hour clamp removed); `crates/hub/src/tunnel/enter.rs:154` (`redeem`).
- **Trigger**: a session with "Keep me signed in"; one Open.
- **Impact**: the cookie keeps owner power over that machine for the session's remaining life with no
  further proof. With R2 that is a 30-day window in which any machine page can drive this machine
  silently. This is also the owner's open question 1 in the flow review, section 7.
- **Direction** (Q3): cap the machine cookie (for example 12 hours, or the remembered-proof window
  plus an idle limit), or keep the owner's current rule and accept the window in the trust model.
- **Outcome (2026-12-04)**: Q3 (a), fixed: the machine cookie lasts at most 12 hours and never past its Hub
  session, and the Hub checks its end itself.
  [Task 4](../../implement/gateway-hardening-2026-12-04.md#task-4-q3-the-machine-cookie-lasts-at-most-12-hours).

## R4 A transient Hub-side failure stops the plugin's gate for good

- **Where**: `crates/hub/src/conn.rs:314-324` turns a store error during admission into the same
  1008 `admission refused` as a stranger; `packages/drc-gate/src/tunnel.ts:276-277` maps **any**
  1008 during the handshake to `refused`; `tunnel.ts:181` returns on `refused`; the gate's comment
  at `packages/drc-gate/src/gate.ts:222` says the machine is then offline "until the plugin
  restarts the gate".
- **Trigger**: PostgreSQL unavailable or slow while gates reconnect (a database restart, a pool
  exhausted under load, a Hub restart racing its database); a machine clock more than five minutes
  off is a legitimate refusal with the same effect.
- **Impact**: every plugin machine that reconnects in that window stays offline until someone
  restarts DSH on it. Remote access is the product: the fix needs physical access.
- **Same edge at the first join**: a store error before the take closes with
  `bad_join_ticket the account store is unavailable` (`crates/hub/src/tunnel/socket.rs:316-336`),
  so the plugin shows `bad-ticket` and the user is sent for a new link although the ticket may
  never have been spent.
- **Direction** (Q4): the Hub separates a definitive refusal (1008 with a stable reason: not on the
  allowlist, changed key, revoked, bad ticket) from "try later" (1011 or 1013 with
  `store_unavailable`); the gate ends only on the definitive reasons and backs off on the rest.
  A contract change in [page-tunnel-v0.md](../../../protocol/page-tunnel-v0.md), a gate-library
  test, and a case in the next simulation.
- **Outcome (2026-12-04)**: Q4 (a), fixed: a store outage during a hello or a join closes the tunnel with 1013
  `store_unavailable`, which both gates retry; the join takes its ticket and allows the key in one
  transaction, so a failure spends nothing.
  [Task 2](../../implement/gateway-hardening-2026-12-04.md#task-2-r4-and-q4-a-store-outage-is-try-later-not-a-bad-ticket-or-a-refused-machine).

## R5 The plugin's gate does not handle revocation

- **Where**: [ARCHITECTURE.md](../../ARCHITECTURE.md) section 9 ("Open gap"); final plan section 8
  ("Required before release"). Settled by the owner; listed here for what the code does meanwhile.
- **What happens today** (read from the code, not run): after `machine_revoked` the tunnel ends
  after `tunnel-ready`, so the gate reconnects; the hello is refused (the key left the allowlist);
  R4's mapping ends the gate in `offline`. The page says *offline*, the key and pin stay, and the
  user cannot tell a revoked machine from a Hub that is down. The plugin page cannot revoke one
  account either; only the Rust gate can (stdin).
- **Direction**: implement the contract as written; give the page a `revoked` state and the list of
  `access-revoked` notices; cover both with the gate library's fake-Hub tests.
- **Outcome (2026-12-04)**: Fixed: a revoked machine ends in the gate's final state `revoked`, its key and pin
  files deleted, and the page says so; `access-revoked` notices reach the page, and **Leave this
  Hub** removes every access (no per-account revoke on the page, by decision).
  [Task 5](../../implement/gateway-hardening-2026-12-04.md#task-5-r5-and-q6-mutual-revocation-in-the-plugin-and-the-hub-named-before-a-join).

## R6 The matching code identifies the ticket, not the machine

- **Where**: `crates/hub/src/machine_join.rs:42` (the code is the first three bytes of SHA-256 of
  the ticket); `machine_join.rs:178` puts `&code=` in the link; `apps/web/src/pages/AddMachine.tsx:140`
  sends the code the page already holds, so the confirmation is one click.
- **Impact**: whoever holds the link holds the code. If another device takes the ticket first, the
  Hub shows the same code the owner expects; the only real signal is the owner's own plugin showing
  `bad-ticket`. A machine confirmed by mistake lands its page on the Hub's origin (R2).
- **Direction** (Q5): derive the code from the ticket hash **and the device's public key** (the Hub
  at the take, the plugin from its own key), and drop `code=` from the link. Then a foreign device
  shows a code that the owner's plugin never shows. A change to the contract's "Confirmation by
  matching code", both gates, the Hub and the vectors.
- **Outcome (2026-12-04)**: Q5 (a), fixed: the code is derived from the ticket and the device's public key, with
  shared vectors; the link carries no code.
  [Task 7](../../implement/gateway-hardening-2026-12-04.md#task-7-q5-the-match-code-binds-the-device-key-and-the-link-no-longer-carries-it).

## R7 The first join trusts the link's Hub

- **Where**: `packages/dsh-plugin/src/host/gate-service.ts:75` (a pending link's Hub wins over the
  configured `hubUrl`); the plugin README, "Hub pin" (trust on first use).
- **Trigger**: a link from someone else's Hub pasted into the plugin (a forwarded message, a
  phishing page).
- **Impact**: that Hub's account gets owner control of this DSH (R8). Pasting is the only consent,
  and the page does not say what is being granted.
- **Direction** (Q6): before dialing, the plugin page shows the Hub origin and asks "Give this Hub
  full control of this DSH?"; when `hubUrl` is configured, a link of another origin is refused.
  Later, the signed welcome of the contract adds the Hub key to the same prompt.
- **Outcome (2026-12-04)**: Q6 (a), fixed: the plugin page shows the link's Hub origin and asks before the first
  dial; a configured `hubUrl` must match it.
  [Task 5](../../implement/gateway-hardening-2026-12-04.md#task-5-r5-and-q6-mutual-revocation-in-the-plugin-and-the-hub-named-before-a-join).

## R8 The Hub holds owner control of every machine

- **Where**: [ARCHITECTURE.md](../../ARCHITECTURE.md) section 2 ("it reads the relayed page traffic
  in clear"); `packages/dsh-plugin/src/host/private-header.ts:67-79` (every request the gate makes
  carries the owner header); the gate executes every `open` frame the Hub sends.
- **Impact**: the Hub is not a reader but an authority. A compromised Hub, or a bug that lets a
  browser make the Hub send an `open` for a machine it may not use, is owner access to every
  machine, and DSH runs agents and tools on it. End-to-end encryption of the page would not change
  this; only machine-side authorization (the gate checking a credential the Hub cannot mint) would.
- **Direction**: state it in the trust model next to "reads in clear"; it raises the weight of R1,
  R2 and R4; machine-side authorization is a later line of work.
- **Outcome (2026-12-04)**: Documented: [ARCHITECTURE.md](../../ARCHITECTURE.md) section 2 and the final plan
  section 9 state that the Hub is an authority over every machine, not only a reader.
  [Task 8](../../implement/gateway-hardening-2026-12-04.md#task-8-documents-q2-r8-r11-r12).

## R9 Nobody checks the Origin of a relayed request

- **Where**: `packages/drc-gate/src/headers.ts:68-71` rewrites `origin` and `referer` to the
  loopback listener (DSH answers 403 otherwise), so DSH's own Origin fence always passes;
  `crates/hub/src/tunnel/relay.rs` checks no `Origin` on `/m/<id>/` requests or upgrades.
- **Today**: `SameSite=Lax` on the machine cookie keeps it off cross-site POSTs and WebSocket
  handshakes, so a cross-site page cannot ride it.
- **Direction** (Q7): the relay refuses a non-GET request or a WebSocket upgrade whose `Origin` is
  present and not the public origin (403 `origin_not_allowed`, as the Hub's own routes do). Cheap,
  and required if R2 goes to option (b).
- **Outcome (2026-12-04)**: Q7 (a), fixed: the relay refuses a foreign `Origin` on a request that can change
  state and on a WebSocket upgrade, 403 `origin_not_allowed`.
  [Task 3](../../implement/gateway-hardening-2026-12-04.md#task-3-q7-the-relay-refuses-a-foreign-origin-on-a-state-changing-request).

## R10 An open page meets the Hub's JSON answers

- **Where**: machine cookies and proofs live in the Hub's memory ([ARCHITECTURE.md](../../ARCHITECTURE.md)
  section 7); the relay answers 401 `unauthenticated`, 403 `ip_changed`, 403 `grant_expired` as JSON.
- **Trigger**: a Hub restart; a phone changing networks; an access expiring under an open page.
- **Impact** (**to verify** with the real DSH client): DSH's page does not know these answers; its
  event stream will likely retry in a loop and the user sees a broken page without the way back.
- **Direction** (Q8): for a page navigation (`Accept: text/html`) the Hub answers its own small
  page or a redirect to `/machines` with the reason; API and WebSocket requests keep the JSON code.
  The Hub answering for itself is not a rewrite of DSH's page.
- **Outcome (2026-12-04)**: Q8 (a), fixed: a refused page navigation is 303 to the machine list with its
  reason; the page's own requests keep the JSON.
  [Task 6](../../implement/gateway-hardening-2026-12-04.md#task-6-q8-a-refused-page-navigation-lands-on-the-machine-list-with-its-reason).

## R11 One address, one short-lived certificate

- **Where**: [final plan](../gateway-final-2026-12-03.md) section 1; the pin by tunnel URL.
- **Impact**: an IP change makes every machine `hub-changed`: each must leave and join again at the
  machine. Let's Encrypt offers IP certificates on its short-lived profile only (days, not months;
  **to verify** against the owner's running setup), so renewal must be automatic and watched; a
  lapse takes every machine and every browser down at once.
- **Direction**: write both into [deploy/hub-service.md](../../../deploy/hub-service.md) with the
  renewal check; let a pin follow a signed welcome rather than an address when that is built.
- **Outcome (2026-12-04)**: Documented in [deploy/hub-service.md](../../../deploy/hub-service.md) ("The public IP
  deployment"); the certificate lifetime and its renewal are still to verify on a real deployment.
  [Task 8](../../implement/gateway-hardening-2026-12-04.md#task-8-documents-q2-r8-r11-r12).

## R12 A dead invitation on the IP origin

- **Where**: `crates/hub/src/main.rs:678-685`: `account add` always prints a passkey invitation.
- **Impact**: on the IP origin passkeys answer 503; the operator must set the password at creation.
- **Direction**: when passkeys are off, say so in the command's output and require the password.
- **Outcome (2026-12-04)**: Fixed: on an IP origin `account add` says passkeys are off, asks a terminal for the
  password, and reports `passkeys` and `passwordSet`.
  [Task 8](../../implement/gateway-hardening-2026-12-04.md#task-8-documents-q2-r8-r11-r12).
