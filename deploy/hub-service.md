# Hub service recipe (systemd + Caddy + PostgreSQL)

Status: **recipe only**. Nothing on this page has been installed, executed or measured on a target host.
Every command below is written to be copied by an operator; none was run as part of writing this page. The
owner's test server runs a build of this line (up to 0.1.11), installed and rolled back by scripts kept outside
this repository; this page is the design example, not that procedure.
Files of this recipe: [hub.service](hub.service) (systemd unit), [Caddyfile](Caddyfile) (TLS termination for
`https://` and `wss://` on a LAN name). The Hub code itself was not changed for this page; the limits quoted
are the ones in the code today, with their location.

What this recipe is: the gateway Hub (`dsh-remote-hub`: accounts with a second factor, cookie sessions, the
device allowlist, machine grants, the page tunnel and the embedded web app) run as a service behind TLS on a
LAN name. Browsers reach the Hub's web app and a machine's page there; each machine's gate dials the tunnel
outbound. TLS protects the transport only: the Hub terminates the page traffic and reads it in clear, which
the owner accepts for their own server. The product is described in
[the final plan](../docs/designs/gateway-final-2026-12-03.md); the wire contract between the Hub and a gate
is [page-tunnel-v0](../protocol/page-tunnel-v0.md).

## Shape

```
browsers --https://hub.lan.example--> Caddy (TLS, LAN name) <--wss://hub.lan.example/tunnel-- the gate of a machine
(the web app, /api/v0, a machine's page under /m/<machine-id>/)    |  http://127.0.0.1:50590     (the DSH plugin; outbound only)
                                                                  v
                                                  dsh-remote-hub (systemd, user dsh-hub)
                                                                  |  DRC_PG_URL (EnvironmentFile)
                                                                  v
                                                  PostgreSQL, database drc (the schema of crates/hub/migrations/)
```

The Hub port is bound to `127.0.0.1` only; nothing but Caddy reaches it. The Hub takes its listen address as
`--bind` (default `0.0.0.0:50590`; the environment name it reads itself is `DSH_HUB_BIND`,
`crates/hub/src/main.rs`). The unit passes `--bind ${DRC_BIND}` and sets no `DSH_HUB_BIND`, so the two
cannot disagree.

The origin browsers reach the Hub at cannot be guessed behind a proxy. It is passed as `--public-origin`
and is the scope of the session cookie, the Origin boundary, the CSP and the WebAuthn relying party; the
unit sets it to the `https://` name Caddy serves. Caddy passes the client address on in
`X-Forwarded-For`; the Hub's peer is Caddy's loopback address, so it takes the last hop of that header as
the client address (`crates/hub/src/client_address.rs`). The enter ticket, the proof and the machine cookie
are bound to that address, so without the header every request would look like `127.0.0.1`.

## Install recipe (Linux host, or a WSL distro with systemd enabled)

