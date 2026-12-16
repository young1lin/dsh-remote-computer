# DSH Remote Computer

**Language:** this is the secondary edition. [README.md](README.md), in Simplified Chinese, is the primary one and wins where the two differ. Every other file of the repository (the packages' READMEs, `docs/`, code comments) is English.

Open a machine's **official DSH web page, unchanged**, from any other device.

You run DSH (DeepSeek Harness) on several machines. A **Hub** you run yourself holds the accounts and decides
who may open which machine; each machine joins it with the **DSH plugin** and a one-time link. From a browser
you sign in to the Hub, pick a machine and work in that machine's own DSH page: the Hub relays the bytes and
never rewrites the page. The machine needs no open port, no command line and no administrator grant command:
its gate dials the Hub outbound.

```text
browser -- HTTPS / WSS --> your proxy (TLS) --> Hub (accounts, access, the relay)
                                                ^  WSS /tunnel, outbound only
                                                |  gate (inside the DSH Host) -- HTTP / WS --> DSH on loopback
```

**Status.** Hub 0.1.10; plugin 0.1.4 (published on npm). The Hub, both gates, the plugin and the web app are
implemented and covered by tests, and the Hub and the Rust gate passed a [local production simulation](docs/implement/gateway-local-sim-2026-12-03.md)
of 25 checks. The plugin has since run against the real DSH 0.2.2-rc.5, and a build of the line runs on the owner's
own test server. There is no production deployment, and this README names no deployment address. [The feature list](docs/FEATURES.md)
says per feature what was exercised and what was not. Read the security model below before you run a Hub.

## Security model

- **The Hub reads the relayed traffic in clear.** TLS ends at your proxy. The Hub also holds owner control of
  every joined machine: each request its gate makes is admitted as the owner on that machine, so a compromised
  Hub is access to every machine joined to it. Guard the Hub's host, database and binary like the machines
  themselves. End-to-end encryption of the page is not built.
- **One origin.** The Hub's web app and every machine page share one origin, so one browser's cookies and
  storage. During the life of a machine cookie (12 hours at most; on a trusted device until the trust ends, seven
  days at most), a script running in one open machine's page can drive
  the other machines that browser opened. A separate origin per machine returns when there is a domain name
  ([the architecture](docs/ARCHITECTURE.md), section 2).
- **Accounts and second factors.** A password (Argon2id) with an authenticator app or a passkey; an account
  with neither can do nothing but turn one on. An invitation link registers a passkey or, as the issuer
  chooses, lets the person set a password at the link (the way in where the Hub has an IP address for
  its origin, since browsers make no passkey there). Opening a machine, changing a factor and every
  administrator action ask for a fresh proof; a sign-in with the second factor is itself the proof of the first
  Open within a minute. An access is per account and per machine, with no permission levels. The proof dialog
  has a box, checked by default, to trust the device for 7 days: no further proof when opening machines from it
  until then. The Sessions card of Sign-in security lists every signed-in browser with its addresses and times, and
  signs any other one out.
- **An authenticator secret is its owner's alone.** The secret of an authenticator app (TOTP) is shown once, to
  its owner, at the set-up, and is sealed with AES-256-GCM before it is stored, under a key in a file outside
  the database (`DRC_SECRETS_KEY_FILE`): neither the database nor a dump or a backup of it holds anything that
  computes a code. The web app, the command line and an administrator cannot read it; they reset it
  (`dsh-remote-hub account totp <name> --clear`, audited). So the database alone opens nobody's account. A
  person may hold several devices, one passkey each, and removes any of them after a proof; the Hub keeps the
  last way to sign in. The limits: whoever holds both the key file and the database computes codes, and root on
  the Hub's host reads the key; an authenticator app is a shared secret by nature, a passkey is the factor of
  which the Hub holds a public key only.
- **A refusal is explicit.** A foreign Origin, an expired access, a spent proof or a failed ticket is refused
  with its code, never silently downgraded.
- **Remote content is untrusted input** to the tunnel codec, the Hub and the plugin. Nothing a peer, a browser
  or a relayed page sends is an instruction.

The trust boundaries, the sign-in rules, the admission of a gate and the limits are in
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md); the wire contract between the Hub and a gate is
[protocol/page-tunnel-v0.md](protocol/page-tunnel-v0.md).

