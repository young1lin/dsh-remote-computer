# Gateway flow, final plan for the first deployment (2026-12-03)

Status: the final plan for the first deployment, with the owner's decisions of the evening of
2026-12-03 (section 0). It supersedes the review snapshot
[gateway-flow-2026-12-03.md](gateway-flow-2026-12-03.md) (state at 20:50) where they differ. The
wire rules live in [page-tunnel-v0.md](../../protocol/page-tunnel-v0.md). Section 11 lists what
is not built.

## 0. Owner decisions

- The deployment is one public IP with no domain name. The Hub has a port of its own, 8443, because the IP's
  443 may serve another site (changed on 2026-12-06 from port 443; section 1).
- The first release forwards DSH and nothing more. Access is per account and per machine: an account
  has access or it does not. The first release has no permission levels. DSH's own rules decide what
  the page may do, and the relay forwards what the page asks.
- Every lifetime follows the owner's settings: the "Keep me signed in" checkbox sets the Hub
  session, and the expiry the account chooses at confirmation sets each machine's access (section 8).
- The second factor is TOTP. Each account enrolls its own TOTP at its first login (section 4).
- The first release includes mutual revocation: the Hub can revoke a machine's access, and a machine
  can revoke an account's access (section 8).

## 1. Deployment

- One public origin: `https://<public IP>:8443`, with the Let's Encrypt certificate for the IP that
  the owner already runs on 443 (a certificate names the IP, not a port).
- Nginx only terminates TLS and forwards 8443 to the Hub on `127.0.0.1:50590`. It sets the
  forwarding headers in section 6 and has no routing logic. The site on 443 keeps its root; its
  `/drc` answers 302 to `https://<public IP>:8443/`.
- No domain name, no ICP filing, no port beyond 8443.
- Owner decision of 2026-12-06, replacing port 443. Reason: the IP's 443 may serve another
  application, and a visitor should not land on the Hub's sign-in page. Benefit: the Hub is an
  origin of its own, so that site's scripts can neither read the Hub nor pass its Origin check (a
  sub-path would share one origin with it), with no code change. Cost: cookies go by host, not port,
  so that site's server receives the Hub's cookies; 8443 must be open in the firewall, and a network
  that lets out only 443 reaches neither the page nor the tunnel; the port is part of the address
  every machine pins. The recipe is in [the Hub service recipe](../../deploy/hub-service.md).
- Hub (server): accounts, second factor, Rooms, access, the tunnel and the relay.
- DSH and the plugin (home machine): an outbound WSS to `/tunnel`. Nothing listens on the internet.
- Browsers (anywhere): they talk only to the Hub.

## 2. Routing

- The Hub's own paths stay at the root: `/`, `/api/v0/*`, `/healthz`, `/tunnel`.
- A machine's official DSH page lives under `/m/<machine-id>/`. The Hub strips
  `/m/<machine-id>` and relays the rest (path and query) to DSH.
- `GET /m/<machine-id>` without the trailing slash answers 308 to `/m/<machine-id>/`. The page's
  relative URLs need the slash.
- Why the official page works unchanged: the DSH web client asks for relative URLs. The RPC route
  is built without a leading slash (`packages/client/connection/src/client/rpc.ts`), the stream
  socket resolves against the document base (`packages/api/gateway/src/client/stream-client.ts`),
  and the web app is built with `base: './'` (`apps/web/vite.config.ts`). Section 10 says how to
  prove it on a live run.
- Only routing and a few headers change. The page body is never rewritten.
- Headers: DSH's `set-cookie` is still dropped. A `Location` header that starts with `/` gets the
  `/m/<machine-id>` prefix. A grep of the DSH sources found no such header, but the rule stays
  until a test shows it is never needed.

## 3. Enter and the machine cookie

- `GET /api/v0/machines/<id>/enter` runs on the Hub's own origin. It checks the Hub session, the
  second factor, a fresh proof, the account's access to the machine and its expiry, and that the
  machine is online. It answers 303 to `https://<public IP>:8443/m/<id>/?ticket=<t>`.
- The ticket lasts 60 seconds, is single use, and is bound to the machine, the Hub session and the
  client address.
- The Hub redeems the ticket itself on `GET /m/<id>/?ticket=<t>`. It does not hand the request to
  DSH, because the relay drops DSH's `set-cookie`. The Hub sets `drc_machine_session` with
  `Path=/m/<id>/`, `HttpOnly`, `SameSite=Lax` and `Secure`, then answers 303 to `/m/<id>/`. Its
  lifetime is in section 8.
