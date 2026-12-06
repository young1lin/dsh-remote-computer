# Gateway local simulation, night of 2026-12-03

This is the record of the production simulation the owner asked for with the gateway design of
2026-12-03 (evening decisions): the Hub and the Rust gate changed to that design, then run as they
would run in production, on one machine, behind a reverse proxy with TLS, without a domain name.
The rule of the record: a check counts as passed only when its output was written to a file, and
every failure is listed with its output, whether it was a product fault, a rig fault, or both.

Design: [gateway-final-2026-12-03.md](../designs/gateway-final-2026-12-03.md) (section 6 names the
rig, section 10 the checks). Protocol: [page-tunnel-v0.md](../../protocol/page-tunnel-v0.md).

Everything of the rig lives outside the tracked documents, under `.local/sim-2026-12-03/` (Windows
path `C:\Users\<windows-user>\dev\dsh-remote-computer\.local\sim-2026-12-03`, WSL path
`/mnt/c/Users/<windows-user>/dev/dsh-remote-computer/.local/sim-2026-12-03`). The raw logs named below are
there; the path `S/` stands for it.

## 1. The rig as it ran

| Part | What ran | Recorded in |
| --- | --- | --- |
| Windows host | Windows 11, WSL2 | `S/driver-*.log` headers |
| Linux side | Ubuntu 26.04 LTS, kernel 6.18.33.2-microsoft-standard-WSL2 | collected by `uname -r`, `. /etc/os-release` |
| Toolchain | rustc 1.98.1 (48a229cea 2026-09-01), cargo 1.98.1 (797e8a9bc 2026-08-05) | `S/sim-build.log` |
| Node (WSL) | v22.22.1 for the fake DSH and the driver | `S/evidence/setup.txt` |
| Reverse proxy | nginx 1.28.3 (Ubuntu), run as the user, `nginx -c S/nginx/sim.conf -p S/nginx` | `S/nginx/access.log`, `S/nginx/error.log` |
| TLS | self-signed certificate, `CN=localhost`, SAN `DNS:localhost, IP Address:127.0.0.1`, RSA 2048, SHA-256, 2 days, OpenSSL 3.5.5 | `S/cert.txt`, `S/cert.log` |
| Database | PostgreSQL 18.6 (Ubuntu 18.6-0ubuntu0.26.04.1), a scratch cluster in `$HOME/sim-2026-12-03-pg`, port 5434, user `sim`, trust auth, database `sim` | `S/pg-version.txt`, `S/pg-initdb.log`, `S/pg-ctl.log` |
| Hub | `dsh-remote-hub` built from this tree (`cargo build -p dsh-remote-hub -p dsh-gate -j 4`), `127.0.0.1:50597` | `S/hub.log`, `S/hub.pid` |
| Gates | `dsh-gate join <link> ...`, two (a third for the single-use check) | `S/gate-one.log`, `S/gate-two.log`, `S/gate-three.log` |
| DSH | a fake DSH, `S/fake-dsh.mjs`, ports 3094 and 3095 (3096 for the third gate) | the gate logs |
| Driver | `S/sim-checks.mjs` (node, WSL): the HTTP, WebSocket and command-line checks | `S/driver-8.log`, `S/checks.log`, `S/results.json`, `S/evidence/<id>.txt` |
| Browser | Chromium of Playwright (`chromium_headless_shell` 159.0.8154.6) on the Windows side, node v24.22.3, driven by `S/sim-browser.mjs` | `S/evidence/R3-browser.txt`, `S/browser/page.png`, `S/browser-run-*.log` |

The design's rig named OpenResty, a real DSH, and the owner's own Hub. The run differs in four
ways, each recorded where it matters:

1. **nginx 1.28.3 instead of OpenResty.** Installing OpenResty needs `sudo`, which the agent does
   not have on this machine; nginx is in the Ubuntu archive. The design's section 6 directives are
   plain nginx, so nothing of the configuration depends on OpenResty.
