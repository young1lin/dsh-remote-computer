# Opening a machine with a single-use proof (2026-12-04)

The first run of the gateway line by the owner, on a Hub in WSL and three real Hosts of the
installed runtime 0.2.2-rc.5, and the defect it found in the enter route.

## What happened

With TOTP on, the owner entered a correct authenticator code at "Confirm it is you" and the
Open still ended at the machine list. The Hub log of 09:23:41Z shows it in two lines 13 ms
apart: `proof recorded account_id=1 factor=totp remember=false`, then `tunnel enter
machine=... account=1` and `tunnel enter refused machine=... account=1 reason=proof_required`,
then `tunnel navigation refused ... reason=proof_required: to the machine list`. With "Don't
ask again for 10 minutes" ticked the same code opened the machine.

The retries that followed were counted like wrong passwords and locked the login for fifteen
minutes (`login locked account_id=1 level=1 minutes=15`), while the page kept saying "That code
is wrong or was already used", which was not true of any of them.

## Cause

`issue` in `crates/hub/src/tunnel/enter.rs` admitted every request of the enter route with
`Proofs::accepts`, which spends a single-use proof. The web client asks first (`Machines.tsx`,
`enter()`: a `fetch` with `accept: application/json`, which keeps the JSON of a refusal) and
then navigates (`window.location.assign`). The ask spent the proof; the navigation that
followed found none. A remembered proof is taken without being spent, so the checkbox hid the
defect. The local simulation and the tests opened the machine with one request, so neither met
it.

## Change

- `crates/hub/src/proofs.rs`: `live()` looks at a proof of a session from an address and takes
  nothing.
- `crates/hub/src/tunnel/relay.rs`: `admit_session(..., spend)` takes the proof when `spend`
  is set and only looks otherwise. `issue` sets it from `relay::is_navigation`, the test the
  relay already uses to tell a page navigation (`sec-fetch-mode: navigate`, or a GET that
  accepts HTML) from the page's own requests.
- `crates/hub/tests/tunnel.rs`: `Rig::enter_navigate` sends the enter as the navigation;
  `opening_a_machine_needs_a_fresh_proof_of_a_second_factor_from_the_same_ip` asserts that
  the ask passes and spends nothing, that the navigation passes and spends, that the next enter
  is refused, and that an ask does not shorten the sixty seconds.

A single-use proof now covers the ask and the one navigation that follows it. A remembered
proof (opt-in) covers ten minutes as before. No route, wire identifier, cookie or lifetime
changed. The ask was still handed a ticket; the follow-up below took that away.

## Verified

- `cargo test -p dsh-remote-hub --test tunnel` in WSL, the rustc wrapper disabled and `-j 4`:
  28 passed, 0 failed (`.local/walk-20261204/hub-test-tunnel.log`).
- `node scripts/verify-all.mjs --only rust` (`cargo test --workspace -j 4` through WSL): 22 test
  binaries passed, none skipped (`.local/verify/20261204-175359/`); `--only docs` passed.