- Each machine's cookie has its own path, so two machines can be open in two tabs at once.
- Every relayed request re-checks the Hub session, the second factor, the access and its expiry,
  that the machine has not revoked the account, that the machine is online, and the client address.

## 4. Second factor and first login

- TOTP only. Passkeys need a domain name as the origin: browsers refuse an IP literal as the relying
  party id, and the Hub starts with passkeys disabled and answers 503 on the passkey routes
  (`crates/hub/src/main.rs`). Passkeys return if a domain is ever used.
- The account is created on the Hub host (the existing account path) with its password. Its first
  login is password only. Until TOTP is enrolled and one code is verified, the Hub accepts only
  `whoami`, `logout`, `login`, the TOTP routes and the passkey sign-in (the exempt list in the
  `crates/hub/src/router.rs` module doc). Everything else answers 403 `second_factor_required`,
  including the machine enter, the ticket and the relay. Then the account works normally.
- Accepted consequence: whoever logs in first after an account is created enrolls its TOTP. Log in
  right after creating the account.

## 5. Join and access

- A signed-in account with a second factor issues a join ticket: 15 minutes, single use. The ticket
  binds the account and its Room. There is no level.
- The plugin takes the ticket. The machine is registered on the allowlist; the account has no
  access yet.
- The account confirms with the 6-digit matching code within 15 minutes. The access is created
  then, with the expiry the account chooses: 7, 30, 90 (default), 365 days or never.
- Reject removes the machine. Leave (`machine-leave`) removes all access and the registration.
- The plugin pins the Hub's tunnel URL (trust on first use). A different Hub needs a new link.
  Before the first dial the plugin page names the Hub's origin and waits for the person to confirm
  it; a link for another Hub than the configured `hubUrl` is refused (Q6 of the 2026-12-04 flow
  review).
- The join request takes no level. The web page stops sending one, and the Hub ignores the field
  if an older client sends it. The `level` column of `machine_grants` stays in place, unused,
  with its default (migration `0014_level_columns_unused.sql` changes nothing destructively);
  nothing reads it.
- The contract is [page-tunnel-v0.md](../../protocol/page-tunnel-v0.md), section "Connection".

## 6. Nginx forwarding

The Hub must see each client's real address, because the ticket and proof checks bind to it.
Behind Nginx the socket peer is always `127.0.0.1`, so Nginx passes the address on:

- `proxy_pass http://127.0.0.1:50590;`
- `proxy_http_version 1.1;` with `Upgrade` and `Connection` headers, for WebSockets.
- `proxy_set_header Host $http_host;` (keeps the port).
- `proxy_set_header X-Forwarded-Proto https;`
- `proxy_set_header X-Real-IP $remote_addr;` and `proxy_set_header X-Forwarded-For $remote_addr;`.
  Both overwrite whatever the client sent. Do not use `$proxy_add_x_forwarded_for`, which appends.
- `client_max_body_size` at least the Hub's JSON body limit. DSH's `/api` transport allows up to
  300 MiB (`packages/client/connection/lib/types/types.d.ts`).
- Long `proxy_read_timeout` and `proxy_send_timeout`. The heartbeat is 15 seconds, but a stream can
  be idle for longer.
- `proxy_buffering off`, so streamed answers reach the browser as they are produced.

## 7. Client address in the Hub

- Before this change the Hub read only the socket peer; no forwarded-header handling existed in
  `crates/hub/src`.
- Change, built in `crates/hub/src/client_address.rs`: when the socket peer is `127.0.0.1` or `::1`,
  the client address is `X-Real-IP` (falling back to the last hop of `X-Forwarded-For`); otherwise
  it is the socket peer, and a header a direct client sends is ignored. One helper serves enter,
  redeem, the login limiter, `whoami`, the proofs and the relay.
- Without this, every request looks like `127.0.0.1` and the IP checks protect nothing.

## 8. Expiry and mutual revocation

### Expiry

The owner chooses each expiry. The Hub enforces the value chosen.

