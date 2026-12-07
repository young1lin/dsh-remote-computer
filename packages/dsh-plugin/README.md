# @young1lin/dsh-remote-computer

The DSH plugin of DSH Remote Computer. It joins this machine to a Hub with a one-time link
and relays this DSH's own official web page through the Hub, so another device opens it from
the Hub's web page and works with the real sessions of this DSH Host.

The plugin is the only way in: a machine joins with the one-time link pasted on its page, and
the plugin speaks no protocol with the Hub beyond the page tunnel. What the Hub's page shows is
this DSH's own web UI, carried over the Hub's tunnel; the DSH web server stays the authority for
every request.

## Install

Install the published plugin into a DSH profile with DSH's own `plugin add` (the profile of `dsh web`
is `web`), then switch it on on DSH's Plugins page:

```sh
dsh plugin --profile web add @young1lin/dsh-remote-computer
```

`plugin add` forwards to pnpm in the profile directory, so this installs the latest published version
from npm. To update an existing install, add `@latest`. To install a local build, pack the tarball
(`pnpm pack:tgz`, under `.local/dist`) and `dsh plugin --profile web add <path-to-tgz>`. When
reinstalling a same-named `file:` tarball, delete the profile's `pnpm-lock.yaml` and the package
directory first, or pnpm keeps the old copy in `node_modules`.

Then open the **Remote Computer** page (the sidebar) and paste the Hub's add-machine link
(`<hub origin>/add#ticket=<ticket>`); confirm the Hub it names and compare the matching code with the
Hub's page. `hubUrl` and `machineName` are set in the profile's `cordis.patch.yml` (see Settings below).

## How it works

1. On another device, the Hub's page offers an **add-machine link**:
   `<hub origin>/add#ticket=<ticket>`. The link works once and expires.
2. In this DSH, open the **Remote Computer** page (the sidebar) and paste the link. The page
   names the Hub's origin and asks *Give the Hub at <origin> full control of this DSH?*; once
   confirmed, the Host saves the link as the pending join and starts the gate.
3. The gate (`@dsh-remote-computer/gate`) dials the Hub's `/tunnel` WebSocket, proves the
   ticket and registers this machine under its device key. The Hub lists it for the link's
   account and grants nothing yet.
4. The page shows **Paired, waiting for the Hub to confirm the code 123 456** and the sentence
   *Compare it with the Hub page and confirm there.* The code is the ticket's and this device
   key's, so the plugin has it only once the gate joined, and the Hub's add-machine page shows
   the same digits only if this machine is the one that took the ticket. On the Hub's page,
   confirm when the two codes match (within 15 minutes of the join). Once the Hub has confirmed, its
   `machine-confirmed` frame reaches the gate and the page says **Paired as <name>**, with the
   day the grant ends. Open the Hub's `<hub origin>/machines` page on the other device and
   pick this machine.

The machine joins under the account that issued the ticket. The Hub's side of
steps 3 and 4 (sending `machine-confirmed` once the account confirms the code, and answering
`machine-leave` with the close 1008 `machine_left`) is part of the same contract,
[protocol/page-tunnel-v0.md](../../protocol/page-tunnel-v0.md).

## Settings

The plugin row's `config` in the profile's `cordis.patch.yml` (row id `dsh-remote-computer`):