2. **A fake DSH instead of the real one.** The real DSH cannot run in WSL: its Windows runtime has
   no Linux native binding (`S/dsh-real-wsl.log`: `No usable native binding found for
   node-addon-require-builtin-linux-x64-gnu`). The fake DSH serves a 318-byte page, `app.css`,
   `app.js`, `/api/status`, echoes POST bodies, streams a response chunk by chunk, and echoes
   WebSocket text; it needs the gate's token as a cookie and only on `/ws`.
3. **A second Hub on `127.0.0.1:50597` with the scratch database `sim` on port 5434**, because the
   owner's live Hub holds port 50590 and the `drc` database, and those were not touched.
4. **The gates dial the Hub on loopback `ws://`.** The Rust gate has no TLS client, so the trust
   of the Hub's certificate by the gate, and the signed welcome, are not exercised by this run.

A fifth note, not a deviation of the rig: the browser check ran on the Windows side and reached
`https://localhost:8443` through WSL's forwarding of `localhost` (`curl.exe --cacert S/nginx/localhost.crt`
from Windows answered 200 with verify result 0).

### Processes and ports

| Process | Bind | Notes |
| --- | --- | --- |
| PostgreSQL scratch cluster | `<scratch-pg>` | socket directory `/tmp/sim-2026-12-03-pg` |
| Hub | `127.0.0.1:50597` | `--public-origin https://localhost:8443`, `DRC_PG_URL=postgresql://sim@<scratch-pg>/sim` |
| nginx | `127.0.0.1:8443` | TLS, HTTP/2, proxy to 50597 |
| fake DSH one / two / three | `127.0.0.1:3094` / `3095` / `3096` | launched by their gates |
| The owner's live Hub, old test Hub, PostgreSQL `18 main` on 5433, DSH 3082-3084 | - | never touched |

### Certificate

```sh
openssl req -x509 -newkey rsa:2048 -sha256 -days 2 -nodes \
  -keyout localhost.key -out localhost.crt -subj "/CN=localhost" \
  -addext "subjectAltName=DNS:localhost,IP:127.0.0.1"
openssl x509 -in localhost.crt -noout -subject -ext subjectAltName -dates
```

`S/cert.txt`: `subject=CN=localhost`, `X509v3 Subject Alternative Name: DNS:localhost, IP
Address:127.0.0.1`, `notBefore=Dec 3 14:56:24 2026 GMT`, `notAfter=Dec 5 14:56:24 2026 GMT`. The
key is under `S/nginx/` and is not reproduced here.

### nginx configuration (the whole file, `S/nginx/sim.conf`)

```nginx
# nginx for the local simulation of 2026-12-03 (docs/implement/gateway-local-sim-2026-12-03.md;
# the design's section 6 in docs/designs/gateway-final-2026-12-03.md): TLS on 127.0.0.1:8443 with a
# self-signed certificate for localhost and 127.0.0.1, everything proxied to the Hub on loopback,
# the browser's address in X-Real-IP and X-Forwarded-For (whatever the client sent is replaced),
# WebSocket upgrades passed, large bodies and long streams allowed, no buffering.
# Run as the user: nginx -c <this file> -p <dir>; stop with nginx -c <this file> -s stop.
worker_processes 1;
pid nginx.pid;
error_log error.log info;

events { worker_connections 1024; }

http {
    access_log access.log;
    client_max_body_size 300m;

    map $http_upgrade $connection_upgrade {
        default upgrade;
        ''      close;
    }

    server {
        listen 127.0.0.1:8443 ssl;
        server_name localhost;
        http2 on;

        ssl_certificate     localhost.crt;
        ssl_certificate_key localhost.key;
        ssl_protocols       TLSv1.2 TLSv1.3;

        location / {
            proxy_pass http://127.0.0.1:50597;
            proxy_http_version 1.1;
            proxy_set_header Host              $http_host;
            proxy_set_header X-Forwarded-Proto https;
            proxy_set_header X-Real-IP         $remote_addr;
            proxy_set_header X-Forwarded-For   $remote_addr;
            proxy_set_header Upgrade           $http_upgrade;
            proxy_set_header Connection        $connection_upgrade;
            proxy_buffering     off;
            proxy_request_buffering off;
            proxy_read_timeout  3600s;
            proxy_send_timeout  3600s;
        }
    }
}
```