| Item | Chosen by | Options | Note |
| --- | --- | --- | --- |
| Access to a machine | the account, at confirmation | 7, 30, 90 (default), 365 days, never | exists today |
| Hub session | the account, with the "Keep me signed in" checkbox at login | unchecked: 12 hours; checked: 30 days (`SESSION_HOURS`, `SESSION_KEEP_DAYS` in `crates/hub/src/sessions.rs`) | no idle timeout in the first release; the checkbox is the only setting |
| `drc_machine_session` | the Hub session it names, and a fixed cap | the shorter of the session's remaining life and 12 hours (`DEFAULT_MACHINE_COOKIE_TTL` in `crates/hub/src/tunnel/enter.rs`) | changed 2026-12-04, see below; the Hub session ending ends it at once, and the Hub checks the end itself on every request |
| Proof remembered for 10 minutes | the account, at proof | 10 minutes or single use | 10 minutes is shorter than any session, so no extra cap is needed |
| Enter ticket | fixed | 60 seconds, single use | |
| Join ticket and matching code | fixed | 15 minutes | |
| Device keys | not expiring | removed by leave or revoke | |

The machine cookie, changed on 2026-12-04 (Q3 of
[the flow review](gateway-flow-2026-12-04/2026-12-04-gateway-flow-findings.md), accepted by the
owner with the hardening authorization). Until then it followed the Hub session, up to 30 days with
the checkbox.

- Reason: the machine cookie opens the page without the Hub cookie and without a proof. The relay
  re-checks the session behind it, not the person holding it, so its life bounds how long a stolen
  page cookie works.
- Benefit: a machine page is entered from the Hub, with a fresh proof, at least twice a day, whatever
  the checkbox.
- Cost: with a 30-day session the user enters again after 12 hours. A page open past the cap gets
  401 `unauthenticated` on its next request. A WebSocket opened before the cap keeps running until it
  closes, as with the expiry of an access.

### Mutual revocation

The Hub and the machine can each revoke the other's credentials.

Hub to machine:
- Revoking an account's access needs a fresh proof, like revoking a device (the 20:37 rule). The
  Hub marks the access revoked (the row stays as a tombstone, so the page answers 403
  `access_revoked` and never `forbidden`, and nothing renews it; the account can be granted access
  again), closes that account's streams to the machine, and sends the gate
  `{"t":"access-revoked","account":"<id>","name":"<display name>"}`. The machine's page shows it.
- Told once: the side that applies a revocation tells the gate. A revocation applied inside the
  Hub process sends the frame from there; one that reaches the Hub through the database
  notification (another Hub process) is told by the listener, which knows the applying side.
- Revoking the machine itself needs a fresh proof too, and is allowed to the account whose ticket
  registered the machine and to any account that holds an access to it. The Hub removes the
  machine's device key from the allowlist, deletes every access to it, and closes the tunnel with
  1008 `machine_revoked`. The plugin treats this as terminal: it deletes its Hub pin and device
  key, and it does not reconnect. After it (and after a leave) the machine's cookie names nothing,
  so its page answers 401 `unauthenticated`. The allowlist row's `added_by` names the account whose
  ticket registered the machine: that is how the Hub tells the registrar. (The simulation found the
  row marked `join` and an account whose access had just been revoked unable to revoke the machine.)