## How the plugin reaches DSH on its machine: the token in memory

**The plugin reads DSH's launch token from the memory of the DSH process it runs in, and uses it on that machine to authenticate the requests the remote connection relays.** Know what that means before you install it:

- The plugin runs inside the DSH Host process. On the installed DSH 0.2.2-rc.5 it obtains the token of this launch in process, from DSH's own connection service (`connection.authenticatedUrl()`), and the gate mints DSH's official cookie from it. A request the Hub relays is then admitted by DSH on the machine as an owner's loopback request, which is what lets the remote browser use the official page.
- **In the plugin, the token lives in memory only.** It is read again on every mint, and its one use is the loopback request to DSH that mints the cookie. The plugin never reads it from a file, an argument or an environment variable; it reaches no log, error message, command line or answer, and it never leaves the machine. DSH itself, by default, prints the token in its launch line at start-up and hands that URL to the default browser; that is DSH's own behaviour, not the plugin's. What the remote browser holds is its session at the Hub: neither the token nor the official cookie is given to it.
- On DSH 0.2.3-alpha and later (any DSH whose connection service has an authentication registry) the plugin takes another path and reads no token: it registers an authentication provider with DSH's authentication registry, and the gate sends a private header minted per process, which that provider exchanges for the owner.
- This is why the first point of the security model holds: every relayed request is admitted as the owner, so a compromised Hub is owner access to every joined machine.