### Hub command line

```sh
cd S/hub-cwd
DRC_PG_URL=postgresql://sim@<scratch-pg>/sim \
  nohup ~/target-drc/debug/dsh-remote-hub --bind 127.0.0.1:50597 --public-origin https://localhost:8443 \
  > S/hub.log 2>&1 &
```

The account was made with the Hub's command line (`dsh-remote-hub account add sim-owner`,
`account password sim-owner` with the password twice on stdin, a TOTP secret set and turned on
through the API by the driver); the password, the TOTP secret and every ticket are redacted from
the evidence files (`S/evidence/*.txt` show `<redacted>`).

### Gate command lines

```sh
dsh-gate join "https://localhost:8443/add#ticket=<redacted>&room=Home&code=<redacted>" \
  --name sim-one --hub ws://127.0.0.1:50597 --device-key S/home-one \
  -- /usr/bin/node S/fake-dsh.mjs --token <launch token> --name one --port 3094
```

The driver starts each gate with a pipe on stdin (the control channel) and the log files above on
stdout and stderr. `--hub` is given because the link names `wss://localhost:8443` and the gate has
no TLS client (deviation 4).

### The driver

`S/sim-checks.mjs` (`node sim-checks.mjs all`) keeps a cookie jar keyed by name and path, adds
`x-drc: 1` and an `Origin` to every mutating API call, waits for a fresh TOTP step before each
code, runs the checks in the order of the table below, writes `S/evidence/<id>.txt` per check and
`S/results.json`, and prints one `[PASS]` / `[FAIL]` line per check to `S/driver-8.log`. A
WebSocket client written for the run (RFC 6455 over TLS) is used for the relay checks; the browser
check runs `S/sim-browser.mjs` on the Windows side through `node.exe`.

## 2. The checks of the final run (run 8, `S/driver-8.log`)

Run 9 (`S/driver-9.log`, started 2026-12-04 00:54 +08:00, about 24 minutes): **25 passed, 0 failed,
0 not run** (`done {"PASS":25,"FAIL":0,"NOT RUN":0}` at the end of the log). The driver's
verdict lines are reproduced from `S/results.json`; the notes are the driver's own summary of the
recorded output. The runs before it (5 to 8) are in section 3 and section 4: every FAIL they
showed was either a product fault that was fixed and re-run, or a fault of the rig.

