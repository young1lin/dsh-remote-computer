# The plugin page where a Hub relays it (2026-12-04)

The owner opened the Remote Computer page of a DSH he had opened through the Hub, and the page
did not reach its Host.

## What happened

Through the Hub a machine's page lives at `/m/<machine-id>/` on the Hub's origin. There the
plugin page answered "The Host did not answer its status: the status could not be read (HTTP
404)". On the machine itself, at the root of DSH's own origin, the same page works.

## Cause

The page called its routes by a path from the root (`/api/dsh-remote-computer/status`). Served
by DSH itself, the root is DSH's. Relayed by a Hub, the root is the Hub's own, where no such
route exists: the request never reached the machine. DSH's own client counts its paths from
`document.baseURI` (`dsh-client-connection` 0.2.2-rc.5, `openConnectionWebSocket`), which is why
the rest of the page worked through the Hub and only the plugin's did not.

## Decision: the page stays reachable through the Hub

The Hub forwards DSH's official page and DSH's own rules decide what the page may do; the plugin
page is part of that page, and its routes are relayed like any other (`GET
/m/<machine-id>/api/dsh-remote-computer/status` with the marker header answered 200 through the
tunnel, [the proof record](hub-enter-proof-2026-12-04.md)). Nothing on the page is a privilege
beyond what the DSH page already gives: a join needs the owner's add-machine link and the
confirmation of the Hub it names, a leave deletes the machine's own device key, and both end the
tunnel the page came through. A write is still fenced twice: the Hub refuses a cross-site
`Origin` before it looks at the session (`crates/hub/src/tunnel/relay.rs`), and the gate dials
DSH with the loopback authority as `Host` and `Origin` (`packages/drc-gate/src/headers.ts`),
where the plugin's own same-origin check holds.

## Change

- `packages/dsh-plugin/src/client/api.ts`: `routeUrl(path, base)` counts a route from the page's
  base (`document.baseURI`, or no base outside a document); `fetchStatus` and `postAction` call it.
- `packages/dsh-plugin/tests/client-api.test.mjs`: `routeUrl` under a prefix, at the root and
  without a document.
- The plugin README says the paths count from the page's base.

The route paths on the Host do not change.

## Verified

