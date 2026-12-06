# Features

The user-facing features of the gateway line, each with its status and where it lives. The rules
behind them are in [ARCHITECTURE.md](ARCHITECTURE.md); the owner's decisions in
[the final plan](designs/gateway-final-2026-12-03.md). Every crate and package is version 0.1.0.

## Status

| Status | Meaning |
| --- | --- |
| implemented, covered by the local simulation | Built, with its unit and integration tests, and exercised by the local production simulation of 2026-12-04: the Hub and the Rust gate behind nginx with TLS, two Rust gates and a fake DSH ([the record](implement/gateway-local-sim-2026-12-03.md), 25 checks) |
| implemented, covered by tests | Built, with tests, but not exercised by that simulation |
| designed, not implemented | Settled in the design and absent from the code |

No feature has run against the real DSH or on a public address yet. The simulation drove the Rust
gate; the plugin and its TypeScript gate library are covered by their own tests against an
in-process fake Hub and a fake DSH.

## Accounts and Sign-in (Hub)

| Feature | Status | Where it lives |
| --- | --- | --- |
| Create an account and invite a first passkey (`dsh-remote-hub account add`, one-time invitation of 15 minutes) | implemented, covered by the local simulation | `crates/hub/src/accounts.rs`, `passkeys.rs`, `main.rs`; `apps/web/src/pages/Register.tsx` |
| On an IP origin `account add` says passkeys are off, asks a terminal for the password, and reports `passkeys` and `passwordSet` (2026-12-04, R12) | implemented, covered by the binary test; the terminal prompt was not run | `crates/hub/src/main.rs`; `crates/hub/tests/accounts.rs` |
| Enroll TOTP at the first login: a secret and its `otpauth://` QR code once, on with the first code | implemented, covered by the local simulation | `crates/hub/src/totp.rs`, `router.rs`; `apps/web/src/pages/Security.tsx` |
| Sign in with account, password and authenticator code; wrong and replayed codes counted like wrong passwords | implemented, covered by the local simulation | `crates/hub/src/accounts.rs`, `router.rs`; `apps/web/src/pages/Login.tsx` |
| Second-factor lock: an account with neither TOTP nor a passkey can do nothing but turn one on | implemented, covered by the local simulation | `crates/hub/src/router.rs` (`locked_session`), `tunnel/relay.rs`, `conn.rs` |
| Register a passkey through an invitation and sign in with it | implemented, covered by tests | `crates/hub/src/webauthn.rs`, `passkeys.rs`; `crates/hub/tests/passkeys.rs` |
| "Keep me signed in": a session of 30 days instead of 12 hours | implemented, covered by tests | `crates/hub/src/sessions.rs`; `apps/web/src/pages/Login.tsx` |
| Fresh proof before an Open, a renewal or a revoke: a code or a passkey assertion, single-use for 60 s or remembered for 10 min; the web client's ask is answered 204 with no ticket and takes nothing, and the navigation that follows takes the proof and gets the one ticket (2026-12-04) | implemented, covered by the local simulation, the tunnel test, and a real DSH page opened through a deployed Hub ([record](implement/hub-enter-proof-2026-12-04.md)) | `crates/hub/src/proofs.rs`, `router.rs`; `apps/web/src/pages/ProveDialog.tsx` |
| The root-absolute request of an open machine page (a plugin that counts its paths from the root) goes back under its machine with a 307: the browser asks again with the machine cookie and the relay's checks apply unchanged; the page is recognised by a `Referer` under the Hub's public origin; a navigation is never sent back; the Hub's files, its root page and its API stay the Hub's (2026-12-04, navigations and the public origin 2026-12-05) | implemented, covered by `a_root_absolute_request_of_an_open_page_is_sent_under_its_machine` in the tunnel test and `has_file_is_the_opposite_of_the_address_bar_fallback` in the Hub's unit tests; the first form was checked on the deployed Hub with a request that carries the page's address, the follow-up of 2026-12-05 was not deployed ([record](implement/plugin-page-under-hub-2026-12-04.md)) | `crates/hub/src/router.rs` (`dispatch`, `page_fallback`), `web.rs` (`has_file`) |
| A single-use proof, never a remembered one, before turning two-step sign-in off, adding an authenticator beside a passkey, issuing an invitation (2026-12-04, R1 and Q1), changing the own password and every administrator change (2026-12-05) | implemented, covered by `changing_a_factor_or_inviting_needs_a_fresh_proof`, the passkey test and the administrator test; the pages were not run in a browser | `crates/hub/src/proofs.rs` (`spend_single_use`), `router.rs`; `apps/web/src/pages/Security.tsx`, `Users.tsx`, `ProveDialog.tsx` |
| Sign in on the web only (2026-12-05): a `client` other than `web` is refused, and a hello that carries an account session is refused (before a join ticket in it is spent) | implemented, covered by `the_login_takes_the_web_client_only_and_the_device_routes_are_gone`, `a_hello_that_carries_an_account_session_is_refused_and_pins_nothing` and `a_hello_with_an_account_session_is_refused_before_it_spends_its_join_ticket` | `crates/hub/src/router.rs`, `conn.rs`, `tunnel/socket.rs`; `crates/hub/tests/admission.rs`, `tunnel.rs` |
| A login that read the account before a change of its credentials (a new password, a second factor reset, a disable) gets no session: the credential epoch (2026-12-05) | implemented, covered by `a_login_that_read_the_account_before_a_credential_change_gets_no_session` | `crates/hub/src/accounts.rs`; `crates/hub/tests/accounts.rs` |
| Sign-in security page: the authenticator app, the passkeys and their invitation, and the own password on one page; on an IP origin it says that passkeys need a domain name (2026-12-05) | implemented, covered by the web app's typecheck and build; not run in a browser | `apps/web/src/pages/Security.tsx`; `crates/hub/src/router.rs` (`whoami`) |
| The web app's language and theme (2026-12-06): English and Simplified Chinese, switched on the sign-in and registration panels and in the sidebar's foot, the page changing at once; dates and times and `html lang` follow; a light and a dark palette (DSH's tokens) applied before the first paint; each choice kept in the browser (`drc.locale`, `drc.theme`) and shared between the Hub's open tabs; a new browser gets its own language and the system theme | implemented, covered by the web app's typecheck, tests and build and the Hub's `web::` tests; walked in headless Chromium on a temporary Hub built from the tree, both languages and both themes ([the record](implement/ui-language-theme-2026-12-06.md)) | `apps/web/src/i18n/`, `theme.ts`, `Preferences.tsx`, `locales/`, `public/assets/theme-init.js`; `crates/hub/src/web.rs` |
| Change the own password behind a single-use proof; every other session of the account ends and its machine streams close, this one stays (2026-12-05) | implemented, covered by `changing_the_password_ends_the_other_sessions_and_closes_their_streams` and the admission test | `crates/hub/src/router.rs`, `accounts.rs`; `apps/web/src/pages/Security.tsx` |
| The first account is the administrator (two accounts created at once on an empty Hub make one); the Hub keeps at least one (2026-12-05) | implemented, covered by `the_first_account_is_the_administrator_and_the_last_one_stays` and `accounts_created_at_once_on_an_empty_hub_make_one_administrator` | `crates/hub/src/accounts.rs` |
| Users page for an administrator: create an account (with a passkey invitation and an optional password), overwrite a password, reset the second factor, issue an invitation (not to a disabled account), make an administrator or a member, disable or enable an account, delete an account and the machines only it reaches (2026-12-05) | implemented, covered by `an_administrator_manages_the_accounts_on_the_web`; the page was not run in a browser, and the tunnels a deletion closes were not watched on a running Hub | `crates/hub/src/router.rs`, `accounts.rs`; `apps/web/src/pages/Users.tsx`; `crates/hub/tests/admin.rs` |
| Operator's account commands: add, invite, password, TOTP, list, admin, delete, disable and enable, sessions, revoke-session | implemented, covered by tests | `crates/hub/src/main.rs`; `crates/hub/tests/admin.rs` |
| A disable revokes the account's sessions (enabling it again brings none back) and ends its live invitations; a disabled account gets no new invitation, on the web or on the command line (2026-12-05) | implemented, covered by `an_administrator_manages_the_accounts_on_the_web` and `unknown_accounts_and_wrong_passwords_answer_alike_and_disabled_accounts_are_refused`; the Users page was not run in a browser | `crates/hub/src/accounts.rs`, `router.rs`; `apps/web/src/pages/Users.tsx`; `crates/hub/tests/admin.rs`, `accounts.rs` |
| The command line's deletions, disables and session revokes reach the running Hub (the `hub_events` channel): its streams, machine cookies and tunnels end at once (2026-12-05) | implemented, covered by `the_command_line_s_session_revoke_and_account_delete_reach_the_running_hub`; not run against the deployed Hub | `crates/hub/src/hub_events.rs`, `accounts.rs`, `main.rs`; `crates/hub/tests/tunnel.rs` |
| The proof dialog: Escape and the mask wait for a proof on its way, and an answer after the dialog closed acts on nothing (2026-12-05) | implemented, covered by `apps/web/src/proof-guard.test.ts`; the dialog was not driven in a browser | `apps/web/src/proof-guard.ts`, `pages/ProveDialog.tsx` |
| Sign in with a passkey on the public address | implemented, off on an IP origin | Passkeys turn on when the Hub is served at a domain name over https (a subdomain is enough); the planned deployment is one IP with the Hub on port 8443, where the authenticator app is the factor |

## Machines (Hub)

| Feature | Status | Where it lives |
| --- | --- | --- |
| Add a machine: a one-time join link (15 min, one use) of the account that issued it; the `&room=` of an earlier link is ignored (2026-12-05) | implemented, covered by the local simulation; the link without a Room by the gate and plugin tests | `crates/hub/src/machine_join.rs`, `router.rs`; `apps/web/src/pages/AddMachine.tsx` |
| Confirm or reject a join by the matching code, with the access lifetime: 7, 30, 90, 365 days or never | implemented, covered by the local simulation | `crates/hub/src/machine_join.rs`, `machine_grants.rs`; `apps/web/src/pages/AddMachine.tsx` |
| The matching code binds the ticket and the joining device's key (a leaked link joins with another code); the link carries none (2026-12-04, Q5) | implemented, covered by tests (shared vectors on the Hub, the Rust gate, the TS gate and the plugin); not run on a live Hub with the plugin | `crates/page-tunnel/src/join.rs`, `vectors/match-code-v0.json`; `crates/hub/src/machine_join.rs`; `packages/drc-gate/src/match-code.ts`; `crates/gate/src/main.rs`; `apps/web/src/pages/AddMachine.tsx` |
| Machines page: online, offline, waiting for confirmation, expired; Open a machine | implemented, covered by the local simulation | `apps/web/src/pages/Machines.tsx`, `TunnelMachines.tsx`; `crates/hub/src/tunnel/relay.rs` |
| Enter ticket: 60 s, single use, bound to the machine, the session and the client address; a machine cookie per machine, so two machines fit in two tabs | implemented, covered by the local simulation | `crates/hub/src/tunnel/enter.rs`, `registry.rs`, `relay.rs` |
| The machine cookie lasts at most 12 hours, whatever the Hub session (2026-12-04, Q3); the Hub checks its end itself | implemented, covered by `a_machine_cookie_lasts_at_most_twelve_hours_whatever_the_hub_session` | `crates/hub/src/tunnel/enter.rs`, `relay.rs` |
| Every relayed request re-checked: session, second factor, access, expiry, revocation, machine online | implemented, covered by the local simulation | `crates/hub/src/tunnel/relay.rs` |
| An expired access answers 403 `grant_expired` until renewed; renewal behind a proof | implemented, covered by the local simulation | `crates/hub/src/machine_grants.rs`, `router.rs`; `apps/web/src/pages/LifetimeField.tsx` |
| A live WebSocket or streamed answer ends with its machine cookie or its access, within 5 s, unless the access was renewed (2026-12-05) | implemented, covered by `a_live_stream_ends_when_its_access_expires_unless_the_access_was_renewed`, `a_live_stream_ends_with_the_machine_cookie_that_opened_it` and the registry's unit tests; not run on a deployed Hub | `crates/hub/src/tunnel/registry.rs`, `relay.rs`, `main.rs`; [the record](implement/hub-stream-expiry-2026-12-05.md) |
| Closed admission: a hello joins only under an allowlisted device key; the device allowlist on the command line (`device allow <deviceId>`, no Room) | implemented, covered by tests | `crates/hub/src/conn.rs`, `allowlist.rs`; `crates/hub/tests/admission.rs` |
| No Rooms (2026-12-05): an account reaches a machine through its access alone, and a machine is its device id: one live allowlist row, one pinned key and one connection per id, whatever `room` its hello names | implemented, covered by `an_allowlisted_key_joins_whatever_room_its_hello_names` and the Hub, gate and plugin suites; not run on the deployed Hub | `crates/hub/src/allowlist.rs`, `hub.rs`, `store.rs`; [the record](implement/hub-rooms-removed-2026-12-05.md) |
| An account deletion beside a grant of the same machine to another account: the machine stays with that account (one lock per machine, 2026-12-05) | implemented, covered by `a_machine_granted_to_another_account_during_a_deletion_stays` | `crates/hub/src/accounts.rs`, `machine_grants.rs`, `machine_join.rs`; `crates/hub/tests/admin.rs` |
| Grant an access from the Hub host (`dsh-remote-hub machine grant`) | implemented, covered by tests | `crates/hub/src/main.rs`, `machine_grants.rs` |
| PostgreSQL persistence, the schema migration and the pruning of session rows | implemented, covered by tests | `crates/hub/src/store.rs`, `sessions.rs`, `crates/hub/migrations/0001_init.sql`; `crates/hub/tests/` (need `DRC_PG_URL`) |
| Permission levels on an access (read, operate, approve, admin) | designed, not implemented | The first release has no levels ([the final plan](designs/gateway-final-2026-12-03.md), section 11) |

## Audit Trail (Hub)

| Feature | Status | Where it lives |
| --- | --- | --- |
| One record per invitation, account change, sign-in (a refused one too), pairing step, access change and machine connection: who, about whom, which machine, the address and a detail with no secret; a failed write never fails the action and `/healthz` counts it (2026-12-06) | implemented, covered by `the_audit_trail_records_and_each_account_reads_its_own`, the command line, passkey and tunnel tests; not run on a deployed Hub ([record](implement/hub-audit-2026-12-06.md)) | `crates/hub/src/audit.rs`, `router.rs`, `tunnel/socket.rs`, `tunnel/enter.rs`, `main.rs` |
| An administrator reads every record on the Activity page, narrowed by group, account or machine; every account reads its own under Recent activity on Sign-in security, with the online and offline records of the machines it may open and no address but its own and a refused sign-in's (owner decision of 2026-12-06) | implemented, covered by the same test and `apps/web/src/activity.test.ts`; the pages were not run in a browser | `crates/hub/src/audit.rs` (`list_all`, `list_own`), `router.rs`; `apps/web/src/activity.ts`, `pages/Activity.tsx`, `pages/Security.tsx` |
| An access that ends is recorded once per end by the Hub's minute sweep; records are kept 365 days (`DRC_AUDIT_RETENTION_DAYS`, 0 keeps them) and pruned with the session rows | implemented, covered by the test's expiry and prune steps; the sweeps were not watched on a running Hub | `crates/hub/src/audit.rs`, `main.rs` |

## The Official Page Through the Hub (relay)

| Feature | Status | Where it lives |
| --- | --- | --- |
| TLS in front of the Hub: the page and the API over https through the proxy | implemented, covered by the local simulation | `deploy/hub-service.md` (recipe); `crates/hub/src/client_address.rs` |
| The page under `/m/<machine-id>/` with its bytes identical to a direct request; the body is never rewritten | implemented, covered by the local simulation | `crates/hub/src/tunnel/relay.rs`; `protocol/page-tunnel-v0.md` |
| Relative requests stay under the prefix, in a real browser; `/m/<id>` answers 308 to `/m/<id>/` | implemented, covered by the local simulation | `crates/hub/src/tunnel/relay.rs`, `router.rs` |
| Path tricks (`..`, `%2e%2e`) never reach the Hub's own routes; a foreign Origin is refused on the Hub's routes, and on a relayed request that can change state or a relayed WebSocket (2026-12-04, Q7) | implemented; the Hub routes covered by the local simulation, the relay check by `a_foreign_origin_cannot_write_through_the_relay` | `crates/hub/src/router.rs`, `tunnel/relay.rs` |
| A page navigation the Hub refuses (relay, redemption, enter route) is 303 to `/machines?machine=<id>&reason=<code>`, and the machine list says why in a fixed sentence per known code; the page's own requests keep the JSON, DSH's answers pass as they are (2026-12-04, Q8) | implemented; covered by `a_refused_page_navigation_lands_on_the_machine_list_with_its_reason` and `apps/web/src/refusal.test.ts`; not clicked in a browser | `crates/hub/src/tunnel/relay.rs`, `tunnel/enter.rs`; `apps/web/src/refusal.ts`, `pages/Machines.tsx` |
| The client address behind the proxy: the proxy's word is used, a forged header is ignored | implemented, covered by the local simulation | `crates/hub/src/client_address.rs` |
| A body of 5 MiB through the tunnel, a response streamed chunk by chunk | implemented, covered by the local simulation | `crates/page-tunnel/src/`, `crates/hub/src/tunnel/` |
| A WebSocket (DSH's event stream) through the tunnel, idle for three minutes | implemented, covered by the local simulation | `crates/page-tunnel`, `crates/hub/src/tunnel/` |
| One tunnel per machine, replaced by a newer one; heartbeat of 15 s with reconnect and backoff | implemented, covered by tests | `crates/hub/src/tunnel/registry.rs`, `socket.rs`; `crates/gate/src/tunnel.rs`; `packages/drc-gate/src/tunnel.ts` |
| The real DSH as the upstream of a gate | implemented, covered by tests | The simulation used a fake DSH; neither gate has run against the real one |
| End-to-end encryption of the relayed page | designed, not implemented | The Hub reads the traffic in clear |

## The Machine (Rust gate and plugin)

| Feature | Status | Where it lives |
| --- | --- | --- |
| Rust gate: `dsh-gate join <link>` launches DSH, joins with the ticket and serves the tunnel; `start` for a known machine; `--upstream` to attach to a running DSH | implemented, covered by the local simulation | `crates/gate/src/main.rs`, `launch.rs`, `tunnel.rs` |
| Rust gate: the loopback reverse proxy with the official cookie minted from the launch line | implemented, covered by the local simulation | `crates/gate/src/proxy.rs`, `cookie.rs`, `token.rs` |
| Rust gate: control channel `revoke-access <account>` and `leave`; exit codes 3 and 4 | implemented, covered by the local simulation | `crates/gate/src/main.rs` |
| Plugin: paste the link on the **Remote Computer** page and join with the device key | implemented, covered by tests | `packages/dsh-plugin/src/host/gate-service.ts`, `routes.ts`; `packages/drc-gate/src/gate.ts` |
| A Hub on another machine over TLS only: an `http://` or `ws://` link, setting or `--hub` of a host other than this machine is refused (2026-12-05) | implemented, covered by the plugin, gate library and Rust gate tests; no TLS Hub dialled yet | `packages/drc-gate/src/join.ts`; `packages/dsh-plugin/src/shared/status.ts`, `host/config.ts`, `host/gate-service.ts`; `crates/gate/src/tunnel.rs`, `main.rs`; [the record](implement/gate-tls-only-2026-12-05.md) |
| Plugin: the status card, the matching code, the machine name, **Leave this Hub** | implemented, covered by tests | `packages/dsh-plugin/src/host/status.ts`, `src/client/` |
| Plugin: the page talks to its Host behind the marker header and the server's own Origin; unload releases the gate | implemented, covered by tests | `packages/dsh-plugin/src/host/routes.ts`, `private-header.ts`, `index.ts` |
| Both gates: the device key (`identity.json`), the signed hello, the Hub pin (`hub-pin.json`) and the `hub-changed` stop | implemented, covered by tests | `crates/drc-client-core/src/identity.rs`, `crates/gate/`; `packages/drc-client-ts/src/shared/`, `packages/drc-gate/src/` |
| Plugin: a signed Hub welcome instead of the pin by URL | designed, not implemented | The pin is trust on first use |
| Plugin: a Hub-side revocation is shown: 1008 `machine_revoked` is the final state `revoked` (pin, key and files deleted, no reconnect), `access-revoked` notices are listed | implemented, covered by tests | `packages/drc-gate/src/tunnel.ts`, `gate.ts`; `packages/dsh-plugin/src/host/gate-service.ts`, `src/client/`; not run against the real Hub |
| Gate library: `revokeAccess(account)` sends `revoke-access`, kept while the tunnel is down | implemented, covered by tests | `packages/drc-gate/src/tunnel.ts` |
| Plugin page: revoke one account's access | not implemented | No frame lists the accounts holding an access to the machine; Leave removes them all |
| Plugin: the page speaks DSH's language and follows DSH's theme (2026-12-06): every text of the Remote Computer page, its dialogs and the row's **Configure** page comes from DSH's `locale` service (Chinese when DSH is set to Chinese, English for every other language), changes at once when the language is changed in DSH's Settings, dates included; the theme is the one DSH's shell applies; the page has no language or theme control of its own, and the sidebar row keeps its name *Remote Computer* | implemented, covered by the eight cases of `tests/locale.test.mjs`; walked on a DSH 0.2.2-rc.5 test instance in both languages and both themes ([the record](implement/ui-language-theme-2026-12-06.md)) | `packages/dsh-plugin/src/client/locale.ts`, `use-words.ts`, `locales/`, `state-words.ts`, `row-settings.ts` |
| Plugin: the join names the Hub's origin and waits for the person's confirmation; a link for another Hub than the configured `hubUrl` is refused | implemented, covered by tests | `packages/dsh-plugin/src/host/routes.ts`, `src/client/gate-page.tsx`; the page not exercised in a browser |
| Plugin: workspace folders are picked in the page, not in the system dialog on the machine's screen: while the row's volatile switch `browseDirectoryPicker` is on (the default) the plugin replaces the native pair DSH's auto picker mounted with DSH's browse pair in the Loader's in-memory root tree; turning it off puts DSH's choice back, with no plugin restart and no tunnel drop (owner decision of 2026-12-05) | implemented, covered by tests against a double of DSH's Loader and on three DSH 0.2.2-rc.5 test instances (the swap, then off and on through DSH's `settings/mutate` with the Hub tunnel kept); the Configure page not clicked in a browser ([record](implement/plugin-folder-picker-2026-12-05.md)) | `packages/dsh-plugin/src/host/folder-picker.ts`, `config.ts`, `index.ts` |
| Plugin: that switch sits on the Remote Computer page (a *Workspace folders* card over DSH's `configForms` service) and on the row's **Configure** page of DSH's Plugins page (`plugins.row.config`, since DSH 0.2.2-rc.5 draws no form for a third-party row), and says what serves a folder pick now | implemented, its logic covered by tests; clicked in headless Chromium on a test instance, directly and not through the Hub (2026-12-05) | `packages/dsh-plugin/src/client/row-settings.ts`, `row-settings-page.tsx`, `gate-page.tsx`, `main.tsx` |

## Revocation (both directions)

| Feature | Status | Where it lives |
| --- | --- | --- |
| The Hub revokes an account's access: the page answers 403 `access_revoked`, streams close, the gate is told `access-revoked` | implemented, covered by the local simulation | `crates/hub/src/machine_grants.rs`, `tunnel/registry.rs` |
| The Hub revokes a machine: 1008 `machine_revoked`, the Rust gate forgets its pin and key and does not reconnect | implemented, covered by the local simulation | `crates/hub/src/router.rs`, `tunnel/registry.rs`; `crates/gate/src/main.rs` |
| The machine revokes an account (`revoke-access`), also for a line queued while the tunnel was down | implemented, covered by the local simulation | `crates/gate/src/main.rs`; `crates/hub/src/tunnel/registry.rs` |
| The machine leaves the Hub (`machine-leave`, 1008 `machine_left`) | implemented, covered by the local simulation | `crates/gate/src/main.rs`; `crates/hub/src/tunnel/registry.rs` |
| The plugin's page: **Leave this Hub** | implemented, covered by tests | `packages/dsh-plugin/src/host/routes.ts`, `state-files.ts`; `packages/drc-gate/src/gate.ts` |

## Not Built

- Permission levels on an access, quotas and rate limits beyond the login limiter, end-to-end
  encryption of the relayed page, a signed Hub welcome, passkeys on an IP-literal origin: designed
  as not built ([the final plan](designs/gateway-final-2026-12-03.md), sections 0 and 11).
- The public deployment. [deploy/hub-service.md](../deploy/hub-service.md) is a recipe that has not
  been executed on a target host; the simulation ran nginx on one machine with a self-signed
  certificate.
- A check against the real DSH, OpenResty, or a gate's trust of the Hub's certificate: not run.
