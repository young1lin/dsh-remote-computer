# DSH Remote Computer Project Constraints

This file routes the design stage to the facts of the gateway line of 2026-12-03; the full invariants are owned by [AGENTS.md](../../../../AGENTS.md) and are not copied here. Existing user authorization takes precedence over the repeated approval steps in the generic template.

## Paths and artifacts

| Item | Location or rule |
| --- | --- |
| Source of truth for architecture and features | [ARCHITECTURE.md](../../../../docs/ARCHITECTURE.md), [FEATURES.md](../../../../docs/FEATURES.md); read [the final plan](../../../../docs/designs/gateway-final-2026-12-03.md) for the owner's decisions and [the flow review](../../../../docs/designs/gateway-flow-2026-12-03.md) for the reasoning and the trust model |
| Wire contract between the Hub and a gate | [page-tunnel-v0.md](../../../../protocol/page-tunnel-v0.md); a change to it is a change to `crates/page-tunnel`, the gate and the Hub at the same time |
| Independent design reasoning | `docs/designs/<topic>.md` (a directory with `_src/` when a compiled document set is asked for), created only when independent reasoning is needed, linking back to the specification |
| Implementation tasks and records | `docs/implement/<topic>.md`; the executing side is [drc-workflow](../../drc-workflow/SKILL.md). A dated record is evidence of a day's work: where it differs from the current code or the final plan, the code and the plan win |
| Rejected and undecided decisions | The owner decisions of [the final plan](../../../../docs/designs/gateway-final-2026-12-03.md), the decisions of the design that owns the area ([admission](../../../../docs/designs/hub-admission-2026-12-02.md)), and the final plan's "Not built" and "Still open" sections. There is no separate rejected-options directory or defect pool, so do not invent existing records |
| What was verified, and how | [The local simulation record](../../../../docs/implement/gateway-local-sim-2026-12-03.md): the rig, the checks that ran and what was not run |
| DSH source | Sibling `../deepseek-harness`; record the current HEAD and the relevant working-tree state; read-only reference. The installed runtime is the other baseline ([the DSH adaptation reference](../../drc-workflow/references/dsh-adapter.md)) |
| Other reference source | Sibling `../vendor`; read-only by default. Record the repository and commit when citing one, and evaluate its license before borrowing code |
| Skill provenance and verification | [SKILLS.md](../../../../docs/SKILLS.md) |
| User-requested offline document sets | Default `docs/designs/<topic>/`, reusing the directory for the same topic; the sources of that HTML set live only in its `_src/`; do not copy existing specifications to serve as a second source of truth |
| Temporary output and evidence | `.local/` (a live run writes its logs there, as the local simulation did under `.local/sim-2026-12-03/`); do not auto-initialize Git, bind swiss memory, or write to global skill directories |

## What must be checked at design time

| Domain | Decision in this project |
| --- | --- |
| Shape | A Rust Hub (`crates/hub`, the binary `dsh-remote-hub`), a Rust gate (`crates/gate`, the binary `dsh-gate`), the DSH plugin (`packages/dsh-plugin`) on its gate library (`packages/drc-gate`), and the Hub's web app (`apps/web`). Machines dial the Hub outbound on `/tunnel`; browsers talk to the Hub only; no WebRTC, STUN, TURN, MCP or separate daemon |
| Accounts, devices and access | Sign-in, the second factor, the device allowlist, machine grants and sessions are separate things. Access is per account and per machine, with no permission levels; a machine is its device id (2026-12-05); an access has an expiry, and a revoked one keeps its row so that it is refused by name and can be granted again |
| One-time tickets | The join ticket, the matching code and the enter ticket each have a fixed lifetime, a single use, and a stated binding (the account; the machine, the Hub session and the client address). A ticket is hashed at rest and never reaches a log or an answer |
| Protocol compatibility | Wire identifiers stay unchanged (`/api/v0/...`, `drc.pagetunnel.v0`, `page-tunnel-v0`, `page-tunnel/0`). Versions and error codes are explicit; a breaking change is versioned, never silently downgraded |
| Persistence | PostgreSQL through `DRC_PG_URL`; in memory without it, and then the login answers 503. A migration under `crates/hub/migrations/` is never edited once applied (a live database holds its checksums): a change is a new migration. Make the ordering of migration, restart and revocation explicit |
| Cryptography | Maintained libraries only: Ed25519 for the device key and the hello credential, Argon2id for passwords, WebAuthn through `webauthn-rs`, TOTP by RFC 6238. No algorithm, handshake or nonce scheme of our own |
| Relayed content | The official DSH page is forwarded as it is: the `/m/<machine-id>` prefix is stripped, DSH's `set-cookie` is dropped, a `Location` that starts with `/` is prefixed, and nothing else is rewritten. Everything a peer, a browser or a relayed page sends is untrusted input |
| Switches and failure direction | Admission, the Origin check, the second factor and the proof fail closed with their code. A missing capability or environment is an explicit refusal, never a silent downgrade; a missing service or database is reported, not worked around |
| Multi-end impact | Judge the impact on the Hub, the Rust gate, the gate library, the plugin, the web app and the shared crates (`drc-protocol`, `drc-client-core`, `page-tunnel`) one by one; list compatibility and acceptance |
| Copy and i18n | Repository files are English only, code comments included (see AGENTS.md). Two exceptions: UI text, since the owner's request of 2026-12-06 the Hub's web app and the plugin's page speak English and Simplified Chinese from dictionaries (`apps/web/src/locales/{en,zh}`, `packages/dsh-plugin/src/client/locales/{en,zh}.ts`), which `check-english.mjs` exempts by path; and the root `README.md`, the Chinese primary edition of the README (`README_en-US.md` is its English edition, the owner's decision of 2026-12-06), which it exempts by exact name. Chinese may appear nowhere else, tests included. No localization framework: the web app has a small store of its own (`apps/web/src/i18n`) and the plugin registers its tables with DSH's own `locale` service ([the record](../../../../docs/implement/ui-language-theme-2026-12-06.md)). Another language is a new dictionary pair whose key and placeholder parity the tests check; a framework needs a decision, and DSH's bilingual documentation gate is not copied |
| Resource cost | The tunnel negotiates its stream count and its header and data limits in `tunnel-ready`; per-machine quotas and rate limits are not built. Performance numbers are frozen only from measurements that name their load |

## Evidence conventions

Cite only what the tree holds: commands come from the real manifests (`Cargo.toml` and each package's `package.json`), routes from `crates/hub/src/router.rs`, frames from the wire contract. A design cites the code it changes by file and line; a result cites the output file it was read from. There is no production deployment (a test deployment runs on the owner's own server), and the architecture document lists what no run has exercised; do not write a design review as a real system test. An open question is recorded in the design that owns the area, and the final plan's "Still open" section is empty today. There have been no production incidents in this project, so "historical incidents" must not be copied from other projects.

Later code is formatted with the actual project's tooling; new text files use UTF-8/LF, and code comments are in English. Rules specific to the reference projects, such as disabling rustfmt, fixed ports, and build scripts, do not automatically become this project's rules.