The Rust gate `dsh-gate`, the reference and the test harness, is a separate process and does not take this path: it launches DSH and takes the token from the launch line DSH prints, or, to attach to a DSH that is already running (`--upstream`), from a token file named by `--token-file`; the token reaches no output there either. Details are in [the plugin's README](packages/dsh-plugin/README.md).

## Repository layout

| Part | Place | What it is |
| --- | --- | --- |
| Hub | `crates/hub` | `dsh-remote-hub`: accounts and their administrators, sessions, second factors, the device allowlist, machine grants, one-time tickets, the audit trail, the page tunnel and the embedded web app; PostgreSQL through `DRC_PG_URL` |
| Protocol crates | `crates/drc-protocol`, `crates/page-tunnel` | The hello and heartbeat frames; the page-tunnel/0 codec, each with its compatibility vectors |
| Device identity | `crates/drc-client-core` | `identity.json` and the signed hello credential, in Rust |
| Rust gate | `crates/gate` | `dsh-gate`: the machine side of the tunnel as a binary, the reference and the test harness |
| TypeScript gate | `packages/drc-client-ts`, `packages/drc-gate` | The device key and the hello credential, then the gate as a library that the plugin bundles |
| Plugin | `packages/dsh-plugin` | The DSH plugin: the Host half that runs the gate, and its page |
| Web app | `apps/web` | The Hub's browser client (Vite, React, TypeScript), embedded into the Hub binary |
| Deployment | `deploy/` | The Hub service recipe (systemd, Caddy, PostgreSQL): a recipe; the test server's install and rollback scripts are not in this repository |
| Documents | `docs/`, `protocol/` | The architecture, the features, the designs and the dated implementation records |

## Requirements

- Rust stable with edition 2024 (1.85 or later; written against 1.98.1), and PostgreSQL for the Hub.
- Node 22 or later with pnpm 11. Each TypeScript project pins `packageManager`, so `corepack enable` picks
  the version.
- Python 3.12 or later, for the docs gate of the verification script.

## Build and run the Hub

The Hub embeds the web app at compile time, so build it first; without `apps/web/dist` the Hub serves a
placeholder page.

```sh
cd apps/web && pnpm install --frozen-lockfile && pnpm build && cd ../..
cargo build --release -p dsh-remote-hub
```

The Hub needs a PostgreSQL database and applies its schema (`crates/hub/migrations/0001_init.sql`) itself at
start-up. Give it the URL as `DRC_PG_URL` (the environment, or `.env` in the working directory), name the key file
as `DRC_SECRETS_KEY_FILE` (the Hub seals each account's authenticator secret under it before storing it, so
neither the database nor a backup of it holds anything that computes a code; the Hub creates the file with 32
random bytes, readable by its user only, when it does not exist, and never rewrites it. A lost key means every
account enrols its authenticator again, so keep it with the database backups. With a database and no key file
named the Hub refuses to start; an upgrade seals the secrets an earlier version left in clear at its first
start), and give the origin browsers reach it at:

```sh
DRC_PG_URL=postgresql://drc:<password>@127.0.0.1:5432/drc \
DRC_SECRETS_KEY_FILE=/var/lib/dsh-remote-hub/secrets.key \
  ./target/release/dsh-remote-hub --bind 127.0.0.1:50590 --public-origin https://hub.example
./target/release/dsh-remote-hub account add <name>   # prints a one-time invitation link (15 minutes): a passkey to register,
                                                   # or, with the word "password", a password the person sets at the link
```

The first account is the administrator. Browsers should reach the Hub over TLS through a proxy that passes
WebSockets and the client address: [deploy/hub-service.md](deploy/hub-service.md) has the recipe and every
setting. Run `dsh-remote-hub --help` for the whole command line.

## Join a machine

On the Hub's **Add a machine** page, create a one-time link. On the machine, install the plugin and paste the
link on its **Remote Computer** page; confirm the Hub it names, compare the matching code with the Hub's page,
and the machine is listed for the account that issued the link.

Install the plugin from npm into your profile with DSH's own `plugin add` (the profile of `dsh web` is `web`),
then switch it on on DSH's Plugins page:

```sh
dsh plugin --profile web add @young1lin/dsh-remote-computer
```

Or build the tarball from the sources (under `.local/dist`) and install that tarball with the same `plugin add`:

```sh
cd packages/dsh-plugin && pnpm install --frozen-lockfile && pnpm pack:tgz   # the tarball, under .local/dist
```

The plugin declares DSH 0.2.1 or later and was exercised on 0.2.2-rc.5; its settings, its states and its own security model are in
[packages/dsh-plugin/README.md](packages/dsh-plugin/README.md). The Rust gate `dsh-gate` does the same from a
command line, for tests and as the reference: `cargo run -p dsh-gate -- join <link>`.

## Verify

The gates install nothing. On a fresh clone, install the four TypeScript projects first (CI does the same), or the four TypeScript gates fail because `tsc` is not found:

```sh
for project in packages/drc-client-ts packages/drc-gate apps/web packages/dsh-plugin; do (cd "$project" && pnpm install --frozen-lockfile); done
node scripts/verify-all.mjs            # every gate, one after another, no retry
node scripts/verify-all.mjs --only docs
```

Six gates: docs, client-ts, gate, web, plugin, rust. The Hub's PostgreSQL-backed tests need `DRC_PG_URL`;
without it they print `skipped`, which is not a pass of persistence. Each run writes its logs under
`.local/verify/<timestamp>/`. [CI](.github/workflows/verify.yml) runs the same script on GitHub, and it has passed on a GitHub runner.

## Documentation

1. [The architecture](docs/ARCHITECTURE.md) and [the feature list](docs/FEATURES.md).
2. [The final plan](docs/designs/gateway-final-2026-12-03.md) with its decisions, and
   [the page-tunnel contract](protocol/page-tunnel-v0.md).
3. The dated implementation records under [docs/implement/](docs/implement/), each naming what ran and what
   did not.
4. [AGENTS.md](AGENTS.md) and [the project skills](docs/SKILLS.md), the working rules of this repository.

## License

AGPL-3.0-only; see [LICENSE](LICENSE). The Hub is 0.1.10 (its own release line, tagged `v0.1.10`), the plugin 0.1.4 (published on npm, tagged `plugin-v0.1.4`); every other crate and package is 0.1.0. DSH is a separate product and
not part of this repository; the plugin declares the DSH it runs in.

## Contributing and reporting a problem

[CONTRIBUTING.md](CONTRIBUTING.md). For a vulnerability, [SECURITY.md](SECURITY.md).