- The release build installed on the owner's Hub in WSL and the service restarted (09:35:02Z,
  `healthz ok`). Against it, with a throwaway account (created for the check, its grant revoked
  and the account disabled afterwards) and a real Host of the installed runtime:
  - `POST /api/v0/login` with a code, `POST /api/v0/machines/join` (a ticket), the plugin of
    that Host joining through its own route (409 `confirmHub`, then `joined` with a match
    code), `POST /api/v0/machines/join/confirm` (a grant to 2027-03).
  - `POST /api/v0/prove` with `remember` absent (`validForMs: 60000`, `remember: false`).
  - The enter route four times: the ask (303 with a ticket), the navigation (303 with a ticket),
    the navigation again (303 to the machine list, `reason=proof_required`), the ask again (403
    `proof_required`).
  - The ticket redeemed (`drc_machine_session` set), the machine's page 200 (`<title>DeepSeek
    Harness</title>`, 41 KB, 13 scripts), the page's own `GET
    /api/dsh-remote-computer/status` 200, a 1 MB script 200.
  - Once from inside WSL with `curl` against `localhost:50590`, once from Windows with
    `curl.exe` through the localhost relay: same results.
- The owner's own browser, 09:50:48Z, on a second machine: `proof recorded ... remember=false`,
  `tunnel enter` (the ask), `tunnel enter` (the navigation), `tunnel machine cookie set
  max_age=43200`, then `kind=websocket path=/api/remote.mux` opened and 44 HTTP streams
  (`/api/session/create`, `/api/skills/list`, `/api/settings/describe`, ...). This is the
  first run of a real DSH page, its API and its live connection through a Hub.

## Follow-up: the ask is handed no ticket (2026-12-04)

A review of the change found that the ask, which takes no proof, was still answered 303 with a
ticket (the four enters above: "the ask (303 with a ticket)"). Whether a request is the ask or
the navigation is the client's own word (`sec-fetch-mode`, `Accept`), so for the sixty seconds
of a single-use proof any request that is no navigation got a ticket and spent nothing. The
case that matters is a script in a machine's page, which runs on the Hub's origin (section 2 of
[the architecture](../ARCHITECTURE.md)): its `fetch` of another machine's enter route follows
the 303, redeems the ticket and holds that machine's cookie, while the person's own navigation
still succeeds, so nothing shows. Before the change that `fetch` would have spent the proof and
the person's Open would have failed.

- `crates/hub/src/tunnel/enter.rs`: once every check passes, a request that is no navigation
  gets 204 (`Cache-Control: no-store`), no ticket, and the log line `tunnel enter asked`. Only
  the navigation, which takes the proof, is handed a ticket. A single-use proof yields one
  ticket however many asks come before it; a remembered proof yields a ticket per navigation, as
  before.
- `apps/web/src/api.ts`: `enter()` takes 204 as the ask passing (it took the opaque redirect
  of the 303). The web app is embedded in the Hub, so the two ship together; a Hub built before
  this change answers the new page's ask with 303, which the page reads as a refusal.
- `crates/hub/tests/tunnel.rs`: `Rig::enter` is the ask and `Rig::enter_navigate` the
  navigation (`Rig::enter_from` for another address). The enter test asserts the ask's 204 with
  no `Location`, `no-store` and no cookie. The proof test asserts that three asks get 204 and
  no ticket, that the navigation is handed the page, and that a second navigation lands on the
  machine list with `proof_required`. `handed_over()` checks a navigation's 303 for a ticket,
  since a refused navigation is a 303 as well (to the machine list).
- `protocol/page-tunnel-v0.md`, `docs/ARCHITECTURE.md` (section 7), `docs/FEATURES.md`: the
  ask's 204.

Verified, against the scratch database (`postgresql://sim@<scratch-pg>/hardening`, never the
`drc` database of `.env`), cargo through WSL with `-j 4`, one job at a time:

- `cargo test -p dsh-remote-hub --test tunnel`: 28 passed, 0 failed, the line `tunnel enter
  asked` seven times (`.local/verify/20261204-enter-ask/hub-tunnel.log`).
- `cargo test -p dsh-remote-hub`: 153 passed, 0 failed, none skipped
  (`.local/verify/20261204-enter-ask/hub-all.log`).
- `node scripts/verify-all.mjs --only web,docs`: both passed (`.local/verify/20261204-185921/`).

Not run after the follow-up: the deployed Hub was not rebuilt, and no browser opened a machine
through it.

## Not verified, not changed

- A request sent by Node's `fetch` is never a navigation to the Hub: undici sends its own
  `sec-fetch-mode: cors`, so the Hub counts it as the ask and the proof stays. A scripted check
  of the navigation must send the header itself (`curl`).
- The page's message for a proof refused while the account is locked still reads "That code is
  wrong or was already used" (`apps/web/src/pages/ProveDialog.tsx`).
- The plugin page still shows the matching code card once the pairing is confirmed, offers
  "Leave this Hub" when there is nothing to leave, and calls a machine that is not paired
  "offline".
- A gate's trust of the Hub's certificate, a Hub behind TLS, many machines, a public address.
