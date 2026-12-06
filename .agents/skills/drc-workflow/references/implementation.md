# Execute one complete behavior

Read [AGENTS.md](../../../../AGENTS.md), the design that owns the area, and the actual code. If an implementation document exists, execute by the Task's **Files**, **Interfaces**, and `- [ ]` steps; do not treat the whole product as the default development scope this time.

## From contract to the place to change

- First confirm the real manifest, package names, test entry points, and how they are generated: the Cargo workspace at the root (the Hub, the Rust gate, `drc-protocol`, `drc-client-core`, `page-tunnel`) and the `package.json` of each TypeScript package (`packages/drc-client-ts`, `packages/drc-gate`, `packages/dsh-plugin`, `apps/web`). Take commands from there, not from a document's memory of them.
- Be explicit about which ends -- Hub, Rust gate, gate library, plugin, web app, shared crates -- this change touches. A frame changes the wire contract, the Hub, the Rust gate and the gate library at the same time; a route changes the Hub and the web app or the plugin page that calls it.
- Before touching what the plugin asks of DSH, read the [DSH adaptation reference](dsh-adapter.md). Reuse the real extension points first; when a capability is missing, record the gap instead of widening the plugin into an owner general-purpose proxy or reaching for the launch token.
- The task creates only the modules needed to complete the current behavior; do not pre-generate a whole empty project tree, and do not add a daemon, a sidecar or a command line for the user.
- Wire identifiers stay as they are (`/api/v0/...`, `drc.pagetunnel.v0`, `page-tunnel-v0`, `page-tunnel/0`), and an applied migration under `crates/hub/migrations/` is never edited: a change there is a new version or a new migration, stated in the task record.

## Implementation and feedback

Constrain higher-risk behavior with tests that observe real consequences, especially admission, the second factor, tickets, access and its revocation, and the relay. For defect fixes, reproduce first whenever possible; copy changes and small reversible adjustments do not need tests added mechanically.

Start wire changes from the contract ([page-tunnel-v0.md](../../../../protocol/page-tunnel-v0.md)) and its vectors (`crates/page-tunnel/vectors/v0.json`): frame types, limits, close codes and error codes are not guessed separately by each end. Errors keep their machine code (`second_factor_required`, `proof_required`, `access_revoked`, `grant_expired`, `ip_changed`, `bad_ticket` and the like) and what the caller must do next -- never just a string, never a silent downgrade.

Asynchronous work must have an owner, a cancellation path, and a release path. The tunnel, its streams and their timers belong to the plugin's gate and die with the plugin's effect; on the Hub every stream dies with the machine's tunnel, and a revoked access closes that account's streams. A secret (the join ticket, a session token or cookie, the private header, the launch token, a TOTP secret, a password) never reaches a log, an error message or a command line.

For changes to dependencies, concurrency, or resident resources, analyze the cost first per [drc-verify's specialized checks](../../drc-verify/references/checks.md). Do not copy swiss's current_thread, disabled rustfmt, fixed ports, or proprietary build options.

## Complete the current Task

Select the minimally sufficient checks per [drc-verify](../../drc-verify/SKILL.md), and enter the [live verification reference](../../drc-verify/references/live-verification.md) when a real Hub, gate or browser is needed. Update the task status and the affected documents (the wire contract and its record together when a frame changed), and provide the corresponding acceptance evidence; items without evidence stay to be verified.

When implementation finds a contract contradiction, go back to the specific decision point while preserving independent work already completed. Fixes covered by existing authorization keep moving; do not restart a whole round of approval.