- A request that was on its way when the Hub applied a revocation answers 403 `access_revoked`, not
  a 502 (the simulation saw 502 `machine_aborted` on a page requested in the millisecond of the
  gate's `revoke-access`). Machine sessions live in the Hub's memory: a Hub restart ends every
  machine cookie (401), and the browser enters the machine again.
- Expiry needs no message. The Hub refuses at the next request.

Machine to Hub:
- `{"t":"revoke-access","account":"<id>"}` removes that account's access the same way. The Hub
  answers `access-revoked` once the access is gone.
- `{"t":"machine-leave"}` (existing) removes all access and the registration.
- The Rust gate binary (`crates/gate`) sends both from its control channel on stdin, one command
  per line (`revoke-access <account id>`, `leave`); a line asked while the tunnel is down goes out
  first at the next tunnel-ready. It exits 3 after `machine_revoked` and 4 after `machine_left`,
  having removed its device key and Hub pin. The exit is immediate: the stdin reader of the control
  channel is a blocking thread, and the simulation saw a gate whose stdin was a pipe log its exit
  and then stay. Before `tunnel-ready` the gate skips a bounded number of texts that are not of the
  connection phase (the Hub of 2026-12-03 wrote its room roster there; it sends none since
  2026-12-04, and `welcome` carries the connection id only).

Effects and limits:
- A revoked account's next relayed request gets 403 `access_revoked`, and its enter tickets stop
  working.
- A revocation takes effect when the Hub applies it. A machine that cannot reach the Hub cannot
  revoke until it reconnects, and the access keeps working until then.
- Revocation stops new requests. It does not erase what a page already showed.
- Required before release, done on 2026-12-04: the TypeScript gate (`packages/drc-gate`) implements
  the new frames and the terminal handling of `machine_revoked` (the plugin shows the state
  `revoked` and the `access-revoked` notices). The plugin page has no per-account revocation: no
  frame lists the accounts that hold an access.

## 9. Security stance

- The first release is a forwarding gateway for the owner's machines. The reason: DSH already has its
  owner rules, and the relay adds the Hub's account check and nothing more.
- The cost, stated as AGENTS.md requires for product-boundary changes: an account with access to a
  machine can do everything the DSH owner can do on that machine. The first release does not separate
  read, operate, approve and admin, so remote requests map to the owner. The owner accepts this for
  the first release. The separation returns with DSH-side rules (section 11).
- A relayed page has the owner's full power while the machine cookie and the Hub session live.
- The Hub reads page traffic in clear. This is accepted for the owner's own server.
- The Hub and every machine page share one origin. The Hub accepts state-changing requests it
  answers itself only from its own origin (`origin_allowed`, `crates/hub/src/router.rs`), and since
  2026-12-04 the relay refuses a foreign `Origin` on a state-changing request to a machine.
- One origin is one trust domain (Q2 of
  [the flow review](gateway-flow-2026-12-04/2026-12-04-gateway-flow-findings.md), decided on
  2026-12-04: keep one origin for the first release and state it). A script in any machine page
  acts with the account: it reaches the Hub's API and every machine the same browser opened while
  that machine's cookie lives, at most 12 hours. The bounds are the single-use proof before a
  factor changes or an invitation, the proof before an Open (a remembered one, ten minutes, can be
  used by such a script), the 12-hour machine cookie, the relay's Origin check and the
  matching code bound to the joining device's key. A separate origin per machine returns with a
  domain name ([ARCHITECTURE.md](../ARCHITECTURE.md), section 2).
- The Hub is an authority over the machines, not only a reader of their traffic (R8 of the flow
  review): every request a gate makes carries the owner's private header and the gate executes
  every `open` the Hub sends, so a compromised Hub is owner access to every joined machine.
  Machine-side authorization that the Hub cannot mint is a later line of work (section 11).
- A plugin running in the same DSH process is inside the trust boundary.

## 10. Local verification

The local rig copies production: OpenResty in WSL with a self-signed certificate for `localhost`,
forwarding to the Hub on loopback, with the gate and a DSH (fake or real) on loopback. Passkeys work
locally, because `localhost` is a valid relying party id, but they do not work on the IP
deployment, so the local run is no proof of passkey behaviour in production.

The run must check, with recorded output: the TLS path; the raw page bytes against a direct DSH
request; relative requests with the prefix stripped; cookie paths; redirects; WebSockets; two
machines at once; path tricks that try to reach the Hub's API; the Origin check; client-address
binding behind Nginx; the first TOTP enrollment at first login; access expiry; revocation in both
directions; a body larger than 1 MB; streamed answers; idle WebSockets. Results go to
[gateway-local-sim-2026-12-03.md](../implement/gateway-local-sim-2026-12-03.md), written by the run.

The run of the night of 2026-12-03 differs from this rig in four ways, recorded there: nginx
1.28.3 stood in for OpenResty (installing it needs `sudo`), a fake DSH stood in for the real one
(the Windows runtime of DSH has no Linux native binding), the Hub ran on `127.0.0.1:50597`
with a scratch database, because the owner's own Hub holds port 50590 and the `drc` database,
and the gates dialled the Hub on loopback `ws://` (the Rust gate has no TLS client, so the
certificate trust of the gate and the signed welcome are not exercised by the run).

## 11. Not built

- Permission levels (read, operate, approve, admin) and the DSH-side rules for them.
- Quotas and rate limits.
- End-to-end encryption of relayed pages.
- A signed Hub welcome. Until then the plugin pins the tunnel URL on trust on first use.
- Machine-side authorization: the gate checking a credential the Hub cannot mint, so that a
  compromised Hub is not owner access to every machine (R8 of the 2026-12-04 flow review).
- Passkeys on an IP origin. They need a domain name.

## 12. Still open

- Nothing is open. The lifetimes in section 8 follow the owner's own settings: the "Keep me signed
  in" checkbox for the Hub session, and the expiry chosen at confirmation for each machine's access.