```sh
# recipe, not executed
# 0. WSL only: systemd must be up (one-time, in /etc/wsl.conf of that distro), then: wsl --shutdown
#    [boot]
#    systemd=true
#    Windows-side port proxies are out of scope: keep the Hub on a Linux host or use the WSL IP.

# 1. Build and install the binary (release profile, from the repository root). The binary embeds the web
#    app from apps/web/dist: build it first (pnpm build in apps/web); without it the Hub serves a
#    placeholder page and its start-up line (web_app=...) says so.
#    cargo build --release -p dsh-remote-hub
#    sudo install -o root -g root -m 0755 target/release/dsh-remote-hub /usr/local/bin/dsh-remote-hub

# 2. Service account and state directory (the Hub writes its log and its secrets key here; data lives in PostgreSQL)
#    sudo useradd --system --home-dir /var/lib/dsh-remote-hub --shell /usr/sbin/nologin dsh-hub
#    sudo install -d -o dsh-hub -g dsh-hub -m 0750 /var/lib/dsh-remote-hub

# 3. Environment file: the PostgreSQL URL and the secrets key file path, mode 0600, owner root. Generate the
#    password locally and
#    pass it to psql through stdin or a file, never on a command line.
#    sudo install -d -o root -g root -m 0750 /etc/dsh-remote-hub
#    sudo sh -c 'umask 077; cat > /etc/dsh-remote-hub/env' <<'EOF'
#    DRC_PG_URL=postgres://drc:<password>@127.0.0.1:5433/drc
#    DRC_SECRETS_KEY_FILE=/var/lib/dsh-remote-hub/secrets.key
#    DRC_PG_RETENTION_DAYS=30
#    DRC_AUDIT_RETENTION_DAYS=365
#    EOF
#    (no trailing spaces, no quotes: systemd reads KEY=VALUE lines verbatim; the first retention is how many
#    days an ended session row is kept before it is pruned, the second how many days an audit record is kept,
#    0 keeping them all)
#    The key file names where the Hub keeps the key it seals each account's authenticator (TOTP) secret under:
#    the database and its dumps then hold nothing that computes a code. The Hub creates it with 32 random bytes,
#    readable by the dsh-hub user only (mode 0600), when it does not exist, never rewrites an existing one, and
#    refuses to start with PostgreSQL and no key file named. Back it up with the dumps (see Backups).
#    The start-up log line ends "sealed_rows=N unopenable=M": M above 0 means the key file is not the one these
#    secrets were sealed with (replaced, or the database restored from another Hub); those accounts cannot sign
#    in with a code until an administrator resets the factor (step 8: account totp <name> --clear).

# 4. Database role and database (as the PostgreSQL superuser, peer auth; Ubuntu's PostgreSQL listens on 5433)
#    sudo -u postgres psql -p 5433 -c "CREATE ROLE drc LOGIN PASSWORD '<password>'"
#    sudo -u postgres psql -p 5433 -c "CREATE DATABASE drc OWNER drc"
#    The Hub applies crates/hub/migrations itself at start-up (sqlx::migrate!); never edit an applied migration.

# 5. Unit and start (the unit names hub.lan.example as the Hub's public origin: the same name as the Caddyfile)
#    sudo install -o root -g root -m 0644 deploy/hub.service /etc/systemd/system/dsh-remote-hub.service
#    sudo sed -i 's/hub.lan.example/<lan-name>/' /etc/systemd/system/dsh-remote-hub.service
#    sudo systemctl daemon-reload
#    sudo systemctl enable --now dsh-remote-hub
#    systemctl status dsh-remote-hub        # active (running); journalctl -u dsh-remote-hub -n 50
#    Expected lines: postgres enabled target=127.0.0.1:5433/drc, session retention enabled retention_days=30,
#    page tunnel routing=/m/<machine-id>/ heartbeat_ms=15000 max_streams=256, passkeys enabled rp_id=<lan-name>,
#    hub listening addr=127.0.0.1:50590 public_origin=https://<lan-name> tunnel=/tunnel ... admission=closed

# 6. Caddy with the LAN name (DNS or the clients' hosts file -> this machine's LAN address)
#    sudo apt install caddy                          # or the upstream repository, see caddyserver.com/docs/install
#    sudo install -o root -g root -m 0644 deploy/Caddyfile /etc/caddy/Caddyfile
#    sudo sed -i 's/hub.lan.example/<lan-name>/' /etc/caddy/Caddyfile
#    sudo systemctl reload caddy
#    On every browser, once: caddy trust   (or import Caddy's root certificate from /var/lib/caddy/.local/share/caddy/pki)

# 7. Verify (from a browser on a client that trusts Caddy's CA)
#    curl https://<lan-name>/healthz            # {"ok":true,"peers":{...},"postgres":{...}}
#    https://<lan-name>/                        # the Hub's web app
#    A signed-in account with a second factor issues an add-machine link there; the DSH plugin of a machine
#    takes the link and dials wss://<lan-name>/tunnel, and the machine's page opens under /m/<machine-id>/.

# 8. The first account is created on the Hub host (the web has no public registration); run these with
#    DRC_PG_URL and DRC_SECRETS_KEY_FILE set as in the environment file, as the dsh-hub user, so that the
#    key file the command creates is one the service can read:
#    dsh-remote-hub account add <name>          # prints a one-time invitation URL (15 minutes): with it the
#                                               # browser registers a passkey; on an IP origin it says passkeys
#                                               # are off and the link is a password one, at which the person
#                                               # sets the password ("passkeys": false, "invitation": {
#                                               # "method": "password" } in its JSON; the optional word
#                                               # after the name, passkey or password, chooses)
#    dsh-remote-hub account password <name>     # the password fallback: prompted twice, not echoed; the
#                                               # account's first password login enrolls its TOTP
#    dsh-remote-hub account totp <name>        # the account's two-step state as JSON, never its secret;
#    dsh-remote-hub account totp <name> --clear  # --clear forgets the secret and turns two-step sign-in off
```