- `pnpm check` in `packages/dsh-plugin`: typecheck, 57 of 57 tests, the bundle.
- The relayed route on a real Host of the installed runtime: `GET
  /m/<machine-id>/api/dsh-remote-computer/status` answered 200 through the tunnel (the proof
  record's check).

## Not verified

- The page itself in a browser through a Hub: the three walkthrough instances still run the
  previous bundle; the fix shows at their next start.
- A POST from the relayed page to the plugin's routes was not run through a tunnel; that it
  passes the same-origin check is read from the gate's header rewrite and covered by the routes
  test on the Host side.

## The Hub's net under the page's root-absolute requests (2026-12-04, 19:00)

The owner then asked whether the Hub could handle the 404 itself, so that a page already open works
before each plugin is corrected.

**Decision.** A request that comes from an open machine page, for a path that is not one of the
Hub's own files, goes back under that machine with a 307. The rule: the request's `Referer` names a
page under `/m/<machine-id>/` of the same authority as its `Host` (the follow-up below compares the
public origin instead, and leaves navigations alone; the browser writes that header
from the page's own address; a script cannot choose another), and the web app has no file for the
path: a 404, or its page for an address-bar route, which is a guess for a human and not an answer
to a page's request; the web app serves no write at all. The Hub's files, its root page, its API
and its tunnel are not touched (`web::has_file`, `router::page_fallback`).

**Why a redirect and not a relay.** The redirect decides nothing about who reaches the machine.
The browser asks again under `/m/<machine-id>/`, the machine cookie goes with it as with any
request of that page, and the relay applies its checks unchanged: a stranger following the
redirect is refused as before, and a page older than its cookie (12 hours at most) gains nothing.
A 307 keeps the method and the body (a 303 would make a write a read), and
`Cache-Control: no-store` keeps no copy. The machine cookie's scope (`Path=/m/<machine-id>/`)
and every other check stay as they are.

**What it does not cover.**

- A root-absolute path that is one of the Hub's own: `/`, its files, `/api/v0/...`, `/tunnel`.
  A plugin asking for one of those gets the Hub's answer.
- A path with a dot segment or an empty segment: left to the Hub's answer.
- A request without a `Referer` (a script that sets `referrerPolicy: 'no-referrer'`): the Hub's
  answer.

The plugin's own change above stays: counting from the page's base is the right way; this is the
net under it.

**Verified.**

- `a_root_absolute_request_of_an_open_page_is_sent_under_its_machine` in
  `crates/hub/tests/tunnel.rs`, against PostgreSQL: the 307 and its `Location` for a read and a
  write, the follow with the machine cookie answered by the machine, the Hub's answers without
  the page's address, a page of another server, the Hub's own paths left alone, the stranger
  refused. 29 of 29 in that file.
- `has_file_is_the_opposite_of_the_address_bar_fallback` in `crates/hub/src/web.rs`.
- `node scripts/verify-all.mjs --only rust` and `--only docs`.
- The deployed Hub (WSL, `http://localhost:50590`): a read and a write at its root carrying the
  page's address answer 307 to the same path under the machine; the same paths without it answer
  the web app's page and its 405.

**Not verified.**

- The page itself in a browser through the Hub after the deploy. The three walkthrough instances
  still run the previous plugin bundle, which is the case this net is for.
- A WebSocket opened at a root-absolute path was not run: a browser follows the 307 of the
  handshake, and the relay then applies its checks as for any upgrade.
- A navigation (`sec-fetch-mode: navigate`) from the machine page to a root-absolute path is sent
  under the machine by the same rule; not run in a browser. The follow-up below changed that.

## Follow-up: navigations, the public origin and the log (2026-12-05)

A review of the net found three defects.

1. **A navigation was sent under the page's machine.** A navigation the Hub refuses goes to
   `/machines?machine=<id>&reason=<code>` with a 303 (Q8 of the flow review). That 303 is an
   answer of the relayed path, which keeps DSH's headers and sets no `Referrer-Policy`, and the
   DSH page sets none either: the browser follows it with the `Referer` of the page the navigation
   left. A link from machine A's page to `/m/B/` that the Hub refused (no access, no proof) landed
   on `/machines?...`, which is no file of the web app, and the net sent it to `/m/A/machines?...`:
   the person saw machine A's page in place of the reason. To the same machine, the round was
   broken only by the `no-referrer` of the Hub's own 307.
2. **The page's address was compared with the request's `Host`.** Behind a proxy that rewrites
   `Host` (nginx sends `$proxy_host` unless told `proxy_set_header Host $host`), the `Referer`'s
   authority never matched and the net never applied. `deploy/Caddyfile` passes `Host` through,
   so the recipe of this repository was not affected.
3. **The log line carried the query.** The relay logs a path without its query (a query may
   carry what no log should); the net logged the whole `Location`.

**Change.**

- `crates/hub/src/router.rs`, `dispatch`: a navigation (`relay::is_navigation`, the test the
  enter route and the relay already use: `sec-fetch-mode: navigate`, or a GET that accepts HTML
  from a browser that sends no fetch metadata) is never sent back; it gets the web app's answer.
  The net is for the page's own requests, and a person's navigation to the Hub's root is meant
  for the Hub. `is_navigation` is now `pub(crate)`.
- `page_fallback` takes the Hub's public origin and compares the `Referer`'s scheme and authority
  with it (`--public-origin`, the origin the cookie and the `Origin` checks already name); the
  `Host` header plays no part.
- The log line names the path under the machine without its query.
- `crates/hub/tests/tunnel.rs`, `a_root_absolute_request_of_an_open_page_is_sent_under_its_machine`:
  the page's address is written under the public origin while the requests reach the listener with
  its own `Host`. A `Referer` with the listener's address or the other scheme names no machine. A
  navigation from the page, by fetch metadata and by `Accept`, gets the web app's page for an
  address-bar route and the 404 of a file the Hub has not. A refused navigation's 303 to the
  machine list is followed with the page's `Referer` and gets the web app's page, no `Location`.

Not changed: what a navigation is, the paths the Hub keeps, the 307 and `no-store`, the relay's
checks. A form that posts from the page to a root path is a navigation and gets the Hub's 405; a
plugin that posts a form there was not found.

**Verified,** against the scratch database (`postgresql://sim@<scratch-pg>/hardening`, never
the `drc` database of `.env`), cargo through WSL with `-j 4`, one job at a time:

- `cargo test -p dsh-remote-hub`: 155 passed, 0 failed, none skipped, no warning
  (`.local/verify/20261205-page-fallback/hub-all.log`).
- The test catches the defect: with the navigation condition taken out of `dispatch`, the test
  fails at the first navigation, `(307, false)` for `(200, true)`
  (`.local/verify/20261205-page-fallback/mutant-no-navigation-check.log`); the code was restored
  and compared byte for byte.
- `node scripts/verify-all.mjs --only docs` (`.local/verify/20261205-001908/`).

**Not verified.** The deployed Hub was not rebuilt; no browser followed a refused navigation from
a machine page; a Hub behind nginx was not run.
