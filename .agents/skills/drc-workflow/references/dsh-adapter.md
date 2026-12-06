# Adapting to the real DSH

The plugin touches DSH through four extension points only: its configuration schema, its routes under `/api/dsh-remote-computer`, the authentication provider that answers the owner Peer for the gate's private header, and its client page. It does not read the DSH launch token. Record two baselines before tracing any call chain:

| Baseline | Location | Role |
| --- | --- | --- |
| Installed runtime (API face) | `~/.dsh/runtime/cli-<version>/node_modules/@deepseek-ai/*`, currently `0.2.2-rc.5` | What actually loads the plugin. Read the shipped README, `lib/types/*.d.ts`, and `docs/upgrade-guide` at this version |
| Source checkout (tracking) | Sibling `../deepseek-harness`; fall back to a user-provided checkout when that path is missing | HEAD `841f76d` = `0.2.3-alpha.3` (2026-11-28). Read-only; use it to learn what breaks next |

The two baselines differ by several releases. Do not download or modify another repository to paper over a missing baseline; if the source checkout is missing, say so and work from the installed runtime.

## Fix the baseline, then trace call chains

Record the DSH version, HEAD, and relevant uncommitted state. Read each package's public README, type definitions, call sites, and tests. The plugin's own typing of the surface it touches is `packages/dsh-plugin/src/host/dsh-types.ts`: every interface there cites the file it was read from, relative to the installation's `node_modules/@deepseek-ai/` or the checkout's `packages/`. Start from those citations:

```text
packages/client/connection/src/rpc.ts              ConnectionTrustRequest, AuthenticationProvider, the authentication registry
packages/client/connection/src/authentication.ts  register() and the disposer that withdraws a provider
dsh-typert-protocol                                PeerScope: the Peer every admitted request speaks for
dsh-host-webserver                                 route registration (auth required, anonymous or deny) and getOrigin()
dsh-app-boot                                       ProfileContext: the profile's home directory
packages/client/modules/                           how the browser bundle of a plugin page is discovered and served
packages/experimental/liveshare/                   precedent for non-owner peers created by a Host plugin
```

Directories and APIs change with every DSH release: confirm with `rg --files` first and never invent methods from package names. At the HEAD above `docs/subsystems/web-server.md` was stale; trust source and upgrade guides over it. Whether a public service is usable is decided by the current source plus a controlled adaptation experiment, never by documentation alone.

The plugin's tests (`pnpm test` in `packages/dsh-plugin`) run against its own typing and a gate double: they prove the plugin's logic, not the DSH surface. Re-check every file and line `dsh-types.ts` cites whenever the installed runtime changes, and record that check with its version in the task record.

## Boundaries that must be checked

| Integration point | Answer to obtain |
| --- | --- |
| Authentication provider | The order providers are asked in, what an `undefined` answer hands on to, who owns the Peer a provider creates, and whether a provider is withdrawn without a Host restart |
| The owner Peer | What the principal `{ kind: 'owner' }` may do in process; that only the gate's loopback requests carry the private header; that the header's value never reaches a log |
| Web server routes | Which `auth` a route defaults to, which `Origin` values a route must refuse, and whether `getOrigin()` is the loopback listener the gate relays to |
| Launch token and cookie | That the launch token stays unreachable from a plugin (the plugin's gate uses the private header; the Rust gate mints the official cookie from the launch line instead), and how a stale answer is recognized and retried once |
| Lifecycle | What `ctx.effect` disposes on reload and unload: the provider withdrawn, the routes unmounted, the gate stopped, the WebSocket and its timers released; a Host without a web server (the Desktop) leaves the plugin idle |

The plugin's page uses the primitives the installed runtime ships (`@deepseek-ai/dsh-client-ui-primitives`) instead of copying the shell's styles; check what that version exports before the page changes, and record the version.

Output one adaptation table: "project capability -> current DSH entry -> authorization / durability semantics -> evidence (file:line) -> gap". Keep facts and proposals separate; report gaps as unsupported or unknown first and list the minimal upstream extension point only when necessary. Never mark an open question resolved by rewording it.

Adaptation experiments use the isolated environment described in the [live verification reference](../../drc-verify/references/live-verification.md). When only this repository is authorized, keep DSH and `../vendor` read-only; propose a reviewable patch and its impact before any upstream change instead of widening the task.