Rolling upgrade: `install` the new binary over the old one (step 1), then `sudo systemctl restart
dsh-remote-hub`. A restart drops every tunnel (each gate reconnects on its own) and ends every machine
cookie (a browser enters a machine again), because both live in the Hub's memory; accounts, sessions, the
allowlist, grants and tickets live in PostgreSQL and survive. The Hub applies new migrations before it
listens. `Restart=on-failure` restarts a crashed Hub after 3 s; the unit stops gracefully on `SIGTERM`
(in-flight frames finish, sockets close within 2 s).

## Backup and restore (PostgreSQL schema `drc`)

What the schema holds (`crates/hub/migrations/`): `accounts` (password hashes, the sealed authenticator secrets, the
administrator flag and the credential epoch), `account_sessions` (hashes of session tokens; `revoked_at` is set by
logout or by `dsh-remote-hub account revoke-session`), `passkeys` (public keys) and `account_invitations` (hashes;
each used once within its `expires_at`), `device_keys` and `device_allowlist` (the admitted keys, one live row per
device id; `revoked_at`), `machine_join_tickets` (hashes; `used_at_ms`, `expires_at_ms`), `machine_grants` (an account's access to a
machine with `expires_at_ms`; a revoked row stays as history) and `devices` (identity rows, last seen). The schema
is the baseline `crates/hub/migrations/0001_init.sql` and `0002` after it, and holds nothing else. `_sqlx_migrations` must travel
with the dump.

```sh
# recipe, not executed -- a dump per day, kept 14 days, owned by root
# sudo -u dsh-hub pg_dump -Fc -d drc -h 127.0.0.1 -p 5433 -f /var/lib/dsh-remote-hub/drc-$(date +%Y%m%d).pgdump
#   (the password comes from ~/.pgpass of that user, mode 0600; or run pg_dump as postgres with peer auth)
# /etc/cron.d/dsh-remote-hub-backup:
#   30 3 * * *  postgres  pg_dump -Fc -p 5433 -d drc -f /var/backups/dsh-remote-hub/drc-$(date +\%Y\%m\%d).pgdump
#   find /var/backups/dsh-remote-hub -name 'drc-*.pgdump' -mtime +14 -delete

# restore, in isolation (never over the live database):
# createdb -p 5433 -O drc drc_restore
# pg_restore -p 5433 -d drc_restore --role drc /var/backups/dsh-remote-hub/drc-YYYYMMDD.pgdump
# then, with the restored Hub NOT started, re-apply what the dump cannot know (below) before switching DRC_PG_URL
```

Restore rule: **a dump is a snapshot that cannot know revocations or uses that happened after it was
taken.** Restoring an older dump over the live schema silently un-revokes every machine grant, allowlist
row and device revoked since, brings back ended sessions, and makes used one-time tickets and invitations
look unused. So:

1. Restore into a *separate* database (`drc_restore`) and keep the Hub pointed at the live one meanwhile.
2. Build the list newer than the dump from the live tables: the `revoked_at` values of `machine_grants`,
   `device_allowlist` and `account_sessions`, the used marks of `account_invitations` and
   `machine_join_tickets`, and the accounts deleted since (a deletion removes the account's rows and the
   machines only it reached; the dump brings them back). If the live database is the thing that was lost, treat every grant and device
   as unknown: restore in isolation and have the accounts grant access again.
3. Re-apply them on the restored database before the switch: copy those values from the live tables.
4. Sessions that the live database no longer holds: end them in the restored one too, or accept that every
   browser signs in again. Used tickets and invitations still expire on their own (15 minutes).
