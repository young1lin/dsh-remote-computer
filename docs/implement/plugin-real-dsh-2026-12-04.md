# The plugin on the installed DSH runtime (2026-12-04)

The first run of the gateway-line plugin on a real DSH, and what it changed.

## What happened

On a real Host of the installed runtime 0.2.2-rc.5 the plugin loaded, its fiber was active, and
nothing else happened: no route under `/api/dsh-remote-computer` (a 404 with a session), no
`drc/` directory.

The cause is in `apply`: it required `ctx.connection.authentication.register(provider)` and
returned idle without it. That registry exists in the harness checkout
(`packages/client/connection/src/authentication.ts`, version 0.2.3-alpha.3), which the plugin
was written against. The installed runtime has none.

## Evidence

A one-off probe plugin ran on a real Host of 0.2.2-rc.5 (kept under `.local/`, not in the
repository) and printed, with no secret:

- `typeof connection.authentication` is `undefined`.
- The members of the connection service: `rpc`, `fetch`, `requestRejection`, `admit`,
  `createPeer`, `admitConnection`, `isTrusted`, `publishPeer`, `authorizeConnect`,
  `authorizeIndex`, `authenticatedUrl`, `createSharedFetchHandler`, `registerFetchRoute`,
  `register`, `registerInterceptor`.
- `ctx.get('webServer', true)` is available when `apply` runs, so the timing of the web server
  was never the problem.
- `admit(request)` (`dsh-client-connection/lib/index.js`, 0.2.2-rc.5) admits a browser-session
  cookie, or a cookie that DSH itself signs at a WebSocket connect. There is no provider hook.
- `authenticatedUrl(origin)` returns the listener URL with the process token as its `token`
  parameter; one loopback GET of it, the redirect not followed, answers 303 and sets the
  session cookie.

## Decision (the owner's, 2026-12-04)

Keep the provider path where DSH has the registry. On a DSH without one, the gate uses the
library's `loopbackAuth.token()` with a token source that reads the `token` parameter of
`connection.authenticatedUrl(origin)`. The token is read again on every mint, stays in memory,
is registered with the library's redactor, and is read from neither a file, an argument nor an
environment variable.

## Change

- `packages/dsh-plugin/src/host/loopback-admission.ts` (new): `loopbackAdmission(ctx, upstream,
  log)` chooses the credential; one info line says which one.
- `packages/dsh-plugin/src/host/launch-token.ts` (new): the token source.
- `packages/dsh-plugin/src/index.ts`: `apply` uses it; a DSH without a web server or without
  the connection service stays idle as before.
- `packages/dsh-plugin/src/host/dsh-types.ts`: `authentication` is optional,
  `authenticatedUrl` is added, and each fact names its runtime.
- `packages/dsh-plugin/tests/loopback-admission.test.mjs` (new): three tests; the cookie path
  runs the real gate library against a local stand-in.
- The plugin README, [the architecture](../ARCHITECTURE.md), the boundary in `AGENTS.md` and the
  comment of `packages/drc-gate/src/loopback-auth.ts` say the same.

## Verified

- `pnpm check` in `packages/dsh-plugin`: typecheck, 56 of 56 tests, the bundle.
- Three Hosts of the installed 0.2.2-rc.5, each with its own `DSH_HOME`, the packed plugin
  installed and `hubUrl` and `machineName` set in the profile patch: with a session,
  `GET /api/dsh-remote-computer/status` answers 200 in the state `offline` with the right
  name; `drc/identity.json` and `drc/machine.json` exist; each gate reached the Hub and was
  refused as an unpaired device, which is the closed admission working.

## Not verified

- The browser flow end to end through the Hub tunnel: the page load, the page's WebSocket, the
  pairing confirmation and the machine page. That is the owner's walkthrough.
- The header path on a DSH that has the registry: covered by tests with a double only.

## Two lessons from the round

- `dsh plugin --profile web add <tarball>` forwards to pnpm. The same `file:` path with the
  lockfile's integrity leaves the old copy in `node_modules`. Delete the profile's
  `pnpm-lock.yaml` and the package directory, or change the file name, before a reinstall, and
  read the installed bundle back to be sure.
- A child process started after `DSH_HOME` was removed from the environment boots the default
  home. The first start of the three instances ran on the owner's main profile for about
  fifteen minutes; they were stopped and started again with `DSH_HOME` set. Set the variable
  for the child, and prove the home from inside the instance (`ctx.profileContext.home`, the
  `drc/` directory), not from the command that launched it.