| Field | Default | Meaning |
| --- | --- | --- |
| `enabled` | `true` | The plugin does nothing when `false`. |
| `hubUrl` | `''` | The Hub's address (`wss://` or `https://`; `ws://` and `http://` only for a Hub on this machine: `localhost`, 127.0.0.0/8, `::1`). Needed only when the join link names no Hub (a bare ticket) and for restarts after a restart of DSH without a saved Hub. A plain-text address of another machine is refused here, on the join route (400) and before the gate dials (the page shows `idle` with the reason). |
| `machineName` | `''` | The name the Hub lists for this machine. Empty means the host name, or the name last set on the page. A configured name wins over both, and the page's name field is then locked. |
| `browseDirectoryPicker` | `true` | Workspace folders are picked in the page (DSH's in-page folder browser) instead of the system dialog. Volatile: changing it does not restart the plugin, so the tunnel stays up. |

The **Remote Computer** page holds the one switch, *Pick workspace folders in the page*
(`browseDirectoryPicker`), in its *Workspace folders* card, and says what serves a folder pick
now. The card reads and writes the row's settings through DSH's `configForms` service, the
same form the Plugins page uses; where DSH has no such service, the card says the switch cannot
be changed there. The same card is the row's Configure page on DSH's Plugins page (the plugin's
card, then its row under *Components*): DSH 0.2.2-rc.5 draws no form for a third-party row and
its settings write only volatile fields, so the plugin registers that page itself (the
`plugins.row.config` entry `@young1lin/dsh-remote-computer#dsh-remote-computer`,
[client/row-settings.ts](src/client/row-settings.ts)). `hubUrl` and `machineName` are edited in
`cordis.patch.yml`, and the Remote Computer page joins from a link and renames the machine
without them.

### The workspace folder picker

DSH's web composition chooses its directory picker once at boot
(`@deepseek-ai/dsh-host-directory-picker-auto`). On Windows and macOS, with a loopback bind,
no trusted remote authority and no SSH launch, it mounts the **native** picker: *Add
workspace* opens the system dialog on this computer's screen. Through the Hub the browser is
elsewhere, but every one of those facts still holds (the gate reaches DSH on loopback), so a
remote *Add workspace* opens a dialog nobody in front of the browser sees.

While the switch is on, the plugin replaces the two entries the auto picker mounted (the native
backend and its browser surface) with DSH's own **browse** pair, which lists this computer's
folders in the page ([host/folder-picker.ts](src/host/folder-picker.ts)). Only those in-memory
entries of the Loader's root tree change: the profile's files are never written, and a DSH
started without the plugin has its own picker again. Turning the switch off removes the browse
pair and restarts the auto entry, which mounts what it resolves again. The plugin applies a
change of the switch on DSH's `app-boot/config-reload`, which DSH emits after a settings write
settled and passed its activation check; swapping during that check made DSH reject the write.

## The page

The page polls the Host every 3 s while connecting and every 15 s once joined. The plugin reads
the status once when DSH's page loads, and the page keeps the last status it showed, so an
opening paints the machine's state in its first frame and reads the Host again at once
([client/status-cache.ts](src/client/status-cache.ts)); its stylesheet stays in the document
while the plugin is loaded. It is laid out like DSH's own Plugins page and draws every control
with the shell's atoms (Button, Input, Switch, Tag, StateDot, Modal, Toast), so it follows DSH's
light or dark theme ([the record](../../docs/implement/plugin-ui-dsh-look-2026-12-05.md)).

The page also speaks DSH's language and has no language or theme control of its own
([the record](../../docs/implement/ui-language-theme-2026-12-06.md)). Every text is looked up through
DSH's `locale` service (`@deepseek-ai/dsh-client-locale`) in the namespace `dsh-remote-computer`,
whose tables `client/locales/en.ts` (the keys) and `client/locales/zh.ts` the plugin registers:
Chinese when DSH's Language is Chinese, English for every other language, and a change in DSH's
Settings reaches the page at once, dates included, and a service DSH replaces is picked up on the
page's next text. `client/locale.ts` (`installWords`) reads the
service lazily, when the page first asks for a text, because cordis has no optional `inject` and the
service need not be active when a later plugin's client starts; where DSH has no such service the
page speaks English. A component takes the words as a prop (`words`, default the English ones) and
reads them through `useWords`: the plugin's slot entry passes its own, and a page mounted without
them, as in the tests, speaks English. It shows:

- the title with a tag naming the state, and **Open the Hub** once the Hub's address is known;
- the state in plain words, the matching code (polled every 3 s while the Hub has not confirmed
  the code yet) and the machine's facts: the Hub's machines page, the tunnel it joined, the
  configured address when it differs, the machine ID;
- the join field (paste the link or the ticket) once the status says not joined, then a dialog
  that names the Hub's origin before anything is joined;
- the accounts whose access the Hub removed (its `access-revoked` notices, at most 20, until Leave);
- *This machine*: the name in the Hub with **Save**, and **Leave this Hub** behind a dialog;
- *Workspace folders*: the folder picker switch.

A failure stays on the page, in the error color; a success shows as DSH's toast for 3 s.

## Routes

All routes live under `/api/dsh-remote-computer` on this DSH's web server. Every call must
carry the page's marker header `x-dsh-remote-computer: 1`, and a browser `Origin`, when
present, must be this server's own authority; anything else is a 403. The page counts these
paths from its own base, so it also works where a Hub relays the DSH page at `/m/<machine-id>/`
(a path from the root would be the Hub's own).

| Method and path | Body | Answer |
| --- | --- | --- |
| `GET /status` | - | The status document (below). |
| `POST /join` | `{ "link": "<add-machine link or ticket>", "hubOrigin"?: "<origin>" }` | 409 `{ error, confirmHub: "<origin>" }` until `hubOrigin` is the origin of the Hub the join dials (the link's, else the configured or joined one); then the new status document. 400 with the library's reason for text that is neither a link nor a ticket, and for a link of another Hub than the configured `hubUrl`. A bare ticket with no Hub known is saved and ends in `bad-ticket`. |
| `POST /name` | `{ "name": "<1..60 characters>" }` | The new status document; 400 for a bad name. |
| `POST /leave` | - | The new status document (`idle`). The Hub is told first (`machine-leave` over the tunnel), then the files go. |

The status document: `{ state, detail?, machineId?, name?, matchCode?, hubUrl, hubOrigin?,
machineName, pinnedHubWs?, grantExpiresAtMs?, revokedAccess?, folderPicker? }`. `folderPicker`
says what serves a workspace folder pick: `pending` (waiting for DSH's picker), `in-page`,
`dsh` (the switch is off), `not-found` (no picker the plugin can replace; DSH keeps its own) or
`failed` (the swap failed and DSH's picker was put back). `revokedAccess` lists the
`{ account, name, at }` of the Hub's `access-revoked` notices in this process, oldest first. `grantExpiresAtMs` is present once the Hub
confirmed the join in the current gate run (epoch ms, or `null` when the grant never ends) and
absent while a fresh join waits for the confirmation. A ticket is never part of any answer or
log line.

### States

| State | Meaning |
| --- | --- |
| `idle` | Nothing to do: no Hub address and no link (not configured), or stopped. |
| `connecting` | The gate is dialing the Hub. |
| `joined` | This machine is on the Hub. Right after a join on a link the page says *Paired, waiting for the Hub to confirm the code* until the Hub's `machine-confirmed` frame, then *Paired as <name>*; a machine that reconnected with its key (a restart) is shown as *Joined as <name>*. |
| `bad-ticket` | The link is invalid, used or expired, or a bare ticket names no Hub. The pending link is dropped. |
| `hub-changed` | The Hub at hand is not the one this machine joined; nothing connects until Leave and a new link. |
| `revoked` | The Hub removed this machine (1008 `machine_revoked`): the device key, the Hub pin, the pending link and the Hub are deleted as on Leave, and nothing reconnects. A new link joins it as a new machine. |
| `offline` | The Hub was reached before and is unreachable now; the gate retries. |
| `stopped` | The plugin is unloading. |
| `no-web-server` | This DSH Host has no web server (the Desktop), so there is nothing to relay. |

## Security model

- **Loopback admission.** How the gate's requests into this DSH's web server are admitted
  depends on the DSH at hand ([host/loopback-admission.ts](src/host/loopback-admission.ts)).
  On DSH 0.2.3-alpha and later they carry a private header (`x-dsh-remote-computer-gate`)
  whose value is 32 random bytes drawn per process, and the plugin registers an
  authentication provider with DSH's connection service that answers the owner Peer for that
  exact header only. The installed runtime 0.2.2-rc.5 has no such registry (measured on
  2026-12-04), so there the gate carries DSH's official cookie, minted from the launch token
  the connection service hands it in process (`connection.authenticatedUrl()`); the token is
  read again on every mint, and a stale cookie is re-minted once per stream. Every other
  request goes through DSH's normal admission either way. Neither secret is written to disk
  or logged.
- **The Hub named before the first dial.** The Hub a machine joins gets owner control of this
  DSH (every request the gate makes is admitted as the owner). The join route names the
  Hub's origin and saves nothing until the page sends that origin back, which it does only
  after the person confirms; with `hubUrl` configured, a link for another Hub is refused.
- **Hub pin.** After a successful join the plugin writes `hub-pin.json`. On every later
  start the Hub address at hand (link, setting, saved Hub) is normalized to its `/tunnel`
  URL and compared with the pin; another Hub is refused with `hub-changed` and no
  connection is made. The gate library repeats the check.
- **One-time link.** The ticket is saved as `pending-join.json` and removed as soon as the
  join succeeds, fails or the Hub is refused. A bare ticket (no Hub in the link) is only
  usable when the setting names the Hub.
- **Leave this Hub** tells the Hub first: the gate sends `machine-leave` over the tunnel and
  waits for the Hub's close (5 s at most), so the Hub forgets this machine's grants and
  allowlist row; then the device key, the Hub pin and any pending link are deleted, the name
  stays, and the state is `idle`. The machine is then a new device on its next join.
- **Logs** carry one line per state change and the Hub address; the private header's value, the
  launch token and its cookie, and the ticket are scrubbed from everything the plugin logs.

## Files

In the plugin's own directory in the DSH home: `<DSH home>/drc/` (the profile's home, else `$DSH_HOME`, else `~/.dsh`):

| File | Owner | Content |
| --- | --- | --- |
| `identity.json` | gate | The device key. |
| `hub-pin.json` | plugin | `{ hubWs, origin, pinnedAt }`: the Hub this machine joined. |
| `pending-join.json` | plugin | `{ ticket, hubWs?, savedAt }`: the link not yet spent. |
| `machine.json` | both, merged | The plugin's `name` and `hub` (the gate sets a missing `name`). |

## Development

`pnpm install` (the gate library is linked from `../drc-gate`), then:

| Command | What it does |
| --- | --- |
| `pnpm typecheck` | `tsc` over the Host and the client. |
| `pnpm test` | `node --test`: 94 cases over the Config (with the TLS-only rule for a Hub on another machine), the plain-words states, the Hub pin, the pending join, the header provider, the real library's link parsing and match code, the gate service (join, confirmation, Leave through the Hub, revocation and its notices), the routes (the Hub named before a join), the page's API calls, the folder picker swap against a double of DSH's Loader, the row's Configure page and the status kept for the next opening, and the page's words (the two tables' parity, English without the locale service, one registration, a language change at once, a service that appears after the plugin started or replaces the old one, disposal with the plugin); each case times out after 30 s. |
| `pnpm build` | Clean, typecheck, bundle to `dist/bundle/`: `index.js` (Host, ESM, the gate inlined; only Node builtins and the declared crypto dependencies stay external) and `client.cjs` (web client, React external). |
| `pnpm check` | Typecheck, tests and the bundle in one go. |

The tests bundle the TypeScript sources in memory with esbuild, because the sources import
their siblings with `.js` specifiers; `tests/doubles/gate-stub.ts` stands in for the gate
library where a test must drive the Hub's events itself.