5. Switch `DRC_PG_URL` to the restored database (or rename it), keep `DRC_SECRETS_KEY_FILE` on the key the
   dump's authenticator secrets were sealed with, restart the Hub, check `/healthz` and the `postgres enabled`
   log line.

The secrets key (`/var/lib/dsh-remote-hub/secrets.key`) is not in a dump. Copy it with the dumps, under the
same care: without it the Hub opens no authenticator secret of the restored database and every account
enrols its authenticator again; with it and a dump, codes can be computed, so the two together are as
sensitive as the password hashes.

Not backed up: the Hub's in-memory state (connected machines, machine cookies), the DSH instances
themselves, and anything outside the `drc` schema.

## Resource budget as set in the Hub code today

Values are the constants and library options in the code at the paths given; they are budgets, not
measurements. Idle RSS, per-connection increment and peak use have not been measured on any host.

| item | value today | where |
| --- | --- | --- |
| Largest WebSocket message or frame on a gate's tunnel | `2 x maxDataBytes + 1024` bytes (2 MiB + 1 KiB); above it the socket is a protocol error and closes. A data frame over a stream's limit closes that stream with `limit` instead | `crates/hub/src/router.rs` (`tunnel_ws`), `crates/hub/src/tunnel/mod.rs` (`socket_message_limit`) |
| Per-connection read buffer / initial write buffer on that socket | 8 KiB / 8 KiB | `crates/hub/src/router.rs` (`tunnel_ws`) |
| Per-connection maximum write buffer (tungstenite) | 2 x the message limit | `crates/hub/src/router.rs` (`tunnel_ws`) |
| Per-connection outbound queue | at most 256 frames **or** 16 MiB of queued frames, whichever comes first; a frame beyond either drops the connection from the Hub's table and closes its socket with 1008 `dropped by hub` | `crates/hub/src/hub.rs` (`OUTBOUND_QUEUE`, `OUTBOUND_QUEUE_BYTES`), `crates/hub/src/tunnel/socket.rs` |
| Page tunnel, announced in `tunnel-ready` | at most 256 streams per machine (`maxStreams`), header JSON at most 64 KiB (`maxHeaderBytes`), one `data` frame at most 1 MiB (`maxDataBytes`); over a limit: `close` `limit` | `crates/page-tunnel/src/lib.rs` (the `DEFAULT_` constants), `crates/hub/src/tunnel/registry.rs` (`open_stream`), `crates/hub/src/tunnel/relay.rs` |
| Stream credit | 1 MiB at the start of each stream; the receiver grants more once half is consumed | `crates/page-tunnel/src/lib.rs` (`DEFAULT_INITIAL_CREDIT`), [page-tunnel-v0](../protocol/page-tunnel-v0.md) |
| Heartbeat of a tunnel | a binary ping every 15 s; no pong within two heartbeats closes the tunnel (1008 `heartbeat timeout`) | `crates/page-tunnel/src/lib.rs` (`DEFAULT_HEARTBEAT_MS`), `crates/hub/src/tunnel/socket.rs` (`CLOSE_HEARTBEAT`) |
| Close handshake timeout | 2 s | `crates/hub/src/conn.rs` (`CLOSE_TIMEOUT`) |
| PostgreSQL pool | at most 8 connections, 5 s acquire timeout | `crates/hub/src/store.rs` (`PgPoolOptions`) |
| Session retention | expired or revoked `account_sessions` rows pruned every 10 minutes once `DRC_PG_RETENTION_DAYS` (default 30) have passed | `crates/hub/src/main.rs` (`sweep_sessions`) |
| Audit retention | `audit_events` rows pruned by the same sweep once `DRC_AUDIT_RETENTION_DAYS` (default 365; 0 keeps them) have passed; expired accesses recorded every minute | `crates/hub/src/main.rs` (`sweep_sessions`, `record_expired_accesses`), `audit.rs` |
| Process ceilings of the unit (recipe, not measured) | `MemoryMax=512M`, `LimitNOFILE=16384` | [hub.service](hub.service) |