| Id | Check | Result | What was recorded (driver's notes) | Evidence |
| --- | --- | --- | --- | --- |
| A1 | first login: locked until TOTP is enrolled (lock check) | **PASS** | locked=403 (second_factor_required) wrong code=401 enrolled=200 machines=200 | `S/evidence/A1.txt` |
| A6 | join ticket without level, and with level read (accepted, ignored) | **PASS** | both 200; answer keys: ticket,url,expiresAt,room,matchCode; url shape https://localhost:8443/add#ticket=<redacted>&room=Home&code=<redacted> | `S/evidence/A6.txt` |
| J0 | two gates join with their tickets and are confirmed on the matching code | **PASS** | confirmed=200,200 ids=dev_cli_c72dec99eb9b42fd,dev_cli_c677c71e1cc79de5 | `S/evidence/J0.txt` |
| R1 | TLS healthz 200 through nginx with the self-signed CA | **PASS** | cacert=200 0 system-trust exit=60 | `S/evidence/R1.txt` |
| R4 | bare /m/<id> answers 308 to /m/<id>/ (query kept) | **PASS** | 308 /m/dev_cli_c72dec99eb9b42fd/ \| 308 /m/dev_cli_c72dec99eb9b42fd/?x=1&y=%202 | `S/evidence/R4.txt` |
| A3 | machine cookie Path=/m/<id>/, HttpOnly, SameSite=Lax, Secure, Max-Age = remaining session life (no 12 h clamp) | **PASS** | drc_machine_session=<redacted>; Path=/m/dev_cli_c72dec99eb9b42fd/; HttpOnly; SameSite=Lax; Max-Age=43181; Secure ; Max-Age 43181 s of the 12 h (43200 s) unchecked session | `S/evidence/A3.txt` |
| R2 | the page bytes through the Hub equal the direct DSH page | **PASS** | 200 318 bytes, identical=true | `S/evidence/R2.txt` |
| R3 | relative requests stay under /m/<id>/ | **PASS** | 2 refs, all relative; no absolute url | `S/evidence/R3.txt` |
| R5 | path tricks reach the machine as paths (never the Hub's own routes) | **PASS** | 7 tricks, all answered by fake-dsh or refused for the machine cookie | `S/evidence/R5.txt` |
| R6 | a foreign Origin is refused, the public origin is accepted | **PASS** | foreign=403 (origin_not_allowed), none=403, public origin=200 | `S/evidence/R6.txt` |
| R7 | a 5 MiB POST through the tunnel arrives whole | **PASS** | 200 bytes=5242880 sha equal=true | `S/evidence/R7.txt` |
| R8 | a streamed response arrives chunk by chunk (no buffering) | **PASS** | 4 chunks in 4 s at 65/1024/2025/3027 ms | `S/evidence/R8.txt` |
| R9 | a WebSocket through the tunnel survives 3 minutes idle (heartbeat) and echoes | **PASS** | idle 185003 ms, echoes true/true | `S/evidence/R9.txt` |
| R10 | two machines: each cookie is scoped to its own /m/<id>/ path | **PASS** | paths Path=/m/dev_cli_c72dec99eb9b42fd/; and Path=/m/dev_cli_c677c71e1cc79de5/;; machine two page 200 | `S/evidence/R10.txt` |
| R3-browser | a real browser (Chromium of Playwright, Windows side) loads the page under /m/<id>/ through the Hub: relative requests stay under the prefix, the WebSocket echoes, no console error | **PASS** | login -> 200 Set-Cookie names: __Host-drc_session; proof from the page -> 200 {"provedAt":1796317141563,"validForMs":60000,"remember":false,"factor":"totp"}; enter navigation -> final url https://localhost:8443/m/dev_cli_c72dec99eb9b42fd/ status 200; websocket | `S/evidence/R3-browser.txt` |
| R11 | X-Real-IP behind the proxy is the proxy's word (a forged one is replaced); a loopback peer's X-Real-IP is honoured | **PASS** | rememberedProofUntil: direct with forged X-Real-IP=1796317771529, through the proxy=null, through the proxy after a proxy proof=1796317800046 | `S/evidence/R11.txt` |
| A2 | enter ticket: 60 s, single use, bound to the session and the IP | **PASS** | after 61 s=403 bad_ticket, second use=403 bad_ticket, stranger session=403, other IP (header replaced by the proxy)=403 | `S/evidence/A2.txt` |
| A4 | a grant whose expiry is in the past answers 403 grant_expired until renewed | **PASS** | expired=403 "error" renew=200 then=200 | `S/evidence/A4.txt` |
| C21 | the Hub revokes the account's access: the gate is told access-revoked, streams close, 403 access_revoked | **PASS** | revoke=204, stream ended (aborted), gate told=true, page=403 "error", second revoke=404 | `S/evidence/C21.txt` |
| C22 | the gate's revoke-access: the access is removed and the Hub answers access-revoked | **PASS** | granted=200, gate told=true, page=403 "error" | `S/evidence/C22.txt` |
| C24 | a revoke-access queued while the tunnel is down is sent first at the next tunnel-ready | **PASS** | down=true, ready again=true, stale cookie=401 "error", fresh enter=403 "error", the line before the revoke: dsh-gate: tunnel ready (heartbeat 15000 ms, at most 256 stre, listed=false | `S/evidence/C24.txt` |
| A5 | proof_required; a single-use proof is spent by the next action and lapses after 60 s; a remembered one lasts 10 min | **PASS** | no proof=403, spent=403, 60 s lapse=403, remembered at 61 s=303, at 605 s=403 | `S/evidence/A5.txt` |
| J2 | machine-leave: every access to the machine is removed and the tunnel closes with machine_left | **PASS** | exit={"code":4,"signal":null}, rows=0, listed=false | `S/evidence/J2.txt` |
| C23 | the Hub revokes the machine: 1008 machine_revoked, the gate forgets pin and key, exits 3, no reconnect in 60 s | **PASS** | revoke=204, exit={"code":3,"signal":null}, reconnects in 60 s=0, pin removed=true | `S/evidence/C23.txt` |
| J1 | a join ticket is single use: the second gate with it is refused with 1008 bad_join_ticket | **PASS** | exit={"code":1,"signal":null} log names bad_join_ticket=true | `S/evidence/J1.txt` |

The checks named by the design's section 10 map to these ids: the TLS path is R1; the raw page
bytes R2; relative requests R3 and R3-browser; cookie paths R10 and A3; redirects R4; WebSockets
R9; two machines at once R10 and J0; path tricks R5; the Origin check R6; the client address
behind nginx R11 and A2 (the IP part); the first TOTP enrollment A1; access expiry A4; revocation
in both directions C21, C22, C23, C24; a body over 1 MB R7; streamed answers R8; idle WebSockets
R9. J0, J1, J2 and A6 are the join ticket's life; A2, A3 and A5 the enter ticket, the machine
cookie and the proofs.


## 3. What the simulation found in the product, and what changed

Each finding is a failure of an earlier run whose output is in the named file; the fix is in the
code on `main` (committed since), and the protocol and the design say the new behaviour.

| # | Found by | Output | Change |
| --- | --- | --- | --- |
| 1 | Run 5, A2: a stranger's Hub session redeemed another session's enter ticket (303 and a machine cookie) | `S/driver-5.log`, `S/evidence/A2.txt` of run 5 | `crates/hub/src/tunnel/enter.rs`: the redemption requires the Hub session that asked for the ticket, else 403 `bad_ticket`, the ticket spent. Test: `a_ticket_works_once_within_its_time_and_for_its_machine_only` (`crates/hub/tests/tunnel.rs`) |
| 2 | Run 5, J1, C23, J2: the gate logged its exit code and stayed alive | `S/driver-5.log` (`exit=null`, `process alive: yes`) | `crates/gate/src/main.rs`: the exit is `std::process::exit` and the runtime is never dropped (its shutdown waited for the stdin reader, a blocking thread on the open pipe) |
| 3 | Run 6, C24: on a reconnect into a Room holding another machine, the Hub's `peers` roster came before `tunnel-ready`; the gate took it as a failed handshake and reconnected | `S/driver-6.log`, `S/evidence/C24.txt` of run 6 (the gate logged `unknown variant` for `peers`) | `crates/gate/src/tunnel.rs`: before `tunnel-ready` the gate skips a bounded number of texts that are not of the connection phase |
| 4 | Run 6, C22: a page requested in the millisecond of the gate's `revoke-access` answered 502 `machine_aborted` ("the machine closed the stream") | `S/driver-6.log`, `S/evidence/C22.txt` of run 6 | `crates/hub/src/tunnel/registry.rs`, `relay.rs`: a stream closed by the Hub (`by_hub`) with code `revoked` answers 403 `access_revoked`; other closes say who closed |
| 5 | Run 6, C23: the account whose ticket registered the machine could not revoke it once its own access was revoked (403 `forbidden`) | `S/driver-6.log`, `S/evidence/C23.txt` of run 6 | `crates/hub/src/machine_join.rs`: the allowlist row's `added_by` is the name of the ticket's account instead of the fixed `join`, so the revoke route can tell the registrar. Test expectation updated |

Recorded, not changed: machine sessions live in the Hub's memory, so a Hub restart ends every
machine cookie (the old cookie answers 401 `unauthenticated`; a fresh enter answers 403
`access_revoked` for a revoked access). The browser enters the machine again.

## 4. Rig faults found and fixed (not product faults)

- The fake DSH dropped an idle WebSocket after about 84 seconds (run 5, R9 FAIL; reproduced
  directly in `S/ws-idle-direct-2.log`: `socket closed at 83868 ms`): its WebSocket was hijacked
  inside the `request` handler. Fixed by handling the `upgrade` event; R9 then passed with an idle
  of 185 seconds (runs 6, 7 and 8).
- `S/sim.sh` wrote the pid of a subshell instead of the Hub's, so the reset could not stop the old
  Hub and the new one failed to bind (`S/hub.log` of run 5: `cannot bind 127.0.0.1:50597`). Fixed
  with `pgrep -f "dsh-remote-hub --bind 127.0.0.1:50597"` and a wait for the port.
- Two scripts proving with the same account in the same TOTP step (the browser check and the
  driver, runs 6 and 7: R10 and R11 FAIL) and an evidence slice that missed the new lines
  (C22, runs 5 to 7): the browser check now runs inside the driver, which waits for the next step,
  and the driver waits for lines appended after a recorded position (`waitLogAfter`).
- A5 of run 5 entered without a proof because R11 had left a remembered proof on the session: A5
  runs under a fresh Hub session since run 6.

## 5. Test runs of the changed code

| Command | Result | Log |
| --- | --- | --- |
| `cargo test -p dsh-remote-hub -j 4 -- --test-threads=8` (before the night's changes) | 217 passed, exit 0 | `S/hub-test-9.log` |
| the same, after the ticket session binding | 217 passed, exit 0 | `S/hub-test-10.log` |
| the same, after the stream and registrar changes | compile error: two `close_row` calls of my own change (exit 101) | `S/hub-test-11.log` |
| the same, after fixing them | 217 passed, exit 0 | `S/hub-test-12.log` |
| `cargo test -p dsh-gate -j 4`, four runs during the night (before the changes; a compile error, `ExitCodeExt` is unstable, exit 101; with `u8` exit codes, 48 passed; after the handshake change, 48 passed) | read from `S/gate-test-9.log` to `gate-test-12.log` at the time; those files were later removed by the rig's reset step, whose `gate-*.log` glob also matched them (the glob names the three gate logs since) | none left; re-run below |
| `cargo test -p dsh-gate -j 4`, once more after the simulation on the idle machine, the code of run 9 | 48 passed, exit 0 | `S/gate-test-13.log` |
| web typecheck (`apps/web`, `tsc --noEmit`) | exit 0 | `S/web-typecheck-1.log` |
| `node scripts/check-doc-links.mjs` | 123 Markdown files, 655 local links, 0 broken, exit 0 | run after the record was written |
| `node scripts/check-english.mjs` | 619 files scanned, 0 lines with CJK text, exit 0 | run after the record was written |

An earlier test run of the night applied migration `0014_level_columns_unused.sql` to the owner's
live `drc` database (the Hub tests use the configured `DRC_PG_URL` when set). The migration only
keeps the unused `level` column with its default; recorded here because that database is the
owner's.

One flake to know: gate test run 5 failed one proxy test on ephemeral-port reuse (its log, too,
was removed by the reset step); runs 6 to 13 passed without a change, and it was not looped.

## 6. Not run

- The TypeScript gate (`packages/drc-gate`) was not run against the new frames: it must implement
  `access-revoked`, `revoke-access` and the terminal `machine_revoked` before release (the
  protocol says so); its unit checks were not run either (no vitest beside cargo, by the owner's
  rule).
- Passkeys: not exercised on either origin (the invitation of the test account is unused).
- Load tests, memory and connection budgets: not measured.
- The certificate trust of the gate and the signed welcome (deviation 4).
- OpenResty and the real DSH (deviations 1 and 2).

## 7. Raw logs

All under `S/`: `driver-5.log` to `driver-9.log`, `checks.log`, `results.json` (run 9),
`results-run7.json`, `results-run8.json`, `evidence/*.txt` (run 8; the evidence of the earlier runs was cleared by each
reset, their lines are in the `driver-*.log` files), `hub.log`, `gate-one.log`, `gate-two.log`,
`gate-three.log`, `nginx/access.log`, `nginx/error.log`, `cert.txt`, `cert.log`, `pg-version.txt`,
`pg-initdb.log`, `pg-ctl.log`, `sim-build.log`, `dsh-real-wsl.log`, `ws-idle-direct-2.log`,
`browser-run-1.log` to `browser-run-4.log`, `browser/page.png`, and the test logs of section 5.

The work has since been committed on `main` (commit `f5d5fa4`, which carries this record); the commits of
2026-12-04 then trimmed `main` to the gateway line.