---
name: drc-review
description: Review DSH Remote Computer architecture, designs, or code changes, focusing on accounts and access, the second factor and tickets, the page tunnel and the relay, what the plugin asks of DSH, and resource cost. Use when the user asks for a review or for self-review before delivering an implementation; it does not automatically authorize deployment or widen the review scope.
---

# Review with verifiable issues

First make clear whether this is a design review or a code review, and read [AGENTS.md](../../../AGENTS.md) and the affected design and record. For designs, start from the owner decisions of [the final plan](../../../docs/designs/gateway-final-2026-12-03.md) and the trust model of [the flow review](../../../docs/designs/gateway-flow-2026-12-03.md); for code, first confirm the real baseline, diff, and callers. When the current directory has no Git, state directly that you are reviewing a file snapshot; you must not fabricate a diff or commit state.

## Find behavior gaps

- Are sign-in, the second factor, the device allowlist, machine access and the Hub session being conflated; can a route, a relayed request or a tunnel skip the check another path makes, and does a refusal keep its code instead of turning into a pass, a 502 or a redirect loop.
- Are the tickets treated as one-time and bound: a single use, a fixed lifetime, hashed at rest, and bound to what the next step needs (the account; the machine, the Hub session and the client address). Can a replayed, leaked or cross-session ticket open anything.
- Does the relay forward the official page and nothing more: the `/m/<machine-id>` prefix stripped, DSH's `set-cookie` dropped, a relative `Location` prefixed, the body never rewritten, and the Hub's own routes out of reach from under `/m/`.
- Does the plugin stay inside its four extension points (configuration schema, routes, the authentication provider, its page); does the provider answer the owner Peer for the private header's exact value only; does the launch token stay out of its reach; does unload withdraw the provider, unmount the routes, stop the gate and release its socket.
- Is every end changed together: a frame in the wire contract, the codec and its vectors, the Hub, the Rust gate and the gate library. Is an applied migration left alone, and do the wire identifiers stay unchanged.
- Do the tunnel's limits and connections have owners: stream credit and the negotiated limits honored on both sides, heartbeats that close a dead tunnel, backoff that stops, every stream dying with the tunnel, and a revoked access closing that account's streams.
- Do password checks, the login limiter, the tunnel buffers, the relayed bodies and the PostgreSQL pool have budgets and backpressure; do performance numbers have evidence from the same version and load.
- Are secrets kept out of logs, error messages, command lines and answers: the join ticket, a session token or cookie, the private header, the launch token, a TOTP secret, a password.

The larger the scope, the more you should read in groups along real boundaries, but do not replace impact analysis with issue counts or format checks. Borrow DeepSeek Harness's simplification lens: new state, interfaces, caches, or tests must have a real consumer, and removing them must also prove that the retained contract is unharmed.

## Review exit

Write blockers, suggestions, items pending experiment, and the reasons for their disposition back into the [task record](../drc-workflow/references/task-record.md), making clear whether it is a self-review or an independent-model review. Blockers return to implementation, and after the fix re-verify and re-review; when all necessary evidence covers the current files and there are no outstanding blockers, return a deliverable conclusion, and the orchestrator marks done after checking the task's acceptance.

## Output actionable conclusions

For each issue, write the location/clause, trigger condition, impact, evidence, and correction direction; mark questions that lack experimental data as "to be verified" and do not treat them as confirmed vulnerabilities. Keep suggestions apart from blocking issues and relate each one to the task record item or the section of the design it belongs to. Even when there is no verifiable blocker, state the actual coverage and the unverified items.

Whether an independent-model review happens is decided by the current user request or an existing available review process; this skill does not automatically launch an agent just because it has read the source. After a correction, re-verify the affected evidence, keep the real status, and do not eliminate issues by deleting requirements or loosening authorization.