Not bounded by a constant in the code today (stated, not hidden): the number of machines connected at once
(one tunnel per machine), the number of accounts, the number of browser requests relayed at once, and the
bytes of one relayed request body (bounded only by the stream credit as it flows). They need a load test on
the target host before any of them is quoted as a guarantee.

## The public IP deployment: the address and the certificate

The final plan's production shape ([section 1](../docs/designs/gateway-final-2026-12-03.md)) is one public
IP with nginx and a Let's Encrypt certificate for that IP, the Hub on a port of its own, 8443 (owner decision of
2026-12-06, the next section), not the LAN name above. Two of its
properties need operating (R11 of
[the 2026-12-04 flow review](../docs/designs/gateway-flow-2026-12-04/2026-12-04-gateway-flow-findings.md)).
Nothing in this section was run.

- **The address is the Hub's identity.** Every plugin pins the tunnel URL it joined (`wss://<IP>:8443/tunnel`,
  trust on first use; a signed welcome is not built), and the public origin `https://<IP>:8443` scopes the session
  cookie, the Origin check and the CSP. If the IP or the port changes, every machine stops in `hub-changed` and must Leave and join
  again with a new link, which is done on the machine itself; every browser signs in again at the new origin; and
  the Hub refuses every state-changing request from the new origin, sign-in included, until `--public-origin`
  names it. Keep the address static, and treat
  a change as a planned re-join of every machine.
- **The certificate is short-lived.** Let's Encrypt issues certificates for IP addresses on its short-lived
  profile only, valid for days rather than months (check against the certificate the owner runs today). Renewal
  must be automatic, the ACME client's timer with a deploy hook that reloads nginx, and it must be watched: a
  lapse makes every browser refuse the Hub and every gate's dial fail, all at once. A daily check that fails two
  days before the end:

  ```sh
  # recipe, not executed: exit 1 when the certificate the Hub's port serves ends within 48 hours
  openssl s_client -connect <IP>:8443 </dev/null 2>/dev/null | openssl x509 -noout -enddate -checkend 172800
  ```

  Alert on its exit status, from a host other than the Hub's when possible, so that the Hub's host being down
  is noticed too.

## Sharing the IP with another site: the Hub on its own port

Status: **owner decision of 2026-12-06** (proposed and accepted the same day). Nothing in this section was run on
the target host. The same nginx shape, TLS on port 8443 in front of the Hub, ran in
[the local simulation of 2026-12-03](../docs/implement/gateway-local-sim-2026-12-03.md) on `https://localhost:8443`.

The situation: the owner has no domain name, only the public IP with a Let's Encrypt certificate on 443, and
`https://<IP>/` may be another application, so a visitor should not land on the Hub's sign-in page. The
decision: the Hub is an origin of its own, `https://<IP>:8443`, behind the same nginx with the same
certificate. The site on 443 keeps its root and only sends `/drc` on to the Hub.

- **HTTPS stays.** A certificate names the IP, not a port: the certificate that serves 443 serves 8443 unchanged.
  The second server block reads the same files, the renewal's deploy hook reloads nginx and with it both blocks, and
  the certificate is validated as it is today. Run the daily check above against both ports, `<IP>:8443` as
  written and `<IP>:443` for the other site.
- **No code change.** Start the Hub with `--public-origin https://<IP>:8443`. The Hub accepts a port in its origin
  (`PublicOrigin::parse` in `crates/hub/src/router.rs`), and the Origin check, the CSP and the cookie follow it. The
  add-machine link carries the port, and the plugin dials `wss://<IP>:8443/tunnel`
  (`packages/drc-gate/src/join.ts` keeps the port of the link).
- **Isolation from the other site.** A port is another origin for the browser. A script of the site on 443 cannot
  read the Hub's answers. Its requests fail the Hub's Origin check, because `https://<IP>` is not `https://<IP>:8443`,
  and they lack the `x-drc: 1` header that every state-changing route requires. Under a sub-path `/drc` the Hub would
  share one origin with that site, and any script there could call the Hub's API as the signed-in account and read
  the answers.
