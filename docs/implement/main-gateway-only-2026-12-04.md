# main keeps the gateway line only (record, 2026-12-04)

Owner decision of 2026-12-04: main keeps the gateway design of 2026-12-03
([gateway-final](../designs/gateway-final-2026-12-03.md)) and nothing of the earlier Remote Computer
line; everything unrelated to it may go. Nothing is released yet, so every crate and package is
version 0.1.0 and no internal iteration version is named anywhere. The tree before the removal is
the branch `backup/main-before-gateway-only-2026-12-04` (commit 51c7ca2); the line itself stays on
`drc/main`. Nothing was pushed. The same day the owner had main reduced to one commit that holds
this tree: the commits named below stay reachable through the branch
`backup/main-full-history-2026-12-04` only.

On 2026-12-06, before publication, the `backup/*` branches and `drc/main` were replaced by one archive
bundle with their complete history, kept out of the published repository
(`dsh-remote-computer-archive-20261206.bundle`); `backup/main-before-publication-2026-12-06` holds main as
it was that day, before its commits were re-authored. The same day main was reduced to one commit for the first
version and tagged `v0.1.0`; the 26 commits before that are on `backup/main-20261206-pre-squash`.

## What left

- The clients and drives of the Remote line: the Rust CLI and its skill, the TypeScript SDK, the
  Flutter app, the browser e2e suite, the Remote pages and the pairing, receipt, op and noise code
  they used (98d7322: 155 files, 6 insertions(+), 30065 deletions(-); 33b92e7: 57 files, 33 insertions(+), 16562 deletions(-)).
- The Hub's room relay: the `/ws` route, the code of the relay tables and their sweeps, the mailbox
  depth of a peer (1ab9d19: 69 files, 230 insertions(+), 22379 deletions(-)). The migration files stay, because a live database holds their
  checksums.
- The crates nobody used any more: drc-proto (the Protobuf envelopes) and drc-crypto (the Noise
  core); the client core keeps the device identity and the hello credential only (0860912: 11 files, 99 insertions(+), 1007 deletions(-);
  13dbe12: 12 files, 122 insertions(+), 1657 deletions(-)).
- drc-protocol keeps the hello, welcome, ping, pong and error frames (2609 lines became
  669); its vectors are the nine hello cases, and the old vector sets leave with their runner
  (7c54a78: 80 files, 437 insertions(+), 9602 deletions(-)). The same commit removes two dead pieces of the Hub (a never-constructed
  password-refused error and the unread `DSH_HUB_ALLOWED_ORIGINS` setting) and rewrites the Rust
  comments that named an iteration instead of the code.
- The iteration wording of the TypeScript packages, with five stylesheet rules only deleted pages
  used; the gate reports version 0.1.0 in its hello (1abfed0: 23 files, 74 insertions(+), 93 deletions(-)).
- With this record, 105 files leave: the designs, implement records, prototypes, progress board
  and reviews of the old line (the superseded wrapper design of 2026-12-03 included),
  `protocol/loopback-v0.md`, `protocol/pairing-v1.*` and `protocol/drc.proto`, the loopback deploy
  scripts, the skills verify-app, drc-progress and the CLI's dsh-remote, and the feature-tree,
  progress and archive-leftovers scripts. The iteration wording of the documents that stay is
  swept; AGENTS.md, the architecture, the feature list and the skills page describe the gateway
  line; scripts/verify-all.mjs keeps the gates docs, client-ts, gate, web, plugin and rust.

On the same day the owner had the Hub's room roster removed as well, as the last piece of the
earlier design in the code: `welcome` carries the connection id only, the Hub broadcasts no `peers`
frame and tells a connection of no other connection (`crates/hub/src/hub.rs` went from 1012 to
under 830 lines; `drc-protocol` lost its `Peer` wire type). A gate of 2026-12-03 keeps working: it
never read the roster.

Tracked files: 681 before the removal, 270 after it (this record included).

## What stayed on purpose

- The wire identifiers, because a change would be a compatibility break: the route prefix
  `/api/v0/`, the capability `drc.pagetunnel.v0`, the protocol names `page-tunnel-v0` and
  `page-tunnel/0`, the vector file names, and the record names `gate-v0-2026-12-03.md` and
  `hub-tunnel-v0-2026-12-03.md`.
- The format of a device's `identity.json`, so existing key files keep working.
- The dated implement records: links to deleted files were removed or re-targeted; their history
  and results were not rewritten.

## Evidence (the logs are under the git-ignored `.local/` of the owner's machine)

| Check | Result | Log |
| --- | --- | --- |
| `cargo check --workspace -j 4 --tests` at 7c54a78, and again after the roster removal | clean, no warning | `check.log` |
| `cargo test --workspace -j 4 -- --test-threads=8` at 7c54a78 (22 test binaries) | 249 passed, 0 failed | `workspace-test-25.log` |
| the same after the roster removal (22 test binaries) | 247 passed, 0 failed (the two tests of the roster's caps listing left with it) | `ws-test.log` |
| client-ts typecheck | clean | `ts-sweep-client-ts.log` |
| gate typecheck and tests (after the last edit, and again after the roster removal) | clean; 59 passed | `ts-final-gate-*.log`, `ts-roster-gate.log` |
| plugin typecheck, tests and bundle (after the last edit) | clean; 48 passed; index.js 134 KB, client.cjs 26 KB | `ts-final-plugin-*.log` |
| web tests, typecheck and build (after the last edit) | 2 passed; built | `ts-final-web-*.log` |
| `node scripts/verify-all.mjs --only docs` after the last document edit (links, English-only files, skills) | pass: 0 broken links, 0 lines with CJK text, 0 skill errors | `verify/20261204-111702/summary.md` |

## Not covered

- The local production simulation of 25 checks
  ([gateway-local-sim](gateway-local-sim-2026-12-03.md)) ran on 2026-12-03, before the removals. It
  was not repeated after them: the Hub and the Rust gate changed only by deletion and comment
  since; the workspace tests cover them, but there is no end-to-end run of 2026-12-04 on record.
  The roster removal changed the Hub's `welcome` on the wire, and the Hub and the gate were
  checked against each other only through their own fakes (`crates/gate/tests/common/hub.rs`,
  `packages/drc-gate/test/helpers/fake-hub.ts`), not on a running pair.
- Nothing is deployed on a public address; the Hub service recipe under deploy/ is a design
  example.