- **What a port does not isolate: cookies.** Browsers send cookies by host, not by port, and `SameSite` treats the
  two as one site. So every request to the site on 443 carries the Hub's `__Host-drc_session` cookie too, and that
  site could set a cookie of the same name. `HttpOnly` hides the cookie from that site's scripts, not from its
  server. (A machine's cookie, `drc_machine_session`, is limited to the path `/m/<machine-id>/`, so it goes to that
  site only for a request under that path.) Accept this only when the other site is the owner's own, and keep `Cookie` headers out of its logs. Only a
  host name of its own would remove this, and the owner has none.
- **Costs.**
  - The firewall of the server and the cloud provider's security group must let inbound TCP 8443 in.
  - A network that lets out only 80 and 443 (some offices and hotels) reaches neither the Hub's page nor, for a
    machine on that network, its tunnel.
  - The address with its port is the Hub's identity. Every plugin pins `wss://<IP>:8443/tunnel`, and every session
    belongs to that origin. Moving the Hub to another port later is the same as changing the IP: every machine joins
    again. Choose the port before the first machine joins.
- **The sub-path is not supported.** Serving the Hub under `/drc` would need the Hub's routes, the web app's paths,
  the machine pages under `/m/<machine-id>/` and the add-machine link to learn a base path. None of it is built or
  tested.

```nginx
# recipe, not executed: the Hub on port 8443 beside the site on 443, one certificate for the IP.
# The map goes in the http block once (skip it if the site's configuration has the same one).
map $http_upgrade $connection_upgrade {
    default upgrade;
    ''      close;
}

server {
    listen 8443 ssl;
    http2 on;
    server_name <IP>;

    # The same certificate files as the site on 443, so one renewal and one reload cover both.
    ssl_certificate     <the fullchain file the site on 443 uses>;
    ssl_certificate_key <the key file the site on 443 uses>;
    ssl_protocols       TLSv1.2 TLSv1.3;
    client_max_body_size 300m;

    location / {
        proxy_pass http://127.0.0.1:50590;
        proxy_http_version 1.1;
        proxy_set_header Host              $http_host;
        proxy_set_header X-Forwarded-Proto https;
        # The browser's address; whatever the client sent in these headers is replaced.
        proxy_set_header X-Real-IP         $remote_addr;
        proxy_set_header X-Forwarded-For   $remote_addr;
        proxy_set_header Upgrade           $http_upgrade;
        proxy_set_header Connection        $connection_upgrade;
        proxy_buffering         off;
        proxy_request_buffering off;
        proxy_read_timeout      3600s;
        proxy_send_timeout      3600s;
    }
}

# Inside the existing server block of the site on 443: /drc and anything under it go to the Hub.
# A regular expression location wins over that site's "location /".
#     location ~ ^/drc(/.*)?$ { return 302 https://<IP>:8443$1; }
```

Then in the unit, `--public-origin https://<IP>:8443`, and check from outside:
`curl https://<IP>:8443/healthz`, then `https://<IP>/drc` in a browser, which should land on the Hub's sign-in page
at `https://<IP>:8443/`.

## Limits of this recipe

- The Hub reads the relayed page traffic in clear; TLS ends at Caddy. Anyone who reaches the LAN name
  reaches the sign-in page, and only an account with a second factor and an access to a machine gets
  further. Do not expose the name beyond the LAN unless that is accepted.
- Passkeys need a host name as the relying party id. With the LAN name and Caddy's internal CA they are
  enabled (`passkeys enabled rp_id=<lan-name>` in the journal) and every browser must trust that CA. On a
  bare IP the Hub starts with passkeys disabled and answers 503 on the passkey routes; the second factor
  is then TOTP, and an invitation is a password link: the person sets the password at it and sets up
  the authenticator at the first sign-in (a link for a passkey is refused there).
- One Hub instance: connected machines and machine cookies live in the Hub's memory, so two units behind
  one name would not share them.
- The PostgreSQL dump holds account credentials (password hashes, TOTP secrets) and the hashes of live
  sessions and unused one-time tickets: protect the backups like the database.
- The Caddy access log and the Hub's journal are the only logs. The access log records each request line
  with its query string and no body: the enter ticket travels in a query once and is spent by the request
  that carries it. The Hub is written never to log a password, a session token, the join ticket or the
  PostgreSQL URL.
